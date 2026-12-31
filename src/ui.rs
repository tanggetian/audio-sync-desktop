//! egui 图形界面：现代深色主题，接收端 / 发送端两个角色页。
//!
//! 布局：顶部栏（应用标识、角色切换、运行状态）+ 可滚动内容区。
//! 宽窗口（≥880px）为左右双栏（左：设置卡片，右：状态指标与列表），窄窗口自动堆叠为单栏。

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Layout, Margin, RichText, Sense, Stroke,
    StrokeKind,
};

use crate::capture::CaptureConfig;
use crate::discovery::parse_manual_address;
use crate::engine::{
    default_device_name, describe_capture, Engine, ReceiverOptions, SourceOptions,
};
use crate::i18n::{self, tr, Lang};
use crate::protocol::AUDIO_PORT;
use crate::quality::{AudioQuality, TransportPolicy};
use crate::sink::{list_output_devices, SinkConfig};

/// 界面配色（深色现代风）。
mod palette {
    use eframe::egui::Color32;

    /// 窗口背景
    pub const BG: Color32 = Color32::from_rgb(10, 14, 22);
    /// 卡片背景
    pub const SURFACE: Color32 = Color32::from_rgb(18, 24, 36);
    /// 卡片内次级块背景（指标磁贴、列表行）
    pub const SURFACE_2: Color32 = Color32::from_rgb(26, 34, 50);
    /// 悬停 / 更高一级背景
    pub const SURFACE_3: Color32 = Color32::from_rgb(36, 46, 66);
    /// 常规边框
    pub const BORDER: Color32 = Color32::from_rgb(40, 51, 72);
    /// 更淡的卡片边框
    pub const BORDER_SOFT: Color32 = Color32::from_rgb(32, 41, 58);
    /// 正文文字
    pub const TEXT: Color32 = Color32::from_rgb(232, 238, 247);
    /// 次要文字
    pub const MUTED: Color32 = Color32::from_rgb(140, 153, 173);
    /// 更淡的提示文字
    pub const FAINT: Color32 = Color32::from_rgb(96, 110, 132);
    /// 强调色（蓝）
    pub const ACCENT: Color32 = Color32::from_rgb(86, 140, 255);
    /// 强调色悬停
    pub const ACCENT_HOVER: Color32 = Color32::from_rgb(110, 160, 255);
    /// 正常 / 已连接
    pub const GREEN: Color32 = Color32::from_rgb(52, 211, 153);
    /// 警告 / 重连
    pub const AMBER: Color32 = Color32::from_rgb(251, 191, 36);
    /// 错误 / 停止
    pub const RED: Color32 = Color32::from_rgb(248, 113, 113);
    /// 连接中
    pub const VIOLET: Color32 = Color32::from_rgb(148, 156, 255);
}

/// 给颜色加上透明度。
fn with_alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

/// 应用全局主题：强制深色，圆角、边框、文字与控件配色统一。
fn configure_theme(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(14.0, 7.0);
        style.spacing.interact_size.y = 34.0;
        style.text_styles.insert(
            egui::TextStyle::Body,
            FontId::proportional(14.0),
        );
        style.text_styles.insert(
            egui::TextStyle::Button,
            FontId::proportional(14.0),
        );
        style.text_styles.insert(
            egui::TextStyle::Small,
            FontId::proportional(11.5),
        );
        style.text_styles.insert(
            egui::TextStyle::Heading,
            FontId::proportional(22.0),
        );
        style.text_styles.insert(
            egui::TextStyle::Monospace,
            FontId::monospace(12.5),
        );
        let v = &mut style.visuals;
        v.dark_mode = true;
        v.override_text_color = Some(palette::TEXT);
        v.weak_text_color = Some(palette::MUTED);
        v.panel_fill = palette::BG;
        v.window_fill = palette::SURFACE;
        v.window_stroke = Stroke::new(1.0, palette::BORDER);
        v.window_corner_radius = CornerRadius::same(12);
        v.extreme_bg_color = Color32::from_rgb(12, 17, 27);
        v.text_edit_bg_color = Some(Color32::from_rgb(12, 17, 27));
        v.faint_bg_color = palette::SURFACE_2;
        v.hyperlink_color = palette::ACCENT;
        v.warn_fg_color = palette::AMBER;
        v.error_fg_color = palette::RED;
        v.interact_cursor = Some(egui::CursorIcon::PointingHand);
        v.selection.bg_fill = with_alpha(palette::ACCENT, 90);
        v.selection.stroke = Stroke::new(1.0, palette::ACCENT);
        // 各交互状态配色
        v.widgets.noninteractive.bg_fill = palette::SURFACE;
        v.widgets.noninteractive.weak_bg_fill = palette::SURFACE;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, palette::BORDER);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, palette::TEXT);
        v.widgets.noninteractive.corner_radius = CornerRadius::same(8);
        v.widgets.inactive.weak_bg_fill = palette::SURFACE_2;
        v.widgets.inactive.bg_fill = palette::SURFACE_3;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, palette::BORDER);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, palette::TEXT);
        v.widgets.inactive.corner_radius = CornerRadius::same(8);
        v.widgets.hovered.weak_bg_fill = palette::SURFACE_3;
        v.widgets.hovered.bg_fill = palette::SURFACE_3;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, palette::ACCENT);
        v.widgets.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
        v.widgets.hovered.corner_radius = CornerRadius::same(8);
        v.widgets.active.weak_bg_fill = palette::ACCENT;
        v.widgets.active.bg_fill = palette::ACCENT;
        v.widgets.active.bg_stroke = Stroke::new(1.0, palette::ACCENT);
        v.widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
        v.widgets.active.corner_radius = CornerRadius::same(8);
        v.widgets.open.weak_bg_fill = palette::SURFACE_3;
        v.widgets.open.bg_fill = palette::SURFACE_3;
        v.widgets.open.bg_stroke = Stroke::new(1.0, palette::ACCENT);
        v.widgets.open.fg_stroke = Stroke::new(1.0, palette::TEXT);
        v.widgets.open.corner_radius = CornerRadius::same(8);
    });
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RoleTab {
    Receiver,
    Source,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CaptureChoice {
    /// 系统声音（Windows：WASAPI 回环；Linux：选择监听输入设备）
    System,
    /// 内置测试音源
    Tone,
}

/// 自绘按钮类型。
#[derive(Clone, Copy, PartialEq, Eq)]
enum BtnKind {
    Primary,
    Danger,
}

pub struct AudioSyncApp {
    engine: Engine,
    role: RoleTab,
    /// 界面语言（默认简体中文）
    lang: Lang,
    // 接收端设置
    source_input: String,
    sink_device: Option<String>,
    sink_devices: Vec<String>,
    // 发送端设置
    device_name: String,
    quality: AudioQuality,
    policy: TransportPolicy,
    capture_choice: CaptureChoice,
    /// Windows：本机延迟同步播放（压低其他应用原声 + 进程回环采集）
    local_sync: bool,
    #[allow(dead_code)]
    capture_device_index: Option<usize>,
    #[allow(dead_code)]
    loopback_devices: Vec<String>,
    #[allow(dead_code)]
    input_device: Option<String>,
    #[allow(dead_code)]
    input_devices: Vec<String>,
    #[allow(dead_code)]
    pulse_available: bool,
    // 刷新节拍
    last_refresh_time: f64,
    last_discovery_attempt: f64,
    // 提示
    ui_error: String,
    ui_notice: String,
}

impl AudioSyncApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        install_cjk_fonts(&cc.egui_ctx);
        configure_theme(&cc.egui_ctx);
        // 恢复上次异常退出时遗留的压低音量或虚拟同步设备记录
        #[cfg(windows)]
        crate::win_audio::recover_pending();
        #[cfg(target_os = "linux")]
        crate::linux_audio::recover_pending();
        #[cfg(target_os = "linux")]
        let pulse_available = crate::linux_audio::is_available();
        #[cfg(not(target_os = "linux"))]
        let pulse_available = false;
        let mut app = Self {
            engine: Engine::new(),
            role: RoleTab::Receiver,
            lang: Lang::default(),
            source_input: String::new(),
            sink_device: None,
            sink_devices: Vec::new(),
            device_name: default_device_name(),
            quality: AudioQuality::DEFAULT,
            policy: TransportPolicy::DEFAULT,
            capture_choice: CaptureChoice::System,
            local_sync: cfg!(windows) || pulse_available,
            capture_device_index: None,
            loopback_devices: Vec::new(),
            input_device: None,
            input_devices: Vec::new(),
            pulse_available,
            last_refresh_time: -100.0,
            last_discovery_attempt: -100.0,
            ui_error: String::new(),
            ui_notice: String::new(),
        };
        app.refresh_devices();
        app
    }

    fn refresh_devices(&mut self) {
        self.sink_devices = list_output_devices();
        if let Some(sel) = &self.sink_device {
            if !self.sink_devices.contains(sel) {
                self.sink_device = None;
            }
        }
        #[cfg(windows)]
        {
            self.loopback_devices = crate::capture::wasapi::list_loopback_devices();
            if let Some(i) = self.capture_device_index {
                if i >= self.loopback_devices.len() {
                    self.capture_device_index = None;
                }
            }
        }
        #[cfg(not(windows))]
        {
            #[cfg(target_os = "linux")]
            {
                self.pulse_available = crate::linux_audio::is_available();
            }
            self.input_devices = crate::sink::list_input_devices();
            if let Some(sel) = &self.input_device {
                if !self.input_devices.contains(sel) {
                    self.input_device = None;
                }
            }
        }
    }

    fn is_running(&self) -> bool {
        self.engine.source.is_some() || self.engine.receiver.is_some()
    }

    fn build_capture_config(&self) -> CaptureConfig {
        match self.capture_choice {
            CaptureChoice::Tone => CaptureConfig::Tone,
            CaptureChoice::System => {
                #[cfg(windows)]
                {
                    CaptureConfig::SystemLoopback {
                        device_index: self.capture_device_index,
                    }
                }
                #[cfg(target_os = "linux")]
                {
                    if self.pulse_available {
                        CaptureConfig::PulseLoopback {
                            sink_name: self.sink_device.clone(),
                        }
                    } else {
                        CaptureConfig::InputDevice {
                            device_name: self.input_device.clone(),
                        }
                    }
                }
                #[cfg(not(any(windows, target_os = "linux")))]
                {
                    CaptureConfig::InputDevice {
                        device_name: self.input_device.clone(),
                    }
                }
            }
        }
    }

    fn start_receiver(&mut self) {
        self.ui_error.clear();
        let Some(hp) = parse_manual_address(&self.source_input, AUDIO_PORT) else {
            self.ui_error = "源地址无效：请输入 IPv4 地址（如 192.168.1.5）或 IPv4:端口".to_string();
            return;
        };
        let Ok(ip) = hp.host.parse::<Ipv4Addr>() else {
            self.ui_error = "源地址无效：仅支持 IPv4".to_string();
            return;
        };
        let opts = ReceiverOptions {
            source_addr: SocketAddr::new(IpAddr::V4(ip), hp.port),
            sink: SinkConfig::Auto {
                device_name: self.sink_device.clone(),
            },
            bind_port: AUDIO_PORT,
            preferred_delay_ms: 0,
        };
        if let Err(e) = self.engine.start_receiver(opts) {
            self.ui_error = e;
        }
    }

    fn start_source(&mut self) {
        self.ui_error.clear();
        let name = if self.device_name.trim().is_empty() {
            default_device_name()
        } else {
            self.device_name.trim().to_string()
        };
        let opts = SourceOptions {
            device_name: name,
            quality: self.quality,
            policy: self.policy,
            capture: self.build_capture_config(),
            bind_port: AUDIO_PORT,
            discovery: true,
            local_sync: self.local_sync,
        };
        if let Err(e) = self.engine.start_source(opts) {
            self.ui_error = e;
        }
    }
}

