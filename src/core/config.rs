//! # 配置管理模块
//!
//! 负责加载与持久化 Sanctuary Core 的两类配置文件：
//! - 根目录 `setting.json`（[`AppSetting`]）：监听地址与端口、TLS 证书路径、站点公开地址、
//!   上传/请求体限制、压缩与反 DDoS/反刷屏策略、NTP 校时、外链图片白名单、敏感凭据以及
//!   X / QQ 空间同步参数，不会提交至代码仓库；
//! - `owner_source/zone_setting.toml`（[`ZoneSetting`]）：博客标题、博主昵称、头像、
//!   简介、社交链接及说说卡片主题等公开站点展示配置。
//!
//! 当上述文件不存在时，[`ensure_default_config_files`] 会在启动阶段自动生成默认模板。

macro_rules! println {
    ($($arg:tt)*) => { $crate::logger::info(format!($($arg)*)) };
}
macro_rules! eprintln {
    ($($arg:tt)*) => { $crate::logger::error(format!($($arg)*)) };
}

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tokio::fs;

/// 站点内容与媒体文件根目录名（包含 SQLite 数据库、媒体、缩略图缓存等）。
pub const ZONE_SOURCE_DIR: &str = "zone_source";
/// 默认监听的 IPv4 地址。
pub const SERVER_HOST: &str = "0.0.0.0";
/// 默认监听的 HTTP / HTTPS 服务端口。
pub const SERVER_PORT: u16 = 30087;
/// 访客上传资源（如头像）存放目录名。
pub const USER_SOURCE_DIR: &str = "user_source";
/// SQLite 数据库目录相对路径。
pub const DATABASE_DIR: &str = "zone_source/database";
/// 博主专属资源目录名（存放 `zone_setting.toml`、头像与背景音乐）。
pub const OWNER_SOURCE_DIR: &str = "owner_source";
/// 博主公开空间配置文件名。
pub const ZONE_SETTING_FILE: &str = "zone_setting.toml";

/// 根目录敏感配置文件名。
pub const SETTING_JSON_FILE: &str = "setting.json";
/// 桌面控制端（Deck）与敏感管理接口使用的鉴权请求头名称。
pub const OWNER_HEADER: &str = "X-Owner-Secret";

