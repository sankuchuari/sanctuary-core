//! `setting.json` 与 `owner_source/zone_setting.toml` 表单字段元数据及读写逻辑。

use crate::config::{self, AppSetting, SocialLink, ZoneSetting};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FieldValueKind {
    String,
    Bool,
    I64,
    U64,
    U16,
    Usize,
    U8,
    StringList,
    JsonRaw,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LanguageChoice {
    Auto,
    Zh,
    En,
}

impl LanguageChoice {
    pub(super) fn from_setting(raw: &str) -> Self {
        match config::normalize_language_setting(raw) {
            "zh" => Self::Zh,
            "en" => Self::En,
            _ => Self::Auto,
        }
    }

    pub(super) fn as_setting(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Zh => "zh",
            Self::En => "en",
        }
    }
}

pub(super) fn hue_preset_display(name: &str, is_zh: bool) -> &str {
    if is_zh {
        return name;
    }
    match name {
        "默认琥珀" => "Default Amber",
        "矢车菊蓝" => "Cornflower Blue",
        "樱花粉" => "Sakura Pink",
        "翡翠绿" => "Emerald Green",
        "薰衣草紫" => "Lavender",
        "珊瑚红" => "Coral Red",
        "青瓷青" => "Celadon",
        "深海靛" => "Deep Indigo",
        other => other,
    }
}

#[derive(Debug, Clone)]
pub(super) struct ConfigField {
    pub(super) key: String,
    pub(super) desc: String,
    pub(super) desc_en: String,
    pub(super) kind: FieldValueKind,
    pub(super) value: String,
}

impl ConfigField {
    pub(super) fn desc_for(&self, is_zh: bool) -> &str {
        if is_zh || self.desc_en.is_empty() {
            &self.desc
        } else {
            &self.desc_en
        }
    }
}


