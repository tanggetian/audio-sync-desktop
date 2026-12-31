//! 会话引擎：把会话状态机、UDP 传输、采集/编码管线、播放线程、发现服务编排在一起，
//! 对界面提供 start_source / start_receiver / stop / 状态快照。

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::capture::{create_capture, CaptureConfig, CaptureSource, FrameHandler};
use crate::clock::now_us;
use crate::discovery::encode_beacon_payload;
use crate::local_monitor::{start_local_monitor_with_config, LocalMonitorHandle};
use crate::playback::{spawn_playback, PlaybackHandle};
use crate::protocol::*;
use crate::quality::{AudioQuality, TransportMode, TransportPolicy};
use crate::receiver_session::{ReceiverSession, ReceiverSnapshot, ReceiverState};
use crate::sink::SinkConfig;
use crate::source_pipeline::{start_source_pipeline, SourcePipelineHandle, SourcePipelineSender};
use crate::source_session::{multicast_group_for_session, PeerInfo, SourceSession};
use crate::udp::{
    detect_local_ip, format_multicast_group, local_ipv4_for_target, DiscoveryService, DiscoverySocket,
    UdpPort,
};
use crate::util::new_session_id;

/// 发送端启动参数。
pub struct SourceOptions {
    pub device_name: String,
    pub quality: AudioQuality,
    pub policy: TransportPolicy,
    pub capture: CaptureConfig,
    /// 音频/控制 UDP 绑定端口（默认 57421；测试可传 0 使用临时端口）。
    pub bind_port: u16,
    /// 是否启用自动发现（绑定 57430 并广播 BEACON）。
    pub discovery: bool,
    /// 是否启用本机同步监听（Windows 系统声音采集时：压低其他应用原声 + 本机按延迟 D 延迟播放）。
    pub local_sync: bool,
}

/// 接收端启动参数。
pub struct ReceiverOptions {
    pub source_addr: SocketAddr,
    pub sink: SinkConfig,
    /// 音频/控制 UDP 绑定端口（默认 57421，被占用时回退临时端口）。
    pub bind_port: u16,
    pub preferred_delay_ms: u16,
}

/// 发送端状态快照（供界面展示）。
#[derive(Clone, Debug)]
pub struct SourceUiStatus {
    pub device_name: String,
    pub quality: AudioQuality,
    pub receiver_count: usize,
    pub delay_ms: i32,
    pub epoch: u32,
    pub peers: Vec<PeerInfo>,
    pub codec_name: String,
    pub bitrate_kbps: u32,
    pub frame_duration_ms: u8,
    pub transport_policy: TransportPolicy,
    pub transport_mode: TransportMode,
    pub transport_fallback: bool,
    pub multicast_text: String,
    pub transport_epoch: u32,
    pub local_ip: String,
    pub audio_port: u16,
    pub sent_frames: u64,
    pub dropped_frames: u64,
    pub capture_label: String,
    pub message: String,
    pub rejected_packets: u64,
    pub expired_peers: u64,
    /// 本机同步监听是否生效。
    pub local_monitor: bool,
    /// 当前被压低原音量的其他应用会话数。
    pub ducked_sessions: usize,
}

/// 接收端状态快照（供界面展示）。
#[derive(Clone, Debug)]
pub struct ReceiverUiStatus {
    pub state: ReceiverState,
    pub delay_ms: i32,
    pub delay_epoch: u32,
    pub suggested_delay_ms: i32,
    pub rtt_ms: i64,
    pub buffered_frames: usize,
    pub jitter_ms: i64,
    pub sync_error_ms: i64,
    pub received_frames: u64,
    pub played_frames: u64,
    pub late_frames: i64,
    pub loss_frames: i64,
    pub underruns: i64,
    pub codec_name: String,
    pub bitrate_kbps: u16,
    pub frame_duration_ms: u8,
    pub quality: AudioQuality,
    pub transport_policy: TransportPolicy,
    pub transport_mode: TransportMode,
    pub multicast_text: String,
    pub local_ip: String,
    pub audio_port: u16,
    pub source_text: String,
    pub peer_id: u16,
    pub reconnect_count: u32,
    pub clock_ready: bool,
    pub local_port: u16,
    pub message: String,
}

