//! Sanctuary Core Windows 统一安装与标准化卸载程序（中英文双语自适应 + 手动切换）
//!
//! - 支持 `x86_64-pc-windows-msvc` 与 `aarch64-pc-windows-msvc` 双架构；
//! - 自动识别 Windows 系统语言（简体/繁体中文均默认显示中文，其余显示英文），并在界面右上角提供实时语言切换按钮；
//! - 完整实现 8 步初始化安装流程、完整 Markdown 渲染、启动前 UAC 提权清单、自动写入启动目录与开始菜单快捷入口、
//!   分阶段暂存 + 事务日志失败回滚，以及 `--uninstall` 标准化卸载（含隔离区失败回滚）。

// 不设置 windows_subsystem = "windows"，保证在 PowerShell/CMD/SSH 中运行 -nogui 时
// 终端会正常等待程序退出并正确传递 stdin/stdout；进入 GUI 模式时会调用 FreeConsole() 关闭控制台。

use egui::{
    Align, Color32, Context, FontData, FontDefinitions, FontFamily, FontId, Frame, Layout, Margin,
    RichText, Rounding, ScrollArea, Stroke, TextEdit, Ui, Vec2,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

const AGREEMENT_ZH_MD: &str = include_str!("../../../../docs/zh/LICENSE_AGREEMENT.md");
const AGREEMENT_EN_MD: &str = include_str!("../../../../docs/en/LICENSE_AGREEMENT.md");
const USAGE_ZH_MD: &str = include_str!("../../../../docs/zh/usage.md");
const USAGE_EN_MD: &str = include_str!("../../../../docs/en/usage.md");
const APP_ICON_PNG: &[u8] = include_bytes!("../../../../docs/assets/logo.png");
const EMBEDDED_CORE_BIN: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/sanctuary_core_payload.bin"));

const DEFAULT_INSTALL_DIR: &str = r"C:\Program Files\Sanctuary";
const UNINSTALL_REG_SUBKEY: &str =
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\SanctuaryCore";
const FONT_MEDIUM: &str = "medium";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UiLang {
    Zh,
    En,
}

impl UiLang {
    fn toggle(self) -> Self {
        match self {
            UiLang::Zh => UiLang::En,
            UiLang::En => UiLang::Zh,
        }
    }

    fn toggle_button_label(self) -> &'static str {
        match self {
            UiLang::Zh => "English",
            UiLang::En => "中文",
        }
    }

    fn t<'a>(self, zh: &'a str, en: &'a str) -> &'a str {
        match self {
            UiLang::Zh => zh,
            UiLang::En => en,
        }
    }

    fn agreement_md(self) -> &'static str {
        match self {
            UiLang::Zh => AGREEMENT_ZH_MD,
            UiLang::En => AGREEMENT_EN_MD,
        }
    }

    fn usage_md(self) -> &'static str {
        match self {
            UiLang::Zh => USAGE_ZH_MD,
            UiLang::En => USAGE_EN_MD,
        }
    }
}

#[cfg(target_os = "windows")]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetUserDefaultUILanguage() -> u16;
    fn FreeConsole() -> i32;
}

fn detach_console_for_gui() {
    #[cfg(target_os = "windows")]
    unsafe {
        let _ = FreeConsole();
    }
}

fn has_gui_environment() -> bool {
    if let Ok(v) = std::env::var("SANCTUARY_NOGUI") {
        let low = v.trim().to_ascii_lowercase();
        if matches!(low.as_str(), "1" | "true" | "yes" | "on") {
            return false;
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(session) = std::env::var("SESSIONNAME") {
            if session.eq_ignore_ascii_case("Services") {
                return false;
            }
        }
        if std::env::var_os("SSH_CONNECTION").is_some() || std::env::var_os("SSH_TTY").is_some() {
            return false;
        }
        true
    }
    #[cfg(not(target_os = "windows"))]
    {
        let has_display = std::env::var_os("DISPLAY")
            .map(|v| !v.is_empty())
            .unwrap_or(false);
        let has_wayland = std::env::var_os("WAYLAND_DISPLAY")
            .map(|v| !v.is_empty())
            .unwrap_or(false);
        has_display || has_wayland
    }
}

fn detect_system_lang() -> UiLang {
    #[cfg(target_os = "windows")]
    {
        // Primary language ID 0x04 = LANG_CHINESE (covers Simplified & Traditional Chinese)
        let lang_id = unsafe { GetUserDefaultUILanguage() };
        if (lang_id & 0x03FF) == 0x04 {
            return UiLang::Zh;
        }
        UiLang::En
    }
    #[cfg(not(target_os = "windows"))]
    {
        for key in ["LC_ALL", "LC_MESSAGES", "LANGUAGE", "LANG"] {
            if let Ok(val) = std::env::var(key) {
                let low = val.trim().to_ascii_lowercase();
                if !low.is_empty() {
                    return if low.starts_with("zh") {
                        UiLang::Zh
                    } else {
                        UiLang::En
                    };
                }
            }
        }
        UiLang::En
    }
}

const STEP_LABELS_ZH: [&str; 8] = [
    "1. 基础协议",
    "2. 安装目录",
    "3. 核心配置",
    "4. 可选功能",
    "5. 账号凭据",
    "6. 发言规范",
    "7. 使用说明",
    "8. 完成",
];

const STEP_LABELS_EN: [&str; 8] = [
    "1. License",
    "2. Directory",
    "3. Core Config",
    "4. Features",
    "5. Credentials",
    "6. Anti-Spam",
    "7. Usage Guide",
    "8. Finish",
];

fn step_labels(lang: UiLang) -> &'static [&'static str; 8] {
    match lang {
        UiLang::Zh => &STEP_LABELS_ZH,
        UiLang::En => &STEP_LABELS_EN,
    }
}

fn font_regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

fn font_medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(Arc::from(FONT_MEDIUM)))
}

fn font_mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

fn load_window_icon() -> Option<egui::IconData> {
    eframe::icon_data::from_png_bytes(APP_ICON_PNG).ok()
}

#[derive(Clone, Copy)]
struct MdTheme {
    primary: Color32,
    on_primary_container: Color32,
    primary_container: Color32,
    surface: Color32,
    surface_container: Color32,
    surface_container_high: Color32,
    on_surface: Color32,
    on_surface_variant: Color32,
    outline_variant: Color32,
}

impl MdTheme {
    fn from_ui(ui: &Ui) -> Self {
        if ui.visuals().dark_mode {
            Self {
                primary: Color32::from_rgb(245, 184, 108),
                on_primary_container: Color32::from_rgb(255, 232, 200),
                primary_container: Color32::from_rgb(84, 56, 26),
                surface: Color32::from_rgb(24, 26, 31),
                surface_container: Color32::from_rgb(33, 36, 43),
                surface_container_high: Color32::from_rgb(45, 49, 58),
                on_surface: Color32::from_rgb(236, 238, 244),
                on_surface_variant: Color32::from_rgb(190, 196, 208),
                outline_variant: Color32::from_rgb(66, 72, 84),
            }
        } else {
            Self {
                primary: Color32::from_rgb(168, 88, 16),
                on_primary_container: Color32::from_rgb(76, 40, 8),
                primary_container: Color32::from_rgb(252, 232, 206),
                surface: Color32::from_rgb(253, 250, 246),
                surface_container: Color32::from_rgb(245, 240, 234),
                surface_container_high: Color32::from_rgb(236, 229, 220),
                on_surface: Color32::from_rgb(28, 30, 36),
                on_surface_variant: Color32::from_rgb(74, 79, 92),
                outline_variant: Color32::from_rgb(214, 206, 196),
            }
        }
    }
}

fn build_inline_markdown_job(
    t: &MdTheme,
    text: &str,
    font_size: f32,
    base_color: Color32,
    base_bold: bool,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut bold = base_bold;
    let mut buf = String::new();

    let flush_buf = |job: &mut egui::text::LayoutJob, buf: &mut String, is_bold: bool| {
        if buf.is_empty() {
            return;
        }
        let fmt = egui::TextFormat {
            font_id: if is_bold {
                font_medium(font_size)
            } else {
                font_regular(font_size)
            },
            color: if is_bold && !base_bold {
                t.on_surface
            } else {
                base_color
            },
            ..Default::default()
        };
        job.append(buf, 0.0, fmt);
        buf.clear();
    };

    while i < bytes.len() {
        if bytes[i] == b'`' {
            if let Some(rel_end) = text[i + 1..].find('`') {
                flush_buf(&mut job, &mut buf, bold);
                let code_str = &text[i + 1..i + 1 + rel_end];
                let fmt = egui::TextFormat {
                    font_id: font_mono((font_size - 0.8).max(11.0)),
                    color: t.primary,
                    background: t.surface_container_high,
                    ..Default::default()
                };
                job.append(code_str, 0.0, fmt);
                i = i + 1 + rel_end + 1;
                continue;
            }
        }
        if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'*' {
            flush_buf(&mut job, &mut buf, bold);
            bold = !bold;
            i += 2;
            continue;
        }
        let ch = text[i..].chars().next().unwrap();
        buf.push(ch);
        i += ch.len_utf8();
    }
    flush_buf(&mut job, &mut buf, bold);
    job
}

fn parse_table_row(line: &str) -> Vec<String> {
    let trimmed = line.trim();
    let inner = trimmed
        .strip_prefix('|')
        .unwrap_or(trimmed)
        .strip_suffix('|')
        .unwrap_or(trimmed.strip_prefix('|').unwrap_or(trimmed));
    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek() == Some(&'|') {
            chars.next();
            cur.push('|');
        } else if c == '|' {
            cells.push(cur.trim().to_string());
            cur.clear();
        } else {
            cur.push(c);
        }
    }
    cells.push(cur.trim().to_string());
    cells
}

fn is_table_separator(line: &str) -> bool {
    let trimmed = line.trim();
    if !trimmed.contains('|') {
        return false;
    }
    let cells = parse_table_row(trimmed);
    !cells.is_empty()
        && cells.iter().all(|c| {
            let s = c.trim();
            !s.is_empty()
                && s.chars().all(|ch| ch == '-' || ch == ':' || ch == ' ')
                && s.contains('-')
        })
}

