//! # 8 步首次安装与初始化配置向导（`setup_wizard`）
//!
//! 跨平台统一的 Material 3 初始化引导界面（支持中英文自动检测与界面内实时切换），覆盖完整的 8 个步骤：
//! 1. 阅读《基础协议》（必须滑动至底部并勾选同意后方可继续）；
//! 2. 确认运行目录与文档位置，并选择是否在桌面添加快捷方式；
//! 3. 配置 `owner_username`、`owner_password`、`owner_secret`、`server_port`，并可选导入个性化 `style_pack`；
//! 4. 开启或关闭可选功能（音乐曲库、X/QQ 同步、通过 X 登录）——可跳过并保持默认；
//! 5. 填写 X、QQ 账号与同步凭据（加粗隐私提示）——可跳过并保持默认；
//! 6. 配置社区发言规范参数（1 分钟/5 分钟发言频率上限、自动禁言时长）——可跳过并保持默认；
//! 7. 展示《使用说明》；
//! 8. 立即打开应用或关闭安装向导。
//!
//! 所有磁盘写入采用原子替换（`.tmp` + 重命名）与失败自动回滚，避免中途异常留下半成品配置。

#[cfg(feature = "gui")]
use crate::app::gui::{
    ButtonVariant, DEFAULT_HUE, M3Palette, apply_m3_theme, build_app_icon_data, draw_m3_badge,
    draw_m3_pill_button, draw_m3_switch, font_medium, font_mono, font_regular, install_cjk_fonts,
    install_m3_spacing, m3_card,
};
use crate::config::{self, AppSetting};
use crate::db;
use crate::paths;
#[cfg(feature = "gui")]
use egui::{
    Align, Context, Frame, Layout, Margin, RichText, Rounding, ScrollArea, Stroke, TextEdit, Ui,
    Vec2,
};
use std::path::{Path, PathBuf};
#[cfg(feature = "gui")]
use std::sync::{Arc, Mutex};

const EMBEDDED_AGREEMENT_MD: &str = include_str!("../../docs/zh/LICENSE_AGREEMENT.md");
const EMBEDDED_AGREEMENT_EN_MD: &str = include_str!("../../docs/en/LICENSE_AGREEMENT.md");
const EMBEDDED_USAGE_MD: &str = include_str!("../../docs/zh/usage.md");
const EMBEDDED_USAGE_EN_MD: &str = include_str!("../../docs/en/usage.md");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WizardLang {
    Zh,
    En,
}

impl WizardLang {
    #[cfg(feature = "gui")]
    pub fn toggle(self) -> Self {
        match self {
            WizardLang::Zh => WizardLang::En,
            WizardLang::En => WizardLang::Zh,
        }
    }

    #[cfg(feature = "gui")]
    pub fn toggle_label(self) -> &'static str {
        match self {
            WizardLang::Zh => "English",
            WizardLang::En => "中文",
        }
    }

    pub fn t<'a>(self, zh: &'a str, en: &'a str) -> &'a str {
        match self {
            WizardLang::Zh => zh,
            WizardLang::En => en,
        }
    }
}

#[cfg(target_os = "windows")]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetUserDefaultUILanguage() -> u16;
}

/// 自动检测操作系统语言：中文（无论繁简）返回 `Zh`，其余返回 `En`。
pub fn detect_system_lang() -> WizardLang {
    #[cfg(target_os = "windows")]
    {
        let lang_id = unsafe { GetUserDefaultUILanguage() };
        return if (lang_id & 0x03FF) == 0x04 {
            WizardLang::Zh
        } else {
            WizardLang::En
        };
    }

    #[cfg(not(target_os = "windows"))]
    {
        for key in ["LC_ALL", "LC_MESSAGES", "LANGUAGE", "LANG"] {
            if let Ok(val) = std::env::var(key) {
                let low = val.trim().to_ascii_lowercase();
                if low.starts_with("zh") {
                    return WizardLang::Zh;
                }
                if !low.is_empty() && low != "c" && low != "posix" && !low.starts_with("c.") {
                    #[cfg(not(target_os = "macos"))]
                    return WizardLang::En;
                }
            }
        }
        #[cfg(target_os = "macos")]
        {
            if let Ok(out) = std::process::Command::new("defaults")
                .args(["read", "-g", "AppleLanguages"])
                .output()
            {
                if out.status.success() {
                    let s = String::from_utf8_lossy(&out.stdout);
                    for line in s.lines() {
                        let t = line
                            .trim()
                            .trim_matches(|c| c == '"' || c == ',' || c == ' ');
                        if t.is_empty() || t == "(" || t == ")" {
                            continue;
                        }
                        return if t.to_ascii_lowercase().starts_with("zh") {
                            WizardLang::Zh
                        } else {
                            WizardLang::En
                        };
                    }
                }
            }
        }
        WizardLang::En
    }
}

#[cfg(feature = "gui")]
const STEP_TITLES_ZH: [&str; 8] = [
    "1. 基础协议",
    "2. 目录与快捷方式",
    "3. 核心与样式包",
    "4. 可选功能",
    "5. X 与 QQ 凭据",
    "6. 社区发言规范",
    "7. 使用说明",
    "8. 完成",
];

#[cfg(feature = "gui")]
const STEP_TITLES_EN: [&str; 8] = [
    "1. License",
    "2. Paths & Shortcut",
    "3. Core & Theme",
    "4. Features",
    "5. Credentials",
    "6. Anti-Spam",
    "7. Usage Guide",
    "8. Finish",
];

#[cfg(feature = "gui")]
fn step_titles(lang: WizardLang) -> &'static [&'static str; 8] {
    match lang {
        WizardLang::Zh => &STEP_TITLES_ZH,
        WizardLang::En => &STEP_TITLES_EN,
    }
}

/// 向导关闭后的后续动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WizardOutcome {
    /// 启动主服务端与原生 GUI。
    LaunchApp,
    /// 直接退出程序。
    Exit,
}

/// 8 步向导收集的配置表单数据。
#[derive(Debug, Clone)]
pub struct WizardDraft {
    pub create_desktop_shortcut: bool,
    pub owner_username: String,
    pub owner_password: String,
    pub owner_password_confirm: String,
    pub owner_secret: String,
    pub server_port: String,
    pub import_style_pack: bool,
    pub style_pack_source_dir: String,
    pub style_pack_name: String,
    pub enable_music: bool,
    pub enable_sync: bool,
    pub enable_x_login: bool,
    pub x_username: String,
    pub x_bearer_token: String,
    pub x_rss_url: String,
    pub supabase_url: String,
    pub supabase_publishable_key: String,
    pub qq_number: String,
    pub qq_password: String,
    pub qzone_base_url: String,
    pub spam_max_per_min: String,
    pub spam_max_per_5min: String,
    pub spam_mute_secs: String,
}

impl Default for WizardDraft {
    fn default() -> Self {
        let existing = if config::setting_json_path().is_file() {
            config::load_app_setting_fresh()
        } else {
            AppSetting::default()
        };
        let default_user = if existing.owner_username.trim().is_empty() {
            "owner_name".to_string()
        } else {
            existing.owner_username.clone()
        };
        let default_secret = if existing.owner_secret.trim().is_empty()
            || existing.owner_secret == "owner-local-dev-secret"
        {
            generate_random_secret()
        } else {
            existing.owner_secret.clone()
        };
        let default_qzone = if existing.qzone_base_url.trim().is_empty() {
            "https://user.qzone.qq.com".to_string()
        } else {
            existing.qzone_base_url.clone()
        };

        Self {
            create_desktop_shortcut: true,
            owner_username: default_user,
            owner_password: String::new(),
            owner_password_confirm: String::new(),
            owner_secret: default_secret,
            server_port: existing.server_port.to_string(),
            import_style_pack: false,
            style_pack_source_dir: String::new(),
            style_pack_name: if existing.style_pack.trim().is_empty() {
                "Material-Design-3".to_string()
            } else {
                existing.style_pack
            },
            enable_music: existing.enable_music,
            enable_sync: existing.enable_sync,
            enable_x_login: existing.enable_x_login,
            x_username: existing.x_username,
            x_bearer_token: existing.x_bearer_token,
            x_rss_url: existing.x_rss_url,
            supabase_url: existing.supabase_url,
            supabase_publishable_key: existing.supabase_publishable_key,
            qq_number: existing.qq_number,
            qq_password: existing.qq_password,
            qzone_base_url: default_qzone,
            spam_max_per_min: existing.spam_max_per_min.to_string(),
            spam_max_per_5min: existing.spam_max_per_5min.to_string(),
            spam_mute_secs: existing.spam_mute_secs.to_string(),
        }
    }
}

/// 生成 32 位高熵十六进制随机密钥。
pub fn generate_random_secret() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        &uuid::Uuid::new_v4().simple().to_string()[..16]
    )
}

/// 判断是否应在首次启动时自动运行初始化向导。
pub fn should_auto_run_wizard() -> bool {
    let p = paths::app_paths();
    !p.portable && !paths::setup_done_marker_path().exists()
}

/// 校验第 3 步核心配置表单。
pub fn validate_core_step(draft: &WizardDraft) -> Result<u16, String> {
    validate_core_step_lang(draft, WizardLang::Zh)
}