/// 服务端敏感配置（对应根目录 `setting.json`）。
///
/// 所有字段均提供 `#[serde(default)]`，新增配置项向后兼容旧版配置文件。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSetting {
    /// 界面与命令行显示语言（`"auto"` 跟随系统首选语言，`"zh"` 中文，`"en"` English）。
    #[serde(default = "default_language")]
    pub language: String,
    /// 站点规范公开地址（留空则根据请求 `Host` 动态推导）。
    #[serde(default)]
    pub site_url: String,
    /// 网页样式组件包名称（对应 `styles/<style_pack>.style/`，默认 `"Material-Design-3"`，修改后需重启生效）。
    #[serde(default = "default_style_pack")]
    pub style_pack: String,
    /// 服务监听 IPv4 地址（默认 `"0.0.0.0"`，修改后需重启生效）。
    #[serde(default = "default_server_host")]
    pub server_host: String,
    /// 服务监听端口（默认 `30087`，修改后需重启生效）。
    #[serde(default = "default_server_port")]
    pub server_port: u16,
    /// 是否启用 IPv6 监听（默认 `true`，同时尝试 IPv6/IPv4 双栈；修改后需重启生效）。
    #[serde(default = "default_true")]
    pub enable_ipv6: bool,
    /// 是否启用内置音乐曲库与播放接口（默认 `true`，修改后需重启生效）。
    #[serde(default = "default_true")]
    pub enable_music: bool,
    /// 是否启用 X / QQ 空间自动同步与同步接口（默认 `true`，修改后需重启生效）。
    #[serde(default = "default_true")]
    pub enable_sync: bool,
    /// 是否启用通过 X (Supabase OAuth) 登录与绑定（默认 `true`）。
    #[serde(default = "default_true")]
    pub enable_x_login: bool,
    /// 博主登录用户名（修改后需重启生效）。
    #[serde(default)]
    pub owner_username: String,
    /// 管理后台与 WebSocket 控制端鉴权密钥（修改后需重启生效）。
    #[serde(default)]
    pub owner_secret: String,
    /// Supabase 项目地址（用于 X OAuth 等第三方认证，留空关闭）。
    #[serde(default)]
    pub supabase_url: String,
    /// Supabase Publishable Key（留空关闭）。
    #[serde(default)]
    pub supabase_publishable_key: String,
    /// 博主 X（Twitter）用户名。
    #[serde(default)]
    pub x_username: String,
    /// X API Bearer Token（留空可改用 `X_BEARER_TOKEN` 环境变量或 RSS）。
    #[serde(default)]
    pub x_bearer_token: String,
    /// X RSS 同步地址。
    #[serde(default)]
    pub x_rss_url: String,
    /// 单次 X 同步最大抓取条数（`0` 不限，负数关闭）。
    #[serde(default = "default_x_max_results")]
    pub x_max_results: i64,
    /// X 同步起始日期（`YYYYMMDD`）。
    #[serde(default)]
    pub x_since_date: String,
    /// X 自动同步轮询间隔（秒，默认 `180`，最小 `10`）。
    #[serde(default = "default_x_sync_interval_secs")]
    pub x_sync_interval_secs: u64,
    /// QQ 空间同步账号。
    #[serde(default)]
    pub qq_number: String,
    /// QQ 空间同步密码。
    #[serde(default)]
    pub qq_password: String,
    /// QQ 空间同步使用的 Chromium 路径（留空自动探测）。
    #[serde(default)]
    pub qzone_chromium_path: String,
    /// QQ 空间基础 URL。
    #[serde(default)]
    pub qzone_base_url: String,
    /// QQ 空间说说同步上限（`0` 不限，负数关闭）。
    #[serde(default)]
    pub qzone_moments_max: i64,
    /// QQ 空间日志同步上限（`0` 不限，负数关闭）。
    #[serde(default)]
    pub qzone_diaries_max: i64,
    /// QQ 空间相册同步上限（`0` 不限，负数关闭）。
    #[serde(default)]
    pub qzone_albums_max: i64,
    /// QQ 空间同步起始日期（`YYYYMMDD`）。
    #[serde(default)]
    pub qzone_since_date: String,
    /// QQ 空间私密媒体相册名称。
    #[serde(default)]
    pub qzone_media_album_name: String,
    /// QQ 空间自动同步轮询间隔（秒，默认 `1800`，最小 `60`）。
    #[serde(default = "default_qzone_sync_interval_secs")]
    pub qzone_sync_interval_secs: u64,
    /// TLS 证书 PEM 文件路径（与 `tls_key_path` 同时填写时启用 HTTPS，修改后需重启生效）。
    #[serde(default)]
    pub tls_cert_path: String,
    /// TLS 私钥 PEM 文件路径（修改后需重启生效）。
    #[serde(default)]
    pub tls_key_path: String,
    /// 全局普通请求体大小上限（MB，默认 `10`，修改后需重启生效）。
    #[serde(default = "default_max_body_mb")]
    pub max_body_mb: usize,
    /// 媒体/音乐/后台文件上传大小上限（MB，默认 `512`，修改后需重启生效）。
    #[serde(default = "default_max_upload_mb")]
    pub max_upload_mb: usize,
    /// 是否启用 HTML 响应压缩（默认 `true`，修改后需重启生效）。
    #[serde(default = "default_true")]
    pub enable_html_minify: bool,
    /// 是否启用 Brotli / Gzip 文本响应压缩（默认 `true`，修改后需重启生效）。
    #[serde(default = "default_true")]
    pub enable_compression: bool,
    /// 是否启用应用层反 DDoS 限流与并发保护中间件（默认 `true`，修改后需重启生效）。
    #[serde(default = "default_true")]
    pub ddos_enabled: bool,
    /// 全局非 WebSocket 最大并发请求数（默认 `512`，修改后需重启生效）。
    #[serde(default = "default_ddos_max_concurrent")]
    pub ddos_max_concurrent: usize,
    /// 单 IP 全局时间窗内最大请求数（默认 `180`，修改后需重启生效）。
    #[serde(default = "default_ddos_global_max_req")]
    pub ddos_global_max_req: u32,
    /// 单 IP 全局限流时间窗长度（秒，默认 `10`，修改后需重启生效）。
    #[serde(default = "default_ddos_global_window_secs")]
    pub ddos_global_window_secs: u64,
    /// 单 IP 认证接口时间窗内最大请求数（默认 `15`，修改后需重启生效）。
    #[serde(default = "default_ddos_auth_max_req")]
    pub ddos_auth_max_req: u32,
    /// 单 IP 认证接口限流时间窗长度（秒，默认 `60`，修改后需重启生效）。
    #[serde(default = "default_ddos_auth_window_secs")]
    pub ddos_auth_window_secs: u64,
    /// 单 IP 写入/上传接口时间窗内最大请求数（默认 `30`，修改后需重启生效）。
    #[serde(default = "default_ddos_write_max_req")]
    pub ddos_write_max_req: u32,
    /// 单 IP 写入/上传接口限流时间窗长度（秒，默认 `60`，修改后需重启生效）。
    #[serde(default = "default_ddos_write_window_secs")]
    pub ddos_write_window_secs: u64,
    /// 连续超限多少次后触发短期封禁（默认 `5`，修改后需重启生效）。
    #[serde(default = "default_ddos_ban_strikes")]
    pub ddos_ban_strikes: u8,
    /// 反 DDoS 短期封禁时长（秒，默认 `300`，修改后需重启生效）。
    #[serde(default = "default_ddos_ban_secs")]
    pub ddos_ban_secs: u64,
    /// 访客反刷屏：1 分钟内允许最大发言条数（默认 `10`，`<= 0` 关闭该项检测）。
    #[serde(default = "default_spam_max_per_min")]
    pub spam_max_per_min: i64,
    /// 访客反刷屏：5 分钟内允许最大发言条数（默认 `25`，`<= 0` 关闭该项检测）。
    #[serde(default = "default_spam_max_per_5min")]
    pub spam_max_per_5min: i64,
    /// 访客触发反刷屏后的自动禁言时长（秒，默认 `7200`，最小 `60`）。
    #[serde(default = "default_spam_mute_secs")]
    pub spam_mute_secs: i64,
    /// NTP 标准时间同步服务器列表（留空时回退为内置默认列表）。
    #[serde(default = "default_ntp_servers")]
    pub ntp_servers: Vec<String>,
    /// NTP 校时轮询间隔（秒，默认 `900`，最小 `60`）。
    #[serde(default = "default_ntp_sync_interval_secs")]
    pub ntp_sync_interval_secs: u64,
    /// 额外允许 `/api/ext_img` 代理缓存的外链图片域名白名单（以 `.` 开头表示后缀匹配）。
    #[serde(default)]
    pub ext_img_allowed_hosts: Vec<String>,
    /// OBS 等外部推流客户端 RTMP 监听端口（默认 `1935`，设为 `0` 关闭，修改后需重启生效）。
    #[serde(default = "default_live_rtmp_port")]
    pub live_rtmp_port: u16,
    /// OBS 等外部推流客户端 SRT (UDP) 监听端口（默认 `9000`，设为 `0` 关闭，修改后需重启生效）。
    #[serde(default = "default_live_srt_port")]
    pub live_srt_port: u16,
    /// OBS RTMP / SRT 推流密钥（留空时自动回退使用 `owner_secret`）。
    #[serde(default)]
    pub live_stream_key: String,
    /// SQLite 自动定时热备份间隔（小时，默认 `0` 表示关闭自动定时备份，修改后需重启生效）。
    #[serde(default)]
    pub db_backup_interval_hours: u64,
    /// SQLite 热备份默认保留的最新快照份数（默认 `7`，设为 `0` 表示不自动清理旧快照）。
    #[serde(default = "default_db_backup_keep_latest")]
    pub db_backup_keep_latest: usize,
}