impl eframe::App for AudioSyncApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        #[cfg(target_os = "linux")]
        if crate::linux_audio::should_terminate() {
            self.engine.stop_all();
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        let now = ui.input(|i| i.time);
        // 空闲时每 3 秒刷新设备列表
        if now - self.last_refresh_time >= 3.0 {
            self.last_refresh_time = now;
            self.refresh_devices();
        }
        // 接收端页空闲时确保自动发现服务运行（失败每 5 秒重试一次）
        if self.role == RoleTab::Receiver
            && self.engine.receiver.is_none()
            && now - self.last_discovery_attempt >= 5.0
        {
            self.last_discovery_attempt = now;
            let _ = self.engine.ensure_discovery();
        }
        // 定期重绘以刷新指标
        ui.ctx().request_repaint_after(Duration::from_millis(100));

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(palette::BG))
            .show(ui, |ui| {
                self.ui_top_bar(ui);
                egui::ScrollArea::vertical()
                    .id_salt("main_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let avail = ui.available_width();
                        let max_w = 1220.0_f32;
                        let margin = if avail > max_w {
                            (avail - max_w) / 2.0
                        } else {
                            24.0
                        };
                        let content_w = (avail - margin * 2.0).max(300.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            ui.add_space(margin);
                            ui.vertical(|ui| {
                                ui.set_width(content_w);
                                ui.add_space(18.0);
                                self.ui_body(ui);
                                ui.add_space(6.0);
                            });
                        });
                    });
            });
    }
}

// ---------- 通用绘制辅助 ----------

/// 卡片容器：圆角、细边框、内边距，底部留间距。
fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let resp = egui::Frame::NONE
        .fill(palette::SURFACE)
        .stroke(Stroke::new(1.0, palette::BORDER_SOFT))
        .corner_radius(14)
        .inner_margin(Margin::same(18))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        });
    ui.add_space(14.0);
    resp.inner
}

/// 卡片标题。
fn card_header(ui: &mut egui::Ui, title: &str) {
    ui.label(RichText::new(title).size(15.0).strong().color(palette::TEXT));
    ui.add_space(12.0);
}

/// 表单字段的小标题。
fn field_label(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(11.5).color(palette::MUTED));
    ui.add_space(3.0);
}

/// 顶部栏下方的分隔线。
fn divider(ui: &mut egui::Ui) {
    ui.add_space(8.0);
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 1.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::ZERO, palette::BORDER_SOFT);
    ui.add_space(8.0);
}

/// 状态徽标（带圆点的彩色胶囊）：自绘固定尺寸，避免在右对齐布局中被拉伸。
fn status_chip(ui: &mut egui::Ui, text: &str, color: Color32) {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), FontId::proportional(12.0), color);
    let pad_x = 10.0;
    let dot = 8.0;
    let gap = 6.0;
    let height = 24.0;
    let width = pad_x * 2.0 + dot + gap + galley.size().x;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), Sense::hover());
    let p = ui.painter();
    let corner = CornerRadius::same(12);
    p.rect_filled(rect, corner, with_alpha(color, 26));
    p.rect_stroke(
        rect,
        corner,
        Stroke::new(1.0, with_alpha(color, 90)),
        StrokeKind::Inside,
    );
    let cy = rect.center().y;
    p.circle_filled(egui::pos2(rect.left() + pad_x + dot / 2.0, cy), 4.0, color);
    p.galley(
        egui::pos2(
            rect.left() + pad_x + dot + gap,
            cy - galley.size().y / 2.0,
        ),
        galley,
        color,
    );
}

