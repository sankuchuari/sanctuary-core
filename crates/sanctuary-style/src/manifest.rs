//! `.style` 样式包清单（`manifest.json`）数据结构与默认值定义。

use crate::loader::EMBEDDED_MANIFEST_JSON;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 样式组件包根目录名（位于站点运行根目录下）。
pub const STYLES_DIR: &str = "styles";

/// 默认内置样式组件包名称（对应目录 `styles/Material-Design-3.style/`）。
pub const DEFAULT_STYLE_PACK: &str = "Material-Design-3";

/// 样式包清单（`manifest.json`）结构定义。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StylePackManifest {
    /// 样式包标识名称（与 `<name>.style` 目录名对应）。
    #[serde(default = "default_pack_name")]
    pub name: String,
    /// 人类可读显示名称。
    #[serde(default = "default_display_name")]
    pub display_name: String,
    /// 语义化版本号。
    #[serde(default = "default_version")]
    pub version: String,
    /// 作者或维护者。
    #[serde(default)]
    pub author: String,
    /// 样式包简介。
    #[serde(default)]
    pub description: String,
    /// 按加载顺序排列的 CSS 文件相对路径列表。
    #[serde(default = "default_styles_list")]
    pub styles: Vec<String>,
    /// 按加载顺序排列的 JS 文件相对路径列表。
    #[serde(default = "default_scripts_list")]
    pub scripts: Vec<String>,
    /// 网页背景图与画布动效配置。
    #[serde(default)]
    pub background: StyleBackgroundConfig,
    /// 交互动效开关配置。
    #[serde(default)]
    pub effects: StyleEffectsConfig,
    /// 全局动效速度、缓动曲线与总开关配置（可选，向后兼容）。
    #[serde(default)]
    pub motion: StyleMotionConfig,
    /// 无障碍增强配置（可选，向后兼容）。
    #[serde(default)]
    pub accessibility: StyleAccessibilityConfig,
    /// 声明式 CSS 自定义属性覆写表（键需为 `--*`，例如 `--sc-nav-height`、`--brand-hue`）。
    #[serde(default)]
    pub tokens: BTreeMap<String, String>,
}

/// 网页背景图与动效叠加配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StyleBackgroundConfig {
    /// 日间模式背景图路径（相对于 `.style` 包根目录，例如 `"backgrounds/day.webp"`；留空表示不使用背景图）。
    #[serde(default)]
    pub image_light: String,
    /// 夜间模式背景图路径（留空时自动复用 `image_light`）。
    #[serde(default)]
    pub image_dark: String,
    /// CSS `background-size`（默认 `"cover"`）。
    #[serde(default = "default_bg_size")]
    pub size: String,
    /// CSS `background-position`（默认 `"center center"`）。
    #[serde(default = "default_bg_position")]
    pub position: String,
    /// 背景图层透明度（`0.0..=1.0`，默认 `1.0`）。
    #[serde(default = "default_bg_opacity")]
    pub opacity: f32,
    /// 背景图层高斯模糊像素值（`0` 表示不模糊）。
    #[serde(default)]
    pub blur_px: f32,
    /// 日间模式背景图上方柔光遮罩色（仅在启用背景图时生效，用于保证文字可读性）。
    #[serde(default = "default_scrim_light")]
    pub overlay_scrim_light: String,
    /// 夜间模式背景图上方暗色遮罩色（仅在启用背景图时生效）。
    #[serde(default = "default_scrim_dark")]
    pub overlay_scrim_dark: String,
    /// 是否启用全屏动态几何背景画布（`#bgTrianglesCanvas`）：
    /// - `false`：完全关闭画布动效（不加载 `background.js` 并隐藏画布），适合纯静态背景图或低功耗场景；
    /// - `true`：启用画布动效；若同时配置了背景图，则画布会叠加显示在背景图上方。
    #[serde(default = "default_true")]
    pub enable_canvas_effect: bool,
}

/// 网页附加交互动效配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StyleEffectsConfig {
    /// 是否启用桌面端自定义光标（`cursor.css` + `cursor.js`）。
    #[serde(default = "default_true")]
    pub enable_custom_cursor: bool,
}

