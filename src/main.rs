//! Sanctuary Core 二进制入口。
//!
//! 默认在主线程启动原生 Material 3 服务端 GUI（[`sanctuary_core::gui::run_gui`]），
//! 同时在后台线程运行 Tokio 多线程 Web 与直播推流服务（[`sanctuary_core::run`]）。
//! 传入 `-nogui` 或 `--nogui` 参数时将以纯命令行无头模式运行。

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use sanctuary_core::logger;
use std::process::ExitCode;

#[cfg(target_os = "windows")]
fn attach_parent_console_for_cli() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn AttachConsole(dw_process_id: u32) -> i32;
    }
    const ATTACH_PARENT_PROCESS: u32 = 0xFFFF_FFFF;
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

#[cfg(not(target_os = "windows"))]
fn attach_parent_console_for_cli() {}

fn print_usage() {
    println!(
        "Sanctuary Core v{}\n\
         \n\
         用法:\n\
         \x20 sanctuary-core [选项]\n\
         \n\
         选项:\n\
         \x20 -nogui, --nogui   以纯命令行无头模式运行，不弹出服务端 GUI 窗口\n\
         \x20 -h, --help        显示此帮助信息并退出\n",
        env!("CARGO_PKG_VERSION")
    );
}

fn build_runtime() -> Result<tokio::runtime::Runtime, std::io::Error> {
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);

    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(cpus.max(2))
        .max_blocking_threads((cpus * 8).clamp(32, 128))
        .thread_name("sanctuary-worker")
        .enable_all()
        .build()
}

fn main() -> ExitCode {
    logger::install_panic_hook();

    let mut no_gui = false;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "-nogui" | "--nogui" => no_gui = true,
            "-h" | "--help" => {
                attach_parent_console_for_cli();
                print_usage();
                return ExitCode::SUCCESS;
            }
            other if other.starts_with("-psn_") => {
                // macOS Finder / LaunchServices 历史启动参数，安全忽略
            }
            other => {
                attach_parent_console_for_cli();
                logger::tagged_error(
                    "main",
                    format!(
                        "未知启动参数: `{}`（支持 -nogui / --nogui / --help）",
                        other
                    ),
                );
                return ExitCode::from(2);
            }
        }
    }

    if no_gui {
        attach_parent_console_for_cli();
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

    if no_gui {
        logger::tagged_info("main", "以无头命令行模式 (-nogui) 启动 Sanctuary Core...");
        match build_runtime() {
            Ok(rt) => {
                rt.block_on(sanctuary_core::run());
                ExitCode::SUCCESS
            }
            Err(e) => {
                logger::tagged_exception("main", format!("初始化 Tokio 多线程运行时失败: {}", e));
                ExitCode::FAILURE
            }
        }
    } else {
        logger::tagged_info("main", "正在启动 Sanctuary Core 服务端与原生 GUI 界面...");
        let _server_thread = std::thread::Builder::new()
            .name("sanctuary-server".to_string())
            .spawn(|| match build_runtime() {
                Ok(rt) => rt.block_on(sanctuary_core::run()),
                Err(e) => {
                    logger::tagged_exception(
                        "main",
                        format!("初始化 Tokio 多线程运行时失败: {}", e),
                    );
                }
            });

        if let Err(e) = _server_thread {
            logger::tagged_exception("main", format!("创建服务端后台线程失败: {}", e));
            return ExitCode::FAILURE;
        }

        if let Err(e) = sanctuary_core::gui::run_gui() {
            logger::tagged_exception("GUI", format!("服务端 GUI 启动失败: {}", e));
            return ExitCode::FAILURE;
        }
        ExitCode::SUCCESS
    }
}
