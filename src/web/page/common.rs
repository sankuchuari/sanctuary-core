//! 公共页面渲染工具函数：HTML 转义、UTC+8 时间格式化、媒体/外链图片 URL 处理、会话鉴权与社交图标映射。

#[allow(unused_imports)]
use super::{cards::*, markdown::*, shell::*, shell_css_asset, shell_js_asset};
#[allow(unused_imports)]
use crate::{AppState, config::load_zone_setting, content_db, db, live::LiveSession};
#[allow(unused_imports)]
use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, header},
    response::{Html, IntoResponse, Redirect, Response},
};

pub(super) fn format_photo_ts(ts: i64) -> String {
    format_utc8_ts(ts)
}

pub(super) fn qzone_star_svg() -> &'static str {
    r#"<svg class="qzone-svg" viewBox="0 0 24 24" width="13" height="13" fill="currentColor" aria-hidden="true"><path d="M12 2.4l2.74 5.98 6.53.75-4.86 4.46 1.3 6.45L12 16.82l-5.71 3.22 1.3-6.45L2.73 9.13l6.53-.75L12 2.4z"/></svg>"#
}

pub(super) fn qzone_source_badge_html() -> String {
    format!(
        r#"<span class="x-source-badge qzone-source-badge" title="同步自 QQ空间">来自QQ空间{}</span>"#,
        qzone_star_svg()
    )
}

pub(super) fn is_video_url(url: &str) -> bool {
    let lower = url.to_lowercase();
    lower.ends_with(".mp4")
        || lower.ends_with(".webm")
        || lower.ends_with(".mov")
        || lower.ends_with(".m4v")
        || lower.ends_with(".mkv")
}

pub(super) fn video_poster_url(url: &str) -> Option<String> {
    let clean = url
        .split('#')
        .next()
        .unwrap_or(url)
        .split('?')
        .next()
        .unwrap_or(url)
        .trim();
    if !clean.starts_with("/zone_source/") {
        return None;
    }
    let mut enc = String::with_capacity(clean.len() + 16);
    for b in clean.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                enc.push(b as char)
            }
            _ => enc.push_str(&format!("%{:02X}", b)),
        }
    }
    Some(format!("/api/video_poster?src={}&v=2", enc))
}

pub(super) fn escape_html(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub(super) fn render_text_with_qzone_em(raw: &str) -> String {
    let normalized = crate::sync::qzone_sync::normalize_urls_in_text(raw);
    let escaped = escape_html(&normalized);
    if !escaped.contains("[em]") {
        return escaped;
    }
    let mut out = String::with_capacity(escaped.len());
    let mut rest = escaped.as_str();
    while let Some(start) = rest.find("[em]") {
        out.push_str(&rest[..start]);
        let after_open = &rest[start + 4..];
        if let Some(end) = after_open.find("[/em]") {
            let code = &after_open[..end];
            if !code.is_empty()
                && code.len() <= 16
                && code.chars().all(|c| c.is_ascii_alphanumeric())
            {
                let em_remote = format!("https://qzonestyle.gtimg.cn/qzone/em/{code}.gif");
                let em_src = ext_img_proxy_url(&em_remote);
                out.push_str(&format!(
                    r#"<img class="qz-emoji" src="{em_src}" alt="" aria-hidden="true" width="22" height="22" loading="lazy" decoding="async" style="width:1.35em;height:1.35em;vertical-align:-0.25em;display:inline-block;margin:0 1px;" onerror="this.remove()">"#
                ));
            } else {
                out.push_str("[em]");
                out.push_str(code);
                out.push_str("[/em]");
            }
            rest = &after_open[end + 5..];
        } else {
            out.push_str(&rest[start..]);
            rest = "";
        }
    }
    out.push_str(rest);
    out
}

/// 将字符串安全嵌入 `<script type="application/json">` 中，避免 `</script>` 闭合注入
pub(super) fn safe_json_script_tag(raw: &str) -> String {
    let json = serde_json::to_string(raw)
        .unwrap_or_else(|_| "\"\"".into())
        .replace("</", "<\\/");
    format!(
        r#"<script type="application/json" class="md-json-source">{}</script>"#,
        json
    )
}

#[allow(dead_code)]
pub(super) async fn is_logged_in(state: &AppState, headers: &HeaderMap) -> bool {
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    db::get_user_by_cookie(&state.pool, cookie).await.is_some()
}

pub(crate) async fn is_owner_logged_in(state: &AppState, headers: &HeaderMap) -> bool {
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    matches!(
        db::get_user_by_cookie(&state.pool, cookie).await,
        Some(u) if crate::config::is_owner_username(&u.username)
    )
}

pub(super) fn owner_avatar_thumb_url(filename: &str) -> String {
    let mut enc = String::with_capacity(filename.len() + 16);
    for b in filename.trim().bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                enc.push(b as char)
            }
            _ => enc.push_str(&format!("%{:02X}", b)),
        }
    }
    format!("/api/thumb?src=%2Fowner_source%2F{}&w=168", enc)
}