impl Default for AppSetting {
    fn default() -> Self {
        Self {
            language: default_language(),
            site_url: String::new(),
            style_pack: default_style_pack(),
            server_host: default_server_host(),
            server_port: default_server_port(),
            enable_ipv6: default_true(),
            enable_music: default_true(),
            enable_sync: default_true(),
            enable_x_login: default_true(),
            owner_username: String::new(),
            owner_secret: String::new(),
            supabase_url: String::new(),
            supabase_publishable_key: String::new(),
            x_username: String::new(),
            x_bearer_token: String::new(),
            x_rss_url: String::new(),
            x_max_results: default_x_max_results(),
            x_since_date: String::new(),
            x_sync_interval_secs: default_x_sync_interval_secs(),
            qq_number: String::new(),
            qq_password: String::new(),
            qzone_chromium_path: String::new(),
            qzone_base_url: String::new(),
            qzone_moments_max: 0,
            qzone_diaries_max: 0,
            qzone_albums_max: 0,
            qzone_since_date: String::new(),
            qzone_media_album_name: String::new(),
            qzone_sync_interval_secs: default_qzone_sync_interval_secs(),
            tls_cert_path: String::new(),
            tls_key_path: String::new(),
            max_body_mb: default_max_body_mb(),
            max_upload_mb: default_max_upload_mb(),
            enable_html_minify: default_true(),
            enable_compression: default_true(),
            ddos_enabled: default_true(),
            ddos_max_concurrent: default_ddos_max_concurrent(),
            ddos_global_max_req: default_ddos_global_max_req(),
            ddos_global_window_secs: default_ddos_global_window_secs(),
            ddos_auth_max_req: default_ddos_auth_max_req(),
            ddos_auth_window_secs: default_ddos_auth_window_secs(),
            ddos_write_max_req: default_ddos_write_max_req(),
            ddos_write_window_secs: default_ddos_write_window_secs(),
            ddos_ban_strikes: default_ddos_ban_strikes(),
            ddos_ban_secs: default_ddos_ban_secs(),
            spam_max_per_min: default_spam_max_per_min(),
            spam_max_per_5min: default_spam_max_per_5min(),
            spam_mute_secs: default_spam_mute_secs(),
            ntp_servers: default_ntp_servers(),
            ntp_sync_interval_secs: default_ntp_sync_interval_secs(),
            ext_img_allowed_hosts: Vec::new(),
            live_rtmp_port: default_live_rtmp_port(),
            live_srt_port: default_live_srt_port(),
            live_stream_key: String::new(),
            db_backup_interval_hours: 0,
            db_backup_keep_latest: default_db_backup_keep_latest(),
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_language() -> String {
    "auto".to_string()
}

fn default_style_pack() -> String {
    crate::web::style_pack::DEFAULT_STYLE_PACK.to_string()
}

fn default_server_host() -> String {
    SERVER_HOST.to_string()
}

fn default_server_port() -> u16 {
    SERVER_PORT
}

fn default_x_max_results() -> i64 {
    1
}

fn default_x_sync_interval_secs() -> u64 {
    180
}

fn default_qzone_sync_interval_secs() -> u64 {
    1800
}

fn default_max_body_mb() -> usize {
    10
}

fn default_max_upload_mb() -> usize {
    512
}

fn default_ddos_max_concurrent() -> usize {
    512
}

fn default_ddos_global_max_req() -> u32 {
    180
}

fn default_ddos_global_window_secs() -> u64 {
    10
}

fn default_ddos_auth_max_req() -> u32 {
    15
}

fn default_ddos_auth_window_secs() -> u64 {
    60
}

fn default_ddos_write_max_req() -> u32 {
    30
}

fn default_ddos_write_window_secs() -> u64 {
    60
}

fn default_ddos_ban_strikes() -> u8 {
    5
}

fn default_ddos_ban_secs() -> u64 {
    300
}

fn default_spam_max_per_min() -> i64 {
    10
}

fn default_spam_max_per_5min() -> i64 {
    25
}

fn default_spam_mute_secs() -> i64 {
    7200
}

fn default_ntp_servers() -> Vec<String> {
    vec![
        "ntp.ntsc.ac.cn".to_string(),
        "ntp.aliyun.com".to_string(),
        "time.apple.com".to_string(),
        "pool.ntp.org".to_string(),
    ]
}

fn default_ntp_sync_interval_secs() -> u64 {
    900
}

fn default_live_rtmp_port() -> u16 {
    1935
}

fn default_live_srt_port() -> u16 {
    9000
}

fn default_db_backup_keep_latest() -> usize {
    7
}

static APP_SETTING_CACHE: std::sync::OnceLock<AppSetting> = std::sync::OnceLock::new();

/// 解析运行期数据根目录（由 [`crate::paths::data_dir`] 统一解析）。
pub fn app_base_dir() -> PathBuf {
    crate::paths::data_dir()
}

/// 返回 `setting.json` 的完整文件路径（由 [`crate::paths::config_dir`] 统一解析）。
pub fn setting_json_path() -> PathBuf {
    crate::paths::config_dir().join(SETTING_JSON_FILE)
}

/// 首次启动自动生成的默认 `setting.json` 模板内容。
pub const DEFAULT_SETTING_JSON: &str = r#"{
  "language": "auto",
  "site_url": "",
  "style_pack": "Material-Design-3",
  "server_host": "0.0.0.0",
  "server_port": 30087,
  "enable_ipv6": true,
  "enable_music": true,
  "enable_sync": true,
  "enable_x_login": true,
  "owner_username": "owner_name",
  "owner_secret": "owner-local-dev-secret",
  "tls_cert_path": "",
  "tls_key_path": "",
  "max_body_mb": 10,
  "max_upload_mb": 512,
  "enable_html_minify": true,
  "enable_compression": true,
  "ddos_enabled": true,
  "ddos_max_concurrent": 512,
  "ddos_global_max_req": 180,
  "ddos_global_window_secs": 10,
  "ddos_auth_max_req": 15,
  "ddos_auth_window_secs": 60,
  "ddos_write_max_req": 30,
  "ddos_write_window_secs": 60,
  "ddos_ban_strikes": 5,
  "ddos_ban_secs": 300,
  "spam_max_per_min": 10,
  "spam_max_per_5min": 25,
  "spam_mute_secs": 7200,
  "ntp_servers": [
    "ntp.ntsc.ac.cn",
    "ntp.aliyun.com",
    "time.apple.com",
    "pool.ntp.org"
  ],
  "ntp_sync_interval_secs": 900,
  "ext_img_allowed_hosts": [],
  "live_rtmp_port": 1935,
  "live_srt_port": 9000,
  "live_stream_key": "",
  "db_backup_interval_hours": 0,
  "db_backup_keep_latest": 7,
  "supabase_url": "",
  "supabase_publishable_key": "",
  "x_username": "",
  "x_bearer_token": "",
  "x_rss_url": "",
  "x_max_results": -1,
  "x_since_date": "19800101",
  "x_sync_interval_secs": 180,
  "qq_number": "",
  "qq_password": "",
  "qzone_chromium_path": "",
  "qzone_base_url": "https://user.qzone.qq.com",
  "qzone_moments_max": -1,
  "qzone_diaries_max": -1,
  "qzone_albums_max": -1,
  "qzone_since_date": "19800101",
  "qzone_media_album_name": "说说和日志相册",
  "qzone_sync_interval_secs": 1800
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
        if let Some(parent) = setting_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        match std::fs::write(&setting_path, DEFAULT_SETTING_JSON) {
            Ok(_) => println!(
                "[Config] 未检测到 setting.json，已自动生成默认配置: {:?}",
                setting_path
            ),
            Err(e) => eprintln!(
                "[Config] 自动生成 setting.json 失败 ({:?}): {}",
                setting_path, e
            ),
        }
    }

    let zone_path = zone_setting_path();
    if !zone_path.exists() {
        if let Some(parent) = zone_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        match std::fs::write(&zone_path, DEFAULT_ZONE_SETTING_TOML) {
            Ok(_) => println!(
                "[Config] 未检测到 zone_setting.toml，已自动生成默认配置: {:?}",
                zone_path
            ),
            Err(e) => eprintln!(
                "[Config] 自动生成 zone_setting.toml 失败 ({:?}): {}",
                zone_path, e
            ),
        }
    }
}

pub fn load_app_setting_fresh() -> AppSetting {
    let path = setting_json_path();
    match std::fs::read_to_string(&path) {
        Ok(content) => match serde_json::from_str::<AppSetting>(&content) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("[Config] 解析 {:?} 失败: {}", path, e);
                AppSetting::default()
            }
        },
        Err(e) => {
            eprintln!(
                "[Config] 读取 {:?} 失败（请确认根目录存在 setting.json）: {}",
                path, e
            );
            AppSetting::default()
        }
    }
}

