//! # X（Twitter）推文同步模块（可选）
//!
//! 支持通过 X API v2 或自定义 RSS 源增量拉取博主公开推文与引用推文（含媒体本地化缓存），
//! 并自动清理 `t.co` 短链同时完整保留推文中的多行排版与前导空格。

macro_rules! println {
    ($($arg:tt)*) => { $crate::logger::info(format!($($arg)*)) };
}
macro_rules! eprintln {
    ($($arg:tt)*) => { $crate::logger::error(format!($($arg)*)) };
}

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::{Json, extract::State, http::StatusCode, response::IntoResponse};
use serde_json::Value;
use sqlx::SqlitePool;

use crate::AppState;
use crate::config::load_zone_setting;
use crate::content_db::{self, QuotedTweet};

const MAX_QUOTE_DEPTH: usize = 3;

static X_USER_ID_CACHE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
static X_API_DEPLETED_UNTIL: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();

fn api_base() -> String {
    format!("https://{}", ["api", "x", "com"].join("."))
}

fn syndication_base() -> String {
    format!("https://{}", ["syndication", "twitter", "com"].join("."))
}

fn is_api_in_cooldown() -> bool {
    if let Ok(guard) = X_API_DEPLETED_UNTIL.get_or_init(|| Mutex::new(None)).lock() {
        if let Some(until) = *guard {
            return Instant::now() < until;
        }
    }
    false
}

fn mark_api_depleted_cooldown(hours: u64) {
    if let Ok(mut guard) = X_API_DEPLETED_UNTIL.get_or_init(|| Mutex::new(None)).lock() {
        *guard = Some(Instant::now() + Duration::from_secs(hours * 3600));
    }
}

fn cached_user_id(username: &str) -> Option<String> {
    let key = username.to_lowercase();
    X_USER_ID_CACHE
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .ok()?
        .get(&key)
        .cloned()
}

fn store_user_id(username: &str, user_id: &str) {
    let key = username.to_lowercase();
    if let Ok(mut map) = X_USER_ID_CACHE
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
    {
        map.insert(key, user_id.to_string());
    }
}

#[derive(Debug)]
struct FetchedTweet {
    id: String,
    text: String,
    media_urls: Vec<String>,
    created_at: i64,
    quoted_json: String,
}

fn strip_tco_links(text: &str) -> String {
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

fn tweet_id_num(id: &str) -> u128 {
    id.trim().parse::<u128>().unwrap_or(0)
}

fn apply_since_and_limit(
    mut tweets: Vec<FetchedTweet>,
    since_id: Option<&str>,
    since_ts: Option<i64>,
    max_results: usize,
) -> Vec<FetchedTweet> {
    if let Some(min_ts) = since_ts {
        tweets.retain(|t| t.created_at >= min_ts);
    }
    if let Some(sid) = since_id.map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(sid_num) = sid.parse::<u128>() {
            tweets.retain(|t| {
                let tid = tweet_id_num(&t.id);
                tid == 0 || tid > sid_num
            });
        } else {
            tweets.retain(|t| t.id != sid);
        }
    }

    // 先按时间/ID 从新到旧排序，若设置了上限（> 0）则保留最新的 N 条
    tweets.sort_by(|a, b| {
        b.created_at
            .cmp(&a.created_at)
            .then_with(|| tweet_id_num(&b.id).cmp(&tweet_id_num(&a.id)))
    });
    if max_results > 0 && tweets.len() > max_results {
        tweets.truncate(max_results);
    }
    // 入库时按从旧到新顺序写入，保证时间线顺序正确
    tweets.sort_by(|a, b| {
        a.created_at
            .cmp(&b.created_at)
            .then_with(|| tweet_id_num(&a.id).cmp(&tweet_id_num(&b.id)))
    });
    tweets
}

