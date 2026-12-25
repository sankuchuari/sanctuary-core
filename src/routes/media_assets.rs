//! 媒体上传、视频封面提取、图片缩略图、外链图片代理缓存与社交图标抓取（含 SSRF 防护）。

use super::seo_static::serve_static_file_with_cache;
use super::verify_web_owner;
use crate::{
    AppState, config,
    config::{OWNER_SOURCE_DIR, ZONE_SOURCE_DIR},
};
use axum::{
    Json,
    body::Body,
    extract::{Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::fs;

#[derive(Deserialize)]
pub(crate) struct VideoPosterQuery {
    src: String,
}

static POSTER_SEM: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();

fn poster_semaphore() -> &'static tokio::sync::Semaphore {
    POSTER_SEM.get_or_init(|| {
        let n = std::thread::available_parallelism()
            .map(|c| c.get() / 2)
            .unwrap_or(2)
            .clamp(2, 6);
        tokio::sync::Semaphore::new(n)
    })
}

pub(crate) fn is_local_video_ext(ext: &str) -> bool {
    matches!(ext, "mp4" | "m4v" | "webm" | "mov" | "mkv")
}

fn resolve_safe_zone_video(src: &str) -> Option<PathBuf> {
    let clean = src
        .split('#')
        .next()
        .unwrap_or(src)
        .split('?')
        .next()
        .unwrap_or(src)
        .trim();
    let rel = clean.strip_prefix(&format!("/{}/", ZONE_SOURCE_DIR))?;
    let mut parts = rel.split('/');
    let kind = parts.next()?;
    let ts = parts.next()?;
    let filename = parts.next()?;
    if parts.next().is_some()
        || !matches!(kind, "image" | "text" | "diary" | "comment" | "media")
        || ts.is_empty()
        || filename.is_empty()
        || ts.contains("..")
        || ts.contains('\\')
        || filename.contains("..")
        || filename.contains('\\')
    {
        return None;
    }
    let ext = filename.rsplit('.').next()?.to_lowercase();
    if !is_local_video_ext(&ext) {
        return None;
    }
    Some(
        PathBuf::from(ZONE_SOURCE_DIR)
            .join(kind)
            .join(ts)
            .join(filename),
    )
}

fn poster_cache_path_for(video_path: &std::path::Path, webp: bool) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    video_path.to_string_lossy().hash(&mut hasher);
    let ext = if webp { "webp" } else { "jpg" };
    PathBuf::from(ZONE_SOURCE_DIR)
        .join(".posters")
        .join(format!("{:016x}_v2.{}", hasher.finish(), ext))
}

pub(crate) async fn ensure_video_poster(video_path: PathBuf, wants_webp: bool) -> Option<PathBuf> {
    let v_meta = fs::metadata(&video_path).await.ok()?;
    if !v_meta.is_file() {
        return None;
    }
    let v_mtime = v_meta.modified().unwrap_or(UNIX_EPOCH);
    let poster_path = poster_cache_path_for(&video_path, wants_webp);

    if let Ok(p_meta) = fs::metadata(&poster_path).await {
        let p_mtime = p_meta.modified().unwrap_or(UNIX_EPOCH);
        if p_meta.len() > 128 && p_mtime >= v_mtime {
            return Some(poster_path);
        }
    }

    let _permit = poster_semaphore().acquire().await.ok()?;
    if let Ok(p_meta) = fs::metadata(&poster_path).await {
        let p_mtime = p_meta.modified().unwrap_or(UNIX_EPOCH);
        if p_meta.len() > 128 && p_mtime >= v_mtime {
            return Some(poster_path);
        }
    }

    let ffmpeg = crate::core::find_ffmpeg()?;
    if let Some(parent) = poster_path.parent() {
        let _ = fs::create_dir_all(parent).await;
    }
    let tmp_path = poster_path.with_extension(if wants_webp { "tmp.webp" } else { "tmp.jpg" });
    let v_owned = video_path.clone();
    let p_owned = poster_path.clone();
    let t_owned = tmp_path.clone();

    let ok = tokio::task::spawn_blocking(move || {
        for seek in ["0.5", "0"] {
            let _ = std::fs::remove_file(&t_owned);
            let mut cmd = crate::core::new_background_command(&ffmpeg);
            cmd.args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-ss",
                seek,
                "-i",
                &v_owned.to_string_lossy(),
                "-frames:v",
                "1",
                "-vf",
                "scale='min(560,iw)':'min(756,ih)':force_original_aspect_ratio=decrease",
            ]);
            if wants_webp {
                cmd.args([
                    "-c:v",
                    "libwebp",
                    "-quality",
                    "75",
                    "-compression_level",
                    "4",
                ]);
            } else {
                cmd.args(["-q:v", "6"]);
            }
            cmd.arg(&t_owned);
            let status = cmd.status();
            if status.map(|s| s.success()).unwrap_or(false)
                && std::fs::metadata(&t_owned)
                    .map(|m| m.len() > 128)
                    .unwrap_or(false)
            {
                if std::fs::rename(&t_owned, &p_owned).is_ok() {
                    return true;
                }
            }
        }
        let _ = std::fs::remove_file(&t_owned);
        false
    })
    .await
    .unwrap_or(false);

    if ok { Some(poster_path) } else { None }
}