fn hostname() -> String {
    #[cfg(target_os = "linux")]
    if let Ok(name) = std::fs::read_to_string("/etc/hostname") {
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "电脑".to_string())
}

/// 默认设备名（主机名）。
pub fn default_device_name() -> String {
    hostname()
}

/// 根据协商格式/码率推断音质档位（仅用于接收端展示）。
fn infer_quality(is_pcm: bool, is_adpcm: bool, bitrate_kbps: u16, frame_ms: u8) -> AudioQuality {
    if is_pcm || frame_ms == 5 {
        return AudioQuality::Lossless;
    }
    if is_adpcm {
        return AudioQuality::Standard;
    }
    match bitrate_kbps {
        b if b >= 320 => AudioQuality::High,
        b if b <= 160 => AudioQuality::Low,
        _ => AudioQuality::Standard,
    }
}

fn transport_text(mode: TransportMode, policy: TransportPolicy, fallback: bool, group: u32) -> String {
    match mode {
        TransportMode::Multicast => format!("组播 {}", format_multicast_group(group)),
        TransportMode::Unicast => {
            if fallback {
                "单播（自动回退）".to_string()
            } else if policy == TransportPolicy::Auto {
                "单播（自动探测中）".to_string()
            } else {
                "单播".to_string()
            }
        }
    }
}

struct BeaconBuilder {
    session_id: u64,
    device_name: String,
    audio_port: u16,
    seq: AtomicU32,
}

impl BeaconBuilder {
    fn build(&self, now: i64) -> Vec<u8> {
        let payload = encode_beacon_payload(self.audio_port, &self.device_name);
        let seq = self.seq.fetch_add(1, Ordering::Relaxed);
        Packet::control(
            PacketType::Beacon,
            self.session_id,
            SOURCE_PEER_ID,
            BROADCAST_ID,
            seq,
            now,
            payload,
        )
        .encode()
    }
}

/// 正在运行的发送端会话。
pub struct RunningSource {
    pub udp: Arc<UdpPort>,
    pub session: Arc<Mutex<SourceSession>>,
    pipeline: SourcePipelineHandle,
    capture: Option<Box<dyn CaptureSource>>,
    discovery: Option<Arc<DiscoverySocket>>,
    control_running: Arc<AtomicBool>,
    control_thread: Option<JoinHandle<()>>,
    pub device_name: String,
    pub quality: AudioQuality,
    pub capture_label: String,
    pub local_ip: String,
    pub message: String,
    monitor: Option<Arc<LocalMonitorHandle>>,
    #[cfg(windows)]
    ducker: Option<crate::win_audio::SessionDucker>,
    #[cfg(target_os = "linux")]
    router: Option<crate::linux_audio::VirtualSinkRouter>,
}

impl RunningSource {
    pub fn stop(&mut self) {
        self.control_running.store(false, Ordering::SeqCst);
        if let Some(h) = self.control_thread.take() {
            let _ = h.join();
        }
        // 先恢复其他应用原音量（压低）或虚拟路由，再停止本机监听与采集
        #[cfg(windows)]
        if let Some(mut d) = self.ducker.take() {
            d.stop();
        }
        #[cfg(target_os = "linux")]
        if let Some(mut r) = self.router.take() {
            r.stop();
        }
        if let Some(m) = self.monitor.take() {
            m.stop();
        }
        if let Some(c) = self.capture.as_mut() {
            c.stop();
        }
        self.capture = None;
        self.pipeline.stop();
        self.udp.stop();
        if let Some(d) = self.discovery.take() {
            d.stop();
        }
    }

