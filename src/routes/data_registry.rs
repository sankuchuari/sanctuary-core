//! 注册表驱动数据接口：`GET /api/query/{id}`、`POST /api/action/{id}` 与 `GET /api/owner/data_registry`。
//!
//! 安全边界：
//! - `GET /api/query/{id}` 仅访问 `content_read_pool`（纯只读），按表 `read` 策略鉴权；
//! - `POST /api/action/{id}` 仅访问 `content_pool`（串行写 + 显式事务），执行同源 CSRF 校验、
//!   账号/博主鉴权与禁言检查；
//! - `GET /api/owner/data_registry` 仅博主可查看当前已注册的表、查询与动作清单。

use crate::AppState;
use crate::routes::{check_effective_mute, current_user, verify_web_owner};
use crate::storage::data_registry::{CallerContext, RegistryError};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
};
use serde_json::{Map, Value};
use std::collections::HashMap;

fn registry_err_response(err: RegistryError) -> (StatusCode, Json<Value>) {
    let status = match &err {
        RegistryError::NotFound(_) => StatusCode::NOT_FOUND,
        RegistryError::Unauthorized(_) => StatusCode::UNAUTHORIZED,
        RegistryError::Forbidden(_) => StatusCode::FORBIDDEN,
        RegistryError::BadRequest(_) => StatusCode::BAD_REQUEST,
        RegistryError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (
        status,
        Json(serde_json::json!({
            "ok": false,
            "error": err.to_string(),
        })),
    )
}

async fn resolve_caller(state: &AppState, headers: &HeaderMap) -> CallerContext {
    let user = current_user(state, headers).await;
    if verify_web_owner(state, headers).await {
        return CallerContext::Owner {
            user_id: user.map(|u| u.id),
        };
    }
    match user {
        Some(u) => CallerContext::Authenticated { user_id: u.id },
        None => CallerContext::Guest,
    }
}

fn extract_url_host(raw: &str) -> &str {
    raw.strip_prefix("https://")
        .or_else(|| raw.strip_prefix("http://"))
        .unwrap_or(raw)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
}

fn is_matching_site_host(candidate_host: &str, headers: &HeaderMap) -> bool {
    let req_host = headers
        .get(axum::http::header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .unwrap_or("");
    let site_origin = crate::config::site_origin();
    let site_host = extract_url_host(&site_origin);
    (!req_host.is_empty() && candidate_host.eq_ignore_ascii_case(req_host))
        || (!site_host.is_empty() && candidate_host.eq_ignore_ascii_case(site_host))
}

/// 同源 CSRF 防护校验（用于 `POST /api/action/{id}`）：
/// - 显式拦截浏览器跨站请求（`Sec-Fetch-Site: cross-site`）；
/// - 若存在 `Origin` 头，要求其 host 与当前 `Host` 头或站点配置 origin 匹配；
/// - 若缺失 `Origin` 但存在 `Referer` 头，回退校验 `Referer` host 作为纵深防御。
fn verify_same_origin_csrf(headers: &HeaderMap) -> Result<(), RegistryError> {
    if let Some(sfs) = headers
        .get("sec-fetch-site")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_ascii_lowercase())
        && sfs == "cross-site"
    {
        return Err(RegistryError::Forbidden(
            "CSRF 拦截：禁止跨站调用写入动作".to_string(),
        ));
    }

    if let Some(origin) = headers
        .get(axum::http::header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let origin_host = extract_url_host(origin);
        if !is_matching_site_host(origin_host, headers) {
            return Err(RegistryError::Forbidden(
                "CSRF 拦截：请求 Origin 与当前站点不匹配".to_string(),
            ));
        }
    } else if let Some(referer) = headers
        .get(axum::http::header::REFERER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let referer_host = extract_url_host(referer);
        if !is_matching_site_host(referer_host, headers) {
            return Err(RegistryError::Forbidden(
                "CSRF 拦截：请求 Referer 与当前站点不匹配".to_string(),
            ));
        }
    }
    Ok(())
}

/// `GET /api/query/{id}`：执行已注册的只读查询。
pub(crate) async fn api_execute_query(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(raw_params): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    let caller = resolve_caller(&state, &headers).await;
    let mut params = Map::new();
    for (k, v) in raw_params {
        params.insert(k, Value::String(v));
    }
    match state
        .data_registry
        .execute_query(&state.content_read_pool, &id, &params, &caller)
        .await
    {
        Ok(data) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "ok": true,
                "query": id,
                "data": data,
            })),
        ),
        Err(err) => registry_err_response(err),
    }
}

/// `POST /api/action/{id}`：执行已注册的声明式写入/删除动作（走 `write_pool` 事务 + 鉴权 + CSRF + 账号/IP 禁言）。
pub(crate) async fn api_execute_action(
    State(state): State<AppState>,
    headers: HeaderMap,
    crate::live::OptionalClientIp(client_ip): crate::live::OptionalClientIp,
    Path(id): Path<String>,
    body: Option<Json<Value>>,
) -> impl IntoResponse {
    if let Err(err) = verify_same_origin_csrf(&headers) {
        return registry_err_response(err);
    }

    let caller = resolve_caller(&state, &headers).await;
    match &caller {
        CallerContext::Owner { .. } => {}
        CallerContext::Authenticated { user_id } => {
            if check_effective_mute(&state, Some(user_id.as_str()), &client_ip)
                .await
                .is_some()
            {
                return registry_err_response(RegistryError::Forbidden(
                    "当前账号或 IP 处于禁言状态，无法执行写入操作".to_string(),
                ));
            }
        }
        CallerContext::Guest => {
            if !client_ip.is_empty()
                && check_effective_mute(&state, None, &client_ip)
                    .await
                    .is_some()
            {
                return registry_err_response(RegistryError::Forbidden(
                    "当前 IP 处于禁言状态，无法执行写入操作".to_string(),
                ));
            }
        }
    }

    let payload = match body {
        Some(Json(Value::Object(map))) => map,
        Some(Json(Value::Null)) | None => Map::new(),
        Some(_) => {
            return registry_err_response(RegistryError::BadRequest(
                "请求体必须为 JSON 对象".to_string(),
            ));
        }
    };

    match state
        .data_registry
        .execute_action(&state.content_pool, &id, &payload, &caller)
        .await
    {
        Ok(data) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "ok": true,
                "action": id,
                "data": data,
            })),
        ),
        Err(err) => registry_err_response(err),
    }
}

/// `GET /api/owner/data_registry`：博主查看当前已注册的表、查询与动作清单。
pub(crate) async fn api_owner_data_registry(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    if !verify_web_owner(&state, &headers).await {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({
                "ok": false,
                "error": "仅博主可查看数据注册表状态",
            })),
        );
    }
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "ok": true,
            "tables": state.data_registry.list_tables(),
            "queries": state.data_registry.list_queries(),
            "actions": state.data_registry.list_actions(),
        })),
    )
}
