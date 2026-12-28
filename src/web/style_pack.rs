//! # 可迁移网页样式组件包（`.style`）运行期适配层
//!
//! 核心清单解析、安全路径校验、背景图 CSS 拼装与内嵌兜底逻辑由独立 workspace crate
//! [`sanctuary_style`] 提供；本模块仅负责将其绑定到 `sanctuary-core` 的运行目录与 `setting.json` 配置。

use std::{path::PathBuf, sync::OnceLock};

pub use sanctuary_style::{
    DEFAULT_STYLE_PACK, LoadedStylePack, RecommendedPlugin, STYLES_DIR, StyleAccessibilityConfig,
    StyleBackgroundConfig, StyleEffectsConfig, StyleMotionConfig, StylePackManifest,
    StylePackValidationReport, ValidationIssue, ValidationSeverity, build_background_override_css,
    build_theme_override_css, is_allowed_runtime_asset_path, is_safe_css_background_position,
    is_safe_css_background_size, is_safe_css_color, is_safe_css_token_name, is_safe_css_value,
    is_safe_relative_asset_path, is_valid_uuidv7, normalize_style_pack_dir_name, open_style_asset,
    resolve_style_asset, scaffold_minimal_style_pack, validate_style_pack,
};

/// 返回指定样式包在运行期磁盘上的目录路径（`<app_base_dir>/styles/<name>.style`）。
pub fn style_pack_dir_for(name: &str) -> PathBuf {
    sanctuary_style::style_pack_dir_in(&crate::core::config::app_base_dir(), name)
}

fn active_pack() -> &'static LoadedStylePack {
    static PACK: OnceLock<LoadedStylePack> = OnceLock::new();
    PACK.get_or_init(|| {
        let base_dir = crate::core::config::app_base_dir();
        let name = crate::core::config::style_pack();
        sanctuary_style::load_style_pack(&base_dir, &name)
    })
}

/// 返回当前激活样式组件包拼装压缩后的全站 CSS：`(内容哈希, CSS 正文)`。
pub fn active_css_asset() -> (&'static str, &'static str) {
    active_pack().css_asset()
}

/// 返回当前激活样式组件包拼装压缩后的全站 JS：`(内容哈希, JS 正文)`。
pub fn active_js_asset() -> (&'static str, &'static str) {
    active_pack().js_asset()
}

/// 返回当前激活样式组件包的全局动效配置。
pub fn active_motion_config() -> &'static StyleMotionConfig {
    active_pack().motion_config()
}

/// 返回当前激活样式组件包的无障碍配置。
pub fn active_accessibility_config() -> &'static StyleAccessibilityConfig {
    active_pack().accessibility_config()
}

/// 返回当前激活样式组件包的磁盘目录路径（若回退到内置主题则返回 `None`）。
pub fn active_pack_dir() -> Option<&'static std::path::Path> {
    active_pack().pack_dir()
}

/// 返回当前激活样式组件包的完整清单（含 `settings_schema` 与元数据）。
pub fn active_manifest() -> &'static StylePackManifest {
    active_pack().manifest()
}

/// 校验并直接打开 `/style-assets/*path` 对应的磁盘静态资源文件句柄，减少 TOCTOU 竞争窗口。
pub fn open_style_asset_file(rel_path: &str) -> Option<(std::fs::File, PathBuf)> {
    let pack_dir = active_pack()
        .pack_dir()
        .map(PathBuf::from)
        .unwrap_or_else(|| style_pack_dir_for(&crate::core::config::style_pack()));
    sanctuary_style::open_style_asset(&pack_dir, rel_path)
}

/// 安全解析 `/style-assets/*path` 对应的磁盘文件路径（支持当前样式包 `backgrounds/` 与 `assets/` 白名单资源）。
pub fn resolve_style_asset_file(rel_path: &str) -> Option<PathBuf> {
    let pack_dir = active_pack()
        .pack_dir()
        .map(PathBuf::from)
        .unwrap_or_else(|| style_pack_dir_for(&crate::core::config::style_pack()));
    sanctuary_style::resolve_style_asset(&pack_dir, rel_path)
}

/// 安全解析 `/style-assets/backgrounds/*` 对应的磁盘文件路径（向后兼容接口）。
pub fn resolve_style_background_file(rel_path: &str) -> Option<PathBuf> {
    let pack_dir = active_pack()
        .pack_dir()
        .map(PathBuf::from)
        .unwrap_or_else(|| style_pack_dir_for(&crate::core::config::style_pack()));
    sanctuary_style::resolve_background_file(&pack_dir, rel_path)
}