fn validate_core_step_lang(draft: &WizardDraft, lang: WizardLang) -> Result<u16, String> {
    let username = draft.owner_username.trim();
    if username.is_empty() || username.len() > 32 || username.chars().any(char::is_whitespace) {
        return Err(lang
            .t(
                "owner_username 不能为空，长度不超过 32 且不能包含空格",
                "owner_username cannot be empty, exceed 32 chars, or contain spaces",
            )
            .to_string());
    }
    db::validate_owner_password(&draft.owner_password)?;
    if draft.owner_password != draft.owner_password_confirm {
        return Err(lang
            .t(
                "两次输入的博主登录密码不一致",
                "The two passwords do not match",
            )
            .to_string());
    }
    if draft.owner_secret.trim().len() < 8 {
        return Err(lang
            .t(
                "owner_secret 长度至少需要 8 位，建议点击「随机生成」",
                "owner_secret must be at least 8 characters long",
            )
            .to_string());
    }
    let port: u16 = draft.server_port.trim().parse().map_err(|_| {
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
    if draft.import_style_pack {
        let src = Path::new(draft.style_pack_source_dir.trim());
        if draft.style_pack_source_dir.trim().is_empty() || !src.is_dir() {
            return Err(lang
                .t(
                    "已开启导入个性化样式包，请填写有效的本地 .style 文件夹路径",
                    "Please enter a valid local .style folder path",
                )
                .to_string());
        }
        if !src.join("style.toml").is_file() {
            return Err(lang
                .t(
                    "所选样式包目录缺少 style.toml，请确认路径正确",
                    "Selected style pack folder is missing style.toml",
                )
                .to_string());
        }
    }
    Ok(port)
}

/// 校验第 6 步社区防刷屏参数。
pub fn validate_community_step(draft: &WizardDraft) -> Result<(i64, i64, i64), String> {
    validate_community_step_lang(draft, WizardLang::Zh)
}

fn validate_community_step_lang(
    draft: &WizardDraft,
    lang: WizardLang,
) -> Result<(i64, i64, i64), String> {
    let per_min: i64 = draft.spam_max_per_min.trim().parse().map_err(|_| {
        lang.t(
            "1 分钟最大发言条数必须是整数（<=0 表示关闭）",
            "Max posts per minute must be an integer (<=0 disables)",
        )
        .to_string()
    })?;
    let per_5min: i64 = draft.spam_max_per_5min.trim().parse().map_err(|_| {
        lang.t(
            "5 分钟最大发言条数必须是整数（<=0 表示关闭）",
            "Max posts per 5 minutes must be an integer (<=0 disables)",
        )
        .to_string()
    })?;
    let mute_secs: i64 = draft.spam_mute_secs.trim().parse().map_err(|_| {
        lang.t(
            "自动禁言时长（秒）必须是整数",
            "Auto-mute duration (seconds) must be an integer",
        )
        .to_string()
    })?;
    if mute_secs < 60 {
        return Err(lang
            .t(
                "自动禁言时长（秒）不能小于 60 秒",
                "Auto-mute duration must be at least 60 seconds",
            )
            .to_string());
    }
    Ok((per_min, per_5min, mute_secs))
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|e| format!("创建目标目录 {:?} 失败: {}", dst, e))?;
    let entries = std::fs::read_dir(src).map_err(|e| format!("读取目录 {:?} 失败: {}", src, e))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("遍历目录 {:?} 失败: {}", src, e))?;
        let path = entry.path();
        let target = dst.join(entry.file_name());
        if path.is_dir() {
            copy_dir_recursive(&path, &target)?;
        } else {
            std::fs::copy(&path, &target)
                .map_err(|e| format!("复制文件 {:?} -> {:?} 失败: {}", path, target, e))?;
        }
    }
    Ok(())
}

/// 将用户选择的 `.style` 样式包目录复制到 `styles_root/<pack_name>.style/`，返回规范化包名与目标目录。
pub fn import_style_pack(src_dir: &Path, styles_root: &Path) -> Result<(String, PathBuf), String> {
    if !src_dir.is_dir() || !src_dir.join("style.toml").is_file() {
        return Err("无效的样式包目录（必须包含 style.toml）".to_string());
    }
    let raw_name = src_dir
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "无法识别样式包目录名称".to_string())?;
    let pack_name = raw_name.strip_suffix(".style").unwrap_or(raw_name).trim();
    if pack_name.is_empty()
        || pack_name.contains("..")
        || pack_name.contains('/')
        || pack_name.contains('\\')
    {
        return Err("样式包目录名称不合法".to_string());
    }
    let dst_dir = styles_root.join(format!("{}.style", pack_name));
    if src_dir.canonicalize().ok() != dst_dir.canonicalize().ok() {
        if dst_dir.exists() {
            std::fs::remove_dir_all(&dst_dir)
                .map_err(|e| format!("清理旧样式包 {:?} 失败: {}", dst_dir, e))?;
        }
        copy_dir_recursive(src_dir, &dst_dir)?;
    }
    Ok((pack_name.to_string(), dst_dir))
}

/// 将《基础协议》与《使用说明》同步到平台标准文档目录（若尚未存在）。
fn ensure_docs_deployed(lang: WizardLang) -> Result<(), String> {
    let doc_dir = paths::doc_dir();
    std::fs::create_dir_all(&doc_dir)
        .map_err(|e| format!("创建文档目录 {:?} 失败: {}", doc_dir, e))?;
    let license_dst = doc_dir.join("LICENSE_AGREEMENT.md");
    if !license_dst.exists() {
        let content = match lang {
            WizardLang::Zh => EMBEDDED_AGREEMENT_MD,
            WizardLang::En => EMBEDDED_AGREEMENT_EN_MD,
        };
        std::fs::write(&license_dst, content).map_err(|e| format!("写入基础协议失败: {}", e))?;
    }
    let usage_dst = doc_dir.join("USAGE.md");
    if !usage_dst.exists() {
        let content = match lang {
            WizardLang::Zh => EMBEDDED_USAGE_MD,
            WizardLang::En => EMBEDDED_USAGE_EN_MD,
        };
        std::fs::write(&usage_dst, content).map_err(|e| format!("写入使用说明失败: {}", e))?;
    }
    Ok(())
}

/// 创建跨平台桌面快捷方式，返回创建的快捷方式路径（用于失败回滚）。
pub fn create_desktop_shortcut() -> Result<Option<PathBuf>, String> {
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| "无法获取 HOME 目录".to_string())?;
        let desktop = home.join("Desktop");
        if !desktop.is_dir() {
            return Ok(None);
        }
        let app_target = PathBuf::from("/Applications/Sanctuary Core.app");
        let target = if app_target.exists() {
            app_target
        } else {
            std::env::current_exe().map_err(|e| format!("无法获取程序路径: {}", e))?
        };
        let link_path = desktop.join("Sanctuary Core");
        if link_path.exists() || link_path.symlink_metadata().is_ok() {
            let _ = std::fs::remove_file(&link_path);
        }
        std::os::unix::fs::symlink(&target, &link_path)
            .map_err(|e| format!("创建桌面快捷方式失败: {}", e))?;
        Ok(Some(link_path))
    }

    #[cfg(target_os = "linux")]
    {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| "无法获取 HOME 目录".to_string())?;
        let desktop = home.join("Desktop");
        if !desktop.is_dir() {
            return Ok(None);
        }
        let exe = std::env::current_exe().map_err(|e| format!("无法获取程序路径: {}", e))?;
        let entry_path = desktop.join("sanctuary-core.desktop");
        let content = format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=Sanctuary Core\n\
             Comment=Self-hosted personal space and blog engine\n\
             Comment[zh_CN]=自托管个人空间与博客引擎\n\
             Exec=\"{}\"\n\
             Icon=sanctuary-core\n\
             Terminal=false\n\
             Categories=Network;Utility;\n",
            exe.display()
        );
        std::fs::write(&entry_path, content).map_err(|e| format!("写入桌面快捷方式失败: {}", e))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&entry_path, std::fs::Permissions::from_mode(0o755));
        }
        Ok(Some(entry_path))
    }

    #[cfg(target_os = "windows")]
    {
        let userprofile = std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .ok_or_else(|| "无法获取 USERPROFILE 目录".to_string())?;
        let desktop = userprofile.join("Desktop");
        if !desktop.is_dir() {
            return Ok(None);
        }
        let exe = std::env::current_exe().map_err(|e| format!("无法获取程序路径: {}", e))?;
        let lnk = desktop.join("Sanctuary Core.lnk");
        let ps_script = format!(
            "$ws = New-Object -ComObject WScript.Shell; \
             $sc = $ws.CreateShortcut('{}'); \
             $sc.TargetPath = '{}'; \
             $sc.WorkingDirectory = '{}'; \
             $sc.Description = 'Sanctuary Core'; \
             $sc.Save()",
            lnk.display().to_string().replace('\'', "''"),
            exe.display().to_string().replace('\'', "''"),
            exe.parent()
                .unwrap_or_else(|| Path::new("."))
                .display()
                .to_string()
                .replace('\'', "''"),
        );
        let status = crate::core::new_background_command("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &ps_script])
            .status()
            .map_err(|e| format!("调用 PowerShell 创建桌面快捷方式失败: {}", e))?;
        if !status.success() {
            return Err("创建 Windows 桌面快捷方式失败".to_string());
        }
        Ok(Some(lnk))
    }
}

