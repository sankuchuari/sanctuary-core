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

use crate::config::{self, AppSetting, SocialLink, ZoneSetting};
use crate::logger::{self, LogEntry, MAX_LOG_HISTORY};
use egui::{
    Align, Align2, Color32, ColorImage, Context, CursorIcon, FontData, FontDefinitions, FontFamily,
    FontId, FontTweak, Frame, Layout, Margin, Pos2, Rect, Response, RichText, Rounding, ScrollArea,
    Sense, Shape, Stroke, TextEdit, TextureHandle, TextureOptions, Ui, Vec2, Visuals, epaint::Mesh,
};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

/// Sanctuary Core 官方 GitHub 仓库地址。
pub const GITHUB_REPO_URL: &str = "https://github.com/sankuchuari/sanctuary-core";

/// Sanctuary Core 官方 GitHub 问题反馈地址。
pub const GITHUB_ISSUES_NEW_URL: &str = "https://github.com/sankuchuari/sanctuary-core/issues/new";

/// 默认主题色相（与网页端自定义空间色调默认 `32°` 保持一致）。
pub const DEFAULT_HUE: f32 = 32.0;

/// 精选 Material 3 预设色相（名称, 色相角度）。
pub const HUE_PRESETS: &[(&str, f32)] = &[
    ("默认琥珀", 32.0),
    ("矢车菊蓝", 215.0),
    ("樱花粉", 340.0),
    ("翡翠绿", 150.0),
    ("薰衣草紫", 268.0),
    ("珊瑚红", 10.0),
    ("青瓷青", 184.0),
    ("深海靛", 238.0),
];

/// GUI 本地持久化配置文件名（存放在运行期根目录）。
const GUI_SETTING_FILE: &str = "gui_setting.json";

/// 内置开源等宽字体（Google Roboto Mono，SIL OFL 1.1），零外部运行时依赖。
const EMBEDDED_MONO_REGULAR: &[u8] = include_bytes!("../../assets/fonts/RobotoMono-Regular.ttf");
const EMBEDDED_MONO_BOLD: &[u8] = include_bytes!("../../assets/fonts/RobotoMono-Bold.ttf");

/// 内置项目应用图标（编译期直接嵌入二进制，用于侧栏圆形图标与系统/Dock 圆角图标）。
const EMBEDDED_PROJECT_ICON: &[u8] = include_bytes!("../../project_icon.jpg");

/// 中等字重字体族名称（用于标题、按钮标签与激活态导航项）。
const FONT_MEDIUM: &str = "medium";

/// 粗体等宽字体族名称（用于配置项键名与强调代码片段）。
const FONT_MONO_BOLD: &str = "mono_bold";

pub(crate) fn font_regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub(crate) fn font_medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(Arc::from(FONT_MEDIUM)))
}

pub(crate) fn font_mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

fn font_mono_bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(Arc::from(FONT_MONO_BOLD)))
}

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

/// Material 3 动态色板（支持日/夜间全局平滑渐变插值）。
#[derive(Debug, Clone, Copy)]
pub struct M3Palette {
    pub dark: bool,
    pub dark_t: f32,
    pub hue: f32,
    pub primary: Color32,
    pub on_primary: Color32,
    pub primary_container: Color32,
    pub on_primary_container: Color32,
    pub secondary_container: Color32,
    pub on_secondary_container: Color32,
    pub surface: Color32,
    pub surface_dim: Color32,
    pub surface_container: Color32,
    pub surface_container_high: Color32,
    pub on_surface: Color32,
    pub on_surface_variant: Color32,
    pub outline: Color32,
    pub outline_variant: Color32,
    pub log_info: Color32,
    pub log_warn_err: Color32,
    pub log_exception: Color32,
}

impl M3Palette {
    /// 根据色相角度（`0..=360`）与深浅模式实时生成完整 Material 3 色板。
    pub fn from_hue(hue: f32, dark: bool) -> Self {
        let h = hue.rem_euclid(360.0);
        let h_sec = (h + 24.0).rem_euclid(360.0);
        if dark {
            Self {
                dark: true,
                dark_t: 1.0,
                hue: h,
                primary: hsl(h, 0.76, 0.75),
                on_primary: hsl(h, 0.58, 0.14),
                primary_container: hsl(h, 0.38, 0.25),
                on_primary_container: hsl(h, 0.85, 0.92),
                secondary_container: hsl(h_sec, 0.24, 0.23),
                on_secondary_container: hsl(h_sec, 0.52, 0.90),
                surface: hsl(h, 0.12, 0.08),
                surface_dim: hsl(h, 0.13, 0.06),
                surface_container: hsl(h, 0.13, 0.115),
                surface_container_high: hsl(h, 0.14, 0.165),
                on_surface: Color32::from_rgb(235, 237, 242),
                on_surface_variant: Color32::from_rgb(164, 171, 186),
                outline: hsl(h, 0.14, 0.38),
                outline_variant: hsl(h, 0.14, 0.21),
                log_info: Color32::from_rgb(122, 224, 145),
                log_warn_err: Color32::from_rgb(255, 212, 102),
                log_exception: Color32::from_rgb(255, 114, 114),
            }
        } else {
            Self {
                dark: false,
                dark_t: 0.0,
                hue: h,
                primary: hsl(h, 0.68, 0.41),
                on_primary: Color32::WHITE,
                primary_container: hsl(h, 0.78, 0.90),
                on_primary_container: hsl(h, 0.62, 0.18),
                secondary_container: hsl(h_sec, 0.36, 0.89),
                on_secondary_container: hsl(h_sec, 0.46, 0.17),
                surface: hsl(h, 0.22, 0.985),
                surface_dim: hsl(h, 0.18, 0.95),
                surface_container: hsl(h, 0.22, 0.95),
                surface_container_high: hsl(h, 0.22, 0.905),
                on_surface: Color32::from_rgb(26, 28, 33),
                on_surface_variant: Color32::from_rgb(95, 100, 114),
                outline: hsl(h, 0.15, 0.62),
                outline_variant: hsl(h, 0.18, 0.86),
                log_info: Color32::from_rgb(24, 128, 56),
                log_warn_err: Color32::from_rgb(176, 114, 0),
                log_exception: Color32::from_rgb(207, 34, 46),
            }
        }
    }

    /// 按 `dark_t`（`0.0` 日间 .. `1.0` 夜间）在日/夜两套色板之间做全局平滑渐变插值。
    pub fn from_hue_blend(hue: f32, dark_t: f32) -> Self {
        let t = dark_t.clamp(0.0, 1.0);
        if t <= 0.0005 {
            return Self::from_hue(hue, false);
        }
        if t >= 0.9995 {
            return Self::from_hue(hue, true);
        }
        let l = Self::from_hue(hue, false);
        let d = Self::from_hue(hue, true);
        Self {
            dark: t >= 0.5,
            dark_t: t,
            hue: l.hue,
            primary: lerp_color(l.primary, d.primary, t),
            on_primary: lerp_color(l.on_primary, d.on_primary, t),
            primary_container: lerp_color(l.primary_container, d.primary_container, t),
            on_primary_container: lerp_color(l.on_primary_container, d.on_primary_container, t),
            secondary_container: lerp_color(l.secondary_container, d.secondary_container, t),
            on_secondary_container: lerp_color(
                l.on_secondary_container,
                d.on_secondary_container,
                t,
            ),
            surface: lerp_color(l.surface, d.surface, t),
            surface_dim: lerp_color(l.surface_dim, d.surface_dim, t),
            surface_container: lerp_color(l.surface_container, d.surface_container, t),
            surface_container_high: lerp_color(
                l.surface_container_high,
                d.surface_container_high,
                t,
            ),
            on_surface: lerp_color(l.on_surface, d.on_surface, t),
            on_surface_variant: lerp_color(l.on_surface_variant, d.on_surface_variant, t),
            outline: lerp_color(l.outline, d.outline, t),
            outline_variant: lerp_color(l.outline_variant, d.outline_variant, t),
            log_info: lerp_color(l.log_info, d.log_info, t),
            log_warn_err: lerp_color(l.log_warn_err, d.log_warn_err, t),
            log_exception: lerp_color(l.log_exception, d.log_exception, t),
        }
    }

    fn state_hover(&self) -> Color32 {
        lerp_color(
            Color32::from_black_alpha(13),
            Color32::from_white_alpha(16),
            self.dark_t,
        )
    }

    fn state_press(&self) -> Color32 {
        lerp_color(
            Color32::from_black_alpha(24),
            Color32::from_white_alpha(28),
            self.dark_t,
        )
    }
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let inv = 1.0 - t;
    Color32::from_rgba_unmultiplied(
        (a.r() as f32 * inv + b.r() as f32 * t).round() as u8,
        (a.g() as f32 * inv + b.g() as f32 * t).round() as u8,
        (a.b() as f32 * inv + b.b() as f32 * t).round() as u8,
        (a.a() as f32 * inv + b.a() as f32 * t).round() as u8,
    )
}

/// 将 HSL（`h: 0..360, s: 0..1, l: 0..1`）转换为 `egui::Color32`。
pub fn hsl(h: f32, s: f32, l: f32) -> Color32 {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match ((h.rem_euclid(360.0)) as u32) / 60 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    Color32::from_rgb(
        ((r + m).clamp(0.0, 1.0) * 255.0).round() as u8,
        ((g + m).clamp(0.0, 1.0) * 255.0).round() as u8,
        ((b + m).clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}

fn blend_over(base: Color32, overlay: Color32) -> Color32 {
    let a = overlay.a() as f32 / 255.0;
    let inv = 1.0 - a;
    Color32::from_rgb(
        (base.r() as f32 * inv + overlay.r() as f32 * a).round() as u8,
        (base.g() as f32 * inv + overlay.g() as f32 * a).round() as u8,
        (base.b() as f32 * inv + overlay.b() as f32 * a).round() as u8,
    )
}

fn scale_alpha(color: Color32, factor: f32) -> Color32 {
    let a = (color.a() as f32 * factor.clamp(0.0, 1.0))
        .round()
        .clamp(0.0, 255.0) as u8;
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), a)
}

/// 为按钮悬停与按压提供平滑的渐暗/渐亮过渡系数（hover 0.16s, press 0.10s）。
fn animate_button_state(ctx: &Context, id: egui::Id, hovered: bool, pressed: bool) -> (f32, f32) {
    let hover_t = ctx.animate_bool_with_time(id.with("hover_fade"), hovered, 0.16);
    let press_t = ctx.animate_bool_with_time(id.with("press_fade"), pressed, 0.10);
    (hover_t, press_t)
}

/// 将平滑插值后的悬停/按压状态层叠加到底色上（兼容透明底色）。
fn apply_animated_state(base: Color32, p: &M3Palette, hover_t: f32, press_t: f32) -> Color32 {
    let hover_layer = p.state_hover();
    let press_layer = p.state_press();
    if base == Color32::TRANSPARENT {
        let a_hover = hover_layer.a() as f32 * hover_t.clamp(0.0, 1.0);
        let a_press = press_layer.a() as f32 * press_t.clamp(0.0, 1.0);
        let a = a_hover.max(a_press).round().clamp(0.0, 255.0) as u8;
        if a == 0 {
            Color32::TRANSPARENT
        } else {
            Color32::from_rgba_unmultiplied(hover_layer.r(), hover_layer.g(), hover_layer.b(), a)
        }
    } else {
        let mut color = base;
        if hover_t > 0.001 {
            color = blend_over(color, scale_alpha(hover_layer, hover_t));
        }
        if press_t > 0.001 {
            color = blend_over(color, scale_alpha(press_layer, press_t));
        }
        color
    }
}

pub(crate) fn apply_m3_theme(ctx: &Context, p: &M3Palette) {
    let mut visuals = if p.dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    visuals.panel_fill = p.surface;
    visuals.window_fill = p.surface_container;
    visuals.faint_bg_color = p.surface_container;
    visuals.extreme_bg_color = p.surface_dim;
    visuals.override_text_color = Some(p.on_surface);
    visuals.hyperlink_color = p.primary;
    visuals.selection.bg_fill = p.primary_container;
    visuals.selection.stroke = Stroke::new(1.0_f32, p.primary);
    visuals.window_rounding = Rounding::same(16.0);
    visuals.window_stroke = Stroke::new(1.0_f32, p.outline_variant);
    visuals.menu_rounding = Rounding::same(12.0);
    visuals.text_cursor.stroke = Stroke::new(1.8_f32, p.primary);

    let rounding = Rounding::same(12.0);
    visuals.widgets.noninteractive.bg_fill = p.surface_container;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.outline_variant);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.on_surface);
    visuals.widgets.noninteractive.rounding = rounding;

    visuals.widgets.inactive.bg_fill = p.surface_container_high;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.outline_variant);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.on_surface);
    visuals.widgets.inactive.rounding = rounding;

    visuals.widgets.hovered.bg_fill = blend_over(p.surface_container_high, p.state_hover());
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.outline);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.on_surface);
    visuals.widgets.hovered.rounding = rounding;

    visuals.widgets.active.bg_fill = p.primary_container;
    visuals.widgets.active.bg_stroke = Stroke::new(1.2_f32, p.primary);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, p.on_primary_container);
    visuals.widgets.active.rounding = rounding;

    ctx.set_visuals(visuals);
}

pub(crate) fn install_m3_spacing(ctx: &Context) {
    ctx.style_mut(|style| {
        style.spacing.item_spacing = Vec2::new(8.0, 8.0);
        style.spacing.button_padding = Vec2::new(14.0, 7.0);
        style.spacing.window_margin = Margin::same(16.0);
        style.spacing.scroll = egui::style::ScrollStyle::floating();
    });
}

pub(crate) fn m3_card(p: &M3Palette) -> Frame {
    Frame::none()
        .fill(p.surface_container)
        .stroke(Stroke::new(1.0_f32, p.outline_variant))
        .rounding(Rounding::same(18.0))
        .inner_margin(Margin::same(18.0))
}

/// 解析 TrueType Collection (`.ttc`) 中指定 PostScript 名称对应的子字体索引。
fn find_ttc_face_index(data: &[u8], target_postscript: &str) -> Option<u32> {
    if data.len() < 12 || &data[0..4] != b"ttcf" {
        return None;
    }
    let num_fonts = u32::from_be_bytes([data[8], data[9], data[10], data[11]]) as usize;
    if data.len() < 12 + num_fonts * 4 {
        return None;
    }
    for idx in 0..num_fonts {
        let off_pos = 12 + idx * 4;
        let off = u32::from_be_bytes([
            data[off_pos],
            data[off_pos + 1],
            data[off_pos + 2],
            data[off_pos + 3],
        ]) as usize;
        if off + 12 > data.len() {
            continue;
        }
        let num_tables = u16::from_be_bytes([data[off + 4], data[off + 5]]) as usize;
        let mut name_off = None;
        for t in 0..num_tables {
            let rec = off + 12 + t * 16;
            if rec + 16 > data.len() {
                break;
            }
            if &data[rec..rec + 4] == b"name" {
                name_off = Some(u32::from_be_bytes([
                    data[rec + 8],
                    data[rec + 9],
                    data[rec + 10],
                    data[rec + 11],
                ]) as usize);
                break;
            }
        }
        let Some(noff) = name_off else { continue };
        if noff + 6 > data.len() {
            continue;
        }
        let count = u16::from_be_bytes([data[noff + 2], data[noff + 3]]) as usize;
        let str_off = u16::from_be_bytes([data[noff + 4], data[noff + 5]]) as usize;
        for r in 0..count {
            let rec = noff + 6 + r * 12;
            if rec + 12 > data.len() {
                break;
            }
            let pid = u16::from_be_bytes([data[rec], data[rec + 1]]);
            let nid = u16::from_be_bytes([data[rec + 6], data[rec + 7]]);
            if nid != 6 {
                continue;
            }
            let len = u16::from_be_bytes([data[rec + 8], data[rec + 9]]) as usize;
            let soff = u16::from_be_bytes([data[rec + 10], data[rec + 11]]) as usize;
            let start = noff + str_off + soff;
            let end = start + len;
            if end > data.len() {
                continue;
            }
            let raw = &data[start..end];
            let ps_name = if pid == 0 || pid == 3 {
                let u16s: Vec<u16> = raw
                    .chunks_exact(2)
                    .map(|c| u16::from_be_bytes([c[0], c[1]]))
                    .collect();
                String::from_utf16_lossy(&u16s)
            } else {
                String::from_utf8_lossy(raw).into_owned()
            };
            if ps_name == target_postscript {
                return Some(idx as u32);
            }
        }
    }
    None
}

