//! # 无头命令行与 Daemon/CLI 分离模块（`cli`）
//!
//! 提供跨平台无图形环境自动检测、后台常驻 Daemon 控制通道（回环 TCP + 随机令牌）
//! 以及中英文自适应交互式命令行操作界面：
//! - `--daemon`：后台独立运行 Web/直播/同步服务与控制端；
//! - `-nogui` / `--nogui` / 无图形环境自动进入：通过交互式 CLI 管理后台 Daemon、查看日志、
//!   切换中英文语言、编辑配置，以及在终端输出 QQ 空间登录黑白块二维码并将原始 PNG 保存至 `/temp`。

use crate::config::{self, UiLang};
use crate::logger;
use crate::paths;
use crate::qzone_sync;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

/// 探测当前进程是否处于可用的图形桌面环境。
///
/// 在无显示服务的 Linux/BSD 终端、纯 SSH 会话或 Windows 服务会话中返回 `false`，
/// 此时程序将自动进入纯命令行无头模式。
pub fn has_gui_environment() -> bool {
    if std::env::var("SANCTUARY_NOGUI")
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(false)
    {
        return false;
    }

    #[cfg(target_os = "windows")]
    {
        if let Ok(sess) = std::env::var("SESSIONNAME") {
            if sess.trim().eq_ignore_ascii_case("services") {
                return false;
            }
        }
        if std::env::var_os("SSH_CONNECTION").is_some() || std::env::var_os("SSH_TTY").is_some() {
            return false;
        }
        true
    }

    #[cfg(target_os = "macos")]
    {
        let is_ssh =
            std::env::var_os("SSH_CONNECTION").is_some() || std::env::var_os("SSH_TTY").is_some();
        if is_ssh && std::env::var_os("SECURITYSESSIONID").is_none() {
            return false;
        }
        true
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let has_display = std::env::var("DISPLAY")
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false);
        let has_wayland = std::env::var("WAYLAND_DISPLAY")
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false);
        has_display || has_wayland
    }
}

/// 持久化于配置目录的后台 Daemon 控制句柄信息。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonState {
    pub pid: u32,
    pub control_port: u16,
    pub token: String,
    pub server_host: String,
    pub server_port: u16,
    pub started_at: i64,
}

pub fn daemon_state_path() -> PathBuf {
    paths::config_dir().join("daemon_state.json")
}

pub fn remove_daemon_state_file() {
    let p = daemon_state_path();
    if let Ok(raw) = std::fs::read_to_string(&p) {
        if let Ok(st) = serde_json::from_str::<DaemonState>(&raw) {
            if st.pid != std::process::id() {
                return;
            }
        }
    }
    let _ = std::fs::remove_file(&p);
}

fn read_daemon_state() -> Option<DaemonState> {
    let raw = std::fs::read_to_string(daemon_state_path()).ok()?;
    serde_json::from_str(&raw).ok()
}

/// 在后台 Daemon 进程内启动本地回环 TCP JSON-Line 控制服务，用于接收 CLI 指令。
pub async fn start_daemon_control_server(shutdown_tx: oneshot::Sender<()>) -> Result<u16, String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("绑定 Daemon 控制端口失败: {}", e))?;
    let control_port = listener
        .local_addr()
        .map_err(|e| format!("读取 Daemon 控制端口失败: {}", e))?
        .port();
    let token = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let started_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let state = DaemonState {
        pid: std::process::id(),
        control_port,
        token: token.clone(),
        server_host: config::server_host(),
        server_port: config::server_port(),
        started_at,
    };

    let state_path = daemon_state_path();
    if let Some(parent) = state_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp_path = state_path.with_extension("json.tmp");
    let json_text =
        serde_json::to_string_pretty(&state).map_err(|e| format!("序列化 daemon_state: {}", e))?;
    std::fs::write(&tmp_path, format!("{}\n", json_text))
        .map_err(|e| format!("写入 daemon_state.tmp 失败: {}", e))?;
    std::fs::rename(&tmp_path, &state_path)
        .map_err(|e| format!("替换 daemon_state.json 失败: {}", e))?;

    let shutdown_slot = Arc::new(Mutex::new(Some(shutdown_tx)));
    let started_at_copy = started_at;

    tokio::spawn(async move {
        loop {
            let Ok((stream, _peer)) = listener.accept().await else {
                break;
            };
            let tok = token.clone();
            let sd = shutdown_slot.clone();
            tokio::spawn(async move {
                handle_control_conn(stream, tok, started_at_copy, sd).await;
            });
        }
    });

    logger::tagged_info(
        "Daemon",
        format!(
            "后台 Daemon 控制服务已就绪 (PID={}, control=127.0.0.1:{})",
            std::process::id(),
            control_port
        ),
    );
    Ok(control_port)
}

