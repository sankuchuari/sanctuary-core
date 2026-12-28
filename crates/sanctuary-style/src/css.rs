//! `.style` 路径与 CSS 安全校验器及声明式主题覆写样式构建。

use crate::fs_safe::has_hidden_segment;
use crate::manifest::{
    DEFAULT_STYLE_PACK, STYLES_DIR, StyleBackgroundConfig, StylePackManifest, default_motion_easing,
};
use std::path::{Component, Path, PathBuf};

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
pub(crate) const CSS_NAMED_COLORS: &[&str] = &[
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
///
/// 始终在顶部声明标准 CSS Cascade Layers 层级顺序（`@layer reset, base, components, plugin, theme, utilities;`），
/// 确保主题包与插件样式按确定优先级生效，避免 `!important` 覆盖冲突。
pub fn build_theme_override_css(manifest: &StylePackManifest) -> String {
    let mut out = String::from("@layer reset, base, components, plugin, theme, utilities;\n");
    out.push_str(&build_background_override_css(&manifest.background));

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
