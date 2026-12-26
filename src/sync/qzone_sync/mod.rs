//! # QQ 空间内容同步模块（可选）
//!
//! 通过无头 Chromium CDP 与 QQ 空间接口按增量策略同步说说、日志与相册媒体到本地目录，
//! 并支持调用 `ffmpeg` 将 HLS 视频流无损封装为本地 MP4。未配置 QQ 凭据时自动静默跳过。

macro_rules! println {
    ($($arg:tt)*) => { $crate::logger::info(format!($($arg)*)) };
}
macro_rules! eprintln {
    ($($arg:tt)*) => { $crate::logger::error(format!($($arg)*)) };
}

use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use axum::{Json, extract::State, http::StatusCode, response::IntoResponse};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use serde_json::{Value, json};
use sqlx::SqlitePool;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::AppState;
use crate::config;
use crate::content_db;

/// QQ 空间子页面编号常量：1=空间动态，2=日志，4=相册
pub const QZONE_TAB_DIARY: &str = "2";
pub const QZONE_TAB_ALBUM: &str = "4";
pub const QZONE_TAB_MOMENT: &str = "1";

static QZONE_SYNC_RUNNING: AtomicBool = AtomicBool::new(false);

mod browser;
mod media;
mod scraper;
mod url_norm;

pub(crate) use browser::CdpClient;
pub use browser::{
    ChromiumStatusSnapshot, chromium_capture_jpeg, chromium_capture_qzone_qr_png, chromium_click,
    chromium_insert_text, chromium_is_qzone_logged_in, chromium_navigate, chromium_press_key,
    chromium_reload, chromium_scroll, chromium_status_json, chromium_status_snapshot,
    cleanup_orphan_chromium_for_profile, get_active_cdp_port, get_cdp_ws_url_once, is_sync_running,
    qzone_tab_url, render_qr_png_to_terminal, save_qzone_qr_png, set_chromium_status,
    set_chromium_url, shutdown_all_chromium, start_manual_chromium, stop_manual_chromium,
};
#[allow(unused_imports)]
pub(crate) use media::find_ffmpeg;
pub use url_norm::{normalize_qzone_external_url, normalize_urls_in_text};

use browser::{ensure_chromium, ensure_logged_in_cdp};
use media::{dedup_video_preview_thumbnails, download_qzone_media, localize_diary_html_images};
use scraper::{
    MediaAlbumItem, fetch_private_media_album_items, pick_best_album_item,
    pick_matching_album_indices, scrape_albums, scrape_diaries, scrape_moments,
};

fn canonical_media_key(raw_url: &str) -> String {
    let trimmed = raw_url.trim();
    let without_frag = trimmed.split('#').next().unwrap_or(trimmed);
    // 剥离协议与 CDN 域名，避免 a1.qpic.cn / m.qpic.cn / r.photo.store.qq.com 轮换导致签名漂移
    let no_scheme = without_frag
        .strip_prefix("https://")
        .or_else(|| without_frag.strip_prefix("http://"))
        .or_else(|| without_frag.strip_prefix("//"))
        .unwrap_or(without_frag);
    let path_and_query = match no_scheme.find('/') {
        Some(idx) => &no_scheme[idx..],
        None => no_scheme,
    };
    // QQ 空间 /psc?/V.../path&params、/psb?/V.../path&params、/psbe?/V.../path&params 的真实资源路径在 ? 与 & 之间
    let stable_path = if let Some((path, query)) = path_and_query.split_once('?') {
        if matches!(path, "/psc" | "/psb" | "/psbe") && query.starts_with('/') {
            let core = query.split('&').next().unwrap_or(query);
            let normalized = core
                .replace("/m/", "/b/")
                .replace("/c/", "/b/")
                .replace("/s/", "/b/")
                .replace("/r/", "/b/");
            return format!("{}?{}", path, normalized);
        }
        path
    } else {
        path_and_query
    };
    // 剥离 QQ 空间 HLS/视频直链中随每次请求变化的动态签名段（如 /dis_kt_<hash>_<ts>/1075_xxx.f300.m3u8）
    if stable_path.starts_with("/dis_") {
        if let Some(rest) = stable_path[1..].split_once('/').map(|(_, r)| r) {
            return format!("/{}", rest);
        }
    }
    stable_path.to_string()
}

fn fnv1a_hex(data: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in data.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{:016x}:{}", hash, data.len())
}

/// 判断单行文本是否为 QQ 空间设备/客户端来源尾巴（如 `来自 iQOO Neo5S (4G)`、`来自 iPhone 15 Pro`）。
pub(super) fn is_qzone_device_tail(raw: &str) -> bool {
    let s = raw.replace('\u{00A0}', " ");
    let trimmed = s.trim();
    if trimmed.is_empty() || trimmed.contains('\n') || trimmed.chars().count() > 64 {
        return false;
    }
    let Some(rest) = trimmed.strip_prefix("来自") else {
        return false;
    };
    if !rest.starts_with(char::is_whitespace) {
        return false;
    }
    let model = rest.trim();
    if model.is_empty() {
        return false;
    }
    !model.chars().any(|c| matches!(c, '。' | '，' | '！' | '？' | '；'))
}