/// 提示横幅。
fn banner(ui: &mut egui::Ui, text: &str, color: Color32) {
    egui::Frame::NONE
        .fill(with_alpha(color, 22))
        .stroke(Stroke::new(1.0, with_alpha(color, 90)))
        .corner_radius(10)
        .inner_margin(Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(text).size(12.5).color(color));
        });
    ui.add_space(10.0);
}

/// 自绘按钮（支持启用/禁用、悬停与按下配色）。
fn painted_button(
    ui: &mut egui::Ui,
    text: &str,
    kind: BtnKind,
    enabled: bool,
    width: f32,
) -> bool {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 40.0), sense);
    let hovered = enabled && resp.hovered();
    let pressed = enabled && resp.is_pointer_button_down_on();
    let clicked = enabled && resp.clicked();
    let (fill, stroke_col, text_col) = match kind {
        BtnKind::Primary => {
            let f = if !enabled {
                with_alpha(palette::ACCENT, 55)
            } else if pressed {
                Color32::from_rgb(62, 112, 226)
            } else if hovered {
                palette::ACCENT_HOVER
            } else {
                palette::ACCENT
            };
            (
                f,
                Stroke::new(
                    1.0,
                    if enabled {
                        with_alpha(Color32::WHITE, 36)
                    } else {
                        Color32::TRANSPARENT
                    },
                ),
                if enabled {
                    Color32::WHITE
                } else {
                    with_alpha(Color32::WHITE, 130)
                },
            )
        }
        BtnKind::Danger => {
            let f = if !enabled {
                with_alpha(palette::SURFACE_2, 110)
            } else if hovered {
                Color32::from_rgb(86, 36, 46)
            } else {
                Color32::from_rgb(52, 28, 36)
            };
            (
                f,
                Stroke::new(
                    1.0,
                    if !enabled {
                        with_alpha(palette::BORDER, 120)
                    } else if hovered {
                        palette::RED
                    } else {
                        Color32::from_rgb(122, 56, 68)
                    },
                ),
                if enabled {
                    Color32::from_rgb(252, 165, 165)
                } else {
                    with_alpha(palette::RED, 90)
                },
            )
        }
    };
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(10), fill);
    p.rect_stroke(
        rect,
        CornerRadius::same(10),
        stroke_col,
        StrokeKind::Inside,
    );
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(13.5),
        text_col,
    );
    clicked
}

/// 分段选择器的胶囊容器。
fn segmented_container(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::NONE
        .fill(palette::SURFACE_2)
        .stroke(Stroke::new(1.0, palette::BORDER_SOFT))
        .corner_radius(11)
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                add(ui);
            });
        });
}

/// 分段选择器里的单个选项（自绘，选中态为强调色实心胶囊）。
fn painted_toggle(
    ui: &mut egui::Ui,
    text: &str,
    selected: bool,
    enabled: bool,
    width: f32,
) -> bool {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 32.0), sense);
    let hovered = enabled && resp.hovered();
    let clicked = enabled && resp.clicked() && !selected;
    let fill = if selected {
        if enabled {
            palette::ACCENT
        } else {
            with_alpha(palette::ACCENT, 120)
        }
    } else if hovered {
        palette::SURFACE_3
    } else {
        Color32::TRANSPARENT
    };
    let text_col = if selected {
        if enabled {
            Color32::WHITE
        } else {
            with_alpha(Color32::WHITE, 170)
        }
    } else if !enabled {
        with_alpha(palette::TEXT, 100)
    } else if hovered {
        palette::TEXT
    } else {
        palette::MUTED
    };
    let p = ui.painter();
    if selected || hovered {
        p.rect_filled(rect, CornerRadius::same(8), fill);
    }
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(12.5),
        text_col,
    );
    clicked
}

/// 自绘开关（Windows 本机同步选项）。
fn toggle_switch(ui: &mut egui::Ui, on: &mut bool, enabled: bool) -> bool {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(40.0, 22.0), sense);
    let changed = enabled && resp.clicked();
    let p = ui.painter();
    let track = if *on {
        palette::ACCENT
    } else {
        palette::SURFACE_3
    };
    p.rect_filled(
        rect,
        CornerRadius::same(11),
        if enabled {
            track
        } else {
            with_alpha(track, 110)
        },
    );
    let knob_x = if *on {
        rect.right() - 11.0
    } else {
        rect.left() + 11.0
    };
    p.circle_filled(
        egui::pos2(knob_x, rect.center().y),
        8.0,
        if enabled {
            Color32::WHITE
        } else {
            with_alpha(Color32::WHITE, 140)
        },
    );
    if changed {
        *on = !*on;
    }
    changed
}

/// 指标磁贴数据。
struct Tile {
    label: &'static str,
    value: String,
    unit: &'static str,
    color: Color32,
}

/// 一行等宽指标磁贴（自动按可用宽度均分）。
fn tile_row(ui: &mut egui::Ui, tiles: &[Tile]) {
    let gap = 10.0;
    let n = tiles.len() as f32;
    let w = ((ui.available_width() - gap * (n - 1.0)) / n).max(72.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for t in tiles {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 76.0), Sense::hover());
            let p = ui.painter();
            p.rect_filled(rect, CornerRadius::same(12), palette::SURFACE_2);
            p.rect_stroke(
                rect,
                CornerRadius::same(12),
                Stroke::new(1.0, palette::BORDER_SOFT),
                StrokeKind::Inside,
            );
            p.text(
                rect.left_top() + egui::vec2(13.0, 10.0),
                Align2::LEFT_TOP,
                t.label,
                FontId::proportional(11.5),
                palette::MUTED,
            );
            let vr = p.text(
                rect.left_bottom() + egui::vec2(13.0, -10.0),
                Align2::LEFT_BOTTOM,
                t.value.as_str(),
                FontId::proportional(22.0),
                t.color,
            );
            if !t.unit.is_empty() {
                p.text(
                    egui::pos2(vr.right() + 4.0, vr.bottom() - 3.0),
                    Align2::LEFT_BOTTOM,
                    t.unit,
                    FontId::proportional(11.5),
                    palette::MUTED,
                );
            }
        }
    });
    ui.add_space(6.0);
}

/// 键值信息行（键左对齐、值右对齐）。
fn info_row(ui: &mut egui::Ui, key: &str, value: &str, color: Color32) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(key).size(12.5).color(palette::MUTED));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(value).size(12.5).color(color));
        });
    });
    ui.add_space(3.0);
}

/// 信息列表：宽时自动分两列。
fn info_list(ui: &mut egui::Ui, rows: &[(&str, String, Color32)]) {
    if rows.len() > 3 && ui.available_width() >= 430.0 {
        let half = (rows.len() + 1) / 2;
        let col_w = (ui.available_width() - 24.0) / 2.0;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(col_w);
                for r in &rows[..half] {
                    info_row(ui, r.0, &r.1, r.2);
                }
            });
            ui.add_space(24.0);
            ui.vertical(|ui| {
                ui.set_width(col_w);
                for r in &rows[half..] {
                    info_row(ui, r.0, &r.1, r.2);
                }
            });
        });
    } else {
        for r in rows {
            info_row(ui, r.0, &r.1, r.2);
        }
    }
}

