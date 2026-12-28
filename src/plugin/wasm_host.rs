//! `wasmtime` WebAssembly Component Model（WIT）宿主运行时与三级/四级沙箱门禁。
//!
//! 仅在启用 `wasm-plugins` 特性时编译；无头极简构建（`--no-default-features`）可将其彻底剥离。

mod wit_bindings {
    wasmtime::component::bindgen!({
        path: "crates/sanctuary-plugin-sdk/wit",
        world: "sync-plugin",
    });
}

use super::{capabilities::PluginCapabilities, manifest::PluginManifest};
use sanctuary_plugin_sdk::{
    ContentFormat, ContentSinkClient, HttpClient, HttpError, HttpHeader, HttpMethod, HttpRequest,
    IngestReport, KvState, LogLevel, MediaInput, MediaKind, MomentBatch, MomentInput, MomentOp,
    PluginDescriptor, PluginLogger, QuoteCard, TaskContext, TaskKind, TaskOutcome, TaskSpec,
};
use std::collections::BTreeSet;
use wasmtime::{
    Config, Engine, Store, StoreLimits, StoreLimitsBuilder,
    component::{Component, HasSelf, Linker, ResourceTable},
};
use wasmtime_wasi::{WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};
use wit_bindings::SyncPlugin;
use wit_bindings::sanctuary::plugin::types as wit_types;

/// Wasmtime epoch 抢占心跳间隔（100ms / tick）。
const EPOCH_TICK_INTERVAL_MS: u64 = 100;

/// 单次 Wasm 沙箱执行的资源上限（CPU Fuel、Epoch 抢占截断与线性内存/表/实例上限）。
#[derive(Debug, Clone, Copy)]
pub struct WasmLimits {
    pub describe_fuel: u64,
    pub task_fuel: u64,
    pub describe_epoch_ticks: u64,
    pub task_epoch_ticks: u64,
    pub max_memory_bytes: usize,
    pub max_table_elements: usize,
    pub max_instances: usize,
}

impl Default for WasmLimits {
    fn default() -> Self {
        Self {
            describe_fuel: 20_000_000,
            task_fuel: 500_000_000,
            describe_epoch_ticks: 50,
            task_epoch_ticks: 300,
            max_memory_bytes: 32 * 1024 * 1024,
            max_table_elements: 10_000,
            max_instances: 10,
        }
    }
}

/// 允许 Rust `std` 编译为 `wasm32-wasip2` 时引入的最小无权 WASI p2 运行时桩接口。
///
/// 宿主通过空 `WasiCtxBuilder::new().build()` 绑定（零预打开目录、零继承环境变量、零网络套接字），
/// 严格禁止 `wasi:sockets/*`、`wasi:http/*` 及任何未授权外部导入。
fn is_allowed_sandboxed_wasi_import(imp: &str) -> bool {
    let base = imp.split('@').next().unwrap_or(imp).trim();
    matches!(
        base,
        "wasi:io/error"
            | "wasi:io/poll"
            | "wasi:io/streams"
            | "wasi:clocks/monotonic-clock"
            | "wasi:clocks/wall-clock"
            | "wasi:random/random"
            | "wasi:random/insecure"
            | "wasi:random/insecure-seed"
            | "wasi:cli/environment"
            | "wasi:cli/exit"
            | "wasi:cli/stdin"
            | "wasi:cli/stdout"
            | "wasi:cli/stderr"
            | "wasi:cli/terminal-input"
            | "wasi:cli/terminal-output"
            | "wasi:cli/terminal-stdin"
            | "wasi:cli/terminal-stdout"
            | "wasi:cli/terminal-stderr"
            | "wasi:filesystem/types"
            | "wasi:filesystem/preopens"
    )
}

