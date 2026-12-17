use crate::config::{OWNER_HEADER, owner_secret};
use axum::{
    extract::Request,
    http::StatusCode,
    middleware::Next,
    response::Response,
};

/// 校验请求头是否携带正确的博主密钥
pub async fn require_owner(req: Request, next: Next) -> Result<Response, StatusCode> {
    let secret = req
        .headers()
        .get(OWNER_HEADER)
        .and_then(|v| v.to_str().ok());

    match secret {
        Some(s) if !owner_secret().is_empty() && s == owner_secret() => Ok(next.run(req).await),
        _ => Err(StatusCode::UNAUTHORIZED),
    }
}