pub(crate) async fn api_video_poster(
    Query(q): Query<VideoPosterQuery>,
    headers: HeaderMap,
) -> Response {
    let Some(video_path) = resolve_safe_zone_video(&q.src) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let wants_webp = headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .map(|a| a.contains("image/webp"))
        .unwrap_or(false);
    let Some(poster_path) = ensure_video_poster(video_path, wants_webp).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mut resp =
        serve_static_file_with_cache(poster_path, &headers, "public, max-age=31536000, immutable")
            .await;
    resp.headers_mut()
        .insert(header::VARY, HeaderValue::from_static("Accept"));
    resp
}

#[derive(serde::Deserialize)]
pub(crate) struct ThumbQuery {
    src: String,
    w: Option<u32>,
}

fn resolve_safe_zone_image(raw_src: &str) -> Option<PathBuf> {
    let trimmed = raw_src.trim();
    let is_safe_img = |name: &str| {
        let lower = name.to_lowercase();
        lower.ends_with(".jpg")
            || lower.ends_with(".jpeg")
            || lower.ends_with(".png")
            || lower.ends_with(".webp")
            || lower.ends_with(".heic")
            || lower.ends_with(".heif")
            || lower.ends_with(".avif")
    };
    if let Some(filename) = trimmed.strip_prefix("/owner_source/") {
        if filename.is_empty()
            || filename.contains('/')
            || filename.contains("..")
            || filename.contains('\\')
            || filename.contains('\0')
            || !is_safe_img(filename)
        {
            return None;
        }
        return Some(PathBuf::from(OWNER_SOURCE_DIR).join(filename));
    }
    let rel = trimmed.strip_prefix("/zone_source/")?;
    let mut parts = rel.split('/');
    let kind = parts.next()?;
    let ts = parts.next()?;
    let filename = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    if kind.is_empty() || ts.is_empty() || filename.is_empty() {
        return None;
    }
    if [kind, ts, filename]
        .iter()
        .any(|s| s.contains("..") || s.contains('\\') || s.contains('\0'))
    {
        return None;
    }
    if !is_safe_img(filename) {
        return None;
    }
    Some(
        PathBuf::from(ZONE_SOURCE_DIR)
            .join(kind)
            .join(ts)
            .join(filename),
    )
}

fn thumb_semaphore() -> &'static tokio::sync::Semaphore {
    static SEM: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    SEM.get_or_init(|| {
        let n = std::thread::available_parallelism()
            .map(|c| c.get())
            .unwrap_or(4)
            .clamp(4, 12);
        tokio::sync::Semaphore::new(n)
    })
}

fn thumb_cache_path_for(img_path: &std::path::Path, max_w: u32, webp: bool) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    img_path.to_string_lossy().hash(&mut hasher);
    let ext = if webp { "webp" } else { "jpg" };
    PathBuf::from(ZONE_SOURCE_DIR).join(".thumbs").join(format!(
        "{:016x}_w{}_v3.{}",
        hasher.finish(),
        max_w,
        ext
    ))
}

