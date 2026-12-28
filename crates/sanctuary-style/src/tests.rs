use super::*;
use crate::css::CSS_NAMED_COLORS;
use crate::loader::read_pack_text;
use std::path::{Path, PathBuf};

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
    let (mut file, resolved) =
        open_style_asset(&pack_dir, "assets/icons/ok.png").expect("valid nested asset should open");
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
    assert!(read_pack_text(Some(&pack_dir), "styles/linked/evil.css", "styles", ".css").is_none());
    assert!(read_pack_text(Some(&pack_dir), "scripts/linked/evil.js", "scripts", ".js").is_none());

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

#[test]
fn v2_manifest_validates_uuidv7_recommended_plugins_and_cascade_layers() {
    let dir = unique_temp_dir("sanctuary-style-v2-valid");
    std::fs::create_dir_all(dir.join("styles")).unwrap();
    std::fs::write(dir.join("styles/theme.css"), b"@layer theme { body{} }").unwrap();
    std::fs::write(
        dir.join("manifest.json"),
        r#"{
  "manifest_version": 2,
  "id": "01950f80-1234-7abc-8def-0123456789ab",
  "api_version": ">=2.0.0",
  "name": "V2-Theme",
  "version": "2.0.0",
  "styles": ["styles/theme.css"],
  "scripts": [],
  "recommended_plugins": [
    { "id": "01950f80-9999-7def-9abc-abcdef012345", "name": "Bilibili Sync", "min_version": "1.0.0" }
  ],
  "settings_schema": {
    "type": "object",
    "properties": { "accent_blur": { "type": "boolean", "default": true } }
  }
}"#,
    )
    .unwrap();

    let report = validate_style_pack(&dir);
    assert!(
        report.is_valid(),
        "valid v2 manifest should pass:\n{}",
        report.format_text()
    );
    let manifest = report.manifest.expect("manifest parsed");
    assert_eq!(manifest.manifest_version, 2);
    assert_eq!(
        manifest.id.as_deref(),
        Some("01950f80-1234-7abc-8def-0123456789ab")
    );
    assert_eq!(manifest.recommended_plugins.len(), 1);
    assert!(manifest.settings_schema.is_some());

    let css = build_theme_override_css(&manifest);
    assert!(
        css.starts_with("@layer reset, base, components, plugin, theme, utilities;\n"),
        "build_theme_override_css must prepend canonical CSS Cascade Layers order"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn v2_manifest_rejects_bad_version_non_uuidv7_and_wasm_files() {
    let dir = unique_temp_dir("sanctuary-style-v2-invalid");
    std::fs::create_dir_all(dir.join("styles")).unwrap();
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::write(dir.join("styles/base.css"), b"body{}").unwrap();
    std::fs::write(dir.join("assets/sneaky.wasm"), b"\0asm\x01\0\0\0").unwrap();
    std::fs::write(
        dir.join("manifest.json"),
        r#"{
  "manifest_version": 99,
  "id": "550e8400-e29b-41d4-a716-446655440000",
  "name": "Bad-V2",
  "version": "2.0.0",
  "styles": ["styles/base.css"],
  "scripts": [],
  "recommended_plugins": [
    { "id": "not-a-uuid", "name": "Bad Plugin" }
  ]
}"#,
    )
    .unwrap();

    let report = validate_style_pack(&dir);
    assert!(!report.is_valid());
    let codes: Vec<&str> = report.errors().map(|e| e.code).collect();
    assert!(codes.contains(&"UNSUPPORTED_MANIFEST_VERSION"));
    assert!(codes.contains(&"INVALID_THEME_UUIDV7"));
    assert!(codes.contains(&"INVALID_RECOMMENDED_PLUGIN_UUIDV7"));
    assert!(codes.contains(&"DISALLOWED_WASM_IN_STYLE"));

    let _ = std::fs::remove_dir_all(&dir);
}