    pub fn status(&self) -> SourceUiStatus {
        let now = now_us();
        let snap = self
            .session
            .lock()
            .map(|s| s.snapshot(now))
            .unwrap_or_else(|_| SourceSession::new(1, "", self.quality, TransportPolicy::Auto, |_, _| {}, |_| {}).snapshot(now));
        let st = self.pipeline.stats();
        let sent = st.encoded_frames.load(Ordering::Relaxed);
        let dropped = st.capture_dropped.load(Ordering::Relaxed)
            + st.encoded_dropped.load(Ordering::Relaxed)
            + st.backlog_dropped.load(Ordering::Relaxed)
            + self.udp.dropped_frames();
        let local_monitor = self.monitor.is_some();
        #[cfg(windows)]
        let ducked_sessions = self.ducker.as_ref().map(|d| d.ducked_count()).unwrap_or(0);
        #[cfg(target_os = "linux")]
        let ducked_sessions = self.router.as_ref().map(|r| r.routed_count()).unwrap_or(0);
        #[cfg(not(any(windows, target_os = "linux")))]
        let ducked_sessions = 0usize;
        let capture_label = if local_monitor {
            if cfg!(windows) {
                format!(
                    "{}（本机同步监听中，原声已压低 {} 个应用）",
                    self.capture_label, ducked_sessions
                )
            } else {
                format!(
                    "{}（本机同步监听中，无损接管 {} 个应用）",
                    self.capture_label, ducked_sessions
                )
            }
        } else {
            self.capture_label.clone()
        };
        SourceUiStatus {
            device_name: self.device_name.clone(),
            quality: self.quality,
            receiver_count: snap.receiver_count,
            delay_ms: snap.delay_ms,
            epoch: snap.epoch,
            peers: snap.peers,
            codec_name: st.codec_name(),
            bitrate_kbps: st.bitrate_kbps.load(Ordering::Relaxed),
            frame_duration_ms: st.frame_duration_ms.load(Ordering::Relaxed) as u8,
            transport_policy: snap.transport_policy,
            transport_mode: snap.transport_mode,
            transport_fallback: snap.transport_fallback,
            multicast_text: transport_text(
                snap.transport_mode,
                snap.transport_policy,
                snap.transport_fallback,
                snap.multicast_group,
            ),
            transport_epoch: snap.transport_epoch,
            local_ip: self.local_ip.clone(),
            audio_port: self.udp.local_port,
            sent_frames: sent,
            dropped_frames: dropped,
            capture_label,
            message: self.message.clone(),
            rejected_packets: snap.rejected_packets,
            expired_peers: snap.expired_peers,
            local_monitor,
            ducked_sessions,
        }
    }
}

impl Drop for RunningSource {
    fn drop(&mut self) {
        self.stop();
    }
}

/// 正在运行的接收端会话。
pub struct RunningReceiver {
    pub udp: Arc<UdpPort>,
    pub session: Arc<Mutex<ReceiverSession>>,
    playback: PlaybackHandle,
    control_running: Arc<AtomicBool>,
    control_thread: Option<JoinHandle<()>>,
    pub local_ip: String,
    pub source_addr: SocketAddr,
}

impl RunningReceiver {
    pub fn stop(&mut self) {
        self.control_running.store(false, Ordering::SeqCst);
        if let Some(h) = self.control_thread.take() {
            let _ = h.join();
        }
        if let Ok(mut s) = self.session.lock() {
            s.stop();
        }
        self.playback.stop();
        self.udp.stop();
    }