async fn ensure_image_thumb(
    img_path: PathBuf,
    req_w: Option<u32>,
    wants_webp: bool,
) -> Option<PathBuf> {
    let i_meta = fs::metadata(&img_path).await.ok()?;
    if !i_meta.is_file() {
        return None;
    }
    let max_w = req_w.unwrap_or(560).clamp(64, 960);
    let max_h = ((max_w as f64) * 1.35).round() as u32;
    let orig_len = i_meta.len();
    // 极小图且无需显式缩放或 WebP 转换时直接返回原图
    if orig_len <= 15 * 1024 && req_w.is_none() && !wants_webp {
        return Some(img_path);
    }
    let i_mtime = i_meta.modified().unwrap_or(UNIX_EPOCH);
    let ffmpeg_opt = crate::core::find_ffmpeg();
    let use_webp = wants_webp && ffmpeg_opt.is_some();
    let thumb_path = thumb_cache_path_for(&img_path, max_w, use_webp);

    if let Ok(t_meta) = fs::metadata(&thumb_path).await {
        let t_mtime = t_meta.modified().unwrap_or(UNIX_EPOCH);
        if t_meta.len() > 128 && t_mtime >= i_mtime {
            return Some(thumb_path);
        }
    }

    let _permit = thumb_semaphore().acquire().await.ok()?;
    if let Ok(t_meta) = fs::metadata(&thumb_path).await {
        let t_mtime = t_meta.modified().unwrap_or(UNIX_EPOCH);
        if t_meta.len() > 128 && t_mtime >= i_mtime {
            return Some(thumb_path);
        }
    }

    if let Some(parent) = thumb_path.parent() {
        let _ = fs::create_dir_all(parent).await;
    }
    let tmp_path = thumb_path.with_extension(if use_webp { "tmp.webp" } else { "tmp.jpg" });
    let i_owned = img_path.clone();
    let t_owned = thumb_path.clone();
    let tmp_owned = tmp_path.clone();

    let ok = tokio::task::spawn_blocking(move || {
        let vf = format!(
            "scale='min({max_w},iw)':'min({max_h},ih)':force_original_aspect_ratio=decrease"
        );
        // 浏览器支持 WebP 时优先用 ffmpeg 输出 WebP
        if use_webp {
            if let Some(ref ffmpeg) = ffmpeg_opt {
                let _ = std::fs::remove_file(&tmp_owned);
                let status = crate::core::new_background_command(ffmpeg)
                    .args([
                        "-y",
                        "-hide_banner",
                        "-loglevel",
                        "error",
                        "-i",
                        &i_owned.to_string_lossy(),
                        "-frames:v",
                        "1",
                        "-vf",
                        &vf,
                        "-c:v",
                        "libwebp",
                        "-quality",
                        "75",
                        "-compression_level",
                        "4",
                        &tmp_owned.to_string_lossy(),
                    ])
                    .status();
                if status.map(|s| s.success()).unwrap_or(false)
                    && std::fs::metadata(&tmp_owned)
                        .map(|m| m.len() > 128)
                        .unwrap_or(false)
                    && std::fs::rename(&tmp_owned, &t_owned).is_ok()
                {
                    return true;
                }
                let _ = std::fs::remove_file(&tmp_owned);
            }
            return false;
        }
        // JPEG 路径：优先使用 Rust image crate 快速解码缩放 JPEG/PNG
        let lower = i_owned.to_string_lossy().to_lowercase();
        if lower.ends_with(".jpg") || lower.ends_with(".jpeg") || lower.ends_with(".png") {
            if let Ok(img) = image::open(&i_owned) {
                let (w, h) = (img.width(), img.height());
                let resized = if w > max_w || h > max_h {
                    img.resize(max_w, max_h, image::imageops::FilterType::Triangle)
                } else {
                    img
                };
                let rgb = resized.to_rgb8();
                let mut out = std::fs::File::create(&tmp_owned).ok();
                if let Some(ref mut f) = out {
                    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(f, 74);
                    if enc.encode_image(&rgb).is_ok() {
                        drop(out);
                        if std::fs::rename(&tmp_owned, &t_owned).is_ok() {
                            return true;
                        }
                    }
                }
                let _ = std::fs::remove_file(&tmp_owned);
            }
        }
        // WebP/HEIC/AVIF 等格式走 ffmpeg 兜底转 JPEG
        if let Some(ffmpeg) = ffmpeg_opt {
            let _ = std::fs::remove_file(&tmp_owned);
            let status = crate::core::new_background_command(&ffmpeg)
                .args([
                    "-y",
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-i",
                    &i_owned.to_string_lossy(),
                    "-frames:v",
                    "1",
                    "-vf",
                    &vf,
                    "-q:v",
                    "4",
                    &tmp_owned.to_string_lossy(),
                ])
                .status();
            if status.map(|s| s.success()).unwrap_or(false)
                && std::fs::metadata(&tmp_owned)
                    .map(|m| m.len() > 128)
                    .unwrap_or(false)
                && std::fs::rename(&tmp_owned, &t_owned).is_ok()
            {
                return true;
            }
            let _ = std::fs::remove_file(&tmp_owned);
        }
        false
    })
    .await
    .unwrap_or(false);

    if ok { Some(thumb_path) } else { Some(img_path) }
}

