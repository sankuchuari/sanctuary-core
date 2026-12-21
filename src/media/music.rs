//! # 背景音乐管理与流式播放模块
//!
//! 扫描并同步 `owner_source/music/` 目录下的 MP3 / FLAC / WAV 音轨及封面元数据，
//! 支持网易云 `.ncm` 自动解密转换、拖拽排序与 HTTP Range 分片流式播放。

use axum::{
    Json,
    body::Body,
    extract::{Multipart, Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use std::{
    io::SeekFrom,
    path::{Path as StdPath, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::{
    fs,
    io::{AsyncReadExt, AsyncSeekExt},
};

use crate::{AppState, config::ZONE_SOURCE_DIR, verify_web_owner};

pub const MUSIC_DIR_NAME: &str = "music";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MusicTrack {
    pub filename: String,
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub duration_sec: u32,
    #[serde(default)]
    pub has_cover: bool,
    #[serde(default)]
    pub added_at: i64,
}

#[derive(Deserialize)]
pub struct ReorderMusicReq {
    pub filenames: Vec<String>,
}

fn music_dir() -> PathBuf {
    PathBuf::from(ZONE_SOURCE_DIR).join(MUSIC_DIR_NAME)
}

fn list_json_path() -> PathBuf {
    music_dir().join("list.json")
}

fn is_supported_audio(name: &str) -> bool {
    let lower = name.to_lowercase();
    matches!(
        lower.rsplit('.').next(),
        Some("mp3" | "flac" | "ncm" | "wav" | "ogg" | "m4a" | "aac" | "opus")
    )
}

fn file_timestamp(meta: &std::fs::Metadata) -> i64 {
    let t = meta
        .created()
        .or_else(|_| meta.modified())
        .unwrap_or(UNIX_EPOCH);
    t.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64
}

fn sanitize_filename(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("track.mp3");
    let cleaned: String = base
        .chars()
        .map(|c| match c {
            '/' | '\\' | '\0' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            _ => c,
        })
        .collect();
    if cleaned.trim().is_empty() || cleaned.starts_with('.') {
        format!(
            "track_{}.mp3",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
        )
    } else {
        cleaned
    }
}

/// 使用 ncmdump 库将目录内的 .ncm 文件自动转换为 .mp3（含封面与元信息）
async fn convert_ncm_files_in_dir(dir: &StdPath) {
    let Ok(mut rd) = fs::read_dir(dir).await else {
        return;
    };
    let mut ncm_paths = Vec::new();
    while let Ok(Some(entry)) = rd.next_entry().await {
        let fname = entry.file_name().to_string_lossy().to_string();
        if fname.to_lowercase().ends_with(".ncm") {
            if let Ok(meta) = entry.metadata().await {
                if meta.is_file() {
                    ncm_paths.push(entry.path());
                }
            }
        }
    }
    if ncm_paths.is_empty() {
        return;
    }

    tokio::task::spawn_blocking(move || {
        for ncm_path in ncm_paths {
            let Ok(file) = std::fs::File::open(&ncm_path) else {
                continue;
            };
            let Ok(mut ncm) = ncmdump::Ncmdump::from_reader(file) else {
                continue;
            };
            // ncmdump 0.8.0 的 from_reader 将游标停在音频起始处，而 get_info/get_image 会移动游标且 get_data 不会复位；
            // 必须最先调用 get_data() 读取完整解密音频，再读取元信息和封面。
            let Ok(audio_data) = ncm.get_data() else {
                continue;
            };
            if audio_data.is_empty() {
                continue;
            }
            let info = ncm.get_info().ok();
            let mut cover_bytes = ncm
                .get_image()
                .ok()
                .filter(|b| detect_image_mime(b).is_some());
            if cover_bytes.is_none() {
                let music_id = info.as_ref().map(|i| i.id).unwrap_or(0);
                if let Some(pic_url) = extract_ncm_album_pic_url(&ncm_path, music_id) {
                    cover_bytes = download_cover_bytes(&pic_url);
                }
            }

            let stem = ncm_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("track");
            let mp3_path = ncm_path.with_file_name(format!("{}.mp3", stem));

            let title = info.as_ref().map(|i| i.name.clone()).unwrap_or_default();
            let artist = info
                .as_ref()
                .map(|i| {
                    i.artist
                        .iter()
                        .map(|(name, _)| name.as_str())
                        .collect::<Vec<_>>()
                        .join(" / ")
                })
                .unwrap_or_default();

            let is_flac = audio_data.starts_with(b"fLaC");
            let mut converted_ok = false;

            if is_flac {
                // 若内部为 FLAC，优先尝试 ffmpeg 转为带封面/标签的 MP3
                let tmp_flac = ncm_path.with_file_name(format!(".{}.tmp.flac", stem));
                if std::fs::write(&tmp_flac, &audio_data).is_ok() {
                    let ff_ok = crate::core::new_background_command("ffmpeg")
                        .arg("-y")
                        .arg("-i")
                        .arg(&tmp_flac)
                        .arg("-codec:a")
                        .arg("libmp3lame")
                        .arg("-b:a")
                        .arg("320k")
                        .arg(&mp3_path)
                        .output()
                        .map(|o| o.status.success())
                        .unwrap_or(false);
                    let _ = std::fs::remove_file(&tmp_flac);
                    if ff_ok && mp3_path.exists() {
                        if let Ok(existing_mp3) = std::fs::read(&mp3_path) {
                            let with_tag = ensure_mp3_id3_tag(
                                &existing_mp3,
                                &title,
                                &artist,
                                cover_bytes.as_deref(),
                            );
                            let _ = std::fs::write(&mp3_path, with_tag);
                        }
                        converted_ok = true;
                    } else {
                        // 无 ffmpeg 时回退保存为 .flac
                        let flac_path = ncm_path.with_file_name(format!("{}.flac", stem));
                        if std::fs::write(&flac_path, &audio_data).is_ok() {
                            converted_ok = true;
                        }
                    }
                }
            } else {
                let final_mp3 = ensure_mp3_id3_tag(
                    &audio_data,
                    &title,
                    &artist,
                    cover_bytes.as_deref(),
                );
                if std::fs::write(&mp3_path, final_mp3).is_ok() {
                    converted_ok = true;
                }
            }

            if converted_ok {
                let _ = std::fs::remove_file(&ncm_path);
            }
        }
    })
    .await
    .ok();
}

/// 若 MP3 缺少封面或标题/歌手 ID3v2 标签，自动补全 ID3v2.3 头部
fn ensure_mp3_id3_tag(
    mp3_bytes: &[u8],
    title: &str,
    artist: &str,
    cover: Option<&[u8]>,
) -> Vec<u8> {
    let (_, _, _, existing_cover) = parse_mp3_meta(mp3_bytes);
    if existing_cover.is_some() || (title.is_empty() && artist.is_empty() && cover.is_none()) {
        return mp3_bytes.to_vec();
    }

    // 剥离旧的（无封面的）ID3v2 头，并对齐到首个有效 MPEG 帧同步头
    let mut audio_body = if mp3_bytes.len() >= 10 && &mp3_bytes[0..3] == b"ID3" {
        let tag_size = (((mp3_bytes[6] & 0x7F) as usize) << 21)
            | (((mp3_bytes[7] & 0x7F) as usize) << 14)
            | (((mp3_bytes[8] & 0x7F) as usize) << 7)
            | ((mp3_bytes[9] & 0x7F) as usize);
        let end = (10 + tag_size).min(mp3_bytes.len());
        &mp3_bytes[end..]
    } else {
        mp3_bytes
    };
    if let Some(sync_off) = audio_body
        .windows(2)
        .take(4096)
        .position(|w| w[0] == 0xFF && (w[1] & 0xE0) == 0xE0)
    {
        audio_body = &audio_body[sync_off..];
    }

    let mut frames = Vec::new();
    let push_text_frame = |buf: &mut Vec<u8>, id: &[u8; 4], val: &str| {
        if val.is_empty() {
            return;
        }
        // ID3v2.3 标准 UTF-16LE + BOM 编码（0x01 0xFF 0xFE ...），兼容 macOS/系统播放器
        let mut payload = Vec::with_capacity(3 + val.len() * 2);
        payload.push(1);
        payload.push(0xFF);
        payload.push(0xFE);
        for u in val.encode_utf16() {
            payload.extend_from_slice(&u.to_le_bytes());
        }
        buf.extend_from_slice(id);
        buf.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        buf.extend_from_slice(&[0u8, 0u8]);
        buf.extend_from_slice(&payload);
    };

    push_text_frame(&mut frames, b"TIT2", title);
    push_text_frame(&mut frames, b"TPE1", artist);

    if let Some(img) = cover {
        if !img.is_empty() {
            let mime = match detect_image_mime(img).unwrap_or("image/jpeg") {
                "image/png" => b"image/png\0".as_slice(),
                "image/webp" => b"image/webp\0".as_slice(),
                "image/gif" => b"image/gif\0".as_slice(),
                _ => b"image/jpeg\0".as_slice(),
            };
            let mut payload = Vec::with_capacity(1 + mime.len() + 2 + img.len());
            payload.push(0); // ISO-8859-1
            payload.extend_from_slice(mime);
            payload.push(3); // Cover (front)
            payload.push(0); // Empty description
            payload.extend_from_slice(img);
            frames.extend_from_slice(b"APIC");
            frames.extend_from_slice(&(payload.len() as u32).to_be_bytes());
            frames.extend_from_slice(&[0u8, 0u8]);
            frames.extend_from_slice(&payload);
        }
    }

    if frames.is_empty() {
        return mp3_bytes.to_vec();
    }

    let sz = frames.len();
    let syncsafe = [
        ((sz >> 21) & 0x7F) as u8,
        ((sz >> 14) & 0x7F) as u8,
        ((sz >> 7) & 0x7F) as u8,
        (sz & 0x7F) as u8,
    ];
    let mut out = Vec::with_capacity(10 + frames.len() + audio_body.len());
    out.extend_from_slice(b"ID3");
    out.push(3); // ID3v2.3
    out.push(0);
    out.push(0);
    out.extend_from_slice(&syncsafe);
    out.extend_from_slice(&frames);
    out.extend_from_slice(audio_body);
    out
}

/// 启动或上传后同步 zone_source/music/list.json
fn detect_image_mime(data: &[u8]) -> Option<&'static str> {
    if data.len() >= 3 && data[0] == 0xFF && data[1] == 0xD8 && data[2] == 0xFF {
        return Some("image/jpeg");
    }
    if data.len() >= 8 && &data[0..8] == b"\x89PNG\r\n\x1a\n" {
        return Some("image/png");
    }
    if data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    if data.len() >= 6 && (&data[0..6] == b"GIF87a" || &data[0..6] == b"GIF89a") {
        return Some("image/gif");
    }
    None
}

fn read_ncm_album_pic_from_meta(ncm_path: &StdPath) -> Option<String> {
    use base64::Engine as _;
    use std::io::{Read, Seek, SeekFrom, Write};

    let mut file = std::fs::File::open(ncm_path).ok()?;
    let mut magic = [0u8; 10];
    file.read_exact(&mut magic).ok()?;
    if !magic.starts_with(b"CTENFDAM") {
        return None;
    }

    let mut key_len_buf = [0u8; 4];
    file.read_exact(&mut key_len_buf).ok()?;
    let key_len = u32::from_le_bytes(key_len_buf) as i64;
    file.seek(SeekFrom::Current(key_len)).ok()?;

    let mut info_len_buf = [0u8; 4];
    file.read_exact(&mut info_len_buf).ok()?;
    let info_len = u32::from_le_bytes(info_len_buf) as usize;
    if info_len <= 22 || info_len > 1024 * 1024 {
        return None;
    }
    let mut info_raw = vec![0u8; info_len];
    file.read_exact(&mut info_raw).ok()?;
    for b in &mut info_raw {
        *b ^= 0x63;
    }
    let b64_slice = &info_raw[22..];
    let enc_bytes = base64::engine::general_purpose::STANDARD
        .decode(b64_slice)
        .ok()?;

    // INFO_KEY: #14ljk_!\]&0U<'(( -> hex 2331346c6a6b5f215c5d2630553c2728
    let mut child = crate::core::new_background_command("openssl")
        .args([
            "enc",
            "-d",
            "-aes-128-ecb",
            "-K",
            "2331346c6a6b5f215c5d2630553c2728",
            "-nopad",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(&enc_bytes).ok()?;
    }
    let out = child.wait_with_output().ok()?;
    if !out.status.success() || out.stdout.len() <= 6 {
        return None;
    }
    let mut dec = out.stdout;
    if let Some(&pad) = dec.last() {
        let p = pad as usize;
        if p > 0 && p <= 16 && p <= dec.len() && dec[dec.len() - p..].iter().all(|&x| x == pad) {
            dec.truncate(dec.len() - p);
        }
    }
    if dec.len() <= 6 || !dec.starts_with(b"music:") {
        return None;
    }
    let json_val: serde_json::Value = serde_json::from_slice(&dec[6..]).ok()?;
    let pic = json_val
        .get("albumPic")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| s.starts_with("http://") || s.starts_with("https://"))?;
    Some(pic.replace("http://", "https://"))
}

fn extract_ncm_album_pic_url(ncm_path: &StdPath, music_id: u64) -> Option<String> {
    if let Some(u) = read_ncm_album_pic_from_meta(ncm_path) {
        return Some(u);
    }
    if music_id == 0 {
        return None;
    }
    let api_host = ["music", "163", "com"].join(".");
    let api_url = format!("https://{}/api/song/detail/?ids=[{}]", api_host, music_id);
    let out = crate::core::new_background_command("curl")
        .args(["-fsSL", "--max-time", "8", "-A", "Mozilla/5.0", &api_url])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let val: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    let pic = val
        .pointer("/songs/0/album/picUrl")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| s.starts_with("http://") || s.starts_with("https://"))?;
    Some(pic.replace("http://", "https://"))
}

fn download_cover_bytes(url: &str) -> Option<Vec<u8>> {
    let out = crate::core::new_background_command("curl")
        .args(["-fsSL", "--max-time", "8", "-A", "Mozilla/5.0", url])
        .output()
        .ok()?;
    if !out.status.success() || out.stdout.is_empty() {
        return None;
    }
    detect_image_mime(&out.stdout)?;
    Some(out.stdout)
}

pub async fn sync_music_list() -> Vec<MusicTrack> {
    let dir = music_dir();
    let _ = fs::create_dir_all(&dir).await;

    // 自动将目录内的 .ncm 文件转换为 .mp3
    convert_ncm_files_in_dir(&dir).await;

    let mut disk_files: Vec<(String, i64)> = Vec::new();
    if let Ok(mut rd) = fs::read_dir(&dir).await {
        while let Ok(Some(entry)) = rd.next_entry().await {
            let fname = entry.file_name().to_string_lossy().to_string();
            if fname.starts_with('.') || fname.eq_ignore_ascii_case("list.json") {
                continue;
            }
            if !is_supported_audio(&fname) {
                continue;
            }
            if let Ok(meta) = entry.metadata().await {
                if meta.is_file() {
                    disk_files.push((fname, file_timestamp(&meta)));
                }
            }
        }
    }

    if disk_files.is_empty() {
        let lp = list_json_path();
        if lp.exists() {
            let _ = fs::write(&lp, "[]").await;
        }
        return Vec::new();
    }

    let lp = list_json_path();
    let existing: Vec<MusicTrack> = if let Ok(raw) = fs::read_to_string(&lp).await {
        serde_json::from_str(&raw).unwrap_or_default()
    } else {
        Vec::new()
    };

    let disk_map: std::collections::HashMap<String, i64> = disk_files.iter().cloned().collect();
    let mut existing_names = std::collections::HashSet::new();
    let mut kept: Vec<MusicTrack> = Vec::new();
    let mut changed = !lp.exists();

    for mut item in existing {
        if disk_map.contains_key(&item.filename) {
            existing_names.insert(item.filename.clone());
            if item.title.trim().is_empty() || item.duration_sec == 0 {
                let parsed = inspect_audio_track(&dir.join(&item.filename), &item.filename, item.added_at).await;
                if item.title.trim().is_empty() {
                    item.title = parsed.title;
                }
                if item.artist.trim().is_empty() {
                    item.artist = parsed.artist;
                }
                if item.duration_sec == 0 && parsed.duration_sec > 0 {
                    item.duration_sec = parsed.duration_sec;
                }
                item.has_cover = parsed.has_cover;
                changed = true;
            }
            kept.push(item);
        } else {
            changed = true;
        }
    }

    // 新增文件按添加时间从新到旧排序，插入到列表顶部
    let mut new_files: Vec<(String, i64)> = disk_files
        .into_iter()
        .filter(|(name, _)| !existing_names.contains(name))
        .collect();
    new_files.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    let mut result = Vec::with_capacity(new_files.len() + kept.len());
    for (fname, ts) in new_files {
        changed = true;
        let track = inspect_audio_track(&dir.join(&fname), &fname, ts).await;
        result.push(track);
    }
    result.extend(kept);

    if changed {
        if let Ok(json_str) = serde_json::to_string_pretty(&result) {
            let _ = fs::write(&lp, json_str).await;
        }
    }

    result
}

async fn inspect_audio_track(path: &StdPath, filename: &str, added_at: i64) -> MusicTrack {
    let fallback_title = filename
        .rsplit_once('.')
        .map(|(stem, _)| stem.to_string())
        .unwrap_or_else(|| filename.to_string());

    let bytes = match fs::read(path).await {
        Ok(b) => b,
        Err(_) => {
            return MusicTrack {
                filename: filename.to_string(),
                title: fallback_title,
                artist: String::new(),
                duration_sec: 0,
                has_cover: false,
                added_at,
            };
        }
    };

    let lower = filename.to_lowercase();
    let (title, artist, duration_sec, has_cover) = if lower.ends_with(".flac") {
        let (t, a, d, c) = parse_flac_meta(&bytes);
        (
            t.unwrap_or(fallback_title),
            a.unwrap_or_default(),
            d,
            c.is_some(),
        )
    } else if lower.ends_with(".mp3") {
        let (t, a, d, c) = parse_mp3_meta(&bytes);
        (
            t.unwrap_or(fallback_title),
            a.unwrap_or_default(),
            d,
            c.is_some(),
        )
    } else if lower.ends_with(".wav") {
        (fallback_title, String::new(), parse_wav_duration(&bytes), false)
    } else {
        (fallback_title, String::new(), 0, false)
    };

    MusicTrack {
        filename: filename.to_string(),
        title,
        artist,
        duration_sec,
        has_cover,
        added_at,
    }
}

pub async fn api_music_list(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let tracks = sync_music_list().await;
    let is_owner = verify_web_owner(&state, &headers).await;
    Json(serde_json::json!({ "ok": true, "tracks": tracks, "is_owner": is_owner }))
}

pub async fn api_music_cover(Path(filename): Path<String>) -> Response {
    if filename.contains("..") || filename.contains('/') || filename.contains('\\') {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let path = music_dir().join(&filename);
    let Ok(bytes) = fs::read(&path).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let lower = filename.to_lowercase();
    let cover = if lower.ends_with(".flac") {
        parse_flac_meta(&bytes).3
    } else if lower.ends_with(".mp3") {
        parse_mp3_meta(&bytes).3
    } else {
        None
    };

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
                    if enc.encode_image(&rgb).is_ok() && !buf.is_empty() && buf.len() < img_bytes.len() {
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

fn parse_music_byte_range(range_header: &str, file_size: u64) -> Option<(u64, u64)> {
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
    if filename.contains("..") || filename.contains('/') || filename.contains('\\') {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let path = music_dir().join(&filename);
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
        return (StatusCode::BAD_REQUEST, "未检测到支持的音频文件（mp3/flac/ncm/wav/ogg/m4a/aac）").into_response();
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
    rest.sort_by(|a, b| b.added_at.cmp(&a.added_at));
    reordered.extend(rest);

    if let Ok(json_str) = serde_json::to_string_pretty(&reordered) {
        let _ = fs::write(list_json_path(), json_str).await;
    }

    Json(serde_json::json!({ "ok": true, "tracks": reordered })).into_response()
}

// ============================================================================
// Pure-Rust Audio Metadata Parsers (MP3 ID3v2 / FLAC / WAV)
// ============================================================================

fn parse_flac_meta(data: &[u8]) -> (Option<String>, Option<String>, u32, Option<(&'static str, Vec<u8>)>) {
    if data.len() < 4 || &data[0..4] != b"fLaC" {
        return (None, None, 0, None);
    }
    let mut pos = 4usize;
    let mut title = None;
    let mut artist = None;
    let mut duration_sec = 0u32;
    let mut cover = None;

    while pos + 4 <= data.len() {
        let header = data[pos];
        let is_last = (header & 0x80) != 0;
        let block_type = header & 0x7F;
        let len = ((data[pos + 1] as usize) << 16)
            | ((data[pos + 2] as usize) << 8)
            | (data[pos + 3] as usize);
        pos += 4;
        if pos + len > data.len() {
            break;
        }
        let block = &data[pos..pos + len];
        match block_type {
            0 if block.len() >= 18 => {
                let val = u64::from_be_bytes(block[10..18].try_into().unwrap_or([0; 8]));
                let sample_rate = (val >> 44) as u32;
                let total_samples = val & ((1u64 << 36) - 1);
                if sample_rate > 0 {
                    duration_sec = (total_samples / sample_rate as u64) as u32;
                }
            }
            4 if block.len() >= 8 => {
                let mut vp = 0usize;
                let vendor_len = u32::from_le_bytes(block[vp..vp + 4].try_into().unwrap_or([0; 4])) as usize;
                vp += 4 + vendor_len;
                if vp + 4 <= block.len() {
                    let count = u32::from_le_bytes(block[vp..vp + 4].try_into().unwrap_or([0; 4])) as usize;
                    vp += 4;
                    for _ in 0..count {
                        if vp + 4 > block.len() { break; }
                        let clen = u32::from_le_bytes(block[vp..vp + 4].try_into().unwrap_or([0; 4])) as usize;
                        vp += 4;
                        if vp + clen > block.len() { break; }
                        if let Ok(s) = std::str::from_utf8(&block[vp..vp + clen]) {
                            if let Some((k, v)) = s.split_once('=') {
                                if k.eq_ignore_ascii_case("TITLE") && title.is_none() {
                                    title = Some(v.trim().to_string());
                                } else if k.eq_ignore_ascii_case("ARTIST") && artist.is_none() {
                                    artist = Some(v.trim().to_string());
                                }
                            }
                        }
                        vp += clen;
                    }
                }
            }
            6 if cover.is_none() && block.len() >= 32 => {
                let mut pp = 4usize;
                if pp + 4 <= block.len() {
                    let mime_len = u32::from_be_bytes(block[pp..pp + 4].try_into().unwrap_or([0; 4])) as usize;
                    pp += 4;
                    if pp + mime_len + 4 <= block.len() {
                        let mime_str = std::str::from_utf8(&block[pp..pp + mime_len]).unwrap_or("image/jpeg");
                        let mime: &'static str = if mime_str.contains("png") { "image/png" } else { "image/jpeg" };
                        pp += mime_len;
                        let desc_len = u32::from_be_bytes(block[pp..pp + 4].try_into().unwrap_or([0; 4])) as usize;
                        pp += 4 + desc_len + 16;
                        if pp + 4 <= block.len() {
                            let pic_len = u32::from_be_bytes(block[pp..pp + 4].try_into().unwrap_or([0; 4])) as usize;
                            pp += 4;
                            if pp + pic_len <= block.len() && pic_len > 0 {
                                cover = Some((mime, block[pp..pp + pic_len].to_vec()));
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        pos += len;
        if is_last {
            break;
        }
    }

    (title, artist, duration_sec, cover)
}

fn parse_mp3_meta(data: &[u8]) -> (Option<String>, Option<String>, u32, Option<(&'static str, Vec<u8>)>) {
    let mut title = None;
    let mut artist = None;
    let mut duration_sec = 0u32;
    let mut cover = None;
    let mut audio_start = 0usize;

    if data.len() >= 10 && &data[0..3] == b"ID3" {
        let ver = data[3];
        let tag_size = (((data[6] & 0x7F) as usize) << 21)
            | (((data[7] & 0x7F) as usize) << 14)
            | (((data[8] & 0x7F) as usize) << 7)
            | ((data[9] & 0x7F) as usize);
        let tag_end = (10 + tag_size).min(data.len());
        audio_start = tag_end;
        let mut pos = 10usize;
        while pos + 10 <= tag_end && ver >= 3 {
            let fid = &data[pos..pos + 4];
            if fid == [0, 0, 0, 0] {
                break;
            }
            let fsize = if ver == 4 {
                (((data[pos + 4] & 0x7F) as usize) << 21)
                    | (((data[pos + 5] & 0x7F) as usize) << 14)
                    | (((data[pos + 6] & 0x7F) as usize) << 7)
                    | ((data[pos + 7] & 0x7F) as usize)
            } else {
                u32::from_be_bytes(data[pos + 4..pos + 8].try_into().unwrap_or([0; 4])) as usize
            };
            pos += 10;
            if fsize == 0 || pos + fsize > tag_end {
                break;
            }
            let frame = &data[pos..pos + fsize];
            if fid == b"TIT2" {
                title = decode_id3_text(frame);
            } else if fid == b"TPE1" {
                artist = decode_id3_text(frame);
            } else if fid == b"TLEN" {
                if let Some(ms_str) = decode_id3_text(frame) {
                    if let Ok(ms) = ms_str.trim().parse::<u64>() {
                        duration_sec = (ms / 1000) as u32;
                    }
                }
            } else if fid == b"APIC" && cover.is_none() && frame.len() > 4 {
                cover = decode_id3_apic(frame);
            }
            pos += fsize;
        }
    }

    if duration_sec == 0 && audio_start + 4 < data.len() {
        duration_sec = estimate_mp3_duration(&data[audio_start..]);
    }

    (title, artist, duration_sec, cover)
}

fn decode_id3_text(frame: &[u8]) -> Option<String> {
    if frame.is_empty() { return None; }
    let enc = frame[0];
    let payload = &frame[1..];
    let s = match enc {
        0 | 3 => String::from_utf8_lossy(payload).trim_end_matches('\0').trim().to_string(),
        1 | 2 => {
            let mut u16s = Vec::new();
            let (is_le, start) = if payload.len() >= 2 && payload[0] == 0xFF && payload[1] == 0xFE {
                (true, 2)
            } else if payload.len() >= 2 && payload[0] == 0xFE && payload[1] == 0xFF {
                (false, 2)
            } else {
                (enc == 1, 0)
            };
            let mut i = start;
            while i + 1 < payload.len() {
                let ch = if is_le {
                    u16::from_le_bytes([payload[i], payload[i + 1]])
                } else {
                    u16::from_be_bytes([payload[i], payload[i + 1]])
                };
                if ch == 0 { break; }
                u16s.push(ch);
                i += 2;
            }
            String::from_utf16_lossy(&u16s).trim().to_string()
        }
        _ => String::new(),
    };
    if s.is_empty() { None } else { Some(s) }
}

fn decode_id3_apic(frame: &[u8]) -> Option<(&'static str, Vec<u8>)> {
    let enc = frame[0];
    let mut pos = 1usize;
    while pos < frame.len() && frame[pos] != 0 {
        pos += 1;
    }
    let mime_str = std::str::from_utf8(&frame[1..pos]).unwrap_or("image/jpeg").to_lowercase();
    let fallback_mime = if mime_str.contains("png") {
        "image/png"
    } else if mime_str.contains("webp") {
        "image/webp"
    } else if mime_str.contains("gif") {
        "image/gif"
    } else {
        "image/jpeg"
    };
    pos += 2;
    if pos >= frame.len() { return None; }
    if enc == 1 || enc == 2 {
        while pos + 1 < frame.len() && !(frame[pos] == 0 && frame[pos + 1] == 0) {
            pos += 2;
        }
        pos += 2;
    } else {
        while pos < frame.len() && frame[pos] != 0 {
            pos += 1;
        }
        pos += 1;
    }
    if pos >= frame.len() { return None; }
    let img_bytes = frame[pos..].to_vec();
    let mime = detect_image_mime(&img_bytes).unwrap_or(fallback_mime);
    Some((mime, img_bytes))
}

fn estimate_mp3_duration(audio: &[u8]) -> u32 {
    const BITRATES_V1_L3: [u32; 16] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0];
    const SAMPLE_RATES_V1: [u32; 4] = [44100, 48000, 32000, 0];
    let mut i = 0usize;
    while i + 4 <= audio.len().min(65536) {
        if audio[i] == 0xFF && (audio[i + 1] & 0xE0) == 0xE0 {
            let ver_bits = (audio[i + 1] >> 3) & 0x03;
            let layer_bits = (audio[i + 1] >> 1) & 0x03;
            let br_idx = ((audio[i + 2] >> 4) & 0x0F) as usize;
            let sr_idx = ((audio[i + 2] >> 2) & 0x03) as usize;
            if ver_bits == 3 && layer_bits == 1 && br_idx > 0 && br_idx < 15 && sr_idx < 3 {
                if i + 40 < audio.len() {
                    let xing_pos = i + 36;
                    if &audio[xing_pos..xing_pos + 4] == b"Xing" || &audio[xing_pos..xing_pos + 4] == b"Info" {
                        let flags = u32::from_be_bytes(audio[xing_pos + 4..xing_pos + 8].try_into().unwrap_or([0; 4]));
                        if (flags & 1) != 0 && xing_pos + 12 <= audio.len() {
                            let frames = u32::from_be_bytes(audio[xing_pos + 8..xing_pos + 12].try_into().unwrap_or([0; 4]));
                            let sr = SAMPLE_RATES_V1[sr_idx];
                            if sr > 0 && frames > 0 {
                                return ((frames as u64 * 1152) / sr as u64) as u32;
                            }
                        }
                    }
                }
                let kbps = BITRATES_V1_L3[br_idx];
                if kbps > 0 {
                    return ((audio.len() as u64 * 8) / (kbps as u64 * 1000)) as u32;
                }
            }
        }
        i += 1;
    }
    0
}

fn parse_wav_duration(data: &[u8]) -> u32 {
    if data.len() >= 44 && &data[0..4] == b"RIFF" && &data[8..12] == b"WAVE" {
        let byte_rate = u32::from_le_bytes(data[28..32].try_into().unwrap_or([0; 4]));
        if byte_rate > 0 {
            return ((data.len().saturating_sub(44)) as u32) / byte_rate;
        }
    }
    0
}
