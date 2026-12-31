//! 音频输出抽象：cpal 真实输出（WASAPI / ALSA / PulseAudio 等）与空输出（测试/无音频设备时录制校验）。

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, OutputCallbackInfo, SampleFormat, SizedSample, Stream, StreamConfig, SupportedStreamConfig};

use crate::timeline::StreamResampler;

/// 输出采样率与声道数（与协议时间轴一致）。
pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: usize = 2;
/// 输出延迟估计上限（毫秒），与 Android 端一致。
const MAX_OUTPUT_LATENCY_MS: u64 = 60;

/// 待播放帧（含变速倍率：rate>1 输出更多采样，播放变慢）。
struct PendingFrame {
    pcm: Vec<i16>,
    rate: f32,
}

/// 音频输出端抽象。由单一线程（播放循环线程）独占使用。
pub trait AudioSink {
    /// 提交一帧 i16 立体声交错 PCM；返回是否被接受（队列满丢最旧时返回 false）。
    fn submit(&mut self, pcm: &[i16], rate: f32) -> bool;
    /// 当前排队等待播放的帧数，供上层做背压判断。
    fn queue_depth(&self) -> usize;
    /// 输出延迟估计（微秒，clamp 0..60ms）。
    fn output_latency_us(&self) -> i64;
    /// 清空尚未播放的排队帧。
    fn clear_pending(&mut self);
    /// 请求重置重采样器状态（快速对齐时使用）。
    fn reset_resampler(&mut self);
    /// 输出是否正在工作。
    fn is_running(&self) -> bool;
    /// 队列满导致丢弃的最旧帧累计数。
    fn dropped_frames(&self) -> u64;
    /// 最近一次输出错误（若有）。
    fn last_error(&self) -> Option<String>;
}

/// 输出配置：自动后端、cpal 真实设备、Linux 本机监听或空输出（可录制用于自动化校验）。
pub enum SinkConfig {
    /// 自动选择最佳输出后端（Linux 优先 PulseAudio/PipeWire，不可用时回退 cpal；Windows 使用 cpal）。
    Auto { device_name: Option<String> },
    Cpal { device_name: Option<String> },
    #[cfg(target_os = "linux")]
    PulseLocalMonitor { sink_name: String },
    Null { recorder: Option<Arc<Mutex<Vec<i16>>>> },
}

/// 空输出：立即"消费"帧，不产生声音；可把收到的 PCM 写入 recorder 供自检分析。
pub struct NullSink {
    running: bool,
    recorder: Option<Arc<Mutex<Vec<i16>>>>,
    recorded_len: usize,
    recorded_cap: usize,
}

impl NullSink {
    pub fn new(recorder: Option<Arc<Mutex<Vec<i16>>>>) -> Self {
        Self {
            running: true,
            recorder,
            recorded_len: 0,
            // 最多录制约 20 秒，避免内存无限增长
            recorded_cap: 48_000 * CHANNELS * 20,
        }
    }
}

impl AudioSink for NullSink {
    fn submit(&mut self, pcm: &[i16], _rate: f32) -> bool {
        if let Some(rec) = &self.recorder {
            if self.recorded_len < self.recorded_cap {
                if let Ok(mut guard) = rec.lock() {
                    let take = pcm.len().min(self.recorded_cap - self.recorded_len);
                    guard.extend_from_slice(&pcm[..take]);
                    self.recorded_len += take;
                }
            }
        }
        true
    }

    fn queue_depth(&self) -> usize {
        0
    }

    fn output_latency_us(&self) -> i64 {
        0
    }

    fn clear_pending(&mut self) {}

    fn reset_resampler(&mut self) {}

    fn is_running(&self) -> bool {
        self.running
    }

    fn dropped_frames(&self) -> u64 {
        0
    }

    fn last_error(&self) -> Option<String> {
        None
    }
}

struct SinkShared {
    queue: Mutex<VecDeque<PendingFrame>>,
    capacity: usize,
    reset_requested: AtomicBool,
    latency_us: AtomicU64,
    dropped: AtomicU64,
    running: AtomicBool,
    error: Mutex<Option<String>>,
}

impl SinkShared {
    fn new(capacity: usize) -> Self {
        Self {
            queue: Mutex::new(VecDeque::with_capacity(capacity)),
            capacity,
            reset_requested: AtomicBool::new(false),
            latency_us: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            running: AtomicBool::new(true),
            error: Mutex::new(None),
        }
    }
}

