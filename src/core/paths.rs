//! # 跨平台标准目录解析模块（`paths`）
//!
//! 根据运行环境自动在**标准安装模式**与**便携开发模式**之间切换，并支持通过环境变量覆写：
//!
//! - **macOS 标准安装**：
//!   - 配置：`~/Library/Preferences/Sanctuary/`
//!   - 持久化数据：`~/Library/Application Support/Sanctuary/`
//!   - 数据库：`~/Library/Application Support/Sanctuary/database/`
//!   - 日志：`~/Library/Logs/Sanctuary/`
//!   - 文档：`~/Documents/Sanctuary/`
//! - **Windows 标准安装**：
//!   - 配置：`%APPDATA%\Sanctuary\`
//!   - 持久化数据：`%LOCALAPPDATA%\Sanctuary\Data\`
//!   - 数据库：`%LOCALAPPDATA%\Sanctuary\Database\`
//!   - 日志：`%LOCALAPPDATA%\Sanctuary\Logs\`
//!   - 文档：`<安装目录>\doc\`
//! - **Linux 标准安装**：
//!   - 配置：`$XDG_CONFIG_HOME/Sanctuary/`（默认 `~/.config/Sanctuary/`）
//!   - 持久化数据：`$XDG_DATA_HOME/Sanctuary/`（默认 `~/.local/share/Sanctuary/`）
//!   - 数据库：`$XDG_DATA_HOME/Sanctuary/database/`（默认 `~/.local/share/Sanctuary/database/`）
//!   - 日志：`$XDG_STATE_HOME/Sanctuary/`（默认 `~/.local/state/Sanctuary/`）
//!   - 文档：`<安装目录>/doc/`
//!
//! 若通过 `cargo run` 启动、显式设置 `SANCTUARY_PORTABLE=1`，或在可执行文件同级存在
//! `setting.json`，则自动启用**便携模式**以兼容既有单目录部署。

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// 解析后的全套运行期目录集合。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    /// 是否运行在单目录便携模式（开发调试或旧版便携部署）。
    pub portable: bool,
    /// 配置文件目录（存放 `setting.json`、`gui_setting.json`、`.setup_done`）。
    pub config_dir: PathBuf,
    /// 持久化数据根目录（存放 `zone_source/`、`owner_source/`、`user_source/`、`styles/`）。
    pub data_dir: PathBuf,
    /// SQLite 数据库目录（存放 `sanctuary.db`、`zone_content.db`）。
    pub db_dir: PathBuf,
    /// 运行日志目录（存放 `YYYY-MM-DD-HH-MM-SS.log`）。
    pub log_dir: PathBuf,
    /// 基础协议与使用说明目录。
    pub doc_dir: PathBuf,
}

static APP_PATHS: OnceLock<AppPaths> = OnceLock::new();

fn env_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn user_home_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        env_path("USERPROFILE").or_else(|| {
            let drive = std::env::var_os("HOMEDRIVE")?;
            let path = std::env::var_os("HOMEPATH")?;
            let mut p = PathBuf::from(drive);
            p.push(path);
            Some(p)
        })
    }
    #[cfg(not(target_os = "windows"))]
    {
        env_path("HOME")
    }
}

/// 判断当前可执行文件是否位于 Cargo 构建产物目录（`target/debug`、`target/release`、`target/<triple>/...`）。
fn is_cargo_dev_binary(exe_path: &Path) -> bool {
    let mut saw_target = false;
    for comp in exe_path.components() {
        let s = comp.as_os_str().to_string_lossy();
        if s == "target" {
            saw_target = true;
        } else if saw_target && (s == "debug" || s == "release" || s == "deps") {
            return true;
        }
    }
    false
}

