//! Sanctuary Core v2.0 插件化运行时底座（Phase 1 & Phase 2）。
//!
//! - [`manifest`]：插件清单、UUIDv7 强身份门禁与四步归并筛选；
//! - [`ingest`]：平台无关 `MomentInput` / `QuoteCard` / `MomentBatch` 契约与 `ContentSink` 熔断入库；
//! - [`registry`]：`RegistryTree`（UI / 配置树）、`TaskRegistry`、`IngestRegistry` 与独立 `PluginConfigStore`。

pub mod ingest;
pub mod manifest;
pub mod registry;

pub use ingest::{
    ContentFormat, ContentSink, IngestReport, MediaInput, MediaKind, MomentBatch, MomentInput,
    MomentOp, QuoteCard, quote_card_from_quoted_tweet,
};
pub use manifest::{
    MergeReport, NameConflictPolicy, PluginDependency, PluginManifest, PluginTaskSpec,
    ResolvedPlugin, SemVer, is_valid_uuidv7, merge_and_deduplicate_manifests,
};
pub use registry::{
    IngestRegistry, PluginConfigStore, PluginRuntime, RegistryNode, RegistryTree, TaskEntry,
    TaskKind, TaskRegistry,
};
