//! `.style` 样式组件包静态校验器。
//!
//! 用于在打包、发布或切换主题前检查 `manifest.json` 结构、路径安全、静态资源白名单、
//! CSS 令牌防注入规则以及背景/动效参数边界，输出结构化诊断报告。

use crate::{
    MAX_MANIFEST_ENTRIES, MAX_PACK_CSS_BYTES, MAX_PACK_JS_BYTES, MAX_PACK_TEXT_BYTES,
    ManifestReadError, StylePackManifest, embedded_fallback_asset_len, has_hidden_segment,
    is_allowed_runtime_asset_path, is_cleanly_absent_on_disk, is_embedded_fallback_asset,
    is_safe_css_background_position, is_safe_css_background_size, is_safe_css_color,
    is_safe_css_token_name, is_safe_css_value, is_safe_relative_asset_path, is_valid_uuidv7,
    normalize_style_pack_dir_name, open_file_within_pack_dir, read_pack_manifest_safe,
    resolve_style_asset,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// 校验诊断严重级别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValidationSeverity {
    /// 阻断性错误（会导致主题无法正常加载、资源缺失或触发安全拦截）。
    Error,
    /// 非阻断性提示（例如使用内置回退文件、目录名与 `name` 不一致或存在不会被服务的静态文件）。
    Warning,
}

/// 单条 `.style` 校验诊断项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationIssue {
    /// 严重级别。
    pub severity: ValidationSeverity,
    /// 机器可读诊断码（例如 `MANIFEST_MISSING`、`UNSAFE_PATH`、`INVALID_TOKEN`）。
    pub code: &'static str,
    /// 相关相对路径或字段名（如 `"manifest.json"`、`"styles[0]"`、`"tokens.--sc-nav-height"`）。
    pub path: String,
    /// 人类可读诊断说明。
    pub message: String,
}

/// `.style` 主题包完整校验报告。
#[derive(Debug, Clone)]
pub struct StylePackValidationReport {
    /// 被校验的 `.style` 目录路径。
    pub pack_dir: PathBuf,
    /// 若 `manifest.json` 成功解析，则携带解析后的清单对象。
    pub manifest: Option<StylePackManifest>,
    /// 所有发现的错误与告警条目。
    pub issues: Vec<ValidationIssue>,
}

impl StylePackValidationReport {
    /// 返回是否无任何阻断性错误。
    pub fn is_valid(&self) -> bool {
        !self
            .issues
            .iter()
            .any(|i| i.severity == ValidationSeverity::Error)
    }

    /// 迭代所有错误项。
    pub fn errors(&self) -> impl Iterator<Item = &ValidationIssue> {
        self.issues
            .iter()
            .filter(|i| i.severity == ValidationSeverity::Error)
    }

    /// 迭代所有告警项。
    pub fn warnings(&self) -> impl Iterator<Item = &ValidationIssue> {
        self.issues
            .iter()
            .filter(|i| i.severity == ValidationSeverity::Warning)
    }

    /// 格式化为适合终端展示的多行校验摘要。
    pub fn format_text(&self) -> String {
        let err_count = self.errors().count();
        let warn_count = self.warnings().count();
        let mut out = String::new();
        out.push_str(&format!(
            "Style Pack Validation: {}\n",
            self.pack_dir.display()
        ));
        if let Some(ref m) = self.manifest {
            out.push_str(&format!(
                "  Manifest: {} ({}) v{}\n",
                m.name, m.display_name, m.version
            ));
        }
        if self.issues.is_empty() {
            out.push_str("  Result: OK (0 errors, 0 warnings)\n");
            return out;
        }
        for issue in &self.issues {
            let tag = match issue.severity {
                ValidationSeverity::Error => "ERROR",
                ValidationSeverity::Warning => "WARN ",
            };
            out.push_str(&format!(
                "  [{}] {} ({}): {}\n",
                tag, issue.code, issue.path, issue.message
            ));
        }
        out.push_str(&format!(
            "  Result: {} ({} error(s), {} warning(s))\n",
            if err_count == 0 { "OK" } else { "FAILED" },
            err_count,
            warn_count
        ));
        out
    }
}

fn push_err(
    issues: &mut Vec<ValidationIssue>,
    code: &'static str,
    path: impl Into<String>,
    message: impl Into<String>,
) {
    issues.push(ValidationIssue {
        severity: ValidationSeverity::Error,
        code,
        path: path.into(),
        message: message.into(),
    });
}