/// 纯函数形式的 L3 静态导入/导出权限审计（便于在宿主与单元测试中复用）。
pub fn audit_component_imports_and_exports(
    imports: &[String],
    exports: &[String],
    declared_permissions: &[String],
) -> Result<(), String> {
    let perms: BTreeSet<String> = declared_permissions
        .iter()
        .map(|p| p.trim().to_ascii_lowercase())
        .filter(|p| !p.is_empty())
        .collect();

    for imp in imports {
        if let Some(rest) = imp.strip_prefix("sanctuary:plugin/") {
            let iface = rest.split('@').next().unwrap_or(rest).trim();
            match iface {
                "types" | "logger" => {}
                "http-client" | "kv-state" | "content-sink" => {
                    if !perms.contains(iface) {
                        return Err(format!(
                            "L3 静态权限审计失败：Wasm 组件导入了 `sanctuary:plugin/{iface}`，但 plugin.toml 的 permissions 未声明 \"{iface}\""
                        ));
                    }
                }
                other => {
                    return Err(format!(
                        "L3 静态权限审计失败：不支持的插件能力接口 `sanctuary:plugin/{other}`"
                    ));
                }
            }
        } else if is_allowed_sandboxed_wasi_import(imp) {
            // 仅绑定至零权限空 WasiCtx（无预打开目录、无环境变量、无套接字）
        } else {
            return Err(format!(
                "L3 静态权限审计失败：禁止导入未授权的外部接口 `{imp}`"
            ));
        }
    }

    let export_set: BTreeSet<&str> = exports.iter().map(|s| s.as_str()).collect();
    for required in ["describe", "run-task"] {
        if !export_set.contains(required) {
            return Err(format!(
                "L3 静态导出校验失败：Wasm 组件缺少必需的导出函数 `{required}`"
            ));
        }
    }
    Ok(())
}

struct WasmPluginState {
    limits: StoreLimits,
    wasi: WasiCtx,
    table: ResourceTable,
    plugin_name: String,
    capabilities: Option<PluginCapabilities>,
}

impl WasmPluginState {
    fn describe_only(plugin_name: impl Into<String>, limits: StoreLimits) -> Self {
        Self {
            limits,
            wasi: WasiCtxBuilder::new().build(),
            table: ResourceTable::new(),
            plugin_name: plugin_name.into(),
            capabilities: None,
        }
    }

    fn with_capabilities(capabilities: PluginCapabilities, limits: StoreLimits) -> Self {
        let plugin_name = capabilities.plugin_name.clone();
        Self {
            limits,
            wasi: WasiCtxBuilder::new().build(),
            table: ResourceTable::new(),
            plugin_name,
            capabilities: Some(capabilities),
        }
    }
}

impl WasiView for WasmPluginState {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

impl wit_bindings::sanctuary::plugin::types::Host for WasmPluginState {}

impl wit_bindings::sanctuary::plugin::http_client::Host for WasmPluginState {
    fn send(
        &mut self,
        req: wit_types::HttpRequest,
    ) -> Result<wit_types::HttpResponse, wit_types::HttpError> {
        let Some(caps) = &self.capabilities else {
            return Err(wit_types::HttpError::DomainNotAllowed(
                "describe() 阶段禁止发起网络请求".to_string(),
            ));
        };
        let sdk_req = HttpRequest {
            method: match req.method {
                wit_types::HttpMethod::Get => HttpMethod::Get,
                wit_types::HttpMethod::Post => HttpMethod::Post,
                wit_types::HttpMethod::Put => HttpMethod::Put,
                wit_types::HttpMethod::Delete => HttpMethod::Delete,
                wit_types::HttpMethod::Head => HttpMethod::Head,
            },
            url: req.url,
            headers: req
                .headers
                .into_iter()
                .map(|h| HttpHeader {
                    name: h.name,
                    value: h.value,
                })
                .collect(),
            body: req.body,
            timeout_ms: req.timeout_ms,
        };
        match caps.send(&sdk_req) {
            Ok(resp) => Ok(wit_types::HttpResponse {
                status: resp.status,
                headers: resp
                    .headers
                    .into_iter()
                    .map(|h| wit_types::HttpHeader {
                        name: h.name,
                        value: h.value,
                    })
                    .collect(),
                body: resp.body,
            }),
            Err(err) => Err(match err {
                HttpError::DomainNotAllowed(s) => wit_types::HttpError::DomainNotAllowed(s),
                HttpError::SsrfBlocked(s) => wit_types::HttpError::SsrfBlocked(s),
                HttpError::InvalidUrl(s) => wit_types::HttpError::InvalidUrl(s),
                HttpError::Timeout(s) => wit_types::HttpError::Timeout(s),
                HttpError::ResponseTooLarge(n) => wit_types::HttpError::ResponseTooLarge(n),
                HttpError::Network(s) => wit_types::HttpError::Network(s),
            }),
        }
    }
}

impl wit_bindings::sanctuary::plugin::kv_state::Host for WasmPluginState {
    fn get(&mut self, key: String) -> Result<Option<String>, String> {
        let Some(caps) = &self.capabilities else {
            return Err("describe() 阶段禁止访问 kv-state".to_string());
        };
        caps.get(&key)
    }

