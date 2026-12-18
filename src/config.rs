macro_rules! println {
    ($($arg:tt)*) => { $crate::logger::info(format!($($arg)*)) };
}
macro_rules! eprintln {
    ($($arg:tt)*) => { $crate::logger::error(format!($($arg)*)) };
}

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tokio::fs;

pub const ZONE_SOURCE_DIR: &str = "zone_source";
pub const SERVER_HOST: &str = "0.0.0.0";
pub const SERVER_PORT: u16 = 30087;
/// 访客资源目录与主人专属资源目录
pub const USER_SOURCE_DIR: &str = "user_source";
pub const DATABASE_DIR: &str = "zone_source/database";
pub const OWNER_SOURCE_DIR: &str = "owner_source";
pub const ZONE_SETTING_FILE: &str = "zone_setting.toml";

/// 敏感配置文件（根目录 setting.json）与博主鉴权请求头
pub const SETTING_JSON_FILE: &str = "setting.json";
pub const OWNER_HEADER: &str = "X-Owner-Secret";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AppSetting {
    #[serde(default)]
    pub owner_username: String,
    #[serde(default)]
    pub owner_secret: String,
    #[serde(default)]
    pub supabase_url: String,
    #[serde(default)]
    pub supabase_publishable_key: String,
    #[serde(default)]
    pub x_username: String,
    #[serde(default)]
    pub x_bearer_token: String,
    #[serde(default)]
    pub x_rss_url: String,
    #[serde(default = "default_x_max_results")]
    pub x_max_results: i64,
    #[serde(default)]
    pub x_since_date: String,
    #[serde(default)]
    pub qq_number: String,
    #[serde(default)]
    pub qq_password: String,
    #[serde(default)]
    pub qzone_chromium_path: String,
    #[serde(default)]
    pub qzone_base_url: String,
    #[serde(default)]
    pub qzone_moments_max: i64,
    #[serde(default)]
    pub qzone_diaries_max: i64,
    #[serde(default)]
    pub qzone_albums_max: i64,
    #[serde(default)]
    pub qzone_since_date: String,
    #[serde(default)]
    pub qzone_media_album_name: String,
    #[serde(default)]
    pub tls_cert_path: String,
    #[serde(default)]
    pub tls_key_path: String,
}

fn default_x_max_results() -> i64 {
    1
}

static APP_SETTING_CACHE: std::sync::OnceLock<AppSetting> = std::sync::OnceLock::new();

/// 解析运行期数据根目录：
/// - 独立运行（如移动后的 exe / 可执行文件）时使用可执行文件所在目录；
/// - 通过 `cargo run` 在 `target/{debug,release}` 下运行时使用当前工作目录（项目根目录）。
pub fn app_base_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let in_cargo_target = dir
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| n == "debug" || n == "release")
                .unwrap_or(false)
                && dir
                    .parent()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
                    .map(|n| n == "target")
                    .unwrap_or(false);
            if !in_cargo_target {
                return dir.to_path_buf();
            }
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")))
}

pub fn setting_json_path() -> PathBuf {
    app_base_dir().join(SETTING_JSON_FILE)
}

pub const DEFAULT_SETTING_JSON: &str = r#"{
  "owner_username": "owner_name",
  "owner_secret": "owner-local-dev-secret",
  "supabase_url": "",
  "supabase_publishable_key": "",
  "x_username": "",
  "x_bearer_token": "",
  "x_rss_url": "",
  "x_max_results": -1,
  "qq_number": "",
  "qq_password": "",
  "qzone_chromium_path": "",
  "qzone_base_url": "https://user.qzone.qq.com",
  "x_since_date": "19800101",
  "qzone_moments_max": -1,
  "qzone_diaries_max": -1,
  "qzone_albums_max": -1,
  "qzone_since_date": "19800101",
  "qzone_media_album_name": "说说和日志相册",
  "tls_cert_path": "",
  "tls_key_path": ""
}
"#;

pub const DEFAULT_ZONE_SETTING_TOML: &str = r#"blog_name = "blog_name"
nickname = "owner_name"
avatar = "avatar.jpg"
badge = ""
bio = "偶尔写代码，经常记录生活。"
intro_md = """
# hi
你好
"""
moment_card_style = "rain"