fn draw_markdown_table(ui: &mut Ui, t: &MdTheme, headers: &[String], rows: &[Vec<String>]) {
    let col_count = headers.len().max(1);
    let avail_w = (ui.available_width() - 4.0).max(320.0);
    let weights: Vec<f32> = match col_count {
        3 => vec![0.20, 0.32, 0.48],
        4 => vec![0.15, 0.27, 0.30, 0.28],
        5 => vec![0.13, 0.22, 0.16, 0.10, 0.39],
        n => vec![1.0 / n as f32; n],
    };
    let cell_pad_x = 8.0;
    let col_widths: Vec<f32> = weights
        .iter()
        .map(|w| (avail_w * w - cell_pad_x * 2.0).max(52.0))
        .collect();

    ui.add_space(4.0);
    Frame::none()
        .fill(t.surface)
        .stroke(Stroke::new(1.0_f32, t.outline_variant))
        .rounding(Rounding::same(10.0))
        .inner_margin(Margin::same(0.0))
        .show(ui, |ui| {
            ui.set_min_width(avail_w);
            ui.spacing_mut().item_spacing = Vec2::new(0.0, 0.0);

            Frame::none()
                .fill(t.primary_container)
                .rounding(Rounding {
                    nw: 9.0,
                    ne: 9.0,
                    sw: 0.0,
                    se: 0.0,
                })
                .inner_margin(Margin::symmetric(0.0, 7.0))
                .show(ui, |ui| {
                    ui.set_width(avail_w);
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        for (idx, h) in headers.iter().enumerate() {
                            let w = col_widths.get(idx).copied().unwrap_or(80.0);
                            ui.add_space(cell_pad_x);
                            ui.allocate_ui_with_layout(
                                Vec2::new(w, 0.0),
                                Layout::top_down(Align::LEFT),
                                |ui| {
                                    ui.set_width(w);
                                    let job = build_inline_markdown_job(
                                        t,
                                        h,
                                        12.5,
                                        t.on_primary_container,
                                        true,
                                    );
                                    ui.add(egui::Label::new(job).wrap());
                                },
                            );
                            ui.add_space(cell_pad_x);
                        }
                    });
                });

            for (row_idx, row) in rows.iter().enumerate() {
                let row_bg = if row_idx % 2 == 0 {
                    t.surface
                } else {
                    t.surface_container
                };
                let is_last = row_idx + 1 == rows.len();
                let (sep_rect, _) =
                    ui.allocate_exact_size(Vec2::new(avail_w, 1.0), egui::Sense::hover());
                ui.painter().rect_filled(sep_rect, 0.0, t.outline_variant);

                Frame::none()
                    .fill(row_bg)
                    .rounding(if is_last {
                        Rounding {
                            nw: 0.0,
                            ne: 0.0,
                            sw: 9.0,
                            se: 9.0,
                        }
                    } else {
                        Rounding::ZERO
                    })
                    .inner_margin(Margin::symmetric(0.0, 6.0))
                    .show(ui, |ui| {
                        ui.set_width(avail_w);
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            for idx in 0..col_count {
                                let w = col_widths.get(idx).copied().unwrap_or(80.0);
                                let cell = row.get(idx).map(|s| s.as_str()).unwrap_or("");
                                ui.add_space(cell_pad_x);
                                ui.allocate_ui_with_layout(
                                    Vec2::new(w, 0.0),
                                    Layout::top_down(Align::LEFT),
                                    |ui| {
                                        ui.set_width(w);
                                        let job = build_inline_markdown_job(
                                            t,
                                            cell,
                                            12.5,
                                            t.on_surface_variant,
                                            false,
                                        );
                                        ui.add(egui::Label::new(job).wrap());
                                    },
                                );
                                ui.add_space(cell_pad_x);
                            }
                        });
                    });
            }
        });
    ui.add_space(6.0);
}

fn draw_markdown_reader(ui: &mut Ui, text: &str) {
    let t = MdTheme::from_ui(ui);
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0usize;

    while i < lines.len() {
        let raw = lines[i].trim_end();
        let trimmed = raw.trim();

        if trimmed.is_empty() {
            ui.add_space(5.0);
            i += 1;
            continue;
        }

        if let Some(lang) = trimmed.strip_prefix("```") {
            let lang = lang.trim();
            let mut code_lines = Vec::new();
            i += 1;
            while i < lines.len() && !lines[i].trim().starts_with("```") {
                code_lines.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            ui.add_space(4.0);
            Frame::none()
                .fill(t.surface_container_high)
                .stroke(Stroke::new(1.0_f32, t.outline_variant))
                .rounding(Rounding::same(8.0))
                .inner_margin(Margin::symmetric(12.0, 8.0))
                .show(ui, |ui| {
                    ui.set_min_width((ui.available_width() - 4.0).max(200.0));
                    if !lang.is_empty() {
                        ui.label(RichText::new(lang).font(font_mono(11.0)).color(t.primary));
                        ui.add_space(3.0);
                    }
                    ui.add(
                        egui::Label::new(
                            RichText::new(code_lines.join("\n"))
                                .font(font_mono(12.5))
                                .color(t.on_surface),
                        )
                        .wrap(),
                    );
                });
            ui.add_space(6.0);
            continue;
        }

        if trimmed.starts_with('|')
            && i + 1 < lines.len()
            && is_table_separator(lines[i + 1])
        {
            let headers = parse_table_row(trimmed);
            i += 2;
            let mut rows = Vec::new();
            while i < lines.len() {
                let row_trimmed = lines[i].trim();
                if row_trimmed.is_empty() || !row_trimmed.starts_with('|') {
                    break;
                }
                rows.push(parse_table_row(row_trimmed));
                i += 1;
            }
            draw_markdown_table(ui, &t, &headers, &rows);
            continue;
        }

        if trimmed.starts_with("> ") {
            let mut quote_lines = Vec::new();
            while i < lines.len() {
                if let Some(q) = lines[i].trim().strip_prefix("> ") {
                    quote_lines.push(q.trim());
                    i += 1;
                } else {
                    break;
                }
            }
            ui.add_space(4.0);
            Frame::none()
                .fill(t.surface_container)
                .stroke(Stroke::new(1.0_f32, t.outline_variant))
                .rounding(Rounding::same(8.0))
                .inner_margin(Margin::symmetric(12.0, 8.0))
                .show(ui, |ui| {
                    let job = build_inline_markdown_job(
                        &t,
                        &quote_lines.join("\n"),
                        13.0,
                        t.on_surface_variant,
                        false,
                    );
                    ui.add(egui::Label::new(job).wrap());
                });
            ui.add_space(6.0);
            continue;
        }

        if let Some(h1) = trimmed.strip_prefix("# ") {
            ui.add_space(6.0);
            let job = build_inline_markdown_job(&t, h1, 18.0, t.primary, true);
            ui.add(egui::Label::new(job).wrap());
            ui.add_space(4.0);
            i += 1;
            continue;
        }
        if let Some(h2) = trimmed.strip_prefix("## ") {
            ui.add_space(8.0);
            let job = build_inline_markdown_job(&t, h2, 15.5, t.on_surface, true);
            ui.add(egui::Label::new(job).wrap());
            ui.add_space(3.0);
            i += 1;
            continue;
        }
        if let Some(h3) = trimmed.strip_prefix("### ") {
            ui.add_space(6.0);
            let job = build_inline_markdown_job(&t, h3, 14.0, t.on_surface, true);
            ui.add(egui::Label::new(job).wrap());
            ui.add_space(2.0);
            i += 1;
            continue;
        }

        let leading_spaces = raw.len() - raw.trim_start().len();
        if let Some(item) = raw.trim_start().strip_prefix("- ") {
            let indent = (leading_spaces as f32 * 6.0).min(36.0);
            ui.horizontal_top(|ui| {
                ui.add_space(indent + 6.0);
                ui.label(RichText::new("•").font(font_medium(13.5)).color(t.primary));
                let job = build_inline_markdown_job(
                    &t,
                    item.trim(),
                    13.5,
                    t.on_surface_variant,
                    false,
                );
                ui.add(egui::Label::new(job).wrap());
            });
            i += 1;
            continue;
        }

        let job = build_inline_markdown_job(&t, trimmed, 13.5, t.on_surface_variant, false);
        ui.add(egui::Label::new(job).wrap());
        i += 1;
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct InstallJournal {
    install_dir: PathBuf,
    created_files: Vec<PathBuf>,
    backups: Vec<(PathBuf, PathBuf)>,
    shortcut_path: Option<PathBuf>,
    #[serde(default)]
    extra_shortcuts: Vec<PathBuf>,
    registry_scope: Option<String>,
}

#[derive(Debug, Clone)]
struct InstallerDraft {
    install_dir: String,
    create_desktop_shortcut: bool,
    owner_username: String,
    owner_password: String,
    owner_password_confirm: String,
    owner_secret: String,
    server_port: String,
    import_style_pack: bool,
    style_pack_source_dir: String,
    enable_music: bool,
    enable_sync: bool,
    enable_x_login: bool,
    x_username: String,
    x_bearer_token: String,
    x_rss_url: String,
    supabase_url: String,
    supabase_publishable_key: String,
    qq_number: String,
    qq_password: String,
    qzone_base_url: String,
    spam_max_per_min: String,
    spam_max_per_5min: String,
    spam_mute_secs: String,
}

impl Default for InstallerDraft {
    fn default() -> Self {
        Self {
            install_dir: DEFAULT_INSTALL_DIR.to_string(),
            create_desktop_shortcut: true,
            owner_username: "owner_name".to_string(),
            owner_password: String::new(),
            owner_password_confirm: String::new(),
            owner_secret: format!(
                "{}{}",
                uuid::Uuid::new_v4().simple(),
                &uuid::Uuid::new_v4().simple().to_string()[..16]
            ),
            server_port: "30087".to_string(),
            import_style_pack: false,
            style_pack_source_dir: String::new(),
            enable_music: true,
            enable_sync: true,
            enable_x_login: true,
            x_username: String::new(),
            x_bearer_token: String::new(),
            x_rss_url: String::new(),
            supabase_url: String::new(),
            supabase_publishable_key: String::new(),
            qq_number: String::new(),
            qq_password: String::new(),
            qzone_base_url: "https://user.qzone.qq.com".to_string(),
            spam_max_per_min: "10".to_string(),
            spam_max_per_5min: "25".to_string(),
            spam_mute_secs: "7200".to_string(),
        }
    }
}

fn roaming_config_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Users\Default\AppData\Roaming"))
        .join("Sanctuary")
}

fn local_root_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Users\Default\AppData\Local"))
        .join("Sanctuary")
}

fn startup_shortcut_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|appdata| {
        PathBuf::from(appdata)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("Startup")
            .join("Sanctuary Core.lnk")
    })
}

