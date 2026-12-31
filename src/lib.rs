//! 音频同步桌面端（Windows / Linux）核心库。
//!
//! 与 Android 端 1.1.x 的协议 v2 互通：发送端（采集系统声音/测试音源并编码发送）与接收端
//! （握手、时钟同步、抖动缓冲、解码、低延迟播放），另含自动发现与源端自适应延迟。
//!
//! 模块分层（下→上）：
//! - 协议与纯算法：`protocol`、`quality`、`clock`、`clock_sync`、`jitter`、`stats`、`timeline`、`conceal`、`adpcm`、`discovery`、`util`
//! - 编解码与采集/输出：`opus_codec`、`capture`、`sink`
//! - 会话状态机与管线：`source_session`、`source_pipeline`、`receiver_session`、`receiver_playback`
//! - 传输与编排：`udp`、`engine`、`ui`

pub mod adpcm;
pub mod capture;
pub mod clock;
pub mod clock_sync;
pub mod conceal;
pub mod discovery;
pub mod engine;
pub mod i18n;
pub mod jitter;
pub mod local_monitor;
pub mod opus_codec;
pub mod protocol;
pub mod quality;
pub mod receiver_playback;
pub mod receiver_session;
pub mod sink;
pub mod source_pipeline;
pub mod source_session;
pub mod stats;
pub mod timeline;
pub mod udp;
pub mod ui;
pub mod util;

#[cfg(windows)]
pub mod win_audio;
#[cfg(windows)]
pub mod win_timing;
#[cfg(target_os = "linux")]
pub mod linux_audio;
#[cfg(target_os = "linux")]
pub mod linux_timing;

pub mod playback {
    //! 兼容别名：接收端播放管线模块。
    pub use crate::receiver_playback::*;
}

/// 当前程序版本（来自 Cargo.toml）。
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
