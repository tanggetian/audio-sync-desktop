//! UDP 传输层：音频/控制端口（对应 Android `transport/UdpPort.kt`）与发现端口
//! （对应 `transport/DiscoveryPort.kt`、`transport/DiscoveryManager.kt`）。
//!
//! - UdpPort：单收包线程 + 单 fanout 发送线程（队列 64 帧，满丢最旧）；send_to/send_multicast 同步发送；
//!   组播通过 join_multicast_v4/leave_multicast_v4 加入/离开，TTL=1；
//! - DiscoverySocket / DiscoveryService：57430 端口收发 PROBE/BEACON，列表为空时每 2s 广播一次 PROBE，
//!   列表 3s 过期，最多 16 项。

use std::collections::VecDeque;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use socket2::{Domain, Protocol, SockAddr, Socket, Type};

use crate::clock::now_us;
use crate::discovery::{decode_beacon_payload, DiscoveredSource, DiscoveredSourceList};
use crate::protocol::{Packet, PacketType, DISCOVERY_PORT, INVALID_PEER_ID, BROADCAST_ID};
use crate::quality::TransportMode;

/// 单个 UDP 数据报最大字节数（收发缓冲按此尺寸分配）。
pub const MAX_DATAGRAM: usize = 2048;
/// socket 收发缓冲区大小（吸收无损 5ms 档高包率、组播突发与系统调度抖动）。
const BUFFER_SIZE: usize = 1024 * 1024;
/// fanout 队列容量（帧）；满时丢最旧。
const FANOUT_QUEUE_CAPACITY: usize = 64;

type TargetsProvider = Arc<dyn Fn() -> Vec<SocketAddr> + Send + Sync>;
type PacketHandler = Arc<dyn Fn(&[u8], SocketAddr) + Send + Sync>;

struct PortState {
    running: AtomicBool,
    queue: Mutex<VecDeque<Vec<u8>>>,
    queue_cv: Condvar,
    targets: Mutex<Option<TargetsProvider>>,
    multicast: Mutex<Option<(Ipv4Addr, u16)>>,
    audio_transport: AtomicU8,
    joined: Mutex<Option<(Ipv4Addr, u16, Ipv4Addr)>>,
    dropped_frames: AtomicU64,
    fanout_frames_sent: AtomicU64,
    received_packets: AtomicU64,
    send_errors: AtomicU64,
}

/// 音频/控制 UDP 端口。
pub struct UdpPort {
    udp: Arc<UdpSocket>,
    pub local_port: u16,
    state: Arc<PortState>,
    recv_thread: Mutex<Option<JoinHandle<()>>>,
    send_thread: Mutex<Option<JoinHandle<()>>>,
}

impl UdpPort {
    /// 绑定端口（0 表示由系统分配临时端口），设置地址复用、广播、TTL=1 与缓冲区大小。
    pub fn bind(bind_port: u16) -> io::Result<Arc<Self>> {
        let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
        let _ = socket.set_reuse_address(true);
        let _ = socket.set_broadcast(true);
        let _ = socket.set_recv_buffer_size(BUFFER_SIZE);
        let _ = socket.set_send_buffer_size(BUFFER_SIZE);
        let _ = socket.set_multicast_ttl_v4(1);
        let _ = socket.set_multicast_loop_v4(true);
        let addr = SocketAddr::from(([0, 0, 0, 0], bind_port));
        socket.bind(&SockAddr::from(addr))?;
        let local_port = socket
            .local_addr()
            .ok()
            .and_then(|a| a.as_socket())
            .map(|a| a.port())
            .unwrap_or(bind_port);
        let udp: UdpSocket = socket.into();
        udp.set_read_timeout(Some(Duration::from_millis(100)))?;
        Ok(Arc::new(Self {
            udp: Arc::new(udp),
            local_port,
            state: Arc::new(PortState {
                running: AtomicBool::new(false),
                queue: Mutex::new(VecDeque::with_capacity(FANOUT_QUEUE_CAPACITY)),
                queue_cv: Condvar::new(),
                targets: Mutex::new(None),
                multicast: Mutex::new(None),
                audio_transport: AtomicU8::new(TransportMode::Unicast.ordinal()),
                joined: Mutex::new(None),
                dropped_frames: AtomicU64::new(0),
                fanout_frames_sent: AtomicU64::new(0),
                received_packets: AtomicU64::new(0),
                send_errors: AtomicU64::new(0),
            }),
            recv_thread: Mutex::new(None),
            send_thread: Mutex::new(None),
        }))
    }