/// 获取进程生命周期内缓存的 [`AppSetting`] 实例。
pub fn app_setting() -> &'static AppSetting {
    APP_SETTING_CACHE.get_or_init(load_app_setting_fresh)
}

/// 界面与命令行有效显示语言。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiLang {
    Zh,
    En,
}

impl UiLang {
    pub fn is_zh(self) -> bool {
        matches!(self, Self::Zh)
    }

    pub fn tr<'a>(self, zh: &'a str, en: &'a str) -> &'a str {
        if self.is_zh() { zh } else { en }
    }
}

/// 探测当前操作系统首选语言：中文（无论简繁）返回 `UiLang::Zh`，其余返回 `UiLang::En`。
pub fn detect_system_ui_lang() -> UiLang {
    #[cfg(target_os = "windows")]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetUserDefaultUILanguage() -> u16;
        }
        let lang_id = unsafe { GetUserDefaultUILanguage() };
        if (lang_id & 0x03FF) == 0x0004 {
            return UiLang::Zh;
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(out) = std::process::Command::new("defaults")
            .args(["read", "-g", "AppleLanguages"])
            .output()
        {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                for line in text.lines() {
                    let trimmed = line
                        .trim()
                        .trim_matches(|c| c == '"' || c == ',' || c == '(' || c == ')');
                    if trimmed.is_empty() {
                        continue;
                    }
                    if trimmed.to_ascii_lowercase().starts_with("zh") {
                        return UiLang::Zh;
                    } else {
                        return UiLang::En;
                    }
                }
            }
        }
    }
    for key in [
        "SANCTUARY_LANG",
        "LC_ALL",
        "LC_MESSAGES",
        "LANG",
        "LANGUAGE",
    ] {
        if let Ok(val) = std::env::var(key) {
            let low = val.trim().to_ascii_lowercase();
            if low.is_empty() || low == "c" || low == "posix" {
                continue;
            }
            let first = low.split(':').next().unwrap_or(&low);
            if first.starts_with("zh") {
                return UiLang::Zh;
            }
            return UiLang::En;
        }
    }
    UiLang::En
}

