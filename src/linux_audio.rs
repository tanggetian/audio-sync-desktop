//! Linux PulseAudio / PipeWire (`pipewire-pulse`) 音频后端：
//! - 动态链接系统 `libpulse.so.0`，同时兼容 PipeWire 与传统 PulseAudio；
//! - [PulseSink]：接收端低延迟播放与本机延迟监听输出（支持 ±0.1% 变速与精确输出延迟查询）；
//! - [PulseCaptureSource]：采集输出设备的 `.monitor` 源（系统声音）；
//! - [VirtualSinkRouter]：Linux 无损本机延迟同步——创建临时虚拟 Sink 接管系统默认输出与其他应用音频流，
//!   采集其 `.monitor`，同时将本机延迟监听绑定到原物理 Sink（`PA_STREAM_DONT_MOVE`）避免自激；
//!   异常退出时通过恢复文件在下次启动还原默认输出设备并卸载残留模块。

use std::collections::VecDeque;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::capture::{CaptureSource, CapturedFrame, FrameClock, FrameHandler, CAPTURE_FRAME_MS};
use crate::sink::{AudioSink, CHANNELS, SAMPLE_RATE};
use crate::timeline::StreamResampler;

pub const VIRTUAL_SINK_NAME: &str = "audio_sync_virtual";
const PROP_ROLE_KEY: &str = "audio-sync.role";
const PROP_ROLE_MONITOR: &str = "local-monitor";
const MAX_OUTPUT_LATENCY_US: u64 = 60_000;
const SINK_QUEUE_CAPACITY: usize = 8;
/// 20ms 48kHz 立体声 S16LE = 960 * 2 * 2 = 3840 字节。
const FRAME_BYTES: usize = 3840;

static SIGNAL_TERMINATE: AtomicBool = AtomicBool::new(false);

extern "C" fn on_posix_signal(_sig: c_int) {
    SIGNAL_TERMINATE.store(true, Ordering::SeqCst);
}

/// 注册 SIGINT / SIGTERM 信号处理，便于终端 Ctrl+C 或桌面关机时优雅退出并恢复虚拟 Sink。
pub fn install_signal_handlers() {
    extern "C" {
        fn signal(sig: c_int, handler: extern "C" fn(c_int)) -> usize;
    }
    unsafe {
        let _ = signal(2, on_posix_signal); // SIGINT
        let _ = signal(15, on_posix_signal); // SIGTERM
    }
}

/// 是否收到退出信号。
pub fn should_terminate() -> bool {
    SIGNAL_TERMINATE.load(Ordering::SeqCst)
}

// ---------- PulseAudio C ABI 绑定 ----------

#[allow(non_camel_case_types)]
mod ffi {
    use std::ffi::{c_char, c_int, c_void};

    pub const PA_CHANNELS_MAX: usize = 32;
    pub const PA_SAMPLE_S16LE: c_int = 3;
    pub const PA_CONTEXT_NOAUTOSPAWN: u32 = 0x0001;
    pub const PA_CONTEXT_READY: c_int = 4;
    pub const PA_CONTEXT_FAILED: c_int = 5;
    pub const PA_CONTEXT_TERMINATED: c_int = 6;
    pub const PA_STREAM_READY: c_int = 2;
    pub const PA_STREAM_FAILED: c_int = 3;
    pub const PA_STREAM_TERMINATED: c_int = 4;
    pub const PA_OPERATION_RUNNING: c_int = 0;
    pub const PA_INVALID_INDEX: u32 = u32::MAX;

    pub const PA_STREAM_INTERPOLATE_TIMING: u32 = 0x0002;
    pub const PA_STREAM_AUTO_TIMING_UPDATE: u32 = 0x0008;
    pub const PA_STREAM_DONT_MOVE: u32 = 0x0200;
    pub const PA_STREAM_ADJUST_LATENCY: u32 = 0x2000;
    pub const PA_SEEK_RELATIVE: c_int = 0;