/// 原子写入配置文件、初始化博主密码、导入样式包与创建快捷方式，任一步失败即自动回滚。
pub fn apply_wizard_config(draft: &WizardDraft) -> Result<(), String> {
    apply_wizard_config_lang(draft, detect_system_lang())
}

fn apply_wizard_config_lang(draft: &WizardDraft, lang: WizardLang) -> Result<(), String> {
    let port = validate_core_step_lang(draft, lang)?;
    let (spam_1m, spam_5m, spam_mute) = validate_community_step_lang(draft, lang)?;

    paths::ensure_runtime_dirs()?;
    let base_dir = config::app_base_dir();
    let _ = std::env::set_current_dir(&base_dir);
    config::ensure_default_config_files();

    let setting_path = config::setting_json_path();
    let backup_path = setting_path.with_extension("json.wizard.bak");
    let had_existing_setting = setting_path.is_file();
    if had_existing_setting {
        std::fs::copy(&setting_path, &backup_path)
            .map_err(|e| format!("备份现有 setting.json 失败: {}", e))?;
    }

    let mut created_style_dir: Option<PathBuf> = None;
    let mut created_shortcut: Option<PathBuf> = None;

    let rollback = |created_style: &Option<PathBuf>, created_lnk: &Option<PathBuf>| {
        if had_existing_setting && backup_path.is_file() {
            let _ = std::fs::rename(&backup_path, &setting_path);
        } else {
            let _ = std::fs::remove_file(&setting_path);
        }
        if let Some(dir) = created_style {
            let _ = std::fs::remove_dir_all(dir);
        }
        if let Some(lnk) = created_lnk {
            let _ = std::fs::remove_file(lnk);
        }
        let _ = std::fs::remove_file(paths::setup_done_marker_path());
    };

    let commit_res: Result<(), String> = (|| {
        let mut setting = if had_existing_setting {
            config::load_app_setting_fresh()
        } else {
            AppSetting::default()
        };

        setting.owner_username = draft.owner_username.trim().to_string();
        setting.owner_secret = draft.owner_secret.trim().to_string();
        setting.server_port = port;
        setting.enable_music = draft.enable_music;
        setting.enable_sync = draft.enable_sync;
        setting.enable_x_login = draft.enable_x_login;

        setting.x_username = draft.x_username.trim().to_string();
        setting.x_bearer_token = draft.x_bearer_token.trim().to_string();
        setting.x_rss_url = draft.x_rss_url.trim().to_string();
        setting.supabase_url = draft.supabase_url.trim().to_string();
        setting.supabase_publishable_key = draft.supabase_publishable_key.trim().to_string();
        setting.qq_number = draft.qq_number.trim().to_string();
        setting.qq_password = draft.qq_password.clone();
        if !draft.qzone_base_url.trim().is_empty() {
            setting.qzone_base_url = draft.qzone_base_url.trim().to_string();
        }

        setting.spam_max_per_min = spam_1m;
        setting.spam_max_per_5min = spam_5m;
        setting.spam_mute_secs = spam_mute;

        if draft.import_style_pack {
            let styles_root = paths::data_dir().join("styles");
            let (pack_name, dst_dir) =
                import_style_pack(Path::new(draft.style_pack_source_dir.trim()), &styles_root)?;
            created_style_dir = Some(dst_dir);
            setting.style_pack = pack_name;
        } else if !draft.style_pack_name.trim().is_empty() {
            setting.style_pack = draft.style_pack_name.trim().to_string();
        }

        let pretty = serde_json::to_string_pretty(&setting)
            .map_err(|e| format!("序列化 setting.json 失败: {}", e))?;
        let tmp_path = setting_path.with_extension("json.tmp");
        std::fs::write(&tmp_path, format!("{}\n", pretty))
            .map_err(|e| format!("写入临时配置失败: {}", e))?;
        std::fs::rename(&tmp_path, &setting_path)
            .map_err(|e| format!("原子替换 setting.json 失败: {}", e))?;

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("创建初始化运行时失败: {}", e))?;
        rt.block_on(async {
            let pool = db::try_init_db().await?;
            db::upsert_owner_password(&pool, &setting.owner_username, &draft.owner_password)
                .await
                .map_err(|e| e.to_string())
        })?;

        let _ = ensure_docs_deployed(lang);

        if draft.create_desktop_shortcut {
            if let Some(lnk) = create_desktop_shortcut()? {
                created_shortcut = Some(lnk);
            }
        }

        let marker = paths::setup_done_marker_path();
        let marker_tmp = marker.with_extension("tmp");
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        std::fs::write(
            &marker_tmp,
            format!(
                "version={}\ncompleted_at={}\n",
                env!("CARGO_PKG_VERSION"),
                ts
            ),
        )
        .map_err(|e| format!("写入向导完成标记失败: {}", e))?;
        std::fs::rename(&marker_tmp, &marker)
            .map_err(|e| format!("替换向导完成标记失败: {}", e))?;

        Ok(())
    })();

    if let Err(err) = commit_res {
        rollback(&created_style_dir, &created_shortcut);
        return Err(match lang {
            WizardLang::Zh => format!("保存配置失败，已自动回滚变更: {}", err),
            WizardLang::En => format!("Failed to save configuration; rolled back: {}", err),
        });
    }

    if backup_path.is_file() {
        let _ = std::fs::remove_file(&backup_path);
    }
    Ok(())
}

/// 按语言加载基础协议正文。
fn load_agreement_text(lang: WizardLang) -> String {
    match lang {
        WizardLang::Zh => {
            let on_disk = paths::doc_dir().join("LICENSE_AGREEMENT.md");
            std::fs::read_to_string(on_disk).unwrap_or_else(|_| EMBEDDED_AGREEMENT_MD.to_string())
        }
        WizardLang::En => EMBEDDED_AGREEMENT_EN_MD.to_string(),
    }
}

/// 按语言加载使用说明正文。
fn load_usage_text(lang: WizardLang) -> String {
    match lang {
        WizardLang::Zh => {
            let on_disk = paths::doc_dir().join("USAGE.md");
            std::fs::read_to_string(on_disk).unwrap_or_else(|_| EMBEDDED_USAGE_MD.to_string())
        }
        WizardLang::En => EMBEDDED_USAGE_EN_MD.to_string(),
    }
}

/// 标准化清理当前用户全部配置/数据/数据库/日志/文档目录（带隔离目录失败回滚）。
pub fn purge_user_data_with_rollback() -> Result<Vec<PathBuf>, String> {
    let p = paths::app_paths();
    if p.portable {
        return Err(
            "当前为便携开发模式，请直接手动删除项目目录或设置 SANCTUARY_PORTABLE=0 后再执行清理"
                .to_string(),
        );
    }

    let mut targets = vec![
        p.config_dir.clone(),
        p.data_dir.clone(),
        p.db_dir.clone(),
        p.log_dir.clone(),
        p.doc_dir.clone(),
    ];
    targets.sort();
    targets.dedup();
    let top_targets: Vec<PathBuf> = targets
        .iter()
        .filter(|cand| {
            !targets
                .iter()
                .any(|other| *other != **cand && cand.starts_with(other))
        })
        .cloned()
        .collect();

    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let quarantine = std::env::temp_dir().join(format!("sanctuary-purge-quarantine-{}", ts));
    std::fs::create_dir_all(&quarantine).map_err(|e| format!("创建隔离回滚目录失败: {}", e))?;

    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (idx, src) in top_targets.iter().enumerate() {
        if !src.exists() {
            continue;
        }
        let q_dst = quarantine.join(format!("item_{}", idx));
        if let Err(e) = std::fs::rename(src, &q_dst) {
            for (orig, staged) in moved.iter().rev() {
                let _ = std::fs::rename(staged, orig);
            }
            let _ = std::fs::remove_dir_all(&quarantine);
            return Err(format!("清理 {:?} 失败，已自动回滚所有目录: {}", src, e));
        }
        moved.push((src.clone(), q_dst));
    }

    let _ = std::fs::remove_dir_all(&quarantine);
    Ok(moved.into_iter().map(|(orig, _)| orig).collect())
}

#[cfg(feature = "gui")]
struct SetupWizardApp {
    lang: WizardLang,
    step: usize,
    palette: M3Palette,
    agreement_text: String,
    usage_text: String,
    agreement_scrolled_bottom: bool,
    agreement_checked: bool,
    show_passwords: bool,
    draft: WizardDraft,
    saved_to_disk: bool,
    error_banner: Option<String>,
    outcome: Arc<Mutex<WizardOutcome>>,
}