    fn set(&mut self, key: String, value: String) -> Result<(), String> {
        let Some(caps) = &self.capabilities else {
            return Err("describe() 阶段禁止写入 kv-state".to_string());
        };
        caps.set(&key, &value)
    }

    fn delete(&mut self, key: String) -> Result<bool, String> {
        let Some(caps) = &self.capabilities else {
            return Err("describe() 阶段禁止删除 kv-state".to_string());
        };
        caps.delete(&key)
    }

    fn list_keys(&mut self, prefix: Option<String>) -> Result<Vec<String>, String> {
        let Some(caps) = &self.capabilities else {
            return Err("describe() 阶段禁止枚举 kv-state".to_string());
        };
        caps.list_keys(prefix.as_deref())
    }
}

impl wit_bindings::sanctuary::plugin::content_sink::Host for WasmPluginState {
    fn apply_moment_batch(
        &mut self,
        batch: wit_types::MomentBatch,
    ) -> Result<wit_types::IngestReport, String> {
        let Some(caps) = &self.capabilities else {
            return Err("describe() 阶段禁止写入 content-sink".to_string());
        };
        let sdk_batch = from_wit_moment_batch(batch);
        let report = caps.apply_moment_batch(sdk_batch)?;
        Ok(to_wit_ingest_report(report))
    }
}

impl wit_bindings::sanctuary::plugin::logger::Host for WasmPluginState {
    fn log(&mut self, level: wit_types::LogLevel, message: String) {
        let sdk_level = match level {
            wit_types::LogLevel::Debug => LogLevel::Debug,
            wit_types::LogLevel::Info => LogLevel::Info,
            wit_types::LogLevel::Warn => LogLevel::Warn,
            wit_types::LogLevel::Error => LogLevel::Error,
        };
        if let Some(caps) = &self.capabilities {
            caps.log(sdk_level, &message);
        } else {
            let formatted = format!("[plugin:{}] {}", self.plugin_name, message);
            match sdk_level {
                LogLevel::Debug | LogLevel::Info => crate::logger::info(formatted),
                LogLevel::Warn => crate::logger::warn(formatted),
                LogLevel::Error => crate::logger::error(formatted),
            }
        }
    }
}

fn from_wit_media(m: wit_types::MediaInput) -> MediaInput {
    MediaInput {
        kind: match m.kind {
            wit_types::MediaKind::Image => MediaKind::Image,
            wit_types::MediaKind::Video => MediaKind::Video,
            wit_types::MediaKind::Audio => MediaKind::Audio,
        },
        remote_url: m.remote_url,
        referer: m.referer,
        use_browser_cookies: m.use_browser_cookies,
        alt: m.alt,
    }
}

fn from_wit_quote(q: wit_types::QuoteCard) -> QuoteCard {
    QuoteCard {
        external_id: q.external_id,
        author_name: q.author_name,
        author_handle: q.author_handle,
        author_avatar_url: q.author_avatar_url,
        text: q.text,
        media: q.media.into_iter().map(from_wit_media).collect(),
        created_at: q.created_at,
        source_url: q.source_url,
        nested_quote_json: q.nested_quote_json,
    }
}

fn from_wit_moment_batch(b: wit_types::MomentBatch) -> MomentBatch {
    MomentBatch {
        ops: b
            .ops
            .into_iter()
            .map(|op| match op {
                wit_types::MomentOp::Upsert(m) => MomentOp::Upsert(Box::new(MomentInput {
                    external_id: m.external_id,
                    text: m.text,
                    format: match m.format {
                        wit_types::ContentFormat::PlainText => ContentFormat::PlainText,
                        wit_types::ContentFormat::Markdown => ContentFormat::Markdown,
                    },
                    media: m.media.into_iter().map(from_wit_media).collect(),
                    quote: m.quote.map(from_wit_quote),
                    tags: m.tags,
                    created_at: m.created_at,
                    updated_at: m.updated_at,
                    external_url: m.external_url,
                    remote_signature: m.remote_signature,
                })),
                wit_types::MomentOp::DeleteByExternalId(id) => MomentOp::DeleteByExternalId(id),
            })
            .collect(),
        complete_scan: b.complete_scan,
        window_min_ts: b.window_min_ts,
        alive_external_ids: b.alive_external_ids,
    }
}

fn to_wit_ingest_report(r: IngestReport) -> wit_types::IngestReport {
    wit_types::IngestReport {
        inserted: r.inserted as u64,
        updated: r.updated as u64,
        deleted: r.deleted as u64,
        circuit_breaker_triggered: r.circuit_breaker_triggered,
        message: r.message,
    }
}

fn from_wit_ingest_report(r: wit_types::IngestReport) -> IngestReport {
    IngestReport {
        inserted: r.inserted as usize,
        updated: r.updated as usize,
        deleted: r.deleted as usize,
        circuit_breaker_triggered: r.circuit_breaker_triggered,
        message: r.message,
    }
}

fn from_wit_descriptor(d: wit_types::PluginDescriptor) -> PluginDescriptor {
    PluginDescriptor {
        config_schema_json: d.config_schema_json,
        ingest_types: d.ingest_types,
        tasks: d
            .tasks
            .into_iter()
            .map(|t| TaskSpec {
                task_id: t.task_id,
                kind: match t.kind {
                    wit_types::TaskKind::Interval => TaskKind::Interval,
                    wit_types::TaskKind::Manual => TaskKind::Manual,
                    wit_types::TaskKind::Rescan => TaskKind::Rescan,
                },
                interval_secs: t.interval_secs,
                timeout_secs: t.timeout_secs,
                enabled: t.enabled,
            })
            .collect(),
    }
}

/// 宿主 `wasmtime` Component Model 引擎封装。
#[derive(Clone)]
pub struct WasmPluginEngine {
    engine: Engine,
    limits: WasmLimits,
}

struct EpochTickerGuard(tokio::task::JoinHandle<()>);

impl Drop for EpochTickerGuard {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl WasmPluginEngine {
    pub fn new(limits: WasmLimits) -> Result<Self, String> {
        let mut config = Config::new();
        config.wasm_component_model(true);
        config.consume_fuel(true);
        config.epoch_interruption(true);
        let engine = Engine::new(&config).map_err(|e| format!("初始化 Wasmtime 引擎失败: {e}"))?;
        Ok(Self { engine, limits })
    }

