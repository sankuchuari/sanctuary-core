//! # 原生 Material 3 服务端桌面 GUI 模块
//!
//! 直接在服务端进程内通过 `eframe` / `egui` 渲染原生桌面管理界面，不使用任何 HTTP
//! GET / POST 套壳通信：
//! - **日志**：直接订阅 [`crate::logger`] 内存环形缓冲区与实时广播流，按正常（绿）、
//!   运行错误（黄）、运行异常（红）三色规范展示；
//! - **设置**：包含 **界面设置**（日/夜间切换、与网页端一致的自定义空间色调、日志字号与
//!   自动换行，持久化到 `gui_setting.json`）与 **配置设置**（直接读写磁盘上的
//!   `setting.json` 与 `owner_source/zone_setting.toml`，支持宽窄屏自适应布局与多行自动拉长）；
//! - **关于**：简明展示运行平台、版本与版权信息，并提供系统浏览器直达 GitHub 仓库按钮。

use crate::config::{self, AppSetting, SocialLink, ZoneSetting};
use crate::logger::{self, LogEntry, MAX_LOG_HISTORY};
use egui::{
    Align, Color32, Context, FontData, FontDefinitions, FontFamily, FontId, Frame, Layout, Margin,
    Pos2, Rect, Response, RichText, Rounding, ScrollArea, Sense, Shape, Stroke, TextEdit, Ui, Vec2,
    Visuals, epaint::Mesh,
};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::broadcast;

/// Sanctuary Core 官方 GitHub 仓库地址。
pub const GITHUB_REPO_URL: &str = "https://github.com/sankuchuari/sanctuary-core";

/// 默认主题色相（与网页端自定义空间色调默认 `32°` 保持一致）。
pub const DEFAULT_HUE: f32 = 32.0;

/// 精选 Material 3 预设色相（名称, 色相角度）。
pub const HUE_PRESETS: &[(&str, f32)] = &[
    ("默认琥珀", 32.0),
    ("矢车菊蓝", 215.0),
    ("樱花粉", 340.0),
    ("翡翠绿", 150.0),
    ("薰衣草紫", 268.0),
    ("珊瑚红", 10.0),
    ("青瓷青", 184.0),
    ("深海靛", 238.0),
];

/// GUI 本地持久化配置文件名（存放在运行期根目录）。
const GUI_SETTING_FILE: &str = "gui_setting.json";

/// 原生 GUI 界面设置（持久化至 `gui_setting.json`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuiSetting {
    /// 是否启用夜间模式（默认 `false` 日间模式）。
    #[serde(default)]
    pub dark: bool,
    /// 界面主色相角度（`0.0..=360.0`，默认 `32.0`）。
    #[serde(default = "default_hue")]
    pub hue: f32,
    /// 日志字号（`10.0..=20.0`，默认 `12.0`）。
    #[serde(default = "default_log_font_size")]
    pub log_font_size: f32,
    /// 日志是否自动换行（默认 `true`）。
    #[serde(default = "default_true")]
    pub log_wrap: bool,
}

fn default_hue() -> f32 {
    DEFAULT_HUE
}

fn default_log_font_size() -> f32 {
    12.0
}

fn default_true() -> bool {
    true
}

impl Default for GuiSetting {
    fn default() -> Self {
        Self {
            dark: false,
            hue: DEFAULT_HUE,
            log_font_size: 12.0,
            log_wrap: true,
        }
    }
}

impl GuiSetting {
    fn file_path() -> PathBuf {
        config::app_base_dir().join(GUI_SETTING_FILE)
    }

    fn load() -> Self {
        let path = Self::file_path();
        let mut s = std::fs::read_to_string(&path)
            .ok()
            .and_then(|txt| serde_json::from_str::<Self>(&txt).ok())
            .unwrap_or_default();
        s.hue = s.hue.rem_euclid(360.0);
        s.log_font_size = s.log_font_size.clamp(10.0, 20.0).round();
        s
    }

    fn save(&self) {
        let path = Self::file_path();
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, json);
        }
    }
}

/// Material 3 动态色板。
#[derive(Debug, Clone, Copy)]
pub struct M3Palette {
    pub dark: bool,
    pub hue: f32,
    pub primary: Color32,
    pub on_primary: Color32,
    pub primary_container: Color32,
    pub on_primary_container: Color32,
    pub secondary_container: Color32,
    pub on_secondary_container: Color32,
    pub surface: Color32,
    pub surface_dim: Color32,
    pub surface_container: Color32,
    pub surface_container_high: Color32,
    pub on_surface: Color32,
    pub on_surface_variant: Color32,
    pub outline: Color32,
    pub outline_variant: Color32,
    pub log_info: Color32,
    pub log_warn_err: Color32,
    pub log_exception: Color32,
}

impl M3Palette {
    /// 根据色相角度（`0..=360`）与深浅模式实时生成完整 Material 3 色板。
    pub fn from_hue(hue: f32, dark: bool) -> Self {
        let h = hue.rem_euclid(360.0);
        let h_sec = (h + 24.0).rem_euclid(360.0);
        if dark {
            Self {
                dark: true,
                hue: h,
                primary: hsl(h, 0.78, 0.76),
                on_primary: hsl(h, 0.58, 0.15),
                primary_container: hsl(h, 0.40, 0.27),
                on_primary_container: hsl(h, 0.85, 0.91),
                secondary_container: hsl(h_sec, 0.22, 0.24),
                on_secondary_container: hsl(h_sec, 0.50, 0.88),
                surface: hsl(h, 0.13, 0.08),
                surface_dim: hsl(h, 0.14, 0.06),
                surface_container: hsl(h, 0.14, 0.12),
                surface_container_high: hsl(h, 0.15, 0.17),
                on_surface: Color32::from_rgb(233, 235, 241),
                on_surface_variant: Color32::from_rgb(164, 171, 186),
                outline: hsl(h, 0.14, 0.38),
                outline_variant: hsl(h, 0.15, 0.23),
                log_info: Color32::from_rgb(122, 224, 145),
                log_warn_err: Color32::from_rgb(255, 212, 102),
                log_exception: Color32::from_rgb(255, 114, 114),
            }
        } else {
            Self {
                dark: false,
                hue: h,
                primary: hsl(h, 0.68, 0.42),
                on_primary: Color32::WHITE,
                primary_container: hsl(h, 0.78, 0.90),
                on_primary_container: hsl(h, 0.62, 0.18),
                secondary_container: hsl(h_sec, 0.34, 0.88),
                on_secondary_container: hsl(h_sec, 0.42, 0.18),
                surface: hsl(h, 0.20, 0.98),
                surface_dim: hsl(h, 0.18, 0.94),
                surface_container: hsl(h, 0.20, 0.94),
                surface_container_high: hsl(h, 0.22, 0.89),
                on_surface: Color32::from_rgb(28, 29, 34),
                on_surface_variant: Color32::from_rgb(92, 97, 110),
                outline: hsl(h, 0.16, 0.62),
                outline_variant: hsl(h, 0.18, 0.83),
                log_info: Color32::from_rgb(26, 127, 55),
                log_warn_err: Color32::from_rgb(176, 114, 0),
                log_exception: Color32::from_rgb(207, 34, 46),
            }
        }
    }
}