fn curl_x_json(url: &str, bearer: &str) -> Result<Value, String> {
    let auth = format!("Authorization: Bearer {}", bearer);
    let out = crate::core::new_background_command("curl")
        .args([
            "-sS",
            "--max-time",
            "10",
            "-H",
            &auth,
            "-H",
            "User-Agent: SanctuaryCore/1.0",
            url,
        ])
        .output()
        .map_err(|e| format!("请求 X API 失败: {}", e))?;

    if !out.status.success() {
        return Err(format!(
            "X API 网络请求失败: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let val: Value =
        serde_json::from_slice(&out.stdout).map_err(|_| "X API 响应 JSON 解析失败".to_string())?;
    if let Some(detail) = val
        .get("detail")
        .or_else(|| val.get("title"))
        .and_then(|v| v.as_str())
    {
        if val.get("data").is_none() {
            if let Some(first_err) = val.pointer("/errors/0/message").and_then(|v| v.as_str()) {
                return Err(format!("X API 返回错误: {} ({})", detail, first_err));
            }
            return Err(format!("X API 返回错误: {}", detail));
        }
    }
    if let Some(err_msg) = val
        .pointer("/errors/0/message")
        .or_else(|| val.pointer("/errors/0/detail"))
        .and_then(|v| v.as_str())
    {
        if val.get("data").is_none() {
            return Err(format!("X API 错误: {}", err_msg));
        }
    }
    Ok(val)
}

fn resolve_x_user_id(username: &str, bearer: &str) -> Result<String, String> {
    if let Some(id) = cached_user_id(username) {
        return Ok(id);
    }
    let url = format!("{}/2/users/by/username/{}", api_base(), username);
    let val = curl_x_json(&url, bearer)?;
    let uid = val
        .pointer("/data/id")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("未找到 X 用户 @{} 的 ID", username))?;
    store_user_id(username, &uid);
    Ok(uid)
}

fn api_tweet_query_params() -> &'static str {
    "tweet.fields=created_at,attachments,referenced_tweets,author_id&expansions=attachments.media_keys,referenced_tweets.id,referenced_tweets.id.author_id&media.fields=url,preview_image_url,type&user.fields=name,username,profile_image_url"
}

fn collect_media_map(val: &Value) -> HashMap<String, String> {
    let mut media_map: HashMap<String, String> = HashMap::new();
    if let Some(media_arr) = val.pointer("/includes/media").and_then(|v| v.as_array()) {
        for m in media_arr {
            let key = m
                .get("media_key")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if key.is_empty() {
                continue;
            }
            let img_url = m
                .get("url")
                .or_else(|| m.get("preview_image_url"))
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| s.starts_with("http://") || s.starts_with("https://"));
            if let Some(u) = img_url {
                media_map.insert(key.to_string(), u);
            }
        }
    }
    media_map
}

fn collect_user_map(val: &Value) -> HashMap<String, (String, String, String)> {
    let mut user_map: HashMap<String, (String, String, String)> = HashMap::new();
    if let Some(users_arr) = val.pointer("/includes/users").and_then(|v| v.as_array()) {
        for u in users_arr {
            let uid = u.get("id").and_then(|v| v.as_str()).unwrap_or("").trim();
            if uid.is_empty() {
                continue;
            }
            let name = u
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let username = u
                .get("username")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let avatar = u
                .get("profile_image_url")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            user_map.insert(uid.to_string(), (name, username, avatar));
        }
    }
    user_map
}

fn collect_included_tweets_map(val: &Value) -> HashMap<String, Value> {
    let mut map: HashMap<String, Value> = HashMap::new();
    if let Some(arr) = val.pointer("/includes/tweets").and_then(|v| v.as_array()) {
        for t in arr {
            if let Some(id) = t.get("id").and_then(|v| v.as_str()).map(str::trim) {
                if !id.is_empty() {
                    map.insert(id.to_string(), t.clone());
                }
            }
        }
    }
    map
}

fn find_quoted_ref_id(item: &Value) -> Option<String> {
    item.get("referenced_tweets")?
        .as_array()?
        .iter()
        .find(|r| r.get("type").and_then(|v| v.as_str()) == Some("quoted"))
        .and_then(|r| r.get("id").and_then(|v| v.as_str()))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn parse_official_created_at(item: &Value) -> i64 {
    item.get("created_at")
        .and_then(|v| v.as_str())
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.timestamp())
        .unwrap_or_else(|| chrono::Utc::now().timestamp())
}

fn parse_official_media_urls(item: &Value, media_map: &HashMap<String, String>) -> Vec<String> {
    let mut media_urls = Vec::new();
    if let Some(keys) = item
        .pointer("/attachments/media_keys")
        .and_then(|v| v.as_array())
    {
        for k in keys {
            if let Some(ks) = k.as_str() {
                if let Some(u) = media_map.get(ks) {
                    media_urls.push(u.clone());
                }
            }
        }
    }
    media_urls
}

