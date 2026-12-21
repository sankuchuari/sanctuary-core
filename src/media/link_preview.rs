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

fn url_encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

/// 从 URL 中提取小写域名与路径（含查询串）。
pub fn extract_host_and_path(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim();
    let (_, rest) = trimmed.split_once("://")?;
    let (authority, path_part) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = if host_port.starts_with('[') {
        host_port
            .find(']')
            .map(|end| &host_port[1..end])
            .unwrap_or(host_port)
    } else {
        host_port.split(':').next().unwrap_or(host_port)
    };
    let host_low = host.trim().to_ascii_lowercase();
    if host_low.is_empty() {
        return None;
    }
    Some((host_low, path_part.to_string()))
}

fn host_labels(host: &str) -> Vec<&str> {
    host.split('.').filter(|s| !s.is_empty()).collect()
}

fn labels_eq(labels: &[&str], target: &[&str]) -> bool {
    labels == target
}

fn labels_end_with(labels: &[&str], suffix: &[&str]) -> bool {
    labels.len() >= suffix.len() && &labels[labels.len() - suffix.len()..] == suffix
}

fn is_short_link_host(host: &str) -> bool {
    let l = host_labels(host);
    labels_eq(&l, &["b23", "tv"])
        || labels_eq(&l, &["bili2233", "cn"])
        || labels_eq(&l, &["xhslink", "com"])
        || labels_eq(&l, &["t", "co"])
        || labels_eq(&l, &["fb", "watch"])
        || labels_eq(&l, &["youtu", "be"])
        || labels_eq(&l, &["163cn", "tv"])
        || labels_eq(&l, &["c", "y", "qq", "com"])
        || labels_eq(&l, &["c6", "y", "qq", "com"])
}

/// 根据 URL 域名与路径识别所属平台类型。
pub fn classify_platform(raw_url: &str) -> &'static str {
    let Some((host, path)) = extract_host_and_path(raw_url) else {
        return "web";
    };
    let l = host_labels(&host);
    let path_low = path.to_ascii_lowercase();

    if labels_eq(&l, &["space", "bilibili", "com"]) {
        return "bilibili_profile";
    }
    if labels_end_with(&l, &["bilibili", "com"]) {
        if path_low.starts_with("/space/") || path_low.starts_with("/m/space/") {
            return "bilibili_profile";
        }
        if path_low.contains("/video/")
            || path_low.contains("/bangumi/")
            || path_low.contains("/festival/")
            || extract_bvid(raw_url).is_some()
            || extract_aid(raw_url).is_some()
        {
            return "bilibili_video";
        }
        return "bilibili_video";
    }
    if labels_eq(&l, &["b23", "tv"]) || labels_eq(&l, &["bili2233", "cn"]) {
        return "bilibili_video";
    }

    if labels_end_with(&l, &["xiaohongshu", "com"])
        || labels_end_with(&l, &["xhslink", "com"])
        || labels_end_with(&l, &["rednote", "com"])
    {
        return "xiaohongshu";
    }

    if labels_end_with(&l, &["x", "com"]) || labels_end_with(&l, &["twitter", "com"]) {
        return "x";
    }

    if labels_eq(&l, &["music", "youtube", "com"])
        || labels_end_with(&l, &["music", "163", "com"])
        || labels_eq(&l, &["163cn", "tv"])
        || labels_end_with(&l, &["y", "qq", "com"])
        || labels_eq(&l, &["open", "spotify", "com"])
        || labels_eq(&l, &["music", "apple", "com"])
        || labels_end_with(&l, &["kugou", "com"])
        || labels_end_with(&l, &["kuwo", "cn"])
        || labels_end_with(&l, &["music", "migu", "cn"])
    {
        return "music";
    }

    if labels_end_with(&l, &["youtube", "com"]) || labels_eq(&l, &["youtu", "be"]) {
        return "youtube";
    }
    if labels_end_with(&l, &["twitch", "tv"]) {
        return "twitch";
    }
    if labels_end_with(&l, &["acfun", "cn"]) || labels_end_with(&l, &["acfun", "tv"]) {
        return "acfun";
    }
    if labels_end_with(&l, &["facebook", "com"])
        || labels_eq(&l, &["fb", "watch"])
        || labels_eq(&l, &["fb", "com"])
    {
        return "facebook";
    }
    if labels_eq(&l, &["github", "com"]) || labels_eq(&l, &["www", "github", "com"]) {
        return "github";
    }
    if labels_end_with(&l, &["zhihu", "com"]) {
        return "zhihu";
    }

    "web"
}

/// 将粉丝数格式化为中文习惯（例如 `2679粉丝`、`12.4万粉丝`、`1.2亿粉丝`）。
pub fn format_cn_followers(n: i64) -> String {
    if n < 0 {
        return String::new();
    }
    if n >= 100_000_000 {
        let val = (n as f64) / 100_000_000.0;
        format!("{:.1}亿粉丝", val).replace(".0亿粉丝", "亿粉丝")
    } else if n >= 10_000 {
        let val = (n as f64) / 10_000.0;
        format!("{:.1}万粉丝", val).replace(".0万粉丝", "万粉丝")
    } else {
        format!("{}粉丝", n)
    }
}

fn format_compact_num(n: i64) -> String {
    if n < 0 {
        return "0".to_string();
    }
    if n >= 1_000_000 {
        format!("{:.1}M", (n as f64) / 1_000_000.0).replace(".0M", "M")
    } else if n >= 1_000 {
        format!("{:.1}k", (n as f64) / 1_000.0).replace(".0k", "k")
    } else {
        n.to_string()
    }
}

fn normalize_remote_url(raw: &str, base_url: &str) -> String {
    let s = raw.trim();
    if s.is_empty() {
        return String::new();
    }
    if s.starts_with("http://") || s.starts_with("https://") {
        return s.to_string();
    }
    if s.starts_with("//") {
        return format!("https:{}", s);
    }
    if let Some((host, _)) = extract_host_and_path(base_url) {
        if s.starts_with('/') {
            return https_url_host(&host, s);
        }
        return https_url_host(&host, &format!("/{}", s));
    }
    String::new()
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let cleaned = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = cleaned.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{}…", collected)
    } else {
        collected
    }
}