/// 将 HSL（`h: 0..360, s: 0..1, l: 0..1`）转换为 `egui::Color32`。
pub fn hsl(h: f32, s: f32, l: f32) -> Color32 {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match ((h.rem_euclid(360.0)) as u32) / 60 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    Color32::from_rgb(
        ((r + m).clamp(0.0, 1.0) * 255.0).round() as u8,
        ((g + m).clamp(0.0, 1.0) * 255.0).round() as u8,
        ((b + m).clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}

fn apply_m3_theme(ctx: &Context, p: &M3Palette) {
    let mut visuals = if p.dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    visuals.panel_fill = p.surface;
    visuals.window_fill = p.surface_container;
    visuals.faint_bg_color = p.surface_container;
    visuals.extreme_bg_color = p.surface_dim;
    visuals.override_text_color = Some(p.on_surface);
    visuals.hyperlink_color = p.primary;
    visuals.selection.bg_fill = p.primary_container;
    visuals.selection.stroke = Stroke::new(1.0_f32, p.primary);
    visuals.window_rounding = Rounding::same(16.0);
    visuals.window_stroke = Stroke::new(1.0_f32, p.outline_variant);
    visuals.menu_rounding = Rounding::same(12.0);

    let rounding = Rounding::same(12.0);
    visuals.widgets.noninteractive.bg_fill = p.surface_container;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.outline_variant);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.on_surface);
    visuals.widgets.noninteractive.rounding = rounding;

    visuals.widgets.inactive.bg_fill = p.surface_container_high;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.outline_variant);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.on_surface);
    visuals.widgets.inactive.rounding = rounding;

    visuals.widgets.hovered.bg_fill = p.primary_container;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.2_f32, p.primary);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.on_primary_container);
    visuals.widgets.hovered.rounding = rounding;

    visuals.widgets.active.bg_fill = p.primary_container;
    visuals.widgets.active.bg_stroke = Stroke::new(1.4_f32, p.primary);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, p.on_primary_container);
    visuals.widgets.active.rounding = rounding;

    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    style.spacing.button_padding = Vec2::new(12.0, 6.0);
    style.spacing.window_margin = Margin::same(14.0);
    ctx.set_style(style);
}

fn m3_card(p: &M3Palette) -> Frame {
    Frame::none()
        .fill(p.surface_container)
        .stroke(Stroke::new(1.0_f32, p.outline_variant))
        .rounding(Rounding::same(18.0))
        .inner_margin(Margin::same(16.0))
}

fn install_cjk_fonts(ctx: &Context) {
    let candidates: &[&str] = &[
        "/System/Library/Fonts/PingFang.ttc",
        "/System/Library/Fonts/Hiragino Sans GB.ttc",
        "/System/Library/Fonts/STHeiti Medium.ttc",
        "/System/Library/Fonts/Supplemental/Songti.ttc",
        "C:\\Windows\\Fonts\\msyh.ttc",
        "C:\\Windows\\Fonts\\msyhbd.ttc",
        "C:\\Windows\\Fonts\\simhei.ttf",
        "C:\\Windows\\Fonts\\Deng.ttf",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
    ];
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            let mut fonts = FontDefinitions::default();
            fonts
                .font_data
                .insert("cjk".to_owned(), FontData::from_owned(bytes));
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, "cjk".to_owned());
            fonts
                .families
                .entry(FontFamily::Monospace)
                .or_default()
                .push("cjk".to_owned());
            ctx.set_fonts(fonts);
            return;
        }
    }
}

fn open_url_in_browser(url: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let status = std::process::Command::new("open").arg(url).spawn();
    #[cfg(target_os = "windows")]
    let status = std::process::Command::new("cmd")
        .args(["/C", "start", "", url])
        .spawn();
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    let status = std::process::Command::new("xdg-open").arg(url).spawn();

    status.map(|_| ()).map_err(|e| e.to_string())
}