    /// 主动推进引擎 epoch（用于外部定时器或测试触发抢占中断）。
    pub fn increment_epoch(&self) {
        self.engine.increment_epoch();
    }

    fn start_scoped_epoch_ticker(&self) -> EpochTickerGuard {
        let engine = self.engine.clone();
        let handle = tokio::spawn(async move {
            let mut ticker =
                tokio::time::interval(std::time::Duration::from_millis(EPOCH_TICK_INTERVAL_MS));
            ticker.tick().await;
            loop {
                ticker.tick().await;
                engine.increment_epoch();
            }
        });
        EpochTickerGuard(handle)
    }

    fn ticks_for_timeout(timeout: std::time::Duration) -> u64 {
        let ms = timeout.as_millis() as u64;
        ms.div_ceil(EPOCH_TICK_INTERVAL_MS).max(1)
    }

    fn build_store_limits(&self) -> StoreLimits {
        StoreLimitsBuilder::new()
            .memory_size(self.limits.max_memory_bytes)
            .table_elements(self.limits.max_table_elements)
            .instances(self.limits.max_instances)
            .build()
    }

    fn build_linker(&self) -> Result<Linker<WasmPluginState>, String> {
        let mut linker = Linker::new(&self.engine);
        wasmtime_wasi::p2::add_to_linker_sync(&mut linker)
            .map_err(|e| format!("注册零权限 WASI p2 沙箱到 Linker 失败: {e}"))?;
        SyncPlugin::add_to_linker::<_, HasSelf<_>>(&mut linker, |state| state)
            .map_err(|e| format!("注册 WIT 宿主能力到 Linker 失败: {e}"))?;
        Ok(linker)
    }

    /// L3：编译 Wasm Component 并静态审计导入权限与必需导出。
    pub fn compile_and_audit(
        &self,
        wasm_bytes: &[u8],
        manifest: &PluginManifest,
    ) -> Result<Component, String> {
        let component = Component::from_binary(&self.engine, wasm_bytes)
            .map_err(|e| format!("L3 解析 Wasm Component 二进制失败: {e}"))?;
        let ty = component.component_type();
        let imports: Vec<String> = ty
            .imports(&self.engine)
            .map(|(name, _)| name.to_string())
            .collect();
        let exports: Vec<String> = ty
            .exports(&self.engine)
            .map(|(name, _)| name.to_string())
            .collect();
        audit_component_imports_and_exports(&imports, &exports, &manifest.permissions)?;
        Ok(component)
    }