/// 解码常见 HTML 实体（命名实体与十进制/十六进制数字实体）。
pub fn decode_html_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'&' {
            if let Some(rel_semi) = input[i..].find(';') {
                if rel_semi <= 12 {
                    let entity = &input[i + 1..i + rel_semi];
                    let decoded = match entity {
                        "amp" => Some('&'),
                        "lt" => Some('<'),
                        "gt" => Some('>'),
                        "quot" => Some('"'),
                        "apos" | "#39" | "#x27" => Some('\''),
                        "nbsp" => Some(' '),
                        "mdash" => Some('—'),
                        "ndash" => Some('–'),
                        "hellip" => Some('…'),
                        _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                            u32::from_str_radix(&entity[2..], 16)
                                .ok()
                                .and_then(char::from_u32)
                        }
                        _ if entity.starts_with('#') => entity[1..]
                            .parse::<u32>()
                            .ok()
                            .and_then(char::from_u32),
                        _ => None,
                    };
                    if let Some(ch) = decoded {
                        out.push(ch);
                        i += rel_semi + 1;
                        continue;
                    }
                }
            }
        }
        if let Some(ch) = input[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn strip_html_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    decode_html_entities(&out)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Debug, Default)]
struct HtmlMeta {
    title: String,
    description: String,
    image: String,
    site_name: String,
    author: String,
}

fn extract_attr(tag: &str, attr_name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut search_from = 0;
    while let Some(pos) = lower[search_from..].find(attr_name) {
        let abs = search_from + pos;
        let prev_ok = abs == 0
            || lower.as_bytes()[abs - 1].is_ascii_whitespace()
            || lower.as_bytes()[abs - 1] == b'<';
        let after = abs + attr_name.len();
        if prev_ok && after < tag.len() {
            let rest = tag[after..].trim_start();
            if let Some(after_eq) = rest.strip_prefix('=') {
                let val_part = after_eq.trim_start();
                if let Some(first) = val_part.chars().next() {
                    if first == '"' || first == '\'' {
                        if let Some(end) = val_part[1..].find(first) {
                            return Some(decode_html_entities(&val_part[1..1 + end]));
                        }
                    } else {
                        let end = val_part
                            .find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')
                            .unwrap_or(val_part.len());
                        return Some(decode_html_entities(&val_part[..end]));
                    }
                }
            }
        }
        search_from = abs + attr_name.len();
    }
    None
}

fn extract_html_meta(html: &str) -> HtmlMeta {
    let mut meta = HtmlMeta::default();
    let lower = html.to_ascii_lowercase();

    if let Some(t_start) = lower.find("<title") {
        if let Some(gt) = lower[t_start..].find('>') {
            let content_start = t_start + gt + 1;
            if let Some(t_end) = lower[content_start..].find("</title>") {
                meta.title = decode_html_entities(&html[content_start..content_start + t_end])
                    .trim()
                    .to_string();
            }
        }
    }

    let mut og_title = String::new();
    let mut tw_title = String::new();
    let mut og_desc = String::new();
    let mut tw_desc = String::new();
    let mut std_desc = String::new();
    let mut og_img = String::new();
    let mut tw_img = String::new();

    let mut pos = 0;
    while let Some(rel) = lower[pos..].find("<meta") {
        let start = pos + rel;
        let Some(end_rel) = lower[start..].find('>') else {
            break;
        };
        let tag = &html[start..=start + end_rel];
        pos = start + end_rel + 1;

        let key = extract_attr(tag, "property")
            .or_else(|| extract_attr(tag, "name"))
            .or_else(|| extract_attr(tag, "itemprop"))
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        let Some(content) = extract_attr(tag, "content") else {
            continue;
        };
        let val = content.trim().to_string();
        if val.is_empty() {
            continue;
        }
        match key.as_str() {
            "og:title" => og_title = val,
            "twitter:title" => tw_title = val,
            "og:description" => og_desc = val,
            "twitter:description" => tw_desc = val,
            "description" => {
                if std_desc.is_empty() {
                    std_desc = val;
                }
            }
            "og:image" | "og:image:secure_url" => {
                if og_img.is_empty() {
                    og_img = val;
                }
            }
            "twitter:image" | "twitter:image:src" => {
                if tw_img.is_empty() {
                    tw_img = val;
                }
            }
            "og:site_name" => meta.site_name = val,
            "author" | "article:author" => {
                if meta.author.is_empty() {
                    meta.author = val;
                }
            }
            _ => {}
        }
    }

    if !og_title.is_empty() {
        meta.title = og_title;
    } else if !tw_title.is_empty() {
        meta.title = tw_title;
    }

    if !og_desc.is_empty() {
        meta.description = og_desc;
    } else if !tw_desc.is_empty() {
        meta.description = tw_desc;
    } else if !std_desc.is_empty() {
        meta.description = std_desc;
    }

    if !og_img.is_empty() {
        meta.image = og_img;
    } else if !tw_img.is_empty() {
        meta.image = tw_img;
    }

    meta
}