/// 空状态占位。
fn empty_state(ui: &mut egui::Ui, title: &str, lines: &[&str]) {
    ui.add_space(18.0);
    ui.vertical_centered(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(56.0, 56.0), Sense::hover());
        ui.painter()
            .circle_filled(rect.center(), 28.0, with_alpha(palette::ACCENT, 26));
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            "音",
            FontId::proportional(20.0),
            palette::ACCENT,
        );
        ui.add_space(10.0);
        ui.label(RichText::new(title).size(15.0).strong().color(palette::TEXT));
        ui.add_space(4.0);
        for l in lines {
            ui.label(RichText::new(*l).size(12.5).color(palette::MUTED));
        }
    });
    ui.add_space(18.0);
}

/// 全宽下拉框（占满可用宽度）。
fn full_combo(
    ui: &mut egui::Ui,
    id: &str,
    selected_text: String,
    add: impl FnOnce(&mut egui::Ui),
) {
    let w = (ui.available_width() - 4.0).max(120.0);
    egui::ComboBox::from_id_salt(id)
        .selected_text(selected_text)
        .width(w)
        .show_ui(ui, |ui| {
            ui.set_min_width(w - 16.0);
            add(ui);
        });
}

// ---------- 页面骨架与顶部栏 ----------

impl AudioSyncApp {
    fn ui_top_bar(&mut self, ui: &mut egui::Ui) {
        let running = self.is_running();
        let lang = self.lang;
        // 窄窗口下收起副标题、状态徽标并压缩控件宽度，避免顶部栏重叠
        let compact = ui.available_width() < 780.0;
        let header = egui::Frame::NONE
            .fill(palette::SURFACE)
            .inner_margin(Margin::symmetric(if compact { 14 } else { 22 }, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    // 应用标识
                    let logo = if compact { 32.0 } else { 36.0 };
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(logo, logo), Sense::hover());
                    let p = ui.painter();
                    p.rect_filled(rect, CornerRadius::same(10), palette::ACCENT);
                    p.text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        "音",
                        FontId::proportional(if compact { 15.0 } else { 17.0 }),
                        Color32::WHITE,
                    );
                    ui.add_space(if compact { 6.0 } else { 8.0 });
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = if compact { 4.0 } else { 8.0 };
                            ui.label(
                                RichText::new(tr(lang, "音频同步", "Audio Sync"))
                                    .size(if compact { 15.0 } else { 17.0 })
                                    .strong()
                                    .color(palette::TEXT),
                            );
                            ui.label(
                                RichText::new(format!("v{}", crate::VERSION))
                                    .size(11.0)
                                    .color(palette::FAINT),
                            );
                        });
                        if !compact {
                            ui.label(
                                RichText::new(tr(lang, "桌面端 · 协议 v2", "for desktop · Protocol v2"))
                                    .size(11.0)
                                    .color(palette::MUTED),
                            );
                        }
                    });
                    ui.add_space(if compact { 10.0 } else { 24.0 });
                    // 角色切换（运行中禁止切换）
                    let can_switch = !running;
                    let role_w = if compact { 78.0 } else { 104.0 };
                    segmented_container(ui, |ui| {
                        if painted_toggle(
                            ui,
                            tr(lang, "接收端", "Receiver"),
                            self.role == RoleTab::Receiver,
                            can_switch,
                            role_w,
                        ) {
                            self.role = RoleTab::Receiver;
                        }
                        if painted_toggle(
                            ui,
                            tr(lang, "发送端", "Source"),
                            self.role == RoleTab::Source,
                            can_switch,
                            role_w,
                        ) {
                            self.role = RoleTab::Source;
                        }
                    });
                    // 语言切换（默认中文，可随时切换）
                    ui.add_space(if compact { 6.0 } else { 10.0 });
                    let current_lang = self.lang;
                    let mut picked_lang = current_lang;
                    segmented_container(ui, |ui| {
                        if painted_toggle(
                            ui,
                            Lang::Zh.label(),
                            picked_lang == Lang::Zh,
                            true,
                            if compact { 46.0 } else { 54.0 },
                        ) {
                            picked_lang = Lang::Zh;
                        }
                        if painted_toggle(
                            ui,
                            Lang::En.label(),
                            picked_lang == Lang::En,
                            true,
                            if compact { 58.0 } else { 68.0 },
                        ) {
                            picked_lang = Lang::En;
                        }
                    });
                    if picked_lang != current_lang {
                        self.lang = picked_lang;
                    }
                    // 右侧运行状态（窄窗口隐藏）
                    if !compact {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if running {
                                status_chip(ui, tr(lang, "会话运行中", "Session running"), palette::GREEN);
                            } else {
                                status_chip(ui, tr(lang, "空闲", "Idle"), palette::MUTED);
                            }
                        });
                    }
                });
            });
        ui.painter().hline(
            header.response.rect.x_range(),
            header.response.rect.bottom(),
            Stroke::new(1.0, palette::BORDER),
        );
    }

    fn ui_body(&mut self, ui: &mut egui::Ui) {
        let wide = ui.available_width() >= 880.0;
        if !self.ui_error.is_empty() {
            let msg = i18n::localize_text(self.lang, &self.ui_error);
            banner(ui, &msg, palette::RED);
        }
        if let Some(n) = self.engine.notice.clone() {
            let msg = i18n::localize_text(self.lang, &n);
            banner(ui, &msg, palette::AMBER);
        }
        if !self.ui_notice.is_empty() {
            let msg = i18n::localize_text(self.lang, &self.ui_notice);
            banner(ui, &msg, palette::ACCENT);
        }
        match self.role {
            RoleTab::Receiver => self.ui_receiver(ui, wide),
            RoleTab::Source => self.ui_source(ui, wide),
        }
        // 页脚说明
        ui.add_space(4.0);
        divider(ui);
        ui.vertical_centered(|ui| {
            let footer = match self.lang {
                Lang::Zh => format!(
                    "协议 v2 · 与 Android 端 1.1.x 互通 · 局域网明文 UDP（音频/控制 {}，发现 {}）· 仅限可信网络",
                    AUDIO_PORT,
                    crate::protocol::DISCOVERY_PORT
                ),
                Lang::En => format!(
                    "Protocol v2 · Compatible with Android 1.1.x · Plain UDP on LAN (audio/control {}, discovery {}) · Trusted networks only",
                    AUDIO_PORT,
                    crate::protocol::DISCOVERY_PORT
                ),
            };
            ui.label(RichText::new(footer).size(11.0).color(palette::FAINT));
        });
        ui.add_space(16.0);
    }

}

// ---------- 接收端页面 ----------