#[cfg(feature = "gui")]
impl SetupWizardApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        outcome: Arc<Mutex<WizardOutcome>>,
        lang: WizardLang,
    ) -> Self {
        install_cjk_fonts(&cc.egui_ctx);
        let palette = M3Palette::from_hue(DEFAULT_HUE, false);
        install_m3_spacing(&cc.egui_ctx);
        apply_m3_theme(&cc.egui_ctx, &palette);
        Self {
            lang,
            step: 0,
            palette,
            agreement_text: load_agreement_text(lang),
            usage_text: load_usage_text(lang),
            agreement_scrolled_bottom: false,
            agreement_checked: false,
            show_passwords: false,
            draft: WizardDraft::default(),
            saved_to_disk: false,
            error_banner: None,
            outcome,
        }
    }

    fn toggle_lang(&mut self, ctx: &Context) {
        self.lang = self.lang.toggle();
        self.agreement_text = load_agreement_text(self.lang);
        self.usage_text = load_usage_text(self.lang);
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(
            self.lang
                .t(
                    "Sanctuary Core 初始化配置向导",
                    "Sanctuary Core Setup Wizard",
                )
                .to_string(),
        ));
    }

    fn set_outcome_and_close(&self, ctx: &Context, result: WizardOutcome) {
        if let Ok(mut guard) = self.outcome.lock() {
            *guard = result;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn build_inline_markdown_job(
        p: &M3Palette,
        text: &str,
        font_size: f32,
        base_color: egui::Color32,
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
                    p.on_surface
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
                        color: p.primary,
                        background: p.surface_container_high,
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
        let cells = Self::parse_table_row(trimmed);
        !cells.is_empty()
            && cells.iter().all(|c| {
                let s = c.trim();
                !s.is_empty()
                    && s.chars().all(|ch| ch == '-' || ch == ':' || ch == ' ')
                    && s.contains('-')
            })
    }

    fn draw_markdown_table(ui: &mut Ui, p: &M3Palette, headers: &[String], rows: &[Vec<String>]) {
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
            .fill(p.surface)
            .stroke(Stroke::new(1.0_f32, p.outline_variant))
            .rounding(Rounding::same(10.0))
            .inner_margin(Margin::same(0.0))
            .show(ui, |ui| {
                ui.set_min_width(avail_w);
                ui.spacing_mut().item_spacing = Vec2::new(0.0, 0.0);

                Frame::none()
                    .fill(p.primary_container)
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
                                        let job = Self::build_inline_markdown_job(
                                            p,
                                            h,
                                            12.5,
                                            p.on_primary_container,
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
                        p.surface
                    } else {
                        p.surface_container
                    };
                    let is_last = row_idx + 1 == rows.len();
                    let (sep_rect, _) =
                        ui.allocate_exact_size(Vec2::new(avail_w, 1.0), egui::Sense::hover());
                    ui.painter().rect_filled(sep_rect, 0.0, p.outline_variant);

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
                                            let job = Self::build_inline_markdown_job(
                                                p,
                                                cell,
                                                12.5,
                                                p.on_surface_variant,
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

    fn draw_markdown_reader(ui: &mut Ui, p: &M3Palette, text: &str) {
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
                    .fill(p.surface_container_high)
                    .stroke(Stroke::new(1.0_f32, p.outline_variant))
                    .rounding(Rounding::same(8.0))
                    .inner_margin(Margin::symmetric(12.0, 8.0))
                    .show(ui, |ui| {
                        ui.set_min_width((ui.available_width() - 4.0).max(200.0));
                        if !lang.is_empty() {
                            ui.label(RichText::new(lang).font(font_mono(11.0)).color(p.primary));
                            ui.add_space(3.0);
                        }
                        ui.add(
                            egui::Label::new(
                                RichText::new(code_lines.join("\n"))
                                    .font(font_mono(12.5))
                                    .color(p.on_surface),
                            )
                            .wrap(),
                        );
                    });
                ui.add_space(6.0);
                continue;
            }

            if trimmed.starts_with('|')
                && i + 1 < lines.len()
                && Self::is_table_separator(lines[i + 1])
            {
                let headers = Self::parse_table_row(trimmed);
                i += 2;
                let mut rows = Vec::new();
                while i < lines.len() {
                    let row_trimmed = lines[i].trim();
                    if row_trimmed.is_empty() || !row_trimmed.starts_with('|') {
                        break;
                    }
                    rows.push(Self::parse_table_row(row_trimmed));
                    i += 1;
                }
                Self::draw_markdown_table(ui, p, &headers, &rows);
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
                    .fill(p.surface_container)
                    .stroke(Stroke::new(1.0_f32, p.outline_variant))
                    .rounding(Rounding::same(8.0))
                    .inner_margin(Margin::symmetric(12.0, 8.0))
                    .show(ui, |ui| {
                        let job = Self::build_inline_markdown_job(
                            p,
                            &quote_lines.join("\n"),
                            13.0,
                            p.on_surface_variant,
                            false,
                        );
                        ui.add(egui::Label::new(job).wrap());
                    });
                ui.add_space(6.0);
                continue;
            }

            if let Some(h1) = trimmed.strip_prefix("# ") {
                ui.add_space(6.0);
                let job = Self::build_inline_markdown_job(p, h1, 18.0, p.primary, true);
                ui.add(egui::Label::new(job).wrap());
                ui.add_space(4.0);
                i += 1;
                continue;
            }
            if let Some(h2) = trimmed.strip_prefix("## ") {
                ui.add_space(8.0);
                let job = Self::build_inline_markdown_job(p, h2, 15.5, p.on_surface, true);
                ui.add(egui::Label::new(job).wrap());
                ui.add_space(3.0);
                i += 1;
                continue;
            }
            if let Some(h3) = trimmed.strip_prefix("### ") {
                ui.add_space(6.0);
                let job = Self::build_inline_markdown_job(p, h3, 14.0, p.on_surface, true);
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
                    ui.label(RichText::new("•").font(font_medium(13.5)).color(p.primary));
                    let job = Self::build_inline_markdown_job(
                        p,
                        item.trim(),
                        13.5,
                        p.on_surface_variant,
                        false,
                    );
                    ui.add(egui::Label::new(job).wrap());
                });
                i += 1;
                continue;
            }

            let job =
                Self::build_inline_markdown_job(p, trimmed, 13.5, p.on_surface_variant, false);
            ui.add(egui::Label::new(job).wrap());
            i += 1;
        }
    }

    fn draw_step_header(&mut self, ctx: &Context, ui: &mut Ui) {
        let p = self.palette;
        let lang = self.lang;
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(lang.t(
                    "Sanctuary Core 初始化配置向导",
                    "Sanctuary Core Setup Wizard",
                ))
                .font(font_medium(19.0))
                .color(p.on_surface),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if draw_m3_pill_button(ui, &p, lang.toggle_label(), ButtonVariant::Tonal, 26.0)
                    .clicked()
                {
                    self.toggle_lang(ctx);
                }
                ui.add_space(8.0);
                let badge = match lang {
                    WizardLang::Zh => format!("步骤 {} / 8", self.step + 1),
                    WizardLang::En => format!("Step {} / 8", self.step + 1),
                };
                draw_m3_badge(ui, &p, &badge);
            });
        });
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            for (idx, title) in step_titles(self.lang).iter().enumerate() {
                let active = idx == self.step;
                let done = idx < self.step;
                let bg = if active {
                    p.primary
                } else if done {
                    p.primary_container
                } else {
                    p.surface_container_high
                };
                let fg = if active {
                    p.on_primary
                } else if done {
                    p.on_primary_container
                } else {
                    p.on_surface_variant
                };
                Frame::none()
                    .fill(bg)
                    .rounding(Rounding::same(10.0))
                    .inner_margin(Margin::symmetric(8.0, 4.0))
                    .show(ui, |ui| {
                        ui.label(RichText::new(*title).font(font_regular(11.5)).color(fg));
                    });
            }
        });
    }

    fn draw_labeled_input(
        ui: &mut Ui,
        p: &M3Palette,
        label: &str,
        hint: &str,
        value: &mut String,
        password: bool,
    ) {
        ui.horizontal(|ui| {
            ui.add_sized(
                Vec2::new(205.0, 28.0),
                egui::Label::new(
                    RichText::new(label)
                        .font(font_medium(13.5))
                        .color(p.on_surface),
                ),
            );
            let mut edit = TextEdit::singleline(value)
                .desired_width(ui.available_width().max(200.0))
                .hint_text(hint)
                .font(font_mono(13.0));
            if password {
                edit = edit.password(true);
            }
            ui.add(edit);
        });
        ui.add_space(6.0);
    }

    fn draw_step_body(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let lang = self.lang;
        match self.step {
            0 => {
                ui.label(
                    RichText::new(lang.t(
                        "请完整阅读以下基础协议与免责条款（需滑动至底部后方可继续）",
                        "Please read the License Agreement & Terms of Use in full (scroll to the bottom to continue)",
                    ))
                    .font(font_medium(14.5))
                    .color(p.on_surface),
                );
                ui.add_space(8.0);
                let scroll_h = (ui.available_height() - 52.0).max(200.0);
                m3_card(&p).show(ui, |ui| {
                    let output = ScrollArea::vertical()
                        .id_salt("wizard_agreement_scroll")
                        .max_height(scroll_h)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            Self::draw_markdown_reader(ui, &p, &self.agreement_text);
                        });
                    if output.content_size.y <= output.inner_rect.height() + 4.0
                        || output.state.offset.y + output.inner_rect.height()
                            >= output.content_size.y - 24.0
                    {
                        self.agreement_scrolled_bottom = true;
                    }
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(self.agreement_scrolled_bottom, |ui| {
                        ui.checkbox(
                            &mut self.agreement_checked,
                            RichText::new(lang.t(
                                "我已完整阅读并同意《Sanctuary Core 基础协议与免责条款》",
                                "I have read and agree to the Sanctuary Core License Agreement & Terms of Use",
                            ))
                            .font(font_medium(13.5))
                            .color(p.on_surface),
                        );
                    });
                    if !self.agreement_scrolled_bottom {
                        draw_m3_badge(ui, &p, lang.t("请滑动到底部", "Scroll to bottom"));
                    } else {
                        draw_m3_badge(ui, &p, lang.t("已阅读至底部", "Reached bottom"));
                    }
                });
            }
            1 => {
                let paths = paths::app_paths();
                ui.label(
                    RichText::new(lang.t("安装与运行目录确认", "Runtime Directories"))
                        .font(font_medium(15.5))
                        .color(p.on_surface),
                );
                ui.add_space(8.0);
                m3_card(&p).show(ui, |ui| {
                    for (name, val) in [
                        (
                            lang.t("配置文件目录", "Config Directory"),
                            paths.config_dir.display().to_string(),
                        ),
                        (
                            lang.t("持久化数据目录", "Data Directory"),
                            paths.data_dir.display().to_string(),
                        ),
                        (
                            lang.t("数据库目录", "Database Directory"),
                            paths.db_dir.display().to_string(),
                        ),
                        (
                            lang.t("运行日志目录", "Log Directory"),
                            paths.log_dir.display().to_string(),
                        ),
                        (
                            lang.t("协议与使用说明目录", "Docs Directory"),
                            paths.doc_dir.display().to_string(),
                        ),
                    ] {
                        ui.horizontal(|ui| {
                            ui.add_sized(
                                Vec2::new(150.0, 22.0),
                                egui::Label::new(
                                    RichText::new(name)
                                        .font(font_medium(13.0))
                                        .color(p.on_surface),
                                ),
                            );
                            ui.label(
                                RichText::new(val)
                                    .font(font_mono(12.5))
                                    .color(p.on_surface_variant),
                            );
                        });
                        ui.add_space(4.0);
                    }
                });
                ui.add_space(12.0);
                m3_card(&p).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        draw_m3_switch(ui, &p, &mut self.draft.create_desktop_shortcut);
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(lang.t(
                                "安装完成后在桌面添加 Sanctuary Core 快捷方式",
                                "Create a Desktop shortcut for Sanctuary Core",
                            ))
                            .font(font_medium(14.0))
                            .color(p.on_surface),
                        );
                    });
                });
            }
            2 => {
                ui.label(
                    RichText::new(lang.t(
                        "博主账号、服务端口与样式包配置",
                        "Owner Account, Server Port & Theme Pack",
                    ))
                    .font(font_medium(15.5))
                    .color(p.on_surface),
                );
                ui.add_space(8.0);
                ScrollArea::vertical()
                    .id_salt("wizard_core_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        m3_card(&p).show(ui, |ui| {
                            Self::draw_labeled_input(
                                ui,
                                &p,
                                lang.t("博主用户名 (owner_username)", "Owner Username"),
                                lang.t("例如：owner_name", "e.g. owner_name"),
                                &mut self.draft.owner_username,
                                false,
                            );
                            Self::draw_labeled_input(
                                ui,
                                &p,
                                lang.t("博主登录密码 (owner_password)", "Owner Password"),
                                lang.t(
                                    "至少 8 位，需同时包含大小写字母、数字和标点符号",
                                    "At least 8 chars: upper, lower, digit & symbol",
                                ),
                                &mut self.draft.owner_password,
                                !self.show_passwords,
                            );
                            Self::draw_labeled_input(
                                ui,
                                &p,
                                lang.t("确认博主密码", "Confirm Password"),
                                lang.t("请再次输入博主登录密码", "Re-enter owner password"),
                                &mut self.draft.owner_password_confirm,
                                !self.show_passwords,
                            );
                            ui.horizontal(|ui| {
                                ui.add_sized(
                                    Vec2::new(205.0, 28.0),
                                    egui::Label::new(
                                        RichText::new(lang.t(
                                            "管理密钥 (owner_secret)",
                                            "Owner Secret (owner_secret)",
                                        ))
                                        .font(font_medium(13.5))
                                        .color(p.on_surface),
                                    ),
                                );
                                let avail = (ui.available_width() - 104.0).max(160.0);
                                ui.add(
                                    TextEdit::singleline(&mut self.draft.owner_secret)
                                        .desired_width(avail)
                                        .font(font_mono(13.0)),
                                );
                                if draw_m3_pill_button(
                                    ui,
                                    &p,
                                    lang.t("随机生成", "Generate"),
                                    ButtonVariant::Tonal,
                                    28.0,
                                )
                                .clicked()
                                {
                                    self.draft.owner_secret = generate_random_secret();
                                }
                            });
                            ui.add_space(6.0);
                            Self::draw_labeled_input(
                                ui,
                                &p,
                                lang.t("服务监听端口 (server_port)", "Server Port (server_port)"),
                                lang.t("默认 30087", "Default 30087"),
                                &mut self.draft.server_port,
                                false,
                            );
                            ui.checkbox(
                                &mut self.show_passwords,
                                RichText::new(lang.t("显示明文密码", "Show passwords"))
                                    .font(font_regular(12.5))
                                    .color(p.on_surface_variant),
                            );
                        });
                        ui.add_space(10.0);
                        m3_card(&p).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                draw_m3_switch(ui, &p, &mut self.draft.import_style_pack);
                                ui.add_space(8.0);
                                ui.label(
                                    RichText::new(lang.t(
                                        "导入个性化 style_pack 样式包（可选）",
                                        "Import custom style_pack theme (optional)",
                                    ))
                                    .font(font_medium(14.0))
                                    .color(p.on_surface),
                                );
                            });
                            if self.draft.import_style_pack {
                                ui.add_space(8.0);
                                Self::draw_labeled_input(
                                    ui,
                                    &p,
                                    lang.t("本地 .style 文件夹路径", "Local .style Folder Path"),
                                    lang.t(
                                        "例如：/path/to/MyTheme.style（需包含 style.toml）",
                                        "e.g. /path/to/MyTheme.style (must contain style.toml)",
                                    ),
                                    &mut self.draft.style_pack_source_dir,
                                    false,
                                );
                            } else {
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(match lang {
                                        WizardLang::Zh => format!(
                                            "未导入外部样式包，将使用默认样式包：{}",
                                            self.draft.style_pack_name
                                        ),
                                        WizardLang::En => format!(
                                            "Using default built-in style pack: {}",
                                            self.draft.style_pack_name
                                        ),
                                    })
                                    .font(font_regular(12.5))
                                    .color(p.on_surface_variant),
                                );
                            }
                        });
                    });
            }
            3 => {
                ui.label(
                    RichText::new(lang.t(
                        "可选功能开关（可点击「跳过并保持默认」）",
                        "Optional Features (or click \"Skip & Use Defaults\")",
                    ))
                    .font(font_medium(15.5))
                    .color(p.on_surface),
                );
                ui.add_space(10.0);
                m3_card(&p).show(ui, |ui| {
                    for (flag, title, desc) in [
                        (
                            &mut self.draft.enable_music,
                            lang.t(
                                "内置音乐曲库与播放功能 (enable_music)",
                                "Built-in Music Library & Player (enable_music)",
                            ),
                            lang.t(
                                "开启后可上传、管理音频曲库并在站点内播放背景音乐。",
                                "Upload, manage, and play audio tracks directly on your site.",
                            ),
                        ),
                        (
                            &mut self.draft.enable_sync,
                            lang.t(
                                "X / QQ 空间内容同步功能 (enable_sync)",
                                "X / Qzone Content Sync (enable_sync)",
                            ),
                            lang.t(
                                "开启后按配置定时同步 X 推文或 QQ 空间说说、日志与相册。",
                                "Periodically sync posts, diaries, and albums from X or Qzone.",
                            ),
                        ),
                        (
                            &mut self.draft.enable_x_login,
                            lang.t(
                                "通过 X 登录与绑定功能 (enable_x_login)",
                                "Sign in with X (enable_x_login)",
                            ),
                            lang.t(
                                "开启后访客可通过 Supabase OAuth 使用 X 账号登录与绑定。",
                                "Allow visitors to sign in with X via Supabase OAuth.",
                            ),
                        ),
                    ] {
                        ui.horizontal(|ui| {
                            draw_m3_switch(ui, &p, flag);
                            ui.add_space(10.0);
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(title)
                                        .font(font_medium(14.0))
                                        .color(p.on_surface),
                                );
                                ui.label(
                                    RichText::new(desc)
                                        .font(font_regular(12.5))
                                        .color(p.on_surface_variant),
                                );
                            });
                        });
                        ui.add_space(10.0);
                    }
                });
            }
            4 => {
                ui.label(
                    RichText::new(lang.t(
                        "X、QQ 账号与同步凭据配置（可点击「跳过并保持默认」）",
                        "X / QQ Sync Credentials (or click \"Skip & Use Defaults\")",
                    ))
                    .font(font_medium(15.5))
                    .color(p.on_surface),
                );
                ui.add_space(8.0);
                Frame::none()
                    .fill(p.primary_container)
                    .stroke(Stroke::new(1.5_f32, p.primary))
                    .rounding(Rounding::same(12.0))
                    .inner_margin(Margin::symmetric(14.0, 10.0))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(lang.t(
                                "不会上传任何个人信息到在线服务器，若有顾虑请勿填写",
                                "No personal information is uploaded to any online server. Leave blank if you prefer.",
                            ))
                            .font(font_medium(14.0))
                            .strong()
                            .color(p.on_primary_container),
                        );
                    });
                ui.add_space(10.0);
                ScrollArea::vertical()
                    .id_salt("wizard_cred_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        m3_card(&p).show(ui, |ui| {
                            Self::draw_labeled_input(
                                ui,
                                &p,
                                lang.t("X 用户名 (x_username)", "X Username (x_username)"),
                                lang.t("不含 @，留空不启用", "Without @, leave blank to disable"),
                                &mut self.draft.x_username,
                                false,
                            );
                            Self::draw_labeled_input(
                                ui,
                                &p,
                                "X API Bearer Token",
                                lang.t("留空则不通过 X API 拉取", "Optional"),
                                &mut self.draft.x_bearer_token,
                                !self.show_passwords,
                            );
                            Self::draw_labeled_input(
                                ui,
                                &p,
                                lang.t("X RSS 地址 (x_rss_url)", "X RSS URL (x_rss_url)"),
                                lang.t("可选 RSS 同步地址", "Optional RSS feed URL"),
                                &mut self.draft.x_rss_url,
                                false,
                            );
                            Self::draw_labeled_input(
                                ui,
                                &p,
                                "Supabase URL",
                                lang.t("用于通过 X 登录，留空关闭", "For X OAuth login, optional"),
                                &mut self.draft.supabase_url,
                                false,
                            );
                            Self::draw_labeled_input(
                                ui,
                                &p,
                                "Supabase Publishable Key",
                                lang.t("留空关闭", "Optional"),
                                &mut self.draft.supabase_publishable_key,
                                !self.show_passwords,
                            );
                            Self::draw_labeled_input(
                                ui,
                                &p,
                                lang.t("QQ 号 (qq_number)", "QQ Number (qq_number)"),
                                lang.t("留空关闭 QQ 空间同步", "Leave blank to disable Qzone sync"),
                                &mut self.draft.qq_number,
                                false,
                            );
                            Self::draw_labeled_input(
                                ui,
                                &p,
                                lang.t("QQ 密码 (qq_password)", "QQ Password (qq_password)"),
                                lang.t("仅保存在本地 setting.json", "Stored locally only"),
                                &mut self.draft.qq_password,
                                !self.show_passwords,
                            );
                            Self::draw_labeled_input(
                                ui,
                                &p,
                                lang.t("QQ 空间地址 (qzone_base_url)", "Qzone Base URL"),
                                "https://user.qzone.qq.com",
                                &mut self.draft.qzone_base_url,
                                false,
                            );
                        });
                    });
            }
            5 => {
                ui.label(
                    RichText::new(lang.t(
                        "社区发言规范与反刷屏参数（可点击「跳过并保持默认」）",
                        "Community Anti-Spam Rules (or click \"Skip & Use Defaults\")",
                    ))
                    .font(font_medium(15.5))
                    .color(p.on_surface),
                );
                ui.add_space(10.0);
                m3_card(&p).show(ui, |ui| {
                    Self::draw_labeled_input(
                        ui,
                        &p,
                        lang.t("1 分钟最大发言条数", "Max posts per 1 min"),
                        lang.t("默认 10（<=0 表示关闭检测）", "Default 10 (<=0 disables)"),
                        &mut self.draft.spam_max_per_min,
                        false,
                    );
                    Self::draw_labeled_input(
                        ui,
                        &p,
                        lang.t("5 分钟最大发言条数", "Max posts per 5 min"),
                        lang.t("默认 25（<=0 表示关闭检测）", "Default 25 (<=0 disables)"),
                        &mut self.draft.spam_max_per_5min,
                        false,
                    );
                    Self::draw_labeled_input(
                        ui,
                        &p,
                        lang.t("触发刷屏后自动禁言时长（秒）", "Auto-mute duration (secs)"),
                        lang.t(
                            "默认 7200（即 2 小时，最小 60 秒）",
                            "Default 7200 (min 60s)",
                        ),
                        &mut self.draft.spam_mute_secs,
                        false,
                    );
                });
            }
            6 => {
                ui.label(
                    RichText::new(lang.t(
                        "使用说明（配置已保存，请查阅日常使用与 OBS 推流指引）",
                        "Usage Guide (Configuration saved — review daily usage & OBS streaming guide)",
                    ))
                    .font(font_medium(15.5))
                    .color(p.on_surface),
                );
                ui.add_space(8.0);
                let scroll_h = (ui.available_height() - 12.0).max(200.0);
                m3_card(&p).show(ui, |ui| {
                    ScrollArea::vertical()
                        .id_salt("wizard_usage_scroll")
                        .max_height(scroll_h)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            Self::draw_markdown_reader(ui, &p, &self.usage_text);
                        });
                });
            }
            _ => {
                let paths = paths::app_paths();
                ui.add_space(16.0);
                m3_card(&p).show(ui, |ui| {
                    ui.label(
                        RichText::new(lang.t(
                            "Sanctuary Core 初始化配置已完成",
                            "Sanctuary Core Setup Complete",
                        ))
                        .font(font_medium(18.0))
                        .color(p.primary),
                    );
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new(match lang {
                            WizardLang::Zh => format!(
                                "博主账号：{}    服务端口：{}",
                                self.draft.owner_username.trim(),
                                self.draft.server_port.trim()
                            ),
                            WizardLang::En => format!(
                                "Owner: {}    Port: {}",
                                self.draft.owner_username.trim(),
                                self.draft.server_port.trim()
                            ),
                        })
                        .font(font_medium(14.0))
                        .color(p.on_surface),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(match lang {
                            WizardLang::Zh => format!(
                                "配置文件：{}\n文档目录：{}",
                                config::setting_json_path().display(),
                                paths.doc_dir.display()
                            ),
                            WizardLang::En => format!(
                                "Config File: {}\nDocs Directory: {}",
                                config::setting_json_path().display(),
                                paths.doc_dir.display()
                            ),
                        })
                        .font(font_mono(12.5))
                        .color(p.on_surface_variant),
                    );
                    ui.add_space(12.0);
                    ui.label(
                        RichText::new(lang.t(
                            "您可以现在立即启动 Sanctuary Core，或关闭安装向导稍后手动打开。",
                            "You can launch Sanctuary Core right now or close the wizard and open it later.",
                        ))
                        .font(font_regular(13.5))
                        .color(p.on_surface_variant),
                    );
                });
            }
        }
    }

    fn try_commit_and_advance(&mut self) {
        if !self.saved_to_disk {
            match apply_wizard_config_lang(&self.draft, self.lang) {
                Ok(()) => {
                    self.saved_to_disk = true;
                    self.error_banner = None;
                    self.step = 6;
                }
                Err(e) => {
                    self.error_banner = Some(e);
                }
            }
        } else {
            self.error_banner = None;
            self.step = 6;
        }
    }
}