#[derive(Deserialize)]
pub(crate) struct ExtImgQuery {
    url: String,
}

fn ext_img_semaphore() -> &'static tokio::sync::Semaphore {
    static SEM: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    SEM.get_or_init(|| {
        let n = std::thread::available_parallelism()
            .map(|c| c.get() * 2)
            .unwrap_or(6)
            .clamp(6, 16);
        tokio::sync::Semaphore::new(n)
    })
}

/// 判断外部图片主机是否在允许代理缓存的白名单内（防范 SSRF）。
pub fn is_allowed_ext_img_host(host: &str) -> bool {
    let h = host.trim().to_ascii_lowercase();
    let h = h.split(':').next().unwrap_or("");
    if h.is_empty() {
        return false;
    }
    const EXACT: &[&str] = &[
        "pbs.twimg.com",
        "abs.twimg.com",
        "ton.twimg.com",
        "video.twimg.com",
        "qzonestyle.gtimg.cn",
        "ali-imgs.acfun.cn",
        "cdn.jsdelivr.net",
    ];
    if EXACT.contains(&h) {
        return true;
    }
    const SUFFIXES: &[&str] = &["qpic.cn", "photo.store.qq.com", "qlogo.cn"];
    if SUFFIXES
        .iter()
        .any(|suf| h == *suf || h.ends_with(&format!(".{}", suf)))
    {
        return true;
    }
    config::ext_img_allowed_hosts().iter().any(|rule| {
        if let Some(suf) = rule.strip_prefix('.') {
            !suf.is_empty() && (h == suf || h.ends_with(&format!(".{}", suf)))
        } else {
            h == rule.as_str()
        }
    })
}

/// 校验外部图片 URL 是否符合安全协议与白名单主机要求。
pub fn is_allowed_ext_img_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 2048 || trimmed.chars().any(|c| c.is_control()) {
        return false;
    }
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return false;
    }
    let authority = rest.split('/').next().unwrap_or("").trim();
    if authority.is_empty()
        || authority.contains('@')
        || authority.contains(' ')
        || authority.contains("..")
        || authority.contains(':')
    {
        return false;
    }
    is_allowed_ext_img_host(authority)
}

/// 根据文件魔数嗅探常见图片格式扩展名（GIF / PNG / JPEG / WebP / AVIF / SVG）。
pub fn sniff_image_ext(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() < 8 {
        return None;
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some("gif");
    }
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some("png");
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("jpg");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("webp");
    }
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        let brand = &bytes[8..12];
        if brand == b"avif" || brand == b"avis" {
            return Some("avif");
        }
    }
    let head_len = bytes.len().min(512);
    let head = String::from_utf8_lossy(&bytes[..head_len]).to_ascii_lowercase();
    let trimmed = head.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    if trimmed.starts_with("<svg") || (trimmed.starts_with("<?xml") && head.contains("<svg")) {
        return Some("svg");
    }
    None
}

fn ext_cache_key(url: &str) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, url.as_bytes());
    let mut hex = String::with_capacity(32);
    for b in &digest.as_ref()[..16] {
        hex.push_str(&format!("{:02x}", b));
    }
    hex
}

async fn find_existing_ext_cache(cache_dir: &std::path::Path, key: &str) -> Option<PathBuf> {
    for ext in ["webp", "jpg", "png", "gif", "svg", "avif"] {
        let p = cache_dir.join(format!("{}.{}", key, ext));
        if fs::metadata(&p)
            .await
            .map(|m| m.is_file() && m.len() > 0)
            .unwrap_or(false)
        {
            return Some(p);
        }
    }
    None
}