impl AudioSyncApp {
    fn ui_receiver(&mut self, ui: &mut egui::Ui, wide: bool) {
        let running = self.engine.receiver.is_some();
        if wide {
            let total = ui.available_width();
            let left_w = 408.0_f32.min((total - 16.0) * 0.44).max(340.0);
            let right_w = (total - left_w - 16.0).max(240.0);
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(left_w);
                    self.receiver_left(ui, running);
                });
                ui.add_space(16.0);
                ui.vertical(|ui| {
                    ui.set_width(right_w);
                    self.receiver_right(ui);
                });
            });
        } else {
            self.receiver_left(ui, running);
            self.receiver_right(ui);
        }
    }

    fn receiver_left(&mut self, ui: &mut egui::Ui, running: bool) {
        let lang = self.lang;
        card(ui, |ui| {
            card_header(ui, tr(lang, "连接设置", "Connection"));
            ui.add_enabled_ui(!running, |ui| {
                field_label(ui, tr(lang, "源地址", "Source address"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.source_input)
                        .desired_width(f32::INFINITY)
                        .margin(Margin::symmetric(10, 8))
                        .hint_text(tr(
                            lang,
                            "发送端 IP，如 192.168.1.5 或 IP:端口",
                            "Source IP, e.g. 192.168.1.5 or IP:port",
                        )),
                );
                ui.add_space(10.0);
                field_label(ui, tr(lang, "自动发现（同一局域网 / 热点）", "Auto-discovery (same LAN / hotspot)"));
                if let Some(err) = self.engine.discovery_error.clone() {
                    let err = i18n::localize_text(lang, &err);
                    ui.label(RichText::new(err).size(11.5).color(palette::AMBER));
                    ui.add_space(4.0);
                }
                let discovered = self.engine.discover_sources();
                if discovered.is_empty() {
                    egui::Frame::NONE
                        .fill(palette::SURFACE_2)
                        .corner_radius(10)
                        .inner_margin(Margin::same(12))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new(tr(
                                    lang,
                                    "未发现发送端：请确认对方已开始会话、与本机处于同一 Wi-Fi，并关闭 AP 隔离 / VPN；也可直接手动输入地址。",
                                    "No source found: make sure the source has started a session, is on the same Wi-Fi, and AP isolation / VPN is off. You can also enter the address manually.",
                                ))
                                .size(12.0)
                                .color(palette::MUTED),
                            );
                        });
                } else {
                    for src in &discovered {
                        let endpoint = src.endpoint();
                        let selected = self.source_input.trim() == endpoint;
                        let row = egui::Frame::NONE
                            .fill(if selected {
                                with_alpha(palette::ACCENT, 24)
                            } else {
                                palette::SURFACE_2
                            })
                            .stroke(Stroke::new(
                                1.0,
                                if selected {
                                    palette::ACCENT
                                } else {
                                    palette::BORDER_SOFT
                                },
                            ))
                            .corner_radius(10)
                            .inner_margin(Margin::symmetric(12, 9))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 1.0;
                                        ui.label(
                                            RichText::new(&src.name)
                                                .size(13.0)
                                                .strong()
                                                .color(palette::TEXT),
                                        );
                                        ui.label(
                                            RichText::new(&endpoint)
                                                .size(11.5)
                                                .color(palette::MUTED),
                                        );
                                    });
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.label(
                                            RichText::new(if selected {
                                                tr(lang, "已选择", "Selected")
                                            } else {
                                                tr(lang, "填入", "Use")
                                            })
                                            .size(12.0)
                                            .color(palette::ACCENT),
                                        );
                                    });
                                });
                            });
                        let resp = ui
                            .interact(
                                row.response.rect,
                                ui.make_persistent_id(("disc_src", &endpoint)),
                                Sense::click(),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if resp.hovered() && !selected {
                            ui.painter().rect_stroke(
                                row.response.rect,
                                CornerRadius::same(10),
                                Stroke::new(1.0, palette::ACCENT),
                                StrokeKind::Inside,
                            );
                        }
                        if resp.clicked() {
                            self.source_input = endpoint;
                        }
                        ui.add_space(6.0);
                    }
                }
                ui.add_space(8.0);
                field_label(ui, tr(lang, "音频输出设备", "Audio output device"));
                let default_label = tr(lang, "默认输出设备", "Default output device");
                let selected_text = self
                    .sink_device
                    .clone()
                    .unwrap_or_else(|| default_label.to_string());
                full_combo(ui, "sink_device", selected_text, |ui| {
                    ui.selectable_value(&mut self.sink_device, None, default_label);
                    for d in &self.sink_devices {
                        ui.selectable_value(&mut self.sink_device, Some(d.clone()), d);
                    }
                });
            });

            ui.add_space(14.0);
            ui.horizontal(|ui| {
                if painted_button(
                    ui,
                    tr(lang, "开始会话", "Start session"),
                    BtnKind::Primary,
                    !running,
                    128.0,
                ) {
                    self.start_receiver();
                }
                if painted_button(
                    ui,
                    tr(lang, "停止会话", "Stop session"),
                    BtnKind::Danger,
                    running,
                    112.0,
                ) {
                    self.engine.stop_receiver();
                    self.ui_error.clear();
                    self.last_discovery_attempt = -100.0;
                }
            });
        });

        // 使用提示
        card(ui, |ui| {
            ui.label(
                RichText::new(tr(lang, "连接提示", "Tips"))
                    .size(13.0)
                    .strong()
                    .color(palette::TEXT),
            );
            ui.add_space(8.0);
            ui.label(
                RichText::new(tr(
                    lang,
                    "• 接收端与发送端需处于同一局域网 / 热点，推荐使用自动发现。\n• 若发现不到，请手动输入发送端「本机 IP」或 本机IP:端口。\n• 延迟 D 由发送端根据各接收端反馈自动协商。",
                    "• Receiver and source must be on the same LAN / hotspot; auto-discovery is recommended.\n• If discovery fails, enter the source's IP or IP:port manually.\n• Session delay D is negotiated by the source from receiver feedback.",
                ))
                .size(12.0)
                .color(palette::MUTED),
            );
        });
    }

    fn receiver_right(&self, ui: &mut egui::Ui) {
        let lang = self.lang;
        let Some(receiver) = self.engine.receiver.as_ref() else {
            card(ui, |ui| {
                card_header(ui, tr(lang, "会话状态", "Session status"));
                let lines: [&str; 2] = if lang == Lang::Zh {
                    [
                        "从左侧选择已发现的发送端，或手动输入源地址",
                        "选择音频输出设备后点击「开始会话」",
                    ]
                } else {
                    [
                        "Pick a discovered source on the left, or enter its address manually",
                        "Choose an audio output device, then click \"Start session\"",
                    ]
                };
                empty_state(ui, tr(lang, "尚未开始会话", "No active session"), &lines);
            });
            return;
        };
        let st = receiver.status();
        let state_text = i18n::receiver_state(lang, st.state);
        let state_color = match st.state {
            crate::receiver_session::ReceiverState::Connected => palette::GREEN,
            crate::receiver_session::ReceiverState::Reconnecting => palette::AMBER,
            crate::receiver_session::ReceiverState::Connecting => palette::VIOLET,
        };
        let sync_color = if st.sync_error_ms.abs() <= 15 {
            palette::GREEN
        } else if st.sync_error_ms.abs() <= 40 {
            palette::AMBER
        } else {
            palette::RED
        };
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr(lang, "会话状态", "Session status"))
                        .size(15.0)
                        .strong()
                        .color(palette::TEXT),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    status_chip(ui, state_text, state_color);
                });
            });
            ui.add_space(12.0);
            tile_row(
                ui,
                &[
                    Tile {
                        label: tr(lang, "延迟 D", "Delay D"),
                        value: format!("{}", st.delay_ms),
                        unit: "ms",
                        color: palette::ACCENT,
                    },
                    Tile {
                        label: "RTT",
                        value: format!("{}", st.rtt_ms),
                        unit: "ms",
                        color: palette::TEXT,
                    },
                    Tile {
                        label: tr(lang, "缓冲帧数", "Buffered"),
                        value: format!("{}", st.buffered_frames),
                        unit: tr(lang, "帧", "frames"),
                        color: palette::TEXT,
                    },
                ],
            );
            tile_row(
                ui,
                &[
                    Tile {
                        label: tr(lang, "建议延迟", "Suggested"),
                        value: format!("{}", st.suggested_delay_ms),
                        unit: "ms",
                        color: palette::TEXT,
                    },
                    Tile {
                        label: tr(lang, "同步误差", "Sync error"),
                        value: format!("{}", st.sync_error_ms),
                        unit: "ms",
                        color: sync_color,
                    },
                    Tile {
                        label: tr(lang, "抖动", "Jitter"),
                        value: format!("{}", st.jitter_ms),
                        unit: "ms",
                        color: palette::TEXT,
                    },
                ],
            );
            if !st.message.is_empty() {
                ui.add_space(4.0);
                let msg = i18n::localize_text(lang, &st.message);
                let text = match lang {
                    Lang::Zh => format!("提示：{msg}"),
                    Lang::En => format!("Notice: {msg}"),
                };
                banner(ui, &text, palette::AMBER);
            }
            divider(ui);
            let frames = tr(lang, "帧", "frames");
            let quality = i18n::quality_name(lang, st.quality).to_string();
            let transport = i18n::transport_text(lang, &st.multicast_text);
            let rows: Vec<(&str, String, Color32)> = vec![
                (
                    tr(lang, "时钟同步", "Clock sync"),
                    if st.clock_ready {
                        tr(lang, "已就绪", "Ready").to_string()
                    } else {
                        tr(lang, "同步中…", "Syncing…").to_string()
                    },
                    if st.clock_ready { palette::GREEN } else { palette::AMBER },
                ),
                (tr(lang, "当前音质", "Quality"), quality, palette::TEXT),
                (
                    tr(lang, "编码 / 码率", "Codec / bitrate"),
                    format!("{} · {} kbps · {} ms", st.codec_name, st.bitrate_kbps, st.frame_duration_ms),
                    palette::TEXT,
                ),
                (tr(lang, "传输方式", "Transport"), transport, palette::TEXT),
                (
                    tr(lang, "已接收 / 已播放", "Received / played"),
                    format!("{} / {} {}", st.received_frames, st.played_frames, frames),
                    palette::TEXT,
                ),
                (
                    tr(lang, "迟到 / 丢包", "Late / lost"),
                    format!("{} / {} {}", st.late_frames, st.loss_frames, frames),
                    palette::TEXT,
                ),
                (
                    tr(lang, "欠载 / 重连", "Underruns / reconnects"),
                    format!("{} / {}", st.underruns, st.reconnect_count),
                    palette::TEXT,
                ),
                (
                    tr(lang, "本机地址", "Local address"),
                    format!("{}:{}", st.local_ip, st.local_port),
                    palette::TEXT,
                ),
                (tr(lang, "源地址", "Source address"), st.source_text.clone(), palette::TEXT),
                ("peerId", format!("{}", st.peer_id), palette::TEXT),
            ];
            info_list(ui, &rows);
        });
    }
}