/// 判断 URL 是否为 QQ 空间设备型号角标上的客户端推广链接（如 `http://z.qzone.com?from=androidgrzxpl`）。
pub(super) fn is_qzone_client_promo_url(raw: &str) -> bool {
    let s = raw.trim().to_ascii_lowercase();
    let Some(rest) = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))
        .or_else(|| s.strip_prefix("//"))
    else {
        return false;
    };
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("");
    matches!(
        host,
        "z.qzone.com"
            | "m.qzone.com"
            | "z.qzone.qq.com"
            | "rc.qzone.qq.com"
            | "qzs.qq.com"
            | "qzs.qzone.qq.com"
    )
}

/// 清洗转发字段：剔除设备型号尾巴与客户端推广链接，并在无任何真实引用信息时降级为普通原创说说，
/// 防止将原创图片或设备尾巴误封装为 `QQ空间用户` 引用卡片。
pub(super) fn sanitize_qzone_repost_fields(
    is_repost: bool,
    rt_author: &str,
    rt_text: &str,
    rt_tid: &str,
    rt_url: &str,
) -> (bool, String, String, String, String) {
    if !is_repost {
        return (
            false,
            String::new(),
            String::new(),
            String::new(),
            String::new(),
        );
    }
    let clean_author = if is_qzone_device_tail(rt_author) {
        String::new()
    } else {
        rt_author.trim().to_string()
    };
    let clean_text = rt_text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !is_qzone_device_tail(line))
        .collect::<Vec<_>>()
        .join("\n");
    let clean_tid = rt_tid.trim().to_string();
    let norm_url = normalize_qzone_external_url(rt_url.trim());
    let clean_url = if is_qzone_client_promo_url(&norm_url) {
        String::new()
    } else {
        norm_url
    };
    let effective_repost = !clean_author.is_empty()
        || !clean_text.is_empty()
        || !clean_tid.is_empty()
        || !clean_url.is_empty();
    if !effective_repost {
        return (
            false,
            String::new(),
            String::new(),
            String::new(),
            String::new(),
        );
    }
    (true, clean_author, clean_text, clean_tid, clean_url)
}

fn moment_remote_sig(m: &Value, text: &str, parsed_ts: i64, is_repost: bool) -> String {
    let mut media_keys: Vec<String> = m
        .get("media")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|e| e.get("url").and_then(|v| v.as_str()))
                .filter(|u| !u.is_empty())
                .map(canonical_media_key)
                .collect()
        })
        .unwrap_or_default();
    media_keys.sort();
    let rt_text = m
        .get("rt_text")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let rt_author = m
        .get("rt_author")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let rt_uin = m
        .get("rt_uin")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let rt_tid = m
        .get("rt_tid")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let rt_ts = m.get("rt_created_at").and_then(|v| v.as_i64()).unwrap_or(0);
    let rt_url = m
        .get("rt_url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let payload = serde_json::json!({
        "t": text,
        "ts": parsed_ts,
        "r": is_repost,
        "rt": [rt_tid, rt_uin, rt_author, rt_text, rt_ts, rt_url],
        "m": media_keys,
    });
    fnv1a_hex(&payload.to_string())
}

fn diary_remote_sig(title: &str, raw_html: &str, parsed_ts: i64) -> String {
    let payload = serde_json::json!({
        "title": title,
        "ts": parsed_ts,
        "html": raw_html,
    });
    fnv1a_hex(&payload.to_string())
}

async fn ensure_private_media_album_loaded<'a>(
    cache: &'a mut Option<Vec<MediaAlbumItem>>,
    cdp: &mut CdpClient,
    base_url: &str,
    qq: &str,
    media_album_name: &str,
) -> &'a [MediaAlbumItem] {
    if cache.is_none() {
        let loaded =
            match fetch_private_media_album_items(cdp, base_url, qq, media_album_name).await {
                Ok(items) => items,
                Err(e) => {
                    eprintln!(
                        "[QZone Sync] 读取私密媒体相册「{}」失败: {}",
                        media_album_name, e
                    );
                    Vec::new()
                }
            };
        *cache = Some(loaded);
    }
    cache.as_deref().unwrap_or(&[])
}

pub async fn sync_qzone_content(pool: &SqlitePool) -> Result<(usize, usize, usize), String> {
    sync_qzone_content_inner(pool, false).await
}

/// 全局重扫起始时间后的全部 QQ 空间说说，补录遗漏动态并规范化历史引用链接（不触发删除对账，不扫日志/相册）。
pub async fn rescan_qzone_moments_since_start(pool: &SqlitePool) -> Result<usize, String> {
    sync_qzone_content_inner(pool, true)
        .await
        .map(|(m, _, _)| m)
}