/// 规范化 `setting.json` 中的 `language` 配置项（`"auto"` / `"zh"` / `"en"`）。
pub fn normalize_language_setting(raw: &str) -> &'static str {
    let low = raw.trim().to_ascii_lowercase();
    if low.starts_with("zh") || low == "chinese" || low == "中文" {
        "zh"
    } else if low.starts_with("en") || low == "english" {
        "en"
    } else {
        "auto"
    }
}

/// 读取当前 `setting.json` 中的原始 `language` 设置（规范化为 `"auto"` / `"zh"` / `"en"`）。
pub fn setting_language_raw() -> String {
    let path = setting_json_path();
    if let Ok(content) = std::fs::read_to_string(&path) {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&content) {
            if let Some(raw) = val.get("language").and_then(|v| v.as_str()) {
                return normalize_language_setting(raw).to_string();
            }
        }
    }
    "auto".to_string()
}

/// 返回当前生效的界面与命令行语言（优先使用 `setting.json` 的 `language`，为 `auto` 时跟随系统首选语言）。
pub fn effective_ui_lang() -> UiLang {
    match setting_language_raw().as_str() {
        "zh" => UiLang::Zh,
        "en" => UiLang::En,
        _ => detect_system_ui_lang(),
    }
}

/// 将 `language`（`"auto"` / `"zh"` / `"en"`）持久化写入 `setting.json`，保留其他配置项不变。
pub fn set_setting_language(raw: &str) -> Result<String, String> {
    let normalized = normalize_language_setting(raw).to_string();
    ensure_default_config_files();
    let path = setting_json_path();
    let text = std::fs::read_to_string(&path).unwrap_or_else(|_| DEFAULT_SETTING_JSON.to_string());
    let mut root: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&text)
        .unwrap_or_else(|_| serde_json::from_str(DEFAULT_SETTING_JSON).unwrap_or_default());
    root.insert(
        "language".to_string(),
        serde_json::Value::String(normalized.clone()),
    );
    let pretty = serde_json::to_string_pretty(&serde_json::Value::Object(root))
        .map_err(|e| format!("序列化 setting.json 失败: {}", e))?;
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::write(&path, format!("{}\n", pretty))
        .map_err(|e| format!("写入 {:?} 失败: {}", path, e))?;
    Ok(normalized)
}

/// 规范化站点公开地址字符串（去除首尾空白和尾部斜杠，缺省协议时补全 `https`）。
pub fn normalize_site_url(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some((scheme, _)) = trimmed.split_once("://") {
        if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") {
            return trimmed.to_string();
        }
    }
    format!("{}://{}", "https", trimmed)
}

/// 返回配置在 `setting.json` 中的规范站点 Origin，未配置时返回空字符串。
pub fn site_origin() -> String {
    normalize_site_url(&load_app_setting_fresh().site_url)
}

