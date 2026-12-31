//! 界面多语言支持（简体中文 / English，默认简体中文）。
//!
//! 界面静态文案使用 [`tr`]；引擎返回的中文状态与错误文本通过 [`localize_text`] /
//! [`capture_label`] / [`transport_text`] 在展示层翻译为英文，核心会话与协议保持语言无关。

use crate::quality::{AudioQuality, TransportPolicy};
use crate::receiver_session::ReceiverState;

/// 界面语言。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    /// 简体中文（默认）
    Zh,
    /// English
    En,
}

impl Default for Lang {
    fn default() -> Self {
        Lang::Zh
    }
}

impl Lang {
    pub const ALL: [Lang; 2] = [Lang::Zh, Lang::En];

    /// 语言切换按钮上的显示文字（各语言使用自身名称）。
    pub fn label(self) -> &'static str {
        match self {
            Lang::Zh => "中文",
            Lang::En => "English",
        }
    }
}

/// 静态文案二选一：根据当前语言返回中文或英文。
pub fn tr(lang: Lang, zh: &'static str, en: &'static str) -> &'static str {
    match lang {
        Lang::Zh => zh,
        Lang::En => en,
    }
}

/// 音质档位名称。
pub fn quality_name(lang: Lang, q: AudioQuality) -> &'static str {
    match q {
        AudioQuality::Lossless => tr(lang, "无损", "Lossless"),
        AudioQuality::High => tr(lang, "高", "High"),
        AudioQuality::Standard => tr(lang, "标准", "Standard"),
        AudioQuality::Low => tr(lang, "省流", "Low"),
    }
}

/// 传输策略名称。
pub fn policy_name(lang: Lang, p: TransportPolicy) -> &'static str {
    match p {
        TransportPolicy::Auto => tr(lang, "自动", "Auto"),
        TransportPolicy::Multicast => tr(lang, "组播", "Multicast"),
        TransportPolicy::Unicast => tr(lang, "单播", "Unicast"),
    }
}

/// 接收端状态名称。
pub fn receiver_state(lang: Lang, state: ReceiverState) -> &'static str {
    match state {
        ReceiverState::Connecting => tr(lang, "连接中", "Connecting"),
        ReceiverState::Connected => tr(lang, "已连接 · 同步中", "Connected · Synced"),
        ReceiverState::Reconnecting => tr(lang, "重连中", "Reconnecting"),
    }
}

/// 传输方式文本（引擎返回中文，如「组播 239.255.x.y」「单播（自动探测中）」等）。
pub fn transport_text(lang: Lang, raw: &str) -> String {
    if lang == Lang::Zh {
        return raw.to_string();
    }
    if let Some(rest) = raw.strip_prefix("组播 ") {
        return format!("Multicast {rest}");
    }
    match raw {
        "单播（自动探测中）" => "Unicast (probing)".to_string(),
        "单播（自动回退）" => "Unicast (fallback)".to_string(),
        "单播" => "Unicast".to_string(),
        _ => raw.to_string(),
    }
}

/// 采集源描述（引擎返回中文；包含本机同步监听后缀时一并翻译）。
pub fn capture_label(lang: Lang, raw: &str) -> String {
    if lang == Lang::Zh {
        return raw.to_string();
    }
    if let Some((base, rest)) = raw.split_once("（本机同步监听中，原声已压低 ") {
        if let Some(count) = rest.strip_suffix(" 个应用）") {
            return format!(
                "{} (local sync monitoring, {} app(s) ducked)",
                capture_base_en(base),
                count
            );
        }
    }
    // Linux 无损接管后缀（虚拟同步回环）
    if let Some((base, rest)) = raw.split_once("（本机同步监听中，无损接管 ") {
        if let Some(count) = rest.strip_suffix(" 个应用）") {
            return format!(
                "{} (local sync monitoring, {} app(s) routed)",
                capture_base_en(base),
                count
            );
        }
    }
    capture_base_en(raw)
}

