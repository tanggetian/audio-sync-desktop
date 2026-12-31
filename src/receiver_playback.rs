//! 接收端播放管线（对应 Android `playback/ReceiverPlayback.kt` 的同步移植）。
//!
//! 抖动缓冲 → 提前 30ms 取出并解码（PCM 直通 / ADPCM 同步 / Opus 同步）→ readyQueue
//! （20ms 档 8 帧、5ms 档 40 帧）→ 到期提交给输出端（20ms 档 15ms 节流、5ms 档不限节流；
//! 背压阈值 20ms 档 2 帧、5ms 档 6 帧；迟到 >80ms 丢弃）→ 漂移校正速率。
//!
//! 所有编码统一隐蔽：取出帧与上一帧存在 seq 缺口时用 [conceal] 插入隐蔽帧（×1/4、×1/16、静音，最多 8 帧）；
//! 欠载：连续空档 ≥ 单帧时长只记一次 underrun，并补齐静音帧；输出端异常时上报错误并结束播放线程。

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::adpcm::AdpcmDecoder;
use crate::clock::now_us;
use crate::conceal::{conceal, MAX_CONCEAL_FRAMES};
use crate::opus_codec::OpusDecoder;
use crate::protocol::{FLAG_ADPCM, FLAG_PCM};
use crate::receiver_session::ReceiverSession;
use crate::sink::{create_sink, AudioSink, SinkConfig, CHANNELS, SAMPLE_RATE};
use crate::timeline::{
    decode_trigger_us, ideal_play_us, PlaybackScheduler, DECODE_LEAD_US, MAX_LATE_US,
};

const FRAME_MS_5: u8 = 5;
const DEFAULT_FRAME_DURATION_MS: u8 = 20;
const SINK_LATENCY_REFRESH_US: i64 = 1_000_000;

struct ReadyFrame {
    id: u64,
    pcm: Vec<i16>,
    capture_ts_us: i64,
}

/// 播放线程与外部共享的诊断信息。
pub struct PlaybackShared {
    pub running: AtomicBool,
    pub avg_abs_error_us: AtomicU64,
    pub error: Mutex<String>,
}

/// 播放线程句柄：stop() 置位运行标志并等待线程退出。
pub struct PlaybackHandle {
    shared: Arc<PlaybackShared>,
    thread: Option<JoinHandle<()>>,
}

impl PlaybackHandle {
    pub fn stop(&mut self) {
        self.shared.running.store(false, Ordering::SeqCst);
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }

    pub fn is_running(&self) -> bool {
        self.shared.running.load(Ordering::SeqCst)
    }

    /// 平均绝对调度误差（微秒）。
    pub fn avg_abs_error_us(&self) -> u64 {
        self.shared.avg_abs_error_us.load(Ordering::Relaxed)
    }

    pub fn error(&self) -> String {
        self.shared.error.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

impl Drop for PlaybackHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// 启动接收端播放线程：先创建输出端并同步返回初始化结果（失败直接返回 Err）。
pub fn spawn_playback(
    receiver: Arc<Mutex<ReceiverSession>>,
    sink_cfg: SinkConfig,
) -> Result<PlaybackHandle, String> {
    let (tx, rx) = mpsc::channel::<Result<(), String>>();
    let shared = Arc::new(PlaybackShared {
        running: AtomicBool::new(true),
        avg_abs_error_us: AtomicU64::new(0),
        error: Mutex::new(String::new()),
    });
    let shared_thread = Arc::clone(&shared);
    let thread = thread::Builder::new()
        .name("receiver-playback".into())
        .spawn(move || {
            // Windows：播放线程提升为最高优先级并开启 1ms 定时器精度，避免系统默认 15.6ms 粒度/
            // 调度延迟让喂数据线程错过提交时刻而产生偶发爆音或断音。
            #[cfg(windows)]
            let _timer_guard = crate::win_timing::HighResTimerGuard::new();
            #[cfg(windows)]
            crate::win_timing::set_current_thread_time_critical();
            #[cfg(target_os = "linux")]
            crate::linux_timing::set_current_thread_time_critical();
            match create_sink(&sink_cfg) {
                Ok(sink) => {
                    let _ = tx.send(Ok(()));
                    let mut state = PlaybackState::new(receiver, sink, shared_thread);
                    state.run();
                }
                Err(e) => {
                    let _ = tx.send(Err(e));
                }
            }
        })
        .map_err(|e| format!("启动播放线程失败：{e}"))?;
    match rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(())) => Ok(PlaybackHandle {
            shared,
            thread: Some(thread),
        }),
        Ok(Err(e)) => {
            let _ = thread.join();
            Err(e)
        }
        Err(_) => {
            shared.running.store(false, Ordering::SeqCst);
            Err("音频输出初始化超时".to_string())
        }
    }
}