/// 计算便携模式根目录：
/// - `cargo run` 时取当前工作目录；
/// - macOS `.app` 包运行且显式便携时取 `.app` 同级目录；
/// - 其他独立二进制取可执行文件所在目录。
fn resolve_portable_base(exe_path: Option<&Path>) -> PathBuf {
    if let Some(exe) = exe_path {
        if is_cargo_dev_binary(exe) {
            if let Ok(cwd) = std::env::current_dir() {
                return cwd;
            }
        }
        if let Some(dir) = exe.parent() {
            let s = dir.to_string_lossy();
            if s.ends_with(".app/Contents/MacOS") {
                if let Some(app_parent) = dir
                    .parent()
                    .and_then(|p| p.parent())
                    .and_then(|p| p.parent())
                {
                    return app_parent.to_path_buf();
                }
            }
            return dir.to_path_buf();
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

/// 推算安装根目录下的 `doc` 目录（可执行文件位于 `<install_dir>/bin/` 时取其上级的 `doc`）。
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn resolve_install_doc_dir(exe_path: Option<&Path>) -> Option<PathBuf> {
    let exe = exe_path?;
    let bin_dir = exe.parent()?;
    if bin_dir.file_name().and_then(|n| n.to_str()) == Some("bin") {
        return bin_dir.parent().map(|root| root.join("doc"));
    }
    Some(bin_dir.join("doc"))
}

fn should_use_portable_mode(exe_path: Option<&Path>) -> bool {
    if matches!(
        std::env::var("SANCTUARY_PORTABLE").ok().as_deref(),
        Some("1") | Some("true") | Some("TRUE") | Some("yes")
    ) {
        return true;
    }
    if matches!(
        std::env::var("SANCTUARY_PORTABLE").ok().as_deref(),
        Some("0") | Some("false") | Some("FALSE") | Some("no")
    ) {
        return false;
    }
    if let Some(exe) = exe_path {
        if is_cargo_dev_binary(exe) {
            return true;
        }
        // 可执行文件同级若已存在 setting.json，保持便携模式兼容旧部署
        if let Some(dir) = exe.parent() {
            if dir.join("setting.json").is_file() {
                return true;
            }
        }
    }
    false
}

/// 检测当前是否运行在 OpenWrt 软路由环境中（依据 `/etc/openwrt_release`）。
pub fn is_openwrt() -> bool {
    #[cfg(target_os = "linux")]
    {
        Path::new("/etc/openwrt_release").is_file()
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// 计算平台默认标准安装目录（不考虑环境变量覆写与便携模式）。
fn platform_standard_paths(exe_path: Option<&Path>) -> AppPaths {
    #[cfg(target_os = "macos")]
    {
        let home = user_home_dir().unwrap_or_else(|| PathBuf::from("."));
        let config_dir = home.join("Library").join("Preferences").join("Sanctuary");
        let data_dir = home
            .join("Library")
            .join("Application Support")
            .join("Sanctuary");
        let db_dir = data_dir.join("database");
        let log_dir = home.join("Library").join("Logs").join("Sanctuary");
        let doc_dir = home.join("Documents").join("Sanctuary");
        let _ = exe_path;
        AppPaths {
            portable: false,
            config_dir,
            data_dir,
            db_dir,
            log_dir,
            doc_dir,
        }
    }

    #[cfg(target_os = "windows")]
    {
        let roaming = env_path("APPDATA").unwrap_or_else(|| {
            user_home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("AppData")
                .join("Roaming")
        });
        let local = env_path("LOCALAPPDATA").unwrap_or_else(|| {
            user_home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("AppData")
                .join("Local")
        });
        let config_dir = roaming.join("Sanctuary");
        let local_root = local.join("Sanctuary");
        let data_dir = local_root.join("Data");
        let db_dir = local_root.join("Database");
        let log_dir = local_root.join("Logs");
        let doc_dir = resolve_install_doc_dir(exe_path)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files\Sanctuary\doc"));
        AppPaths {
            portable: false,
            config_dir,
            data_dir,
            db_dir,
            log_dir,
            doc_dir,
        }
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        if is_openwrt() {
            // OpenWrt 软路由：日志默认落盘到 /tmp (tmpfs 内存盘) 防止频繁写入损耗 Flash/overlayfs
            return AppPaths {
                portable: false,
                config_dir: PathBuf::from("/etc/sanctuary-core"),
                data_dir: PathBuf::from("/opt/sanctuary-core/data"),
                db_dir: PathBuf::from("/opt/sanctuary-core/database"),
                log_dir: PathBuf::from("/tmp/sanctuary-core/log"),
                doc_dir: PathBuf::from("/usr/share/sanctuary-core/doc"),
            };
        }
        let home = user_home_dir().unwrap_or_else(|| PathBuf::from("."));
        let config_dir = env_path("XDG_CONFIG_HOME")
            .unwrap_or_else(|| home.join(".config"))
            .join("Sanctuary");
        let data_dir = env_path("XDG_DATA_HOME")
            .unwrap_or_else(|| home.join(".local").join("share"))
            .join("Sanctuary");
        let db_dir = data_dir.join("database");
        let log_dir = env_path("XDG_STATE_HOME")
            .unwrap_or_else(|| home.join(".local").join("state"))
            .join("Sanctuary");
        let doc_dir = resolve_install_doc_dir(exe_path)
            .unwrap_or_else(|| PathBuf::from("/opt/Sanctuary/doc"));
        AppPaths {
            portable: false,
            config_dir,
            data_dir,
            db_dir,
            log_dir,
            doc_dir,
        }
    }
}

fn compute_app_paths() -> AppPaths {
    let exe = std::env::current_exe().ok();
    let mut paths = if should_use_portable_mode(exe.as_deref()) {
        let base = resolve_portable_base(exe.as_deref());
        AppPaths {
            portable: true,
            config_dir: base.clone(),
            data_dir: base.clone(),
            db_dir: base.join("zone_source").join("database"),
            log_dir: base.join("log"),
            doc_dir: base.join("docs").join("zh"),
        }
    } else {
        platform_standard_paths(exe.as_deref())
    };

    if let Some(p) = env_path("SANCTUARY_CONFIG_DIR") {
        paths.config_dir = p;
    }
    if let Some(p) = env_path("SANCTUARY_DATA_DIR") {
        paths.data_dir = p;
    }
    if let Some(p) = env_path("SANCTUARY_DB_DIR") {
        paths.db_dir = p;
    }
    if let Some(p) = env_path("SANCTUARY_LOG_DIR") {
        paths.log_dir = p;
    }
    if let Some(p) = env_path("SANCTUARY_DOC_DIR") {
        paths.doc_dir = p;
    }

    paths
}

/// 获取全局缓存的运行期路径配置。
pub fn app_paths() -> &'static AppPaths {
    APP_PATHS.get_or_init(compute_app_paths)
}

/// 配置文件目录（`setting.json`、`gui_setting.json` 等）。
pub fn config_dir() -> PathBuf {
    app_paths().config_dir.clone()
}

/// 持久化数据目录（`zone_source/`、`owner_source/`、`user_source/`、`styles/`）。
pub fn data_dir() -> PathBuf {
    app_paths().data_dir.clone()
}

/// SQLite 数据库目录（`sanctuary.db`、`zone_content.db`）。
pub fn db_dir() -> PathBuf {
    app_paths().db_dir.clone()
}

/// 运行日志目录。
pub fn log_dir() -> PathBuf {
    app_paths().log_dir.clone()
}

/// 使用说明与基础协议文档目录。
pub fn doc_dir() -> PathBuf {
    app_paths().doc_dir.clone()
}

/// 首次安装向导完成标记文件路径（位于配置目录下）。
pub fn setup_done_marker_path() -> PathBuf {
    config_dir().join(".setup_done")
}

/// 确保核心目录均已创建。
pub fn ensure_runtime_dirs() -> Result<(), String> {
    let p = app_paths();
    for dir in [&p.config_dir, &p.data_dir, &p.db_dir, &p.log_dir] {
        std::fs::create_dir_all(dir).map_err(|e| format!("创建运行目录 {:?} 失败: {}", dir, e))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_cargo_dev_binaries() {
        assert!(is_cargo_dev_binary(Path::new(
            "/repo/target/debug/sanctuary-core"
        )));
        assert!(is_cargo_dev_binary(Path::new(
            "/repo/target/x86_64-unknown-linux-gnu/release/sanctuary-core"
        )));
        assert!(!is_cargo_dev_binary(Path::new(
            "/opt/Sanctuary/bin/sanctuary-core"
        )));
        assert!(!is_cargo_dev_binary(Path::new(
            "/Applications/Sanctuary Core.app/Contents/MacOS/sanctuary-core"
        )));
    }

    #[test]
    fn resolves_install_doc_dir_from_bin() {
        let doc = resolve_install_doc_dir(Some(Path::new("/opt/Sanctuary/bin/sanctuary-core")));
        assert_eq!(doc, Some(PathBuf::from("/opt/Sanctuary/doc")));
    }

    #[test]
    fn standard_paths_are_non_empty() {
        let p = platform_standard_paths(Some(Path::new("/opt/Sanctuary/bin/sanctuary-core")));
        assert!(!p.portable);
        assert!(!p.config_dir.as_os_str().is_empty());
        assert!(!p.data_dir.as_os_str().is_empty());
        assert!(!p.db_dir.as_os_str().is_empty());
        assert!(!p.log_dir.as_os_str().is_empty());
        assert!(!p.doc_dir.as_os_str().is_empty());
    }
}