async fn handle_control_conn(
    stream: tokio::net::TcpStream,
    expected_token: String,
    started_at: i64,
    shutdown_slot: Arc<Mutex<Option<oneshot::Sender<()>>>>,
) {
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = tokio::io::BufReader::new(read_half);
    let mut line = String::new();
    let read_res = tokio::time::timeout(Duration::from_secs(10), reader.read_line(&mut line)).await;
    let Ok(Ok(n)) = read_res else {
        return;
    };
    if n == 0 {
        return;
    }

    let req: Value = match serde_json::from_str(line.trim()) {
        Ok(v) => v,
        Err(e) => {
            let resp = json!({ "ok": false, "error": format!("invalid json: {}", e) });
            let _ = write_half.write_all(format!("{}\n", resp).as_bytes()).await;
            return;
        }
    };

    let req_token = req.get("token").and_then(|v| v.as_str()).unwrap_or("");
    if req_token != expected_token {
        let resp = json!({ "ok": false, "error": "unauthorized" });
        let _ = write_half.write_all(format!("{}\n", resp).as_bytes()).await;
        return;
    }

    let cmd = req.get("cmd").and_then(|v| v.as_str()).unwrap_or("");
    let resp = match cmd {
        "ping" => json!({
            "ok": true,
            "pid": std::process::id(),
            "started_at": started_at,
        }),
        "status" => {
            let snap = qzone_sync::chromium_status_snapshot();
            json!({
                "ok": true,
                "pid": std::process::id(),
                "server_host": config::server_host(),
                "server_port": config::server_port(),
                "started_at": started_at,
                "rescan_running": crate::sync::is_global_rescan_running(),
                "language": config::setting_language_raw(),
                "log_dir": logger::log_dir().display().to_string(),
                "config_path": config::setting_json_path().display().to_string(),
                "chromium": {
                    "running": snap.running,
                    "port": snap.port,
                    "needs_login": snap.needs_login,
                    "sync_running": snap.sync_running,
                    "manual": snap.manual,
                    "status": snap.status,
                    "url": snap.url,
                }
            })
        }
        "logs" => {
            let limit = req
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(40)
                .clamp(1, 500) as usize;
            let lines: Vec<String> = logger::recent(limit)
                .into_iter()
                .map(|e| format!("[{}] {}", e.level, e.formatted_line()))
                .collect();
            json!({ "ok": true, "lines": lines })
        }
        "rescan" => match crate::sync::trigger_global_rescan_background() {
            Ok(()) => json!({ "ok": true }),
            Err(e) => json!({ "ok": false, "error": e }),
        },
        "qzone_login_start" => {
            let snap = qzone_sync::chromium_status_snapshot();
            if snap.running {
                json!({
                    "ok": true,
                    "port": snap.port,
                    "already_running": true,
                    "status": snap.status,
                })
            } else {
                let target_url = {
                    let base = config::qzone_base_url();
                    let base = if base.is_empty() {
                        "https://user.qzone.qq.com".to_string()
                    } else {
                        base
                    };
                    let qq = config::qq_number();
                    if qq.is_empty() {
                        base
                    } else {
                        format!("{}/{}", base.trim_end_matches('/'), qq)
                    }
                };
                match qzone_sync::start_manual_chromium(Some(target_url)).await {
                    Ok(port) => {
                        tokio::time::sleep(Duration::from_millis(2200)).await;
                        json!({
                            "ok": true,
                            "port": port,
                            "already_running": false,
                        })
                    }
                    Err(e) => json!({ "ok": false, "error": e }),
                }
            }
        }
        "qzone_qr_capture" => {
            let logged_in = qzone_sync::chromium_is_qzone_logged_in().await;
            if logged_in {
                json!({ "ok": true, "logged_in": true })
            } else {
                match qzone_sync::chromium_capture_qzone_qr_png().await {
                    Ok(png) => {
                        let save_res = qzone_sync::save_qzone_qr_png(&png);
                        let ascii_res = qzone_sync::render_qr_png_to_terminal(&png);
                        match (save_res, ascii_res) {
                            (Ok((dir, full)), Ok(ascii_qr)) => json!({
                                "ok": true,
                                "logged_in": false,
                                "ascii_qr": ascii_qr,
                                "dir": dir.display().to_string(),
                                "file_path": full.display().to_string(),
                            }),
                            (Err(e), _) => json!({ "ok": false, "error": e }),
                            (_, Err(e)) => json!({ "ok": false, "error": e }),
                        }
                    }
                    Err(e) => json!({ "ok": false, "error": e }),
                }
            }
        }
        "qzone_stop" => {
            let stopped = qzone_sync::stop_manual_chromium();
            json!({ "ok": true, "stopped": stopped })
        }
        "shutdown" => {
            let reply = json!({ "ok": true });
            let _ = write_half
                .write_all(format!("{}\n", reply).as_bytes())
                .await;
            let _ = write_half.flush().await;
            if let Ok(mut guard) = shutdown_slot.lock() {
                if let Some(tx) = guard.take() {
                    let _ = tx.send(());
                }
            }
            return;
        }
        _ => json!({ "ok": false, "error": format!("unknown command: {}", cmd) }),
    };

    let _ = write_half.write_all(format!("{}\n", resp).as_bytes()).await;
    let _ = write_half.flush().await;
}

