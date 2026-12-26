//! 最小自定义 `.style` 主题包骨架生成器。
//!
//! 生成开箱即用、可通过 [`crate::validate_style_pack`] 零错误校验的轻量覆写主题目录，
//! 复用内置 `Material-Design-3` 基础层并暴露全部 12 类 `--sc-*` 扩展令牌与独立覆写样式表。

use crate::normalize_style_pack_dir_name;
use std::path::{Path, PathBuf};

/// 生成最小自定义 `.style` 主题包骨架。
///
/// - 若目标目录下已存在 `manifest.json`，拒绝覆盖以防止误删用户编辑内容；
/// - 返回已创建的文件路径列表。
pub fn scaffold_minimal_style_pack(
    target_dir: &Path,
    raw_name: &str,
) -> Result<Vec<PathBuf>, String> {
    let dir_name = normalize_style_pack_dir_name(raw_name);
    let clean_name = dir_name.trim_end_matches(".style");

    if target_dir.join("manifest.json").exists() {
        return Err(format!(
            "目标目录 `{}` 已存在 manifest.json，为避免覆盖已中止操作",
            target_dir.display()
        ));
    }

    std::fs::create_dir_all(target_dir.join("styles"))
        .map_err(|e| format!("创建 styles/ 目录失败: {}", e))?;
    std::fs::create_dir_all(target_dir.join("backgrounds"))
        .map_err(|e| format!("创建 backgrounds/ 目录失败: {}", e))?;
    std::fs::create_dir_all(target_dir.join("assets"))
        .map_err(|e| format!("创建 assets/ 目录失败: {}", e))?;

    let display_name = clean_name.replace(['-', '_'], " ");
    let manifest_json = format!(
        r#"{{
  "name": "{name}",
  "display_name": "{display}",
  "version": "1.2.1",
  "author": "Your Name",
  "description": "基于 Material-Design-3 最小增量覆写骨架构建的自定义 Sanctuary Core 主题包。",
  "styles": [
    "styles/base.css",
    "styles/background.css",
    "styles/cards.css",
    "styles/cursor.css",
    "styles/overrides.css"
  ],
  "scripts": [
    "scripts/core.js",
    "scripts/background.js",
    "scripts/cursor.js"
  ],
  "background": {{
    "image_light": "",
    "image_dark": "",
    "size": "cover",
    "position": "center center",
    "opacity": 1.0,
    "blur_px": 0,
    "overlay_scrim_light": "rgba(255, 255, 255, 0.25)",
    "overlay_scrim_dark": "rgba(12, 13, 18, 0.45)",
    "enable_canvas_effect": true
  }},
  "effects": {{
    "enable_custom_cursor": true
  }},
  "motion": {{
    "enabled": true,
    "duration_scale": 1.0,
    "easing": "cubic-bezier(0.22, 1, 0.36, 1)"
  }},
  "accessibility": {{
    "high_contrast": false,
    "respect_reduced_motion": true
  }},
  "tokens": {{
    "--brand-hue": "210",
    "--sc-nav-height": "56px",
    "--sc-reader-max-width": "760px",
    "--sc-btn-radius": "12px"
  }}
}}
"#,
        name = clean_name,
        display = display_name,
    );

    let overrides_css = r#"/* ==========================================================================
 * 自定义主题覆写样式表（styles/overrides.css，适配 v1.2.1）
 *
 * 说明：
 * 1. 本文件在默认 Material-Design-3 样式之后加载，仅需覆写你关心的变量或组件即可；
 * 2. `motion.enabled = false` 为主题级强制动效总开关（优先级高于本地偏好），
 *    会自动停止背景 Canvas 与自定义光标的 requestAnimationFrame 循环；
 * 3. 完整变量清单与 [data-sc-*] DOM 契约请查阅 docs/THEME_CONTRACT.md；
 * 4. 修改完成后可用 `sanctuary-core --validate-style <本目录>` 校验：存在阻断性 Error
 *    或超出体积上限（manifest<=1 MiB、单文件<=4 MiB、总条目<=64、CSS/JS 总计各<=8 MiB）
 *    时，运行时会自动回退至内置默认主题。
 * ========================================================================== */

