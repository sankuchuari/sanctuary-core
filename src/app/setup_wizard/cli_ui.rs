//! 无头服务器与终端环境下的交互式初始化向导（CLI）。

use super::config_ops::{
    apply_wizard_config_lang, load_agreement_text, load_usage_text, validate_community_step_lang,
    validate_core_step_lang,
};
use super::{WizardDraft, WizardLang, WizardOutcome};
use crate::config;
use crate::paths;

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