[[socials]]
name = "Google"
url = "https://www.google.com"
"#;

/// 若根目录 setting.json 或 owner_source/zone_setting.toml 不存在，则自动生成默认配置文件（已存在则不覆盖）
pub fn ensure_default_config_files() {
    let setting_path = setting_json_path();
    if !setting_path.exists() {
        match std::fs::write(&setting_path, DEFAULT_SETTING_JSON) {
            Ok(_) => println!("[Config] 未检测到 setting.json，已自动生成默认配置: {:?}", setting_path),
            Err(e) => eprintln!("[Config] 自动生成 setting.json 失败 ({:?}): {}", setting_path, e),
        }
    }

    let zone_path = zone_setting_path();
    if !zone_path.exists() {
        if let Some(parent) = zone_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        match std::fs::write(&zone_path, DEFAULT_ZONE_SETTING_TOML) {
            Ok(_) => println!("[Config] 未检测到 zone_setting.toml，已自动生成默认配置: {:?}", zone_path),
            Err(e) => eprintln!("[Config] 自动生成 zone_setting.toml 失败 ({:?}): {}", zone_path, e),
        }
    }
}

pub fn load_app_setting_fresh() -> AppSetting {
    let path = setting_json_path();
    match std::fs::read_to_string(&path) {
        Ok(content) => match serde_json::from_str::<AppSetting>(&content) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("解析 {:?} 失败: {}", path, e);
                AppSetting::default()
            }
        },
        Err(e) => {
            eprintln!("读取 {:?} 失败（请确认根目录存在 setting.json）: {}", path, e);
            AppSetting::default()
        }
    }
}

pub fn app_setting() -> &'static AppSetting {
    APP_SETTING_CACHE.get_or_init(load_app_setting_fresh)
}

pub fn owner_username() -> &'static str {
    let name = app_setting().owner_username.trim();
    if name.is_empty() {
        "owner"
    } else {
        name
    }
}

pub fn is_owner_username(name: &str) -> bool {
    let target = app_setting().owner_username.trim();
    !target.is_empty() && name == target
}

pub fn owner_secret() -> &'static str {
    app_setting().owner_secret.trim()
}

pub fn supabase_url() -> String {
    load_app_setting_fresh()
        .supabase_url
        .trim()
        .trim_end_matches('/')
        .to_string()
}

pub fn supabase_publishable_key() -> String {
    load_app_setting_fresh()
        .supabase_publishable_key
        .trim()
        .to_string()
}