fn start_menu_shortcut_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|appdata| {
        PathBuf::from(appdata)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("Sanctuary Core.lnk")
    })
}

fn create_windows_shortcut(lnk: &Path, target: &Path, working_dir: &Path) -> Result<(), String> {
    if let Some(parent) = lnk.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create shortcut directory {:?}: {}", parent, e))?;
    }
    let core_escaped = target.display().to_string().replace('\'', "''");
    let ps = format!(
        "$ws = New-Object -ComObject WScript.Shell; \
         $sc = $ws.CreateShortcut('{}'); \
         $sc.TargetPath = '{}'; \
         $sc.WorkingDirectory = '{}'; \
         $sc.IconLocation = '{},0'; \
         $sc.Description = 'Sanctuary Core'; \
         $sc.Save()",
        lnk.display().to_string().replace('\'', "''"),
        core_escaped,
        working_dir.display().to_string().replace('\'', "''"),
        core_escaped,
    );
    run_hidden_powershell(&ps)
}

fn validate_owner_password(pwd: &str, lang: UiLang) -> Result<(), String> {
    if pwd.len() < 8 {
        return Err(lang
            .t("密码长度不能少于 8 位", "Password must be at least 8 characters long")
            .to_string());
    }
    if pwd.chars().any(char::is_whitespace) {
        return Err(lang
            .t(
                "密码不能包含空格或空白字符",
                "Password cannot contain spaces or whitespace",
            )
            .to_string());
    }
    let has_upper = pwd.chars().any(|c| c.is_ascii_uppercase());
    let has_lower = pwd.chars().any(|c| c.is_ascii_lowercase());
    let has_digit = pwd.chars().any(|c| c.is_ascii_digit());
    let has_punct = pwd.chars().any(|c| c.is_ascii_punctuation());
    if !(has_upper && has_lower && has_digit && has_punct) {
        return Err(lang
            .t(
                "密码需同时包含大小写字母、数字和标点符号",
                "Password must include uppercase, lowercase, digit, and punctuation",
            )
            .to_string());
    }
    Ok(())
}

fn validate_core_inputs(d: &InstallerDraft, lang: UiLang) -> Result<u16, String> {
    if d.owner_username.trim().is_empty() || d.owner_username.contains(char::is_whitespace) {
        return Err(lang
            .t(
                "owner_username 不能为空且不能包含空格",
                "owner_username cannot be empty or contain spaces",
            )
            .to_string());
    }
    validate_owner_password(&d.owner_password, lang)?;
    if d.owner_password != d.owner_password_confirm {
        return Err(lang
            .t("两次输入的博主登录密码不一致", "The two passwords do not match")
            .to_string());
    }
    if d.owner_secret.trim().len() < 8 {
        return Err(lang
            .t(
                "owner_secret 长度至少需要 8 位",
                "owner_secret must be at least 8 characters long",
            )
            .to_string());
    }
    let port: u16 = d.server_port.trim().parse().map_err(|_| {
        lang.t(
            "server_port 必须是 1..=65535 的整数",
            "server_port must be an integer between 1 and 65535",
        )
        .to_string()
    })?;
    if port == 0 {
        return Err(lang
            .t("server_port 不能为 0", "server_port cannot be 0")
            .to_string());
    }
    if d.import_style_pack {
        let p = Path::new(d.style_pack_source_dir.trim());
        if !p.is_dir() || !p.join("style.toml").is_file() {
            return Err(lang
                .t(
                    "所选样式包目录不存在或缺少 style.toml",
                    "Selected style pack directory does not exist or is missing style.toml",
                )
                .to_string());
        }
    }
    Ok(port)
}

fn validate_community_inputs(d: &InstallerDraft, lang: UiLang) -> Result<(i64, i64, i64), String> {
    let p1: i64 = d.spam_max_per_min.trim().parse().map_err(|_| {
        lang.t(
            "1 分钟最大发言条数必须是整数",
            "Max posts per minute must be an integer",
        )
        .to_string()
    })?;
    let p5: i64 = d.spam_max_per_5min.trim().parse().map_err(|_| {
        lang.t(
            "5 分钟最大发言条数必须是整数",
            "Max posts per 5 minutes must be an integer",
        )
        .to_string()
    })?;
    let mute: i64 = d.spam_mute_secs.trim().parse().map_err(|_| {
        lang.t(
            "自动禁言时长（秒）必须是整数",
            "Auto-mute duration (seconds) must be an integer",
        )
        .to_string()
    })?;
    if mute < 60 {
        return Err(lang
            .t(
                "自动禁言时长不能小于 60 秒",
                "Auto-mute duration must be at least 60 seconds",
            )
            .to_string());
    }
    Ok((p1, p5, mute))
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|e| format!("create_dir_all {:?}: {}", dst, e))?;
    for entry in std::fs::read_dir(src).map_err(|e| format!("read_dir {:?}: {}", src, e))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let p = entry.path();
        let target = dst.join(entry.file_name());
        if p.is_dir() {
            copy_dir_recursive(&p, &target)?;
        } else {
            std::fs::copy(&p, &target)
                .map_err(|e| format!("copy {:?} -> {:?}: {}", p, target, e))?;
        }
    }
    Ok(())
}

fn run_hidden_powershell(script: &str) -> Result<(), String> {
    let mut cmd = Command::new("powershell");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-WindowStyle",
        "Hidden",
        "-Command",
        script,
    ]);
    let status = cmd
        .status()
        .map_err(|e| format!("Failed to invoke PowerShell: {}", e))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("PowerShell exited with code {:?}", status.code()))
    }
}

fn can_write_dir(dir: &Path) -> bool {
    let probe_parent = if dir.exists() {
        dir.to_path_buf()
    } else {
        dir.ancestors()
            .find(|a| a.exists())
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf()
    };
    let probe = probe_parent.join(format!(".sanctuary_write_probe_{}", std::process::id()));
    match std::fs::write(&probe, b"ok") {
        Ok(()) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

fn request_uac_elevation(extra_args: &[&str]) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let args_joined = extra_args
        .iter()
        .map(|a| format!("'{}'", a.replace('\'', "''")))
        .collect::<Vec<_>>()
        .join(", ");
    let ps = if args_joined.is_empty() {
        format!(
            "Start-Process -FilePath '{}' -Verb RunAs",
            exe.display().to_string().replace('\'', "''")
        )
    } else {
        format!(
            "Start-Process -FilePath '{}' -ArgumentList @({}) -Verb RunAs",
            exe.display().to_string().replace('\'', "''"),
            args_joined
        )
    };
    run_hidden_powershell(&ps)
}

fn rollback_install(journal: &InstallJournal) {
    for created in journal.created_files.iter().rev() {
        if created.is_dir() {
            let _ = std::fs::remove_dir_all(created);
        } else {
            let _ = std::fs::remove_file(created);
        }
    }
    for (orig, bak) in journal.backups.iter().rev() {
        if bak.exists() {
            let _ = std::fs::rename(bak, orig);
        }
    }
    if let Some(ref sc) = journal.shortcut_path {
        let _ = std::fs::remove_file(sc);
    }
    for sc in &journal.extra_shortcuts {
        let _ = std::fs::remove_file(sc);
    }
    if let Some(ref scope) = journal.registry_scope {
        let ps = format!(
            "Remove-Item -Path '{}:\\{}' -Force -ErrorAction SilentlyContinue",
            scope, UNINSTALL_REG_SUBKEY
        );
        let _ = run_hidden_powershell(&ps);
    }
}

fn load_core_binary_bytes() -> Result<Vec<u8>, String> {
    if !EMBEDDED_CORE_BIN.is_empty() {
        return Ok(EMBEDDED_CORE_BIN.to_vec());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let adjacent = exe
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("payload")
        .join("sanctuary-core.exe");
    std::fs::read(&adjacent)
        .map_err(|e| format!("Embedded payload missing and {:?} unreadable: {}", adjacent, e))
}

fn write_atomic_with_backup(
    target: &Path,
    bytes: &[u8],
    journal: &mut InstallJournal,
) -> Result<(), String> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("create_dir_all {:?}: {}", parent, e))?;
    }
    if target.exists() {
        let bak = target.with_extension("bak");
        std::fs::copy(target, &bak).map_err(|e| format!("backup {:?}: {}", target, e))?;
        journal.backups.push((target.to_path_buf(), bak));
    } else {
        journal.created_files.push(target.to_path_buf());
    }
    let tmp = target.with_extension("tmp");
    std::fs::write(&tmp, bytes).map_err(|e| format!("write {:?}: {}", tmp, e))?;
    std::fs::rename(&tmp, target).map_err(|e| format!("rename {:?}: {}", target, e))?;
    Ok(())
}