fn rpc_call(
    state: &DaemonState,
    cmd: &str,
    extra: Value,
    timeout_secs: u64,
) -> Result<Value, String> {
    let addr = SocketAddr::from(([127, 0, 0, 1], state.control_port));
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3))
        .map_err(|e| format!("无法连接 Daemon 控制端口 {}: {}", state.control_port, e))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(timeout_secs)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let mut payload = match extra {
        Value::Object(m) => m,
        _ => serde_json::Map::new(),
    };
    payload.insert("token".to_string(), Value::String(state.token.clone()));
    payload.insert("cmd".to_string(), Value::String(cmd.to_string()));
    let line = format!("{}\n", Value::Object(payload));
    stream
        .write_all(line.as_bytes())
        .map_err(|e| format!("发送控制指令失败: {}", e))?;
    let _ = stream.flush();

    let mut reader = BufReader::new(stream);
    let mut resp_line = String::new();
    reader
        .read_line(&mut resp_line)
        .map_err(|e| format!("读取 Daemon 响应失败: {}", e))?;
    let val: Value = serde_json::from_str(resp_line.trim())
        .map_err(|e| format!("解析 Daemon 响应失败: {}", e))?;
    if val.get("ok").and_then(|v| v.as_bool()) == Some(true) {
        Ok(val)
    } else {
        Err(val
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("Daemon returned error")
            .to_string())
    }
}

fn active_daemon() -> Option<DaemonState> {
    let st = read_daemon_state()?;
    if rpc_call(&st, "ping", json!({}), 2).is_ok() {
        Some(st)
    } else {
        None
    }
}

