//! Sanctuary Core v2.0 插件化运行时底座（Phase 1–3）。
//!
//! - [`manifest`]：插件清单、UUIDv7 强身份门禁与四步归并筛选；
//! - [`ingest`]：平台无关 `MomentInput` / `QuoteCard` / `MomentBatch` 契约与 `ContentSink` 熔断入库；
//! - [`registry`]：`RegistryTree`（UI / 配置树）、`TaskRegistry`、`IngestRegistry` 与独立 `PluginConfigStore`；
//! - [`capabilities`]：宿主受控能力层（`http-client`、`kv-state`、`content-sink`、`logger`）；
//! - [`loader`]：`plugins/` 目录扫描与 L1–L4 四级安全门禁；
//! - [`scheduler`]：`TaskRegistry` 真实后台任务调度器（单插件互斥锁、超时中止、指数退避）；
//! - `wasm_host`（启用 `wasm-plugins` 特性）：`wasmtime` Component Model（WIT）沙箱执行引擎。

pub mod capabilities;
pub mod ingest;
pub mod loader;
pub mod manifest;
pub mod registry;
pub mod scheduler;
#[cfg(feature = "wasm-plugins")]
pub mod wasm_host;

pub use capabilities::{HostContentSink, HostHttpClient, HostKvState, PluginCapabilities};
pub use ingest::{
    ContentFormat, ContentSink, IngestReport, MediaInput, MediaKind, MomentBatch, MomentInput,
    MomentOp, QuoteCard, quote_card_from_quoted_tweet,
};
pub use loader::{
    LoadedPluginMode, LoadedPluginRecord, MAX_PLUGIN_WASM_BYTES, PluginLoadReport,
    check_single_plugin_dir, compute_sha256_hex, pack_plugin_dir, scan_and_load_plugin_dirs,
    scan_and_load_plugins_dir,
};
pub use manifest::{
    MergeReport, NameConflictPolicy, PluginDependency, PluginManifest, PluginTaskSpec,
    ResolvedPlugin, SemVer, is_valid_uuidv7, merge_and_deduplicate_manifests,
};
pub use registry::{
    IngestRegistry, PluginConfigStore, PluginRuntime, RegistryNode, RegistryTree, TaskEntry,
    TaskKind, TaskRegistry,
};
pub use scheduler::{
    PluginScheduler, PluginTaskExecutor, TaskExecutionRecord, TaskRunStatus, compute_backoff_secs,
};
#[cfg(feature = "wasm-plugins")]
pub use wasm_host::{WasmLimits, WasmPluginEngine, audit_component_imports_and_exports};