// ---------- 发送端页面 ----------

impl AudioSyncApp {
    fn ui_source(&mut self, ui: &mut egui::Ui, wide: bool) {
        let running = self.engine.source.is_some();
        if wide {
            let total = ui.available_width();
            let left_w = 408.0_f32.min((total - 16.0) * 0.44).max(340.0);
            let right_w = (total - left_w - 16.0).max(240.0);
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(left_w);
                    self.source_left(ui, running);
                });
                ui.add_space(16.0);
                ui.vertical(|ui| {
                    ui.set_width(right_w);
                    self.source_right(ui);
                });
            });
        } else {
            self.source_left(ui, running);
            self.source_right(ui);
        }
    }

    fn source_left(&mut self, ui: &mut egui::Ui, running: bool) {
        let lang = self.lang;
        card(ui, |ui| {
            card_header(ui, tr(lang, "会话设置", "Session settings"));
            if running {
                ui.label(
                    RichText::new(tr(
                        lang,
                        "会话运行中，修改设置需先停止会话",
                        "Session running — stop the session to change settings",
                    ))
                    .size(11.5)
                    .color(palette::AMBER),
                );
                ui.add_space(6.0);
            }
            ui.add_enabled_ui(!running, |ui| {
                field_label(ui, tr(lang, "音质", "Quality"));
                segmented_container(ui, |ui| {
                    for q in AudioQuality::ALL {
                        if painted_toggle(ui, i18n::quality_name(lang, q), self.quality == q, true, 72.0) {
                            self.quality = q;
                        }
                    }
                });
                ui.add_space(5.0);
                let codec_label = if self.quality.is_pcm() {
                    tr(lang, "PCM 直通", "PCM passthrough")
                } else {
                    "Opus"
                };
                let detail = match lang {
                    Lang::Zh => format!(
                        "{} kbps · {} ms / 帧 · {}",
                        self.quality.bitrate_kbps(),
                        self.quality.frame_duration_ms(),
                        codec_label
                    ),
                    Lang::En => format!(
                        "{} kbps · {} ms/frame · {}",
                        self.quality.bitrate_kbps(),
                        self.quality.frame_duration_ms(),
                        codec_label
                    ),
                };
                ui.label(RichText::new(detail).size(11.5).color(palette::MUTED));
                ui.add_space(12.0);

                field_label(ui, tr(lang, "传输方式", "Transport"));
                segmented_container(ui, |ui| {
                    for p in TransportPolicy::ALL {
                        if painted_toggle(ui, i18n::policy_name(lang, p), self.policy == p, true, 84.0) {
                            self.policy = p;
                        }
                    }
                });
                ui.add_space(5.0);
                ui.label(
                    RichText::new(tr(
                        lang,
                        "自动：优先组播，异常自动回退单播",
                        "Auto: prefer multicast, fall back to unicast on errors",
                    ))
                    .size(11.5)
                    .color(palette::MUTED),
                );
                ui.add_space(12.0);

                field_label(ui, tr(lang, "音频采集源", "Audio capture source"));
                segmented_container(ui, |ui| {
                    let sys_label = if cfg!(windows) || self.pulse_available {
                        tr(lang, "系统声音", "System audio")
                    } else {
                        tr(lang, "系统监听", "System monitor")
                    };
                    if painted_toggle(
                        ui,
                        sys_label,
                        self.capture_choice == CaptureChoice::System,
                        true,
                        112.0,
                    ) {
                        self.capture_choice = CaptureChoice::System;
                    }
                    if painted_toggle(
                        ui,
                        tr(lang, "测试音源", "Test tone"),
                        self.capture_choice == CaptureChoice::Tone,
                        true,
                        104.0,
                    ) {
                        self.capture_choice = CaptureChoice::Tone;
                    }
                });
                ui.add_space(10.0);

                if self.capture_choice == CaptureChoice::System {
                    #[cfg(windows)]
                    {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            toggle_switch(ui, &mut self.local_sync, true);
                            ui.label(
                                RichText::new(tr(lang, "本机延迟同步播放", "Local delayed playback"))
                                    .size(13.0)
                                    .color(palette::TEXT),
                            );
                        });
                        ui.add_space(5.0);
                        if self.local_sync {
                            ui.label(
                                RichText::new(tr(
                                    lang,
                                    "按会话延迟 D 在本机延迟播放，使 Windows 本机声音与手机等接收端同步；采集期间会临时压低其他应用的原声音量（默认输出设备），停止会话后自动恢复。",
                                    "Play captured system audio locally after session delay D so this PC stays in sync with phones and other receivers. Other apps' original volume on the default output device is temporarily lowered during capture and restored when the session stops.",
                                ))
                                .size(11.5)
                                .color(palette::MUTED),
                            );
                        } else {
                            let default_label = tr(lang, "默认输出设备", "Default output device");
                            let selected = self
                                .capture_device_index
                                .and_then(|i| self.loopback_devices.get(i).cloned())
                                .map(|d| i18n::device_label(lang, &d))
                                .unwrap_or_else(|| default_label.to_string());
                            full_combo(ui, "loopback_device", selected, |ui| {
                                ui.selectable_value(&mut self.capture_device_index, None, default_label);
                                for (i, d) in self.loopback_devices.iter().enumerate() {
                                    ui.selectable_value(
                                        &mut self.capture_device_index,
                                        Some(i),
                                        i18n::device_label(lang, d),
                                    );
                                }
                            });
                            ui.add_space(5.0);
                            ui.label(
                                RichText::new(tr(
                                    lang,
                                    "未开启本机同步：本机原声立即出声，会比接收端提前约延迟 D，且与其他应用会同时出声。",
                                    "Local sync disabled: this PC's audio plays immediately and will be ahead of receivers by about delay D, mixed with other apps' audio.",
                                ))
                                .size(11.5)
                                .color(palette::MUTED),
                            );
                        }
                    }
                    #[cfg(not(windows))]
                    {
                        // Linux（PulseAudio / PipeWire 可用时）：支持无损本机延迟同步；否则退回普通输入/监听设备
                        if cfg!(target_os = "linux") && self.pulse_available {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                toggle_switch(ui, &mut self.local_sync, true);
                                ui.label(
                                    RichText::new(tr(lang, "本机延迟同步播放", "Local delayed playback"))
                                        .size(13.0)
                                        .color(palette::TEXT),
                                );
                            });
                            ui.add_space(5.0);
                            if self.local_sync {
                                ui.label(
                                    RichText::new(tr(
                                        lang,
                                        "按会话延迟 D 在本机延迟播放，使本机声音与手机等接收端同步；会话期间通过临时虚拟同步设备无损接管其他应用音频，停止后自动恢复。",
                                        "Play locally after session delay D so this device stays in sync with phones and other receivers. During the session, other apps' audio is routed losslessly through a temporary virtual sync device and restored when the session stops.",
                                    ))
                                        .size(11.5)
                                        .color(palette::MUTED),
                                );
                            } else {
                                let default_label = tr(lang, "默认输出设备", "Default output device");
                                let selected = self
                                    .sink_device
                                    .clone()
                                    .unwrap_or_else(|| default_label.to_string());
                                full_combo(ui, "pulse_loopback_device", selected, |ui| {
                                    ui.selectable_value(&mut self.sink_device, None, default_label);
                                    for d in &self.sink_devices {
                                        ui.selectable_value(&mut self.sink_device, Some(d.clone()), d);
                                    }
                                });
                                ui.add_space(5.0);
                                ui.label(
                                    RichText::new(tr(
                                        lang,
                                        "未开启本机同步：直接采集所选输出设备的系统声音，本机原声立即出声，会比接收端提前约延迟 D。",
                                        "Local sync disabled: system audio is captured directly from the selected output device; local audio plays immediately and will be ahead of receivers by about delay D.",
                                    ))
                                        .size(11.5)
                                        .color(palette::MUTED),
                                );
                            }
                        } else {
                            let default_label = tr(lang, "默认输入设备", "Default input device");
                            let selected = self
                                .input_device
                                .clone()
                                .unwrap_or_else(|| default_label.to_string());
                            full_combo(ui, "monitor_device", selected, |ui| {
                                ui.selectable_value(&mut self.input_device, None, default_label);
                                for d in &self.input_devices {
                                    ui.selectable_value(&mut self.input_device, Some(d.clone()), d);
                                }
                            });
                            ui.add_space(5.0);
                            ui.label(
                                RichText::new(tr(
                                    lang,
                                    "Linux 请选择「Monitor of …」监听源以采集系统声音（PulseAudio / PipeWire）。",
                                    "On Linux choose a \"Monitor of ...\" source to capture system audio (PulseAudio / PipeWire).",
                                ))
                                    .size(11.5)
                                    .color(palette::MUTED),
                            );
                        }
                    }
                } else {
                    ui.label(
                        RichText::new(tr(
                            lang,
                            "内置 440Hz / 660Hz 测试音源，用于验证链路与同步，不采集系统声音或麦克风。",
                            "Built-in 440Hz / 660Hz test tone for link and sync verification; does not capture system audio or a microphone.",
                        ))
                        .size(11.5)
                        .color(palette::MUTED),
                    );
                }
                ui.add_space(12.0);

                field_label(ui, tr(lang, "设备名", "Device name"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.device_name)
                        .desired_width(f32::INFINITY)
                        .margin(Margin::symmetric(10, 8))
                        .hint_text(tr(
                            lang,
                            "显示在接收端自动发现列表中的名称",
                            "Name shown in receivers' discovery list",
                        )),
                );
            });

            ui.add_space(14.0);
            ui.horizontal(|ui| {
                if painted_button(
                    ui,
                    tr(lang, "开始会话", "Start session"),
                    BtnKind::Primary,
                    !running,
                    128.0,
                ) {
                    self.start_source();
                }
                if painted_button(
                    ui,
                    tr(lang, "停止会话", "Stop session"),
                    BtnKind::Danger,
                    running,
                    112.0,
                ) {
                    self.engine.stop_source();
                    self.ui_error.clear();
                }
            });
        });
    }

    fn source_right(&self, ui: &mut egui::Ui) {
        let lang = self.lang;
        let Some(source) = self.engine.source.as_ref() else {
            card(ui, |ui| {
                card_header(ui, tr(lang, "会话状态", "Session status"));
                let lines: [&str; 2] = if lang == Lang::Zh {
                    [
                        "在左侧选择音质、传输方式与采集源",
                        "点击「开始会话」后，接收端可通过自动发现或地址连接",
                    ]
                } else {
                    [
                        "Choose quality, transport, and capture source on the left",
                        "After clicking \"Start session\", receivers can connect via discovery or address",
                    ]
                };
                empty_state(ui, tr(lang, "尚未开始会话", "No active session"), &lines);
            });
            return;
        };
        let st = source.status();
        let (recv_color, recv_text) = if st.receiver_count > 0 {
            (
                palette::GREEN,
                match lang {
                    Lang::Zh => format!("已连接 {} 台", st.receiver_count),
                    Lang::En => format!("{} connected", st.receiver_count),
                },
            )
        } else {
            (
                palette::AMBER,
                tr(lang, "等待接收端", "Waiting for receivers").to_string(),
            )
        };
        let drop_color = if st.dropped_frames > 0 {
            palette::AMBER
        } else {
            palette::TEXT
        };
        let sync_color = if st.local_monitor {
            palette::GREEN
        } else {
            palette::MUTED
        };
        let duck_color = if st.ducked_sessions > 0 {
            palette::AMBER
        } else {
            palette::MUTED
        };
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr(lang, "会话状态", "Session status"))
                        .size(15.0)
                        .strong()
                        .color(palette::TEXT),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    status_chip(ui, &recv_text, recv_color);
                });
            });
            ui.add_space(12.0);
            tile_row(
                ui,
                &[
                    Tile {
                        label: tr(lang, "延迟 D", "Delay D"),
                        value: format!("{}", st.delay_ms),
                        unit: "ms",
                        color: palette::ACCENT,
                    },
                    Tile {
                        label: tr(lang, "接收端", "Receivers"),
                        value: format!("{}", st.receiver_count),
                        unit: tr(lang, "台", ""),
                        color: if st.receiver_count > 0 { palette::GREEN } else { palette::MUTED },
                    },
                    Tile {
                        label: tr(lang, "已发送帧", "Sent"),
                        value: format!("{}", st.sent_frames),
                        unit: tr(lang, "帧", "frames"),
                        color: palette::TEXT,
                    },
                ],
            );
            tile_row(
                ui,
                &[
                    Tile {
                        label: tr(lang, "丢帧", "Dropped"),
                        value: format!("{}", st.dropped_frames),
                        unit: tr(lang, "帧", "frames"),
                        color: drop_color,
                    },
                    Tile {
                        label: tr(lang, "本机同步", "Local sync"),
                        value: if st.local_monitor {
                            tr(lang, "已开启", "On").to_string()
                        } else {
                            tr(lang, "未开启", "Off").to_string()
                        },
                        unit: "",
                        color: sync_color,
                    },
                    Tile {
                        label: if cfg!(windows) {
                            tr(lang, "压低应用", "Ducked apps")
                        } else {
                            tr(lang, "接管应用", "Routed apps")
                        },
                        value: format!("{}", st.ducked_sessions),
                        unit: tr(lang, "个", "apps"),
                        color: duck_color,
                    },
                ],
            );
            if !st.message.is_empty() {
                ui.add_space(4.0);
                let msg = i18n::localize_text(lang, &st.message);
                banner(ui, &msg, palette::AMBER);
            }
            divider(ui);
            let quality = i18n::quality_name(lang, st.quality).to_string();
            let transport = i18n::transport_text(lang, &st.multicast_text);
            let rows: Vec<(&str, String, Color32)> = vec![
                (tr(lang, "当前音质", "Quality"), quality, palette::TEXT),
                (
                    tr(lang, "编码 / 码率", "Codec / bitrate"),
                    format!("{} · {} kbps · {} ms", st.codec_name, st.bitrate_kbps, st.frame_duration_ms),
                    palette::TEXT,
                ),
                (tr(lang, "传输方式", "Transport"), transport, palette::TEXT),
                (
                    tr(lang, "本机地址", "Local address"),
                    format!("{}:{}", st.local_ip, st.audio_port),
                    palette::TEXT,
                ),
                (tr(lang, "设备名", "Device name"), st.device_name.clone(), palette::TEXT),
            ];
            info_list(ui, &rows);
            ui.add_space(2.0);
            ui.label(
                RichText::new(tr(lang, "采集源", "Capture source"))
                    .size(11.5)
                    .color(palette::MUTED),
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new(i18n::capture_label(lang, &st.capture_label))
                    .size(12.5)
                    .color(palette::TEXT),
            );
        });

        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr(lang, "接收端列表", "Receivers"))
                        .size(15.0)
                        .strong()
                        .color(palette::TEXT),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let count_text = match lang {
                        Lang::Zh => format!("{} 台", st.peers.len()),
                        Lang::En => format!("{}", st.peers.len()),
                    };
                    status_chip(
                        ui,
                        &count_text,
                        if st.peers.is_empty() { palette::MUTED } else { palette::GREEN },
                    );
                });
            });
            ui.add_space(10.0);
            if st.peers.is_empty() {
                ui.label(
                    RichText::new(tr(
                        lang,
                        "暂无接收端：请在 Android 接收端中自动发现本机，或手动输入上方「本机地址」连接。",
                        "No receivers yet: discover this PC in the Android receiver app, or enter the local address above manually.",
                    ))
                    .size(12.5)
                    .color(palette::MUTED),
                );
                return;
            }
            for p in &st.peers {
                egui::Frame::NONE
                    .fill(palette::SURFACE_2)
                    .stroke(Stroke::new(1.0, palette::BORDER_SOFT))
                    .corner_radius(10)
                    .inner_margin(Margin::symmetric(12, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("#{}", p.peer_id))
                                    .size(12.5)
                                    .color(palette::MUTED),
                            );
                            ui.label(
                                RichText::new(p.address.to_string())
                                    .size(13.0)
                                    .strong()
                                    .color(palette::TEXT),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                status_chip(
                                    ui,
                                    if p.mcast_confirmed {
                                        tr(lang, "组播已确认", "Multicast confirmed")
                                    } else {
                                        tr(lang, "组播未确认", "Multicast unconfirmed")
                                    },
                                    if p.mcast_confirmed { palette::GREEN } else { palette::AMBER },
                                );
                            });
                        });
                        ui.add_space(5.0);
                        let detail = match lang {
                            Lang::Zh => format!(
                                "RTT {} ms · 丢帧 {} · 迟到 {} · 缓冲 {} 帧 · 组播窗 {} 帧",
                                p.rtt_ms, p.loss_frames, p.late_frames, p.buffered_frames, p.multicast_rx_frames
                            ),
                            Lang::En => format!(
                                "RTT {} ms · Lost {} · Late {} · Buffered {} frames · Multicast window {} frames",
                                p.rtt_ms, p.loss_frames, p.late_frames, p.buffered_frames, p.multicast_rx_frames
                            ),
                        };
                        ui.label(RichText::new(detail).size(11.5).color(palette::MUTED));
                    });
                ui.add_space(8.0);
            }
        });
    }
}

