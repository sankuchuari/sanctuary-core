//! Material 3 动态色板、颜色插值、间距样式与 CJK/等宽字体加载。

use egui::{
    Color32, Context, FontData, FontDefinitions, FontFamily, FontId, FontTweak, Frame, Margin,
    Rounding, Stroke, Vec2, Visuals,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;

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

/// 内置开源等宽字体（Google Roboto Mono，SIL OFL 1.1），零外部运行时依赖。
const EMBEDDED_MONO_REGULAR: &[u8] = include_bytes!("../../../assets/fonts/RobotoMono-Regular.ttf");
const EMBEDDED_MONO_BOLD: &[u8] = include_bytes!("../../../assets/fonts/RobotoMono-Bold.ttf");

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

pub(super) fn font_mono_bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(Arc::from(FONT_MONO_BOLD)))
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

    pub(super) fn state_hover(&self) -> Color32 {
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

pub(super) fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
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

pub(super) fn blend_over(base: Color32, overlay: Color32) -> Color32 {
    let a = overlay.a() as f32 / 255.0;
    let inv = 1.0 - a;
    Color32::from_rgb(
        (base.r() as f32 * inv + overlay.r() as f32 * a).round() as u8,
        (base.g() as f32 * inv + overlay.g() as f32 * a).round() as u8,
        (base.b() as f32 * inv + overlay.b() as f32 * a).round() as u8,
    )
}

pub(super) fn scale_alpha(color: Color32, factor: f32) -> Color32 {
    let a = (color.a() as f32 * factor.clamp(0.0, 1.0))
        .round()
        .clamp(0.0, 255.0) as u8;
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), a)
}

/// 为按钮悬停与按压提供平滑的渐暗/渐亮过渡系数（hover 0.16s, press 0.10s）。
pub(super) fn animate_button_state(
    ctx: &Context,
    id: egui::Id,
    hovered: bool,
    pressed: bool,
) -> (f32, f32) {
    let hover_t = ctx.animate_bool_with_time(id.with("hover_fade"), hovered, 0.16);
    let press_t = ctx.animate_bool_with_time(id.with("press_fade"), pressed, 0.10);
    (hover_t, press_t)
}

/// 将平滑插值后的悬停/按压状态层叠加到底色上（兼容透明底色）。
pub(super) fn apply_animated_state(
    base: Color32,
    p: &M3Palette,
    hover_t: f32,
    press_t: f32,
) -> Color32 {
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
                    .as_chunks::<2>()
                    .0
                    .iter()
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
    if let Some(pf_path) = find_macos_pingfang_path()
        && let Ok(bytes) = std::fs::read(&pf_path)
    {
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
                if let Some(ps) = target_ps
                    && let Some(idx) = find_ttc_face_index(&fd.font, ps)
                {
                    fd.index = idx;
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
                if let Some(ps) = target_ps
                    && let Some(idx) = find_ttc_face_index(&fd.font, ps)
                {
                    fd.index = idx;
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
