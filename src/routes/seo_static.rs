//! 静态资源分发、Range 断点续传、样式包静态资源、Favicon 生成与 SEO（Sitemap / robots.txt）。

use crate::{
    AppState, config,
    config::{OWNER_SOURCE_DIR, USER_SOURCE_DIR, ZONE_SOURCE_DIR},
    page, style_pack,
};
use axum::{
    body::Body,
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::fs;

/// 校验单个路径段是否安全（非空、不为 `.` 且不含 `..`、斜杠、反斜杠或空字节）。
pub fn is_safe_path_segment(s: &str) -> bool {
    !s.is_empty()
        && s != "."
        && !s.contains("..")
        && !s.contains('/')
        && !s.contains('\\')
        && !s.contains('\0')
}

fn ensure_within_dir(base: &std::path::Path, candidate: &std::path::Path) -> bool {
    let Ok(base_canon) = base.canonicalize() else {
        return false;
    };
    let Ok(cand_canon) = candidate.canonicalize() else {
        return false;
    };
    cand_canon.starts_with(&base_canon)
}

pub(crate) async fn serve_user_source(
    Path((uid, filename)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    if !is_safe_path_segment(&uid) || !is_safe_path_segment(&filename) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let base_dir = PathBuf::from(USER_SOURCE_DIR);
    let file_path = base_dir.join(&uid).join(&filename);
    if !ensure_within_dir(&base_dir, &file_path) {
        return StatusCode::NOT_FOUND.into_response();
    }
    serve_static_file(file_path, &headers).await
}

pub(crate) async fn generate_circular_favicon() {
    let src_path = config::app_base_dir()
        .join(OWNER_SOURCE_DIR)
        .join("avatar.jpg");
    let dst_ico = config::app_base_dir().join("favicon.ico");
    let dst_png = config::app_base_dir().join("favicon-96.png");

    let _ = tokio::task::spawn_blocking(move || {
        let Ok(src_meta) = std::fs::metadata(&src_path) else {
            return;
        };
        let src_mtime = src_meta.modified().unwrap_or(UNIX_EPOCH);
        let ico_fresh = std::fs::metadata(&dst_ico)
            .and_then(|m| m.modified())
            .map(|t| t >= src_mtime)
            .unwrap_or(false);
        let png_fresh = std::fs::metadata(&dst_png)
            .and_then(|m| m.modified())
            .map(|t| t >= src_mtime)
            .unwrap_or(false);
        if ico_fresh && png_fresh {
            return;
        }
        let Ok(bytes) = std::fs::read(&src_path) else {
            return;
        };
        let Ok(img) = image::load_from_memory(&bytes) else {
            return;
        };
        let (w, h) = (img.width(), img.height());
        let side = w.min(h);
        if side == 0 {
            return;
        }
        let cropped = img.crop_imm((w - side) / 2, (h - side) / 2, side, side);

        let make_circle = |size: u32| {
            let mut rgba = cropped
                .resize_exact(size, size, image::imageops::FilterType::Lanczos3)
                .to_rgba8();
            let center = (size as f32 - 1.0) / 2.0;
            let radius = size as f32 / 2.0;
            for (x, y, px) in rgba.enumerate_pixels_mut() {
                let dx = x as f32 - center;
                let dy = y as f32 - center;
                let dist = (dx * dx + dy * dy).sqrt();
                if dist >= radius {
                    px[3] = 0;
                } else if dist > radius - 1.2 {
                    let alpha_factor = ((radius - dist) / 1.2).clamp(0.0, 1.0);
                    px[3] = (px[3] as f32 * alpha_factor).round() as u8;
                }
            }
            image::DynamicImage::ImageRgba8(rgba)
        };

        let mut ico_buf = std::io::Cursor::new(Vec::new());
        if make_circle(48)
            .write_to(&mut ico_buf, image::ImageFormat::Ico)
            .is_ok()
        {
            let _ = std::fs::write(&dst_ico, ico_buf.into_inner());
        }

        let mut png_buf = std::io::Cursor::new(Vec::new());
        if make_circle(96)
            .write_to(&mut png_buf, image::ImageFormat::Png)
            .is_ok()
        {
            let _ = std::fs::write(&dst_png, png_buf.into_inner());
        }
    })
    .await;
}

/// 对 XML 文本节点与属性值进行基础实体转义。
pub fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

fn site_origin_from_headers(headers: &HeaderMap) -> String {
    let configured = config::site_origin();
    if !configured.is_empty() {
        return configured;
    }
    let scheme = if config::tls_paths().is_some() {
        "https"
    } else {
        "http"
    };
    if let Some(h) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) {
        let host = h.trim();
        let valid = !host.is_empty()
            && host.len() <= 253
            && host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b':');
        if valid {
            return format!("{}://{}", scheme, host);
        }
    }
    format!("{}://localhost:{}", scheme, config::server_port())
}

