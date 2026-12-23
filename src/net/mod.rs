//! # 网络与安全防护模块（`net`）
//!
//! 负责服务端访问频率控制、客户端 IP 提取与公网连通性探测：
//! - [`ddos`]：分片限流、请求分桶与异常流量临时封禁；
//! - [`net_probe`]：IPv4 / IPv6 公网地址探测（STUN + 外界可达性校验）；
//! - [`OptionalClientIp`]：Axum 可选客户端真实 IP 提取器。

pub mod ddos;
pub mod net_probe;

use axum::{
    extract::{ConnectInfo, FromRequestParts},
    http::request::Parts,
};
use std::net::SocketAddr;

/// 可选提取客户端真实 IP（依次检查 `X-Forwarded-For`、`X-Real-IP` 与 `ConnectInfo`），
/// 兼容不注入 `ConnectInfo` 的单元测试环境。
#[derive(Debug, Clone)]
pub struct OptionalClientIp(pub String);

#[axum::async_trait]
impl<S: Send + Sync> FromRequestParts<S> for OptionalClientIp {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        if let Some(ip) = parts
            .headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.split(',').next())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Ok(Self(ip.to_string()));
        }
        if let Some(ip) = parts
            .headers
            .get("x-real-ip")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Ok(Self(ip.to_string()));
        }
        if let Some(ConnectInfo(addr)) = parts.extensions.get::<ConnectInfo<SocketAddr>>() {
            return Ok(Self(addr.ip().to_string()));
        }
        Ok(Self("unknown".to_string()))
    }
}
