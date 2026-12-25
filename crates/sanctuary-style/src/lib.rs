//! # 可迁移网页样式组件包（`.style`）与轻量安全压缩器（`sanctuary-style`）
//!
//! 独立于主服务运行时，方便社区开发者快速构建、校验与测试自定义 `.style` 主题包：
//! - **清单配置（`manifest.json`）**：声明样式包名称、版本、CSS/JS 加载顺序、背景图设置、
//!   动效配置（`motion`）、无障碍配置（`accessibility`）与声明式 CSS 令牌（`tokens`）；
//! - **背景图与资源目录（`backgrounds/`、`assets/`）**：提供统一的静态背景图与字体/图标摆放位置，
//!   支持日/夜间双图、透明遮罩、高斯模糊，并可通过 `enable_canvas_effect` 控制画布动效；
//! - **校验与最小骨架（[`validate`]、[`scaffold`]）**：提供静态校验报告与最小自定义主题脚手架；
//! - **编译期内嵌兜底**：自动回退至仓库内置的 `Material-Design-3.style`，保证独立分发二进制开箱即用；
//! - **轻量压缩器（[`minify`]）**：移除注释与多余空白，同时严格保护字符串、正则与模板字面量。

pub mod minify;
pub mod scaffold;
pub mod validate;

pub use scaffold::scaffold_minimal_style_pack;
pub use validate::{
    StylePackValidationReport, ValidationIssue, ValidationSeverity, validate_style_pack,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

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
fn default_motion_easing() -> String {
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

const EMBEDDED_MANIFEST_JSON: &str =
    include_str!("../../../styles/Material-Design-3.style/manifest.json");
const EMBEDDED_BASE_CSS: &str =
    include_str!("../../../styles/Material-Design-3.style/styles/base.css");
const EMBEDDED_BACKGROUND_CSS: &str =
    include_str!("../../../styles/Material-Design-3.style/styles/background.css");
const EMBEDDED_CARDS_CSS: &str =
    include_str!("../../../styles/Material-Design-3.style/styles/cards.css");
const EMBEDDED_CURSOR_CSS: &str =
    include_str!("../../../styles/Material-Design-3.style/styles/cursor.css");
const EMBEDDED_PROFILE_CSS: &str =
    include_str!("../../../styles/Material-Design-3.style/styles/profile.css");
const EMBEDDED_CORE_JS: &str =
    include_str!("../../../styles/Material-Design-3.style/scripts/core.js");
const EMBEDDED_BACKGROUND_JS: &str =
    include_str!("../../../styles/Material-Design-3.style/scripts/background.js");
const EMBEDDED_CURSOR_JS: &str =
    include_str!("../../../styles/Material-Design-3.style/scripts/cursor.js");
const EMBEDDED_PROFILE_JS: &str =
    include_str!("../../../styles/Material-Design-3.style/scripts/profile.js");

/// 已拼装并压缩完成的样式包资源缓存。
#[derive(Debug, Clone)]
pub struct LoadedStylePack {
    css_hash: String,
    css_body: String,
    js_hash: String,
    js_body: String,
    pack_dir: Option<PathBuf>,
    motion: StyleMotionConfig,
    accessibility: StyleAccessibilityConfig,
    validation_errors: Vec<ValidationIssue>,
}

impl LoadedStylePack {
    /// 返回拼装压缩后的全站 CSS：`(内容哈希, CSS 正文)`。
    pub fn css_asset(&self) -> (&str, &str) {
        (self.css_hash.as_str(), self.css_body.as_str())
    }

    /// 返回拼装压缩后的全站 JS：`(内容哈希, JS 正文)`。
    pub fn js_asset(&self) -> (&str, &str) {
        (self.js_hash.as_str(), self.js_body.as_str())
    }

    /// 若从磁盘加载，返回对应的 `.style` 目录路径。
    pub fn pack_dir(&self) -> Option<&Path> {
        self.pack_dir.as_deref()
    }

    /// 返回当前生效样式包的动效配置。
    pub fn motion_config(&self) -> &StyleMotionConfig {
        &self.motion
    }

    /// 返回当前生效样式包的无障碍配置。
    pub fn accessibility_config(&self) -> &StyleAccessibilityConfig {
        &self.accessibility
    }

    /// 返回运行时加载磁盘样式包时检出的完整校验错误列表（回退内嵌包或无错误时为空）。
    pub fn validation_errors(&self) -> &[ValidationIssue] {
        &self.validation_errors
    }
}

/// 计算 128 位 SHA-256 截断摘要（32 位十六进制字符），用于高可靠 CSS/JS 内容版本与 ETag 标识。
fn sha256_hex32(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(32);
    for b in &digest[..16] {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{:02x}", b);
    }
    out
}

/// 校验样式包内部相对路径安全（拒绝 `..`、绝对路径及盘符前缀）。
pub fn is_safe_relative_asset_path(rel: &str) -> bool {
    let trimmed = rel.trim();
    if trimmed.is_empty() || trimmed.starts_with('/') || trimmed.starts_with('\\') {
        return false;
    }
    let path = Path::new(trimmed);
    let mut has_normal = false;
    for comp in path.components() {
        match comp {
            Component::Normal(_) => has_normal = true,
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    has_normal
}

/// 校验声明式 CSS 自定义属性名是否安全（必须以 `--` 开头，且仅包含 ASCII 字母、数字、`-` 与 `_`）。
pub fn is_safe_css_token_name(name: &str) -> bool {
    let trimmed = name.trim();
    if trimmed.len() <= 2 || !trimmed.starts_with("--") {
        return false;
    }
    trimmed[2..]
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// 校验声明式 CSS 属性值是否安全（禁止空值、分号、花括号、注释起止与 `</style` 注入）。
pub fn is_safe_css_value(val: &str) -> bool {
    let trimmed = val.trim();
    if trimmed.is_empty() || trimmed.len() > 256 {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("</style") || lower.contains("expression(") || lower.contains("javascript:") {
        return false;
    }
    !trimmed.contains(';')
        && !trimmed.contains('{')
        && !trimmed.contains('}')
        && !trimmed.contains("/*")
        && !trimmed.contains("*/")
        && !trimmed.contains('\n')
        && !trimmed.contains('\r')
}

fn is_css_length_or_pct(tok: &str, allow_sign: bool) -> bool {
    if tok.is_empty() {
        return false;
    }
    let s = if allow_sign {
        tok.strip_prefix('+')
            .or_else(|| tok.strip_prefix('-'))
            .unwrap_or(tok)
    } else {
        tok
    };
    if s == "0" {
        return true;
    }
    let num_end = s
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(s.len());
    let (num, unit) = s.split_at(num_end);
    if num.is_empty() || num == "." || num.matches('.').count() > 1 {
        return false;
    }
    if unit.is_empty() {
        return num.chars().all(|c| c == '0' || c == '.');
    }
    matches!(
        unit,
        "px" | "%"
            | "em"
            | "rem"
            | "vw"
            | "vh"
            | "vmin"
            | "vmax"
            | "svw"
            | "svh"
            | "lvw"
            | "lvh"
            | "dvw"
            | "dvh"
            | "cm"
            | "mm"
            | "in"
            | "pt"
            | "pc"
            | "ch"
            | "ex"
    )
}

/// 校验 CSS `background-size` 值是否合法（仅允许 `auto`、`cover`、`contain` 或 1~2 个长度/百分比值）。
pub fn is_safe_css_background_size(val: &str) -> bool {
    let trimmed = val.trim();
    if !is_safe_css_value(trimmed) {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("url(") {
        return false;
    }
    if matches!(lower.as_str(), "auto" | "cover" | "contain") {
        return true;
    }
    let parts: Vec<&str> = lower.split_whitespace().collect();
    if parts.is_empty() || parts.len() > 2 {
        return false;
    }
    parts
        .iter()
        .all(|p| *p == "auto" || is_css_length_or_pct(p, false))
}

/// 校验 CSS `background-position` 值是否合法（仅允许 1~4 个方位关键字或长度/百分比值）。
pub fn is_safe_css_background_position(val: &str) -> bool {
    let trimmed = val.trim();
    if !is_safe_css_value(trimmed) {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("url(") {
        return false;
    }
    let parts: Vec<&str> = lower.split_whitespace().collect();
    if parts.is_empty() || parts.len() > 4 {
        return false;
    }
    parts.iter().all(|p| {
        matches!(*p, "left" | "right" | "top" | "bottom" | "center")
            || is_css_length_or_pct(p, true)
    })
}

/// 标准 CSS Color Module Level 4 命名颜色白名单（按字典序排列以便二分查找）。
const CSS_NAMED_COLORS: &[&str] = &[
    "aliceblue",
    "antiquewhite",
    "aqua",
    "aquamarine",
    "azure",
    "beige",
    "bisque",
    "black",
    "blanchedalmond",
    "blue",
    "blueviolet",
    "brown",
    "burlywood",
    "cadetblue",
    "chartreuse",
    "chocolate",
    "coral",
    "cornflowerblue",
    "cornsilk",
    "crimson",
    "cyan",
    "darkblue",
    "darkcyan",
    "darkgoldenrod",
    "darkgray",
    "darkgreen",
    "darkgrey",
    "darkkhaki",
    "darkmagenta",
    "darkolivegreen",
    "darkorange",
    "darkorchid",
    "darkred",
    "darksalmon",
    "darkseagreen",
    "darkslateblue",
    "darkslategray",
    "darkslategrey",
    "darkturquoise",
    "darkviolet",
    "deeppink",
    "deepskyblue",
    "dimgray",
    "dimgrey",
    "dodgerblue",
    "firebrick",
    "floralwhite",
    "forestgreen",
    "fuchsia",
    "gainsboro",
    "ghostwhite",
    "gold",
    "goldenrod",
    "gray",
    "green",
    "greenyellow",
    "grey",
    "honeydew",
    "hotpink",
    "indianred",
    "indigo",
    "ivory",
    "khaki",
    "lavender",
    "lavenderblush",
    "lawngreen",
    "lemonchiffon",
    "lightblue",
    "lightcoral",
    "lightcyan",
    "lightgoldenrodyellow",
    "lightgray",
    "lightgreen",
    "lightgrey",
    "lightpink",
    "lightsalmon",
    "lightseagreen",
    "lightskyblue",
    "lightslategray",
    "lightslategrey",
    "lightsteelblue",
    "lightyellow",
    "lime",
    "limegreen",
    "linen",
    "magenta",
    "maroon",
    "mediumaquamarine",
    "mediumblue",
    "mediumorchid",
    "mediumpurple",
    "mediumseagreen",
    "mediumslateblue",
    "mediumspringgreen",
    "mediumturquoise",
    "mediumvioletred",
    "midnightblue",
    "mintcream",
    "mistyrose",
    "moccasin",
    "navajowhite",
    "navy",
    "oldlace",
    "olive",
    "olivedrab",
    "orange",
    "orangered",
    "orchid",
    "palegoldenrod",
    "palegreen",
    "paleturquoise",
    "palevioletred",
    "papayawhip",
    "peachpuff",
    "peru",
    "pink",
    "plum",
    "powderblue",
    "purple",
    "rebeccapurple",
    "red",
    "rosybrown",
    "royalblue",
    "saddlebrown",
    "salmon",
    "sandybrown",
    "seagreen",
    "seashell",
    "sienna",
    "silver",
    "skyblue",
    "slateblue",
    "slategray",
    "slategrey",
    "snow",
    "springgreen",
    "steelblue",
    "tan",
    "teal",
    "thistle",
    "tomato",
    "turquoise",
    "violet",
    "wheat",
    "white",
    "whitesmoke",
    "yellow",
    "yellowgreen",
];

/// 校验 CSS 颜色值是否合法（支持 hex、`transparent`、`currentcolor`、148 个标准 CSS 命名颜色与标准颜色函数）。
pub fn is_safe_css_color(val: &str) -> bool {
    let trimmed = val.trim();
    if !is_safe_css_value(trimmed) {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("url(") {
        return false;
    }
    if matches!(lower.as_str(), "transparent" | "currentcolor") {
        return true;
    }
    if let Some(hex) = lower.strip_prefix('#') {
        return matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit());
    }
    if CSS_NAMED_COLORS.binary_search(&lower.as_str()).is_ok() {
        return true;
    }
    let allowed_fns = [
        "rgb(",
        "rgba(",
        "hsl(",
        "hsla(",
        "hwb(",
        "lab(",
        "lch(",
        "oklab(",
        "oklch(",
        "color(",
        "color-mix(",
    ];
    if allowed_fns.iter().any(|prefix| lower.starts_with(prefix)) && lower.ends_with(')') {
        let mut depth: i32 = 0;
        for b in lower.bytes() {
            match b {
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth < 0 {
                        return false;
                    }
                }
                b'a'..=b'z'
                | b'0'..=b'9'
                | b' '
                | b','
                | b'.'
                | b'%'
                | b'/'
                | b'+'
                | b'-'
                | b'#' => {}
                _ => return false,
            }
        }
        return depth == 0;
    }
    false
}

/// 校验运行时 CSS/JS 入口路径是否满足目录边界、扩展名与隐藏路径段约束。
///
/// 例如 CSS 必须位于 `styles/` 且以 `.css` 结尾，JS 必须位于 `scripts/` 且以 `.js` 结尾。
pub fn is_allowed_runtime_asset_path(rel: &str, expected_dir: &str, expected_ext: &str) -> bool {
    let trimmed = rel.trim();
    if !is_safe_relative_asset_path(trimmed) || has_hidden_segment(trimmed) {
        return false;
    }
    let mut normals = Path::new(trimmed).components().filter_map(|c| match c {
        Component::Normal(seg) => seg.to_str(),
        _ => None,
    });
    let Some(first_dir) = normals.next() else {
        return false;
    };
    if first_dir != expected_dir {
        return false;
    }
    if normals.next().is_none() {
        return false;
    }
    let expected_suffix = expected_ext.to_ascii_lowercase();
    trimmed.to_ascii_lowercase().ends_with(&expected_suffix)
}

/// 判断给定相对路径是否为编译期内嵌兜底的默认 `Material-Design-3` 资源之一。
pub(crate) fn is_embedded_fallback_asset(rel: &str) -> bool {
    matches!(
        rel.trim(),
        "styles/base.css"
            | "styles/background.css"
            | "styles/cards.css"
            | "styles/cursor.css"
            | "styles/profile.css"
            | "scripts/core.js"
            | "scripts/background.js"
            | "scripts/cursor.js"
            | "scripts/profile.js"
    )
}

/// 将样式包名规范化为 `<name>.style` 目录名（兼容传入带或不带 `.style` 后缀的名称）。
pub fn normalize_style_pack_dir_name(name: &str) -> String {
    let trimmed = name.trim();
    let base = if trimmed.is_empty() {
        DEFAULT_STYLE_PACK
    } else {
        trimmed
    };
    let clean = base.trim_end_matches(".style");
    let safe =
        if is_safe_relative_asset_path(clean) && !clean.contains('/') && !clean.contains('\\') {
            clean
        } else {
            DEFAULT_STYLE_PACK
        };
    format!("{}.style", safe)
}

/// 返回指定运行根目录下样式包对应的磁盘目录路径（`<base_dir>/styles/<name>.style`）。
pub fn style_pack_dir_in(base_dir: &Path, name: &str) -> PathBuf {
    base_dir
        .join(STYLES_DIR)
        .join(normalize_style_pack_dir_name(name))
}

/// 根据 `manifest.json` 中的 `background` 配置生成背景图层与动效控制 CSS 变量覆盖规则。
pub fn build_background_override_css(bg: &StyleBackgroundConfig) -> String {
    let mut out = String::new();
    let light_img = bg.image_light.trim();
    let dark_img = bg.image_dark.trim();
    let has_light = !light_img.is_empty() && is_safe_relative_asset_path(light_img);
    let has_dark = !dark_img.is_empty() && is_safe_relative_asset_path(dark_img);

    if has_light || has_dark {
        let opacity = bg.opacity.clamp(0.0, 1.0);
        let blur = bg.blur_px.clamp(0.0, 64.0);
        let scale = if blur > 0.1 { 1.04 } else { 1.0 };
        let size = if is_safe_css_background_size(&bg.size) {
            bg.size.trim()
        } else {
            "cover"
        };
        let pos = if is_safe_css_background_position(&bg.position) {
            bg.position.trim()
        } else {
            "center center"
        };

        out.push_str(":root{");
        if has_light {
            let norm_light = if light_img.contains('/') {
                light_img.trim_start_matches("./").to_string()
            } else {
                format!("backgrounds/{}", light_img)
            };
            out.push_str(&format!(
                "--sanctuary-bg-image-light:url('/style-assets/{}');",
                norm_light
            ));
        }
        if has_dark {
            let norm_dark = if dark_img.contains('/') {
                dark_img.trim_start_matches("./").to_string()
            } else {
                format!("backgrounds/{}", dark_img)
            };
            out.push_str(&format!(
                "--sanctuary-bg-image-dark:url('/style-assets/{}');",
                norm_dark
            ));
        }
        out.push_str(&format!(
            "--sanctuary-bg-size:{};--sanctuary-bg-position:{};--sanctuary-bg-opacity:{:.3};--sanctuary-bg-blur:{:.1}px;--sanctuary-bg-scale:{:.3};",
            size, pos, opacity, blur, scale
        ));
        let scrim_light = bg.overlay_scrim_light.trim();
        if !scrim_light.is_empty() && is_safe_css_color(scrim_light) {
            out.push_str(&format!("--sanctuary-bg-scrim-light:{};", scrim_light));
        }
        let scrim_dark = bg.overlay_scrim_dark.trim();
        if !scrim_dark.is_empty() && is_safe_css_color(scrim_dark) {
            out.push_str(&format!("--sanctuary-bg-scrim-dark:{};", scrim_dark));
        }
        out.push_str("}\n");
    }

    if !bg.enable_canvas_effect {
        out.push_str("#bgTrianglesCanvas{display:none !important;}\n");
    }

    out
}

/// 根据完整 `manifest.json`（含 `background`、`motion`、`accessibility` 与 `tokens`）生成声明式 CSS 覆盖规则。
pub fn build_theme_override_css(manifest: &StylePackManifest) -> String {
    let mut out = build_background_override_css(&manifest.background);

    let mut root_vars = String::new();
    let scale = manifest.motion.duration_scale.clamp(0.25, 3.0);
    if (scale - 1.0).abs() > 0.001 {
        root_vars.push_str(&format!(
            "--sc-motion-fast:{:.3}s;--sc-motion-normal:{:.3}s;--sc-motion-slow:{:.3}s;",
            0.15 * scale,
            0.24 * scale,
            0.42 * scale
        ));
    }
    let easing = manifest.motion.easing.trim();
    if !easing.is_empty() && easing != default_motion_easing() && is_safe_css_value(easing) {
        root_vars.push_str(&format!("--sc-motion-ease:{};", easing));
    }
    for (k, v) in &manifest.tokens {
        if is_safe_css_token_name(k) && is_safe_css_value(v) {
            root_vars.push_str(&format!("{}:{};", k.trim(), v.trim()));
        }
    }
    if !root_vars.is_empty() {
        out.push_str(&format!(":root{{{}}}\n", root_vars));
    }

    if !manifest.motion.enabled {
        out.push_str(
            "*,*::before,*::after{animation-duration:0.01ms !important;animation-iteration-count:1 !important;transition-duration:0.01ms !important;scroll-behavior:auto !important;}\n",
        );
    }

    if manifest.accessibility.high_contrast {
        out.push_str(
            ":root{--md-sys-color-outline:var(--md-sys-color-on-surface);--md-sys-color-outline-variant:var(--md-sys-color-on-surface-variant);}\
             a:focus-visible,button:focus-visible,input:focus-visible,textarea:focus-visible,select:focus-visible{outline:2px solid var(--md-sys-color-primary) !important;outline-offset:2px !important;}\n",
        );
    }

    out
}

/// `manifest.json` 的最大读取字节数（1 MiB）。
pub const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;

/// 单个主题 CSS/JS 文本文件的最大读取字节数（4 MiB），防止异常超大文本耗尽内存。
pub const MAX_PACK_TEXT_BYTES: u64 = 4 * 1024 * 1024;

/// 清单中 `styles` 与 `scripts` 允许声明的资源条目总数上限。
pub const MAX_MANIFEST_ENTRIES: usize = 64;

/// 单个主题包拼装后的原始 CSS 总字节数上限（8 MiB）。
pub const MAX_PACK_CSS_BYTES: usize = 8 * 1024 * 1024;

/// 单个主题包拼装后的原始 JS 总字节数上限（8 MiB）。
pub const MAX_PACK_JS_BYTES: usize = 8 * 1024 * 1024;

/// 安全读取 `manifest.json` 时的失败原因分类。
pub(crate) enum ManifestReadError {
    Missing,
    TooLarge { limit: u64 },
    UnsafeOrUnreadable,
    InvalidUtf8,
    ParseError(String),
}

/// 通过安全文件句柄读取并解析 `manifest.json`，同时施加 [`MAX_MANIFEST_BYTES`] 字节上限。
pub(crate) fn read_pack_manifest_safe(
    pack_dir: &Path,
) -> Result<StylePackManifest, ManifestReadError> {
    use std::io::Read as _;

    let Some((file, _)) = open_file_within_pack_dir(pack_dir, "manifest.json") else {
        return if is_cleanly_absent_on_disk(pack_dir, "manifest.json") {
            Err(ManifestReadError::Missing)
        } else {
            Err(ManifestReadError::UnsafeOrUnreadable)
        };
    };
    let meta = file
        .metadata()
        .map_err(|_| ManifestReadError::UnsafeOrUnreadable)?;
    if !meta.is_file() {
        return Err(ManifestReadError::UnsafeOrUnreadable);
    }
    if meta.len() > MAX_MANIFEST_BYTES {
        return Err(ManifestReadError::TooLarge {
            limit: MAX_MANIFEST_BYTES,
        });
    }
    let mut buf = Vec::with_capacity((meta.len().min(MAX_MANIFEST_BYTES)) as usize);
    file.take(MAX_MANIFEST_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|_| ManifestReadError::UnsafeOrUnreadable)?;
    if buf.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(ManifestReadError::TooLarge {
            limit: MAX_MANIFEST_BYTES,
        });
    }
    let raw = String::from_utf8(buf).map_err(|_| ManifestReadError::InvalidUtf8)?;
    serde_json::from_str::<StylePackManifest>(&raw)
        .map_err(|e| ManifestReadError::ParseError(e.to_string()))
}

/// 返回内置兜底 CSS/JS 资源的静态字节长度（非内置资源返回 `None`）。
pub(crate) fn embedded_fallback_asset_len(rel: &str) -> Option<usize> {
    match rel.trim() {
        "styles/base.css" => Some(EMBEDDED_BASE_CSS.len()),
        "styles/background.css" => Some(EMBEDDED_BACKGROUND_CSS.len()),
        "styles/cards.css" => Some(EMBEDDED_CARDS_CSS.len()),
        "styles/cursor.css" => Some(EMBEDDED_CURSOR_CSS.len()),
        "styles/profile.css" => Some(EMBEDDED_PROFILE_CSS.len()),
        "scripts/core.js" => Some(EMBEDDED_CORE_JS.len()),
        "scripts/background.js" => Some(EMBEDDED_BACKGROUND_JS.len()),
        "scripts/cursor.js" => Some(EMBEDDED_CURSOR_JS.len()),
        "scripts/profile.js" => Some(EMBEDDED_PROFILE_JS.len()),
        _ => None,
    }
}

/// 检查 `pack_dir` 下相对路径 `rel` 是否因文件/目录确实不存在而缺失（且沿途不存在符号链接）。
///
/// 仅在磁盘文件确实不存在时允许回退至内嵌默认样式；若沿途存在符号链接或目标文件存在但被安全句柄打开拒绝，
/// 则返回 `false`，阻止静默回退或绕过检查。
pub(crate) fn is_cleanly_absent_on_disk(pack_dir: &Path, rel: &str) -> bool {
    let mut cur = pack_dir.to_path_buf();
    let mut normals: Vec<&std::ffi::OsStr> = Vec::new();
    for comp in Path::new(rel).components() {
        match comp {
            Component::Normal(seg) => normals.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    if normals.is_empty() {
        return false;
    }
    for (idx, seg) in normals.iter().enumerate() {
        cur.push(seg);
        match std::fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return false;
                }
                if idx + 1 < normals.len() {
                    if !meta.is_dir() {
                        return false;
                    }
                } else {
                    return false;
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return true,
            Err(_) => return false,
        }
    }
    false
}

fn read_pack_text(
    pack_dir: Option<&Path>,
    rel: &str,
    expected_dir: &str,
    expected_ext: &str,
) -> Option<String> {
    use std::io::Read as _;

    if !is_allowed_runtime_asset_path(rel, expected_dir, expected_ext) {
        return None;
    }
    if let Some(dir) = pack_dir {
        if let Some((file, _)) = open_file_within_pack_dir(dir, rel) {
            let meta = file.metadata().ok()?;
            if !meta.is_file() || meta.len() > MAX_PACK_TEXT_BYTES {
                return None;
            }
            let mut buf = Vec::with_capacity((meta.len().min(MAX_PACK_TEXT_BYTES)) as usize);
            file.take(MAX_PACK_TEXT_BYTES + 1)
                .read_to_end(&mut buf)
                .ok()?;
            if buf.len() as u64 > MAX_PACK_TEXT_BYTES {
                return None;
            }
            return String::from_utf8(buf).ok();
        }
        if !is_cleanly_absent_on_disk(dir, rel) {
            return None;
        }
    }
    match rel.trim() {
        "styles/base.css" => Some(EMBEDDED_BASE_CSS.to_string()),
        "styles/background.css" => Some(EMBEDDED_BACKGROUND_CSS.to_string()),
        "styles/cards.css" => Some(EMBEDDED_CARDS_CSS.to_string()),
        "styles/cursor.css" => Some(EMBEDDED_CURSOR_CSS.to_string()),
        "styles/profile.css" => Some(EMBEDDED_PROFILE_CSS.to_string()),
        "scripts/core.js" => Some(EMBEDDED_CORE_JS.to_string()),
        "scripts/background.js" => Some(EMBEDDED_BACKGROUND_JS.to_string()),
        "scripts/cursor.js" => Some(EMBEDDED_CURSOR_JS.to_string()),
        "scripts/profile.js" => Some(EMBEDDED_PROFILE_JS.to_string()),
        _ => None,
    }
}

fn assemble_style_pack(
    pack_dir: Option<PathBuf>,
    manifest: StylePackManifest,
    validation_errors: Vec<ValidationIssue>,
) -> Result<LoadedStylePack, ValidationIssue> {
    let mut raw_css = String::new();
    for rel in &manifest.styles {
        if !manifest.effects.enable_custom_cursor && rel.ends_with("cursor.css") {
            continue;
        }
        if let Some(chunk) = read_pack_text(pack_dir.as_deref(), rel, "styles", ".css") {
            if raw_css.len().saturating_add(chunk.len()).saturating_add(1) > MAX_PACK_CSS_BYTES {
                return Err(ValidationIssue {
                    severity: ValidationSeverity::Error,
                    code: "PACK_CSS_TOO_LARGE",
                    path: "styles".to_string(),
                    message: format!("主题包 CSS 拼装总大小超过上限 {} 字节", MAX_PACK_CSS_BYTES),
                });
            }
            raw_css.push_str(&chunk);
            raw_css.push('\n');
        }
    }
    let override_css = build_theme_override_css(&manifest);
    if raw_css.len().saturating_add(override_css.len()) > MAX_PACK_CSS_BYTES {
        return Err(ValidationIssue {
            severity: ValidationSeverity::Error,
            code: "PACK_CSS_TOO_LARGE",
            path: "styles".to_string(),
            message: format!("主题包 CSS 拼装总大小超过上限 {} 字节", MAX_PACK_CSS_BYTES),
        });
    }
    raw_css.push_str(&override_css);

    let mut raw_js = String::new();
    for rel in &manifest.scripts {
        if !manifest.background.enable_canvas_effect && rel.ends_with("background.js") {
            continue;
        }
        if !manifest.effects.enable_custom_cursor && rel.ends_with("cursor.js") {
            continue;
        }
        if let Some(chunk) = read_pack_text(pack_dir.as_deref(), rel, "scripts", ".js") {
            if raw_js.len().saturating_add(chunk.len()).saturating_add(1) > MAX_PACK_JS_BYTES {
                return Err(ValidationIssue {
                    severity: ValidationSeverity::Error,
                    code: "PACK_JS_TOO_LARGE",
                    path: "scripts".to_string(),
                    message: format!("主题包 JS 拼装总大小超过上限 {} 字节", MAX_PACK_JS_BYTES),
                });
            }
            raw_js.push_str(&chunk);
            raw_js.push('\n');
        }
    }

    let css_body = minify::minify_css(&raw_css);
    let css_hash = sha256_hex32(css_body.as_bytes());
    let js_body = minify::minify_js_safe(&raw_js);
    let js_hash = sha256_hex32(js_body.as_bytes());

    Ok(LoadedStylePack {
        css_hash,
        css_body,
        js_hash,
        js_body,
        pack_dir,
        motion: manifest.motion,
        accessibility: manifest.accessibility,
        validation_errors,
    })
}

/// 从指定运行根目录加载并拼装压缩样式包（若磁盘不存在则自动回退到编译期内嵌样式包）。
///
/// 加载策略与 [`validate_style_pack`] 的阻断语义保持严格一致，且与校验器复用同一份安全读取的
/// `manifest.json` 解析结果（不重复打开文件）：
/// - **存在 `Error`（`!report.is_valid()`）或拼装总大小超限**：拒绝整个磁盘主题包并回退到编译期内嵌默认主题，
///   同时在 [`LoadedStylePack::validation_errors`] 中保留完整错误诊断；
/// - **仅存在 `Warning` 或无问题（`report.is_valid()`）**：允许正常加载磁盘主题包。
pub fn load_style_pack(base_dir: &Path, pack_name: &str) -> LoadedStylePack {
    let candidate_dir = style_pack_dir_in(base_dir, pack_name);
    let mut validation_errors = Vec::new();
    let (pack_dir, manifest) = if candidate_dir.symlink_metadata().is_ok() {
        let report = validate_style_pack(&candidate_dir);
        validation_errors = report.errors().cloned().collect();
        if !report.is_valid() {
            eprintln!(
                "[sanctuary-style] 主题包 '{}' 校验存在 {} 个阻断性错误，已拒绝加载并回退至内置默认主题:\n{}",
                pack_name,
                validation_errors.len(),
                report.format_text()
            );
            (None, StylePackManifest::default())
        } else {
            match report.manifest {
                Some(m) => (Some(candidate_dir), m),
                None => (None, StylePackManifest::default()),
            }
        }
    } else {
        (None, StylePackManifest::default())
    };

    match assemble_style_pack(pack_dir.clone(), manifest, validation_errors.clone()) {
        Ok(pack) => pack,
        Err(size_err) => {
            eprintln!(
                "[sanctuary-style] 主题包 '{}' 拼装超限，已拒绝加载并回退至内置默认主题: {}",
                pack_name, size_err.message
            );
            validation_errors.push(size_err);
            assemble_style_pack(None, StylePackManifest::default(), validation_errors)
                .expect("embedded default style pack must always stay within bundle limits")
        }
    }
}

pub(crate) fn has_hidden_segment(rel: &str) -> bool {
    Path::new(rel).components().any(
        |comp| matches!(comp, Component::Normal(seg) if seg.to_string_lossy().starts_with('.')),
    )
}

/// 安全解析样式包内允许对外分发的静态资源文件绝对路径（支持 `backgrounds/` 与 `assets/`）。
///
/// - `backgrounds/`：仅允许常见图片格式（`jpg/jpeg/png/webp/avif/gif/svg`）；
/// - `assets/`：允许图片、图标与 Web 字体（在图片基础上额外允许 `ico/woff2/woff/ttf/otf`）；
/// - 严格拒绝路径遍历（`..`）、绝对路径、隐藏路径段（`.` 开头）及脚本/清单文件（`.js`/`.json` 等）。
pub fn resolve_style_asset(pack_dir: &Path, rel_path: &str) -> Option<PathBuf> {
    let rel = rel_path.trim().trim_start_matches('/');
    if !is_safe_relative_asset_path(rel) || has_hidden_segment(rel) {
        return None;
    }
    let ext = Path::new(rel)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())?;
    let allowed = if rel.starts_with("backgrounds/") {
        matches!(
            ext.as_str(),
            "jpg" | "jpeg" | "png" | "webp" | "avif" | "gif" | "svg"
        )
    } else if rel.starts_with("assets/") {
        matches!(
            ext.as_str(),
            "jpg"
                | "jpeg"
                | "png"
                | "webp"
                | "avif"
                | "gif"
                | "svg"
                | "ico"
                | "woff2"
                | "woff"
                | "ttf"
                | "otf"
        )
    } else {
        false
    };
    if !allowed {
        return None;
    }
    let canon_pack = pack_dir.canonicalize().ok()?;
    let candidate = pack_dir.join(rel);
    let canon_candidate = candidate.canonicalize().ok()?;
    if canon_candidate.starts_with(&canon_pack) && canon_candidate.is_file() {
        Some(canon_candidate)
    } else {
        None
    }
}

/// 使用平台原生无竞争窗口文件描述符/句柄机制，在 `pack_dir` 内安全打开相对路径 `rel` 对应的常规文件：
/// - **Linux**：优先使用 `openat2(RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS)` 原子解析并打开，
///   若旧内核或 seccomp 返回 `ENOSYS`/`EPERM` 则回退到逐级 `openat(O_DIRECTORY | O_NOFOLLOW)`；
/// - **其他 Unix（macOS / BSD 等）**：基于目录文件描述符逐级 `openat(O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)`，
///   叶子节点使用 `O_RDONLY | O_NOFOLLOW | O_CLOEXEC | O_NONBLOCK` 打开并通过 `fstat` 确认常规文件；
/// - **Windows**：打开 `pack_dir` 句柄并校验中间目录非重解析点，叶子节点以 `FILE_FLAG_OPEN_REPARSE_POINT` 打开句柄，
///   直接对已打开句柄检查 `FILE_ATTRIBUTE_REPARSE_POINT` 并调用 `GetFinalPathNameByHandleW` 与目录句柄规范路径逐段比对。
pub(crate) fn open_file_within_pack_dir(
    pack_dir: &Path,
    rel: &str,
) -> Option<(std::fs::File, PathBuf)> {
    let mut segments: Vec<&str> = Vec::new();
    for comp in Path::new(rel).components() {
        match comp {
            Component::Normal(seg) => segments.push(seg.to_str()?),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if segments.is_empty() {
        return None;
    }
    // 拒绝 pack_dir 自身为符号链接或非目录，加固根目录句柄建立过程。
    let pack_meta = pack_dir.symlink_metadata().ok()?;
    if !pack_meta.is_dir() || pack_meta.file_type().is_symlink() {
        return None;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
        if (pack_meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return None;
        }
    }
    let canon_pack = pack_dir.canonicalize().ok()?;

    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        use std::os::unix::ffi::OsStrExt;

        let pack_cstr = CString::new(canon_pack.as_os_str().as_bytes()).ok()?;
        let root_raw = unsafe {
            libc::open(
                pack_cstr.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
            )
        };
        if root_raw < 0 {
            return None;
        }
        let root_fd = unsafe { OwnedFd::from_raw_fd(root_raw) };
        let mut root_stat: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstat(root_fd.as_raw_fd(), &mut root_stat) } != 0
            || (root_stat.st_mode & libc::S_IFMT) != libc::S_IFDIR
        {
            return None;
        }

        #[cfg(target_os = "linux")]
        {
            #[repr(C)]
            struct OpenHow {
                flags: u64,
                mode: u64,
                resolve: u64,
            }
            const RESOLVE_NO_SYMLINKS: u64 = 0x04;
            const RESOLVE_BENEATH: u64 = 0x08;

            let joined = segments.join("/");
            let rel_cstr = CString::new(joined.as_bytes()).ok()?;
            let how = OpenHow {
                flags: (libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK)
                    as u32 as u64,
                mode: 0,
                resolve: RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS,
            };
            let res = unsafe {
                libc::syscall(
                    libc::SYS_openat2,
                    root_fd.as_raw_fd(),
                    rel_cstr.as_ptr(),
                    &how as *const OpenHow,
                    std::mem::size_of::<OpenHow>(),
                )
            };
            if res >= 0 {
                let file = unsafe { std::fs::File::from_raw_fd(res as libc::c_int) };
                let meta = file.metadata().ok()?;
                if !meta.is_file() {
                    return None;
                }
                let mut out_path = canon_pack;
                for seg in &segments {
                    out_path.push(seg);
                }
                return Some((file, out_path));
            }
            let errno = std::io::Error::last_os_error().raw_os_error();
            if !matches!(errno, Some(libc::ENOSYS) | Some(libc::EPERM)) {
                return None;
            }
        }

        let mut cur_dir = root_fd;
        for seg in &segments[..segments.len() - 1] {
            let seg_cstr = CString::new(seg.as_bytes()).ok()?;
            let next_raw = unsafe {
                libc::openat(
                    cur_dir.as_raw_fd(),
                    seg_cstr.as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                )
            };
            if next_raw < 0 {
                return None;
            }
            cur_dir = unsafe { OwnedFd::from_raw_fd(next_raw) };
        }

        let leaf = segments[segments.len() - 1];
        let leaf_cstr = CString::new(leaf.as_bytes()).ok()?;
        let file_raw = unsafe {
            libc::openat(
                cur_dir.as_raw_fd(),
                leaf_cstr.as_ptr(),
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
            )
        };
        if file_raw < 0 {
            return None;
        }
        let file = unsafe { std::fs::File::from_raw_fd(file_raw) };
        let meta = file.metadata().ok()?;
        if !meta.is_file() {
            return None;
        }
        let mut out_path = canon_pack;
        for seg in &segments {
            out_path.push(seg);
        }
        Some((file, out_path))
    }

    #[cfg(windows)]
    {
        use std::ffi::OsString;
        use std::os::windows::ffi::OsStringExt;
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        use std::os::windows::io::AsRawHandle;

        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetFinalPathNameByHandleW(
                hFile: *mut core::ffi::c_void,
                lpszFilePath: *mut u16,
                cchFilePath: u32,
                dwFlags: u32,
            ) -> u32;
        }

        fn final_path_by_handle(file: &std::fs::File) -> Option<PathBuf> {
            const FILE_NAME_NORMALIZED: u32 = 0x0;
            const VOLUME_NAME_DOS: u32 = 0x0;
            let handle = file.as_raw_handle();
            let flags = FILE_NAME_NORMALIZED | VOLUME_NAME_DOS;
            let required =
                unsafe { GetFinalPathNameByHandleW(handle, std::ptr::null_mut(), 0, flags) };
            if required == 0 {
                return None;
            }
            let mut buf = vec![0u16; required as usize];
            let written = unsafe {
                GetFinalPathNameByHandleW(handle, buf.as_mut_ptr(), buf.len() as u32, flags)
            };
            if written == 0 || written as usize >= buf.len() {
                return None;
            }
            buf.truncate(written as usize);
            Some(PathBuf::from(OsString::from_wide(&buf)))
        }

        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
        const FILE_SHARE_ALL: u32 = 0x0000_0001 | 0x0000_0002 | 0x0000_0004;

        // 先以不跟随重解析点方式打开 pack_dir 自身句柄，并验证句柄确为非重解析点目录。
        let root_handle = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_ALL)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&canon_pack)
            .ok()?;
        let root_meta = root_handle.metadata().ok()?;
        if !root_meta.is_dir() || (root_meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
        {
            return None;
        }
        let root_final = final_path_by_handle(&root_handle)?;

        let mut cur = canon_pack.clone();
        for seg in &segments[..segments.len() - 1] {
            cur.push(seg);
            let dir_meta = std::fs::symlink_metadata(&cur).ok()?;
            if !dir_meta.is_dir()
                || (dir_meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
            {
                return None;
            }
        }
        cur.push(segments[segments.len() - 1]);
        let file = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_ALL)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&cur)
            .ok()?;
        let handle_meta = file.metadata().ok()?;
        if !handle_meta.is_file()
            || (handle_meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
        {
            return None;
        }
        // 直接对已打开的文件句柄调用 GetFinalPathNameByHandleW，消除父目录竞态替换窗口。
        let file_final = final_path_by_handle(&file)?;
        let rel_from_root = file_final.strip_prefix(&root_final).ok()?;
        let actual_segs: Vec<String> = rel_from_root
            .components()
            .filter_map(|c| match c {
                Component::Normal(s) => s.to_str().map(|v| v.to_ascii_lowercase()),
                _ => None,
            })
            .collect();
        if actual_segs.len() != segments.len()
            || !actual_segs
                .iter()
                .zip(segments.iter())
                .all(|(a, b)| a == &b.to_ascii_lowercase())
        {
            return None;
        }
        Some((file, file_final))
    }

    #[cfg(not(any(unix, windows)))]
    {
        let mut cur = canon_pack.clone();
        for seg in &segments {
            cur.push(seg);
        }
        let canon_target = cur.canonicalize().ok()?;
        if !canon_target.starts_with(&canon_pack) {
            return None;
        }
        let file = std::fs::File::open(&canon_target).ok()?;
        if !file.metadata().ok()?.is_file() {
            return None;
        }
        Some((file, canon_target))
    }
}

/// 校验并直接打开样式包内允许对外分发的静态资源文件句柄，消除路径校验与读取间的 TOCTOU 竞争窗口。
pub fn open_style_asset(pack_dir: &Path, rel_path: &str) -> Option<(std::fs::File, PathBuf)> {
    let rel = rel_path.trim().trim_start_matches('/');
    if !is_safe_relative_asset_path(rel) || has_hidden_segment(rel) {
        return None;
    }
    let ext = Path::new(rel)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())?;
    let allowed = if rel.starts_with("backgrounds/") {
        matches!(
            ext.as_str(),
            "jpg" | "jpeg" | "png" | "webp" | "avif" | "gif" | "svg"
        )
    } else if rel.starts_with("assets/") {
        matches!(
            ext.as_str(),
            "jpg"
                | "jpeg"
                | "png"
                | "webp"
                | "avif"
                | "gif"
                | "svg"
                | "ico"
                | "woff2"
                | "woff"
                | "ttf"
                | "otf"
        )
    } else {
        false
    };
    if !allowed {
        return None;
    }
    open_file_within_pack_dir(pack_dir, rel)
}

/// 安全解析样式包 `backgrounds/` 下的图片文件绝对路径（向后兼容入口）。
pub fn resolve_background_file(pack_dir: &Path, rel_path: &str) -> Option<PathBuf> {
    let rel = rel_path.trim().trim_start_matches('/');
    if !rel.starts_with("backgrounds/") {
        return None;
    }
    resolve_style_asset(pack_dir, rel)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_temp_dir(prefix: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        std::env::temp_dir().join(format!("{}-{}-{}", prefix, std::process::id(), nanos))
    }

    #[test]
    fn default_manifest_parses_material_design_3() {
        let m = StylePackManifest::default();
        assert_eq!(m.name, "Material-Design-3");
        assert!(m.background.enable_canvas_effect);
        assert!(m.effects.enable_custom_cursor);
        assert!(m.motion.enabled);
        assert!((m.motion.duration_scale - 1.0).abs() < f32::EPSILON);
        assert!(!m.accessibility.high_contrast);
        assert!(m.accessibility.respect_reduced_motion);
        assert!(m.tokens.is_empty());
        assert_eq!(m.styles.len(), 5);
        assert_eq!(m.scripts.len(), 4);
    }

    #[test]
    fn background_override_css_handles_image_and_disabled_canvas() {
        let bg = StyleBackgroundConfig {
            image_light: "backgrounds/day.webp".to_string(),
            image_dark: "night.webp".to_string(),
            opacity: 0.9,
            blur_px: 4.0,
            enable_canvas_effect: false,
            ..StyleBackgroundConfig::default()
        };
        let css = build_background_override_css(&bg);
        assert!(css.contains("/style-assets/backgrounds/day.webp"));
        assert!(css.contains("/style-assets/backgrounds/night.webp"));
        assert!(css.contains("#bgTrianglesCanvas{display:none !important;}"));
    }

    #[test]
    fn theme_override_css_applies_motion_accessibility_and_sanitized_tokens() {
        let mut m = StylePackManifest::default();
        m.motion.enabled = false;
        m.motion.duration_scale = 2.0;
        m.motion.easing = "ease-in-out".to_string();
        m.accessibility.high_contrast = true;
        m.tokens
            .insert("--sc-nav-height".to_string(), "60px".to_string());
        m.tokens.insert("bad-name".to_string(), "10px".to_string());
        m.tokens.insert(
            "--sc-evil".to_string(),
            "red; } body { display:none".to_string(),
        );

        let css = build_theme_override_css(&m);
        assert!(css.contains("--sc-motion-fast:0.300s;"));
        assert!(css.contains("--sc-motion-ease:ease-in-out;"));
        assert!(css.contains("--sc-nav-height:60px;"));
        assert!(!css.contains("bad-name"));
        assert!(!css.contains("--sc-evil"));
        assert!(css.contains("animation-duration:0.01ms !important"));
        assert!(css.contains("outline:2px solid var(--md-sys-color-primary) !important"));
    }

    #[test]
    fn rejects_traversal_in_relative_paths() {
        assert!(is_safe_relative_asset_path("backgrounds/hero.webp"));
        assert!(!is_safe_relative_asset_path("../setting.json"));
        assert!(!is_safe_relative_asset_path("/etc/passwd"));
        assert_eq!(
            normalize_style_pack_dir_name("Material-Design-3"),
            "Material-Design-3.style"
        );
        assert_eq!(
            normalize_style_pack_dir_name("Material-Design-3.style"),
            "Material-Design-3.style"
        );
    }

    #[test]
    fn load_style_pack_falls_back_to_embedded_assets() {
        let pack = load_style_pack(Path::new("/nonexistent-sanctuary-dir"), DEFAULT_STYLE_PACK);
        let (css_hash, css_body) = pack.css_asset();
        let (js_hash, js_body) = pack.js_asset();
        assert_eq!(css_hash.len(), 32);
        assert_eq!(js_hash.len(), 32);
        assert!(!css_body.is_empty());
        assert!(!js_body.is_empty());
        assert!(pack.pack_dir().is_none());
    }

    #[test]
    fn resolve_style_asset_allows_backgrounds_and_assets_and_blocks_unsafe_files() {
        let dir = unique_temp_dir("sanctuary-style-resolve");
        std::fs::create_dir_all(dir.join("backgrounds")).unwrap();
        std::fs::create_dir_all(dir.join("assets/icons")).unwrap();
        std::fs::create_dir_all(dir.join("assets/fonts")).unwrap();
        std::fs::create_dir_all(dir.join("assets/.hidden")).unwrap();
        std::fs::create_dir_all(dir.join("scripts")).unwrap();

        std::fs::write(dir.join("backgrounds/day.webp"), b"img").unwrap();
        std::fs::write(dir.join("assets/icons/logo.svg"), b"<svg/>").unwrap();
        std::fs::write(dir.join("assets/icons/favicon.ico"), b"ico").unwrap();
        std::fs::write(dir.join("assets/fonts/inter.woff2"), b"font").unwrap();
        std::fs::write(dir.join("assets/.hidden/secret.png"), b"png").unwrap();
        std::fs::write(dir.join("assets/evil.js"), b"alert(1)").unwrap();
        std::fs::write(dir.join("manifest.json"), b"{}").unwrap();
        std::fs::write(dir.join("scripts/core.js"), b"").unwrap();

        assert!(resolve_style_asset(&dir, "backgrounds/day.webp").is_some());
        assert!(resolve_background_file(&dir, "backgrounds/day.webp").is_some());
        assert!(resolve_style_asset(&dir, "assets/icons/logo.svg").is_some());
        assert!(resolve_style_asset(&dir, "assets/icons/favicon.ico").is_some());
        assert!(resolve_style_asset(&dir, "assets/fonts/inter.woff2").is_some());

        // `resolve_background_file` remains strictly scoped to `backgrounds/`
        assert!(resolve_background_file(&dir, "assets/icons/logo.svg").is_none());

        // Unsafe / disallowed paths must be rejected
        assert!(resolve_style_asset(&dir, "assets/.hidden/secret.png").is_none());
        assert!(resolve_style_asset(&dir, "assets/evil.js").is_none());
        assert!(resolve_style_asset(&dir, "manifest.json").is_none());
        assert!(resolve_style_asset(&dir, "scripts/core.js").is_none());
        assert!(resolve_style_asset(&dir, "../manifest.json").is_none());
        assert!(resolve_style_asset(&dir, "assets/../manifest.json").is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn scaffold_minimal_pack_validates_with_zero_errors() {
        let root = unique_temp_dir("sanctuary-style-scaffold");
        let pack_dir = root.join("Ocean-Breeze.style");
        let created = scaffold_minimal_style_pack(&pack_dir, "Ocean-Breeze").unwrap();
        assert_eq!(created.len(), 4);

        let report = validate_style_pack(&pack_dir);
        assert!(
            report.is_valid(),
            "scaffolded pack should have 0 errors:\n{}",
            report.format_text()
        );
        // Built-in fallback assets trigger informational warnings only, never errors
        assert!(
            report
                .warnings()
                .any(|w| w.code == "EMBEDDED_FALLBACK_USED")
        );

        // Refuses to overwrite existing manifest.json
        assert!(scaffold_minimal_style_pack(&pack_dir, "Ocean-Breeze").is_err());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn validate_style_pack_catches_missing_files_unsafe_tokens_and_bad_assets() {
        let dir = unique_temp_dir("sanctuary-style-invalid");
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        std::fs::write(dir.join("assets/script.js"), b"console.log(1)").unwrap();
        std::fs::write(
            dir.join("manifest.json"),
            r#"{
  "name": "Broken-Theme",
  "version": "1.0.0",
  "styles": ["styles/missing.css", "../escape.css"],
  "scripts": [],
  "background": { "image_light": "backgrounds/nope.webp" },
  "tokens": { "no_dashes": "10px", "--sc-ok": "12px; } body{}" }
}"#,
        )
        .unwrap();

        let report = validate_style_pack(&dir);
        assert!(!report.is_valid());
        let err_codes: Vec<&str> = report.errors().map(|e| e.code).collect();
        assert!(err_codes.contains(&"MISSING_ASSET_FILE"));
        assert!(err_codes.contains(&"UNSAFE_PATH"));
        assert!(err_codes.contains(&"MISSING_OR_DISALLOWED_BACKGROUND"));
        assert!(err_codes.contains(&"INVALID_TOKEN_NAME"));
        assert!(err_codes.contains(&"UNSAFE_TOKEN_VALUE"));
        assert!(
            report
                .warnings()
                .any(|w| w.code == "DISALLOWED_STATIC_ASSET")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn validate_builtin_material_design_3_pack_has_zero_errors() {
        let builtin =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../styles/Material-Design-3.style");
        let report = validate_style_pack(&builtin);
        assert!(
            report.is_valid(),
            "Material-Design-3.style should validate cleanly:\n{}",
            report.format_text()
        );
        assert_eq!(report.warnings().count(), 0);
    }

    #[test]
    fn rejects_symlink_escape() {
        let root = unique_temp_dir("sanctuary-style-symlink");
        let pack_dir = root.join("styles/My-Theme.style");
        std::fs::create_dir_all(pack_dir.join("assets")).unwrap();
        std::fs::create_dir_all(pack_dir.join("styles")).unwrap();
        let outside_img = root.join("secret.png");
        let outside_css = root.join("secret.css");
        std::fs::write(&outside_img, b"TOP-SECRET-IMAGE").unwrap();
        std::fs::write(&outside_css, b"body{content:'LEAKED'}").unwrap();
        std::fs::write(
            pack_dir.join("manifest.json"),
            r#"{"name":"My-Theme","styles":["styles/escaped.css"],"scripts":[]}"#,
        )
        .unwrap();

        let link_img = pack_dir.join("assets/leaked.png");
        let link_css = pack_dir.join("styles/escaped.css");

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside_img, &link_img).unwrap();
            std::os::unix::fs::symlink(&outside_css, &link_css).unwrap();
        }
        #[cfg(windows)]
        {
            if std::os::windows::fs::symlink_file(&outside_img, &link_img).is_err()
                || std::os::windows::fs::symlink_file(&outside_css, &link_css).is_err()
            {
                let _ = std::fs::remove_dir_all(&root);
                return;
            }
        }

        assert!(resolve_style_asset(&pack_dir, "assets/leaked.png").is_none());
        assert!(open_style_asset(&pack_dir, "assets/leaked.png").is_none());

        let loaded = load_style_pack(&root, "My-Theme");
        assert!(!loaded.css_asset().1.contains("LEAKED"));

        let report = validate_style_pack(&pack_dir);
        assert!(report.errors().any(|e| e.code == "SYMLINK_ESCAPE"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_background_css_injection() {
        let bg = StyleBackgroundConfig {
            image_light: "backgrounds/day.webp".to_string(),
            size: "cover; } body { display: none; /*".to_string(),
            position: "center; background: url(javascript:alert(1))".to_string(),
            overlay_scrim_light: "rgba(0,0,0,0.5); } body { color: red".to_string(),
            overlay_scrim_dark: "url(https://evil.example/x.png)".to_string(),
            ..StyleBackgroundConfig::default()
        };
        let css = build_background_override_css(&bg);
        assert!(css.contains("--sanctuary-bg-size:cover;"));
        assert!(css.contains("--sanctuary-bg-position:center center;"));
        assert!(!css.contains("display: none"));
        assert!(!css.contains("javascript:"));
        assert!(!css.contains("--sanctuary-bg-scrim-light"));
        assert!(!css.contains("--sanctuary-bg-scrim-dark"));

        let dir = unique_temp_dir("sanctuary-style-bg-inj");
        std::fs::create_dir_all(dir.join("backgrounds")).unwrap();
        std::fs::write(dir.join("backgrounds/day.webp"), b"img").unwrap();
        std::fs::write(
            dir.join("manifest.json"),
            r#"{
  "name": "Bg-Inj",
  "version": "1.0.0",
  "styles": [],
  "scripts": [],
  "background": {
    "image_light": "backgrounds/day.webp",
    "size": "cover; } body { display: none; /*",
    "position": "10px; }",
    "overlay_scrim_light": "red; } body {}",
    "overlay_scrim_dark": "url(evil.png)"
  }
}"#,
        )
        .unwrap();
        let report = validate_style_pack(&dir);
        assert!(!report.is_valid());
        let codes: Vec<&str> = report.errors().map(|e| e.code).collect();
        assert!(codes.contains(&"UNSAFE_BACKGROUND_SIZE"));
        assert!(codes.contains(&"UNSAFE_BACKGROUND_POSITION"));
        assert!(codes.contains(&"UNSAFE_BACKGROUND_SCRIM"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_wrong_asset_extension() {
        let root = unique_temp_dir("sanctuary-style-bad-ext");
        let pack_dir = root.join("styles/Bad-Ext.style");
        std::fs::create_dir_all(pack_dir.join("assets")).unwrap();
        std::fs::create_dir_all(pack_dir.join("styles")).unwrap();
        std::fs::create_dir_all(pack_dir.join("scripts")).unwrap();
        std::fs::write(pack_dir.join("assets/something.svg"), b"SVG_LEAK_MARKER").unwrap();
        std::fs::write(pack_dir.join("styles/not_css.txt"), b"TXT_LEAK_MARKER").unwrap();
        std::fs::write(pack_dir.join("scripts/not_js.json"), b"JSON_LEAK_MARKER").unwrap();
        std::fs::write(
            pack_dir.join("manifest.json"),
            r#"{
  "name": "Bad-Ext",
  "version": "1.0.0",
  "styles": ["assets/something.svg", "styles/not_css.txt"],
  "scripts": ["scripts/not_js.json"]
}"#,
        )
        .unwrap();

        let report = validate_style_pack(&pack_dir);
        assert!(!report.is_valid());
        let err_codes: Vec<&str> = report.errors().map(|e| e.code).collect();
        assert!(err_codes.contains(&"DISALLOWED_ASSET_DIR"));
        assert!(err_codes.contains(&"UNEXPECTED_EXTENSION"));

        let loaded = load_style_pack(&root, "Bad-Ext");
        assert!(!loaded.css_asset().1.contains("SVG_LEAK_MARKER"));
        assert!(!loaded.css_asset().1.contains("TXT_LEAK_MARKER"));
        assert!(!loaded.js_asset().1.contains("JSON_LEAK_MARKER"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_hidden_runtime_asset() {
        let root = unique_temp_dir("sanctuary-style-hidden");
        let pack_dir = root.join("styles/Hidden-Pack.style");
        std::fs::create_dir_all(pack_dir.join("styles/.hidden")).unwrap();
        std::fs::create_dir_all(pack_dir.join("scripts")).unwrap();
        std::fs::write(
            pack_dir.join("styles/.hidden/secret.css"),
            b"body{content:'HIDDEN_CSS'}",
        )
        .unwrap();
        std::fs::write(
            pack_dir.join("scripts/.secret.js"),
            b"window.__HIDDEN_JS__=1;",
        )
        .unwrap();
        std::fs::write(
            pack_dir.join("manifest.json"),
            r#"{
  "name": "Hidden-Pack",
  "version": "1.0.0",
  "styles": ["styles/.hidden/secret.css"],
  "scripts": ["scripts/.secret.js"]
}"#,
        )
        .unwrap();

        let loaded = load_style_pack(&root, "Hidden-Pack");
        assert!(!loaded.css_asset().1.contains("HIDDEN_CSS"));
        assert!(!loaded.js_asset().1.contains("__HIDDEN_JS__"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn etag_changes_when_bundle_changes() {
        let root = unique_temp_dir("sanctuary-style-etag");
        let pack_dir = root.join("styles/Hash-Pack.style");
        std::fs::create_dir_all(pack_dir.join("styles")).unwrap();
        std::fs::create_dir_all(pack_dir.join("scripts")).unwrap();
        std::fs::write(pack_dir.join("styles/custom.css"), b"body{color:red}").unwrap();
        std::fs::write(pack_dir.join("scripts/custom.js"), b"window.__V=1;").unwrap();
        std::fs::write(
            pack_dir.join("manifest.json"),
            r#"{"name":"Hash-Pack","version":"1.0.0","styles":["styles/custom.css"],"scripts":["scripts/custom.js"]}"#, 
        )
        .unwrap();

        let first = load_style_pack(&root, "Hash-Pack");
        let first_css_hash = first.css_asset().0.to_string();
        let first_js_hash = first.js_asset().0.to_string();
        assert_eq!(first_css_hash.len(), 32);
        assert_eq!(first_js_hash.len(), 32);

        std::fs::write(pack_dir.join("styles/custom.css"), b"body{color:blue}").unwrap();
        std::fs::write(pack_dir.join("scripts/custom.js"), b"window.__V=2;").unwrap();

        let second = load_style_pack(&root, "Hash-Pack");
        assert_ne!(first_css_hash, second.css_asset().0);
        assert_ne!(first_js_hash, second.js_asset().0);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn invalid_runtime_pack_reports_errors() {
        let root = unique_temp_dir("sanctuary-style-runtime-err");
        let pack_dir = root.join("styles/Broken-Runtime.style");
        std::fs::create_dir_all(pack_dir.join("styles")).unwrap();
        std::fs::write(
            pack_dir.join("manifest.json"),
            r#"{
  "name": "Broken-Runtime",
  "version": "1.0.0",
  "styles": ["styles/nonexistent.css", "../escape.css"],
  "scripts": ["assets/evil.js"],
  "background": { "overlay_scrim_light": "notarealcolor" }
}"#,
        )
        .unwrap();

        let loaded = load_style_pack(&root, "Broken-Runtime");
        let err_codes: Vec<&str> = loaded.validation_errors().iter().map(|e| e.code).collect();
        assert!(
            !err_codes.is_empty(),
            "load_style_pack must run validate_style_pack and expose validation_errors"
        );
        assert!(err_codes.contains(&"MISSING_ASSET_FILE"));
        assert!(err_codes.contains(&"UNSAFE_PATH"));
        assert!(err_codes.contains(&"DISALLOWED_ASSET_DIR"));
        assert!(err_codes.contains(&"UNSAFE_BACKGROUND_SCRIM"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn strict_css_named_color_whitelist() {
        assert!(CSS_NAMED_COLORS.windows(2).all(|w| w[0] < w[1]));
        assert!(is_safe_css_color("rebeccapurple"));
        assert!(is_safe_css_color("CornflowerBlue"));
        assert!(is_safe_css_color("transparent"));
        assert!(is_safe_css_color("currentColor"));
        assert!(is_safe_css_color("#ff00aa"));
        assert!(is_safe_css_color("rgba(12, 13, 18, 0.45)"));
        assert!(is_safe_css_color("oklch(0.7 0.12 240 / 0.5)"));
        assert!(!is_safe_css_color("notacolor"));
        assert!(!is_safe_css_color("foobarbaz"));
        assert!(!is_safe_css_color("expression"));
    }

    #[test]
    fn open_style_asset_rejects_symlink_dir_and_reads_valid_file() {
        let root = unique_temp_dir("sanctuary-style-dirfd");
        let pack_dir = root.join("styles/Safe-Pack.style");
        let outside_dir = root.join("outside");
        std::fs::create_dir_all(pack_dir.join("assets/icons")).unwrap();
        std::fs::create_dir_all(&outside_dir).unwrap();
        std::fs::write(pack_dir.join("assets/icons/ok.png"), b"PNG_OK").unwrap();
        std::fs::write(outside_dir.join("secret.png"), b"SECRET").unwrap();

        let linked_dir = pack_dir.join("assets/linked");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside_dir, &linked_dir).unwrap();
        #[cfg(windows)]
        if std::os::windows::fs::symlink_dir(&outside_dir, &linked_dir).is_err() {
            let _ = std::fs::remove_dir_all(&root);
            return;
        }

        // 合法嵌套文件可通过 dirfd/openat2 句柄打开并读取
        let (mut file, resolved) = open_style_asset(&pack_dir, "assets/icons/ok.png")
            .expect("valid nested asset should open");
        assert!(resolved.ends_with("assets/icons/ok.png"));
        let mut buf = Vec::new();
        std::io::Read::read_to_end(&mut file, &mut buf).unwrap();
        assert_eq!(buf, b"PNG_OK");

        // 中间目录符号链接必须被原子拦截
        assert!(open_style_asset(&pack_dir, "assets/linked/secret.png").is_none());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn read_pack_text_uses_safe_handle_and_rejects_symlink_dirs() {
        let root = unique_temp_dir("sanctuary-style-text-handle");
        let pack_dir = root.join("styles/Text-Safe.style");
        let outside_dir = root.join("outside-css");
        std::fs::create_dir_all(pack_dir.join("styles")).unwrap();
        std::fs::create_dir_all(pack_dir.join("scripts")).unwrap();
        std::fs::create_dir_all(&outside_dir).unwrap();

        std::fs::write(pack_dir.join("styles/local.css"), b"body{--ok-local:1}").unwrap();
        std::fs::write(outside_dir.join("evil.css"), b"body{--evil-dir:1}").unwrap();
        std::fs::write(outside_dir.join("evil.js"), b"window.__EVIL_DIR__=1;").unwrap();

        let linked_styles = pack_dir.join("styles/linked");
        let linked_scripts = pack_dir.join("scripts/linked");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside_dir, &linked_styles).unwrap();
            std::os::unix::fs::symlink(&outside_dir, &linked_scripts).unwrap();
        }
        #[cfg(windows)]
        {
            if std::os::windows::fs::symlink_dir(&outside_dir, &linked_styles).is_err()
                || std::os::windows::fs::symlink_dir(&outside_dir, &linked_scripts).is_err()
            {
                let _ = std::fs::remove_dir_all(&root);
                return;
            }
        }

        // 1. 合法本地文件可通过安全句柄读取
        let local_css = read_pack_text(Some(&pack_dir), "styles/local.css", "styles", ".css")
            .expect("valid local CSS should read via safe handle");
        assert!(local_css.contains("--ok-local:1"));
        // 2. 磁盘上干净缺失的内置文件允许回退内嵌默认样式
        assert!(read_pack_text(Some(&pack_dir), "styles/base.css", "styles", ".css").is_some());
        // 3. 通过目录符号链接逃逸的 CSS/JS 必须被直接拒绝
        assert!(
            read_pack_text(Some(&pack_dir), "styles/linked/evil.css", "styles", ".css").is_none()
        );
        assert!(
            read_pack_text(Some(&pack_dir), "scripts/linked/evil.js", "scripts", ".js").is_none()
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn load_style_pack_rejects_errors_and_allows_warnings_only() {
        let root = unique_temp_dir("sanctuary-style-error-policy");

        // 场景 A：包含阻断性 Error -> 拒绝整个主题包，回退至内置默认主题
        let broken_dir = root.join("styles/Error-Pack.style");
        std::fs::create_dir_all(broken_dir.join("styles")).unwrap();
        std::fs::write(
            broken_dir.join("styles/custom.css"),
            b"body{--should-not-load:1}",
        )
        .unwrap();
        std::fs::write(
            broken_dir.join("manifest.json"),
            r#"{
  "name": "Error-Pack",
  "version": "1.0.0",
  "styles": ["styles/custom.css", "styles/missing.css"],
  "scripts": []
}"#,
        )
        .unwrap();

        let rejected = load_style_pack(&root, "Error-Pack");
        assert!(
            rejected.pack_dir().is_none(),
            "pack with validation errors must fall back to embedded default"
        );
        assert!(!rejected.validation_errors().is_empty());
        assert!(!rejected.css_asset().1.contains("--should-not-load"));

        // 场景 B：仅存在 Warning（如回退内嵌默认文件）-> 允许正常加载磁盘主题包
        let warn_dir = root.join("styles/Warn-Only.style");
        std::fs::create_dir_all(warn_dir.join("styles")).unwrap();
        std::fs::write(
            warn_dir.join("styles/custom.css"),
            b"body{--warning-pack-ok:1}",
        )
        .unwrap();
        std::fs::write(
            warn_dir.join("manifest.json"),
            r#"{
  "name": "Warn-Only",
  "version": "1.0.0",
  "styles": ["styles/base.css", "styles/custom.css"],
  "scripts": ["scripts/core.js"]
}"#,
        )
        .unwrap();

        let report = validate_style_pack(&warn_dir);
        assert!(report.is_valid());
        assert!(
            report
                .warnings()
                .any(|w| w.code == "EMBEDDED_FALLBACK_USED")
        );

        let accepted = load_style_pack(&root, "Warn-Only");
        assert!(accepted.pack_dir().is_some());
        assert!(accepted.validation_errors().is_empty());
        assert!(accepted.css_asset().1.contains("--warning-pack-ok:1"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn open_style_asset_concurrent_parent_dir_swap_never_escapes() {
        use std::io::Read as _;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let root = unique_temp_dir("sanctuary-style-concurrent-swap");
        let pack_dir = root.join("styles/Race-Pack.style");
        let outside_dir = root.join("outside");
        let safe_sub = pack_dir.join("assets/sub");
        let backup_sub = pack_dir.join("assets/sub_backup");
        std::fs::create_dir_all(&safe_sub).unwrap();
        std::fs::create_dir_all(&outside_dir).unwrap();
        std::fs::write(safe_sub.join("target.png"), b"SAFE_INSIDE").unwrap();
        std::fs::write(outside_dir.join("target.png"), b"SECRET_OUTSIDE").unwrap();

        // 先探测当前运行环境是否允许创建目录符号链接（Windows 非管理员环境可能无权限）
        let probe_link = pack_dir.join("assets/probe_link");
        #[cfg(unix)]
        let can_symlink_dir = std::os::unix::fs::symlink(&outside_dir, &probe_link).is_ok();
        #[cfg(windows)]
        let can_symlink_dir = std::os::windows::fs::symlink_dir(&outside_dir, &probe_link).is_ok();
        #[cfg(not(any(unix, windows)))]
        let can_symlink_dir = false;
        let _ = std::fs::remove_file(&probe_link);
        let _ = std::fs::remove_dir(&probe_link);
        if !can_symlink_dir {
            let _ = std::fs::remove_dir_all(&root);
            return;
        }

        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let safe_sub_bg = safe_sub.clone();
        let backup_sub_bg = backup_sub.clone();
        let outside_bg = outside_dir.clone();

        let swapper = std::thread::spawn(move || {
            while !stop_bg.load(Ordering::Relaxed) {
                if std::fs::rename(&safe_sub_bg, &backup_sub_bg).is_ok() {
                    #[cfg(unix)]
                    let _ = std::os::unix::fs::symlink(&outside_bg, &safe_sub_bg);
                    #[cfg(windows)]
                    let _ = std::os::windows::fs::symlink_dir(&outside_bg, &safe_sub_bg);
                    std::thread::yield_now();
                    #[cfg(unix)]
                    let _ = std::fs::remove_file(&safe_sub_bg);
                    #[cfg(windows)]
                    let _ = std::fs::remove_dir(&safe_sub_bg);
                    let _ = std::fs::rename(&backup_sub_bg, &safe_sub_bg);
                }
                std::thread::yield_now();
            }
        });

        for _ in 0..400 {
            if let Some((mut file, _)) = open_style_asset(&pack_dir, "assets/sub/target.png") {
                let mut buf = Vec::new();
                file.read_to_end(&mut buf).unwrap();
                assert_eq!(
                    buf, b"SAFE_INSIDE",
                    "concurrent parent-dir swap must never escape pack_dir"
                );
            }
        }

        stop.store(true, Ordering::Relaxed);
        let _ = swapper.join();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn manifest_rejects_symlink_and_oversized_file() {
        let root = unique_temp_dir("sanctuary-style-manifest-guard");

        // 1. manifest.json 为符号链接 -> 校验报错并回退内置主题
        let sym_pack = root.join("styles/Sym-Manifest.style");
        std::fs::create_dir_all(&sym_pack).unwrap();
        let outside_manifest = root.join("outside-manifest.json");
        std::fs::write(
            &outside_manifest,
            r#"{"name":"Sym-Manifest","version":"1.0.0","styles":[],"scripts":[]}"#,
        )
        .unwrap();
        let link_manifest = sym_pack.join("manifest.json");
        #[cfg(unix)]
        let sym_ok = std::os::unix::fs::symlink(&outside_manifest, &link_manifest).is_ok();
        #[cfg(windows)]
        let sym_ok = std::os::windows::fs::symlink_file(&outside_manifest, &link_manifest).is_ok();
        #[cfg(not(any(unix, windows)))]
        let sym_ok = false;
        if sym_ok {
            let report = validate_style_pack(&sym_pack);
            assert!(!report.is_valid());
            assert!(
                report
                    .errors()
                    .any(|e| e.code == "MANIFEST_UNSAFE_OR_UNREADABLE")
            );
            let loaded = load_style_pack(&root, "Sym-Manifest");
            assert!(loaded.pack_dir().is_none());
            assert!(
                loaded
                    .validation_errors()
                    .iter()
                    .any(|e| e.code == "MANIFEST_UNSAFE_OR_UNREADABLE")
            );
        }

        // 2. manifest.json 超出 MAX_MANIFEST_BYTES -> 校验报错并回退内置主题
        let huge_pack = root.join("styles/Huge-Manifest.style");
        std::fs::create_dir_all(&huge_pack).unwrap();
        let pad = "a".repeat((MAX_MANIFEST_BYTES + 128) as usize);
        let huge_json = format!(
            r#"{{"name":"Huge-Manifest","version":"1.0.0","description":"{}","styles":[],"scripts":[]}}"#,
            pad
        );
        std::fs::write(huge_pack.join("manifest.json"), huge_json).unwrap();
        let report = validate_style_pack(&huge_pack);
        assert!(!report.is_valid());
        assert!(report.errors().any(|e| e.code == "MANIFEST_TOO_LARGE"));
        let loaded = load_style_pack(&root, "Huge-Manifest");
        assert!(loaded.pack_dir().is_none());
        assert!(
            loaded
                .validation_errors()
                .iter()
                .any(|e| e.code == "MANIFEST_TOO_LARGE")
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_pack_exceeding_entry_count_and_total_bundle_limits() {
        let root = unique_temp_dir("sanctuary-style-bundle-limits");

        // 1. styles + scripts 条目总数超过 MAX_MANIFEST_ENTRIES
        let many_pack = root.join("styles/Many-Entries.style");
        std::fs::create_dir_all(many_pack.join("styles")).unwrap();
        let mut style_entries = Vec::new();
        for idx in 0..=MAX_MANIFEST_ENTRIES {
            let rel = format!("styles/s{idx}.css");
            std::fs::write(many_pack.join(&rel), b"body{}").unwrap();
            style_entries.push(format!("\"{rel}\""));
        }
        std::fs::write(
            many_pack.join("manifest.json"),
            format!(
                r#"{{"name":"Many-Entries","version":"1.0.0","styles":[{}],"scripts":[]}}"#,
                style_entries.join(",")
            ),
        )
        .unwrap();
        let report = validate_style_pack(&many_pack);
        assert!(!report.is_valid());
        assert!(
            report
                .errors()
                .any(|e| e.code == "TOO_MANY_MANIFEST_ENTRIES")
        );
        let loaded = load_style_pack(&root, "Many-Entries");
        assert!(loaded.pack_dir().is_none());

        // 2. 单文件均 <= 4 MiB，但拼装总大小超过 MAX_PACK_CSS_BYTES (8 MiB)
        let big_pack = root.join("styles/Big-Css.style");
        std::fs::create_dir_all(big_pack.join("styles")).unwrap();
        let chunk = format!("body{{content:'{}'}}", "x".repeat(3 * 1024 * 1024));
        for i in 0..3 {
            std::fs::write(big_pack.join(format!("styles/p{i}.css")), &chunk).unwrap();
        }
        std::fs::write(
            big_pack.join("manifest.json"),
            r#"{"name":"Big-Css","version":"1.0.0","styles":["styles/p0.css","styles/p1.css","styles/p2.css"],"scripts":[]}"#, 
        )
        .unwrap();
        let report = validate_style_pack(&big_pack);
        assert!(!report.is_valid());
        assert!(report.errors().any(|e| e.code == "PACK_CSS_TOO_LARGE"));
        let loaded = load_style_pack(&root, "Big-Css");
        assert!(loaded.pack_dir().is_none());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn open_style_asset_rejects_symlinked_pack_dir_root() {
        let root = unique_temp_dir("sanctuary-style-root-symlink");
        let real_pack = root.join("real.style");
        let linked_pack = root.join("linked.style");
        std::fs::create_dir_all(real_pack.join("assets")).unwrap();
        std::fs::write(real_pack.join("assets/ok.png"), b"PNG").unwrap();

        #[cfg(unix)]
        let ok = std::os::unix::fs::symlink(&real_pack, &linked_pack).is_ok();
        #[cfg(windows)]
        let ok = std::os::windows::fs::symlink_dir(&real_pack, &linked_pack).is_ok();
        #[cfg(not(any(unix, windows)))]
        let ok = false;
        if ok {
            assert!(open_style_asset(&real_pack, "assets/ok.png").is_some());
            assert!(open_style_asset(&linked_pack, "assets/ok.png").is_none());
        }

        let _ = std::fs::remove_dir_all(&root);
    }
}