#[cfg(feature = "gui")]
impl eframe::App for SetupWizardApp {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        let p = self.palette;
        let lang = self.lang;

        egui::TopBottomPanel::top("wizard_top")
            .frame(
                Frame::none()
                    .fill(p.surface)
                    .inner_margin(Margin::symmetric(20.0, 14.0)),
            )
            .show(ctx, |ui| {
                self.draw_step_header(ctx, ui);
            });

        egui::TopBottomPanel::bottom("wizard_bottom")
            .frame(
                Frame::none()
                    .fill(p.surface_container)
                    .stroke(Stroke::new(1.0_f32, p.outline_variant))
                    .inner_margin(Margin::symmetric(20.0, 12.0)),
            )
            .show(ctx, |ui| {
                if let Some(err) = &self.error_banner {
                    ui.label(
                        RichText::new(err)
                            .font(font_medium(13.0))
                            .color(p.log_exception),
                    );
                    ui.add_space(6.0);
                }
                ui.horizontal(|ui| {
                    if self.step > 0 && self.step < 6 {
                        if draw_m3_pill_button(
                            ui,
                            &p,
                            lang.t("上一步", "Back"),
                            ButtonVariant::Outlined,
                            34.0,
                        )
                        .clicked()
                        {
                            self.error_banner = None;
                            self.step -= 1;
                        }
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| match self.step {
                        0 => {
                            let can_next = self.agreement_scrolled_bottom && self.agreement_checked;
                            ui.add_enabled_ui(can_next, |ui| {
                                if draw_m3_pill_button(
                                    ui,
                                    &p,
                                    lang.t("同意并继续", "Agree & Continue"),
                                    ButtonVariant::Filled,
                                    34.0,
                                )
                                .clicked()
                                {
                                    self.error_banner = None;
                                    self.step = 1;
                                }
                            });
                        }
                        1 => {
                            if draw_m3_pill_button(
                                ui,
                                &p,
                                lang.t("下一步", "Next"),
                                ButtonVariant::Filled,
                                34.0,
                            )
                            .clicked()
                            {
                                self.error_banner = None;
                                self.step = 2;
                            }
                        }
                        2 => {
                            if draw_m3_pill_button(
                                ui,
                                &p,
                                lang.t("下一步", "Next"),
                                ButtonVariant::Filled,
                                34.0,
                            )
                            .clicked()
                            {
                                match validate_core_step_lang(&self.draft, lang) {
                                    Ok(_) => {
                                        self.error_banner = None;
                                        self.step = 3;
                                    }
                                    Err(e) => self.error_banner = Some(e),
                                }
                            }
                        }
                        3 => {
                            if draw_m3_pill_button(
                                ui,
                                &p,
                                lang.t("下一步", "Next"),
                                ButtonVariant::Filled,
                                34.0,
                            )
                            .clicked()
                            {
                                self.error_banner = None;
                                self.step = 4;
                            }
                            if draw_m3_pill_button(
                                ui,
                                &p,
                                lang.t("跳过并保持默认", "Skip & Use Defaults"),
                                ButtonVariant::Tonal,
                                34.0,
                            )
                            .clicked()
                            {
                                self.draft.enable_music = true;
                                self.draft.enable_sync = true;
                                self.draft.enable_x_login = true;
                                self.error_banner = None;
                                self.step = 4;
                            }
                        }
                        4 => {
                            if draw_m3_pill_button(
                                ui,
                                &p,
                                lang.t("下一步", "Next"),
                                ButtonVariant::Filled,
                                34.0,
                            )
                            .clicked()
                            {
                                self.error_banner = None;
                                self.step = 5;
                            }
                            if draw_m3_pill_button(
                                ui,
                                &p,
                                lang.t("跳过并保持默认", "Skip & Use Defaults"),
                                ButtonVariant::Tonal,
                                34.0,
                            )
                            .clicked()
                            {
                                self.draft.x_username.clear();
                                self.draft.x_bearer_token.clear();
                                self.draft.x_rss_url.clear();
                                self.draft.supabase_url.clear();
                                self.draft.supabase_publishable_key.clear();
                                self.draft.qq_number.clear();
                                self.draft.qq_password.clear();
                                self.error_banner = None;
                                self.step = 5;
                            }
                        }
                        5 => {
                            if draw_m3_pill_button(
                                ui,
                                &p,
                                lang.t("保存并继续", "Save & Continue"),
                                ButtonVariant::Filled,
                                34.0,
                            )
                            .clicked()
                            {
                                self.try_commit_and_advance();
                            }
                            if draw_m3_pill_button(
                                ui,
                                &p,
                                lang.t("跳过并保持默认", "Skip & Use Defaults"),
                                ButtonVariant::Tonal,
                                34.0,
                            )
                            .clicked()
                            {
                                self.draft.spam_max_per_min = "10".to_string();
                                self.draft.spam_max_per_5min = "25".to_string();
                                self.draft.spam_mute_secs = "7200".to_string();
                                self.try_commit_and_advance();
                            }
                        }
                        6 => {
                            if draw_m3_pill_button(
                                ui,
                                &p,
                                lang.t("下一步", "Next"),
                                ButtonVariant::Filled,
                                34.0,
                            )
                            .clicked()
                            {
                                self.step = 7;
                            }
                        }
                        _ => {
                            if draw_m3_pill_button(
                                ui,
                                &p,
                                lang.t("立即启动应用", "Launch Sanctuary Core"),
                                ButtonVariant::Filled,
                                34.0,
                            )
                            .clicked()
                            {
                                self.set_outcome_and_close(ctx, WizardOutcome::LaunchApp);
                            }
                            if draw_m3_pill_button(
                                ui,
                                &p,
                                lang.t("关闭安装程序", "Close Wizard"),
                                ButtonVariant::Outlined,
                                34.0,
                            )
                            .clicked()
                            {
                                self.set_outcome_and_close(ctx, WizardOutcome::Exit);
                            }
                        }
                    });
                });
            });