/// 全局动效速度、缓动曲线与总开关配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StyleMotionConfig {
    /// 全局动效开关（`false` 时强制将全站过渡与动画时长降为极短并禁用平滑滚动）。
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// 动效时长缩放倍率（默认 `1.0`，有效区间 `0.25..=3.0`；`< 1.0` 更快，`> 1.0` 更舒缓）。
    #[serde(default = "default_motion_scale")]
    pub duration_scale: f32,
    /// 全局默认缓动曲线（映射至 `--sc-motion-ease`）。
    #[serde(default = "default_motion_easing")]
    pub easing: String,
}

/// 无障碍增强配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StyleAccessibilityConfig {
    /// 是否默认开启高对比度轮廓与焦点环增强。
    #[serde(default)]
    pub high_contrast: bool,
    /// 是否遵循系统 `prefers-reduced-motion: reduce` 偏好（默认 `true`）。
    #[serde(default = "default_true")]
    pub respect_reduced_motion: bool,
}

fn default_pack_name() -> String {
    DEFAULT_STYLE_PACK.to_string()
}
fn default_display_name() -> String {
    "Material Design 3".to_string()
}
fn default_version() -> String {
    "1.0.0".to_string()
}
fn default_bg_size() -> String {
    "cover".to_string()
}
fn default_bg_position() -> String {
    "center center".to_string()
}
fn default_bg_opacity() -> f32 {
    1.0
}
fn default_scrim_light() -> String {
    "rgba(255, 255, 255, 0.25)".to_string()
}
fn default_scrim_dark() -> String {
    "rgba(12, 13, 18, 0.45)".to_string()
}
fn default_true() -> bool {
    true
}
fn default_motion_scale() -> f32 {
    1.0
}
pub(crate) fn default_motion_easing() -> String {
    "cubic-bezier(0.22, 1, 0.36, 1)".to_string()
}
fn default_styles_list() -> Vec<String> {
    vec![
        "styles/base.css".to_string(),
        "styles/background.css".to_string(),
        "styles/cards.css".to_string(),
        "styles/cursor.css".to_string(),
        "styles/profile.css".to_string(),
    ]
}
fn default_scripts_list() -> Vec<String> {
    vec![
        "scripts/core.js".to_string(),
        "scripts/background.js".to_string(),
        "scripts/cursor.js".to_string(),
        "scripts/profile.js".to_string(),
    ]
}

impl Default for StyleBackgroundConfig {
    fn default() -> Self {
        Self {
            image_light: String::new(),
            image_dark: String::new(),
            size: default_bg_size(),
            position: default_bg_position(),
            opacity: default_bg_opacity(),
            blur_px: 0.0,
            overlay_scrim_light: default_scrim_light(),
            overlay_scrim_dark: default_scrim_dark(),
            enable_canvas_effect: true,
        }
    }
}

impl Default for StyleEffectsConfig {
    fn default() -> Self {
        Self {
            enable_custom_cursor: true,
        }
    }
}

impl Default for StyleMotionConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            duration_scale: default_motion_scale(),
            easing: default_motion_easing(),
        }
    }
}

impl Default for StyleAccessibilityConfig {
    fn default() -> Self {
        Self {
            high_contrast: false,
            respect_reduced_motion: true,
        }
    }
}

impl Default for StylePackManifest {
    fn default() -> Self {
        serde_json::from_str(EMBEDDED_MANIFEST_JSON).unwrap_or_else(|_| Self {
            name: default_pack_name(),
            display_name: default_display_name(),
            version: default_version(),
            author: "Sanctuary Project".to_string(),
            description: String::new(),
            styles: default_styles_list(),
            scripts: default_scripts_list(),
            background: StyleBackgroundConfig::default(),
            effects: StyleEffectsConfig::default(),
            motion: StyleMotionConfig::default(),
            accessibility: StyleAccessibilityConfig::default(),
            tokens: BTreeMap::new(),
        })
    }
}