/// 从 URL 中提取规范化小写主机名（不含协议、端口与路径）。
pub fn extract_host_from_url(raw: &str) -> Option<String> {
    let norm = normalize_site_url(raw);
    if norm.is_empty() {
        return None;
    }
    let (_, rest) = norm.split_once("://")?;
    let authority = rest.split('/').next()?.trim();
    if authority.is_empty() {
        return None;
    }
    let host = if authority.starts_with('[') {
        authority.split(']').next()?.trim_start_matches('[')
    } else {
        authority.split(':').next()?
    };
    if host.is_empty() {
        None
    } else {
        Some(host.to_ascii_lowercase())
    }
}

/// 从 `site_url` 中提取主机名（不含协议与端口），未配置时返回 `None`。
pub fn canonical_host() -> Option<String> {
    extract_host_from_url(&site_origin())
}

/// 当 `site_url` 主机名以 `www.` 开头时，返回需要 301 重定向到规范域名的裸域。
pub fn apex_redirect_host() -> Option<String> {
    let host = canonical_host()?;
    host.strip_prefix("www.")
        .filter(|h| !h.is_empty())
        .map(str::to_string)
}

/// 返回配置的博主用户名（留空时回退为 `"owner"`）。
pub fn owner_username() -> &'static str {
    let name = app_setting().owner_username.trim();
    if name.is_empty() { "owner" } else { name }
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
    offset
        .from_local_datetime(&dt)
        .single()
        .map(|x| x.timestamp())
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
    let s = load_app_setting_fresh()
        .qzone_media_album_name
        .trim()
        .to_string();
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
    load_app_setting_fresh()
        .qzone_chromium_path
        .trim()
        .to_string()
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
            let in_cfg = crate::paths::config_dir().join(&p);
            if in_cfg.exists() {
                in_cfg
            } else {
                app_base_dir().join(p)
            }
        }
    };
    Some((resolve(cert_raw), resolve(key_raw)))
}

/// 返回服务监听的 IPv4 地址（留空时回退为 [`SERVER_HOST`]）。
/// 返回当前启用的网页 `.style` 样式组件包名称（默认 `"Material-Design-3"`）。
pub fn style_pack() -> String {
    let raw = app_setting().style_pack.trim();
    if raw.is_empty() {
        crate::web::style_pack::DEFAULT_STYLE_PACK.to_string()
    } else {
        raw.to_string()
    }
}

pub fn server_host() -> String {
    let h = app_setting().server_host.trim();
    if h.is_empty() {
        SERVER_HOST.to_string()
    } else {
        h.to_string()
    }
}

/// 返回服务监听端口（`0` 时回退为 [`SERVER_PORT`]）。
pub fn server_port() -> u16 {
    let p = app_setting().server_port;
    if p == 0 { SERVER_PORT } else { p }
}

/// 返回是否启用 IPv6 监听。
pub fn enable_ipv6() -> bool {
    app_setting().enable_ipv6
}

/// 返回是否启用音乐曲库与播放接口。
pub fn enable_music() -> bool {
    app_setting().enable_music
}

/// 返回是否启用 X / QQ 空间同步功能。
pub fn enable_sync() -> bool {
    app_setting().enable_sync
}

/// 返回是否启用通过 X 登录与绑定功能（支持热更新）。
pub fn enable_x_login() -> bool {
    load_app_setting_fresh().enable_x_login
}

/// 返回拼接后的 IPv4 监听地址（`host:port`）。
pub fn bind_addr() -> String {
    format!("{}:{}", server_host(), server_port())
}

/// 返回全局普通请求体字节上限（至少 1 MiB）。
pub fn max_body_bytes() -> usize {
    app_setting().max_body_mb.max(1).saturating_mul(1024 * 1024)
}

/// 返回媒体/音乐/后台文件上传字节上限（至少 1 MiB）。
pub fn max_upload_bytes() -> usize {
    app_setting()
        .max_upload_mb
        .max(1)
        .saturating_mul(1024 * 1024)
}

/// 返回是否启用 HTML 响应压缩。
pub fn enable_html_minify() -> bool {
    app_setting().enable_html_minify
}

/// 返回是否启用 Brotli / Gzip 文本响应压缩。
pub fn enable_compression() -> bool {
    app_setting().enable_compression
}

/// 返回是否启用应用层反 DDoS 中间件。
pub fn ddos_enabled() -> bool {
    app_setting().ddos_enabled
}

/// 返回全局非 WebSocket 最大并发请求数（至少 1）。
pub fn ddos_max_concurrent() -> usize {
    app_setting().ddos_max_concurrent.max(1)
}

/// 返回单 IP 全局分桶限流规则 `(max_req, window_secs)`。
pub fn ddos_global_rule() -> (u32, u64) {
    let s = app_setting();
    (
        s.ddos_global_max_req.max(1),
        s.ddos_global_window_secs.max(1),
    )
}

/// 返回单 IP 认证接口分桶限流规则 `(max_req, window_secs)`。
pub fn ddos_auth_rule() -> (u32, u64) {
    let s = app_setting();
    (s.ddos_auth_max_req.max(1), s.ddos_auth_window_secs.max(1))
}