/// 探测 macOS 上的 PingFang.ttc（兼容旧路径与 macOS AssetsV2 动态资产目录）。
fn find_macos_pingfang_path() -> Option<PathBuf> {
    let direct = Path::new("/System/Library/Fonts/PingFang.ttc");
    if direct.exists() {
        return Some(direct.to_path_buf());
    }
    let assets_root = Path::new("/System/Library/AssetsV2");
    let Ok(entries) = std::fs::read_dir(assets_root) else {
        return None;
    };
    let mut font_dirs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("com_apple_MobileAsset_Font"))
        })
        .collect();
    font_dirs.sort();
    font_dirs.reverse();
    for dir in font_dirs {
        if let Ok(sub_entries) = std::fs::read_dir(&dir) {
            for sub in sub_entries.flatten() {
                let candidate = sub.path().join("AssetData").join("PingFang.ttc");
                if candidate.exists() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

/// 挂载内置开源等宽字体（Google Roboto Mono Regular / Bold）及系统高清晰度中文字体。
pub(crate) fn install_cjk_fonts(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "roboto_mono_regular".to_owned(),
        FontData::from_static(EMBEDDED_MONO_REGULAR),
    );
    fonts.font_data.insert(
        "roboto_mono_bold".to_owned(),
        FontData::from_static(EMBEDDED_MONO_BOLD),
    );
    let mut loaded_regular = false;
    let mut loaded_medium = false;

    // 1. macOS 优先加载 PingFang SC Regular + Medium（精准定位 TTC 子字体索引）
    if let Some(pf_path) = find_macos_pingfang_path() {
        if let Ok(bytes) = std::fs::read(&pf_path) {
            let shared: Arc<[u8]> = Arc::from(bytes);
            if let Some(reg_idx) = find_ttc_face_index(&shared, "PingFangSC-Regular") {
                let mut reg = FontData::from_owned(shared.to_vec());
                reg.index = reg_idx;
                fonts.font_data.insert("cjk_regular".to_owned(), reg);
                loaded_regular = true;
            }
            if let Some(med_idx) = find_ttc_face_index(&shared, "PingFangSC-Medium")
                .or_else(|| find_ttc_face_index(&shared, "PingFangSC-Semibold"))
            {
                let mut med = FontData::from_owned(shared.to_vec());
                med.index = med_idx;
                fonts.font_data.insert("cjk_medium".to_owned(), med);
                loaded_medium = true;
            }
        }
    }

    // 2. 其他平台或回退字体探测
    if !loaded_regular {
        let regular_candidates: &[(&str, Option<&str>)] = &[
            (
                "/System/Library/Fonts/STHeiti Medium.ttc",
                Some("STHeitiSC-Medium"),
            ),
            (
                "/System/Library/Fonts/Hiragino Sans GB.ttc",
                Some("HiraginoSansGB-W3"),
            ),
            ("C:\\Windows\\Fonts\\msyh.ttc", None),
            ("C:\\Windows\\Fonts\\Deng.ttf", None),
            ("C:\\Windows\\Fonts\\simhei.ttf", None),
            (
                "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
                None,
            ),
            ("/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc", None),
            ("/usr/share/fonts/truetype/wqy/wqy-microhei.ttc", None),
        ];
        for &(path, target_ps) in regular_candidates {
            if let Ok(bytes) = std::fs::read(path) {
                let mut fd = FontData::from_owned(bytes);
                if let Some(ps) = target_ps {
                    if let Some(idx) = find_ttc_face_index(&fd.font, ps) {
                        fd.index = idx;
                    }
                }
                fonts.font_data.insert("cjk_regular".to_owned(), fd);
                loaded_regular = true;
                break;
            }
        }
    }

    if !loaded_medium {
        let medium_candidates: &[(&str, Option<&str>)] = &[
            (
                "/System/Library/Fonts/Hiragino Sans GB.ttc",
                Some("HiraginoSansGB-W6"),
            ),
            (
                "/System/Library/Fonts/STHeiti Medium.ttc",
                Some("STHeitiSC-Medium"),
            ),
            ("C:\\Windows\\Fonts\\msyhbd.ttc", None),
            ("/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc", None),
            ("/usr/share/fonts/noto-cjk/NotoSansCJK-Bold.ttc", None),
        ];
        for &(path, target_ps) in medium_candidates {
            if let Ok(bytes) = std::fs::read(path) {
                let mut fd = FontData::from_owned(bytes);
                if let Some(ps) = target_ps {
                    if let Some(idx) = find_ttc_face_index(&fd.font, ps) {
                        fd.index = idx;
                    }
                }
                fonts.font_data.insert("cjk_medium".to_owned(), fd);
                loaded_medium = true;
                break;
            }
        }
    }

    // 为等宽日志视图提供略微对齐基线的 CJK 补充字体
    if let Some(reg_data) = fonts.font_data.get("cjk_regular").cloned() {
        let mut mono_cjk = reg_data;
        mono_cjk.tweak = FontTweak {
            scale: 1.0,
            y_offset_factor: -0.02,
            ..Default::default()
        };
        fonts.font_data.insert("cjk_mono".to_owned(), mono_cjk);
    }

    // 等宽字体族：优先使用内置开源 Roboto Mono Regular，中文回退到基线对齐的 CJK 字体
    let mono_family = fonts.families.entry(FontFamily::Monospace).or_default();
    mono_family.insert(0, "roboto_mono_regular".to_owned());
    if loaded_regular {
        mono_family.insert(1, "cjk_mono".to_owned());
    }

    // 粗体等宽字体族：优先使用内置开源 Roboto Mono Bold，中文回退到 Medium / Regular CJK
    let mut mono_bold_chain = vec!["roboto_mono_bold".to_owned()];
    if loaded_medium {
        mono_bold_chain.push("cjk_medium".to_owned());
    }
    if loaded_regular {
        mono_bold_chain.push("cjk_regular".to_owned());
    }
    fonts
        .families
        .insert(FontFamily::Name(Arc::from(FONT_MONO_BOLD)), mono_bold_chain);

    if loaded_regular {
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "cjk_regular".to_owned());
    }

    let mut med_chain = Vec::new();
    if loaded_medium {
        med_chain.push("cjk_medium".to_owned());
    }
    if loaded_regular {
        med_chain.push("cjk_regular".to_owned());
    }
    if let Some(prop) = fonts.families.get(&FontFamily::Proportional) {
        for name in prop {
            if !med_chain.contains(name) {
                med_chain.push(name.clone());
            }
        }
    }
    fonts
        .families
        .insert(FontFamily::Name(Arc::from(FONT_MEDIUM)), med_chain);

    ctx.set_fonts(fonts);
}

fn open_url_in_browser(url: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let status = crate::core::new_background_command("open").arg(url).spawn();
    #[cfg(target_os = "windows")]
    let status = crate::core::new_background_command("cmd")
        .args(["/C", "start", "", url])
        .spawn();
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    let status = crate::core::new_background_command("xdg-open")
        .arg(url)
        .spawn();

    status.map(|_| ()).map_err(|e| e.to_string())
}

fn open_dir_in_file_manager(dir: &std::path::Path) -> Result<(), String> {
    if let Err(e) = std::fs::create_dir_all(dir) {
        return Err(format!("创建目录失败: {}", e));
    }
    #[cfg(target_os = "macos")]
    let status = crate::core::new_background_command("open").arg(dir).spawn();
    #[cfg(target_os = "windows")]
    let status = crate::core::new_background_command("explorer")
        .arg(dir)
        .spawn();
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    let status = crate::core::new_background_command("xdg-open")
        .arg(dir)
        .spawn();

    status.map(|_| ()).map_err(|e| e.to_string())
}

fn platform_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "macOS"
    } else if cfg!(target_os = "windows") {
        "Windows"
    } else if cfg!(target_os = "linux") {
        "Linux"
    } else {
        std::env::consts::OS
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NavTab {
    Logs,
    Browser,
    Settings,
    About,
}

enum BrowserCommand {
    Start(Option<String>),
    Stop,
    Capture,
    Navigate(String),
    Reload,
    Click(f64, f64),
    Scroll(f64, f64, f64),
    InsertText(String),
    PressKey(String),
}

enum BrowserEvent {
    Frame(egui::ColorImage, u32, u32),
    CaptureDone,
    Notice(StatusNotice),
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FieldValueKind {
    String,
    Bool,
    I64,
    U64,
    U16,
    Usize,
    U8,
    StringList,
    JsonRaw,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LanguageChoice {
    Auto,
    Zh,
    En,
}

impl LanguageChoice {
    fn from_setting(raw: &str) -> Self {
        match config::normalize_language_setting(raw) {
            "zh" => Self::Zh,
            "en" => Self::En,
            _ => Self::Auto,
        }
    }

    fn as_setting(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Zh => "zh",
            Self::En => "en",
        }
    }
}

fn hue_preset_display(name: &str, is_zh: bool) -> &str {
    if is_zh {
        return name;
    }
    match name {
        "默认琥珀" => "Default Amber",
        "矢车菊蓝" => "Cornflower Blue",
        "樱花粉" => "Sakura Pink",
        "翡翠绿" => "Emerald Green",
        "薰衣草紫" => "Lavender",
        "珊瑚红" => "Coral Red",
        "青瓷青" => "Celadon",
        "深海靛" => "Deep Indigo",
        other => other,
    }
}

#[derive(Debug, Clone)]
struct ConfigField {
    key: String,
    desc: String,
    desc_en: String,
    kind: FieldValueKind,
    value: String,
}

impl ConfigField {
    fn desc_for(&self, is_zh: bool) -> &str {
        if is_zh || self.desc_en.is_empty() {
            &self.desc
        } else {
            &self.desc_en
        }
    }
}

#[derive(Debug, Clone)]
enum StatusNotice {
    Ok(String),
    Err(String),
}

const APP_SETTING_SCHEMA: &[(&str, &str, &str, FieldValueKind)] = &[
    (
        "language",
        "界面与命令行显示语言（auto 跟随系统 / zh 中文 / en English）",
        "UI & CLI display language (auto / zh / en)",
        FieldValueKind::String,
    ),
    (
        "site_url",
        "站点规范公开地址（留空则按请求 Host 动态推导）",
        "Canonical public site URL (empty = infer from Host)",
        FieldValueKind::String,
    ),
    (
        "style_pack",
        "网页 .style 样式组件包名称（位于 styles/ 目录，修改后需重启生效）",
        "Web .style pack name under styles/ (restart required)",
        FieldValueKind::String,
    ),
    (
        "server_host",
        "IPv4 服务监听地址（修改后需重启生效）",
        "IPv4 listen address (restart required)",
        FieldValueKind::String,
    ),
    (
        "server_port",
        "HTTP / HTTPS 监听端口（修改后需重启生效）",
        "HTTP / HTTPS listen port (restart required)",
        FieldValueKind::U16,
    ),
    (
        "enable_ipv6",
        "启用 IPv6 双栈监听（true / false，重启生效）",
        "Enable IPv6 dual-stack listening (restart required)",
        FieldValueKind::Bool,
    ),
    (
        "enable_music",
        "启用音乐曲库与播放功能（true / false，重启生效）",
        "Enable music library and streaming (restart required)",
        FieldValueKind::Bool,
    ),
    (
        "enable_sync",
        "启用 X / QQ 空间同步功能（true / false，重启生效）",
        "Enable X / QZone sync loops (restart required)",
        FieldValueKind::Bool,
    ),
    (
        "enable_x_login",
        "启用通过 X (Supabase OAuth) 登录与绑定（true / false）",
        "Enable X (Supabase OAuth) login and binding",
        FieldValueKind::Bool,
    ),
    (
        "owner_username",
        "博主登录用户名（修改后需重启生效）",
        "Owner login username (restart required)",
        FieldValueKind::String,
    ),
    (
        "owner_secret",
        "管理与推流鉴权密钥（修改后需重启生效）",
        "Admin & stream authentication secret (restart required)",
        FieldValueKind::String,
    ),
    (
        "tls_cert_path",
        "TLS 证书 PEM 文件路径（与私钥同时填写启用 HTTPS）",
        "TLS certificate PEM path (enables HTTPS with key)",
        FieldValueKind::String,
    ),
    (
        "tls_key_path",
        "TLS 私钥 PEM 文件路径（修改后需重启生效）",
        "TLS private key PEM path (restart required)",
        FieldValueKind::String,
    ),
    (
        "max_body_mb",
        "普通请求体大小上限（MB，重启生效）",
        "Max request body size in MB (restart required)",
        FieldValueKind::Usize,
    ),
    (
        "max_upload_mb",
        "媒体与音乐上传大小上限（MB，重启生效）",
        "Max media/music upload size in MB (restart required)",
        FieldValueKind::Usize,
    ),
    (
        "enable_html_minify",
        "启用 HTML 响应压缩（true / false，重启生效）",
        "Enable HTML minification (restart required)",
        FieldValueKind::Bool,
    ),
    (
        "enable_compression",
        "启用 Brotli / Gzip 文本压缩（true / false，重启生效）",
        "Enable Brotli / Gzip compression (restart required)",
        FieldValueKind::Bool,
    ),
    (
        "ddos_enabled",
        "启用应用层反 DDoS 限流保护（true / false，重启生效）",
        "Enable application-layer anti-DDoS rate limiting (restart required)",
        FieldValueKind::Bool,
    ),
    (
        "ddos_max_concurrent",
        "全局非 WebSocket 最大并发请求数（重启生效）",
        "Max global concurrent non-WS requests (restart required)",
        FieldValueKind::Usize,
    ),
    (
        "ddos_global_max_req",
        "单 IP 全局限流窗口内最大请求数（重启生效）",
        "Max global requests per IP per window (restart required)",
        FieldValueKind::U64,
    ),
    (
        "ddos_global_window_secs",
        "单 IP 全局限流窗口时长（秒，重启生效）",
        "Global rate-limit window in seconds (restart required)",
        FieldValueKind::U64,
    ),
    (
        "ddos_auth_max_req",
        "单 IP 认证接口窗口内最大请求数（重启生效）",
        "Max auth requests per IP per window (restart required)",
        FieldValueKind::U64,
    ),
    (
        "ddos_auth_window_secs",
        "单 IP 认证接口限流窗口时长（秒，重启生效）",
        "Auth rate-limit window in seconds (restart required)",
        FieldValueKind::U64,
    ),
    (
        "ddos_write_max_req",
        "单 IP 写入/上传接口窗口内最大请求数（重启生效）",
        "Max write/upload requests per IP per window (restart required)",
        FieldValueKind::U64,
    ),
    (
        "ddos_write_window_secs",
        "单 IP 写入/上传限流窗口时长（秒，重启生效）",
        "Write/upload rate-limit window in seconds (restart required)",
        FieldValueKind::U64,
    ),
    (
        "ddos_ban_strikes",
        "连续超限触发短期封禁的次数（重启生效）",
        "Consecutive strikes before temp ban (restart required)",
        FieldValueKind::U8,
    ),
    (
        "ddos_ban_secs",
        "反 DDoS 短期封禁时长（秒，重启生效）",
        "Temporary ban duration in seconds (restart required)",
        FieldValueKind::U64,
    ),
    (
        "spam_max_per_min",
        "访客反刷屏：1 分钟最大发言条数（<=0 关闭）",
        "Anti-spam: max posts per minute (<=0 disables)",
        FieldValueKind::I64,
    ),
    (
        "spam_max_per_5min",
        "访客反刷屏：5 分钟最大发言条数（<=0 关闭）",
        "Anti-spam: max posts per 5 minutes (<=0 disables)",
        FieldValueKind::I64,
    ),
    (
        "spam_mute_secs",
        "访客触发反刷屏后的自动禁言时长（秒）",
        "Anti-spam auto-mute duration in seconds",
        FieldValueKind::I64,
    ),
    (
        "ntp_servers",
        "NTP 校时服务器列表（每行一个地址）",
        "NTP server list (one host per line)",
        FieldValueKind::StringList,
    ),
    (
        "ntp_sync_interval_secs",
        "NTP 校时轮询间隔（秒，最小 60）",
        "NTP sync interval in seconds (min 60)",
        FieldValueKind::U64,
    ),
    (
        "ext_img_allowed_hosts",
        "外链图片代理白名单域名（每行一个，.开头为后缀匹配）",
        "Allowed external image proxy hosts (one per line; leading . = suffix)",
        FieldValueKind::StringList,
    ),
    (
        "live_rtmp_port",
        "OBS RTMP 推流监听端口（0 禁用，重启生效）",
        "OBS RTMP ingest port (0 disables, restart required)",
        FieldValueKind::U16,
    ),
    (
        "live_srt_port",
        "OBS SRT (UDP) 推流监听端口（0 禁用，重启生效）",
        "OBS SRT (UDP) ingest port (0 disables, restart required)",
        FieldValueKind::U16,
    ),
    (
        "live_stream_key",
        "OBS RTMP / SRT 推流密钥（留空回退 owner_secret）",
        "OBS RTMP/SRT stream key (empty = owner_secret)",
        FieldValueKind::String,
    ),
    (
        "supabase_url",
        "Supabase 项目地址（用于 X OAuth，留空关闭）",
        "Supabase project URL for X OAuth (empty disables)",
        FieldValueKind::String,
    ),
    (
        "supabase_publishable_key",
        "Supabase Publishable Key（留空关闭）",
        "Supabase Publishable Key (empty disables)",
        FieldValueKind::String,
    ),
    (
        "x_username",
        "博主 X (Twitter) 用户名",
        "Owner X (Twitter) username",
        FieldValueKind::String,
    ),
    (
        "x_bearer_token",
        "X API Bearer Token",
        "X API Bearer Token",
        FieldValueKind::String,
    ),
    (
        "x_rss_url",
        "X RSS 同步地址",
        "X RSS feed URL",
        FieldValueKind::String,
    ),
    (
        "x_max_results",
        "单次 X 同步最大条数（0 不限，负数关闭）",
        "Max X items per sync (0 = unlimited, <0 disables)",
        FieldValueKind::I64,
    ),
    (
        "x_since_date",
        "X 同步起始日期（YYYYMMDD）",
        "X sync start date (YYYYMMDD)",
        FieldValueKind::String,
    ),
    (
        "x_sync_interval_secs",
        "X 自动同步间隔（秒，最小 10）",
        "X auto-sync interval in seconds (min 10)",
        FieldValueKind::U64,
    ),
    (
        "qq_number",
        "QQ 空间同步账号",
        "QZone sync QQ account",
        FieldValueKind::String,
    ),
    (
        "qq_password",
        "QQ 空间同步密码",
        "QZone sync password",
        FieldValueKind::String,
    ),
    (
        "qzone_chromium_path",
        "QQ 空间同步 Chromium 路径（留空自动探测）",
        "Chromium binary path for QZone sync (empty = auto)",
        FieldValueKind::String,
    ),
    (
        "qzone_base_url",
        "QQ 空间基础 URL",
        "QZone base URL",
        FieldValueKind::String,
    ),
    (
        "qzone_moments_max",
        "QQ 空间说说同步上限（0 不限，负数关闭）",
        "Max QZone moments per sync (0 = unlimited, <0 disables)",
        FieldValueKind::I64,
    ),
    (
        "qzone_diaries_max",
        "QQ 空间日志同步上限（0 不限，负数关闭）",
        "Max QZone diaries per sync (0 = unlimited, <0 disables)",
        FieldValueKind::I64,
    ),
    (
        "qzone_albums_max",
        "QQ 空间相册同步上限（0 不限，负数关闭）",
        "Max QZone albums per sync (0 = unlimited, <0 disables)",
        FieldValueKind::I64,
    ),
    (
        "qzone_since_date",
        "QQ 空间同步起始日期（YYYYMMDD）",
        "QZone sync start date (YYYYMMDD)",
        FieldValueKind::String,
    ),
    (
        "qzone_media_album_name",
        "QQ 空间私密媒体相册名称",
        "QZone private media album name",
        FieldValueKind::String,
    ),
    (
        "qzone_sync_interval_secs",
        "QQ 空间自动同步间隔（秒，最小 60）",
        "QZone auto-sync interval in seconds (min 60)",
        FieldValueKind::U64,
    ),
];

fn load_app_setting_fields() -> Vec<ConfigField> {
    let path = config::setting_json_path();
    let raw_map: serde_json::Map<String, serde_json::Value> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_else(|| {
            serde_json::to_value(AppSetting::default())
                .ok()
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default()
        });

    let defaults_map = serde_json::to_value(AppSetting::default())
        .ok()
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();

    let mut fields = Vec::with_capacity(APP_SETTING_SCHEMA.len());
    for &(key, desc, desc_en, kind) in APP_SETTING_SCHEMA {
        let val = raw_map.get(key).or_else(|| defaults_map.get(key));
        let text = match (kind, val) {
            (FieldValueKind::String, Some(serde_json::Value::String(s))) => s.clone(),
            (FieldValueKind::Bool, Some(serde_json::Value::Bool(b))) => b.to_string(),
            (
                FieldValueKind::I64
                | FieldValueKind::U64
                | FieldValueKind::U16
                | FieldValueKind::Usize
                | FieldValueKind::U8,
                Some(serde_json::Value::Number(n)),
            ) => n.to_string(),
            (FieldValueKind::StringList, Some(serde_json::Value::Array(arr))) => arr
                .iter()
                .filter_map(|x| x.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            (_, Some(v)) => serde_json::to_string_pretty(v).unwrap_or_default(),
            (_, None) => String::new(),
        };
        fields.push(ConfigField {
            key: key.to_string(),
            desc: desc.to_string(),
            desc_en: desc_en.to_string(),
            kind,
            value: text,
        });
    }

    for (k, v) in &raw_map {
        if !APP_SETTING_SCHEMA.iter().any(|(sk, _, _, _)| sk == k) {
            fields.push(ConfigField {
                key: k.clone(),
                desc: "自定义扩展配置项（JSON 值）".to_string(),
                desc_en: "Custom extension field (JSON value)".to_string(),
                kind: FieldValueKind::JsonRaw,
                value: serde_json::to_string_pretty(v).unwrap_or_default(),
            });
        }
    }
    fields
}

fn save_app_setting_fields(fields: &[ConfigField]) -> Result<(), String> {
    let mut map = serde_json::Map::new();
    for f in fields {
        let trimmed = f.value.trim();
        let jv = match f.kind {
            FieldValueKind::String => serde_json::Value::String(f.value.clone()),
            FieldValueKind::Bool => {
                let b = match trimmed.to_ascii_lowercase().as_str() {
                    "true" | "1" | "yes" | "on" => true,
                    "false" | "0" | "no" | "off" => false,
                    _ => {
                        return Err(format!(
                            "setting.json -> `{}` 需要布尔值 true / false",
                            f.key
                        ));
                    }
                };
                serde_json::Value::Bool(b)
            }
            FieldValueKind::I64 => {
                let n: i64 = trimmed
                    .parse()
                    .map_err(|_| format!("setting.json -> `{}` 需要整数", f.key))?;
                serde_json::Value::Number(n.into())
            }
            FieldValueKind::U64 => {
                let n: u64 = trimmed
                    .parse()
                    .map_err(|_| format!("setting.json -> `{}` 需要非负整数", f.key))?;
                serde_json::Value::Number(n.into())
            }
            FieldValueKind::U16 => {
                let n: u16 = trimmed
                    .parse()
                    .map_err(|_| format!("setting.json -> `{}` 需要 0..65535 整数", f.key))?;
                serde_json::Value::Number(n.into())
            }
            FieldValueKind::Usize => {
                let n: usize = trimmed
                    .parse()
                    .map_err(|_| format!("setting.json -> `{}` 需要非负整数", f.key))?;
                serde_json::Value::Number((n as u64).into())
            }
            FieldValueKind::U8 => {
                let n: u8 = trimmed
                    .parse()
                    .map_err(|_| format!("setting.json -> `{}` 需要 0..255 整数", f.key))?;
                serde_json::Value::Number(n.into())
            }
            FieldValueKind::StringList => {
                let items: Vec<serde_json::Value> = f
                    .value
                    .lines()
                    .flat_map(|line| line.split(','))
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| serde_json::Value::String(s.to_string()))
                    .collect();
                serde_json::Value::Array(items)
            }
            FieldValueKind::JsonRaw => serde_json::from_str::<serde_json::Value>(trimmed)
                .map_err(|e| format!("setting.json -> `{}` JSON 解析失败: {}", f.key, e))?,
        };
        map.insert(f.key.clone(), jv);
    }

    let obj = serde_json::Value::Object(map);
    let _validated: AppSetting =
        serde_json::from_value(obj.clone()).map_err(|e| format!("setting.json 校验失败: {}", e))?;
    let pretty = serde_json::to_string_pretty(&obj)
        .map_err(|e| format!("序列化 setting.json 失败: {}", e))?;
    let path = config::setting_json_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("创建目录 {:?} 失败: {}", parent, e))?;
    }
    std::fs::write(&path, format!("{}\n", pretty))
        .map_err(|e| format!("写入 {:?} 失败: {}", path, e))?;
    Ok(())
}