const APP_SETTING_SCHEMA: &[(&str, &str, &str, FieldValueKind)] = &[
    (
        "language",
        "界面与命令行显示语言（auto 跟随系统 / zh 中文 / en English）",
        "UI & CLI display language (auto / zh / en)",
        FieldValueKind::String,
    ),
    (
        "site_url",
        "站点规范公开地址（留空则按请求 Host 动态推导）",
        "Canonical public site URL (empty = infer from Host)",
        FieldValueKind::String,
    ),
    (
        "style_pack",
        "网页 .style 样式组件包名称（位于 styles/ 目录，修改后需重启生效）",
        "Web .style pack name under styles/ (restart required)",
        FieldValueKind::String,
    ),
    (
        "server_host",
        "IPv4 服务监听地址（修改后需重启生效）",
        "IPv4 listen address (restart required)",
        FieldValueKind::String,
    ),
    (
        "server_port",
        "HTTP / HTTPS 监听端口（修改后需重启生效）",
        "HTTP / HTTPS listen port (restart required)",
        FieldValueKind::U16,
    ),
    (
        "enable_ipv6",
        "启用 IPv6 双栈监听（true / false，重启生效）",
        "Enable IPv6 dual-stack listening (restart required)",
        FieldValueKind::Bool,
    ),
    (
        "enable_music",
        "启用音乐曲库与播放功能（true / false，重启生效）",
        "Enable music library and streaming (restart required)",
        FieldValueKind::Bool,
    ),
    (
        "enable_sync",
        "启用 X / QQ 空间同步功能（true / false，重启生效）",
        "Enable X / QZone sync loops (restart required)",
        FieldValueKind::Bool,
    ),
    (
        "enable_x_login",
        "启用通过 X (Supabase OAuth) 登录与绑定（true / false）",
        "Enable X (Supabase OAuth) login and binding",
        FieldValueKind::Bool,
    ),
    (
        "owner_username",
        "博主登录用户名（修改后需重启生效）",
        "Owner login username (restart required)",
        FieldValueKind::String,
    ),
    (
        "owner_secret",
        "管理与推流鉴权密钥（修改后需重启生效）",
        "Admin & stream authentication secret (restart required)",
        FieldValueKind::String,
    ),
    (
        "tls_cert_path",
        "TLS 证书 PEM 文件路径（与私钥同时填写启用 HTTPS）",
        "TLS certificate PEM path (enables HTTPS with key)",
        FieldValueKind::String,
    ),
    (
        "tls_key_path",
        "TLS 私钥 PEM 文件路径（修改后需重启生效）",
        "TLS private key PEM path (restart required)",
        FieldValueKind::String,
    ),
    (
        "max_body_mb",
        "普通请求体大小上限（MB，重启生效）",
        "Max request body size in MB (restart required)",
        FieldValueKind::Usize,
    ),
    (
        "max_upload_mb",
        "媒体与音乐上传大小上限（MB，重启生效）",
        "Max media/music upload size in MB (restart required)",
        FieldValueKind::Usize,
    ),
    (
        "enable_html_minify",
        "启用 HTML 响应压缩（true / false，重启生效）",
        "Enable HTML minification (restart required)",
        FieldValueKind::Bool,
    ),
    (
        "enable_compression",
        "启用 Brotli / Gzip 文本压缩（true / false，重启生效）",
        "Enable Brotli / Gzip compression (restart required)",
        FieldValueKind::Bool,
    ),
    (
        "ddos_enabled",
        "启用应用层反 DDoS 限流保护（true / false，重启生效）",
        "Enable application-layer anti-DDoS rate limiting (restart required)",
        FieldValueKind::Bool,
    ),
    (
        "ddos_max_concurrent",
        "全局非 WebSocket 最大并发请求数（重启生效）",
        "Max global concurrent non-WS requests (restart required)",
        FieldValueKind::Usize,
    ),
    (
        "ddos_global_max_req",
        "单 IP 全局限流窗口内最大请求数（重启生效）",
        "Max global requests per IP per window (restart required)",
        FieldValueKind::U64,
    ),
    (
        "ddos_global_window_secs",
        "单 IP 全局限流窗口时长（秒，重启生效）",
        "Global rate-limit window in seconds (restart required)",
        FieldValueKind::U64,
    ),
    (
        "ddos_auth_max_req",
        "单 IP 认证接口窗口内最大请求数（重启生效）",
        "Max auth requests per IP per window (restart required)",
        FieldValueKind::U64,
    ),
    (
        "ddos_auth_window_secs",
        "单 IP 认证接口限流窗口时长（秒，重启生效）",
        "Auth rate-limit window in seconds (restart required)",
        FieldValueKind::U64,
    ),
    (
        "ddos_write_max_req",
        "单 IP 写入/上传接口窗口内最大请求数（重启生效）",
        "Max write/upload requests per IP per window (restart required)",
        FieldValueKind::U64,
    ),
    (
        "ddos_write_window_secs",
        "单 IP 写入/上传限流窗口时长（秒，重启生效）",
        "Write/upload rate-limit window in seconds (restart required)",
        FieldValueKind::U64,
    ),
    (
        "ddos_ban_strikes",
        "连续超限触发短期封禁的次数（重启生效）",
        "Consecutive strikes before temp ban (restart required)",
        FieldValueKind::U8,
    ),
    (
        "ddos_ban_secs",
        "反 DDoS 短期封禁时长（秒，重启生效）",
        "Temporary ban duration in seconds (restart required)",
        FieldValueKind::U64,
    ),
    (
        "spam_max_per_min",
        "访客反刷屏：1 分钟最大发言条数（<=0 关闭）",
        "Anti-spam: max posts per minute (<=0 disables)",
        FieldValueKind::I64,
    ),
    (
        "spam_max_per_5min",
        "访客反刷屏：5 分钟最大发言条数（<=0 关闭）",
        "Anti-spam: max posts per 5 minutes (<=0 disables)",
        FieldValueKind::I64,
    ),
    (
        "spam_mute_secs",
        "访客触发反刷屏后的自动禁言时长（秒）",
        "Anti-spam auto-mute duration in seconds",
        FieldValueKind::I64,
    ),
    (
        "ntp_servers",
        "NTP 校时服务器列表（每行一个地址）",
        "NTP server list (one host per line)",
        FieldValueKind::StringList,
    ),
    (
        "ntp_sync_interval_secs",
        "NTP 校时轮询间隔（秒，最小 60）",
        "NTP sync interval in seconds (min 60)",
        FieldValueKind::U64,
    ),
    (
        "ext_img_allowed_hosts",
        "外链图片代理白名单域名（每行一个，.开头为后缀匹配）",
        "Allowed external image proxy hosts (one per line; leading . = suffix)",
        FieldValueKind::StringList,
    ),
    (
        "live_rtmp_port",
        "OBS RTMP 推流监听端口（0 禁用，重启生效）",
        "OBS RTMP ingest port (0 disables, restart required)",
        FieldValueKind::U16,
    ),
    (
        "live_srt_port",
        "OBS SRT (UDP) 推流监听端口（0 禁用，重启生效）",
        "OBS SRT (UDP) ingest port (0 disables, restart required)",
        FieldValueKind::U16,
    ),
    (
        "live_stream_key",
        "OBS RTMP / SRT 推流密钥（留空回退 owner_secret）",
        "OBS RTMP/SRT stream key (empty = owner_secret)",
        FieldValueKind::String,
    ),
    (
        "supabase_url",
        "Supabase 项目地址（用于 X OAuth，留空关闭）",
        "Supabase project URL for X OAuth (empty disables)",
        FieldValueKind::String,
    ),
    (
        "supabase_publishable_key",
        "Supabase Publishable Key（留空关闭）",
        "Supabase Publishable Key (empty disables)",
        FieldValueKind::String,
    ),
    (
        "x_username",
        "博主 X (Twitter) 用户名",
        "Owner X (Twitter) username",
        FieldValueKind::String,
    ),
    (
        "x_bearer_token",
        "X API Bearer Token",
        "X API Bearer Token",
        FieldValueKind::String,
    ),
    (
        "x_rss_url",
        "X RSS 同步地址",
        "X RSS feed URL",
        FieldValueKind::String,
    ),
    (
        "x_max_results",
        "单次 X 同步最大条数（0 不限，负数关闭）",
        "Max X items per sync (0 = unlimited, <0 disables)",
        FieldValueKind::I64,
    ),
    (
        "x_since_date",
        "X 同步起始日期（YYYYMMDD）",
        "X sync start date (YYYYMMDD)",
        FieldValueKind::String,
    ),
    (
        "x_sync_interval_secs",
        "X 自动同步间隔（秒，最小 10）",
        "X auto-sync interval in seconds (min 10)",
        FieldValueKind::U64,
    ),
    (
        "qq_number",
        "QQ 空间同步账号",
        "QZone sync QQ account",
        FieldValueKind::String,
    ),
    (
        "qq_password",
        "QQ 空间同步密码",
        "QZone sync password",
        FieldValueKind::String,
    ),
    (
        "qzone_chromium_path",
        "QQ 空间同步 Chromium 路径（留空自动探测）",
        "Chromium binary path for QZone sync (empty = auto)",
        FieldValueKind::String,
    ),
    (
        "qzone_base_url",
        "QQ 空间基础 URL",
        "QZone base URL",
        FieldValueKind::String,
    ),
    (
        "qzone_moments_max",
        "QQ 空间说说同步上限（0 不限，负数关闭）",
        "Max QZone moments per sync (0 = unlimited, <0 disables)",
        FieldValueKind::I64,
    ),
    (
        "qzone_diaries_max",
        "QQ 空间日志同步上限（0 不限，负数关闭）",
        "Max QZone diaries per sync (0 = unlimited, <0 disables)",
        FieldValueKind::I64,
    ),
    (
        "qzone_albums_max",
        "QQ 空间相册同步上限（0 不限，负数关闭）",
        "Max QZone albums per sync (0 = unlimited, <0 disables)",
        FieldValueKind::I64,
    ),
    (
        "qzone_since_date",
        "QQ 空间同步起始日期（YYYYMMDD）",
        "QZone sync start date (YYYYMMDD)",
        FieldValueKind::String,
    ),
    (
        "qzone_media_album_name",
        "QQ 空间私密媒体相册名称",
        "QZone private media album name",
        FieldValueKind::String,
    ),
    (
        "qzone_sync_interval_secs",
        "QQ 空间自动同步间隔（秒，最小 60）",
        "QZone auto-sync interval in seconds (min 60)",
        FieldValueKind::U64,
    ),
];