fn perform_transactional_install(d: &InstallerDraft, lang: UiLang) -> Result<(), String> {
    let port = validate_core_inputs(d, lang)?;
    let (spam_1m, spam_5m, spam_mute) = validate_community_inputs(d, lang)?;

    let install_dir = PathBuf::from(d.install_dir.trim());
    if !can_write_dir(&install_dir) {
        return Err(match lang {
            UiLang::Zh => format!(
                "目标目录 {} 需要管理员权限，请点击下方「以管理员身份重新启动安装程序」",
                install_dir.display()
            ),
            UiLang::En => format!(
                "Administrator privileges required for {}. Click \"Restart as Administrator\" below.",
                install_dir.display()
            ),
        });
    }

    let mut journal = InstallJournal {
        install_dir: install_dir.clone(),
        created_files: Vec::new(),
        backups: Vec::new(),
        shortcut_path: None,
        extra_shortcuts: Vec::new(),
        registry_scope: None,
    };

    let res: Result<(), String> = (|| {
        let bin_dir = install_dir.join("bin");
        let doc_dir = install_dir.join("doc");
        let config_dir = roaming_config_dir();
        let local_root = local_root_dir();
        let data_dir = local_root.join("Data");
        let db_dir = local_root.join("Database");
        let log_dir = local_root.join("Logs");

        for dir in [&bin_dir, &doc_dir, &config_dir, &data_dir, &db_dir, &log_dir] {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("create_dir_all {:?}: {}", dir, e))?;
        }

        let core_bytes = load_core_binary_bytes()?;
        let core_exe = bin_dir.join("sanctuary-core.exe");
        write_atomic_with_backup(&core_exe, &core_bytes, &mut journal)?;
        write_atomic_with_backup(
            &doc_dir.join("LICENSE_AGREEMENT.md"),
            lang.agreement_md().as_bytes(),
            &mut journal,
        )?;
        write_atomic_with_backup(
            &doc_dir.join("USAGE.md"),
            lang.usage_md().as_bytes(),
            &mut journal,
        )?;

        let self_exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let uninstaller_exe = install_dir.join("uninstaller.exe");
        if self_exe.canonicalize().ok() != uninstaller_exe.canonicalize().ok() {
            let self_bytes =
                std::fs::read(&self_exe).map_err(|e| format!("read installer exe: {}", e))?;
            write_atomic_with_backup(&uninstaller_exe, &self_bytes, &mut journal)?;
        }

        let mut style_pack_name = "Material-Design-3".to_string();
        if d.import_style_pack {
            let src = Path::new(d.style_pack_source_dir.trim());
            let raw_name = src
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(|| "Invalid style pack directory name".to_string())?;
            let pack = raw_name.strip_suffix(".style").unwrap_or(raw_name).trim();
            let dst = data_dir.join("styles").join(format!("{}.style", pack));
            copy_dir_recursive(src, &dst)?;
            journal.created_files.push(dst);
            style_pack_name = pack.to_string();
        }

        let setting_json = serde_json::json!({
            "language": "auto",
            "site_url": "",
            "style_pack": style_pack_name,
            "server_host": "0.0.0.0",
            "server_port": port,
            "enable_ipv6": true,
            "enable_music": d.enable_music,
            "enable_sync": d.enable_sync,
            "enable_x_login": d.enable_x_login,
            "owner_username": d.owner_username.trim(),
            "owner_secret": d.owner_secret.trim(),
            "spam_max_per_min": spam_1m,
            "spam_max_per_5min": spam_5m,
            "spam_mute_secs": spam_mute,
            "supabase_url": d.supabase_url.trim(),
            "supabase_publishable_key": d.supabase_publishable_key.trim(),
            "x_username": d.x_username.trim(),
            "x_bearer_token": d.x_bearer_token.trim(),
            "x_rss_url": d.x_rss_url.trim(),
            "qq_number": d.qq_number.trim(),
            "qq_password": d.qq_password,
            "qzone_base_url": d.qzone_base_url.trim()
        });
        let pretty = serde_json::to_string_pretty(&setting_json).map_err(|e| e.to_string())?;
        write_atomic_with_backup(
            &config_dir.join("setting.json"),
            format!("{}\n", pretty).as_bytes(),
            &mut journal,
        )?;

        let pwd_status = Command::new(&core_exe)
            .env("SANCTUARY_PORTABLE", "0")
            .args(["--init-owner-password", &d.owner_password])
            .status()
            .map_err(|e| format!("init-owner-password: {}", e))?;
        if !pwd_status.success() {
            return Err("sanctuary-core.exe --init-owner-password failed".to_string());
        }

        if d.create_desktop_shortcut {
            if let Some(up) = std::env::var_os("USERPROFILE") {
                let lnk = PathBuf::from(up).join("Desktop").join("Sanctuary Core.lnk");
                create_windows_shortcut(&lnk, &core_exe, &bin_dir)?;
                journal.shortcut_path = Some(lnk);
            }
        }
        if let Some(startup_lnk) = startup_shortcut_path() {
            create_windows_shortcut(&startup_lnk, &core_exe, &bin_dir)?;
            journal.extra_shortcuts.push(startup_lnk);
        }
        if let Some(sm_lnk) = start_menu_shortcut_path() {
            create_windows_shortcut(&sm_lnk, &core_exe, &bin_dir)?;
            journal.extra_shortcuts.push(sm_lnk);
        }

        let uninstall_cmd = format!(
            "\"{}\" --uninstall --install-dir \"{}\"",
            uninstaller_exe.display(),
            install_dir.display()
        );
        let reg_scope = if install_dir.starts_with(r"C:\Program Files") {
            "HKLM"
        } else {
            "HKCU"
        };
        let display_icon = format!("{},0", core_exe.display());
        let reg_ps = format!(
            "$p = '{}:\\{}'; \
             New-Item -Path $p -Force | Out-Null; \
             Set-ItemProperty -Path $p -Name 'DisplayName' -Value 'Sanctuary Core'; \
             Set-ItemProperty -Path $p -Name 'DisplayVersion' -Value '{}'; \
             Set-ItemProperty -Path $p -Name 'DisplayIcon' -Value '{}'; \
             Set-ItemProperty -Path $p -Name 'Publisher' -Value 'Sanctuary Project'; \
             Set-ItemProperty -Path $p -Name 'InstallLocation' -Value '{}'; \
             Set-ItemProperty -Path $p -Name 'UninstallString' -Value '{}'; \
             Set-ItemProperty -Path $p -Name 'NoModify' -Type DWord -Value 1; \
             Set-ItemProperty -Path $p -Name 'NoRepair' -Type DWord -Value 1",
            reg_scope,
            UNINSTALL_REG_SUBKEY,
            env!("CARGO_PKG_VERSION"),
            display_icon.replace('\'', "''"),
            install_dir.display().to_string().replace('\'', "''"),
            uninstall_cmd.replace('\'', "''"),
        );
        run_hidden_powershell(&reg_ps)?;
        journal.registry_scope = Some(reg_scope.to_string());

        write_atomic_with_backup(
            &config_dir.join(".setup_done"),
            format!("version={}\n", env!("CARGO_PKG_VERSION")).as_bytes(),
            &mut journal,
        )?;
        let journal_txt = serde_json::to_string_pretty(&journal).map_err(|e| e.to_string())?;
        let _ = std::fs::write(install_dir.join("install_journal.json"), journal_txt);

        Ok(())
    })();

    if let Err(err) = res {
        rollback_install(&journal);
        return Err(match lang {
            UiLang::Zh => format!("安装失败，已自动回滚所有变更: {}", err),
            UiLang::En => format!("Installation failed; all changes rolled back: {}", err),
        });
    }

    for (_, bak) in &journal.backups {
        let _ = std::fs::remove_file(bak);
    }
    Ok(())
}

fn perform_standardized_uninstall(
    install_dir: &Path,
    purge_user_data: bool,
    lang: UiLang,
) -> Result<(), String> {
    let _ = run_hidden_powershell(
        "Stop-Process -Name 'sanctuary-core' -Force -ErrorAction SilentlyContinue",
    );

    let quarantine = std::env::temp_dir().join(format!(
        "sanctuary-win-uninstall-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&quarantine)
        .map_err(|e| format!("Failed to create quarantine dir: {}", e))?;

    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    let rollback = |moved: &[(PathBuf, PathBuf)]| {
        for (orig, staged) in moved.iter().rev() {
            let _ = std::fs::rename(staged, orig);
        }
        let _ = std::fs::remove_dir_all(&quarantine);
    };

    let mut targets = vec![install_dir.join("bin"), install_dir.join("doc")];
    if let Some(up) = std::env::var_os("USERPROFILE") {
        targets.push(PathBuf::from(up).join("Desktop").join("Sanctuary Core.lnk"));
    }
    if let Some(startup_lnk) = startup_shortcut_path() {
        targets.push(startup_lnk);
    }
    if let Some(sm_lnk) = start_menu_shortcut_path() {
        targets.push(sm_lnk);
    }
    if purge_user_data {
        targets.push(roaming_config_dir());
        targets.push(local_root_dir());
    }

    for (idx, src) in targets.iter().enumerate() {
        if !src.exists() {
            continue;
        }
        let dst = quarantine.join(format!("item_{}", idx));
        if let Err(e) = std::fs::rename(src, &dst) {
            rollback(&moved);
            return Err(match lang {
                UiLang::Zh => format!("移除 {:?} 失败，已自动回滚: {}", src, e),
                UiLang::En => format!("Failed to remove {:?}; rolled back: {}", src, e),
            });
        }
        moved.push((src.clone(), dst));
    }

    for scope in ["HKLM", "HKCU"] {
        let ps = format!(
            "Remove-Item -Path '{}:\\{}' -Force -ErrorAction SilentlyContinue",
            scope, UNINSTALL_REG_SUBKEY
        );
        let _ = run_hidden_powershell(&ps);
    }

    let _ = std::fs::remove_dir_all(&quarantine);
    Ok(())
}

fn install_windows_cjk_font(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let mut loaded_reg = false;
    let mut loaded_med = false;

    for path in [
        r"C:\Windows\Fonts\msyh.ttc",
        r"C:\Windows\Fonts\Deng.ttf",
        r"C:\Windows\Fonts\simhei.ttf",
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert("cjk_regular".to_string(), FontData::from_owned(bytes));
            loaded_reg = true;
            break;
        }
    }

    for path in [
        r"C:\Windows\Fonts\msyhbd.ttc",
        r"C:\Windows\Fonts\Dengb.ttf",
        r"C:\Windows\Fonts\simhei.ttf",
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert("cjk_medium".to_string(), FontData::from_owned(bytes));
            loaded_med = true;
            break;
        }
    }

    if loaded_reg {
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "cjk_regular".to_string());
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .push("cjk_regular".to_string());
    }

    let mut med_chain = Vec::new();
    if loaded_med {
        med_chain.push("cjk_medium".to_string());
    }
    if loaded_reg {
        med_chain.push("cjk_regular".to_string());
    }
    if let Some(prop) = fonts.families.get(&FontFamily::Proportional) {
        for name in prop {
            if !med_chain.contains(name) {
                med_chain.push(name.clone());
            }
        }
    }
    fonts
        .families
        .insert(FontFamily::Name(Arc::from(FONT_MEDIUM)), med_chain);

    ctx.set_fonts(fonts);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InstalledRelation {
    Same,
    Older,
    Newer,
}