fn fetch_single_tweet_by_id(tweet_id: &str, bearer: &str) -> Result<Value, String> {
    let url = format!(
        "{}/2/tweets/{}?{}",
        api_base(),
        tweet_id,
        api_tweet_query_params()
    );
    curl_x_json(&url, bearer)
}

fn build_quoted_tweet_from_api(
    quoted_id: &str,
    bearer: &str,
    tweets_map: &HashMap<String, Value>,
    users_map: &HashMap<String, (String, String, String)>,
    media_map: &HashMap<String, String>,
    depth: usize,
) -> Option<QuotedTweet> {
    if depth == 0 || quoted_id.trim().is_empty() {
        return None;
    }

    if let Some(item) = tweets_map.get(quoted_id) {
        let author_id = item.get("author_id").and_then(|v| v.as_str()).unwrap_or("");
        let (author_name, author_username, author_avatar) =
            users_map.get(author_id).cloned().unwrap_or_default();
        let raw_text = item.get("text").and_then(|v| v.as_str()).unwrap_or("");
        let text = strip_tco_links(raw_text);
        let media_urls = parse_official_media_urls(item, media_map);
        let created_at = parse_official_created_at(item);

        let nested = if depth > 1 {
            find_quoted_ref_id(item).and_then(|nested_id| {
                if nested_id == quoted_id {
                    return None;
                }
                build_quoted_tweet_from_api(
                    &nested_id,
                    bearer,
                    tweets_map,
                    users_map,
                    media_map,
                    depth - 1,
                )
                .map(Box::new)
            })
        } else {
            None
        };

        return Some(QuotedTweet {
            id: quoted_id.to_string(),
            author_name,
            author_username,
            author_avatar,
            text,
            media_urls,
            created_at,
            url: String::new(),
            quoted: nested,
        });
    }

    // X API v2 仅展开一层 referenced_tweets；多层嵌套引用时补一次单条查询
    if is_api_in_cooldown() {
        return None;
    }
    let single_val = match fetch_single_tweet_by_id(quoted_id, bearer) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("[X Sync] 获取引用推文 {} 失败: {}", quoted_id, e);
            return None;
        }
    };
    let data = single_val.get("data")?;
    let sub_media = collect_media_map(&single_val);
    let sub_users = collect_user_map(&single_val);
    let sub_tweets = collect_included_tweets_map(&single_val);

    let author_id = data.get("author_id").and_then(|v| v.as_str()).unwrap_or("");
    let (author_name, author_username, author_avatar) =
        sub_users.get(author_id).cloned().unwrap_or_default();
    let raw_text = data.get("text").and_then(|v| v.as_str()).unwrap_or("");
    let text = strip_tco_links(raw_text);
    let media_urls = parse_official_media_urls(data, &sub_media);
    let created_at = parse_official_created_at(data);

    let nested = if depth > 1 {
        find_quoted_ref_id(data).and_then(|nested_id| {
            if nested_id == quoted_id {
                return None;
            }
            build_quoted_tweet_from_api(
                &nested_id,
                bearer,
                &sub_tweets,
                &sub_users,
                &sub_media,
                depth - 1,
            )
            .map(Box::new)
        })
    } else {
        None
    };

    Some(QuotedTweet {
        id: quoted_id.to_string(),
        author_name,
        author_username,
        author_avatar,
        text,
        media_urls,
        created_at,
        url: String::new(),
        quoted: nested,
    })
}

fn serialize_quoted_opt(quoted: Option<QuotedTweet>) -> String {
    match quoted {
        Some(q) => serde_json::to_string(&q).unwrap_or_else(|_| "none".to_string()),
        None => "none".to_string(),
    }
}

fn parse_official_api_page(val: &Value, bearer: &str) -> Vec<FetchedTweet> {
    let media_map = collect_media_map(val);
    let users_map = collect_user_map(val);
    let tweets_map = collect_included_tweets_map(val);

    let mut tweets = Vec::new();
    if let Some(arr) = val.get("data").and_then(|v| v.as_array()) {
        for item in arr {
            let id = item
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let text = item
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim_matches(|c| c == '\n' || c == '\r')
                .to_string();
            if id.is_empty() || text.trim().is_empty() {
                continue;
            }
            let created_at = parse_official_created_at(item);
            let media_urls = parse_official_media_urls(item, &media_map);
            let quoted_opt = find_quoted_ref_id(item).and_then(|qid| {
                build_quoted_tweet_from_api(
                    &qid,
                    bearer,
                    &tweets_map,
                    &users_map,
                    &media_map,
                    MAX_QUOTE_DEPTH,
                )
            });

            tweets.push(FetchedTweet {
                id,
                text,
                media_urls,
                created_at,
                quoted_json: serialize_quoted_opt(quoted_opt),
            });
        }
    }
    tweets
}

