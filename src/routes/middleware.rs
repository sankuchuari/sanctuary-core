//! 安全响应头、HTML 压缩与文本压缩谓词中间件。

use crate::{config, minify};
use axum::{
    body::{Body, HttpBody},
    http::{HeaderValue, StatusCode, header},
    middleware,
    response::{IntoResponse, Response},
};
use tower_http::compression::Predicate;

#[derive(Clone, Copy)]
pub(crate) struct TextOnlyCompressionPredicate;

impl Predicate for TextOnlyCompressionPredicate {
    fn should_compress<B>(&self, response: &axum::http::Response<B>) -> bool
    where
        B: HttpBody,
    {
        if !config::enable_compression() {
            return false;
        }
        if response.status() != StatusCode::OK {
            return false;
        }
        let headers = response.headers();
        if headers.contains_key(header::CONTENT_ENCODING)
            || headers.contains_key(header::CONTENT_RANGE)
        {
            return false;
        }
        if let Some(len) = headers
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok())
        {
            if len < 256 {
                return false;
            }
        } else if let Some(exact) = response.body().size_hint().exact() {
            if exact < 256 {
                return false;
            }
        }
        let Some(ct) = headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
        else {
            return false;
        };
        let mime = ct.split(';').next().unwrap_or("").trim();
        mime.eq_ignore_ascii_case("text/html")
            || mime.eq_ignore_ascii_case("text/css")
            || mime.eq_ignore_ascii_case("text/javascript")
            || mime.eq_ignore_ascii_case("application/javascript")
            || mime.eq_ignore_ascii_case("application/json")
            || mime.eq_ignore_ascii_case("image/svg+xml")
            || mime.eq_ignore_ascii_case("text/plain")
            || mime.eq_ignore_ascii_case("application/xml")
            || mime.eq_ignore_ascii_case("text/xml")
            || mime.eq_ignore_ascii_case("text/markdown")
    }
}

pub(crate) async fn security_and_minify_middleware(
    req: axum::extract::Request,
    next: middleware::Next,
) -> Response {
    if let (Some(apex_host), Some(host_val)) = (
        config::apex_redirect_host(),
        req.headers().get(header::HOST).and_then(|v| v.to_str().ok()),
    ) {
        let host_only = host_val.trim().split(':').next().unwrap_or("");
        if host_only.eq_ignore_ascii_case(&apex_host) {
            let pq = req
                .uri()
                .path_and_query()
                .map(|x| x.as_str())
                .unwrap_or("/");
            let target = format!("{}{}", config::site_origin(), pq);
            return Response::builder()
                .status(StatusCode::MOVED_PERMANENTLY)
                .header(header::LOCATION, target)
                .header(header::CACHE_CONTROL, "public, max-age=3600")
                .body(Body::empty())
                .unwrap();
        }
    }
    let mut res = next.run(req).await;
    let headers = res.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::X_FRAME_OPTIONS,
        HeaderValue::from_static("SAMEORIGIN"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("strict-origin-when-cross-origin"),
    );
    headers.insert(
        axum::http::HeaderName::from_static("permissions-policy"),
        HeaderValue::from_static("geolocation=(), microphone=(), camera=()"),
    );
    headers.insert(
        axum::http::HeaderName::from_static("x-xss-protection"),
        HeaderValue::from_static("0"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'self'; script-src 'self' 'unsafe-inline' https://cdn.jsdelivr.net https://static.cloudflareinsights.com; style-src 'self' 'unsafe-inline' https://cdn.jsdelivr.net; img-src 'self' data: blob: https:; media-src 'self' blob: https:; font-src 'self' data: https:; connect-src 'self' ws: wss: https:; frame-ancestors 'self'; base-uri 'self'; object-src 'none'",
        ),
    );
    if config::tls_paths().is_some() {
        headers.insert(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000; includeSubDomains"),
        );
    }

    let is_html = res
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|ct| ct.to_ascii_lowercase().starts_with("text/html"))
        .unwrap_or(false);

    if is_html && config::enable_html_minify() {
        let (mut parts, body) = res.into_parts();
        if let Ok(bytes) = axum::body::to_bytes(body, 8 * 1024 * 1024).await {
            if bytes.len() >= 32 * 1024 {
                if let Ok(html) = String::from_utf8(bytes.to_vec()) {
                    let minified = tokio::task::spawn_blocking(move || minify::minify_html(&html))
                        .await
                        .unwrap_or_else(|_| String::from_utf8_lossy(&bytes).into_owned());
                    parts.headers.remove(header::CONTENT_LENGTH);
                    return Response::from_parts(parts, Body::from(minified));
                }
            } else if let Ok(html) = std::str::from_utf8(&bytes) {
                let minified = minify::minify_html(html);
                parts.headers.remove(header::CONTENT_LENGTH);
                return Response::from_parts(parts, Body::from(minified));
            }
            return Response::from_parts(parts, Body::from(bytes));
        }
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }

    res
}