/// 返回单 IP 写入/上传接口分桶限流规则 `(max_req, window_secs)`。
pub fn ddos_write_rule() -> (u32, u64) {
    let s = app_setting();
    (s.ddos_write_max_req.max(1), s.ddos_write_window_secs.max(1))
}

/// 返回触发短期封禁的连续超限次数（至少 1）。
pub fn ddos_ban_strikes() -> u8 {
    app_setting().ddos_ban_strikes.max(1)
}

/// 返回反 DDoS 短期封禁时长（秒，至少 1）。
pub fn ddos_ban_secs() -> u64 {
    app_setting().ddos_ban_secs.max(1)
}

/// 返回访客反刷屏 1 分钟阈值（`<= 0` 关闭该项检测，支持热更新）。
pub fn spam_max_per_min() -> i64 {
    load_app_setting_fresh().spam_max_per_min
}

/// 返回访客反刷屏 5 分钟阈值（`<= 0` 关闭该项检测，支持热更新）。
pub fn spam_max_per_5min() -> i64 {
    load_app_setting_fresh().spam_max_per_5min
}

/// 返回访客反刷屏自动禁言时长（秒，最小 `60`，支持热更新）。
pub fn spam_mute_secs() -> i64 {
    load_app_setting_fresh().spam_mute_secs.max(60)
}

/// 返回 X 自动同步轮询间隔（秒，最小 `10`，支持热更新）。
pub fn x_sync_interval_secs() -> u64 {
    load_app_setting_fresh().x_sync_interval_secs.max(10)
}

/// 返回 QQ 空间自动同步轮询间隔（秒，最小 `60`，支持热更新）。
pub fn qzone_sync_interval_secs() -> u64 {
    load_app_setting_fresh().qzone_sync_interval_secs.max(60)
}

/// 返回 NTP 校时服务器列表（为空时回退为默认列表，支持热更新）。
pub fn ntp_servers() -> Vec<String> {
    let list: Vec<String> = load_app_setting_fresh()
        .ntp_servers
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if list.is_empty() {
        default_ntp_servers()
    } else {
        list
    }
}

/// 返回 NTP 校时轮询间隔（秒，最小 `60`，支持热更新）。
pub fn ntp_sync_interval_secs() -> u64 {
    load_app_setting_fresh().ntp_sync_interval_secs.max(60)
}