async fn ensure_ext_image_cached(url: &str) -> Option<PathBuf> {
    let trimmed = url.trim();
    if !is_allowed_ext_img_url(trimmed) {
        return None;
    }
    let cache_dir = PathBuf::from(ZONE_SOURCE_DIR).join(".ext_cache");
    let key = ext_cache_key(trimmed);
    if let Some(hit) = find_existing_ext_cache(&cache_dir, &key).await {
        return Some(hit);
    }

    let fail_path = cache_dir.join(format!("{}.fail", key));
    if let Ok(meta) = fs::metadata(&fail_path).await {
        if let Ok(modified) = meta.modified() {
            if SystemTime::now()
                .duration_since(modified)
                .map(|d| d.as_secs() < 600)
                .unwrap_or(false)
            {
                return None;
            }
        }
    }

    let _permit = ext_img_semaphore().acquire().await.ok()?;
    if let Some(hit) = find_existing_ext_cache(&cache_dir, &key).await {
        return Some(hit);
    }
    let _ = fs::create_dir_all(&cache_dir).await;

    let url_owned = trimmed.to_string();
    let dir_owned = cache_dir.clone();
    let key_owned = key.clone();
    let fail_owned = fail_path.clone();

    tokio::task::spawn_blocking(move || -> Option<PathBuf> {
        let out = crate::core::new_background_command("curl")
            .args([
                "-fsSL",
                "--proto",
                "=http,https",
                "--connect-timeout",
                "4",
                "--max-time",
                "12",
                "--max-filesize",
                "15728640",
                "-A",
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36",
                &url_owned,
            ])
            .output()
            .ok();

        let bytes = match out {
            Some(o) if o.status.success() && !o.stdout.is_empty() => o.stdout,
            _ => {
                let _ = std::fs::write(&fail_owned, b"1");
                return None;
            }
        };
        let Some(ext) = sniff_image_ext(&bytes) else {
            let _ = std::fs::write(&fail_owned, b"1");
            return None;
        };
        let final_path = dir_owned.join(format!("{}.{}", key_owned, ext));
        let tmp_path = dir_owned.join(format!("{}.tmp.{}", key_owned, ext));
        if std::fs::write(&tmp_path, &bytes).is_ok() && std::fs::rename(&tmp_path, &final_path).is_ok() {
            let _ = std::fs::remove_file(&fail_owned);
            return Some(final_path);
        }
        let _ = std::fs::remove_file(&tmp_path);
        None
    })
    .await
    .ok()
    .flatten()
}

pub(crate) async fn api_ext_img(Query(q): Query<ExtImgQuery>, headers: HeaderMap) -> Response {
    let raw = q.url.trim();
    if !is_allowed_ext_img_url(raw) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(cached_path) = ensure_ext_image_cached(raw).await else {
        return StatusCode::BAD_GATEWAY.into_response();
    };
    serve_static_file_with_cache(cached_path, &headers, "public, max-age=31536000, immutable").await
}

pub(crate) async fn api_thumb(Query(q): Query<ThumbQuery>, headers: HeaderMap) -> Response {
    let trimmed_src = q.src.trim();
    let img_path = if trimmed_src.starts_with("http://") || trimmed_src.starts_with("https://") {
        if !is_allowed_ext_img_url(trimmed_src) {
            return StatusCode::FORBIDDEN.into_response();
        }
        let Some(cached) = ensure_ext_image_cached(trimmed_src).await else {
            return StatusCode::BAD_GATEWAY.into_response();
        };
        let ext = cached
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase());
        if matches!(ext.as_deref(), Some("gif") | Some("svg")) {
            return serve_static_file_with_cache(
                cached,
                &headers,
                "public, max-age=31536000, immutable",
            )
            .await;
        }
        cached
    } else {
        let Some(local) = resolve_safe_zone_image(trimmed_src) else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        local
    };
    let wants_webp = headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .map(|a| a.contains("image/webp"))
        .unwrap_or(false);
    let Some(serve_path) = ensure_image_thumb(img_path, q.w, wants_webp).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mut resp =
        serve_static_file_with_cache(serve_path, &headers, "public, max-age=31536000, immutable")
            .await;
    resp.headers_mut()
        .insert(header::VARY, HeaderValue::from_static("Accept"));
    resp
}