fn capture_base_en(s: &str) -> String {
    match s {
        "测试音源（440/660Hz）" => "Test tone (440/660Hz)".to_string(),
        "默认输入/监听设备" => "Default input/monitor device".to_string(),
        "系统声音（默认输出设备回环）" => "System audio (default output device loopback)".to_string(),
        "系统声音（进程回环）" => "System audio (process loopback)".to_string(),
        "系统声音（虚拟同步回环）" => "System audio (virtual sync loopback)".to_string(),
        "系统声音（默认输出设备监听）" => {
            "System audio (default output device monitor)".to_string()
        }
        _ => {
            if let Some(rest) = s.strip_prefix("输入/监听设备：") {
                return format!("Input/monitor device: {rest}");
            }
            if let Some(rest) = s.strip_prefix("系统声音（输出设备 #") {
                if let Some(num) = rest.strip_suffix(" 回环）") {
                    return format!("System audio (output device #{num} loopback)");
                }
            }
            // Linux 指定输出设备监听：系统声音（设备名）
            if let Some(rest) = s.strip_prefix("系统声音（") {
                if let Some(name) = rest.strip_suffix("）") {
                    return format!("System audio ({name})");
                }
            }
            // 其他设备名/文案保持原样
            localize_text(Lang::En, s)
        }
    }
}

/// 输出/回环设备名（「输出设备 #N（…）」等编号前缀本地化）。
pub fn device_label(lang: Lang, raw: &str) -> String {
    if lang == Lang::Zh {
        return raw.to_string();
    }
    if let Some(rest) = raw.strip_prefix("输出设备 #") {
        return format!("Output device #{rest}");
    }
    localize_text(lang, raw)
}

/// 将引擎/底层返回的中文提示或错误文本本地化；未知文本原样返回。
pub fn localize_text(lang: Lang, text: &str) -> String {
    if lang == Lang::Zh || text.is_empty() {
        return text.to_string();
    }
    text.split('；')
        .map(translate_segment)
        .collect::<Vec<_>>()
        .join("; ")
}

