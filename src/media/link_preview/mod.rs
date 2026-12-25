//! # 动态外链富媒体卡片解析与网页快照服务
//!
//! 为说说（`.qz-body-text`）和日志（`.md-rich-body`）中出现的外部链接提供结构化预览解析：
//! - **Bilibili 视频 / 个人空间**（支持短链展开、UP 头像、昵称与粉丝数）
//! - **音乐平台歌曲**（网易云音乐、QQ音乐、Spotify、Apple Music、酷狗、酷我、YouTube Music、咪咕）
//! - **小红书、X (Twitter)、YouTube、Twitch、AcFun、Facebook、GitHub、知乎**
//! - **普通网站**：使用无头浏览器抓取首屏渲染快照，按 1.9:1（`760×400`）裁剪缓存展示，无浏览器时自动回退至 `og:image`。

use axum::{
    Json,
    extract::{Path, Query},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{OnceLock, RwLock},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::config::ZONE_SOURCE_DIR;

mod html_net;
mod platforms;
mod snapshot;

pub use html_net::{
    classify_platform, decode_html_entities, extract_host_and_path, format_cn_followers,
};
pub use snapshot::crop_snapshot_bytes;

use html_net::*;
use platforms::*;
use snapshot::parse_web_snapshot;

const CACHE_TTL_SECS: u64 = 86_400;
const SNAPSHOT_TARGET_W: u32 = 760;
const SNAPSHOT_TARGET_H: u32 = 400;
const DESKTOP_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/128.0.0.0 Safari/537.36";

/// 链接预览解析结果，序列化后返回给前端渲染对应平台卡片。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LinkPreviewData {
    /// 原始请求链接。
    pub url: String,
    /// 重定向展开后的最终链接。
    pub final_url: String,
    /// 平台标识（如 `bilibili_video`、`bilibili_profile`、`music`、`xiaohongshu`、`x`、`youtube`、`twitch`、`acfun`、`facebook`、`github`、`zhihu`、`web`）。
    pub platform: String,
    /// 前端卡片样式类型（`hero_video`、`compact`、`x_post`、`github`、`web_snapshot`）。
    pub card_type: String,
    /// 主标题（视频标题、歌曲名、仓库名、网页标题等）。
    #[serde(default)]
    pub title: String,
    /// 简介、正文摘要或副标题。
    #[serde(default)]
    pub description: String,
    /// 作者 / UP 主 / 歌手 / 频道名称。
    #[serde(default)]
    pub author_name: String,
    /// 账号 Handle（如 X 的 `@username`）。
    #[serde(default)]
    pub author_handle: String,
    /// 作者头像本地代理路径（`/api/link_preview/img/...`）。
    #[serde(default)]
    pub author_avatar: String,
    /// 作者角标（如 `UP主`、`LIVE` 等）。
    #[serde(default)]
    pub author_badge: String,
    /// 格式化粉丝数（如 `2679粉丝`、`12.4万粉丝`）。
    #[serde(default)]
    pub followers_text: String,
    /// 封面图或裁剪后的网页快照本地代理路径。
    #[serde(default)]
    pub cover_image: String,
    /// 站点展示名（如 `分享自哔哩哔哩`、`来自小红书`、`网易云音乐`）。
    #[serde(default)]
    pub site_name: String,
    /// 展示域名。
    #[serde(default)]
    pub domain: String,
    /// 附加结构化元数据（如 GitHub 的 `language`/`stars`/`forks`，音乐平台的 `artist`）。
    #[serde(default)]
    pub extra_meta: HashMap<String, String>,
}

/// `/api/link_preview` 查询参数。
#[derive(Deserialize)]
pub struct LinkPreviewQuery {
    /// 需要解析的目标 URL。
    pub url: String,
}

fn mem_cache() -> &'static RwLock<HashMap<String, (u64, LinkPreviewData)>> {
    static CACHE: OnceLock<RwLock<HashMap<String, (u64, LinkPreviewData)>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn fetch_semaphore() -> &'static tokio::sync::Semaphore {
    static SEM: OnceLock<tokio::sync::Semaphore> = OnceLock::new();
    SEM.get_or_init(|| tokio::sync::Semaphore::new(4))
}