pub fn x_bearer_token() -> Option<String> {
    let s = load_app_setting_fresh();
    let from_cfg = s.x_bearer_token.trim();
    if !from_cfg.is_empty() {
        return Some(from_cfg.to_string());
    }
    std::env::var("X_BEARER_TOKEN")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

pub fn x_rss_url() -> String {
    load_app_setting_fresh().x_rss_url.trim().to_string()
}

/// 将 yyyymmdd 格式日期解析为 UTC+8 当天 00:00:00 的 Unix 秒级时间戳
pub fn parse_yyyymmdd_to_ts(raw: &str) -> Option<i64> {
    use chrono::TimeZone;
    let s = raw.trim();
    if s.len() != 8 || !s.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let y: i32 = s[0..4].parse().ok()?;
    let m: u32 = s[4..6].parse().ok()?;
    let d: u32 = s[6..8].parse().ok()?;
    let date = chrono::NaiveDate::from_ymd_opt(y, m, d)?;
    let dt = date.and_hms_opt(0, 0, 0)?;
    let offset = chrono::FixedOffset::east_opt(8 * 3600)?;
    offset.from_local_datetime(&dt).single().map(|x| x.timestamp())
}

/// 单次获取推文上限条数（默认 1，0 表示无上限，负数如 -1 表示不抓取）
pub fn x_max_results() -> i64 {
    load_app_setting_fresh().x_max_results
}

pub fn x_since_date() -> String {
    load_app_setting_fresh().x_since_date.trim().to_string()
}

pub fn x_since_ts() -> Option<i64> {
    parse_yyyymmdd_to_ts(&x_since_date())
}

/// QQ 空间说说抓取上限（0 表示无上限，负数如 -1 表示不抓取）
pub fn qzone_moments_max() -> i64 {
    load_app_setting_fresh().qzone_moments_max
}

/// QQ 空间日志抓取上限（0 表示无上限，负数如 -1 表示不抓取）
pub fn qzone_diaries_max() -> i64 {
    load_app_setting_fresh().qzone_diaries_max
}

/// QQ 空间相册抓取上限（0 表示无上限，负数如 -1 表示不抓取）
pub fn qzone_albums_max() -> i64 {
    load_app_setting_fresh().qzone_albums_max
}

pub fn qzone_since_date() -> String {
    load_app_setting_fresh().qzone_since_date.trim().to_string()
}

pub fn qzone_since_ts() -> Option<i64> {
    parse_yyyymmdd_to_ts(&qzone_since_date())
}

/// 存放说说与日志媒体（含视频、原图）的私密相册名称（支持在 setting.json 随时修改）
pub fn qzone_media_album_name() -> String {
    let s = load_app_setting_fresh().qzone_media_album_name.trim().to_string();
    if s.is_empty() {
        "说说和日志相册".to_string()
    } else {
        s
    }
}

pub fn qq_number() -> String {
    load_app_setting_fresh().qq_number.trim().to_string()
}

pub fn qq_password() -> String {
    load_app_setting_fresh().qq_password
}

pub fn qzone_chromium_path() -> String {
    load_app_setting_fresh().qzone_chromium_path.trim().to_string()
}

pub fn qzone_base_url() -> String {
    load_app_setting_fresh()
        .qzone_base_url
        .trim()
        .trim_end_matches('/')
        .to_string()
}

pub fn qzone_sync_enabled() -> bool {
    let s = load_app_setting_fresh();
    !s.qq_number.trim().is_empty()
        && !s.qq_password.is_empty()
        && !s.qzone_base_url.trim().is_empty()
}

pub fn x_username(zone: &ZoneSetting) -> Option<String> {
    let s = load_app_setting_fresh();
    let from_cfg = s.x_username.trim().trim_start_matches('@');
    if !from_cfg.is_empty() {
        return Some(from_cfg.to_string());
    }
    zone.owner_x_username()
}

pub fn tls_paths() -> Option<(PathBuf, PathBuf)> {
    let s = load_app_setting_fresh();
    let cert_raw = s.tls_cert_path.trim();
    let key_raw = s.tls_key_path.trim();
    if cert_raw.is_empty() || key_raw.is_empty() {
        return None;
    }
    let resolve = |raw: &str| {
        let p = PathBuf::from(raw);
        if p.is_absolute() {
            p
        } else {
            app_base_dir().join(p)
        }
    };
    Some((resolve(cert_raw), resolve(key_raw)))
}

pub fn bind_addr() -> String {
    format!("{}:{}", SERVER_HOST, SERVER_PORT)
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SocialLink {
    #[serde(default)]
    pub name: String,
    pub url: String,
}

/// 根据 URL 自动解析社交平台名称（内置常用平台规范大小写检索库）
pub fn resolve_social_name_from_url(raw_url: &str) -> String {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_lowercase();
    if lower.starts_with("mailto:") {
        return "Email".to_string();
    }
    let without_scheme = lower
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(&lower);
    let host_port = without_scheme.split('/').next().unwrap_or("");
    let host = host_port.split(':').next().unwrap_or("");
    let host = host.strip_prefix("www.").unwrap_or(host);
    let parts: Vec<&str> = host.split('.').filter(|p| !p.is_empty()).collect();

    // 精确子域 / 复合平台优先匹配
    if parts.contains(&"music") && parts.contains(&"163") { return "网易云音乐".into(); }
    if parts.contains(&"y") && parts.contains(&"qq") { return "QQ音乐".into(); }
    if parts.contains(&"qzone") && parts.contains(&"qq") { return "QQ空间".into(); }
    if parts.contains(&"mail") && parts.contains(&"qq") { return "QQ邮箱".into(); }
    if parts.contains(&"music") && parts.contains(&"apple") { return "Apple Music".into(); }
    if parts.contains(&"huggingface") { return "Hugging Face".into(); }
    if parts.contains(&"stackoverflow") { return "StackOverflow".into(); }
    if parts.contains(&"oschina") { return "OSChina".into(); }
    if parts.contains(&"leetcode") { return "LeetCode".into(); }
    if parts.contains(&"codeforces") { return "Codeforces".into(); }
    if parts.contains(&"atcoder") { return "AtCoder".into(); }
    if parts.contains(&"steampowered") || parts.contains(&"steamcommunity") { return "Steam".into(); }
    if parts.contains(&"mihoyo") || parts.contains(&"miyoushe") { return "米游社".into(); }
    if parts.contains(&"soundcloud") { return "SoundCloud".into(); }
    if parts.contains(&"wordpress") { return "WordPress".into(); }

    // 常用平台标准大小写字典
    const KNOWN: &[(&str, &str)] = &[
        ("qq", "QQ"),
        ("github", "GitHub"),
        ("gitlab", "GitLab"),
        ("gitee", "Gitee"),
        ("x", "X"),
        ("twitter", "Twitter"),
        ("bilibili", "Bilibili"),
        ("b23", "Bilibili"),
        ("youtube", "YouTube"),
        ("youtu", "YouTube"),
        ("weibo", "微博"),
        ("zhihu", "知乎"),
        ("douban", "豆瓣"),
        ("douyin", "抖音"),
        ("tiktok", "TikTok"),
        ("xiaohongshu", "小红书"),
        ("xhslink", "小红书"),
        ("instagram", "Instagram"),
        ("telegram", "Telegram"),
        ("discord", "Discord"),
        ("reddit", "Reddit"),
        ("linkedin", "LinkedIn"),
        ("facebook", "Facebook"),
        ("fb", "Facebook"),
        ("twitch", "Twitch"),
        ("spotify", "Spotify"),
        ("pixiv", "Pixiv"),
        ("lofter", "LOFTER"),
        ("juejin", "掘金"),
        ("csdn", "CSDN"),
        ("v2ex", "V2EX"),
        ("taptap", "TapTap"),
        ("mastodon", "Mastodon"),
        ("threads", "Threads"),
        ("bluesky", "Bluesky"),
        ("bsky", "Bluesky"),
        ("medium", "Medium"),
        ("substack", "Substack"),
        ("patreon", "Patreon"),
        ("ko-fi", "Ko-fi"),
        ("notion", "Notion"),
        ("figma", "Figma"),
        ("dribbble", "Dribbble"),
        ("behance", "Behance"),
        ("codepen", "CodePen"),
        ("npmjs", "NPM"),
        ("pypi", "PyPI"),
        ("crates", "Crates.io"),
        ("docker", "Docker Hub"),
        ("wechat", "WeChat"),
        ("weixin", "微信"),
        ("kuaishou", "快手"),
        ("acfun", "AcFun"),
        ("niconico", "Niconico"),
        ("nicovideo", "Niconico"),
        ("bandcamp", "Bandcamp"),
        ("last", "Last.fm"),
        ("tumblr", "Tumblr"),
        ("pinterest", "Pinterest"),
        ("snapchat", "Snapchat"),
        ("line", "LINE"),
        ("whatsapp", "WhatsApp"),
        ("vk", "VK"),
    ];

    if parts.len() == 2 && parts[0] == "t" && parts[1] == "me" {
        return "Telegram".into();
    }
    if parts.len() == 2 && parts[0] == "wa" && parts[1] == "me" {
        return "WhatsApp".into();
    }
    if host == "dev.to" {
        return "DEV".into();
    }
    for &(key, display) in KNOWN {
        if parts.contains(&key) {
            return display.to_string();
        }
    }
    if lower.ends_with(".xml") || lower.contains("/rss") || lower.contains("/feed") {
        return "RSS".into();
    }

    let label = if parts.len() >= 2 {
        parts[parts.len() - 2]
    } else {
        parts.first().copied().unwrap_or("Link")
    };
    if label.len() <= 3 && label.chars().all(|c| c.is_ascii_alphabetic()) {
        return label.to_uppercase();
    }
    let mut chars = label.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => "Link".to_string(),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ZoneSetting {
    #[serde(default)]
    pub blog_name: String,
    #[serde(default)]
    pub nickname: String,
    #[serde(default)]
    pub avatar: String,
    #[serde(default)]
    pub badge: String,
    #[serde(default)]
    pub bio: String,
    #[serde(default)]
    pub intro_md: String,
    #[serde(default)]
    pub socials: Vec<SocialLink>,
    #[serde(default)]
    pub moment_card_style: String,
}

impl ZoneSetting {
    pub fn normalize_card_style(raw: &str) -> &'static str {
        match raw.trim().to_lowercase().as_str() {
            "stars" | "星辰" => "stars",
            "ocean" | "海洋" => "ocean",
            "sunshine" | "阳光" => "sunshine",
            "snow" | "飘雪" => "snow",
            "rain" | "下雨" | "垂雨" => "rain",
            "sakura" | "樱落" => "sakura",
            "meadow" | "草甸" => "meadow",
            _ => "default",
        }
    }

    /// 判断主人是否尚未填写任何个人信息
    #[allow(dead_code)]

    pub fn normalized_moment_card_style(&self) -> &'static str {
        Self::normalize_card_style(&self.moment_card_style)
    }

    #[allow(dead_code)]
    pub fn is_unconfigured(&self) -> bool {
        self.nickname.trim().is_empty()
            && self.bio.trim().is_empty()
            && self.avatar.trim().is_empty()
            && self.socials.is_empty()
            && self.intro_md.trim().is_empty()
    }

    pub fn display_blog_name(&self) -> &str {
        if self.blog_name.trim().is_empty() {
            "Sanctuary"
        } else {
            self.blog_name.trim()
        }
    }

    pub fn display_owner_name(&self) -> &str {
        if self.nickname.trim().is_empty() {
            "博主"
        } else {
            self.nickname.trim()
        }
    }

    pub fn owner_x_username(&self) -> Option<String> {
        for s in &self.socials {
            let u = s.url.trim();
            let lower = u.to_lowercase();
            let host_x = ["x", "com"].join(".");
            let host_tw = ["twitter", "com"].join(".");
            for host in [host_x.as_str(), host_tw.as_str()] {
                if let Some(idx) = lower.find(host) {
                    let rest = &u[idx + host.len()..];
                    if let Some(after_slash) = rest.strip_prefix('/') {
                        let handle = after_slash
                            .split(['/', '?', '#'])
                            .next()
                            .unwrap_or("")
                            .trim()
                            .trim_start_matches('@');
                        if !handle.is_empty()
                            && !matches!(
                                handle.to_lowercase().as_str(),
                                "home" | "explore" | "search" | "i" | "intent" | "share"
                            )
                        {
                            return Some(handle.to_string());
                        }
                    }
                }
            }
        }
        None
    }
}

pub fn zone_setting_path() -> PathBuf {
    app_base_dir()
        .join(OWNER_SOURCE_DIR)
        .join(ZONE_SETTING_FILE)
}

/// 同步读取 owner_source/zone_setting.toml（供同步 HTML 渲染函数使用）
pub fn load_zone_setting_sync() -> ZoneSetting {
    let path = zone_setting_path();
    match std::fs::read_to_string(&path) {
        Ok(content) => toml::from_str::<ZoneSetting>(&content).unwrap_or_default(),
        Err(_) => ZoneSetting::default(),
    }
}

/// 读取 owner_source/zone_setting.toml（不存在时返回默认空配置）
pub async fn load_zone_setting() -> ZoneSetting {
    let path = zone_setting_path();
    match fs::read_to_string(&path).await {
        Ok(content) => match toml::from_str::<ZoneSetting>(&content) {
            Ok(setting) => setting,
            Err(e) => {
                eprintln!("解析 {:?} 失败: {}", path, e);
                ZoneSetting::default()
            }
        },
        Err(e) => {
            eprintln!("读取 {:?} 失败: {}", path, e);
            ZoneSetting::default()
        }
    }
}

/// 将配置写回 owner_source/zone_setting.toml
pub async fn save_zone_setting(setting: &ZoneSetting) -> Result<(), String> {
    let owner_dir = app_base_dir().join(OWNER_SOURCE_DIR);
    fs::create_dir_all(&owner_dir)
        .await
        .map_err(|e| e.to_string())?;
    let text = toml::to_string_pretty(setting).map_err(|e| e.to_string())?;
    fs::write(zone_setting_path(), text)
        .await
        .map_err(|e| e.to_string())
}
