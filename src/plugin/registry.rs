//! 运行时注册表：`RegistryTree`（UI / 配置树）、`TaskRegistry`（事务调度表）、
//! `IngestRegistry`（数据输入表）与独立 `PluginConfigStore`（`config/plugins/<id>.json`）。

use super::manifest::PluginManifest;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};

/// UI / 配置注册树节点。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegistryNode {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub config_file: Option<String>,
    #[serde(default)]
    pub config_schema: Option<serde_json::Value>,
    #[serde(default)]
    pub children: Vec<RegistryNode>,
}

/// 主程序统一 UI / 配置注册树（插件配置动态挂载于 `core.settings.plugins`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegistryTree {
    pub root: Vec<RegistryNode>,
}

impl Default for RegistryTree {
    fn default() -> Self {
        Self::new()
    }
}

impl RegistryTree {
    /// 创建包含主程序默认核心节点（日志、设置、浏览器、关于）的注册树。
    pub fn new() -> Self {
        Self {
            root: vec![
                RegistryNode {
                    id: "core.logs".to_string(),
                    label: "日志".to_string(),
                    config_file: None,
                    config_schema: None,
                    children: vec![],
                },
                RegistryNode {
                    id: "core.settings".to_string(),
                    label: "设置".to_string(),
                    config_file: None,
                    config_schema: None,
                    children: vec![
                        RegistryNode {
                            id: "core.settings.ui".to_string(),
                            label: "界面设置".to_string(),
                            config_file: None,
                            config_schema: None,
                            children: vec![],
                        },
                        RegistryNode {
                            id: "core.settings.config".to_string(),
                            label: "配置设置".to_string(),
                            config_file: None,
                            config_schema: None,
                            children: vec![
                                RegistryNode {
                                    id: "core.settings.config.setting".to_string(),
                                    label: "setting.json".to_string(),
                                    config_file: Some("setting.json".to_string()),
                                    config_schema: None,
                                    children: vec![],
                                },
                                RegistryNode {
                                    id: "core.settings.config.zone".to_string(),
                                    label: "zone_setting.json".to_string(),
                                    config_file: Some("zone_setting.json".to_string()),
                                    config_schema: None,
                                    children: vec![],
                                },
                            ],
                        },
                        RegistryNode {
                            id: "core.settings.plugins".to_string(),
                            label: "插件配置".to_string(),
                            config_file: None,
                            config_schema: None,
                            children: vec![],
                        },
                    ],
                },
                RegistryNode {
                    id: "core.browser".to_string(),
                    label: "浏览器".to_string(),
                    config_file: None,
                    config_schema: None,
                    children: vec![],
                },
                RegistryNode {
                    id: "core.about".to_string(),
                    label: "关于".to_string(),
                    config_file: None,
                    config_schema: None,
                    children: vec![],
                },
            ],
        }
    }

    /// 在 `设置 -> 插件配置`（`core.settings.plugins`）下注册或更新插件配置节点。
    pub fn register_plugin_config_node(
        &mut self,
        plugin_id: &str,
        label: &str,
        config_schema: Option<serde_json::Value>,
    ) {
        let Some(settings) = self.root.iter_mut().find(|n| n.id == "core.settings") else {
            return;
        };
        let Some(plugins_group) = settings
            .children
            .iter_mut()
            .find(|n| n.id == "core.settings.plugins")
        else {
            return;
        };
        let node_id = format!("core.settings.plugins.{plugin_id}");
        let node = RegistryNode {
            id: node_id.clone(),
            label: label.to_string(),
            config_file: Some(format!("config/plugins/{plugin_id}.json")),
            config_schema,
            children: vec![],
        };
        if let Some(existing) = plugins_group.children.iter_mut().find(|n| n.id == node_id) {
            *existing = node;
        } else {
            plugins_group.children.push(node);
        }
    }
}

/// 后台事务触发类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    Interval,
    Manual,
    Rescan,
}

impl TaskKind {
    fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "interval" => Self::Interval,
            "rescan" => Self::Rescan,
            _ => Self::Manual,
        }
    }
}

/// `TaskRegistry` 中的单条任务声明。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskEntry {
    pub task_id: String,
    pub plugin_id: String,
    pub kind: TaskKind,
    pub interval_secs: u64,
    pub timeout_secs: u64,
    pub enabled: bool,
}

/// 统一后台事务调度表。
#[derive(Debug, Clone, Default)]
pub struct TaskRegistry {
    tasks: BTreeMap<String, TaskEntry>,
}

impl TaskRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, entry: TaskEntry) {
        self.tasks.insert(entry.task_id.clone(), entry);
    }

    pub fn list(&self) -> Vec<TaskEntry> {
        self.tasks.values().cloned().collect()
    }

    pub fn get(&self, task_id: &str) -> Option<&TaskEntry> {
        self.tasks.get(task_id)
    }

    pub fn unregister_plugin(&mut self, plugin_id: &str) {
        self.tasks.retain(|_, v| v.plugin_id != plugin_id);
    }
}