    pub fn status(&self) -> ReceiverUiStatus {
        let (snap, error): (ReceiverSnapshot, String) = match self.session.lock() {
            Ok(mut s) => (s.snapshot(), String::new()),
            Err(_) => {
                // 锁中毒时返回最小快照（正常不会发生）
                let mut s = ReceiverSession::new([0u8; 16], self.source_addr, 0, 0, |_, _| {}, |_, _, _| {});
                s.start(now_us());
                (s.snapshot(), "会话状态异常".to_string())
            }
        };
        let playback_err = self.playback.error();
        let message = if !playback_err.is_empty() { playback_err } else { error };
        let avg_err_us = self.playback.avg_abs_error_us() as i64;
        ReceiverUiStatus {
            state: snap.state,
            delay_ms: snap.delay_ms,
            delay_epoch: snap.delay_epoch,
            suggested_delay_ms: snap.last_suggested_delay_ms,
            rtt_ms: snap.rtt_ms,
            buffered_frames: snap.buffered_frames,
            jitter_ms: snap.jitter_ms,
            sync_error_ms: avg_err_us / 1000,
            received_frames: snap.received_frames,
            played_frames: snap.played_frames,
            late_frames: snap.late_frames,
            loss_frames: snap.loss_frames,
            underruns: snap.underruns,
            codec_name: if snap.is_pcm {
                "PCM".to_string()
            } else if snap.is_adpcm {
                "ADPCM".to_string()
            } else {
                "Opus".to_string()
            },
            bitrate_kbps: snap.bitrate_kbps,
            frame_duration_ms: snap.frame_duration_ms,
            quality: infer_quality(snap.is_pcm, snap.is_adpcm, snap.bitrate_kbps, snap.frame_duration_ms),
            transport_policy: snap.transport_policy,
            transport_mode: snap.transport_mode,
            multicast_text: transport_text(
                snap.transport_mode,
                snap.transport_policy,
                false,
                snap.multicast_group,
            ),
            local_ip: self.local_ip.clone(),
            audio_port: self.udp.local_port,
            source_text: self.source_addr.to_string(),
            peer_id: snap.my_peer_id,
            reconnect_count: snap.reconnect_count,
            clock_ready: snap.clock_ready,
            local_port: self.udp.local_port,
            message,
        }
    }
}

impl Drop for RunningReceiver {
    fn drop(&mut self) {
        self.stop();
    }
}

/// 顶层引擎：同一时刻只运行一个角色会话。
#[derive(Default)]
pub struct Engine {
    pub source: Option<RunningSource>,
    pub receiver: Option<RunningReceiver>,
    /// 接收端自动发现（未运行会话时按需启动）。
    pub discovery: Option<DiscoveryService>,
    pub discovery_error: Option<String>,
    /// 运行过程中产生的附加提示（如接收端回退临时端口）。
    pub notice: Option<String>,
    /// 允许发送端与接收端同时运行（仅用于同机自检；界面始终为 false）。
    pub multi_session: bool,
}

impl Engine {
    pub fn new() -> Self {
        Self::default()
    }

    /// 确保接收端自动发现服务已启动（绑定 57430）。失败时记录 discovery_error 返回 Err。
    pub fn ensure_discovery(&mut self) -> Result<(), String> {
        if self.discovery.is_some() {
            return Ok(());
        }
        match DiscoveryService::start(DISCOVERY_PORT) {
            Ok(svc) => {
                self.discovery = Some(svc);
                self.discovery_error = None;
                Ok(())
            }
            Err(e) => {
                let msg = format!("发现端口 {DISCOVERY_PORT} 绑定失败（{e}），可手动输入源地址连接");
                self.discovery_error = Some(msg.clone());
                Err(msg)
            }
        }
    }

    pub fn stop_discovery(&mut self) {
        if let Some(d) = self.discovery.take() {
            d.stop();
        }
    }

    pub fn discover_sources(&self) -> Vec<crate::discovery::DiscoveredSource> {
        self.discovery.as_ref().map(|d| d.snapshot()).unwrap_or_default()
    }

    /// 停止全部会话与发现服务。
    pub fn stop_all(&mut self) {
        self.stop_discovery();
        if let Some(mut r) = self.receiver.take() {
            r.stop();
        }
        if let Some(mut s) = self.source.take() {
            s.stop();
        }
    }

    pub fn stop_source(&mut self) {
        if let Some(mut s) = self.source.take() {
            s.stop();
        }
    }

    pub fn stop_receiver(&mut self) {
        if let Some(mut r) = self.receiver.take() {
            r.stop();
        }
    }