fn push_warn(
    issues: &mut Vec<ValidationIssue>,
    code: &'static str,
    path: impl Into<String>,
    message: impl Into<String>,
) {
    issues.push(ValidationIssue {
        severity: ValidationSeverity::Warning,
        code,
        path: path.into(),
        message: message.into(),
    });
}

fn scan_static_dir_warnings(pack_dir: &Path, sub_dir: &str, issues: &mut Vec<ValidationIssue>) {
    let root = pack_dir.join(sub_dir);
    if !root.is_dir() {
        return;
    }
    let mut stack = vec![root];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(rel) = path.strip_prefix(pack_dir) else {
                continue;
            };
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            if path.is_dir() {
                if has_hidden_segment(&rel_str) {
                    push_warn(
                        issues,
                        "HIDDEN_ASSET_DIR",
                        rel_str,
                        "隐藏目录不会被 /style-assets/* 对外分发",
                    );
                } else {
                    stack.push(path);
                }
                continue;
            }
            if path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("README.md"))
            {
                continue;
            }
            if resolve_style_asset(pack_dir, &rel_str).is_none() {
                push_warn(
                    issues,
                    "DISALLOWED_STATIC_ASSET",
                    rel_str,
                    "该文件扩展名或隐藏路径不在 /style-assets/* 白名单内，运行时无法被浏览器直接访问",
                );
            }
        }
    }
}

/// `.style` 主题包安全红线：禁止在主题包内携带任何 `.wasm` 二进制文件或 `.wasm` 符号链接（与后端插件严格隔离）。
fn scan_disallowed_wasm_files(pack_dir: &Path, issues: &mut Vec<ValidationIssue>) {
    let mut stack = vec![pack_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            let is_wasm_name = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("wasm"));
            if meta.file_type().is_symlink() {
                let target_is_wasm = std::fs::read_link(&path)
                    .ok()
                    .and_then(|t| {
                        t.extension()
                            .and_then(|e| e.to_str())
                            .map(|s| s.to_string())
                    })
                    .is_some_and(|e| e.eq_ignore_ascii_case("wasm"));
                if is_wasm_name || target_is_wasm {
                    let rel_str = path
                        .strip_prefix(pack_dir)
                        .map(|p| p.to_string_lossy().replace('\\', "/"))
                        .unwrap_or_else(|_| path.display().to_string());
                    push_err(
                        issues,
                        "DISALLOWED_WASM_IN_STYLE",
                        rel_str,
                        "安全红线：.style 样式包严禁包含 .wasm 文件或指向 .wasm 的符号链接",
                    );
                }
                continue;
            }
            if meta.is_dir() {
                stack.push(path);
                continue;
            }
            if is_wasm_name {
                let rel_str = path
                    .strip_prefix(pack_dir)
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_else(|_| path.display().to_string());
                push_err(
                    issues,
                    "DISALLOWED_WASM_IN_STYLE",
                    rel_str,
                    "安全红线：.style 样式包严禁包含 .wasm 文件，后端扩展逻辑必须通过独立插件分发",
                );
            }
        }
    }
}

struct AssetListSpec<'a> {
    field: &'a str,
    expected_dir: &'a str,
    expected_ext: &'a str,
    max_total_bytes: usize,
    total_too_large_code: &'static str,
}

