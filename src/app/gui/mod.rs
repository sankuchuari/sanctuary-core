//! # 原生 Material 3 服务端桌面 GUI 模块
//!
//! 直接在服务端进程内通过 `eframe` / `egui` 渲染原生桌面管理界面，不使用任何 HTTP
//! GET / POST 套壳通信：
//! - **日志**：直接订阅 [`crate::logger`] 内存环形缓冲区与实时广播流，按正常（绿）、
//!   运行错误（黄）、运行异常（红）三色规范展示；
//! - **设置**：包含 **界面设置**（日/夜间切换、与网页端一致的自定义空间色调、日志字号与
//!   自动换行，持久化到 `gui_setting.json`）与 **配置设置**（直接读写磁盘上的
//!   `setting.json` 与 `owner_source/zone_setting.toml`，支持宽窄屏自适应布局与多行自动拉长）；
//! - **关于**：简明展示运行平台、版本与版权信息，并提供系统浏览器直达 GitHub 仓库按钮。

mod browser_worker;
mod config_schema;
mod pages;
mod platform;
mod theme;
mod widgets;

pub(crate) use platform::build_app_icon_data;
pub use theme::{DEFAULT_HUE, HUE_PRESETS, M3Palette, hsl};
pub(crate) use theme::{
    apply_m3_theme, font_medium, font_mono, font_regular, install_cjk_fonts, install_m3_spacing,
    m3_card,
};
pub(crate) use widgets::{ButtonVariant, draw_m3_badge, draw_m3_pill_button, draw_m3_switch};

use crate::config;
use crate::logger::{self, LogEntry, MAX_LOG_HISTORY};
use browser_worker::{BrowserCommand, BrowserEvent, spawn_browser_worker};
use config_schema::{
    ConfigField, LanguageChoice, load_app_setting_fields, load_zone_setting_fields,
};
use egui::{
    Align2, Color32, Context, CursorIcon, Frame, Margin, Pos2, Rect, Rounding, Sense, Stroke,
    TextureHandle, Ui, Vec2, Visuals,
};
#[cfg(not(target_os = "macos"))]
use platform::draw_sidebar_drag_strip;
#[cfg(target_os = "macos")]
use platform::draw_window_controls;
#[cfg(target_os = "linux")]
use platform::linux_window_rounding;
use platform::{
    draw_sidebar_app_icon, draw_windows_caption_buttons, handle_frameless_window_resize,
    load_project_sidebar_icon, macos_native, windows_native,
};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use theme::{animate_button_state, apply_animated_state};
use tokio::sync::broadcast;
use widgets::{
    draw_theme_orb_button, paint_doc_icon, paint_gear_icon, paint_globe_icon, paint_info_icon,
};

/// Sanctuary Core 官方 GitHub 仓库地址。
pub const GITHUB_REPO_URL: &str = "https://github.com/sankuchuari/sanctuary-core";

/// Sanctuary Core 官方 GitHub 问题反馈地址。
pub const GITHUB_ISSUES_NEW_URL: &str = "https://github.com/sankuchuari/sanctuary-core/issues/new";

/// GUI 本地持久化配置文件名（存放在运行期根目录）。
const GUI_SETTING_FILE: &str = "gui_setting.json";

/// 原生 GUI 界面设置（持久化至 `gui_setting.json`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuiSetting {
    /// 是否启用夜间模式（默认 `false` 日间模式）。
    #[serde(default)]
    pub dark: bool,
    /// 界面主色相角度（`0.0..=360.0`，默认 `32.0`）。
    #[serde(default = "default_hue")]
    pub hue: f32,
    /// 日志字号（`10.0..=20.0`，默认 `12.0`）。
    #[serde(default = "default_log_font_size")]
    pub log_font_size: f32,
    /// 日志是否自动换行（默认 `true`）。
    #[serde(default = "default_true")]
    pub log_wrap: bool,
}

fn default_hue() -> f32 {
    DEFAULT_HUE
}

fn default_log_font_size() -> f32 {
    12.0
}

fn default_true() -> bool {
    true
}

impl Default for GuiSetting {
    fn default() -> Self {
        Self {
            dark: false,
            hue: DEFAULT_HUE,
            log_font_size: 12.0,
            log_wrap: true,
        }
    }
}

impl GuiSetting {
    fn file_path() -> PathBuf {
        crate::paths::config_dir().join(GUI_SETTING_FILE)
    }

    fn load() -> Self {
        let path = Self::file_path();
        let mut s = std::fs::read_to_string(&path)
            .ok()
            .and_then(|txt| serde_json::from_str::<Self>(&txt).ok())
            .unwrap_or_default();
        s.hue = s.hue.rem_euclid(360.0);
        s.log_font_size = s.log_font_size.clamp(10.0, 20.0).round();
        s
    }