/// 数据输入权限表：控制每个 `plugin_id` 允许写入的标准数据类型。
#[derive(Debug, Clone, Default)]
pub struct IngestRegistry {
    allowed: BTreeMap<String, BTreeSet<String>>,
}

impl IngestRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_types<I, S>(&mut self, plugin_id: &str, types: I)
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let set = self
            .allowed
            .entry(plugin_id.trim().to_string())
            .or_default();
        for t in types {
            let norm = t.as_ref().trim().to_ascii_lowercase();
            if matches!(norm.as_str(), "moment" | "diary" | "album") {
                set.insert(norm);
            }
        }
    }

    pub fn can_ingest(&self, plugin_id: &str, kind: &str) -> bool {
        let norm = kind.trim().to_ascii_lowercase();
        self.allowed
            .get(plugin_id.trim())
            .map(|set| set.contains(&norm))
            .unwrap_or(false)
    }
}

/// 独立插件配置存储（`config/plugins/<plugin_id>.json`）。
#[derive(Debug, Clone)]
pub struct PluginConfigStore {
    root_dir: PathBuf,
}

impl Default for PluginConfigStore {
    fn default() -> Self {
        Self::new(PathBuf::from("config").join("plugins"))
    }
}

impl PluginConfigStore {
    pub fn new(root_dir: impl Into<PathBuf>) -> Self {
        Self {
            root_dir: root_dir.into(),
        }
    }

    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    fn config_path(&self, plugin_id: &str) -> Result<PathBuf, String> {
        let id = plugin_id.trim();
        if !crate::is_safe_path_segment(id) || id.contains('.') {
            return Err(format!("非法 plugin_id: {plugin_id}"));
        }
        Ok(self.root_dir.join(format!("{id}.json")))
    }

    /// 读取插件独立配置（文件不存在时返回空对象 `{}`）。
    pub async fn read(&self, plugin_id: &str) -> Result<serde_json::Value, String> {
        let path = self.config_path(plugin_id)?;
        match tokio::fs::read_to_string(&path).await {
            Ok(raw) => serde_json::from_str(&raw)
                .map_err(|e| format!("解析插件配置 {plugin_id}.json 失败: {e}")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(serde_json::json!({})),
            Err(e) => Err(format!("读取插件配置 {plugin_id}.json 失败: {e}")),
        }
    }

    /// 写入插件独立配置（要求顶层为 JSON Object，大小 <= 256 KiB，采用临时文件 + fsync + rename 原子替换）。
    pub async fn write(&self, plugin_id: &str, value: &serde_json::Value) -> Result<(), String> {
        const MAX_PLUGIN_CONFIG_BYTES: usize = 256 * 1024;
        if !value.is_object() {
            return Err("插件配置顶层必须是 JSON 对象".to_string());
        }
        let path = self.config_path(plugin_id)?;
        let text =
            serde_json::to_string_pretty(value).map_err(|e| format!("序列化插件配置失败: {e}"))?;
        if text.len() > MAX_PLUGIN_CONFIG_BYTES {
            return Err(format!(
                "插件配置大小 {} 字节超过上限 {} 字节",
                text.len(),
                MAX_PLUGIN_CONFIG_BYTES
            ));
        }
        tokio::fs::create_dir_all(&self.root_dir)
            .await
            .map_err(|e| format!("创建插件配置目录失败: {e}"))?;
        let tmp_name = format!(
            ".{}.{}.tmp",
            plugin_id.trim(),
            uuid::Uuid::new_v4().simple()
        );
        let tmp_path = self.root_dir.join(tmp_name);
        {
            use tokio::io::AsyncWriteExt;
            let mut file = tokio::fs::File::create(&tmp_path)
                .await
                .map_err(|e| format!("创建临时插件配置 {plugin_id}.json 失败: {e}"))?;
            if let Err(e) = file.write_all(text.as_bytes()).await {
                let _ = tokio::fs::remove_file(&tmp_path).await;
                return Err(format!("写入临时插件配置 {plugin_id}.json 失败: {e}"));
            }
            if let Err(e) = file.sync_all().await {
                let _ = tokio::fs::remove_file(&tmp_path).await;
                return Err(format!("刷盘插件配置 {plugin_id}.json 失败: {e}"));
            }
        }
        if let Err(e) = tokio::fs::rename(&tmp_path, &path).await {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            return Err(format!("原子替换插件配置 {plugin_id}.json 失败: {e}"));
        }
        Ok(())
    }
}

/// 挂载于 `AppState` 的线程安全插件运行时注册表容器。
#[derive(Clone, Default)]
pub struct PluginRuntime {
    inner: Arc<RwLock<PluginRuntimeInner>>,
    pub config_store: PluginConfigStore,
}

#[derive(Default)]
struct PluginRuntimeInner {
    tree: RegistryTree,
    tasks: TaskRegistry,
    ingest: IngestRegistry,
    load_report: super::loader::PluginLoadReport,
}

impl PluginRuntime {
    pub fn new(config_dir: impl Into<PathBuf>) -> Self {
        Self {
            inner: Arc::new(RwLock::new(PluginRuntimeInner::default())),
            config_store: PluginConfigStore::new(config_dir),
        }
    }