#[derive(Debug, Clone)]
struct ExistingInstall {
    install_dir: PathBuf,
    version: String,
    relation: InstalledRelation,
}

fn parse_version_tuple(ver: &str) -> (u64, u64, u64) {
    let mut parts = ver
        .trim()
        .trim_start_matches(['v', 'V'])
        .split(['.', '-', '+'])
        .filter_map(|p| p.parse::<u64>().ok());
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

fn query_reg_value(scope: &str, name: &str) -> Option<String> {
    let key = format!(r"{}\{}", scope, UNINSTALL_REG_SUBKEY);
    let output = Command::new("reg")
        .args(["query", &key, "/v", name])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    for line in stdout.lines() {
        if line.contains(name) {
            if let Some(pos) = line.find("REG_SZ") {
                let val = line[pos + "REG_SZ".len()..].trim();
                if !val.is_empty() {
                    return Some(val.to_string());
                }
            }
        }
    }
    None
}

fn detect_existing_install() -> Option<ExistingInstall> {
    let mut install_dir: Option<PathBuf> = None;
    let mut version: Option<String> = None;

    for scope in ["HKLM", "HKCU"] {
        if let Some(loc) = query_reg_value(scope, "InstallLocation") {
            let p = PathBuf::from(loc);
            if p.join("bin").join("sanctuary-core.exe").is_file() || p.exists() {
                install_dir = Some(p);
                version = query_reg_value(scope, "DisplayVersion");
                break;
            }
        }
    }

    if install_dir.is_none() {
        let def = PathBuf::from(DEFAULT_INSTALL_DIR);
        if def.join("bin").join("sanctuary-core.exe").is_file() {
            install_dir = Some(def);
        }
    }

    let dir = install_dir?;
    if version.is_none() {
        let marker = roaming_config_dir().join(".setup_done");
        if let Ok(text) = std::fs::read_to_string(marker) {
            for line in text.lines() {
                if let Some(v) = line.strip_prefix("version=") {
                    let v = v.trim();
                    if !v.is_empty() {
                        version = Some(v.to_string());
                        break;
                    }
                }
            }
        }
    }
    let ver = version.unwrap_or_else(|| "0.0.0".to_string());
    let cur = parse_version_tuple(&ver);
    let pkg = parse_version_tuple(env!("CARGO_PKG_VERSION"));
    let relation = if cur == pkg {
        InstalledRelation::Same
    } else if cur < pkg {
        InstalledRelation::Older
    } else {
        InstalledRelation::Newer
    };
    Some(ExistingInstall {
        install_dir: dir,
        version: ver,
        relation,
    })
}

struct InstallerApp {
    lang: UiLang,
    existing: Option<ExistingInstall>,
    show_existing_prompt: bool,
    uninstall_purge_data: bool,
    existing_status: Option<String>,
    step: usize,
    scrolled_bottom: bool,
    agreed: bool,
    show_pwd: bool,
    draft: InstallerDraft,
    installed: bool,
    error: Option<String>,
    need_uac_button: bool,
}

impl InstallerApp {
    fn new(cc: &eframe::CreationContext<'_>, lang: UiLang) -> Self {
        install_windows_cjk_font(&cc.egui_ctx);
        let existing = detect_existing_install();
        let show_existing_prompt = existing.as_ref().is_some_and(|e| {
            matches!(e.relation, InstalledRelation::Same | InstalledRelation::Older)
        });
        let mut draft = InstallerDraft::default();
        if let Some(ref e) = existing {
            draft.install_dir = e.install_dir.display().to_string();
        }
        Self {
            lang,
            existing,
            show_existing_prompt,
            uninstall_purge_data: false,
            existing_status: None,
            step: 0,
            scrolled_bottom: false,
            agreed: false,
            show_pwd: false,
            draft,
            installed: false,
            error: None,
            need_uac_button: false,
        }
    }

    fn toggle_lang(&mut self, ctx: &Context) {
        self.lang = self.lang.toggle();
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(
            self.lang
                .t("Sanctuary Core 安装程序", "Sanctuary Core Installer")
                .to_string(),
        ));
    }

    fn draw_row(ui: &mut Ui, label: &str, hint: &str, val: &mut String, pwd: bool) {
        ui.horizontal(|ui| {
            ui.add_sized(Vec2::new(200.0, 26.0), egui::Label::new(label));
            let mut te = TextEdit::singleline(val)
                .desired_width(ui.available_width().max(220.0))
                .hint_text(hint);
            if pwd {
                te = te.password(true);
            }
            ui.add(te);
        });
        ui.add_space(6.0);
    }

    fn commit_install(&mut self) {
        if self.installed {
            self.step = 6;
            return;
        }
        match perform_transactional_install(&self.draft, self.lang) {
            Ok(()) => {
                self.installed = true;
                self.error = None;
                self.need_uac_button = false;
                self.step = 6;
            }
            Err(e) => {
                self.need_uac_button =
                    e.contains("需要管理员权限") || e.contains("Administrator privileges");
                self.error = Some(e);
            }
        }
    }
}

impl eframe::App for InstallerApp {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        let lang = self.lang;