fn load_zone_setting_fields() -> Vec<ConfigField> {
    let zone = config::load_zone_setting_sync();
    let socials_text = zone
        .socials
        .iter()
        .map(|s| {
            if s.name.trim().is_empty() {
                s.url.clone()
            } else {
                format!("{} | {}", s.name.trim(), s.url.trim())
            }
        })
        .collect::<Vec<_>>()
        .join("\n");

    vec![
        ConfigField {
            key: "blog_name".to_string(),
            desc: "站点名称（浏览器标题与顶栏展示）".to_string(),
            desc_en: "Site title (shown in browser title and top bar)".to_string(),
            kind: FieldValueKind::String,
            value: zone.blog_name,
        },
        ConfigField {
            key: "nickname".to_string(),
            desc: "博主对外展示昵称".to_string(),
            desc_en: "Public owner nickname".to_string(),
            kind: FieldValueKind::String,
            value: zone.nickname,
        },
        ConfigField {
            key: "avatar".to_string(),
            desc: "博主头像文件名（位于 owner_source 目录内）".to_string(),
            desc_en: "Owner avatar filename under owner_source/".to_string(),
            kind: FieldValueKind::String,
            value: zone.avatar,
        },
        ConfigField {
            key: "badge".to_string(),
            desc: "个人资料头衔徽章文字".to_string(),
            desc_en: "Profile badge text".to_string(),
            kind: FieldValueKind::String,
            value: zone.badge,
        },
        ConfigField {
            key: "bio".to_string(),
            desc: "主页个人一句话签名简介".to_string(),
            desc_en: "Short profile bio".to_string(),
            kind: FieldValueKind::String,
            value: zone.bio,
        },
        ConfigField {
            key: "moment_card_style".to_string(),
            desc: "说说卡片动态氛围主题（default / rain / snow / sakura / stars / ocean / sunshine / meadow）".to_string(),
            desc_en: "Moment card theme (default / rain / snow / sakura / stars / ocean / sunshine / meadow)".to_string(),
            kind: FieldValueKind::String,
            value: zone.moment_card_style,
        },
        ConfigField {
            key: "intro_md".to_string(),
            desc: "主页自我介绍 Markdown 正文（支持多行）".to_string(),
            desc_en: "Homepage intro Markdown content (multi-line)".to_string(),
            kind: FieldValueKind::String,
            value: zone.intro_md,
        },
        ConfigField {
            key: "socials".to_string(),
            desc: "社交链接列表（每行一条，格式：名称 | 链接 或直接填链接）".to_string(),
            desc_en: "Social links (one per line: Name | URL or URL)".to_string(),
            kind: FieldValueKind::String,
            value: socials_text,
        },
    ]
}