        egui::CentralPanel::default()
            .frame(
                Frame::none()
                    .fill(p.surface)
                    .inner_margin(Margin::symmetric(20.0, 12.0)),
            )
            .show(ctx, |ui| {
                self.draw_step_body(ui);
            });
    }
}

/// 在主线程启动 8 步初始化配置向导，返回用户最终选择（启动应用或退出）。
#[cfg(feature = "gui")]
pub fn run_setup_wizard() -> Result<WizardOutcome, String> {
    let outcome = Arc::new(Mutex::new(WizardOutcome::Exit));
    let outcome_clone = outcome.clone();
    let lang = detect_system_lang();
    let title = lang.t(
        "Sanctuary Core 初始化配置向导",
        "Sanctuary Core Setup Wizard",
    );

    let mut viewport = egui::ViewportBuilder::default()
        .with_title(title)
        .with_inner_size([860.0, 640.0])
        .with_min_inner_size([640.0, 500.0]);
    if let Some(icon) = build_app_icon_data() {
        viewport = viewport.with_icon(Arc::new(icon));
    }

    let native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        title,
        native_options,
        Box::new(move |cc| Ok(Box::new(SetupWizardApp::new(cc, outcome_clone, lang)))),
    )
    .map_err(|e| format!("初始化配置向导启动失败: {}", e))?;

    let final_outcome = outcome.lock().map(|g| *g).unwrap_or(WizardOutcome::Exit);
    Ok(final_outcome)
}