        if self.show_existing_prompt {
            if let Some(existing) = self.existing.clone() {
                let pkg_ver = env!("CARGO_PKG_VERSION");
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        let heading = match existing.relation {
                            InstalledRelation::Same => match lang {
                                UiLang::Zh => format!("检测到已安装相同版本（v{}）", existing.version),
                                UiLang::En => {
                                    format!("Same Version Detected (v{})", existing.version)
                                }
                            },
                            InstalledRelation::Older => match lang {
                                UiLang::Zh => format!(
                                    "检测到已安装较旧版本（v{} → v{}）",
                                    existing.version, pkg_ver
                                ),
                                UiLang::En => format!(
                                    "Older Version Detected (v{} → v{})",
                                    existing.version, pkg_ver
                                ),
                            },
                            InstalledRelation::Newer => String::new(),
                        };
                        ui.heading(heading);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button(lang.toggle_button_label()).clicked() {
                                self.toggle_lang(ctx);
                            }
                        });
                    });
                    ui.add_space(10.0);
                    let detail = match existing.relation {
                        InstalledRelation::Same => match lang {
                            UiLang::Zh => format!(
                                "已检测到现有安装目录：{}\n\n当前安装包版本与已安装版本一致（v{}）。\n请选择「覆盖安装」或「卸载」：",
                                existing.install_dir.display(),
                                pkg_ver
                            ),
                            UiLang::En => format!(
                                "Existing installation directory: {}\n\nThe installer version matches the installed version (v{}).\nChoose \"Overwrite\" or \"Uninstall\":",
                                existing.install_dir.display(),
                                pkg_ver
                            ),
                        },
                        InstalledRelation::Older => match lang {
                            UiLang::Zh => format!(
                                "已检测到现有安装目录：{}\n\n当前安装包版本（v{}）高于已安装版本（v{}）。\n请选择「更新」或「卸载」：",
                                existing.install_dir.display(),
                                pkg_ver,
                                existing.version
                            ),
                            UiLang::En => format!(
                                "Existing installation directory: {}\n\nThe installer version (v{}) is newer than the installed version (v{}).\nChoose \"Update\" or \"Uninstall\":",
                                existing.install_dir.display(),
                                pkg_ver,
                                existing.version
                            ),
                        },
                        InstalledRelation::Newer => String::new(),
                    };
                    ui.label(detail);
                    ui.add_space(14.0);
                    ui.checkbox(
                        &mut self.uninstall_purge_data,
                        lang.t(
                            "卸载时同时删除配置文件（%APPDATA%\\Sanctuary）与本地数据/数据库/日志（%LOCALAPPDATA%\\Sanctuary）",
                            "Also delete config (%APPDATA%\\Sanctuary) and local data/database/logs (%LOCALAPPDATA%\\Sanctuary)",
                        ),
                    );
                    ui.add_space(16.0);
                    ui.horizontal(|ui| {
                        let primary_label = match existing.relation {
                            InstalledRelation::Same => lang.t("覆盖安装", "Overwrite"),
                            InstalledRelation::Older => lang.t("更新", "Update"),
                            InstalledRelation::Newer => lang.t("覆盖安装", "Overwrite"),
                        };
                        if ui.button(primary_label).clicked() {
                            self.show_existing_prompt = false;
                            self.step = 0;
                        }
                        if ui.button(lang.t("卸载", "Uninstall")).clicked() {
                            match perform_standardized_uninstall(
                                &existing.install_dir,
                                self.uninstall_purge_data,
                                lang,
                            ) {
                                Ok(()) => {
                                    self.existing = None;
                                    self.existing_status = Some(
                                        lang.t(
                                            "已完成卸载。您可以关闭本安装程序，或重新启动安装。",
                                            "Uninstallation complete. You may close the installer or reinstall.",
                                        )
                                        .to_string(),
                                    );
                                }
                                Err(e) => {
                                    self.existing_status = Some(match lang {
                                        UiLang::Zh => format!("卸载失败：{}", e),
                                        UiLang::En => format!("Uninstall failed: {}", e),
                                    });
                                }
                            }
                        }
                        if ui.button(lang.t("取消并退出", "Cancel & Exit")).clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });
                    if let Some(ref msg) = self.existing_status {
                        ui.add_space(12.0);
                        ui.label(RichText::new(msg).color(Color32::from_rgb(180, 96, 20)));
                    }
                });
                return;
            } else {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.heading(lang.t("已完成卸载", "Uninstallation Complete"));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button(lang.toggle_button_label()).clicked() {
                                self.toggle_lang(ctx);
                            }
                        });
                    });
                    if let Some(ref msg) = self.existing_status {
                        ui.add_space(8.0);
                        ui.label(msg);
                    }
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        if ui.button(lang.t("重新安装", "Reinstall")).clicked() {
                            self.show_existing_prompt = false;
                            self.step = 0;
                        }
                        if ui
                            .button(lang.t("关闭安装程序", "Close Installer"))
                            .clicked()
                        {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });
                });
                return;
            }
        }

        egui::TopBottomPanel::top("inst_top").show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.heading(lang.t(
                    "Sanctuary Core Windows 安装向导",
                    "Sanctuary Core Windows Setup Wizard",
                ));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(lang.toggle_button_label()).clicked() {
                        self.toggle_lang(ctx);
                    }
                    ui.add_space(8.0);
                    ui.label(match lang {
                        UiLang::Zh => format!("步骤 {} / 8", self.step + 1),
                        UiLang::En => format!("Step {} / 8", self.step + 1),
                    });
                });
            });
            ui.horizontal_wrapped(|ui| {
                for (i, label) in step_labels(lang).iter().enumerate() {
                    let color = if i == self.step {
                        Color32::from_rgb(245, 166, 66)
                    } else if i < self.step {
                        Color32::from_rgb(76, 175, 80)
                    } else {
                        Color32::GRAY
                    };
                    ui.label(RichText::new(*label).color(color).size(12.0));
                }
            });
            ui.add_space(4.0);
        });

        egui::TopBottomPanel::bottom("inst_bottom").show(ctx, |ui| {
            if let Some(err) = &self.error {
                ui.label(RichText::new(err).color(Color32::from_rgb(235, 87, 87)));
                if self.need_uac_button
                    && ui
                        .button(lang.t(
                            "以管理员身份重新启动安装程序 (UAC)",
                            "Restart Installer as Administrator (UAC)",
                        ))
                        .clicked()
                {
                    let _ = request_uac_elevation(&[]);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if self.step > 0
                    && self.step < 6
                    && ui.button(lang.t("上一步", "Back")).clicked()
                {
                    self.error = None;
                    self.step -= 1;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| match self.step {
                    0 => {
                        ui.add_enabled_ui(self.scrolled_bottom && self.agreed, |ui| {
                            if ui
                                .button(lang.t("同意并继续", "Agree & Continue"))
                                .clicked()
                            {
                                self.step = 1;
                            }
                        });
                    }
                    1 => {
                        if ui.button(lang.t("下一步", "Next")).clicked() {
                            self.step = 2;
                        }
                    }
                    2 => {
                        if ui.button(lang.t("下一步", "Next")).clicked() {
                            match validate_core_inputs(&self.draft, lang) {
                                Ok(_) => {
                                    self.error = None;
                                    self.step = 3;
                                }
                                Err(e) => self.error = Some(e),
                            }
                        }
                    }
                    3 => {
                        if ui.button(lang.t("下一步", "Next")).clicked() {
                            self.step = 4;
                        }
                        if ui
                            .button(lang.t("跳过并保持默认", "Skip & Use Defaults"))
                            .clicked()
                        {
                            self.draft.enable_music = true;
                            self.draft.enable_sync = true;
                            self.draft.enable_x_login = true;
                            self.step = 4;
                        }
                    }
                    4 => {
                        if ui.button(lang.t("下一步", "Next")).clicked() {
                            self.step = 5;
                        }
                        if ui
                            .button(lang.t("跳过并保持默认", "Skip & Use Defaults"))
                            .clicked()
                        {
                            self.draft.x_username.clear();
                            self.draft.x_bearer_token.clear();
                            self.draft.x_rss_url.clear();
                            self.draft.supabase_url.clear();
                            self.draft.supabase_publishable_key.clear();
                            self.draft.qq_number.clear();
                            self.draft.qq_password.clear();
                            self.step = 5;
                        }
                    }
                    5 => {
                        if ui
                            .button(lang.t("开始安装并保存配置", "Install & Save Config"))
                            .clicked()
                        {
                            self.commit_install();
                        }
                        if ui
                            .button(lang.t("跳过并保持默认", "Skip & Use Defaults"))
                            .clicked()
                        {
                            self.draft.spam_max_per_min = "10".to_string();
                            self.draft.spam_max_per_5min = "25".to_string();
                            self.draft.spam_mute_secs = "7200".to_string();
                            self.commit_install();
                        }
                    }
                    6 => {
                        if ui.button(lang.t("下一步", "Next")).clicked() {
                            self.step = 7;
                        }
                    }
                    _ => {
                        if ui
                            .button(lang.t("立即启动 Sanctuary Core", "Launch Sanctuary Core"))
                            .clicked()
                        {
                            let exe = PathBuf::from(self.draft.install_dir.trim())
                                .join("bin")
                                .join("sanctuary-core.exe");
                            let _ = Command::new(exe).spawn();
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        if ui
                            .button(lang.t("关闭安装程序", "Close Installer"))
                            .clicked()
                        {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    }
                });
            });
            ui.add_space(4.0);
        });

        egui::CentralPanel::default().show(ctx, |ui| match self.step {
            0 => {
                ui.label(lang.t(
                    "请完整阅读《基础协议》（必须滑动至底部方可继续）：",
                    "Please read the License Agreement in full (scroll to the bottom to continue):",
                ));
                ui.add_space(6.0);
                let t = MdTheme::from_ui(ui);
                let h = (ui.available_height() - 48.0).max(200.0);
                Frame::none()
                    .fill(t.surface)
                    .stroke(Stroke::new(1.0_f32, t.outline_variant))
                    .rounding(Rounding::same(10.0))
                    .inner_margin(Margin::symmetric(14.0, 10.0))
                    .show(ui, |ui| {
                        let out = ScrollArea::vertical()
                            .id_salt("win_agreement")
                            .max_height(h)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                draw_markdown_reader(ui, lang.agreement_md());
                            });
                        if out.content_size.y <= out.inner_rect.height() + 4.0
                            || out.state.offset.y + out.inner_rect.height()
                                >= out.content_size.y - 24.0
                        {
                            self.scrolled_bottom = true;
                        }
                    });
                ui.add_space(6.0);
                ui.add_enabled_ui(self.scrolled_bottom, |ui| {
                    ui.checkbox(
                        &mut self.agreed,
                        lang.t(
                            "我已完整阅读并同意《Sanctuary Core 基础协议与免责条款》",
                            "I have read and agree to the Sanctuary Core License Agreement & Terms of Use",
                        ),
                    );
                });
            }
            1 => {
                Self::draw_row(
                    ui,
                    lang.t("安装目录", "Install Directory"),
                    DEFAULT_INSTALL_DIR,
                    &mut self.draft.install_dir,
                    false,
                );
                let info = match lang {
                    UiLang::Zh => format!(
                        "运行程序：{}\\bin\\sanctuary-core.exe\n协议与说明：{}\\doc\\\n配置文件：{}\n持久化数据：{}\\Data\n数据库：{}\\Database\n运行日志：{}\\Logs",
                        self.draft.install_dir.trim(),
                        self.draft.install_dir.trim(),
                        roaming_config_dir().display(),
                        local_root_dir().display(),
                        local_root_dir().display(),
                        local_root_dir().display(),
                    ),
                    UiLang::En => format!(
                        "Binary: {}\\bin\\sanctuary-core.exe\nDocs: {}\\doc\\\nConfig: {}\nData: {}\\Data\nDatabase: {}\\Database\nLogs: {}\\Logs",
                        self.draft.install_dir.trim(),
                        self.draft.install_dir.trim(),
                        roaming_config_dir().display(),
                        local_root_dir().display(),
                        local_root_dir().display(),
                        local_root_dir().display(),
                    ),
                };
                ui.label(info);
                ui.add_space(10.0);
                ui.checkbox(
                    &mut self.draft.create_desktop_shortcut,
                    lang.t(
                        "安装完成后在桌面添加快捷方式",
                        "Create a Desktop shortcut after installation",
                    ),
                );
            }
            2 => {
                Self::draw_row(
                    ui,
                    "owner_username",
                    "owner_name",
                    &mut self.draft.owner_username,
                    false,
                );
                Self::draw_row(
                    ui,
                    "owner_password",
                    lang.t(
                        "至少 8 位，需含大小写字母、数字和标点符号",
                        "At least 8 chars: upper, lower, digit & symbol",
                    ),
                    &mut self.draft.owner_password,
                    !self.show_pwd,
                );
                Self::draw_row(
                    ui,
                    lang.t("确认密码", "Confirm Password"),
                    lang.t("再次输入博主密码", "Re-enter owner password"),
                    &mut self.draft.owner_password_confirm,
                    !self.show_pwd,
                );
                Self::draw_row(
                    ui,
                    "owner_secret",
                    lang.t("高熵随机密钥", "High-entropy random secret"),
                    &mut self.draft.owner_secret,
                    false,
                );
                Self::draw_row(
                    ui,
                    "server_port",
                    "30087",
                    &mut self.draft.server_port,
                    false,
                );
                ui.checkbox(
                    &mut self.show_pwd,
                    lang.t("显示明文密码", "Show passwords"),
                );
                ui.add_space(8.0);
                ui.checkbox(
                    &mut self.draft.import_style_pack,
                    lang.t(
                        "导入个性化 style_pack 样式包",
                        "Import custom style_pack theme",
                    ),
                );
                if self.draft.import_style_pack {
                    Self::draw_row(
                        ui,
                        lang.t("本地 .style 路径", "Local .style Path"),
                        r"C:\path\to\MyTheme.style",
                        &mut self.draft.style_pack_source_dir,
                        false,
                    );
                }
            }
            3 => {
                ui.checkbox(
                    &mut self.draft.enable_music,
                    lang.t(
                        "开启内置音乐曲库与播放功能 (enable_music)",
                        "Enable built-in music library & player (enable_music)",
                    ),
                );
                ui.checkbox(
                    &mut self.draft.enable_sync,
                    lang.t(
                        "开启 X / QQ 空间同步功能 (enable_sync)",
                        "Enable X / Qzone content sync (enable_sync)",
                    ),
                );
                ui.checkbox(
                    &mut self.draft.enable_x_login,
                    lang.t(
                        "开启通过 X (Supabase OAuth) 登录 (enable_x_login)",
                        "Enable Sign in with X via Supabase OAuth (enable_x_login)",
                    ),
                );
            }
            4 => {
                Frame::none()
                    .fill(Color32::from_rgb(255, 243, 224))
                    .stroke(Stroke::new(1.5_f32, Color32::from_rgb(230, 81, 0)))
                    .rounding(Rounding::same(8.0))
                    .inner_margin(Margin::symmetric(12.0, 8.0))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(lang.t(
                                "不会上传任何个人信息到在线服务器，若有顾虑请勿填写",
                                "No personal information is uploaded to any online server. Leave blank if you prefer.",
                            ))
                            .font(font_medium(14.0))
                            .strong()
                            .color(Color32::from_rgb(191, 54, 12)),
                        );
                    });
                ui.add_space(10.0);
                let opt = lang.t("可选", "Optional");
                ScrollArea::vertical().show(ui, |ui| {
                    Self::draw_row(
                        ui,
                        lang.t("X 用户名", "X Username"),
                        lang.t("不含 @", "Without @"),
                        &mut self.draft.x_username,
                        false,
                    );
                    Self::draw_row(
                        ui,
                        "X Bearer Token",
                        opt,
                        &mut self.draft.x_bearer_token,
                        !self.show_pwd,
                    );
                    Self::draw_row(
                        ui,
                        lang.t("X RSS 地址", "X RSS URL"),
                        opt,
                        &mut self.draft.x_rss_url,
                        false,
                    );
                    Self::draw_row(
                        ui,
                        "Supabase URL",
                        opt,
                        &mut self.draft.supabase_url,
                        false,
                    );
                    Self::draw_row(
                        ui,
                        "Supabase Key",
                        opt,
                        &mut self.draft.supabase_publishable_key,
                        !self.show_pwd,
                    );
                    Self::draw_row(
                        ui,
                        lang.t("QQ 号", "QQ Number"),
                        opt,
                        &mut self.draft.qq_number,
                        false,
                    );
                    Self::draw_row(
                        ui,
                        lang.t("QQ 密码", "QQ Password"),
                        opt,
                        &mut self.draft.qq_password,
                        !self.show_pwd,
                    );
                    Self::draw_row(
                        ui,
                        lang.t("QQ 空间地址", "Qzone Base URL"),
                        "https://user.qzone.qq.com",
                        &mut self.draft.qzone_base_url,
                        false,
                    );
                });
            }
            5 => {
                Self::draw_row(
                    ui,
                    lang.t("1 分钟最大发言条数", "Max posts per 1 min"),
                    "10",
                    &mut self.draft.spam_max_per_min,
                    false,
                );
                Self::draw_row(
                    ui,
                    lang.t("5 分钟最大发言条数", "Max posts per 5 min"),
                    "25",
                    &mut self.draft.spam_max_per_5min,
                    false,
                );
                Self::draw_row(
                    ui,
                    lang.t("自动禁言时长（秒）", "Auto-mute duration (secs)"),
                    "7200",
                    &mut self.draft.spam_mute_secs,
                    false,
                );
            }
            6 => {
                ui.label(lang.t(
                    "安装已完成！以下是《Sanctuary Core 使用说明》：",
                    "Installation complete! Here is the Sanctuary Core Usage Guide:",
                ));
                ui.add_space(6.0);
                let t = MdTheme::from_ui(ui);
                let h = (ui.available_height() - 12.0).max(200.0);
                Frame::none()
                    .fill(t.surface)
                    .stroke(Stroke::new(1.0_f32, t.outline_variant))
                    .rounding(Rounding::same(10.0))
                    .inner_margin(Margin::symmetric(14.0, 10.0))
                    .show(ui, |ui| {
                        ScrollArea::vertical()
                            .id_salt("win_usage")
                            .max_height(h)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                draw_markdown_reader(ui, lang.usage_md());
                            });
                    });
            }
            _ => {
                ui.heading(lang.t(
                    "Sanctuary Core 安装与初始化完成",
                    "Sanctuary Core Installation Complete",
                ));
                ui.add_space(8.0);
                ui.label(format!(
                    "{}{}",
                    lang.t("安装目录：", "Install Directory: "),
                    self.draft.install_dir.trim()
                ));
                ui.label(format!(
                    "{}{}",
                    lang.t("配置目录：", "Config Directory: "),
                    roaming_config_dir().display()
                ));
                ui.label(format!(
                    "{}{}",
                    lang.t("数据目录：", "Data Directory: "),
                    local_root_dir().display()
                ));
                if let Some(startup_lnk) = startup_shortcut_path() {
                    ui.label(format!(
                        "{}{}",
                        lang.t("启动目录快捷入口：", "Startup Shortcut: "),
                        startup_lnk.display()
                    ));
                }
            }
        });
    }
}

