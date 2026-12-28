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

mod css;
mod fs_safe;
mod loader;
mod manifest;
pub mod minify;
pub mod scaffold;
pub mod validate;

pub use css::{
    build_background_override_css, build_theme_override_css, is_allowed_runtime_asset_path,
    is_safe_css_background_position, is_safe_css_background_size, is_safe_css_color,
    is_safe_css_token_name, is_safe_css_value, is_safe_relative_asset_path,
    normalize_style_pack_dir_name, style_pack_dir_in,
};
pub use fs_safe::{
    MAX_MANIFEST_BYTES, MAX_MANIFEST_ENTRIES, MAX_PACK_CSS_BYTES, MAX_PACK_JS_BYTES,
    MAX_PACK_TEXT_BYTES, open_style_asset, resolve_background_file, resolve_style_asset,
};
pub(crate) use fs_safe::{
    ManifestReadError, has_hidden_segment, is_cleanly_absent_on_disk, open_file_within_pack_dir,
    read_pack_manifest_safe,
};
pub use loader::{LoadedStylePack, load_style_pack};
pub(crate) use loader::{embedded_fallback_asset_len, is_embedded_fallback_asset};
pub use manifest::{
    DEFAULT_STYLE_PACK, RecommendedPlugin, STYLES_DIR, StyleAccessibilityConfig,
    StyleBackgroundConfig, StyleEffectsConfig, StyleMotionConfig, StylePackManifest,
    is_valid_uuidv7,
};
pub use scaffold::scaffold_minimal_style_pack;
pub use validate::{
    StylePackValidationReport, ValidationIssue, ValidationSeverity, validate_style_pack,
};

#[cfg(test)]
mod tests;