struct PlaybackState {
    receiver: Arc<Mutex<ReceiverSession>>,
    sink: Box<dyn AudioSink>,
    shared: Arc<PlaybackShared>,

    frame_duration_ms: u8,
    frame_duration_us: i64,
    frame_samples: usize,
    ready_capacity: usize,
    min_submit_interval_us: i64,
    player_queue_limit: usize,
    underrun_silence_interval_us: i64,

    ready: VecDeque<ReadyFrame>,
    next_ready_id: u64,
    silence_frame: Vec<i16>,
    last_decoded_seq: i64,
    last_decoded_pcm: Vec<i16>,
    scheduler: PlaybackScheduler,
    adpcm: AdpcmDecoder,
    opus: Option<OpusDecoder>,

    has_started: bool,
    in_underrun: bool,
    last_submit_us: i64,
    last_generation: i64,
    can_play_last: bool,
    sink_latency_us: i64,
    last_sink_update_us: i64,
    last_reported_error: String,
    last_backpressure_id: u64,
    last_jitter_overflow_drops: u64,
    last_sink_drops: u64,
    last_error_publish_us: i64,
}

impl PlaybackState {
    fn new(
        receiver: Arc<Mutex<ReceiverSession>>,
        sink: Box<dyn AudioSink>,
        shared: Arc<PlaybackShared>,
    ) -> Self {
        let mut st = Self {
            receiver,
            sink,
            shared,
            frame_duration_ms: 0,
            frame_duration_us: 0,
            frame_samples: 0,
            ready_capacity: 8,
            min_submit_interval_us: 15_000,
            player_queue_limit: 2,
            underrun_silence_interval_us: 20_000,
            ready: VecDeque::with_capacity(40),
            next_ready_id: 1,
            silence_frame: Vec::new(),
            last_decoded_seq: -1,
            last_decoded_pcm: Vec::new(),
            scheduler: PlaybackScheduler::new(),
            adpcm: AdpcmDecoder::new(),
            opus: None,
            has_started: false,
            in_underrun: false,
            last_submit_us: 0,
            last_generation: -1,
            can_play_last: false,
            sink_latency_us: 0,
            last_sink_update_us: 0,
            last_reported_error: String::new(),
            last_backpressure_id: u64::MAX,
            last_jitter_overflow_drops: 0,
            last_sink_drops: 0,
            last_error_publish_us: 0,
        };
        st.apply_frame_format(DEFAULT_FRAME_DURATION_MS);
        st
    }

    /// 按会话帧时长（5/20ms）刷新全部帧格式派生参数。
    fn apply_frame_format(&mut self, frame_ms: u8) {
        let ms = if frame_ms == FRAME_MS_5 { FRAME_MS_5 } else { DEFAULT_FRAME_DURATION_MS };
        let changed = ms != self.frame_duration_ms;
        self.frame_duration_ms = ms;
        self.frame_duration_us = ms as i64 * 1000;
        self.frame_samples = (SAMPLE_RATE as usize * ms as usize / 1000) * CHANNELS;
        self.ready_capacity = if ms == FRAME_MS_5 { 40 } else { 8 };
        self.min_submit_interval_us = if ms == FRAME_MS_5 { 0 } else { 15_000 };
        self.player_queue_limit = if ms == FRAME_MS_5 { 6 } else { 2 };
        self.underrun_silence_interval_us = ms as i64 * 1000;
        if changed {
            self.silence_frame = vec![0i16; self.frame_samples];
        }
    }