struct UninstallerApp {
    lang: UiLang,
    install_dir: PathBuf,
    purge_user_data: bool,
    done: bool,
    status_msg: Option<String>,
}

impl UninstallerApp {
    fn new(cc: &eframe::CreationContext<'_>, install_dir: PathBuf, lang: UiLang) -> Self {
        install_windows_cjk_font(&cc.egui_ctx);
        Self {
            lang,
            install_dir,
            purge_user_data: false,
            done: false,
            status_msg: None,
        }
    }
}

impl eframe::App for UninstallerApp {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        let lang = self.lang;
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading(lang.t(
                    "Sanctuary Core 标准化卸载程序",
                    "Sanctuary Core Uninstaller",
                ));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(lang.toggle_button_label()).clicked() {
                        self.lang = self.lang.toggle();
                        ctx.send_viewport_cmd(egui::ViewportCommand::Title(
                            self.lang
                                .t("卸载 Sanctuary Core", "Uninstall Sanctuary Core")
                                .to_string(),
                        ));
                    }
                });
            });
            ui.add_space(8.0);
            ui.label(format!(
                "{}{}",
                lang.t("待卸载安装目录：", "Install Directory: "),
                self.install_dir.display()
            ));
            ui.add_space(8.0);
            ui.checkbox(
                &mut self.purge_user_data,
                lang.t(
                    "同时删除配置文件（%APPDATA%\\Sanctuary）与本地数据/数据库/日志（%LOCALAPPDATA%\\Sanctuary）",
                    "Also delete config (%APPDATA%\\Sanctuary) and local data/database/logs (%LOCALAPPDATA%\\Sanctuary)",
                ),
            );
            ui.add_space(12.0);
            if let Some(msg) = &self.status_msg {
                ui.label(msg);
                ui.add_space(8.0);
            }
            ui.horizontal(|ui| {
                if !self.done && ui.button(lang.t("确认卸载", "Confirm Uninstall")).clicked() {
                    match perform_standardized_uninstall(
                        &self.install_dir,
                        self.purge_user_data,
                        lang,
                    ) {
                        Ok(()) => {
                            self.done = true;
                            self.status_msg = Some(
                                lang.t(
                                    "Sanctuary Core 已完成标准化卸载。",
                                    "Sanctuary Core has been uninstalled.",
                                )
                                .to_string(),
                            );
                        }
                        Err(e) => {
                            self.status_msg = Some(e);
                        }
                    }
                }
                if ui.button(lang.t("关闭", "Close")).clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });
    }
}

fn cli_prompt(prompt: &str) -> Option<String> {
    use std::io::Write;
    print!("{}", prompt);
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    match std::io::stdin().read_line(&mut line) {
        Ok(0) | Err(_) => None,
        Ok(_) => Some(line.trim().to_string()),
    }
}

fn cli_prompt_default(label: &str, default_val: &str) -> Option<String> {
    let v = cli_prompt(&format!("{} [{}]: ", label, default_val))?;
    if v.is_empty() {
        Some(default_val.to_string())
    } else {
        Some(v)
    }
}

fn cli_prompt_yes_no(prompt: &str, default_yes: bool) -> Option<bool> {
    let suffix = if default_yes { "[Y/n]" } else { "[y/N]" };
    let v = cli_prompt(&format!("{} {}: ", prompt, suffix))?;
    if v.is_empty() {
        return Some(default_yes);
    }
    Some(matches!(
        v.to_ascii_lowercase().as_str(),
        "y" | "yes" | "1" | "true"
    ))
}

fn run_cli_uninstaller(install_dir: &Path, mut lang: UiLang) {
    let _ = (|| -> Option<()> {
        println!("\n============================================================");
        println!(
            "{}",
            lang.t(
                "  Sanctuary Core 命令行卸载程序 (-nogui)",
                "  Sanctuary Core CLI Uninstaller (-nogui)"
            )
        );
        println!("============================================================");
        let lc = cli_prompt(lang.t(
            "语言切换: [Enter] 保持当前 / 1=中文 / 2=English > ",
            "Language: [Enter] Keep / 1=中文 / 2=English > ",
        ))?;
        if lc == "1" {
            lang = UiLang::Zh;
        } else if lc == "2" {
            lang = UiLang::En;
        }
        println!(
            "{}: {}",
            lang.t("待卸载安装目录", "Install Directory"),
            install_dir.display()
        );
        let purge = cli_prompt_yes_no(
            lang.t(
                "同时删除配置文件（%APPDATA%\\Sanctuary）与本地数据/数据库/日志（%LOCALAPPDATA%\\Sanctuary）？",
                "Also delete config (%APPDATA%\\Sanctuary) and local data/database/logs (%LOCALAPPDATA%\\Sanctuary)?",
            ),
            false,
        )?;
        if !cli_prompt_yes_no(lang.t("确认执行卸载？", "Proceed with uninstall?"), false)? {
            println!("{}", lang.t("已取消卸载。", "Uninstall cancelled."));
            return Some(());
        }
        match perform_standardized_uninstall(install_dir, purge, lang) {
            Ok(()) => println!("{}", lang.t("已完成标准化卸载。", "Uninstallation complete.")),
            Err(e) => eprintln!("{}: {}", lang.t("卸载失败", "Uninstall failed"), e),
        }
        Some(())
    })();
}

