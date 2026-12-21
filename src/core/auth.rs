//! # 博主鉴权中间件模块
//!
//! 为桌面/移动端控制端（`sanctuary-deck`）的 WebSocket（`/ws/deck`）及受保护接口提供基于
//! `X-Owner-Secret`（及可选 `X-Owner-Username`）请求头的 Axum 鉴权逻辑。

use crate::config::{OWNER_HEADER, is_owner_username, owner_secret};
use axum::{
    extract::Request,
    http::{HeaderMap, StatusCode},
    middleware::Next,
    response::Response,
};

/// 可选的博主用户名校验请求头名称（携带时会一并核对是否与 `owner_username` 一致）。
pub const OWNER_USER_HEADER: &str = "X-Owner-Username";

fn ct_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// 校验 HTTP 请求头是否携带合法的博主密钥（以及可选的博主用户名）。
pub fn verify_owner_headers(headers: &HeaderMap) -> bool {
    let expected_secret = owner_secret();
    if expected_secret.is_empty() {
        return false;
    }
    let Some(secret) = headers.get(OWNER_HEADER).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    if !ct_eq(secret.trim(), expected_secret) {
        return false;
    }
    if let Some(user_hdr) = headers.get(OWNER_USER_HEADER).and_then(|v| v.to_str().ok()) {
        let u = user_hdr.trim();
        if !u.is_empty() && !is_owner_username(u) {
            return false;
        }
    }
    true
}

/// 校验请求头是否携带正确的博主密钥与用户名。
pub async fn require_owner(req: Request, next: Next) -> Result<Response, StatusCode> {
    if verify_owner_headers(req.headers()) {
        Ok(next.run(req).await)
    } else {
        Err(StatusCode::UNAUTHORIZED)
    }
}