const CLI_EOF_SENTINEL: &str = "__SANCTUARY_CLI_EOF__";

fn cli_prompt(prompt: &str) -> Result<String, String> {
    use std::io::Write;
    print!("{}", prompt);
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    let n = std::io::stdin()
        .read_line(&mut line)
        .map_err(|e| format!("读取终端输入失败: {}", e))?;
    if n == 0 {
        return Err(CLI_EOF_SENTINEL.to_string());
    }
    Ok(line.trim().to_string())
}

fn cli_prompt_with_default(label: &str, default_val: &str) -> Result<String, String> {
    let val = cli_prompt(&format!("{} [{}]: ", label, default_val))?;
    if val.is_empty() {
        Ok(default_val.to_string())
    } else {
        Ok(val)
    }
}

fn cli_prompt_yes_no(prompt: &str, default_yes: bool) -> Result<bool, String> {
    let suffix = if default_yes { "[Y/n]" } else { "[y/N]" };
    let val = cli_prompt(&format!("{} {}: ", prompt, suffix))?;
    if val.is_empty() {
        return Ok(default_yes);
    }
    let low = val.to_ascii_lowercase();
    Ok(matches!(low.as_str(), "y" | "yes" | "1" | "true"))
}

/// 纯命令行 8 步初始化配置向导（`-nogui` 或无图形环境自动进入）。
pub fn run_setup_wizard_cli() -> Result<WizardOutcome, String> {
    match run_setup_wizard_cli_inner() {
        Ok(outcome) => Ok(outcome),
        Err(e) if e == CLI_EOF_SENTINEL => Ok(WizardOutcome::Exit),
        Err(e) => Err(e),
    }
}