pub(crate) async fn api_owner_upload_media(
    State(state): State<AppState>,
    headers: HeaderMap,
    mut multipart: axum::extract::Multipart,
) -> impl IntoResponse {
    if !verify_web_owner(&state, &headers).await {
        return (StatusCode::FORBIDDEN, "无权限").into_response();
    }

    let dir_uid = uuid::Uuid::new_v4().simple().to_string();
    let dir = std::path::PathBuf::from(config::ZONE_SOURCE_DIR)
        .join("media")
        .join(&dir_uid);
    if let Err(e) = tokio::fs::create_dir_all(&dir).await {
        return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
    }

    let mut urls = Vec::new();

    while let Ok(Some(field)) = multipart.next_field().await {
        let orig_name = field.file_name().unwrap_or("file.bin").to_string();
        let ext = orig_name.rsplit('.').next().unwrap_or("bin").to_lowercase();
        let safe_ext = match ext.as_str() {
            "jpg" | "jpeg" | "png" | "gif" | "webp" | "avif" | "heic" | "heif" | "jxl" | "mp4"
            | "webm" | "mov" | "m4v" | "mkv" => ext,
            _ => "bin".to_string(),
        };

        let bytes = match field.bytes().await {
            Ok(b) => b,
            Err(e) => {
                return (StatusCode::BAD_REQUEST, format!("读取文件失败: {}", e)).into_response();
            }
        };

        let filename = format!("{}.{}", uuid::Uuid::new_v4().simple(), safe_ext);
        let saved_path = dir.join(&filename);
        if let Err(e) = tokio::fs::write(&saved_path, &bytes).await {
            return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
        }
        if is_local_video_ext(&safe_ext) {
            tokio::spawn(async move {
                let _ = ensure_video_poster(saved_path, true).await;
            });
        }
        urls.push(format!(
            "/{}/media/{}/{}",
            config::ZONE_SOURCE_DIR,
            dir_uid,
            filename
        ));
    }

    Json(serde_json::json!({ "ok": true, "urls": urls })).into_response()
}

#[derive(Deserialize)]
pub(crate) struct SocialIconQuery {
    url: String,
}

/// 判断 IP 地址是否属于回环、内网、链路本地或保留网段（用于 SSRF 防护）。
pub fn is_disallowed_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast()
                || v4.octets()[0] == 0
                || (v4.octets()[0] == 100 && (64..=127).contains(&v4.octets()[1]))
        }
        std::net::IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_disallowed_ip(std::net::IpAddr::V4(v4));
            }
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

pub(crate) fn is_safe_public_url(target: &str) -> bool {
    use std::net::ToSocketAddrs;
    if target.chars().any(|c| c.is_control()) {
        return false;
    }
    let Some((scheme, rest)) = target.split_once("://") else {
        return false;
    };
    let scheme_low = scheme.to_ascii_lowercase();
    if scheme_low != "http" && scheme_low != "https" {
        return false;
    }
    let authority = rest.split('/').next().unwrap_or("").trim();
    if authority.is_empty()
        || authority.contains('@')
        || authority.contains(' ')
        || authority.contains("..")
        || authority.chars().any(|c| c.is_control())
    {
        return false;
    }
    let (host, port) = if authority.starts_with('[') {
        let Some(end_bracket) = authority.find(']') else {
            return false;
        };
        let h = &authority[1..end_bracket];
        let after = &authority[end_bracket + 1..];
        let p = if let Some(ps) = after.strip_prefix(':') {
            ps.parse::<u16>().ok()
        } else {
            Some(if scheme_low == "https" { 443 } else { 80 })
        };
        let Some(port) = p else { return false };
        (h, port)
    } else if let Some((h, ps)) = authority.rsplit_once(':') {
        let Ok(port) = ps.parse::<u16>() else {
            return false;
        };
        (h, port)
    } else {
        (authority, if scheme_low == "https" { 443 } else { 80 })
    };
    if host.is_empty() || host.eq_ignore_ascii_case("localhost") {
        return false;
    }
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return !is_disallowed_ip(ip);
    }
    let Ok(addrs) = (host, port).to_socket_addrs() else {
        return false;
    };
    let mut found_any = false;
    for addr in addrs {
        found_any = true;
        if is_disallowed_ip(addr.ip()) {
            return false;
        }
    }
    found_any
}