async fn sync_qzone_content_inner(
    pool: &SqlitePool,
    only_moments: bool,
) -> Result<(usize, usize, usize), String> {
    if !config::qzone_sync_enabled() {
        return Ok((0, 0, 0));
    }
    let moments_max = if only_moments {
        0
    } else {
        config::qzone_moments_max()
    };
    let diaries_max = if only_moments {
        -1
    } else {
        config::qzone_diaries_max()
    };
    let albums_max = if only_moments {
        -1
    } else {
        config::qzone_albums_max()
    };
    let since_ts = config::qzone_since_ts();

    if moments_max < 0 && diaries_max < 0 && albums_max < 0 {
        return Ok((0, 0, 0));
    }

    if QZONE_SYNC_RUNNING.swap(true, Ordering::SeqCst) {
        return Err("QQ 空间同步任务正在进行中".into());
    }
    struct ResetFlag;
    impl Drop for ResetFlag {
        fn drop(&mut self) {
            QZONE_SYNC_RUNNING.store(false, Ordering::SeqCst);
        }
    }
    let _reset = ResetFlag;

    let qq = config::qq_number();
    let pwd = config::qq_password();
    let base_url = config::qzone_base_url();
    let media_album_name = config::qzone_media_album_name();
    let exe = tokio::task::spawn_blocking(ensure_chromium)
        .await
        .map_err(|e| e.to_string())??;
    let (_guard, mut cdp) = ensure_logged_in_cdp(&exe, &base_url, &qq, &pwd).await?;
    let cookie_header = cdp.get_cookie_header(&base_url).await;

    // 惰性加载私密相册（如「说说和日志相册」），仅在有新增/变更且需要补齐缺失媒体时才拉取
    let mut private_media_album_cache: Option<Vec<MediaAlbumItem>> = None;
    let mut used_album_indices: std::collections::HashSet<usize> = std::collections::HashSet::new();

    let (mut m_cnt, mut d_cnt, mut a_cnt) = (0usize, 0usize, 0usize);
    let now = chrono::Utc::now().timestamp();

    // 1. 同步说说（失败不阻断日志和相册）
    if moments_max >= 0 {
        let existing_moments = content_db::list_qzone_moments_for_reconcile(pool).await;
        let existing_moment_ids: std::collections::HashSet<String> = existing_moments
            .iter()
            .map(|(_, eid, _)| eid.clone())
            .collect();
        let backfill_key = "qzone_moments_backfilled_since";
        let target_since = since_ts.map(|t| t.to_string()).unwrap_or_default();
        let already_backfilled = content_db::get_sync_state(pool, backfill_key)
            .await
            .as_deref()
            == Some(target_since.as_str())
            && !existing_moments.is_empty();
        let incremental_moments = !only_moments && already_backfilled && moments_max == 0;
        match tokio::time::timeout(
            Duration::from_secs(600),
            scrape_moments(
                &mut cdp,
                &base_url,
                &qq,
                moments_max,
                since_ts,
                &existing_moment_ids,
                incremental_moments,
            ),
        )
        .await
        {
            Ok(Ok(scrape_res)) => {
                let moments = scrape_res.items;
                let remote_count = moments.len();
                let mut remote_tids: std::collections::HashSet<String> =
                    std::collections::HashSet::new();
                let mut min_remote_ts: i64 = i64::MAX;
                for m in moments {
                    let tid = m.get("tid").and_then(|v| v.as_str()).unwrap_or("").trim();
                    let text = m
                        .get("content")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim();
                    let has_media = m
                        .get("media")
                        .and_then(|v| v.as_array())
                        .map(|a| !a.is_empty())
                        .unwrap_or(false);
                    let raw_is_repost = m
                        .get("is_repost")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    let (is_repost, clean_rt_author, clean_rt_text, clean_rt_tid, clean_rt_url) =
                        sanitize_qzone_repost_fields(
                            raw_is_repost,
                            m.get("rt_author").and_then(|v| v.as_str()).unwrap_or(""),
                            m.get("rt_text").and_then(|v| v.as_str()).unwrap_or(""),
                            m.get("rt_tid").and_then(|v| v.as_str()).unwrap_or(""),
                            m.get("rt_url").and_then(|v| v.as_str()).unwrap_or(""),
                        );
                    if tid.is_empty() || (text.is_empty() && !has_media && !is_repost) {
                        eprintln!(
                            "[QZone Sync] 跳过空说说 tid='{}' text_len={} has_media={}",
                            tid,
                            text.len(),
                            has_media
                        );
                        continue;
                    }
                    remote_tids.insert(tid.to_string());
                    let parsed_ts = m.get("created_at").and_then(|v| v.as_i64()).unwrap_or(0);
                    if parsed_ts > 0 && parsed_ts < min_remote_ts {
                        min_remote_ts = parsed_ts;
                    }
                    if let Some(min_ts) = since_ts {
                        if parsed_ts > 0 && parsed_ts < min_ts {
                            eprintln!(
                                "[QZone Sync] 跳过早于时间限制的说说 tid='{}' ts={} min_ts={}",
                                tid, parsed_ts, min_ts
                            );
                            continue;
                        }
                    }
                    let sig_key = format!("qzone_moment_sig:{}", tid);
                    let new_sig = moment_remote_sig(&m, text, parsed_ts, is_repost);
                    let remote_media_count = m
                        .get("media")
                        .and_then(|v| v.as_array())
                        .map(|a| a.len())
                        .unwrap_or(0);
                    if existing_moment_ids.contains(tid) {
                        // 只有确实缺失图片/视频时才重新拉取；本地文件完备且数量不少于远端时直接跳过
                        if content_db::is_qzone_moment_complete(pool, tid, remote_media_count).await
                        {
                            if is_repost {
                                let rt_url = clean_rt_url.as_str();
                                if !rt_url.is_empty() {
                                    let _ = content_db::backfill_qzone_moment_quote_url(
                                        pool, tid, &rt_url,
                                    )
                                    .await;
                                }
                            }
                            if content_db::get_sync_state(pool, &sig_key).await.as_deref()
                                != Some(new_sig.as_str())
                            {
                                let _ = content_db::set_sync_state(pool, &sig_key, &new_sig).await;
                            }
                            continue;
                        }
                    }
                    let ts = if parsed_ts > 0 { parsed_ts } else { now };
                    let ts_dir = uuid::Uuid::new_v4().simple().to_string();
                    let dest_dir = PathBuf::from(config::ZONE_SOURCE_DIR)
                        .join("text")
                        .join(&ts_dir);
                    let url_prefix = format!("/{}/text/{}", config::ZONE_SOURCE_DIR, ts_dir);

                    let mut local_media = Vec::new();
                    let mut downloaded_video_count = 0usize;
                    if let Some(arr) = m.get("media").and_then(|v| v.as_array()) {
                        for (idx, entry) in arr.iter().enumerate() {
                            let raw_u = entry.get("url").and_then(|v| v.as_str()).unwrap_or("");
                            let is_vid = entry
                                .get("is_video")
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false);
                            let stem = uuid::Uuid::new_v4().simple().to_string();
                            let mut saved: Option<String> = None;
                            if !raw_u.is_empty() {
                                saved = download_qzone_media(
                                    raw_u,
                                    &dest_dir,
                                    &stem,
                                    &url_prefix,
                                    &base_url,
                                    &cookie_header,
                                    is_vid,
                                )
                                .await;
                            }
                            // 若直链下载失败，或视频未能拿到可播放的 mp4，自动从私密媒体相册按时间+类型匹配补齐
                            if saved.is_none() {
                                let private_media_album_items = ensure_private_media_album_loaded(
                                    &mut private_media_album_cache,
                                    &mut cdp,
                                    &base_url,
                                    &qq,
                                    &media_album_name,
                                )
                                .await;
                                if !private_media_album_items.is_empty() {
                                    if let Some(cand_idx) = pick_best_album_item(
                                        private_media_album_items,
                                        &used_album_indices,
                                        ts,
                                        is_vid,
                                        86400,
                                    ) {
                                        let cand = &private_media_album_items[cand_idx];
                                        if let Some(local) = download_qzone_media(
                                            &cand.url,
                                            &dest_dir,
                                            &stem,
                                            &url_prefix,
                                            &base_url,
                                            &cookie_header,
                                            cand.is_video,
                                        )
                                        .await
                                        {
                                            used_album_indices.insert(cand_idx);
                                            println!(
                                                "[QZone Sync] 说说 {} 第 {} 项{}已从私密相册「{}」补齐",
                                                tid,
                                                idx + 1,
                                                if cand.is_video { "视频" } else { "图片" },
                                                media_album_name
                                            );
                                            saved = Some(local);
                                        }
                                    }
                                }
                            }
                            if let Some(local) = saved {
                                let lower_local = local.to_lowercase();
                                if lower_local.ends_with(".mp4")
                                    || lower_local.ends_with(".mov")
                                    || lower_local.ends_with(".webm")
                                    || lower_local.ends_with(".m4v")
                                {
                                    downloaded_video_count += 1;
                                }
                                local_media.push(local);
                            }
                        }
                    }
                    // 兜底：部分说说在 emotion_cgi_msglist_v6 中只返回了视频封面图（0 个视频），
                    // 若私密相册在发布时间 ±10 分钟内有视频，则自动下载并附加到该说说
                    if downloaded_video_count == 0 && parsed_ts > 0 {
                        let private_media_album_items = ensure_private_media_album_loaded(
                            &mut private_media_album_cache,
                            &mut cdp,
                            &base_url,
                            &qq,
                            &media_album_name,
                        )
                        .await;
                        if !private_media_album_items.is_empty() {
                            let vid_cands = pick_matching_album_indices(
                                private_media_album_items,
                                &used_album_indices,
                                parsed_ts,
                                true,
                                600,
                                9,
                            );
                            for cand_idx in vid_cands {
                                let cand = &private_media_album_items[cand_idx];
                                let stem = uuid::Uuid::new_v4().simple().to_string();
                                if let Some(local) = download_qzone_media(
                                    &cand.url,
                                    &dest_dir,
                                    &stem,
                                    &url_prefix,
                                    &base_url,
                                    &cookie_header,
                                    true,
                                )
                                .await
                                {
                                    used_album_indices.insert(cand_idx);
                                    println!(
                                        "[QZone Sync] 说说 {} 视频已从私密相册「{}」补齐: {}",
                                        tid, media_album_name, local
                                    );
                                    local_media.push(local);
                                }
                            }
                        }
                    }
                    // 自动消除与视频首帧匹配的视频预览图，并将视频原位替换到预览图所在位置
                    dedup_video_preview_thumbnails(&mut local_media).await;

                    // 若为转发说说，封装为 QuotedTweet 存入 quoted_json，并将被转发媒体放入引用卡片内部
                    let (save_media, quoted_json) = if is_repost {
                        let rt_text = normalize_urls_in_text(&clean_rt_text);
                        let rt_uin = m
                            .get("rt_uin")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .trim();
                        let rt_created_at =
                            m.get("rt_created_at").and_then(|v| v.as_i64()).unwrap_or(0);
                        let qt = content_db::QuotedTweet {
                            id: clean_rt_tid.clone(),
                            author_name: if clean_rt_author.is_empty() {
                                "QQ空间用户".to_string()
                            } else {
                                clean_rt_author.clone()
                            },
                            author_username: rt_uin.to_string(),
                            author_avatar: String::new(),
                            text: rt_text,
                            media_urls: local_media.clone(),
                            created_at: rt_created_at,
                            url: clean_rt_url.clone(),
                            quoted: None,
                        };
                        let qj = serde_json::to_string(&qt).unwrap_or_default();
                        (Vec::new(), qj)
                    } else {
                        (local_media.clone(), String::new())
                    };

                    let clean_text = normalize_urls_in_text(text);
                    println!(
                        "[QZone Sync] 说说 {} 抓取到 {} 个本地媒体文件{}",
                        tid,
                        local_media.len(),
                        if is_repost { "（转发）" } else { "" }
                    );
                    match content_db::create_qzone_moment(
                        pool,
                        tid,
                        &clean_text,
                        &save_media,
                        ts,
                        &quoted_json,
                    )
                    .await
                    {
                        Ok(Some(_)) => {
                            m_cnt += 1;
                            let _ = content_db::set_sync_state(pool, &sig_key, &new_sig).await;
                        }
                        Ok(None) => {
                            let _ = content_db::set_sync_state(pool, &sig_key, &new_sig).await;
                        }
                        Err(e) => eprintln!("[QZone Sync] 保存说说 {} 失败: {}", tid, e),
                    }
                }
                if scrape_res.complete_scan && moments_max == 0 && !remote_tids.is_empty() {
                    let _ = content_db::set_sync_state(pool, backfill_key, &target_since).await;
                }
                // 同步删除：全局补漏重扫时不执行删除对账；常规同步在官方 API 完整扫描或时间窗口内对账
                if !only_moments && !remote_tids.is_empty() {
                    let full_scan = scrape_res.via_api
                        && scrape_res.complete_scan
                        && (moments_max == 0
                            || (moments_max > 0 && remote_count < moments_max as usize));
                    let existing_total = existing_moments.len();
                    let mut to_delete: Vec<(i64, String)> = Vec::new();
                    for (local_id, ext_id, created_at) in existing_moments {
                        if let Some(min_ts) = since_ts {
                            if created_at < min_ts {
                                continue;
                            }
                        }
                        if remote_tids.contains(&ext_id) {
                            continue;
                        }
                        let covered =
                            full_scan || (min_remote_ts < i64::MAX && created_at > min_remote_ts);
                        if covered {
                            to_delete.push((local_id, ext_id));
                        }
                    }
                    if existing_total >= 10 && to_delete.len() * 2 > existing_total {
                        eprintln!(
                            "[QZone Sync] 熔断保护：本次待删除说说 {} 条超过本地总数 {} 条的一半，已跳过删除对账",
                            to_delete.len(),
                            existing_total
                        );
                    } else {
                        let mut del_m = 0usize;
                        for (local_id, ext_id) in to_delete {
                            if let Err(e) = content_db::delete_moment_by_id(pool, local_id).await {
                                eprintln!("[QZone Sync] 同步删除说说 {} 失败: {}", ext_id, e);
                            } else {
                                content_db::delete_sync_state(
                                    pool,
                                    &format!("qzone_moment_sig:{}", ext_id),
                                )
                                .await;
                                del_m += 1;
                                println!(
                                    "[QZone Sync] 检测到说说 {} 已在 QQ 空间删除，已同步移除本地记录",
                                    ext_id
                                );
                            }
                        }
                        if del_m > 0 {
                            println!("[QZone Sync] 本次同步删除说说 {} 条", del_m);
                        }
                    }
                }
            }
            Ok(Err(e)) => eprintln!("[QZone Sync] 抓取说说失败（继续同步日志/相册）: {}", e),
            Err(_) => eprintln!("[QZone Sync] 抓取说说超时（继续同步日志/相册）"),
        }
    }

    // 2. 同步日志（失败或超时不阻断相册）
    if diaries_max >= 0 {
        let existing_diaries = content_db::list_qzone_diaries_for_reconcile(pool).await;
        let existing_diary_ids: std::collections::HashSet<String> = existing_diaries
            .iter()
            .map(|(_, eid, _)| eid.clone())
            .collect();
        match tokio::time::timeout(
            Duration::from_secs(180),
            scrape_diaries(
                &mut cdp,
                &base_url,
                &qq,
                diaries_max,
                since_ts,
                &existing_diary_ids,
            ),
        )
        .await
        {
            Ok(Ok(diaries)) => {
                let mut remote_bids: std::collections::HashSet<String> =
                    std::collections::HashSet::new();
                let mut min_remote_ts: i64 = i64::MAX;
                for d in diaries {
                    let bid = d.get("id").and_then(|v| v.as_str()).unwrap_or("").trim();
                    let title = d
                        .get("title")
                        .and_then(|v| v.as_str())
                        .unwrap_or("无题日志")
                        .trim();
                    let raw_html = d.get("html").and_then(|v| v.as_str()).unwrap_or("");
                    if bid.is_empty() {
                        continue;
                    }
                    remote_bids.insert(bid.to_string());
                    let parsed_ts = d.get("created_at").and_then(|v| v.as_i64()).unwrap_or(0);
                    if parsed_ts > 0 && parsed_ts < min_remote_ts {
                        min_remote_ts = parsed_ts;
                    }
                    if d.get("skipped_existing")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false)
                    {
                        continue;
                    }
                    if let Some(min_ts) = since_ts {
                        if parsed_ts > 0 && parsed_ts < min_ts {
                            continue;
                        }
                    }
                    let sig_key = format!("qzone_diary_sig:{}", bid);
                    let new_sig = diary_remote_sig(title, raw_html, parsed_ts);
                    if existing_diary_ids.contains(bid) {
                        if let Some(prev_sig) = content_db::get_sync_state(pool, &sig_key).await {
                            if prev_sig == new_sig {
                                continue;
                            }
                        }
                    }
                    let ts = if parsed_ts > 0 { parsed_ts } else { now };
                    let private_media_album_items = ensure_private_media_album_loaded(
                        &mut private_media_album_cache,
                        &mut cdp,
                        &base_url,
                        &qq,
                        &media_album_name,
                    )
                    .await;
                    let local_html = localize_diary_html_images(
                        raw_html,
                        bid,
                        &base_url,
                        &cookie_header,
                        ts,
                        private_media_album_items,
                        &mut used_album_indices,
                    )
                    .await;
                    let md = format!(
                        "---\ntitle: \"{}\"\n---\n\n{}",
                        title.replace('"', "\\\""),
                        local_html
                    );
                    match content_db::create_qzone_diary(pool, bid, &md, ts).await {
                        Ok(Some(_)) => {
                            d_cnt += 1;
                            let _ = content_db::set_sync_state(pool, &sig_key, &new_sig).await;
                        }
                        Ok(None) => {
                            let _ = content_db::set_sync_state(pool, &sig_key, &new_sig).await;
                        }
                        Err(e) => eprintln!("[QZone Sync] 保存日志 {} 失败: {}", bid, e),
                    }
                }
                if !remote_bids.is_empty() {
                    // 日志抓取目前仅覆盖 DOM 第一页，绝不做全量删除，仅在本次时间窗口内对账
                    let existing_total = existing_diaries.len();
                    let mut to_delete: Vec<(i64, String)> = Vec::new();
                    for (local_id, ext_id, created_at) in existing_diaries {
                        if let Some(min_ts) = since_ts {
                            if created_at < min_ts {
                                continue;
                            }
                        }
                        if remote_bids.contains(&ext_id) {
                            continue;
                        }
                        if min_remote_ts < i64::MAX && created_at > min_remote_ts {
                            to_delete.push((local_id, ext_id));
                        }
                    }
                    if existing_total >= 5 && to_delete.len() * 2 > existing_total {
                        eprintln!(
                            "[QZone Sync] 熔断保护：本次待删除日志 {} 篇超过本地总数 {} 篇的一半，已跳过删除对账",
                            to_delete.len(),
                            existing_total
                        );
                    } else {
                        let mut del_d = 0usize;
                        for (local_id, ext_id) in to_delete {
                            if let Err(e) = content_db::delete_diary_by_id(pool, local_id).await {
                                eprintln!("[QZone Sync] 同步删除日志 {} 失败: {}", ext_id, e);
                            } else {
                                content_db::delete_sync_state(
                                    pool,
                                    &format!("qzone_diary_sig:{}", ext_id),
                                )
                                .await;
                                del_d += 1;
                                println!(
                                    "[QZone Sync] 检测到日志 {} 已在 QQ 空间删除，已同步移除本地记录",
                                    ext_id
                                );
                            }
                        }
                        if del_d > 0 {
                            println!("[QZone Sync] 本次同步删除日志 {} 篇", del_d);
                        }
                    }
                }
            }
            Ok(Err(e)) => eprintln!("[QZone Sync] 抓取日志失败（继续同步相册）: {}", e),
            Err(_) => eprintln!("[QZone Sync] 抓取日志超时（继续同步相册）"),
        }
    }

    // 3. 同步相册（独立执行）
    if albums_max >= 0 {
        let existing_albums = content_db::list_qzone_albums_for_reconcile(pool).await;
        let existing_album_ids: std::collections::HashSet<String> = existing_albums
            .iter()
            .map(|(_, eid, _)| eid.clone())
            .collect();
        match tokio::time::timeout(
            Duration::from_secs(1800),
            scrape_albums(
                &mut cdp,
                &base_url,
                &qq,
                albums_max,
                since_ts,
                pool,
                &existing_album_ids,
            ),
        )
        .await
        {
            Ok(Ok(scrape_res)) => {
                let albums = scrape_res.items;
                let remote_count = albums.len();
                let mut remote_aids: std::collections::HashSet<String> =
                    std::collections::HashSet::new();
                let mut min_remote_ts: i64 = i64::MAX;
                for a in albums {
                    let aid = a.get("id").and_then(|v| v.as_str()).unwrap_or("").trim();
                    let name = a
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("QQ空间相册")
                        .trim();
                    let desc = a.get("desc").and_then(|v| v.as_str()).unwrap_or("").trim();
                    if aid.is_empty() {
                        continue;
                    }
                    remote_aids.insert(aid.to_string());
                    let parsed_ts = a.get("created_at").and_then(|v| v.as_i64()).unwrap_or(0);
                    if parsed_ts > 0 && parsed_ts < min_remote_ts {
                        min_remote_ts = parsed_ts;
                    }
                    if a.get("unchanged")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false)
                    {
                        continue;
                    }
                    if let Some(min_ts) = since_ts {
                        if parsed_ts > 0 && parsed_ts < min_ts {
                            continue;
                        }
                    }
                    let meta_sig = a
                        .get("meta_sig")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim();
                    let meta_sig_key = format!("qzone_album_meta_sig:{}", aid);
                    let ts = if parsed_ts > 0 { parsed_ts } else { now };
                    let media_arr = a.get("media").and_then(|v| v.as_array());
                    let mut remote_keys: Vec<String> = media_arr
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|e| e.get("url").and_then(|v| v.as_str()))
                                .filter(|u| !u.is_empty())
                                .map(canonical_media_key)
                                .collect()
                        })
                        .unwrap_or_default();
                    remote_keys.sort();
                    let sig_key = format!("qzone_album_media_sig:{}", aid);
                    let new_sig = serde_json::to_string(&remote_keys).unwrap_or_default();
                    let already_exists = existing_album_ids.contains(aid);

                    if already_exists {
                        let prev_sig_opt = content_db::get_sync_state(pool, &sig_key).await;
                        let sig_matches = match prev_sig_opt.as_deref() {
                            Some(prev_sig) if prev_sig == new_sig => true,
                            Some(prev_sig) => {
                                if let Ok(old_keys) = serde_json::from_str::<Vec<String>>(prev_sig)
                                {
                                    let mut migrated: Vec<String> =
                                        old_keys.iter().map(|k| canonical_media_key(k)).collect();
                                    migrated.sort();
                                    serde_json::to_string(&migrated).ok().as_deref()
                                        == Some(new_sig.as_str())
                                } else {
                                    false
                                }
                            }
                            None => false,
                        };
                        // 只有当相册确实缺失图片/视频（本地文件缺失或本地数量少于远端）时才重新拉取
                        let local_complete_count =
                            content_db::get_qzone_album_localized_count(pool, aid).await;
                        let album_media_intact = local_complete_count
                            .map(|cnt| cnt == remote_keys.len())
                            .unwrap_or(false);
                        if (sig_matches && local_complete_count.is_some()) || album_media_intact {
                            if prev_sig_opt.as_deref() != Some(new_sig.as_str()) {
                                let _ = content_db::set_sync_state(pool, &sig_key, &new_sig).await;
                            }
                            if !meta_sig.is_empty() {
                                let _ =
                                    content_db::set_sync_state(pool, &meta_sig_key, meta_sig).await;
                            }
                            continue;
                        }
                    }

                    let ts_dir = uuid::Uuid::new_v4().simple().to_string();
                    let dest_dir = PathBuf::from(config::ZONE_SOURCE_DIR)
                        .join("image")
                        .join(&ts_dir);
                    let url_prefix = format!("/{}/image/{}", config::ZONE_SOURCE_DIR, ts_dir);

                    let mut local_media = Vec::new();
                    if let Some(arr) = media_arr {
                        for entry in arr.iter() {
                            let raw_u = entry.get("url").and_then(|v| v.as_str()).unwrap_or("");
                            let is_vid = entry
                                .get("is_video")
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false);
                            if raw_u.is_empty() {
                                continue;
                            }
                            let stem = uuid::Uuid::new_v4().simple().to_string();
                            if let Some(local) = download_qzone_media(
                                raw_u,
                                &dest_dir,
                                &stem,
                                &url_prefix,
                                &base_url,
                                &cookie_header,
                                is_vid,
                            )
                            .await
                            {
                                local_media.push(local);
                            }
                        }
                    }

                    if already_exists {
                        let remote_expected = remote_keys.len();
                        let download_ok = (remote_expected == 0) || !local_media.is_empty();
                        if download_ok {
                            match content_db::replace_qzone_album_media(
                                pool,
                                aid,
                                name,
                                desc,
                                &local_media,
                                ts,
                            )
                            .await
                            {
                                Ok((old_len, new_len)) => {
                                    let _ =
                                        content_db::set_sync_state(pool, &sig_key, &new_sig).await;
                                    if !meta_sig.is_empty() {
                                        let _ = content_db::set_sync_state(
                                            pool,
                                            &meta_sig_key,
                                            meta_sig,
                                        )
                                        .await;
                                    }
                                    if old_len != new_len {
                                        println!(
                                            "[QZone Sync] 相册「{}」照片变更已同步：{} -> {} 项",
                                            name, old_len, new_len
                                        );
                                    }
                                }
                                Err(e) => eprintln!("[QZone Sync] 更新相册 {} 失败: {}", aid, e),
                            }
                        }
                    } else {
                        println!(
                            "[QZone Sync] 相册「{}」保存 {} 个媒体文件（描述长度 {}）",
                            name,
                            local_media.len(),
                            desc.chars().count()
                        );
                        match content_db::create_qzone_album(
                            pool,
                            aid,
                            name,
                            desc,
                            &local_media,
                            ts,
                        )
                        .await
                        {
                            Ok(Some(_)) => {
                                a_cnt += 1;
                                let _ = content_db::set_sync_state(pool, &sig_key, &new_sig).await;
                                if !meta_sig.is_empty() {
                                    let _ =
                                        content_db::set_sync_state(pool, &meta_sig_key, meta_sig)
                                            .await;
                                }
                            }
                            Ok(None) => {}
                            Err(e) => eprintln!("[QZone Sync] 保存相册 {} 失败: {}", aid, e),
                        }
                    }
                }
                if scrape_res.via_api && !remote_aids.is_empty() {
                    let full_scan = scrape_res.complete_scan
                        && (albums_max == 0
                            || (albums_max > 0 && remote_count < albums_max as usize));
                    let existing_total = existing_albums.len();
                    let mut to_delete: Vec<(i64, String)> = Vec::new();
                    for (local_id, ext_id, created_at) in existing_albums {
                        if let Some(min_ts) = since_ts {
                            if created_at < min_ts {
                                continue;
                            }
                        }
                        if remote_aids.contains(&ext_id) {
                            continue;
                        }
                        let covered =
                            full_scan || (min_remote_ts < i64::MAX && created_at > min_remote_ts);
                        if covered {
                            to_delete.push((local_id, ext_id));
                        }
                    }
                    if existing_total >= 5 && to_delete.len() * 2 > existing_total {
                        eprintln!(
                            "[QZone Sync] 熔断保护：本次待删除相册 {} 个超过本地总数 {} 个的一半，已跳过删除对账",
                            to_delete.len(),
                            existing_total
                        );
                    } else {
                        let mut del_a = 0usize;
                        for (local_id, ext_id) in to_delete {
                            if let Err(e) =
                                content_db::permanently_delete_album(pool, local_id).await
                            {
                                eprintln!("[QZone Sync] 同步删除相册 {} 失败: {}", ext_id, e);
                            } else {
                                content_db::delete_sync_state(
                                    pool,
                                    &format!("qzone_album_media_sig:{}", ext_id),
                                )
                                .await;
                                content_db::delete_sync_state(
                                    pool,
                                    &format!("qzone_album_meta_sig:{}", ext_id),
                                )
                                .await;
                                del_a += 1;
                                println!(
                                    "[QZone Sync] 检测到相册 {} 已在 QQ 空间删除，已同步移除本地记录",
                                    ext_id
                                );
                            }
                        }
                        if del_a > 0 {
                            println!("[QZone Sync] 本次同步删除相册 {} 个", del_a);
                        }
                    }
                }
            }
            Ok(Err(e)) => eprintln!("[QZone Sync] 抓取相册失败: {}", e),
            Err(_) => eprintln!("[QZone Sync] 抓取相册超时"),
        }
    }

    println!(
        "[QZone Sync] 同步完成：新增说说 {} 条、日志 {} 篇、相册 {} 个",
        m_cnt, d_cnt, a_cnt
    );
    Ok((m_cnt, d_cnt, a_cnt))
}