fn platform_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "macOS"
    } else if cfg!(target_os = "windows") {
        "Windows"
    } else if cfg!(target_os = "linux") {
        "Linux"
    } else {
        std::env::consts::OS
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NavTab {
    Logs,
    Settings,
    About,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsSubTab {
    Appearance,
    Config,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LogLevelFilter {
    All,
    Info,
    Error,
    Exception,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FieldValueKind {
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

#[derive(Debug, Clone)]
struct ConfigField {
    key: String,
    desc: String,
    kind: FieldValueKind,
    value: String,
}

#[derive(Debug, Clone)]
enum StatusNotice {
    Ok(String),
    Err(String),
}

const APP_SETTING_SCHEMA: &[(&str, &str, FieldValueKind)] = &[
    ("site_url", "站点规范公开地址（留空则按请求 Host 动态推导）", FieldValueKind::String),
    ("server_host", "IPv4 服务监听地址（修改后需重启生效）", FieldValueKind::String),
    ("server_port", "HTTP / HTTPS 监听端口（修改后需重启生效）", FieldValueKind::U16),
    ("enable_ipv6", "启用 IPv6 双栈监听（true / false，重启生效）", FieldValueKind::Bool),
    ("owner_username", "博主登录用户名（修改后需重启生效）", FieldValueKind::String),
    ("owner_secret", "控制端与管理鉴权密钥（修改后需重启生效）", FieldValueKind::String),
    ("tls_cert_path", "TLS 证书 PEM 文件路径（与私钥同时填写启用 HTTPS）", FieldValueKind::String),
    ("tls_key_path", "TLS 私钥 PEM 文件路径（修改后需重启生效）", FieldValueKind::String),
    ("max_body_mb", "普通请求体大小上限（MB，重启生效）", FieldValueKind::Usize),
    ("max_upload_mb", "媒体与音乐上传大小上限（MB，重启生效）", FieldValueKind::Usize),
    ("enable_html_minify", "启用 HTML 响应压缩（true / false，重启生效）", FieldValueKind::Bool),
    ("enable_compression", "启用 Brotli / Gzip 文本压缩（true / false，重启生效）", FieldValueKind::Bool),
    ("ddos_enabled", "启用应用层反 DDoS 限流保护（true / false，重启生效）", FieldValueKind::Bool),
    ("ddos_max_concurrent", "全局非 WebSocket 最大并发请求数（重启生效）", FieldValueKind::Usize),
    ("ddos_global_max_req", "单 IP 全局限流窗口内最大请求数（重启生效）", FieldValueKind::U64),
    ("ddos_global_window_secs", "单 IP 全局限流窗口时长（秒，重启生效）", FieldValueKind::U64),
    ("ddos_auth_max_req", "单 IP 认证接口窗口内最大请求数（重启生效）", FieldValueKind::U64),
    ("ddos_auth_window_secs", "单 IP 认证接口限流窗口时长（秒，重启生效）", FieldValueKind::U64),
    ("ddos_write_max_req", "单 IP 写入/上传接口窗口内最大请求数（重启生效）", FieldValueKind::U64),
    ("ddos_write_window_secs", "单 IP 写入/上传限流窗口时长（秒，重启生效）", FieldValueKind::U64),
    ("ddos_ban_strikes", "连续超限触发短期封禁的次数（重启生效）", FieldValueKind::U8),
    ("ddos_ban_secs", "反 DDoS 短期封禁时长（秒，重启生效）", FieldValueKind::U64),
    ("spam_max_per_min", "访客反刷屏：1 分钟最大发言条数（<=0 关闭）", FieldValueKind::I64),
    ("spam_max_per_5min", "访客反刷屏：5 分钟最大发言条数（<=0 关闭）", FieldValueKind::I64),
    ("spam_mute_secs", "访客触发反刷屏后的自动禁言时长（秒）", FieldValueKind::I64),
    ("ntp_servers", "NTP 校时服务器列表（每行一个地址）", FieldValueKind::StringList),
    ("ntp_sync_interval_secs", "NTP 校时轮询间隔（秒，最小 60）", FieldValueKind::U64),
    ("ext_img_allowed_hosts", "外链图片代理白名单域名（每行一个，.开头为后缀匹配）", FieldValueKind::StringList),
    ("live_rtmp_port", "OBS RTMP 推流监听端口（0 禁用，重启生效）", FieldValueKind::U16),
    ("live_srt_port", "OBS SRT (UDP) 推流监听端口（0 禁用，重启生效）", FieldValueKind::U16),
    ("live_stream_key", "OBS RTMP / SRT 推流密钥（留空回退 owner_secret）", FieldValueKind::String),
    ("supabase_url", "Supabase 项目地址（用于 X OAuth，留空关闭）", FieldValueKind::String),
    ("supabase_publishable_key", "Supabase Publishable Key（留空关闭）", FieldValueKind::String),
    ("x_username", "博主 X (Twitter) 用户名", FieldValueKind::String),
    ("x_bearer_token", "X API Bearer Token", FieldValueKind::String),
    ("x_rss_url", "X RSS 同步地址", FieldValueKind::String),
    ("x_max_results", "单次 X 同步最大条数（0 不限，负数关闭）", FieldValueKind::I64),
    ("x_since_date", "X 同步起始日期（YYYYMMDD）", FieldValueKind::String),
    ("x_sync_interval_secs", "X 自动同步间隔（秒，最小 10）", FieldValueKind::U64),
    ("qq_number", "QQ 空间同步账号", FieldValueKind::String),
    ("qq_password", "QQ 空间同步密码", FieldValueKind::String),
    ("qzone_chromium_path", "QQ 空间同步 Chromium 路径（留空自动探测）", FieldValueKind::String),
    ("qzone_base_url", "QQ 空间基础 URL", FieldValueKind::String),
    ("qzone_moments_max", "QQ 空间说说同步上限（0 不限，负数关闭）", FieldValueKind::I64),
    ("qzone_diaries_max", "QQ 空间日志同步上限（0 不限，负数关闭）", FieldValueKind::I64),
    ("qzone_albums_max", "QQ 空间相册同步上限（0 不限，负数关闭）", FieldValueKind::I64),
    ("qzone_since_date", "QQ 空间同步起始日期（YYYYMMDD）", FieldValueKind::String),
    ("qzone_media_album_name", "QQ 空间私密媒体相册名称", FieldValueKind::String),
    ("qzone_sync_interval_secs", "QQ 空间自动同步间隔（秒，最小 60）", FieldValueKind::U64),
];

fn load_app_setting_fields() -> Vec<ConfigField> {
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
    for &(key, desc, kind) in APP_SETTING_SCHEMA {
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
            kind,
            value: text,
        });
    }

    for (k, v) in &raw_map {
        if !APP_SETTING_SCHEMA.iter().any(|(sk, _, _)| sk == k) {
            fields.push(ConfigField {
                key: k.clone(),
                desc: "自定义扩展配置项（JSON 值）".to_string(),
                kind: FieldValueKind::JsonRaw,
                value: serde_json::to_string_pretty(v).unwrap_or_default(),
            });
        }
    }
    fields
}

fn save_app_setting_fields(fields: &[ConfigField]) -> Result<(), String> {
    let mut map = serde_json::Map::new();
    for f in fields {
        let trimmed = f.value.trim();
        let jv = match f.kind {
            FieldValueKind::String => serde_json::Value::String(f.value.clone()),
            FieldValueKind::Bool => {
                let b = match trimmed.to_ascii_lowercase().as_str() {
                    "true" | "1" | "yes" | "on" => true,
                    "false" | "0" | "no" | "off" => false,
                    _ => return Err(format!("setting.json -> `{}` 需要布尔值 true / false", f.key)),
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
    let _validated: AppSetting = serde_json::from_value(obj.clone())
        .map_err(|e| format!("setting.json 校验失败: {}", e))?;
    let pretty = serde_json::to_string_pretty(&obj)
        .map_err(|e| format!("序列化 setting.json 失败: {}", e))?;
    let path = config::setting_json_path();
    std::fs::write(&path, format!("{}\n", pretty))
        .map_err(|e| format!("写入 {:?} 失败: {}", path, e))?;
    Ok(())
}

fn load_zone_setting_fields() -> Vec<ConfigField> {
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
            kind: FieldValueKind::String,
            value: zone.blog_name,
        },
        ConfigField {
            key: "nickname".to_string(),
            desc: "博主对外展示昵称".to_string(),
            kind: FieldValueKind::String,
            value: zone.nickname,
        },
        ConfigField {
            key: "avatar".to_string(),
            desc: "博主头像文件名（位于 owner_source 目录内）".to_string(),
            kind: FieldValueKind::String,
            value: zone.avatar,
        },
        ConfigField {
            key: "badge".to_string(),
            desc: "个人资料头衔徽章文字".to_string(),
            kind: FieldValueKind::String,
            value: zone.badge,
        },
        ConfigField {
            key: "bio".to_string(),
            desc: "主页个人一句话签名简介".to_string(),
            kind: FieldValueKind::String,
            value: zone.bio,
        },
        ConfigField {
            key: "moment_card_style".to_string(),
            desc: "说说卡片动态氛围主题（default / rain / snow / sakura / stars / ocean / sunshine / meadow）".to_string(),
            kind: FieldValueKind::String,
            value: zone.moment_card_style,
        },
        ConfigField {
            key: "intro_md".to_string(),
            desc: "主页自我介绍 Markdown 正文（支持多行）".to_string(),
            kind: FieldValueKind::String,
            value: zone.intro_md,
        },
        ConfigField {
            key: "socials".to_string(),
            desc: "社交链接列表（每行一条，格式：名称 | 链接 或直接填链接）".to_string(),
            kind: FieldValueKind::String,
            value: socials_text,
        },
    ]
}

fn save_zone_setting_fields(fields: &[ConfigField]) -> Result<(), String> {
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

struct SanctuaryGuiApp {
    gui_setting: GuiSetting,
    applied_theme_key: (bool, i32),
    active_tab: NavTab,
    settings_sub: SettingsSubTab,
    logs: VecDeque<LogEntry>,
    log_rx: broadcast::Receiver<LogEntry>,
    log_search: String,
    log_level_filter: LogLevelFilter,
    log_auto_scroll: bool,
    app_fields: Vec<ConfigField>,
    zone_fields: Vec<ConfigField>,
    config_search: String,
    config_notice: Option<StatusNotice>,
    about_notice: Option<StatusNotice>,
}

impl SanctuaryGuiApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        install_cjk_fonts(&cc.egui_ctx);
        let gui_setting = GuiSetting::load();
        let palette = M3Palette::from_hue(gui_setting.hue, gui_setting.dark);
        apply_m3_theme(&cc.egui_ctx, &palette);

        let log_rx = logger::subscribe();
        let initial_logs: VecDeque<LogEntry> = logger::recent(MAX_LOG_HISTORY).into();
        let app_fields = load_app_setting_fields();
        let zone_fields = load_zone_setting_fields();

        Self {
            applied_theme_key: (gui_setting.dark, gui_setting.hue.round() as i32),
            gui_setting,
            active_tab: NavTab::Logs,
            settings_sub: SettingsSubTab::Appearance,
            logs: initial_logs,
            log_rx,
            log_search: String::new(),
            log_level_filter: LogLevelFilter::All,
            log_auto_scroll: true,
            app_fields,
            zone_fields,
            config_search: String::new(),
            config_notice: None,
            about_notice: None,
        }
    }

    fn drain_logs(&mut self) {
        loop {
            match self.log_rx.try_recv() {
                Ok(entry) => {
                    if self.logs.back().is_some_and(|last| last.id == entry.id) {
                        continue;
                    }
                    if self.logs.len() >= MAX_LOG_HISTORY {
                        self.logs.pop_front();
                    }
                    self.logs.push_back(entry);
                }
                Err(broadcast::error::TryRecvError::Lagged(_)) => {
                    self.logs = logger::recent(MAX_LOG_HISTORY).into();
                    break;
                }
                Err(broadcast::error::TryRecvError::Empty)
                | Err(broadcast::error::TryRecvError::Closed) => break,
            }
        }
    }

    fn sync_theme_if_needed(&mut self, ctx: &Context) -> M3Palette {
        let p = M3Palette::from_hue(self.gui_setting.hue, self.gui_setting.dark);
        let key = (self.gui_setting.dark, self.gui_setting.hue.round() as i32);
        if key != self.applied_theme_key {
            apply_m3_theme(ctx, &p);
            self.applied_theme_key = key;
        }
        p
    }

    fn draw_nav_drawer(&mut self, ui: &mut Ui, p: &M3Palette) {
        ui.add_space(6.0);
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            self.nav_item(ui, p, NavTab::Logs, "日志");
            ui.add_space(4.0);
            self.nav_item(ui, p, NavTab::Settings, "设置");
            ui.add_space(4.0);
            self.nav_item(ui, p, NavTab::About, "关于");
        });
    }

    fn nav_item(&mut self, ui: &mut Ui, p: &M3Palette, tab: NavTab, label: &str) {
        let active = self.active_tab == tab;
        let desired = Vec2::new(ui.available_width(), 44.0);
        let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
        if resp.clicked() {
            self.active_tab = tab;
        }

        let painter = ui.painter();
        let rounding = Rounding::same(22.0);
        if active {
            painter.rect_filled(rect, rounding, p.secondary_container);
        } else if resp.hovered() {
            let hover_bg = if p.dark {
                Color32::from_white_alpha(14)
            } else {
                Color32::from_black_alpha(12)
            };
            painter.rect_filled(rect, rounding, hover_bg);
        }

        let fg = if active {
            p.on_secondary_container
        } else {
            p.on_surface
        };

        let icon_center = Pos2::new(rect.left() + 26.0, rect.center().y);
        match tab {
            NavTab::Logs => paint_doc_icon(painter, icon_center, 18.0, fg),
            NavTab::Settings => paint_gear_icon(painter, icon_center, 18.0, fg),
            NavTab::About => paint_info_icon(painter, icon_center, 18.0, fg),
        }

        painter.text(
            Pos2::new(rect.left() + 48.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            FontId::proportional(15.0),
            fg,
        );
    }

    fn draw_logs_page(&mut self, ui: &mut Ui, p: &M3Palette) {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("运行日志")
                    .size(20.0)
                    .strong()
                    .color(p.on_surface),
            );
            ui.add_space(8.0);
            ui.label(
                RichText::new(format!("共 {} 条", self.logs.len()))
                    .size(12.5)
                    .color(p.on_surface_variant),
            );
        });

        ui.add_space(8.0);

        // 顶部筛选与操作栏
        m3_card(p)
            .inner_margin(Margin::symmetric(12.0, 10.0))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        TextEdit::singleline(&mut self.log_search)
                            .hint_text("按标签或关键字筛选...")
                            .desired_width(180.0),
                    );

                    for (filter, title, accent) in [
                        (LogLevelFilter::All, "全部", p.primary),
                        (LogLevelFilter::Info, "正常", p.log_info),
                        (LogLevelFilter::Error, "错误", p.log_warn_err),
                        (LogLevelFilter::Exception, "异常", p.log_exception),
                    ] {
                        let selected = self.log_level_filter == filter;
                        let fill = if selected {
                            p.primary_container
                        } else {
                            p.surface_container_high
                        };
                        let text_color = if selected {
                            p.on_primary_container
                        } else {
                            accent
                        };
                        let btn = egui::Button::new(RichText::new(title).size(12.5).color(text_color))
                            .fill(fill)
                            .rounding(Rounding::same(14.0));
                        if ui.add(btn).clicked() {
                            self.log_level_filter = filter;
                        }
                    }

                    ui.separator();

                    let scroll_btn = egui::Button::new(
                        RichText::new(if self.log_auto_scroll {
                            "自动滚动: 开"
                        } else {
                            "自动滚动: 关"
                        })
                        .size(12.5),
                    )
                    .fill(if self.log_auto_scroll {
                        p.primary_container
                    } else {
                        p.surface_container_high
                    })
                    .rounding(Rounding::same(14.0));
                    if ui.add(scroll_btn).clicked() {
                        self.log_auto_scroll = !self.log_auto_scroll;
                    }

                    if ui
                        .add(
                            egui::Button::new(RichText::new("复制全部").size(12.5))
                                .rounding(Rounding::same(14.0)),
                        )
                        .clicked()
                    {
                        let all_text = self
                            .logs
                            .iter()
                            .map(LogEntry::formatted_line)
                            .collect::<Vec<_>>()
                            .join("\n");
                        ui.ctx().copy_text(all_text);
                    }

                    if ui
                        .add(
                            egui::Button::new(RichText::new("清空").size(12.5))
                                .rounding(Rounding::same(14.0)),
                        )
                        .clicked()
                    {
                        logger::clear();
                        self.logs.clear();
                    }
                });
            });

        ui.add_space(10.0);

        let query = self.log_search.trim().to_ascii_lowercase();
        let filtered: Vec<&LogEntry> = self
            .logs
            .iter()
            .filter(|entry| {
                let lvl = entry.level.to_ascii_uppercase();
                let level_ok = match self.log_level_filter {
                    LogLevelFilter::All => true,
                    LogLevelFilter::Info => lvl == "INFO",
                    LogLevelFilter::Error => lvl == "WARN" || lvl == "ERROR",
                    LogLevelFilter::Exception => {
                        lvl == "EXCEPTION" || lvl == "FATAL" || lvl == "PANIC"
                    }
                };
                if !level_ok {
                    return false;
                }
                if query.is_empty() {
                    return true;
                }
                entry.tag.to_ascii_lowercase().contains(&query)
                    || entry.message.to_ascii_lowercase().contains(&query)
                    || entry.time_str.contains(&query)
            })
            .collect();

        let log_bg = if p.dark {
            Color32::from_rgb(15, 17, 21)
        } else {
            p.surface_dim
        };

        Frame::none()
            .fill(log_bg)
            .stroke(Stroke::new(1.0_f32, p.outline_variant))
            .rounding(Rounding::same(16.0))
            .inner_margin(Margin::same(12.0))
            .show(ui, |ui| {
                let avail = ui.available_size();
                ui.set_min_size(avail);

                let scroll = if self.gui_setting.log_wrap {
                    ScrollArea::vertical()
                } else {
                    ScrollArea::both()
                };

                scroll
                    .id_salt("sanctuary_logs_scroll")
                    .auto_shrink([false, false])
                    .stick_to_bottom(self.log_auto_scroll)
                    .show(ui, |ui| {
                        let font_size = self.gui_setting.log_font_size;
                        if filtered.is_empty() {
                            ui.label(
                                RichText::new("暂无匹配的运行日志")
                                    .size(font_size)
                                    .color(p.on_surface_variant),
                            );
                            return;
                        }
                        for entry in &filtered {
                            let color = log_color_for(&entry.level, p);
                            let line = entry.formatted_line();
                            let mut label = egui::Label::new(
                                RichText::new(line)
                                    .font(FontId::monospace(font_size))
                                    .color(color),
                            )
                            .selectable(true);
                            if self.gui_setting.log_wrap {
                                label = label.wrap();
                            } else {
                                label = label.extend();
                            }
                            ui.add(label);
                        }
                    });
            });
    }

    fn draw_settings_page(&mut self, ui: &mut Ui, p: &M3Palette) {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("设置")
                    .size(20.0)
                    .strong()
                    .color(p.on_surface),
            );
            ui.add_space(12.0);
            draw_m3_segmented(
                ui,
                p,
                &mut self.settings_sub,
                &[
                    (SettingsSubTab::Appearance, "界面设置"),
                    (SettingsSubTab::Config, "配置设置"),
                ],
            );
        });

        ui.add_space(12.0);

        match self.settings_sub {
            SettingsSubTab::Appearance => self.draw_appearance_settings(ui, p),
            SettingsSubTab::Config => self.draw_config_settings(ui, p),
        }
    }

    fn draw_appearance_settings(&mut self, ui: &mut Ui, p: &M3Palette) {
        let mut changed = false;

        ScrollArea::vertical()
            .id_salt("appearance_settings_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // 1. 外观模式 + 界面色调
                m3_card(p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("外观与色调")
                            .size(16.0)
                            .strong()
                            .color(p.on_surface),
                    );
                    ui.add_space(10.0);

                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new("日 / 夜间模式")
                                .size(14.0)
                                .color(p.on_surface),
                        );
                        ui.add_space(12.0);
                        let mut is_dark = self.gui_setting.dark;
                        if draw_m3_segmented(
                            ui,
                            p,
                            &mut is_dark,
                            &[(false, "日间模式"), (true, "夜间模式")],
                        ) {
                            self.gui_setting.dark = is_dark;
                            changed = true;
                        }
                    });

                    ui.add_space(14.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new("界面色调")
                                .size(14.0)
                                .color(p.on_surface),
                        );
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(format!(
                                "{}°（与网页端自定义空间色调逻辑一致）",
                                self.gui_setting.hue.round() as i32
                            ))
                            .size(12.5)
                            .color(p.on_surface_variant),
                        );
                    });

                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        for &(name, h) in HUE_PRESETS {
                            let swatch = hsl(h, 0.72, if p.dark { 0.62 } else { 0.48 });
                            let selected = (self.gui_setting.hue - h).abs() < 2.5;
                            let (rect, resp) =
                                ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                            let painter = ui.painter();
                            painter.circle_filled(rect.center(), 11.0, swatch);
                            if selected {
                                painter.circle_stroke(
                                    rect.center(),
                                    13.5,
                                    Stroke::new(2.0_f32, p.on_surface),
                                );
                            }
                            if resp.on_hover_text(name).clicked() {
                                self.gui_setting.hue = h;
                                changed = true;
                            }
                        }
                    });

                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        let slider_w = (ui.available_width() - 96.0).clamp(160.0, 420.0);
                        if draw_hue_slider(ui, &mut self.gui_setting.hue, slider_w).changed() {
                            changed = true;
                        }
                        ui.add_space(6.0);
                        if ui
                            .add(
                                egui::Button::new(RichText::new("恢复默认").size(12.5))
                                    .rounding(Rounding::same(14.0)),
                            )
                            .clicked()
                        {
                            self.gui_setting.hue = DEFAULT_HUE;
                            changed = true;
                        }
                    });
                });

                ui.add_space(14.0);

                // 2. 日志显示设置（参考图 4：日志字号刻度滑块 + 自动换行 M3 开关）
                m3_card(p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("日志")
                                .size(16.0)
                                .strong()
                                .color(p.on_surface),
                        );
                        ui.add_space(8.0);
                        let line_w = ui.available_width().max(20.0);
                        let (r, _) = ui.allocate_exact_size(Vec2::new(line_w, 1.0), Sense::hover());
                        ui.painter().line_segment(
                            [r.left_center(), r.right_center()],
                            Stroke::new(1.0_f32, p.outline_variant),
                        );
                    });

                    ui.add_space(14.0);

                    ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(
                            Vec2::new(72.0, 28.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.label(
                                    RichText::new("日志字号")
                                        .size(14.0)
                                        .color(p.on_surface),
                                );
                            },
                        );

                        let slider_w = (ui.available_width() - 68.0).clamp(140.0, 380.0);
                        if draw_tick_slider(
                            ui,
                            p,
                            &mut self.gui_setting.log_font_size,
                            10.0,
                            20.0,
                            slider_w,
                        )
                        .changed()
                        {
                            changed = true;
                        }

                        ui.add_space(10.0);
                        ui.label(
                            RichText::new(format!("{} pt", self.gui_setting.log_font_size as i32))
                                .size(14.0)
                                .color(p.on_surface),
                        );
                    });

                    ui.add_space(12.0);

                    ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(
                            Vec2::new(72.0, 28.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.label(
                                    RichText::new("自动换行")
                                        .size(14.0)
                                        .color(p.on_surface),
                                );
                            },
                        );

                        if draw_m3_switch(ui, p, &mut self.gui_setting.log_wrap).changed() {
                            changed = true;
                        }
                    });
                });
            });

        if changed {
            self.gui_setting.save();
        }
    }

    fn draw_config_settings(&mut self, ui: &mut Ui, p: &M3Palette) {
        // 顶部操作栏
        m3_card(p)
            .inner_margin(Margin::symmetric(12.0, 10.0))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let save_btn = egui::Button::new(
                        RichText::new("保存配置")
                            .size(13.5)
                            .strong()
                            .color(p.on_primary),
                    )
                    .fill(p.primary)
                    .rounding(Rounding::same(16.0));
                    if ui.add(save_btn).clicked() {
                        match save_app_setting_fields(&self.app_fields)
                            .and_then(|_| save_zone_setting_fields(&self.zone_fields))
                        {
                            Ok(_) => {
                                logger::tagged_info(
                                    "Config",
                                    "已通过原生 GUI 保存 setting.json 与 owner_source/zone_setting.toml",
                                );
                                self.config_notice = Some(StatusNotice::Ok(
                                    "配置已保存至磁盘（端口、TLS 与反 DDoS 等启动参数需重启后生效）"
                                        .to_string(),
                                ));
                            }
                            Err(err) => {
                                logger::tagged_error("Config", format!("保存配置失败: {}", err));
                                self.config_notice = Some(StatusNotice::Err(err));
                            }
                        }
                    }

                    let reload_btn = egui::Button::new(RichText::new("重新加载").size(13.0))
                        .fill(p.surface_container_high)
                        .rounding(Rounding::same(16.0));
                    if ui.add(reload_btn).clicked() {
                        self.app_fields = load_app_setting_fields();
                        self.zone_fields = load_zone_setting_fields();
                        self.config_notice =
                            Some(StatusNotice::Ok("已从磁盘重新加载最新配置文件".to_string()));
                    }

                    ui.add(
                        TextEdit::singleline(&mut self.config_search)
                            .hint_text("筛选配置项或说明...")
                            .desired_width(200.0),
                    );
                });

                if let Some(notice) = &self.config_notice {
                    ui.add_space(6.0);
                    let (txt, color) = match notice {
                        StatusNotice::Ok(m) => (m.as_str(), p.log_info),
                        StatusNotice::Err(m) => (m.as_str(), p.log_exception),
                    };
                    ui.label(RichText::new(txt).size(12.5).color(color));
                }
            });

        ui.add_space(12.0);

        let filter = self.config_search.trim().to_ascii_lowercase();
        let avail_w = ui.available_width();
        let narrow = avail_w < 640.0;

        ScrollArea::vertical()
            .id_salt("config_settings_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // setting.json 区块
                draw_config_section(
                    ui,
                    p,
                    "setting.json",
                    &config::setting_json_path().display().to_string(),
                    &mut self.app_fields,
                    &filter,
                    narrow,
                );

                ui.add_space(16.0);

                // zone_setting.toml 区块
                draw_config_section(
                    ui,
                    p,
                    "zone_setting.toml",
                    &config::zone_setting_path().display().to_string(),
                    &mut self.zone_fields,
                    &filter,
                    narrow,
                );

                ui.add_space(16.0);
            });
    }

    fn draw_about_page(&mut self, ui: &mut Ui, p: &M3Palette) {
        ui.add_space(6.0);
        m3_card(p)
            .inner_margin(Margin::same(24.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width().min(540.0));

                ui.label(
                    RichText::new(format!("Sanctuary Core ({})", platform_label()))
                        .size(24.0)
                        .strong()
                        .color(p.on_surface),
                );
                ui.add_space(12.0);

                ui.label(
                    RichText::new(format!("版本: {}", env!("CARGO_PKG_VERSION")))
                        .size(14.5)
                        .color(p.on_surface),
                );
                ui.add_space(8.0);

                ui.label(
                    RichText::new("版权所有 © 2025-2026 Sanctuary Project (BSD-3-Clause)")
                        .size(14.0)
                        .color(p.on_surface_variant),
                );

                ui.add_space(20.0);

                let btn = egui::Button::new(
                    RichText::new("前往 GitHub 仓库  ↗")
                        .size(14.0)
                        .strong()
                        .color(p.on_primary),
                )
                .fill(p.primary)
                .rounding(Rounding::same(20.0))
                .min_size(Vec2::new(168.0, 38.0));

                if ui.add(btn).clicked() {
                    match open_url_in_browser(GITHUB_REPO_URL) {
                        Ok(_) => {
                            self.about_notice = Some(StatusNotice::Ok(format!(
                                "已在浏览器打开 {}",
                                GITHUB_REPO_URL
                            )));
                        }
                        Err(e) => {
                            logger::tagged_error("GUI", format!("打开浏览器失败: {}", e));
                            self.about_notice =
                                Some(StatusNotice::Err(format!("无法打开浏览器: {}", e)));
                        }
                    }
                }

                if let Some(notice) = &self.about_notice {
                    ui.add_space(10.0);
                    let (txt, color) = match notice {
                        StatusNotice::Ok(m) => (m.as_str(), p.log_info),
                        StatusNotice::Err(m) => (m.as_str(), p.log_exception),
                    };
                    ui.label(RichText::new(txt).size(12.5).color(color));
                }
            });
    }
}

