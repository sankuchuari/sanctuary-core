//! 外部平台内容同步子系统（由 Cargo feature `sync` 控制，默认启用）：
//! - [`provider`]：标准 `SyncProvider` 插件接口与 `SyncRegistry` 注册中心；
//! - `x_sync`：X（Twitter）API / RSS 动态定时拉取；
//! - `qzone_sync`：QQ 空间历史说说与媒体资源同步。

use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
};
use serde::Serialize;
use sqlx::SqlitePool;
use std::sync::OnceLock;

use crate::AppState;

pub mod provider;
#[cfg(feature = "sync")]
pub mod qzone_sync;
#[cfg(feature = "sync")]
pub mod x_sync;

pub use provider::{
    ProviderInfo, ProviderSyncCount, ProviderSyncResult, SyncFuture, SyncProvider, SyncRegistry,
};

#[cfg(feature = "sync")]
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(feature = "sync")]
static GLOBAL_SYNC_CTX: OnceLock<(tokio::runtime::Handle, SqlitePool)> = OnceLock::new();
#[cfg(feature = "sync")]
static GLOBAL_RESCAN_RUNNING: AtomicBool = AtomicBool::new(false);
static DEFAULT_REGISTRY: OnceLock<SyncRegistry> = OnceLock::new();

/// 返回全局默认外部同步提供者注册中心。
///
/// 启用 `sync` 特性时自动注册内置的 `x`（X / Twitter）与 `qzone`（QQ 空间）提供者；
/// 未启用 `sync` 特性时返回空注册表。
pub fn default_registry() -> &'static SyncRegistry {
    DEFAULT_REGISTRY.get_or_init(|| {
        #[allow(unused_mut)]
        let mut reg = SyncRegistry::new();
        #[cfg(feature = "sync")]
        {
            reg.register(provider::XSyncProvider);
            reg.register(provider::QzoneSyncProvider);
        }
        reg
    })
}

/// 全局补扫结果摘要（保留旧版 `x_*` / `qzone_*` 字段兼容，同时附带通用 `providers` 明细）。
#[derive(Debug, Clone, Serialize)]
pub struct GlobalRescanReport {
    pub ok: bool,
    pub x_inserted: usize,
    pub qzone_inserted: usize,
    pub x_error: Option<String>,
    pub qzone_error: Option<String>,
    pub providers: Vec<ProviderSyncResult>,
}

/// 注册全局同步上下文（供桌面端 GUI 按钮直接触发后台全量补扫）。
#[cfg(feature = "sync")]
pub fn register_global_sync_pool(handle: tokio::runtime::Handle, pool: SqlitePool) {
    let _ = GLOBAL_SYNC_CTX.set((handle, pool));
}

/// 未启用 `sync` 特性时的空实现。
#[cfg(not(feature = "sync"))]
pub fn register_global_sync_pool(_handle: tokio::runtime::Handle, _pool: SqlitePool) {}

/// 查询当前是否正在执行全局重新扫描未同步动态。
#[cfg(feature = "sync")]
pub fn is_global_rescan_running() -> bool {
    GLOBAL_RESCAN_RUNNING.load(Ordering::SeqCst)
}

/// 未启用 `sync` 特性时始终返回 `false`。
#[cfg(not(feature = "sync"))]
pub fn is_global_rescan_running() -> bool {
    false
}

/// 通过 [`SyncRegistry`] 全局重新扫描所有已启用外部同步源的遗漏动态。
#[cfg(feature = "sync")]
pub async fn rescan_all_missed_moments(pool: &SqlitePool) -> Result<GlobalRescanReport, String> {
    if GLOBAL_RESCAN_RUNNING.swap(true, Ordering::SeqCst) {
        return Err("全局重新扫描正在进行中，请稍候".to_string());
    }
    struct ResetGuard;
    impl Drop for ResetGuard {
        fn drop(&mut self) {
            GLOBAL_RESCAN_RUNNING.store(false, Ordering::SeqCst);
        }
    }
    let _guard = ResetGuard;

    crate::logger::info("[Global Rescan] 开始通过 SyncRegistry 执行全局重新扫描...".to_string());

    let providers = default_registry().rescan_all(pool).await;
    let x_res = providers.iter().find(|p| p.id == "x");
    let qzone_res = providers.iter().find(|p| p.id == "qzone");

    let x_inserted = x_res.map(|p| p.inserted).unwrap_or(0);
    let qzone_inserted = qzone_res.map(|p| p.inserted).unwrap_or(0);
    let x_error = x_res.and_then(|p| p.error.clone());
    let qzone_error = qzone_res.and_then(|p| p.error.clone());
    let ok = providers.iter().all(|p| p.ok);

    let total_inserted: usize = providers.iter().map(|p| p.inserted).sum();
    crate::logger::info(format!(
        "[Global Rescan] 全局重扫完成：共补录 {} 条（X {} 条、QQ 空间 {} 条）",
        total_inserted, x_inserted, qzone_inserted
    ));

    Ok(GlobalRescanReport {
        ok,
        x_inserted,
        qzone_inserted,
        x_error,
        qzone_error,
        providers,
    })
}

/// 未启用 `sync` 特性时的全局重扫占位返回。
#[cfg(not(feature = "sync"))]
pub async fn rescan_all_missed_moments(_pool: &SqlitePool) -> Result<GlobalRescanReport, String> {
    Err("当前构建未启用 `sync` 特性，已禁用外部平台同步功能".to_string())
}