    fn save(&self) {
        let path = Self::file_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, json);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NavTab {
    Logs,
    Browser,
    Settings,
    About,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsSubTab {
    Appearance,
    Config,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LogLevelFilter {
    All,
    Info,
    Error,
    Exception,
}

#[derive(Debug, Clone)]
enum StatusNotice {
    Ok(String),
    Err(String),
}

struct SanctuaryGuiApp {
    gui_setting: GuiSetting,
    language_choice: LanguageChoice,
    system_lang: config::UiLang,
    applied_theme_key: (i32, i32),
    applied_os_dark: Option<bool>,
    last_surface: Color32,
    dark_t: f32,
    dark_anim_from: f32,
    dark_anim_start: Option<Instant>,
    macos_window_synced: bool,
    macos_menu_named: bool,
    macos_dock_named: bool,
    active_tab: NavTab,
    settings_sub: SettingsSubTab,
    app_icon_texture: Option<TextureHandle>,
    logs: VecDeque<LogEntry>,
    log_rx: broadcast::Receiver<LogEntry>,
    log_search: String,
    log_level_filter: LogLevelFilter,
    log_auto_scroll: bool,
    log_copied_hint: bool,
    app_fields: Vec<ConfigField>,
    zone_fields: Vec<ConfigField>,
    config_search: String,
    config_notice: Option<StatusNotice>,
    about_notice: Option<StatusNotice>,
    feedback_dialog_open: bool,
    browser_cmd_tx: std::sync::mpsc::Sender<BrowserCommand>,
    browser_evt_rx: std::sync::mpsc::Receiver<BrowserEvent>,
    browser_texture: Option<TextureHandle>,
    browser_frame_size: (u32, u32),
    browser_url_input: String,
    browser_synced_url: String,
    browser_text_input: String,
    browser_notice: Option<StatusNotice>,
    browser_capture_in_flight: bool,
    browser_last_capture: Instant,
}

impl SanctuaryGuiApp {
    fn is_zh(&self) -> bool {
        match self.language_choice {
            LanguageChoice::Zh => true,
            LanguageChoice::En => false,
            LanguageChoice::Auto => self.system_lang.is_zh(),
        }
    }

    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        install_cjk_fonts(&cc.egui_ctx);
        let gui_setting = GuiSetting::load();
        let language_choice = LanguageChoice::from_setting(&config::setting_language_raw());
        let system_lang = config::detect_system_ui_lang();
        let init_dark_t = if gui_setting.dark { 1.0 } else { 0.0 };
        let palette = M3Palette::from_hue_blend(gui_setting.hue, init_dark_t);
        install_m3_spacing(&cc.egui_ctx);
        apply_m3_theme(&cc.egui_ctx, &palette);

        let app_icon_texture = load_project_sidebar_icon(&cc.egui_ctx);
        let log_rx = logger::subscribe();
        let initial_logs: VecDeque<LogEntry> = logger::recent(MAX_LOG_HISTORY).into();
        let app_fields = load_app_setting_fields();
        let zone_fields = load_zone_setting_fields();
        let (browser_cmd_tx, browser_evt_rx) = spawn_browser_worker();
        let default_browser_url = {
            let u = config::qzone_base_url();
            if u.is_empty() {
                "https://user.qzone.qq.com".to_string()
            } else {
                u
            }
        };

        Self {
            applied_theme_key: (
                (init_dark_t * 1000.0) as i32,
                gui_setting.hue.round() as i32,
            ),
            applied_os_dark: None,
            last_surface: palette.surface,
            dark_t: init_dark_t,
            dark_anim_from: init_dark_t,
            dark_anim_start: None,
            macos_window_synced: false,
            macos_menu_named: false,
            macos_dock_named: false,
            gui_setting,
            language_choice,
            system_lang,
            active_tab: NavTab::Logs,
            settings_sub: SettingsSubTab::Appearance,
            app_icon_texture,
            logs: initial_logs,
            log_rx,
            log_search: String::new(),
            log_level_filter: LogLevelFilter::All,
            log_auto_scroll: true,
            log_copied_hint: false,
            app_fields,
            zone_fields,
            config_search: String::new(),
            config_notice: None,
            about_notice: None,
            feedback_dialog_open: false,
            browser_cmd_tx,
            browser_evt_rx,
            browser_texture: None,
            browser_frame_size: (1280, 860),
            browser_url_input: default_browser_url,
            browser_synced_url: String::new(),
            browser_text_input: String::new(),
            browser_notice: None,
            browser_capture_in_flight: false,
            browser_last_capture: Instant::now() - Duration::from_secs(5),
        }
    }

    fn drain_logs(&mut self) {
        loop {
            match self.log_rx.try_recv() {
                Ok(entry) => {
                    if self.logs.back().is_some_and(|last| last.id == entry.id) {
                        continue;
                    }
                    if self.logs.len() >= MAX_LOG_HISTORY {
                        self.logs.pop_front();
                    }
                    self.logs.push_back(entry);
                }
                Err(broadcast::error::TryRecvError::Lagged(_)) => {
                    self.logs = logger::recent(MAX_LOG_HISTORY).into();
                    break;
                }
                Err(broadcast::error::TryRecvError::Empty)
                | Err(broadcast::error::TryRecvError::Closed) => break,
            }
        }
    }

    fn sync_theme_if_needed(&mut self, ctx: &Context) -> (M3Palette, bool) {
        const THEME_ANIM_DURATION_SECS: f32 = 0.38;
        let target = if self.gui_setting.dark { 1.0 } else { 0.0 };
        let animating = if let Some(started) = self.dark_anim_start {
            let linear =
                (started.elapsed().as_secs_f32() / THEME_ANIM_DURATION_SECS).clamp(0.0, 1.0);
            let smooth = linear * linear * (3.0 - 2.0 * linear);
            self.dark_t = self.dark_anim_from + (target - self.dark_anim_from) * smooth;
            if linear >= 1.0 {
                self.dark_t = target;
                self.dark_anim_start = None;
                false
            } else {
                true
            }
        } else {
            self.dark_t = target;
            false
        };

        let p = M3Palette::from_hue_blend(self.gui_setting.hue, self.dark_t);
        self.last_surface = p.surface;

        if !self.macos_menu_named {
            self.macos_menu_named = macos_native::set_app_menu_name("Sanctuary Core");
        }
        if !self.macos_dock_named {
            self.macos_dock_named = macos_native::set_dock_display_name("Sanctuary Core");
        }

        let key = (
            (self.dark_t * 1000.0).round() as i32,
            self.gui_setting.hue.round() as i32,
        );
        if key != self.applied_theme_key {
            apply_m3_theme(ctx, &p);
            self.applied_theme_key = key;
        }

        // 仅在首次启动或日夜渐变完全结束后同步原生窗口外观与底色（macOS NSWindow / Windows DWM），
        // 避免动画期间触发系统窗口同步重绘导致掉帧卡顿。
        if !animating
            && (self.applied_os_dark != Some(self.gui_setting.dark) || !self.macos_window_synced)
        {
            let sys_theme = if self.gui_setting.dark {
                egui::SystemTheme::Dark
            } else {
                egui::SystemTheme::Light
            };
            ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(sys_theme));
            macos_native::sync_window_surface(p.surface);
            windows_native::sync_window_surface(p.surface, self.gui_setting.dark);
            self.applied_os_dark = Some(self.gui_setting.dark);
            self.macos_window_synced = true;
        }
        (p, animating)
    }

    fn draw_nav_drawer(&mut self, ui: &mut Ui, p: &M3Palette) {
        // macOS：悬浮卡片左上角自绘红黄绿窗口控制按钮；
        // Windows / Linux：无边框窗口，侧栏保留顶部拖拽条，窗口控制按钮位于右上角
        #[cfg(target_os = "macos")]
        {
            draw_window_controls(ui);
            ui.add_space(12.0);
        }
        #[cfg(not(target_os = "macos"))]
        {
            draw_sidebar_drag_strip(ui);
            ui.add_space(6.0);
        }

        // 居中圆形项目图标（基于 project_icon.jpg 主体裁切并做抗锯齿圆形遮罩）
        ui.vertical_centered(|ui| {
            draw_sidebar_app_icon(ui, p, self.app_icon_texture.as_ref());
        });
        ui.add_space(18.0);

        let is_zh = self.is_zh();
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            self.nav_item(ui, p, NavTab::Logs, if is_zh { "日志" } else { "Logs" });
            ui.add_space(6.0);
            self.nav_item(
                ui,
                p,
                NavTab::Browser,
                if is_zh { "浏览器" } else { "Browser" },
            );
            ui.add_space(6.0);
            self.nav_item(
                ui,
                p,
                NavTab::Settings,
                if is_zh { "设置" } else { "Settings" },
            );
            ui.add_space(6.0);
            self.nav_item(ui, p, NavTab::About, if is_zh { "关于" } else { "About" });
        });