    /// 启动收包线程与 fanout 发送线程。on_packet 在收包线程执行。
    pub fn start(self: &Arc<Self>, on_packet: impl Fn(&[u8], SocketAddr) + Send + Sync + 'static) {
        if self.state.running.swap(true, Ordering::SeqCst) {
            return;
        }
        let handler: PacketHandler = Arc::new(on_packet);
        // 收包线程
        {
            let udp = Arc::clone(&self.udp);
            let state = Arc::clone(&self.state);
            let handler = Arc::clone(&handler);
            let h = thread::Builder::new()
                .name(format!("udp-recv-{}", self.local_port))
                .spawn(move || {
                    #[cfg(windows)]
                    crate::win_timing::set_current_thread_highest();
                    #[cfg(target_os = "linux")]
                    crate::linux_timing::set_current_thread_highest();
                    let mut buf = [0u8; MAX_DATAGRAM];
                    while state.running.load(Ordering::SeqCst) {
                        match udp.recv_from(&mut buf) {
                            Ok((n, from)) => {
                                state.received_packets.fetch_add(1, Ordering::Relaxed);
                                handler(&buf[..n], from);
                            }
                            Err(e) => {
                                let kind = e.kind();
                                if kind == io::ErrorKind::WouldBlock || kind == io::ErrorKind::TimedOut {
                                    continue;
                                }
                                if !state.running.load(Ordering::SeqCst) {
                                    break;
                                }
                                // 单次收包错误（如 ICMP 端口不可达导致的连接拒绝）不终止循环
                                thread::sleep(Duration::from_millis(2));
                            }
                        }
                    }
                })
                .ok();
            *self.recv_thread.lock().unwrap() = h;
        }
        // fanout 发送线程
        {
            let udp = Arc::clone(&self.udp);
            let state = Arc::clone(&self.state);
            let h = thread::Builder::new()
                .name(format!("udp-send-{}", self.local_port))
                .spawn(move || {
                    #[cfg(windows)]
                    crate::win_timing::set_current_thread_highest();
                    #[cfg(target_os = "linux")]
                    crate::linux_timing::set_current_thread_highest();
                    loop {
                    let packet = {
                        let mut q = state.queue.lock().unwrap();
                        if q.is_empty() {
                            let (guard, _) = state
                                .queue_cv
                                .wait_timeout(q, Duration::from_millis(20))
                                .unwrap();
                            q = guard;
                        }
                        if !state.running.load(Ordering::SeqCst) {
                            break;
                        }
                        q.pop_front()
                    };
                    let Some(packet) = packet else { continue };
                    // 每帧发送前取目标快照；没有任何活跃接收端时该帧直接丢弃
                    let targets: Vec<SocketAddr> = {
                        let guard = state.targets.lock().unwrap();
                        match guard.as_ref() {
                            Some(f) => f(),
                            None => Vec::new(),
                        }
                    };
                    if targets.is_empty() {
                        continue;
                    }
                    let mode = state.audio_transport.load(Ordering::SeqCst);
                    let group = *state.multicast.lock().unwrap();
                    if mode == TransportMode::Multicast.ordinal() {
                        if let Some((g, p)) = group {
                            let target = SocketAddr::new(IpAddr::V4(g), p);
                            if udp.send_to(&packet, target).is_ok() {
                                state.fanout_frames_sent.fetch_add(1, Ordering::Relaxed);
                            } else {
                                state.send_errors.fetch_add(1, Ordering::Relaxed);
                            }
                            continue;
                        }
                    }
                    let mut sent_any = false;
                    for target in targets {
                        match udp.send_to(&packet, target) {
                            Ok(_) => sent_any = true,
                            Err(_) => {
                                state.send_errors.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                    }
                    if sent_any {
                        state.fanout_frames_sent.fetch_add(1, Ordering::Relaxed);
                    }
                    }
                })
                .ok();
            *self.send_thread.lock().unwrap() = h;
        }
    }

    /// 设置 fanout 目标地址提供者（发送线程每帧发送前调用）。
    pub fn set_targets_provider(&self, provider: impl Fn() -> Vec<SocketAddr> + Send + Sync + 'static) {
        *self.state.targets.lock().unwrap() = Some(Arc::new(provider));
    }

    /// 设置组播发送目标（探测包/组播音频使用）。
    pub fn set_multicast_address(&self, group: Ipv4Addr, port: u16) {
        *self.state.multicast.lock().unwrap() = Some((group, port));
    }

    pub fn clear_multicast_address(&self) {
        *self.state.multicast.lock().unwrap() = None;
    }

    /// 切换音频 fanout 发送模式。
    pub fn set_audio_transport(&self, mode: TransportMode) -> bool {
        if !self.state.running.load(Ordering::SeqCst) {
            return false;
        }
        self.state.audio_transport.store(mode.ordinal(), Ordering::SeqCst);
        true
    }

    /// 同步向当前组播目标发送一个数据报（探测包/组播音频）。
    pub fn send_multicast(&self, data: &[u8]) -> bool {
        let group = *self.state.multicast.lock().unwrap();
        let Some((g, p)) = group else { return false };
        if data.is_empty() || data.len() > MAX_DATAGRAM {
            return false;
        }
        match self.udp.send_to(data, SocketAddr::new(IpAddr::V4(g), p)) {
            Ok(_) => true,
            Err(_) => {
                self.state.send_errors.fetch_add(1, Ordering::Relaxed);
                false
            }
        }
    }

    /// 加入组播组（接收端调用）；interface 为用于加入的本机 IPv4 地址（0.0.0.0 表示默认接口）。
    pub fn join_multicast(&self, group: Ipv4Addr, port: u16, interface: Ipv4Addr) -> bool {
        if port == 0 {
            return false;
        }
        {
            let joined = self.state.joined.lock().unwrap();
            if let Some((g, p, _)) = *joined {
                if g == group && p == port {
                    return true;
                }
            }
        }
        self.leave_multicast();
        match self.udp.join_multicast_v4(&group, &interface) {
            Ok(_) => {
                *self.state.joined.lock().unwrap() = Some((group, port, interface));
                true
            }
            Err(_) => false,
        }
    }

    /// 退出当前已加入的组播组（可重复调用）。
    pub fn leave_multicast(&self) {
        let joined = self.state.joined.lock().unwrap().take();
        if let Some((g, _p, iface)) = joined {
            let _ = self.udp.leave_multicast_v4(&g, &iface);
        }
    }

    /// 同步发送（控制包/单播回复）。
    pub fn send_to(&self, data: &[u8], target: SocketAddr) -> bool {
        if data.is_empty() || data.len() > MAX_DATAGRAM {
            return false;
        }
        match self.udp.send_to(data, target) {
            Ok(_) => true,
            Err(_) => {
                self.state.send_errors.fetch_add(1, Ordering::Relaxed);
                false
            }
        }
    }

    /// 入队广播帧；队列满丢最旧并计 dropped_frames。返回是否入队成功。
    pub fn enqueue_fanout(&self, data: &[u8]) -> bool {
        if !self.state.running.load(Ordering::SeqCst) || data.is_empty() || data.len() > MAX_DATAGRAM {
            return false;
        }
        let mut q = self.state.queue.lock().unwrap();
        if q.len() >= FANOUT_QUEUE_CAPACITY {
            q.pop_front();
            self.state.dropped_frames.fetch_add(1, Ordering::Relaxed);
        }
        q.push_back(data.to_vec());
        self.state.queue_cv.notify_one();
        true
    }

    pub fn dropped_frames(&self) -> u64 {
        self.state.dropped_frames.load(Ordering::Relaxed)
    }

    pub fn fanout_frames_sent(&self) -> u64 {
        self.state.fanout_frames_sent.load(Ordering::Relaxed)
    }

    pub fn received_packets(&self) -> u64 {
        self.state.received_packets.load(Ordering::Relaxed)
    }

    pub fn send_errors(&self) -> u64 {
        self.state.send_errors.load(Ordering::Relaxed)
    }

    /// 停止收发线程并离开组播组。
    pub fn stop(&self) {
        self.state.running.store(false, Ordering::SeqCst);
        self.state.queue_cv.notify_all();
        // 断开 targets provider 对会话的引用：发送端会话回调持有 UdpPort，形成引用环时
        // 停止后 socket 不会关闭，导致重启会话无法重新绑定音频端口（Windows 上 SO_REUSEADDR 还会静默成功）。
        self.state.targets.lock().unwrap().take();
        *self.state.multicast.lock().unwrap() = None;
        self.leave_multicast();
        if let Some(h) = self.recv_thread.lock().unwrap().take() {
            let _ = h.join();
        }
        if let Some(h) = self.send_thread.lock().unwrap().take() {
            let _ = h.join();
        }
        self.state.queue.lock().unwrap().clear();
    }
}

/// 把 IPv4 主机序 u32 组地址格式化为 "a.b.c.d"。
pub fn format_multicast_group(group: u32) -> String {
    let b = group.to_be_bytes();
    format!("{}.{}.{}.{}", b[0], b[1], b[2], b[3])
}

/// 通过 UDP connect 技巧探测到目标地址的本机出口 IPv4；失败返回 None。
pub fn local_ipv4_for_target(target: SocketAddr) -> Option<Ipv4Addr> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect(target).ok()?;
    match sock.local_addr().ok()?.ip() {
        IpAddr::V4(v4) => Some(v4),
        IpAddr::V6(_) => None,
    }
}

/// 探测本机局域网 IPv4（优先默认路由出口），失败回退 127.0.0.1。
pub fn detect_local_ip() -> String {
    let probes: [&str; 3] = ["10.255.255.255:1", "192.168.1.1:1", "8.8.8.8:80"];
    for p in probes {
        if let Ok(addr) = p.parse::<SocketAddr>() {
            if let Some(ip) = local_ipv4_for_target(addr) {
                if !ip.is_loopback() && !ip.is_unspecified() {
                    return ip.to_string();
                }
            }
        }
    }
    "127.0.0.1".to_string()
}

/// 发现端口（默认 57430）：收发 BEACON/PROBE 广播。
pub struct DiscoverySocket {
    udp: Arc<UdpSocket>,
    pub local_port: u16,
    running: Arc<AtomicBool>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl DiscoverySocket {
    pub fn bind(bind_port: u16) -> io::Result<Arc<Self>> {
        let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
        let _ = socket.set_reuse_address(true);
        let _ = socket.set_broadcast(true);
        let _ = socket.set_recv_buffer_size(64 * 1024);
        let _ = socket.set_send_buffer_size(64 * 1024);
        socket.bind(&SockAddr::from(SocketAddr::from(([0, 0, 0, 0], bind_port))))?;
        let local_port = socket
            .local_addr()
            .ok()
            .and_then(|a| a.as_socket())
            .map(|a| a.port())
            .unwrap_or(bind_port);
        let udp: UdpSocket = socket.into();
        udp.set_read_timeout(Some(Duration::from_millis(100)))?;
        Ok(Arc::new(Self {
            udp: Arc::new(udp),
            local_port,
            running: Arc::new(AtomicBool::new(false)),
            thread: Mutex::new(None),
        }))
    }

    pub fn start(self: &Arc<Self>, on_packet: impl Fn(&[u8], SocketAddr) + Send + Sync + 'static) {
        if self.running.swap(true, Ordering::SeqCst) {
            return;
        }
        let udp = Arc::clone(&self.udp);
        let running = Arc::clone(&self.running);
        let handler: PacketHandler = Arc::new(on_packet);
        let h = thread::Builder::new()
            .name("discovery-recv".into())
            .spawn(move || {
                let mut buf = [0u8; MAX_DATAGRAM];
                while running.load(Ordering::SeqCst) {
                    match udp.recv_from(&mut buf) {
                        Ok((n, from)) => handler(&buf[..n], from),
                        Err(e) => {
                            let k = e.kind();
                            if k == io::ErrorKind::WouldBlock || k == io::ErrorKind::TimedOut {
                                continue;
                            }
                            if !running.load(Ordering::SeqCst) {
                                break;
                            }
                            thread::sleep(Duration::from_millis(5));
                        }
                    }
                }
            })
            .ok();
        *self.thread.lock().unwrap() = h;
    }

    /// 同步向单个目标发送数据报。
    pub fn send_to(&self, data: &[u8], target: SocketAddr) -> bool {
        if data.is_empty() || data.len() > MAX_DATAGRAM {
            return false;
        }
        self.udp.send_to(data, target).is_ok()
    }

    /// 广播数据报到 255.255.255.255 与按本机 IP 推测的 /24 定向广播地址，返回成功目标数。
    pub fn send_broadcast(&self, data: &[u8]) -> usize {
        if data.is_empty() || data.len() > MAX_DATAGRAM {
            return 0;
        }
        let port = if self.local_port > 0 {
            self.local_port
        } else {
            DISCOVERY_PORT
        };
        let mut targets: Vec<Ipv4Addr> = vec![Ipv4Addr::new(255, 255, 255, 255)];
        if let Ok(ip) = detect_local_ip().parse::<Ipv4Addr>() {
            if !ip.is_loopback() {
                let o = ip.octets();
                let directed = Ipv4Addr::new(o[0], o[1], o[2], 255);
                if !targets.contains(&directed) {
                    targets.push(directed);
                }
            }
        }
        let mut ok = 0;
        for t in targets {
            if self.udp.send_to(data, SocketAddr::new(IpAddr::V4(t), port)).is_ok() {
                ok += 1;
            }
        }
        ok
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
        if let Some(h) = self.thread.lock().unwrap().take() {
            let _ = h.join();
        }
    }
}

/// 接收端自动发现管理：监听 BEACON、列表为空时每 2s 广播 PROBE、3s 过期。
pub struct DiscoveryService {
    socket: Arc<DiscoverySocket>,
    list: Arc<Mutex<DiscoveredSourceList>>,
    running: Arc<AtomicBool>,
    ticker: Mutex<Option<JoinHandle<()>>>,
}

impl DiscoveryService {
    const PROBE_INTERVAL_US: i64 = 2_000_000;
    const TICK_MS: u64 = 200;