/// 返回额外允许 `/api/ext_img` 代理的外链图片域名列表（支持热更新）。
pub fn ext_img_allowed_hosts() -> Vec<String> {
    load_app_setting_fresh()
        .ext_img_allowed_hosts
        .into_iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

/// 返回 OBS RTMP 推流监听端口（`0` 表示禁用）。
pub fn live_rtmp_port() -> u16 {
    app_setting().live_rtmp_port
}

/// 返回 OBS SRT (UDP) 推流监听端口（`0` 表示禁用）。
pub fn live_srt_port() -> u16 {
    app_setting().live_srt_port
}

/// 返回 OBS RTMP / SRT 推流密钥（若未单独配置则回退使用 `owner_secret`，支持热更新）。
pub fn live_stream_key() -> String {
    let custom = load_app_setting_fresh().live_stream_key.trim().to_string();
    if !custom.is_empty() {
        custom
    } else {
        owner_secret().to_string()
    }
}

/// 返回 SQLite 自动定时热备份间隔（小时，`0` 表示关闭）。
pub fn db_backup_interval_hours() -> u64 {
    app_setting().db_backup_interval_hours
}

/// 返回 SQLite 热备份默认保留的最新快照份数（`0` 表示不自动清理，支持热更新）。
pub fn db_backup_keep_latest() -> usize {
    load_app_setting_fresh().db_backup_keep_latest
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
    if parts.contains(&"music") && parts.contains(&"163") {
        return "网易云音乐".into();
    }
    if parts.contains(&"y") && parts.contains(&"qq") {
        return "QQ音乐".into();
    }
    if parts.contains(&"qzone") && parts.contains(&"qq") {
        return "QQ空间".into();
    }
    if parts.contains(&"mail") && parts.contains(&"qq") {
        return "QQ邮箱".into();
    }
    if parts.contains(&"music") && parts.contains(&"apple") {
        return "Apple Music".into();
    }
    if parts.contains(&"huggingface") {
        return "Hugging Face".into();
    }
    if parts.contains(&"stackoverflow") {
        return "StackOverflow".into();
    }
    if parts.contains(&"oschina") {
        return "OSChina".into();
    }
    if parts.contains(&"leetcode") {
        return "LeetCode".into();
    }
    if parts.contains(&"codeforces") {
        return "Codeforces".into();
    }
    if parts.contains(&"atcoder") {
        return "AtCoder".into();
    }
    if parts.contains(&"steampowered") || parts.contains(&"steamcommunity") {
        return "Steam".into();
    }
    if parts.contains(&"mihoyo") || parts.contains(&"miyoushe") {
        return "米游社".into();
    }
    if parts.contains(&"soundcloud") {
        return "SoundCloud".into();
    }
    if parts.contains(&"wordpress") {
        return "WordPress".into();
    }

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
                eprintln!("[Config] 解析 {:?} 失败: {}", path, e);
                ZoneSetting::default()
            }
        },
        Err(e) => {
            eprintln!("[Config] 读取 {:?} 失败: {}", path, e);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn make_url(host: &str, path: &str) -> String {
        format!("{}://{}{}", "https", host, path)
    }

    #[test]
    fn default_templates_parse_cleanly() {
        let app: AppSetting = serde_json::from_str(DEFAULT_SETTING_JSON)
            .expect("DEFAULT_SETTING_JSON should deserialize");
        assert_eq!(app.owner_username, "owner_name");
        assert_eq!(app.site_url, "");

        let zone: ZoneSetting = toml::from_str(DEFAULT_ZONE_SETTING_TOML)
            .expect("DEFAULT_ZONE_SETTING_TOML should deserialize");
        assert_eq!(zone.normalized_moment_card_style(), "rain");
        assert_eq!(zone.socials.len(), 1);
    }

    #[test]
    fn parse_yyyymmdd_handles_valid_and_invalid_dates() {
        assert_eq!(parse_yyyymmdd_to_ts("20240101"), Some(1_704_038_400));
        assert_eq!(parse_yyyymmdd_to_ts(" 20240101 "), Some(1_704_038_400));
        assert_eq!(parse_yyyymmdd_to_ts("2024-01-01"), None);
        assert_eq!(parse_yyyymmdd_to_ts("20241301"), None);
        assert_eq!(parse_yyyymmdd_to_ts(""), None);
    }

    #[test]
    fn normalize_site_url_and_host_extraction() {
        let host = ["www", "example", "com"].join(".");
        let bare = ["example", "com"].join(".");
        assert_eq!(normalize_site_url(""), "");
        assert_eq!(
            normalize_site_url(&make_url(&host, "/")),
            make_url(&host, "")
        );
        assert_eq!(
            normalize_site_url(&format!("{}/", bare)),
            make_url(&bare, "")
        );
        assert_eq!(
            extract_host_from_url(&make_url(&format!("{}:8443", host.to_uppercase()), "/path")),
            Some(host)
        );
        assert_eq!(extract_host_from_url(""), None);
    }

    #[test]
    fn resolve_social_names_matches_known_platforms() {
        let gh = ["github", "com"].join(".");
        let xh = ["x", "com"].join(".");
        let netease = ["music", "163", "com"].join(".");
        let tg = ["t", "me"].join(".");
        let org = ["example", "org"].join(".");
        assert_eq!(
            resolve_social_name_from_url(&make_url(&gh, "/rust-lang")),
            "GitHub"
        );
        assert_eq!(
            resolve_social_name_from_url(&make_url(&xh, "/rustlang")),
            "X"
        );
        assert_eq!(
            resolve_social_name_from_url(&make_url(&netease, "/#/user")),
            "网易云音乐"
        );
        assert_eq!(resolve_social_name_from_url("mailto:hi@example"), "Email");
        assert_eq!(
            resolve_social_name_from_url(&make_url(&tg, "/channel")),
            "Telegram"
        );
        assert_eq!(
            resolve_social_name_from_url(&make_url(&org, "/feed.xml")),
            "RSS"
        );
    }

    #[test]
    fn zone_setting_helpers_work() {
        let xh = ["x", "com"].join(".");
        assert_eq!(ZoneSetting::normalize_card_style("樱落"), "sakura");
        assert_eq!(ZoneSetting::normalize_card_style("STARS"), "stars");
        assert_eq!(ZoneSetting::normalize_card_style("unknown"), "default");

        let mut zone = ZoneSetting::default();
        assert_eq!(zone.display_blog_name(), "Sanctuary");
        assert_eq!(zone.display_owner_name(), "博主");
        zone.socials.push(SocialLink {
            name: String::new(),
            url: make_url(&xh, "/home"),
        });
        zone.socials.push(SocialLink {
            name: String::new(),
            url: make_url(&xh, "/alice_dev?s=20"),
        });
        assert_eq!(zone.owner_x_username(), Some("alice_dev".into()));
    }

    #[test]
    fn app_setting_default_template_and_empty_json_parse() {
        let from_template: AppSetting =
            serde_json::from_str(DEFAULT_SETTING_JSON).expect("DEFAULT_SETTING_JSON must parse");
        assert_eq!(from_template.server_host, SERVER_HOST);
        assert_eq!(from_template.server_port, SERVER_PORT);
        assert!(from_template.enable_ipv6);
        assert_eq!(from_template.max_body_mb, 10);
        assert_eq!(from_template.max_upload_mb, 512);
        assert!(from_template.ddos_enabled);
        assert_eq!(from_template.ntp_servers.len(), 4);

        let from_empty: AppSetting =
            serde_json::from_str("{}").expect("empty JSON must deserialize with defaults");
        assert_eq!(from_empty.server_host, SERVER_HOST);
        assert_eq!(from_empty.server_port, SERVER_PORT);
        assert_eq!(from_empty.ddos_ban_strikes, 5);
        assert_eq!(from_empty.ddos_ban_secs, 300);
        assert_eq!(from_empty.spam_mute_secs, 7200);
        assert_eq!(from_empty.x_sync_interval_secs, 180);
        assert_eq!(from_empty.qzone_sync_interval_secs, 1800);
        assert_eq!(from_empty.ntp_sync_interval_secs, 900);
    }
}