    /// L4：在 CPU Fuel、Epoch 抢占与内存上限沙箱中实例化并调用 `describe()`。
    pub fn describe_sandboxed(
        &self,
        component: &Component,
        plugin_name: &str,
    ) -> Result<PluginDescriptor, String> {
        self.describe_sandboxed_with_epoch(component, plugin_name, self.limits.describe_epoch_ticks)
    }

    fn describe_sandboxed_with_epoch(
        &self,
        component: &Component,
        plugin_name: &str,
        epoch_ticks: u64,
    ) -> Result<PluginDescriptor, String> {
        let linker = self.build_linker()?;
        let mut store = Store::new(
            &self.engine,
            WasmPluginState::describe_only(plugin_name, self.build_store_limits()),
        );
        store.limiter(|s| &mut s.limits);
        store.set_epoch_deadline(epoch_ticks.max(1));
        store
            .set_fuel(self.limits.describe_fuel)
            .map_err(|e| format!("注入 describe Fuel 失败: {e}"))?;

        let instance = SyncPlugin::instantiate(&mut store, component, &linker)
            .map_err(|e| format!("L4 沙箱实例化失败: {e}"))?;
        let desc = instance
            .call_describe(&mut store)
            .map_err(|e| format!("L4 调用 describe() 失败或超限: {e}"))?;
        Ok(from_wit_descriptor(desc))
    }

    /// 在 `spawn_blocking` 独立线程与 Epoch 抢占超时保护下异步执行 `describe()`。
    pub async fn describe_sandboxed_async(
        &self,
        component: Component,
        plugin_name: String,
        timeout: std::time::Duration,
    ) -> Result<PluginDescriptor, String> {
        let engine = self.clone();
        let ticks = Self::ticks_for_timeout(timeout);
        let _ticker = self.start_scoped_epoch_ticker();
        tokio::task::spawn_blocking(move || {
            engine.describe_sandboxed_with_epoch(&component, &plugin_name, ticks)
        })
        .await
        .map_err(|e| format!("L4 Wasm 执行线程异常: {e}"))?
    }

    /// 在 CPU Fuel、Epoch 抢占与内存上限沙箱中运行插件单次 `run-task`。
    pub fn run_task_sandboxed(
        &self,
        component: &Component,
        capabilities: PluginCapabilities,
        ctx: &TaskContext,
    ) -> Result<TaskOutcome, String> {
        self.run_task_sandboxed_with_epoch(
            component,
            capabilities,
            ctx,
            self.limits.task_epoch_ticks,
        )
    }

    fn run_task_sandboxed_with_epoch(
        &self,
        component: &Component,
        capabilities: PluginCapabilities,
        ctx: &TaskContext,
        epoch_ticks: u64,
    ) -> Result<TaskOutcome, String> {
        let linker = self.build_linker()?;
        let mut store = Store::new(
            &self.engine,
            WasmPluginState::with_capabilities(capabilities, self.build_store_limits()),
        );
        store.limiter(|s| &mut s.limits);
        store.set_epoch_deadline(epoch_ticks.max(1));
        store
            .set_fuel(self.limits.task_fuel)
            .map_err(|e| format!("注入 run-task Fuel 失败: {e}"))?;

        let instance = SyncPlugin::instantiate(&mut store, component, &linker)
            .map_err(|e| format!("Wasm 沙箱实例化失败: {e}"))?;
        let wit_ctx = wit_types::TaskContext {
            task_id: ctx.task_id.clone(),
            kind: match ctx.kind {
                TaskKind::Interval => wit_types::TaskKind::Interval,
                TaskKind::Manual => wit_types::TaskKind::Manual,
                TaskKind::Rescan => wit_types::TaskKind::Rescan,
            },
            config_json: ctx.config_json.clone(),
            dry_run: ctx.dry_run,
            triggered_at: ctx.triggered_at,
        };
        let res = instance
            .call_run_task(&mut store, &wit_ctx)
            .map_err(|e| format!("Wasm 插件运行异常或超出 Fuel/Epoch/内存上限: {e}"))?;
        match res {
            Ok(outcome) => Ok(TaskOutcome {
                summary: outcome.summary,
                ingest: outcome.ingest.map(from_wit_ingest_report),
            }),
            Err(plugin_err) => Err(plugin_err),
        }
    }