        // 侧栏左下角日 / 夜间圆点切换按钮（显式定位在卡片内边距左下角，避免 bottom_up + horizontal 行高裁剪）
        let orb_size = 38.0;
        let orb_rect = Rect::from_min_size(
            Pos2::new(
                ui.max_rect().left() + 4.0,
                ui.max_rect().bottom() - orb_size - 2.0,
            ),
            Vec2::splat(orb_size),
        );
        let orb_clicked = ui
            .allocate_new_ui(egui::UiBuilder::new().max_rect(orb_rect), |ui| {
                draw_theme_orb_button(ui, p, self.gui_setting.dark, is_zh).clicked()
            })
            .inner;
        if orb_clicked {
            self.gui_setting.dark = !self.gui_setting.dark;
            self.dark_anim_from = self.dark_t;
            self.dark_anim_start = Some(Instant::now());
            ui.ctx().request_repaint();
            let to_save = self.gui_setting.clone();
            std::thread::spawn(move || to_save.save());
        }
    }

    fn nav_item(&mut self, ui: &mut Ui, p: &M3Palette, tab: NavTab, label: &str) {
        let active = self.active_tab == tab;
        let desired = Vec2::new(ui.available_width(), 44.0);
        let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
        let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
        if resp.clicked() {
            self.active_tab = tab;
        }

        let (hover_t, press_t) = animate_button_state(
            ui.ctx(),
            resp.id,
            resp.hovered(),
            resp.is_pointer_button_down_on(),
        );
        let painter = ui.painter();
        let rounding = Rounding::same(22.0);
        let base_fill = if active {
            p.secondary_container
        } else {
            Color32::TRANSPARENT
        };
        let fill = apply_animated_state(base_fill, p, hover_t, press_t);
        if fill != Color32::TRANSPARENT {
            painter.rect_filled(rect, rounding, fill);
        }

        let fg = if active {
            p.on_secondary_container
        } else {
            p.on_surface
        };

        let icon_center = Pos2::new(rect.left() + 26.0, rect.center().y);
        match tab {
            NavTab::Logs => paint_doc_icon(painter, icon_center, 18.0, fg),
            NavTab::Browser => paint_globe_icon(painter, icon_center, 18.0, fg),
            NavTab::Settings => paint_gear_icon(painter, icon_center, 18.0, fg),
            NavTab::About => paint_info_icon(painter, icon_center, 18.0, fg),
        }

        painter.text(
            Pos2::new(rect.left() + 48.0, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            if active {
                font_medium(14.5)
            } else {
                font_regular(14.5)
            },
            fg,
        );

        // 当 QZone Sync 等待扫码/登录验证时，在「浏览器」导航项右侧显示醒目提示圆点
        if tab == NavTab::Browser && crate::sync::qzone_sync::chromium_status_snapshot().needs_login
        {
            painter.circle_filled(
                Pos2::new(rect.right() - 16.0, rect.center().y),
                4.5,
                p.log_warn_err,
            );
        }
    }
}