pub(super) fn load_app_setting_fields() -> Vec<ConfigField> {
    let path = config::setting_json_path();
    let raw_map: serde_json::Map<String, serde_json::Value> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_else(|| {
            serde_json::to_value(AppSetting::default())
                .ok()
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default()
        });

    let defaults_map = serde_json::to_value(AppSetting::default())
        .ok()
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();

    let mut fields = Vec::with_capacity(APP_SETTING_SCHEMA.len());
    for &(key, desc, desc_en, kind) in APP_SETTING_SCHEMA {
        let val = raw_map.get(key).or_else(|| defaults_map.get(key));
        let text = match (kind, val) {
            (FieldValueKind::String, Some(serde_json::Value::String(s))) => s.clone(),
            (FieldValueKind::Bool, Some(serde_json::Value::Bool(b))) => b.to_string(),
            (
                FieldValueKind::I64
                | FieldValueKind::U64
                | FieldValueKind::U16
                | FieldValueKind::Usize
                | FieldValueKind::U8,
                Some(serde_json::Value::Number(n)),
            ) => n.to_string(),
            (FieldValueKind::StringList, Some(serde_json::Value::Array(arr))) => arr
                .iter()
                .filter_map(|x| x.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            (_, Some(v)) => serde_json::to_string_pretty(v).unwrap_or_default(),
            (_, None) => String::new(),
        };
        fields.push(ConfigField {
            key: key.to_string(),
            desc: desc.to_string(),
            desc_en: desc_en.to_string(),
            kind,
            value: text,
        });
    }

    for (k, v) in &raw_map {
        if !APP_SETTING_SCHEMA.iter().any(|(sk, _, _, _)| sk == k) {
            fields.push(ConfigField {
                key: k.clone(),
                desc: "自定义扩展配置项（JSON 值）".to_string(),
                desc_en: "Custom extension field (JSON value)".to_string(),
                kind: FieldValueKind::JsonRaw,
                value: serde_json::to_string_pretty(v).unwrap_or_default(),
            });
        }
    }
    fields
}

pub(super) fn save_app_setting_fields(fields: &[ConfigField]) -> Result<(), String> {
    let mut map = serde_json::Map::new();
    for f in fields {
        let trimmed = f.value.trim();
        let jv = match f.kind {
            FieldValueKind::String => serde_json::Value::String(f.value.clone()),
            FieldValueKind::Bool => {
                let b = match trimmed.to_ascii_lowercase().as_str() {
                    "true" | "1" | "yes" | "on" => true,
                    "false" | "0" | "no" | "off" => false,
                    _ => {
                        return Err(format!(
                            "setting.json -> `{}` 需要布尔值 true / false",
                            f.key
                        ));
                    }
                };
                serde_json::Value::Bool(b)
            }
            FieldValueKind::I64 => {
                let n: i64 = trimmed
                    .parse()
                    .map_err(|_| format!("setting.json -> `{}` 需要整数", f.key))?;
                serde_json::Value::Number(n.into())
            }
            FieldValueKind::U64 => {
                let n: u64 = trimmed
                    .parse()
                    .map_err(|_| format!("setting.json -> `{}` 需要非负整数", f.key))?;
                serde_json::Value::Number(n.into())
            }
            FieldValueKind::U16 => {
                let n: u16 = trimmed
                    .parse()
                    .map_err(|_| format!("setting.json -> `{}` 需要 0..65535 整数", f.key))?;
                serde_json::Value::Number(n.into())
            }
            FieldValueKind::Usize => {
                let n: usize = trimmed
                    .parse()
                    .map_err(|_| format!("setting.json -> `{}` 需要非负整数", f.key))?;
                serde_json::Value::Number((n as u64).into())
            }
            FieldValueKind::U8 => {
                let n: u8 = trimmed
                    .parse()
                    .map_err(|_| format!("setting.json -> `{}` 需要 0..255 整数", f.key))?;
                serde_json::Value::Number(n.into())
            }
            FieldValueKind::StringList => {
                let items: Vec<serde_json::Value> = f
                    .value
                    .lines()
                    .flat_map(|line| line.split(','))
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| serde_json::Value::String(s.to_string()))
                    .collect();
                serde_json::Value::Array(items)
            }
            FieldValueKind::JsonRaw => serde_json::from_str::<serde_json::Value>(trimmed)
                .map_err(|e| format!("setting.json -> `{}` JSON 解析失败: {}", f.key, e))?,
        };
        map.insert(f.key.clone(), jv);
    }

    let obj = serde_json::Value::Object(map);
    let _validated: AppSetting =
        serde_json::from_value(obj.clone()).map_err(|e| format!("setting.json 校验失败: {}", e))?;
    let pretty = serde_json::to_string_pretty(&obj)
        .map_err(|e| format!("序列化 setting.json 失败: {}", e))?;
    let path = config::setting_json_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("创建目录 {:?} 失败: {}", parent, e))?;
    }
    std::fs::write(&path, format!("{}\n", pretty))
        .map_err(|e| format!("写入 {:?} 失败: {}", path, e))?;
    Ok(())
}