fn save_zone_setting_fields(fields: &[ConfigField]) -> Result<(), String> {
    let get = |k: &str| -> String {
        fields
            .iter()
            .find(|f| f.key == k)
            .map(|f| f.value.clone())
            .unwrap_or_default()
    };

    let mut socials = Vec::new();
    for line in get("socials").lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((name, url)) = trimmed.split_once('|') {
            let u = url.trim().to_string();
            if !u.is_empty() {
                let mut n = name.trim().to_string();
                if n.is_empty() {
                    n = config::resolve_social_name_from_url(&u);
                }
                socials.push(SocialLink { name: n, url: u });
            }
        } else {
            let u = trimmed.to_string();
            let n = config::resolve_social_name_from_url(&u);
            socials.push(SocialLink { name: n, url: u });
        }
    }

    let zone = ZoneSetting {
        blog_name: get("blog_name"),
        nickname: get("nickname"),
        avatar: get("avatar"),
        badge: get("badge"),
        bio: get("bio"),
        intro_md: get("intro_md"),
        socials,
        moment_card_style: get("moment_card_style"),
    };

    let text = toml::to_string_pretty(&zone)
        .map_err(|e| format!("序列化 zone_setting.toml 失败: {}", e))?;
    let path = config::zone_setting_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("创建目录 {:?} 失败: {}", parent, e))?;
    }
    std::fs::write(&path, text).map_err(|e| format!("写入 {:?} 失败: {}", path, e))?;
    Ok(())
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

    fn draw_logs_page(&mut self, ui: &mut Ui, p: &M3Palette) {
        let is_zh = self.is_zh();
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(if is_zh {
                    "运行日志"
                } else {
                    "Runtime Logs"
                })
                .font(font_medium(21.0))
                .color(p.on_surface),
            );
            ui.add_space(6.0);
            let count_badge = if is_zh {
                format!("{} 条", self.logs.len())
            } else {
                format!("{} entries", self.logs.len())
            };
            draw_m3_badge(ui, p, &count_badge);
        });

        ui.add_space(10.0);

        // 顶部筛选与操作栏（统一 32px 控件高度，垂直居中对齐）
        m3_card(p)
            .inner_margin(Margin::symmetric(14.0, 10.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(7.0, 7.0);

                    draw_m3_search_box(
                        ui,
                        p,
                        &mut self.log_search,
                        if is_zh { "按标签或关键字筛选..." } else { "Filter by tag or keyword..." },
                        196.0,
                    );

                    for (filter, title, accent) in [
                        (LogLevelFilter::All, if is_zh { "全部" } else { "All" }, p.primary),
                        (LogLevelFilter::Info, if is_zh { "正常" } else { "Info" }, p.log_info),
                        (LogLevelFilter::Error, if is_zh { "错误" } else { "Error" }, p.log_warn_err),
                        (LogLevelFilter::Exception, if is_zh { "异常" } else { "Exception" }, p.log_exception),
                    ] {
                        let selected = self.log_level_filter == filter;
                        if draw_m3_filter_chip(ui, p, title, selected, accent).clicked() {
                            self.log_level_filter = filter;
                        }
                    }

                    ui.add_space(4.0);

                    if draw_m3_toggle_pill(
                        ui,
                        p,
                        if is_zh { "自动滚动" } else { "Auto-scroll" },
                        self.log_auto_scroll,
                        p.primary,
                    )
                    .clicked()
                    {
                        self.log_auto_scroll = !self.log_auto_scroll;
                    }

                    let rescan_busy = crate::sync::is_global_rescan_running();
                    let rescan_label = if rescan_busy {
                        if is_zh { "正在全局扫描..." } else { "Rescanning..." }
                    } else {
                        if is_zh { "全局重扫动态" } else { "Global Rescan" }
                    };
                    if draw_m3_toggle_pill(
                        ui,
                        p,
                        rescan_label,
                        rescan_busy,
                        p.primary,
                    )
                    .on_hover_text(if is_zh {
                        "重新扫描起始时间后的所有 QQ 空间说说与 X 推文并补录遗漏动态"
                    } else {
                        "Rescan QZone moments and X posts since start date to backfill missing items"
                    })
                    .clicked()
                        && !rescan_busy
                    {
                        if let Err(err) = crate::sync::trigger_global_rescan_background() {
                            logger::error(format!("[Global Rescan] {}", err));
                        }
                    }

                    let (copy_icon, copy_tip) = if self.log_copied_hint {
                        (IconKind::Check, if is_zh { "已复制" } else { "Copied" })
                    } else {
                        (IconKind::Copy, if is_zh { "复制全部" } else { "Copy All" })
                    };
                    if draw_m3_icon_button(ui, p, copy_icon, copy_tip, ButtonVariant::Tonal)
                        .clicked()
                    {
                        let all_text = self
                            .logs
                            .iter()
                            .map(LogEntry::formatted_line)
                            .collect::<Vec<_>>()
                            .join("\n");
                        ui.ctx().copy_text(all_text);
                        self.log_copied_hint = true;
                    }

                    if draw_m3_icon_button(
                        ui,
                        p,
                        IconKind::Trash,
                        if is_zh { "清空日志" } else { "Clear Logs" },
                        ButtonVariant::Outlined,
                    )
                        .clicked()
                    {
                        logger::clear();
                        self.logs.clear();
                        self.log_copied_hint = false;
                    }
                });
            });

        ui.add_space(10.0);

        let query = self.log_search.trim().to_ascii_lowercase();
        let filtered: Vec<&LogEntry> = self
            .logs
            .iter()
            .filter(|entry| {
                let lvl = entry.level.to_ascii_uppercase();
                let level_ok = match self.log_level_filter {
                    LogLevelFilter::All => true,
                    LogLevelFilter::Info => lvl == "INFO",
                    LogLevelFilter::Error => lvl == "WARN" || lvl == "ERROR",
                    LogLevelFilter::Exception => {
                        lvl == "EXCEPTION" || lvl == "FATAL" || lvl == "PANIC"
                    }
                };
                if !level_ok {
                    return false;
                }
                if query.is_empty() {
                    return true;
                }
                entry.tag.to_ascii_lowercase().contains(&query)
                    || entry.message.to_ascii_lowercase().contains(&query)
                    || entry.time_str.contains(&query)
            })
            .collect();

        // 日志输出面板始终采用深色调终端风格（日/夜模式间平滑微调深灰层次）
        let log_bg = lerp_color(
            Color32::from_rgb(22, 25, 32),
            Color32::from_rgb(13, 15, 20),
            p.dark_t,
        );
        let log_border = lerp_color(Color32::from_rgb(46, 51, 64), p.outline_variant, p.dark_t);
        let log_rect = ui.available_rect_before_wrap();
        ui.painter().rect(
            log_rect,
            Rounding::same(16.0),
            log_bg,
            Stroke::new(1.0_f32, log_border),
        );
        let log_inner = log_rect.shrink(14.0);
        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(log_inner), |ui| {
            ui.set_clip_rect(log_inner);
            let scroll = if self.gui_setting.log_wrap {
                ScrollArea::vertical()
            } else {
                ScrollArea::both()
            };

            scroll
                .id_salt("sanctuary_logs_scroll")
                .auto_shrink([false, false])
                .stick_to_bottom(self.log_auto_scroll)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    let font_size = self.gui_setting.log_font_size;
                    if filtered.is_empty() {
                        ui.label(
                            RichText::new(if is_zh {
                                "暂无匹配的运行日志"
                            } else {
                                "No matching logs"
                            })
                            .font(font_regular(font_size + 1.0))
                            .color(Color32::from_rgb(142, 150, 166)),
                        );
                        return;
                    }
                    for entry in &filtered {
                        let color = terminal_log_color_for(&entry.level);
                        let line = entry.formatted_line();
                        let mut label = egui::Label::new(
                            RichText::new(line).font(font_mono(font_size)).color(color),
                        )
                        .selectable(true);
                        if self.gui_setting.log_wrap {
                            label = label.wrap();
                        } else {
                            label = label.extend();
                        }
                        ui.add(label);
                    }
                });
        });
    }

    fn draw_settings_page(&mut self, ui: &mut Ui, p: &M3Palette) {
        let is_zh = self.is_zh();
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(if is_zh { "设置" } else { "Settings" })
                    .font(font_medium(21.0))
                    .color(p.on_surface),
            );
            ui.add_space(14.0);
            draw_m3_segmented(
                ui,
                p,
                "settings_sub_tab",
                &mut self.settings_sub,
                &[
                    (
                        SettingsSubTab::Appearance,
                        if is_zh { "界面设置" } else { "Appearance" },
                    ),
                    (
                        SettingsSubTab::Config,
                        if is_zh {
                            "配置设置"
                        } else {
                            "Configuration"
                        },
                    ),
                ],
            );
        });

        ui.add_space(14.0);

        match self.settings_sub {
            SettingsSubTab::Appearance => self.draw_appearance_settings(ui, p),
            SettingsSubTab::Config => self.draw_config_settings(ui, p),
        }
    }

    fn draw_appearance_settings(&mut self, ui: &mut Ui, p: &M3Palette) {
        let mut changed = false;
        let is_zh = self.is_zh();

        ScrollArea::vertical()
            .id_salt("appearance_settings_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // 0. 语言设置卡片（与 setting.json 的 language 字段同步）
                m3_card(p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(if is_zh { "语言" } else { "Language" })
                            .font(font_medium(16.0))
                            .color(p.on_surface),
                    );
                    ui.add_space(10.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(if is_zh {
                                "界面与命令行语言"
                            } else {
                                "Interface & CLI Language"
                            })
                            .font(font_regular(14.0))
                            .color(p.on_surface),
                        );
                        ui.add_space(10.0);
                        let auto_label = if is_zh { "跟随系统" } else { "Auto" };
                        if draw_m3_segmented(
                            ui,
                            p,
                            "ui_language_choice",
                            &mut self.language_choice,
                            &[
                                (LanguageChoice::Auto, auto_label),
                                (LanguageChoice::Zh, "中文"),
                                (LanguageChoice::En, "English"),
                            ],
                        ) {
                            let val = self.language_choice.as_setting();
                            if let Err(err) = config::set_setting_language(val) {
                                logger::tagged_error(
                                    "Config",
                                    format!("保存语言设置失败: {}", err),
                                );
                            } else {
                                if let Some(field) =
                                    self.app_fields.iter_mut().find(|f| f.key == "language")
                                {
                                    field.value = val.to_string();
                                }
                            }
                        }
                    });
                });

                ui.add_space(14.0);

                // 1. 外观与色调卡片
                m3_card(p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(if is_zh {
                            "外观与色调"
                        } else {
                            "Appearance & Accent"
                        })
                        .font(font_medium(16.0))
                        .color(p.on_surface),
                    );
                    ui.add_space(14.0);

                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(if is_zh { "界面色调" } else { "Accent Hue" })
                                .font(font_regular(14.0))
                                .color(p.on_surface),
                        );
                        ui.add_space(6.0);
                        draw_m3_badge(ui, p, &format!("{}°", self.gui_setting.hue.round() as i32));
                    });

                    ui.add_space(12.0);

                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        let swatch_l = egui::lerp(0.48..=0.62, p.dark_t);
                        for &(name, h) in HUE_PRESETS {
                            let swatch = hsl(h, 0.72, swatch_l);
                            let selected = (self.gui_setting.hue - h).abs() < 2.5;
                            let (rect, resp) =
                                ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
                            let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                            let painter = ui.painter();
                            if selected {
                                painter.circle_stroke(
                                    rect.center(),
                                    14.0,
                                    Stroke::new(2.0_f32, swatch),
                                );
                                painter.circle_filled(rect.center(), 10.2, swatch);
                            } else {
                                let r = if resp.hovered() { 12.2 } else { 11.2 };
                                painter.circle_filled(rect.center(), r, swatch);
                                if resp.hovered() {
                                    painter.circle_stroke(
                                        rect.center(),
                                        14.0,
                                        Stroke::new(1.2_f32, p.outline),
                                    );
                                }
                            }
                            if resp
                                .on_hover_text(hue_preset_display(name, is_zh))
                                .clicked()
                            {
                                self.gui_setting.hue = h;
                                changed = true;
                            }
                        }
                    });

                    ui.add_space(12.0);

                    ui.horizontal(|ui| {
                        let slider_w = (ui.available_width() - 108.0).clamp(160.0, 440.0);
                        if draw_hue_slider(ui, &mut self.gui_setting.hue, slider_w).changed() {
                            changed = true;
                        }
                        ui.add_space(10.0);
                        if draw_m3_pill_button(
                            ui,
                            p,
                            if is_zh { "恢复默认" } else { "Reset" },
                            ButtonVariant::Tonal,
                            32.0,
                        )
                        .clicked()
                        {
                            self.gui_setting.hue = DEFAULT_HUE;
                            changed = true;
                        }
                    });
                });

                ui.add_space(14.0);

                // 2. 日志显示设置卡片（日志字号刻度滑块 + 自动换行 M3 开关）
                m3_card(p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(if is_zh { "日志" } else { "Logs" })
                                .font(font_medium(16.0))
                                .color(p.on_surface),
                        );
                        ui.add_space(10.0);
                        let line_w = ui.available_width().max(20.0);
                        let (r, _) = ui.allocate_exact_size(Vec2::new(line_w, 1.0), Sense::hover());
                        ui.painter().line_segment(
                            [r.left_center(), r.right_center()],
                            Stroke::new(1.0_f32, p.outline_variant),
                        );
                    });

                    ui.add_space(14.0);

                    ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(
                            Vec2::new(96.0, 34.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.label(
                                    RichText::new(if is_zh {
                                        "日志字号"
                                    } else {
                                        "Log Font Size"
                                    })
                                    .font(font_regular(14.0))
                                    .color(p.on_surface),
                                );
                            },
                        );

                        let slider_w = (ui.available_width() - 78.0).clamp(140.0, 400.0);
                        if draw_tick_slider(
                            ui,
                            p,
                            &mut self.gui_setting.log_font_size,
                            10.0,
                            20.0,
                            slider_w,
                        )
                        .changed()
                        {
                            changed = true;
                        }

                        ui.add_space(12.0);
                        ui.allocate_ui_with_layout(
                            Vec2::new(48.0, 34.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "{} pt",
                                        self.gui_setting.log_font_size as i32
                                    ))
                                    .font(font_medium(13.5))
                                    .color(p.on_surface),
                                );
                            },
                        );
                    });

                    ui.add_space(10.0);

                    ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(
                            Vec2::new(96.0, 28.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.label(
                                    RichText::new(if is_zh { "自动换行" } else { "Word Wrap" })
                                        .font(font_regular(14.0))
                                        .color(p.on_surface),
                                );
                            },
                        );

                        if draw_m3_switch(ui, p, &mut self.gui_setting.log_wrap).changed() {
                            changed = true;
                        }
                    });
                });
            });

        if changed {
            self.gui_setting.save();
        }
    }

    fn draw_config_settings(&mut self, ui: &mut Ui, p: &M3Palette) {
        let is_zh = self.is_zh();
        // 顶部操作栏
        m3_card(p)
            .inner_margin(Margin::symmetric(14.0, 10.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);

                    if draw_m3_pill_button(
                        ui,
                        p,
                        if is_zh { "保存配置" } else { "Save Config" },
                        ButtonVariant::Filled,
                        34.0,
                    )
                    .clicked()
                    {
                        match save_app_setting_fields(&self.app_fields)
                            .and_then(|_| save_zone_setting_fields(&self.zone_fields))
                        {
                            Ok(_) => {
                                if let Some(lf) = self.app_fields.iter().find(|f| f.key == "language") {
                                    self.language_choice = LanguageChoice::from_setting(&lf.value);
                                }
                                logger::tagged_info(
                                    "Config",
                                    "已通过原生 GUI 保存 setting.json 与 owner_source/zone_setting.toml",
                                );
                                self.config_notice = Some(StatusNotice::Ok(
                                    if self.is_zh() {
                                        "配置已保存至磁盘（端口、TLS 与反 DDoS 等启动参数需重启后生效）"
                                    } else {
                                        "Configuration saved (port, TLS, and anti-DDoS changes require restart)"
                                    }
                                    .to_string(),
                                ));
                            }
                            Err(err) => {
                                logger::tagged_error("Config", format!("保存配置失败: {}", err));
                                self.config_notice = Some(StatusNotice::Err(err));
                            }
                        }
                    }

                    if draw_m3_pill_button(
                        ui,
                        p,
                        if is_zh { "重新加载" } else { "Reload" },
                        ButtonVariant::Tonal,
                        34.0,
                    )
                    .clicked()
                    {
                        self.app_fields = load_app_setting_fields();
                        self.zone_fields = load_zone_setting_fields();
                        self.language_choice = LanguageChoice::from_setting(&config::setting_language_raw());
                        self.config_notice = Some(StatusNotice::Ok(
                            if self.is_zh() {
                                "已从磁盘重新加载最新配置文件"
                            } else {
                                "Reloaded latest configuration files from disk"
                            }
                            .to_string(),
                        ));
                    }

                    draw_m3_search_box(
                        ui,
                        p,
                        &mut self.config_search,
                        if is_zh { "筛选配置项或说明..." } else { "Filter keys or descriptions..." },
                        220.0,
                    );
                });

                if let Some(notice) = &self.config_notice {
                    ui.add_space(8.0);
                    let (txt, color) = match notice {
                        StatusNotice::Ok(m) => (m.as_str(), p.log_info),
                        StatusNotice::Err(m) => (m.as_str(), p.log_exception),
                    };
                    ui.label(RichText::new(txt).font(font_regular(12.5)).color(color));
                }
            });

        ui.add_space(12.0);

        let filter = self.config_search.trim().to_ascii_lowercase();
        let card_outer_w = (ui.available_width() - 6.0).max(240.0);
        let narrow = card_outer_w < 580.0;

        ScrollArea::vertical()
            .id_salt("config_settings_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_max_width(card_outer_w);
                draw_config_section(
                    ui,
                    p,
                    "setting.json",
                    &config::setting_json_path().display().to_string(),
                    &mut self.app_fields,
                    &filter,
                    narrow,
                    card_outer_w,
                    is_zh,
                );

                ui.add_space(16.0);

                draw_config_section(
                    ui,
                    p,
                    "zone_setting.toml",
                    &config::zone_setting_path().display().to_string(),
                    &mut self.zone_fields,
                    &filter,
                    narrow,
                    card_outer_w,
                    is_zh,
                );

                ui.add_space(16.0);
            });
    }

    fn draw_about_page(&mut self, ui: &mut Ui, p: &M3Palette) {
        let is_zh = self.is_zh();
        ui.add_space(6.0);
        m3_card(p).inner_margin(Margin::same(26.0)).show(ui, |ui| {
            ui.set_width(ui.available_width().min(540.0));

            ui.label(
                RichText::new(format!("Sanctuary Core ({})", platform_label()))
                    .font(font_medium(23.0))
                    .color(p.on_surface),
            );
            ui.add_space(12.0);

            ui.label(
                RichText::new(if is_zh {
                    format!("版本: {}", env!("CARGO_PKG_VERSION"))
                } else {
                    format!("Version: {}", env!("CARGO_PKG_VERSION"))
                })
                .font(font_regular(14.5))
                .color(p.on_surface),
            );
            ui.add_space(8.0);

            ui.label(
                RichText::new(if is_zh {
                    "版权所有 © 2025-2026 Sanctuary Project (BSD-3-Clause)"
                } else {
                    "Copyright © 2025-2026 Sanctuary Project (BSD-3-Clause)"
                })
                .font(font_regular(13.5))
                .color(p.on_surface_variant),
            );

            ui.add_space(22.0);

            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(10.0, 10.0);

                if draw_m3_external_link_button(
                    ui,
                    p,
                    if is_zh {
                        "前往 GitHub 仓库"
                    } else {
                        "Open GitHub Repository"
                    },
                )
                .clicked()
                {
                    match open_url_in_browser(GITHUB_REPO_URL) {
                        Ok(_) => {
                            self.about_notice = Some(StatusNotice::Ok(if is_zh {
                                format!("已在浏览器打开 {}", GITHUB_REPO_URL)
                            } else {
                                format!("Opened {} in browser", GITHUB_REPO_URL)
                            }));
                        }
                        Err(e) => {
                            logger::tagged_error("GUI", format!("打开浏览器失败: {}", e));
                            self.about_notice = Some(StatusNotice::Err(if is_zh {
                                format!("无法打开浏览器: {}", e)
                            } else {
                                format!("Failed to open browser: {}", e)
                            }));
                        }
                    }
                }

                if draw_m3_pill_button(
                    ui,
                    p,
                    if is_zh {
                        "提交反馈"
                    } else {
                        "Send Feedback"
                    },
                    ButtonVariant::Tonal,
                    40.0,
                )
                .clicked()
                {
                    self.feedback_dialog_open = true;
                }
            });

            if let Some(notice) = &self.about_notice {
                ui.add_space(10.0);
                let (txt, color) = match notice {
                    StatusNotice::Ok(m) => (m.as_str(), p.log_info),
                    StatusNotice::Err(m) => (m.as_str(), p.log_exception),
                };
                ui.label(RichText::new(txt).font(font_regular(12.5)).color(color));
            }
        });
    }

    fn draw_feedback_modal(&mut self, ctx: &Context, p: &M3Palette) {
        if !self.feedback_dialog_open {
            return;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.feedback_dialog_open = false;
            return;
        }
        let is_zh = self.is_zh();

        let screen = ctx.screen_rect();
        egui::Area::new(egui::Id::new("sanctuary_feedback_backdrop"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                let scrim = Color32::from_black_alpha(if p.dark { 150 } else { 92 });
                ui.painter()
                    .rect_filled(rect, linux_window_rounding(ctx), scrim);
                if resp.clicked() {
                    self.feedback_dialog_open = false;
                }
            });

        egui::Area::new(egui::Id::new("sanctuary_feedback_modal"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                Frame::none()
                    .fill(p.surface_container_high)
                    .stroke(Stroke::new(1.0_f32, p.outline_variant))
                    .rounding(Rounding::same(20.0))
                    .inner_margin(Margin::symmetric(24.0, 22.0))
                    .show(ui, |ui| {
                        ui.set_width(340.0);

                        ui.label(
                            RichText::new(if is_zh {
                                "提交反馈"
                            } else {
                                "Send Feedback"
                            })
                            .font(font_medium(18.0))
                            .color(p.on_surface),
                        );
                        ui.add_space(10.0);
                        ui.label(
                            RichText::new(if is_zh {
                                "如遇崩溃或功能异常，请附带最近的log文件"
                            } else {
                                "Please attach recent log files when reporting a crash or bug."
                            })
                            .font(font_regular(14.0))
                            .color(p.on_surface_variant),
                        );

                        ui.add_space(22.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(10.0, 0.0);
                            if draw_m3_pill_button(
                                ui,
                                p,
                                if is_zh { "查看日志" } else { "Open Logs" },
                                ButtonVariant::Outlined,
                                36.0,
                            )
                            .clicked()
                            {
                                let dir = logger::log_dir();
                                match open_dir_in_file_manager(&dir) {
                                    Ok(_) => {
                                        self.about_notice = Some(StatusNotice::Ok(if is_zh {
                                            format!("已打开日志目录 {}", dir.display())
                                        } else {
                                            format!("Opened logs folder {}", dir.display())
                                        }));
                                    }
                                    Err(e) => {
                                        logger::tagged_error(
                                            "GUI",
                                            format!("打开日志目录失败: {}", e),
                                        );
                                        self.about_notice = Some(StatusNotice::Err(if is_zh {
                                            format!("无法打开日志目录: {}", e)
                                        } else {
                                            format!("Failed to open logs folder: {}", e)
                                        }));
                                    }
                                }
                            }

                            if draw_m3_pill_button(
                                ui,
                                p,
                                if is_zh { "提交反馈" } else { "Open Issues" },
                                ButtonVariant::Filled,
                                36.0,
                            )
                            .clicked()
                            {
                                match open_url_in_browser(GITHUB_ISSUES_NEW_URL) {
                                    Ok(_) => {
                                        self.about_notice = Some(StatusNotice::Ok(if is_zh {
                                            format!("已在浏览器打开 {}", GITHUB_ISSUES_NEW_URL)
                                        } else {
                                            format!("Opened {} in browser", GITHUB_ISSUES_NEW_URL)
                                        }));
                                        self.feedback_dialog_open = false;
                                    }
                                    Err(e) => {
                                        logger::tagged_error(
                                            "GUI",
                                            format!("打开反馈页面失败: {}", e),
                                        );
                                        self.about_notice = Some(StatusNotice::Err(if is_zh {
                                            format!("无法打开浏览器: {}", e)
                                        } else {
                                            format!("Failed to open browser: {}", e)
                                        }));
                                    }
                                }
                            }
                        });
                    });
            });
    }

    fn drain_browser_events(&mut self, ctx: &Context) {
        while let Ok(evt) = self.browser_evt_rx.try_recv() {
            match evt {
                BrowserEvent::Frame(img, w, h) => {
                    self.browser_capture_in_flight = false;
                    self.browser_frame_size = (w.max(1), h.max(1));
                    if let Some(tex) = &mut self.browser_texture {
                        tex.set(img, egui::TextureOptions::LINEAR);
                    } else {
                        self.browser_texture = Some(ctx.load_texture(
                            "chromium_live_viewport",
                            img,
                            egui::TextureOptions::LINEAR,
                        ));
                    }
                }
                BrowserEvent::CaptureDone => {
                    self.browser_capture_in_flight = false;
                }
                BrowserEvent::Notice(notice) => {
                    self.browser_notice = Some(notice);
                }
            }
        }
    }

    fn request_browser_capture(&mut self, force: bool) {
        if self.browser_capture_in_flight && !force {
            return;
        }
        if !force && self.browser_last_capture.elapsed() < Duration::from_millis(520) {
            return;
        }
        self.browser_capture_in_flight = true;
        self.browser_last_capture = Instant::now();
        let _ = self.browser_cmd_tx.send(BrowserCommand::Capture);
    }

    fn draw_browser_page(&mut self, ui: &mut Ui, p: &M3Palette) {
        let is_zh = self.is_zh();
        let status = crate::sync::qzone_sync::chromium_status_snapshot();
        if !status.url.is_empty() && status.url != self.browser_synced_url {
            self.browser_synced_url = status.url.clone();
            if self.browser_url_input.trim().is_empty() {
                self.browser_url_input = status.url.clone();
            }
        }

        if status.running {
            self.request_browser_capture(false);
        }

        ui.horizontal(|ui| {
            ui.label(
                RichText::new(if is_zh {
                    "Chromium 浏览器"
                } else {
                    "Chromium Browser"
                })
                .font(font_medium(21.0))
                .color(p.on_surface),
            );
            ui.add_space(6.0);
            let badge_text = if status.needs_login {
                if is_zh {
                    format!("等待登录验证 · CDP :{}", status.port)
                } else {
                    format!("Login Required · CDP :{}", status.port)
                }
            } else if status.running {
                if is_zh {
                    format!("运行中 · CDP :{}", status.port)
                } else {
                    format!("Running · CDP :{}", status.port)
                }
            } else if is_zh {
                "未运行".to_string()
            } else {
                "Stopped".to_string()
            };
            draw_m3_badge(ui, p, &badge_text);
        });

        ui.add_space(10.0);

        m3_card(p)
            .inner_margin(Margin::symmetric(14.0, 10.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(7.0, 7.0);

                    let url_w = (ui.available_width() - 290.0).clamp(160.0, 420.0);
                    let resp = draw_m3_text_input(
                        ui,
                        p,
                        &mut self.browser_url_input,
                        "https://user.qzone.qq.com",
                        url_w,
                    );
                    if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        let u = self.browser_url_input.trim().to_string();
                        if !u.is_empty() {
                            if status.running {
                                let _ = self.browser_cmd_tx.send(BrowserCommand::Navigate(u));
                            } else {
                                let _ = self.browser_cmd_tx.send(BrowserCommand::Start(Some(u)));
                            }
                        }
                    }

                    if draw_m3_pill_button(
                        ui,
                        p,
                        if is_zh { "前往" } else { "Go" },
                        ButtonVariant::Tonal,
                        32.0,
                    )
                    .clicked()
                    {
                        let u = self.browser_url_input.trim().to_string();
                        let target = if u.is_empty() { None } else { Some(u.clone()) };
                        if status.running {
                            if let Some(go) = target {
                                let _ = self.browser_cmd_tx.send(BrowserCommand::Navigate(go));
                            }
                        } else {
                            let _ = self.browser_cmd_tx.send(BrowserCommand::Start(target));
                        }
                    }

                    if status.running {
                        if draw_m3_pill_button(
                            ui,
                            p,
                            if is_zh { "刷新" } else { "Reload" },
                            ButtonVariant::Outlined,
                            32.0,
                        )
                        .clicked()
                        {
                            let _ = self.browser_cmd_tx.send(BrowserCommand::Reload);
                        }
                        if status.manual {
                            if draw_m3_pill_button(
                                ui,
                                p,
                                if is_zh { "关闭" } else { "Stop" },
                                ButtonVariant::Outlined,
                                32.0,
                            )
                            .clicked()
                            {
                                let _ = self.browser_cmd_tx.send(BrowserCommand::Stop);
                                self.browser_texture = None;
                            }
                        }
                    } else if draw_m3_pill_button(
                        ui,
                        p,
                        if is_zh {
                            "启动浏览器"
                        } else {
                            "Launch Browser"
                        },
                        ButtonVariant::Filled,
                        32.0,
                    )
                    .clicked()
                    {
                        let target = if self.browser_url_input.trim().is_empty() {
                            None
                        } else {
                            Some(self.browser_url_input.trim().to_string())
                        };
                        let _ = self.browser_cmd_tx.send(BrowserCommand::Start(target));
                    }
                });

                if status.running {
                    ui.add_space(7.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(7.0, 6.0);
                        let input_w = (ui.available_width() - 240.0).clamp(140.0, 320.0);
                        let text_resp = draw_m3_text_input(
                            ui,
                            p,
                            &mut self.browser_text_input,
                            if is_zh {
                                "向页面焦点输入框发送文字..."
                            } else {
                                "Send text to focused input..."
                            },
                            input_w,
                        );
                        let send_enter =
                            text_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if send_enter
                            || draw_m3_pill_button(
                                ui,
                                p,
                                if is_zh { "输入" } else { "Type" },
                                ButtonVariant::Tonal,
                                30.0,
                            )
                            .clicked()
                        {
                            let txt = std::mem::take(&mut self.browser_text_input);
                            if !txt.is_empty() {
                                let _ = self.browser_cmd_tx.send(BrowserCommand::InsertText(txt));
                            }
                        }
                        if draw_m3_pill_button(
                            ui,
                            p,
                            if is_zh { "回车" } else { "Enter" },
                            ButtonVariant::Outlined,
                            30.0,
                        )
                        .clicked()
                        {
                            let _ = self
                                .browser_cmd_tx
                                .send(BrowserCommand::PressKey("Enter".to_string()));
                        }
                        if draw_m3_pill_button(
                            ui,
                            p,
                            if is_zh { "退格" } else { "Backspace" },
                            ButtonVariant::Outlined,
                            30.0,
                        )
                        .clicked()
                        {
                            let _ = self
                                .browser_cmd_tx
                                .send(BrowserCommand::PressKey("Backspace".to_string()));
                        }
                    });
                }

                if let Some(notice) = &self.browser_notice {
                    ui.add_space(6.0);
                    let (txt, color) = match notice {
                        StatusNotice::Ok(s) => (s.as_str(), p.log_info),
                        StatusNotice::Err(s) => (s.as_str(), p.log_exception),
                    };
                    ui.label(RichText::new(txt).font(font_regular(12.5)).color(color));
                }
            });

        ui.add_space(10.0);

        let avail_h = ui.available_height().max(220.0);
        Frame::none()
            .fill(p.surface_container)
            .stroke(Stroke::new(1.0_f32, p.outline_variant))
            .rounding(Rounding::same(16.0))
            .inner_margin(Margin::same(8.0))
            .show(ui, |ui| {
                ui.set_min_size(Vec2::new(ui.available_width(), (avail_h - 18.0).max(200.0)));
                if status.running {
                    if let Some(tex) = &self.browser_texture {
                        let (fw, fh) = self.browser_frame_size;
                        let aspect = fw as f32 / fh.max(1) as f32;
                        let max_w = ui.available_width().max(120.0);
                        let max_h = ui.available_height().max(120.0);
                        let (disp_w, disp_h) = if max_w / max_h > aspect {
                            (max_h * aspect, max_h)
                        } else {
                            (max_w, max_w / aspect)
                        };
                        ui.centered_and_justified(|ui| {
                            let (img_rect, resp) = ui.allocate_exact_size(
                                Vec2::new(disp_w, disp_h),
                                Sense::click(),
                            );
                            let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                            ui.painter().image(
                                tex.id(),
                                img_rect,
                                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                Color32::WHITE,
                            );

                            if resp.clicked() {
                                if let Some(pos) = resp.interact_pointer_pos() {
                                    let nx = ((pos.x - img_rect.left()) / img_rect.width())
                                        .clamp(0.0, 1.0);
                                    let ny = ((pos.y - img_rect.top()) / img_rect.height())
                                        .clamp(0.0, 1.0);
                                    let cx = nx as f64 * fw as f64;
                                    let cy = ny as f64 * fh as f64;
                                    let _ = self
                                        .browser_cmd_tx
                                        .send(BrowserCommand::Click(cx, cy));
                                }
                            }

                            if resp.hovered() {
                                let scroll_y = ui.input(|i| i.smooth_scroll_delta.y);
                                if scroll_y.abs() > 1.0 {
                                    if let Some(pos) = ui.input(|i| i.pointer.hover_pos()) {
                                        let nx = ((pos.x - img_rect.left()) / img_rect.width())
                                            .clamp(0.0, 1.0);
                                        let ny = ((pos.y - img_rect.top()) / img_rect.height())
                                            .clamp(0.0, 1.0);
                                        let cx = nx as f64 * fw as f64;
                                        let cy = ny as f64 * fh as f64;
                                        let _ = self.browser_cmd_tx.send(BrowserCommand::Scroll(
                                            cx,
                                            cy,
                                            (-scroll_y * 2.5) as f64,
                                        ));
                                    }
                                }
                            }
                        });
                    } else {
                        ui.centered_and_justified(|ui| {
                            ui.label(
                                RichText::new(if is_zh {
                                    "正在连接后台 Chromium 画面..."
                                } else {
                                    "Connecting to headless Chromium viewport..."
                                })
                                .font(font_regular(14.0))
                                .color(p.on_surface_variant),
                            );
                        });
                    }
                } else {
                    ui.centered_and_justified(|ui| {
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new(if is_zh {
                                    "后台 Chromium 当前未运行"
                                } else {
                                    "Background Chromium is not running"
                                })
                                .font(font_medium(15.0))
                                .color(p.on_surface),
                            );
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(if is_zh {
                                    "点击上方「启动浏览器」可手动登录 QQ 空间；当 QZone Sync 需要扫码验证时，也会自动在此处显示画面。"
                                } else {
                                    "Click Launch Browser above to sign in to QZone manually, or wait for QZone Sync to open it automatically when login verification is needed."
                                })
                                .font(font_regular(13.0))
                                .color(p.on_surface_variant),
                            );
                        });
                    });
                }
            });
    }
}