    fn run(&mut self) {
        while self.shared.running.load(Ordering::SeqCst) {
            let now = now_us();
            self.tick(now);
            // 配合 1ms 定时器精度缩短轮询间隔，降低帧提交时刻的抖动
            let sleep_ms = if self.frame_duration_ms == FRAME_MS_5 { 1 } else { 2 };
            thread::sleep(Duration::from_millis(sleep_ms));
        }
    }

    fn report_error(&mut self, msg: &str) {
        if msg == self.last_reported_error {
            return;
        }
        self.last_reported_error = msg.to_string();
        if let Ok(mut g) = self.shared.error.lock() {
            *g = msg.to_string();
        }
    }

    fn reset_playback_state(&mut self, generation: i64) {
        self.sink.clear_pending();
        self.sink.reset_resampler();
        let frame_ms = self.receiver.lock().map(|s| s.frame_duration_ms()).unwrap_or(20);
        self.apply_frame_format(frame_ms);
        self.scheduler.reset();
        self.ready.clear();
        self.last_backpressure_id = u64::MAX;
        self.last_decoded_seq = -1;
        self.last_decoded_pcm.clear();
        self.has_started = false;
        self.in_underrun = false;
        self.last_submit_us = 0;
        self.adpcm.reset();
        self.opus = None;
        self.last_sink_drops = self.sink.dropped_frames();
        self.last_jitter_overflow_drops = self
            .receiver
            .lock()
            .map(|s| s.jitter_overflow_drops())
            .unwrap_or(0);
        self.last_generation = generation;
        self.report_error("");
    }

    /// 入 readyQueue：队列满时丢最旧帧并计入播放溢出丢弃。
    fn enqueue_ready(&mut self, pcm: Vec<i16>, capture_ts_us: i64) {
        if pcm.is_empty() {
            return;
        }
        if self.ready.len() >= self.ready_capacity {
            self.ready.pop_front();
            if let Ok(mut s) = self.receiver.lock() {
                s.note_playback_overflow_drop(1);
            }
        }
        let id = self.next_ready_id;
        self.next_ready_id = self.next_ready_id.wrapping_add(1);
        self.ready.push_back(ReadyFrame {
            id,
            pcm,
            capture_ts_us,
        });
    }

    /// 统一丢包隐蔽：seq 缺口时插入隐蔽帧，时间戳按缺失帧数回推。
    fn insert_conceal_if_gap(&mut self, seq: i64, capture_ts_us: i64) {
        let prev = self.last_decoded_seq;
        if prev >= 0 && seq > prev + 1 {
            let missing = ((seq - prev - 1) as usize).min(MAX_CONCEAL_FRAMES);
            let base_ts = capture_ts_us - missing as i64 * self.frame_duration_us;
            for i in 1..=missing {
                let pcm = conceal(&self.last_decoded_pcm, self.frame_samples, i);
                let ts = base_ts + (i as i64 - 1) * self.frame_duration_us;
                self.enqueue_ready(pcm, ts);
            }
        }
        self.last_decoded_seq = seq;
    }