    /// 启动发送端会话。
    pub fn start_source(&mut self, opts: SourceOptions) -> Result<(), String> {
        if self.multi_session {
            self.stop_source();
            self.stop_discovery();
        } else {
            self.stop_all();
        }
        self.notice = None;
        let mut message = String::new();
        // 绑定音频/控制端口：优先请求端口，失败回退临时端口（自动发现仍可连接）
        let (udp, port_note) = match UdpPort::bind(opts.bind_port) {
            Ok(u) => (u, None),
            Err(e) => {
                if opts.bind_port == 0 {
                    return Err(format!("UDP 端口绑定失败：{e}"));
                }
                let u = UdpPort::bind(0).map_err(|e2| format!("UDP 端口绑定失败：{e2}"))?;
                let note = format!(
                    "端口 {} 绑定失败（{e}），已改用临时端口 {}（接收端请使用自动发现或输入 本机IP:{}）",
                    opts.bind_port, u.local_port, u.local_port
                );
                message = note.clone();
                self.notice = Some(note);
                (u, Some(()))
            }
        };
        let _ = port_note;
        let session_id = new_session_id();
        let group_u32 = multicast_group_for_session(session_id);
        let group_ip = Ipv4Addr::from(group_u32.to_be_bytes());
        if opts.policy != TransportPolicy::Unicast {
            udp.set_multicast_address(group_ip, AUDIO_PORT);
        }
        // 会话发送回调
        let udp_send = Arc::clone(&udp);
        let udp_mc = Arc::clone(&udp);
        let session = Arc::new(Mutex::new(SourceSession::new(
            session_id,
            &opts.device_name,
            opts.quality,
            opts.policy,
            move |data: &[u8], addr: SocketAddr| {
                udp_send.send_to(data, addr);
            },
            move |data: &[u8]| {
                udp_mc.send_multicast(data);
            },
        )));
        // fanout 目标
        {
            let sess = Arc::clone(&session);
            udp.set_targets_provider(move || {
                sess.lock()
                    .map(|s| s.active_targets(now_us()))
                    .unwrap_or_default()
            });
        }
        // 发现端口（可选）：收到 PROBE 单播回 BEACON
        let beacon = Arc::new(BeaconBuilder {
            session_id,
            device_name: opts.device_name.clone(),
            audio_port: udp.local_port,
            seq: AtomicU32::new(0),
        });
        let discovery: Option<Arc<DiscoverySocket>> = if opts.discovery {
            match DiscoverySocket::bind(DISCOVERY_PORT) {
                Ok(d) => {
                    let beacon_reply = Arc::clone(&beacon);
                    // 用弱引用在回调内取回发现端口，避免闭包与 Arc<DiscoverySocket> 循环引用
                    let d_weak = Arc::downgrade(&d);
                    d.start(move |data, from| {
                        if let Some(pkt) = Packet::decode(data) {
                            if pkt.ptype == PacketType::Probe {
                                if let Some(sock) = d_weak.upgrade() {
                                    let bytes = beacon_reply.build(now_us());
                                    sock.send_to(&bytes, SocketAddr::new(from.ip(), from.port()));
                                }
                            }
                        }
                    });
                    Some(d)
                }
                Err(e) => {
                    let note = format!("发现端口 {DISCOVERY_PORT} 绑定失败（{e}），自动发现不可用（不影响手动连接）");
                    if message.is_empty() {
                        message = note.clone();
                    }
                    self.notice = Some(note);
                    None
                }
            }
        } else {
            None
        };

        // 音频端口收包分发：PROBE 单播回 BEACON，其余交给源端会话
        {
            let sess = Arc::clone(&session);
            let discovery_cb = discovery.clone();
            let beacon_reply = Arc::clone(&beacon);
            udp.start(move |data, from| {
                if let Some(pkt) = Packet::decode(data) {
                    if pkt.ptype == PacketType::Probe {
                        if let Some(d) = &discovery_cb {
                            let bytes = beacon_reply.build(now_us());
                            d.send_to(&bytes, from);
                        }
                        return;
                    }
                }
                if let Ok(mut s) = sess.lock() {
                    s.on_packet(data, from, now_us());
                }
            });
        }

        // 本机同步监听（Windows 进程回环 / Linux 虚拟 Sink 无损路由）
        let mut monitor: Option<Arc<LocalMonitorHandle>> = None;
        #[cfg(windows)]
        let mut ducker: Option<crate::win_audio::SessionDucker> = None;
        #[cfg(target_os = "linux")]
        let mut router: Option<crate::linux_audio::VirtualSinkRouter> = None;
        #[cfg(target_os = "linux")]
        let mut virtual_monitor_source: Option<String> = None;
        #[allow(unused_mut)]
        let mut use_proc_loopback = false;
        let mut capture_label = describe_capture(&opts.capture);
        let mut extra_note: Option<String> = None;
        #[cfg(windows)]
        if opts.local_sync && matches!(opts.capture, CaptureConfig::SystemLoopback { .. }) {
            match start_local_monitor_with_config(
                Arc::clone(&session),
                SinkConfig::Cpal { device_name: None },
            ) {
                Ok(m) => match crate::win_audio::SessionDucker::start() {
                    Ok(d) => {
                        monitor = Some(m);
                        ducker = Some(d);
                        use_proc_loopback = true;
                        capture_label = "系统声音（进程回环）".to_string();
                    }
                    Err(e) => {
                        m.stop();
                        extra_note = Some(format!(
                            "本机同步监听不可用（压低原声失败：{e}），本机声音会比接收端提前约延迟 D"
                        ));
                    }
                },
                Err(e) => {
                    extra_note = Some(format!(
                        "本机同步监听不可用（{e}），本机声音会比接收端提前约延迟 D"
                    ));
                }
            }
        }
        #[cfg(target_os = "linux")]
        if opts.local_sync {
            if let CaptureConfig::PulseLoopback { ref sink_name } = opts.capture {
                match crate::linux_audio::VirtualSinkRouter::prepare(sink_name.as_deref()) {
                    Ok(prepared) => {
                        let mon_cfg = SinkConfig::PulseLocalMonitor {
                            sink_name: prepared.orig_sink_name.clone(),
                        };
                        match start_local_monitor_with_config(Arc::clone(&session), mon_cfg) {
                            Ok(m) => {
                                let v_src = prepared.virtual_monitor_source.clone();
                                match prepared.activate() {
                                    Ok(r) => {
                                        monitor = Some(m);
                                        router = Some(r);
                                        virtual_monitor_source = Some(v_src);
                                        capture_label = "系统声音（虚拟同步回环）".to_string();
                                    }
                                    Err(e) => {
                                        m.stop();
                                        extra_note = Some(format!(
                                            "本机同步监听不可用（{e}），已回退为直接监听：本机声音会比接收端提前约延迟 D"
                                        ));
                                    }
                                }
                            }
                            Err(e) => {
                                prepared.abort();
                                extra_note = Some(format!(
                                    "本机同步监听不可用（{e}），已回退为直接监听：本机声音会比接收端提前约延迟 D"
                                ));
                            }
                        }
                    }
                    Err(e) => {
                        extra_note = Some(format!(
                            "本机同步监听不可用（{e}），已回退为直接监听：本机声音会比接收端提前约延迟 D"
                        ));
                    }
                }
            }
        }

        // 编码管线
        let mut pipeline = start_source_pipeline(Arc::clone(&session), Arc::clone(&udp), opts.quality);

        // 采集源：本机同步用进程回环/虚拟同步回环，否则用普通采集源
        #[cfg(windows)]
        let mut capture: Box<dyn CaptureSource> = if use_proc_loopback {
            Box::new(
                crate::capture::wasapi::proc_loopback::ProcessLoopbackSource::new(
                    crate::win_audio::DUCK_GAIN,
                ),
            )
        } else {
            create_capture(&opts.capture)
        };
        #[cfg(target_os = "linux")]
        let mut capture: Box<dyn CaptureSource> = if let Some(v_src) = virtual_monitor_source {
            Box::new(crate::linux_audio::PulseCaptureSource::new(
                Some(v_src),
                true,
            ))
        } else {
            create_capture(&opts.capture)
        };
        #[cfg(not(any(windows, target_os = "linux")))]
        let mut capture: Box<dyn CaptureSource> = create_capture(&opts.capture);

        if let Err(e) = capture.start(make_on_frame(pipeline.sender.clone(), monitor.clone())) {
            if use_proc_loopback {
                // 进程回环不可用（如旧版 Windows）：停止监听与压低，回退为设备回环采集
                if let Some(m) = monitor.take() {
                    m.stop();
                }
                #[cfg(windows)]
                if let Some(mut d) = ducker.take() {
                    d.stop();
                }
                #[cfg(target_os = "linux")]
                if let Some(mut r) = router.take() {
                    r.stop();
                }
                capture_label = describe_capture(&opts.capture);
                extra_note = Some(format!(
                    "进程回环采集不可用（{e}），已回退为系统回环采集：本机声音会比接收端提前约延迟 D"
                ));
                capture = create_capture(&opts.capture);
                if let Err(e2) = capture.start(make_on_frame(pipeline.sender.clone(), None)) {
                    pipeline.stop();
                    udp.stop();
                    if let Some(d) = &discovery {
                        d.stop();
                    }
                    return Err(format!("采集启动失败：{e2}"));
                }
            } else {
                pipeline.stop();
                udp.stop();
                if let Some(d) = &discovery {
                    d.stop();
                }
                return Err(format!("采集启动失败：{e}"));
            }
        }
        if let Some(extra) = extra_note {
            if message.is_empty() {
                message = extra;
            } else {
                message = format!("{message}；{extra}");
            }
            self.notice = Some(message.clone());
        }

        // 初始传输方式同步到 UDP 发送线程
        {
            let mode = session.lock().map(|s| s.transport_mode()).unwrap_or(TransportMode::Unicast);
            udp.set_audio_transport(mode);
        }

        // 控制线程：20ms tick + 每秒广播 BEACON
        let control_running = Arc::new(AtomicBool::new(true));
        let cr = Arc::clone(&control_running);
        let sess_ctrl = Arc::clone(&session);
        let udp_ctrl = Arc::clone(&udp);
        let disc_ctrl = discovery.clone();
        let beacon_ctrl = Arc::clone(&beacon);
        let local_ip = detect_local_ip();
        let control_thread = match thread::Builder::new()
            .name("source-control".into())
            .spawn(move || {
                let mut last_beacon_us: i64 = 0;
                while cr.load(Ordering::SeqCst) {
                    let now = now_us();
                    if let Ok(mut s) = sess_ctrl.lock() {
                        s.on_tick(now);
                    }
                    let mode = sess_ctrl
                        .lock()
                        .map(|s| s.transport_mode())
                        .unwrap_or(TransportMode::Unicast);
                    udp_ctrl.set_audio_transport(mode);
                    if let Some(d) = &disc_ctrl {
                        if now - last_beacon_us >= 1_000_000 {
                            last_beacon_us = now;
                            d.send_broadcast(&beacon_ctrl.build(now));
                        }
                    }
                    thread::sleep(Duration::from_millis(20));
                }
            }) {
            Ok(h) => h,
            Err(e) => {
                // 启动失败时按与正常停止相同的顺序释放全部资源（避免端口/线程残留）
                #[cfg(windows)]
                if let Some(mut d) = ducker.take() {
                    d.stop();
                }
                #[cfg(target_os = "linux")]
                if let Some(mut r) = router.take() {
                    r.stop();
                }
                if let Some(m) = monitor.take() {
                    m.stop();
                }
                capture.stop();
                pipeline.stop();
                udp.stop();
                if let Some(d) = &discovery {
                    d.stop();
                }
                return Err(format!("启动控制线程失败：{e}"));
            }
        };
        // 立即广播一次 BEACON，缩短接收端首次发现等待
        if let Some(d) = &discovery {
            d.send_broadcast(&beacon.build(now_us()));
        }

        self.source = Some(RunningSource {
            udp,
            session,
            pipeline,
            capture: Some(capture),
            discovery,
            control_running,
            control_thread: Some(control_thread),
            device_name: opts.device_name,
            quality: opts.quality,
            capture_label,
            local_ip,
            message,
            monitor,
            #[cfg(windows)]
            ducker,
            #[cfg(target_os = "linux")]
            router,
        });
        Ok(())
    }

