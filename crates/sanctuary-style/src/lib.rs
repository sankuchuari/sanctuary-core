//! # 可迁移网页样式组件包（`.style`）与轻量安全压缩器（`sanctuary-style`）
//!
//! 独立于主服务运行时，方便社区开发者快速构建、校验与测试自定义 `.style` 主题包：
//! - **清单配置（`manifest.json`）**：声明样式包名称、版本、CSS/JS 加载顺序、背景图设置与动效开关；
//! - **背景图目录（`backgrounds/`）**：提供统一的静态背景图摆放位置，支持日/夜间双图、透明遮罩、
//!   高斯模糊，并可通过 `enable_canvas_effect` 选择「关闭动效仅用背景图」或「背景图叠加画布动效」；
//! - **编译期内嵌兜底**：自动回退至仓库内置的 `Material-Design-3.style`，保证独立分发二进制开箱即用；
//! - **轻量压缩器（[`minify`]）**：移除注释与多余空白，同时严格保护字符串、正则与模板字面量。

pub mod minify;

use serde::{Deserialize, Serialize};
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
fn default_styles_list() -> Vec<String> {
    vec![
        "styles/base.css".to_string(),
        "styles/background.css".to_string(),
        "styles/cards.css".to_string(),
        "styles/cursor.css".to_string(),
    ]
}
fn default_scripts_list() -> Vec<String> {
    vec![
        "scripts/core.js".to_string(),
        "scripts/background.js".to_string(),
        "scripts/cursor.js".to_string(),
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
const EMBEDDED_CORE_JS: &str =
    include_str!("../../../styles/Material-Design-3.style/scripts/core.js");
const EMBEDDED_BACKGROUND_JS: &str =
    include_str!("../../../styles/Material-Design-3.style/scripts/background.js");
const EMBEDDED_CURSOR_JS: &str =
    include_str!("../../../styles/Material-Design-3.style/scripts/cursor.js");

/// 已拼装并压缩完成的样式包资源缓存。
#[derive(Debug, Clone)]
pub struct LoadedStylePack {
    css_hash: String,
    css_body: String,
    js_hash: String,
    js_body: String,
    pack_dir: Option<PathBuf>,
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
}

fn fnv1a_hex8(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{:08x}", (h ^ (h >> 32)) as u32)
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

/// 将样式包名规范化为 `<name>.style` 目录名（兼容传入带或不带 `.style` 后缀的名称）。
pub fn normalize_style_pack_dir_name(name: &str) -> String {
    let trimmed = name.trim();
    let base = if trimmed.is_empty() {
        DEFAULT_STYLE_PACK
    } else {
        trimmed
    };
    let clean = base.trim_end_matches(".style");
    let safe = if is_safe_relative_asset_path(clean) && !clean.contains('/') && !clean.contains('\\')
    {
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
        let size = if bg.size.trim().is_empty() {
            "cover"
        } else {
            bg.size.trim()
        };
        let pos = if bg.position.trim().is_empty() {
            "center center"
        } else {
            bg.position.trim()
        };

        out.push_str(":root{");
        if has_light {
            out.push_str(&format!(
                "--sanctuary-bg-image-light:url('/style-assets/{}');",
                light_img.trim_start_matches("./")
            ));
        }
        if has_dark {
            out.push_str(&format!(
                "--sanctuary-bg-image-dark:url('/style-assets/{}');",
                dark_img.trim_start_matches("./")
            ));
        }
        out.push_str(&format!(
            "--sanctuary-bg-size:{};--sanctuary-bg-position:{};--sanctuary-bg-opacity:{:.3};--sanctuary-bg-blur:{:.1}px;--sanctuary-bg-scale:{:.3};",
            size, pos, opacity, blur, scale
        ));
        if !bg.overlay_scrim_light.trim().is_empty() {
            out.push_str(&format!(
                "--sanctuary-bg-scrim-light:{};",
                bg.overlay_scrim_light.trim()
            ));
        }
        if !bg.overlay_scrim_dark.trim().is_empty() {
            out.push_str(&format!(
                "--sanctuary-bg-scrim-dark:{};",
                bg.overlay_scrim_dark.trim()
            ));
        }
        out.push_str("}\n");
    }

    if !bg.enable_canvas_effect {
        out.push_str("#bgTrianglesCanvas{display:none !important;}\n");
    }

    out
}

fn read_pack_text(pack_dir: Option<&Path>, rel: &str) -> Option<String> {
    if !is_safe_relative_asset_path(rel) {
        return None;
    }
    if let Some(dir) = pack_dir {
        let full = dir.join(rel);
        if let Ok(text) = std::fs::read_to_string(&full) {
            return Some(text);
        }
    }
    match rel {
        "styles/base.css" => Some(EMBEDDED_BASE_CSS.to_string()),
        "styles/background.css" => Some(EMBEDDED_BACKGROUND_CSS.to_string()),
        "styles/cards.css" => Some(EMBEDDED_CARDS_CSS.to_string()),
        "styles/cursor.css" => Some(EMBEDDED_CURSOR_CSS.to_string()),
        "scripts/core.js" => Some(EMBEDDED_CORE_JS.to_string()),
        "scripts/background.js" => Some(EMBEDDED_BACKGROUND_JS.to_string()),
        "scripts/cursor.js" => Some(EMBEDDED_CURSOR_JS.to_string()),
        _ => None,
    }
}

/// 从指定运行根目录加载并拼装压缩样式包（若磁盘不存在则自动回退到编译期内嵌样式包）。
pub fn load_style_pack(base_dir: &Path, pack_name: &str) -> LoadedStylePack {
    let candidate_dir = style_pack_dir_in(base_dir, pack_name);
    let manifest_path = candidate_dir.join("manifest.json");
    let (pack_dir, manifest) = if manifest_path.is_file() {
        match std::fs::read_to_string(&manifest_path)
            .ok()
            .and_then(|raw| serde_json::from_str::<StylePackManifest>(&raw).ok())
        {
            Some(m) => (Some(candidate_dir), m),
            None => (None, StylePackManifest::default()),
        }
    } else {
        (None, StylePackManifest::default())
    };

    let mut raw_css = String::new();
    for rel in &manifest.styles {
        if !manifest.effects.enable_custom_cursor && rel.ends_with("cursor.css") {
            continue;
        }
        if let Some(chunk) = read_pack_text(pack_dir.as_deref(), rel) {
            raw_css.push_str(&chunk);
            raw_css.push('\n');
        }
    }
    raw_css.push_str(&build_background_override_css(&manifest.background));

    let mut raw_js = String::new();
    for rel in &manifest.scripts {
        if !manifest.background.enable_canvas_effect && rel.ends_with("background.js") {
            continue;
        }
        if !manifest.effects.enable_custom_cursor && rel.ends_with("cursor.js") {
            continue;
        }
        if let Some(chunk) = read_pack_text(pack_dir.as_deref(), rel) {
            raw_js.push_str(&chunk);
            raw_js.push('\n');
        }
    }

    let css_body = minify::minify_css(&raw_css);
    let css_hash = fnv1a_hex8(css_body.as_bytes());
    let js_body = minify::minify_js_safe(&raw_js);
    let js_hash = fnv1a_hex8(js_body.as_bytes());

    LoadedStylePack {
        css_hash,
        css_body,
        js_hash,
        js_body,
        pack_dir,
    }
}

fn has_hidden_segment(rel: &str) -> bool {
    Path::new(rel).components().any(|comp| {
        matches!(comp, Component::Normal(seg) if seg.to_string_lossy().starts_with('.'))
    })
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
    let candidate = pack_dir.join(rel);
    if candidate.is_file() {
        Some(candidate)
    } else {
        None
    }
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

    #[test]
    fn default_manifest_parses_material_design_3() {
        let m = StylePackManifest::default();
        assert_eq!(m.name, "Material-Design-3");
        assert!(m.background.enable_canvas_effect);
        assert!(m.effects.enable_custom_cursor);
        assert_eq!(m.styles.len(), 4);
        assert_eq!(m.scripts.len(), 3);
    }

    #[test]
    fn background_override_css_handles_image_and_disabled_canvas() {
        let bg = StyleBackgroundConfig {
            image_light: "backgrounds/day.webp".to_string(),
            image_dark: "backgrounds/night.webp".to_string(),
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
        assert_eq!(css_hash.len(), 8);
        assert_eq!(js_hash.len(), 8);
        assert!(!css_body.is_empty());
        assert!(!js_body.is_empty());
        assert!(pack.pack_dir().is_none());
    }

    #[test]
    fn resolve_style_asset_allows_backgrounds_and_assets_and_blocks_unsafe_files() {
        let unique = format!(
            "sanctuary-style-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let dir = std::env::temp_dir().join(unique);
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
}