fn snapshot_semaphore() -> &'static tokio::sync::Semaphore {
    static SEM: OnceLock<tokio::sync::Semaphore> = OnceLock::new();
    SEM.get_or_init(|| tokio::sync::Semaphore::new(2))
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn sha256_hex_16(input: &str) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, input.as_bytes());
    let mut hex = String::with_capacity(32);
    for b in &digest.as_ref()[..16] {
        hex.push_str(&format!("{:02x}", b));
    }
    hex
}

fn join_host(labels: &[&str]) -> String {
    labels.join(".")
}

fn https_url_labels(labels: &[&str], path: &str) -> String {
    format!("{}://{}{}", "https", join_host(labels), path)
}

fn https_url_host(host: &str, path: &str) -> String {
    format!("{}://{}{}", "https", host, path)
}

fn preview_meta_dir() -> PathBuf {
    PathBuf::from(ZONE_SOURCE_DIR)
        .join("link_previews")
        .join("meta")
}

fn preview_img_dir() -> PathBuf {
    PathBuf::from(ZONE_SOURCE_DIR)
        .join("link_previews")
        .join("img")
}

async fn resolve_link_preview(raw_url: &str) -> Option<LinkPreviewData> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() || trimmed.len() > 2048 || !crate::is_safe_public_url(trimmed) {
        return None;
    }

    let key = sha256_hex_16(trimmed);
    let now = now_secs();

    if let Ok(guard) = mem_cache().read() {
        if let Some((ts, cached)) = guard.get(&key) {
            if now.saturating_sub(*ts) < CACHE_TTL_SECS {
                return Some(cached.clone());
            }
        }
    }

    let meta_path = preview_meta_dir().join(format!("{}.json", key));
    if let Ok(meta) = tokio::fs::metadata(&meta_path).await {
        let fresh = meta
            .modified()
            .ok()
            .and_then(|m| SystemTime::now().duration_since(m).ok())
            .map(|d| d.as_secs() < CACHE_TTL_SECS)
            .unwrap_or(false);
        if fresh {
            if let Ok(raw) = tokio::fs::read(&meta_path).await {
                if let Ok(parsed) = serde_json::from_slice::<LinkPreviewData>(&raw) {
                    if let Ok(mut guard) = mem_cache().write() {
                        guard.insert(key, (now, parsed.clone()));
                    }
                    return Some(parsed);
                }
            }
        }
    }

    let _permit = fetch_semaphore().acquire().await.ok()?;

    let init_host = extract_host_and_path(trimmed)
        .map(|(h, _)| h)
        .unwrap_or_default();
    let final_url = if is_short_link_host(&init_host) {
        let u = trimmed.to_string();
        tokio::task::spawn_blocking(move || curl_resolve_final_url(&u))
            .await
            .ok()
            .flatten()
            .unwrap_or_else(|| trimmed.to_string())
    } else {
        trimmed.to_string()
    };

    if !crate::is_safe_public_url(&final_url) {
        return None;
    }

    let platform = classify_platform(&final_url);
    let orig_owned = trimmed.to_string();
    let final_owned = final_url.clone();

    let data = if platform == "web" {
        parse_web_snapshot(&orig_owned, &final_owned).await
    } else {
        tokio::task::spawn_blocking(move || match platform {
            "bilibili_video" => parse_bilibili_video(&orig_owned, &final_owned),
            "bilibili_profile" => parse_bilibili_profile(&orig_owned, &final_owned),
            "music" => parse_music(&orig_owned, &final_owned),
            "xiaohongshu" => parse_xiaohongshu(&orig_owned, &final_owned),
            "x" => parse_x_post(&orig_owned, &final_owned),
            "youtube" => parse_youtube(&orig_owned, &final_owned),
            "twitch" => parse_hero_video_og(
                &orig_owned,
                &final_owned,
                "twitch",
                "Twitch",
                "Twitch",
                join_host(&["twitch", "tv"]),
            ),
            "acfun" => parse_hero_video_og(
                &orig_owned,
                &final_owned,
                "acfun",
                "AcFun",
                "UP主",
                join_host(&["acfun", "cn"]),
            ),
            "facebook" => parse_compact_social_og(
                &orig_owned,
                &final_owned,
                "facebook",
                "Facebook",
                join_host(&["facebook", "com"]),
            ),
            "zhihu" => parse_compact_social_og(
                &orig_owned,
                &final_owned,
                "zhihu",
                "知乎",
                join_host(&["zhihu", "com"]),
            ),
            "github" => parse_github(&orig_owned, &final_owned),
            _ => LinkPreviewData {
                url: orig_owned,
                final_url: final_owned,
                platform: "web".to_string(),
                card_type: "web_snapshot".to_string(),
                ..Default::default()
            },
        })
        .await
        .ok()?
    };

    let _ = tokio::fs::create_dir_all(preview_meta_dir()).await;
    if let Ok(json_bytes) = serde_json::to_vec(&data) {
        let tmp_path = preview_meta_dir().join(format!("{}.tmp.json", key));
        if tokio::fs::write(&tmp_path, &json_bytes).await.is_ok() {
            let _ = tokio::fs::rename(&tmp_path, &meta_path).await;
        }
    }
    if let Ok(mut guard) = mem_cache().write() {
        if guard.len() > 512 {
            guard.clear();
        }
        guard.insert(key, (now, data.clone()));
    }
    Some(data)
}

