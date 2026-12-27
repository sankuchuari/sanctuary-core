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


mod cli_ui;
mod config_ops;
#[cfg(feature = "gui")]
mod gui_ui;

pub use cli_ui::run_setup_wizard_cli;
pub use config_ops::{
    apply_wizard_config, create_desktop_shortcut, generate_random_secret, import_style_pack,
    purge_user_data_with_rollback, should_auto_run_wizard, validate_community_step,
    validate_core_step,
};
#[cfg(feature = "gui")]
pub use gui_ui::run_setup_wizard;

use crate::config::{self, AppSetting};

const EMBEDDED_AGREEMENT_MD: &str = include_str!("../../../docs/zh/LICENSE_AGREEMENT.md");
const EMBEDDED_AGREEMENT_EN_MD: &str = include_str!("../../../docs/en/LICENSE_AGREEMENT.md");
const EMBEDDED_USAGE_MD: &str = include_str!("../../../docs/zh/usage.md");
const EMBEDDED_USAGE_EN_MD: &str = include_str!("../../../docs/en/usage.md");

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
                && out.status.success() {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_core_and_community_steps() {
        let mut d = WizardDraft {
            owner_username: "alice".to_string(),
            owner_password: "Sanctuary@92!".to_string(),
            owner_password_confirm: "Sanctuary@92!".to_string(),
            owner_secret: "abcdef1234567890".to_string(),
            server_port: "30087".to_string(),
            ..Default::default()
        };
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