/// 供桌面端 GUI 调用的后台异步全局重扫入口。
#[cfg(feature = "sync")]
pub fn trigger_global_rescan_background() -> Result<(), String> {
    if is_global_rescan_running() {
        return Err("全局重新扫描正在进行中".to_string());
    }
    let Some((handle, pool)) = GLOBAL_SYNC_CTX.get().cloned() else {
        return Err("服务端尚未完成初始化，请稍后再试".to_string());
    };
    handle.spawn(async move {
        if let Err(e) = rescan_all_missed_moments(&pool).await {
            crate::logger::error(format!("[Global Rescan] 触发失败: {}", e));
        }
    });
    Ok(())
}

/// 未启用 `sync` 特性时的后台触发占位返回。
#[cfg(not(feature = "sync"))]
pub fn trigger_global_rescan_background() -> Result<(), String> {
    Err("当前构建未启用 `sync` 特性".to_string())
}

/// 博主 Web 端查询已注册外部同步提供者列表：`GET /api/owner/sync/providers`。
pub async fn api_owner_sync_providers(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    if !crate::page::is_owner_logged_in(&state, &headers).await {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "ok": false, "error": "仅博主本人可查看同步提供者列表" })),
        )
            .into_response();
    }
    let providers = default_registry().list_info();
    (
        StatusCode::OK,
        Json(serde_json::json!({ "ok": true, "providers": providers })),
    )
        .into_response()
}

/// 博主 Web 端按提供者 ID 触发单源增量同步：`POST /api/owner/sync/trigger/:id`。
pub async fn api_owner_sync_trigger(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> impl IntoResponse {
    if !crate::page::is_owner_logged_in(&state, &headers).await {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "ok": false, "error": "仅博主本人可触发外部平台同步" })),
        )
            .into_response();
    }
    match default_registry().sync_one(&id, &state.content_pool).await {
        None => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({
                "ok": false,
                "error": format!("未找到外部同步提供者: {}", id)
            })),
        )
            .into_response(),
        Some(Ok(count)) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "ok": true,
                "provider": id,
                "inserted": count.total(),
                "moments": count.moments,
                "diaries": count.diaries,
                "albums": count.albums
            })),
        )
            .into_response(),
        Some(Err(err)) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "ok": false,
                "provider": id,
                "error": err
            })),
        )
            .into_response(),
    }
}

/// 博主 Web 端全局重新扫描未同步动态接口：`POST /api/owner/sync/rescan`。
pub async fn api_owner_global_rescan(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    if !crate::page::is_owner_logged_in(&state, &headers).await {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "ok": false, "error": "仅博主本人可执行全局重新扫描" })),
        )
            .into_response();
    }
    match rescan_all_missed_moments(&state.content_pool).await {
        Ok(report) => (StatusCode::OK, Json(report)).into_response(),
        Err(msg) => (
            StatusCode::CONFLICT,
            Json(serde_json::json!({ "ok": false, "error": msg })),
        )
            .into_response(),
    }
}

/// 未启用 `sync` 特性时提供的轻量桩模块，保证主程序、GUI 与页面渲染在 `--no-default-features` 下零报错编译。
#[cfg(not(feature = "sync"))]
pub mod qzone_sync {
    /// 后台无头 Chromium 当前状态快照（未启用 `sync` 特性时恒为未运行状态）。
    #[derive(Debug, Clone, Default)]
    pub struct ChromiumStatusSnapshot {
        pub running: bool,
        pub port: u16,
        pub needs_login: bool,
        pub sync_running: bool,
        pub manual: bool,
        pub status: String,
        pub url: String,
    }

    pub fn shutdown_all_chromium() {}
    pub fn cleanup_orphan_chromium_for_profile() {}

    pub fn chromium_status_snapshot() -> ChromiumStatusSnapshot {
        ChromiumStatusSnapshot {
            status: "当前构建未启用 sync 特性".to_string(),
            ..Default::default()
        }
    }

    pub async fn start_manual_chromium(_target_url: Option<String>) -> Result<u16, String> {
        Err("当前构建未启用 sync 特性".to_string())
    }

    pub fn stop_manual_chromium() -> bool {
        false
    }

    pub async fn chromium_capture_jpeg() -> Result<Vec<u8>, String> {
        Err("当前构建未启用 sync 特性".to_string())
    }

    pub async fn chromium_is_qzone_logged_in() -> bool {
        false
    }

    pub async fn chromium_capture_qzone_qr_png() -> Result<Vec<u8>, String> {
        Err("当前构建未启用 sync 特性".to_string())
    }

    pub fn save_qzone_qr_png(
        _png_bytes: &[u8],
    ) -> Result<(std::path::PathBuf, std::path::PathBuf), String> {
        Err("当前构建未启用 sync 特性".to_string())
    }

    pub fn render_qr_png_to_terminal(_png_bytes: &[u8]) -> Result<String, String> {
        Err("当前构建未启用 sync 特性".to_string())
    }

    pub async fn chromium_navigate(_url: &str) -> Result<(), String> {
        Err("当前构建未启用 sync 特性".to_string())
    }

    pub async fn chromium_reload() -> Result<(), String> {
        Err("当前构建未启用 sync 特性".to_string())
    }

    pub async fn chromium_click(_x: f64, _y: f64) -> Result<(), String> {
        Err("当前构建未启用 sync 特性".to_string())
    }

    pub async fn chromium_scroll(_x: f64, _y: f64, _delta_y: f64) -> Result<(), String> {
        Err("当前构建未启用 sync 特性".to_string())
    }

    pub async fn chromium_insert_text(_text: &str) -> Result<(), String> {
        Err("当前构建未启用 sync 特性".to_string())
    }

    pub async fn chromium_press_key(_key: &str) -> Result<(), String> {
        Err("当前构建未启用 sync 特性".to_string())
    }

    pub fn normalize_qzone_external_url(raw: &str) -> String {
        raw.trim().to_string()
    }

    pub fn normalize_urls_in_text(text: &str) -> String {
        text.to_string()
    }
}