fn draw_m3_text_input(
    ui: &mut Ui,
    p: &M3Palette,
    text: &mut String,
    hint: &str,
    width: f32,
) -> Response {
    Frame::none()
        .fill(p.surface)
        .stroke(Stroke::new(1.0_f32, p.outline_variant))
        .rounding(Rounding::same(16.0))
        .inner_margin(Margin::symmetric(12.0, 6.0))
        .show(ui, |ui| {
            ui.set_width(width);
            ui.add(
                egui::TextEdit::singleline(text)
                    .frame(false)
                    .font(font_regular(13.0))
                    .hint_text(RichText::new(hint).color(p.on_surface_variant))
                    .desired_width(width),
            )
        })
        .inner
}

fn spawn_browser_worker() -> (
    std::sync::mpsc::Sender<BrowserCommand>,
    std::sync::mpsc::Receiver<BrowserEvent>,
) {
    let (cmd_tx, cmd_rx) = std::sync::mpsc::channel::<BrowserCommand>();
    let (evt_tx, evt_rx) = std::sync::mpsc::channel::<BrowserEvent>();
    let _ = std::thread::Builder::new()
        .name("sanctuary-browser-cdp".to_string())
        .spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return;
            };
            let capture_and_send =
                |rt: &tokio::runtime::Runtime, evt_tx: &std::sync::mpsc::Sender<BrowserEvent>| {
                    match rt.block_on(crate::sync::qzone_sync::chromium_capture_jpeg()) {
                        Ok(jpeg) => {
                            if let Ok(dyn_img) = image::load_from_memory(&jpeg) {
                                let rgba = dyn_img.to_rgba8();
                                let (w, h) = rgba.dimensions();
                                let color_img = egui::ColorImage::from_rgba_unmultiplied(
                                    [w as usize, h as usize],
                                    rgba.as_raw(),
                                );
                                let _ = evt_tx.send(BrowserEvent::Frame(color_img, w, h));
                                return;
                            }
                            let _ = evt_tx.send(BrowserEvent::CaptureDone);
                        }
                        Err(_) => {
                            let _ = evt_tx.send(BrowserEvent::CaptureDone);
                        }
                    }
                };

            while let Ok(cmd) = cmd_rx.recv() {
                match cmd {
                    BrowserCommand::Start(url) => {
                        let _ = evt_tx.send(BrowserEvent::Notice(StatusNotice::Ok(
                            "正在启动后台 Chromium...".to_string(),
                        )));
                        match rt.block_on(crate::sync::qzone_sync::start_manual_chromium(url)) {
                            Ok(port) => {
                                let _ = evt_tx.send(BrowserEvent::Notice(StatusNotice::Ok(
                                    format!("后台 Chromium 已启动 (CDP :{})", port),
                                )));
                                std::thread::sleep(Duration::from_millis(600));
                                capture_and_send(&rt, &evt_tx);
                            }
                            Err(e) => {
                                let _ = evt_tx.send(BrowserEvent::Notice(StatusNotice::Err(
                                    format!("启动失败: {}", e),
                                )));
                            }
                        }
                    }
                    BrowserCommand::Stop => {
                        crate::sync::qzone_sync::stop_manual_chromium();
                        let _ = evt_tx.send(BrowserEvent::Notice(StatusNotice::Ok(
                            "已关闭手动启动的后台 Chromium".to_string(),
                        )));
                    }
                    BrowserCommand::Capture => {
                        capture_and_send(&rt, &evt_tx);
                    }
                    BrowserCommand::Navigate(u) => {
                        match rt.block_on(crate::sync::qzone_sync::chromium_navigate(&u)) {
                            Ok(()) => {
                                std::thread::sleep(Duration::from_millis(450));
                                capture_and_send(&rt, &evt_tx);
                            }
                            Err(e) => {
                                let _ = evt_tx.send(BrowserEvent::Notice(StatusNotice::Err(
                                    format!("跳转失败: {}", e),
                                )));
                            }
                        }
                    }
                    BrowserCommand::Reload => {
                        let _ = rt.block_on(crate::sync::qzone_sync::chromium_reload());
                        std::thread::sleep(Duration::from_millis(450));
                        capture_and_send(&rt, &evt_tx);
                    }
                    BrowserCommand::Click(x, y) => {
                        let _ = rt.block_on(crate::sync::qzone_sync::chromium_click(x, y));
                        std::thread::sleep(Duration::from_millis(220));
                        capture_and_send(&rt, &evt_tx);
                    }
                    BrowserCommand::Scroll(x, y, dy) => {
                        let _ = rt.block_on(crate::sync::qzone_sync::chromium_scroll(x, y, dy));
                        std::thread::sleep(Duration::from_millis(160));
                        capture_and_send(&rt, &evt_tx);
                    }
                    BrowserCommand::InsertText(txt) => {
                        let _ = rt.block_on(crate::sync::qzone_sync::chromium_insert_text(&txt));
                        std::thread::sleep(Duration::from_millis(180));
                        capture_and_send(&rt, &evt_tx);
                    }
                    BrowserCommand::PressKey(key) => {
                        let _ = rt.block_on(crate::sync::qzone_sync::chromium_press_key(&key));
                        std::thread::sleep(Duration::from_millis(200));
                        capture_and_send(&rt, &evt_tx);
                    }
                }
            }
        });
    (cmd_tx, evt_rx)
}

fn linux_window_rounding(ctx: &Context) -> Rounding {
    #[cfg(target_os = "linux")]
    {
        let is_max = ctx.input(|i| {
            i.viewport().maximized.unwrap_or(false) || i.viewport().fullscreen.unwrap_or(false)
        });
        if is_max {
            Rounding::ZERO
        } else {
            Rounding::same(14.0)
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = ctx;
        Rounding::ZERO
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

#[derive(Clone, Copy)]
pub(crate) enum ButtonVariant {
    Filled,
    Tonal,
    Outlined,
}

/// 精致的自定义 Material 3 胶囊按钮（统一高度、精准文字居中、柔和平滑的状态层反馈）。
pub(crate) fn draw_m3_pill_button(
    ui: &mut Ui,
    p: &M3Palette,
    label: &str,
    variant: ButtonVariant,
    height: f32,
) -> Response {
    let font = match variant {
        ButtonVariant::Filled => font_medium(13.5),
        ButtonVariant::Tonal | ButtonVariant::Outlined => font_regular(13.0),
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), p.on_surface);
    let pad_x = if height >= 36.0 { 18.0 } else { 14.0 };
    let desired = Vec2::new((galley.size().x + pad_x * 2.0).max(58.0), height);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);

    let (base_fill, fg, stroke) = match variant {
        ButtonVariant::Filled => (p.primary, p.on_primary, Stroke::NONE),
        ButtonVariant::Tonal => (p.surface_container_high, p.on_surface, Stroke::NONE),
        ButtonVariant::Outlined => (
            Color32::TRANSPARENT,
            p.on_surface,
            Stroke::new(1.0_f32, p.outline_variant),
        ),
    };

    let (hover_t, press_t) = animate_button_state(
        ui.ctx(),
        resp.id,
        resp.hovered(),
        resp.is_pointer_button_down_on(),
    );
    let fill = apply_animated_state(base_fill, p, hover_t, press_t);

    let rounding = Rounding::same(height * 0.5);
    let painter = ui.painter();
    painter.rect(rect, rounding, fill, stroke);
    painter.text(rect.center(), Align2::CENTER_CENTER, label, font, fg);
    resp
}

#[derive(Clone, Copy)]
enum IconKind {
    Copy,
    Check,
    Trash,
}

/// 极简圆形 SVG 风格矢量图标按钮（32×32，带悬停提示与平滑渐暗渐亮动效）。
fn draw_m3_icon_button(
    ui: &mut Ui,
    p: &M3Palette,
    icon: IconKind,
    tooltip: &str,
    variant: ButtonVariant,
) -> Response {
    let size = 32.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let resp = resp
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tooltip);

    let (base_fill, fg, stroke) = match variant {
        ButtonVariant::Filled => (p.primary, p.on_primary, Stroke::NONE),
        ButtonVariant::Tonal => (p.surface_container_high, p.on_surface, Stroke::NONE),
        ButtonVariant::Outlined => (
            Color32::TRANSPARENT,
            p.on_surface_variant,
            Stroke::new(1.0_f32, p.outline_variant),
        ),
    };
    let (hover_t, press_t) = animate_button_state(
        ui.ctx(),
        resp.id,
        resp.hovered(),
        resp.is_pointer_button_down_on(),
    );
    let fill = apply_animated_state(base_fill, p, hover_t, press_t);

    let painter = ui.painter();
    painter.rect(rect, Rounding::same(size * 0.5), fill, stroke);

    let icon_fg = match icon {
        IconKind::Check => p.log_info,
        _ => fg,
    };
    let c = rect.center();
    match icon {
        IconKind::Copy => paint_copy_icon(painter, c, 15.0, icon_fg),
        IconKind::Check => paint_check_icon(painter, c, 15.0, icon_fg),
        IconKind::Trash => paint_trash_icon(painter, c, 15.0, icon_fg),
    }

    resp
}

fn paint_copy_icon(painter: &egui::Painter, c: Pos2, size: f32, color: Color32) {
    let s = Stroke::new(1.45_f32, color);
    let w = size * 0.54;
    let h = size * 0.64;
    // 前层矩形（右下偏移）
    let front = Rect::from_min_size(Pos2::new(c.x - w * 0.30, c.y - h * 0.34), Vec2::new(w, h));
    painter.rect_stroke(front, Rounding::same(2.0), s);
    // 后层轮廓（左上偏移的 L 形边）
    let bx = front.left() - size * 0.18;
    let by = front.top() - size * 0.18;
    painter.line_segment([Pos2::new(bx, by + h * 0.72), Pos2::new(bx, by)], s);
    painter.line_segment([Pos2::new(bx, by), Pos2::new(bx + w * 0.76, by)], s);
}

fn paint_check_icon(painter: &egui::Painter, c: Pos2, size: f32, color: Color32) {
    let s = Stroke::new(1.8_f32, color);
    let p1 = Pos2::new(c.x - size * 0.34, c.y + size * 0.02);
    let p2 = Pos2::new(c.x - size * 0.08, c.y + size * 0.28);
    let p3 = Pos2::new(c.x + size * 0.36, c.y - size * 0.26);
    painter.line_segment([p1, p2], s);
    painter.line_segment([p2, p3], s);
}

fn paint_trash_icon(painter: &egui::Painter, c: Pos2, size: f32, color: Color32) {
    let s = Stroke::new(1.45_f32, color);
    let half_w = size * 0.36;
    let top_y = c.y - size * 0.24;
    let bot_y = c.y + size * 0.38;
    // 桶盖与提手
    painter.line_segment(
        [
            Pos2::new(c.x - half_w - 1.5, top_y),
            Pos2::new(c.x + half_w + 1.5, top_y),
        ],
        s,
    );
    painter.line_segment(
        [
            Pos2::new(c.x - size * 0.14, top_y - 2.3),
            Pos2::new(c.x + size * 0.14, top_y - 2.3),
        ],
        s,
    );
    // 桶身
    let body = Rect::from_min_max(
        Pos2::new(c.x - half_w + 1.0, top_y),
        Pos2::new(c.x + half_w - 1.0, bot_y),
    );
    painter.rect_stroke(body, Rounding::same(2.0), s);
    // 内部两条竖纹
    let inner_top = top_y + size * 0.16;
    let inner_bot = bot_y - size * 0.14;
    painter.line_segment(
        [
            Pos2::new(c.x - size * 0.12, inner_top),
            Pos2::new(c.x - size * 0.12, inner_bot),
        ],
        Stroke::new(1.2_f32, color),
    );
    painter.line_segment(
        [
            Pos2::new(c.x + size * 0.12, inner_top),
            Pos2::new(c.x + size * 0.12, inner_bot),
        ],
        Stroke::new(1.2_f32, color),
    );
}

/// 带外链矢量箭头的 M3 主按钮（用于“前往 GitHub 仓库”）。
fn draw_m3_external_link_button(ui: &mut Ui, p: &M3Palette, label: &str) -> Response {
    let font = font_medium(14.0);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), p.on_primary);
    let height = 40.0;
    let width = galley.size().x + 52.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);

    let (hover_t, press_t) = animate_button_state(
        ui.ctx(),
        resp.id,
        resp.hovered(),
        resp.is_pointer_button_down_on(),
    );
    let fill = apply_animated_state(p.primary, p, hover_t, press_t);

    let painter = ui.painter();
    painter.rect_filled(rect, Rounding::same(height * 0.5), fill);

    let text_x = rect.left() + 20.0;
    painter.text(
        Pos2::new(text_x, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        font,
        p.on_primary,
    );

    // 右侧自绘矢量外链箭头
    let ax = rect.right() - 21.0;
    let ay = rect.center().y;
    let s = Stroke::new(1.7_f32, p.on_primary);
    painter.line_segment(
        [Pos2::new(ax - 4.0, ay + 4.0), Pos2::new(ax + 4.0, ay - 4.0)],
        s,
    );
    painter.line_segment(
        [Pos2::new(ax - 1.5, ay - 4.0), Pos2::new(ax + 4.0, ay - 4.0)],
        s,
    );
    painter.line_segment(
        [Pos2::new(ax + 4.0, ay - 4.0), Pos2::new(ax + 4.0, ay + 1.5)],
        s,
    );

    resp
}

/// M3 筛选标签 Chip（支持语义色小圆点与激活态高亮）。
fn draw_m3_filter_chip(
    ui: &mut Ui,
    p: &M3Palette,
    label: &str,
    selected: bool,
    accent: Color32,
) -> Response {
    let font = if selected {
        font_medium(13.0)
    } else {
        font_regular(13.0)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), p.on_surface);
    let height = 32.0;
    let width = galley.size().x + 34.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);

    let base_fill = if selected {
        p.primary_container
    } else {
        p.surface
    };
    let (hover_t, press_t) = animate_button_state(
        ui.ctx(),
        resp.id,
        resp.hovered(),
        resp.is_pointer_button_down_on(),
    );
    let fill = apply_animated_state(base_fill, p, hover_t, press_t);
    let stroke = if selected {
        Stroke::NONE
    } else {
        Stroke::new(1.0_f32, p.outline_variant)
    };
    let fg = if selected {
        p.on_primary_container
    } else {
        p.on_surface
    };

    let painter = ui.painter();
    painter.rect(rect, Rounding::same(16.0), fill, stroke);
    painter.circle_filled(Pos2::new(rect.left() + 13.0, rect.center().y), 3.6, accent);
    painter.text(
        Pos2::new(rect.left() + 22.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        font,
        fg,
    );
    resp
}

