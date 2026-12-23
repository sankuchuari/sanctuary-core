//! # 核心基础设施模块（`core`）
//!
//! 承载 Sanctuary Core 的全局配置、鉴权、日志与控制协议：
//! - [`config`]：`setting.json` 与 `owner_source/zone_setting.toml` 配置加载、保存与默认模板生成；
//! - [`auth`]：博主密钥鉴权与 Session 校验中间件；
//! - [`logger`]：分级日志收集、实时广播通道与 `log/YYYY-MM-DD-HH-MM-SS.log` 实时落盘；
//! - [`paths`]：跨平台标准配置、数据、数据库、日志与文档目录解析；
//! - [`protocol`]：实时状态同步与指令封包编解码定义。

pub mod auth;
pub mod config;
pub mod logger;
pub mod paths;
pub mod protocol;

/// Windows 下隐藏子进程控制台窗口的创建标志（`CREATE_NO_WINDOW`）。
#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 创建后台运行的 `std::process::Command`（Windows 下自动附加 `CREATE_NO_WINDOW`，
/// 避免在无控制台 GUI 进程中调用 `curl`/`ffmpeg`/`where`/`taskkill` 等工具时闪烁黑色命令行窗口）。
#[allow(unused_mut)]
pub fn new_background_command<S: AsRef<std::ffi::OsStr>>(program: S) -> std::process::Command {
    let mut cmd = std::process::Command::new(program);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// 创建后台运行的 `tokio::process::Command`（Windows 下自动附加 `CREATE_NO_WINDOW`，
/// 避免异步子进程在 GUI 模式下弹出控制台黑框）。
#[allow(unused_mut)]
pub fn new_background_tokio_command<S: AsRef<std::ffi::OsStr>>(
    program: S,
) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(program);
    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// 在常见系统路径及 `PATH` 中定位可用的 `ffmpeg` 可执行文件。
pub fn find_ffmpeg() -> Option<std::path::PathBuf> {
    let candidates = [
        "/opt/homebrew/bin/ffmpeg",
        "/usr/local/bin/ffmpeg",
        "/usr/bin/ffmpeg",
    ];
    for c in candidates {
        let p = std::path::PathBuf::from(c);
        if p.exists() {
            return Some(p);
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(out) = new_background_command("where").arg("ffmpeg").output() {
            if out.status.success() {
                if let Some(line) = String::from_utf8_lossy(&out.stdout).lines().next() {
                    let p = std::path::PathBuf::from(line.trim());
                    if p.exists() {
                        return Some(p);
                    }
                }
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(out) = new_background_command("which").arg("ffmpeg").output() {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    let p = std::path::PathBuf::from(s);
                    if p.exists() {
                        return Some(p);
                    }
                }
            }
        }
    }
    None
}
