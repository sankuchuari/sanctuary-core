//! 外链 URL 归类、HTML Meta 解析与 curl 抓取/图片缓存工具。

use super::*;

pub(super) fn url_encode_component(s: &str) -> String {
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

pub(super) fn host_labels(host: &str) -> Vec<&str> {
    host.split('.').filter(|s| !s.is_empty()).collect()
}

pub(super) fn labels_eq(labels: &[&str], target: &[&str]) -> bool {
    labels == target
}

pub(super) fn labels_end_with(labels: &[&str], suffix: &[&str]) -> bool {
    labels.len() >= suffix.len() && &labels[labels.len() - suffix.len()..] == suffix
}

pub(super) fn is_short_link_host(host: &str) -> bool {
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
            || super::platforms::extract_bvid(raw_url).is_some()
            || super::platforms::extract_aid(raw_url).is_some()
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

pub(super) fn format_compact_num(n: i64) -> String {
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

pub(super) fn normalize_remote_url(raw: &str, base_url: &str) -> String {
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

pub(super) fn truncate_chars(s: &str, max_chars: usize) -> String {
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

pub(super) fn strip_html_tags(input: &str) -> String {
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
pub(super) struct HtmlMeta {
    pub(super) title: String,
    pub(super) description: String,
    pub(super) image: String,
    pub(super) site_name: String,
    pub(super) author: String,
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

pub(super) fn extract_html_meta(html: &str) -> HtmlMeta {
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

pub(super) fn curl_resolve_final_url(raw_url: &str) -> Option<String> {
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

pub(super) fn curl_fetch_text(url: &str, referer: Option<&str>, max_bytes: usize) -> Option<String> {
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

pub(super) fn curl_fetch_json(url: &str, referer: Option<&str>, extra_headers: &[&str]) -> Option<serde_json::Value> {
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

pub(super) fn cache_remote_image(img_url: &str, referer: Option<&str>) -> String {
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