/// M3 切换胶囊按钮（带激活状态指示点）。
fn draw_m3_toggle_pill(
    ui: &mut Ui,
    p: &M3Palette,
    label: &str,
    on: bool,
    accent: Color32,
) -> Response {
    let font = if on {
        font_medium(13.0)
    } else {
        font_regular(13.0)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), p.on_surface);
    let height = 32.0;
    let width = galley.size().x + 34.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);

    let base_fill = if on {
        p.primary_container
    } else {
        p.surface_container_high
    };
    let (hover_t, press_t) = animate_button_state(
        ui.ctx(),
        resp.id,
        resp.hovered(),
        resp.is_pointer_button_down_on(),
    );
    let fill = apply_animated_state(base_fill, p, hover_t, press_t);
    let fg = if on {
        p.on_primary_container
    } else {
        p.on_surface_variant
    };
    let dot_color = if on { accent } else { p.outline };

    let painter = ui.painter();
    painter.rect_filled(rect, Rounding::same(16.0), fill);
    painter.circle_filled(
        Pos2::new(rect.left() + 13.0, rect.center().y),
        3.6,
        dot_color,
    );
    painter.text(
        Pos2::new(rect.left() + 22.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        font,
        fg,
    );
    resp
}

/// 轻量 M3 信息徽章（用于日志总数、色相角度等）。
pub(crate) fn draw_m3_badge(ui: &mut Ui, p: &M3Palette, text: &str) {
    let font = font_medium(12.0);
    let galley =
        ui.painter()
            .layout_no_wrap(text.to_string(), font.clone(), p.on_secondary_container);
    let desired = Vec2::new(galley.size().x + 16.0, 22.0);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());
    ui.painter()
        .rect_filled(rect, Rounding::same(11.0), p.secondary_container);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        font,
        p.on_secondary_container,
    );
}

/// M3 圆角胶囊搜索框（统一 32px 高度，带放大镜图标与一键清空）。
fn draw_m3_search_box(ui: &mut Ui, p: &M3Palette, query: &mut String, hint: &str, width: f32) {
    let height = 32.0;
    Frame::none()
        .fill(p.surface)
        .stroke(Stroke::new(1.0_f32, p.outline_variant))
        .rounding(Rounding::same(16.0))
        .inner_margin(Margin::symmetric(10.0, 0.0))
        .show(ui, |ui| {
            ui.set_height(height);
            ui.set_width((width - 20.0).max(110.0));
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                // 自绘放大镜图标
                let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                let c = Pos2::new(icon_rect.center().x - 1.5, icon_rect.center().y - 1.5);
                let s = Stroke::new(1.4_f32, p.on_surface_variant);
                ui.painter().circle_stroke(c, 4.3, s);
                ui.painter().line_segment(
                    [
                        Pos2::new(c.x + 3.1, c.y + 3.1),
                        Pos2::new(c.x + 6.4, c.y + 6.4),
                    ],
                    s,
                );

                let clear_w = if query.is_empty() { 0.0 } else { 18.0 };
                let edit_w = (ui.available_width() - clear_w).max(60.0);
                ui.add_sized(
                    Vec2::new(edit_w, 22.0),
                    TextEdit::singleline(query)
                        .frame(false)
                        .font(font_regular(13.0))
                        .hint_text(hint),
                );

                if !query.is_empty() {
                    let (cr, cresp) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::click());
                    let cresp = cresp.on_hover_cursor(CursorIcon::PointingHand);
                    let cs = Stroke::new(1.5_f32, p.on_surface_variant);
                    let cc = cr.center();
                    ui.painter().line_segment(
                        [
                            Pos2::new(cc.x - 3.5, cc.y - 3.5),
                            Pos2::new(cc.x + 3.5, cc.y + 3.5),
                        ],
                        cs,
                    );
                    ui.painter().line_segment(
                        [
                            Pos2::new(cc.x + 3.5, cc.y - 3.5),
                            Pos2::new(cc.x - 3.5, cc.y + 3.5),
                        ],
                        cs,
                    );
                    if cresp.clicked() {
                        query.clear();
                    }
                }
            });
        });
}

fn draw_config_section(
    ui: &mut Ui,
    p: &M3Palette,
    title: &str,
    path_hint: &str,
    fields: &mut [ConfigField],
    filter: &str,
    narrow: bool,
    card_outer_w: f32,
    is_zh: bool,
) {
    let content_w = (card_outer_w - 38.0).max(200.0);
    m3_card(p).show(ui, |ui| {
        ui.set_width(content_w);
        ui.set_max_width(content_w);
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(title)
                    .font(font_medium(16.5))
                    .color(p.on_surface),
            );
            ui.add_space(6.0);
            let count_txt = if is_zh {
                format!("{} 项", fields.len())
            } else {
                format!("{} items", fields.len())
            };
            draw_m3_badge(ui, p, &count_txt);
            ui.add_space(6.0);
            ui.label(
                RichText::new(path_hint)
                    .font(font_mono(11.5))
                    .color(p.on_surface_variant),
            );
        });
        ui.add_space(12.0);

        let mut shown = 0usize;
        for field in fields.iter_mut() {
            if !filter.is_empty()
                && !field.key.to_ascii_lowercase().contains(filter)
                && !field.desc.to_ascii_lowercase().contains(filter)
                && !field.desc_en.to_ascii_lowercase().contains(filter)
                && !field.value.to_ascii_lowercase().contains(filter)
            {
                continue;
            }
            if shown > 0 {
                ui.add_space(10.0);
                let line_w = content_w.max(10.0);
                let (r, _) = ui.allocate_exact_size(Vec2::new(line_w, 1.0), Sense::hover());
                ui.painter().line_segment(
                    [r.left_center(), r.right_center()],
                    Stroke::new(0.8_f32, p.outline_variant),
                );
                ui.add_space(10.0);
            }
            shown += 1;

            let desc_text = field.desc_for(is_zh).to_string();
            let inner_w = content_w;
            if narrow {
                // 窄屏自动切换为：说明 + 配置项在上，多行自动拉长输入框在下
                ui.vertical(|ui| {
                    ui.set_width(inner_w);
                    ui.add(
                        egui::Label::new(
                            RichText::new(&desc_text)
                                .font(font_regular(12.0))
                                .color(p.on_surface_variant),
                        )
                        .wrap(),
                    );
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(&field.key)
                            .font(font_mono_bold(13.5))
                            .color(p.on_surface),
                    );
                    ui.add_space(6.0);
                    draw_autogrow_input(ui, p, &mut field.value, inner_w);
                });
            } else {
                // 宽屏：左侧说明+配置项，右侧圆角多行自动向下拉长输入框（精确对齐卡片宽度）
                let gap = 14.0;
                let left_w = (inner_w * 0.38).clamp(170.0, 300.0);
                let right_w = (inner_w - left_w - gap).max(160.0);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    ui.allocate_ui_with_layout(
                        Vec2::new(left_w, 0.0),
                        Layout::top_down(Align::LEFT),
                        |ui| {
                            ui.set_width(left_w);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&desc_text)
                                        .font(font_regular(12.0))
                                        .color(p.on_surface_variant),
                                )
                                .wrap(),
                            );
                            ui.add_space(3.0);
                            ui.label(
                                RichText::new(&field.key)
                                    .font(font_mono_bold(13.5))
                                    .color(p.on_surface),
                            );
                        },
                    );
                    draw_autogrow_input(ui, p, &mut field.value, right_w);
                });
            }
        }

        if shown == 0 {
            ui.label(
                RichText::new(if is_zh {
                    "该配置文件中无匹配项"
                } else {
                    "No matching entries in this file"
                })
                .font(font_regular(13.0))
                .color(p.on_surface_variant),
            );
        }
    });
}

/// 圆角多行输入框，随内容自动向下拉长，聚焦时呈现 M3 主色描边。
fn draw_autogrow_input(ui: &mut Ui, p: &M3Palette, value: &mut String, width: f32) {
    let edit_w = (width - 26.0).max(80.0);
    let inner = Frame::none()
        .fill(p.surface)
        .stroke(Stroke::new(1.0_f32, p.outline_variant))
        .rounding(Rounding::same(14.0))
        .inner_margin(Margin::symmetric(12.0, 8.0))
        .show(ui, |ui| {
            ui.add_sized(
                Vec2::new(edit_w, 22.0),
                TextEdit::multiline(value)
                    .frame(false)
                    .desired_rows(1)
                    .desired_width(edit_w)
                    .font(font_mono(13.0))
                    .lock_focus(false),
            )
        });

    if inner.inner.has_focus() {
        ui.painter().rect_stroke(
            inner.response.rect,
            Rounding::same(14.0),
            Stroke::new(1.5_f32, p.primary),
        );
    }
}

/// 深色日志终端面板内的高对比度三色映射：正常（绿）、运行错误（黄）、运行异常（红）。
fn terminal_log_color_for(level: &str) -> Color32 {
    match level.to_ascii_uppercase().as_str() {
        "EXCEPTION" | "FATAL" | "PANIC" => Color32::from_rgb(255, 114, 114),
        "WARN" | "ERROR" => Color32::from_rgb(255, 212, 102),
        _ => Color32::from_rgb(122, 224, 145),
    }
}

/// 精致的自定义 M3 分段切换控件（带平滑滑动胶囊指示器，无生硬方框悬停边）。
fn draw_m3_segmented<T: Copy + PartialEq>(
    ui: &mut Ui,
    p: &M3Palette,
    id_salt: &str,
    current: &mut T,
    options: &[(T, &str)],
) -> bool {
    let mut changed = false;
    let count = options.len().max(1);
    let active_idx = options
        .iter()
        .position(|(v, _)| *v == *current)
        .unwrap_or(0);

    let font = font_medium(13.0);
    let max_text_w = options
        .iter()
        .map(|(_, label)| {
            ui.painter()
                .layout_no_wrap((*label).to_string(), font.clone(), p.on_surface)
                .size()
                .x
        })
        .fold(0.0_f32, f32::max);

    let seg_w = (max_text_w + 30.0).max(84.0);
    let seg_h = 30.0;
    let pad = 3.0;
    let total_size = Vec2::new(seg_w * count as f32 + pad * 2.0, seg_h + pad * 2.0);
    let (outer_rect, _) = ui.allocate_exact_size(total_size, Sense::hover());

    let painter = ui.painter();
    painter.rect(
        outer_rect,
        Rounding::same(total_size.y * 0.5),
        p.surface_container_high,
        Stroke::new(1.0_f32, p.outline_variant),
    );

    let anim_idx =
        ui.ctx()
            .animate_value_with_time(ui.make_persistent_id(id_salt), active_idx as f32, 0.16);
    let indicator_x = outer_rect.left() + pad + anim_idx * seg_w;
    let indicator_rect = Rect::from_min_size(
        Pos2::new(indicator_x, outer_rect.top() + pad),
        Vec2::new(seg_w, seg_h),
    );
    painter.rect_filled(indicator_rect, Rounding::same(seg_h * 0.5), p.primary);

    for (idx, &(val, label)) in options.iter().enumerate() {
        let seg_rect = Rect::from_min_size(
            Pos2::new(
                outer_rect.left() + pad + idx as f32 * seg_w,
                outer_rect.top() + pad,
            ),
            Vec2::new(seg_w, seg_h),
        );
        let resp = ui
            .interact(
                seg_rect,
                ui.make_persistent_id((id_salt, idx)),
                Sense::click(),
            )
            .on_hover_cursor(CursorIcon::PointingHand);

        let is_active = idx == active_idx;
        let (hover_t, press_t) = animate_button_state(
            ui.ctx(),
            resp.id,
            !is_active && resp.hovered(),
            !is_active && resp.is_pointer_button_down_on(),
        );
        let seg_overlay = apply_animated_state(Color32::TRANSPARENT, p, hover_t, press_t);
        if seg_overlay != Color32::TRANSPARENT {
            painter.rect_filled(seg_rect, Rounding::same(seg_h * 0.5), seg_overlay);
        }
        if resp.clicked() && !is_active {
            *current = val;
            changed = true;
        }

        let fg = if is_active {
            p.on_primary
        } else {
            p.on_surface
        };
        let label_font = if is_active {
            font_medium(13.0)
        } else {
            font_regular(13.0)
        };
        painter.text(
            seg_rect.center(),
            Align2::CENTER_CENTER,
            label,
            label_font,
            fg,
        );
    }

    changed
}

/// 彩虹色相滑块（中间透明圆环滑钮，可透出所选色调）。
fn draw_hue_slider(ui: &mut Ui, hue: &mut f32, width: f32) -> Response {
    let height = 32.0;
    let (rect, mut resp) =
        ui.allocate_exact_size(Vec2::new(width, height), Sense::click_and_drag());
    resp = resp.on_hover_cursor(CursorIcon::PointingHand);

    if resp.dragged() || resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let t = ((pos.x - (rect.left() + 12.0)) / (rect.width() - 24.0)).clamp(0.0, 1.0);
            *hue = (t * 360.0).round().clamp(0.0, 360.0);
            resp.mark_changed();
        }
    }

    let painter = ui.painter();
    let track = Rect::from_min_max(
        Pos2::new(rect.left() + 12.0, rect.center().y - 5.5),
        Pos2::new(rect.right() - 12.0, rect.center().y + 5.5),
    );

    // 两侧半圆端盖 + 中间平滑彩虹网格
    painter.circle_filled(
        Pos2::new(track.left(), rect.center().y),
        5.5,
        hsl(0.0, 0.85, 0.55),
    );
    painter.circle_filled(
        Pos2::new(track.right(), rect.center().y),
        5.5,
        hsl(360.0, 0.85, 0.55),
    );

    let steps = 48usize;
    let mut mesh = Mesh::default();
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let x = egui::lerp(track.left()..=track.right(), t);
        let c = hsl(t * 360.0, 0.85, 0.55);
        mesh.colored_vertex(Pos2::new(x, track.top()), c);
        mesh.colored_vertex(Pos2::new(x, track.bottom()), c);
        if i < steps {
            let base = (i * 2) as u32;
            mesh.add_triangle(base, base + 1, base + 2);
            mesh.add_triangle(base + 1, base + 3, base + 2);
        }
    }
    painter.add(Shape::mesh(mesh));

    let t = (hue.rem_euclid(360.0) / 360.0).clamp(0.0, 1.0);
    let cx = egui::lerp(track.left()..=track.right(), t);
    let center = Pos2::new(cx, rect.center().y);

    if resp.hovered() || resp.dragged() {
        painter.circle_filled(center, 15.0, Color32::from_black_alpha(18));
    }

    // 透明中空圆环滑钮（可看到下方彩虹颜色）
    painter.circle_stroke(
        center,
        11.0,
        Stroke::new(1.5_f32, Color32::from_black_alpha(110)),
    );
    painter.circle_stroke(center, 9.2, Stroke::new(2.8_f32, Color32::WHITE));

    resp
}

/// M3 刻度滑块（用于日志字号 `10..=20 pt`，下方带离散刻度点）。
fn draw_tick_slider(
    ui: &mut Ui,
    p: &M3Palette,
    value: &mut f32,
    min: f32,
    max: f32,
    width: f32,
) -> Response {
    let height = 34.0;
    let (rect, mut resp) =
        ui.allocate_exact_size(Vec2::new(width, height), Sense::click_and_drag());
    resp = resp.on_hover_cursor(CursorIcon::PointingHand);

    let track_left = rect.left() + 12.0;
    let track_right = rect.right() - 12.0;
    let track_y = rect.top() + 13.0;

    if resp.dragged() || resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let t = ((pos.x - track_left) / (track_right - track_left)).clamp(0.0, 1.0);
            let snapped = (min + t * (max - min)).round().clamp(min, max);
            if (*value - snapped).abs() > f32::EPSILON {
                *value = snapped;
                resp.mark_changed();
            }
        }
    }

    let painter = ui.painter();
    let t = ((*value - min) / (max - min)).clamp(0.0, 1.0);
    let knob_x = egui::lerp(track_left..=track_right, t);

    let inactive_rect = Rect::from_min_max(
        Pos2::new(track_left, track_y - 3.0),
        Pos2::new(track_right, track_y + 3.0),
    );
    painter.rect_filled(inactive_rect, Rounding::same(3.0), p.outline_variant);

    let active_rect = Rect::from_min_max(
        Pos2::new(track_left, track_y - 3.0),
        Pos2::new(knob_x, track_y + 3.0),
    );
    painter.rect_filled(active_rect, Rounding::same(3.0), p.primary);

    // 底部离散刻度圆点
    let steps = (max - min).round() as usize;
    let dot_y = track_y + 13.0;
    for i in 0..=steps {
        let dt = i as f32 / steps.max(1) as f32;
        let dx = egui::lerp(track_left..=track_right, dt);
        painter.circle_filled(Pos2::new(dx, dot_y), 1.6, p.outline);
    }

    if resp.hovered() || resp.dragged() {
        let halo = Rect::from_center_size(Pos2::new(knob_x, track_y), Vec2::new(30.0, 24.0));
        painter.rect_filled(halo, Rounding::same(12.0), p.state_hover());
    }

    // M3 白色圆角滑钮（带轻微投影）
    let shadow = Rect::from_center_size(Pos2::new(knob_x, track_y + 1.0), Vec2::new(22.0, 16.0));
    painter.rect_filled(shadow, Rounding::same(8.0), Color32::from_black_alpha(28));
    let knob = Rect::from_center_size(Pos2::new(knob_x, track_y), Vec2::new(22.0, 16.0));
    painter.rect_filled(knob, Rounding::same(8.0), Color32::WHITE);
    painter.rect_stroke(
        knob,
        Rounding::same(8.0),
        Stroke::new(1.0_f32, Color32::from_black_alpha(38)),
    );

    resp
}