impl eframe::App for SanctuaryGuiApp {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.drain_logs();
        let p = self.sync_theme_if_needed(ctx);

        // 定时轻微刷新以实时接收后台服务端推送日志
        ctx.request_repaint_after(Duration::from_millis(120));

        let drawer_w = if ctx.screen_rect().width() < 640.0 {
            132.0
        } else {
            168.0
        };

        egui::SidePanel::left("sanctuary_nav_drawer")
            .resizable(false)
            .exact_width(drawer_w)
            .frame(
                Frame::none()
                    .fill(p.surface_container)
                    .inner_margin(Margin::symmetric(10.0, 14.0))
                    .stroke(Stroke::new(1.0_f32, p.outline_variant)),
            )
            .show(ctx, |ui| {
                self.draw_nav_drawer(ui, &p);
            });

        egui::CentralPanel::default()
            .frame(
                Frame::none()
                    .fill(p.surface)
                    .inner_margin(Margin::same(18.0)),
            )
            .show(ctx, |ui| match self.active_tab {
                NavTab::Logs => self.draw_logs_page(ui, &p),
                NavTab::Settings => self.draw_settings_page(ui, &p),
                NavTab::About => self.draw_about_page(ui, &p),
            });
    }
}

fn draw_config_section(
    ui: &mut Ui,
    p: &M3Palette,
    title: &str,
    path_hint: &str,
    fields: &mut [ConfigField],
    filter: &str,
    narrow: bool,
) {
    m3_card(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(title).size(17.0).strong().color(p.on_surface));
            ui.add_space(8.0);
            ui.label(
                RichText::new(path_hint)
                    .size(11.5)
                    .monospace()
                    .color(p.on_surface_variant),
            );
        });
        ui.add_space(10.0);

        let mut shown = 0usize;
        for field in fields.iter_mut() {
            if !filter.is_empty()
                && !field.key.to_ascii_lowercase().contains(filter)
                && !field.desc.to_ascii_lowercase().contains(filter)
                && !field.value.to_ascii_lowercase().contains(filter)
            {
                continue;
            }
            if shown > 0 {
                ui.add_space(8.0);
                let line_w = ui.available_width().max(10.0);
                let (r, _) = ui.allocate_exact_size(Vec2::new(line_w, 1.0), Sense::hover());
                ui.painter().line_segment(
                    [r.left_center(), r.right_center()],
                    Stroke::new(0.7_f32, p.outline_variant),
                );
                ui.add_space(8.0);
            }
            shown += 1;

            let inner_w = ui.available_width();
            if narrow {
                // 窄屏自动切换为：说明 + 配置项在上，多行自动拉长输入框在下
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(&field.desc)
                            .size(12.0)
                            .color(p.on_surface_variant),
                    );
                    ui.label(
                        RichText::new(&field.key)
                            .size(13.5)
                            .monospace()
                            .strong()
                            .color(p.on_surface),
                    );
                    ui.add_space(4.0);
                    draw_autogrow_input(ui, p, &mut field.value, inner_w);
                });
            } else {
                // 宽屏：左侧说明+配置项，右侧圆角多行自动向下拉长输入框
                let left_w = (inner_w * 0.38).clamp(180.0, 320.0);
                let right_w = (inner_w - left_w - 16.0).max(180.0);
                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(left_w, 0.0),
                        Layout::top_down(Align::LEFT),
                        |ui| {
                            ui.set_width(left_w);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&field.desc)
                                        .size(12.0)
                                        .color(p.on_surface_variant),
                                )
                                .wrap(),
                            );
                            ui.add_space(2.0);
                            ui.label(
                                RichText::new(&field.key)
                                    .size(13.5)
                                    .monospace()
                                    .strong()
                                    .color(p.on_surface),
                            );
                        },
                    );
                    ui.add_space(12.0);
                    draw_autogrow_input(ui, p, &mut field.value, right_w);
                });
            }
        }

        if shown == 0 {
            ui.label(
                RichText::new("该配置文件中无匹配项")
                    .size(13.0)
                    .color(p.on_surface_variant),
            );
        }
    });
}