/// 链接预览解析接口：`GET /api/link_preview?url=...`。
pub async fn api_link_preview(Query(q): Query<LinkPreviewQuery>) -> Response {
    let raw = q.url.trim();
    if raw.is_empty() || raw.len() > 2048 {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": "无效的链接" })),
        )
            .into_response();
    }
    match resolve_link_preview(raw).await {
        Some(data) => Json(serde_json::json!({ "ok": true, "data": data })).into_response(),
        None => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": "无法解析该链接或链接不受支持" })),
        )
            .into_response(),
    }
}

/// 返回本地缓存的链接预览封面图 / 头像 / 网页快照：`GET /api/link_preview/img/:name`。
pub async fn api_link_preview_img(Path(name): Path<String>, headers: HeaderMap) -> Response {
    if !crate::is_safe_path_segment(&name) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let file_path = preview_img_dir().join(&name);
    crate::serve_static_file_with_cache(file_path, &headers, "public, max-age=31536000, immutable")
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_classify_platforms() {
        assert_eq!(
            classify_platform(&https_url_labels(
                &["www", "bilibili", "com"],
                "/video/BV1xx411c7mD"
            )),
            "bilibili_video"
        );
        assert_eq!(
            classify_platform(&https_url_labels(&["space", "bilibili", "com"], "/123456")),
            "bilibili_profile"
        );
        assert_eq!(
            classify_platform(&https_url_labels(
                &["music", "163", "com"],
                "/#/song?id=12345"
            )),
            "music"
        );
        assert_eq!(
            classify_platform(&https_url_labels(
                &["y", "qq", "com"],
                "/n/ryqq/songDetail/001"
            )),
            "music"
        );
        assert_eq!(
            classify_platform(&https_url_labels(&["open", "spotify", "com"], "/track/abc")),
            "music"
        );
        assert_eq!(
            classify_platform(&https_url_labels(
                &["www", "xiaohongshu", "com"],
                "/explore/12345"
            )),
            "xiaohongshu"
        );
        assert_eq!(
            classify_platform(&https_url_labels(&["x", "com"], "/rustlang/status/12345")),
            "x"
        );
        assert_eq!(
            classify_platform(&https_url_labels(
                &["www", "youtube", "com"],
                "/watch?v=dQw4w9WgXcQ"
            )),
            "youtube"
        );
        assert_eq!(
            classify_platform(&https_url_labels(&["www", "twitch", "tv"], "/shroud")),
            "twitch"
        );
        assert_eq!(
            classify_platform(&https_url_labels(&["www", "acfun", "cn"], "/v/ac12345")),
            "acfun"
        );
        assert_eq!(
            classify_platform(&https_url_labels(&["www", "facebook", "com"], "/meta")),
            "facebook"
        );
        assert_eq!(
            classify_platform(&https_url_labels(&["github", "com"], "/rust-lang/rust")),
            "github"
        );
        assert_eq!(
            classify_platform(&https_url_labels(&["zhuanlan", "zhihu", "com"], "/p/12345")),
            "zhihu"
        );
        assert_eq!(
            classify_platform(&https_url_labels(&["docs", "rs"], "/axum")),
            "web"
        );
    }

    #[test]
    fn test_format_cn_followers() {
        assert_eq!(format_cn_followers(2679), "2679粉丝");
        assert_eq!(format_cn_followers(124300), "12.4万粉丝");
        assert_eq!(format_cn_followers(20000), "2万粉丝");
        assert_eq!(format_cn_followers(120_000_000), "1.2亿粉丝");
    }

    #[test]
    fn test_html_meta_and_entities() {
        let html = r#"
            <html><head>
            <title>Test &amp; Demo</title>
            <meta property="og:title" content="我和假期宝宝终究是be吗 - 小红书" />
            <meta name="description" content="&lt;对视那刻&gt; #猫了么" />
            <meta property="og:image" content="/assets/cover.jpg" />
            </head></html>
        "#;
        let meta = extract_html_meta(html);
        assert_eq!(meta.title, "我和假期宝宝终究是be吗 - 小红书");
        assert_eq!(meta.description, "<对视那刻> #猫了么");
        assert_eq!(meta.image, "/assets/cover.jpg");
    }

    #[test]
    fn test_crop_snapshot_bytes_ratio() {
        let img = image::RgbImage::from_fn(1280, 800, |x, y| {
            image::Rgb([(x % 255) as u8, (y % 255) as u8, 128])
        });
        let mut png_buf = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut png_buf, image::ImageFormat::Png)
            .unwrap();
        let jpg_bytes = crop_snapshot_bytes(&png_buf.into_inner()).expect("cropped jpg");
        let decoded = image::load_from_memory(&jpg_bytes).expect("decode cropped");
        assert_eq!(decoded.width(), SNAPSHOT_TARGET_W);
        assert_eq!(decoded.height(), SNAPSHOT_TARGET_H);
    }

    #[tokio::test]
    async fn test_link_preview_ssrf_boundaries_reject_non_public_and_malformed_urls() {
        let mut blocked_urls = vec![
            String::new(),
            "   ".to_string(),
            "javascript:alert(1)".to_string(),
            format!("{}:///etc/passwd", "file"),
            format!("{}://{}/resource", "ftp", "1.1.1.1"),
            format!("{}://{}/creds", "https", "user:pass@1.1.1.1"),
            format!("{}://{}/has\nnewline", "https", "1.1.1.1"),
        ];
        for (host, path) in [
            ("localhost", "/admin"),
            ("127.0.0.1:8080", "/internal"),
            ("0.0.0.0", "/"),
            ("10.0.0.1", "/secret"),
            ("172.16.0.1", "/secret"),
            ("192.168.1.1", "/secret"),
            ("100.64.0.1", "/cgnat"),
            ("169.254.169.254", "/latest/meta-data/"),
            ("[::1]", "/admin"),
            ("[::ffff:127.0.0.1]", "/admin"),
            ("[::ffff:169.254.169.254]", "/latest/meta-data/"),
            ("[fc00::1]", "/ula"),
            ("[fe80::1]", "/link-local"),
        ] {
            blocked_urls.push(format!("{}://{}{}", "http", host, path));
        }

        for bad in &blocked_urls {
            assert!(
                resolve_link_preview(bad).await.is_none(),
                "SSRF / 非法 URL 必须被 resolve_link_preview 拒绝: {bad:?}"
            );
        }

        let oversized = format!("{}://{}/{}", "https", "1.1.1.1", "a".repeat(2050));
        assert!(resolve_link_preview(&oversized).await.is_none());

        // api_link_preview_img 拒绝路径穿越与非法文件名
        let bad_img =
            api_link_preview_img(Path("../secret.png".to_string()), HeaderMap::new()).await;
        assert_eq!(bad_img.status(), StatusCode::BAD_REQUEST);
    }
}