pub(crate) async fn api_social_icon(Query(q): Query<SocialIconQuery>) -> Response {
    use std::hash::{Hash, Hasher};
    let raw = q.url.trim().to_string();
    if raw.is_empty() || raw.to_lowercase().starts_with("mailto:") {
        return StatusCode::NOT_FOUND.into_response();
    }
    let without_scheme = raw.split_once("://").map(|(_, r)| r).unwrap_or(&raw);
    let host_port = without_scheme
        .split('/')
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    if host_port.is_empty()
        || host_port.contains("..")
        || host_port.contains(' ')
        || host_port.contains('@')
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    let scheme = raw
        .split_once("://")
        .map(|(s, _)| s.to_ascii_lowercase())
        .unwrap_or_else(|| "https".to_string());
    if scheme != "http" && scheme != "https" {
        return StatusCode::NOT_FOUND.into_response();
    }
    let origin = format!("{}://{}", scheme, host_port);

    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    origin.hash(&mut hasher);
    let key = format!("{:016x}", hasher.finish());

    let cache_dir = PathBuf::from(ZONE_SOURCE_DIR).join("social_icons");
    let _ = fs::create_dir_all(&cache_dir).await;
    let png_path = cache_dir.join(format!("{}.png", key));
    let fail_path = cache_dir.join(format!("{}.fail", key));

    if let Ok(bytes) = fs::read(&png_path).await {
        if !bytes.is_empty() {
            return Response::builder()
                .header(header::CONTENT_TYPE, "image/png")
                .header(header::CACHE_CONTROL, "public, max-age=86400")
                .body(Body::from(bytes))
                .unwrap();
        }
    }
    if fs::try_exists(&fail_path).await.unwrap_or(false) {
        return StatusCode::NOT_FOUND.into_response();
    }

    let png_bytes = tokio::task::spawn_blocking(move || -> Option<Vec<u8>> {
        if !is_safe_public_url(&origin) {
            return None;
        }
        let try_fetch = |target: &str| -> Option<Vec<u8>> {
            if !is_safe_public_url(target) {
                return None;
            }
            let out = crate::core::new_background_command("curl")
                .args([
                    "-s",
                    "--proto",
                    "=http,https",
                    "--connect-timeout",
                    "2",
                    "--max-time",
                    "3",
                    "--max-filesize",
                    "524288",
                    "-A",
                    "Mozilla/5.0",
                    target,
                ])
                .output()
                .ok()?;
            if out.status.success() && !out.stdout.is_empty() {
                Some(out.stdout)
            } else {
                None
            }
        };

        let to_m3_png = |raw_img: &[u8]| -> Option<Vec<u8>> {
            let img = image::load_from_memory(raw_img).ok()?;
            let mut rgba = img
                .resize_exact(32, 32, image::imageops::FilterType::Lanczos3)
                .to_rgba8();
            let has_alpha = rgba.pixels().any(|p| p[3] < 245);
            for p in rgba.pixels_mut() {
                let a = p[3];
                if has_alpha {
                    p[0] = 255;
                    p[1] = 255;
                    p[2] = 255;
                    p[3] = a;
                } else {
                    let luma =
                        (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) as u8;
                    if luma > 235 {
                        p[3] = 0;
                    } else {
                        p[0] = 255;
                        p[1] = 255;
                        p[2] = 255;
                        p[3] = 255u8.saturating_sub((luma as f32 * 0.35) as u8);
                    }
                }
            }
            let mut buf = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(rgba)
                .write_to(&mut buf, image::ImageFormat::Png)
                .ok()?;
            Some(buf.into_inner())
        };

        let fav_url = format!("{}/favicon.ico", origin);
        if let Some(bytes) = try_fetch(&fav_url).and_then(|b| to_m3_png(&b)) {
            return Some(bytes);
        }

        if let Some(html_bytes) = try_fetch(&origin) {
            let html = String::from_utf8_lossy(&html_bytes);
            for tag in html
                .split('<')
                .filter(|s| s.to_lowercase().starts_with("link"))
            {
                let low = tag.to_lowercase();
                if low.contains("icon") {
                    if let Some(pos) = low.find("href=") {
                        let rest = &tag[pos + 5..];
                        let quote = rest.chars().next().unwrap_or('"');
                        let href = if quote == '"' || quote == '\'' {
                            rest[1..].split(quote).next().unwrap_or("")
                        } else {
                            rest.split_whitespace().next().unwrap_or("")
                        };
                        if !href.is_empty() {
                            let icon_url = if href.starts_with("//") {
                                format!("{}:{}", scheme, href)
                            } else if href.contains("://") {
                                href.to_string()
                            } else if href.starts_with('/') {
                                format!("{}{}", origin, href)
                            } else {
                                format!("{}/{}", origin, href)
                            };
                            if let Some(bytes) = try_fetch(&icon_url).and_then(|b| to_m3_png(&b)) {
                                return Some(bytes);
                            }
                        }
                    }
                }
            }
        }
        None
    })
    .await
    .ok()
    .flatten();

    match png_bytes {
        Some(bytes) => {
            let _ = fs::write(&png_path, &bytes).await;
            Response::builder()
                .header(header::CONTENT_TYPE, "image/png")
                .header(header::CACHE_CONTROL, "public, max-age=86400")
                .body(Body::from(bytes))
                .unwrap()
        }
        None => {
            let _ = fs::write(&fail_path, b"1").await;
            StatusCode::NOT_FOUND.into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    #[test]
    fn ssrf_ip_filter_blocks_private_loopback_cgnat_and_v4_mapped_v6() {
        assert!(is_disallowed_ip(IpAddr::V4(Ipv4Addr::UNSPECIFIED)));
        assert!(is_disallowed_ip(IpAddr::V4(Ipv4Addr::LOCALHOST)));
        assert!(is_disallowed_ip(IpAddr::V4(Ipv4Addr::new(10, 255, 0, 1))));
        assert!(is_disallowed_ip(IpAddr::V4(Ipv4Addr::new(
            172, 31, 255, 254
        ))));
        assert!(is_disallowed_ip(IpAddr::V4(Ipv4Addr::new(192, 168, 0, 1))));
        assert!(is_disallowed_ip(IpAddr::V4(Ipv4Addr::new(
            169, 254, 169, 254
        ))));
        assert!(is_disallowed_ip(IpAddr::V4(Ipv4Addr::new(
            100, 127, 255, 1
        ))));
        assert!(is_disallowed_ip(IpAddr::V4(Ipv4Addr::BROADCAST)));
        assert!(is_disallowed_ip(IpAddr::V4(Ipv4Addr::new(224, 0, 0, 1))));
        assert!(!is_disallowed_ip(IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1))));
        assert!(!is_disallowed_ip(IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8))));

        assert!(is_disallowed_ip(IpAddr::V6(Ipv6Addr::UNSPECIFIED)));
        assert!(is_disallowed_ip(IpAddr::V6(Ipv6Addr::LOCALHOST)));
        assert!(is_disallowed_ip(IpAddr::V6("fc00::1".parse().unwrap())));
        assert!(is_disallowed_ip(IpAddr::V6(
            "fd12:3456::1".parse().unwrap()
        )));
        assert!(is_disallowed_ip(IpAddr::V6("fe80::1".parse().unwrap())));
        assert!(is_disallowed_ip(IpAddr::V6(
            "::ffff:127.0.0.1".parse().unwrap()
        )));
        assert!(is_disallowed_ip(IpAddr::V6(
            "::ffff:10.0.0.5".parse().unwrap()
        )));
        assert!(!is_disallowed_ip(IpAddr::V6(
            "::ffff:1.1.1.1".parse().unwrap()
        )));
        assert!(!is_disallowed_ip(IpAddr::V6(
            "2606:4700:4700::1111".parse().unwrap()
        )));
    }

    #[test]
    fn ext_img_url_allowlist_rejects_ports_creds_control_chars_and_oversized_urls() {
        let host = ["pbs", "twimg", "com"].join(".");
        assert!(is_allowed_ext_img_url(&format!(
            "https://{}/media/ok.jpg",
            host
        )));
        assert!(is_allowed_ext_img_url(&format!(
            "http://{}/media/ok.jpg",
            host
        )));

        // 拒绝端口、凭证、控制字符、路径穿越与超长 URL
        assert!(!is_allowed_ext_img_url(&format!(
            "https://{}:8443/a.jpg",
            host
        )));
        assert!(!is_allowed_ext_img_url(&format!(
            "https://u:p@{}/a.jpg",
            host
        )));
        assert!(!is_allowed_ext_img_url(&format!(
            "https://{}/a\n.jpg",
            host
        )));
        assert!(!is_allowed_ext_img_url(&format!(
            "https://{}../a.jpg",
            host
        )));
        assert!(!is_allowed_ext_img_url(""));
        assert!(!is_allowed_ext_img_url("javascript:alert(1)"));
        let oversized = format!("https://{}/{}", host, "a".repeat(2050));
        assert!(!is_allowed_ext_img_url(&oversized));
    }

    #[test]
    fn sniff_image_ext_handles_svg_avif_truncated_and_invalid_bytes() {
        assert_eq!(sniff_image_ext(b"short"), None);
        assert_eq!(sniff_image_ext(b"GIF87a123456"), Some("gif"));
        assert_eq!(sniff_image_ext(b"\x00\x00\x00\x1cftypavif"), Some("avif"));
        assert_eq!(
            sniff_image_ext(b"  <svg xmlns=\"http://www.w3.org/2000/svg\"></svg>"),
            Some("svg")
        );
        assert_eq!(sniff_image_ext(b"<html>not an image</html>"), None);
    }
}