/// 将 Unix 秒级或毫秒级时间戳格式化为 Sitemap 使用的 `YYYY-MM-DD` 日期。
pub fn format_lastmod(ts: i64) -> Option<String> {
    if ts <= 0 {
        return None;
    }
    let secs = if ts > 1_000_000_000_000 {
        ts / 1000
    } else {
        ts
    };
    chrono::DateTime::from_timestamp(secs, 0).map(|dt| dt.format("%Y-%m-%d").to_string())
}

pub(crate) async fn serve_sitemap_xml(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Response {
    let origin = site_origin_from_headers(&headers);
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n",
    );

    let static_pages = [
        ("/", "daily", "1.0"),
        ("/moments", "daily", "0.9"),
        ("/logs", "weekly", "0.9"),
        ("/albums", "weekly", "0.8"),
        ("/ama", "weekly", "0.6"),
        ("/guestbook", "weekly", "0.6"),
    ];
    for (path, freq, prio) in static_pages {
        xml.push_str(&format!(
            "  <url><loc>{}{}</loc><changefreq>{}</changefreq><priority>{}</priority></url>\n",
            xml_escape(&origin),
            path,
            freq,
            prio
        ));
    }

    let (diaries_res, albums_res) = tokio::join!(
        sqlx::query_as::<_, (i64, i64, i64)>(
            "SELECT id, created_at, updated_at FROM diaries ORDER BY id DESC LIMIT 1000",
        )
        .fetch_all(&state.content_read_pool),
        sqlx::query_as::<_, (i64, i64, i64)>(
            "SELECT id, created_at, last_upload_at FROM albums WHERE deleted_at IS NULL ORDER BY id DESC LIMIT 1000",
        )
        .fetch_all(&state.content_read_pool),
    );
    let diaries = diaries_res.unwrap_or_default();
    let albums = albums_res.unwrap_or_default();

    for (id, created_at, updated_at) in diaries {
        let ts = if updated_at > 0 {
            updated_at
        } else {
            created_at
        };
        let lastmod_tag = format_lastmod(ts)
            .map(|d| format!("<lastmod>{}</lastmod>", d))
            .unwrap_or_default();
        xml.push_str(&format!(
            "  <url><loc>{}/log/{}</loc>{}<changefreq>monthly</changefreq><priority>0.7</priority></url>\n",
            xml_escape(&origin),
            id,
            lastmod_tag
        ));
    }

    for (id, created_at, last_upload_at) in albums {
        let ts = if last_upload_at > 0 {
            last_upload_at
        } else {
            created_at
        };
        let lastmod_tag = format_lastmod(ts)
            .map(|d| format!("<lastmod>{}</lastmod>", d))
            .unwrap_or_default();
        xml.push_str(&format!(
            "  <url><loc>{}/album/{}</loc>{}<changefreq>monthly</changefreq><priority>0.6</priority></url>\n",
            xml_escape(&origin),
            id,
            lastmod_tag
        ));
    }

    xml.push_str("</urlset>\n");

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/xml; charset=utf-8")
        .header(header::CACHE_CONTROL, "public, max-age=3600")
        .body(Body::from(xml))
        .unwrap()
}

pub(crate) async fn serve_robots_txt(headers: HeaderMap) -> Response {
    let origin = site_origin_from_headers(&headers);
    let body = format!(
        "User-agent: *\n\
         Allow: /\n\
         Disallow: /api/\n\
         Disallow: /edit/\n\
         Disallow: /settings\n\
         Disallow: /login\n\
         Disallow: /logout\n\
         \n\
         Sitemap: {}/sitemap.xml\n",
        origin
    );
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(header::CACHE_CONTROL, "public, max-age=86400")
        .body(Body::from(body))
        .unwrap()
}