pub(super) fn load_zone_setting_fields() -> Vec<ConfigField> {
    let zone = config::load_zone_setting_sync();
    let socials_text = zone
        .socials
        .iter()
        .map(|s| {
            if s.name.trim().is_empty() {
                s.url.clone()
            } else {
                format!("{} | {}", s.name.trim(), s.url.trim())
            }
        })
        .collect::<Vec<_>>()
        .join("\n");

    vec![
        ConfigField {
            key: "blog_name".to_string(),
            desc: "站点名称（浏览器标题与顶栏展示）".to_string(),
            desc_en: "Site title (shown in browser title and top bar)".to_string(),
            kind: FieldValueKind::String,
            value: zone.blog_name,
        },
        ConfigField {
            key: "nickname".to_string(),
            desc: "博主对外展示昵称".to_string(),
            desc_en: "Public owner nickname".to_string(),
            kind: FieldValueKind::String,
            value: zone.nickname,
        },
        ConfigField {
            key: "avatar".to_string(),
            desc: "博主头像文件名（位于 owner_source 目录内）".to_string(),
            desc_en: "Owner avatar filename under owner_source/".to_string(),
            kind: FieldValueKind::String,
            value: zone.avatar,
        },
        ConfigField {
            key: "badge".to_string(),
            desc: "个人资料头衔徽章文字".to_string(),
            desc_en: "Profile badge text".to_string(),
            kind: FieldValueKind::String,
            value: zone.badge,
        },
        ConfigField {
            key: "bio".to_string(),
            desc: "主页个人一句话签名简介".to_string(),
            desc_en: "Short profile bio".to_string(),
            kind: FieldValueKind::String,
            value: zone.bio,
        },
        ConfigField {
            key: "moment_card_style".to_string(),
            desc: "说说卡片动态氛围主题（default / rain / snow / sakura / stars / ocean / sunshine / meadow）".to_string(),
            desc_en: "Moment card theme (default / rain / snow / sakura / stars / ocean / sunshine / meadow)".to_string(),
            kind: FieldValueKind::String,
            value: zone.moment_card_style,
        },
        ConfigField {
            key: "intro_md".to_string(),
            desc: "主页自我介绍 Markdown 正文（支持多行）".to_string(),
            desc_en: "Homepage intro Markdown content (multi-line)".to_string(),
            kind: FieldValueKind::String,
            value: zone.intro_md,
        },
        ConfigField {
            key: "socials".to_string(),
            desc: "社交链接列表（每行一条，格式：名称 | 链接 或直接填链接）".to_string(),
            desc_en: "Social links (one per line: Name | URL or URL)".to_string(),
            kind: FieldValueKind::String,
            value: socials_text,
        },
    ]
}