fn validate_asset_list(
    pack_dir: &Path,
    spec: &AssetListSpec<'_>,
    items: &[String],
    issues: &mut Vec<ValidationIssue>,
) {
    let mut seen = HashSet::new();
    let mut total_bytes: u64 = 0;
    for (idx, rel) in items.iter().enumerate() {
        let loc = format!("{}[{}]", spec.field, idx);
        let trimmed = rel.trim();
        if !is_safe_relative_asset_path(trimmed) || has_hidden_segment(trimmed) {
            push_err(
                issues,
                "UNSAFE_PATH",
                loc,
                format!(
                    "不安全的相对路径 `{}`（禁止绝对路径、.. 与隐藏路径段）",
                    rel
                ),
            );
            continue;
        }
        if !seen.insert(trimmed.to_string()) {
            push_warn(
                issues,
                "DUPLICATE_ASSET",
                loc.clone(),
                format!("重复声明资源 `{}`", trimmed),
            );
        }
        let mut invalid_target = false;
        if !trimmed.to_ascii_lowercase().ends_with(spec.expected_ext) {
            push_err(
                issues,
                "UNEXPECTED_EXTENSION",
                loc.clone(),
                format!("资源 `{}` 必须使用 `{}` 扩展名", trimmed, spec.expected_ext),
            );
            invalid_target = true;
        }
        if (!is_allowed_runtime_asset_path(trimmed, spec.expected_dir, spec.expected_ext)
            && !invalid_target)
            || (!trimmed.starts_with(&format!("{}/", spec.expected_dir))
                && !trimmed.starts_with(&format!("./{}/", spec.expected_dir)))
        {
            push_err(
                issues,
                "DISALLOWED_ASSET_DIR",
                loc.clone(),
                format!(
                    "资源 `{}` 必须位于 `{}/` 目录下",
                    trimmed, spec.expected_dir
                ),
            );
            invalid_target = true;
        }
        if invalid_target {
            continue;
        }
        if let Some((file, _)) = open_file_within_pack_dir(pack_dir, trimmed) {
            let file_len = file.metadata().map(|m| m.len()).unwrap_or(0);
            if file_len > MAX_PACK_TEXT_BYTES {
                push_err(
                    issues,
                    "ASSET_FILE_TOO_LARGE",
                    loc,
                    format!(
                        "资源 `{}` 大小为 {} 字节，超过单文件上限 {} 字节",
                        trimmed, file_len, MAX_PACK_TEXT_BYTES
                    ),
                );
            } else {
                total_bytes = total_bytes.saturating_add(file_len).saturating_add(1);
            }
        } else if !is_cleanly_absent_on_disk(pack_dir, trimmed) {
            push_err(
                issues,
                "SYMLINK_ESCAPE",
                loc,
                format!(
                    "资源 `{}` 通过符号链接逃逸主题包目录边界或不是常规文件",
                    trimmed
                ),
            );
        } else if is_embedded_fallback_asset(trimmed) {
            if let Some(len) = embedded_fallback_asset_len(trimmed) {
                total_bytes = total_bytes.saturating_add(len as u64).saturating_add(1);
            }
            push_warn(
                issues,
                "EMBEDDED_FALLBACK_USED",
                loc,
                format!(
                    "磁盘未提供 `{}`，运行时将自动复用内置 Material-Design-3 资源（增量覆写主题可忽略）",
                    trimmed
                ),
            );
        } else {
            push_err(
                issues,
                "MISSING_ASSET_FILE",
                loc,
                format!("清单引用的自定义文件不存在: `{}`", trimmed),
            );
        }
    }
    if total_bytes > spec.max_total_bytes as u64 {
        push_err(
            issues,
            spec.total_too_large_code,
            spec.field,
            format!(
                "{} 总大小为 {} 字节，超过主题包上限 {} 字节",
                spec.field, total_bytes, spec.max_total_bytes
            ),
        );
    }
}

