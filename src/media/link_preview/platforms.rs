//! 各主流平台（Bilibili / 音乐 / 小红书 / X / YouTube / GitHub 等）富媒体卡片解析器。

use super::html_net::*;
use super::*;

pub(super) fn extract_bvid(url: &str) -> Option<String> {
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

pub(super) fn extract_aid(url: &str) -> Option<String> {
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

pub(super) fn parse_bilibili_video(orig_url: &str, final_url: &str) -> LinkPreviewData {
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
                data.description =
                    truncate_chars(v.get("desc").and_then(|x| x.as_str()).unwrap_or(""), 120);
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

pub(super) fn parse_bilibili_profile(orig_url: &str, final_url: &str) -> LinkPreviewData {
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

pub(super) fn parse_music(orig_url: &str, final_url: &str) -> LinkPreviewData {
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

    let fetch_target = if labels_end_with(&l, &["music", "163", "com"]) && final_url.contains("/#/")
    {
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
                        let a = after
                            .split(['。', '，', '.', ','])
                            .next()
                            .unwrap_or("")
                            .trim();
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

pub(super) fn parse_xiaohongshu(orig_url: &str, final_url: &str) -> LinkPreviewData {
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
        data.title = meta.title.trim_end_matches(" - 小红书").trim().to_string();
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

pub(super) fn parse_x_post(orig_url: &str, final_url: &str) -> LinkPreviewData {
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
            if !clean.is_empty() && !matches!(clean, "i" | "home" | "explore" | "search" | "intent")
            {
                data.author_handle = format!("@{}", clean);
            }
        }
    }

    let oembed_url = https_url_labels(
        &["publish", "twitter", "com"],
        &format!(
            "/oembed?omit_script=true&url={}",
            url_encode_component(final_url)
        ),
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
                        data.description = truncate_chars(
                            &strip_html_tags(&embed_html[body_start..body_start + p_end]),
                            280,
                        );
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

pub(super) fn parse_youtube(orig_url: &str, final_url: &str) -> LinkPreviewData {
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
        &format!(
            "/oembed?format=json&url={}",
            url_encode_component(final_url)
        ),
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
            let thumb = https_url_labels(
                &["i", "ytimg", "com"],
                &format!("/vi/{}/hqdefault.jpg", vid),
            );
            data.cover_image = cache_remote_image(&thumb, None);
        }
    }
    if data.title.is_empty() {
        if let Some(html) = curl_fetch_text(final_url, None, 384 * 1024) {
            let meta = extract_html_meta(&html);
            data.title = meta.title.trim_end_matches(" - YouTube").trim().to_string();
            if data.cover_image.is_empty() && !meta.image.is_empty() {
                data.cover_image =
                    cache_remote_image(&normalize_remote_url(&meta.image, final_url), None);
            }
        }
    }
    if data.title.is_empty() {
        data.title = "YouTube 视频".to_string();
    }
    data
}

pub(super) fn parse_hero_video_og(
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

pub(super) fn parse_compact_social_og(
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

pub(super) fn parse_github(orig_url: &str, final_url: &str) -> LinkPreviewData {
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
                    json.get("description")
                        .and_then(|x| x.as_str())
                        .unwrap_or(""),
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
                        data.extra_meta
                            .insert("language".to_string(), lang.to_string());
                    }
                }
                if let Some(stars) = json.get("stargazers_count").and_then(|x| x.as_i64()) {
                    data.extra_meta
                        .insert("stars".to_string(), format_compact_num(stars));
                }
                if let Some(forks) = json.get("forks_count").and_then(|x| x.as_i64()) {
                    data.extra_meta
                        .insert("forks".to_string(), format_compact_num(forks));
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
                data.description =
                    truncate_chars(json.get("bio").and_then(|x| x.as_str()).unwrap_or(""), 140);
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
                data.cover_image =
                    cache_remote_image(&normalize_remote_url(&meta.image, final_url), None);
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
