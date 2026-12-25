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

fn apply_security_headers(headers: &mut axum::http::HeaderMap) {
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
}

async fn maybe_minify_html_response(res: Response) -> Response {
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

pub(crate) async fn security_and_minify_middleware(
    req: axum::extract::Request,
    next: middleware::Next,
) -> Response {
    if let (Some(apex_host), Some(host_val)) = (
        config::apex_redirect_host(),
        req.headers()
            .get(header::HOST)
            .and_then(|v| v.to_str().ok()),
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
    apply_security_headers(res.headers_mut());
    maybe_minify_html_response(res).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_resp(
        status: StatusCode,
        ct: Option<&str>,
        body_len: usize,
    ) -> axum::http::Response<Body> {
        let mut builder = axum::http::Response::builder().status(status);
        if let Some(ct_val) = ct {
            builder = builder.header(header::CONTENT_TYPE, ct_val);
        }
        builder
            .header(header::CONTENT_LENGTH, body_len.to_string())
            .body(Body::from(vec![b'a'; body_len]))
            .unwrap()
    }

    #[test]
    fn compression_predicate_accepts_large_text_and_rejects_small_binary_or_non_ok() {
        let pred = TextOnlyCompressionPredicate;

        assert!(pred.should_compress(&make_resp(
            StatusCode::OK,
            Some("text/html; charset=utf-8"),
            512
        )));
        assert!(pred.should_compress(&make_resp(StatusCode::OK, Some("application/json"), 256)));
        assert!(pred.should_compress(&make_resp(StatusCode::OK, Some("image/svg+xml"), 300)));

        // 小于 256 字节不压缩
        assert!(!pred.should_compress(&make_resp(StatusCode::OK, Some("text/html"), 255)));
        // 非 200 状态码不压缩
        assert!(!pred.should_compress(&make_resp(
            StatusCode::PARTIAL_CONTENT,
            Some("text/html"),
            512
        )));
        assert!(!pred.should_compress(&make_resp(StatusCode::NOT_FOUND, Some("text/plain"), 512)));
        // 二进制与媒体类型不压缩
        assert!(!pred.should_compress(&make_resp(StatusCode::OK, Some("image/jpeg"), 4096)));
        assert!(!pred.should_compress(&make_resp(StatusCode::OK, Some("video/mp4"), 4096)));
        assert!(!pred.should_compress(&make_resp(StatusCode::OK, None, 4096)));

        // 已带 Content-Encoding 或 Content-Range 不重复压缩
        let mut encoded = make_resp(StatusCode::OK, Some("text/css"), 512);
        encoded
            .headers_mut()
            .insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
        assert!(!pred.should_compress(&encoded));

        let mut ranged = make_resp(StatusCode::OK, Some("text/plain"), 512);
        ranged.headers_mut().insert(
            header::CONTENT_RANGE,
            HeaderValue::from_static("bytes 0-511/1024"),
        );
        assert!(!pred.should_compress(&ranged));
    }

    #[tokio::test]
    async fn security_middleware_injects_headers_and_minifies_html_only() {
        let mut html_res = Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
            .header(header::CONTENT_LENGTH, "48")
            .body(Body::from(
                "<div>\n  <!-- strip me -->\n  <p>hi</p>\n</div>",
            ))
            .unwrap();
        apply_security_headers(html_res.headers_mut());
        let html_res = maybe_minify_html_response(html_res).await;

        assert_eq!(
            html_res
                .headers()
                .get(header::X_CONTENT_TYPE_OPTIONS)
                .and_then(|v| v.to_str().ok()),
            Some("nosniff")
        );
        assert_eq!(
            html_res
                .headers()
                .get(header::X_FRAME_OPTIONS)
                .and_then(|v| v.to_str().ok()),
            Some("SAMEORIGIN")
        );
        assert_eq!(
            html_res
                .headers()
                .get(header::REFERRER_POLICY)
                .and_then(|v| v.to_str().ok()),
            Some("strict-origin-when-cross-origin")
        );
        assert!(
            html_res
                .headers()
                .contains_key(header::CONTENT_SECURITY_POLICY)
        );
        assert!(html_res.headers().get(header::CONTENT_LENGTH).is_none());

        let html_body = axum::body::to_bytes(html_res.into_body(), 1024)
            .await
            .unwrap();
        let html_text = String::from_utf8(html_body.to_vec()).unwrap();
        assert!(html_text.contains("<div><p>hi</p></div>"));
        assert!(!html_text.contains("strip me"));

        let mut json_res = Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{\n  \"keep\": \"<!-- not stripped -->\"\n}"))
            .unwrap();
        apply_security_headers(json_res.headers_mut());
        let json_res = maybe_minify_html_response(json_res).await;
        let json_body = axum::body::to_bytes(json_res.into_body(), 1024)
            .await
            .unwrap();
        let json_text = String::from_utf8(json_body.to_vec()).unwrap();
        assert!(json_text.contains("<!-- not stripped -->"));
    }
}
