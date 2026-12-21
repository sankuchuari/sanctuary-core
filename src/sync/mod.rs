//! 外部平台内容同步子系统：
//! - [`x_sync`]：X（Twitter）API / RSS 动态定时拉取；
//! - [`qzone_sync`]：QQ 空间历史说说与媒体资源同步。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
};
use serde::Serialize;
use sqlx::SqlitePool;

use crate::AppState;

pub mod qzone_sync;
pub mod x_sync;

static GLOBAL_SYNC_CTX: OnceLock<(tokio::runtime::Handle, SqlitePool)> = OnceLock::new();
static GLOBAL_RESCAN_RUNNING: AtomicBool = AtomicBool::new(false);

/// 注册全局同步上下文（供桌面端 GUI 按钮直接触发后台全量补扫）
pub fn register_global_sync_pool(handle: tokio::runtime::Handle, pool: SqlitePool) {
    let _ = GLOBAL_SYNC_CTX.set((handle, pool));
}

/// 查询当前是否正在执行全局重新扫描未同步动态
pub fn is_global_rescan_running() -> bool {
    GLOBAL_RESCAN_RUNNING.load(Ordering::SeqCst)
}

/// 全局补扫结果摘要
#[derive(Debug, Clone, Serialize)]
pub struct GlobalRescanReport {
    pub ok: bool,
    pub x_inserted: usize,
    pub qzone_inserted: usize,
    pub x_error: Option<String>,
    pub qzone_error: Option<String>,
}

/// 全局重新扫描起始时间之后的全部 X 推文与 QQ 空间说说，补录遗漏动态并回填规范化引用链接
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

    crate::logger::info("[Global Rescan] 开始全局重新扫描起始时间后的 X 推文与 QQ 空间说说...".to_string());

    let (x_inserted, x_error) = match x_sync::rescan_owner_x_tweets(pool).await {
        Ok(n) => (n, None),
        Err(e) => {
            crate::logger::error(format!("[Global Rescan] X 推文重扫失败: {}", e));
            (0, Some(e))
        }
    };

    let (qzone_inserted, qzone_error) = if crate::config::qzone_sync_enabled() {
        match qzone_sync::rescan_qzone_moments_since_start(pool).await {
            Ok(n) => (n, None),
            Err(e) => {
                crate::logger::error(format!("[Global Rescan] QQ 空间说说重扫失败: {}", e));
                (0, Some(e))
            }
        }
    } else {
        (0, None)
    };

    crate::logger::info(format!(
        "[Global Rescan] 全局重扫完成：补录 X 推文 {} 条、QQ 空间说说 {} 条",
        x_inserted, qzone_inserted
    ));

    Ok(GlobalRescanReport {
        ok: x_error.is_none() && qzone_error.is_none(),
        x_inserted,
        qzone_inserted,
        x_error,
        qzone_error,
    })
}

/// 供桌面端 GUI 调用的后台异步全局重扫入口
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

/// 博主 Web 端全局重新扫描未同步动态接口：`POST /api/owner/sync/rescan`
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
