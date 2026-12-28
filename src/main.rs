//! Sanctuary Core 二进制入口。
//!
//! - 在图形桌面环境中默认启动原生 Material 3 服务端 GUI（[`sanctuary_core::gui::run_gui`]）并在后台线程运行服务；
//! - 传入 `-nogui` / `--nogui` / `--cli` 或检测到无图形环境时，自动进入纯命令行操作模式（Daemon 与 CLI 分离）；
//! - 传入 `--daemon` 时以无头后台常驻服务模式运行，供 CLI 客户端通过本机回环控制端通信。

// 不设置 windows_subsystem = "windows"，保证在 PowerShell/CMD/SSH 中运行 -nogui 时
// 终端会正常等待程序退出并正确传递 stdin/stdout；进入 GUI 或 Daemon 模式时会调用 FreeConsole() 关闭控制台。

use sanctuary_core::logger;
use std::process::ExitCode;

struct ChromiumShutdownGuard;

impl Drop for ChromiumShutdownGuard {
    fn drop(&mut self) {
        sanctuary_core::qzone_sync::shutdown_all_chromium();
    }
}

#[cfg(target_os = "windows")]
fn detach_console_for_gui() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn FreeConsole() -> i32;
    }
    unsafe {
        let _ = FreeConsole();
    }
}

#[cfg(not(target_os = "windows"))]
fn detach_console_for_gui() {}

fn install_chromium_panic_cleanup() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        prev(info);
        sanctuary_core::qzone_sync::shutdown_all_chromium();
    }));
}

