//! `.style` 内置兜底资源加载、拼装、压缩与 ETag 计算。

use crate::css::{build_theme_override_css, is_allowed_runtime_asset_path, style_pack_dir_in};
use crate::fs_safe::{
    MAX_PACK_CSS_BYTES, MAX_PACK_JS_BYTES, MAX_PACK_TEXT_BYTES, is_cleanly_absent_on_disk,
    open_file_within_pack_dir,
};
use crate::manifest::{StyleAccessibilityConfig, StyleMotionConfig, StylePackManifest};
use crate::minify;
use crate::validate::{ValidationIssue, ValidationSeverity, validate_style_pack};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub(crate) const EMBEDDED_MANIFEST_JSON: &str =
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
    manifest: StylePackManifest,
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

    /// 返回当前生效样式包的完整清单。
    pub fn manifest(&self) -> &StylePackManifest {
        &self.manifest
    }

    /// 返回当前生效样式包的动效配置。
    pub fn motion_config(&self) -> &StyleMotionConfig {
        &self.manifest.motion
    }

    /// 返回当前生效样式包的无障碍配置。
    pub fn accessibility_config(&self) -> &StyleAccessibilityConfig {
        &self.manifest.accessibility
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
pub(crate) fn read_pack_text(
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
        manifest,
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