/// 以独立后台进程启动 `--daemon` 并等待其控制通道就绪。
pub fn spawn_daemon_process() -> Result<DaemonState, String> {
    if let Some(st) = active_daemon() {
        return Ok(st);
    }

    let exe = std::env::current_exe().map_err(|e| format!("无法定位当前程序路径: {}", e))?;
    let mut cmd = Command::new(&exe);
    cmd.arg("--daemon")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    }

    cmd.spawn()
        .map_err(|e| format!("启动后台 Daemon 进程失败: {}", e))?;

    let deadline = Instant::now() + Duration::from_secs(12);
    while Instant::now() < deadline {
        if let Some(st) = active_daemon() {
            return Ok(st);
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Err("等待后台 Daemon 启动超时（12 秒），请检查日志目录定位原因".to_string())
}

fn stop_daemon_process(lang: UiLang) -> Result<(), String> {
    let Some(st) = active_daemon() else {
        println!(
            "{}",
            lang.tr(
                "后台 Daemon 当前未运行。",
                "Background daemon is not running."
            )
        );
        return Ok(());
    };
    let _ = rpc_call(&st, "shutdown", json!({}), 5);
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        if active_daemon().is_none() {
            println!(
                "{}",
                lang.tr(
                    "后台 Daemon 已安全停止。",
                    "Background daemon stopped cleanly."
                )
            );
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Err(lang
        .tr(
            "等待 Daemon 退出超时，请手动检查进程。",
            "Timed out waiting for daemon to exit.",
        )
        .to_string())
}

fn prompt_line(prompt: &str) -> Result<String, String> {
    print!("{}", prompt);
    let _ = std::io::stdout().flush();
    let mut buf = String::new();
    let n = std::io::stdin()
        .read_line(&mut buf)
        .map_err(|e| format!("读取终端输入失败: {}", e))?;
    if n == 0 {
        return Err("EOF".to_string());
    }
    Ok(buf.trim().to_string())
}

fn print_status(lang: UiLang) {
    match active_daemon() {
        Some(st) => match rpc_call(&st, "status", json!({}), 5) {
            Ok(info) => {
                let host = info
                    .get("server_host")
                    .and_then(|v| v.as_str())
                    .unwrap_or("0.0.0.0");
                let port = info
                    .get("server_port")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(30087);
                let rescan = info
                    .get("rescan_running")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let chr = info.get("chromium");
                let chr_running = chr
                    .and_then(|c| c.get("running"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let chr_needs_login = chr
                    .and_then(|c| c.get("needs_login"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let chr_status = chr
                    .and_then(|c| c.get("status"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("-");

                println!();
                println!(
                    "=== {} ===",
                    lang.tr("Sanctuary Core 服务状态", "Sanctuary Core Service Status")
                );
                println!(
                    "  Daemon:    {} (PID {}, control 127.0.0.1:{})",
                    lang.tr("运行中", "Running"),
                    st.pid,
                    st.control_port
                );
                println!("  HTTP/Web:  http://{}:{}", host, port);
                println!(
                    "  Language:  {} ({})",
                    config::setting_language_raw(),
                    if lang.is_zh() { "中文" } else { "English" }
                );
                println!(
                    "  Rescan:    {}",
                    if rescan {
                        lang.tr("进行中", "Running")
                    } else {
                        lang.tr("空闲", "Idle")
                    }
                );
                println!(
                    "  Chromium:  {} | {}",
                    if chr_running {
                        lang.tr("运行中", "Running")
                    } else {
                        lang.tr("未运行", "Stopped")
                    },
                    chr_status
                );
                if chr_needs_login {
                    println!(
                        "  [!] {}",
                        lang.tr(
                            "检测到 QQ 空间需要登录验证，请选择菜单 [5] 获取终端二维码扫码登录。",
                            "QZone login verification required! Choose option [5] to display the QR code."
                        )
                    );
                }
                println!("  Config:    {}", config::setting_json_path().display());
                println!("  Logs:      {}", logger::log_dir().display());
            }
            Err(e) => println!(
                "{}: {}",
                lang.tr("获取状态失败", "Failed to query status"),
                e
            ),
        },
        None => {
            println!(
                "\n  Daemon: {}",
                lang.tr(
                    "未运行（可选择 [2] 启动）",
                    "Not running (choose [2] to start)"
                )
            );
        }
    }
}

fn handle_qzone_qr_login(lang: UiLang) {
    let st = match active_daemon() {
        Some(s) => s,
        None => match spawn_daemon_process() {
            Ok(s) => s,
            Err(e) => {
                println!(
                    "{}: {}",
                    lang.tr("无法启动 Daemon", "Failed to start daemon"),
                    e
                );
                return;
            }
        },
    };

    println!(
        "\n{}",
        lang.tr(
            "正在启动无头 Chromium 并加载 QQ 空间登录页，请稍候...",
            "Starting headless Chromium and loading QZone login page..."
        )
    );
    if let Err(e) = rpc_call(&st, "qzone_login_start", json!({}), 30) {
        println!(
            "{}: {}",
            lang.tr("启动无头浏览器失败", "Failed to start headless browser"),
            e
        );
        return;
    }

    loop {
        match rpc_call(&st, "qzone_qr_capture", json!({}), 30) {
            Ok(resp) => {
                if resp.get("logged_in").and_then(|v| v.as_bool()) == Some(true) {
                    println!(
                        "\n[OK] {}",
                        lang.tr(
                            "QQ 空间已登录！Cookie 已保存，后台同步将自动继续。",
                            "QZone is logged in! Session cookies are saved for background sync."
                        )
                    );
                    break;
                }
                let ascii_qr = resp.get("ascii_qr").and_then(|v| v.as_str()).unwrap_or("");
                let dir = resp.get("dir").and_then(|v| v.as_str()).unwrap_or("/temp");
                let file_path = resp.get("file_path").and_then(|v| v.as_str()).unwrap_or("");

                println!();
                println!(
                    "=== {} ===",
                    lang.tr("QQ 空间扫码登录二维码", "QZone Login QR Code")
                );
                print!("{}", ascii_qr);
                println!(
                    "{}: {}",
                    lang.tr("二维码图片目录", "QR Code Directory"),
                    dir
                );
                println!(
                    "{}: {}",
                    lang.tr("二维码 PNG 文件", "QR Code PNG File"),
                    file_path
                );
                println!(
                    "{}",
                    lang.tr(
                        "请使用手机 QQ 扫描上方二维码（或打开上方 PNG 文件扫码）。",
                        "Scan the QR code above with mobile QQ (or open the saved PNG file)."
                    )
                );
            }
            Err(e) => {
                println!(
                    "{}: {}",
                    lang.tr("获取二维码失败", "Failed to capture QR code"),
                    e
                );
            }
        }

        let prompt = lang.tr(
            "[回车] 刷新二维码/检查登录状态 | [q] 返回主菜单: ",
            "[Enter] Refresh QR / Check login status | [q] Back to menu: ",
        );
        match prompt_line(prompt) {
            Ok(ans) if ans.eq_ignore_ascii_case("q") => break,
            Ok(_) => continue,
            Err(_) => break,
        }
    }
}

fn handle_settings_menu() {
    loop {
        let lang = config::effective_ui_lang();
        let raw_lang = config::setting_language_raw();
        let setting = config::load_app_setting_fresh();
        println!();
        println!("=== {} ===", lang.tr("设置 (Settings)", "Settings"));
        println!(
            "  [1] {} (current: {} -> {})",
            lang.tr("切换显示语言 (language)", "Change Language (language)"),
            raw_lang,
            if lang.is_zh() { "中文" } else { "English" }
        );
        println!(
            "  [2] {} (current: {})",
            lang.tr(
                "修改服务端口 (server_port)",
                "Change Server Port (server_port)"
            ),
            setting.server_port
        );
        println!(
            "  [3] {} (current: {})",
            lang.tr(
                "修改博主用户名 (owner_username)",
                "Change Owner Username (owner_username)"
            ),
            setting.owner_username
        );
        println!(
            "  [4] {} (current: {})",
            lang.tr(
                "查看 setting.json 路径与摘要",
                "Show setting.json path & summary"
            ),
            config::setting_json_path().display()
        );
        println!("  [0] {}", lang.tr("返回主菜单", "Back to Main Menu"));

        let choice = match prompt_line(lang.tr("请选择操作 [0-4]: ", "Select option [0-4]: "))
        {
            Ok(v) => v,
            Err(_) => break,
        };
        match choice.as_str() {
            "1" => {
                println!(
                    "  [1] auto ({})\n  [2] zh (中文)\n  [3] en (English)",
                    lang.tr("跟随系统首选语言", "Follow OS language")
                );
                if let Ok(sel) =
                    prompt_line(lang.tr("请选择语言 [1-3]: ", "Select language [1-3]: "))
                {
                    let target = match sel.as_str() {
                        "1" | "auto" => Some("auto"),
                        "2" | "zh" => Some("zh"),
                        "3" | "en" => Some("en"),
                        _ => None,
                    };
                    if let Some(code) = target {
                        match config::set_setting_language(code) {
                            Ok(saved) => {
                                let new_lang = config::effective_ui_lang();
                                println!(
                                    "[OK] {}: {}",
                                    new_lang.tr("语言已更新为", "Language updated to"),
                                    saved
                                );
                            }
                            Err(e) => println!("[ERR] {}", e),
                        }
                    }
                }
            }
            "2" => {
                if let Ok(val) = prompt_line(lang.tr(
                    "请输入新端口 (1-65535，留空取消): ",
                    "Enter new port (1-65535, blank to cancel): ",
                )) {
                    if !val.is_empty() {
                        match val.parse::<u16>() {
                            Ok(p) if p > 0 => {
                                if let Err(e) = update_setting_json_key("server_port", json!(p)) {
                                    println!("[ERR] {}", e);
                                } else {
                                    println!(
                                        "[OK] {}",
                                        lang.tr(
                                            "端口已保存，请重启后台 Daemon 生效。",
                                            "Port saved. Restart the daemon to take effect."
                                        )
                                    );
                                }
                            }
                            _ => println!(
                                "[ERR] {}",
                                lang.tr("端口必须是 1..=65535 的整数。", "Port must be 1..=65535.")
                            ),
                        }
                    }
                }
            }
            "3" => {
                if let Ok(val) = prompt_line(lang.tr(
                    "请输入新博主用户名 (留空取消): ",
                    "Enter new owner_username (blank to cancel): ",
                )) {
                    if !val.is_empty() && !val.chars().any(char::is_whitespace) {
                        if let Err(e) = update_setting_json_key("owner_username", json!(val)) {
                            println!("[ERR] {}", e);
                        } else {
                            println!(
                                "[OK] {}",
                                lang.tr(
                                    "博主用户名已保存，请重启后台 Daemon 生效。",
                                    "Owner username saved. Restart the daemon to take effect."
                                )
                            );
                        }
                    }
                }
            }
            "4" => {
                println!(
                    "  Path:           {}",
                    config::setting_json_path().display()
                );
                println!("  language:       {}", setting.language);
                println!("  server_host:    {}", setting.server_host);
                println!("  server_port:    {}", setting.server_port);
                println!("  owner_username: {}", setting.owner_username);
                println!("  style_pack:     {}", setting.style_pack);
                println!("  enable_music:   {}", setting.enable_music);
                println!("  enable_sync:    {}", setting.enable_sync);
                println!("  enable_x_login: {}", setting.enable_x_login);
                println!("  qq_number:      {}", setting.qq_number);
            }
            "0" | "q" | "Q" => break,
            _ => {}
        }
    }
}

fn update_setting_json_key(key: &str, value: Value) -> Result<(), String> {
    config::ensure_default_config_files();
    let path = config::setting_json_path();
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|_| config::DEFAULT_SETTING_JSON.to_string());
    let mut root: serde_json::Map<String, Value> = serde_json::from_str(&text)
        .unwrap_or_else(|_| serde_json::from_str(config::DEFAULT_SETTING_JSON).unwrap_or_default());
    root.insert(key.to_string(), value);
    let pretty = serde_json::to_string_pretty(&Value::Object(root))
        .map_err(|e| format!("序列化 setting.json 失败: {}", e))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, format!("{}\n", pretty))
        .map_err(|e| format!("写入临时配置失败: {}", e))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("替换 setting.json 失败: {}", e))?;
    Ok(())
}

/// 启动交互式纯命令行控制面板（自动连接或拉起独立的后台 `--daemon` 进程）。
pub fn run_cli_shell() -> Result<(), String> {
    let init_lang = config::effective_ui_lang();
    println!(
        "\n==================================================\n  Sanctuary Core v{} ({})\n==================================================",
        env!("CARGO_PKG_VERSION"),
        init_lang.tr(
            "纯命令行模式 · Daemon/CLI 分离",
            "CLI Mode · Detached Daemon"
        )
    );

    match active_daemon() {
        Some(st) => {
            println!(
                "[OK] {} (PID {}, http://{}:{})",
                init_lang.tr(
                    "已连接到运行中的后台 Daemon",
                    "Connected to running background daemon"
                ),
                st.pid,
                st.server_host,
                st.server_port
            );
        }
        None => {
            println!(
                "{}",
                init_lang.tr(
                    "未检测到运行中的后台 Daemon，正在自动后台启动...",
                    "No running daemon detected; starting background daemon..."
                )
            );
            match spawn_daemon_process() {
                Ok(st) => {
                    println!(
                        "[OK] {} (PID {}, http://{}:{})",
                        init_lang.tr("后台 Daemon 已启动", "Background daemon started"),
                        st.pid,
                        st.server_host,
                        st.server_port
                    );
                }
                Err(e) => {
                    eprintln!("[WARN] {}", e);
                }
            }
        }
    }

    loop {
        let lang = config::effective_ui_lang();
        let daemon_badge = match active_daemon() {
            Some(st) => format!(
                "{} (PID {}, :{})",
                lang.tr("运行中", "Running"),
                st.pid,
                st.server_port
            ),
            None => lang.tr("未运行", "Stopped").to_string(),
        };

        println!();
        println!("--- Sanctuary Core CLI [Daemon: {}] ---", daemon_badge);
        println!("  [1] {}", lang.tr("查看服务状态", "View Service Status"));
        println!(
            "  [2] {}",
            lang.tr("启动 / 重启后台 Daemon", "Start / Restart Daemon")
        );
        println!("  [3] {}", lang.tr("停止后台 Daemon", "Stop Daemon"));
        println!("  [4] {}", lang.tr("查看最近运行日志", "View Recent Logs"));
        println!(
            "  [5] {}",
            lang.tr(
                "QQ 空间扫码登录（终端输出二维码 + 保存 PNG 至 /temp）",
                "QZone QR Code Login (Terminal QR + Save PNG to /temp)"
            )
        );
        println!(
            "  [6] {}",
            lang.tr("触发全局重扫动态", "Trigger Global Rescan")
        );
        println!(
            "  [7] {}",
            lang.tr(
                "设置（切换中英文语言 / 编辑配置）",
                "Settings (Change Language / Edit Config)"
            )
        );
        println!(
            "  [8] {}",
            lang.tr("运行命令行初始化配置向导", "Run CLI Setup Wizard")
        );
        println!(
            "  [0] {}",
            lang.tr(
                "退出命令行（后台 Daemon 继续运行）",
                "Exit CLI (Daemon keeps running)"
            )
        );

        let choice = match prompt_line(lang.tr("请输入选项编号 [0-8]: ", "Enter choice [0-8]: "))
        {
            Ok(v) => v,
            Err(_) => break,
        };

        match choice.as_str() {
            "1" => print_status(lang),
            "2" => {
                if active_daemon().is_some() {
                    let _ = stop_daemon_process(lang);
                }
                match spawn_daemon_process() {
                    Ok(st) => println!(
                        "[OK] {} (PID {}, http://{}:{})",
                        lang.tr("后台 Daemon 已启动", "Background daemon started"),
                        st.pid,
                        st.server_host,
                        st.server_port
                    ),
                    Err(e) => println!("[ERR] {}", e),
                }
            }
            "3" => {
                if let Err(e) = stop_daemon_process(lang) {
                    println!("[ERR] {}", e);
                }
            }
            "4" => match active_daemon() {
                Some(st) => match rpc_call(&st, "logs", json!({ "limit": 50 }), 5) {
                    Ok(resp) => {
                        println!(
                            "\n=== {} ===",
                            lang.tr("最近 50 条运行日志", "Recent 50 Log Lines")
                        );
                        if let Some(arr) = resp.get("lines").and_then(|v| v.as_array()) {
                            for item in arr {
                                if let Some(s) = item.as_str() {
                                    println!("{}", s);
                                }
                            }
                        }
                    }
                    Err(e) => println!("[ERR] {}", e),
                },
                None => println!(
                    "{}",
                    lang.tr("后台 Daemon 未运行，请先启动。", "Daemon is not running.")
                ),
            },
            "5" => handle_qzone_qr_login(lang),
            "6" => match active_daemon() {
                Some(st) => match rpc_call(&st, "rescan", json!({}), 10) {
                    Ok(_) => println!(
                        "[OK] {}",
                        lang.tr(
                            "已在后台触发全局动态重扫，可通过 [4] 查看进度日志。",
                            "Global rescan triggered in background. Use [4] to view logs."
                        )
                    ),
                    Err(e) => println!("[ERR] {}", e),
                },
                None => println!(
                    "{}",
                    lang.tr("后台 Daemon 未运行，请先启动。", "Daemon is not running.")
                ),
            },
            "7" => handle_settings_menu(),
            "8" => match crate::setup_wizard::run_setup_wizard_cli() {
                Ok(_) => println!(
                    "[OK] {}",
                    lang.tr(
                        "初始化配置已更新，如需立即生效请选择 [2] 重启后台 Daemon。",
                        "Configuration updated. Choose [2] to restart the daemon if needed."
                    )
                ),
                Err(e) => println!("[ERR] {}", e),
            },
            "0" | "q" | "Q" | "exit" => {
                println!(
                    "{}",
                    lang.tr(
                        "已退出命令行界面（若后台 Daemon 正在运行，将继续在后台提供服务）。",
                        "Exited CLI (background daemon continues running if started)."
                    )
                );
                break;
            }
            _ => {
                println!(
                    "{}",
                    lang.tr(
                        "无效选项，请输入 0-8。",
                        "Invalid choice, please enter 0-8."
                    )
                );
            }
        }
    }

    Ok(())
}