/// 校验指定 `.style` 主题包目录，返回结构化校验报告。
pub fn validate_style_pack(pack_dir: &Path) -> StylePackValidationReport {
    let mut issues = Vec::new();
    let pack_buf = pack_dir.to_path_buf();

    if !pack_dir.is_dir() {
        push_err(
            &mut issues,
            "PACK_DIR_NOT_FOUND",
            pack_dir.display().to_string(),
            "指定的 .style 主题目录不存在或不是文件夹",
        );
        return StylePackValidationReport {
            pack_dir: pack_buf,
            manifest: None,
            issues,
        };
    }

    let manifest: StylePackManifest = match read_pack_manifest_safe(pack_dir) {
        Ok(m) => m,
        Err(ManifestReadError::Missing) => {
            push_err(
                &mut issues,
                "MANIFEST_MISSING",
                "manifest.json",
                "缺少必需的 manifest.json 清单文件",
            );
            return StylePackValidationReport {
                pack_dir: pack_buf,
                manifest: None,
                issues,
            };
        }
        Err(ManifestReadError::TooLarge { limit }) => {
            push_err(
                &mut issues,
                "MANIFEST_TOO_LARGE",
                "manifest.json",
                format!("manifest.json 大小超过上限 {} 字节", limit),
            );
            return StylePackValidationReport {
                pack_dir: pack_buf,
                manifest: None,
                issues,
            };
        }
        Err(ManifestReadError::UnsafeOrUnreadable) => {
            push_err(
                &mut issues,
                "MANIFEST_UNSAFE_OR_UNREADABLE",
                "manifest.json",
                "manifest.json 无法通过安全句柄打开（可能为符号链接、非常规文件或无读取权限）",
            );
            return StylePackValidationReport {
                pack_dir: pack_buf,
                manifest: None,
                issues,
            };
        }
        Err(ManifestReadError::InvalidUtf8) => {
            push_err(
                &mut issues,
                "MANIFEST_READ_ERROR",
                "manifest.json",
                "manifest.json 不是合法 UTF-8 文本",
            );
            return StylePackValidationReport {
                pack_dir: pack_buf,
                manifest: None,
                issues,
            };
        }
        Err(ManifestReadError::ParseError(e)) => {
            push_err(
                &mut issues,
                "MANIFEST_PARSE_ERROR",
                "manifest.json",
                format!("manifest.json 解析失败: {}", e),
            );
            return StylePackValidationReport {
                pack_dir: pack_buf,
                manifest: None,
                issues,
            };
        }
    };

    // 1. 元数据与 v2 身份/推荐插件契约校验
    if !matches!(manifest.manifest_version, 1 | 2) {
        push_err(
            &mut issues,
            "UNSUPPORTED_MANIFEST_VERSION",
            "manifest_version",
            format!(
                "不支持的 manifest_version={}（仅支持 1 或 2）",
                manifest.manifest_version
            ),
        );
    }
    if let Some(ref theme_id) = manifest.id
        && !is_valid_uuidv7(theme_id)
    {
        push_err(
            &mut issues,
            "INVALID_THEME_UUIDV7",
            "id",
            format!("主题 id `{}` 不是合法的 RFC 9562 UUIDv7 格式", theme_id),
        );
    }
    for (idx, rec) in manifest.recommended_plugins.iter().enumerate() {
        if !is_valid_uuidv7(&rec.id) {
            push_err(
                &mut issues,
                "INVALID_RECOMMENDED_PLUGIN_UUIDV7",
                format!("recommended_plugins[{}].id", idx),
                format!("推荐插件 id `{}` 不是合法的 RFC 9562 UUIDv7 格式", rec.id),
            );
        }
    }

    let trimmed_name = manifest.name.trim();
    if trimmed_name.is_empty() {
        push_err(&mut issues, "EMPTY_NAME", "name", "manifest.name 不能为空");
    } else if let Some(dir_name) = pack_dir.file_name().and_then(|n| n.to_str()) {
        let expected_dir = normalize_style_pack_dir_name(trimmed_name);
        if dir_name != expected_dir {
            push_warn(
                &mut issues,
                "DIR_NAME_MISMATCH",
                "name",
                format!(
                    "目录名 `{}` 与 manifest.name 期望目录名 `{}` 不一致",
                    dir_name, expected_dir
                ),
            );
        }
    }

    let ver_parts: Vec<&str> = manifest.version.trim().split('.').collect();
    if ver_parts.len() < 2
        || !ver_parts
            .iter()
            .take(2)
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
    {
        push_warn(
            &mut issues,
            "NON_SEMVER_VERSION",
            "version",
            format!(
                "建议使用语义化版本号（如 1.0.0），当前为 `{}`",
                manifest.version
            ),
        );
    }

    // 2. styles 与 scripts 规模与资源路径校验
    let total_entries = manifest.styles.len().saturating_add(manifest.scripts.len());
    if total_entries > MAX_MANIFEST_ENTRIES {
        push_err(
            &mut issues,
            "TOO_MANY_MANIFEST_ENTRIES",
            "manifest.json",
            format!(
                "styles + scripts 总条目数为 {}，超过上限 {}",
                total_entries, MAX_MANIFEST_ENTRIES
            ),
        );
    }
    if manifest.styles.is_empty() {
        push_warn(
            &mut issues,
            "EMPTY_STYLES",
            "styles",
            "styles 数组为空，页面将缺少样式表",
        );
    }
    validate_asset_list(
        pack_dir,
        &AssetListSpec {
            field: "styles",
            expected_dir: "styles",
            expected_ext: ".css",
            max_total_bytes: MAX_PACK_CSS_BYTES,
            total_too_large_code: "PACK_CSS_TOO_LARGE",
        },
        &manifest.styles,
        &mut issues,
    );
    validate_asset_list(
        pack_dir,
        &AssetListSpec {
            field: "scripts",
            expected_dir: "scripts",
            expected_ext: ".js",
            max_total_bytes: MAX_PACK_JS_BYTES,
            total_too_large_code: "PACK_JS_TOO_LARGE",
        },
        &manifest.scripts,
        &mut issues,
    );

    // 3. 背景图路径与数值边界校验
    for (field, img_val) in [
        (
            "background.image_light",
            manifest.background.image_light.trim(),
        ),
        (
            "background.image_dark",
            manifest.background.image_dark.trim(),
        ),
    ] {
        if img_val.is_empty() {
            continue;
        }
        let normalized = if img_val.contains('/') {
            img_val.to_string()
        } else {
            format!("backgrounds/{}", img_val)
        };
        if !is_safe_relative_asset_path(&normalized) || has_hidden_segment(&normalized) {
            push_err(
                &mut issues,
                "UNSAFE_BACKGROUND_PATH",
                field,
                format!("背景图路径 `{}` 不安全", img_val),
            );
        } else if resolve_style_asset(pack_dir, &normalized).is_none() {
            push_err(
                &mut issues,
                "MISSING_OR_DISALLOWED_BACKGROUND",
                field,
                format!(
                    "背景图 `{}` 不存在或不在 backgrounds/ / assets/ 允许的图片白名单内",
                    img_val
                ),
            );
        }
    }

    if !(0.0..=1.0).contains(&manifest.background.opacity) {
        push_warn(
            &mut issues,
            "OPACITY_OUT_OF_RANGE",
            "background.opacity",
            format!(
                "背景透明度 {} 超出推荐区间 0.0..=1.0，运行时将被自动截断",
                manifest.background.opacity
            ),
        );
    }
    if !(0.0..=64.0).contains(&manifest.background.blur_px) {
        push_warn(
            &mut issues,
            "BLUR_OUT_OF_RANGE",
            "background.blur_px",
            format!(
                "背景模糊半径 {} 超出推荐区间 0.0..=64.0，运行时将被自动截断",
                manifest.background.blur_px
            ),
        );
    }
    if !manifest.background.size.trim().is_empty()
        && !is_safe_css_background_size(&manifest.background.size)
    {
        push_err(
            &mut issues,
            "UNSAFE_BACKGROUND_SIZE",
            "background.size",
            "background.size 仅允许合法 CSS background-size 值（auto/cover/contain 或 1~2 个长度/百分比）",
        );
    }
    if !manifest.background.position.trim().is_empty()
        && !is_safe_css_background_position(&manifest.background.position)
    {
        push_err(
            &mut issues,
            "UNSAFE_BACKGROUND_POSITION",
            "background.position",
            "background.position 仅允许合法 CSS background-position 值（方位关键字或长度/百分比）",
        );
    }
    for (field, scrim) in [
        (
            "background.overlay_scrim_light",
            manifest.background.overlay_scrim_light.trim(),
        ),
        (
            "background.overlay_scrim_dark",
            manifest.background.overlay_scrim_dark.trim(),
        ),
    ] {
        if !scrim.is_empty() && !is_safe_css_color(scrim) {
            push_err(
                &mut issues,
                "UNSAFE_BACKGROUND_SCRIM",
                field,
                format!(
                    "{} 必须是合法 CSS 颜色值（禁止分号、花括号、url() 或注入载荷）",
                    field
                ),
            );
        }
    }

    // 4. 动效配置校验
    if !(0.25..=3.0).contains(&manifest.motion.duration_scale) {
        push_warn(
            &mut issues,
            "MOTION_SCALE_OUT_OF_RANGE",
            "motion.duration_scale",
            format!(
                "动效时长倍率 {} 超出推荐区间 0.25..=3.0，运行时将被自动截断",
                manifest.motion.duration_scale
            ),
        );
    }
    if !manifest.motion.easing.trim().is_empty() && !is_safe_css_value(&manifest.motion.easing) {
        push_err(
            &mut issues,
            "UNSAFE_MOTION_EASING",
            "motion.easing",
            "motion.easing 包含不允许的 CSS 控制字符（如 ; { } 或注释）",
        );
    }

    // 5. 声明式 CSS 令牌（tokens）安全校验
    for (token_name, token_val) in &manifest.tokens {
        let loc = format!("tokens.{}", token_name);
        if !is_safe_css_token_name(token_name) {
            push_err(
                &mut issues,
                "INVALID_TOKEN_NAME",
                loc.clone(),
                format!(
                    "令牌名 `{}` 不合法（必须以 `--` 开头，仅允许 ASCII 字母、数字、`-` 与 `_`）",
                    token_name
                ),
            );
        }
        if !is_safe_css_value(token_val) {
            push_err(
                &mut issues,
                "UNSAFE_TOKEN_VALUE",
                loc,
                format!(
                    "令牌 `{}` 的值包含不允许的字符（禁止空值、`;`、`{{`、`}}`、`/*` 或 `</style`）",
                    token_name
                ),
            );
        }
    }

    // 6. 静态资源目录白名单与 .wasm 安全红线扫描
    scan_static_dir_warnings(pack_dir, "backgrounds", &mut issues);
    scan_static_dir_warnings(pack_dir, "assets", &mut issues);
    scan_disallowed_wasm_files(pack_dir, &mut issues);

    StylePackValidationReport {
        pack_dir: pack_buf,
        manifest: Some(manifest),
        issues,
    }
}
