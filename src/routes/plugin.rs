//! 博主侧插件运行时注册表与独立配置 API（`/api/owner/registry/*`、`/api/owner/plugins/*`）。

use super::verify_web_owner;
use crate::AppState;
use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
};

/// `GET /api/owner/registry/tree` — 获取当前 UI / 配置注册树。
pub(crate) async fn api_owner_registry_tree(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    if !verify_web_owner(&state, &headers).await {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({"ok": false, "error": "仅博主可查看运行时注册表"})),
        );
    }
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "ok": true,
            "tree": state.plugins.snapshot_tree()
        })),
    )
}

/// `GET /api/owner/plugins/tasks` — 获取当前已注册插件任务列表。
pub(crate) async fn api_owner_plugin_tasks(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    if !verify_web_owner(&state, &headers).await {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({"ok": false, "error": "仅博主可查看插件任务表"})),
        );
    }
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "ok": true,
            "tasks": state.plugins.snapshot_tasks()
        })),
    )
}

/// `GET /api/owner/plugins/status` — 获取已加载与被门禁隔离的插件状态报告。
pub(crate) async fn api_owner_plugin_status(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    if !verify_web_owner(&state, &headers).await {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({"ok": false, "error": "仅博主可查看插件加载状态"})),
        );
    }
    let report = state.plugins.snapshot_load_report();
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "ok": true,
            "loaded": report.loaded,
            "rejected": report.rejected
        })),
    )
}

/// `GET /api/owner/plugins/{plugin_id}/config` — 读取 `config/plugins/<plugin_id>.json`。
pub(crate) async fn api_owner_get_plugin_config(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(plugin_id): Path<String>,
) -> impl IntoResponse {
    if !verify_web_owner(&state, &headers).await {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({"ok": false, "error": "仅博主可读取插件配置"})),
        );
    }
    match state.plugins.config_store.read(&plugin_id).await {
        Ok(config) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "ok": true,
                "plugin_id": plugin_id,
                "config": config
            })),
        ),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"ok": false, "error": e})),
        ),
    }
}

/// `PUT /api/owner/plugins/{plugin_id}/config` — 写入 `config/plugins/<plugin_id>.json`。
pub(crate) async fn api_owner_put_plugin_config(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(plugin_id): Path<String>,
    Json(config): Json<serde_json::Value>,
) -> impl IntoResponse {
    if !verify_web_owner(&state, &headers).await {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({"ok": false, "error": "仅博主可修改插件配置"})),
        );
    }
    match state.plugins.config_store.write(&plugin_id, &config).await {
        Ok(()) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "ok": true,
                "plugin_id": plugin_id,
                "config": config
            })),
        ),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"ok": false, "error": e})),
        ),
    }
}