    /// 启动接收端会话。
    pub fn start_receiver(&mut self, opts: ReceiverOptions) -> Result<(), String> {
        if self.multi_session {
            self.stop_receiver();
            self.stop_discovery();
        } else {
            self.stop_all();
        }
        self.notice = None;
        let mut message = String::new();
        // 绑定音频/控制端口：优先 57421，被占用时退化为临时端口
        let udp = match UdpPort::bind(opts.bind_port) {
            Ok(u) => u,
            Err(_) if opts.bind_port != 0 => {
                let u = UdpPort::bind(0).map_err(|e| format!("音频端口绑定失败：{e}"))?;
                message = format!("音频端口 {} 被占用，已改用临时端口 {}", opts.bind_port, u.local_port);
                u
            }
            Err(e) => return Err(format!("音频端口绑定失败：{e}")),
        };
        // 组播接口：优先按到源地址的实际路由出口
        let iface = local_ipv4_for_target(opts.source_addr).unwrap_or(Ipv4Addr::UNSPECIFIED);
        let device_id = crate::util::random_device_id();
        let local_port = udp.local_port;
        let udp_cb = Arc::clone(&udp);
        let udp_mc = Arc::clone(&udp);
        let session = Arc::new(Mutex::new(ReceiverSession::new(
            device_id,
            opts.source_addr,
            local_port,
            opts.preferred_delay_ms,
            move |data: &[u8], addr: SocketAddr| {
                udp_cb.send_to(data, addr);
            },
            move |join: bool, group: u32, port: u16| {
                if join {
                    let g = Ipv4Addr::from(group.to_be_bytes());
                    udp_mc.join_multicast(g, port, iface);
                } else {
                    udp_mc.leave_multicast();
                }
            },
        )));
        // 收包回调转交接收会话
        {
            let sess = Arc::clone(&session);
            udp.start(move |data, from| {
                if let Ok(mut s) = sess.lock() {
                    s.on_packet(data, from, now_us());
                }
            });
        }
        // 先启动播放线程，再让会话开始握手/收包
        let mut playback = match spawn_playback(Arc::clone(&session), opts.sink) {
            Ok(p) => p,
            Err(e) => {
                udp.stop();
                return Err(e);
            }
        };
        if let Ok(mut s) = session.lock() {
            s.start(now_us());
        }
        // 控制线程：20ms tick
        let control_running = Arc::new(AtomicBool::new(true));
        let cr = Arc::clone(&control_running);
        let sess_ctrl = Arc::clone(&session);
        let control_thread = thread::Builder::new()
            .name("receiver-control".into())
            .spawn(move || {
                while cr.load(Ordering::SeqCst) {
                    if let Ok(mut s) = sess_ctrl.lock() {
                        s.on_tick(now_us());
                    }
                    thread::sleep(Duration::from_millis(20));
                }
            })
            .map_err(|e| {
                playback.stop();
                format!("启动控制线程失败：{e}")
            })?;
        self.receiver = Some(RunningReceiver {
            udp,
            session,
            playback,
            control_running,
            control_thread: Some(control_thread),
            local_ip: detect_local_ip(),
            source_addr: opts.source_addr,
        });
        self.notice = if message.is_empty() { None } else { Some(message) };
        Ok(())
    }
}