pub fn spawn_qzone_sync_loop(pool: SqlitePool) {
    tokio::spawn(async move {
        // 服务器启动 15 秒后首次检测，随后每 30 分钟检查一次新增与删除（降低高频访问 QQ 空间的风控风险）
        tokio::time::sleep(Duration::from_secs(15)).await;
        loop {
            if config::qzone_sync_enabled() {
                if let Err(e) = sync_qzone_content(&pool).await {
                    eprintln!("[QZone Sync] 同步失败: {}", e);
                }
            }
            tokio::time::sleep(Duration::from_secs(config::qzone_sync_interval_secs())).await;
        }
    });
}

pub async fn api_owner_qzone_sync(State(state): State<AppState>) -> impl IntoResponse {
    if !config::qzone_sync_enabled() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "未在 setting.json 中配置 qq_number、qq_password 和 qzone_base_url" })),
        ).into_response();
    }
    match sync_qzone_content(&state.content_pool).await {
        Ok((moments, diaries, albums)) => (
            StatusCode::OK,
            Json(json!({ "ok": true, "moments": moments, "diaries": diaries, "albums": albums })),
        )
            .into_response(),
        Err(msg) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "ok": false, "error": msg })),
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::{is_qzone_device_tail, sanitize_qzone_repost_fields};

    #[test]
    fn detects_qzone_device_tails_without_false_positives() {
        assert!(is_qzone_device_tail("来自 iQOO Neo5S (4G)"));
        assert!(is_qzone_device_tail("来自\u{00A0} iPhone 16 Pro Max"));
        assert!(is_qzone_device_tail("来自 Android"));
        assert!(!is_qzone_device_tail("来自远方的祝福，平安夜快乐！"));
        assert!(!is_qzone_device_tail("平安夜快乐"));
    }

    #[test]
    fn drops_fake_repost_from_device_tail_or_empty_quote() {
        let (is_rt, author, text, tid, url) = sanitize_qzone_repost_fields(
            true,
            "",
            "来自 \u{00A0} iQOO Neo5S (4G)",
            "",
            "http://z.qzone.com?from=androidgrzxpl",
        );
        assert!(!is_rt);
        assert!(author.is_empty() && text.is_empty() && tid.is_empty() && url.is_empty());

        // 原创多图说说若被误标 is_repost=true 且只带设备角标推广链接，应降级为普通原创说说
        let (is_rt_empty, _, _, _, _) = sanitize_qzone_repost_fields(
            true,
            "",
            "",
            "",
            "http://z.qzone.com?from=androidgrzxpl",
        );
        assert!(!is_rt_empty);
    }

    #[test]
    fn preserves_genuine_repost_and_strips_trailing_device_line() {
        let (is_rt, author, text, tid, url) = sanitize_qzone_repost_fields(
            true,
            "好友昵称",
            "转发正文\n来自 iQOO Neo5S (4G)",
            "abc123",
            "",
        );
        assert!(is_rt);
        assert_eq!(author, "好友昵称");
        assert_eq!(text, "转发正文");
        assert_eq!(tid, "abc123");
        assert!(url.is_empty());
    }
}
