//! `plugins/` 目录扫描、四步归并筛选接入与四级安全门禁加载器。
//!
//! 四级校验顺序（任一环节失败仅隔离该插件，绝不阻断主程序启动）：
//! 1. **L1 结构与清单校验**：UUIDv7 / `author` / SemVer / `api_version` + `plugin.wasm` 非符号链接普通文件且不超过 32 MiB；
//! 2. **L2 完整性校验**：计算 `plugin.wasm` 的 SHA-256，若 `plugin.toml` 的 `sha256` 或 `checksums.json` 存在则强制比对；
//! 3. **L3 静态导入/导出权限审计**（启用 `wasm-plugins` 时）：核验 Wasm Component 导入能力与 `permissions` 一致且导出 `describe`/`run-task`；
//! 4. **L4 沙箱 `describe()` 实例化校验**（启用 `wasm-plugins` 时）：在 Fuel 与内存上限内执行 `describe()` 并将元数据注册到 `PluginRuntime`。

#[cfg(feature = "wasm-plugins")]
use super::wasm_host::{WasmLimits, WasmPluginEngine};
use super::{
    manifest::{
        NameConflictPolicy, PluginManifest, PluginTaskSpec, merge_and_deduplicate_manifests,
    },
    registry::PluginRuntime,
};
use sanctuary_plugin_sdk::PluginDescriptor;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

/// 单个 `plugin.wasm` 允许的最大体积（32 MiB）。
pub const MAX_PLUGIN_WASM_BYTES: u64 = 32 * 1024 * 1024;

/// 已通过门禁并挂载的插件运行状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoadedPluginMode {
    /// 已通过 L1–L4 并成功加载 Wasm Component。
    WasmActive,
    /// 当前构建未启用 `wasm-plugins` 特性，仅完成 L1–L2 校验与元数据注册。
    MetadataOnly,
}

/// 单个已加载插件的摘要记录（供后台状态 API 展示）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoadedPluginRecord {
    pub id: String,
    pub resolved_name: String,
    pub author: String,
    pub version: String,
    pub sha256: String,
    pub mode: LoadedPluginMode,
    pub dir: String,
    pub permissions: Vec<String>,
    pub allowed_domains: Vec<String>,
    pub ingest_types: Vec<String>,
    pub descriptor: Option<PluginDescriptor>,
}

/// `plugins/` 扫描与四级门禁结果报告。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PluginLoadReport {
    pub loaded: Vec<LoadedPluginRecord>,
    pub rejected: Vec<(String, String)>,
}

/// 计算字节切片的 lowercase SHA-256 十六进制摘要。
pub fn compute_sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

fn read_expected_sha256(
    plugin_dir: &Path,
    manifest: &PluginManifest,
) -> Result<Option<String>, String> {
    if let Some(raw) = manifest
        .sha256
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Ok(Some(raw.to_ascii_lowercase()));
    }
    let checksums_path = plugin_dir.join("checksums.json");
    if !checksums_path.exists() {
        return Ok(None);
    }
    let meta = std::fs::symlink_metadata(&checksums_path)
        .map_err(|e| format!("L2 读取 checksums.json 元数据失败: {e}"))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err("L2 checksums.json 必须是普通文件且禁止符号链接".to_string());
    }
    let raw = std::fs::read_to_string(&checksums_path)
        .map_err(|e| format!("L2 读取 checksums.json 失败: {e}"))?;
    let map: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| format!("L2 解析 checksums.json 失败: {e}"))?;
    Ok(map
        .get("plugin.wasm")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty()))
}

fn read_and_verify_wasm_l1_l2(
    plugin_dir: &Path,
    manifest: &PluginManifest,
) -> Result<(Vec<u8>, String), String> {
    let wasm_path = plugin_dir.join("plugin.wasm");
    let meta = std::fs::symlink_metadata(&wasm_path)
        .map_err(|_| "L1 缺少 plugin.wasm 文件".to_string())?;
    if meta.file_type().is_symlink() {
        return Err("L1 安全拒绝：plugin.wasm 禁止使用符号链接".to_string());
    }
    if !meta.is_file() {
        return Err("L1 plugin.wasm 必须是普通文件".to_string());
    }
    if meta.len() == 0 {
        return Err("L1 plugin.wasm 不能为空文件".to_string());
    }
    if meta.len() > MAX_PLUGIN_WASM_BYTES {
        return Err(format!(
            "L1 plugin.wasm 体积 {} 字节超过上限 {} 字节",
            meta.len(),
            MAX_PLUGIN_WASM_BYTES
        ));
    }
    let bytes = std::fs::read(&wasm_path).map_err(|e| format!("L1 读取 plugin.wasm 失败: {e}"))?;
    let actual_sha = compute_sha256_hex(&bytes);
    if let Some(expected) = read_expected_sha256(plugin_dir, manifest)?
        && expected != actual_sha
    {
        return Err(format!(
            "L2 完整性校验失败：plugin.wasm SHA-256 不匹配（期望 {expected}，实际 {actual_sha}）"
        ));
    }
    Ok((bytes, actual_sha))
}