/// cpal 真实音频输出：输出回调按需从队列取帧，支持 ±0.1% 变速与输出延迟估计。
pub struct CpalSink {
    shared: Arc<SinkShared>,
    stream: Option<Stream>,
    device_name: String,
}

fn write_stream<T>(
    device: &cpal::Device,
    config: &StreamConfig,
    shared: Arc<SinkShared>,
) -> Result<Stream, String>
where
    T: SizedSample + FromSample<i16>,
{
    let channels = config.channels as usize;
    let shared_cb = Arc::clone(&shared);
    let mut resampler = StreamResampler::new(CHANNELS);
    let mut cur: Vec<i16> = Vec::new();
    let mut cur_pos: usize = 0;
    let err_shared = Arc::clone(&shared);

    let stream = device
        .build_output_stream::<T, _, _>(
            config.clone(),
            move |data: &mut [T], info: &OutputCallbackInfo| {
                if !shared_cb.running.load(Ordering::Relaxed) {
                    for s in data.iter_mut() {
                        *s = T::EQUILIBRIUM;
                    }
                    return;
                }
                // 用回调时间戳估计设备输出延迟：playback - callback
                let ts = info.timestamp();
                let lat = ts.playback.duration_since(ts.callback).as_micros() as u64;
                shared_cb.latency_us.store(lat.min(MAX_OUTPUT_LATENCY_MS * 1000), Ordering::Relaxed);

                if channels == 0 {
                    return;
                }
                let total_frames = data.len() / channels;
                let mut filled = 0usize;
                let silence_at_end = |data: &mut [T], from_frame: usize| {
                    for s in &mut data[from_frame * channels..] {
                        *s = T::EQUILIBRIUM;
                    }
                };
                while filled < total_frames {
                    if cur_pos + channels <= cur.len() {
                        for c in 0..channels {
                            let src = if c < CHANNELS { cur[cur_pos + c] } else { 0 };
                            data[filled * channels + c] = T::from_sample(src);
                        }
                        cur_pos += channels;
                        filled += 1;
                        continue;
                    }
                    // 当前帧已播完：取下一帧
                    let next = {
                        let mut q = shared_cb.queue.lock().unwrap();
                        q.pop_front()
                    };
                    match next {
                        Some(frame) => {
                            if shared_cb.reset_requested.swap(false, Ordering::Relaxed) {
                                resampler.reset();
                            }
                            if (frame.rate - 1.0).abs() < 1e-7 {
                                resampler.reset();
                                cur = frame.pcm;
                            } else {
                                cur = resampler.process(&frame.pcm, frame.rate);
                            }
                            cur_pos = 0;
                            if cur.is_empty() {
                                continue;
                            }
                        }
                        None => {
                            silence_at_end(data, filled);
                            return;
                        }
                    }
                }
            },
            move |err| {
                if let Ok(mut g) = err_shared.error.lock() {
                    *g = Some(err.to_string());
                }
            },
            None,
        )
        .map_err(|e| format!("创建输出流失败：{e}"))?;
    stream.play().map_err(|e| format!("启动输出流失败：{e}"))?;
    Ok(stream)
}