    /// 在 `spawn_blocking` 独立线程与 Epoch 抢占超时保护下异步执行 `run-task`（不阻塞 Tokio worker）。
    pub async fn run_task_sandboxed_async(
        &self,
        component: Component,
        capabilities: PluginCapabilities,
        ctx: TaskContext,
        timeout: std::time::Duration,
    ) -> Result<TaskOutcome, String> {
        let engine = self.clone();
        let ticks = Self::ticks_for_timeout(timeout);
        let _ticker = self.start_scoped_epoch_ticker();
        tokio::task::spawn_blocking(move || {
            engine.run_task_sandboxed_with_epoch(&component, capabilities, &ctx, ticks)
        })
        .await
        .map_err(|e| format!("Wasm 任务执行线程异常: {e}"))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l3_audit_blocks_undeclared_capabilities_and_unauthorized_imports() {
        let imports = vec![
            "sanctuary:plugin/http-client@0.1.0".to_string(),
            "sanctuary:plugin/kv-state@0.1.0".to_string(),
            "sanctuary:plugin/logger@0.1.0".to_string(),
        ];
        let exports = vec!["describe".to_string(), "run-task".to_string()];

        // 缺少 http-client 权限声明 -> 拒绝
        let denied =
            audit_component_imports_and_exports(&imports, &exports, &["kv-state".to_string()])
                .expect_err("undeclared http-client should fail L3 audit");
        assert!(denied.contains("http-client"));

        // 权限全部声明 -> 通过
        audit_component_imports_and_exports(
            &imports,
            &exports,
            &["http-client".to_string(), "kv-state".to_string()],
        )
        .unwrap();

        // 尝试导入未授权 WASI 套接字接口 -> 拒绝
        let mut bad_wasi = imports.clone();
        bad_wasi.push("wasi:sockets/tcp@0.2.0".to_string());
        let wasi_err = audit_component_imports_and_exports(
            &bad_wasi,
            &exports,
            &["http-client".to_string(), "kv-state".to_string()],
        )
        .expect_err("unauthorized wasi:sockets import should fail L3 audit");
        assert!(wasi_err.contains("禁止导入"));

        // 尝试导入未授权 WASI HTTP 接口 -> 拒绝（必须走 sanctuary:plugin/http-client）
        let mut bad_http = imports.clone();
        bad_http.push("wasi:http/outgoing-handler@0.2.0".to_string());
        let http_err = audit_component_imports_and_exports(
            &bad_http,
            &exports,
            &["http-client".to_string(), "kv-state".to_string()],
        )
        .expect_err("unauthorized wasi:http import should fail L3 audit");
        assert!(http_err.contains("禁止导入"));

        // 允许零权限 WASI p2 运行时桩（Rust std 必需）
        let mut with_std_wasi = imports.clone();
        with_std_wasi.push("wasi:io/streams@0.2.0".to_string());
        with_std_wasi.push("wasi:clocks/wall-clock@0.2.0".to_string());
        audit_component_imports_and_exports(
            &with_std_wasi,
            &exports,
            &["http-client".to_string(), "kv-state".to_string()],
        )
        .unwrap();

        // 缺少 run-task 导出 -> 拒绝
        let missing_export = audit_component_imports_and_exports(
            &imports,
            &["describe".to_string()],
            &["http-client".to_string(), "kv-state".to_string()],
        )
        .expect_err("missing run-task export should fail L3 audit");
        assert!(missing_export.contains("run-task"));
    }

    #[test]
    fn wasm_engine_rejects_corrupt_wasm_binary_cleanly() {
        let engine = WasmPluginEngine::new(WasmLimits::default()).unwrap();
        let manifest = PluginManifest {
            id: "0194f2a8-7c3e-7b12-8a4f-9c2d1e5b6a01".to_string(),
            author: "sankuchuari".to_string(),
            name: "corrupt".to_string(),
            version: "0.1.0".to_string(),
            api_version: "^2.0".to_string(),
            build_uuid: None,
            requires_plugins: vec![],
            ingest_types: vec!["moment".to_string()],
            permissions: vec!["content-sink".to_string()],
            allowed_domains: vec![],
            sha256: None,
            tasks: vec![],
            config_schema: None,
        };
        let err = engine
            .compile_and_audit(b"not-a-valid-wasm-component", &manifest)
            .expect_err("invalid wasm bytes should be rejected");
        assert!(err.contains("L3"));
    }
}