pub(crate) async fn serve_favicon() -> Response {
    let file_path = config::app_base_dir().join("favicon.ico");
    if !fs::try_exists(&file_path).await.unwrap_or(false) {
        generate_circular_favicon().await;
    }
    match fs::read(&file_path).await {
        Ok(bytes) => Response::builder()
            .header(header::CONTENT_TYPE, "image/x-icon")
            .header(header::CACHE_CONTROL, "public, max-age=86400")
            .body(Body::from(bytes))
            .unwrap(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

pub(crate) async fn serve_favicon_png() -> Response {
    let file_path = config::app_base_dir().join("favicon-96.png");
    if !fs::try_exists(&file_path).await.unwrap_or(false) {
        generate_circular_favicon().await;
    }
    match fs::read(&file_path).await {
        Ok(bytes) => Response::builder()
            .header(header::CONTENT_TYPE, "image/png")
            .header(header::CACHE_CONTROL, "public, max-age=86400")
            .body(Body::from(bytes))
            .unwrap(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

pub(crate) async fn serve_shell_css(Path(req_hash): Path<String>, headers: HeaderMap) -> Response {
    let (hash, css) = page::shell_css_asset();
    let etag = format!("\"css-{}\"", hash);
    if let Some(inm) = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        && (inm.trim() == "*" || inm.split(',').any(|t| t.trim() == etag))
    {
        return Response::builder()
            .status(StatusCode::NOT_MODIFIED)
            .header(header::ETAG, &etag)
            .header(header::CACHE_CONTROL, "public, max-age=31536000, immutable")
            .body(Body::empty())
            .unwrap();
    }
    let clean_hash = req_hash.strip_suffix(".css").unwrap_or(&req_hash);
    let cache_ctrl = if clean_hash == hash {
        "public, max-age=31536000, immutable"
    } else {
        "public, max-age=300"
    };
    Response::builder()
        .header(header::CONTENT_TYPE, "text/css; charset=utf-8")
        .header(header::ETAG, &etag)
        .header(header::CACHE_CONTROL, cache_ctrl)
        .body(Body::from(css))
        .unwrap()
}

const STYLE_ASSET_MAX_SVG_BYTES: u64 = 2 * 1024 * 1024;
const STYLE_ASSET_MAX_ICO_BYTES: u64 = 1024 * 1024;
const STYLE_ASSET_MAX_FONT_BYTES: u64 = 8 * 1024 * 1024;
const STYLE_ASSET_MAX_IMAGE_BYTES: u64 = 16 * 1024 * 1024;

fn style_asset_max_bytes(ext: Option<&str>) -> u64 {
    match ext {
        Some("svg") => STYLE_ASSET_MAX_SVG_BYTES,
        Some("ico") => STYLE_ASSET_MAX_ICO_BYTES,
        Some("woff2") | Some("woff") | Some("ttf") | Some("otf") => STYLE_ASSET_MAX_FONT_BYTES,
        Some("jpg") | Some("jpeg") | Some("png") | Some("webp") | Some("avif") | Some("gif") => {
            STYLE_ASSET_MAX_IMAGE_BYTES
        }
        _ => STYLE_ASSET_MAX_SVG_BYTES,
    }
}

async fn serve_opened_style_asset(std_file: std::fs::File, file_path: PathBuf) -> Response {
    use tokio::io::AsyncReadExt;

    let ext = file_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    let max_bytes = style_asset_max_bytes(ext.as_deref());

    let file = fs::File::from_std(std_file);
    let Ok(meta) = file.metadata().await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !meta.is_file() {
        return StatusCode::NOT_FOUND.into_response();
    }
    if meta.len() > max_bytes {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }

    let mut bytes = Vec::with_capacity((meta.len().min(max_bytes)) as usize);
    let mut limited = file.take(max_bytes + 1);
    if limited.read_to_end(&mut bytes).await.is_err() {
        return StatusCode::NOT_FOUND.into_response();
    }
    if bytes.len() as u64 > max_bytes {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }

    let mime = match ext.as_deref() {
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        Some("avif") => "image/avif",
        Some("gif") => "image/gif",
        Some("svg") => "image/svg+xml",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("ttf") => "font/ttf",
        Some("otf") => "font/otf",
        _ => "application/octet-stream",
    };
    let mut resp = Response::new(Body::from(bytes));
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    resp.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=86400"),
    );
    resp
}

pub(crate) async fn serve_style_asset(Path(rel): Path<String>) -> Response {
    let Some((std_file, file_path)) = style_pack::open_style_asset_file(&rel) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    serve_opened_style_asset(std_file, file_path).await
}

pub(crate) async fn serve_shell_js(Path(req_hash): Path<String>, headers: HeaderMap) -> Response {
    let (hash, js) = page::shell_js_asset();
    let etag = format!("\"js-{}\"", hash);
    if let Some(inm) = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        && (inm.trim() == "*" || inm.split(',').any(|t| t.trim() == etag))
    {
        return Response::builder()
            .status(StatusCode::NOT_MODIFIED)
            .header(header::ETAG, &etag)
            .header(header::CACHE_CONTROL, "public, max-age=31536000, immutable")
            .body(Body::empty())
            .unwrap();
    }
    let clean_hash = req_hash.strip_suffix(".js").unwrap_or(&req_hash);
    let cache_ctrl = if clean_hash == hash {
        "public, max-age=31536000, immutable"
    } else {
        "public, max-age=300"
    };
    Response::builder()
        .header(
            header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )
        .header(header::ETAG, &etag)
        .header(header::CACHE_CONTROL, cache_ctrl)
        .body(Body::from(js))
        .unwrap()
}

pub(crate) async fn serve_runtime_js(Path(req_hash): Path<String>, headers: HeaderMap) -> Response {
    let (hash, js) = crate::web::runtime::runtime_js_asset();
    let etag = format!("\"runtime-{}\"", hash);
    if let Some(inm) = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        && (inm.trim() == "*" || inm.split(',').any(|t| t.trim() == etag))
    {
        return Response::builder()
            .status(StatusCode::NOT_MODIFIED)
            .header(header::ETAG, &etag)
            .header(header::CACHE_CONTROL, "public, max-age=31536000, immutable")
            .body(Body::empty())
            .unwrap();
    }
    let clean_hash = req_hash.strip_suffix(".js").unwrap_or(&req_hash);
    let cache_ctrl = if clean_hash == hash {
        "public, max-age=31536000, immutable"
    } else {
        "public, max-age=300"
    };
    Response::builder()
        .header(
            header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )
        .header(header::ETAG, &etag)
        .header(header::CACHE_CONTROL, cache_ctrl)
        .body(Body::from(js))
        .unwrap()
}

async fn ensure_optimized_owner_avatar(src_path: PathBuf) -> PathBuf {
    let Ok(src_meta) = fs::metadata(&src_path).await else {
        return src_path;
    };
    if src_meta.len() <= 45 * 1024 {
        return src_path;
    }
    let src_mtime = src_meta.modified().unwrap_or(UNIX_EPOCH);
    let opt_path = src_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join(".avatar_400.jpg");
    if let Ok(opt_meta) = fs::metadata(&opt_path).await
        && opt_meta.len() > 256
        && opt_meta.modified().unwrap_or(UNIX_EPOCH) >= src_mtime
    {
        return opt_path;
    }
    let src_clone = src_path.clone();
    let opt_clone = opt_path.clone();
    let ok = tokio::task::spawn_blocking(move || {
        let Ok(bytes) = std::fs::read(&src_clone) else {
            return false;
        };
        let Ok(img) = image::load_from_memory(&bytes) else {
            return false;
        };
        let resized = if img.width() > 400 || img.height() > 400 {
            img.resize(400, 400, image::imageops::FilterType::Lanczos3)
        } else {
            img
        };
        let rgb = resized.to_rgb8();
        let tmp_path = opt_clone.with_extension("tmp.jpg");
        if let Ok(mut f) = std::fs::File::create(&tmp_path) {
            let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut f, 84);
            if enc.encode_image(&rgb).is_ok() {
                drop(f);
                if std::fs::rename(&tmp_path, &opt_clone).is_ok() {
                    return true;
                }
            }
        }
        let _ = std::fs::remove_file(&tmp_path);
        false
    })
    .await
    .unwrap_or(false);
    if ok { opt_path } else { src_path }
}

pub(crate) async fn serve_owner_source(
    Path(filename): Path<String>,
    headers: HeaderMap,
) -> Response {
    if !is_safe_path_segment(&filename) || filename.to_ascii_lowercase().ends_with(".toml") {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let base_dir = config::app_base_dir().join(OWNER_SOURCE_DIR);
    let file_path = base_dir.join(&filename);
    if !ensure_within_dir(&base_dir, &file_path) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let serve_path = if filename.eq_ignore_ascii_case("avatar.jpg") {
        ensure_optimized_owner_avatar(file_path).await
    } else {
        file_path
    };
    serve_static_file_with_cache(serve_path, &headers, "public, max-age=86400").await
}

pub(crate) async fn serve_zone_source(
    Path((kind, ts, filename)): Path<(String, String, String)>,
    headers: HeaderMap,
) -> Response {
    if !matches!(
        kind.as_str(),
        "image" | "text" | "diary" | "comment" | "media"
    ) || !is_safe_path_segment(&ts)
        || !is_safe_path_segment(&filename)
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let base_dir = PathBuf::from(ZONE_SOURCE_DIR);
    let file_path = base_dir.join(&kind).join(&ts).join(&filename);
    if !ensure_within_dir(&base_dir, &file_path) {
        return StatusCode::NOT_FOUND.into_response();
    }
    serve_static_file(file_path, &headers).await
}

/// 解析 HTTP `Range` 请求头（支持 `bytes=start-end`、`bytes=start-`、`bytes=-suffix`）。
pub fn parse_byte_range(range_header: &str, file_size: u64) -> Option<(u64, u64)> {
    let s = range_header.trim().strip_prefix("bytes=")?;
    let first = s.split(',').next()?.trim();
    let (start_s, end_s) = first.split_once('-')?;
    if file_size == 0 {
        return None;
    }
    if start_s.is_empty() {
        let suffix: u64 = end_s.parse().ok()?;
        if suffix == 0 {
            return None;
        }
        let start = file_size.saturating_sub(suffix);
        return Some((start, file_size - 1));
    }
    let start: u64 = start_s.parse().ok()?;
    if start >= file_size {
        return None;
    }
    // 对未指定结束字节的开放式 Range（如 bytes=0-），限制单次分片上限为 2MB，减少首帧与拖动等待
    const MAX_CHUNK: u64 = 2 * 1024 * 1024;
    let end = if end_s.is_empty() {
        (start.saturating_add(MAX_CHUNK - 1)).min(file_size - 1)
    } else {
        end_s.parse::<u64>().ok()?.min(file_size - 1)
    };
    if end < start {
        return None;
    }
    Some((start, end))
}

fn build_etag(file_size: u64, mtime: SystemTime) -> String {
    let nanos = mtime
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("\"{:x}-{:x}\"", file_size, nanos)
}

pub(crate) async fn serve_static_file(file_path: PathBuf, headers: &HeaderMap) -> Response {
    let ext = file_path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_lowercase());
    let is_owner_asset = file_path.to_string_lossy().contains(OWNER_SOURCE_DIR);
    let is_media = matches!(
        ext.as_deref(),
        Some("png")
            | Some("jpg")
            | Some("jpeg")
            | Some("webp")
            | Some("gif")
            | Some("avif")
            | Some("heic")
            | Some("heif")
            | Some("jxl")
            | Some("mp4")
            | Some("m4v")
            | Some("webm")
            | Some("mov")
            | Some("mkv")
    );
    let cache_ctrl = if is_owner_asset || is_media {
        "public, max-age=2592000"
    } else {
        "no-cache"
    };
    serve_static_file_with_cache(file_path, headers, cache_ctrl).await
}

pub(crate) async fn serve_static_file_with_cache(
    file_path: PathBuf,
    headers: &HeaderMap,
    cache_ctrl: &'static str,
) -> Response {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};

    let Ok(mut file) = fs::File::open(&file_path).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(meta) = file.metadata().await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !meta.is_file() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let file_size = meta.len();
    let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
    let etag = build_etag(file_size, mtime);

    if let Some(inm) = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        && (inm.trim() == "*" || inm.split(',').any(|t| t.trim() == etag))
    {
        return Response::builder()
            .status(StatusCode::NOT_MODIFIED)
            .header(header::ETAG, &etag)
            .header(header::CACHE_CONTROL, cache_ctrl)
            .body(Body::empty())
            .unwrap();
    }

    let ext = file_path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_lowercase());
    let mime = match ext.as_deref() {
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("svg") => "image/svg+xml",
        Some("avif") => "image/avif",
        Some("heic") => "image/heic",
        Some("heif") => "image/heif",
        Some("jxl") => "image/jxl",
        Some("mp4") | Some("m4v") => "video/mp4",
        Some("webm") => "video/webm",
        Some("mov") => "video/quicktime",
        Some("mkv") => "video/x-matroska",
        Some("json") => "application/json; charset=utf-8",
        Some("md") => "text/markdown; charset=utf-8",
        Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    };

    if let Some(range_val) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        let Some((start, end)) = parse_byte_range(range_val, file_size) else {
            return Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{}", file_size))
                .header(header::ACCEPT_RANGES, "bytes")
                .body(Body::empty())
                .unwrap();
        };
        let chunk_len = end - start + 1;
        if file.seek(std::io::SeekFrom::Start(start)).await.is_err() {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
        let mut buf = vec![0u8; chunk_len as usize];
        if file.read_exact(&mut buf).await.is_err() {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
        return Response::builder()
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_TYPE, mime)
            .header(header::ACCEPT_RANGES, "bytes")
            .header(
                header::CONTENT_RANGE,
                format!("bytes {}-{}/{}", start, end, file_size),
            )
            .header(header::CONTENT_LENGTH, chunk_len.to_string())
            .header(header::ETAG, &etag)
            .header(header::CACHE_CONTROL, cache_ctrl)
            .body(Body::from(buf))
            .unwrap();
    }

    let mut bytes = Vec::with_capacity(file_size.min(64 * 1024 * 1024) as usize);
    if file.read_to_end(&mut bytes).await.is_err() {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    Response::builder()
        .header(header::CONTENT_TYPE, mime)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, file_size.to_string())
        .header(header::ETAG, &etag)
        .header(header::CACHE_CONTROL, cache_ctrl)
        .body(Body::from(bytes))
        .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_segment_rejects_traversal_separators_and_nul() {
        assert!(is_safe_path_segment("photo-01_final.webp"));
        assert!(is_safe_path_segment("中文文件名.png"));
        assert!(!is_safe_path_segment(""));
        assert!(!is_safe_path_segment("."));
        assert!(!is_safe_path_segment(".."));
        assert!(!is_safe_path_segment("a..b"));
        assert!(!is_safe_path_segment("sub/file.txt"));
        assert!(!is_safe_path_segment("sub\\file.txt"));
        assert!(!is_safe_path_segment("bad\0file.txt"));
    }

    #[test]
    fn parse_byte_range_handles_all_rfc_boundaries_and_invalid_inputs() {
        assert_eq!(parse_byte_range("bytes=0-0", 1), Some((0, 0)));
        assert_eq!(parse_byte_range("bytes=0-", 100), Some((0, 99)));
        assert_eq!(parse_byte_range("bytes=99-99", 100), Some((99, 99)));
        assert_eq!(parse_byte_range("bytes=100-100", 100), None);
        assert_eq!(parse_byte_range("bytes=-25", 100), Some((75, 99)));
        assert_eq!(parse_byte_range("bytes=-500", 100), Some((0, 99)));
        assert_eq!(parse_byte_range("bytes=-0", 100), None);
        assert_eq!(parse_byte_range("bytes=50-10", 100), None);
        assert_eq!(parse_byte_range("bytes=0-10", 0), None);
        assert_eq!(parse_byte_range("bytes=abc-def", 100), None);
        assert_eq!(parse_byte_range("chars=0-10", 100), None);
    }

    #[test]
    fn xml_escape_and_lastmod_handle_utc_seconds_millis_and_non_positive() {
        assert_eq!(xml_escape("plain"), "plain");
        assert_eq!(xml_escape("&<>\"'"), "&amp;&lt;&gt;&quot;&apos;");
        assert_eq!(format_lastmod(-10), None);
        assert_eq!(format_lastmod(0), None);
        // 2026-01-01 16:00:00 UTC（秒级与毫秒级均应按 UTC 格式化）
        assert_eq!(
            format_lastmod(1_767_283_200),
            Some("2026-01-01".to_string())
        );
        assert_eq!(
            format_lastmod(1_767_283_200_000),
            Some("2026-01-01".to_string())
        );
        // 2026-01-02 00:00:00 UTC
        assert_eq!(
            format_lastmod(1_767_312_000),
            Some("2026-01-02".to_string())
        );
    }

    #[test]
    fn runtime_asset_handler_uses_open_file() {
        let src = include_str!("seo_static.rs");
        let helper_start = src
            .find("async fn serve_opened_style_asset")
            .expect("serve_opened_style_asset helper must exist");
        let handler_end = src[helper_start..]
            .find("pub(crate) async fn serve_shell_js")
            .map(|off| helper_start + off)
            .expect("serve_shell_js must follow serve_style_asset");
        let handler_body = &src[helper_start..handler_end];
        assert!(
            handler_body.contains("style_pack::open_style_asset_file(&rel)"),
            "serve_style_asset must open style assets via verified file handle"
        );
        assert!(
            handler_body.contains("fs::File::from_std(std_file)"),
            "serve_opened_style_asset must read from the already-opened std::fs::File handle"
        );
        assert!(
            !handler_body.contains("resolve_style_asset_file"),
            "serve_style_asset must not re-open paths returned by resolve_style_asset_file"
        );
        assert!(
            !handler_body.contains("fs::read("),
            "serve_style_asset must not use path-based tokio::fs::read"
        );
    }

    fn unique_test_pack_dir(prefix: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        std::env::temp_dir().join(format!("{}-{}-{}", prefix, std::process::id(), nanos))
    }

    fn test_style_asset_router(pack_dir: PathBuf) -> axum::Router {
        use axum::routing::get;
        axum::Router::new().route(
            "/style-assets/{*rel}",
            get(move |Path(rel): Path<String>| {
                let pack_dir = pack_dir.clone();
                async move {
                    let Some((std_file, file_path)) =
                        sanctuary_style::open_style_asset(&pack_dir, &rel)
                    else {
                        return StatusCode::NOT_FOUND.into_response();
                    };
                    serve_opened_style_asset(std_file, file_path).await
                }
            }),
        )
    }

    #[tokio::test]
    async fn style_asset_http_behavior_covers_mime_security_limits_and_handle_stability() {
        use axum::http::Request;
        use tower::ServiceExt;

        let root = unique_test_pack_dir("sanctuary-seo-style-http");
        let pack_dir = root.join("My-Theme.style");
        let outside_dir = root.join("outside");
        std::fs::create_dir_all(pack_dir.join("assets/fonts")).unwrap();
        std::fs::create_dir_all(pack_dir.join("backgrounds")).unwrap();
        std::fs::create_dir_all(&outside_dir).unwrap();

        std::fs::write(pack_dir.join("assets/logo.png"), b"PNG_BYTES").unwrap();
        std::fs::write(pack_dir.join("assets/icon.svg"), b"<svg></svg>").unwrap();
        std::fs::write(pack_dir.join("assets/fonts/inter.woff2"), b"WOFF2_BYTES").unwrap();
        std::fs::write(
            pack_dir.join("assets/oversized.ico"),
            vec![0x42u8; (STYLE_ASSET_MAX_ICO_BYTES + 1) as usize],
        )
        .unwrap();
        std::fs::write(
            pack_dir.join("assets/oversized.svg"),
            vec![b'a'; (STYLE_ASSET_MAX_SVG_BYTES + 1) as usize],
        )
        .unwrap();
        std::fs::write(outside_dir.join("secret.png"), b"SECRET_OUTSIDE").unwrap();
        std::fs::write(pack_dir.join("manifest.json"), b"{}").unwrap();

        let symlink_file = pack_dir.join("assets/escape.png");
        let symlink_dir = pack_dir.join("assets/linked");
        #[cfg(unix)]
        let symlinks_created = {
            std::os::unix::fs::symlink(outside_dir.join("secret.png"), &symlink_file).unwrap();
            std::os::unix::fs::symlink(&outside_dir, &symlink_dir).unwrap();
            true
        };
        #[cfg(windows)]
        let symlinks_created =
            std::os::windows::fs::symlink_file(outside_dir.join("secret.png"), &symlink_file)
                .is_ok()
                && std::os::windows::fs::symlink_dir(&outside_dir, &symlink_dir).is_ok();
        #[cfg(not(any(unix, windows)))]
        let symlinks_created = false;

        let app = test_style_asset_router(pack_dir.clone());

        // 1. 合法图片返回 200 与正确 MIME
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/style-assets/assets/logo.png")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers().get(header::CONTENT_TYPE).unwrap(),
            "image/png"
        );
        let body = axum::body::to_bytes(resp.into_body(), 1024).await.unwrap();
        assert_eq!(&body[..], b"PNG_BYTES");

        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/style-assets/assets/icon.svg")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers().get(header::CONTENT_TYPE).unwrap(),
            "image/svg+xml"
        );

        // 2. 合法字体返回 200 与正确 MIME
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/style-assets/assets/fonts/inter.woff2")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers().get(header::CONTENT_TYPE).unwrap(),
            "font/woff2"
        );
        let body = axum::body::to_bytes(resp.into_body(), 1024).await.unwrap();
        assert_eq!(&body[..], b"WOFF2_BYTES");

        // 3. 路径遍历返回 404
        for bad_uri in [
            "/style-assets/../manifest.json",
            "/style-assets/assets/../manifest.json",
            "/style-assets/assets/../../outside/secret.png",
        ] {
            let resp = app
                .clone()
                .oneshot(Request::builder().uri(bad_uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::NOT_FOUND, "uri={bad_uri}");
        }

        // 4. 符号链接逃逸（文件与目录）返回 404
        if symlinks_created {
            for link_uri in [
                "/style-assets/assets/escape.png",
                "/style-assets/assets/linked/secret.png",
            ] {
                let resp = app
                    .clone()
                    .oneshot(
                        Request::builder()
                            .uri(link_uri)
                            .body(Body::empty())
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(resp.status(), StatusCode::NOT_FOUND, "uri={link_uri}");
            }
        }

        // 5. 不存在的文件返回 404
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/style-assets/assets/missing.png")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);

        // 6. 超大资源按类型限制返回 413 PAYLOAD_TOO_LARGE
        for oversized_uri in [
            "/style-assets/assets/oversized.ico",
            "/style-assets/assets/oversized.svg",
        ] {
            let resp = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(oversized_uri)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                resp.status(),
                StatusCode::PAYLOAD_TOO_LARGE,
                "uri={oversized_uri}"
            );
        }

        // 7. 文件打开后替换原路径，已打开句柄仍然读取原文件内容
        let swap_path = pack_dir.join("assets/swap.png");
        std::fs::write(&swap_path, b"ORIGINAL_PNG_CONTENT").unwrap();
        let (opened_file, resolved_path) =
            sanctuary_style::open_style_asset(&pack_dir, "assets/swap.png")
                .expect("swap.png should open");
        let replacement_tmp = pack_dir.join("assets/swap.new.tmp");
        std::fs::write(&replacement_tmp, b"REPLACED_PNG_CONTENT").unwrap();
        if std::fs::rename(&replacement_tmp, &swap_path).is_ok() {
            let resp = serve_opened_style_asset(opened_file, resolved_path).await;
            assert_eq!(resp.status(), StatusCode::OK);
            assert_eq!(
                resp.headers().get(header::CONTENT_TYPE).unwrap(),
                "image/png"
            );
            let body = axum::body::to_bytes(resp.into_body(), 1024).await.unwrap();
            assert_eq!(&body[..], b"ORIGINAL_PNG_CONTENT");
        }

        let _ = std::fs::remove_dir_all(&root);
    }
}