fn run_setup_wizard_cli_inner() -> Result<WizardOutcome, String> {
    let mut lang = match config::effective_ui_lang() {
        config::UiLang::Zh => WizardLang::Zh,
        config::UiLang::En => WizardLang::En,
    };
    let mut chosen_lang_setting: Option<&'static str> = None;

    println!();
    println!("============================================================");
    println!(
        "{}",
        lang.t(
            "  Sanctuary Core 命令行初始化配置向导 (-nogui)",
            "  Sanctuary Core CLI Setup Wizard (-nogui)"
        )
    );
    println!("============================================================");
    println!(
        "{}",
        lang.t(
            "语言设置: [Enter] 保持当前 (自动检测) / 1=中文 / 2=English",
            "Language: [Enter] Keep current (Auto) / 1=中文 / 2=English"
        )
    );
    let lang_choice = cli_prompt("> ")?;
    match lang_choice.as_str() {
        "1" => {
            lang = WizardLang::Zh;
            chosen_lang_setting = Some("zh");
        }
        "2" => {
            lang = WizardLang::En;
            chosen_lang_setting = Some("en");
        }
        _ => {}
    }

    // Step 1: License Agreement
    println!(
        "\n[1/8] {}",
        lang.t("基础协议与免责条款", "License Agreement & Terms of Use")
    );
    let agreement = load_agreement_text(lang);
    let preview_lines: Vec<&str> = agreement.lines().take(24).collect();
    for l in &preview_lines {
        println!("{}", l);
    }
    if agreement.lines().count() > 24 {
        println!(
            "{}",
            lang.t(
                "...（输入 'v' 查看完整协议，或直接确认是否同意）",
                "... (enter 'v' to view full agreement, or confirm below)"
            )
        );
    }
    loop {
        let ans = cli_prompt(lang.t(
            "是否已阅读并同意《Sanctuary Core 基础协议与免责条款》？(y=同意 / v=查看全文 / n=退出): ",
            "Do you accept the Sanctuary Core License Agreement? (y=Accept / v=View full / n=Exit): ",
        ))?;
        match ans.to_ascii_lowercase().as_str() {
            "v" => {
                println!("\n{}\n", agreement);
            }
            "y" | "yes" => break,
            "n" | "no" | "q" => {
                println!("{}", lang.t("已取消初始化配置。", "Setup cancelled."));
                return Ok(WizardOutcome::Exit);
            }
            _ => {}
        }
    }

    // Step 2: Runtime paths & shortcut
    let mut draft = WizardDraft::default();
    let app_p = paths::app_paths();
    println!("\n[2/8] {}", lang.t("运行目录确认", "Runtime Directories"));
    println!(
        "  {}: {}",
        lang.t("配置目录", "Config"),
        app_p.config_dir.display()
    );
    println!(
        "  {}: {}",
        lang.t("数据目录", "Data"),
        app_p.data_dir.display()
    );
    println!(
        "  {}: {}",
        lang.t("数据库目录", "Database"),
        app_p.db_dir.display()
    );
    println!(
        "  {}: {}",
        lang.t("日志目录", "Logs"),
        app_p.log_dir.display()
    );
    println!(
        "  {}: {}",
        lang.t("文档目录", "Docs"),
        app_p.doc_dir.display()
    );
    draft.create_desktop_shortcut = cli_prompt_yes_no(
        lang.t("是否创建桌面快捷方式？", "Create a desktop shortcut?"),
        false,
    )?;

    // Step 3: Core config
    println!(
        "\n[3/8] {}",
        lang.t("核心账号与端口配置", "Core Account & Server Port")
    );
    loop {
        draft.owner_username = cli_prompt_with_default(
            lang.t("博主用户名 (owner_username)", "Owner Username"),
            &draft.owner_username,
        )?;
        draft.owner_password = cli_prompt(lang.t(
            "博主登录密码 (至少8位，含大小写字母、数字和标点): ",
            "Owner Password (>=8 chars: upper, lower, digit, symbol): ",
        ))?;
        draft.owner_password_confirm =
            cli_prompt(lang.t("确认博主登录密码: ", "Confirm Owner Password: "))?;
        draft.owner_secret = cli_prompt_with_default(
            lang.t("管理密钥 (owner_secret)", "Owner Secret"),
            &draft.owner_secret,
        )?;
        draft.server_port = cli_prompt_with_default(
            lang.t("服务监听端口 (server_port)", "Server Port"),
            &draft.server_port,
        )?;
        draft.import_style_pack = cli_prompt_yes_no(
            lang.t(
                "是否导入本地个性化 .style 样式包？",
                "Import a local custom .style pack?",
            ),
            false,
        )?;
        if draft.import_style_pack {
            draft.style_pack_source_dir =
                cli_prompt(lang.t("本地 .style 文件夹路径: ", "Local .style folder path: "))?;
        }

        match validate_core_step_lang(&draft, lang) {
            Ok(_) => break,
            Err(e) => {
                println!(
                    "{}: {}\n",
                    lang.t("校验失败，请重新输入", "Validation failed, please retry"),
                    e
                );
            }
        }
    }

    // Step 4: Optional features
    println!("\n[4/8] {}", lang.t("可选功能开关", "Optional Features"));
    if cli_prompt_yes_no(
        lang.t(
            "是否自定义可选功能？（选 N 将保持全部默认开启）",
            "Customize optional features? (N keeps defaults)",
        ),
        false,
    )? {
        draft.enable_music = cli_prompt_yes_no(
            lang.t(
                "开启内置音乐曲库与播放 (enable_music)?",
                "Enable built-in music library (enable_music)?",
            ),
            draft.enable_music,
        )?;
        draft.enable_sync = cli_prompt_yes_no(
            lang.t(
                "开启 X / QQ 空间同步 (enable_sync)?",
                "Enable X / Qzone sync (enable_sync)?",
            ),
            draft.enable_sync,
        )?;
        draft.enable_x_login = cli_prompt_yes_no(
            lang.t(
                "开启通过 X 登录 (enable_x_login)?",
                "Enable Sign in with X (enable_x_login)?",
            ),
            draft.enable_x_login,
        )?;
    }

    // Step 5: X & QQ Credentials
    println!(
        "\n[5/8] {}",
        lang.t(
            "X 与 QQ 同步凭据（可选）",
            "X & QQ Sync Credentials (Optional)"
        )
    );
    println!(
        "  {}",
        lang.t(
            "* 提示：不会上传任何个人信息到在线服务器，若有顾虑请直接跳过。",
            "* Note: No personal data is uploaded to any online server. Skip if preferred."
        )
    );
    if cli_prompt_yes_no(
        lang.t(
            "是否现在填写 X / QQ 同步凭据？",
            "Configure X / QQ credentials now?",
        ),
        false,
    )? {
        draft.x_username = cli_prompt_with_default("X Username", &draft.x_username)?;
        draft.x_bearer_token = cli_prompt_with_default("X Bearer Token", &draft.x_bearer_token)?;
        draft.x_rss_url = cli_prompt_with_default("X RSS URL", &draft.x_rss_url)?;
        draft.supabase_url = cli_prompt_with_default("Supabase URL", &draft.supabase_url)?;
        draft.supabase_publishable_key =
            cli_prompt_with_default("Supabase Publishable Key", &draft.supabase_publishable_key)?;
        draft.qq_number = cli_prompt_with_default(lang.t("QQ 号", "QQ Number"), &draft.qq_number)?;
        draft.qq_password =
            cli_prompt_with_default(lang.t("QQ 密码", "QQ Password"), &draft.qq_password)?;
        draft.qzone_base_url = cli_prompt_with_default(
            lang.t("QQ 空间地址", "Qzone Base URL"),
            &draft.qzone_base_url,
        )?;
    }

    // Step 6: Community Anti-Spam
    println!(
        "\n[6/8] {}",
        lang.t("社区发言规范与反刷屏参数", "Community Anti-Spam Rules")
    );
    if cli_prompt_yes_no(
        lang.t(
            "是否自定义防刷屏参数？（选 N 保持默认 10 / 25 / 7200s）",
            "Customize anti-spam rules? (N keeps defaults 10 / 25 / 7200s)",
        ),
        false,
    )? {
        loop {
            draft.spam_max_per_min = cli_prompt_with_default(
                lang.t("1 分钟最大发言条数", "Max posts per 1 min"),
                &draft.spam_max_per_min,
            )?;
            draft.spam_max_per_5min = cli_prompt_with_default(
                lang.t("5 分钟最大发言条数", "Max posts per 5 min"),
                &draft.spam_max_per_5min,
            )?;
            draft.spam_mute_secs = cli_prompt_with_default(
                lang.t(
                    "自动禁言时长（秒，>=60）",
                    "Auto-mute duration (secs, >=60)",
                ),
                &draft.spam_mute_secs,
            )?;
            match validate_community_step_lang(&draft, lang) {
                Ok(_) => break,
                Err(e) => println!("{}: {}", lang.t("输入无效", "Invalid input"), e),
            }
        }
    }

    // Commit config
    println!(
        "\n{}",
        lang.t(
            "正在保存配置并初始化数据库...",
            "Saving configuration and initializing database..."
        )
    );
    apply_wizard_config_lang(&draft, lang)?;
    if let Some(code) = chosen_lang_setting {
        let _ = config::set_setting_language(code);
    }

    // Step 7: Usage Guide
    println!("\n[7/8] {}", lang.t("配置已保存！", "Configuration saved!"));
    println!(
        "  {}: {}",
        lang.t("配置文件", "Config File"),
        config::setting_json_path().display()
    );
    println!(
        "  {}: {}",
        lang.t("使用说明文档", "Usage Guide"),
        app_p.doc_dir.join("USAGE.md").display()
    );
    if cli_prompt_yes_no(
        lang.t(
            "是否在终端查看《使用说明》摘要？",
            "View Usage Guide summary in terminal?",
        ),
        false,
    )? {
        let usage = load_usage_text(lang);
        for line in usage.lines().take(60) {
            println!("{}", line);
        }
    }

    // Step 8: Finish
    println!(
        "\n[8/8] {}",
        lang.t("初始化配置已完成！", "Setup complete!")
    );
    let launch = cli_prompt_yes_no(
        lang.t(
            "是否立即进入 Sanctuary Core 命令行控制台？",
            "Launch Sanctuary Core CLI console now?",
        ),
        true,
    )?;
    Ok(if launch {
        WizardOutcome::LaunchApp
    } else {
        WizardOutcome::Exit
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_core_and_community_steps() {
        let mut d = WizardDraft::default();
        d.owner_username = "alice".to_string();
        d.owner_password = "Sanctuary@92!".to_string();
        d.owner_password_confirm = "Sanctuary@92!".to_string();
        d.owner_secret = "abcdef1234567890".to_string();
        d.server_port = "30087".to_string();
        assert_eq!(validate_core_step(&d), Ok(30087));

        d.owner_password_confirm = "Mismatch123".to_string();
        assert!(validate_core_step(&d).is_err());

        assert_eq!(validate_community_step(&d), Ok((10, 25, 7200)));
        d.spam_mute_secs = "30".to_string();
        assert!(validate_community_step(&d).is_err());
    }

    #[test]
    fn import_style_pack_copies_valid_bundle() {
        let root = std::env::temp_dir().join(format!(
            "sanctuary-style-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let src = root.join("CustomTheme.style");
        let dst_root = root.join("styles");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("style.toml"), "name = \"CustomTheme\"\n").unwrap();
        std::fs::write(src.join("custom.css"), "body { color: #111; }\n").unwrap();

        let (name, dst) = import_style_pack(&src, &dst_root).unwrap();
        assert_eq!(name, "CustomTheme");
        assert!(dst.join("style.toml").is_file());
        assert!(dst.join("custom.css").is_file());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn embedded_docs_are_non_empty() {
        assert!(EMBEDDED_AGREEMENT_MD.contains("BSD-3-Clause"));
        assert!(EMBEDDED_AGREEMENT_EN_MD.contains("BSD-3-Clause"));
        assert!(EMBEDDED_USAGE_MD.contains("RTMP"));
        assert!(EMBEDDED_USAGE_EN_MD.contains("RTMP"));
    }
}