/// 圆角多行输入框，随内容自动向下拉长。
fn draw_autogrow_input(ui: &mut Ui, p: &M3Palette, value: &mut String, width: f32) {
    Frame::none()
        .fill(p.surface)
        .stroke(Stroke::new(1.0_f32, p.outline_variant))
        .rounding(Rounding::same(14.0))
        .inner_margin(Margin::symmetric(12.0, 8.0))
        .show(ui, |ui| {
            let edit_w = (width - 26.0).max(80.0);
            ui.add_sized(
                Vec2::new(edit_w, 22.0),
                TextEdit::multiline(value)
                    .frame(false)
                    .desired_rows(1)
                    .desired_width(edit_w)
                    .font(FontId::monospace(13.0))
                    .lock_focus(false),
            );
        });
}

fn log_color_for(level: &str, p: &M3Palette) -> Color32 {
    match level.to_ascii_uppercase().as_str() {
        "EXCEPTION" | "FATAL" | "PANIC" => p.log_exception,
        "WARN" | "ERROR" => p.log_warn_err,
        _ => p.log_info,
    }
}

/// M3 分段切换按钮组。
fn draw_m3_segmented<T: Copy + PartialEq>(
    ui: &mut Ui,
    p: &M3Palette,
    current: &mut T,
    options: &[(T, &str)],
) -> bool {
    let mut changed = false;
    Frame::none()
        .fill(p.surface_container_high)
        .stroke(Stroke::new(1.0_f32, p.outline_variant))
        .rounding(Rounding::same(18.0))
        .inner_margin(Margin::same(3.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                for &(val, label) in options {
                    let active = *current == val;
                    let fill = if active {
                        p.primary
                    } else {
                        Color32::TRANSPARENT
                    };
                    let fg = if active {
                        p.on_primary
                    } else {
                        p.on_surface
                    };
                    let btn = egui::Button::new(RichText::new(label).size(13.0).color(fg))
                        .fill(fill)
                        .stroke(Stroke::NONE)
                        .rounding(Rounding::same(15.0));
                    if ui.add(btn).clicked() && !active {
                        *current = val;
                        changed = true;
                    }
                }
            });
        });
    changed
}