/// 构造采集帧回调：送入编码管线，并在启用本机同步监听时同时送入本机延迟监听。
fn make_on_frame(
    sender: SourcePipelineSender,
    mon: Option<Arc<LocalMonitorHandle>>,
) -> FrameHandler {
    Box::new(move |frame| {
        sender.on_captured_frame(&frame);
        if let Some(m) = &mon {
            m.push_frame(&frame);
        }
    })
}

/// 采集源的中文描述（界面展示）。
pub fn describe_capture(cfg: &CaptureConfig) -> String {
    match cfg {
        CaptureConfig::Tone => "测试音源（440/660Hz）".to_string(),
        CaptureConfig::InputDevice { device_name } => match device_name {
            Some(n) => format!("输入/监听设备：{n}"),
            None => "默认输入/监听设备".to_string(),
        },
        #[cfg(windows)]
        CaptureConfig::SystemLoopback { device_index } => match device_index {
            Some(i) => format!("系统声音（输出设备 #{} 回环）", i + 1),
            None => "系统声音（默认输出设备回环）".to_string(),
        },
        #[cfg(target_os = "linux")]
        CaptureConfig::PulseLoopback { sink_name } => match sink_name {
            Some(n) => format!("系统声音（{n}）"),
            None => "系统声音（默认输出设备监听）".to_string(),
        },
    }
}