/// M3 胶囊开关组件（用于自动换行等布尔切换）。
pub(crate) fn draw_m3_switch(ui: &mut Ui, p: &M3Palette, on: &mut bool) -> Response {
    let desired = Vec2::new(48.0, 26.0);
    let (rect, mut resp) = ui.allocate_exact_size(desired, Sense::click());
    resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }

    let t = ui.ctx().animate_bool(resp.id, *on);
    let painter = ui.painter();
    let (hover_t, press_t) = animate_button_state(
        ui.ctx(),
        resp.id,
        resp.hovered(),
        resp.is_pointer_button_down_on(),
    );
    let track_base = if *on {
        p.primary
    } else {
        p.surface_container_high
    };
    let track_fill = apply_animated_state(track_base, p, hover_t, press_t);
    let track_stroke = if *on {
        Stroke::NONE
    } else {
        Stroke::new(1.5_f32, p.outline)
    };
    painter.rect(rect, Rounding::same(13.0), track_fill, track_stroke);

    let cx = egui::lerp((rect.left() + 13.0)..=(rect.right() - 13.0), t);
    let thumb_r = if *on { 9.5 } else { 7.5 };
    let thumb_color = if *on { p.on_primary } else { p.outline };
    painter.circle_filled(Pos2::new(cx, rect.center().y), thumb_r, thumb_color);

    resp
}

/// 绘制左侧导航栏“日志”文档图标。
fn paint_doc_icon(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    let half = size * 0.5;
    let w = size * 0.78;
    let l = center.x - w * 0.5;
    let r = center.x + w * 0.5;
    let t = center.y - half;
    let b = center.y + half;
    let fold = size * 0.28;
    let stroke = Stroke::new(1.6_f32, color);

    let pts = vec![
        Pos2::new(l, t),
        Pos2::new(r - fold, t),
        Pos2::new(r, t + fold),
        Pos2::new(r, b),
        Pos2::new(l, b),
        Pos2::new(l, t),
    ];
    painter.add(Shape::line(pts, stroke));
    painter.line_segment(
        [Pos2::new(r - fold, t), Pos2::new(r - fold, t + fold)],
        stroke,
    );
    painter.line_segment(
        [Pos2::new(r - fold, t + fold), Pos2::new(r, t + fold)],
        stroke,
    );
    let pad = size * 0.16;
    painter.line_segment(
        [
            Pos2::new(l + pad, center.y + 1.0),
            Pos2::new(r - pad, center.y + 1.0),
        ],
        stroke,
    );
    painter.line_segment(
        [
            Pos2::new(l + pad, center.y + 5.0),
            Pos2::new(r - pad, center.y + 5.0),
        ],
        stroke,
    );
}

/// 绘制左侧导航栏“设置”齿轮图标。
fn paint_gear_icon(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    let stroke = Stroke::new(1.6_f32, color);
    let r_outer = size * 0.44;
    let r_mid = size * 0.32;
    let r_inner = size * 0.15;
    painter.circle_stroke(center, r_mid, stroke);
    painter.circle_stroke(center, r_inner, stroke);
    for i in 0..8 {
        let angle = (i as f32) * std::f32::consts::FRAC_PI_4;
        let dir = Vec2::new(angle.cos(), angle.sin());
        painter.line_segment([center + dir * r_mid, center + dir * r_outer], stroke);
    }
}

/// 绘制左侧导航栏“浏览器”地球图标。
fn paint_globe_icon(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    let r = size * 0.44;
    let stroke = Stroke::new(1.5_f32, color);
    painter.circle_stroke(center, r, stroke);
    // 赤道横线
    painter.line_segment(
        [
            Pos2::new(center.x - r, center.y),
            Pos2::new(center.x + r, center.y),
        ],
        Stroke::new(1.25_f32, color),
    );
    // 经线椭圆（用左右弧线近似）
    let mut left_arc = Vec::with_capacity(13);
    let mut right_arc = Vec::with_capacity(13);
    for i in 0..=12 {
        let t = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * (i as f32 / 12.0);
        let y = center.y + r * t.sin();
        let dx = r * 0.48 * t.cos();
        left_arc.push(Pos2::new(center.x - dx, y));
        right_arc.push(Pos2::new(center.x + dx, y));
    }
    painter.add(egui::Shape::line(left_arc, Stroke::new(1.2_f32, color)));
    painter.add(egui::Shape::line(right_arc, Stroke::new(1.2_f32, color)));
}

/// 绘制左侧导航栏“关于”信息圆圈图标。
fn paint_info_icon(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    let stroke = Stroke::new(1.6_f32, color);
    painter.circle_stroke(center, size * 0.45, stroke);
    painter.circle_filled(Pos2::new(center.x, center.y - size * 0.18), 1.3, color);
    painter.line_segment(
        [
            Pos2::new(center.x, center.y - size * 0.04),
            Pos2::new(center.x, center.y + size * 0.24),
        ],
        Stroke::new(1.8_f32, color),
    );
}

/// 侧栏左下角日 / 夜间圆点切换按钮（太阳 ↔ 弯月平滑形变）。
fn draw_theme_orb_button(ui: &mut Ui, p: &M3Palette, is_dark: bool, is_zh: bool) -> Response {
    let size = 38.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let tip = match (is_dark, is_zh) {
        (true, true) => "切换至日间模式",
        (false, true) => "切换至夜间模式",
        (true, false) => "Switch to Light Mode",
        (false, false) => "Switch to Dark Mode",
    };
    let resp = resp
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tip);

    let base_fill = p.surface_container_high;
    let (hover_t, press_t) = animate_button_state(
        ui.ctx(),
        resp.id,
        resp.hovered(),
        resp.is_pointer_button_down_on(),
    );
    let fill = apply_animated_state(base_fill, p, hover_t, press_t);

    let center = rect.center();
    let painter = ui.painter();
    painter.circle_filled(center, size * 0.5, fill);
    painter.circle_stroke(center, size * 0.5, Stroke::new(1.0_f32, p.outline_variant));

    let t = p.dark_t;
    let icon_color = lerp_color(p.primary, p.on_secondary_container, t);

    // 日间太阳光芒（随 dark_t 平滑收缩淡出）
    let ray_vis = (1.0 - t * 1.6).clamp(0.0, 1.0);
    if ray_vis > 0.02 {
        let ray_color = Color32::from_rgba_unmultiplied(
            icon_color.r(),
            icon_color.g(),
            icon_color.b(),
            (255.0 * ray_vis).round() as u8,
        );
        let r_in = 6.2;
        let r_out = 6.2 + 2.8 * ray_vis;
        let rot = t * 0.6;
        for i in 0..8 {
            let a = rot + (i as f32) * std::f32::consts::FRAC_PI_4;
            let dir = Vec2::new(a.cos(), a.sin());
            painter.line_segment(
                [center + dir * r_in, center + dir * r_out],
                Stroke::new(1.6_f32, ray_color),
            );
        }
    }

    // 核心圆盘（日间为太阳圆盘，夜间通过偏移遮罩平滑变为弯月）
    let disc_r = egui::lerp(4.4..=7.2, t);
    painter.circle_filled(center, disc_r, icon_color);

    if t > 0.05 {
        let cut_offset = Vec2::new(egui::lerp(11.5..=3.3, t), egui::lerp(-11.5..=-2.7, t));
        let cut_r = egui::lerp(3.0..=6.2, t);
        painter.circle_filled(center + cut_offset, cut_r, fill);
    }

    // 夜间点缀小星点（随 dark_t 淡入）
    let star_vis = ((t - 0.55) / 0.45).clamp(0.0, 1.0);
    if star_vis > 0.02 {
        let star_color = Color32::from_rgba_unmultiplied(
            icon_color.r(),
            icon_color.g(),
            icon_color.b(),
            (220.0 * star_vis).round() as u8,
        );
        painter.circle_filled(center + Vec2::new(5.6, -5.0), 1.15 * star_vis, star_color);
        painter.circle_filled(center + Vec2::new(7.4, -1.6), 0.85 * star_vis, star_color);
    }

    resp
}

/// 在悬浮侧栏左上角绘制舒适内缩的 macOS 风格窗口控制按钮（红关闭 / 黄最小化 / 绿最大化），
/// 右侧空白区域支持直接拖拽移动窗口与双击切换最大化。
#[cfg(target_os = "macos")]
fn draw_window_controls(ui: &mut Ui) {
    let row_h = 22.0;
    let total_w = ui.available_width();
    let (row_rect, _) = ui.allocate_exact_size(Vec2::new(total_w, row_h), Sense::hover());

    let btn_r = 6.0;
    let gap = 20.0;
    let start_x = row_rect.left() + 10.0;
    let cy = row_rect.center().y;

    let close_c = Pos2::new(start_x, cy);
    let min_c = Pos2::new(start_x + gap, cy);
    let max_c = Pos2::new(start_x + gap * 2.0, cy);

    let group_rect = Rect::from_min_max(
        Pos2::new(start_x - btn_r - 2.0, cy - btn_r - 2.0),
        Pos2::new(max_c.x + btn_r + 2.0, cy + btn_r + 2.0),
    );
    let group_hovered = ui.rect_contains_pointer(group_rect);

    let close_rect = Rect::from_center_size(close_c, Vec2::splat(btn_r * 2.0 + 4.0));
    let min_rect = Rect::from_center_size(min_c, Vec2::splat(btn_r * 2.0 + 4.0));
    let max_rect = Rect::from_center_size(max_c, Vec2::splat(btn_r * 2.0 + 4.0));

    let close_resp = ui
        .interact(
            close_rect,
            ui.make_persistent_id("win_btn_close"),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("关闭窗口");
    let min_resp = ui
        .interact(
            min_rect,
            ui.make_persistent_id("win_btn_min"),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("最小化");
    let max_resp = ui
        .interact(
            max_rect,
            ui.make_persistent_id("win_btn_max"),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("最大化 / 还原");

    let drag_rect = Rect::from_min_max(
        Pos2::new(group_rect.right() + 4.0, row_rect.top()),
        row_rect.right_bottom(),
    );
    if drag_rect.width() > 6.0 {
        let drag_resp = ui.interact(
            drag_rect,
            ui.make_persistent_id("sidebar_top_drag"),
            Sense::click_and_drag(),
        );
        if drag_resp.drag_started() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if drag_resp.double_clicked() {
            let is_max = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::Maximized(!is_max));
        }
    }

    if close_resp.clicked() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
    }
    if min_resp.clicked() {
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::Minimized(true));
    }
    if max_resp.clicked() {
        let is_max = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::Maximized(!is_max));
    }

    let painter = ui.painter();
    let specs = [
        (
            close_c,
            Color32::from_rgb(255, 95, 87),
            Color32::from_rgb(224, 68, 62),
            Color32::from_rgb(77, 0, 0),
            close_resp.is_pointer_button_down_on(),
            0u8,
        ),
        (
            min_c,
            Color32::from_rgb(254, 188, 46),
            Color32::from_rgb(216, 158, 36),
            Color32::from_rgb(122, 74, 0),
            min_resp.is_pointer_button_down_on(),
            1u8,
        ),
        (
            max_c,
            Color32::from_rgb(40, 200, 64),
            Color32::from_rgb(26, 168, 45),
            Color32::from_rgb(0, 77, 13),
            max_resp.is_pointer_button_down_on(),
            2u8,
        ),
    ];

    for (center, fill, border, glyph_color, pressed, kind) in specs {
        let actual_fill = if pressed {
            blend_over(fill, Color32::from_black_alpha(36))
        } else {
            fill
        };
        painter.circle_filled(center, btn_r, actual_fill);
        painter.circle_stroke(center, btn_r, Stroke::new(0.7_f32, border));

        if group_hovered {
            let s = Stroke::new(1.3_f32, glyph_color);
            match kind {
                0 => {
                    painter.line_segment(
                        [
                            Pos2::new(center.x - 2.6, center.y - 2.6),
                            Pos2::new(center.x + 2.6, center.y + 2.6),
                        ],
                        s,
                    );
                    painter.line_segment(
                        [
                            Pos2::new(center.x + 2.6, center.y - 2.6),
                            Pos2::new(center.x - 2.6, center.y + 2.6),
                        ],
                        s,
                    );
                }
                1 => {
                    painter.line_segment(
                        [
                            Pos2::new(center.x - 3.0, center.y),
                            Pos2::new(center.x + 3.0, center.y),
                        ],
                        s,
                    );
                }
                _ => {
                    painter.line_segment(
                        [
                            Pos2::new(center.x - 2.8, center.y),
                            Pos2::new(center.x + 2.8, center.y),
                        ],
                        s,
                    );
                    painter.line_segment(
                        [
                            Pos2::new(center.x, center.y - 2.8),
                            Pos2::new(center.x, center.y + 2.8),
                        ],
                        s,
                    );
                }
            }
        }
    }
}

/// Windows / Linux 侧栏顶部无按钮拖拽条（仅保留窗口拖动与双击最大化）。
#[cfg(not(target_os = "macos"))]
fn draw_sidebar_drag_strip(ui: &mut Ui) {
    let total_w = ui.available_width();
    let (row_rect, _) = ui.allocate_exact_size(Vec2::new(total_w, 12.0), Sense::hover());
    let drag_resp = ui.interact(
        row_rect,
        ui.make_persistent_id("sidebar_top_drag_win"),
        Sense::click_and_drag(),
    );
    if drag_resp.drag_started() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    if drag_resp.double_clicked() {
        let is_max = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::Maximized(!is_max));
    }
}

/// Windows / Linux 无边框窗口右上角三枚矢量控制按钮（最小化 `—` / 最大化或还原 `□` / 关闭 `×`）。
#[cfg(not(target_os = "macos"))]
fn draw_windows_caption_buttons(ctx: &Context, p: &M3Palette) {
    let is_max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    egui::Area::new(egui::Id::new("windows_caption_buttons"))
        .anchor(egui::Align2::RIGHT_TOP, Vec2::new(-14.0, 12.0))
        .order(egui::Order::Foreground)
        .interactable(true)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;

                let btn_size = Vec2::new(38.0, 30.0);
                let rounding = Rounding::same(8.0);
                let hover_neutral = if p.dark {
                    Color32::from_white_alpha(24)
                } else {
                    Color32::from_black_alpha(16)
                };
                let press_neutral = if p.dark {
                    Color32::from_white_alpha(40)
                } else {
                    Color32::from_black_alpha(28)
                };

                // 1. 最小化 (—)
                let (min_rect, min_resp) = ui.allocate_exact_size(btn_size, Sense::click());
                let min_resp = min_resp
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text("最小化");
                let min_hover_t = ctx.animate_bool(
                    min_resp.id.with("hover"),
                    min_resp.hovered() || min_resp.is_pointer_button_down_on(),
                );
                if min_hover_t > 0.001 {
                    let base = if min_resp.is_pointer_button_down_on() {
                        press_neutral
                    } else {
                        hover_neutral
                    };
                    let fill = Color32::from_rgba_unmultiplied(
                        base.r(),
                        base.g(),
                        base.b(),
                        (base.a() as f32 * min_hover_t).round() as u8,
                    );
                    ui.painter().rect_filled(min_rect, rounding, fill);
                }
                let mc = min_rect.center();
                ui.painter().line_segment(
                    [Pos2::new(mc.x - 5.5, mc.y), Pos2::new(mc.x + 5.5, mc.y)],
                    Stroke::new(1.3_f32, p.on_surface),
                );
                if min_resp.clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                }

                // 2. 最大化 / 还原 (□)
                let (max_rect, max_resp) = ui.allocate_exact_size(btn_size, Sense::click());
                let max_resp = max_resp
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(if is_max { "向下还原" } else { "最大化" });
                let max_hover_t = ctx.animate_bool(
                    max_resp.id.with("hover"),
                    max_resp.hovered() || max_resp.is_pointer_button_down_on(),
                );
                if max_hover_t > 0.001 {
                    let base = if max_resp.is_pointer_button_down_on() {
                        press_neutral
                    } else {
                        hover_neutral
                    };
                    let fill = Color32::from_rgba_unmultiplied(
                        base.r(),
                        base.g(),
                        base.b(),
                        (base.a() as f32 * max_hover_t).round() as u8,
                    );
                    ui.painter().rect_filled(max_rect, rounding, fill);
                }
                let xc = max_rect.center();
                let stroke = Stroke::new(1.25_f32, p.on_surface);
                if is_max {
                    // 还原双叠框
                    let front =
                        Rect::from_center_size(Pos2::new(xc.x - 1.2, xc.y + 1.2), Vec2::splat(8.2));
                    ui.painter().rect_stroke(front, Rounding::same(1.5), stroke);
                    let back_top_left = Pos2::new(front.left() + 2.2, front.top() - 2.2);
                    let back_top_right = Pos2::new(front.right() + 2.2, front.top() - 2.2);
                    let back_bottom_right = Pos2::new(front.right() + 2.2, front.bottom() - 2.2);
                    ui.painter()
                        .line_segment([back_top_left, back_top_right], stroke);
                    ui.painter()
                        .line_segment([back_top_right, back_bottom_right], stroke);
                } else {
                    let sq = Rect::from_center_size(xc, Vec2::splat(9.8));
                    ui.painter().rect_stroke(sq, Rounding::same(1.6), stroke);
                }
                if max_resp.clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!is_max));
                }

                // 3. 关闭 (×)
                let (close_rect, close_resp) = ui.allocate_exact_size(btn_size, Sense::click());
                let close_resp = close_resp
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text("关闭窗口");
                let close_hover_t = ctx.animate_bool(
                    close_resp.id.with("hover"),
                    close_resp.hovered() || close_resp.is_pointer_button_down_on(),
                );
                if close_hover_t > 0.001 {
                    let red = if close_resp.is_pointer_button_down_on() {
                        Color32::from_rgb(196, 18, 34)
                    } else {
                        Color32::from_rgb(232, 17, 35)
                    };
                    let fill = Color32::from_rgba_unmultiplied(
                        red.r(),
                        red.g(),
                        red.b(),
                        (255.0 * close_hover_t).round() as u8,
                    );
                    ui.painter().rect_filled(close_rect, rounding, fill);
                }
                let cc = close_rect.center();
                let close_fg = if close_hover_t > 0.35 {
                    Color32::WHITE
                } else {
                    p.on_surface
                };
                let cs = Stroke::new(1.35_f32, close_fg);
                ui.painter().line_segment(
                    [
                        Pos2::new(cc.x - 4.8, cc.y - 4.8),
                        Pos2::new(cc.x + 4.8, cc.y + 4.8),
                    ],
                    cs,
                );
                ui.painter().line_segment(
                    [
                        Pos2::new(cc.x + 4.8, cc.y - 4.8),
                        Pos2::new(cc.x - 4.8, cc.y + 4.8),
                    ],
                    cs,
                );
                if close_resp.clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });
}

#[cfg(target_os = "macos")]
fn draw_windows_caption_buttons(_ctx: &Context, _p: &M3Palette) {}