/// 彩虹色相滑块（中间透明圆环滑钮，可透出所选色调）。
fn draw_hue_slider(ui: &mut Ui, hue: &mut f32, width: f32) -> Response {
    let height = 26.0;
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click_and_drag());

    if resp.dragged() || resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let t = ((pos.x - (rect.left() + 10.0)) / (rect.width() - 20.0)).clamp(0.0, 1.0);
            *hue = (t * 360.0).round().clamp(0.0, 360.0);
            resp.mark_changed();
        }
    }

    let painter = ui.painter();
    let track = Rect::from_min_max(
        Pos2::new(rect.left() + 10.0, rect.center().y - 5.0),
        Pos2::new(rect.right() - 10.0, rect.center().y + 5.0),
    );

    // 用分段顶点网格绘制平滑彩虹色相条
    let steps = 36usize;
    let mut mesh = Mesh::default();
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let x = egui::lerp(track.left()..=track.right(), t);
        let c = hsl(t * 360.0, 0.85, 0.55);
        mesh.colored_vertex(Pos2::new(x, track.top()), c);
        mesh.colored_vertex(Pos2::new(x, track.bottom()), c);
        if i < steps {
            let base = (i * 2) as u32;
            mesh.add_triangle(base, base + 1, base + 2);
            mesh.add_triangle(base + 1, base + 3, base + 2);
        }
    }
    painter.add(Shape::mesh(mesh));
    painter.rect_stroke(track, Rounding::same(5.0), Stroke::new(1.0_f32, Color32::from_black_alpha(45)));

    let t = (hue.rem_euclid(360.0) / 360.0).clamp(0.0, 1.0);
    let cx = egui::lerp(track.left()..=track.right(), t);
    let center = Pos2::new(cx, rect.center().y);

    // 透明中空圆环滑钮（可看到下方彩虹颜色）
    painter.circle_stroke(center, 10.5, Stroke::new(1.5_f32, Color32::from_black_alpha(110)));
    painter.circle_stroke(center, 9.0, Stroke::new(2.6_f32, Color32::WHITE));

    resp
}