fn curl_resolve_final_url(raw_url: &str) -> Option<String> {
    if !crate::is_safe_public_url(raw_url) {
        return None;
    }
    let out = crate::core::new_background_command("curl")
        .args([
            "-sSLI",
            "--proto",
            "=http,https",
            "--max-redirs",
            "5",
            "--connect-timeout",
            "4",
            "--max-time",
            "8",
            "-A",
            DESKTOP_UA,
            "-o",
            "/dev/null",
            "-w",
            "%{url_effective}",
            raw_url,
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let effective = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if effective.is_empty() || !crate::is_safe_public_url(&effective) {
        return None;
    }
    Some(effective)
}

fn curl_fetch_text(url: &str, referer: Option<&str>, max_bytes: usize) -> Option<String> {
    if !crate::is_safe_public_url(url) {
        return None;
    }
    let max_size_str = max_bytes.to_string();
    let mut cmd = crate::core::new_background_command("curl");
    cmd.args([
        "-sSL",
        "--compressed",
        "--proto",
        "=http,https",
        "--max-redirs",
        "5",
        "--connect-timeout",
        "5",
        "--max-time",
        "10",
        "--max-filesize",
        &max_size_str,
        "-A",
        DESKTOP_UA,
        "-H",
        "Accept-Language: zh-CN,zh;q=0.9,en;q=0.8",
    ]);
    if let Some(r) = referer {
        cmd.args(["-e", r]);
    }
    cmd.arg(url);
    let out = cmd.output().ok()?;
    if !out.status.success() || out.stdout.is_empty() {
        return None;
    }
    let slice = if out.stdout.len() > max_bytes {
        &out.stdout[..max_bytes]
    } else {
        &out.stdout[..]
    };
    Some(String::from_utf8_lossy(slice).into_owned())
}

fn curl_fetch_json(url: &str, referer: Option<&str>, extra_headers: &[&str]) -> Option<serde_json::Value> {
    if !crate::is_safe_public_url(url) {
        return None;
    }
    let mut cmd = crate::core::new_background_command("curl");
    cmd.args([
        "-sSL",
        "--compressed",
        "--proto",
        "=http,https",
        "--max-redirs",
        "4",
        "--connect-timeout",
        "5",
        "--max-time",
        "9",
        "--max-filesize",
        "2097152",
        "-A",
        DESKTOP_UA,
        "-H",
        "Accept: application/json",
    ]);
    if let Some(r) = referer {
        cmd.args(["-e", r]);
    }
    for h in extra_headers {
        cmd.args(["-H", h]);
    }
    cmd.arg(url);
    let out = cmd.output().ok()?;
    if !out.status.success() || out.stdout.is_empty() {
        return None;
    }
    serde_json::from_slice(&out.stdout).ok()
}

fn cache_remote_image(img_url: &str, referer: Option<&str>) -> String {
    let trimmed = img_url.trim();
    if trimmed.is_empty() || !crate::is_safe_public_url(trimmed) {
        return String::new();
    }
    let dir = preview_img_dir();
    let _ = std::fs::create_dir_all(&dir);
    let key = sha256_hex_16(trimmed);

    for ext in ["jpg", "png", "webp", "gif", "avif"] {
        let p = dir.join(format!("{}.{}", key, ext));
        if std::fs::metadata(&p)
            .map(|m| m.is_file() && m.len() > 64)
            .unwrap_or(false)
        {
            return format!("/api/link_preview/img/{}.{}", key, ext);
        }
    }

    let mut cmd = crate::core::new_background_command("curl");
    cmd.args([
        "-fsSL",
        "--proto",
        "=http,https",
        "--max-redirs",
        "5",
        "--connect-timeout",
        "4",
        "--max-time",
        "10",
        "--max-filesize",
        "8388608",
        "-A",
        DESKTOP_UA,
    ]);
    if let Some(r) = referer {
        cmd.args(["-e", r]);
    }
    cmd.arg(trimmed);
    let Ok(out) = cmd.output() else {
        return String::new();
    };
    if !out.status.success() || out.stdout.is_empty() {
        return String::new();
    }
    let Some(ext) = crate::sniff_image_ext(&out.stdout) else {
        return String::new();
    };
    if ext == "svg" {
        return String::new();
    }
    let final_path = dir.join(format!("{}.{}", key, ext));
    let tmp_path = dir.join(format!("{}.tmp.{}", key, ext));
    if std::fs::write(&tmp_path, &out.stdout).is_ok()
        && std::fs::rename(&tmp_path, &final_path).is_ok()
    {
        return format!("/api/link_preview/img/{}.{}", key, ext);
    }
    let _ = std::fs::remove_file(&tmp_path);
    String::new()
}

fn extract_bvid(url: &str) -> Option<String> {
    let idx = url.find("BV1")?;
    let rest = &url[idx..];
    let bv: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric())
        .collect();
    if bv.len() >= 10 && bv.len() <= 16 {
        Some(bv)
    } else {
        None
    }
}

fn extract_aid(url: &str) -> Option<String> {
    let lower = url.to_ascii_lowercase();
    let idx = lower.find("/av")?;
    let digits: String = url[idx + 3..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if !digits.is_empty() {
        Some(digits)
    } else {
        None
    }
}

fn extract_bili_mid(url: &str) -> Option<String> {
    let (_, path) = extract_host_and_path(url)?;
    for seg in path.split('/').filter(|s| !s.is_empty()) {
        let clean = seg.split('?').next().unwrap_or(seg);
        if !clean.is_empty() && clean.chars().all(|c| c.is_ascii_digit()) {
            return Some(clean.to_string());
        }
    }
    None
}

fn fetch_bilibili_followers(mid: i64) -> Option<i64> {
    if mid <= 0 {
        return None;
    }
    let api_url = https_url_labels(
        &["api", "bilibili", "com"],
        &format!("/x/relation/stat?vmid={}", mid),
    );
    let bili_ref = https_url_labels(&["www", "bilibili", "com"], "/");
    let json = curl_fetch_json(&api_url, Some(&bili_ref), &[])?;
    json.get("data")?.get("follower")?.as_i64()
}

fn parse_bilibili_video(orig_url: &str, final_url: &str) -> LinkPreviewData {
    let bili_ref = https_url_labels(&["www", "bilibili", "com"], "/");
    let mut data = LinkPreviewData {
        url: orig_url.to_string(),
        final_url: final_url.to_string(),
        platform: "bilibili_video".to_string(),
        card_type: "hero_video".to_string(),
        author_badge: "UP主".to_string(),
        site_name: "哔哩哔哩".to_string(),
        domain: join_host(&["bilibili", "com"]),
        ..Default::default()
    };

    let api_url = if let Some(bvid) = extract_bvid(final_url) {
        Some(https_url_labels(
            &["api", "bilibili", "com"],
            &format!("/x/web-interface/view?bvid={}", bvid),
        ))
    } else if let Some(aid) = extract_aid(final_url) {
        Some(https_url_labels(
            &["api", "bilibili", "com"],
            &format!("/x/web-interface/view?aid={}", aid),
        ))
    } else {
        None
    };

    if let Some(endpoint) = api_url {
        if let Some(json) = curl_fetch_json(&endpoint, Some(&bili_ref), &[]) {
            if let Some(v) = json.get("data") {
                data.title = v
                    .get("title")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                data.description = truncate_chars(
                    v.get("desc").and_then(|x| x.as_str()).unwrap_or(""),
                    120,
                );
                let pic = normalize_remote_url(
                    v.get("pic").and_then(|x| x.as_str()).unwrap_or(""),
                    final_url,
                );
                if !pic.is_empty() {
                    data.cover_image = cache_remote_image(&pic, Some(&bili_ref));
                }
                if let Some(owner) = v.get("owner") {
                    data.author_name = owner
                        .get("name")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    let face = normalize_remote_url(
                        owner.get("face").and_then(|x| x.as_str()).unwrap_or(""),
                        final_url,
                    );
                    if !face.is_empty() {
                        data.author_avatar = cache_remote_image(&face, Some(&bili_ref));
                    }
                    if let Some(mid) = owner.get("mid").and_then(|x| x.as_i64()) {
                        if let Some(f) = fetch_bilibili_followers(mid) {
                            data.followers_text = format_cn_followers(f);
                        }
                    }
                }
            }
        }
    }

    if data.title.is_empty() || data.cover_image.is_empty() {
        if let Some(html) = curl_fetch_text(final_url, Some(&bili_ref), 512 * 1024) {
            let meta = extract_html_meta(&html);
            if data.title.is_empty() {
                data.title = meta
                    .title
                    .trim_end_matches("_哔哩哔哩_bilibili")
                    .trim()
                    .to_string();
            }
            if data.description.is_empty() {
                data.description = truncate_chars(&meta.description, 120);
            }
            if data.cover_image.is_empty() && !meta.image.is_empty() {
                let pic = normalize_remote_url(&meta.image, final_url);
                data.cover_image = cache_remote_image(&pic, Some(&bili_ref));
            }
            if data.author_name.is_empty() && !meta.author.is_empty() {
                data.author_name = meta.author;
            }
        }
    }

    if data.title.is_empty() {
        data.title = "哔哩哔哩视频".to_string();
    }
    data
}

fn parse_bilibili_profile(orig_url: &str, final_url: &str) -> LinkPreviewData {
    let bili_ref = https_url_labels(&["space", "bilibili", "com"], "/");
    let mut data = LinkPreviewData {
        url: orig_url.to_string(),
        final_url: final_url.to_string(),
        platform: "bilibili_profile".to_string(),
        card_type: "compact".to_string(),
        site_name: "分享自哔哩哔哩".to_string(),
        domain: join_host(&["space", "bilibili", "com"]),
        ..Default::default()
    };

    if let Some(mid_str) = extract_bili_mid(final_url) {
        let card_url = https_url_labels(
            &["api", "bilibili", "com"],
            &format!("/x/web-interface/card?mid={}", mid_str),
        );
        if let Some(json) = curl_fetch_json(&card_url, Some(&bili_ref), &[]) {
            if let Some(d) = json.get("data") {
                if let Some(card) = d.get("card") {
                    let name = card
                        .get("name")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .trim();
                    if !name.is_empty() {
                        data.author_name = name.to_string();
                        data.title = format!("{}的个人空间", name);
                    }
                    let face = normalize_remote_url(
                        card.get("face").and_then(|x| x.as_str()).unwrap_or(""),
                        final_url,
                    );
                    if !face.is_empty() {
                        data.cover_image = cache_remote_image(&face, Some(&bili_ref));
                        data.author_avatar = data.cover_image.clone();
                    }
                    let fans = card
                        .get("fans")
                        .and_then(|x| x.as_i64())
                        .or_else(|| d.get("follower").and_then(|x| x.as_i64()));
                    if let Some(f) = fans {
                        data.followers_text = format_cn_followers(f);
                    }
                }
            }
        }
        if data.followers_text.is_empty() {
            if let Ok(mid) = mid_str.parse::<i64>() {
                if let Some(f) = fetch_bilibili_followers(mid) {
                    data.followers_text = format_cn_followers(f);
                }
            }
        }
    }

    if data.title.is_empty() {
        if let Some(html) = curl_fetch_text(final_url, Some(&bili_ref), 256 * 1024) {
            let meta = extract_html_meta(&html);
            let clean = meta
                .title
                .trim_end_matches(" - 哔哩哔哩")
                .trim_end_matches("_哔哩哔哩_bilibili")
                .trim()
                .to_string();
            if !clean.is_empty() {
                data.title = clean;
            }
            if data.cover_image.is_empty() && !meta.image.is_empty() {
                let pic = normalize_remote_url(&meta.image, final_url);
                data.cover_image = cache_remote_image(&pic, Some(&bili_ref));
                data.author_avatar = data.cover_image.clone();
            }
        }
    }

    if data.title.is_empty() {
        data.title = "哔哩哔哩个人空间".to_string();
    }
    data.description = if data.followers_text.is_empty() {
        "分享自哔哩哔哩".to_string()
    } else {
        format!("分享自哔哩哔哩 · {}", data.followers_text)
    };
    data
}

fn detect_music_site_label(host: &str) -> &'static str {
    let l = host_labels(host);
    if labels_end_with(&l, &["music", "163", "com"]) || labels_eq(&l, &["163cn", "tv"]) {
        "网易云音乐"
    } else if labels_end_with(&l, &["y", "qq", "com"]) {
        "QQ音乐"
    } else if labels_end_with(&l, &["spotify", "com"]) {
        "Spotify"
    } else if labels_eq(&l, &["music", "apple", "com"]) {
        "Apple Music"
    } else if labels_end_with(&l, &["kugou", "com"]) {
        "酷狗音乐"
    } else if labels_end_with(&l, &["kuwo", "cn"]) {
        "酷我音乐"
    } else if labels_eq(&l, &["music", "youtube", "com"]) {
        "YouTube Music"
    } else if labels_end_with(&l, &["music", "migu", "cn"]) {
        "咪咕音乐"
    } else {
        "音乐分享"
    }
}

fn split_song_and_artist(raw_title: &str) -> (String, String) {
    let cleaned = raw_title
        .trim_end_matches(" - 单曲 - 网易云音乐")
        .trim_end_matches(" - 网易云音乐")
        .trim_end_matches(" - QQ音乐")
        .trim_end_matches(" - QQ音乐-千万正版音乐海量无损曲库新歌热歌天天畅听的高品质音乐平台！")
        .trim_end_matches(" | Spotify")
        .trim_end_matches(" - Apple Music")
        .trim_end_matches(" - YouTube Music")
        .trim();
    for sep in [" - ", " — ", " | ", " by "] {
        if let Some((a, b)) = cleaned.split_once(sep) {
            let song = a.trim();
            let artist = b.trim();
            if !song.is_empty() && !artist.is_empty() {
                return (song.to_string(), artist.to_string());
            }
        }
    }
    (cleaned.to_string(), String::new())
}

fn parse_music(orig_url: &str, final_url: &str) -> LinkPreviewData {
    let host = extract_host_and_path(final_url)
        .map(|(h, _)| h)
        .unwrap_or_default();
    let l = host_labels(&host);
    let label = detect_music_site_label(&host);

    let mut data = LinkPreviewData {
        url: orig_url.to_string(),
        final_url: final_url.to_string(),
        platform: "music".to_string(),
        card_type: "compact".to_string(),
        site_name: label.to_string(),
        domain: host.clone(),
        ..Default::default()
    };

    if labels_eq(&l, &["open", "spotify", "com"]) {
        let oembed = https_url_labels(
            &["open", "spotify", "com"],
            &format!("/oembed?url={}", url_encode_component(final_url)),
        );
        if let Some(json) = curl_fetch_json(&oembed, None, &[]) {
            if let Some(t) = json.get("title").and_then(|x| x.as_str()) {
                data.title = t.trim().to_string();
            }
            if let Some(thumb) = json.get("thumbnail_url").and_then(|x| x.as_str()) {
                data.cover_image = cache_remote_image(thumb, None);
            }
        }
    }

    let fetch_target = if labels_end_with(&l, &["music", "163", "com"]) && final_url.contains("/#/") {
        final_url.replace("/#/", "/")
    } else {
        final_url.to_string()
    };

    if data.title.is_empty() || data.cover_image.is_empty() || data.author_name.is_empty() {
        if let Some(html) = curl_fetch_text(&fetch_target, None, 512 * 1024) {
            let meta = extract_html_meta(&html);
            let (song, artist) = split_song_and_artist(&meta.title);
            if data.title.is_empty() && !song.is_empty() {
                data.title = song;
            }
            if data.author_name.is_empty() {
                if !artist.is_empty() {
                    data.author_name = artist;
                } else if !meta.author.is_empty() {
                    data.author_name = meta.author;
                } else if !meta.description.is_empty() {
                    if let Some(after) = meta.description.strip_prefix("歌手：") {
                        let a = after.split(['。', '，', '.', ',']).next().unwrap_or("").trim();
                        if !a.is_empty() {
                            data.author_name = a.to_string();
                        }
                    } else if let Some((_, after)) = meta.description.split_once("·") {
                        let a = after.split(['·', '|']).next().unwrap_or("").trim();
                        if !a.is_empty() {
                            data.author_name = a.to_string();
                        }
                    }
                }
            }
            if data.cover_image.is_empty() && !meta.image.is_empty() {
                let pic = normalize_remote_url(&meta.image, &fetch_target);
                data.cover_image = cache_remote_image(&pic, None);
            }
        }
    }

    if data.title.is_empty() {
        data.title = label.to_string();
    }
    data.description = if data.author_name.is_empty() {
        label.to_string()
    } else {
        data.author_name.clone()
    };
    if !data.author_name.is_empty() {
        data.extra_meta
            .insert("artist".to_string(), data.author_name.clone());
    }
    data
}

fn parse_xiaohongshu(orig_url: &str, final_url: &str) -> LinkPreviewData {
    let xhs_ref = https_url_labels(&["www", "xiaohongshu", "com"], "/");
    let mut data = LinkPreviewData {
        url: orig_url.to_string(),
        final_url: final_url.to_string(),
        platform: "xiaohongshu".to_string(),
        card_type: "compact".to_string(),
        site_name: "来自小红书".to_string(),
        domain: join_host(&["xiaohongshu", "com"]),
        ..Default::default()
    };

    if let Some(html) = curl_fetch_text(final_url, Some(&xhs_ref), 640 * 1024) {
        let meta = extract_html_meta(&html);
        data.title = meta
            .title
            .trim_end_matches(" - 小红书")
            .trim()
            .to_string();
        data.description = truncate_chars(&meta.description, 120);
        if !meta.image.is_empty() {
            let pic = normalize_remote_url(&meta.image, final_url);
            data.cover_image = cache_remote_image(&pic, Some(&xhs_ref));
        }
    }

    if data.title.is_empty() {
        data.title = "小红书笔记".to_string();
    }
    data
}

fn parse_x_post(orig_url: &str, final_url: &str) -> LinkPreviewData {
    let mut data = LinkPreviewData {
        url: orig_url.to_string(),
        final_url: final_url.to_string(),
        platform: "x".to_string(),
        card_type: "x_post".to_string(),
        site_name: "X".to_string(),
        domain: join_host(&["x", "com"]),
        ..Default::default()
    };

    if let Some((_, path)) = extract_host_and_path(final_url) {
        if let Some(first_seg) = path.split('/').find(|s| !s.is_empty()) {
            let clean = first_seg.split('?').next().unwrap_or(first_seg);
            if !clean.is_empty() && !matches!(clean, "i" | "home" | "explore" | "search" | "intent") {
                data.author_handle = format!("@{}", clean);
            }
        }
    }

    let oembed_url = https_url_labels(
        &["publish", "twitter", "com"],
        &format!("/oembed?omit_script=true&url={}", url_encode_component(final_url)),
    );
    if let Some(json) = curl_fetch_json(&oembed_url, None, &[]) {
        if let Some(name) = json.get("author_name").and_then(|x| x.as_str()) {
            data.author_name = name.trim().to_string();
        }
        if let Some(author_url) = json.get("author_url").and_then(|x| x.as_str()) {
            if let Some(h) = author_url.trim_end_matches('/').rsplit('/').next() {
                if !h.is_empty() {
                    data.author_handle = format!("@{}", h);
                }
            }
        }
        if let Some(embed_html) = json.get("html").and_then(|x| x.as_str()) {
            let low = embed_html.to_ascii_lowercase();
            if let Some(p_start) = low.find("<p") {
                if let Some(gt) = low[p_start..].find('>') {
                    let body_start = p_start + gt + 1;
                    if let Some(p_end) = low[body_start..].find("</p>") {
                        data.description =
                            truncate_chars(&strip_html_tags(&embed_html[body_start..body_start + p_end]), 280);
                    }
                }
            }
        }
    }

    if data.description.is_empty() || data.author_name.is_empty() {
        if let Some(html) = curl_fetch_text(final_url, None, 384 * 1024) {
            let meta = extract_html_meta(&html);
            if data.author_name.is_empty() && !meta.title.is_empty() {
                data.author_name = meta.title.trim_end_matches(" / X").trim().to_string();
            }
            if data.description.is_empty() && !meta.description.is_empty() {
                data.description = truncate_chars(&meta.description, 280);
            }
            if data.cover_image.is_empty() && !meta.image.is_empty() {
                let pic = normalize_remote_url(&meta.image, final_url);
                data.cover_image = cache_remote_image(&pic, None);
            }
        }
    }

    if data.author_name.is_empty() {
        data.author_name = if data.author_handle.is_empty() {
            "X 帖子".to_string()
        } else {
            data.author_handle.trim_start_matches('@').to_string()
        };
    }
    data.title = data.author_name.clone();
    data
}

fn extract_youtube_id(url: &str) -> Option<String> {
    let (host, path) = extract_host_and_path(url)?;
    let l = host_labels(&host);
    if labels_eq(&l, &["youtu", "be"]) {
        let seg = path.trim_start_matches('/').split(['?', '/', '&']).next()?;
        if seg.len() >= 6 && seg.len() <= 16 {
            return Some(seg.to_string());
        }
    }
    if let Some((_, query)) = path.split_once('?') {
        for pair in query.split('&') {
            if let Some(v) = pair.strip_prefix("v=") {
                let id = v.split('&').next().unwrap_or(v);
                if id.len() >= 6 && id.len() <= 16 {
                    return Some(id.to_string());
                }
            }
        }
    }
    for prefix in ["/shorts/", "/embed/", "/live/"] {
        if let Some(idx) = path.find(prefix) {
            let id = path[idx + prefix.len()..]
                .split(['?', '/', '&'])
                .next()
                .unwrap_or("");
            if id.len() >= 6 && id.len() <= 16 {
                return Some(id.to_string());
            }
        }
    }
    None
}

fn parse_youtube(orig_url: &str, final_url: &str) -> LinkPreviewData {
    let mut data = LinkPreviewData {
        url: orig_url.to_string(),
        final_url: final_url.to_string(),
        platform: "youtube".to_string(),
        card_type: "hero_video".to_string(),
        author_badge: "YouTube".to_string(),
        site_name: "YouTube".to_string(),
        domain: join_host(&["youtube", "com"]),
        ..Default::default()
    };

    let oembed = https_url_labels(
        &["www", "youtube", "com"],
        &format!("/oembed?format=json&url={}", url_encode_component(final_url)),
    );
    if let Some(json) = curl_fetch_json(&oembed, None, &[]) {
        if let Some(t) = json.get("title").and_then(|x| x.as_str()) {
            data.title = t.trim().to_string();
        }
        if let Some(a) = json.get("author_name").and_then(|x| x.as_str()) {
            data.author_name = a.trim().to_string();
        }
        if let Some(thumb) = json.get("thumbnail_url").and_then(|x| x.as_str()) {
            data.cover_image = cache_remote_image(thumb, None);
        }
    }

    if data.cover_image.is_empty() {
        if let Some(vid) = extract_youtube_id(final_url) {
            let thumb = https_url_labels(&["i", "ytimg", "com"], &format!("/vi/{}/hqdefault.jpg", vid));
            data.cover_image = cache_remote_image(&thumb, None);
        }
    }
    if data.title.is_empty() {
        if let Some(html) = curl_fetch_text(final_url, None, 384 * 1024) {
            let meta = extract_html_meta(&html);
            data.title = meta.title.trim_end_matches(" - YouTube").trim().to_string();
            if data.cover_image.is_empty() && !meta.image.is_empty() {
                data.cover_image = cache_remote_image(&normalize_remote_url(&meta.image, final_url), None);
            }
        }
    }
    if data.title.is_empty() {
        data.title = "YouTube 视频".to_string();
    }
    data
}

fn parse_hero_video_og(
    orig_url: &str,
    final_url: &str,
    platform: &str,
    site_name: &str,
    badge: &str,
    domain: String,
) -> LinkPreviewData {
    let mut data = LinkPreviewData {
        url: orig_url.to_string(),
        final_url: final_url.to_string(),
        platform: platform.to_string(),
        card_type: "hero_video".to_string(),
        author_badge: badge.to_string(),
        site_name: site_name.to_string(),
        domain,
        ..Default::default()
    };

    if let Some(html) = curl_fetch_text(final_url, None, 512 * 1024) {
        let meta = extract_html_meta(&html);
        data.title = meta
            .title
            .trim_end_matches(" - Twitch")
            .trim_end_matches(" - AcFun弹幕视频网")
            .trim()
            .to_string();
        data.description = truncate_chars(&meta.description, 120);
        if !meta.author.is_empty() {
            data.author_name = meta.author;
        }
        if !meta.image.is_empty() {
            let pic = normalize_remote_url(&meta.image, final_url);
            data.cover_image = cache_remote_image(&pic, Some(final_url));
        }
    }
    if data.author_name.is_empty() && platform == "twitch" {
        if let Some((_, path)) = extract_host_and_path(final_url) {
            if let Some(ch) = path.split('/').find(|s| !s.is_empty()) {
                let clean = ch.split('?').next().unwrap_or(ch);
                if !clean.is_empty() && clean != "videos" {
                    data.author_name = clean.to_string();
                }
            }
        }
    }
    if data.title.is_empty() {
        data.title = site_name.to_string();
    }
    data
}

fn parse_compact_social_og(
    orig_url: &str,
    final_url: &str,
    platform: &str,
    site_name: &str,
    domain: String,
) -> LinkPreviewData {
    let mut data = LinkPreviewData {
        url: orig_url.to_string(),
        final_url: final_url.to_string(),
        platform: platform.to_string(),
        card_type: "compact".to_string(),
        site_name: site_name.to_string(),
        domain,
        ..Default::default()
    };

    if let Some(html) = curl_fetch_text(final_url, None, 512 * 1024) {
        let meta = extract_html_meta(&html);
        data.title = meta
            .title
            .trim_end_matches(" - 知乎")
            .trim_end_matches(" | Facebook")
            .trim()
            .to_string();
        data.description = truncate_chars(&meta.description, 120);
        if !meta.image.is_empty() {
            let pic = normalize_remote_url(&meta.image, final_url);
            data.cover_image = cache_remote_image(&pic, Some(final_url));
        }
    }
    if data.title.is_empty() {
        data.title = site_name.to_string();
    }
    data
}

fn parse_github(orig_url: &str, final_url: &str) -> LinkPreviewData {
    let mut data = LinkPreviewData {
        url: orig_url.to_string(),
        final_url: final_url.to_string(),
        platform: "github".to_string(),
        card_type: "github".to_string(),
        site_name: "GitHub".to_string(),
        domain: join_host(&["github", "com"]),
        ..Default::default()
    };

    let segs: Vec<String> = extract_host_and_path(final_url)
        .map(|(_, path)| {
            path.split('?')
                .next()
                .unwrap_or("")
                .split('/')
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .collect()
        })
        .unwrap_or_default();

    let gh_headers = ["X-GitHub-Api-Version: 2022-11-28"];
    if segs.len() >= 2
        && !matches!(
            segs[0].as_str(),
            "features" | "topics" | "explore" | "settings" | "orgs" | "sponsors" | "marketplace"
        )
    {
        let api_url = https_url_labels(
            &["api", "github", "com"],
            &format!("/repos/{}/{}", segs[0], segs[1]),
        );
        if let Some(json) = curl_fetch_json(&api_url, None, &gh_headers) {
            if let Some(full) = json.get("full_name").and_then(|x| x.as_str()) {
                data.title = full.to_string();
                data.description = truncate_chars(
                    json.get("description").and_then(|x| x.as_str()).unwrap_or(""),
                    140,
                );
                if let Some(owner) = json.get("owner") {
                    data.author_name = owner
                        .get("login")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string();
                    if let Some(av) = owner.get("avatar_url").and_then(|x| x.as_str()) {
                        data.author_avatar = cache_remote_image(av, None);
                    }
                }
                if let Some(lang) = json.get("language").and_then(|x| x.as_str()) {
                    if !lang.is_empty() {
                        data.extra_meta.insert("language".to_string(), lang.to_string());
                    }
                }
                if let Some(stars) = json.get("stargazers_count").and_then(|x| x.as_i64()) {
                    data.extra_meta.insert("stars".to_string(), format_compact_num(stars));
                }
                if let Some(forks) = json.get("forks_count").and_then(|x| x.as_i64()) {
                    data.extra_meta.insert("forks".to_string(), format_compact_num(forks));
                }
            }
        }
    } else if segs.len() == 1 {
        let api_url = https_url_labels(&["api", "github", "com"], &format!("/users/{}", segs[0]));
        if let Some(json) = curl_fetch_json(&api_url, None, &gh_headers) {
            if let Some(login) = json.get("login").and_then(|x| x.as_str()) {
                let name = json.get("name").and_then(|x| x.as_str()).unwrap_or(login);
                data.title = name.to_string();
                data.author_name = login.to_string();
                data.author_handle = format!("@{}", login);
                data.description = truncate_chars(
                    json.get("bio").and_then(|x| x.as_str()).unwrap_or(""),
                    140,
                );
                if let Some(av) = json.get("avatar_url").and_then(|x| x.as_str()) {
                    data.author_avatar = cache_remote_image(av, None);
                }
                if let Some(followers) = json.get("followers").and_then(|x| x.as_i64()) {
                    data.followers_text = format_cn_followers(followers);
                }
            }
        }
    }

    if data.title.is_empty() {
        if let Some(html) = curl_fetch_text(final_url, None, 384 * 1024) {
            let meta = extract_html_meta(&html);
            data.title = meta.title.trim_end_matches(" · GitHub").trim().to_string();
            data.description = truncate_chars(&meta.description, 140);
            if !meta.image.is_empty() {
                data.cover_image = cache_remote_image(&normalize_remote_url(&meta.image, final_url), None);
            }
        }
    }
    if data.title.is_empty() {
        data.title = if segs.len() >= 2 {
            format!("{}/{}", segs[0], segs[1])
        } else {
            "GitHub".to_string()
        };
    }
    data
}

fn find_headless_browser() -> Option<String> {
    let candidates = [
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        "/Applications/Chromium.app/Contents/MacOS/Chromium",
        "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
        "/usr/bin/google-chrome",
        "/usr/bin/chromium",
        "/usr/bin/chromium-browser",
        "google-chrome",
        "chromium",
        "chromium-browser",
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
    ];
    for c in candidates {
        if c.contains('/') || c.contains('\\') {
            if std::path::Path::new(c).exists() {
                return Some(c.to_string());
            }
        } else if crate::core::new_background_command(c)
            .arg("--version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
        {
            return Some(c.to_string());
        }
    }
    None
}

/// 将无头浏览器抓取的整页 PNG 快照裁切为 1.9:1 比例（`760×400` JPEG），保留页面顶部主视觉区域。
pub fn crop_snapshot_bytes(raw_png: &[u8]) -> Option<Vec<u8>> {
    let img = image::load_from_memory(raw_png).ok()?;
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 {
        return None;
    }
    let target_ratio = SNAPSHOT_TARGET_W as f64 / SNAPSHOT_TARGET_H as f64;
    let cur_ratio = w as f64 / h as f64;
    let (crop_x, crop_y, crop_w, crop_h) = if cur_ratio > target_ratio {
        let cw = ((h as f64) * target_ratio).round() as u32;
        let cw = cw.clamp(1, w);
        ((w - cw) / 2, 0, cw, h)
    } else {
        let ch = ((w as f64) / target_ratio).round() as u32;
        let ch = ch.clamp(1, h);
        (0, 0, w, ch)
    };
    let cropped = img.crop_imm(crop_x, crop_y, crop_w, crop_h);
    let resized = cropped.resize_exact(
        SNAPSHOT_TARGET_W,
        SNAPSHOT_TARGET_H,
        image::imageops::FilterType::Lanczos3,
    );
    let rgb = resized.to_rgb8();
    let mut out = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 82);
    enc.encode_image(&rgb).ok()?;
    Some(out)
}

fn capture_webpage_snapshot(target_url: &str) -> String {
    if !crate::is_safe_public_url(target_url) {
        return String::new();
    }
    let dir = preview_img_dir();
    let _ = std::fs::create_dir_all(&dir);
    let key = format!("snap_{}", sha256_hex_16(target_url));
    let final_path = dir.join(format!("{}.jpg", key));
    if std::fs::metadata(&final_path)
        .map(|m| m.is_file() && m.len() > 256)
        .unwrap_or(false)
    {
        return format!("/api/link_preview/img/{}.jpg", key);
    }

    let Some(browser) = find_headless_browser() else {
        return String::new();
    };

    let tmp_png = std::env::temp_dir().join(format!("sanctuary_snap_{}.png", key));
    let _ = std::fs::remove_file(&tmp_png);
    let screenshot_arg = format!("--screenshot={}", tmp_png.to_string_lossy());

    let status = crate::core::new_background_command(&browser)
        .args([
            "--headless=new",
            "--disable-gpu",
            "--no-sandbox",
            "--disable-dev-shm-usage",
            "--hide-scrollbars",
            "--mute-audio",
            "--window-size=1280,800",
            "--virtual-time-budget=6000",
            &screenshot_arg,
            target_url,
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();

    let result = if status.map(|s| s.success()).unwrap_or(false) {
        if let Ok(raw_png) = std::fs::read(&tmp_png) {
            if let Some(cropped_jpg) = crop_snapshot_bytes(&raw_png) {
                let tmp_jpg = dir.join(format!("{}.tmp.jpg", key));
                if std::fs::write(&tmp_jpg, &cropped_jpg).is_ok()
                    && std::fs::rename(&tmp_jpg, &final_path).is_ok()
                {
                    format!("/api/link_preview/img/{}.jpg", key)
                } else {
                    let _ = std::fs::remove_file(&tmp_jpg);
                    String::new()
                }
            } else {
                String::new()
            }
        } else {
            String::new()
        }
    } else {
        String::new()
    };

    let _ = std::fs::remove_file(&tmp_png);
    result
}

async fn parse_web_snapshot(orig_url: &str, final_url: &str) -> LinkPreviewData {
    let domain = extract_host_and_path(final_url)
        .map(|(h, _)| h)
        .unwrap_or_default();
    let mut data = LinkPreviewData {
        url: orig_url.to_string(),
        final_url: final_url.to_string(),
        platform: "web".to_string(),
        card_type: "web_snapshot".to_string(),
        site_name: domain.clone(),
        domain: domain.clone(),
        ..Default::default()
    };

    let final_owned = final_url.to_string();
    let html_meta = tokio::task::spawn_blocking(move || {
        curl_fetch_text(&final_owned, None, 512 * 1024).map(|html| extract_html_meta(&html))
    })
    .await
    .ok()
    .flatten();

    let mut fallback_og_img = String::new();
    if let Some(meta) = html_meta {
        data.title = truncate_chars(&meta.title, 100);
        data.description = truncate_chars(&meta.description, 150);
        if !meta.site_name.is_empty() {
            data.site_name = meta.site_name;
        }
        if !meta.image.is_empty() {
            fallback_og_img = normalize_remote_url(&meta.image, final_url);
        }
    }

    if let Ok(_snap_permit) = snapshot_semaphore().acquire().await {
        let snap_url = final_url.to_string();
        let snap_img = tokio::task::spawn_blocking(move || capture_webpage_snapshot(&snap_url))
            .await
            .unwrap_or_default();
        if !snap_img.is_empty() {
            data.cover_image = snap_img;
            data.extra_meta.insert("snapshot".to_string(), "1".to_string());
        }
    }

    if data.cover_image.is_empty() && !fallback_og_img.is_empty() {
        let ref_url = final_url.to_string();
        let cached = tokio::task::spawn_blocking(move || {
            cache_remote_image(&fallback_og_img, Some(&ref_url))
        })
        .await
        .unwrap_or_default();
        if !cached.is_empty() {
            data.cover_image = cached;
        }
    }

    if data.title.is_empty() {
        data.title = data.domain.clone();
    }
    data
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
    crate::serve_static_file_with_cache(
        file_path,
        &headers,
        "public, max-age=31536000, immutable",
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_classify_platforms() {
        assert_eq!(
            classify_platform(&https_url_labels(&["www", "bilibili", "com"], "/video/BV1xx411c7mD")),
            "bilibili_video"
        );
        assert_eq!(
            classify_platform(&https_url_labels(&["space", "bilibili", "com"], "/123456")),
            "bilibili_profile"
        );
        assert_eq!(
            classify_platform(&https_url_labels(&["music", "163", "com"], "/#/song?id=12345")),
            "music"
        );
        assert_eq!(
            classify_platform(&https_url_labels(&["y", "qq", "com"], "/n/ryqq/songDetail/001")),
            "music"
        );
        assert_eq!(
            classify_platform(&https_url_labels(&["open", "spotify", "com"], "/track/abc")),
            "music"
        );
        assert_eq!(
            classify_platform(&https_url_labels(&["www", "xiaohongshu", "com"], "/explore/12345")),
            "xiaohongshu"
        );
        assert_eq!(
            classify_platform(&https_url_labels(&["x", "com"], "/rustlang/status/12345")),
            "x"
        );
        assert_eq!(
            classify_platform(&https_url_labels(&["www", "youtube", "com"], "/watch?v=dQw4w9WgXcQ")),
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
}