impl CpalSink {
    /// 打开输出设备（None=默认设备），要求 48kHz 立体声能力；否则返回可读错误。
    pub fn open(device_name: Option<&str>) -> Result<Self, String> {
        let host = cpal::default_host();
        let device = match device_name {
            Some(name) if !name.is_empty() => {
                let mut found = None;
                if let Ok(devices) = host.output_devices() {
                    for d in devices {
                        if let Ok(desc) = d.description() {
                            if desc.name() == name {
                                found = Some(d);
                                break;
                            }
                        }
                    }
                }
                found.ok_or_else(|| format!("找不到音频输出设备：{name}"))?
            }
            _ => host.default_output_device().ok_or_else(|| "没有可用的音频输出设备".to_string())?,
        };
        let name = device
            .description()
            .map(|d| d.name().to_string())
            .unwrap_or_else(|_| "默认输出设备".to_string());
        let default_cfg = device
            .default_output_config()
            .map_err(|e| format!("无法读取输出设备默认格式：{e}"))?;
        let chosen: SupportedStreamConfig = if default_cfg.sample_rate() == SAMPLE_RATE
            && default_cfg.channels() as usize == CHANNELS
        {
            default_cfg
        } else {
            // 默认格式不是 48kHz 立体声时，在支持范围中查找 48kHz 立体声，
            // 并优先选择常用/高质量采样格式（F32 > I16 > I32 > U16 > 其他），避免落到 U8 等低位深格式
            let mut found: Option<(u8, SupportedStreamConfig)> = None;
            if let Ok(ranges) = device.supported_output_configs() {
                for r in ranges {
                    if r.channels() as usize == CHANNELS
                        && r.min_sample_rate() <= SAMPLE_RATE
                        && r.max_sample_rate() >= SAMPLE_RATE
                    {
                        let prio = sample_format_priority(r.sample_format());
                        let better = match &found {
                            None => true,
                            Some((p, _)) => prio < *p,
                        };
                        if better {
                            found = Some((prio, r.with_sample_rate(SAMPLE_RATE)));
                        }
                    }
                }
            }
            found
                .map(|(_, c)| c)
                .ok_or_else(|| {
                    format!(
                        "输出设备「{name}」默认格式为 {}Hz/{}声道，且不支持 48kHz 立体声，无法保证同步时间轴，请选择其他输出设备",
                        default_cfg.sample_rate(),
                        default_cfg.channels()
                    )
                })?
        };
        let format = chosen.sample_format();
        let config: StreamConfig = chosen.config();
        let shared = Arc::new(SinkShared::new(8));
        // 支持 cpal 的全部 PCM 采样格式（Realtek 等设备可能只提供 U8/U16 等格式）
        let stream = match format {
            SampleFormat::F32 => write_stream::<f32>(&device, &config, Arc::clone(&shared)),
            SampleFormat::I16 => write_stream::<i16>(&device, &config, Arc::clone(&shared)),
            SampleFormat::I32 => write_stream::<i32>(&device, &config, Arc::clone(&shared)),
            SampleFormat::U16 => write_stream::<u16>(&device, &config, Arc::clone(&shared)),
            SampleFormat::I8 => write_stream::<i8>(&device, &config, Arc::clone(&shared)),
            SampleFormat::U8 => write_stream::<u8>(&device, &config, Arc::clone(&shared)),
            SampleFormat::I24 => write_stream::<cpal::I24>(&device, &config, Arc::clone(&shared)),
            SampleFormat::U24 => write_stream::<cpal::U24>(&device, &config, Arc::clone(&shared)),
            SampleFormat::I64 => write_stream::<i64>(&device, &config, Arc::clone(&shared)),
            SampleFormat::U32 => write_stream::<u32>(&device, &config, Arc::clone(&shared)),
            SampleFormat::U64 => write_stream::<u64>(&device, &config, Arc::clone(&shared)),
            SampleFormat::F64 => write_stream::<f64>(&device, &config, Arc::clone(&shared)),
            other => Err(format!("不支持的输出采样格式：{other:?}")),
        }?;
        Ok(Self {
            shared,
            stream: Some(stream),
            device_name: name,
        })
    }

    pub fn device_name(&self) -> &str {
        &self.device_name
    }
}

impl AudioSink for CpalSink {
    fn submit(&mut self, pcm: &[i16], rate: f32) -> bool {
        if !self.shared.running.load(Ordering::Relaxed) {
            return false;
        }
        let frame = PendingFrame {
            pcm: pcm.to_vec(),
            rate,
        };
        let mut q = self.shared.queue.lock().unwrap();
        if q.len() >= self.shared.capacity {
            q.pop_front();
            self.shared.dropped.fetch_add(1, Ordering::Relaxed);
            q.push_back(frame);
            return false;
        }
        q.push_back(frame);
        true
    }

    fn queue_depth(&self) -> usize {
        self.shared.queue.lock().unwrap().len()
    }

    fn output_latency_us(&self) -> i64 {
        self.shared.latency_us.load(Ordering::Relaxed) as i64
    }

    fn clear_pending(&mut self) {
        self.shared.queue.lock().unwrap().clear();
    }

    fn reset_resampler(&mut self) {
        self.shared.reset_requested.store(true, Ordering::Relaxed);
    }

