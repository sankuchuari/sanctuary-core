//! # 背景音乐管理与流式播放模块
//!
//! 扫描并同步 `zone_source/music/` 目录下的 MP3 / FLAC / WAV 音轨及封面元数据，
//! 支持网易云 `.ncm` 自动解密转换、拖拽排序与 HTTP Range 分片流式播放，
//! 并提供与 [`crate::sync::provider::SyncProvider`] 对齐的 [`MusicProvider`] / [`MusicRegistry`] 扩展接口。

pub mod handlers;
pub mod metadata;
pub mod ncm;
pub mod provider;

pub use handlers::{
    api_music_cover, api_music_list, api_music_stream, api_owner_music_reorder,
    api_owner_music_upload,
};
pub use provider::{
    LocalMusicProvider, MusicFuture, MusicProvider, MusicProviderInfo, MusicRegistry,
    default_music_registry,
};

use serde::{Deserialize, Serialize};
use std::{
    path::{Path as StdPath, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::fs;

use crate::config::ZONE_SOURCE_DIR;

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

pub(crate) fn music_dir() -> PathBuf {
    PathBuf::from(ZONE_SOURCE_DIR).join(MUSIC_DIR_NAME)
}

pub(crate) fn list_json_path() -> PathBuf {
    music_dir().join("list.json")
}

pub(crate) fn is_supported_audio(name: &str) -> bool {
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

pub(crate) fn sanitize_filename(raw: &str) -> String {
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

/// 扫描并同步 `zone_source/music/list.json`，自动触发 `.ncm` 解密转换并补全音轨元数据。
pub async fn sync_music_list() -> Vec<MusicTrack> {
    let dir = music_dir();
    let _ = fs::create_dir_all(&dir).await;

    // 自动将目录内的 .ncm 文件转换为 .mp3
    ncm::convert_ncm_files_in_dir(&dir).await;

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
                let parsed =
                    inspect_audio_track(&dir.join(&item.filename), &item.filename, item.added_at)
                        .await;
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
        let (t, a, d, c) = metadata::parse_flac_meta(&bytes);
        (
            t.unwrap_or(fallback_title),
            a.unwrap_or_default(),
            d,
            c.is_some(),
        )
    } else if lower.ends_with(".mp3") {
        let (t, a, d, c) = metadata::parse_mp3_meta(&bytes);
        (
            t.unwrap_or(fallback_title),
            a.unwrap_or_default(),
            d,
            c.is_some(),
        )
    } else if lower.ends_with(".wav") {
        (
            fallback_title,
            String::new(),
            metadata::parse_wav_duration(&bytes),
            false,
        )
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