/// 对 `project_icon.jpg` 按主体区域居中裁切为正方形并高质量缩放。
fn crop_project_icon_square(img: &image::DynamicImage, target: u32) -> image::RgbaImage {
    let (w, h) = (img.width(), img.height());
    let side = ((w.min(h) as f32) * 0.88)
        .round()
        .clamp(1.0, w.min(h) as f32) as u32;
    let cx = (w as f32 * 0.48).round() as i32;
    let cy = (h as f32 * 0.44).round() as i32;
    let x0 = (cx - (side as i32) / 2).clamp(0, (w - side) as i32) as u32;
    let y0 = (cy - (side as i32) / 2).clamp(0, (h - side) as i32) as u32;
    img.crop_imm(x0, y0, side, side)
        .resize_exact(target, target, image::imageops::FilterType::Lanczos3)
        .to_rgba8()
}

/// 加载内置 `project_icon.jpg` 并裁切为抗锯齿圆形侧栏图标纹理（192×192 Retina）。
fn load_project_sidebar_icon(ctx: &Context) -> Option<TextureHandle> {
    let img = image::load_from_memory(EMBEDDED_PROJECT_ICON).ok()?;
    let target = 192u32;
    let mut pixels = crop_project_icon_square(&img, target).into_raw();
    let center = (target as f32 - 1.0) * 0.5;
    let radius = target as f32 * 0.5;
    for y in 0..target {
        for x in 0..target {
            let dx = x as f32 - center;
            let dy = y as f32 - center;
            let dist = (dx * dx + dy * dy).sqrt();
            let alpha_scale = (radius - dist).clamp(0.0, 1.0);
            let idx = ((y * target + x) * 4 + 3) as usize;
            pixels[idx] = (pixels[idx] as f32 * alpha_scale).round() as u8;
        }
    }
    let color_img = ColorImage::from_rgba_unmultiplied([target as usize, target as usize], &pixels);
    Some(ctx.load_texture("sanctuary_project_icon", color_img, TextureOptions::LINEAR))
}

/// 生成系统 / macOS Dock 图标（256×256，含 ~9% 外围安全留白与抗锯齿圆角矩形遮罩）。
pub(crate) fn build_app_icon_data() -> Option<egui::IconData> {
    let img = image::load_from_memory(EMBEDDED_PROJECT_ICON).ok()?;
    let canvas_size = 256u32;
    let inner_size = 210u32;
    let pad = (canvas_size - inner_size) / 2;
    let radius = 47.0_f32;
    let src = crop_project_icon_square(&img, inner_size);
    let mut rgba = vec![0u8; (canvas_size * canvas_size * 4) as usize];

    let half = (inner_size as f32) * 0.5;
    let bx = half - radius;
    let by = half - radius;

    for iy in 0..inner_size {
        for ix in 0..inner_size {
            let px = (ix as f32 + 0.5) - half;
            let py = (iy as f32 + 0.5) - half;
            let qx = px.abs() - bx;
            let qy = py.abs() - by;
            let out_dist = (qx.max(0.0).hypot(qy.max(0.0))) + qx.max(qy).min(0.0) - radius;
            let alpha = (0.5 - out_dist).clamp(0.0, 1.0);
            if alpha <= 0.0 {
                continue;
            }
            let p = src.get_pixel(ix, iy);
            let ox = ix + pad;
            let oy = iy + pad;
            let idx = ((oy * canvas_size + ox) * 4) as usize;
            rgba[idx] = p[0];
            rgba[idx + 1] = p[1];
            rgba[idx + 2] = p[2];
            rgba[idx + 3] = ((p[3] as f32) * alpha).round() as u8;
        }
    }

    Some(egui::IconData {
        rgba,
        width: canvas_size,
        height: canvas_size,
    })
}

/// 绘制侧栏顶部居中圆形项目应用图标（带柔和阴影与描边环）。
fn draw_sidebar_app_icon(ui: &mut Ui, p: &M3Palette, texture: Option<&TextureHandle>) {
    let size = 86.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let center = rect.center();
    let radius = size * 0.5;
    let painter = ui.painter();

    // 柔和投影环
    painter.circle_filled(
        center + Vec2::new(0.0, 2.0),
        radius + 1.0,
        Color32::from_black_alpha(if p.dark { 46 } else { 18 }),
    );

    if let Some(tex) = texture {
        painter.image(
            tex.id(),
            rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        painter.circle_filled(center, radius, p.primary_container);
        painter.text(
            center,
            Align2::CENTER_CENTER,
            "S",
            font_medium(32.0),
            p.on_primary_container,
        );
    }

    painter.circle_stroke(center, radius, Stroke::new(1.5_f32, p.outline_variant));
}

#[cfg(target_os = "macos")]
mod macos_native {
    use egui::Color32;
    use std::ffi::{CStr, CString, c_char, c_void};

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
    }

    unsafe extern "C" {
        fn dlopen(filename: *const c_char, flag: i32) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }

    type Msg0 = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
    type Msg1Void = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void);
    type Msg1IsizeVoid = unsafe extern "C" fn(*mut c_void, *mut c_void, isize);
    type Msg1Usize = unsafe extern "C" fn(*mut c_void, *mut c_void, usize) -> *mut c_void;
    type MsgUsize = unsafe extern "C" fn(*mut c_void, *mut c_void) -> usize;
    type MsgBool1 = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> bool;
    type Msg4F64 =
        unsafe extern "C" fn(*mut c_void, *mut c_void, f64, f64, f64, f64) -> *mut c_void;
    type Msg1CStr = unsafe extern "C" fn(*mut c_void, *mut c_void, *const c_char) -> *mut c_void;
    type MsgCStr = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *const c_char;

    unsafe fn sel(name: &[u8]) -> *mut c_void {
        unsafe { sel_registerName(name.as_ptr().cast()) }
    }

    unsafe fn cls(name: &[u8]) -> *mut c_void {
        unsafe { objc_getClass(name.as_ptr().cast()) }
    }

    unsafe fn ns_string(s: &str) -> *mut c_void {
        let Ok(cstr) = CString::new(s) else {
            return std::ptr::null_mut();
        };
        unsafe {
            let f: Msg1CStr = std::mem::transmute(objc_msgSend as *const ());
            f(
                cls(b"NSString\0"),
                sel(b"stringWithUTF8String:\0"),
                cstr.as_ptr(),
            )
        }
    }

    unsafe fn ns_string_to_rust(obj: *mut c_void) -> Option<String> {
        if obj.is_null() {
            return None;
        }
        unsafe {
            let f: MsgCStr = std::mem::transmute(objc_msgSend as *const ());
            let ptr = f(obj, sel(b"UTF8String\0"));
            if ptr.is_null() {
                None
            } else {
                Some(CStr::from_ptr(ptr).to_string_lossy().into_owned())
            }
        }
    }

    /// 同步 macOS NSWindow 背景色与无标题栏分隔线，彻底消除深色模式顶部极细白边。
    pub fn sync_window_surface(surface: Color32) {
        unsafe {
            let f0: Msg0 = std::mem::transmute(objc_msgSend as *const ());
            let f_usize: MsgUsize = std::mem::transmute(objc_msgSend as *const ());
            let f_idx: Msg1Usize = std::mem::transmute(objc_msgSend as *const ());
            let f_void1: Msg1Void = std::mem::transmute(objc_msgSend as *const ());
            let f_isize: Msg1IsizeVoid = std::mem::transmute(objc_msgSend as *const ());
            let f_bool1: MsgBool1 = std::mem::transmute(objc_msgSend as *const ());
            let f_color: Msg4F64 = std::mem::transmute(objc_msgSend as *const ());

            let app = f0(cls(b"NSApplication\0"), sel(b"sharedApplication\0"));
            if app.is_null() {
                return;
            }
            let windows = f0(app, sel(b"windows\0"));
            if windows.is_null() {
                return;
            }
            let count = f_usize(windows, sel(b"count\0"));
            if count == 0 {
                return;
            }

            let bg = f_color(
                cls(b"NSColor\0"),
                sel(b"colorWithSRGBRed:green:blue:alpha:\0"),
                surface.r() as f64 / 255.0,
                surface.g() as f64 / 255.0,
                surface.b() as f64 / 255.0,
                1.0,
            );
            let sel_set_bg = sel(b"setBackgroundColor:\0");
            let sel_responds = sel(b"respondsToSelector:\0");
            let sel_sep = sel(b"setTitlebarSeparatorStyle:\0");

            for i in 0..count {
                let win = f_idx(windows, sel(b"objectAtIndex:\0"), i);
                if win.is_null() {
                    continue;
                }
                if !bg.is_null() {
                    f_void1(win, sel_set_bg, bg);
                }
                // NSTitlebarSeparatorStyleNone = 2 (macOS 11+)
                if f_bool1(win, sel_responds, sel_sep) {
                    f_isize(win, sel_sep, 2);
                }
            }
        }
    }

    /// 将 macOS 顶部菜单栏应用名称及菜单项中的进程名统一更新为 `Sanctuary Core`。
    pub fn set_app_menu_name(app_name: &str) -> bool {
        unsafe {
            let f0: Msg0 = std::mem::transmute(objc_msgSend as *const ());
            let f_usize: MsgUsize = std::mem::transmute(objc_msgSend as *const ());
            let f_idx: Msg1Usize = std::mem::transmute(objc_msgSend as *const ());
            let f_void1: Msg1Void = std::mem::transmute(objc_msgSend as *const ());

            let app = f0(cls(b"NSApplication\0"), sel(b"sharedApplication\0"));
            if app.is_null() {
                return false;
            }
            let main_menu = f0(app, sel(b"mainMenu\0"));
            if main_menu.is_null() {
                return false;
            }
            let count = f_usize(main_menu, sel(b"numberOfItems\0"));
            if count == 0 {
                return false;
            }
            let app_item = f_idx(main_menu, sel(b"itemAtIndex:\0"), 0);
            if app_item.is_null() {
                return false;
            }

            let proc_info = f0(cls(b"NSProcessInfo\0"), sel(b"processInfo\0"));
            let proc_name = if !proc_info.is_null() {
                ns_string_to_rust(f0(proc_info, sel(b"processName\0")))
            } else {
                None
            }
            .unwrap_or_else(|| "sanctuary-core".to_string());

            let ns_name = ns_string(app_name);
            if !ns_name.is_null() {
                f_void1(app_item, sel(b"setTitle:\0"), ns_name);
            }

            let submenu = f0(app_item, sel(b"submenu\0"));
            if !submenu.is_null() {
                if !ns_name.is_null() {
                    f_void1(submenu, sel(b"setTitle:\0"), ns_name);
                }
                let sub_count = f_usize(submenu, sel(b"numberOfItems\0"));
                for i in 0..sub_count {
                    let item = f_idx(submenu, sel(b"itemAtIndex:\0"), i);
                    if item.is_null() {
                        continue;
                    }
                    if let Some(title) = ns_string_to_rust(f0(item, sel(b"title\0"))) {
                        if title.contains(&proc_name) {
                            let replaced = title.replace(&proc_name, app_name);
                            let ns_new = ns_string(&replaced);
                            if !ns_new.is_null() {
                                f_void1(item, sel(b"setTitle:\0"), ns_new);
                            }
                        }
                    }
                }
            }
            true
        }
    }

    /// 通过 LaunchServices 更新当前进程在 macOS Dock 悬浮提示与切换器中的应用显示名称。
    pub fn set_dock_display_name(app_name: &str) -> bool {
        const RTLD_LAZY: i32 = 0x1;
        const K_LS_DEFAULT_SESSION_ID: i32 = -2;
        type GetAsnFn = unsafe extern "C" fn() -> *mut c_void;
        type SetInfoItemFn = unsafe extern "C" fn(
            i32,
            *mut c_void,
            *mut c_void,
            *mut c_void,
            *mut *mut c_void,
        ) -> i32;

        unsafe {
            let ls_path = b"/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/LaunchServices ";
            let handle = dlopen(ls_path.as_ptr().cast(), RTLD_LAZY);
            if handle.is_null() {
                return false;
            }
            let get_asn_ptr = dlsym(handle, b"_LSGetCurrentApplicationASN ".as_ptr().cast());
            let set_info_ptr = dlsym(handle, b"_LSSetApplicationInformationItem ".as_ptr().cast());
            let key_sym = dlsym(handle, b"_kLSDisplayNameKey ".as_ptr().cast());
            if get_asn_ptr.is_null() || set_info_ptr.is_null() || key_sym.is_null() {
                return false;
            }

            let get_asn: GetAsnFn = std::mem::transmute(get_asn_ptr);
            let set_info: SetInfoItemFn = std::mem::transmute(set_info_ptr);
            let display_name_key = *(key_sym as *const *mut c_void);
            if display_name_key.is_null() {
                return false;
            }

            let asn = get_asn();
            if asn.is_null() {
                return false;
            }

            let ns_name = ns_string(app_name);
            if ns_name.is_null() {
                return false;
            }

            let status = set_info(
                K_LS_DEFAULT_SESSION_ID,
                asn,
                display_name_key,
                ns_name,
                std::ptr::null_mut(),
            );
            status == 0
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod macos_native {
    use egui::Color32;
    pub fn sync_window_surface(_surface: Color32) {}
    pub fn set_app_menu_name(_app_name: &str) -> bool {
        true
    }
    pub fn set_dock_display_name(_app_name: &str) -> bool {
        true
    }
}

#[cfg(target_os = "windows")]
mod windows_native {
    use egui::Color32;
    use std::ffi::c_void;

    type Hwnd = *mut c_void;
    type Bool = i32;
    type Hresult = i32;

    #[repr(C)]
    struct Margins {
        cx_left_width: i32,
        cx_right_width: i32,
        cy_top_height: i32,
        cy_bottom_height: i32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcessId() -> u32;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumWindows(
            lp_enum_func: unsafe extern "system" fn(Hwnd, isize) -> Bool,
            l_param: isize,
        ) -> Bool;
        fn GetWindowThreadProcessId(h_wnd: Hwnd, lpdw_process_id: *mut u32) -> u32;
        fn IsWindowVisible(h_wnd: Hwnd) -> Bool;
        fn GetWindow(h_wnd: Hwnd, u_cmd: u32) -> Hwnd;
    }

    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: Hwnd,
            dw_attribute: u32,
            pv_attribute: *const c_void,
            cb_attribute: u32,
        ) -> Hresult;
        fn DwmExtendFrameIntoClientArea(hwnd: Hwnd, p_mar_inset: *const Margins) -> Hresult;
    }

    struct EnumCtx {
        pid: u32,
        hwnd: Hwnd,
    }

    unsafe extern "system" fn enum_proc(hwnd: Hwnd, lparam: isize) -> Bool {
        const GW_OWNER: u32 = 4;
        let ctx = unsafe { &mut *(lparam as *mut EnumCtx) };
        let mut win_pid: u32 = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut win_pid);
        }
        if win_pid == ctx.pid {
            let visible = unsafe { IsWindowVisible(hwnd) } != 0;
            let owner = unsafe { GetWindow(hwnd, GW_OWNER) };
            if visible && owner.is_null() {
                ctx.hwnd = hwnd;
                return 0;
            }
        }
        1
    }

    fn find_main_hwnd() -> Option<Hwnd> {
        let pid = unsafe { GetCurrentProcessId() };
        let mut ctx = EnumCtx {
            pid,
            hwnd: std::ptr::null_mut(),
        };
        unsafe {
            EnumWindows(enum_proc, (&mut ctx as *mut EnumCtx) as isize);
        }
        if ctx.hwnd.is_null() {
            None
        } else {
            Some(ctx.hwnd)
        }
    }

    /// 同步 Windows DWM 无边框圆角、原生阴影、深浅色模式与边框底色，使外观与 macOS 保持一致。
    pub fn sync_window_surface(surface: Color32, dark: bool) {
        let Some(hwnd) = find_main_hwnd() else {
            return;
        };
        const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
        const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
        const DWMWA_BORDER_COLOR: u32 = 34;
        const DWMWCP_ROUND: u32 = 2;

        let dark_val: i32 = if dark { 1 } else { 0 };
        let corner_val: u32 = DWMWCP_ROUND;
        // Win32 COLORREF 为 0x00BBGGRR
        let colorref: u32 =
            (surface.r() as u32) | ((surface.g() as u32) << 8) | ((surface.b() as u32) << 16);
        let margins = Margins {
            cx_left_width: 1,
            cx_right_width: 1,
            cy_top_height: 1,
            cy_bottom_height: 1,
        };

        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&dark_val as *const i32).cast(),
                std::mem::size_of::<i32>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&corner_val as *const u32).cast(),
                std::mem::size_of::<u32>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR,
                (&colorref as *const u32).cast(),
                std::mem::size_of::<u32>() as u32,
            );
            let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod windows_native {
    use egui::Color32;
    pub fn sync_window_surface(_surface: Color32, _dark: bool) {}
}

/// Windows / Linux 无边框模式下支持 8 方向边缘/四角拖拽缩放。
#[cfg(not(target_os = "macos"))]
fn handle_frameless_window_resize(ctx: &Context) {
    if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
        return;
    }
    let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    let rect = ctx.screen_rect();
    let edge = 6.0_f32;
    let corner = 12.0_f32;

    let left = pos.x <= rect.left() + edge;
    let right = pos.x >= rect.right() - edge;
    let top = pos.y <= rect.top() + edge;
    let bottom = pos.y >= rect.bottom() - edge;

    let near_left = pos.x <= rect.left() + corner;
    let near_right = pos.x >= rect.right() - corner;
    let near_top = pos.y <= rect.top() + corner;
    let near_bottom = pos.y >= rect.bottom() - corner;

    let dir = if (top && near_left) || (left && near_top) {
        Some((
            egui::ResizeDirection::NorthWest,
            egui::CursorIcon::ResizeNwSe,
        ))
    } else if (top && near_right) || (right && near_top) {
        Some((
            egui::ResizeDirection::NorthEast,
            egui::CursorIcon::ResizeNeSw,
        ))
    } else if (bottom && near_left) || (left && near_bottom) {
        Some((
            egui::ResizeDirection::SouthWest,
            egui::CursorIcon::ResizeNeSw,
        ))
    } else if (bottom && near_right) || (right && near_bottom) {
        Some((
            egui::ResizeDirection::SouthEast,
            egui::CursorIcon::ResizeNwSe,
        ))
    } else if left {
        Some((
            egui::ResizeDirection::West,
            egui::CursorIcon::ResizeHorizontal,
        ))
    } else if right {
        Some((
            egui::ResizeDirection::East,
            egui::CursorIcon::ResizeHorizontal,
        ))
    } else if top {
        Some((
            egui::ResizeDirection::North,
            egui::CursorIcon::ResizeVertical,
        ))
    } else if bottom {
        Some((
            egui::ResizeDirection::South,
            egui::CursorIcon::ResizeVertical,
        ))
    } else {
        None
    };

    if let Some((resize_dir, cursor)) = dir {
        ctx.set_cursor_icon(cursor);
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(resize_dir));
        }
    }
}

#[cfg(target_os = "macos")]
fn handle_frameless_window_resize(_ctx: &Context) {}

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