    #[repr(C)]
    pub struct pa_threaded_mainloop {
        _private: [u8; 0],
    }
    #[repr(C)]
    pub struct pa_mainloop_api {
        _private: [u8; 0],
    }
    #[repr(C)]
    pub struct pa_context {
        _private: [u8; 0],
    }
    #[repr(C)]
    pub struct pa_stream {
        _private: [u8; 0],
    }
    #[repr(C)]
    pub struct pa_operation {
        _private: [u8; 0],
    }
    #[repr(C)]
    pub struct pa_proplist {
        _private: [u8; 0],
    }
    #[repr(C)]
    pub struct pa_spawn_api {
        _private: [u8; 0],
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct pa_sample_spec {
        pub format: c_int,
        pub rate: u32,
        pub channels: u8,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct pa_channel_map {
        pub channels: u8,
        pub map: [c_int; PA_CHANNELS_MAX],
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct pa_cvolume {
        pub channels: u8,
        pub values: [u32; PA_CHANNELS_MAX],
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct pa_buffer_attr {
        pub maxlength: u32,
        pub tlength: u32,
        pub prebuf: u32,
        pub minreq: u32,
        pub fragsize: u32,
    }

    #[repr(C)]
    pub struct pa_server_info {
        pub user_name: *const c_char,
        pub host_name: *const c_char,
        pub server_version: *const c_char,
        pub server_name: *const c_char,
        pub sample_spec: pa_sample_spec,
        pub default_sink_name: *const c_char,
        pub default_source_name: *const c_char,
        pub cookie: u32,
        pub channel_map: pa_channel_map,
    }

    #[repr(C)]
    pub struct pa_sink_info {
        pub name: *const c_char,
        pub index: u32,
        pub description: *const c_char,
        pub sample_spec: pa_sample_spec,
        pub channel_map: pa_channel_map,
        pub owner_module: u32,
        pub volume: pa_cvolume,
        pub mute: c_int,
        pub monitor_source: u32,
        pub monitor_source_name: *const c_char,
        pub latency: u64,
        pub driver: *const c_char,
        pub flags: c_int,
        pub proplist: *mut pa_proplist,
    }

    #[repr(C)]
    pub struct pa_sink_input_info {
        pub index: u32,
        pub name: *const c_char,
        pub owner_module: u32,
        pub client: u32,
        pub sink: u32,
        pub sample_spec: pa_sample_spec,
        pub channel_map: pa_channel_map,
        pub volume: pa_cvolume,
        pub buffer_usec: u64,
        pub sink_usec: u64,
        pub resample_method: *const c_char,
        pub driver: *const c_char,
        pub mute: c_int,
        pub proplist: *mut pa_proplist,
    }

    pub type PaContextNotifyCb = Option<unsafe extern "C" fn(*mut pa_context, *mut c_void)>;
    pub type PaContextSuccessCb = Option<unsafe extern "C" fn(*mut pa_context, c_int, *mut c_void)>;
    pub type PaContextIndexCb = Option<unsafe extern "C" fn(*mut pa_context, u32, *mut c_void)>;
    pub type PaSinkInfoCb =
        Option<unsafe extern "C" fn(*mut pa_context, *const pa_sink_info, c_int, *mut c_void)>;
    pub type PaServerInfoCb =
        Option<unsafe extern "C" fn(*mut pa_context, *const pa_server_info, *mut c_void)>;
    pub type PaSinkInputInfoCb =
        Option<unsafe extern "C" fn(*mut pa_context, *const pa_sink_input_info, c_int, *mut c_void)>;
    pub type PaStreamNotifyCb = Option<unsafe extern "C" fn(*mut pa_stream, *mut c_void)>;
    pub type PaStreamRequestCb = Option<unsafe extern "C" fn(*mut pa_stream, usize, *mut c_void)>;
    pub type PaFreeCb = Option<unsafe extern "C" fn(*mut c_void)>;

    extern "C" {
        pub fn pa_threaded_mainloop_new() -> *mut pa_threaded_mainloop;
        pub fn pa_threaded_mainloop_free(m: *mut pa_threaded_mainloop);
        pub fn pa_threaded_mainloop_start(m: *mut pa_threaded_mainloop) -> c_int;
        pub fn pa_threaded_mainloop_stop(m: *mut pa_threaded_mainloop);
        pub fn pa_threaded_mainloop_lock(m: *mut pa_threaded_mainloop);
        pub fn pa_threaded_mainloop_unlock(m: *mut pa_threaded_mainloop);
        pub fn pa_threaded_mainloop_wait(m: *mut pa_threaded_mainloop);
        pub fn pa_threaded_mainloop_signal(m: *mut pa_threaded_mainloop, wait_for_accept: c_int);
        pub fn pa_threaded_mainloop_get_api(m: *mut pa_threaded_mainloop) -> *mut pa_mainloop_api;

        pub fn pa_proplist_new() -> *mut pa_proplist;
        pub fn pa_proplist_free(p: *mut pa_proplist);
        pub fn pa_proplist_sets(p: *mut pa_proplist, key: *const c_char, value: *const c_char) -> c_int;
        pub fn pa_proplist_gets(p: *const pa_proplist, key: *const c_char) -> *const c_char;

        pub fn pa_context_new_with_proplist(
            mainloop: *mut pa_mainloop_api,
            name: *const c_char,
            proplist: *const pa_proplist,
        ) -> *mut pa_context;
        pub fn pa_context_unref(c: *mut pa_context);
        pub fn pa_context_set_state_callback(
            c: *mut pa_context,
            cb: PaContextNotifyCb,
            userdata: *mut c_void,
        );
        pub fn pa_context_errno(c: *const pa_context) -> c_int;
        pub fn pa_context_get_state(c: *const pa_context) -> c_int;
        pub fn pa_context_connect(
            c: *mut pa_context,
            server: *const c_char,
            flags: u32,
            api: *const pa_spawn_api,
        ) -> c_int;
        pub fn pa_context_disconnect(c: *mut pa_context);
        pub fn pa_context_set_default_sink(
            c: *mut pa_context,
            name: *const c_char,
            cb: PaContextSuccessCb,
            userdata: *mut c_void,
        ) -> *mut pa_operation;
        pub fn pa_context_get_sink_info_list(
            c: *mut pa_context,
            cb: PaSinkInfoCb,
            userdata: *mut c_void,
        ) -> *mut pa_operation;
        pub fn pa_context_get_server_info(
            c: *mut pa_context,
            cb: PaServerInfoCb,
            userdata: *mut c_void,
        ) -> *mut pa_operation;
        pub fn pa_context_load_module(
            c: *mut pa_context,
            name: *const c_char,
            argument: *const c_char,
            cb: PaContextIndexCb,
            userdata: *mut c_void,
        ) -> *mut pa_operation;
        pub fn pa_context_unload_module(
            c: *mut pa_context,
            idx: u32,
            cb: PaContextSuccessCb,
            userdata: *mut c_void,
        ) -> *mut pa_operation;
        pub fn pa_context_get_sink_input_info_list(
            c: *mut pa_context,
            cb: PaSinkInputInfoCb,
            userdata: *mut c_void,
        ) -> *mut pa_operation;
        pub fn pa_context_move_sink_input_by_index(
            c: *mut pa_context,
            idx: u32,
            sink_idx: u32,
            cb: PaContextSuccessCb,
            userdata: *mut c_void,
        ) -> *mut pa_operation;

        pub fn pa_operation_unref(o: *mut pa_operation);
        pub fn pa_operation_get_state(o: *const pa_operation) -> c_int;

        pub fn pa_stream_new_with_proplist(
            c: *mut pa_context,
            name: *const c_char,
            ss: *const pa_sample_spec,
            map: *const pa_channel_map,
            p: *mut pa_proplist,
        ) -> *mut pa_stream;
        pub fn pa_stream_unref(s: *mut pa_stream);
        pub fn pa_stream_get_state(s: *const pa_stream) -> c_int;
        pub fn pa_stream_set_state_callback(
            s: *mut pa_stream,
            cb: PaStreamNotifyCb,
            userdata: *mut c_void,
        );
        pub fn pa_stream_set_write_callback(
            s: *mut pa_stream,
            cb: PaStreamRequestCb,
            userdata: *mut c_void,
        );
        pub fn pa_stream_set_read_callback(
            s: *mut pa_stream,
            cb: PaStreamRequestCb,
            userdata: *mut c_void,
        );
        pub fn pa_stream_connect_playback(
            s: *mut pa_stream,
            dev: *const c_char,
            attr: *const pa_buffer_attr,
            flags: u32,
            volume: *const pa_cvolume,
            sync_stream: *mut pa_stream,
        ) -> c_int;
        pub fn pa_stream_connect_record(
            s: *mut pa_stream,
            dev: *const c_char,
            attr: *const pa_buffer_attr,
            flags: u32,
        ) -> c_int;
        pub fn pa_stream_disconnect(s: *mut pa_stream) -> c_int;
        pub fn pa_stream_write(
            p: *mut pa_stream,
            data: *const c_void,
            nbytes: usize,
            free_cb: PaFreeCb,
            offset: i64,
            seek: c_int,
        ) -> c_int;
        pub fn pa_stream_peek(
            p: *mut pa_stream,
            data: *mut *const c_void,
            nbytes: *mut usize,
        ) -> c_int;
        pub fn pa_stream_drop(p: *mut pa_stream) -> c_int;
        pub fn pa_stream_get_latency(
            s: *mut pa_stream,
            r_usec: *mut u64,
            negative: *mut c_int,
        ) -> c_int;

        pub fn pa_strerror(error: c_int) -> *const c_char;
    }
}

use ffi::*;

unsafe fn cstr_to_string(ptr: *const c_char) -> String {
    if ptr.is_null() {
        String::new()
    } else {
        CStr::from_ptr(ptr).to_string_lossy().into_owned()
    }
}

unsafe fn pa_err(ctx: *mut pa_context) -> String {
    if ctx.is_null() {
        return "PulseAudio 上下文为空".to_string();
    }
    let code = pa_context_errno(ctx);
    cstr_to_string(pa_strerror(code))
}

unsafe extern "C" fn ctx_state_cb(_c: *mut pa_context, userdata: *mut c_void) {
    let ml = userdata as *mut pa_threaded_mainloop;
    if !ml.is_null() {
        pa_threaded_mainloop_signal(ml, 0);
    }
}

/// 封装一个已连接至 `PA_CONTEXT_READY` 的 `pa_threaded_mainloop` + `pa_context`。
struct PaConn {
    ml: *mut pa_threaded_mainloop,
    ctx: *mut pa_context,
}

unsafe impl Send for PaConn {}

impl PaConn {
    fn connect() -> Result<Self, String> {
        unsafe {
            let ml = pa_threaded_mainloop_new();
            if ml.is_null() {
                return Err("创建 PulseAudio 主循环失败".to_string());
            }
            let api = pa_threaded_mainloop_get_api(ml);
            let props = pa_proplist_new();
            if !props.is_null() {
                let k1 = CString::new("application.name").unwrap();
                let v1 = CString::new("Audio Sync").unwrap();
                pa_proplist_sets(props, k1.as_ptr(), v1.as_ptr());
                let k2 = CString::new("application.id").unwrap();
                let v2 = CString::new("io.github.tanggetian.audiosync").unwrap();
                pa_proplist_sets(props, k2.as_ptr(), v2.as_ptr());
            }
            let app_name = CString::new("Audio Sync").unwrap();
            let ctx = pa_context_new_with_proplist(api, app_name.as_ptr(), props);
            if !props.is_null() {
                pa_proplist_free(props);
            }
            if ctx.is_null() {
                pa_threaded_mainloop_free(ml);
                return Err("创建 PulseAudio 上下文失败".to_string());
            }
            pa_context_set_state_callback(ctx, Some(ctx_state_cb), ml as *mut c_void);
            if pa_context_connect(ctx, null(), PA_CONTEXT_NOAUTOSPAWN, null()) < 0 {
                let err = pa_err(ctx);
                pa_context_set_state_callback(ctx, None, null_mut());
                pa_context_unref(ctx);
                pa_threaded_mainloop_free(ml);
                return Err(format!("连接 PulseAudio 失败：{err}"));
            }
            if pa_threaded_mainloop_start(ml) < 0 {
                pa_context_set_state_callback(ctx, None, null_mut());
                pa_context_disconnect(ctx);
                pa_context_unref(ctx);
                pa_threaded_mainloop_free(ml);
                return Err("启动 PulseAudio 主循环失败".to_string());
            }

            pa_threaded_mainloop_lock(ml);
            let mut ready = false;
            loop {
                let st = pa_context_get_state(ctx);
                if st == PA_CONTEXT_READY {
                    ready = true;
                    break;
                }
                if st == PA_CONTEXT_FAILED || st == PA_CONTEXT_TERMINATED {
                    break;
                }
                pa_threaded_mainloop_wait(ml);
            }
            let err = if ready { String::new() } else { pa_err(ctx) };
            pa_threaded_mainloop_unlock(ml);

            if !ready {
                let conn = Self { ml, ctx };
                drop(conn);
                return Err(format!("PulseAudio 服务未就绪：{err}"));
            }
            Ok(Self { ml, ctx })
        }
    }

    /// 在已加锁的上下文中等待异步 operation 完成。
    unsafe fn wait_op(&self, op: *mut pa_operation) -> Result<(), String> {
        if op.is_null() {
            return Err(pa_err(self.ctx));
        }
        while pa_operation_get_state(op) == PA_OPERATION_RUNNING {
            let st = pa_context_get_state(self.ctx);
            if st == PA_CONTEXT_FAILED || st == PA_CONTEXT_TERMINATED {
                break;
            }
            pa_threaded_mainloop_wait(self.ml);
        }
        pa_operation_unref(op);
        Ok(())
    }
}

impl Drop for PaConn {
    fn drop(&mut self) {
        unsafe {
            pa_threaded_mainloop_lock(self.ml);
            pa_context_set_state_callback(self.ctx, None, null_mut());
            pa_context_disconnect(self.ctx);
            pa_context_unref(self.ctx);
            pa_threaded_mainloop_unlock(self.ml);
            pa_threaded_mainloop_stop(self.ml);
            pa_threaded_mainloop_free(self.ml);
        }
    }
}

// ---------- 设备与服务器内省 ----------

/// PulseAudio / PipeWire 输出设备描述。
#[derive(Clone, Debug)]
pub struct PulseSinkDevice {
    pub name: String,
    pub description: String,
    pub monitor_source: String,
    pub index: u32,
    pub owner_module: u32,
}

impl PulseSinkDevice {
    /// 生成界面展示用名称；若存在重名设备则附加内部 `name` 消歧。
    pub fn display_label(&self, all: &[PulseSinkDevice]) -> String {
        let base = if self.description.trim().is_empty() {
            &self.name
        } else {
            &self.description
        };
        let dup = all
            .iter()
            .filter(|d| {
                let b = if d.description.trim().is_empty() {
                    &d.name
                } else {
                    &d.description
                };
                b == base
            })
            .count();
        if dup > 1 {
            format!("{base} ({})", self.name)
        } else {
            base.to_string()
        }
    }
}

/// 快速检测 PulseAudio / `pipewire-pulse` 是否可用。
pub fn is_available() -> bool {
    PaConn::connect().is_ok()
}

unsafe fn query_sinks(conn: &PaConn, include_virtual: bool) -> Result<Vec<PulseSinkDevice>, String> {
    struct State {
        ml: *mut pa_threaded_mainloop,
        list: Vec<PulseSinkDevice>,
        include_virtual: bool,
    }
    unsafe extern "C" fn cb(
        _c: *mut pa_context,
        info: *const pa_sink_info,
        eol: c_int,
        userdata: *mut c_void,
    ) {
        let st = &mut *(userdata as *mut State);
        if eol != 0 || info.is_null() {
            pa_threaded_mainloop_signal(st.ml, 0);
            return;
        }
        let name = cstr_to_string((*info).name);
        if !st.include_virtual && name == VIRTUAL_SINK_NAME {
            return;
        }
        let description = cstr_to_string((*info).description);
        let monitor_source = cstr_to_string((*info).monitor_source_name);
        st.list.push(PulseSinkDevice {
            name,
            description,
            monitor_source,
            index: (*info).index,
            owner_module: (*info).owner_module,
        });
    }

    let mut st = State {
        ml: conn.ml,
        list: Vec::new(),
        include_virtual,
    };
    pa_threaded_mainloop_lock(conn.ml);
    let op = pa_context_get_sink_info_list(conn.ctx, Some(cb), &mut st as *mut State as *mut c_void);
    let res = conn.wait_op(op);
    pa_threaded_mainloop_unlock(conn.ml);
    res?;
    Ok(st.list)
}

unsafe fn query_default_sink(conn: &PaConn) -> Result<String, String> {
    struct State {
        ml: *mut pa_threaded_mainloop,
        default_sink: String,
    }
    unsafe extern "C" fn cb(
        _c: *mut pa_context,
        info: *const pa_server_info,
        userdata: *mut c_void,
    ) {
        let st = &mut *(userdata as *mut State);
        if !info.is_null() {
            st.default_sink = cstr_to_string((*info).default_sink_name);
        }
        pa_threaded_mainloop_signal(st.ml, 0);
    }

    let mut st = State {
        ml: conn.ml,
        default_sink: String::new(),
    };
    pa_threaded_mainloop_lock(conn.ml);
    let op = pa_context_get_server_info(conn.ctx, Some(cb), &mut st as *mut State as *mut c_void);
    let res = conn.wait_op(op);
    pa_threaded_mainloop_unlock(conn.ml);
    res?;
    Ok(st.default_sink)
}

/// 枚举所有物理输出设备（自动过滤临时虚拟同步设备）。
pub fn list_sinks() -> Result<Vec<PulseSinkDevice>, String> {
    let conn = PaConn::connect()?;
    unsafe { query_sinks(&conn, false) }
}

/// 解析用户选择的展示名称或内部名，返回对应设备（`None` 时返回默认物理输出设备）。
pub fn resolve_sink_name(label_or_name: Option<&str>) -> Result<PulseSinkDevice, String> {
    let conn = PaConn::connect()?;
    let sinks = unsafe { query_sinks(&conn, false)? };
    if sinks.is_empty() {
        return Err("没有可用的 PulseAudio/PipeWire 输出设备".to_string());
    }
    if let Some(target) = label_or_name.filter(|s| !s.trim().is_empty()) {
        if let Some(d) = sinks
            .iter()
            .find(|d| d.name == target || d.display_label(&sinks) == target || d.description == target)
        {
            return Ok(d.clone());
        }
        return Err(format!("找不到输出设备：{target}"));
    }
    let def = unsafe { query_default_sink(&conn).unwrap_or_default() };
    if let Some(d) = sinks.iter().find(|d| d.name == def) {
        return Ok(d.clone());
    }
    Ok(sinks[0].clone())
}

// ---------- PulseSink（输出端） ----------

struct PulseSinkShared {
    queue: Mutex<VecDeque<(Vec<i16>, f32)>>,
    reset_requested: AtomicBool,
    latency_us: AtomicU64,
    dropped: AtomicU64,
    running: AtomicBool,
    error: Mutex<Option<String>>,
    resampler: Mutex<StreamResampler>,
    cur: Mutex<(Vec<i16>, usize)>,
}

/// PulseAudio / PipeWire 输出端实现（支持 ±0.1% 变速、精确输出延迟与 `PA_STREAM_DONT_MOVE`）。
pub struct PulseSink {
    conn: PaConn,
    stream: *mut pa_stream,
    shared: Arc<PulseSinkShared>,
    cb_ctx: *mut PulseSinkCbCtx,
}

unsafe impl Send for PulseSink {}

struct PulseSinkCbCtx {
    ml: *mut pa_threaded_mainloop,
    shared: Arc<PulseSinkShared>,
}

unsafe extern "C" fn sink_stream_state_cb(s: *mut pa_stream, userdata: *mut c_void) {
    let ctx = &*(userdata as *const PulseSinkCbCtx);
    let st = pa_stream_get_state(s);
    if st == PA_STREAM_FAILED || st == PA_STREAM_TERMINATED {
        ctx.shared.running.store(false, Ordering::Relaxed);
    }
    pa_threaded_mainloop_signal(ctx.ml, 0);
}

unsafe extern "C" fn sink_write_cb(s: *mut pa_stream, nbytes: usize, userdata: *mut c_void) {
    let ctx = &*(userdata as *const PulseSinkCbCtx);
    let shared = &ctx.shared;
    if !shared.running.load(Ordering::Relaxed) || nbytes < 4 {
        return;
    }

    let mut lat_usec: u64 = 0;
    let mut neg: c_int = 0;
    if pa_stream_get_latency(s, &mut lat_usec, &mut neg) == 0 && neg == 0 {
        shared
            .latency_us
            .store(lat_usec.min(MAX_OUTPUT_LATENCY_US), Ordering::Relaxed);
    }

    let frames_needed = nbytes / 4;
    let mut out = vec![0i16; frames_needed * 2];
    let mut filled_samples = 0usize;
    let total_samples = out.len();

    let mut cur_guard = shared.cur.lock().unwrap();
    let mut resampler = shared.resampler.lock().unwrap();

    while filled_samples < total_samples {
        let (ref cur_pcm, ref mut cur_pos) = *cur_guard;
        if *cur_pos < cur_pcm.len() {
            let take = (total_samples - filled_samples).min(cur_pcm.len() - *cur_pos);
            out[filled_samples..filled_samples + take]
                .copy_from_slice(&cur_pcm[*cur_pos..*cur_pos + take]);
            *cur_pos += take;
            filled_samples += take;
            continue;
        }
        let next = shared.queue.lock().unwrap().pop_front();
        match next {
            Some((pcm, rate)) => {
                if shared.reset_requested.swap(false, Ordering::Relaxed) {
                    resampler.reset();
                }
                let processed = if (rate - 1.0).abs() < 1e-7 {
                    resampler.reset();
                    pcm
                } else {
                    resampler.process(&pcm, rate)
                };
                *cur_guard = (processed, 0);
            }
            None => break,
        }
    }
    drop(resampler);
    drop(cur_guard);

    let byte_len = out.len() * 2;
    let rc = pa_stream_write(
        s,
        out.as_ptr() as *const c_void,
        byte_len,
        None,
        0,
        PA_SEEK_RELATIVE,
    );
    if rc < 0 {
        shared.running.store(false, Ordering::Relaxed);
        if let Ok(mut g) = shared.error.lock() {
            *g = Some("PulseAudio 写入音频流失败".to_string());
        }
    }
}

impl PulseSink {
    pub fn open(device: Option<&str>, for_local_monitor: bool) -> Result<Self, String> {
        let target_name = if for_local_monitor {
            let name = device
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| "本机延迟监听必须指定物理输出设备".to_string())?;
            Some(name.to_string())
        } else if let Some(label) = device.filter(|s| !s.trim().is_empty()) {
            Some(resolve_sink_name(Some(label))?.name)
        } else {
            None
        };

        let conn = PaConn::connect()?;
        let shared = Arc::new(PulseSinkShared {
            queue: Mutex::new(VecDeque::with_capacity(SINK_QUEUE_CAPACITY)),
            reset_requested: AtomicBool::new(false),
            latency_us: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            running: AtomicBool::new(true),
            error: Mutex::new(None),
            resampler: Mutex::new(StreamResampler::new(CHANNELS)),
            cur: Mutex::new((Vec::new(), 0)),
        });

        let cb_ctx = Box::into_raw(Box::new(PulseSinkCbCtx {
            ml: conn.ml,
            shared: Arc::clone(&shared),
        }));

        unsafe {
            let props = pa_proplist_new();
            if !props.is_null() {
                let k1 = CString::new("application.id").unwrap();
                let v1 = CString::new("io.github.tanggetian.audiosync").unwrap();
                pa_proplist_sets(props, k1.as_ptr(), v1.as_ptr());
                if for_local_monitor {
                    let kr = CString::new(PROP_ROLE_KEY).unwrap();
                    let vr = CString::new(PROP_ROLE_MONITOR).unwrap();
                    pa_proplist_sets(props, kr.as_ptr(), vr.as_ptr());
                }
            }
            let ss = pa_sample_spec {
                format: PA_SAMPLE_S16LE,
                rate: SAMPLE_RATE,
                channels: CHANNELS as u8,
            };
            let stream_name = CString::new(if for_local_monitor {
                "Audio Sync Local Monitor"
            } else {
                "Audio Sync Playback"
            })
            .unwrap();

            pa_threaded_mainloop_lock(conn.ml);
            let stream =
                pa_stream_new_with_proplist(conn.ctx, stream_name.as_ptr(), &ss, null(), props);
            if !props.is_null() {
                pa_proplist_free(props);
            }
            if stream.is_null() {
                let err = pa_err(conn.ctx);
                pa_threaded_mainloop_unlock(conn.ml);
                drop(Box::from_raw(cb_ctx));
                return Err(format!("创建 PulseAudio 播放流失败：{err}"));
            }

            pa_stream_set_state_callback(stream, Some(sink_stream_state_cb), cb_ctx as *mut c_void);
            pa_stream_set_write_callback(stream, Some(sink_write_cb), cb_ctx as *mut c_void);

            let attr = pa_buffer_attr {
                maxlength: u32::MAX,
                tlength: (FRAME_BYTES * 2) as u32,
                prebuf: FRAME_BYTES as u32,
                minreq: (FRAME_BYTES / 2) as u32,
                fragsize: u32::MAX,
            };
            let mut flags =
                PA_STREAM_ADJUST_LATENCY | PA_STREAM_INTERPOLATE_TIMING | PA_STREAM_AUTO_TIMING_UPDATE;
            if for_local_monitor {
                flags |= PA_STREAM_DONT_MOVE;
            }
            let dev_c = target_name.as_deref().map(|s| CString::new(s).unwrap());
            let dev_ptr = dev_c.as_ref().map(|c| c.as_ptr()).unwrap_or(null());
            if pa_stream_connect_playback(stream, dev_ptr, &attr, flags, null(), null_mut()) < 0 {
                let err = pa_err(conn.ctx);
                pa_stream_set_state_callback(stream, None, null_mut());
                pa_stream_set_write_callback(stream, None, null_mut());
                pa_stream_unref(stream);
                pa_threaded_mainloop_unlock(conn.ml);
                drop(Box::from_raw(cb_ctx));
                return Err(format!("连接 PulseAudio 播放流失败：{err}"));
            }

            let mut ready = false;
            loop {
                let st = pa_stream_get_state(stream);
                if st == PA_STREAM_READY {
                    ready = true;
                    break;
                }
                if st == PA_STREAM_FAILED || st == PA_STREAM_TERMINATED {
                    break;
                }
                pa_threaded_mainloop_wait(conn.ml);
            }
            let err = if ready { String::new() } else { pa_err(conn.ctx) };
            pa_threaded_mainloop_unlock(conn.ml);

            if !ready {
                let sink = Self {
                    conn,
                    stream,
                    shared,
                    cb_ctx,
                };
                drop(sink);
                return Err(format!("PulseAudio 播放流未就绪：{err}"));
            }

            Ok(Self {
                conn,
                stream,
                shared,
                cb_ctx,
            })
        }
    }
}

impl AudioSink for PulseSink {
    fn submit(&mut self, pcm: &[i16], rate: f32) -> bool {
        let mut q = self.shared.queue.lock().unwrap();
        let mut accepted = true;
        if q.len() >= SINK_QUEUE_CAPACITY {
            q.pop_front();
            self.shared.dropped.fetch_add(1, Ordering::Relaxed);
            accepted = false;
        }
        q.push_back((pcm.to_vec(), rate));
        accepted
    }

    fn queue_depth(&self) -> usize {
        self.shared.queue.lock().unwrap().len()
    }

    fn output_latency_us(&self) -> i64 {
        self.shared.latency_us.load(Ordering::Relaxed) as i64
    }

    fn clear_pending(&mut self) {
        self.shared.queue.lock().unwrap().clear();
        if let Ok(mut cur) = self.shared.cur.lock() {
            cur.0.clear();
            cur.1 = 0;
        }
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

impl Drop for PulseSink {
    fn drop(&mut self) {
        self.shared.running.store(false, Ordering::Relaxed);
        unsafe {
            pa_threaded_mainloop_lock(self.conn.ml);
            if !self.stream.is_null() {
                pa_stream_set_state_callback(self.stream, None, null_mut());
                pa_stream_set_write_callback(self.stream, None, null_mut());
                pa_stream_disconnect(self.stream);
                pa_stream_unref(self.stream);
                self.stream = null_mut();
            }
            pa_threaded_mainloop_unlock(self.conn.ml);
            if !self.cb_ctx.is_null() {
                drop(Box::from_raw(self.cb_ctx));
                self.cb_ctx = null_mut();
            }
        }
    }
}

// ---------- PulseCaptureSource（采集端） ----------

struct CaptureCbCtx {
    ml: *mut pa_threaded_mainloop,
    on_frame: FrameHandler,
    clock: FrameClock,
    accum: Vec<u8>,
}

unsafe extern "C" fn capture_state_cb(_s: *mut pa_stream, userdata: *mut c_void) {
    let ctx = &*(userdata as *const CaptureCbCtx);
    pa_threaded_mainloop_signal(ctx.ml, 0);
}

unsafe extern "C" fn capture_read_cb(s: *mut pa_stream, _nbytes: usize, userdata: *mut c_void) {
    let ctx = &mut *(userdata as *mut CaptureCbCtx);
    loop {
        let mut data_ptr: *const c_void = null();
        let mut len: usize = 0;
        if pa_stream_peek(s, &mut data_ptr, &mut len) < 0 {
            break;
        }
        if data_ptr.is_null() && len == 0 {
            break;
        }
        if data_ptr.is_null() && len > 0 {
            // 空洞：填充静音并必须调用 pa_stream_drop
            ctx.accum.resize(ctx.accum.len() + len, 0);
            pa_stream_drop(s);
            continue;
        }
        let slice = std::slice::from_raw_parts(data_ptr as *const u8, len);
        ctx.accum.extend_from_slice(slice);
        pa_stream_drop(s);
    }

    while ctx.accum.len() >= FRAME_BYTES {
        let mut pcm = Vec::with_capacity(FRAME_BYTES / 2);
        for chunk in ctx.accum[..FRAME_BYTES].chunks_exact(2) {
            pcm.push(i16::from_le_bytes([chunk[0], chunk[1]]));
        }
        ctx.accum.drain(0..FRAME_BYTES);
        let ts = ctx.clock.next();
        (ctx.on_frame)(CapturedFrame {
            data: pcm,
            capture_ts_us: ts,
        });
    }
}

/// PulseAudio / PipeWire `.monitor` 系统声音采集源。
pub struct PulseCaptureSource {
    target: Option<String>,
    direct_monitor_source: bool,
    conn: Option<PaConn>,
    stream: *mut pa_stream,
    cb_ctx: *mut CaptureCbCtx,
}

unsafe impl Send for PulseCaptureSource {}

impl PulseCaptureSource {
    pub fn new(target: Option<String>, direct_monitor_source: bool) -> Self {
        Self {
            target,
            direct_monitor_source,
            conn: None,
            stream: null_mut(),
            cb_ctx: null_mut(),
        }
    }
}

impl CaptureSource for PulseCaptureSource {
    fn start(&mut self, on_frame: FrameHandler) -> Result<(), String> {
        self.stop();
        let monitor_source = if self.direct_monitor_source {
            self.target
                .clone()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| "未指定虚拟监听源".to_string())?
        } else {
            let dev = resolve_sink_name(self.target.as_deref())?;
            if dev.monitor_source.is_empty() {
                format!("{}.monitor", dev.name)
            } else {
                dev.monitor_source
            }
        };

        let conn = PaConn::connect()?;
        let cb_ctx = Box::into_raw(Box::new(CaptureCbCtx {
            ml: conn.ml,
            on_frame,
            clock: FrameClock::new(CAPTURE_FRAME_MS as i64),
            accum: Vec::with_capacity(FRAME_BYTES * 2),
        }));

        unsafe {
            let ss = pa_sample_spec {
                format: PA_SAMPLE_S16LE,
                rate: SAMPLE_RATE,
                channels: CHANNELS as u8,
            };
            let stream_name = CString::new("Audio Sync Capture").unwrap();
            pa_threaded_mainloop_lock(conn.ml);
            let stream =
                pa_stream_new_with_proplist(conn.ctx, stream_name.as_ptr(), &ss, null(), null_mut());
            if stream.is_null() {
                let err = pa_err(conn.ctx);
                pa_threaded_mainloop_unlock(conn.ml);
                drop(Box::from_raw(cb_ctx));
                return Err(format!("创建 PulseAudio 采集流失败：{err}"));
            }
            pa_stream_set_state_callback(stream, Some(capture_state_cb), cb_ctx as *mut c_void);
            pa_stream_set_read_callback(stream, Some(capture_read_cb), cb_ctx as *mut c_void);

            let attr = pa_buffer_attr {
                maxlength: u32::MAX,
                tlength: u32::MAX,
                prebuf: u32::MAX,
                minreq: u32::MAX,
                fragsize: FRAME_BYTES as u32,
            };
            let src_c = CString::new(monitor_source.as_str()).unwrap();
            if pa_stream_connect_record(stream, src_c.as_ptr(), &attr, PA_STREAM_ADJUST_LATENCY) < 0 {
                let err = pa_err(conn.ctx);
                pa_stream_set_state_callback(stream, None, null_mut());
                pa_stream_set_read_callback(stream, None, null_mut());
                pa_stream_unref(stream);
                pa_threaded_mainloop_unlock(conn.ml);
                drop(Box::from_raw(cb_ctx));
                return Err(format!("连接 PulseAudio 监听源失败：{err}"));
            }

            let mut ready = false;
            loop {
                let st = pa_stream_get_state(stream);
                if st == PA_STREAM_READY {
                    ready = true;
                    break;
                }
                if st == PA_STREAM_FAILED || st == PA_STREAM_TERMINATED {
                    break;
                }
                pa_threaded_mainloop_wait(conn.ml);
            }
            let err = if ready { String::new() } else { pa_err(conn.ctx) };
            pa_threaded_mainloop_unlock(conn.ml);

            if !ready {
                self.conn = Some(conn);
                self.stream = stream;
                self.cb_ctx = cb_ctx;
                self.stop();
                return Err(format!("PulseAudio 采集流未就绪：{err}"));
            }

            self.conn = Some(conn);
            self.stream = stream;
            self.cb_ctx = cb_ctx;
            Ok(())
        }
    }

    fn stop(&mut self) {
        if let Some(conn) = self.conn.take() {
            unsafe {
                pa_threaded_mainloop_lock(conn.ml);
                if !self.stream.is_null() {
                    pa_stream_set_state_callback(self.stream, None, null_mut());
                    pa_stream_set_read_callback(self.stream, None, null_mut());
                    pa_stream_disconnect(self.stream);
                    pa_stream_unref(self.stream);
                    self.stream = null_mut();
                }
                pa_threaded_mainloop_unlock(conn.ml);
                drop(conn);
                if !self.cb_ctx.is_null() {
                    drop(Box::from_raw(self.cb_ctx));
                    self.cb_ctx = null_mut();
                }
            }
        }
    }
}

impl Drop for PulseCaptureSource {
    fn drop(&mut self) {
        self.stop();
    }
}

// ---------- VirtualSinkRouter（无损本机延迟同步 + 崩溃恢复） ----------

fn recovery_path() -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    dir.join("audio-sync-pulse-recovery.txt")
}

fn parse_recovery(text: &str) -> Option<(u32, String)> {
    let mut module_index = None;
    let mut orig_sink = None;
    for line in text.lines() {
        if let Some((k, v)) = line.split_once('=') {
            match k.trim() {
                "module_index" => module_index = v.trim().parse::<u32>().ok(),
                "orig_sink" => {
                    let s = v.trim();
                    if !s.is_empty() {
                        orig_sink = Some(s.to_string());
                    }
                }
                _ => {}
            }
        }
    }
    Some((module_index.unwrap_or(PA_INVALID_INDEX), orig_sink?))
}

fn format_recovery(module_index: u32, orig_sink: &str) -> String {
    format!("module_index={module_index}\norig_sink={orig_sink}\n")
}

struct SinkInputEntry {
    index: u32,
    sink: u32,
    is_local_monitor: bool,
}

unsafe fn query_sink_inputs(conn: &PaConn) -> Result<Vec<SinkInputEntry>, String> {
    struct State {
        ml: *mut pa_threaded_mainloop,
        list: Vec<SinkInputEntry>,
        role_key: CString,
    }
    unsafe extern "C" fn cb(
        _c: *mut pa_context,
        info: *const pa_sink_input_info,
        eol: c_int,
        userdata: *mut c_void,
    ) {
        let st = &mut *(userdata as *mut State);
        if eol != 0 || info.is_null() {
            pa_threaded_mainloop_signal(st.ml, 0);
            return;
        }
        let mut is_local_monitor = false;
        if !(*info).proplist.is_null() {
            let val = pa_proplist_gets((*info).proplist, st.role_key.as_ptr());
            if !val.is_null() && cstr_to_string(val) == PROP_ROLE_MONITOR {
                is_local_monitor = true;
            }
        }
        st.list.push(SinkInputEntry {
            index: (*info).index,
            sink: (*info).sink,
            is_local_monitor,
        });
    }

    let mut st = State {
        ml: conn.ml,
        list: Vec::new(),
        role_key: CString::new(PROP_ROLE_KEY).unwrap(),
    };
    pa_threaded_mainloop_lock(conn.ml);
    let op =
        pa_context_get_sink_input_info_list(conn.ctx, Some(cb), &mut st as *mut State as *mut c_void);
    let res = conn.wait_op(op);
    pa_threaded_mainloop_unlock(conn.ml);
    res?;
    Ok(st.list)
}

unsafe fn move_sink_input(conn: &PaConn, input_idx: u32, sink_idx: u32) {
    unsafe extern "C" fn cb(_c: *mut pa_context, _ok: c_int, userdata: *mut c_void) {
        let ml = userdata as *mut pa_threaded_mainloop;
        pa_threaded_mainloop_signal(ml, 0);
    }
    pa_threaded_mainloop_lock(conn.ml);
    let op = pa_context_move_sink_input_by_index(
        conn.ctx,
        input_idx,
        sink_idx,
        Some(cb),
        conn.ml as *mut c_void,
    );
    let _ = conn.wait_op(op);
    pa_threaded_mainloop_unlock(conn.ml);
}

unsafe fn set_default_sink(conn: &PaConn, sink_name: &str) -> Result<(), String> {
    struct State {
        ml: *mut pa_threaded_mainloop,
        ok: bool,
    }
    unsafe extern "C" fn cb(_c: *mut pa_context, ok: c_int, userdata: *mut c_void) {
        let st = &mut *(userdata as *mut State);
        st.ok = ok != 0;
        pa_threaded_mainloop_signal(st.ml, 0);
    }
    let name_c = CString::new(sink_name).unwrap();
    let mut st = State {
        ml: conn.ml,
        ok: false,
    };
    pa_threaded_mainloop_lock(conn.ml);
    let op = pa_context_set_default_sink(
        conn.ctx,
        name_c.as_ptr(),
        Some(cb),
        &mut st as *mut State as *mut c_void,
    );
    let res = conn.wait_op(op);
    pa_threaded_mainloop_unlock(conn.ml);
    res?;
    if st.ok {
        Ok(())
    } else {
        Err(format!("设置默认输出设备失败：{sink_name}"))
    }
}

unsafe fn load_null_sink_module(conn: &PaConn) -> Result<u32, String> {
    struct State {
        ml: *mut pa_threaded_mainloop,
        idx: u32,
    }
    unsafe extern "C" fn cb(_c: *mut pa_context, idx: u32, userdata: *mut c_void) {
        let st = &mut *(userdata as *mut State);
        st.idx = idx;
        pa_threaded_mainloop_signal(st.ml, 0);
    }
    let name_c = CString::new("module-null-sink").unwrap();
    let args_c = CString::new(format!(
        "sink_name={VIRTUAL_SINK_NAME} sink_properties=device.description=\"Audio\\ Sync\\ (virtual\\ sync)\" rate=48000 channels=2 channel_map=front-left,front-right"
    ))
    .unwrap();
    let mut st = State {
        ml: conn.ml,
        idx: PA_INVALID_INDEX,
    };
    pa_threaded_mainloop_lock(conn.ml);
    let op = pa_context_load_module(
        conn.ctx,
        name_c.as_ptr(),
        args_c.as_ptr(),
        Some(cb),
        &mut st as *mut State as *mut c_void,
    );
    let res = conn.wait_op(op);
    pa_threaded_mainloop_unlock(conn.ml);
    res?;
    if st.idx == PA_INVALID_INDEX {
        Err("加载虚拟同步设备 module-null-sink 失败".to_string())
    } else {
        Ok(st.idx)
    }
}

unsafe fn unload_module(conn: &PaConn, idx: u32) {
    if idx == PA_INVALID_INDEX {
        return;
    }
    unsafe extern "C" fn cb(_c: *mut pa_context, _ok: c_int, userdata: *mut c_void) {
        let ml = userdata as *mut pa_threaded_mainloop;
        pa_threaded_mainloop_signal(ml, 0);
    }
    pa_threaded_mainloop_lock(conn.ml);
    let op = pa_context_unload_module(conn.ctx, idx, Some(cb), conn.ml as *mut c_void);
    let _ = conn.wait_op(op);
    pa_threaded_mainloop_unlock(conn.ml);
}

/// 恢复上次异常退出遗留的虚拟 Sink 与默认输出设备。
pub fn recover_pending() {
    let rec_path = recovery_path();
    let parsed = std::fs::read_to_string(&rec_path)
        .ok()
        .and_then(|t| parse_recovery(&t));

    let Ok(conn) = PaConn::connect() else {
        return;
    };
    unsafe {
        let Ok(all_sinks) = query_sinks(&conn, true) else {
            return;
        };
        let virt = all_sinks.iter().find(|s| s.name == VIRTUAL_SINK_NAME);
        if virt.is_none() && parsed.is_none() {
            return;
        }
        let phys_sinks: Vec<&PulseSinkDevice> = all_sinks
            .iter()
            .filter(|s| s.name != VIRTUAL_SINK_NAME)
            .collect();
        let target_phys = parsed
            .as_ref()
            .and_then(|(_, orig)| phys_sinks.iter().find(|s| s.name == *orig).copied())
            .or_else(|| phys_sinks.first().copied());

        if let (Some(v), Some(phys)) = (virt, target_phys) {
            if let Ok(inputs) = query_sink_inputs(&conn) {
                for inp in inputs {
                    if inp.sink == v.index {
                        move_sink_input(&conn, inp.index, phys.index);
                    }
                }
            }
        }
        if let Some(phys) = target_phys {
            if query_default_sink(&conn).ok().as_deref() == Some(VIRTUAL_SINK_NAME) {
                let _ = set_default_sink(&conn, &phys.name);
            }
        }
        if let Some(v) = virt {
            unload_module(&conn, v.owner_module);
        }
        if let Some((mod_idx, _)) = parsed {
            if virt.map(|v| v.owner_module) != Some(mod_idx) {
                unload_module(&conn, mod_idx);
            }
        }
    }
    let _ = std::fs::remove_file(rec_path);
}

/// 阶段 1：已创建虚拟 Sink，等待 `LocalMonitor` 绑定到原物理 Sink 后再切换路由。
pub struct PreparedVirtualSink {
    pub orig_sink_name: String,
    pub orig_sink_index: u32,
    pub virt_sink_index: u32,
    pub virtual_monitor_source: String,
    module_index: u32,
}

/// 阶段 2：正在运行的虚拟 Sink 路由器；停止或 Drop 时恢复默认输出设备与音频流。
pub struct VirtualSinkRouter {
    orig_sink_name: String,
    orig_sink_index: u32,
    virt_sink_index: u32,
    module_index: u32,
    stop: Arc<AtomicBool>,
    routed_count: Arc<AtomicUsize>,
    thread: Option<JoinHandle<()>>,
}

impl VirtualSinkRouter {
    pub fn prepare(preferred_sink: Option<&str>) -> Result<PreparedVirtualSink, String> {
        recover_pending();
        let orig = resolve_sink_name(preferred_sink)?;
        let conn = PaConn::connect()?;
        let module_index = unsafe { load_null_sink_module(&conn)? };
        let sinks = unsafe { query_sinks(&conn, true)? };
        let Some(virt) = sinks.into_iter().find(|s| s.name == VIRTUAL_SINK_NAME) else {
            unsafe { unload_module(&conn, module_index) };
            return Err("虚拟同步设备创建后未就绪".to_string());
        };
        let _ = std::fs::write(recovery_path(), format_recovery(module_index, &orig.name));
        let virtual_monitor_source = if virt.monitor_source.is_empty() {
            format!("{VIRTUAL_SINK_NAME}.monitor")
        } else {
            virt.monitor_source
        };
        Ok(PreparedVirtualSink {
            orig_sink_name: orig.name,
            orig_sink_index: orig.index,
            virt_sink_index: virt.index,
            virtual_monitor_source,
            module_index,
        })
    }

    pub fn routed_count(&self) -> usize {
        self.routed_count.load(Ordering::Relaxed)
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
        if let Ok(conn) = PaConn::connect() {
            unsafe {
                if let Ok(inputs) = query_sink_inputs(&conn) {
                    for inp in inputs {
                        if inp.sink == self.virt_sink_index {
                            move_sink_input(&conn, inp.index, self.orig_sink_index);
                        }
                    }
                }
                let _ = set_default_sink(&conn, &self.orig_sink_name);
                unload_module(&conn, self.module_index);
            }
        }
        let _ = std::fs::remove_file(recovery_path());
        self.routed_count.store(0, Ordering::Relaxed);
    }
}

impl PreparedVirtualSink {
    pub fn activate(self) -> Result<VirtualSinkRouter, String> {
        let conn = PaConn::connect()?;
        if let Err(e) = unsafe { set_default_sink(&conn, VIRTUAL_SINK_NAME) } {
            unsafe { unload_module(&conn, self.module_index) };
            let _ = std::fs::remove_file(recovery_path());
            return Err(e);
        }

        let stop = Arc::new(AtomicBool::new(false));
        let routed_count = Arc::new(AtomicUsize::new(0));
        let sweep_once = |c: &PaConn, virt_idx: u32, cnt: &AtomicUsize| unsafe {
            if let Ok(inputs) = query_sink_inputs(c) {
                let mut routed = 0usize;
                for inp in inputs {
                    if inp.is_local_monitor {
                        continue;
                    }
                    if inp.sink != virt_idx {
                        move_sink_input(c, inp.index, virt_idx);
                    }
                    routed += 1;
                }
                cnt.store(routed, Ordering::Relaxed);
            }
        };
        sweep_once(&conn, self.virt_sink_index, &routed_count);

        let stop_t = Arc::clone(&stop);
        let cnt_t = Arc::clone(&routed_count);
        let virt_idx = self.virt_sink_index;
        let thread = thread::Builder::new()
            .name("virtual-sink-router".into())
            .spawn(move || {
                let Ok(c) = PaConn::connect() else {
                    return;
                };
                while !stop_t.load(Ordering::SeqCst) {
                    for _ in 0..3 {
                        if stop_t.load(Ordering::SeqCst) {
                            return;
                        }
                        thread::sleep(Duration::from_millis(100));
                    }
                    if stop_t.load(Ordering::SeqCst) {
                        return;
                    }
                    sweep_once(&c, virt_idx, &cnt_t);
                }
            })
            .ok();

        Ok(VirtualSinkRouter {
            orig_sink_name: self.orig_sink_name,
            orig_sink_index: self.orig_sink_index,
            virt_sink_index: self.virt_sink_index,
            module_index: self.module_index,
            stop,
            routed_count,
            thread,
        })
    }

    /// 启动失败时清理已加载的虚拟 Sink。
    pub fn abort(self) {
        if let Ok(conn) = PaConn::connect() {
            unsafe { unload_module(&conn, self.module_index) };
        }
        let _ = std::fs::remove_file(recovery_path());
    }
}

impl Drop for VirtualSinkRouter {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_roundtrip_works() {
        let s = format_recovery(42, "alsa_output.pci-0000_00_1f.3.analog-stereo");
        let parsed = parse_recovery(&s);
        assert_eq!(
            parsed,
            Some((42, "alsa_output.pci-0000_00_1f.3.analog-stereo".to_string()))
        );
        assert_eq!(parse_recovery("invalid"), None);
    }

    #[test]
    fn duplicate_sink_description_disambiguates() {
        let devs = vec![
            PulseSinkDevice {
                name: "alsa_output.usb-1".into(),
                description: "USB Audio".into(),
                monitor_source: "alsa_output.usb-1.monitor".into(),
                index: 1,
                owner_module: 10,
            },
            PulseSinkDevice {
                name: "alsa_output.usb-2".into(),
                description: "USB Audio".into(),
                monitor_source: "alsa_output.usb-2.monitor".into(),
                index: 2,
                owner_module: 11,
            },
        ];
        assert_eq!(devs[0].display_label(&devs), "USB Audio (alsa_output.usb-1)");
        assert_eq!(devs[1].display_label(&devs), "USB Audio (alsa_output.usb-2)");
    }
}