pub(super) fn url_encode_component(raw: &str) -> String {
    let mut enc = String::with_capacity(raw.len() + 16);
    for b in raw.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                enc.push(b as char)
            }
            _ => enc.push_str(&format!("%{:02X}", b)),
        }
    }
    enc
}

pub(super) fn ext_img_proxy_url(url: &str) -> String {
    let trimmed = url.trim();
    if crate::is_allowed_ext_img_url(trimmed) {
        return format!("/api/ext_img?url={}", url_encode_component(trimmed));
    }
    escape_html(trimmed)
}

pub(super) fn feed_image_full_url(url: &str) -> String {
    let trimmed = url.trim();
    if crate::is_allowed_ext_img_url(trimmed) {
        return format!("/api/ext_img?url={}", url_encode_component(trimmed));
    }
    escape_html(trimmed)
}

pub(super) fn feed_image_thumb_url(url: &str) -> String {
    let trimmed = url.trim();
    if crate::is_allowed_ext_img_url(trimmed) {
        let lower = trimmed.to_ascii_lowercase();
        let path_part = lower.split('?').next().unwrap_or(&lower);
        if path_part.ends_with(".gif") || path_part.ends_with(".svg") {
            return format!("/api/ext_img?url={}", url_encode_component(trimmed));
        }
        return format!("/api/thumb?src={}&v=3", url_encode_component(trimmed));
    }
    if !trimmed.starts_with("/zone_source/") {
        return escape_html(trimmed);
    }
    let lower = trimmed.to_lowercase();
    let is_thumbable = lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".png")
        || lower.ends_with(".webp")
        || lower.ends_with(".heic")
        || lower.ends_with(".heif")
        || lower.ends_with(".avif");
    if !is_thumbable {
        return escape_html(trimmed);
    }
    let clean = trimmed
        .split('#')
        .next()
        .unwrap_or(trimmed)
        .split('?')
        .next()
        .unwrap_or(trimmed)
        .trim();
    format!("/api/thumb?src={}&v=3", url_encode_component(clean))
}

pub(super) fn strip_tco_links(text: &str) -> String {
    let mut out = Vec::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let mut rebuilt = String::with_capacity(line.len());
        let mut removed_any = false;
        let mut idx = 0;
        while idx < line.len() {
            let rest = &line[idx..];
            let ch = rest.chars().next().unwrap();
            if ch.is_whitespace() {
                rebuilt.push(ch);
                idx += ch.len_utf8();
                continue;
            }
            let tok_end = rest.find(|c: char| c.is_whitespace()).unwrap_or(rest.len());
            let token = &rest[..tok_end];
            let lower = token.to_ascii_lowercase();
            if lower.starts_with("https://t.co/") || lower.starts_with("http://t.co/") {
                removed_any = true;
            } else {
                rebuilt.push_str(token);
            }
            idx += tok_end;
        }
        if removed_any {
            out.push(
                rebuilt
                    .trim_end_matches(|c: char| c == ' ' || c == '\t')
                    .to_string(),
            );
        } else {
            out.push(rebuilt);
        }
    }
    out.join("\n")
        .trim_matches(|c: char| c == '\n' || c == '\r')
        .to_string()
}

pub(super) fn external_link_svg() -> &'static str {
    r#"<svg class="origin-ext-svg" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M7 17 17 7"/><path d="M8 7h9v9"/></svg>"#
}