:root {
  /* 1. 导航栏（高度、位置、背景、透明度、悬停） */
  /* --sc-nav-height: 56px; */
  /* --sc-nav-position: sticky; */
  /* --sc-nav-bg: color-mix(in srgb, var(--md-sys-color-surface) 84%, transparent); */
  /* --sc-nav-opacity: 0.98; */
  /* --sc-nav-hover-transform: translateY(-2px); */

  /* 2. 侧边栏（宽度、折叠宽度、展开过渡） */
  /* --sc-sidebar-width: 280px; */
  /* --sc-sidebar-collapsed-width: 64px; */

  /* 3. 按钮（形状、配色、悬停与点击反馈） */
  /* --sc-btn-radius: 12px; */
  /* --sc-btn-hover-opacity: 0.9; */
  /* --sc-btn-active-scale: 0.97; */

  /* 4. 输入框（边框、焦点状态、圆角、背景） */
  /* --sc-input-radius: 12px; */
  /* --sc-input-focus-ring: 0 0 0 3px color-mix(in srgb, var(--md-sys-color-primary) 22%, transparent); */

  /* 5. 弹窗与灯箱（遮罩、模糊、尺寸、位置、时长） */
  /* --sc-dialog-backdrop: rgba(10, 12, 18, 0.82); */
  /* --sc-dialog-blur: 16px; */
  /* --sc-dialog-max-width: min(90vw, 860px); */

  /* 6. 通知提示 Toast（配色、圆角、底边距、时长） */
  /* --sc-toast-radius: 14px; */
  /* --sc-toast-bottom: 28px; */

  /* 7. 滚动条（宽度、颜色、轨道、圆角） */
  /* --sc-scrollbar-width: 8px; */
  /* --sc-scrollbar-radius: 999px; */

  /* 8. 文章阅读器（正文宽度、字体、字号、行距、目录宽） */
  /* --sc-reader-max-width: 740px; */
  /* --sc-reader-font-size: 15.5px; */
  /* --sc-reader-line-height: 1.8; */

  /* 9. 媒体播放器（控制栏、进度条高度、按钮尺寸、强调色） */
  /* --sc-player-controls-bg: rgba(14, 16, 22, 0.78); */
  /* --sc-player-bar-height: 5px; */

  /* 10. 响应式布局（桌面 / 平板 / 手机独立容器宽度） */
  /* --sc-container-width-desktop: min(68vw, 1080px); */
  /* --sc-container-width-tablet: 92vw; */
  /* --sc-container-width-mobile: 96vw; */
}

/* 11. 响应式断点定制示例（平板 / 手机独立样式） */
@media (max-width: 900px) {
  /* 平板端覆写 */
}

@media (max-width: 600px) {
  /* 手机端覆写 */
}

/* 12. 夜间模式局部微调示例 */
html[data-theme="dark"] {
  /* 可按需覆写夜间模式变量 */
}

/* 稳定 DOM 契约钩子示例（完整清单见 docs/THEME_CONTRACT.md） */
/* [data-sc-nav="topbar"] { } */
/* [data-sc-sidebar] { } */
/* [data-sc-reader="article"] { } */
/* [data-sc-player="music"] { } */
/* [data-sc-dialog="lightbox"] { } */
/* [data-sc-toast-host] { } */
"#;

    let bg_readme = "# backgrounds/\n\n\
将日/夜间静态背景图（`.webp` / `.avif` / `.jpg` / `.png` / `.gif` / `.svg`）放入此目录，并在 `manifest.json` 的 `background.image_light` / `image_dark` 中填写相对路径（例如 `\"backgrounds/day.webp\"`）。\n\n\
> 安全说明：请使用普通文件与普通目录，勿使用符号链接（symlink）或以 `.` 开头的隐藏路径段，运行时无竞争句柄加载器会直接拒绝此类路径。\n";

    let assets_readme = "# assets/\n\n\
存放主题私有图标、插图与 Web 字体（支持 `jpg/jpeg/png/webp/avif/gif/svg/ico/woff2/woff/ttf/otf`），在 CSS 中通过 `/style-assets/assets/<相对路径>` 引用。\n\n\
> 安全说明：请使用普通文件与普通目录，勿使用符号链接（symlink）、隐藏路径段（`.` 开头）或 `.js`/`.json` 等非白名单扩展名。\n";

    let files = vec![
        (target_dir.join("manifest.json"), manifest_json),
        (
            target_dir.join("styles/overrides.css"),
            overrides_css.to_string(),
        ),
        (
            target_dir.join("backgrounds/README.md"),
            bg_readme.to_string(),
        ),
        (
            target_dir.join("assets/README.md"),
            assets_readme.to_string(),
        ),
    ];

    let mut created = Vec::with_capacity(files.len());
    for (path, content) in files {
        std::fs::write(&path, content)
            .map_err(|e| format!("写入文件 `{}` 失败: {}", path.display(), e))?;
        created.push(path);
    }

    Ok(created)
}