pub(super) fn save_zone_setting_fields(fields: &[ConfigField]) -> Result<(), String> {
    let get = |k: &str| -> String {
        fields
            .iter()
            .find(|f| f.key == k)
            .map(|f| f.value.clone())
            .unwrap_or_default()
    };

    let mut socials = Vec::new();
    for line in get("socials").lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((name, url)) = trimmed.split_once('|') {
            let u = url.trim().to_string();
            if !u.is_empty() {
                let mut n = name.trim().to_string();
                if n.is_empty() {
                    n = config::resolve_social_name_from_url(&u);
                }
                socials.push(SocialLink { name: n, url: u });
            }
        } else {
            let u = trimmed.to_string();
            let n = config::resolve_social_name_from_url(&u);
            socials.push(SocialLink { name: n, url: u });
        }
    }

    let zone = ZoneSetting {
        blog_name: get("blog_name"),
        nickname: get("nickname"),
        avatar: get("avatar"),
        badge: get("badge"),
        bio: get("bio"),
        intro_md: get("intro_md"),
        socials,
        moment_card_style: get("moment_card_style"),
    };

    let text = toml::to_string_pretty(&zone)
        .map_err(|e| format!("序列化 zone_setting.toml 失败: {}", e))?;
    let path = config::zone_setting_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("创建目录 {:?} 失败: {}", parent, e))?;
    }
    std::fs::write(&path, text).map_err(|e| format!("写入 {:?} 失败: {}", path, e))?;
    Ok(())
}