fn merge_descriptor_into_manifest(manifest: &mut PluginManifest, desc: &PluginDescriptor) {
    if !desc.config_schema_json.trim().is_empty()
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(&desc.config_schema_json)
    {
        manifest.config_schema = Some(val);
    }
    for kind in &desc.ingest_types {
        if !manifest
            .ingest_types
            .iter()
            .any(|k| k.eq_ignore_ascii_case(kind))
        {
            manifest.ingest_types.push(kind.clone());
        }
    }
    for task in &desc.tasks {
        let kind_str = match task.kind {
            sanctuary_plugin_sdk::TaskKind::Interval => "interval",
            sanctuary_plugin_sdk::TaskKind::Manual => "manual",
            sanctuary_plugin_sdk::TaskKind::Rescan => "rescan",
        };
        if !manifest.tasks.iter().any(|t| t.task_id == task.task_id) {
            manifest.tasks.push(PluginTaskSpec {
                task_id: task.task_id.clone(),
                kind: kind_str.to_string(),
                interval_secs: task.interval_secs.unwrap_or(0),
                timeout_secs: task.timeout_secs,
                enabled: task.enabled,
            });
        }
    }
}

/// 扫描 `plugins_dir` 下的所有插件目录，执行四步归并筛选与 L1–L4 门禁，并将胜出插件挂载到 `runtime`。
pub fn scan_and_load_plugins_dir(
    plugins_dir: &Path,
    host_api_version: &str,
    name_policy: NameConflictPolicy,
    runtime: &PluginRuntime,
) -> PluginLoadReport {
    let mut report = PluginLoadReport::default();
    if !plugins_dir.exists() {
        return report;
    }

    let entries = match std::fs::read_dir(plugins_dir) {
        Ok(rd) => rd,
        Err(e) => {
            report.rejected.push((
                plugins_dir.display().to_string(),
                format!("读取 plugins 目录失败: {e}"),
            ));
            return report;
        }
    };

    let mut candidates: Vec<PluginManifest> = Vec::new();
    let mut dir_by_key: BTreeMap<(String, String, Option<String>), PathBuf> = BTreeMap::new();

    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        let toml_path = path.join("plugin.toml");
        if !toml_path.exists() {
            continue;
        }
        let Ok(toml_meta) = std::fs::symlink_metadata(&toml_path) else {
            continue;
        };
        if toml_meta.file_type().is_symlink() || !toml_meta.is_file() {
            report.rejected.push((
                path.display().to_string(),
                "L1 安全拒绝：plugin.toml 禁止使用符号链接".to_string(),
            ));
            continue;
        }
        match std::fs::read_to_string(&toml_path)
            .map_err(|e| format!("读取 plugin.toml 失败: {e}"))
            .and_then(|raw| {
                toml::from_str::<PluginManifest>(&raw)
                    .map_err(|e| format!("解析 plugin.toml 失败: {e}"))
            }) {
            Ok(manifest) => {
                let key = (
                    manifest.id.to_ascii_lowercase(),
                    manifest.version.clone(),
                    manifest.build_uuid.clone(),
                );
                dir_by_key.insert(key, path);
                candidates.push(manifest);
            }
            Err(err) => {
                report.rejected.push((path.display().to_string(), err));
            }
        }
    }

    let merged = merge_and_deduplicate_manifests(candidates, host_api_version, name_policy);
    report.rejected.extend(merged.rejected);

    #[cfg(feature = "wasm-plugins")]
    let wasm_engine = WasmPluginEngine::new(WasmLimits::default());

    for resolved in merged.accepted {
        #[cfg_attr(not(feature = "wasm-plugins"), allow(unused_mut))]
        let mut manifest = resolved.manifest;
        let key = (
            manifest.id.to_ascii_lowercase(),
            manifest.version.clone(),
            manifest.build_uuid.clone(),
        );
        let Some(plugin_dir) = dir_by_key.get(&key) else {
            report.rejected.push((
                manifest.id.clone(),
                "内部错误：未定位到插件目录".to_string(),
            ));
            continue;
        };

        let (wasm_bytes, actual_sha) = match read_and_verify_wasm_l1_l2(plugin_dir, &manifest) {
            Ok(pair) => pair,
            Err(err) => {
                report.rejected.push((manifest.id.clone(), err));
                continue;
            }
        };

        #[cfg(feature = "wasm-plugins")]
        let (mode, descriptor) = match &wasm_engine {
            Ok(engine) => match engine.compile_and_audit(&wasm_bytes, &manifest) {
                Ok(component) => {
                    match engine.describe_sandboxed(&component, &resolved.resolved_name) {
                        Ok(desc) => {
                            merge_descriptor_into_manifest(&mut manifest, &desc);
                            (LoadedPluginMode::WasmActive, Some(desc))
                        }
                        Err(err) => {
                            report.rejected.push((manifest.id.clone(), err));
                            continue;
                        }
                    }
                }
                Err(err) => {
                    report.rejected.push((manifest.id.clone(), err));
                    continue;
                }
            },
            Err(err) => {
                report.rejected.push((manifest.id.clone(), err.clone()));
                continue;
            }
        };

        #[cfg(not(feature = "wasm-plugins"))]
        let (mode, descriptor) = {
            let _ = &wasm_bytes;
            let _ = merge_descriptor_into_manifest;
            (LoadedPluginMode::MetadataOnly, None)
        };

        runtime.register_manifest(&manifest, &resolved.resolved_name);
        report.loaded.push(LoadedPluginRecord {
            id: manifest.id.clone(),
            resolved_name: resolved.resolved_name,
            author: manifest.author.clone(),
            version: manifest.version.clone(),
            sha256: actual_sha,
            mode,
            dir: plugin_dir.display().to_string(),
            permissions: manifest.permissions.clone(),
            allowed_domains: manifest.allowed_domains.clone(),
            ingest_types: manifest.ingest_types.clone(),
            descriptor,
        });
    }

    report
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_test_plugin(dir: &Path, id: &str, name: &str, sha256: Option<&str>, wasm: &[u8]) {
        std::fs::create_dir_all(dir).unwrap();
        let sha_line = sha256
            .map(|s| format!("sha256 = \"{s}\"\n"))
            .unwrap_or_default();
        let toml = format!(
            r#"
id = "{id}"
author = "sankuchuari"
name = "{name}"
version = "0.1.0"
api_version = "^2.0"
ingest_types = ["moment"]
permissions = ["kv-state", "content-sink"]
{sha_line}"#
        );
        std::fs::write(dir.join("plugin.toml"), toml).unwrap();
        std::fs::write(dir.join("plugin.wasm"), wasm).unwrap();
    }

    #[test]
    fn loader_rejects_tampered_sha256_and_invalid_wasm_without_crashing_host() {
        let root = std::env::temp_dir().join(format!(
            "sanctuary-plugin-loader-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let rt = PluginRuntime::default();

        // 1. 篡改 SHA-256 -> L2 拒绝
        let tampered_id = "0194f2a8-7c3e-7b12-8a4f-9c2d1e5b6a21";
        write_test_plugin(
            &root.join("tampered"),
            tampered_id,
            "tampered",
            Some("0000000000000000000000000000000000000000000000000000000000000000"),
            b"fake-wasm-bytes",
        );

        // 2. 缺少 plugin.wasm -> L1 拒绝
        let missing_id = "0194f2a8-7c3e-7b12-8a4f-9c2d1e5b6a22";
        std::fs::create_dir_all(root.join("missing")).unwrap();
        std::fs::write(
            root.join("missing/plugin.toml"),
            format!(
                "id = \"{missing_id}\"\nauthor = \"sankuchuari\"\nname = \"missing\"\nversion = \"0.1.0\"\napi_version = \"^2.0\"\n"
            ),
        )
        .unwrap();

        let report =
            scan_and_load_plugins_dir(&root, "2.0.0-alpha.2", NameConflictPolicy::Strict, &rt);
        assert!(report.loaded.is_empty());
        assert_eq!(report.rejected.len(), 2);
        assert!(
            report
                .rejected
                .iter()
                .any(|(id, msg)| id == tampered_id && msg.contains("L2"))
        );
        assert!(
            report
                .rejected
                .iter()
                .any(|(id, msg)| id == missing_id && msg.contains("L1"))
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