fn run_cli_installer(mut lang: UiLang) {
    let _ = (|| -> Option<()> {
        println!("\n============================================================");
        println!(
            "{}",
            lang.t(
                "  Sanctuary Core Windows 命令行安装程序 (-nogui)",
                "  Sanctuary Core Windows CLI Installer (-nogui)"
            )
        );
        println!("============================================================");
        let lc = cli_prompt(lang.t(
            "语言切换: [Enter] 保持当前 / 1=中文 / 2=English > ",
            "Language: [Enter] Keep / 1=中文 / 2=English > ",
        ))?;
        if lc == "1" {
            lang = UiLang::Zh;
        } else if lc == "2" {
            lang = UiLang::En;
        }

        let mut draft = InstallerDraft::default();
        if let Some(existing) = detect_existing_install() {
            draft.install_dir = existing.install_dir.display().to_string();
            if matches!(
                existing.relation,
                InstalledRelation::Same | InstalledRelation::Older
            ) {
                println!(
                    "\n{}: {} (v{} -> v{})",
                    lang.t("检测到已安装版本", "Existing installation detected"),
                    existing.install_dir.display(),
                    existing.version,
                    env!("CARGO_PKG_VERSION")
                );
                let act = cli_prompt(lang.t(
                    "请选择操作: [1] 覆盖/更新安装  [2] 卸载  [0] 退出 > ",
                    "Choose action: [1] Overwrite/Update  [2] Uninstall  [0] Exit > ",
                ))?;
                match act.as_str() {
                    "2" => {
                        run_cli_uninstaller(&existing.install_dir, lang);
                        return Some(());
                    }
                    "0" => return Some(()),
                    _ => {}
                }
            }
        }

        // Step 1: License
        println!(
            "\n[1/8] {}",
            lang.t("基础协议与免责条款", "License Agreement & Terms of Use")
        );
        for line in lang.agreement_md().lines().take(24) {
            println!("{}", line);
        }
        loop {
            let ans = cli_prompt(lang.t(
                "是否同意《基础协议》？(y=同意 / v=查看全文 / n=退出): ",
                "Accept License Agreement? (y=Accept / v=View full / n=Exit): ",
            ))?;
            match ans.to_ascii_lowercase().as_str() {
                "v" => println!("\n{}\n", lang.agreement_md()),
                "y" | "yes" => break,
                "n" | "no" | "q" => return Some(()),
                _ => {}
            }
        }

        // Step 2: Install Directory
        println!(
            "\n[2/8] {}",
            lang.t("安装目录与快捷方式", "Install Directory & Shortcuts")
        );
        draft.install_dir =
            cli_prompt_default(lang.t("安装目录", "Install Directory"), &draft.install_dir)?;
        draft.create_desktop_shortcut = cli_prompt_yes_no(
            lang.t("安装完成后在桌面添加快捷方式？", "Create Desktop shortcut?"),
            true,
        )?;

        // Step 3: Core config
        println!("\n[3/8] {}", lang.t("核心配置", "Core Configuration"));
        loop {
            draft.owner_username = cli_prompt_default("owner_username", &draft.owner_username)?;
            draft.owner_password = cli_prompt(lang.t(
                "owner_password (至少8位，含大小写字母、数字和标点): ",
                "owner_password (>=8 chars: upper, lower, digit, symbol): ",
            ))?;
            draft.owner_password_confirm =
                cli_prompt(lang.t("确认密码: ", "Confirm Password: "))?;
            draft.owner_secret = cli_prompt_default("owner_secret", &draft.owner_secret)?;
            draft.server_port = cli_prompt_default("server_port", &draft.server_port)?;
            draft.import_style_pack = cli_prompt_yes_no(
                lang.t("是否导入本地 .style 样式包？", "Import local .style theme pack?"),
                false,
            )?;
            if draft.import_style_pack {
                draft.style_pack_source_dir =
                    cli_prompt(lang.t("本地 .style 路径: ", "Local .style path: "))?;
            }
            match validate_core_inputs(&draft, lang) {
                Ok(_) => break,
                Err(e) => println!("{}: {}", lang.t("校验失败", "Validation error"), e),
            }
        }

        // Step 4: Features
        println!("\n[4/8] {}", lang.t("可选功能", "Optional Features"));
        if cli_prompt_yes_no(
            lang.t(
                "是否自定义可选功能？（选 N 保持默认全部开启）",
                "Customize features? (N keeps defaults)",
            ),
            false,
        )? {
            draft.enable_music = cli_prompt_yes_no("enable_music?", draft.enable_music)?;
            draft.enable_sync = cli_prompt_yes_no("enable_sync?", draft.enable_sync)?;
            draft.enable_x_login = cli_prompt_yes_no("enable_x_login?", draft.enable_x_login)?;
        }

        // Step 5: Credentials
        println!("\n[5/8] {}", lang.t("账号凭据（可选）", "Credentials (Optional)"));
        println!(
            "  {}",
            lang.t(
                "不会上传任何个人信息到在线服务器，若有顾虑请直接跳过。",
                "No personal data is uploaded to any online server. Skip if preferred."
            )
        );
        if cli_prompt_yes_no(
            lang.t("是否现在填写 X / QQ 凭据？", "Configure X / QQ credentials now?"),
            false,
        )? {
            draft.x_username = cli_prompt_default("X Username", &draft.x_username)?;
            draft.x_bearer_token = cli_prompt_default("X Bearer Token", &draft.x_bearer_token)?;
            draft.x_rss_url = cli_prompt_default("X RSS URL", &draft.x_rss_url)?;
            draft.supabase_url = cli_prompt_default("Supabase URL", &draft.supabase_url)?;
            draft.supabase_publishable_key =
                cli_prompt_default("Supabase Key", &draft.supabase_publishable_key)?;
            draft.qq_number =
                cli_prompt_default(lang.t("QQ 号", "QQ Number"), &draft.qq_number)?;
            draft.qq_password =
                cli_prompt_default(lang.t("QQ 密码", "QQ Password"), &draft.qq_password)?;
            draft.qzone_base_url = cli_prompt_default("Qzone Base URL", &draft.qzone_base_url)?;
        }

        // Step 6: Anti-spam
        println!("\n[6/8] {}", lang.t("社区发言规范", "Community Anti-Spam"));
        if cli_prompt_yes_no(
            lang.t("是否自定义防刷屏参数？", "Customize anti-spam parameters?"),
            false,
        )? {
            loop {
                draft.spam_max_per_min = cli_prompt_default(
                    lang.t("1 分钟最大发言条数", "Max posts / 1 min"),
                    &draft.spam_max_per_min,
                )?;
                draft.spam_max_per_5min = cli_prompt_default(
                    lang.t("5 分钟最大发言条数", "Max posts / 5 min"),
                    &draft.spam_max_per_5min,
                )?;
                draft.spam_mute_secs = cli_prompt_default(
                    lang.t("自动禁言时长（秒）", "Auto-mute secs"),
                    &draft.spam_mute_secs,
                )?;
                match validate_community_inputs(&draft, lang) {
                    Ok(_) => break,
                    Err(e) => println!("{}: {}", lang.t("校验失败", "Validation error"), e),
                }
            }
        }

        println!(
            "\n{}",
            lang.t("正在执行安装并写入配置...", "Installing and saving configuration...")
        );
        if let Err(e) = perform_transactional_install(&draft, lang) {
            eprintln!("{}: {}", lang.t("安装失败", "Installation failed"), e);
            return Some(());
        }

        // Step 7 & 8: Done
        println!("\n[7/8] {}", lang.t("安装已完成！", "Installation complete!"));
        println!(
            "  {}: {}",
            lang.t("安装目录", "Install Dir"),
            draft.install_dir.trim()
        );
        println!(
            "  {}: {}",
            lang.t("配置目录", "Config Dir"),
            roaming_config_dir().display()
        );
        println!(
            "  {}: {}",
            lang.t("数据目录", "Data Dir"),
            local_root_dir().display()
        );
        println!(
            "  {}: {}",
            lang.t("使用说明", "Usage Guide"),
            PathBuf::from(draft.install_dir.trim())
                .join("doc")
                .join("USAGE.md")
                .display()
        );
        println!("\n[8/8] {}", lang.t("完成", "Finish"));
        if cli_prompt_yes_no(
            lang.t(
                "是否立即以命令行模式 (-nogui) 启动 Sanctuary Core？",
                "Launch Sanctuary Core in CLI mode (-nogui) now?",
            ),
            true,
        )? {
            let exe = PathBuf::from(draft.install_dir.trim())
                .join("bin")
                .join("sanctuary-core.exe");
            let _ = Command::new(exe).arg("-nogui").status();
        }
        Some(())
    })();
}

fn main() -> eframe::Result<()> {
    let mut uninstall = false;
    let mut no_gui = false;
    let mut install_dir = PathBuf::from(DEFAULT_INSTALL_DIR);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--uninstall" => uninstall = true,
            "-nogui" | "--nogui" | "--cli" => no_gui = true,
            "--install-dir" => {
                if let Some(p) = args.next() {
                    install_dir = PathBuf::from(p);
                }
            }
            _ => {}
        }
    }

    let lang = detect_system_lang();
    if no_gui || !has_gui_environment() {
        if uninstall {
            run_cli_uninstaller(&install_dir, lang);
        } else {
            run_cli_installer(lang);
        }
        return Ok(());
    }

    detach_console_for_gui();
    let app_icon = load_window_icon().map(Arc::new);

    if uninstall {
        let title = lang.t("卸载 Sanctuary Core", "Uninstall Sanctuary Core");
        let mut viewport = egui::ViewportBuilder::default()
            .with_title(title)
            .with_inner_size([560.0, 260.0]);
        if let Some(icon) = app_icon {
            viewport = viewport.with_icon(icon);
        }
        let opts = eframe::NativeOptions {
            viewport,
            ..Default::default()
        };
        eframe::run_native(
            title,
            opts,
            Box::new(move |cc| Ok(Box::new(UninstallerApp::new(cc, install_dir, lang)))),
        )
    } else {
        let title = lang.t("Sanctuary Core 安装程序", "Sanctuary Core Installer");
        let mut viewport = egui::ViewportBuilder::default()
            .with_title(title)
            .with_inner_size([840.0, 640.0])
            .with_min_inner_size([640.0, 480.0]);
        if let Some(icon) = app_icon {
            viewport = viewport.with_icon(icon);
        }
        let opts = eframe::NativeOptions {
            viewport,
            ..Default::default()
        };
        eframe::run_native(
            title,
            opts,
            Box::new(move |cc| Ok(Box::new(InstallerApp::new(cc, lang)))),
        )
    }
}