    fn is_running(&self) -> bool {
        self.shared.running.load(Ordering::Relaxed)
    }

    fn dropped_frames(&self) -> u64 {
        self.shared.dropped.load(Ordering::Relaxed)
    }

    fn last_error(&self) -> Option<String> {
        self.shared.error.lock().ok().and_then(|g| g.clone())
    }
}

/// 采样格式优先级（数字越小越优先）：浮点/16bit 优先，其次 32bit/24bit，最后 8bit。
fn sample_format_priority(f: SampleFormat) -> u8 {
    match f {
        SampleFormat::F32 => 0,
        SampleFormat::I16 => 1,
        SampleFormat::F64 => 2,
        SampleFormat::I32 => 3,
        SampleFormat::I24 => 4,
        SampleFormat::U16 => 5,
        SampleFormat::U32 => 6,
        SampleFormat::U24 => 7,
        SampleFormat::I64 => 8,
        SampleFormat::U64 => 9,
        SampleFormat::I8 => 10,
        SampleFormat::U8 => 11,
        _ => 20,
    }
}

impl Drop for CpalSink {
    fn drop(&mut self) {
        self.shared.running.store(false, Ordering::Relaxed);
        // 丢弃 Stream 会停止并释放底层音频流
        self.stream.take();
    }
}

/// 根据配置创建输出端（由播放线程调用，保证音频流在创建线程释放）。
pub fn create_sink(cfg: &SinkConfig) -> Result<Box<dyn AudioSink>, String> {
    match cfg {
        SinkConfig::Auto { device_name } => {
            #[cfg(target_os = "linux")]
            {
                if crate::linux_audio::is_available() {
                    return Ok(Box::new(crate::linux_audio::PulseSink::open(
                        device_name.as_deref(),
                        false,
                    )?));
                }
            }
            let sink = CpalSink::open(device_name.as_deref())?;
            Ok(Box::new(sink))
        }
        SinkConfig::Cpal { device_name } => {
            let sink = CpalSink::open(device_name.as_deref())?;
            Ok(Box::new(sink))
        }
        #[cfg(target_os = "linux")]
        SinkConfig::PulseLocalMonitor { sink_name } => Ok(Box::new(
            crate::linux_audio::PulseSink::open(Some(sink_name.as_str()), true)?,
        )),
        SinkConfig::Null { recorder } => Ok(Box::new(NullSink::new(recorder.clone()))),
    }
}

/// 枚举系统输出设备名称（用于界面下拉框）。
pub fn list_output_devices() -> Vec<String> {
    #[cfg(target_os = "linux")]
    {
        if let Ok(sinks) = crate::linux_audio::list_sinks() {
            if !sinks.is_empty() {
                return sinks.iter().map(|s| s.display_label(&sinks)).collect();
            }
        }
    }
    let host = cpal::default_host();
    let mut names = Vec::new();
    if let Ok(devices) = host.output_devices() {
        for d in devices {
            if let Ok(desc) = d.description() {
                let n = desc.name().to_string();
                if !n.is_empty() && !names.contains(&n) {
                    names.push(n);
                }
            }
        }
    }
    names
}

/// 枚举系统输入设备名称（Linux 下选择 "Monitor of ..." 监听源用于采集系统声音）。
pub fn list_input_devices() -> Vec<String> {
    let host = cpal::default_host();
    let mut names = Vec::new();
    if let Ok(devices) = host.input_devices() {
        for d in devices {
            if let Ok(desc) = d.description() {
                let n = desc.name().to_string();
                if !n.is_empty() && !names.contains(&n) {
                    names.push(n);
                }
            }
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpal::Sample;

    /// U8 输出回归：优先选择高质量格式，且 16bit → u8 的静音中心必须落在 128。
    #[test]
    fn u8_output_center_and_format_priority() {
        assert_eq!(u8::from_sample(0i16), 128);
        assert!(u8::from_sample(32767i16) > 240);
        assert!(u8::from_sample(-32768i16) < 16);
        assert!(sample_format_priority(SampleFormat::F32) < sample_format_priority(SampleFormat::U8));
        assert!(sample_format_priority(SampleFormat::I16) < sample_format_priority(SampleFormat::U8));
        assert!(sample_format_priority(SampleFormat::I32) < sample_format_priority(SampleFormat::U8));
    }
}