impl eframe::App for SanctuaryGuiApp {
    fn clear_color(&self, _visuals: &Visuals) -> [f32; 4] {
        #[cfg(target_os = "linux")]
        {
            [0.0, 0.0, 0.0, 0.0]
        }
        #[cfg(not(target_os = "linux"))]
        {
            [
                self.last_surface.r() as f32 / 255.0,
                self.last_surface.g() as f32 / 255.0,
                self.last_surface.b() as f32 / 255.0,
                1.0,
            ]
        }
    }

    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.drain_logs();
        self.drain_browser_events(ctx);
        let (p, theme_animating) = self.sync_theme_if_needed(ctx);
        handle_frameless_window_resize(ctx);

        if theme_animating {
            // 全局日/夜间渐变过渡期间以高帧率重绘，保证丝滑流畅
            ctx.request_repaint();
        } else {
            // 定时轻微刷新以实时接收后台服务端推送日志
            ctx.request_repaint_after(Duration::from_millis(120));
        }

        let drawer_w = if ctx.screen_rect().width() < 640.0 {
            154.0
        } else {
            192.0
        };

        #[cfg(target_os = "linux")]
        {
            // Linux 无边框透明窗口：四角统一圆角与细描边，避免 sctk-adwaita 直角外框突出
            let rounding = linux_window_rounding(ctx);
            let border = if rounding == Rounding::ZERO {
                Stroke::NONE
            } else {
                Stroke::new(1.0_f32, p.outline_variant)
            };
            ctx.layer_painter(egui::LayerId::background()).rect(
                ctx.screen_rect().shrink(0.5),
                rounding,
                p.surface,
                border,
            );
        }