fn fetch_tweets_via_official_api(
    username: &str,
    bearer: &str,
    since_id: Option<&str>,
    since_ts: Option<i64>,
    max_results: usize,
) -> Result<Vec<FetchedTweet>, String> {
    let user_id = resolve_x_user_id(username, bearer)?;
    // X API v2 的 max_results 参数要求在 5..=100 之间
    let page_size = if max_results == 0 {
        100
    } else {
        max_results.clamp(5, 100)
    };

    let mut all_tweets = Vec::new();
    let mut pagination_token: Option<String> = None;

    loop {
        let mut url = format!(
            "{}/2/users/{}/tweets?max_results={}&exclude=retweets,replies&{}",
            api_base(),
            user_id,
            page_size,
            api_tweet_query_params()
        );
        if let Some(sid) = since_id.map(str::trim).filter(|s| !s.is_empty()) {
            url.push_str(&format!("&since_id={}", sid));
        }
        if let Some(min_ts) = since_ts {
            // X API v2 要求 start_time 必须晚于 2010-11-06T00:00:00Z (1289001600)
            // 默认配置 19800101 早于该下限时直接省略 start_time 参数，避免返回 400 Invalid Request
            if min_ts > 1_289_001_600 {
                if let Some(dt) = chrono::DateTime::from_timestamp(min_ts, 0) {
                    url.push_str(&format!("&start_time={}", dt.format("%Y-%m-%dT%H:%M:%SZ")));
                }
            }
        }
        if let Some(tok) = pagination_token.as_deref() {
            url.push_str(&format!("&pagination_token={}", tok));
        }

        let val = curl_x_json(&url, bearer)?;
        let page_tweets = parse_official_api_page(&val, bearer);
        all_tweets.extend(page_tweets);

        if max_results > 0 && all_tweets.len() >= max_results {
            break;
        }
        let next_token = val
            .pointer("/meta/next_token")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        match next_token {
            Some(tok) if max_results == 0 || all_tweets.len() < max_results => {
                pagination_token = Some(tok);
            }
            _ => break,
        }
    }

    Ok(apply_since_and_limit(
        all_tweets,
        since_id,
        since_ts,
        max_results,
    ))
}

