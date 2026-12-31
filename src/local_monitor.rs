//! 发送端本机延迟监听：把采集到的音频按「采集时刻 + 会话延迟 D − 输出延迟」交给自己进程的音频输出，
//! 使 Windows 本机出声与各接收端保持同步。
//!
//! 仅与 Windows 进程回环采集（排除本进程树）配合使用：本机监听属于本进程，不会被再次采集，避免自激回声。

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::capture::CapturedFrame;
use crate::clock::now_us;
use crate::sink::{create_sink, AudioSink, SinkConfig};
use crate::source_session::SourceSession;

/// 最多缓存的帧数（20ms × 20 = 400ms）。
const MAX_QUEUE_FRAMES: usize = 20;
/// 超过理想播放时刻该值的帧直接丢弃（不再补播）。
const LATE_DROP_US: i64 = 100_000;
/// 提前提交量，吸收线程调度抖动。
const SUBMIT_LEAD_US: i64 = 4_000;
/// 输出端排队上限（20ms 档 2 帧）。
const SINK_QUEUE_LIMIT: usize = 2;
/// 采集帧固定 20ms。
const FRAME_US: i64 = 20_000;
/// 20ms 立体声 16bit 静音帧采样数。
const SILENCE_SAMPLES: usize = 1920;

struct MonitorFrame {
    pcm: Vec<i16>,
    capture_ts_us: i64,
}

struct MonitorShared {
    running: AtomicBool,
    queue: Mutex<VecDeque<MonitorFrame>>,
}

/// 本机延迟监听句柄：可在采集回调中 push_frame，随时 stop。
pub struct LocalMonitorHandle {
    shared: Arc<MonitorShared>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl LocalMonitorHandle {
    /// 采集回调中调用：送入一帧（队列满丢最旧）。非阻塞。
    pub fn push_frame(&self, frame: &CapturedFrame) {
        if !self.shared.running.load(Ordering::Relaxed) {
            return;
        }
        if let Ok(mut q) = self.shared.queue.lock() {
            if q.len() >= MAX_QUEUE_FRAMES {
                q.pop_front();
            }
            q.push_back(MonitorFrame {
                pcm: frame.data.clone(),
                capture_ts_us: frame.capture_ts_us,
            });
        }
    }

    /// 停止监听线程并释放输出端（幂等）。
    pub fn stop(&self) {
        self.shared.running.store(false, Ordering::SeqCst);
        if let Some(h) = self.thread.lock().ok().and_then(|mut g| g.take()) {
            let _ = h.join();
        }
    }
}

impl Drop for LocalMonitorHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// 启动本机延迟监听线程：先同步创建输出端（默认输出设备），失败返回 Err。
pub fn start_local_monitor(
    session: Arc<Mutex<SourceSession>>,
    device_name: Option<String>,
) -> Result<Arc<LocalMonitorHandle>, String> {
    start_local_monitor_with_config(session, SinkConfig::Cpal { device_name })
}

/// 使用指定 [SinkConfig] 启动本机延迟监听线程。
pub fn start_local_monitor_with_config(
    session: Arc<Mutex<SourceSession>>,
    sink_cfg: SinkConfig,
) -> Result<Arc<LocalMonitorHandle>, String> {
    let (tx, rx) = mpsc::channel::<Result<(), String>>();
    let shared = Arc::new(MonitorShared {
        running: AtomicBool::new(true),
        queue: Mutex::new(VecDeque::with_capacity(MAX_QUEUE_FRAMES)),
    });
    let shared_t = Arc::clone(&shared);
    let thread = thread::Builder::new()
        .name("local-monitor".into())
        .spawn(move || {
            #[cfg(windows)]
            let _timer_guard = crate::win_timing::HighResTimerGuard::new();
            #[cfg(windows)]
            crate::win_timing::set_current_thread_time_critical();
            #[cfg(target_os = "linux")]
            crate::linux_timing::set_current_thread_time_critical();
            match create_sink(&sink_cfg) {
                Ok(sink) => {
                    let _ = tx.send(Ok(()));
                    monitor_loop(shared_t, sink, session);
                }
                Err(e) => {
                    let _ = tx.send(Err(e));
                }
            }
        })
        .map_err(|e| format!("启动本机监听线程失败：{e}"))?;
    match rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(())) => Ok(Arc::new(LocalMonitorHandle {
            shared,
            thread: Mutex::new(Some(thread)),
        })),
        Ok(Err(e)) => {
            let _ = thread.join();
            Err(e)
        }
        Err(_) => {
            shared.running.store(false, Ordering::SeqCst);
            Err("本机监听输出初始化超时".to_string())
        }
    }
}

fn monitor_loop(
    shared: Arc<MonitorShared>,
    mut sink: Box<dyn AudioSink>,
    session: Arc<Mutex<SourceSession>>,
) {
    let silence = vec![0i16; SILENCE_SAMPLES];
    let mut latency_us: i64 = 0;
    let mut last_latency_update: i64 = 0;
    let mut last_submit_us: i64 = 0;
    let mut started = false;
    while shared.running.load(Ordering::SeqCst) {
        let now = now_us();
        if !sink.is_running() {
            break;
        }
        if now - last_latency_update >= 1_000_000 {
            last_latency_update = now;
            latency_us = sink.output_latency_us().clamp(0, 60_000);
        }
        let delay_us = session
            .lock()
            .map(|s| s.current_delay_us())
            .unwrap_or(160_000);
        // 取出到期帧提交到输出端
        loop {
            let front_ts = shared
                .queue
                .lock()
                .ok()
                .and_then(|q| q.front().map(|f| f.capture_ts_us));
            let Some(ts) = front_ts else { break };
            let ideal = ts + delay_us - latency_us;
            if now > ideal + LATE_DROP_US {
                if let Ok(mut q) = shared.queue.lock() {
                    q.pop_front();
                }
                continue;
            }
            if now + SUBMIT_LEAD_US < ideal {
                break;
            }
            if sink.queue_depth() >= SINK_QUEUE_LIMIT {
                break;
            }
            let frame = shared.queue.lock().ok().and_then(|mut q| q.pop_front());
            if let Some(f) = frame {
                sink.submit(&f.pcm, 1.0);
                last_submit_us = now;
                started = true;
            }
        }
        // 暂无可播帧时补静音，保持输出时间轴连续（避免设备缓冲重复旧内容）
        let front_due = shared
            .queue
            .lock()
            .ok()
            .and_then(|q| {
                q.front()
                    .map(|f| f.capture_ts_us + delay_us - latency_us <= now + SUBMIT_LEAD_US)
            })
            .unwrap_or(false);
        if started && !front_due && now - last_submit_us >= FRAME_US && sink.queue_depth() == 0 {
            sink.submit(&silence, 1.0);
            if now - last_submit_us > 4 * FRAME_US {
                last_submit_us = now;
            } else {
                last_submit_us += FRAME_US;
            }
        }
        thread::sleep(Duration::from_millis(4));
    }
}