    /// 绑定发现端口（57430）并启动收包与 ticker 线程；失败返回 Err（调用方提示可手动输入地址）。
    pub fn start(bind_port: u16) -> io::Result<Self> {
        let socket = DiscoverySocket::bind(bind_port)?;
        let list = Arc::new(Mutex::new(DiscoveredSourceList::new()));
        let running = Arc::new(AtomicBool::new(true));
        // 收包回调：校验 BEACON 后按来源 IP 更新发现列表
        {
            let list = Arc::clone(&list);
            let running_rx = Arc::clone(&running);
            socket.start(move |data, from| {
                if !running_rx.load(Ordering::SeqCst) {
                    return;
                }
                let Some(pkt) = Packet::decode(data) else { return };
                if pkt.ptype != PacketType::Beacon {
                    return;
                }
                let Some(payload) = decode_beacon_payload(&pkt.payload) else { return };
                let name = if payload.name.trim().is_empty() {
                    "源设备".to_string()
                } else {
                    payload.name
                };
                let source = DiscoveredSource {
                    name,
                    host: from.ip().to_string(),
                    audio_port: payload.audio_port,
                    session_id: pkt.session_id,
                    last_seen_us: now_us(),
                };
                if let Ok(mut guard) = list.lock() {
                    guard.upsert(source);
                }
            });
        }
        // ticker 线程：按需广播 PROBE 并淘汰过期源
        let ticker = {
            let socket = Arc::clone(&socket);
            let list = Arc::clone(&list);
            let running = Arc::clone(&running);
            thread::Builder::new()
                .name("discovery-ticker".into())
                .spawn(move || {
                    let mut last_probe_us = i64::MIN / 2;
                    let mut probe_seq: u32 = 0;
                    while running.load(Ordering::SeqCst) {
                        let now = now_us();
                        let is_empty = list.lock().map(|g| g.snapshot().is_empty()).unwrap_or(true);
                        if is_empty && now - last_probe_us >= Self::PROBE_INTERVAL_US {
                            last_probe_us = now;
                            let pkt = Packet::control(
                                PacketType::Probe,
                                0,
                                INVALID_PEER_ID,
                                BROADCAST_ID,
                                probe_seq,
                                now,
                                Vec::new(),
                            );
                            probe_seq = probe_seq.wrapping_add(1);
                            socket.send_broadcast(&pkt.encode());
                        }
                        if let Ok(mut guard) = list.lock() {
                            guard.expire(now);
                        }
                        thread::sleep(Duration::from_millis(Self::TICK_MS));
                    }
                })
                .ok()
        };
        Ok(Self {
            socket,
            list,
            running,
            ticker: Mutex::new(ticker),
        })
    }

    pub fn snapshot(&self) -> Vec<DiscoveredSource> {
        self.list.lock().map(|g| g.snapshot()).unwrap_or_default()
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
        self.socket.stop();
        if let Some(h) = self.ticker.lock().unwrap().take() {
            let _ = h.join();
        }
    }
}

/// 把 SocketAddr 统一为 IPv4 表示（用于展示）。
pub fn format_host_port(addr: &SocketAddr) -> String {
    match addr {
        SocketAddr::V4(v4) => format!("{}:{}", v4.ip(), v4.port()),
        SocketAddr::V6(v6) => format!("[{}]:{}", v6.ip(), v6.port()),
    }
}

/// 判断一个 IPv6 地址是否为 IPv4 映射地址（保留给跨平台解析辅助）。
#[allow(dead_code)]
pub fn ipv6_is_v4_mapped(ip: &Ipv6Addr) -> bool {
    ip.segments()[0..5] == [0, 0, 0, 0, 0] && ip.segments()[5] == 0xffff
}