/// 从系统路径加载中文字体（Linux 优先 `fc-match` 动态发现，再回退常见路径；Windows 微软雅黑/黑体/宋体）。
fn install_cjk_fonts(ctx: &egui::Context) {
    let apply_font = |bytes: Vec<u8>| {
        let mut fonts = egui::FontDefinitions::default();
        fonts
            .font_data
            .insert("cjk".to_owned(), Arc::new(egui::FontData::from_owned(bytes)));
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "cjk".to_owned());
        fonts
            .families
            .entry(egui::FontFamily::Monospace)
            .or_default()
            .push("cjk".to_owned());
        ctx.set_fonts(fonts);
    };

    #[cfg(target_os = "linux")]
    for query in [":lang=zh-cn", ":lang=zh"] {
        if let Ok(out) = std::process::Command::new("fc-match")
            .args([query, "-f", "%{file}"])
            .output()
        {
            if out.status.success() {
                let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !path.is_empty() {
                    if let Ok(bytes) = std::fs::read(&path) {
                        apply_font(bytes);
                        return;
                    }
                }
            }
        }
    }

    let candidates = [
        "C:\\Windows\\Fonts\\msyh.ttc",
        "C:\\Windows\\Fonts\\msyh.ttf",
        "C:\\Windows\\Fonts\\simhei.ttf",
        "C:\\Windows\\Fonts\\simsun.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
        "/usr/share/fonts/wenquanyi/wqy-microhei/wqy-microhei.ttc",
        "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
        "/usr/share/fonts/truetype/arphic/uming.ttc",
    ];
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            apply_font(bytes);
            return;
        }
    }
}

/// 启动图形界面。
pub fn run_gui() -> eframe::Result {
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1020.0, 760.0])
        .with_min_inner_size([880.0, 620.0])
        .with_app_id("io.github.tanggetian.audiosync")
        .with_title("Audio Sync for desktop");
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/app.png")) {
        viewport = viewport.with_icon(Arc::new(icon));
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "Audio Sync for desktop",
        options,
        Box::new(|cc| Ok(Box::new(AudioSyncApp::new(cc)))),
    )
}

/// 供外部展示的采集描述包装（保持与引擎一致的文案）。
pub fn capture_label(cfg: &CaptureConfig) -> String {
    describe_capture(cfg)
}
