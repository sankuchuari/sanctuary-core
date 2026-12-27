//! 初始化向导校验、样式包导入、快捷方式创建、配置原子写入与数据清理。

use super::{
    EMBEDDED_AGREEMENT_EN_MD, EMBEDDED_AGREEMENT_MD, EMBEDDED_USAGE_EN_MD, EMBEDDED_USAGE_MD,
    WizardDraft, WizardLang, detect_system_lang,
};
use crate::config::{self, AppSetting};
use crate::db;
use crate::paths;
use std::path::{Path, PathBuf};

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

pub(super) fn validate_core_step_lang(
    draft: &WizardDraft,
    lang: WizardLang,
) -> Result<u16, String> {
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

pub(super) fn validate_community_step_lang(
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

pub(super) fn apply_wizard_config_lang(
    draft: &WizardDraft,
    lang: WizardLang,
) -> Result<(), String> {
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

        if draft.create_desktop_shortcut
            && let Some(lnk) = create_desktop_shortcut()?
        {
            created_shortcut = Some(lnk);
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
pub(super) fn load_agreement_text(lang: WizardLang) -> String {
    match lang {
        WizardLang::Zh => {
            let on_disk = paths::doc_dir().join("LICENSE_AGREEMENT.md");
            std::fs::read_to_string(on_disk).unwrap_or_else(|_| EMBEDDED_AGREEMENT_MD.to_string())
        }
        WizardLang::En => EMBEDDED_AGREEMENT_EN_MD.to_string(),
    }
}

/// 按语言加载使用说明正文。
pub(super) fn load_usage_text(lang: WizardLang) -> String {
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