async fn wait_for_shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut sigterm = signal(SignalKind::terminate()).ok();
        let mut sigint = signal(SignalKind::interrupt()).ok();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = async {
                if let Some(ref mut s) = sigterm {
                    s.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {}
            _ = async {
                if let Some(ref mut s) = sigint {
                    s.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

fn print_usage() {
    let lang = sanctuary_core::config::effective_ui_lang();
    if lang.is_zh() {
        println!(
            "Sanctuary Core v{}\n\
             \n\
             用法:\n\
             \x20 sanctuary-core [选项]\n\
             \n\
             选项:\n\
             \x20 -nogui, --nogui, --cli           以纯命令行模式运行（Daemon 与 CLI 分离，无图形环境自动启用）\n\
             \x20 --daemon                         以后台常驻 Daemon 模式运行服务与本机控制通道\n\
             \x20 --setup-wizard                   启动 8 步初始化配置向导（配合 -nogui 或无图形环境自动使用纯命令行向导）\n\
             \x20 --print-paths                    输出当前平台解析后的配置、数据、数据库、日志与文档目录并退出\n\
             \x20 --validate-style <PATH_OR_NAME>  校验指定 .style 主题包目录或名称的结构、白名单与安全规则并退出\n\
             \x20 --init-style <PATH_OR_NAME>      生成最小自定义 .style 主题包骨架并退出\n\
             \x20 --init-owner-password <PASSWORD> 创建或更新当前配置博主账号的登录密码并退出\n\
             \x20 --backup-db [OUT_DIR]            使用 SQLite VACUUM INTO 在线热备份双库至默认或指定目录并退出\n\
             \x20 --plugin-dir <DIR>               附加本地插件调试目录（可多次传入，直接加载单个插件或插件父目录）\n\
             \x20 plugin check <DIR>               对指定插件目录执行 L1–L4 安全与沙箱 describe() 校验并退出\n\
             \x20 plugin pack <DIR> [--out <FILE>] 校验插件目录、生成 checksums.json 并打包为 .sanctuary-plugin.tar.gz\n\
             \x20 --purge-user-data                清理当前用户全部配置、数据、数据库、日志与文档（支持失败回滚）\n\
             \x20 -h, --help                       显示此帮助信息并退出\n",
            env!("CARGO_PKG_VERSION")
        );
    } else {
        println!(
            "Sanctuary Core v{}\n\
             \n\
             Usage:\n\
             \x20 sanctuary-core [OPTIONS]\n\
             \n\
             Options:\n\
             \x20 -nogui, --nogui, --cli           Run in pure CLI mode (separated Daemon & CLI; auto-enabled on headless OS)\n\
             \x20 --daemon                         Run detached background Daemon service & local control server\n\
             \x20 --setup-wizard                   Run 8-step setup wizard (uses CLI wizard with -nogui or on headless OS)\n\
             \x20 --print-paths                    Print resolved platform directories and exit\n\
             \x20 --validate-style <PATH_OR_NAME>  Validate a .style theme pack directory or name and exit\n\
             \x20 --init-style <PATH_OR_NAME>      Scaffold a minimal custom .style theme pack and exit\n\
             \x20 --init-owner-password <PASSWORD> Create/update owner login password and exit\n\
             \x20 --backup-db [OUT_DIR]            Hot-backup both SQLite DBs via VACUUM INTO and exit\n\
             \x20 --plugin-dir <DIR>               Load an extra local plugin directory for debugging (repeatable)\n\
             \x20 plugin check <DIR>               Run L1–L4 security & sandboxed describe() audit on a plugin directory\n\
             \x20 plugin pack <DIR> [--out <FILE>] Validate, write checksums.json, and pack into .sanctuary-plugin.tar.gz\n\
             \x20 --purge-user-data                Purge all user config, data, database, logs & docs (with rollback)\n\
             \x20 -h, --help                       Show this help message and exit\n",
            env!("CARGO_PKG_VERSION")
        );
    }
}

fn build_runtime() -> Result<tokio::runtime::Runtime, std::io::Error> {
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let low_mem = sanctuary_core::paths::is_openwrt()
        || matches!(
            std::env::var("SANCTUARY_LOW_MEM").ok().as_deref(),
            Some("1") | Some("true") | Some("TRUE")
        );
    let (workers, max_blocking) = if low_mem {
        (cpus.clamp(1, 4), (cpus * 4).clamp(8, 32))
    } else {
        (cpus.max(2), (cpus * 8).clamp(32, 128))
    };

    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(workers)
        .max_blocking_threads(max_blocking)
        .thread_name("sanctuary-worker")
        .enable_all()
        .build()
}

fn main() -> ExitCode {
    logger::install_panic_hook();
    install_chromium_panic_cleanup();
    let _chromium_guard = ChromiumShutdownGuard;

    let mut no_gui = false;
    let mut daemon_mode = false;
    let mut force_setup_wizard = false;
    let mut print_paths = false;
    let mut purge_user_data = false;
    let mut validate_style_arg: Option<String> = None;
    let mut init_style_arg: Option<String> = None;
    let mut init_owner_pwd: Option<String> = None;
    let mut backup_db_out: Option<Option<String>> = None;
    let mut extra_plugin_dirs: Vec<std::path::PathBuf> = Vec::new();
    let mut plugin_check_dir: Option<std::path::PathBuf> = None;
    let mut plugin_pack_args: Option<(std::path::PathBuf, Option<std::path::PathBuf>)> = None;
    let mut args = std::env::args().skip(1).peekable();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-nogui" | "--nogui" | "--cli" => no_gui = true,
            "--daemon" => daemon_mode = true,
            "--setup-wizard" => force_setup_wizard = true,
            "--print-paths" => print_paths = true,
            "--purge-user-data" => purge_user_data = true,
            "--plugin-dir" => match args.next() {
                Some(dir) if !dir.trim().is_empty() => {
                    extra_plugin_dirs.push(std::path::PathBuf::from(dir));
                }
                _ => {
                    eprintln!("--plugin-dir requires a directory path");
                    return ExitCode::from(2);
                }
            },
            "plugin" => match args.next().as_deref() {
                Some("check") => match args.next() {
                    Some(dir) if !dir.trim().is_empty() => {
                        plugin_check_dir = Some(std::path::PathBuf::from(dir));
                    }
                    _ => {
                        eprintln!("usage: sanctuary-core plugin check <DIR>");
                        return ExitCode::from(2);
                    }
                },
                Some("pack") => match args.next() {
                    Some(dir) if !dir.trim().is_empty() => {
                        let mut out_file: Option<std::path::PathBuf> = None;
                        if args.peek().map(|s| s.as_str()) == Some("--out") {
                            let _ = args.next();
                            match args.next() {
                                Some(p) if !p.trim().is_empty() => {
                                    out_file = Some(std::path::PathBuf::from(p));
                                }
                                _ => {
                                    eprintln!("--out requires an output file path");
                                    return ExitCode::from(2);
                                }
                            }
                        }
                        plugin_pack_args = Some((std::path::PathBuf::from(dir), out_file));
                    }
                    _ => {
                        eprintln!("usage: sanctuary-core plugin pack <DIR> [--out <FILE>]");
                        return ExitCode::from(2);
                    }
                },
                _ => {
                    eprintln!("usage: sanctuary-core plugin <check|pack> <DIR> [--out <FILE>]");
                    return ExitCode::from(2);
                }
            },
            "--validate-style" => match args.next() {
                Some(target) if !target.trim().is_empty() => validate_style_arg = Some(target),
                _ => {
                    eprintln!("--validate-style requires a .style directory path or pack name");
                    return ExitCode::from(2);
                }
            },
            "--init-style" => match args.next() {
                Some(target) if !target.trim().is_empty() => init_style_arg = Some(target),
                _ => {
                    eprintln!("--init-style requires a target directory path or pack name");
                    return ExitCode::from(2);
                }
            },
            "--init-owner-password" => match args.next() {
                Some(pwd) if !pwd.is_empty() => init_owner_pwd = Some(pwd),
                _ => {
                    eprintln!("--init-owner-password requires a password argument");
                    return ExitCode::from(2);
                }
            },
            "--backup-db" => {
                let custom_dir = match args.peek() {
                    Some(next) if !next.starts_with('-') && !next.trim().is_empty() => args.next(),
                    _ => None,
                };
                backup_db_out = Some(custom_dir);
            }
            "-h" | "--help" => {
                print_usage();
                return ExitCode::SUCCESS;
            }
            other if other.starts_with("-psn_") => {
                // macOS Finder / LaunchServices 历史启动参数，安全忽略
            }
            other => {
                logger::tagged_error(
                    "main",
                    format!(
                        "未知启动参数: `{}`（支持 -nogui / --nogui / --cli / --daemon / --setup-wizard / --print-paths / --validate-style / --init-style / --init-owner-password / --backup-db / --purge-user-data / --help）",
                        other
                    ),
                );
                return ExitCode::from(2);
            }
        }
    }

    if let Some(dir) = plugin_check_dir {
        return match sanctuary_core::plugin::check_single_plugin_dir(
            &dir,
            env!("CARGO_PKG_VERSION"),
        ) {
            Ok(rec) => {
                println!("插件 L1–L4 校验通过: {}", rec.dir);
                println!("  id:              {}", rec.id);
                println!(
                    "  name:            {} (author={})",
                    rec.resolved_name, rec.author
                );
                println!("  version:         {}", rec.version);
                println!("  mode:            {:?}", rec.mode);
                println!("  sha256:          {}", rec.sha256);
                println!("  permissions:     {}", rec.permissions.join(", "));
                println!("  allowed_domains: {}", rec.allowed_domains.join(", "));
                println!("  ingest_types:    {}", rec.ingest_types.join(", "));
                if let Some(desc) = &rec.descriptor {
                    println!("  tasks:           {} 个", desc.tasks.len());
                    for t in &desc.tasks {
                        println!(
                            "    - {} ({:?}, interval={:?}s, timeout={}s, enabled={})",
                            t.task_id, t.kind, t.interval_secs, t.timeout_secs, t.enabled
                        );
                    }
                }
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("插件校验失败: {}", e);
                ExitCode::FAILURE
            }
        };
    }

    if let Some((dir, out_file)) = plugin_pack_args {
        return match sanctuary_core::plugin::pack_plugin_dir(
            &dir,
            out_file.as_deref(),
            env!("CARGO_PKG_VERSION"),
        ) {
            Ok((archive, rec)) => {
                println!("插件打包完成: {}", archive.display());
                println!(
                    "  plugin: {} v{} ({})",
                    rec.resolved_name, rec.version, rec.id
                );
                println!("  sha256: {}", rec.sha256);
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("插件打包失败: {}", e);
                ExitCode::FAILURE
            }
        };
    }

    if let Some(target) = validate_style_arg {
        let candidate = std::path::PathBuf::from(&target);
        let pack_dir = if candidate.exists() || target.contains('/') || target.contains('\\') {
            candidate
        } else {
            sanctuary_core::web::style_pack::style_pack_dir_for(&target)
        };
        let report = sanctuary_core::web::style_pack::validate_style_pack(&pack_dir);
        print!("{}", report.format_text());
        return if report.is_valid() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }

    if let Some(target) = init_style_arg {
        let raw = target.trim();
        let (pack_dir, pack_name) = if raw.contains('/') || raw.contains('\\') {
            let p = std::path::PathBuf::from(raw);
            let leaf = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("Custom-Theme")
                .trim_end_matches(".style")
                .to_string();
            (p, leaf)
        } else {
            let dir = sanctuary_core::web::style_pack::style_pack_dir_for(raw);
            (dir, raw.trim_end_matches(".style").to_string())
        };
        return match sanctuary_core::web::style_pack::scaffold_minimal_style_pack(
            &pack_dir, &pack_name,
        ) {
            Ok(files) => {
                println!("已生成最小 .style 主题包骨架: {}", pack_dir.display());
                for f in files {
                    println!("  + {}", f.display());
                }
                println!(
                    "下一步: 编辑 manifest.json / styles/overrides.css，然后运行 `sanctuary-core --validate-style {}` 校验。",
                    pack_dir.display()
                );
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("生成 .style 主题包骨架失败: {}", e);
                ExitCode::FAILURE
            }
        };
    }

    if print_paths {
        let p = sanctuary_core::paths::app_paths();
        println!("mode={}", if p.portable { "portable" } else { "standard" });
        println!("config_dir={}", p.config_dir.display());
        println!("data_dir={}", p.data_dir.display());
        println!("db_dir={}", p.db_dir.display());
        println!("log_dir={}", p.log_dir.display());
        println!("doc_dir={}", p.doc_dir.display());
        return ExitCode::SUCCESS;
    }

    if purge_user_data {
        return match sanctuary_core::setup_wizard::purge_user_data_with_rollback() {
            Ok(removed) => {
                if removed.is_empty() {
                    println!("未检测到需要清理的用户数据目录");
                } else {
                    println!("已清理以下用户目录:");
                    for dir in removed {
                        println!("  - {}", dir.display());
                    }
                }
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("{}", e);
                ExitCode::FAILURE
            }
        };
    }

    if let Some(pwd) = init_owner_pwd {
        if let Err(e) = sanctuary_core::paths::ensure_runtime_dirs() {
            eprintln!("初始化运行目录失败: {}", e);
            return ExitCode::FAILURE;
        }
        let base_dir = sanctuary_core::config::app_base_dir();
        if let Err(e) = std::env::set_current_dir(&base_dir) {
            eprintln!("切换运行目录至 {} 失败: {}", base_dir.display(), e);
            return ExitCode::FAILURE;
        }
        sanctuary_core::config::ensure_default_config_files();
        let rt = match build_runtime() {
            Ok(rt) => rt,
            Err(e) => {
                eprintln!("初始化 Tokio 运行时失败: {}", e);
                return ExitCode::FAILURE;
            }
        };
        let owner_user = sanctuary_core::config::owner_username();
        let res: Result<(), String> = rt.block_on(async {
            let pool = sanctuary_core::db::try_init_db().await?;
            let out = sanctuary_core::db::upsert_owner_password(&pool, owner_user, &pwd)
                .await
                .map_err(|e| e.to_string());
            pool.close().await;
            out
        });
        return match res {
            Ok(()) => {
                println!("已初始化博主账号 `{}` 的登录密码", owner_user);
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("初始化博主密码失败: {}", e);
                ExitCode::FAILURE
            }
        };
    }

    if let Some(custom_dir) = backup_db_out {
        if let Err(e) = sanctuary_core::paths::ensure_runtime_dirs() {
            eprintln!("初始化运行目录失败: {}", e);
            return ExitCode::FAILURE;
        }
        let base_dir = sanctuary_core::config::app_base_dir();
        if let Err(e) = std::env::set_current_dir(&base_dir) {
            eprintln!("切换运行目录至 {} 失败: {}", base_dir.display(), e);
            return ExitCode::FAILURE;
        }
        sanctuary_core::config::ensure_default_config_files();
        let rt = match build_runtime() {
            Ok(rt) => rt,
            Err(e) => {
                eprintln!("初始化 Tokio 运行时失败: {}", e);
                return ExitCode::FAILURE;
            }
        };
        let (backup_root, keep_opt) = match custom_dir {
            Some(dir) => (std::path::PathBuf::from(dir), None),
            None => {
                let keep = sanctuary_core::config::db_backup_keep_latest();
                (
                    sanctuary_core::backup::default_backup_dir(),
                    if keep == 0 { None } else { Some(keep) },
                )
            }
        };
        let res = rt.block_on(async {
            let (pool_res, content_pool_res) = tokio::join!(
                sanctuary_core::db::try_init_db(),
                sanctuary_core::content_db::try_init_content_db(),
            );
            let pool = pool_res?;
            let content_pool = match content_pool_res {
                Ok(p) => p,
                Err(e) => {
                    pool.close().await;
                    return Err(e);
                }
            };
            let out = sanctuary_core::backup::backup_all_databases(
                &pool,
                &content_pool,
                &backup_root,
                keep_opt,
            )
            .await;
            tokio::join!(pool.close(), content_pool.close());
            out
        });
        return match res {
            Ok(rep) => {
                println!("SQLite 热备份完成: {}", rep.snapshot_dir);
                for f in &rep.files {
                    println!(
                        "  + {} ({} bytes, quick_check={}, {} ms)",
                        f.name,
                        f.size_bytes,
                        if f.integrity_ok { "ok" } else { "failed" },
                        f.elapsed_ms
                    );
                }
                if !rep.pruned_snapshots.is_empty() {
                    println!("  - 已清理旧快照: {}", rep.pruned_snapshots.join(", "));
                }
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("SQLite 热备份失败: {}", e);
                ExitCode::FAILURE
            }
        };
    }

    // 无图形环境或关闭 gui feature 时自动切换到纯命令行模式
    #[cfg(feature = "gui")]
    let headless_cli = !daemon_mode && (no_gui || !sanctuary_core::cli::has_gui_environment());
    #[cfg(not(feature = "gui"))]
    let headless_cli = {
        let _ = no_gui;
        !daemon_mode
    };

    if let Err(e) = sanctuary_core::paths::ensure_runtime_dirs() {
        logger::tagged_error("Paths", e);
    }

    // 通过 macOS `.app` 包或双击启动时默认工作目录可能为 `/`（只读根目录），
    // 提前切换到 `app_base_dir()`，确保 SQLite 数据库与各相对路径资源正常读写。
    let base_dir = sanctuary_core::config::app_base_dir();
    if let Err(e) = std::env::set_current_dir(&base_dir) {
        logger::tagged_error(
            "main",
            format!("切换运行目录至 {} 失败: {}", base_dir.display(), e),
        );
    }

    if let Err(e) = logger::init_file_logging() {
        logger::tagged_error("Log", e);
    }

    // 仅在 Daemon 或 GUI 主服务进程启动时清理孤儿 Chromium，避免 CLI 附着时误杀正在运行的 Daemon 浏览器
    if !headless_cli {
        sanctuary_core::qzone_sync::cleanup_orphan_chromium_for_profile();
    }

    if daemon_mode {
        detach_console_for_gui();
        logger::tagged_info("Daemon", "以独立后台 Daemon 模式启动 Sanctuary Core...");
        match build_runtime() {
            Ok(rt) => {
                rt.block_on(async {
                    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
                    if let Err(e) =
                        sanctuary_core::cli::start_daemon_control_server(shutdown_tx).await
                    {
                        logger::tagged_error("Daemon", e);
                    }
                    let daemon_plugin_dirs = extra_plugin_dirs.clone();
                    sanctuary_core::run_with_shutdown_and_plugin_dirs(
                        async move {
                            tokio::select! {
                                _ = wait_for_shutdown_signal() => {
                                    logger::tagged_info("Daemon", "收到退出信号，正在优雅关闭 HTTP 服务与后台资源...");
                                }
                                _ = shutdown_rx => {
                                    logger::tagged_info("Daemon", "收到 CLI 停止指令，正在优雅关闭 HTTP 服务与后台资源...");
                                }
                            }
                        },
                        daemon_plugin_dirs,
                    )
                    .await;
                    sanctuary_core::qzone_sync::shutdown_all_chromium();
                    sanctuary_core::cli::remove_daemon_state_file();
                });
                ExitCode::SUCCESS
            }
            Err(e) => {
                logger::tagged_exception("Daemon", format!("初始化 Tokio 多线程运行时失败: {}", e));
                ExitCode::FAILURE
            }
        }
    } else if headless_cli {
        if force_setup_wizard || sanctuary_core::setup_wizard::should_auto_run_wizard() {
            match sanctuary_core::setup_wizard::run_setup_wizard_cli() {
                Ok(sanctuary_core::setup_wizard::WizardOutcome::LaunchApp) => {}
                Ok(sanctuary_core::setup_wizard::WizardOutcome::Exit) => {
                    return ExitCode::SUCCESS;
                }
                Err(e) => {
                    eprintln!("[Wizard] {}", e);
                    return ExitCode::FAILURE;
                }
            }
        }
        match sanctuary_core::cli::run_cli_shell() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("[CLI] {}", e);
                ExitCode::FAILURE
            }
        }
    } else {
        #[cfg(feature = "gui")]
        {
            detach_console_for_gui();
            if force_setup_wizard || sanctuary_core::setup_wizard::should_auto_run_wizard() {
                match sanctuary_core::setup_wizard::run_setup_wizard() {
                    Ok(sanctuary_core::setup_wizard::WizardOutcome::LaunchApp) => {}
                    Ok(sanctuary_core::setup_wizard::WizardOutcome::Exit) => {
                        return ExitCode::SUCCESS;
                    }
                    Err(e) => {
                        logger::tagged_exception("Wizard", e);
                        return ExitCode::FAILURE;
                    }
                }
            }
            logger::tagged_info("main", "正在启动 Sanctuary Core 服务端与原生 GUI 界面...");
            let (gui_close_tx, gui_close_rx) = tokio::sync::oneshot::channel::<()>();
            let gui_plugin_dirs = extra_plugin_dirs.clone();
            let server_thread = std::thread::Builder::new()
                .name("sanctuary-server".to_string())
                .spawn(move || match build_runtime() {
                    Ok(rt) => rt.block_on(async {
                        sanctuary_core::run_with_shutdown_and_plugin_dirs(
                            async move {
                                tokio::select! {
                                    _ = wait_for_shutdown_signal() => {
                                        logger::tagged_info(
                                            "main",
                                            "收到退出信号，正在优雅关闭 HTTP 服务与后台资源...",
                                        );
                                    }
                                    _ = gui_close_rx => {
                                        logger::tagged_info(
                                            "main",
                                            "GUI 窗口已关闭，正在优雅关闭 HTTP 服务与后台资源...",
                                        );
                                    }
                                }
                            },
                            gui_plugin_dirs,
                        )
                        .await;
                    }),
                    Err(e) => {
                        logger::tagged_exception(
                            "main",
                            format!("初始化 Tokio 多线程运行时失败: {}", e),
                        );
                    }
                });

            let server_thread = match server_thread {
                Ok(handle) => handle,
                Err(e) => {
                    logger::tagged_exception("main", format!("创建服务端后台线程失败: {}", e));
                    return ExitCode::FAILURE;
                }
            };

            let res = sanctuary_core::gui::run_gui();
            let _ = gui_close_tx.send(());
            let _ = server_thread.join();
            sanctuary_core::qzone_sync::shutdown_all_chromium();
            if let Err(e) = res {
                logger::tagged_exception("GUI", format!("服务端 GUI 启动失败: {}", e));
                return ExitCode::FAILURE;
            }
            ExitCode::SUCCESS
        }
        #[cfg(not(feature = "gui"))]
        {
            ExitCode::SUCCESS
        }
    }
}