    fn tick(&mut self, now: i64) {
        // 定期发布平均绝对调度误差
        if now - self.last_error_publish_us >= 200_000 {
            self.last_error_publish_us = now;
            self.shared
                .avg_abs_error_us
                .store(self.scheduler.average_abs_error_us().max(0) as u64, Ordering::Relaxed);
        }

        // 尚不可播放：处理 可播放→不可播放 边沿并重置播放状态
        let can_play = self.receiver.lock().map(|s| s.can_play()).unwrap_or(false);
        if !can_play {
            if self.can_play_last {
                let gen = self
                    .receiver
                    .lock()
                    .map(|mut s| s.snapshot().session_generation as i64)
                    .unwrap_or(0);
                self.reset_playback_state(gen);
                self.can_play_last = false;
            }
            return;
        }
        self.can_play_last = true;

        let (snap_gen, snap_frame_ms) = match self.receiver.lock() {
            Ok(mut s) => {
                let snap = s.snapshot();
                (snap.session_generation as i64, snap.frame_duration_ms)
            }
            Err(_) => return,
        };
        // 会话代际变化或帧时长变化：清空播放侧状态
        if snap_gen != self.last_generation || snap_frame_ms != self.frame_duration_ms {
            self.reset_playback_state(snap_gen);
        }

        // 输出端健康检查
        if !self.sink.is_running() {
            let msg = self.sink.last_error().unwrap_or_else(|| "音频输出已停止".to_string());
            self.report_error(&format!("音频输出异常：{msg}"));
            return;
        }

        // 低频刷新输出延迟估计并上报接收会话
        if now - self.last_sink_update_us >= SINK_LATENCY_REFRESH_US {
            self.last_sink_update_us = now;
            self.sink_latency_us = self.sink.output_latency_us().clamp(0, 60_000);
            if let Ok(mut s) = self.receiver.lock() {
                s.note_sink_latency_us(self.sink_latency_us);
            }
        }

        // 同步抖动缓冲 / 输出端新增丢弃量到播放溢出统计
        let jitter_drops = self
            .receiver
            .lock()
            .map(|s| s.jitter_overflow_drops())
            .unwrap_or(0);
        if jitter_drops > self.last_jitter_overflow_drops {
            let delta = (jitter_drops - self.last_jitter_overflow_drops).min(i32::MAX as u64) as i32;
            if let Ok(mut s) = self.receiver.lock() {
                s.note_playback_overflow_drop(delta);
            }
            self.last_jitter_overflow_drops = jitter_drops;
        }
        let sink_drops = self.sink.dropped_frames();
        if sink_drops > self.last_sink_drops {
            let delta = (sink_drops - self.last_sink_drops).min(i32::MAX as u64) as i32;
            if let Ok(mut s) = self.receiver.lock() {
                s.note_playback_overflow_drop(delta);
            }
            self.last_sink_drops = sink_drops;
        }

        // 快速对齐：丢弃过期帧并清空本地待提交/输出队列与重采样器
        let fast_align = self
            .receiver
            .lock()
            .map(|mut s| s.consume_fast_align())
            .unwrap_or(false);
        if fast_align {
            if let Ok(mut s) = self.receiver.lock() {
                s.discard_expired(now, self.sink_latency_us);
            }
            self.ready.clear();
            self.sink.clear_pending();
            self.sink.reset_resampler();
            self.last_decoded_seq = -1;
            self.last_decoded_pcm.clear();
        }

        // 1) 提前解码：队首到达解码触发时刻后批量取出到期帧（单轮最多 16 帧）
        for _ in 0..16 {
            if self.frame_duration_ms == FRAME_MS_5 && self.ready.len() >= self.ready_capacity {
                break;
            }
            let (head_ts, offset, delay) = match self.receiver.lock() {
                Ok(s) => match s.peek_frame() {
                    Some(f) => (f.capture_ts_us, s.offset_us(), s.delay_us()),
                    None => break,
                },
                Err(_) => break,
            };
            let ideal = ideal_play_us(head_ts, offset, delay, self.sink_latency_us);
            if now < decode_trigger_us(ideal, DECODE_LEAD_US) {
                break;
            }
            let frame = match self.receiver.lock() {
                Ok(mut s) => s.poll_due_frame(now, self.sink_latency_us),
                Err(_) => None,
            };
            let Some(frame) = frame else { break };
            self.insert_conceal_if_gap(frame.seq as i64, frame.capture_ts_us);
            let flags = frame.flags;
            if flags & FLAG_PCM != 0 {
                let pcm = bytes_to_i16(&frame.data);
                self.last_decoded_pcm = pcm.clone();
                self.enqueue_ready(pcm, frame.capture_ts_us);
            } else if flags & FLAG_ADPCM != 0 {
                match self.adpcm.decode(&frame.data) {
                    Some(pcm) if !pcm.is_empty() => {
                        self.last_decoded_pcm = pcm.clone();
                        self.enqueue_ready(pcm, frame.capture_ts_us);
                    }
                    _ => {
                        if let Ok(mut s) = self.receiver.lock() {
                            s.note_playback_overflow_drop(1);
                        }
                    }
                }
            } else {
                // Opus：解码失败时丢弃该帧并重建解码器
                let decoded: Option<Result<Vec<i16>, String>> = if let Some(d) = self.opus.as_mut() {
                    Some(d.decode(&frame.data))
                } else {
                    match OpusDecoder::new() {
                        Ok(mut d) => {
                            let r = d.decode(&frame.data);
                            self.opus = Some(d);
                            Some(r)
                        }
                        Err(e) => {
                            self.report_error(&e);
                            None
                        }
                    }
                };
                match decoded {
                    Some(Ok(pcm)) => {
                        self.last_decoded_pcm = pcm.clone();
                        self.enqueue_ready(pcm, frame.capture_ts_us);
                    }
                    Some(Err(e)) => {
                        self.opus = None;
                        self.report_error(&e);
                        if let Ok(mut s) = self.receiver.lock() {
                            s.note_playback_late_drop(1);
                        }
                    }
                    None => {
                        if let Ok(mut s) = self.receiver.lock() {
                            s.note_playback_late_drop(1);
                        }
                    }
                }
            }
        }

        // 2) 到期提交
        loop {
            let Some(front) = self.ready.front() else { break };
            let (rf_id, rf_ts) = (front.id, front.capture_ts_us);
            let (offset, delay) = match self.receiver.lock() {
                Ok(s) => (s.offset_us(), s.delay_us()),
                Err(_) => break,
            };
            let ideal_submit = ideal_play_us(rf_ts, offset, delay, self.sink_latency_us);
            if now > ideal_submit + MAX_LATE_US {
                self.ready.pop_front();
                if let Ok(mut s) = self.receiver.lock() {
                    s.note_playback_late_drop(1);
                }
                continue;
            }
            if now < ideal_submit {
                break;
            }
            if now - self.last_submit_us < self.min_submit_interval_us {
                break;
            }
            if self.sink.queue_depth() >= self.player_queue_limit {
                if self.last_backpressure_id != rf_id {
                    self.last_backpressure_id = rf_id;
                    self.scheduler.report_sink_backpressure();
                }
                break;
            }
            let content_lag_us = (now + offset) - rf_ts;
            let rate = self.scheduler.compute_rate(content_lag_us, delay - self.sink_latency_us);
            let rf = self.ready.pop_front().unwrap();
            if self.sink.submit(&rf.pcm, rate) {
                if let Ok(mut s) = self.receiver.lock() {
                    s.note_frame_played(1);
                }
            }
            self.scheduler.on_submitted(now - ideal_submit);
            self.last_submit_us = now;
            self.has_started = true;
            self.in_underrun = false;
        }

        // 3) 欠载检测与静音补帧
        if self.has_started && self.ready.is_empty() {
            let (head_opt, offset, delay) = match self.receiver.lock() {
                Ok(s) => (
                    s.peek_frame().map(|f| f.capture_ts_us),
                    s.offset_us(),
                    s.delay_us(),
                ),
                Err(_) => (None, 0, 0),
            };
            let next_not_due = match head_opt {
                Some(ts) => {
                    let ideal = ideal_play_us(ts, offset, delay, self.sink_latency_us);
                    now < decode_trigger_us(ideal, DECODE_LEAD_US)
                }
                None => true,
            };
            if next_not_due && now - self.last_submit_us >= self.underrun_silence_interval_us {
                if !self.in_underrun {
                    if let Ok(mut s) = self.receiver.lock() {
                        s.note_underrun(now);
                    }
                    self.scheduler.report_sink_underrun();
                    self.in_underrun = true;
                }
                let mut filled = 0;
                while now - self.last_submit_us >= self.underrun_silence_interval_us
                    && self.sink.queue_depth() < self.player_queue_limit
                    && filled < 8
                {
                    self.sink.submit(&self.silence_frame, 1.0);
                    self.last_submit_us += self.underrun_silence_interval_us;
                    filled += 1;
                }
                // 长时间停滞后剩余差额直接对齐当前时刻，避免下一轮瞬间刷出一串静音帧
                if now - self.last_submit_us >= self.underrun_silence_interval_us {
                    self.last_submit_us = now;
                }
            }
        }
    }
}

fn bytes_to_i16(bytes: &[u8]) -> Vec<i16> {
    bytes
        .chunks_exact(2)
        .map(|c| i16::from_le_bytes([c[0], c[1]]))
        .collect()
}