/// M3 刻度滑块（用于日志字号 `10..=20 pt`，下方带离散刻度点）。
fn draw_tick_slider(
    ui: &mut Ui,
    p: &M3Palette,
    value: &mut f32,
    min: f32,
    max: f32,
    width: f32,
) -> Response {
    let height = 34.0;
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click_and_drag());

    let track_left = rect.left() + 12.0;
    let track_right = rect.right() - 12.0;
    let track_y = rect.top() + 13.0;

    if resp.dragged() || resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let t = ((pos.x - track_left) / (track_right - track_left)).clamp(0.0, 1.0);
            let snapped = (min + t * (max - min)).round().clamp(min, max);
            if (*value - snapped).abs() > f32::EPSILON {
                *value = snapped;
                resp.mark_changed();
            }
        }
    }

    let painter = ui.painter();
    let t = ((*value - min) / (max - min)).clamp(0.0, 1.0);
    let knob_x = egui::lerp(track_left..=track_right, t);

    let inactive_rect = Rect::from_min_max(
        Pos2::new(track_left, track_y - 3.0),
        Pos2::new(track_right, track_y + 3.0),
    );
    painter.rect_filled(inactive_rect, Rounding::same(3.0), p.outline_variant);

    let active_rect = Rect::from_min_max(
        Pos2::new(track_left, track_y - 3.0),
        Pos2::new(knob_x, track_y + 3.0),
    );
    painter.rect_filled(active_rect, Rounding::same(3.0), p.primary);

    // 底部离散刻度圆点
    let steps = (max - min).round() as usize;
    let dot_y = track_y + 13.0;
    for i in 0..=steps {
        let dt = i as f32 / steps.max(1) as f32;
        let dx = egui::lerp(track_left..=track_right, dt);
        painter.circle_filled(Pos2::new(dx, dot_y), 1.6, p.outline);
    }

    // M3 白色圆角滑钮
    let knob = Rect::from_center_size(Pos2::new(knob_x, track_y), Vec2::new(22.0, 16.0));
    painter.rect_filled(knob, Rounding::same(8.0), Color32::WHITE);
    painter.rect_stroke(knob, Rounding::same(8.0), Stroke::new(1.0_f32, Color32::from_black_alpha(40)));

    resp
}