pub(super) fn heat_flame_svg() -> &'static str {
    r#"<svg class="ui-inline-svg heat-flame-svg" width="14" height="14" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M13.5 2.2c.4 2.5-.9 4.5-2.3 5.9-.5.5-1.1 1-1.6 1.6-.4-.7-.6-1.5-.5-2.4-1.8 1.5-3.1 3.9-3.1 6.4 0 3.7 2.8 6.5 6.4 6.5 3.6 0 6.6-2.8 6.6-6.7 0-3.9-2.2-8.4-5.5-11.3zm-1.1 15.5c-1.5 0-2.6-1.1-2.6-2.7 0-1.1.6-2.1 1.6-2.9.2 1.1.9 1.7 1.7 2.1.7.4 1.3 1 1.3 1.9 0 1-.8 1.6-2 1.6z"/></svg>"#
}

pub(super) fn refresh_svg() -> &'static str {
    r#"<svg class="ui-inline-svg" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M21 12a9 9 0 1 1-2.64-6.36"/><path d="M21 3v6h-6"/></svg>"#
}

pub(super) fn edit_pencil_svg() -> &'static str {
    r#"<svg class="ui-inline-svg" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 20h9"/><path d="M16.5 3.5a2.12 2.12 0 1 1 3 3L7 19l-4 1 1-4Z"/></svg>"#
}

pub(super) fn x_origin_btn_html(source: &str, external_id: &str, x_handle: Option<&str>) -> String {
    let ext = external_id.trim();
    if source != "x" || ext.is_empty() {
        return String::new();
    }
    let host = ["x", "com"].join(".");
    let user_seg = x_handle
        .map(|s| s.trim().trim_start_matches('@'))
        .filter(|s| !s.is_empty())
        .unwrap_or("i/web");
    let url = format!("https://{}/{}/status/{}", host, user_seg, ext);
    format!(
        r#"<a href="{}" target="_blank" rel="noopener noreferrer" class="x-origin-btn" title="打开 X 原文">查看𝕏原文 {}</a>"#,
        escape_html(&url),
        external_link_svg()
    )
}

pub(super) fn moment_source_badge_html(source: &str) -> String {
    match source {
        "x" => r#"<span class="x-source-badge" title="同步自 X">来自<span class="x-glyph">𝕏</span></span>"#.to_string(),
        "qzone" => qzone_source_badge_html(),
        _ => String::new(),
    }
}

pub(super) fn qzone_origin_btn_html(source: &str, external_id: &str) -> String {
    let ext = external_id.trim();
    if source != "qzone" || ext.is_empty() {
        return String::new();
    }
    let qq = crate::config::qq_number();
    if qq.is_empty() {
        return String::new();
    }
    let host = ["user", "qzone", "qq", "com"].join(".");
    let url = format!("https://{}/{}/mood/{}", host, qq, ext);
    format!(
        r#"<a href="{}" target="_blank" rel="noopener noreferrer" class="x-origin-btn" title="打开 QQ空间 原文">查看QQ空间原文 {}</a>"#,
        escape_html(&url),
        external_link_svg()
    )
}

pub(super) fn format_utc8_ts(ts: i64) -> String {
    if ts <= 0 {
        return String::new();
    }
    let s = ts + 8 * 3600;
    let days = s.div_euclid(86400);
    let rem = s.rem_euclid(86400);
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;

    // Howard Hinnant civil_from_days 算法（无外部依赖）
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{:04}/{:02}/{:02}-{:02}:{:02}", y, m, d, hh, mm)
}

pub(super) fn utc8_year_month(ts: i64) -> (i64, u64) {
    if ts <= 0 {
        return (1970, 1);
    }
    let s = ts + 8 * 3600;
    let days = s.div_euclid(86400);
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m)
}

pub(super) fn utc8_ym_end_ts(ym: &str) -> Option<i64> {
    let parts: Vec<&str> = ym.split('-').collect();
    if parts.len() != 2 {
        return None;
    }
    let year: i32 = parts[0].parse().ok()?;
    let month: u32 = parts[1].parse().ok()?;
    if !(1..=12).contains(&month) {
        return None;
    }
    let (next_y, next_m) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    let naive = chrono::NaiveDate::from_ymd_opt(next_y, next_m, 1)?.and_hms_opt(0, 0, 0)?;
    // UTC+8 -> UTC
    Some(naive.and_utc().timestamp() - 8 * 3600)
}

/// 返回 (年, 月, 日)（UTC+8）
pub(super) fn utc8_ymd(ts: i64) -> (i64, u64, u64) {
    let s = ts.max(0) + 8 * 3600;
    let days = s.div_euclid(86400);
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d)
}

