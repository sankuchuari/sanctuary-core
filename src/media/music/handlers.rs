//! `/api/music/*` 与博主管理端 HTTP 路由处理函数。

use axum::{
    Json,
    body::Body,
    extract::{Multipart, Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use std::{
    io::SeekFrom,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::{
    fs,
    io::{AsyncReadExt, AsyncSeekExt},
};

use crate::{AppState, verify_web_owner};

use super::{
    LocalMusicProvider, MusicProvider, MusicTrack, ReorderMusicReq, is_supported_audio,
    list_json_path, music_dir, sanitize_filename, sync_music_list,
};

pub async fn api_music_list(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let tracks = LocalMusicProvider.list_tracks().await;
    let is_owner = verify_web_owner(&state, &headers).await;
    Json(serde_json::json!({ "ok": true, "tracks": tracks, "is_owner": is_owner }))
}

pub async fn api_music_cover(Path(filename): Path<String>) -> Response {
    if filename.contains("..") || filename.contains('/') || filename.contains('\\') {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let cover = LocalMusicProvider.read_cover(&filename).await;

    match cover {
        Some((mime, img_bytes)) => {
            let (out_mime, out_bytes) = tokio::task::spawn_blocking(move || {
                if let Ok(img) = image::load_from_memory(&img_bytes) {
                    let resized = if img.width() > 160 || img.height() > 160 {
                        img.resize(160, 160, image::imageops::FilterType::Triangle)
                    } else {
                        img
                    };
                    let rgb = resized.to_rgb8();
                    let mut buf = Vec::new();
                    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 76);
                    if enc.encode_image(&rgb).is_ok()
                        && !buf.is_empty()
                        && buf.len() < img_bytes.len()
                    {
                        return ("image/jpeg".to_string(), buf);
                    }
                }
                (mime.to_string(), img_bytes)
            })
            .await
            .unwrap_or_else(|_| ("application/octet-stream".to_string(), Vec::new()));
            if out_bytes.is_empty() {
                return StatusCode::NOT_FOUND.into_response();
            }
            Response::builder()
                .header(header::CONTENT_TYPE, out_mime)
                .header(header::CACHE_CONTROL, "public, max-age=2592000")
                .body(Body::from(out_bytes))
                .unwrap()
        }
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

pub(crate) fn parse_music_byte_range(range_header: &str, file_size: u64) -> Option<(u64, u64)> {
    if file_size == 0 {
        return None;
    }
    let spec = range_header.trim().strip_prefix("bytes=")?;
    let first = spec.split(',').next()?.trim();
    let (start_s, end_s) = first.split_once('-')?;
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
    // 首包（start == 0）限制 512KB，后续分片限制 1MB，确保长音频点击后毫秒级起播且拖动流畅
    const FIRST_CHUNK_CAP: u64 = 512 * 1024;
    const NEXT_CHUNK_CAP: u64 = 1024 * 1024;
    const EXPLICIT_RANGE_CAP: u64 = 4 * 1024 * 1024;
    let end = if end_s.is_empty() {
        let cap = if start == 0 {
            FIRST_CHUNK_CAP
        } else {
            NEXT_CHUNK_CAP
        };
        start.saturating_add(cap - 1).min(file_size - 1)
    } else {
        let req_end = end_s.parse::<u64>().ok()?.min(file_size - 1);
        req_end.min(start.saturating_add(EXPLICIT_RANGE_CAP - 1))
    };
    if start > end {
        return None;
    }
    Some((start, end))
}

pub async fn api_music_stream(Path(filename): Path<String>, headers: HeaderMap) -> Response {
    let Some(path) = LocalMusicProvider.resolve_stream_path(&filename) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Ok(mut file) = fs::File::open(&path).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(meta) = file.metadata().await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let total = meta.len();
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let etag = format!("\"music-{}-{}\"", total, mtime);
    let cache_ctrl = "public, max-age=86400";

    let lower = filename.to_lowercase();
    let mime = match lower.rsplit('.').next() {
        Some("mp3") => "audio/mpeg",
        Some("flac") => "audio/flac",
        Some("wav") => "audio/wav",
        Some("ogg") => "audio/ogg",
        Some("m4a") => "audio/mp4",
        Some("aac") => "audio/aac",
        Some("opus") => "audio/opus",
        _ => "application/octet-stream",
    };

    if let Some(range_val) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        let Some((start, end)) = parse_music_byte_range(range_val, total) else {
            return Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{}", total))
                .header(header::ACCEPT_RANGES, "bytes")
                .body(Body::empty())
                .unwrap();
        };
        let chunk_len = end - start + 1;
        if file.seek(SeekFrom::Start(start)).await.is_err() {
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
            .header(header::CONTENT_LENGTH, chunk_len.to_string())
            .header(
                header::CONTENT_RANGE,
                format!("bytes {}-{}/{}", start, end, total),
            )
            .header(header::ETAG, &etag)
            .header(header::CACHE_CONTROL, cache_ctrl)
            .body(Body::from(buf))
            .unwrap();
    }

    if headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.trim() == etag)
        .unwrap_or(false)
    {
        return Response::builder()
            .status(StatusCode::NOT_MODIFIED)
            .header(header::ETAG, &etag)
            .header(header::CACHE_CONTROL, cache_ctrl)
            .body(Body::empty())
            .unwrap();
    }

    let mut audio_bytes = Vec::with_capacity(total.min(64 * 1024 * 1024) as usize);
    if file.read_to_end(&mut audio_bytes).await.is_err() {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, total.to_string())
        .header(header::ETAG, &etag)
        .header(header::CACHE_CONTROL, cache_ctrl)
        .body(Body::from(audio_bytes))
        .unwrap()
}

pub async fn api_owner_music_upload(
    State(state): State<AppState>,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> Response {
    if !verify_web_owner(&state, &headers).await {
        return (StatusCode::FORBIDDEN, "仅博主本人可上传音乐").into_response();
    }

    let dir = music_dir();
    if let Err(e) = fs::create_dir_all(&dir).await {
        return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
    }

    let mut uploaded = 0usize;
    while let Ok(Some(field)) = multipart.next_field().await {
        let orig_name = field.file_name().unwrap_or("track.mp3").to_string();
        let mut fname = sanitize_filename(&orig_name);
        if !is_supported_audio(&fname) {
            continue;
        }
        let Ok(data) = field.bytes().await else {
            continue;
        };
        if data.is_empty() {
            continue;
        }
        if dir.join(&fname).exists() {
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            if let Some((stem, ext)) = fname.rsplit_once('.') {
                fname = format!("{}_{}.{}", stem, ts, ext);
            }
        }
        if fs::write(dir.join(&fname), &data).await.is_ok() {
            uploaded += 1;
        }
    }

    if uploaded == 0 {
        return (
            StatusCode::BAD_REQUEST,
            "未检测到支持的音频文件（mp3/flac/ncm/wav/ogg/m4a/aac）",
        )
            .into_response();
    }

    let tracks = sync_music_list().await;
    Json(serde_json::json!({ "ok": true, "tracks": tracks })).into_response()
}

pub async fn api_owner_music_reorder(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<ReorderMusicReq>,
) -> Response {
    if !verify_web_owner(&state, &headers).await {
        return (StatusCode::FORBIDDEN, "仅博主本人可调整歌单顺序").into_response();
    }

    let current = sync_music_list().await;
    let mut map: std::collections::HashMap<String, MusicTrack> = current
        .into_iter()
        .map(|t| (t.filename.clone(), t))
        .collect();

    let mut reordered = Vec::with_capacity(map.len());
    for fname in req.filenames {
        if let Some(track) = map.remove(&fname) {
            reordered.push(track);
        }
    }
    let mut rest: Vec<MusicTrack> = map.into_values().collect();
    rest.sort_by_key(|t| std::cmp::Reverse(t.added_at));
    reordered.extend(rest);

    if let Ok(json_str) = serde_json::to_string_pretty(&reordered) {
        let _ = fs::write(list_json_path(), json_str).await;
    }

    Json(serde_json::json!({ "ok": true, "tracks": reordered })).into_response()
}

#[cfg(test)]
mod tests {
    use super::parse_music_byte_range;

    #[test]
    fn parse_music_byte_range_caps_open_and_explicit_ranges() {
        let ten_mb = 10 * 1024 * 1024;
        assert_eq!(
            parse_music_byte_range("bytes=0-", ten_mb),
            Some((0, 512 * 1024 - 1))
        );
        assert_eq!(
            parse_music_byte_range("bytes=1024-", ten_mb),
            Some((1024, 1024 + 1024 * 1024 - 1))
        );
        assert_eq!(
            parse_music_byte_range("bytes=-500", 2000),
            Some((1500, 1999))
        );
        assert_eq!(parse_music_byte_range("bytes=2000-", 2000), None);
        assert_eq!(parse_music_byte_range("bytes=500-400", 2000), None);
        assert_eq!(parse_music_byte_range("bytes=0-10", 0), None);
    }
}