    /// 注册一个已通过合法性校验的插件清单到 UI 树、事务表与输入表。
    pub fn register_manifest(&self, manifest: &PluginManifest, display_label: &str) {
        let Ok(mut guard) = self.inner.write() else {
            return;
        };
        guard.tree.register_plugin_config_node(
            &manifest.id,
            display_label,
            manifest.config_schema.clone(),
        );
        guard
            .ingest
            .register_types(&manifest.id, &manifest.ingest_types);
        for task in &manifest.tasks {
            guard.tasks.register(TaskEntry {
                task_id: task.task_id.clone(),
                plugin_id: manifest.id.clone(),
                kind: TaskKind::parse(&task.kind),
                interval_secs: task.interval_secs,
                timeout_secs: task.timeout_secs,
                enabled: task.enabled,
            });
        }
    }

    /// 注册内置默认同步源的逻辑节点（保持与 `core.settings.plugins` 对齐）。
    pub fn register_builtin_defaults(&self) {
        let Ok(mut guard) = self.inner.write() else {
            return;
        };
        guard.ingest.register_types("x", ["moment"]);
        guard
            .ingest
            .register_types("qzone", ["moment", "diary", "album"]);
        guard
            .tree
            .register_plugin_config_node("x", "X (Twitter)", None);
        guard
            .tree
            .register_plugin_config_node("qzone", "QQ 空间", None);
        guard.tasks.register(TaskEntry {
            task_id: "x:incremental".to_string(),
            plugin_id: "x".to_string(),
            kind: TaskKind::Interval,
            interval_secs: 600,
            timeout_secs: 120,
            enabled: crate::config::enable_sync(),
        });
        guard.tasks.register(TaskEntry {
            task_id: "qzone:incremental".to_string(),
            plugin_id: "qzone".to_string(),
            kind: TaskKind::Interval,
            interval_secs: 900,
            timeout_secs: 180,
            enabled: crate::config::qzone_sync_enabled(),
        });
    }

    pub fn snapshot_tree(&self) -> RegistryTree {
        self.inner
            .read()
            .map(|g| g.tree.clone())
            .unwrap_or_default()
    }

    pub fn snapshot_tasks(&self) -> Vec<TaskEntry> {
        self.inner
            .read()
            .map(|g| g.tasks.list())
            .unwrap_or_default()
    }

    pub fn can_ingest(&self, plugin_id: &str, kind: &str) -> bool {
        self.inner
            .read()
            .map(|g| g.ingest.can_ingest(plugin_id, kind))
            .unwrap_or(false)
    }

    pub fn set_load_report(&self, report: super::loader::PluginLoadReport) {
        if let Ok(mut guard) = self.inner.write() {
            guard.load_report = report;
        }
    }

    pub fn snapshot_load_report(&self) -> super::loader::PluginLoadReport {
        self.inner
            .read()
            .map(|g| g.load_report.clone())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_tree_mounts_plugins_under_settings() {
        let mut tree = RegistryTree::new();
        tree.register_plugin_config_node(
            "demo-plugin",
            "Demo Plugin",
            Some(serde_json::json!({"type": "object"})),
        );
        let settings = tree.root.iter().find(|n| n.id == "core.settings").unwrap();
        let plugins = settings
            .children
            .iter()
            .find(|n| n.id == "core.settings.plugins")
            .unwrap();
        assert_eq!(plugins.children.len(), 1);
        assert_eq!(plugins.children[0].id, "core.settings.plugins.demo-plugin");
        assert_eq!(
            plugins.children[0].config_file.as_deref(),
            Some("config/plugins/demo-plugin.json")
        );
    }

    #[tokio::test]
    async fn plugin_config_store_roundtrip_and_path_traversal_rejection() {
        let root = std::env::temp_dir().join(format!(
            "sanctuary-plugin-cfg-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let store = PluginConfigStore::new(&root);

        assert_eq!(store.read("x-sync").await.unwrap(), serde_json::json!({}));
        let cfg = serde_json::json!({"interval_secs": 300, "enabled": true});
        store.write("x-sync", &cfg).await.unwrap();
        assert_eq!(store.read("x-sync").await.unwrap(), cfg);

        assert!(store.write("../escape", &cfg).await.is_err());
        assert!(store.write("bad.name", &cfg).await.is_err());
        assert!(
            store
                .write("x-sync", &serde_json::json!(["not-an-object"]))
                .await
                .is_err()
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