fn translate_segment(seg: &str) -> String {
    let s = seg.trim();
    // 常见完整匹配
    match s {
        "会话状态异常" => return "Session state error".to_string(),
        "本机监听输出初始化超时" => return "Local monitor output initialization timed out".to_string(),
        "音频输出初始化超时" => return "Audio output initialization timed out".to_string(),
        "音频输出已停止" => return "Audio output stopped".to_string(),
        "没有可用的输入/监听设备" => return "No input/monitor device available".to_string(),
        "启动 WASAPI 回环采集超时" => return "WASAPI loopback capture start timed out".to_string(),
        "设备混音格式为空" => return "Device mix format is empty".to_string(),
        "设备混音格式无效" => return "Device mix format is invalid".to_string(),
        "进程回环激活超时" => return "Process loopback activation timed out".to_string(),
        "激活结果为空" => return "Activation result is empty".to_string(),
        "启动进程回环采集超时" => return "Process loopback capture start timed out".to_string(),
        // Linux PulseAudio / PipeWire 后端错误
        "PulseAudio 上下文为空" => return "PulseAudio context is null".to_string(),
        "创建 PulseAudio 主循环失败" => return "Failed to create PulseAudio main loop".to_string(),
        "创建 PulseAudio 上下文失败" => return "Failed to create PulseAudio context".to_string(),
        "启动 PulseAudio 主循环失败" => return "Failed to start PulseAudio main loop".to_string(),
        "没有可用的 PulseAudio/PipeWire 输出设备" => {
            return "No PulseAudio/PipeWire output device available".to_string()
        }
        "PulseAudio 写入音频流失败" => return "Failed to write to PulseAudio stream".to_string(),
        "本机延迟监听必须指定物理输出设备" => {
            return "Local delayed monitor requires a physical output device".to_string()
        }
        "未指定虚拟监听源" => return "Virtual monitor source not specified".to_string(),
        "加载虚拟同步设备 module-null-sink 失败" => {
            return "Failed to load virtual sync device (module-null-sink)".to_string()
        }
        "虚拟同步设备创建后未就绪" => {
            return "Virtual sync device is not ready after creation".to_string()
        }
        "Opus 编码输入不足 20ms" => return "Opus encoder input is shorter than 20ms".to_string(),
        "会话压低线程启动超时" => return "Session ducker thread start timed out".to_string(),
        "没有可用的音频输出设备" => return "No audio output device available".to_string(),
        "电脑" => return "Computer".to_string(),
        "源地址无效：请输入 IPv4 地址（如 192.168.1.5）或 IPv4:端口" => {
            return "Invalid source address: enter an IPv4 address (e.g. 192.168.1.5) or IPv4:port"
                .to_string()
        }
        "源地址无效：仅支持 IPv4" => return "Invalid source address: IPv4 only".to_string(),
        _ => {}
    }

    // 端口回退（发送端）：端口 P 绑定失败（E），已改用临时端口 Q（接收端请使用自动发现或输入 本机IP:Q）
    if let Some(rest) = s.strip_prefix("端口 ") {
        if let Some((port, tail)) = rest.split_once(" 绑定失败（") {
            if let Some((err, tail2)) = tail.split_once("），已改用临时端口 ") {
                if let Some((tmp, _)) = tail2.split_once("（接收端请使用自动发现或输入 本机IP:") {
                    return format!(
                        "Failed to bind port {port} ({err}); using temporary port {tmp} instead (receiver can use auto-discovery or enter IP:{tmp})"
                    );
                }
            }
        }
    }
    // 接收端端口占用
    if let Some(rest) = s.strip_prefix("音频端口 ") {
        if let Some((port, tail)) = rest.split_once(" 被占用，已改用临时端口 ") {
            return format!("Audio port {port} is in use; using temporary port {tail} instead");
        }
    }
    // 发现端口绑定失败
    if let Some(rest) = s.strip_prefix("发现端口 ") {
        if let Some((port, tail)) = rest.split_once(" 绑定失败（") {
            if tail.ends_with("），可手动输入源地址连接") {
                let err = tail.trim_end_matches("），可手动输入源地址连接");
                return format!(
                    "Discovery port {port} bind failed ({err}); enter the source address manually"
                );
            }
            if tail.ends_with("），自动发现不可用（不影响手动连接）") {
                let err = tail.trim_end_matches("），自动发现不可用（不影响手动连接）");
                return format!(
                    "Discovery port {port} bind failed ({err}); auto-discovery unavailable (manual connection still works)"
                );
            }
        }
    }
    // 本机同步回退提示（Linux 虚拟同步设备启动失败，回退为直接监听）
    if let Some(rest) = s.strip_prefix("本机同步监听不可用（") {
        if let Some(err) = rest.strip_suffix("），已回退为直接监听：本机声音会比接收端提前约延迟 D") {
            return format!(
                "Local sync playback unavailable ({}); fell back to direct monitoring: this device's audio will be ahead of receivers by about delay D",
                translate_segment(err)
            );
        }
    }
    // 本机同步回退提示
    if let Some(rest) = s.strip_prefix("本机同步监听不可用（压低原声失败：") {
        if let Some(err) = rest.strip_suffix("），本机声音会比接收端提前约延迟 D") {
            return format!(
                "Local sync playback unavailable (failed to lower other apps' volume: {err}); this PC's audio will be ahead of receivers by about delay D"
            );
        }
    }
    if let Some(rest) = s.strip_prefix("本机同步监听不可用（") {
        if let Some(err) = rest.strip_suffix("），本机声音会比接收端提前约延迟 D") {
            return format!(
                "Local sync playback unavailable ({err}); this PC's audio will be ahead of receivers by about delay D"
            );
        }
    }
    if let Some(rest) = s.strip_prefix("进程回环采集不可用（") {
        if let Some(err) = rest.strip_suffix("），已回退为系统回环采集：本机声音会比接收端提前约延迟 D") {
            return format!(
                "Process loopback capture unavailable ({err}); fell back to system loopback capture: this PC's audio will be ahead of receivers by about delay D"
            );
        }
    }
    // 常见错误前缀
    const PREFIXES: &[(&str, &str)] = &[
        ("UDP 端口绑定失败：", "Failed to bind UDP port: "),
        ("音频端口绑定失败：", "Failed to bind audio port: "),
        ("采集启动失败：", "Failed to start capture: "),
        ("启动控制线程失败：", "Failed to start control thread: "),
        ("启动播放线程失败：", "Failed to start playback thread: "),
        ("启动本机监听线程失败：", "Failed to start local monitor thread: "),
        ("音频输出异常：", "Audio output error: "),
        ("启动测试音源线程失败：", "Failed to start test tone thread: "),
        ("创建采集流失败：", "Failed to create capture stream: "),
        ("启动采集流失败：", "Failed to start capture stream: "),
        ("找不到输入/监听设备：", "Input/monitor device not found: "),
        ("无法读取输入设备默认格式：", "Failed to read default input format: "),
        ("不支持的输入采样格式：", "Unsupported input sample format: "),
        ("创建音频设备枚举器失败：", "Failed to create audio device enumerator: "),
        ("获取默认输出设备失败：", "Failed to get default output device: "),
        ("枚举输出设备失败：", "Failed to enumerate output devices: "),
        ("读取输出设备数量失败：", "Failed to read output device count: "),
        ("打开输出设备失败：", "Failed to open output device: "),
        ("输出设备序号越界：", "Output device index out of range: "),
        ("启动回环采集线程失败：", "Failed to start loopback capture thread: "),
        ("激活音频客户端失败：", "Failed to activate audio client: "),
        ("读取设备混音格式失败：", "Failed to read device mix format: "),
        ("初始化回环采集失败：", "Failed to initialize loopback capture: "),
        ("获取采集客户端失败：", "Failed to get capture client: "),
        ("启动回环采集失败：", "Failed to start loopback capture: "),
        ("调用 ActivateAudioInterfaceAsync 失败：", "ActivateAudioInterfaceAsync failed: "),
        ("GetActivateResult 调用失败：", "GetActivateResult failed: "),
        ("转换为 IAudioClient 失败：", "Failed to cast to IAudioClient: "),
        ("初始化进程回环采集失败：", "Failed to initialize process loopback capture: "),
        ("获取进程回环采集客户端失败：", "Failed to get process loopback capture client: "),
        ("启动进程回环采集失败：", "Failed to start process loopback capture: "),
        ("启动进程回环采集线程失败：", "Failed to start process loopback capture thread: "),
        ("Opus 解码器初始化失败：", "Failed to initialize Opus decoder: "),
        ("Opus 解码失败：", "Opus decode failed: "),
        ("Opus 编码器初始化失败：", "Failed to initialize Opus encoder: "),
        ("Opus 编码失败：", "Opus encode failed: "),
        ("启动会话压低线程失败：", "Failed to start session ducker thread: "),
        ("创建输出流失败：", "Failed to create output stream: "),
        ("启动输出流失败：", "Failed to start output stream: "),
        ("找不到音频输出设备：", "Audio output device not found: "),
        ("无法读取输出设备默认格式：", "Failed to read default output format: "),
        ("不支持的输出采样格式：", "Unsupported output sample format: "),
        // Linux PulseAudio / PipeWire 后端错误前缀
        ("连接 PulseAudio 失败：", "Failed to connect to PulseAudio: "),
        ("PulseAudio 服务未就绪：", "PulseAudio service is not ready: "),
        ("找不到输出设备：", "Output device not found: "),
        ("创建 PulseAudio 播放流失败：", "Failed to create PulseAudio playback stream: "),
        ("连接 PulseAudio 播放流失败：", "Failed to connect PulseAudio playback stream: "),
        ("PulseAudio 播放流未就绪：", "PulseAudio playback stream is not ready: "),
        ("创建 PulseAudio 采集流失败：", "Failed to create PulseAudio capture stream: "),
        ("连接 PulseAudio 监听源失败：", "Failed to connect PulseAudio monitor source: "),
        ("PulseAudio 采集流未就绪：", "PulseAudio capture stream is not ready: "),
        ("设置默认输出设备失败：", "Failed to set default output device: "),
    ];
    for (zh, en) in PREFIXES {
        if let Some(rest) = s.strip_prefix(zh) {
            return format!("{en}{}", translate_segment(rest));
        }
    }
    // 输出设备格式不支持提示
    if let Some(rest) = s.strip_prefix("输出设备「") {
        if let Some((name, tail)) = rest.split_once("」默认格式为 ") {
            if let Some((fmt, _)) = tail.split_once("，且不支持 48kHz 立体声") {
                return format!(
                    "Output device \"{name}\" default format is {fmt} and does not support 48kHz stereo; choose another output device"
                );
            }
        }
    }
    s.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_chinese_and_translations_work() {
        assert_eq!(Lang::default(), Lang::Zh);
        assert_eq!(tr(Lang::Zh, "接收端", "Receiver"), "接收端");
        assert_eq!(tr(Lang::En, "接收端", "Receiver"), "Receiver");
        assert_eq!(quality_name(Lang::En, AudioQuality::Lossless), "Lossless");
        assert_eq!(policy_name(Lang::En, TransportPolicy::Auto), "Auto");
        assert_eq!(receiver_state(Lang::En, ReceiverState::Connected), "Connected · Synced");
        assert_eq!(receiver_state(Lang::Zh, ReceiverState::Connected), "已连接 · 同步中");
    }

    #[test]
    fn engine_text_is_translated() {
        assert_eq!(transport_text(Lang::En, "组播 239.255.1.2"), "Multicast 239.255.1.2");
        assert_eq!(transport_text(Lang::En, "单播（自动回退）"), "Unicast (fallback)");
        assert_eq!(transport_text(Lang::Zh, "单播（自动探测中）"), "单播（自动探测中）");
        assert_eq!(
            capture_label(Lang::En, "系统声音（进程回环）（本机同步监听中，原声已压低 2 个应用）"),
            "System audio (process loopback) (local sync monitoring, 2 app(s) ducked)"
        );
        assert_eq!(
            capture_label(Lang::En, "系统声音（输出设备 #2 回环）"),
            "System audio (output device #2 loopback)"
        );
        assert_eq!(capture_label(Lang::En, "测试音源（440/660Hz）"), "Test tone (440/660Hz)");
    }

    #[test]
    fn notices_and_errors_are_translated() {
        let msg = "端口 57421 绑定失败（地址已在使用），已改用临时端口 61234（接收端请使用自动发现或输入 本机IP:61234）";
        assert_eq!(
            localize_text(Lang::En, msg),
            "Failed to bind port 57421 (地址已在使用); using temporary port 61234 instead (receiver can use auto-discovery or enter IP:61234)"
        );
        assert_eq!(
            localize_text(Lang::En, "音频端口 57421 被占用，已改用临时端口 61234"),
            "Audio port 57421 is in use; using temporary port 61234 instead"
        );
        assert_eq!(
            localize_text(Lang::En, "发现端口 57430 绑定失败（拒绝访问），自动发现不可用（不影响手动连接）"),
            "Discovery port 57430 bind failed (拒绝访问); auto-discovery unavailable (manual connection still works)"
        );
        assert_eq!(
            localize_text(Lang::En, "采集启动失败：没有可用的音频输出设备"),
            "Failed to start capture: No audio output device available"
        );
        assert_eq!(localize_text(Lang::Zh, "音频输出已停止"), "音频输出已停止");
    }

    #[test]
    fn linux_text_is_translated() {
        assert_eq!(
            capture_label(Lang::En, "系统声音（虚拟同步回环）（本机同步监听中，无损接管 3 个应用）"),
            "System audio (virtual sync loopback) (local sync monitoring, 3 app(s) routed)"
        );
        assert_eq!(
            capture_label(Lang::En, "系统声音（默认输出设备监听）"),
            "System audio (default output device monitor)"
        );
        assert_eq!(
            capture_label(Lang::En, "系统声音（USB Audio (alsa_output.usb-1)）"),
            "System audio (USB Audio (alsa_output.usb-1))"
        );
        assert_eq!(
            localize_text(
                Lang::En,
                "本机同步监听不可用（找不到输出设备：USB Audio），已回退为直接监听：本机声音会比接收端提前约延迟 D"
            ),
            "Local sync playback unavailable (Output device not found: USB Audio); fell back to direct monitoring: this device's audio will be ahead of receivers by about delay D"
        );
        assert_eq!(
            localize_text(Lang::En, "创建 PulseAudio 播放流失败：Connection refused"),
            "Failed to create PulseAudio playback stream: Connection refused"
        );
        assert_eq!(
            localize_text(Lang::En, "连接 PulseAudio 失败：No such file or directory"),
            "Failed to connect to PulseAudio: No such file or directory"
        );
        assert_eq!(
            localize_text(Lang::Zh, "本机同步监听不可用（未指定虚拟监听源），已回退为直接监听：本机声音会比接收端提前约延迟 D"),
            "本机同步监听不可用（未指定虚拟监听源），已回退为直接监听：本机声音会比接收端提前约延迟 D"
        );
    }
}