/// M3 胶囊开关组件（用于自动换行等布尔切换）。
fn draw_m3_switch(ui: &mut Ui, p: &M3Palette, on: &mut bool) -> Response {
    let desired = Vec2::new(48.0, 26.0);
    let (rect, mut resp) = ui.allocate_exact_size(desired, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }

    let t = ui.ctx().animate_bool(resp.id, *on);
    let painter = ui.painter();
    let track_fill = if *on {
        p.primary
    } else {
        p.surface_container_high
    };
    let track_stroke = if *on {
        Stroke::NONE
    } else {
        Stroke::new(1.5_f32, p.outline)
    };
    painter.rect(rect, Rounding::same(13.0), track_fill, track_stroke);

    let cx = egui::lerp((rect.left() + 13.0)..=(rect.right() - 13.0), t);
    let thumb_r = if *on { 9.5 } else { 7.5 };
    let thumb_color = if *on { p.on_primary } else { p.outline };
    painter.circle_filled(Pos2::new(cx, rect.center().y), thumb_r, thumb_color);

    resp
}

/// 绘制左侧导航栏“日志”文档图标。
fn paint_doc_icon(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    let half = size * 0.5;
    let w = size * 0.78;
    let l = center.x - w * 0.5;
    let r = center.x + w * 0.5;
    let t = center.y - half;
    let b = center.y + half;
    let fold = size * 0.28;
    let stroke = Stroke::new(1.6_f32, color);

    let pts = vec![
        Pos2::new(l, t),
        Pos2::new(r - fold, t),
        Pos2::new(r, t + fold),
        Pos2::new(r, b),
        Pos2::new(l, b),
        Pos2::new(l, t),
    ];
    painter.add(Shape::line(pts, stroke));
    painter.line_segment(
        [Pos2::new(r - fold, t), Pos2::new(r - fold, t + fold)],
        stroke,
    );
    painter.line_segment(
        [Pos2::new(r - fold, t + fold), Pos2::new(r, t + fold)],
        stroke,
    );
    let pad = size * 0.16;
    painter.line_segment(
        [
            Pos2::new(l + pad, center.y + 1.0),
            Pos2::new(r - pad, center.y + 1.0),
        ],
        stroke,
    );
    painter.line_segment(
        [
            Pos2::new(l + pad, center.y + 5.0),
            Pos2::new(r - pad, center.y + 5.0),
        ],
        stroke,
    );
}

/// 绘制左侧导航栏“设置”齿轮图标。
fn paint_gear_icon(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    let stroke = Stroke::new(1.6_f32, color);
    let r_outer = size * 0.44;
    let r_mid = size * 0.32;
    let r_inner = size * 0.15;
    painter.circle_stroke(center, r_mid, stroke);
    painter.circle_stroke(center, r_inner, stroke);
    for i in 0..8 {
        let angle = (i as f32) * std::f32::consts::FRAC_PI_4;
        let dir = Vec2::new(angle.cos(), angle.sin());
        painter.line_segment([center + dir * r_mid, center + dir * r_outer], stroke);
    }
}

/// 绘制左侧导航栏“关于”信息圆圈图标。
fn paint_info_icon(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    let stroke = Stroke::new(1.6_f32, color);
    painter.circle_stroke(center, size * 0.45, stroke);
    painter.circle_filled(Pos2::new(center.x, center.y - size * 0.18), 1.3, color);
    painter.line_segment(
        [
            Pos2::new(center.x, center.y - size * 0.04),
            Pos2::new(center.x, center.y + size * 0.24),
        ],
        Stroke::new(1.8_f32, color),
    );
}

/// 启动原生 Material 3 服务端桌面 GUI 窗口（必须在主线程调用）。
pub fn run_gui() -> Result<(), String> {
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Sanctuary Core")
            .with_inner_size([960.0, 660.0])
            .with_min_inner_size([420.0, 420.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Sanctuary Core",
        native_options,
        Box::new(|cc| Ok(Box::new(SanctuaryGuiApp::new(cc)))),
    )
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_generation_respects_dark_and_light_modes() {
        let dark = M3Palette::from_hue(32.0, true);
        let light = M3Palette::from_hue(32.0, false);
        assert!(dark.dark);
        assert!(!light.dark);
        assert!(dark.surface.r() < 40);
        assert!(light.surface.r() > 220);
    }

    #[test]
    fn default_gui_setting_matches_web_hue() {
        let s = GuiSetting::default();
        assert!(!s.dark);
        assert!((s.hue - 32.0).abs() < f32::EPSILON);
        assert!((s.log_font_size - 12.0).abs() < f32::EPSILON);
        assert!(s.log_wrap);
    }
}