pub(super) fn format_cn_full_date(ts: i64) -> String {
    let (y, m, d) = utc8_ymd(ts);
    format!("{}年{}月{}日", y, m, d)
}

pub(super) fn format_cn_short_ym(ts: i64) -> String {
    let (y, m, d) = utc8_ymd(ts);
    format!("{:02}.{:02}.{:02}", y.rem_euclid(100), m, d)
}

pub(super) fn format_iso8601_utc8(ts: i64) -> String {
    let s = ts.max(0) + 8 * 3600;
    let rem = s.rem_euclid(86400);
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
    let ss = rem % 60;
    let (y, m, d) = utc8_ymd(ts);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}+08:00",
        y, m, d, hh, mm, ss
    )
}

#[allow(dead_code)]
pub(super) fn calc_reading_stats(markdown_body: &str) -> (usize, usize) {
    let words = markdown_body.chars().filter(|c| !c.is_whitespace()).count();
    let minutes = (words / 350).max(1);
    (words, minutes)
}

pub(super) fn social_icon_svg_or_m3(raw_url: &str) -> String {
    let u = raw_url.trim().to_lowercase();
    if u.starts_with("mailto:") {
        return r#"<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="20" height="16" x="2" y="4" rx="2"/><path d="m22 7-8.97 5.7a1.94 1.94 0 0 1-2.06 0L2 7"/></svg>"#.to_string();
    }
    let host = u
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(&u)
        .split('/')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("");
    let parts: Vec<&str> = host.split('.').collect();
    let has = |k: &str| parts.iter().any(|&p| p == k);

    if has("github") {
        return r#"<svg width="15" height="15" viewBox="0 0 24 24" fill="currentColor"><path d="M12 .3a12 12 0 0 0-3.8 23.4c.6.1.8-.3.8-.6v-2.2c-3.3.7-4-1.6-4-1.6-.6-1.4-1.4-1.8-1.4-1.8-1-.7.1-.7.1-.7 1.2.1 1.8 1.2 1.8 1.2 1 1.8 2.8 1.3 3.5 1 .1-.8.4-1.3.8-1.6-2.7-.3-5.5-1.3-5.5-5.9 0-1.3.5-2.4 1.2-3.2-.1-.3-.5-1.5.1-3.2 0 0 1-.3 3.3 1.2a11.5 11.5 0 0 1 6 0c2.3-1.5 3.3-1.2 3.3-1.2.6 1.7.2 2.9.1 3.2.8.8 1.2 1.9 1.2 3.2 0 4.6-2.8 5.6-5.5 5.9.4.4.8 1.1.8 2.2v3.3c0 .3.2.7.8.6A12 12 0 0 0 12 .3"/></svg>"#.to_string();
    }
    if has("x") || has("twitter") {
        return r#"<svg width="14" height="14" viewBox="0 0 24 24" fill="currentColor"><path d="M18.244 2.25h3.308l-7.227 8.26 8.502 11.24H16.17l-5.214-6.817L4.99 21.75H1.68l7.73-8.835L1.254 2.25H8.08l4.713 6.231zm-1.161 17.52h1.833L7.084 4.126H5.117z"/></svg>"#.to_string();
    }
    if has("bilibili") || host == "b23.tv" {
        return r#"<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="6" width="18" height="14" rx="4"/><path d="M8 3l3 3"/><path d="M16 3l-3 3"/><path d="M9 12v2"/><path d="M15 12v2"/></svg>"#.to_string();
    }
    if has("youtube") || host == "youtu.be" {
        return r#"<svg width="15" height="15" viewBox="0 0 24 24" fill="currentColor"><path d="M23.5 6.2a3 3 0 0 0-2.1-2.1C19.5 3.5 12 3.5 12 3.5s-7.5 0-9.4.6A3 3 0 0 0 .5 6.2 31.2 31.2 0 0 0 0 12a31.2 31.2 0 0 0 .5 5.8 3 3 0 0 0 2.1 2.1c1.9.6 9.4.6 9.4.6s7.5 0 9.4-.6a3 3 0 0 0 2.1-2.1A31.2 31.2 0 0 0 24 12a31.2 31.2 0 0 0-.5-5.8ZM9.6 15.6V8.4l6.3 3.6-6.3 3.6Z"/></svg>"#.to_string();
    }
    if has("weibo") {
        return r#"<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><ellipse cx="11" cy="14" rx="7" ry="5"/><path d="M15 6c2.5 0 4.5 2 4.5 4.5"/><path d="M15 3c4.1 0 7.5 3.4 7.5 7.5"/><circle cx="10" cy="14.5" r="1.5" fill="currentColor"/></svg>"#.to_string();
    }
    if has("zhihu") {
        return r#"<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 5h6v14H4z"/><path d="M13 5h7v14h-7z"/><path d="M7 10h2"/><path d="M16 12h2"/></svg>"#.to_string();
    }
    if has("instagram") {
        return r#"<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="20" height="20" x="2" y="2" rx="5" ry="5"/><path d="M16 11.37A4 4 0 1 1 12.63 8 4 4 0 0 1 16 11.37z"/><line x1="17.5" x2="17.51" y1="6.5" y2="6.5"/></svg>"#.to_string();
    }
    if host == "t.me" || has("telegram") {
        return r#"<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m22 2-7 20-4-9-9-4Z"/><path d="M22 2 11 13"/></svg>"#.to_string();
    }
    if host == "wa.me" || has("whatsapp") {
        return r#"<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 11.5a8.38 8.38 0 0 1-.9 3.8 8.5 8.5 0 0 1-7.6 4.7 8.38 8.38 0 0 1-3.8-.9L3 21l1.9-5.7a8.38 8.38 0 0 1-.9-3.8 8.5 8.5 0 0 1 4.7-7.6 8.38 8.38 0 0 1 3.8-.9h.5a8.48 8.48 0 0 1 8 8v.5Z"/><path d="M9.5 9.2c.2-.4.5-.5.8-.5.2 0 .4 0 .6.4l.7 1.6c.1.3 0 .5-.1.7l-.5.6c-.1.1-.2.3-.1.5.3.6.9 1.4 1.8 1.9.2.1.4.1.5 0l.7-.5c.2-.1.4-.2.7-.1l1.5.7c.3.2.4.4.4.6 0 .4-.2.9-.7 1.2-.5.3-1.2.4-2.1.1-1.3-.4-2.8-1.4-4-3-.9-1.2-1.2-2.2-1.1-3.1.1-.4.3-.8.6-1.1Z"/></svg>"#.to_string();
    }
    if has("discord") {
        return r#"<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M8 10h.01"/><path d="M16 10h.01"/><path d="M6.5 6.5c3-1.5 8-1.5 11 0 1.5 3 2 6.5 1.5 10-2 1.5-4 2-4 2l-1-1.5c-1.3.3-2.7.3-4 0L9 18.5s-2-.5-4-2c-.5-3.5 0-7 1.5-10Z"/></svg>"#.to_string();
    }
    if has("steampowered") || has("steamcommunity") {
        return r#"<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><circle cx="15" cy="9" r="2.5"/><path d="m7.5 14.5 5.5-3.5"/></svg>"#.to_string();
    }
    if has("music") && has("163") {
        return r#"<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 18V5l12-2v13"/><circle cx="6" cy="18" r="3"/><circle cx="18" cy="16" r="3"/></svg>"#.to_string();
    }
    if has("qq") {
        return r#"<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3a6 6 0 0 0-6 6c0 2.5-1.5 5-1.5 7 0 1.5 1.5 2 3 1.5.5 1.5 2.5 2.5 4.5 2.5s4-1 4.5-2.5c1.5.5 3 0 3-1.5 0-2-1.5-4.5-1.5-7a6 6 0 0 0-6-6Z"/></svg>"#.to_string();
    }
    if has("xiaohongshu") {
        return r#"<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 19.5v-15A2.5 2.5 0 0 1 6.5 2H20v20H6.5a2.5 2.5 0 0 1 0-5H20"/></svg>"#.to_string();
    }

    if raw_url.trim().starts_with("http") {
        let mut encoded = String::new();
        for b in raw_url.trim().as_bytes() {
            match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                    encoded.push(*b as char)
                }
                _ => encoded.push_str(&format!("%{:02X}", b)),
            }
        }
        let icon_api = format!("/api/social_icon?url={}", encoded);
        return format!(
            r#"<span class="social-m3-mask" style="-webkit-mask-image:url('{0}');mask-image:url('{0}');"><img src="{0}" alt="" width="1" height="1" loading="lazy" decoding="async" aria-hidden="true" style="width:0;height:0;opacity:0;position:absolute;" onerror="this.parentElement.remove()"></span>"#,
            icon_api
        );
    }
    String::new()
}