        let panel_fill = if cfg!(target_os = "linux") {
            Color32::TRANSPARENT
        } else {
            p.surface
        };

        egui::SidePanel::left("sanctuary_nav_drawer")
            .resizable(false)
            .show_separator_line(false)
            .exact_width(drawer_w)
            .frame(Frame::none().fill(panel_fill))
            .show(ctx, |ui| {
                // 严格按窗口可视边界计算悬浮圆角侧栏卡片区域，避免底部与边缘裁剪溢出
                let outer = ui.max_rect();
                let card_rect = Rect::from_min_max(
                    Pos2::new(outer.left() + 10.0, outer.top() + 10.0),
                    Pos2::new(outer.right() - 4.0, outer.bottom() - 10.0),
                );
                ui.painter().rect(
                    card_rect,
                    Rounding::same(18.0),
                    p.surface_container,
                    Stroke::new(1.0_f32, p.outline_variant),
                );
                let inner_rect = card_rect.shrink2(Vec2::new(12.0, 12.0));
                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(inner_rect), |ui| {
                    ui.set_clip_rect(inner_rect);
                    self.draw_nav_drawer(ui, &p);
                });
            });

        egui::CentralPanel::default()
            .frame(Frame::none().fill(panel_fill).inner_margin(Margin {
                left: 14.0,
                right: 20.0,
                top: 18.0,
                bottom: 20.0,
            }))
            .show(ctx, |ui| {
                // 右侧内容区顶部窄条同样支持拖拽移动窗口与双击最大化；Windows / Linux 下避开右上角控制按钮区域
                let right_reserved = if cfg!(not(target_os = "macos")) {
                    136.0
                } else {
                    0.0
                };
                let drag_h = if cfg!(not(target_os = "macos")) {
                    28.0
                } else {
                    16.0
                };
                let top_drag = Rect::from_min_size(
                    Pos2::new(ui.max_rect().left(), 0.0),
                    Vec2::new((ui.max_rect().width() - right_reserved).max(0.0), drag_h),
                );
                let drag_resp = ui.interact(
                    top_drag,
                    ui.make_persistent_id("central_drag_bar"),
                    Sense::click_and_drag(),
                );
                if drag_resp.drag_started() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
                if drag_resp.double_clicked() {
                    let is_max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!is_max));
                }

                match self.active_tab {
                    NavTab::Logs => self.draw_logs_page(ui, &p),
                    NavTab::Browser => self.draw_browser_page(ui, &p),
                    NavTab::Settings => self.draw_settings_page(ui, &p),
                    NavTab::About => self.draw_about_page(ui, &p),
                }
            });

        draw_windows_caption_buttons(ctx, &p);
        self.draw_feedback_modal(ctx, &p);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        crate::sync::qzone_sync::shutdown_all_chromium();
    }
}

/// 启动原生 Material 3 服务端桌面 GUI 窗口（必须在主线程调用）。
pub fn run_gui() -> Result<(), String> {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Sanctuary Core")
        .with_app_id("Sanctuary Core")
        .with_title_shown(false)
        .with_titlebar_shown(false)
        .with_titlebar_buttons_shown(false)
        .with_fullsize_content_view(true)
        .with_inner_size([960.0, 660.0])
        .with_min_inner_size([420.0, 420.0]);
    #[cfg(not(target_os = "macos"))]
    {
        // Windows / Linux 下隐藏系统默认标题栏，使用统一的无边框圆角外观与自绘右上角控制按钮
        viewport = viewport.with_decorations(false);
    }
    #[cfg(target_os = "linux")]
    {
        // Linux 下启用透明帧缓冲，由自绘四角圆角背景彻底消除 Wayland CSD 直角外框
        viewport = viewport.with_transparent(true);
    }
    if let Some(icon) = build_app_icon_data() {
        viewport = viewport.with_icon(Arc::new(icon));
    }

    let native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "Sanctuary Core",
        native_options,
        Box::new(|cc| Ok(Box::new(SanctuaryGuiApp::new(cc)))),
    )
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_generation_respects_dark_and_light_modes() {
        let dark = M3Palette::from_hue(32.0, true);
        let light = M3Palette::from_hue(32.0, false);
        assert!(dark.dark);
        assert!(!light.dark);
        assert!(dark.surface.r() < 40);
        assert!(light.surface.r() > 220);
    }

    #[test]
    fn default_gui_setting_matches_web_hue() {
        let s = GuiSetting::default();
        assert!(!s.dark);
        assert!((s.hue - 32.0).abs() < f32::EPSILON);
        assert!((s.log_font_size - 12.0).abs() < f32::EPSILON);
        assert!(s.log_wrap);
    }
}