fn parse_syndication_quoted(qt: &Value, depth: usize) -> Option<QuotedTweet> {
    if depth == 0 {
        return None;
    }
    let id = qt
        .get("id_str")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let raw_text = qt
        .get("full_text")
        .or_else(|| qt.get("text"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let text = strip_tco_links(raw_text);
    if id.is_empty() && text.is_empty() {
        return None;
    }
    let author_name = qt
        .pointer("/user/name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let author_username = qt
        .pointer("/user/screen_name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let author_avatar = qt
        .pointer("/user/profile_image_url_https")
        .or_else(|| qt.pointer("/user/profile_image_url"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let created_at = qt
        .get("created_at")
        .and_then(|v| v.as_str())
        .and_then(|s| chrono::DateTime::parse_from_str(s, "%a %b %d %H:%M:%S %z %Y").ok())
        .map(|dt| dt.timestamp())
        .unwrap_or(0);

    let mut media_urls = Vec::new();
    if let Some(medias) = qt
        .pointer("/extended_entities/media")
        .or_else(|| qt.pointer("/entities/media"))
        .or_else(|| qt.get("mediaDetails"))
        .and_then(|v| v.as_array())
    {
        for m in medias {
            if let Some(u) = m
                .get("media_url_https")
                .or_else(|| m.get("media_url"))
                .and_then(|v| v.as_str())
            {
                let trimmed = u.trim();
                if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
                    media_urls.push(trimmed.to_string());
                }
            }
        }
    }

    let nested = if depth > 1 {
        qt.get("quoted_tweet")
            .and_then(|inner| parse_syndication_quoted(inner, depth - 1))
            .map(Box::new)
    } else {
        None
    };

    Some(QuotedTweet {
        id,
        author_name,
        author_username,
        author_avatar,
        text,
        media_urls,
        created_at,
        url: String::new(),
        quoted: nested,
    })
}

fn fetch_tweets_via_syndication(
    username: &str,
    since_id: Option<&str>,
    since_ts: Option<i64>,
    max_results: usize,
) -> Result<Vec<FetchedTweet>, String> {
    let url = format!(
        "{}/srv/timeline-profile/screen-name/{}",
        syndication_base(),
        username
    );
    let out = crate::core::new_background_command("curl")
        .args([
            "-fsSL",
            "--max-time",
            "12",
            "-A",
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36",
            &url,
        ])
        .output()
        .map_err(|e| format!("Syndication 请求失败: {}", e))?;

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if stderr.contains("429") {
            return Err("Syndication 免费接口触发限流（HTTP 429），已暂缓重试，请稍后再试或检查 X API Token / RSS 源配置".to_string());
        }
        return Err(format!("Syndication 接口不可用: {}", stderr));
    }
    let html = String::from_utf8_lossy(&out.stdout);
    let marker = r#"<script id="__NEXT_DATA__" type="application/json">"#;
    let start = html
        .find(marker)
        .ok_or_else(|| "Syndication 页面未包含 __NEXT_DATA__ 数据".to_string())?
        + marker.len();
    let end = html[start..]
        .find("</script>")
        .ok_or_else(|| "Syndication __NEXT_DATA__ 标签未闭合".to_string())?
        + start;
    let val: Value = serde_json::from_str(&html[start..end])
        .map_err(|_| "Syndication JSON 解析失败".to_string())?;

    let mut tweets = Vec::new();
    let Some(entries) = val
        .pointer("/props/pageProps/timeline/entries")
        .and_then(|v| v.as_array())
    else {
        return Ok(tweets);
    };

    for entry in entries {
        if entry.get("type").and_then(|v| v.as_str()) != Some("tweet") {
            continue;
        }
        let Some(t) = entry.pointer("/content/tweet") else {
            continue;
        };
        if t.get("retweeted_status").is_some() {
            continue;
        }
        let id = t
            .get("id_str")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let text = t
            .get("full_text")
            .or_else(|| t.get("text"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim_matches(|c| c == '\n' || c == '\r')
            .to_string();
        if id.is_empty() || text.trim().is_empty() {
            continue;
        }
        let created_at = t
            .get("created_at")
            .and_then(|v| v.as_str())
            .and_then(|s| chrono::DateTime::parse_from_str(s, "%a %b %d %H:%M:%S %z %Y").ok())
            .map(|dt| dt.timestamp())
            .unwrap_or_else(|| chrono::Utc::now().timestamp());

        let mut media_urls = Vec::new();
        if let Some(medias) = t
            .pointer("/extended_entities/media")
            .and_then(|v| v.as_array())
        {
            for m in medias {
                if let Some(u) = m
                    .get("media_url_https")
                    .or_else(|| m.get("media_url"))
                    .and_then(|v| v.as_str())
                {
                    let trimmed = u.trim();
                    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
                        media_urls.push(trimmed.to_string());
                    }
                }
            }
        }

        let quoted_opt = t
            .get("quoted_tweet")
            .and_then(|qt| parse_syndication_quoted(qt, MAX_QUOTE_DEPTH));

        tweets.push(FetchedTweet {
            id,
            text,
            media_urls,
            created_at,
            quoted_json: serialize_quoted_opt(quoted_opt),
        });
    }
    Ok(apply_since_and_limit(
        tweets,
        since_id,
        since_ts,
        max_results,
    ))
}

fn extract_xml_tag(block: &str, tag: &str) -> Option<String> {
    let open = format!("<{}", tag);
    let close = format!("</{}>", tag);
    let start_pos = block.find(&open)?;
    let after_open = block[start_pos..].find('>')? + start_pos + 1;
    let end_pos = block[after_open..].find(&close)? + after_open;
    let mut inner = block[after_open..end_pos].trim().to_string();
    if inner.starts_with("<![CDATA[") && inner.ends_with("]]>") {
        inner = inner[9..inner.len() - 3].to_string();
    }
    Some(inner)
}

fn unescape_xml_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
}

fn strip_html_and_collect_imgs(html: &str) -> (String, Vec<String>) {
    let mut imgs = Vec::new();
    let lower = html.to_lowercase();
    let mut search_from = 0usize;
    while let Some(rel) = lower[search_from..].find("<img") {
        let abs = search_from + rel;
        let Some(tag_end_rel) = lower[abs..].find('>') else {
            break;
        };
        let tag = &html[abs..abs + tag_end_rel + 1];
        if let Some(src_pos) = tag.to_lowercase().find("src=\"") {
            let val_start = src_pos + 5;
            if let Some(val_end_rel) = tag[val_start..].find('"') {
                let u = tag[val_start..val_start + val_end_rel].trim();
                if u.starts_with("http://") || u.starts_with("https://") {
                    imgs.push(u.to_string());
                }
            }
        }
        search_from = abs + tag_end_rel + 1;
    }

    let mut plain = String::with_capacity(html.len());
    let mut in_tag = false;
    let mut tag_buf = String::new();
    for ch in html.chars() {
        if ch == '<' {
            in_tag = true;
            tag_buf.clear();
        } else if ch == '>' && in_tag {
            in_tag = false;
            let tl = tag_buf.trim().to_lowercase();
            if tl == "br" || tl == "br/" || tl == "br /" || tl == "/p" || tl == "/div" {
                plain.push('\n');
            }
        } else if in_tag {
            tag_buf.push(ch);
        } else {
            plain.push(ch);
        }
    }
    let cleaned = unescape_xml_entities(&plain).trim().to_string();
    (cleaned, imgs)
}

fn fetch_tweets_via_rss(
    rss_url: &str,
    since_id: Option<&str>,
    since_ts: Option<i64>,
    max_results: usize,
) -> Result<Vec<FetchedTweet>, String> {
    let out = crate::core::new_background_command("curl")
        .args([
            "-fsSL",
            "--max-time",
            "12",
            "-A",
            "SanctuaryCore/1.0",
            rss_url,
        ])
        .output()
        .map_err(|e| format!("RSS 请求失败: {}", e))?;

    if !out.status.success() {
        return Err(format!(
            "RSS 源请求失败: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let xml = String::from_utf8_lossy(&out.stdout);
    let mut tweets = Vec::new();
    let mut cursor = 0usize;
    while let Some(rel_start) = xml[cursor..].find("<item") {
        let abs_start = cursor + rel_start;
        let Some(rel_end) = xml[abs_start..].find("</item>") else {
            break;
        };
        let block = &xml[abs_start..abs_start + rel_end + 7];
        cursor = abs_start + rel_end + 7;

        let link = extract_xml_tag(block, "link").unwrap_or_default();
        let guid = extract_xml_tag(block, "guid").unwrap_or_else(|| link.clone());
        let id = guid
            .rsplit('/')
            .next()
            .unwrap_or(&guid)
            .split('#')
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        if id.is_empty() {
            continue;
        }
        let desc = extract_xml_tag(block, "description").unwrap_or_default();
        let title = extract_xml_tag(block, "title").unwrap_or_default();
        let (mut text, media_urls) = strip_html_and_collect_imgs(&desc);
        if text.is_empty() {
            text = unescape_xml_entities(&title).trim().to_string();
        }
        if text.is_empty() {
            continue;
        }
        let created_at = extract_xml_tag(block, "pubDate")
            .and_then(|s| chrono::DateTime::parse_from_rfc2822(&s).ok())
            .map(|dt| dt.timestamp())
            .unwrap_or_else(|| chrono::Utc::now().timestamp());

        tweets.push(FetchedTweet {
            id,
            text,
            media_urls,
            created_at,
            quoted_json: "none".to_string(),
        });
    }
    Ok(apply_since_and_limit(
        tweets,
        since_id,
        since_ts,
        max_results,
    ))
}

/// 为历史已同步但尚未检测引用推文的 X 说说补拉引用数据（每条最多检测一次）
async fn backfill_missing_quoted_tweets(pool: &SqlitePool) {
    let Some(bearer) = crate::config::x_bearer_token() else {
        return;
    };
    if is_api_in_cooldown() {
        return;
    }
    let missing = content_db::list_x_moments_missing_quote(pool).await;
    if missing.is_empty() {
        return;
    }

    let results = tokio::task::spawn_blocking(move || {
        let mut updates = Vec::new();
        for (moment_id, ext_id) in missing {
            if is_api_in_cooldown() {
                break;
            }
            match fetch_single_tweet_by_id(&ext_id, &bearer) {
                Ok(val) => {
                    let Some(data) = val.get("data") else {
                        updates.push((moment_id, "none".to_string()));
                        continue;
                    };
                    let media_map = collect_media_map(&val);
                    let users_map = collect_user_map(&val);
                    let tweets_map = collect_included_tweets_map(&val);
                    let quoted_opt = find_quoted_ref_id(data).and_then(|qid| {
                        build_quoted_tweet_from_api(
                            &qid,
                            &bearer,
                            &tweets_map,
                            &users_map,
                            &media_map,
                            MAX_QUOTE_DEPTH,
                        )
                    });
                    updates.push((moment_id, serialize_quoted_opt(quoted_opt)));
                }
                Err(e) => {
                    let lower = e.to_lowercase();
                    if lower.contains("credits depleted")
                        || lower.contains("payment")
                        || lower.contains("402")
                    {
                        mark_api_depleted_cooldown(1);
                        eprintln!("[X Sync] 补拉引用推文时额度耗尽: {}", e);
                        break;
                    }
                    eprintln!("[X Sync] 补拉推文 {} 引用信息失败: {}", ext_id, e);
                }
            }
        }
        updates
    })
    .await
    .unwrap_or_default();

    let mut updated_quoted = 0usize;
    for (moment_id, qjson) in results {
        if qjson != "none" && !qjson.is_empty() {
            updated_quoted += 1;
        }
        let _ = content_db::set_moment_quoted_json(pool, moment_id, &qjson).await;
    }
    if updated_quoted > 0 {
        println!("[X Sync] 已为 {} 条历史推文补齐引用卡片", updated_quoted);
    }
}

pub async fn sync_owner_x_tweets(pool: &SqlitePool) -> Result<usize, String> {
    sync_owner_x_tweets_inner(pool, false).await
}

/// 全局重新扫描起始时间之后的全部 X 推文（忽略 since_id，仅补录数据库遗漏条目）
pub async fn rescan_owner_x_tweets(pool: &SqlitePool) -> Result<usize, String> {
    sync_owner_x_tweets_inner(pool, true).await
}

async fn sync_owner_x_tweets_inner(pool: &SqlitePool, full_rescan: bool) -> Result<usize, String> {
    let raw_max = crate::config::x_max_results();
    if raw_max < 0 {
        return Ok(0);
    }
    let max_results = if full_rescan { 0 } else { raw_max as usize };
    let since_ts = crate::config::x_since_ts();

    let setting = load_zone_setting().await;
    let rss_url = crate::config::x_rss_url();
    let bearer_opt = crate::config::x_bearer_token();
    let username_opt = crate::config::x_username(&setting);
    let since_id = if full_rescan {
        None
    } else {
        content_db::get_x_last_tweet_id(pool).await
    };

    // 先为历史已同步但尚未检查引用的推文补齐引用卡片
    backfill_missing_quoted_tweets(pool).await;

    if rss_url.is_empty() && username_opt.is_none() {
        return Ok(0);
    }

    let since_for_task = since_id.clone();
    let (source_name, tweets) = tokio::task::spawn_blocking(move || {
        let sid_ref = since_for_task.as_deref();

        // 1. 优先使用自定义 RSSHub / Nitter RSS 源
        if !rss_url.is_empty() {
            match fetch_tweets_via_rss(&rss_url, sid_ref, since_ts, max_results) {
                Ok(list) => return Ok(("RSS", list)),
                Err(e) => eprintln!("[X Sync] RSS 源失败，尝试回退: {}", e),
            }
        }

        let Some(username) = username_opt else {
            return Err("未配置 X 用户名".to_string());
        };

        // 2. 使用官方 X API v2（携带 since_id 与 max_results）
        if let Some(bearer) = bearer_opt {
            if !is_api_in_cooldown() {
                match fetch_tweets_via_official_api(&username, &bearer, sid_ref, since_ts, max_results) {
                    Ok(list) => return Ok(("X API v2", list)),
                    Err(e) => {
                        let lower = e.to_lowercase();
                        if lower.contains("credits depleted")
                            || lower.contains("payment")
                            || lower.contains("402")
                        {
                            mark_api_depleted_cooldown(1);
                            eprintln!(
                                "[X Sync] 官方 API 额度已耗尽（{}），已切换至免费公开源并冷却 1 小时",
                                e
                            );
                        } else {
                            eprintln!("[X Sync] 官方 API 失败，尝试免费公开源: {}", e);
                        }
                    }
                }
            }
        }

        // 3. 回退到 X 免费公开 Syndication 时间线
        let list = fetch_tweets_via_syndication(&username, sid_ref, since_ts, max_results)?;
        Ok(("Syndication", list))
    })
    .await
    .map_err(|e| format!("X 同步任务异常: {}", e))??;

    let mut inserted = 0usize;
    let mut max_seen_id: Option<String> = None;
    for t in tweets {
        let cleaned_text = strip_tco_links(&t.text);
        if let Some(_new_id) = content_db::create_x_moment(
            pool,
            &t.id,
            &cleaned_text,
            &t.media_urls,
            t.created_at,
            &t.quoted_json,
        )
        .await?
        {
            inserted += 1;
        }
        let is_newer = match max_seen_id.as_deref() {
            None => true,
            Some(prev) => tweet_id_num(&t.id) > tweet_id_num(prev),
        };
        if is_newer {
            max_seen_id = Some(t.id);
        }
    }

    if let Some(latest_id) = max_seen_id {
        if let Err(e) = content_db::set_x_last_tweet_id(pool, &latest_id).await {
            eprintln!("[X Sync] 记录最新推文 ID 失败: {}", e);
        }
    }

    if inserted > 0 {
        println!(
            "[X Sync] 已通过 {} 自动同步 {} 条新推文到说说（since_id={:?}, limit={}）",
            source_name, inserted, since_id, max_results
        );
    } else {
        println!(
            "[X Sync] 本次检测无新推文（来源={}, since_id={:?}, limit={}）",
            source_name, since_id, max_results
        );
    }
    Ok(inserted)
}

pub fn spawn_x_sync_loop(pool: SqlitePool) {
    tokio::spawn(async move {
        // 服务器启动 3 秒后执行首次检测，随后作为后台常驻监听每 3 分钟检查一次新推文（不同步删除）
        tokio::time::sleep(Duration::from_secs(3)).await;
        loop {
            if let Err(e) = sync_owner_x_tweets(&pool).await {
                eprintln!("[X Sync] 同步失败: {}", e);
            }
            tokio::time::sleep(Duration::from_secs(crate::config::x_sync_interval_secs())).await;
        }
    });
}

pub async fn api_owner_x_sync(State(state): State<AppState>) -> impl IntoResponse {
    match sync_owner_x_tweets(&state.content_pool).await {
        Ok(count) => (
            StatusCode::OK,
            Json(serde_json::json!({ "ok": true, "inserted": count })),
        )
            .into_response(),
        Err(msg) => (
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({ "ok": false, "error": msg })),
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_tco_links_preserves_multiline_indentation() {
        let tco = format!("{}://{}/AbCdEf1234", "https", ["t", "co"].join("."));
        let raw = format!("第一行\n    第二行带前导空格  \n  第三行 {}\n", tco);
        let cleaned = strip_tco_links(&raw);
        assert_eq!(cleaned, "第一行\n    第二行带前导空格  \n  第三行");
    }

    #[test]
    fn apply_since_and_limit_filters_and_orders_chronologically() {
        let tweets = vec![
            FetchedTweet {
                id: "100".into(),
                text: "old".into(),
                media_urls: vec![],
                created_at: 1000,
                quoted_json: "none".into(),
            },
            FetchedTweet {
                id: "105".into(),
                text: "mid".into(),
                media_urls: vec![],
                created_at: 2000,
                quoted_json: "none".into(),
            },
            FetchedTweet {
                id: "110".into(),
                text: "new".into(),
                media_urls: vec![],
                created_at: 3000,
                quoted_json: "none".into(),
            },
            FetchedTweet {
                id: "115".into(),
                text: "newest".into(),
                media_urls: vec![],
                created_at: 4000,
                quoted_json: "none".into(),
            },
        ];

        let out = apply_since_and_limit(tweets, Some("100"), Some(1500), 2);
        let ids: Vec<&str> = out.iter().map(|t| t.id.as_str()).collect();
        // 保留最新的 2 条（110、115），并按从旧到新顺序返回
        assert_eq!(ids, vec!["110", "115"]);
    }

    #[test]
    fn xml_helpers_parse_cdata_and_entities() {
        let block = "<item><title><![CDATA[Rust &amp; Axum]]></title></item>";
        let raw = extract_xml_tag(block, "title").unwrap();
        assert_eq!(unescape_xml_entities(&raw), "Rust & Axum");
    }
}
