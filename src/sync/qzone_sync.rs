//! # QQ 空间内容同步模块（可选）
//!
//! 通过无头 Chromium CDP 与 QQ 空间接口按增量策略同步说说、日志与相册媒体到本地目录，
//! 并支持调用 `ffmpeg` 将 HLS 视频流无损封装为本地 MP4。未配置 QQ 凭据时自动静默跳过。

macro_rules! println {
    ($($arg:tt)*) => { $crate::logger::info(format!($($arg)*)) };
}
macro_rules! eprintln {
    ($($arg:tt)*) => { $crate::logger::error(format!($($arg)*)) };
}

use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use axum::{Json, extract::State, http::StatusCode, response::IntoResponse};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use serde_json::{Value, json};
use sqlx::SqlitePool;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::AppState;
use crate::config;
use crate::content_db;

/// QQ 空间子页面编号常量：1=空间动态，2=日志，4=相册
pub const QZONE_TAB_DIARY: &str = "2";
pub const QZONE_TAB_ALBUM: &str = "4";
pub const QZONE_TAB_MOMENT: &str = "1";

static QZONE_SYNC_RUNNING: AtomicBool = AtomicBool::new(false);

fn chromium_base_dir() -> PathBuf {
    config::app_base_dir().join(".chromium")
}

fn chromium_profile_dir() -> PathBuf {
    chromium_base_dir().join("profile")
}

fn find_file_recursive(dir: &Path, targets: &[&str], max_depth: usize) -> Option<PathBuf> {
    if max_depth == 0 || !dir.is_dir() {
        return None;
    }
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if path.is_file() && targets.iter().any(|t| t.eq_ignore_ascii_case(name)) {
            return Some(path);
        }
        if path.is_dir() {
            if let Some(found) = find_file_recursive(&path, targets, max_depth - 1) {
                return Some(found);
            }
        }
    }
    None
}

fn find_existing_chromium() -> Option<PathBuf> {
    let configured = config::qzone_chromium_path();
    if !configured.is_empty() {
        let p = PathBuf::from(&configured);
        if p.exists() {
            return Some(p);
        }
    }
    let local_dir = chromium_base_dir();
    if local_dir.is_dir() {
        if let Some(found) = find_file_recursive(
            &local_dir,
            &["Google Chrome for Testing", "Chromium", "chrome", "chrome.exe", "msedge.exe"],
            7,
        ) {
            let s = found.to_string_lossy();
            if !s.contains("/profile/") && !s.contains("\\profile\\") {
                return Some(found);
            }
        }
    }

    // Windows 常见安装路径 + 环境变量探测
    #[cfg(target_os = "windows")]
    {
        let mut win_candidates: Vec<PathBuf> = Vec::new();
        for env_key in ["ProgramFiles", "ProgramFiles(x86)", "LocalAppData"] {
            if let Ok(base) = std::env::var(env_key) {
                let b = PathBuf::from(base);
                win_candidates.push(b.join(r"Google\Chrome\Application\chrome.exe"));
                win_candidates.push(b.join(r"Microsoft\Edge\Application\msedge.exe"));
                win_candidates.push(b.join(r"Chromium\Application\chrome.exe"));
                win_candidates.push(b.join(r"BraveSoftware\Brave-Browser\Application\brave.exe"));
            }
        }
        for fixed in [
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
        ] {
            win_candidates.push(PathBuf::from(fixed));
        }
        for p in win_candidates {
            if p.exists() {
                return Some(p);
            }
        }
        for bin in ["chrome.exe", "msedge.exe", "chromium.exe"] {
            if let Ok(out) = crate::core::new_background_command("where").arg(bin).output() {
                if out.status.success() {
                    if let Some(line) = String::from_utf8_lossy(&out.stdout).lines().next() {
                        let p = PathBuf::from(line.trim());
                        if p.exists() {
                            return Some(p);
                        }
                    }
                }
            }
        }
    }

    let candidates = [
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Chromium.app/Contents/MacOS/Chromium",
        "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
        "/usr/bin/google-chrome",
        "/usr/bin/chromium",
        "/usr/bin/chromium-browser",
    ];
    for c in candidates {
        let p = PathBuf::from(c);
        if p.exists() {
            return Some(p);
        }
    }
    None
}

fn ensure_chromium() -> Result<PathBuf, String> {
    find_existing_chromium().ok_or_else(|| {
        "未检测到 Chrome/Chromium，请安装或设置 setting.json 中的 qzone_chromium_path".to_string()
    })
}

fn find_free_port() -> Result<u16, String> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    Ok(listener.local_addr().map_err(|e| e.to_string())?.port())
}

use std::sync::{Mutex, OnceLock};
use std::sync::atomic::AtomicU16;

struct ChromiumRuntime {
    active_port: AtomicU16,
    needs_login: AtomicBool,
    manual_guard: Mutex<Option<BrowserGuard>>,
    active_pids: Mutex<Vec<u32>>,
    status: Mutex<String>,
    last_url: Mutex<String>,
}

static CHROMIUM_STATE: OnceLock<ChromiumRuntime> = OnceLock::new();

fn chromium_state() -> &'static ChromiumRuntime {
    CHROMIUM_STATE.get_or_init(|| ChromiumRuntime {
        active_port: AtomicU16::new(0),
        needs_login: AtomicBool::new(false),
        manual_guard: Mutex::new(None),
        active_pids: Mutex::new(Vec::new()),
        status: Mutex::new("未运行".to_string()),
        last_url: Mutex::new(String::new()),
    })
}

pub fn set_chromium_status(status: impl Into<String>) {
    if let Ok(mut s) = chromium_state().status.lock() {
        *s = status.into();
    }
}

pub fn set_chromium_url(url: impl Into<String>) {
    if let Ok(mut u) = chromium_state().last_url.lock() {
        *u = url.into();
    }
}

pub fn get_active_cdp_port() -> u16 {
    chromium_state().active_port.load(Ordering::Relaxed)
}

pub fn is_sync_running() -> bool {
    QZONE_SYNC_RUNNING.load(Ordering::Relaxed)
}

pub fn chromium_status_json() -> Value {
    let st = chromium_state();
    let port = st.active_port.load(Ordering::Relaxed);
    let status = st.status.lock().map(|s| s.clone()).unwrap_or_default();
    let url = st.last_url.lock().map(|s| s.clone()).unwrap_or_default();
    let manual = st.manual_guard.lock().map(|g| g.is_some()).unwrap_or(false);
    json!({
        "running": port != 0,
        "port": port,
        "needs_login": st.needs_login.load(Ordering::Relaxed),
        "sync_running": is_sync_running(),
        "manual": manual,
        "status": status,
        "url": url,
    })
}

pub async fn get_cdp_ws_url_once(port: u16) -> Result<String, String> {
    let url = format!("http://127.0.0.1:{}/json/list", port);
    let out = tokio::task::spawn_blocking(move || {
        crate::core::new_background_command("curl").args(["-fsS", "--max-time", "2", &url]).output()
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err("调试端口不可用".to_string());
    }
    let list: Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    list.as_array()
        .and_then(|arr| arr.iter().find(|t| t.get("type").and_then(|v| v.as_str()) == Some("page")))
        .and_then(|t| t.get("webSocketDebuggerUrl").and_then(|v| v.as_str()))
        .map(String::from)
        .ok_or_else(|| "未找到可用页面".to_string())
}

pub async fn start_manual_chromium(target_url: Option<String>) -> Result<u16, String> {
    let existing_port = get_active_cdp_port();
    if existing_port != 0 {
        if let Some(u) = target_url {
            if !u.trim().is_empty() {
                if let Ok(ws) = get_cdp_ws_url_once(existing_port).await {
                    if let Ok(mut cdp) = CdpClient::connect(existing_port, &ws).await {
                        let _ = cdp.call("Page.navigate", json!({ "url": u.trim() })).await;
                        set_chromium_url(u.trim());
                    }
                }
            }
        }
        return Ok(existing_port);
    }
    let exe = tokio::task::spawn_blocking(ensure_chromium).await.map_err(|e| e.to_string())??;
    let mut guard = launch_chromium(&exe, true)?;
    let port = guard.port;
    let ws = wait_for_cdp_ws_url(&mut guard).await?;
    let mut cdp = CdpClient::connect(port, &ws).await?;
    let _ = cdp.call("Page.enable", json!({})).await;
    let default_url = {
        let cfg = config::qzone_base_url();
        if cfg.is_empty() { "https://user.qzone.qq.com".to_string() } else { cfg }
    };
    let go = target_url.filter(|s| !s.trim().is_empty()).unwrap_or(default_url);
    let _ = cdp.call("Page.navigate", json!({ "url": go })).await;
    set_chromium_url(go);
    set_chromium_status("无头运行中（手动交互）");
    if let Ok(mut mg) = chromium_state().manual_guard.lock() {
        *mg = Some(guard);
    }
    crate::logger::info(format!("[Chromium] 已在后台无头模式启动 (CDP 端口: {})", port));
    Ok(port)
}

pub fn stop_manual_chromium() -> bool {
    let guard = chromium_state().manual_guard.lock().ok().and_then(|mut g| g.take());
    if guard.is_some() {
        drop(guard);
        crate::logger::info("[Chromium] 已关闭手动启动的后台浏览器");
        true
    } else {
        false
    }
}

/// 后台无头 Chromium 当前状态快照（供原生 GUI「浏览器」面板直接读取）。
#[derive(Debug, Clone, Default)]
pub struct ChromiumStatusSnapshot {
    pub running: bool,
    pub port: u16,
    pub needs_login: bool,
    pub sync_running: bool,
    pub manual: bool,
    pub status: String,
    pub url: String,
}

/// 读取当前后台 Chromium 运行状态快照。
pub fn chromium_status_snapshot() -> ChromiumStatusSnapshot {
    let st = chromium_state();
    let port = st.active_port.load(Ordering::Relaxed);
    let status = st.status.lock().map(|s| s.clone()).unwrap_or_default();
    let url = st.last_url.lock().map(|s| s.clone()).unwrap_or_default();
    let manual = st.manual_guard.lock().map(|g| g.is_some()).unwrap_or(false);
    ChromiumStatusSnapshot {
        running: port != 0,
        port,
        needs_login: st.needs_login.load(Ordering::Relaxed),
        sync_running: is_sync_running(),
        manual,
        status,
        url,
    }
}

async fn connect_active_cdp() -> Result<CdpClient, String> {
    let port = get_active_cdp_port();
    if port == 0 {
        return Err("后台 Chromium 未运行".to_string());
    }
    let ws = get_cdp_ws_url_once(port).await?;
    CdpClient::connect(port, &ws).await
}

/// 抓取当前后台 Chromium 页面 JPEG 截图字节流。
pub async fn chromium_capture_jpeg() -> Result<Vec<u8>, String> {
    let mut cdp = connect_active_cdp().await?;
    let res = cdp
        .call(
            "Page.captureScreenshot",
            json!({
                "format": "jpeg",
                "quality": 75
            }),
        )
        .await?;
    let b64 = res
        .get("data")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "CDP 截图响应缺少 data 字段".to_string())?;
    BASE64
        .decode(b64)
        .map_err(|e| format!("解码截图数据失败: {}", e))
}

/// 检查当前后台 Chromium 是否已获得 QQ 空间登录态 Cookie（`p_skey` / `skey`）。
pub async fn chromium_is_qzone_logged_in() -> bool {
    let Ok(mut cdp) = connect_active_cdp().await else {
        return false;
    };
    let base_url = {
        let u = config::qzone_base_url();
        if u.is_empty() {
            "https://user.qzone.qq.com".to_string()
        } else {
            u
        }
    };
    cdp.has_login_cookies(&base_url).await
}

fn find_qzone_login_frame_id(node: &Value) -> Option<String> {
    if let Some(children) = node.get("childFrames").and_then(|v| v.as_array()) {
        for child in children {
            if let Some(frame) = child.get("frame") {
                let url = frame.get("url").and_then(|v| v.as_str()).unwrap_or("");
                let name = frame.get("name").and_then(|v| v.as_str()).unwrap_or("");
                if url.contains("ptlogin2") || url.contains("xlogin") || name == "login_frame" {
                    if let Some(id) = frame.get("id").and_then(|v| v.as_str()) {
                        if !id.is_empty() {
                            return Some(id.to_string());
                        }
                    }
                }
            }
            if let Some(found) = find_qzone_login_frame_id(child) {
                return Some(found);
            }
        }
    }
    None
}

async fn eval_js_in_context(cdp: &mut CdpClient, context_id: i64, expression: &str) -> Result<Value, String> {
    let res = cdp
        .call(
            "Runtime.evaluate",
            json!({
                "contextId": context_id,
                "expression": expression,
                "awaitPromise": true,
                "returnByValue": true
            }),
        )
        .await?;
    if let Some(exc) = res.get("exceptionDetails") {
        return Err(format!("脚本异常: {}", exc));
    }
    Ok(res.pointer("/result/value").cloned().unwrap_or(Value::Null))
}

/// 抓取当前后台 Chromium 中 QQ 空间登录二维码的原始 PNG 字节流。
///
/// 通过 CDP `Page.getFrameTree` + `Page.createIsolatedWorld` 穿透跨域 `#login_frame`
/// (`xui.ptlogin2.qq.com`)，精确读取 `#qrlogin_img` / `ptqrshow` 在视口中的坐标与尺寸并裁剪截图；
/// 若页面未包含登录框或元素尚未就绪，则回退到顶层文档定位或整页 PNG 截图。
pub async fn chromium_capture_qzone_qr_png() -> Result<Vec<u8>, String> {
    let mut cdp = connect_active_cdp().await?;
    let _ = cdp.call("Page.enable", json!({})).await;

    const SWITCH_QR_IN_DOC_JS: &str = r#"(() => {
        const sw = document.querySelector('#switcher_qlogin');
        if (sw && sw.offsetParent !== null) {
            sw.click();
            return true;
        }
        return false;
    })()"#;

    const FIND_QR_RECT_IN_DOC_JS: &str = r#"(() => {
        const sels = ['#qrlogin_img', 'img[src*="ptqrshow"]', '.qr_img', '#qlogin_show img', 'canvas'];
        for (const sel of sels) {
            const el = document.querySelector(sel);
            if (!el) continue;
            if (el.tagName === 'IMG' && (!el.complete || el.naturalWidth < 60)) continue;
            const r = el.getBoundingClientRect();
            if (r.width >= 60 && r.height >= 60) {
                return { x: r.left, y: r.top, w: r.width, h: r.height };
            }
        }
        return null;
    })()"#;

    // 1. 优先查找跨域登录 iframe（#login_frame -> xui.ptlogin2.qq.com），最多等待 ~6s
    let mut login_frame_id: Option<String> = None;
    for _ in 0..12 {
        if let Ok(tree) = cdp.call("Page.getFrameTree", json!({})).await {
            if let Some(ft) = tree.get("frameTree") {
                if let Some(fid) = find_qzone_login_frame_id(ft) {
                    login_frame_id = Some(fid);
                    break;
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }

    let mut clip: Option<Value> = None;

    if let Some(frame_id) = login_frame_id {
        if let Ok(world) = cdp
            .call(
                "Page.createIsolatedWorld",
                json!({
                    "frameId": frame_id,
                    "worldName": "sanctuary_qr_locator"
                }),
            )
            .await
        {
            if let Some(ctx_id) = world.get("executionContextId").and_then(|v| v.as_i64()) {
                // 若当前停留在账号密码登录标签，切回扫码登录
                if let Ok(Value::Bool(true)) =
                    eval_js_in_context(&mut cdp, ctx_id, SWITCH_QR_IN_DOC_JS).await
                {
                    tokio::time::sleep(Duration::from_millis(700)).await;
                }

                // 轮询等待二维码图片加载完成并读取其在 iframe 内的相对坐标
                let mut inner_rect: Option<(f64, f64, f64, f64)> = None;
                for _ in 0..10 {
                    if let Ok(v) =
                        eval_js_in_context(&mut cdp, ctx_id, FIND_QR_RECT_IN_DOC_JS).await
                    {
                        if let (Some(x), Some(y), Some(w), Some(h)) = (
                            v.get("x").and_then(|n| n.as_f64()),
                            v.get("y").and_then(|n| n.as_f64()),
                            v.get("w").and_then(|n| n.as_f64()),
                            v.get("h").and_then(|n| n.as_f64()),
                        ) {
                            if w >= 60.0 && h >= 60.0 {
                                inner_rect = Some((x, y, w, h));
                                break;
                            }
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }

                if let Some((ix, iy, iw, ih)) = inner_rect {
                    // 获取顶层文档中登录 iframe 的绝对页面偏移量
                    let frame_offset_js = r#"(() => {
                        const f = document.querySelector('#login_frame, iframe[name="login_frame"], iframe[src*="ptlogin2"]');
                        if (!f) return { fx: 0, fy: 0 };
                        const r = f.getBoundingClientRect();
                        return { fx: r.left + window.scrollX, fy: r.top + window.scrollY };
                    })()"#;
                    let (fx, fy) = cdp
                        .eval_js(frame_offset_js)
                        .await
                        .ok()
                        .and_then(|v| {
                            Some((
                                v.get("fx")?.as_f64()?,
                                v.get("fy")?.as_f64()?,
                            ))
                        })
                        .unwrap_or((0.0, 0.0));
                    clip = Some(json!({
                        "x": (fx + ix - 6.0).max(0.0),
                        "y": (fy + iy - 6.0).max(0.0),
                        "width": iw + 12.0,
                        "height": ih + 12.0,
                        "scale": 1.0
                    }));
                }
            }
        }
    }

    // 2. 回退：若未命中跨域 iframe，尝试在顶层文档中直接定位二维码
    if clip.is_none() {
        if let Ok(Value::Bool(true)) = cdp.eval_js(SWITCH_QR_IN_DOC_JS).await {
            tokio::time::sleep(Duration::from_millis(700)).await;
        }
        let top_rect_js = r#"(() => {
            const sels = ['#qrlogin_img', 'img[src*="ptqrshow"]', '.qr_img', '#qlogin_show img', 'canvas'];
            for (const sel of sels) {
                const el = document.querySelector(sel);
                if (!el) continue;
                if (el.tagName === 'IMG' && (!el.complete || el.naturalWidth < 60)) continue;
                const r = el.getBoundingClientRect();
                if (r.width >= 60 && r.height >= 60) {
                    return { x: r.left + window.scrollX, y: r.top + window.scrollY, w: r.width, h: r.height };
                }
            }
            return null;
        })()"#;
        clip = cdp.eval_js(top_rect_js).await.ok().and_then(|v| {
            let x = v.get("x")?.as_f64()?;
            let y = v.get("y")?.as_f64()?;
            let w = v.get("w")?.as_f64()?;
            let h = v.get("h")?.as_f64()?;
            if w >= 60.0 && h >= 60.0 {
                Some(json!({
                    "x": (x - 6.0).max(0.0),
                    "y": (y - 6.0).max(0.0),
                    "width": w + 12.0,
                    "height": h + 12.0,
                    "scale": 1.0
                }))
            } else {
                None
            }
        });
    }

    let params = match clip {
        Some(c) => json!({ "format": "png", "clip": c }),
        None => json!({ "format": "png" }),
    };

    let res = cdp.call("Page.captureScreenshot", params).await?;
    let b64 = res
        .get("data")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "CDP 二维码截图响应缺少 data 字段".to_string())?;
    BASE64
        .decode(b64)
        .map_err(|e| format!("解码二维码 PNG 失败: {}", e))
}

/// 将原始 QQ 空间二维码 PNG 优先保存至 `/temp` 目录；若无权限则自动回退到应用 `temp` 目录或系统临时目录。
///
/// 返回 `(保存目录, 完整 PNG 文件路径)`。
pub fn save_qzone_qr_png(png_bytes: &[u8]) -> Result<(PathBuf, PathBuf), String> {
    let filename = "sanctuary-qzone-qr.png";
    let candidates: Vec<PathBuf> = vec![
        PathBuf::from("/temp"),
        config::app_base_dir().join("temp"),
        std::env::temp_dir(),
    ];

    let mut last_err = String::new();
    for dir in candidates {
        if let Err(e) = std::fs::create_dir_all(&dir) {
            last_err = format!("{}: {}", dir.display(), e);
            continue;
        }
        let full = dir.join(filename);
        match std::fs::write(&full, png_bytes) {
            Ok(()) => return Ok((dir, full)),
            Err(e) => {
                last_err = format!("{}: {}", full.display(), e);
            }
        }
    }
    Err(format!("保存二维码 PNG 失败 ({})", last_err))
}

/// 将二维码 PNG 图像转换为高对比度终端黑白块字符串（带白色静区，兼容深色/浅色终端）。
pub fn render_qr_png_to_terminal(png_bytes: &[u8]) -> Result<String, String> {
    let img = image::load_from_memory(png_bytes)
        .map_err(|e| format!("解析二维码 PNG 失败: {}", e))?
        .to_luma8();
    let (w, h) = img.dimensions();
    if w < 16 || h < 16 {
        return Err("二维码图像尺寸过小".to_string());
    }

    // 1. 计算自适应二值化阈值
    let mut min_l = 255u8;
    let mut max_l = 0u8;
    for p in img.pixels() {
        let v = p[0];
        if v < min_l {
            min_l = v;
        }
        if v > max_l {
            max_l = v;
        }
    }
    let threshold = if max_l > min_l + 20 {
        ((min_l as u16 + max_l as u16) / 2) as u8
    } else {
        160u8
    };

    // 2. 自动裁切暗色像素外接框（去除周边白边）
    let mut x0 = w;
    let mut y0 = h;
    let mut x1 = 0u32;
    let mut y1 = 0u32;
    for y in 0..h {
        for x in 0..w {
            if img.get_pixel(x, y)[0] < threshold {
                if x < x0 {
                    x0 = x;
                }
                if y < y0 {
                    y0 = y;
                }
                if x > x1 {
                    x1 = x;
                }
                if y > y1 {
                    y1 = y;
                }
            }
        }
    }
    if x0 >= x1 || y0 >= y1 {
        return Err("未在截图中检测到二维码暗色模块".to_string());
    }
    let bw = x1 - x0 + 1;
    let bh = y1 - y0 + 1;

    // 3. 缩放到适合终端展示的模块网格（最大 41x41，保持比例）
    let target_w: usize = (bw as usize).clamp(25, 41);
    let target_h: usize = ((target_w as f64 * (bh as f64 / bw as f64)).round() as usize).clamp(25, 41);
    let quiet: usize = 2;
    let grid_w = target_w + quiet * 2;
    let grid_h = target_h + quiet * 2;

    let mut grid = vec![vec![false; grid_w]; grid_h]; // true = 黑色模块，false = 白色模块
    for gy in 0..target_h {
        let sy0 = y0 + ((gy as u64 * bh as u64) / target_h as u64) as u32;
        let sy1 = (y0 + (((gy + 1) as u64 * bh as u64) / target_h as u64) as u32)
            .max(sy0 + 1)
            .min(y1 + 1);
        for gx in 0..target_w {
            let sx0 = x0 + ((gx as u64 * bw as u64) / target_w as u64) as u32;
            let sx1 = (x0 + (((gx + 1) as u64 * bw as u64) / target_w as u64) as u32)
                .max(sx0 + 1)
                .min(x1 + 1);
            let mut sum: u64 = 0;
            let mut cnt: u64 = 0;
            for py in sy0..sy1 {
                for px in sx0..sx1 {
                    sum += img.get_pixel(px, py)[0] as u64;
                    cnt += 1;
                }
            }
            let avg = if cnt > 0 { (sum / cnt) as u8 } else { 255 };
            grid[gy + quiet][gx + quiet] = avg < threshold;
        }
    }

    // 4. 使用 Unicode 半块字符 + ANSI 白底黑字拼接，使每个像素在终端中呈正方形
    let mut out = String::with_capacity(grid_h * grid_w * 4);
    let mut row = 0usize;
    while row < grid_h {
        out.push_str("\x1b[47;30m");
        for col in 0..grid_w {
            let top = grid[row][col];
            let bot = if row + 1 < grid_h {
                grid[row + 1][col]
            } else {
                false
            };
            let ch = match (top, bot) {
                (true, true) => '█',
                (true, false) => '▀',
                (false, true) => '▄',
                (false, false) => ' ',
            };
            out.push(ch);
        }
        out.push_str("\x1b[0m\n");
        row += 2;
    }
    Ok(out)
}

/// 控制后台 Chromium 跳转至指定 URL。
pub async fn chromium_navigate(url: &str) -> Result<(), String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err("URL 不能为空".to_string());
    }
    let target = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("https://{}", trimmed)
    };
    let mut cdp = connect_active_cdp().await?;
    cdp.call("Page.navigate", json!({ "url": target })).await?;
    set_chromium_url(target);
    Ok(())
}

/// 刷新后台 Chromium 当前页面。
pub async fn chromium_reload() -> Result<(), String> {
    let mut cdp = connect_active_cdp().await?;
    cdp.call("Page.reload", json!({ "ignoreCache": false })).await?;
    Ok(())
}

/// 向后台 Chromium 指定视口坐标发送鼠标左键点击。
pub async fn chromium_click(x: f64, y: f64) -> Result<(), String> {
    let mut cdp = connect_active_cdp().await?;
    cdp.call(
        "Input.dispatchMouseEvent",
        json!({ "type": "mouseMoved", "x": x, "y": y }),
    )
    .await?;
    cdp.call(
        "Input.dispatchMouseEvent",
        json!({
            "type": "mousePressed",
            "x": x,
            "y": y,
            "button": "left",
            "clickCount": 1
        }),
    )
    .await?;
    cdp.call(
        "Input.dispatchMouseEvent",
        json!({
            "type": "mouseReleased",
            "x": x,
            "y": y,
            "button": "left",
            "clickCount": 1
        }),
    )
    .await?;
    Ok(())
}

/// 向后台 Chromium 指定视口坐标发送滚轮滚动事件。
pub async fn chromium_scroll(x: f64, y: f64, delta_y: f64) -> Result<(), String> {
    let mut cdp = connect_active_cdp().await?;
    cdp.call(
        "Input.dispatchMouseEvent",
        json!({
            "type": "mouseWheel",
            "x": x,
            "y": y,
            "deltaX": 0.0,
            "deltaY": delta_y
        }),
    )
    .await?;
    Ok(())
}

/// 向后台 Chromium 当前焦点输入框插入文本。
pub async fn chromium_insert_text(text: &str) -> Result<(), String> {
    if text.is_empty() {
        return Ok(());
    }
    let mut cdp = connect_active_cdp().await?;
    cdp.call("Input.insertText", json!({ "text": text })).await?;
    Ok(())
}

/// 向后台 Chromium 发送功能按键（Enter / Backspace / Tab / Escape）。
pub async fn chromium_press_key(key: &str) -> Result<(), String> {
    let (key_name, code, vk) = match key {
        "Enter" => ("Enter", "Enter", 13),
        "Backspace" => ("Backspace", "Backspace", 8),
        "Tab" => ("Tab", "Tab", 9),
        "Escape" => ("Escape", "Escape", 27),
        _ => return Ok(()),
    };
    let mut cdp = connect_active_cdp().await?;
    cdp.call(
        "Input.dispatchKeyEvent",
        json!({
            "type": "rawKeyDown",
            "key": key_name,
            "code": code,
            "windowsVirtualKeyCode": vk,
            "nativeVirtualKeyCode": vk
        }),
    )
    .await?;
    cdp.call(
        "Input.dispatchKeyEvent",
        json!({
            "type": "keyUp",
            "key": key_name,
            "code": code,
            "windowsVirtualKeyCode": vk,
            "nativeVirtualKeyCode": vk
        }),
    )
    .await?;
    Ok(())
}

#[cfg(target_os = "windows")]
mod windows_job {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;
    use std::sync::OnceLock;

    type Handle = *mut c_void;

    #[repr(C)]
    #[derive(Default)]
    struct IoCounters {
        read_operation_count: u64,
        write_operation_count: u64,
        other_operation_count: u64,
        read_transfer_count: u64,
        write_transfer_count: u64,
        other_transfer_count: u64,
    }

    #[repr(C)]
    #[derive(Default)]
    struct JobObjectBasicLimitInformation {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct JobObjectExtendedLimitInformation {
        basic_limit_information: JobObjectBasicLimitInformation,
        io_info: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateJobObjectW(lp_job_attributes: *mut c_void, lp_name: *const u16) -> Handle;
        fn SetInformationJobObject(
            h_job: Handle,
            job_object_information_class: u32,
            lp_job_object_information: *const c_void,
            cb_job_object_information_length: u32,
        ) -> i32;
        fn AssignProcessToJobObject(h_job: Handle, h_process: Handle) -> i32;
    }

    struct GlobalJob(usize);

    static CHROMIUM_JOB: OnceLock<Option<GlobalJob>> = OnceLock::new();

    fn get_or_init_job() -> Option<Handle> {
        let job = CHROMIUM_JOB.get_or_init(|| {
            const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION: u32 = 9;
            const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;
            unsafe {
                let h = CreateJobObjectW(std::ptr::null_mut(), std::ptr::null());
                if h.is_null() {
                    return None;
                }
                let mut info = JobObjectExtendedLimitInformation::default();
                info.basic_limit_information.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let ok = SetInformationJobObject(
                    h,
                    JOB_OBJECT_EXTENDED_LIMIT_INFORMATION,
                    (&info as *const JobObjectExtendedLimitInformation).cast(),
                    std::mem::size_of::<JobObjectExtendedLimitInformation>() as u32,
                );
                if ok == 0 {
                    None
                } else {
                    Some(GlobalJob(h as usize))
                }
            }
        });
        job.as_ref().map(|g| g.0 as Handle)
    }

    /// 将 Chromium 进程绑定至带 `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` 的 Win32 Job Object，
    /// 即使主进程崩溃、被任务管理器强杀或断电退出，Windows 内核也会自动清理整棵 Chromium 进程树。
    pub fn assign_child(child: &Child) {
        if let Some(job) = get_or_init_job() {
            let proc_handle = child.as_raw_handle() as Handle;
            unsafe {
                let _ = AssignProcessToJobObject(job, proc_handle);
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod windows_job {
    use std::process::Child;
    pub fn assign_child(_child: &Child) {}
}

fn register_chromium_pid(pid: u32) {
    if let Ok(mut pids) = chromium_state().active_pids.lock() {
        if !pids.contains(&pid) {
            pids.push(pid);
        }
    }
}

fn unregister_chromium_pid(pid: u32) {
    if let Ok(mut pids) = chromium_state().active_pids.lock() {
        pids.retain(|&p| p != pid);
    }
}

/// 先温和关闭（让 Chromium 落盘 Cookie 与 Profile），超时后强制结束整棵进程树。
fn terminate_pid_safely(pid: u32) {
    #[cfg(target_os = "windows")]
    {
        let pid_str = pid.to_string();
        // 先尝试优雅关闭进程树，允许 Chrome 刷写 Profile
        let _ = crate::core::new_background_command("taskkill")
            .args(["/T", "/PID", &pid_str])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        std::thread::sleep(Duration::from_millis(220));
        // 兜底强制终止残留子进程树
        let _ = crate::core::new_background_command("taskkill")
            .args(["/F", "/T", "/PID", &pid_str])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let pid_str = pid.to_string();
        let _ = crate::core::new_background_command("kill")
            .args(["-TERM", &pid_str])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        for _ in 0..8 {
            let alive = crate::core::new_background_command("kill")
                .args(["-0", &pid_str])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if !alive {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = crate::core::new_background_command("kill")
            .args(["-KILL", &pid_str])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

fn remove_chromium_lockfiles(profile_dir: &Path) {
    for lock_name in ["SingletonLock", "SingletonSocket", "SingletonCookie", "lockfile"] {
        let _ = std::fs::remove_file(profile_dir.join(lock_name));
    }
}

/// 清理仍占用本站专属 `.chromium/profile` 的孤儿 Chromium 进程（绝不影响用户自己的日常浏览器）。
pub fn cleanup_orphan_chromium_for_profile() {
    let profile_dir = chromium_profile_dir();
    let profile_str = profile_dir.to_string_lossy().to_string();
    if profile_str.trim().is_empty() {
        return;
    }
    #[cfg(target_os = "windows")]
    {
        let escaped = profile_str.replace('\'', "''");
        let ps_cmd = format!(
            "Get-CimInstance Win32_Process | Where-Object {{ $_.CommandLine -like '*{}*' -and ($_.Name -match 'chrome|chromium|msedge') }} | ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }}",
            escaped
        );
        let _ = crate::core::new_background_command("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &ps_cmd])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = crate::core::new_background_command("pkill")
            .args(["-TERM", "-f", &profile_str])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        std::thread::sleep(Duration::from_millis(120));
        let _ = crate::core::new_background_command("pkill")
            .args(["-KILL", "-f", &profile_str])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    remove_chromium_lockfiles(&profile_dir);
}

/// 安全关闭所有由 Sanctuary Core 启动或挂起的后台 Chromium 进程（适用于任何退出路径：
/// 窗口关闭、Ctrl+C、SIGTERM、Panic 异常或服务退出）。
pub fn shutdown_all_chromium() {
    // 1. 先释放手动启动的 BrowserGuard
    let manual = chromium_state()
        .manual_guard
        .lock()
        .ok()
        .and_then(|mut g| g.take());
    drop(manual);

    // 2. 终止所有仍在追踪中的 Chromium PID（含后台同步任务持有的实例）
    let remaining_pids: Vec<u32> = chromium_state()
        .active_pids
        .lock()
        .ok()
        .map(|mut v| std::mem::take(&mut *v))
        .unwrap_or_default();
    let had_any = !remaining_pids.is_empty();
    for pid in remaining_pids {
        terminate_pid_safely(pid);
    }

    // 3. 按专属 profile 路径兜底清扫可能脱离父树的残留子进程与锁文件
    let st = chromium_state();
    let was_running = st.active_port.swap(0, Ordering::Relaxed) != 0;
    st.needs_login.store(false, Ordering::Relaxed);
    set_chromium_status("未运行");
    set_chromium_url("");

    if had_any || was_running {
        cleanup_orphan_chromium_for_profile();
        crate::logger::info("[Chromium] 已安全关闭所有后台 Chromium 进程并清理锁文件");
    } else {
        remove_chromium_lockfiles(&chromium_profile_dir());
    }
}

struct BrowserGuard {
    child: Child,
    port: u16,
}

impl Drop for BrowserGuard {
    fn drop(&mut self) {
        let pid = self.child.id();
        unregister_chromium_pid(pid);
        terminate_pid_safely(pid);
        let _ = self.child.kill();
        let _ = self.child.wait();
        remove_chromium_lockfiles(&chromium_profile_dir());
        let st = chromium_state();
        if st.active_port.load(Ordering::Relaxed) == self.port {
            st.active_port.store(0, Ordering::Relaxed);
            st.needs_login.store(false, Ordering::Relaxed);
            set_chromium_status("未运行");
            set_chromium_url("");
        }
    }
}

fn launch_chromium(exe: &Path, _headless: bool) -> Result<BrowserGuard, String> {
    // 始终使用 --headless=new 在后台运行，通过后台 GUI 内置视图展示和交互，不再单独弹出窗口
    let port = find_free_port()?;
    let profile_dir = chromium_profile_dir();
    std::fs::create_dir_all(&profile_dir).map_err(|e| e.to_string())?;
    // 启动前先清理上次异常退出可能残留的同 profile 孤儿进程与锁文件，彻底避免 exit code 21
    cleanup_orphan_chromium_for_profile();
    let mut cmd = crate::core::new_background_command(exe);
    cmd.arg(format!("--remote-debugging-port={}", port))
        .arg(format!("--user-data-dir={}", profile_dir.to_string_lossy()))
        .arg("--remote-allow-origins=*")
        .arg("--disable-dev-shm-usage")
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--disable-popup-blocking")
        .arg("--disable-blink-features=AutomationControlled")
        .arg("--headless=new")
        .arg("--disable-gpu")
        .arg("--window-size=1280,860")
        .arg("about:blank")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let child = cmd.spawn().map_err(|e| format!("启动 Chromium 失败: {}", e))?;
    windows_job::assign_child(&child);
    register_chromium_pid(child.id());
    let st = chromium_state();
    st.active_port.store(port, Ordering::Relaxed);
    st.needs_login.store(false, Ordering::Relaxed);
    set_chromium_status("无头运行中");
    Ok(BrowserGuard { child, port })
}

pub(crate) struct CdpClient {
    stream: TcpStream,
    next_id: u64,
}

impl CdpClient {
    pub(crate) async fn connect(port: u16, ws_url: &str) -> Result<Self, String> {
        let path = ws_url
            .strip_prefix("ws://")
            .and_then(|s| s.find('/').map(|idx| &s[idx..]))
            .ok_or_else(|| format!("无效的 CDP WebSocket 地址: {}", ws_url))?;
        let mut stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .map_err(|e| e.to_string())?;
        let key = BASE64.encode(uuid::Uuid::new_v4().as_bytes());
        let req = format!(
            "GET {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {}\r\nSec-WebSocket-Version: 13\r\n\r\n",
            path, port, key
        );
        stream.write_all(req.as_bytes()).await.map_err(|e| e.to_string())?;
        let mut resp = Vec::new();
        let mut buf = [0u8; 512];
        loop {
            let n = stream.read(&mut buf).await.map_err(|e| e.to_string())?;
            if n == 0 {
                return Err("CDP 握手提前断开".to_string());
            }
            resp.extend_from_slice(&buf[..n]);
            if resp.windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
        Ok(Self { stream, next_id: 1 })
    }

    async fn send_frame(&mut self, payload: &[u8]) -> Result<(), String> {
        let mut frame = Vec::with_capacity(payload.len() + 14);
        frame.push(0x81);
        let len = payload.len();
        if len < 126 {
            frame.push(0x80 | (len as u8));
        } else if len <= 65535 {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(len as u64).to_be_bytes());
        }
        let mask_uuid = uuid::Uuid::new_v4();
        let mask = &mask_uuid.as_bytes()[..4];
        frame.extend_from_slice(mask);
        for (i, &b) in payload.iter().enumerate() {
            frame.push(b ^ mask[i % 4]);
        }
        self.stream.write_all(&frame).await.map_err(|e| e.to_string())
    }

    async fn read_message(&mut self) -> Result<Option<String>, String> {
        let mut assembled = Vec::new();
        loop {
            let mut h2 = [0u8; 2];
            self.stream.read_exact(&mut h2).await.map_err(|e| e.to_string())?;
            let fin = (h2[0] & 0x80) != 0;
            let opcode = h2[0] & 0x0F;
            let masked = (h2[1] & 0x80) != 0;
            let mut payload_len = (h2[1] & 0x7F) as u64;
            if payload_len == 126 {
                let mut ext = [0u8; 2];
                self.stream.read_exact(&mut ext).await.map_err(|e| e.to_string())?;
                payload_len = u16::from_be_bytes(ext) as u64;
            } else if payload_len == 127 {
                let mut ext = [0u8; 8];
                self.stream.read_exact(&mut ext).await.map_err(|e| e.to_string())?;
                payload_len = u64::from_be_bytes(ext);
            }
            let mut mask = [0u8; 4];
            if masked {
                self.stream.read_exact(&mut mask).await.map_err(|e| e.to_string())?;
            }
            let mut payload = vec![0u8; payload_len as usize];
            if payload_len > 0 {
                self.stream.read_exact(&mut payload).await.map_err(|e| e.to_string())?;
            }
            if masked {
                for (i, b) in payload.iter_mut().enumerate() {
                    *b ^= mask[i % 4];
                }
            }
            match opcode {
                0x08 => return Ok(None),
                0x09 => {
                    let mut pong = vec![0x8A, 0x80, 0, 0, 0, 0];
                    if payload.len() < 126 {
                        pong[1] = 0x80 | (payload.len() as u8);
                        for (i, b) in payload.iter().enumerate() {
                            pong.push(*b ^ pong[2 + (i % 4)]);
                        }
                    }
                    let _ = self.stream.write_all(&pong).await;
                }
                0x0A => {}
                0x01 | 0x00 => {
                    assembled.extend_from_slice(&payload);
                    if fin {
                        return Ok(Some(String::from_utf8_lossy(&assembled).to_string()));
                    }
                }
                _ => {}
            }
        }
    }

    pub(crate) async fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let raw = serde_json::to_vec(&json!({ "id": id, "method": method, "params": params }))
            .map_err(|e| e.to_string())?;
        self.send_frame(&raw).await?;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(45);
        loop {
            let resp_opt = tokio::time::timeout_at(deadline, self.read_message())
                .await
                .map_err(|_| format!("CDP 指令 {} 超时", method))??;
            let Some(text) = resp_opt else {
                return Err("CDP 连接已关闭".to_string());
            };
            let Ok(val) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            if val.get("id").and_then(|v| v.as_u64()) == Some(id) {
                if let Some(err) = val.get("error") {
                    return Err(format!("CDP 错误: {}", err));
                }
                return Ok(val.get("result").cloned().unwrap_or(Value::Null));
            }
        }
    }

    async fn eval_js(&mut self, expression: &str) -> Result<Value, String> {
        let res = self
            .call(
                "Runtime.evaluate",
                json!({ "expression": expression, "awaitPromise": true, "returnByValue": true }),
            )
            .await?;
        if let Some(exc) = res.get("exceptionDetails") {
            return Err(format!("脚本异常: {}", exc));
        }
        Ok(res.pointer("/result/value").cloned().unwrap_or(Value::Null))
    }

    async fn has_login_cookies(&mut self, base_url: &str) -> bool {
        let Ok(res) = self
            .call("Network.getCookies", json!({ "urls": [format!("{}/", base_url.trim_end_matches('/'))] }))
            .await
        else {
            return false;
        };
        res.get("cookies")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter().any(|c| {
                    let n = c.get("name").and_then(|v| v.as_str()).unwrap_or("");
                    let v = c.get("value").and_then(|v| v.as_str()).unwrap_or("");
                    (n == "p_skey" || n == "skey") && !v.trim().is_empty()
                })
            })
            .unwrap_or(false)
    }

    async fn get_cookie_header(&mut self, base_url: &str) -> String {
        let Ok(res) = self
            .call(
                "Network.getCookies",
                json!({ "urls": [format!("{}/", base_url.trim_end_matches('/'))] }),
            )
            .await
        else {
            return String::new();
        };
        res.get("cookies")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|c| {
                        let n = c.get("name").and_then(|v| v.as_str())?;
                        let v = c.get("value").and_then(|v| v.as_str())?;
                        if n.is_empty() || v.is_empty() {
                            None
                        } else {
                            Some(format!("{}={}", n, v))
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("; ")
            })
            .unwrap_or_default()
    }

    async fn wait_for_js_truthy(&mut self, check_js: &str, timeout_secs: u64) -> bool {
        let deadline = Instant::now() + Duration::from_secs(timeout_secs);
        while Instant::now() < deadline {
            if let Ok(Value::Bool(true)) = self.eval_js(check_js).await {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        false
    }

    async fn navigate(&mut self, url: &str) -> Result<(), String> {
        let _ = self.call("Page.navigate", json!({ "url": url })).await?;
        tokio::time::sleep(Duration::from_secs(3)).await;
        Ok(())
    }

    /// 通过 CDP Input.dispatchMouseEvent 发送真实可信鼠标点击（自动累加 iframe 偏移坐标，等同 Playwright/Selenium）
    async fn trusted_click_at(&mut self, x: f64, y: f64) -> Result<(), String> {
        let _ = self
            .call(
                "Input.dispatchMouseEvent",
                json!({ "type": "mouseMoved", "x": x, "y": y }),
            )
            .await;
        let _ = self
            .call(
                "Input.dispatchMouseEvent",
                json!({ "type": "mousePressed", "x": x, "y": y, "button": "left", "clickCount": 1 }),
            )
            .await;
        let _ = self
            .call(
                "Input.dispatchMouseEvent",
                json!({ "type": "mouseReleased", "x": x, "y": y, "button": "left", "clickCount": 1 }),
            )
            .await;
        Ok(())
    }

    async fn click_from_point_js(&mut self, point_js: &str) -> bool {
        let Ok(val) = self.eval_js(point_js).await else {
            return false;
        };
        let (Some(x), Some(y)) = (
            val.get("x").and_then(|v| v.as_f64()),
            val.get("y").and_then(|v| v.as_f64()),
        ) else {
            return false;
        };
        if !x.is_finite() || !y.is_finite() || x <= 0.0 || y <= 0.0 {
            return false;
        }
        self.trusted_click_at(x, y).await.is_ok()
    }
}

async fn fetch_cdp_json_list(port: u16) -> Option<Vec<u8>> {
    let mut stream = tokio::time::timeout(
        Duration::from_secs(2),
        TcpStream::connect(("127.0.0.1", port)),
    )
    .await
    .ok()?
    .ok()?;
    let req = format!(
        "GET /json/list HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
        port
    );
    stream.write_all(req.as_bytes()).await.ok()?;
    let mut resp = Vec::with_capacity(4096);
    let mut buf = [0u8; 4096];
    let mut header_end: Option<usize> = None;
    let mut content_len: Option<usize> = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    loop {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            break;
        }
        let n = match tokio::time::timeout(deadline - now, stream.read(&mut buf)).await {
            Ok(Ok(0)) => break,
            Ok(Ok(n)) => n,
            _ => break,
        };
        resp.extend_from_slice(&buf[..n]);
        if header_end.is_none() {
            if let Some(pos) = resp.windows(4).position(|w| w == b"\r\n\r\n") {
                header_end = Some(pos);
                let head = String::from_utf8_lossy(&resp[..pos]);
                for line in head.lines() {
                    if let Some((k, v)) = line.split_once(':') {
                        if k.trim().eq_ignore_ascii_case("content-length") {
                            content_len = v.trim().parse::<usize>().ok();
                        }
                    }
                }
            }
        }
        if let (Some(he), Some(cl)) = (header_end, content_len) {
            if resp.len() >= he + 4 + cl {
                break;
            }
        } else if let Some(he) = header_end {
            let body = &resp[he + 4..];
            if !body.is_empty() && serde_json::from_slice::<Value>(body).is_ok() {
                break;
            }
        }
    }
    let he = header_end?;
    let head = &resp[..he];
    if !head.starts_with(b"HTTP/1.1 200") && !head.starts_with(b"HTTP/1.0 200") {
        return None;
    }
    let body_start = he + 4;
    let body_end = match content_len {
        Some(cl) if body_start + cl <= resp.len() => body_start + cl,
        _ => resp.len(),
    };
    Some(resp[body_start..body_end].to_vec())
}

async fn wait_for_cdp_ws_url(guard: &mut BrowserGuard) -> Result<String, String> {
    let port = guard.port;
    for _ in 0..80 {
        if let Ok(Some(status)) = guard.child.try_wait() {
            return Err(format!(
                "Chrome 启动后立即退出（状态: {}），请检查是否已有残留 Chrome 进程占用配置目录",
                status
            ));
        }
        if let Some(body) = fetch_cdp_json_list(port).await {
            if let Ok(list) = serde_json::from_slice::<Value>(&body) {
                if let Some(ws) = list
                    .as_array()
                    .and_then(|arr| {
                        arr.iter()
                            .find(|t| t.get("type").and_then(|v| v.as_str()) == Some("page"))
                    })
                    .and_then(|t| t.get("webSocketDebuggerUrl").and_then(|v| v.as_str()))
                {
                    return Ok(ws.to_string());
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    Err(format!(
        "等待 Chrome 调试端口 {} 超时（20s）",
        port
    ))
}

async fn try_autofill_login(cdp: &mut CdpClient, qq: &str, pwd: &str) -> String {
    let qq_json = serde_json::to_string(qq).unwrap_or_else(|_| "\"\"".into());
    let pwd_json = serde_json::to_string(pwd).unwrap_or_else(|_| "\"\"".into());
    let script = format!(
        r#"(() => {{
          const qq = {qq_json}, pwd = {pwd_json};
          const checkDoc = (doc) => {{
            if (!doc) return "none";
            if (doc.querySelector('#newVcodeArea, #tcaptcha_iframe, #cap_iframe, [id*="tcaptcha"]')) return "captcha";
            const sw = doc.querySelector('#switcher_plogin');
            if (sw && sw.offsetParent !== null) sw.click();
            const u = doc.querySelector('#u'), p = doc.querySelector('#p'), btn = doc.querySelector('#login_button');
            if (u && p && btn) {{
              for (const [el, val] of [[u, qq], [p, pwd]]) {{
                el.focus(); el.value = val;
                el.dispatchEvent(new Event('input', {{ bubbles: true }}));
                el.dispatchEvent(new Event('change', {{ bubbles: true }}));
              }}
              btn.click();
              return "submitted";
            }}
            return "none";
          }};
          const frame = document.querySelector('#login_frame, iframe[name="login_frame"]');
          if (frame) {{
            try {{
              const r = checkDoc(frame.contentDocument || frame.contentWindow?.document);
              if (r !== "none") return r;
            }} catch (_) {{ return "cross_origin_frame"; }}
          }}
          return checkDoc(document);
        }})()"#
    );
    cdp.eval_js(&script).await.ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_else(|| "none".into())
}

async fn ensure_logged_in_cdp(exe: &Path, base_url: &str, qq: &str, pwd: &str) -> Result<(BrowserGuard, CdpClient), String> {
    // 如果后台 GUI 手动启动了一个浏览器实例，先关闭它以释放同一个 profile 目录锁
    stop_manual_chromium();
    let home_url = format!("{}/{}", base_url, qq);
    set_chromium_status("无头启动中（正在检查登录状态）");
    set_chromium_url(&home_url);
    let mut guard = launch_chromium(exe, true)?;
    let ws = wait_for_cdp_ws_url(&mut guard).await?;
    let mut cdp = CdpClient::connect(guard.port, &ws).await?;
    let _ = cdp.call("Page.enable", json!({})).await;
    let _ = cdp.call("Network.enable", json!({})).await;
    cdp.navigate(&home_url).await?;
    if cdp.has_login_cookies(base_url).await {
        set_chromium_status("已登录，正在同步 QQ 空间");
        crate::logger::info("[QZone Sync] 检测到有效登录态，开始同步...");
        return Ok((guard, cdp));
    }
    let status = try_autofill_login(&mut cdp, qq, pwd).await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    if cdp.has_login_cookies(base_url).await {
        set_chromium_status("已登录，正在同步 QQ 空间");
        crate::logger::info("[QZone Sync] 自动登录成功，开始同步...");
        return Ok((guard, cdp));
    }

    // 不再弹出桌面窗口：直接保持无头浏览器运行，在后台 GUI「Chromium 浏览器」面板中内嵌展示并接收点击/输入
    chromium_state().needs_login.store(true, Ordering::Relaxed);
    set_chromium_status("等待手动登录验证（请在后台 Chromium 面板操作）");
    crate::logger::warn(format!(
        "[QZone Sync] 需要登录验证（状态: {}），请在后台 GUI「Chromium 浏览器」面板中完成扫码或验证...",
        status
    ));

    let deadline = Instant::now() + Duration::from_secs(300);
    while Instant::now() < deadline {
        if cdp.has_login_cookies(base_url).await {
            chromium_state().needs_login.store(false, Ordering::Relaxed);
            set_chromium_status("登录成功，正在同步 QQ 空间");
            crate::logger::info("[QZone Sync] 登录成功，开始同步公开说说/日志/相册...");
            tokio::time::sleep(Duration::from_secs(2)).await;
            return Ok((guard, cdp));
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    chromium_state().needs_login.store(false, Ordering::Relaxed);
    Err("等待 QQ 空间手动登录验证超时（5 分钟）".to_string())
}

pub fn qzone_tab_url(base_url: &str, qq: &str, tab: &str) -> String {
    format!("{}/{}/{}", base_url.trim_end_matches('/'), qq.trim(), tab)
}

const MEDIA_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

fn guess_media_ext(url: &str, is_video_hint: bool) -> &'static str {
    let lower = url.split('?').next().unwrap_or(url).to_lowercase();
    if lower.ends_with(".mp4") || lower.contains(".mp4/") {
        "mp4"
    } else if lower.ends_with(".mov") {
        "mov"
    } else if lower.ends_with(".m4v") {
        "m4v"
    } else if lower.ends_with(".webm") {
        "webm"
    } else if is_video_hint {
        "mp4"
    } else if lower.ends_with(".png") {
        "png"
    } else if lower.ends_with(".gif") {
        "gif"
    } else if lower.ends_with(".webp") {
        "webp"
    } else {
        "jpg"
    }
}

fn upgrade_qzone_img_url(url: &str) -> String {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut u = if trimmed.starts_with("//") {
        format!("https:{}", trimmed)
    } else {
        trimmed.to_string()
    };
    if is_probably_video_url(&u) {
        return u;
    }
    // 将 QQ 空间常见缩略图路径替换为原图/大图
    if u.contains("qpic.cn") || u.contains("photo.store.qq.com") {
        u = u
            .replace("&rf=viewer_311", "")
            .replace("&rf=viewer_4", "")
            .replace("rf=viewer_311&", "")
            .replace("rf=viewer_4&", "");
        if u.contains("/psbe?") || u.contains("/psb?") || u.contains("/m/") || u.contains("/c/") || u.contains("/s/") || u.contains("/r/") {
            u = u
                .replace("/m/", "/b/")
                .replace("/c/", "/b/")
                .replace("/s/", "/b/")
                .replace("/r/", "/b/");
        }
        // 移除强制缩略尺寸参数（如 &w=200&h=200）
        if let Some(qpos) = u.find('?') {
            let base = &u[..qpos];
            let query = &u[qpos + 1..];
            let kept: Vec<&str> = query
                .split('&')
                .filter(|kv| {
                    let lower = kv.to_lowercase();
                    !(lower.starts_with("w=") || lower.starts_with("h=") || lower.starts_with("t=5"))
                })
                .collect();
            u = if kept.is_empty() {
                base.to_string()
            } else {
                format!("{}?{}", base, kept.join("&"))
            };
        }
    }
    u
}

fn is_probably_video_url(url: &str) -> bool {
    let lower = url.to_lowercase();
    lower.contains(".mp4")
        || lower.contains(".m3u8")
        || lower.contains(".mov")
        || lower.contains(".webm")
        || lower.contains("video.qq.com")
        || lower.contains("ugcbsy.qq.com")
        || lower.contains("v.qq.com")
}

pub(crate) fn find_ffmpeg() -> Option<PathBuf> {
    let candidates = [
        "/opt/homebrew/bin/ffmpeg",
        "/usr/local/bin/ffmpeg",
        "/usr/bin/ffmpeg",
    ];
    for c in candidates {
        let p = PathBuf::from(c);
        if p.exists() {
            return Some(p);
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(out) = crate::core::new_background_command("where").arg("ffmpeg").output() {
            if out.status.success() {
                if let Some(line) = String::from_utf8_lossy(&out.stdout).lines().next() {
                    let p = PathBuf::from(line.trim());
                    if p.exists() {
                        return Some(p);
                    }
                }
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(out) = crate::core::new_background_command("which").arg("ffmpeg").output() {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    let p = PathBuf::from(s);
                    if p.exists() {
                        return Some(p);
                    }
                }
            }
        }
    }
    None
}

fn is_m3u8_file(path: &Path) -> bool {
    use std::io::Read;
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    let mut buf = [0u8; 32];
    let Ok(n) = f.read(&mut buf) else {
        return false;
    };
    let slice = &buf[..n];
    // 跳过可能的 UTF-8 BOM 和空白字符
    let trimmed = slice
        .strip_prefix(&[0xEF, 0xBB, 0xBF])
        .unwrap_or(slice);
    let trimmed = trimmed
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .map(|i| &trimmed[i..])
        .unwrap_or(&[]);
    trimmed.starts_with(b"#EXTM3U")
}

async fn download_hls_with_ffmpeg(
    url: &str,
    dest_path: &Path,
    referer_arg: &str,
    cookie_header: &str,
) -> Result<(), String> {
    let ffmpeg = find_ffmpeg()
        .ok_or_else(|| "未检测到 ffmpeg，请先安装: brew install ffmpeg".to_string())?;
    let mut headers = format!("Referer: {}\r\nUser-Agent: {}\r\n", referer_arg, MEDIA_UA);
    if !cookie_header.is_empty() {
        headers.push_str(&format!("Cookie: {}\r\n", cookie_header));
    }
    let tmp_path = dest_path.with_extension("tmp.mp4");
    let url_owned = url.to_string();
    let tmp_owned = tmp_path.clone();
    let headers_owned = headers;
    let dest_owned = dest_path.to_path_buf();

    tokio::task::spawn_blocking(move || {
        // 先尝试无损流拷贝封装为 MP4
        let copy_ok = crate::core::new_background_command(&ffmpeg)
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-headers",
                &headers_owned,
                "-i",
                &url_owned,
                "-c",
                "copy",
                "-bsf:a",
                "aac_adtstoasc",
                "-movflags",
                "+faststart",
                &tmp_owned.to_string_lossy(),
            ])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);

        let valid_copy = copy_ok
            && std::fs::metadata(&tmp_owned)
                .map(|m| m.len() > 1024)
                .unwrap_or(false)
            && !is_m3u8_file(&tmp_owned);

        if !valid_copy {
            let _ = std::fs::remove_file(&tmp_owned);
            // 流拷贝失败时回退为标准 H.264/AAC 转码
            let enc_out = crate::core::new_background_command(&ffmpeg)
                .args([
                    "-y",
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-headers",
                    &headers_owned,
                    "-i",
                    &url_owned,
                    "-c:v",
                    "libx264",
                    "-preset",
                    "fast",
                    "-crf",
                    "23",
                    "-c:a",
                    "aac",
                    "-movflags",
                    "+faststart",
                    &tmp_owned.to_string_lossy(),
                ])
                .output()
                .map_err(|e| format!("执行 ffmpeg 失败: {}", e))?;
            if !enc_out.status.success() {
                let _ = std::fs::remove_file(&tmp_owned);
                return Err(format!(
                    "ffmpeg 转换 HLS 失败: {}",
                    String::from_utf8_lossy(&enc_out.stderr).trim()
                ));
            }
        }

        let len = std::fs::metadata(&tmp_owned).map(|m| m.len()).unwrap_or(0);
        if len <= 1024 || is_m3u8_file(&tmp_owned) {
            let _ = std::fs::remove_file(&tmp_owned);
            return Err("ffmpeg 输出文件无效".to_string());
        }
        std::fs::rename(&tmp_owned, &dest_owned)
            .map_err(|e| format!("写入最终 MP4 文件失败: {}", e))?;
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

async fn download_qzone_media(
    raw_url: &str,
    dest_dir: &Path,
    stem: &str,
    url_prefix: &str,
    referer: &str,
    cookie_header: &str,
    is_video_hint: bool,
) -> Option<String> {
    let url = upgrade_qzone_img_url(raw_url);
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return None;
    }
    let lower_u = url.to_lowercase();
    if lower_u.contains("pic-none.png") || lower_u.contains("blank.gif") {
        return None;
    }
    let _ = tokio::fs::create_dir_all(dest_dir).await;
    let ext = guess_media_ext(&url, is_video_hint || is_probably_video_url(&url));
    let is_vid_ext = ext == "mp4" || ext == "mov" || ext == "webm" || ext == "m4v";
    let filename = format!("{}.{}", stem, ext);
    let dest_path = dest_dir.join(&filename);
    // 只有已缓存文件足够大（>= 60KB，非缩略图）或是有效的非 m3u8 视频时才直接复用；
    // 旧版误存为 .mp4 的 #EXTM3U 播放列表必须作废并重新封装下载
    if let Ok(meta) = tokio::fs::metadata(&dest_path).await {
        if is_vid_ext {
            if meta.len() > 1024 && !is_m3u8_file(&dest_path) {
                return Some(format!("{}/{}", url_prefix, filename));
            }
            if is_m3u8_file(&dest_path) {
                let _ = tokio::fs::remove_file(&dest_path).await;
            }
        } else if meta.len() >= 60 * 1024 {
            return Some(format!("{}/{}", url_prefix, filename));
        }
    }

    let referer_arg = format!("{}/", referer.trim_end_matches('/'));

    // URL 明确为 HLS .m3u8 时直接调用 ffmpeg 封装为可播放 MP4
    if lower_u.contains(".m3u8") {
        match download_hls_with_ffmpeg(&url, &dest_path, &referer_arg, cookie_header).await {
            Ok(()) => {
                println!("[QZone Sync] HLS 视频已封装为 MP4: {}", filename);
                return Some(format!("{}/{}", url_prefix, filename));
            }
            Err(e) => {
                eprintln!("[QZone Sync] HLS 视频下载失败 ({}): {}", e, url);
                return None;
            }
        }
    }

    let referer_owned = referer_arg.clone();
    let cookie_owned = cookie_header.to_string();
    let dest_owned = dest_path.clone();
    let url_owned = url.clone();

    let ok = tokio::task::spawn_blocking(move || {
        let mut cmd = crate::core::new_background_command("curl");
        cmd.args([
            "-fsSL",
            "--max-time",
            "120",
            "--retry",
            "2",
            "-A",
            MEDIA_UA,
            "-e",
            &referer_owned,
            "-H",
            &format!("Referer: {}", referer_owned),
        ]);
        if !cookie_owned.is_empty() {
            cmd.args(["-H", &format!("Cookie: {}", cookie_owned)]);
        }
        cmd.args(["-o", &dest_owned.to_string_lossy(), &url_owned]);
        cmd.status().map(|s| s.success()).unwrap_or(false)
    })
    .await
    .unwrap_or(false);

    if ok {
        // 若响应体实际为 #EXTM3U 播放列表（URL 未带 .m3u8 后缀），立即改用 ffmpeg 拉取并封装为真 MP4
        if is_vid_ext && is_m3u8_file(&dest_path) {
            let _ = tokio::fs::remove_file(&dest_path).await;
            match download_hls_with_ffmpeg(&url, &dest_path, &referer_arg, cookie_header).await {
                Ok(()) => {
                    println!("[QZone Sync] 检测到隐藏 HLS 流，已封装为 MP4: {}", filename);
                    return Some(format!("{}/{}", url_prefix, filename));
                }
                Err(e) => {
                    eprintln!("[QZone Sync] HLS 视频下载失败 ({}): {}", e, url);
                    return None;
                }
            }
        }
        if let Ok(meta) = tokio::fs::metadata(&dest_path).await {
            if meta.len() > 1024 {
                return Some(format!("{}/{}", url_prefix, filename));
            }
        }
    }
    let _ = tokio::fs::remove_file(&dest_path).await;
    eprintln!("[QZone Sync] 媒体下载失败: {}", url);
    None
}

async fn localize_diary_html_images(
    html: &str,
    bid: &str,
    base_url: &str,
    cookie_header: &str,
    diary_ts: i64,
    private_album_items: &[MediaAlbumItem],
    used_album_indices: &mut std::collections::HashSet<usize>,
) -> String {
    let ts_dir = uuid::Uuid::new_v4().simple().to_string();
    let dest_dir = PathBuf::from(config::ZONE_SOURCE_DIR).join("diary").join(&ts_dir);
    let url_prefix = format!("/{}/diary/{}", config::ZONE_SOURCE_DIR, ts_dir);

    let mut out = String::with_capacity(html.len());
    let mut rest = html;

    while let Some(pos) = rest.find("src=\"") {
        let before = &rest[..pos + 5];
        let after = &rest[pos + 5..];
        let Some(end_q) = after.find('"') else {
            out.push_str(rest);
            return out;
        };
        let src_val = &after[..end_q];
        out.push_str(before);
        if (src_val.starts_with("http://") || src_val.starts_with("https://") || src_val.starts_with("//"))
            && (src_val.contains("qpic.cn")
                || src_val.contains("photo.store.qq.com")
                || src_val.contains("qzone.qq.com"))
        {
            let stem = uuid::Uuid::new_v4().simple().to_string();
            if let Some(local) = download_qzone_media(
                src_val,
                &dest_dir,
                &stem,
                &url_prefix,
                base_url,
                cookie_header,
                false,
            )
            .await
            {
                out.push_str(&local);
            } else if let Some(cand_idx) = pick_best_album_item(
                private_album_items,
                used_album_indices,
                diary_ts,
                false,
                86400,
            ) {
                let cand = &private_album_items[cand_idx];
                if let Some(local) = download_qzone_media(
                    &cand.url,
                    &dest_dir,
                    &stem,
                    &url_prefix,
                    base_url,
                    cookie_header,
                    false,
                )
                .await
                {
                    used_album_indices.insert(cand_idx);
                    println!("[QZone Sync] 日志 {} 缺失图片已从私密相册补齐", bid);
                    out.push_str(&local);
                } else {
                    out.push_str(src_val);
                }
            } else {
                out.push_str(src_val);
            }
        } else {
            out.push_str(src_val);
        }
        rest = &after[end_q..];
    }
    out.push_str(rest);

    // 若日志包含视频标签/占位，或对应时间（10 分钟内）在私密相册中有视频，则自动下载并附加到日志正文
    let lower_html = out.to_lowercase();
    let has_video_hint = lower_html.contains("<video")
        || lower_html.contains("qz-video")
        || lower_html.contains("data-video")
        || lower_html.contains("video.qq.com");
    let already_has_local_video = lower_html.contains(".mp4\"") || lower_html.contains(".mov\"");
    if !already_has_local_video && !private_album_items.is_empty() && diary_ts > 0 {
        let max_window = if has_video_hint { 86400 } else { 600 };
        let vid_candidates = pick_matching_album_indices(
            private_album_items,
            used_album_indices,
            diary_ts,
            true,
            max_window,
            8,
        );
        for cand_idx in vid_candidates {
            let cand = &private_album_items[cand_idx];
            let stem = uuid::Uuid::new_v4().simple().to_string();
            if let Some(local) = download_qzone_media(
                &cand.url,
                &dest_dir,
                &stem,
                &url_prefix,
                base_url,
                cookie_header,
                true,
            )
            .await
            {
                used_album_indices.insert(cand_idx);
                out.push_str(&format!(
                    "\n<p><video controls preload=\"metadata\" style=\"max-width:100%;border-radius:10px;\" src=\"{}\"></video></p>",
                    local
                ));
                println!("[QZone Sync] 日志 {} 视频已从私密相册补齐: {}", bid, local);
            }
        }
    }

    out
}

const PARSE_CN_TS_JS: &str = r#"
function parseQzoneTs(raw) {
  const s = (raw || '').replace(/\s+/g, ' ').trim();
  if (!s) return 0;
  let m = s.match(/(\d{4})年(\d{1,2})月(\d{1,2})日(?:\s*(\d{1,2}):(\d{2}))?/);
  if (m) {
    const dt = `${m[1]}-${String(m[2]).padStart(2,'0')}-${String(m[3]).padStart(2,'0')}T${String(m[4]||'0').padStart(2,'0')}:${m[5]||'00'}:00+08:00`;
    const t = Math.floor(Date.parse(dt) / 1000);
    return Number.isFinite(t) ? t : 0;
  }
  m = s.match(/(\d{4})[-/](\d{1,2})[-/](\d{1,2})(?:\s*(\d{1,2}):(\d{2}))?/);
  if (m) {
    const dt = `${m[1]}-${String(m[2]).padStart(2,'0')}-${String(m[3]).padStart(2,'0')}T${String(m[4]||'0').padStart(2,'0')}:${m[5]||'00'}:00+08:00`;
    const t = Math.floor(Date.parse(dt) / 1000);
    return Number.isFinite(t) ? t : 0;
  }
  const nowCn = new Date(Date.now() + 8 * 3600 * 1000);
  const year = nowCn.getUTCFullYear();
  m = s.match(/(\d{1,2})月(\d{1,2})日(?:\s*(\d{1,2}):(\d{2}))?/);
  if (m) {
    const dt = `${year}-${String(m[1]).padStart(2,'0')}-${String(m[2]).padStart(2,'0')}T${String(m[3]||'0').padStart(2,'0')}:${m[4]||'00'}:00+08:00`;
    const t = Math.floor(Date.parse(dt) / 1000);
    return Number.isFinite(t) ? t : 0;
  }
  if (/今天|刚刚|分钟前|小时前/.test(s)) {
    const hm = s.match(/(\d{1,2}):(\d{2})/);
    if (hm) {
      const mo = String(nowCn.getUTCMonth() + 1).padStart(2, '0');
      const da = String(nowCn.getUTCDate()).padStart(2, '0');
      const t = Math.floor(Date.parse(`${year}-${mo}-${da}T${String(hm[1]).padStart(2,'0')}:${hm[2]}:00+08:00`) / 1000);
      return Number.isFinite(t) ? t : 0;
    }
    return Math.floor(Date.now() / 1000);
  }
  if (/昨天/.test(s)) {
    const yCn = new Date(Date.now() + (8 - 24) * 3600 * 1000);
    const hm = s.match(/(\d{1,2}):(\d{2})/);
    const y = yCn.getUTCFullYear();
    const mo = String(yCn.getUTCMonth() + 1).padStart(2, '0');
    const da = String(yCn.getUTCDate()).padStart(2, '0');
    const t = Math.floor(Date.parse(`${y}-${mo}-${da}T${String(hm ? hm[1] : '0').padStart(2,'0')}:${hm ? hm[2] : '00'}:00+08:00`) / 1000);
    return Number.isFinite(t) ? t : 0;
  }
  return 0;
}
function isUsefulMediaUrl(u) {
  if (!u || typeof u !== 'string') return false;
  if (u.startsWith('//')) u = 'https:' + u;
  if (!/^https?:\/\//.test(u)) return false;
  if (/qzonestyle\.gtimg\.cn|\/face\/|emoji|qlogo\.cn|vip_icon|icon_|\/ac\/b\.gif|blank\.gif|spacer\.gif|pic-none\.png/i.test(u)) return false;
  return true;
}
function normMediaUrl(u) {
  if (!u) return '';
  return u.startsWith('//') ? 'https:' + u : u;
}
"#;

async fn enrich_moments_time_from_main(
    cdp: &mut CdpClient,
    base_url: &str,
    qq: &str,
    items: &mut [Value],
) {
    let needs_time = items.iter().any(|it| {
        let ts = it.get("created_at").and_then(|v| v.as_i64()).unwrap_or(0);
        ts <= 0 || (ts + 8 * 3600).rem_euclid(86400) == 0
    });
    if !needs_time {
        return;
    }
    let main_url = format!("{}/{}/main", base_url.trim_end_matches('/'), qq.trim());
    if cdp.navigate(&main_url).await.is_err() {
        return;
    }
    let ready_js = r#"(() => {
      const docs = [document];
      document.querySelectorAll('iframe').forEach(f => { try { const d = f.contentDocument || f.contentWindow?.document; if (d) docs.push(d); } catch (_) {} });
      return docs.some(d => d.querySelectorAll('#feed_me_list li, .f-single, .feed_list > li, [data-tid]').length > 0);
    })()"#;
    let _ = cdp.wait_for_js_truthy(ready_js, 12).await;
    let _ = cdp.eval_js("window.scrollTo(0, document.body.scrollHeight * 0.45);").await;
    tokio::time::sleep(Duration::from_millis(800)).await;

    let js = format!(
        r#"(() => {{
      {PARSE_CN_TS_JS}
      const norm = (s) => (s || '').replace(/\s+/g, '').replace(/展开查看全文|展开全文|收起/g, '');
      const out = [], seen = new Set(), docs = [document];
      document.querySelectorAll('iframe').forEach(f => {{ try {{ const d = f.contentDocument || f.contentWindow?.document; if (d) docs.push(d); }} catch (_) {{}} }});
      for (const doc of docs) {{
        doc.querySelectorAll('#feed_me_list > li, .f-single, .feed_list > li, [data-tid]').forEach(el => {{
          const tid = (el.getAttribute('data-tid') || el.getAttribute('data-fkey') || '').trim();
          const txtEl = el.querySelector('.f-info, .content, .bd .content, pre.content');
          const txt = norm(txtEl?.innerText || '').slice(0, 60);
          if (!txt && !tid) return;
          const timeNodes = Array.from(el.querySelectorAll('.info-detail, .ui-mr8.state, .f-single-head .state, .state, .goDetail, .c_tx3, time'));
          let bestTs = 0;
          for (const tn of timeNodes) {{
            const raw = (tn.innerText || tn.getAttribute('title') || '').trim();
            if (!/\d{{1,2}}:\d{{2}}/.test(raw)) continue;
            const t = parseQzoneTs(raw);
            if (t > 0 && ((t + 8 * 3600) % 86400) !== 0) {{
              bestTs = t;
              break;
            }}
          }}
          if (bestTs <= 0) {{
            const headText = (el.innerText || '').slice(0, 260);
            if (/\d{{1,2}}:\d{{2}}/.test(headText)) {{
              const t = parseQzoneTs(headText);
              if (t > 0 && ((t + 8 * 3600) % 86400) !== 0) bestTs = t;
            }}
          }}
          if (bestTs <= 0) return;
          const key = tid + '|' + txt.slice(0, 24);
          if (seen.has(key)) return;
          seen.add(key);
          out.push({{ tid, prefix: txt, created_at: bestTs }});
        }});
      }}
      return out;
    }})()"#
    );
    let Ok(Value::Array(main_items)) = cdp.eval_js(&js).await else { return };
    if main_items.is_empty() {
        return;
    }

    let norm_txt = |s: &str| -> String {
        s.chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .replace("展开查看全文", "")
            .replace("展开全文", "")
            .replace("…", "")
            .replace("...", "")
    };

    for item in items.iter_mut() {
        let cur_ts = item.get("created_at").and_then(|v| v.as_i64()).unwrap_or(0);
        if cur_ts > 0 && (cur_ts + 8 * 3600).rem_euclid(86400) != 0 {
            continue;
        }
        let tid = item.get("tid").and_then(|v| v.as_str()).unwrap_or("");
        let content_norm = norm_txt(item.get("content").and_then(|v| v.as_str()).unwrap_or(""));
        let mut matched_ts = 0i64;
        for mi in &main_items {
            let m_tid = mi.get("tid").and_then(|v| v.as_str()).unwrap_or("");
            let m_prefix = norm_txt(mi.get("prefix").and_then(|v| v.as_str()).unwrap_or(""));
            let m_ts = mi.get("created_at").and_then(|v| v.as_i64()).unwrap_or(0);
            if m_ts <= 0 { continue; }
            if !tid.is_empty() && !m_tid.is_empty() && (tid == m_tid || m_tid.contains(tid)) {
                matched_ts = m_ts;
                break;
            }
            let c18: String = content_norm.chars().take(18).collect();
            let m18: String = m_prefix.chars().take(18).collect();
            if c18.chars().count() >= 6 && m18.chars().count() >= 6
                && (content_norm.starts_with(&m18) || m_prefix.starts_with(&c18) || content_norm.contains(&m18))
            {
                matched_ts = m_ts;
                break;
            }
        }
        if matched_ts > 0 {
            if let Some(obj) = item.as_object_mut() {
                obj.insert("created_at".into(), json!(matched_ts));
            }
        }
    }
}

#[allow(dead_code)]
const QZONE_API_HELPERS_JS: &str = r#"
function getQzoneCookie(name) {
  const m = document.cookie.match(new RegExp('(?:^|;\\s*)' + name + '=([^;]*)'));
  return m ? decodeURIComponent(m[1]) : '';
}
function calcGtk(skey) {
  let h = 5381;
  for (let i = 0; i < skey.length; i++) h += (h << 5) + skey.charCodeAt(i);
  return h & 0x7fffffff;
}
function parseJsonp(txt) {
  const s = (txt || '').trim();
  const l = s.indexOf('('), r = s.lastIndexOf(')');
  if (l >= 0 && r > l) return JSON.parse(s.slice(l + 1, r));
  return JSON.parse(s);
}
"#;

fn extract_cookie_value(cookie_header: &str, name: &str) -> Option<String> {
    let prefix = format!("{}=", name);
    for part in cookie_header.split(';') {
        let trimmed = part.trim();
        if let Some(val) = trimmed.strip_prefix(&prefix) {
            let v = val.trim();
            if !v.is_empty() {
                return Some(v.to_string());
            }
        }
    }
    None
}

fn calc_qzone_gtk(skey: &str) -> u32 {
    let mut h: u32 = 5381;
    for b in skey.bytes() {
        h = h.wrapping_add((h << 5).wrapping_add(b as u32));
    }
    h & 0x7fff_ffff
}

fn parse_jsonp_value(raw: &str) -> Result<Value, String> {
    let s = raw.trim();
    if let (Some(l), Some(r)) = (s.find('('), s.rfind(')')) {
        if r > l {
            return serde_json::from_str(&s[l + 1..r]).map_err(|e| e.to_string());
        }
    }
    serde_json::from_str(s).map_err(|e| e.to_string())
}

async fn fetch_qzone_api_jsonp(
    url: &str,
    referer: &str,
    cookie_header: &str,
) -> Result<Value, String> {
    let url_owned = url.to_string();
    let referer_arg = format!("{}/", referer.trim_end_matches('/'));
    let cookie_owned = cookie_header.to_string();
    let raw = tokio::task::spawn_blocking(move || {
        let mut cmd = crate::core::new_background_command("curl");
        cmd.args([
            "-fsSL",
            "--max-time",
            "20",
            "-A",
            MEDIA_UA,
            "-e",
            &referer_arg,
            "-H",
            &format!("Referer: {}", referer_arg),
        ]);
        if !cookie_owned.is_empty() {
            cmd.args(["-H", &format!("Cookie: {}", cookie_owned)]);
        }
        cmd.arg(&url_owned);
        let out = cmd.output().map_err(|e| format!("curl exec: {}", e))?;
        if !out.status.success() {
            return Err(format!(
                "curl status {}: {}",
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    parse_jsonp_value(&raw)
}

/// 使用与 QzonePhoto 同源的 QQ 空间官方接口拉取说说（Rust 侧 curl 直调，绕过 aegis.min.js 对 window.fetch 的拦截）
struct ScrapeResult {
    items: Vec<Value>,
    via_api: bool,
    complete_scan: bool,
}

#[allow(dead_code)]
async fn scrape_moments_via_api(
    cdp: &mut CdpClient,
    base_url: &str,
    qq: &str,
    max_items: i64,
    since_ts: Option<i64>,
    existing_ids: &std::collections::HashSet<String>,
    incremental: bool,
) -> Result<ScrapeResult, String> {
    let cookie_header = cdp.get_cookie_header(base_url).await;
    let skey = extract_cookie_value(&cookie_header, "p_skey")
        .or_else(|| extract_cookie_value(&cookie_header, "skey"))
        .or_else(|| extract_cookie_value(&cookie_header, "rv2"))
        .ok_or_else(|| "missing p_skey/skey cookie".to_string())?;
    let gtk = calc_qzone_gtk(&skey);
    let limit = if max_items > 0 { max_items as usize } else { usize::MAX };
    let uin = qq.trim();
    let base = base_url.trim_end_matches('/');

    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut pos = 0usize;
    let num = 20usize;
    let mut consecutive_existing_pages = 0usize;
    let mut stopped_early = false;

    while out.len() < limit {
        let api_url = format!(
            "{}/proxy/domain/taotao.qq.com/cgi-bin/emotion_cgi_msglist_v6?uin={}&ftype=0&sort=0&pos={}&num={}&replynum=0&g_tk={}&callback=_preloadCallback&code_version=1&format=jsonp&need_private_comment=0",
            base, uin, pos, num, gtk
        );
        let data = fetch_qzone_api_jsonp(&api_url, base, &cookie_header).await?;
        if let Some(code) = data.get("code").and_then(|v| v.as_i64()) {
            if code != 0 {
                let msg = data.get("message").and_then(|v| v.as_str()).unwrap_or("");
                return Err(format!("code {} {}", code, msg));
            }
        }
        let total = data.get("total").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let Some(list) = data.get("msglist").and_then(|v| v.as_array()) else {
            break;
        };
        if list.is_empty() {
            break;
        }
        let mut hit_old = false;
        let mut page_newer = 0usize;
        let mut page_valid = 0usize;
        let mut page_new = 0usize;
        for m in list {
            let tid = m.get("tid").and_then(|v| v.as_str()).unwrap_or("").trim();
            let content = m.get("content").and_then(|v| v.as_str()).unwrap_or("").trim();
            let created_at = m.get("created_time").and_then(|v| v.as_i64()).unwrap_or(0);
            if let Some(min_ts) = since_ts {
                if created_at > 0 && created_at < min_ts {
                    hit_old = true;
                    continue;
                }
            }
            page_newer += 1;
            if tid.is_empty() || seen.contains(tid) {
                continue;
            }
            if m.get("secret").and_then(|v| v.as_i64()).unwrap_or(0) == 1 {
                continue;
            }
            seen.insert(tid.to_string());
            page_valid += 1;
            if !existing_ids.contains(tid) {
                page_new += 1;
            }

            let mut media = Vec::new();
            let mut mseen = std::collections::HashSet::new();
            let mut push_m = |raw: &str, is_vid: bool| {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return;
                }
                let u = if trimmed.starts_with("//") {
                    format!("https:{}", trimmed)
                } else {
                    trimmed.to_string()
                };
                if (!u.starts_with("http://") && !u.starts_with("https://")) || mseen.contains(&u) {
                    return;
                }
                mseen.insert(u.clone());
                media.push(json!({ "url": u, "is_video": is_vid }));
            };

            if let Some(pic_list) = m.get("pic").and_then(|v| v.as_array()) {
                for p in pic_list {
                    let is_vid = p.get("is_video").and_then(|v| v.as_i64()).unwrap_or(0) == 1
                        || p.get("is_video").and_then(|v| v.as_bool()).unwrap_or(false)
                        || p.get("video_info").is_some();
                    if is_vid {
                        let v_url = p
                            .get("video_info")
                            .and_then(|vi| {
                                vi.get("video_url")
                                    .or_else(|| vi.get("url"))
                                    .and_then(|v| v.as_str())
                            })
                            .or_else(|| p.get("video_url").and_then(|v| v.as_str()))
                            .unwrap_or("");
                        if !v_url.is_empty() {
                            push_m(v_url, true);
                            continue;
                        }
                    }
                    let img_url = p
                        .get("raw")
                        .or_else(|| p.get("url3"))
                        .or_else(|| p.get("url2"))
                        .or_else(|| p.get("url1"))
                        .or_else(|| p.get("smallurl"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    push_m(img_url, false);
                }
            }
            if let Some(vids) = m.get("video").and_then(|v| v.as_array()) {
                for v in vids {
                    let v_url = v
                        .get("url3")
                        .or_else(|| v.get("video_url"))
                        .or_else(|| v.get("url"))
                        .and_then(|x| x.as_str())
                        .unwrap_or("");
                    if !v_url.is_empty() {
                        push_m(v_url, true);
                    }
                }
            }
            // 解析 QQ 空间转发/分享卡片（兼容 rt_con 对象/字符串/conlist、rt_sum、rt_pic、rt_source）
            let rt_con_val = m.get("rt_con");
            let rt_con_obj = rt_con_val.and_then(|v| v.as_object());
            let rt_con_str = rt_con_val.and_then(|v| v.as_str()).unwrap_or("").trim();
            let mut rt_text = rt_con_obj
                .and_then(|o| o.get("content").or_else(|| o.get("con")))
                .and_then(|v| v.as_str())
                .unwrap_or(rt_con_str)
                .trim()
                .to_string();
            if rt_text.is_empty() {
                if let Some(conlist) = rt_con_obj.and_then(|o| o.get("conlist")).and_then(|v| v.as_array()) {
                    let parts: Vec<&str> = conlist
                        .iter()
                        .filter_map(|item| item.get("con").and_then(|v| v.as_str()))
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .collect();
                    if !parts.is_empty() {
                        rt_text = parts.join("");
                    }
                }
            }
            if rt_text.is_empty() {
                rt_text = m
                    .get("rt_sum")
                    .or_else(|| m.get("rt_title"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
            }
            // 补充提取转发/分享卡片内的图片（rt_pic / rt_con.pic）
            let mut extra_rt_pics: Vec<serde_json::Value> = Vec::new();
            if let Some(arr) = m.get("rt_pic").and_then(|v| v.as_array()) {
                extra_rt_pics.extend(arr.iter().cloned());
            }
            if let Some(arr) = rt_con_obj.and_then(|o| o.get("pic")).and_then(|v| v.as_array()) {
                extra_rt_pics.extend(arr.iter().cloned());
            }
            for p in extra_rt_pics {
                let img_url = p
                    .get("raw")
                    .or_else(|| p.get("url3"))
                    .or_else(|| p.get("url2"))
                    .or_else(|| p.get("url1"))
                    .or_else(|| p.get("smallurl"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                push_m(img_url, false);
            }
            let rt_author = m
                .get("rt_uinname")
                .or_else(|| m.get("rt_source").and_then(|s| s.get("name")))
                .or_else(|| rt_con_obj.and_then(|o| o.get("nick")))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let rt_uin = m
                .get("rt_uin")
                .and_then(|v| {
                    v.as_str()
                        .map(String::from)
                        .or_else(|| v.as_i64().map(|n| n.to_string()))
                })
                .unwrap_or_default();
            let rt_tid = m
                .get("rt_tid")
                .and_then(|v| {
                    v.as_str()
                        .map(str::trim)
                        .map(String::from)
                        .or_else(|| v.as_i64().map(|n| n.to_string()))
                })
                .unwrap_or_default();
            let rt_created_at = parse_qzone_api_ts(
                m.get("rt_created_time").or_else(|| m.get("rt_createTime")),
            );
            let pick_normalized_rt_url = |raw: &str| -> Option<String> {
                let norm = normalize_qzone_external_url(raw);
                let s = norm.trim();
                if !(s.starts_with("http://") || s.starts_with("https://")) {
                    return None;
                }
                let low = s.to_ascii_lowercase();
                if low.contains(&join_host(&["qzonestyle", "gtimg", "cn"]))
                    || low.contains(&join_host(&["qlogo", "cn"]))
                {
                    return None;
                }
                let web_qzone = join_host(&["user", "qzone", "qq", "com"]);
                if low.contains(&format!("{}/", web_qzone))
                    && !low.contains("/mood/")
                    && !low.contains("/blog/")
                {
                    return None;
                }
                Some(s.to_string())
            };
            let mut rt_url = m
                .get("rt_url")
                .or_else(|| m.get("rt_source").and_then(|s| s.get("url")))
                .or_else(|| rt_con_obj.and_then(|o| o.get("url")))
                .or_else(|| m.get("share_url"))
                .or_else(|| m.get("url"))
                .and_then(|v| v.as_str())
                .and_then(pick_normalized_rt_url)
                .unwrap_or_default();
            if rt_url.is_empty() {
                for list_opt in [
                    m.pointer("/rt_con/conlist").and_then(|v| v.as_array()),
                    m.get("conlist").and_then(|v| v.as_array()),
                ] {
                    if let Some(arr) = list_opt {
                        for item in arr {
                            if let Some(u) = item
                                .get("url")
                                .or_else(|| item.get("href"))
                                .and_then(|v| v.as_str())
                                .and_then(pick_normalized_rt_url)
                            {
                                rt_url = u;
                                break;
                            }
                        }
                    }
                    if !rt_url.is_empty() {
                        break;
                    }
                }
            }
            let is_repost = !rt_text.is_empty()
                || !rt_author.is_empty()
                || !rt_tid.is_empty()
                || !rt_url.is_empty();

            out.push(json!({
                "tid": tid,
                "content": content,
                "created_at": created_at,
                "media": media,
                "is_repost": is_repost,
                "rt_text": rt_text,
                "rt_author": rt_author,
                "rt_uin": rt_uin,
                "rt_tid": rt_tid,
                "rt_created_at": rt_created_at,
                "rt_url": rt_url
            }));
            if out.len() >= limit {
                break;
            }
        }
        if incremental {
            if page_valid > 0 && page_new == 0 {
                consecutive_existing_pages += 1;
                if consecutive_existing_pages >= 2 {
                    stopped_early = true;
                    println!(
                        "[QZone Sync] 增量模式连续 {} 页均为已同步说说，提前结束翻页（本次检查 {} 条）",
                        consecutive_existing_pages,
                        out.len()
                    );
                    break;
                }
            } else if page_new > 0 {
                consecutive_existing_pages = 0;
            }
        }
        let stop_by_old = hit_old && (pos > 0 || page_newer == 0);
        let stop_by_end = (total > 0 && pos + num >= total) || (total == 0 && list.len() < num);
        if stop_by_old || stop_by_end {
            break;
        }
        pos += num;
        if pos >= 200_000 {
            stopped_early = true;
            break;
        }
    }

    println!(
        "[QZone Sync] 官方接口成功获取 {} 条说说（{}）",
        out.len(),
        if stopped_early { "增量截断" } else { "完整扫描" }
    );
    Ok(ScrapeResult {
        items: out,
        via_api: true,
        complete_scan: !stopped_early,
    })
}

async fn scrape_moments(
    cdp: &mut CdpClient,
    base_url: &str,
    qq: &str,
    max_items: i64,
    since_ts: Option<i64>,
    existing_ids: &std::collections::HashSet<String>,
    incremental: bool,
) -> Result<ScrapeResult, String> {
    if max_items < 0 {
        return Ok(ScrapeResult {
            items: vec![],
            via_api: true,
            complete_scan: false,
        });
    }
    // 直接从 /{qq}/1 页面进入：默认打开「个人资料」，需先点击「空间动态」标签页再读取动态流
    let feed_url = qzone_tab_url(base_url, qq, QZONE_TAB_MOMENT);
    cdp.navigate(&feed_url).await?;
    // 递归收集页面及所有多层嵌套 iframe 的 document（/1 的空间动态位于 #ttinfo -> #frameFeedList 第二层 iframe）
    const COLLECT_NESTED_DOCS_JS: &str = r#"
      const collectAllFrames = () => {
        const out = [];
        const visited = new Set();
        const walk = (doc, win, ox, oy) => {
          if (!doc || visited.has(doc)) return;
          visited.add(doc);
          out.push({ doc, win, ox, oy });
          doc.querySelectorAll('iframe').forEach(f => {
            try {
              const cw = f.contentWindow;
              const cd = f.contentDocument || cw?.document;
              if (cd) {
                const fr = f.getBoundingClientRect();
                walk(cd, cw, ox + fr.left, oy + fr.top);
              }
            } catch (_) {}
          });
        };
        walk(document, window, 0, 0);
        return out;
      };
    "#;

    let tab_ready_js = format!(
        r#"(() => {{
      {COLLECT_NESTED_DOCS_JS}
      for (const f of collectAllFrames()) {{
        if (f.doc.getElementById('feed_link')) return true;
        for (const el of f.doc.querySelectorAll('a, button, span, li')) {{
          if ((el.innerText || '').trim() === '空间动态') return true;
        }}
      }}
      return false;
    }})()"#
    );
    let _ = cdp.wait_for_js_truthy(&tab_ready_js, 12).await;
    // 优先精准点击 #ttinfo 内的 A#feed_link（「空间动态」标签）
    let click_tab_point_js = format!(
        r#"(() => {{
      {COLLECT_NESTED_DOCS_JS}
      for (const f of collectAllFrames()) {{
        const a = f.doc.getElementById('feed_link');
        if (a) {{
          try {{ a.scrollIntoView({{ block: 'center', behavior: 'instant' }}); }} catch (_) {{}}
          const r = a.getBoundingClientRect();
          if (r.width > 0 && r.height > 0) {{
            return {{ x: f.ox + r.left + r.width / 2, y: f.oy + r.top + r.height / 2 }};
          }}
          try {{ a.click(); }} catch (_) {{}}
          return {{ x: 0, y: 0 }};
        }}
      }}
      for (const f of collectAllFrames()) {{
        for (const el of f.doc.querySelectorAll('a, button, span, li')) {{
          if ((el.innerText || '').trim() === '空间动态') {{
            try {{ el.scrollIntoView({{ block: 'center', behavior: 'instant' }}); }} catch (_) {{}}
            const r = el.getBoundingClientRect();
            if (r.width > 0 && r.height > 0) {{
              return {{ x: f.ox + r.left + r.width / 2, y: f.oy + r.top + r.height / 2 }};
            }}
            try {{ el.click(); }} catch (_) {{}}
            return {{ x: 0, y: 0 }};
          }}
        }}
      }}
      return null;
    }})()"#
    );
    let clicked_tab = cdp.click_from_point_js(&click_tab_point_js).await;
    let click_tab_direct_js = format!(
        r#"(() => {{
      {COLLECT_NESTED_DOCS_JS}
      for (const f of collectAllFrames()) {{
        const tab = f.doc.getElementById('feed_tab');
        if (tab && tab.classList.contains('nowtag')) return true;
        const a = f.doc.getElementById('feed_link');
        if (a) {{ try {{ a.click(); return true; }} catch (_) {{}} }}
      }}
      for (const f of collectAllFrames()) {{
        for (const el of f.doc.querySelectorAll('a, button, span, li')) {{
          if ((el.innerText || '').trim() === '空间动态') {{
            try {{ el.click(); return true; }} catch (_) {{}}
          }}
        }}
      }}
      return false;
    }})()"#
    );
    if !clicked_tab {
        let _ = cdp.eval_js(&click_tab_direct_js).await;
    } else {
        // 若坐标点击未成功切换（例如元素被遮挡），再补一次直接 DOM click
        tokio::time::sleep(Duration::from_millis(300)).await;
        let _ = cdp.eval_js(&click_tab_direct_js).await;
    }
    tokio::time::sleep(Duration::from_millis(800)).await;
    let ready_js = format!(
        r#"(() => {{
      {COLLECT_NESTED_DOCS_JS}
      return collectAllFrames().some(f => f.doc.querySelectorAll('#feed_me_list > li, #host_home_feeds > li, li.f-single, .f-single, #msgList > li, .feed_list > li').length > 0);
    }})()"#
    );
    let _ = cdp.wait_for_js_truthy(&ready_js, 15).await;

    // 滚动加载空间动态（增量模式遇到连续已同步条目提前停止，全量模式滚动到 since_ts 或底部）
    let max_scrolls: usize = if incremental {
        6
    } else if max_items > 0 {
        ((max_items as usize) / 8 + 4).clamp(4, 40)
    } else {
        40
    };
    let mut prev_dom_count = 0usize;
    let mut stagnant_rounds = 0usize;
    let mut existing_only_rounds = 0usize;
    let mut seen_probe_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut hit_end = false;
    let mut hit_old = false;

    let probe_js = format!(
        r#"(() => {{
      {PARSE_CN_TS_JS}
      {COLLECT_NESTED_DOCS_JS}
      const ids = [];
      let oldestTs = 0;
      for (const f of collectAllFrames()) {{
        const doc = f.doc;
        const nodes = doc.querySelectorAll('#feed_me_list > li, #host_home_feeds > li, li.f-single, .f-single, #msgList > li, .feed_list > li');
        nodes.forEach(el => {{
          if (el.parentElement && el.parentElement.closest('#feed_me_list > li, #host_home_feeds > li, li.f-single, .f-single, #msgList > li, .feed_list > li')) return;
          const tid = (el.getAttribute('data-tid') || el.getAttribute('data-fkey') || el.querySelector('[data-tid]:not([data-tid=""])')?.getAttribute('data-tid') || el.querySelector('[data-fkey]:not([data-fkey=""])')?.getAttribute('data-fkey') || el.querySelector('[data-key]:not([data-key=""])')?.getAttribute('data-key') || el.id?.replace(/^fct_|^msg_|^feed_/, '') || '').trim();
          if (tid) ids.push(tid);
          const abs = parseInt(el.getAttribute('data-abstime') || el.querySelector('[data-abstime]:not([data-abstime=""])')?.getAttribute('data-abstime') || '0', 10) || 0;
          let ts = abs > 1000000000 ? abs : 0;
          if (!ts) {{
            const tn = el.querySelector('.info-detail, .ui-mr8.state, .f-single-head .state, .state, .goDetail, .c_tx3.goDetail, .info .c_tx3, time, .ft .c_tx3');
            ts = parseQzoneTs(tn?.innerText || tn?.getAttribute('title') || '');
          }}
          if (ts > 0 && (oldestTs === 0 || ts < oldestTs)) oldestTs = ts;
        }});
      }}
      return {{ total: ids.length, ids, oldest_ts: oldestTs }};
    }})()"#
    );

    let scroll_js = format!(
        r#"(() => {{
      {COLLECT_NESTED_DOCS_JS}
      for (const f of collectAllFrames()) {{
        const d = f.doc;
        try {{
          const h = Math.max(d.documentElement?.scrollHeight || 0, d.body?.scrollHeight || 0);
          if (f.win && h > 0) f.win.scrollTo(0, h);
        }} catch (_) {{}}
        d.querySelectorAll('a, button').forEach(btn => {{
          const t = (btn.innerText || '').trim();
          if (t === '查看更多' || t === '加载更多' || t === '点击查看更多') {{
            try {{ btn.click(); }} catch (_) {{}}
          }}
        }});
      }}
      return true;
    }})()"#
    );

    for round in 0..max_scrolls {
        if let Ok(val) = cdp.eval_js(&probe_js).await {
            let total = val.get("total").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let oldest_ts = val.get("oldest_ts").and_then(|v| v.as_i64()).unwrap_or(0);
            let mut round_unseen_total = 0usize;
            let mut round_new = 0usize;
            if let Some(arr) = val.get("ids").and_then(|v| v.as_array()) {
                for idv in arr {
                    if let Some(id) = idv.as_str() {
                        if seen_probe_ids.insert(id.to_string()) {
                            round_unseen_total += 1;
                            if !existing_ids.contains(id) {
                                round_new += 1;
                            }
                        }
                    }
                }
            }
            if let Some(min_ts) = since_ts {
                if oldest_ts > 0 && oldest_ts < min_ts {
                    hit_old = true;
                    break;
                }
            }
            if max_items > 0 && total >= max_items as usize {
                break;
            }
            if incremental && round == 0 && total > 0 && round_new == 0 {
                println!("[QZone Sync] 空间动态(/1)增量模式首屏 {} 条均已同步，无需向下滚动", total);
                break;
            }
            if incremental && round >= 1 && round_unseen_total > 0 && round_new == 0 {
                existing_only_rounds += 1;
                if existing_only_rounds >= 2 {
                    println!("[QZone Sync] 空间动态(/1)增量模式连续 {} 轮均为已同步条目，提前停止滚动（已加载 {} 条）", existing_only_rounds, total);
                    break;
                }
            } else if round_new > 0 {
                existing_only_rounds = 0;
            }
            if total == prev_dom_count && round > 0 {
                stagnant_rounds += 1;
                if stagnant_rounds >= 3 {
                    hit_end = true;
                    break;
                }
            } else {
                stagnant_rounds = 0;
                prev_dom_count = total;
            }
        }
        let _ = cdp.eval_js(&scroll_js).await;
        tokio::time::sleep(Duration::from_millis(900)).await;
    }

    // 先展开所有“展开查看全文”，再抓取完整正文
    let expand_js = format!(
        r#"(() => {{
      {COLLECT_NESTED_DOCS_JS}
      let clicked = 0;
      for (const f of collectAllFrames()) {{
        f.doc.querySelectorAll('a, button, span').forEach(el => {{
          const t = (el.innerText || '').trim();
          if (t === '展开查看全文' || t === '展开全文') {{
            try {{ el.click(); clicked++; }} catch (_) {{}}
          }}
        }});
      }}
      return clicked;
    }})()"#
    );
    if let Ok(Value::Number(n)) = cdp.eval_js(&expand_js).await {
        if n.as_i64().unwrap_or(0) > 0 {
            tokio::time::sleep(Duration::from_millis(700)).await;
        }
    }

    let js = format!(
        r#"(() => {{
      {PARSE_CN_TS_JS}
      {COLLECT_NESTED_DOCS_JS}
      const results = [], seen = new Set();
      const docs = collectAllFrames().map(f => f.doc);
      const unesc = (s) => (s || '').replace(/\\\//g, '/').replace(/&amp;/g, '&').replace(/\\u0026/g, '&');
      const VIDEO_SEL = '.video-box, .video_box, .f-video, .video-player, .video-wrap, .js-video-box, [data-video-url], [data-mp4], [data-videourl]';
      const isVideoTile = (node) => {{
        if (!node) return false;
        // 严禁把包含多张图片的父级网格容器误判成单个视频槽位！
        const innerImgs = node.querySelectorAll ? node.querySelectorAll('img').length : 0;
        if (innerImgs > 1) return false;
        if (node.matches && node.matches(VIDEO_SEL)) return true;
        return !!(node.querySelector && node.querySelector('video, .play-btn, .icon-play, .video_play, .icon-video, [class*="video-play"], [class*="play-icon"], [class*="btn-play"]'));
      }};
      for (const doc of docs) {{
        doc.querySelectorAll('#feed_me_list > li, #host_home_feeds > li, li.f-single, .f-single, #msgList > li, .feed_list > li').forEach(el => {{
          if (el.parentElement && el.parentElement.closest('#feed_me_list > li, #host_home_feeds > li, li.f-single, .f-single, #msgList > li, .feed_list > li')) return;
          if (/仅自己可见|私密说说|部分好友可见/.test(el.innerText || '')) return;
          const idAppMatch = (el.id || '').match(/^fct_\d+_(\d+)_/);
          const appid = (el.getAttribute('data-appid') || el.querySelector('[data-appid]:not([data-appid=""])')?.getAttribute('data-appid') || (idAppMatch ? idAppMatch[1] : '') || '').trim();
          const headText = (el.querySelector('.f-single-head, .f-nick, .user-info')?.innerText || '').trim();
          if (appid === '2' || appid === '4' || appid === '334' || /上传了.*照片到|新建了相册|创建了相册|发表了日志|转载了日志/.test(headText)) return;
          const tid = (el.getAttribute('data-tid') || el.getAttribute('data-fkey') || el.querySelector('[data-tid]:not([data-tid=""])')?.getAttribute('data-tid') || el.querySelector('[data-fkey]:not([data-fkey=""])')?.getAttribute('data-fkey') || el.querySelector('[data-key]:not([data-key=""])')?.getAttribute('data-key') || el.id?.replace(/^fct_|^msg_|^feed_/, '') || '').trim();
          if (!tid || seen.has(tid)) return;
          const rtBox = el.querySelector('.txt-box, .f-reprint, .f-ct-forward');
          const contentEl = el.querySelector('.f-info, .f-ct-txt, .content, .bd .content, pre.content');
          let contentRaw = '';
          if (contentEl && (!rtBox || !rtBox.contains(contentEl))) {{
            contentRaw = (contentEl.innerText || '').trim();
          }}
          const content = contentRaw.replace(/\n?\s*(展开查看全文|展开全文|收起)\s*$/g, '').trim();
          let rt_author = '';
          let rt_text = '';
          let rt_url = '';
          let is_repost = false;
          const extractExternalUrl = (raw) => {{
            let s = (raw || '').trim();
            if (!s || s.startsWith('javascript:') || s.startsWith('#')) return '';
            if (s.startsWith('//')) s = 'https:' + s;
            if (!/^https?:\/\//i.test(s)) return '';
            try {{
              const u = new URL(s);
              const host = u.hostname.toLowerCase();
              if (host.includes('qzonestyle.gtimg.cn') || host.includes('qlogo.cn')) return '';
              if ((host === 'c.pc.qq.com' || host.endsWith('.qzone.qq.com') || host === 'url.cn') && u.searchParams.get('url')) {{
                const inner = u.searchParams.get('url').trim();
                if (/^https?:\/\//i.test(inner)) s = inner;
              }}
              const u2 = new URL(s);
              const h2 = u2.hostname.toLowerCase();
              if (h2 === 'user.qzone.qq.com' && !u2.pathname.includes('/mood/') && !u2.pathname.includes('/blog/')) return '';
              return s;
            }} catch (_) {{
              return '';
            }}
          }};
          const findRtUrlIn = (root) => {{
            if (!root) return '';
            const anchors = Array.from(root.querySelectorAll('a[href], [data-url], [data-href], [data-link]'));
            for (const a of anchors) {{
              for (const attr of ['href', 'data-url', 'data-href', 'data-link']) {{
                const cand = extractExternalUrl(a.getAttribute(attr));
                if (cand) return cand;
              }}
            }}
            return '';
          }};
          if (rtBox) {{
            is_repost = true;
            rt_author = (rtBox.querySelector('.txt-box-title a, .f-nick a, .nickname')?.innerText || '').trim();
            rt_text = (rtBox.querySelector('.txt-box-title, .f-info, .content')?.innerText || rtBox.innerText || '').trim();
            rt_url = findRtUrlIn(rtBox);
            if (!rt_url) {{
              rt_url = findRtUrlIn(el.querySelector('.f-ct-txtimg, .f-single-content, .f-info, .f-ct-txt'));
            }}
          }}
          const absTs = parseInt(el.getAttribute('data-abstime') || el.querySelector('[data-abstime]')?.getAttribute('data-abstime') || '0', 10) || 0;
          let created_at = absTs > 1000000000 ? absTs : 0;
          if (!created_at) {{
            const timeNodes = Array.from(el.querySelectorAll('.info-detail, .ui-mr8.state, .f-single-head .state, .state, .goDetail, .c_tx3.goDetail, .info .c_tx3, time, .ft .c_tx3'));
            for (const tn of timeNodes) {{
              const raw = (tn.innerText || tn.getAttribute('title') || '').trim();
              const t = parseQzoneTs(raw);
              if (t > 0) {{
                created_at = t;
                if (((t + 8 * 3600) % 86400) !== 0) break;
              }}
            }}
          }}
          if (!created_at) {{
            created_at = parseQzoneTs((el.innerText || '').slice(0, 300));
          }}

          // 按原始 DOM 顺序收集所有图片和视频槽位，避免丢失多图或多视频
          const media = [];
          const mseen = new Set();
          const visitedContainers = new Set();
          const videoClickTasks = [];

          // 递归解包外层网格容器，拿到真正的叶子媒体项（每项至多包含 1 张图或 1 个视频）
          const collectLeafTiles = (root, out) => {{
            const kids = Array.from(root.querySelectorAll(':scope > a, :scope > li, :scope > div, :scope > span'));
            if (kids.length === 0) {{
              root.querySelectorAll('img, video').forEach(n => out.push(n));
              return;
            }}
            kids.forEach(k => {{
              const imgCnt = k.querySelectorAll('img').length;
              const vidCnt = k.querySelectorAll('video').length;
              if (imgCnt > 1 || vidCnt > 1) {{
                collectLeafTiles(k, out);
              }} else if (imgCnt === 1 || vidCnt === 1 || k.tagName === 'IMG' || k.tagName === 'VIDEO' || k.matches?.(VIDEO_SEL)) {{
                out.push(k);
              }}
            }});
          }};
          const attachContainers = el.querySelectorAll('.f-ct-txtimg, .img-attachments, .img-box, .md-pic, .pic-list, .f-single-pic, .img-list, .img-item-inherit');
          const candidates = [];
          if (attachContainers.length > 0) {{
            attachContainers.forEach(c => collectLeafTiles(c, candidates));
          }} else {{
            el.querySelectorAll('.pic-box, .photo-item, .video-box, .video_box, .f-video, .bd img, .bd video').forEach(n => candidates.push(n));
          }}

          // 给本条说说里的视频触发元素打标索引，便于逐个点击抓直链
          let triggerIdx = 0;
          candidates.forEach(node => {{
            if (visitedContainers.has(node)) return;
            // 跳过已被父级处理的节点
            let p = node.parentElement;
            while (p && p !== el) {{
              if (visitedContainers.has(p)) return;
              p = p.parentElement;
            }}
            const isVid = isVideoTile(node);
            if (isVid) {{
              visitedContainers.add(node);
              const img = node.tagName === 'IMG' ? node : node.querySelector('img');
              const cover = normMediaUrl(unesc(img?.getAttribute('data-raw') || img?.getAttribute('data-origin') || img?.getAttribute('data-ll') || img?.getAttribute('data-big') || img?.getAttribute('data-src') || img?.getAttribute('data-url') || img?.currentSrc || img?.src || ''));
              let directVid = '';
              const vEl = node.tagName === 'VIDEO' ? node : node.querySelector('video, video source');
              if (vEl) directVid = normMediaUrl(unesc(vEl.currentSrc || vEl.getAttribute('src') || vEl.getAttribute('data-src') || ''));
              if (!directVid) {{
                const attrHolder = node.matches?.('[data-video-url],[data-mp4],[data-videourl],[data-play-url],[data-video]')
                  ? node
                  : node.querySelector?.('[data-video-url],[data-mp4],[data-videourl],[data-play-url],[data-video]');
                if (attrHolder) {{
                  const cand = unesc(attrHolder.getAttribute('data-video-url') || attrHolder.getAttribute('data-mp4') || attrHolder.getAttribute('data-videourl') || attrHolder.getAttribute('data-play-url') || attrHolder.getAttribute('data-video') || '');
                  if (/^https?:\/\/|^\/\//.test(cand)) directVid = normMediaUrl(cand);
                }}
              }}
              if (!directVid) {{
                const m = unesc(node.innerHTML || '').match(/https?:\/\/[^"'\s<>)]+?(?:\.mp4[^"'\s<>)]*|ugcbsy\.qq\.com\/[^"'\s<>)]+)/i);
                if (m) directVid = normMediaUrl(m[0]);
              }}
              if (directVid && isUsefulMediaUrl(directVid) && !mseen.has(directVid)) {{
                mseen.add(directVid);
                media.push({{ url: directVid, is_video: true }});
              }} else {{
                const slotIdx = media.length;
                const myTrigger = triggerIdx++;
                node.setAttribute('data-qz-vid-trigger', tid + ':' + myTrigger);
                media.push({{ url: isUsefulMediaUrl(cover) ? cover : '', is_video: false, pending_video: true }});
                videoClickTasks.push({{ slot_idx: slotIdx, trigger_id: tid + ':' + myTrigger }});
              }}
            }} else {{
              const imgs = node.tagName === 'IMG' ? [node] : Array.from(node.querySelectorAll('img'));
              imgs.forEach(img => {{
                if (visitedContainers.has(img)) return;
                visitedContainers.add(img);
                const w = img.naturalWidth || img.width || 0;
                const h = img.naturalHeight || img.height || 0;
                if ((w > 0 && w < 40) && (h > 0 && h < 40)) return;
                const s = normMediaUrl(unesc(img.getAttribute('data-raw') || img.getAttribute('data-origin') || img.getAttribute('data-ll') || img.getAttribute('data-big') || img.getAttribute('data-src') || img.getAttribute('data-url') || img.currentSrc || img.src || ''));
                if (isUsefulMediaUrl(s) && !mseen.has(s)) {{
                  mseen.add(s);
                  media.push({{ url: s, is_video: false }});
                }}
              }});
            }}
          }});

          if (!content && media.length === 0 && !is_repost) return;
          seen.add(tid);
          results.push({{ tid, content, created_at, media, is_repost, rt_author, rt_text, rt_url, video_tasks: videoClickTasks }});
        }});
      }}
      return results;
    }})()"#
    );
    let mut items = cdp.eval_js(&js).await?.as_array().cloned().unwrap_or_default();
    if let Some(min_ts) = since_ts {
        items.retain(|it| {
            let ts = it.get("created_at").and_then(|v| v.as_i64()).unwrap_or(0);
            ts <= 0 || ts >= min_ts
        });
    }
    if max_items > 0 {
        items.truncate(max_items as usize);
    }

    // 逐个点击视频槽位并仅替换对应槽位，保留全部其他图片和视频的原始顺序（已同步说说直接跳过，不触发视频播放请求）
    for item in items.iter_mut() {
        let tid = item.get("tid").and_then(|v| v.as_str()).unwrap_or("").trim();
        if !tid.is_empty() && existing_ids.contains(tid) {
            continue;
        }
        let tasks = item
            .get("video_tasks")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        if tasks.is_empty() {
            continue;
        }
        let mut known_urls: std::collections::HashSet<String> = std::collections::HashSet::new();
        for task in tasks {
            let Some(slot_idx) = task.get("slot_idx").and_then(|v| v.as_u64()).map(|n| n as usize) else { continue };
            let Some(trigger_id) = task.get("trigger_id").and_then(|v| v.as_str()) else { continue };
            let trig_json = serde_json::to_string(trigger_id).unwrap_or_else(|_| "\"\"".into());

            // 点击前先快照当前页面及嵌套 iframe 已知的所有视频 URL，避免重复匹配前一个视频
            let snap_js = format!(
                r#"(() => {{
              {COLLECT_NESTED_DOCS_JS}
              const s = [];
              for (const f of collectAllFrames()) {{
                f.doc.querySelectorAll('video, video source').forEach(v => {{
                  const u = v.currentSrc || v.getAttribute('src') || '';
                  if (u) s.push(u.startsWith('//') ? 'https:' + u : u);
                }});
                try {{
                  f.win?.performance?.getEntriesByType('resource')?.forEach(e => {{
                    const n = e.name || '';
                    if (/\.mp4|ugcbsy\.qq\.com|video\.qq\.com.*mp4/i.test(n)) s.push(n.startsWith('//') ? 'https:' + n : n);
                  }});
                }} catch (_) {{}}
              }}
              return s;
            }})()"#
            );
            if let Ok(Value::Array(arr)) = cdp.eval_js(&snap_js).await {
                for v in arr {
                    if let Some(u) = v.as_str() { known_urls.insert(u.to_string()); }
                }
            }

            let point_js = format!(
                r#"(() => {{
                  {COLLECT_NESTED_DOCS_JS}
                  const id = {trig_json};
                  for (const t of collectAllFrames()) {{
                    const el = t.doc.querySelector(`[data-qz-vid-trigger="${{id}}"]`);
                    if (el) {{
                      const btn = el.querySelector('.play-btn, .icon-play, .video_play, [class*="video-play"], [class*="play-icon"], [class*="btn-play"]') || el;
                      try {{ btn.scrollIntoView({{ block: 'center', behavior: 'instant' }}); }} catch (_) {{}}
                      const r = btn.getBoundingClientRect();
                      if (r.width > 0 && r.height > 0) {{
                        return {{ x: t.ox + r.left + r.width / 2, y: t.oy + r.top + r.height / 2 }};
                      }}
                      btn.click();
                      return {{ x: 0, y: 0 }};
                    }}
                  }}
                  return null;
                }})()"#
            );
            if !cdp.click_from_point_js(&point_js).await {
                continue;
            }

            let mut captured = String::new();
            for _ in 0..8 {
                tokio::time::sleep(Duration::from_millis(350)).await;
                if let Ok(Value::Array(arr)) = cdp.eval_js(&snap_js).await {
                    for v in arr {
                        if let Some(u) = v.as_str() {
                            if u.starts_with("http") && !known_urls.contains(u) {
                                captured = u.to_string();
                                known_urls.insert(u.to_string());
                                break;
                            }
                        }
                    }
                }
                if !captured.is_empty() {
                    break;
                }
            }

            // 关闭可能弹出的视频浮层
            let close_dialog_js = format!(
                r#"(() => {{
              {COLLECT_NESTED_DOCS_JS}
              for (const f of collectAllFrames()) {{
                f.doc.querySelectorAll('video').forEach(v => {{ try {{ v.pause(); }} catch (_) {{}} }});
                const closeBtn = f.doc.querySelector('.qz_dialog_layer_close, .ui_dialog_close, .close-btn, .dialog-close, button[aria-label="关闭"], .j-pl-close');
                if (closeBtn) {{ try {{ closeBtn.click(); }} catch (_) {{}} }}
              }}
            }})()"#
            );
            let _ = cdp.eval_js(&close_dialog_js).await;

            if !captured.is_empty() {
                if let Some(media_arr) = item.get_mut("media").and_then(|v| v.as_array_mut()) {
                    if slot_idx < media_arr.len() {
                        media_arr[slot_idx] = json!({ "url": captured, "is_video": true });
                    } else {
                        media_arr.push(json!({ "url": captured, "is_video": true }));
                    }
                }
            }
        }
    }

    // 仅当存在「新增说说」缺少精确时分时，才跳转到 /main 补齐（避免无新增时多访问一次 /main）
    let has_new_needing_time = items.iter().any(|it| {
        let tid = it.get("tid").and_then(|v| v.as_str()).unwrap_or("").trim();
        if !tid.is_empty() && existing_ids.contains(tid) {
            return false;
        }
        let ts = it.get("created_at").and_then(|v| v.as_i64()).unwrap_or(0);
        ts <= 0 || (ts + 8 * 3600).rem_euclid(86400) == 0
    });
    if has_new_needing_time {
        enrich_moments_time_from_main(cdp, base_url, qq, &mut items).await;
    }
    let complete_scan = hit_end || hit_old;
    println!(
        "[QZone Sync] 从空间动态(/{})获取 {} 条说说（{}）",
        QZONE_TAB_MOMENT,
        items.len(),
        if complete_scan { "完整扫描" } else { "增量/截断" }
    );
    Ok(ScrapeResult {
        items,
        via_api: false,
        complete_scan,
    })
}

async fn scrape_diaries(
    cdp: &mut CdpClient,
    base_url: &str,
    qq: &str,
    max_items: i64,
    since_ts: Option<i64>,
    existing_diary_ids: &std::collections::HashSet<String>,
) -> Result<Vec<Value>, String> {
    if max_items < 0 {
        return Ok(vec![]);
    }
    cdp.navigate(&qzone_tab_url(base_url, qq, QZONE_TAB_DIARY)).await?;
    let ready_js = r#"(() => {
      const docs = [document];
      document.querySelectorAll('iframe').forEach(f => { try { const d = f.contentDocument || f.contentWindow?.document; if (d) docs.push(d); } catch (_) {} });
      return docs.some(d => d.querySelectorAll('a[href*="/blog/"], #listArea a, .list_tit a').length > 0);
    })()"#;
    let _ = cdp.wait_for_js_truthy(ready_js, 15).await;

    let js = format!(
        r#"(() => {{
      {PARSE_CN_TS_JS}
      const results = [], seen = new Set(), docs = [document];
      document.querySelectorAll('iframe').forEach(f => {{ try {{ const d = f.contentDocument || f.contentWindow?.document; if (d) docs.push(d); }} catch (_) {{}} }});
      for (const doc of docs) {{
        doc.querySelectorAll('a[href*="/blog/"]').forEach(a => {{
          const href = a.getAttribute('href') || a.href || '';
          const m = href.match(/\/blog\/(\d+)/);
          if (!m || seen.has(m[1])) return;
          const row = a.closest('li, tr, .list_item, .mod_wrap, .list_tit, p');
          const rowText = (row?.innerText || '').trim();
          const hasLock = !!(row && row.querySelector('.icon-lock, .i_lock, [class*="lock"], img[src*="lock"], [title*="私密"], [title*="加密"], [title*="仅自己"], [alt*="私密"], [alt*="加密"]'));
          if (hasLock || /私密|仅自己可见|草稿|加密/.test(rowText)) return;
          const rawTitle = (a.getAttribute('title') || a.innerText || '').trim();
          const title = rawTitle.replace(/\s*--\s*(?:发表于|编辑于).*$/g, '').replace(/\s*(?:发表于|编辑于)\s*\d{{4}}.*$/g, '').trim() || '无题日志';
          const fullUrl = href.startsWith('http') ? href : `https://user.qzone.qq.com/{qq}/blog/${{m[1]}}`;
          const created_at = parseQzoneTs(rawTitle) || parseQzoneTs(rowText);
          seen.add(m[1]);
          results.push({{ id: m[1], url: fullUrl, title, html: '', created_at }});
        }});
      }}
      return results;
    }})()"#
    );
    let mut items = cdp.eval_js(&js).await?.as_array().cloned().unwrap_or_default();
    println!("[QZone Sync] 在 /{} 目录发现 {} 篇公开日志链接", QZONE_TAB_DIARY, items.len());

    if let Some(min_ts) = since_ts {
        items.retain(|it| {
            let ts = it.get("created_at").and_then(|v| v.as_i64()).unwrap_or(0);
            ts <= 0 || ts >= min_ts
        });
    }
    if max_items > 0 {
        items.truncate(max_items as usize);
    }

    let mut out = Vec::with_capacity(items.len());
    for mut item in items {
        let Some(bid) = item.get("id").and_then(|v| v.as_str()).map(String::from) else { continue };
        if existing_diary_ids.contains(&bid) {
            if let Some(obj) = item.as_object_mut() {
                obj.insert("skipped_existing".into(), json!(true));
            }
            out.push(item);
            continue;
        }
        let detail_url = item
            .get("url")
            .and_then(|v| v.as_str())
            .filter(|u| u.starts_with("http"))
            .map(String::from)
            .unwrap_or_else(|| format!("{}/{}/blog/{}", base_url.trim_end_matches('/'), qq.trim(), bid));

        if cdp.navigate(&detail_url).await.is_ok() {
            let body_ready_js = r#"(() => {
              const docs = [document];
              document.querySelectorAll('iframe').forEach(f => { try { const d = f.contentDocument || f.contentWindow?.document; if (d) docs.push(d); } catch (_) {} });
              return docs.some(d => {
                const el = d.querySelector('#blogDetailDiv, .blog_details_2012, .blog_content, .article_content');
                return !!(el && (el.innerHTML || '').trim().length > 0);
              });
            })()"#;
            let _ = cdp.wait_for_js_truthy(body_ready_js, 15).await;

            let body_js = format!(
                r#"(() => {{
              {PARSE_CN_TS_JS}
              const docs = [document];
              document.querySelectorAll('iframe').forEach(f => {{ try {{ const d = f.contentDocument || f.contentWindow?.document; if (d) docs.push(d); }} catch (_) {{}} }});
              for (const doc of docs) {{
                const div = doc.querySelector('#blogDetailDiv, .blog_details_2012, .blog_content, .article_content');
                if (div) {{
                  const clone = div.cloneNode(true);
                  clone.querySelectorAll('script, style').forEach(n => n.remove());
                  const titleEl = doc.querySelector('#blogTitle, .blog_tit_detail h1, .blog_title h1, .blog_tit_detail .title');
                  const pubEl = doc.querySelector('#pubTime, .blog_tit_detail .c_tx3, .blog_title .c_tx3, .blog_tit_detail, .blog_title');
                  const rawDetailTitle = (titleEl?.innerText || '').trim();
                  const cleanDetailTitle = rawDetailTitle.replace(/\s*--\s*(?:发表于|编辑于).*$/g, '').replace(/\s*(?:发表于|编辑于)\s*\d{{4}}.*$/g, '').trim();
                  const ts = parseQzoneTs(pubEl?.innerText || '') || parseQzoneTs(rawDetailTitle) || parseQzoneTs((doc.body?.innerText || '').slice(0, 600));
                  return {{
                    html: (clone.innerHTML || '').trim(),
                    title: cleanDetailTitle,
                    created_at: ts
                  }};
                }}
              }}
              return {{ html: '', title: '', created_at: 0 }};
            }})()"#
            );
            if let Ok(val) = cdp.eval_js(&body_js).await {
                if let Some(obj) = item.as_object_mut() {
                    if let Some(html) = val.get("html").and_then(|v| v.as_str()) {
                        obj.insert("html".into(), json!(html));
                    }
                    if let Some(t) = val.get("title").and_then(|v| v.as_str()) {
                        if !t.is_empty() {
                            obj.insert("title".into(), json!(t));
                        }
                    }
                    let detail_ts = val.get("created_at").and_then(|v| v.as_i64()).unwrap_or(0);
                    if detail_ts > 0 {
                        obj.insert("created_at".into(), json!(detail_ts));
                    }
                }
            }
        }
        let html_len = item.get("html").and_then(|v| v.as_str()).map(|s| s.len()).unwrap_or(0);
        if html_len == 0 {
            eprintln!("[QZone Sync] 日志 {} ({}) 未解析到正文内容", bid, detail_url);
        }
        if let Some(min_ts) = since_ts {
            let ts = item.get("created_at").and_then(|v| v.as_i64()).unwrap_or(0);
            if ts > 0 && ts < min_ts {
                continue;
            }
        }
        out.push(item);
    }
    Ok(out)
}

/// 使用与 QzonePhoto (11273/QzonePhoto) 同源的 QQ 空间官方接口拉取相册列表、完整简介、原图 URL 与视频直链（Rust 侧 curl 直调）
async fn scrape_albums_via_api(
    cdp: &mut CdpClient,
    base_url: &str,
    qq: &str,
    max_items: i64,
    since_ts: Option<i64>,
    pool: &SqlitePool,
    existing_album_ids: &std::collections::HashSet<String>,
) -> Result<ScrapeResult, String> {
    let cookie_header = cdp.get_cookie_header(base_url).await;
    let skey = extract_cookie_value(&cookie_header, "p_skey")
        .or_else(|| extract_cookie_value(&cookie_header, "skey"))
        .or_else(|| extract_cookie_value(&cookie_header, "rv2"))
        .ok_or_else(|| "missing p_skey/skey cookie".to_string())?;
    let gtk = calc_qzone_gtk(&skey);
    let limit = if max_items > 0 { max_items as usize } else { usize::MAX };
    let uin = qq.trim();
    let base = base_url.trim_end_matches('/');

    let t = chrono::Utc::now().timestamp_millis().rem_euclid(1_000_000_000);
    let list_url = format!(
        "{}/proxy/domain/photo.qzone.qq.com/fcgi-bin/fcg_list_album_v3?g_tk={}&callback=shine0_Callback&t={}&hostUin={}&uin={}&appid=4&inCharset=utf-8&outCharset=utf-8&source=qzone&plat=qzone&format=jsonp&notice=0&filter=1&handset=4&pageNumModeSort=40&pageNumModeClass=15&needUserInfo=1&idcNum=4&callbackFun=shine0",
        base, gtk, t, uin, uin
    );
    let list_data = fetch_qzone_api_jsonp(&list_url, base, &cookie_header).await?;
    if let Some(code) = list_data.get("code").and_then(|v| v.as_i64()) {
        if code != 0 {
            return Err(format!("album list code {}", code));
        }
    }
    let raw_albums = list_data
        .get("data")
        .and_then(|d| {
            d.get("albumListModeSort")
                .or_else(|| d.get("albumList"))
                .and_then(|v| v.as_array())
        })
        .cloned()
        .unwrap_or_default();

    let mut out = Vec::new();
    for alb in raw_albums {
        if out.len() >= limit {
            break;
        }
        // 仅同步公开相册（priv === 1）
        if let Some(priv_val) = alb.get("priv").and_then(|v| v.as_i64()) {
            if priv_val != 1 {
                continue;
            }
        }
        let id = alb.get("id").and_then(|v| v.as_str()).unwrap_or("").trim();
        if id.is_empty() {
            continue;
        }
        let name = alb
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("QQ空间相册")
            .trim();
        let desc = alb.get("desc").and_then(|v| v.as_str()).unwrap_or("").trim();
        let created_at = alb
            .get("createtime")
            .or_else(|| alb.get("modifytime"))
            .or_else(|| alb.get("lastuploadtime"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        if let Some(min_ts) = since_ts {
            if created_at > 0 && created_at < min_ts {
                continue;
            }
        }

        let total_val = alb.get("total").and_then(|v| v.as_i64()).unwrap_or(0);
        let modify_ts = alb.get("modifytime").and_then(|v| v.as_i64()).unwrap_or(0);
        let upload_ts = alb.get("lastuploadtime").and_then(|v| v.as_i64()).unwrap_or(0);
        let meta_sig = fnv1a_hex(&json!([name, desc, total_val, modify_ts, upload_ts]).to_string());
        if existing_album_ids.contains(id) {
            let meta_key = format!("qzone_album_meta_sig:{}", id);
            if content_db::get_sync_state(pool, &meta_key).await.as_deref() == Some(meta_sig.as_str()) {
                out.push(json!({
                    "id": id,
                    "name": name,
                    "desc": desc,
                    "created_at": created_at,
                    "cover": "",
                    "media": [],
                    "unchanged": true,
                    "meta_sig": meta_sig
                }));
                continue;
            }
        }

        let mut media = Vec::new();
        let mut mseen = std::collections::HashSet::new();
        let mut push_m = |raw: &str, is_vid: bool| {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return;
            }
            let u = if trimmed.starts_with("//") {
                format!("https:{}", trimmed)
            } else {
                trimmed.to_string()
            };
            let lower = u.to_lowercase();
            if (!u.starts_with("http://") && !u.starts_with("https://"))
                || lower.contains("pic-none.png")
                || lower.contains("blank.gif")
                || mseen.contains(&u)
            {
                return;
            }
            mseen.insert(u.clone());
            media.push(json!({ "url": u, "is_video": is_vid }));
        };

        let mut page_start = 0usize;
        let page_num = 100usize;
        loop {
            let pt = chrono::Utc::now().timestamp_millis().rem_euclid(1_000_000_000);
            let p_url = format!(
                "{}/proxy/domain/photo.qzone.qq.com/fcgi-bin/cgi_list_photo?g_tk={}&callback=shine0_Callback&t={}&mode=0&idcNum=4&hostUin={}&topicId={}&noTopic=0&uin={}&pageStart={}&pageNum={}&skipCmtCount=0&singleurl=1&batchId=&notice=0&appid=4&inCharset=utf-8&outCharset=utf-8&source=qzone&plat=qzone&outstyle=json&format=jsonp&json_esc=1&callbackFun=shine0",
                base, gtk, pt, uin, id, uin, page_start, page_num
            );
            let Ok(pd) = fetch_qzone_api_jsonp(&p_url, base, &cookie_header).await else {
                break;
            };
            let photos = pd
                .get("data")
                .and_then(|d| d.get("photoList"))
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            if photos.is_empty() {
                let code = pd.get("code").and_then(|v| v.as_i64()).unwrap_or(0);
                let total = pd.get("data").and_then(|d| d.get("totalInAlbum")).and_then(|v| v.as_i64()).unwrap_or(0);
                if page_start == 0 {
                    eprintln!("[QZone Sync] 相册「{}」cgi_list_photo 返回空 (code={}, totalInAlbum={})", name, code, total);
                }
                break;
            }
            let mut page_added = 0usize;
            for p in &photos {
                let is_vid = p.get("is_video").and_then(|v| v.as_i64()).unwrap_or(0) == 1
                    || p.get("is_video").and_then(|v| v.as_bool()).unwrap_or(false)
                    || p.get("phototype").and_then(|v| v.as_str()) == Some("video")
                    || p.get("video_info").is_some();
                if is_vid {
                    let mut v_url = p
                        .get("video_info")
                        .and_then(|vi| {
                            ["video_url", "url", "play_url", "org_url"]
                                .iter()
                                .find_map(|k| vi.get(*k).and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()))
                        })
                        .or_else(|| {
                            ["video_url", "video_play_url", "raw_video_url"]
                                .iter()
                                .find_map(|k| p.get(*k).and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()))
                        })
                        .unwrap_or("")
                        .to_string();

                    // cgi_list_photo 通常不直接返回视频直链，需要用 lloc/sloc 调 cgi_floatview_photo_list_v2 拉取 video_info.video_url
                    if v_url.is_empty() {
                        let pic_key = ["lloc", "sloc"]
                            .iter()
                            .find_map(|k| p.get(*k).and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()))
                            .unwrap_or("");
                        if !pic_key.is_empty() {
                            let ft = chrono::Utc::now().timestamp_millis().rem_euclid(1_000_000_000);
                            let fv_url = format!(
                                "{}/proxy/domain/photo.qzone.qq.com/fcgi-bin/cgi_floatview_photo_list_v2?g_tk={}&t={}&topicId={}&picKey={}&shootTime=&cmtOrder=1&fupdate=1&plat=qzone&source=qzone&cmtNum=0&likeNum=0&inCharset=utf-8&outCharset=utf-8&callbackFun=viewer&offset=0&number=1&appid=4&isFirst=1&hostUin={}&uin={}&format=jsonp",
                                base, gtk, ft, id, pic_key, uin, uin
                            );
                            if let Ok(fv) = fetch_qzone_api_jsonp(&fv_url, base, &cookie_header).await {
                                if let Some(fp_list) = fv.get("data").and_then(|d| d.get("photos")).and_then(|v| v.as_array()) {
                                    let target = fp_list.iter().find(|fp| {
                                        fp.get("lloc").and_then(|v| v.as_str()) == Some(pic_key)
                                            || fp.get("sloc").and_then(|v| v.as_str()) == Some(pic_key)
                                    }).or_else(|| fp_list.first());
                                    if let Some(fp) = target {
                                        if let Some(found_v) = fp.get("video_info").and_then(|vi| {
                                            ["video_url", "url", "play_url", "org_url"]
                                                .iter()
                                                .find_map(|k| vi.get(*k).and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()))
                                        }) {
                                            v_url = found_v.to_string();
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if !v_url.is_empty() {
                        push_m(&v_url, true);
                        page_added += 1;
                        continue;
                    }
                }
                // 修复 Bug：过滤空字符串 ""，否则 raw: "" 会阻止回退到 origin_url / url / pre
                let img_url = ["raw", "origin_url", "url", "pre"]
                    .iter()
                    .find_map(|k| p.get(*k).and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()))
                    .unwrap_or("");
                if !img_url.is_empty() {
                    push_m(img_url, false);
                    page_added += 1;
                }
            }
            if page_added == 0 && !photos.is_empty() {
                if let Some(obj) = photos[0].as_object() {
                    let keys: Vec<&str> = obj.keys().map(|k| k.as_str()).collect();
                    eprintln!("[QZone Sync] 相册「{}」未提取到媒体 URL，首项字段: {:?}", name, keys);
                }
            }
            let total_in_album = pd
                .get("data")
                .and_then(|d| d.get("totalInAlbum"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as usize;
            page_start += photos.len();
            if photos.len() < page_num || (total_in_album > 0 && page_start >= total_in_album) {
                break;
            }
        }
        out.push(json!({
            "id": id,
            "name": name,
            "desc": desc,
            "created_at": created_at,
            "cover": "",
            "media": media,
            "unchanged": false,
            "meta_sig": meta_sig
        }));
    }

    println!("[QZone Sync] 官方相册接口成功获取 {} 个相册", out.len());
    Ok(ScrapeResult {
        items: out,
        via_api: true,
        complete_scan: true,
    })
}

async fn scrape_albums(
    cdp: &mut CdpClient,
    base_url: &str,
    qq: &str,
    max_items: i64,
    since_ts: Option<i64>,
    pool: &SqlitePool,
    existing_album_ids: &std::collections::HashSet<String>,
) -> Result<ScrapeResult, String> {
    if max_items < 0 {
        return Ok(ScrapeResult {
            items: vec![],
            via_api: true,
            complete_scan: false,
        });
    }
    // 优先调用与 QzonePhoto 同源的 QQ 空间官方相册接口（原图 raw / 视频 video_info / 完整简介）
    match scrape_albums_via_api(cdp, base_url, qq, max_items, since_ts, pool, existing_album_ids).await {
        Ok(res) if !res.items.is_empty() => return Ok(res),
        Ok(_) => eprintln!("[QZone Sync] 相册官方接口返回空，回退 DOM 抓取"),
        Err(e) => eprintln!("[QZone Sync] 相册官方接口失败 ({})，回退 DOM 抓取", e),
    }
    cdp.navigate(&qzone_tab_url(base_url, qq, QZONE_TAB_ALBUM)).await?;
    let ready_js = r#"(() => {
      const docs = [document];
      document.querySelectorAll('iframe').forEach(f => { try { const d = f.contentDocument || f.contentWindow?.document; if (d) docs.push(d); } catch (_) {} });
      return docs.some(d => d.querySelectorAll('.js-album-item, .album-item, [data-albumid], a[href*="/photo/"]').length > 0);
    })()"#;
    let _ = cdp.wait_for_js_truthy(ready_js, 15).await;

    let js = format!(
        r#"(() => {{
      {PARSE_CN_TS_JS}
      const results = [], seen = new Set(), docs = [document];
      document.querySelectorAll('iframe').forEach(f => {{ try {{ const d = f.contentDocument || f.contentWindow?.document; if (d) docs.push(d); }} catch (_) {{}} }});
      for (const doc of docs) {{
        doc.querySelectorAll('.js-album-item, .album-item, [data-albumid]').forEach(card => {{
          const txt = card.innerText || '';
          const hasLock = !!card.querySelector('.icon-lock, .i_lock, [class*="lock"], [title*="私密"], [title*="密码"]');
          if (hasLock || /私密|仅自己可见|回答问题|密码/.test(txt)) return;
          const id = (card.getAttribute('data-albumid') || card.getAttribute('data-id') || '').trim();
          if (!id || seen.has(id)) return;
          seen.add(id);
          const nameEl = card.querySelector('.album-name, .album-tit, h4, a[title]');
          const name = (nameEl?.getAttribute('title') || nameEl?.innerText || '').trim() || 'QQ空间相册';
          const linkEl = card.querySelector('a[href*="/photo/"], a[href]');
          const href = linkEl?.getAttribute('href') || '';
          const cover = normMediaUrl(card.querySelector('img')?.getAttribute('data-src') || card.querySelector('img')?.src || '');
          const created_at = parseQzoneTs(txt);
          results.push({{ id, name, href, desc: '', created_at, cover, media: [] }});
        }});
      }}
      return results;
    }})()"#
    );
    let mut items = cdp.eval_js(&js).await?.as_array().cloned().unwrap_or_default();
    if let Some(min_ts) = since_ts {
        items.retain(|it| {
            let ts = it.get("created_at").and_then(|v| v.as_i64()).unwrap_or(0);
            ts <= 0 || ts >= min_ts
        });
    }
    if max_items > 0 {
        items.truncate(max_items as usize);
    }

    // 进入每个相册详情页抓取全部照片和视频（已同步相册跳过，避免 DOM 回退时重复打开相册和点击视频）
    for item in items.iter_mut() {
        let Some(aid) = item.get("id").and_then(|v| v.as_str()).map(String::from) else { continue };
        if existing_album_ids.contains(&aid) {
            if let Some(obj) = item.as_object_mut() {
                obj.insert("unchanged".into(), json!(true));
            }
            continue;
        }
        let href = item.get("href").and_then(|v| v.as_str()).unwrap_or("");
        let album_url = if href.starts_with("http") {
            href.to_string()
        } else {
            format!("{}/{}/photo/{}", base_url.trim_end_matches('/'), qq.trim(), aid)
        };
        if cdp.navigate(&album_url).await.is_ok() {
            let photo_ready_js = r#"(() => {
              const docs = [document];
              document.querySelectorAll('iframe').forEach(f => { try { const d = f.contentDocument || f.contentWindow?.document; if (d) docs.push(d); } catch (_) {} });
              return docs.some(d => d.querySelectorAll('.item-wrap, .photo-item, .js-img-list li, #js-photo-list li, img[data-src], video').length > 0);
            })()"#;
            let _ = cdp.wait_for_js_truthy(photo_ready_js, 10).await;
            // 展开相册描述下拉箭头（如 “23张 / 所有人可见 / ... ⌄”）以获取完整未截断简介
            let _ = cdp.eval_js(r#"(() => {
              const docs = [document];
              document.querySelectorAll('iframe').forEach(f => { try { const d = f.contentDocument || f.contentWindow?.document; if (d) docs.push(d); } catch (_) {} });
              for (const doc of docs) {
                const toggles = doc.querySelectorAll('.j-pl-album-info-toggle, .js-toggle-desc, .album-info .icon-arrow, .album-info [class*="arrow"], .album-desc-toggle, [title*="相册信息"], .mod-photo-header [class*="arrow"]');
                toggles.forEach(t => {
                  try { t.dispatchEvent(new MouseEvent('mouseenter', { bubbles: true })); } catch (_) {}
                  try { t.dispatchEvent(new MouseEvent('mouseover', { bubbles: true })); } catch (_) {}
                  try { t.click(); } catch (_) {}
                });
              }
            })()"#).await;
            let _ = cdp
                .eval_js(r#"(() => {
                  const scrollDocs = [window];
                  document.querySelectorAll('iframe').forEach(f => { try { if (f.contentWindow) scrollDocs.push(f.contentWindow); } catch (_) {} });
                  for (const w of scrollDocs) {
                    try { w.scrollTo(0, w.document.body.scrollHeight); } catch (_) {}
                  }
                })()"#)
                .await;
            tokio::time::sleep(Duration::from_millis(1200)).await;

            let media_js = format!(
                r#"(() => {{
              {PARSE_CN_TS_JS}
              const media = [], seen = new Set(), videoTasks = [], docs = [document];
              let desc = '';
              document.querySelectorAll('iframe').forEach(f => {{ try {{ const d = f.contentDocument || f.contentWindow?.document; if (d) docs.push(d); }} catch (_) {{}} }});
              const push = (raw, isVideo) => {{
                const u = normMediaUrl(raw);
                if (!isUsefulMediaUrl(u) || seen.has(u)) return;
                seen.add(u);
                media.push({{ url: u, is_video: isVideo }});
              }};
              for (const doc of docs) {{
                // 尝试提取相册描述
                if (!desc) {{
                  const descEl = doc.querySelector('.album-desc, .j-pl-album-desc, .album-info .desc, [class*="album-desc"], .mod-photo-header .desc');
                  if (descEl && (descEl.innerText || '').trim()) {{
                    desc = descEl.innerText.trim();
                  }}
                }}
                if (!desc) {{
                  const headerText = (doc.body?.innerText || '').slice(0, 800);
                  const mDesc = headerText.match(/描述\s+([^\n]+)/);
                  if (mDesc && mDesc[1].trim() && !/所有人可见|编辑相册/.test(mDesc[1])) {{
                    desc = mDesc[1].trim();
                  }} else {{
                    const mSlash = headerText.match(/\d+张\s*\/\s*[^\/\n]+\s*\/\s*([^\n\^v]+)/);
                    if (mSlash && mSlash[1].trim()) {{
                      desc = mSlash[1].replace(/\s*[\^v]\s*$/, '').trim();
                    }}
                  }}
                }}
                // 遍历相册内的每个媒体卡片，识别视频与原图属性
                let trigIdx = 0;
                const tiles = doc.querySelectorAll('.item-wrap, .photo-item, .js-img-list li, #js-photo-list li, .j-pl-photolist li');
                if (tiles.length > 0) {{
                  tiles.forEach(tile => {{
                    const isVid = !!(tile.querySelector('video, .icon-play, .play-btn, .video-play, .video-icon, [class*="video"], [class*="play-btn"], [data-video-url], [data-mp4]') || tile.getAttribute('data-video') || tile.getAttribute('data-isvideo') === '1');
                    let directVid = '';
                    const vEl = tile.querySelector('video, video source');
                    if (vEl) directVid = normMediaUrl(vEl.currentSrc || vEl.getAttribute('src') || vEl.getAttribute('data-src') || '');
                    if (!directVid) {{
                      const vh = tile.querySelector('[data-video-url], [data-mp4], [data-videourl]');
                      if (vh) directVid = normMediaUrl(vh.getAttribute('data-video-url') || vh.getAttribute('data-mp4') || vh.getAttribute('data-videourl') || '');
                    }}
                    const img = tile.querySelector('img');
                    const imgUrl = normMediaUrl(img?.getAttribute('data-raw') || img?.getAttribute('data-origin') || img?.getAttribute('data-ll') || img?.getAttribute('data-big') || img?.getAttribute('data-original') || img?.getAttribute('data-url') || img?.getAttribute('data-src') || img?.currentSrc || img?.src || '');
                    if (isVid) {{
                      if (directVid && isUsefulMediaUrl(directVid)) {{
                        push(directVid, true);
                      }} else {{
                        const slotIdx = media.length;
                        const tid = 'alb:' + (trigIdx++);
                        tile.setAttribute('data-qz-alb-vid', tid);
                        media.push({{ url: isUsefulMediaUrl(imgUrl) ? imgUrl : '', is_video: false, pending_video: true }});
                        videoTasks.push({{ slot_idx: slotIdx, trigger_id: tid }});
                      }}
                    }} else if (imgUrl && isUsefulMediaUrl(imgUrl)) {{
                      push(imgUrl, false);
                    }}
                  }});
                }} else {{
                  doc.querySelectorAll('.pic-box img, img[data-raw], img[data-origin]').forEach(img => {{
                    const w = img.naturalWidth || img.width || 0;
                    const h = img.naturalHeight || img.height || 0;
                    if ((w > 0 && w < 45) && (h > 0 && h < 45)) return;
                    const s = img.getAttribute('data-raw') || img.getAttribute('data-origin') || img.getAttribute('data-ll') || img.getAttribute('data-big') || img.getAttribute('data-url') || img.getAttribute('data-src') || img.currentSrc || img.src || '';
                    push(s, false);
                  }});
                }}
              }}
              return {{ desc, media, video_tasks: videoTasks }};
            }})()"#
            );
            if let Ok(val) = cdp.eval_js(&media_js).await {
                if let Some(d) = val.get("desc").and_then(|v| v.as_str()) {
                    if !d.trim().is_empty() {
                        if let Some(obj) = item.as_object_mut() {
                            obj.insert("desc".into(), json!(d.trim()));
                        }
                    }
                }
                let mut media_arr = val.get("media").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                let video_tasks = val.get("video_tasks").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                if !video_tasks.is_empty() {
                    let mut known_urls: std::collections::HashSet<String> = std::collections::HashSet::new();
                    let snap_js = r#"(() => {
                      const s = [];
                      const docs = [document];
                      document.querySelectorAll('iframe').forEach(f => { try { const d = f.contentDocument || f.contentWindow?.document; if (d) docs.push(d); } catch (_) {} });
                      for (const doc of docs) {
                        doc.querySelectorAll('video, video source').forEach(v => {
                          const u = v.currentSrc || v.getAttribute('src') || '';
                          if (u) s.push(u.startsWith('//') ? 'https:' + u : u);
                        });
                      }
                      try {
                        performance.getEntriesByType('resource').forEach(e => {
                          const n = e.name || '';
                          if (/\.mp4|ugcbsy\.qq\.com|video\.qq\.com.*mp4/i.test(n)) s.push(n.startsWith('//') ? 'https:' + n : n);
                        });
                      } catch (_) {}
                      return s;
                    })()"#;
                    for task in video_tasks {
                        let Some(slot_idx) = task.get("slot_idx").and_then(|v| v.as_u64()).map(|n| n as usize) else { continue };
                        let Some(trigger_id) = task.get("trigger_id").and_then(|v| v.as_str()) else { continue };
                        if let Ok(Value::Array(arr)) = cdp.eval_js(snap_js).await {
                            for v in arr {
                                if let Some(u) = v.as_str() { known_urls.insert(u.to_string()); }
                            }
                        }
                        let trig_json = serde_json::to_string(trigger_id).unwrap_or_else(|_| "\"\"".into());
                        let point_js = format!(
                            r#"(() => {{
                              const id = {trig_json};
                              const targets = [{{ doc: document, ox: 0, oy: 0 }}];
                              document.querySelectorAll('iframe').forEach(f => {{
                                try {{
                                  const d = f.contentDocument || f.contentWindow?.document;
                                  if (d) {{
                                    const fr = f.getBoundingClientRect();
                                    targets.push({{ doc: d, ox: fr.left, oy: fr.top }});
                                  }}
                                }} catch (_) {{}}
                              }});
                              for (const t of targets) {{
                                const el = t.doc.querySelector(`[data-qz-alb-vid="${{id}}"]`);
                                if (el) {{
                                  const btn = el.querySelector('.play-btn, .icon-play, .video-play, a, img') || el;
                                  try {{ btn.scrollIntoView({{ block: 'center', behavior: 'instant' }}); }} catch (_) {{}}
                                  const r = btn.getBoundingClientRect();
                                  if (r.width > 0 && r.height > 0) {{
                                    return {{ x: t.ox + r.left + r.width / 2, y: t.oy + r.top + r.height / 2 }};
                                  }}
                                  btn.click();
                                  return {{ x: 0, y: 0 }};
                                }}
                              }}
                              return null;
                            }})()"#
                        );
                        if !cdp.click_from_point_js(&point_js).await {
                            continue;
                        }
                        let mut captured = String::new();
                        for _ in 0..8 {
                            tokio::time::sleep(Duration::from_millis(350)).await;
                            if let Ok(Value::Array(arr)) = cdp.eval_js(snap_js).await {
                                for v in arr {
                                    if let Some(u) = v.as_str() {
                                        if u.starts_with("http") && !known_urls.contains(u) {
                                            captured = u.to_string();
                                            known_urls.insert(u.to_string());
                                            break;
                                        }
                                    }
                                }
                            }
                            if !captured.is_empty() {
                                break;
                            }
                        }
                        let _ = cdp.eval_js(r#"(() => {
                          const docs = [document];
                          document.querySelectorAll('iframe').forEach(f => { try { const d = f.contentDocument || f.contentWindow?.document; if (d) docs.push(d); } catch (_) {} });
                          for (const doc of docs) {
                            doc.querySelectorAll('video').forEach(v => { try { v.pause(); } catch (_) {} });
                            const closeBtn = doc.querySelector('.qz_dialog_layer_close, .ui_dialog_close, .close-btn, .dialog-close, button[aria-label="关闭"], .j-pl-close, .mod-photo-layer-close');
                            if (closeBtn) { try { closeBtn.click(); } catch (_) {} }
                          }
                        })()"#).await;
                        if !captured.is_empty() {
                            if slot_idx < media_arr.len() {
                                media_arr[slot_idx] = json!({ "url": captured, "is_video": true });
                            } else {
                                media_arr.push(json!({ "url": captured, "is_video": true }));
                            }
                        }
                    }
                }
                // 对相册中的全部照片尝试通过打开大图预览获取「查看原图」真实原图链接（单个相册独立限时 600 秒）
                let orig_deadline = std::time::Instant::now() + Duration::from_secs(600);
                for (slot_idx, entry) in media_arr.iter_mut().enumerate() {
                    if std::time::Instant::now() >= orig_deadline {
                        eprintln!("[QZone Sync] 相册 {} 原图抓取达到单相册时限，剩余照片保留大图升级地址", aid);
                        break;
                    }
                    let is_vid = entry.get("is_video").and_then(|v| v.as_bool()).unwrap_or(false);
                    let cur_url = entry.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    if is_vid || cur_url.is_empty() { continue; }
                    // 仅当 URL 明确不含缩略图参数时跳过；否则都点开尝试「查看原图」
                    if cur_url.contains("r.photo.store.qq.com/psc?") && cur_url.contains("/b/") && !cur_url.contains("rf=viewer") && !cur_url.contains("t=5") {
                        continue;
                    }
                    let point_js = format!(
                        r#"(() => {{
                          const idx = {slot_idx};
                          const targets = [{{ doc: document, ox: 0, oy: 0 }}];
                          document.querySelectorAll('iframe').forEach(f => {{
                            try {{
                              const d = f.contentDocument || f.contentWindow?.document;
                              if (d) {{
                                const fr = f.getBoundingClientRect();
                                targets.push({{ doc: d, ox: fr.left, oy: fr.top }});
                              }}
                            }} catch (_) {{}}
                          }});
                          for (const t of targets) {{
                            const tiles = t.doc.querySelectorAll('.item-wrap, .photo-item, .js-img-list li, #js-photo-list li, .j-pl-photolist li');
                            if (idx < tiles.length) {{
                              const btn = tiles[idx].querySelector('img, a') || tiles[idx];
                              try {{ btn.scrollIntoView({{ block: 'center', behavior: 'instant' }}); }} catch (_) {{}}
                              const r = btn.getBoundingClientRect();
                              if (r.width > 0 && r.height > 0) {{
                                return {{ x: t.ox + r.left + r.width / 2, y: t.oy + r.top + r.height / 2 }};
                              }}
                              btn.click();
                              return {{ x: 0, y: 0 }};
                            }}
                          }}
                          return null;
                        }})()"#
                    );
                    if !cdp.click_from_point_js(&point_js).await {
                        continue;
                    }
                    let find_orig_js = r#"(() => {
                      const docs = [document];
                      document.querySelectorAll('iframe').forEach(f => { try { const d = f.contentDocument || f.contentWindow?.document; if (d) docs.push(d); } catch (_) {} });
                      for (const doc of docs) {
                        const links = Array.from(doc.querySelectorAll('a, button'));
                        for (const a of links) {
                          const txt = (a.innerText || a.getAttribute('title') || '').trim();
                          if (txt.includes('查看原图') || txt.includes('原图')) {
                            const href = a.getAttribute('href') || a.href || a.getAttribute('data-raw') || a.getAttribute('data-url') || '';
                            if (/^https?:\/\//.test(href) && /photo\.store\.qq\.com|qpic\.cn/.test(href)) {
                              return href;
                            }
                          }
                        }
                        const bigImg = doc.querySelector('.photo-view img, #js-img-border img, .j-pl-photo-img, .mod-photo-layer img, #js-photo-img, .viewer-img img, .photo_layer img');
                        if (bigImg) {
                          const s = bigImg.getAttribute('data-raw') || bigImg.getAttribute('data-origin') || bigImg.getAttribute('data-ll') || bigImg.currentSrc || bigImg.src || '';
                          if (/^https?:\/\//.test(s) && /photo\.store\.qq\.com|qpic\.cn/.test(s)) return s;
                        }
                      }
                      return '';
                    })()"#;
                    // 轮询等待原图链接出现，拿到后立即关闭弹窗，避免每张固定等待 650ms
                    let mut orig_found = String::new();
                    for _ in 0..8 {
                        tokio::time::sleep(Duration::from_millis(150)).await;
                        if let Ok(Value::String(orig)) = cdp.eval_js(find_orig_js).await {
                            if orig.starts_with("http") {
                                orig_found = orig;
                                break;
                            }
                        }
                    }
                    if !orig_found.is_empty() {
                        if let Some(obj) = entry.as_object_mut() {
                            obj.insert("url".into(), json!(orig_found));
                        }
                    }
                    let _ = cdp.eval_js(r#"(() => {
                      const docs = [document];
                      document.querySelectorAll('iframe').forEach(f => { try { const d = f.contentDocument || f.contentWindow?.document; if (d) docs.push(d); } catch (_) {} });
                      for (const doc of docs) {
                        const closeBtn = doc.querySelector('.qz_dialog_layer_close, .ui_dialog_close, .close-btn, .dialog-close, button[aria-label="关闭"], .j-pl-close, .mod-photo-layer-close, .photo_layer_close');
                        if (closeBtn) { try { closeBtn.click(); } catch (_) {} }
                      }
                    })()"#).await;
                }
                if !media_arr.is_empty() {
                    if let Some(obj) = item.as_object_mut() {
                        obj.insert("media".into(), Value::Array(media_arr));
                    }
                    continue;
                }
            }
        }
        // 回退到封面图
        let cover = item.get("cover").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if cover.starts_with("http") && !cover.to_lowercase().contains("pic-none.png") {
            if let Some(obj) = item.as_object_mut() {
                obj.insert("media".into(), json!([{ "url": cover, "is_video": false }]));
            }
        }
    }

    Ok(ScrapeResult {
        items,
        via_api: false,
        complete_scan: false,
    })
}

#[derive(Debug, Clone)]
struct MediaAlbumItem {
    url: String,
    is_video: bool,
    upload_ts: i64,
    shoot_ts: i64,
}

impl MediaAlbumItem {
    fn ref_ts(&self) -> i64 {
        if self.upload_ts > 0 {
            self.upload_ts
        } else {
            self.shoot_ts
        }
    }
}

fn parse_qzone_api_ts(val: Option<&Value>) -> i64 {
    let Some(v) = val else { return 0 };
    if let Some(n) = v.as_i64() {
        return n;
    }
    if let Some(s) = v.as_str() {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return 0;
        }
        if let Ok(n) = trimmed.parse::<i64>() {
            return n;
        }
        use chrono::TimeZone;
        if let Ok(ndt) = chrono::NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S") {
            if let Some(offset) = chrono::FixedOffset::east_opt(8 * 3600) {
                if let Some(dt) = offset.from_local_datetime(&ndt).single() {
                    return dt.timestamp();
                }
            }
        }
        if let Ok(nd) = chrono::NaiveDate::parse_from_str(trimmed, "%Y-%m-%d") {
            if let Some(ndt) = nd.and_hms_opt(0, 0, 0) {
                if let Some(offset) = chrono::FixedOffset::east_opt(8 * 3600) {
                    if let Some(dt) = offset.from_local_datetime(&ndt).single() {
                        return dt.timestamp();
                    }
                }
            }
        }
    }
    0
}

fn pick_matching_album_indices(
    items: &[MediaAlbumItem],
    used: &std::collections::HashSet<usize>,
    target_ts: i64,
    want_video: bool,
    max_window_secs: i64,
    max_count: usize,
) -> Vec<usize> {
    if target_ts <= 0 || items.is_empty() || max_count == 0 {
        return Vec::new();
    }
    let windows: &[i64] = if max_window_secs <= 600 {
        &[600]
    } else if max_window_secs <= 3600 {
        &[600, 3600]
    } else {
        &[600, 3600, max_window_secs]
    };

    for &win in windows {
        let mut cands: Vec<(i64, usize)> = items
            .iter()
            .enumerate()
            .filter(|(idx, it)| !used.contains(idx) && it.is_video == want_video && it.ref_ts() > 0)
            .filter_map(|(idx, it)| {
                let diff = (it.ref_ts() - target_ts).abs();
                if diff <= win {
                    Some((diff, idx))
                } else {
                    None
                }
            })
            .collect();
        if !cands.is_empty() {
            cands.sort_by_key(|&(diff, idx)| (diff, idx));
            return cands.into_iter().take(max_count).map(|(_, idx)| idx).collect();
        }
    }
    Vec::new()
}

fn pick_best_album_item(
    items: &[MediaAlbumItem],
    used: &std::collections::HashSet<usize>,
    target_ts: i64,
    want_video: bool,
    max_window_secs: i64,
) -> Option<usize> {
    pick_matching_album_indices(items, used, target_ts, want_video, max_window_secs, 1)
        .into_iter()
        .next()
}

/// 从 setting.json 指定的私密相册（如「说说和日志相册」）中读取全部照片/视频及上传时间，用于补齐说说与日志媒体
async fn fetch_private_media_album_items(
    cdp: &mut CdpClient,
    base_url: &str,
    qq: &str,
    album_name: &str,
) -> Result<Vec<MediaAlbumItem>, String> {
    let target_name = album_name.trim();
    if target_name.is_empty() {
        return Ok(Vec::new());
    }
    let cookie_header = cdp.get_cookie_header(base_url).await;
    let skey = extract_cookie_value(&cookie_header, "p_skey")
        .or_else(|| extract_cookie_value(&cookie_header, "skey"))
        .or_else(|| extract_cookie_value(&cookie_header, "rv2"))
        .ok_or_else(|| "missing p_skey/skey cookie".to_string())?;
    let gtk = calc_qzone_gtk(&skey);
    let uin = qq.trim();
    let base = base_url.trim_end_matches('/');

    let t = chrono::Utc::now().timestamp_millis().rem_euclid(1_000_000_000);
    let list_url = format!(
        "{}/proxy/domain/photo.qzone.qq.com/fcgi-bin/fcg_list_album_v3?g_tk={}&callback=shine0_Callback&t={}&hostUin={}&uin={}&appid=4&inCharset=utf-8&outCharset=utf-8&source=qzone&plat=qzone&format=jsonp&notice=0&filter=1&handset=4&pageNumModeSort=40&pageNumModeClass=15&needUserInfo=1&idcNum=4&callbackFun=shine0",
        base, gtk, t, uin, uin
    );
    let list_data = fetch_qzone_api_jsonp(&list_url, base, &cookie_header).await?;
    let raw_albums = list_data
        .get("data")
        .and_then(|d| {
            d.get("albumListModeSort")
                .or_else(|| d.get("albumList"))
                .and_then(|v| v.as_array())
        })
        .cloned()
        .unwrap_or_default();

    let mut matched_id = String::new();
    let mut all_names = Vec::new();
    for alb in &raw_albums {
        let name = alb.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
        let id = alb.get("id").and_then(|v| v.as_str()).unwrap_or("").trim();
        if !name.is_empty() {
            all_names.push(name.to_string());
        }
        if name == target_name && !id.is_empty() {
            matched_id = id.to_string();
            break;
        }
    }
    if matched_id.is_empty() {
        eprintln!(
            "[QZone Sync] 未找到私密媒体相册「{}」（可在 setting.json 的 qzone_media_album_name 中修改），当前可见相册列表: {:?}",
            target_name, all_names
        );
        return Ok(Vec::new());
    }

    let mut out = Vec::new();
    let mut page_start = 0usize;
    let page_num = 100usize;
    loop {
        let pt = chrono::Utc::now().timestamp_millis().rem_euclid(1_000_000_000);
        let p_url = format!(
            "{}/proxy/domain/photo.qzone.qq.com/fcgi-bin/cgi_list_photo?g_tk={}&callback=shine0_Callback&t={}&mode=0&idcNum=4&hostUin={}&topicId={}&noTopic=0&uin={}&pageStart={}&pageNum={}&skipCmtCount=0&singleurl=1&batchId=&notice=0&appid=4&inCharset=utf-8&outCharset=utf-8&source=qzone&plat=qzone&outstyle=json&format=jsonp&json_esc=1&callbackFun=shine0",
            base, gtk, pt, uin, matched_id, uin, page_start, page_num
        );
        let Ok(pd) = fetch_qzone_api_jsonp(&p_url, base, &cookie_header).await else {
            break;
        };
        let photos = pd
            .get("data")
            .and_then(|d| d.get("photoList"))
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        if photos.is_empty() {
            break;
        }
        for p in &photos {
            let upload_ts = parse_qzone_api_ts(p.get("uploadtime"));
            let shoot_ts = parse_qzone_api_ts(p.get("rawshoottime").or_else(|| p.get("shoottime")));
            let is_vid = p.get("is_video").and_then(|v| v.as_i64()).unwrap_or(0) == 1
                || p.get("is_video").and_then(|v| v.as_bool()).unwrap_or(false)
                || p.get("phototype").and_then(|v| v.as_str()) == Some("video")
                || p.get("video_info").is_some();
            if is_vid {
                let mut v_url = p
                    .get("video_info")
                    .and_then(|vi| {
                        ["video_url", "url", "play_url", "org_url"]
                            .iter()
                            .find_map(|k| vi.get(*k).and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()))
                    })
                    .or_else(|| {
                        ["video_url", "video_play_url", "raw_video_url"]
                            .iter()
                            .find_map(|k| p.get(*k).and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()))
                    })
                    .unwrap_or("")
                    .to_string();
                if v_url.is_empty() {
                    let pic_key = ["lloc", "sloc"]
                        .iter()
                        .find_map(|k| p.get(*k).and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()))
                        .unwrap_or("");
                    if !pic_key.is_empty() {
                        let ft = chrono::Utc::now().timestamp_millis().rem_euclid(1_000_000_000);
                        let fv_url = format!(
                            "{}/proxy/domain/photo.qzone.qq.com/fcgi-bin/cgi_floatview_photo_list_v2?g_tk={}&t={}&topicId={}&picKey={}&shootTime=&cmtOrder=1&fupdate=1&plat=qzone&source=qzone&cmtNum=0&likeNum=0&inCharset=utf-8&outCharset=utf-8&callbackFun=viewer&offset=0&number=1&appid=4&isFirst=1&hostUin={}&uin={}&format=jsonp",
                            base, gtk, ft, matched_id, pic_key, uin, uin
                        );
                        if let Ok(fv) = fetch_qzone_api_jsonp(&fv_url, base, &cookie_header).await {
                            if let Some(fp_list) = fv.get("data").and_then(|d| d.get("photos")).and_then(|v| v.as_array()) {
                                let target = fp_list
                                    .iter()
                                    .find(|fp| {
                                        fp.get("lloc").and_then(|v| v.as_str()) == Some(pic_key)
                                            || fp.get("sloc").and_then(|v| v.as_str()) == Some(pic_key)
                                    })
                                    .or_else(|| fp_list.first());
                                if let Some(fp) = target {
                                    if let Some(found_v) = fp.get("video_info").and_then(|vi| {
                                        ["video_url", "url", "play_url", "org_url"]
                                            .iter()
                                            .find_map(|k| vi.get(*k).and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()))
                                    }) {
                                        v_url = found_v.to_string();
                                    }
                                }
                            }
                        }
                    }
                }
                if !v_url.is_empty() {
                    let u = if v_url.starts_with("//") { format!("https:{}", v_url) } else { v_url };
                    out.push(MediaAlbumItem {
                        url: u,
                        is_video: true,
                        upload_ts,
                        shoot_ts,
                    });
                    continue;
                }
            }
            let img_url = ["raw", "origin_url", "url", "pre"]
                .iter()
                .find_map(|k| p.get(*k).and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()))
                .unwrap_or("");
            if !img_url.is_empty() {
                let u = if img_url.starts_with("//") {
                    format!("https:{}", img_url)
                } else {
                    img_url.to_string()
                };
                out.push(MediaAlbumItem {
                    url: u,
                    is_video: false,
                    upload_ts,
                    shoot_ts,
                });
            }
        }
        let total_in_album = pd
            .get("data")
            .and_then(|d| d.get("totalInAlbum"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize;
        page_start += photos.len();
        if photos.len() < page_num || (total_in_album > 0 && page_start >= total_in_album) {
            break;
        }
    }

    println!(
        "[QZone Sync] 已索引私密媒体相册「{}」：共 {} 个媒体项（其中视频 {} 个）",
        target_name,
        out.len(),
        out.iter().filter(|x| x.is_video).count()
    );
    Ok(out)
}

/// 使用 ffmpeg 提取图片或视频首帧的 16x16 灰度缩略特征（256 字节），用于识别并消除重复的视频预览图
fn extract_gray_thumb_16x16(ffmpeg: &Path, path: &Path, is_video: bool) -> Option<[u8; 256]> {
    let mut cmd = crate::core::new_background_command(ffmpeg);
    cmd.args(["-hide_banner", "-loglevel", "error"]);
    if is_video {
        cmd.args(["-ss", "0"]);
    }
    cmd.args([
        "-i",
        &path.to_string_lossy(),
        "-frames:v",
        "1",
        "-vf",
        "scale=16:16,format=gray",
        "-f",
        "rawvideo",
        "-",
    ]);
    let out = cmd.output().ok()?;
    if !out.status.success() || out.stdout.len() != 256 {
        return None;
    }
    let mut arr = [0u8; 256];
    arr.copy_from_slice(&out.stdout);
    Some(arr)
}

fn thumb_mad(a: &[u8; 256], b: &[u8; 256]) -> f64 {
    let sum: u32 = a
        .iter()
        .zip(b.iter())
        .map(|(&x, &y)| x.abs_diff(y) as u32)
        .sum();
    sum as f64 / 256.0
}

/// 自动检测同条说说中的视频预览图（封面 jpg/png）与对应 mp4 首帧，
/// 将原预览图位置原位替换为视频并删除冗余预览图文件
async fn dedup_video_preview_thumbnails(local_media: &mut Vec<String>) {
    let is_vid_url = |u: &str| {
        let l = u.to_lowercase();
        l.ends_with(".mp4") || l.ends_with(".mov") || l.ends_with(".webm") || l.ends_with(".m4v")
    };
    let vid_indices: Vec<usize> = local_media
        .iter()
        .enumerate()
        .filter(|(_, u)| is_vid_url(u))
        .map(|(i, _)| i)
        .collect();
    let img_indices: Vec<usize> = local_media
        .iter()
        .enumerate()
        .filter(|(_, u)| !is_vid_url(u) && u.starts_with('/'))
        .map(|(i, _)| i)
        .collect();
    if vid_indices.is_empty() || img_indices.is_empty() {
        return;
    }
    let Some(ffmpeg) = find_ffmpeg() else {
        return;
    };

    let media_snapshot = local_media.clone();
    let matches = tokio::task::spawn_blocking(move || {
        let mut img_thumbs: Vec<(usize, PathBuf, [u8; 256])> = Vec::new();
        for &idx in &img_indices {
            let rel = media_snapshot[idx].trim_start_matches('/');
            let p = PathBuf::from(rel);
            if let Some(t) = extract_gray_thumb_16x16(&ffmpeg, &p, false) {
                img_thumbs.push((idx, p, t));
            }
        }
        let mut used_imgs = std::collections::HashSet::new();
        let mut pairs: Vec<(usize, usize, PathBuf, f64)> = Vec::new();
        for &v_idx in &vid_indices {
            let rel = media_snapshot[v_idx].trim_start_matches('/');
            let vp = PathBuf::from(rel);
            let Some(vt) = extract_gray_thumb_16x16(&ffmpeg, &vp, true) else {
                continue;
            };
            let best = img_thumbs
                .iter()
                .enumerate()
                .filter(|(pos, _)| !used_imgs.contains(pos))
                .map(|(pos, (_, _, it))| (pos, thumb_mad(&vt, it)))
                .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
            if let Some((best_pos, diff)) = best {
                // 实测同一视频封面与首帧差异度约 0.3~0.8，不同照片差异度 > 23，取 12.0 作为安全阈值
                if diff <= 12.0 {
                    used_imgs.insert(best_pos);
                    let (img_idx, img_path, _) = &img_thumbs[best_pos];
                    pairs.push((*img_idx, v_idx, img_path.clone(), diff));
                }
            }
        }
        pairs
    })
    .await
    .unwrap_or_default();

    if matches.is_empty() {
        return;
    }
    let mut remove_indices = std::collections::HashSet::new();
    for (img_idx, vid_idx, img_path, diff) in matches {
        if img_idx < local_media.len() && vid_idx < local_media.len() {
            let vid_url = local_media[vid_idx].clone();
            let old_img = local_media[img_idx].clone();
            local_media[img_idx] = vid_url.clone();
            remove_indices.insert(vid_idx);
            let _ = tokio::fs::remove_file(&img_path).await;
            println!(
                "[QZone Sync] 已移除视频预览图 {} -> 原位替换为 {} (帧差异 {:.2})",
                old_img, vid_url, diff
            );
        }
    }
    let mut new_media = Vec::with_capacity(local_media.len() - remove_indices.len());
    for (i, u) in local_media.drain(..).enumerate() {
        if !remove_indices.contains(&i) {
            new_media.push(u);
        }
    }
    *local_media = new_media;
}

fn canonical_media_key(raw_url: &str) -> String {
    let trimmed = raw_url.trim();
    let without_frag = trimmed.split('#').next().unwrap_or(trimmed);
    // 剥离协议与 CDN 域名，避免 a1.qpic.cn / m.qpic.cn / r.photo.store.qq.com 轮换导致签名漂移
    let no_scheme = without_frag
        .strip_prefix("https://")
        .or_else(|| without_frag.strip_prefix("http://"))
        .or_else(|| without_frag.strip_prefix("//"))
        .unwrap_or(without_frag);
    let path_and_query = match no_scheme.find('/') {
        Some(idx) => &no_scheme[idx..],
        None => no_scheme,
    };
    // QQ 空间 /psc?/V.../path&params、/psb?/V.../path&params、/psbe?/V.../path&params 的真实资源路径在 ? 与 & 之间
    let stable_path = if let Some((path, query)) = path_and_query.split_once('?') {
        if matches!(path, "/psc" | "/psb" | "/psbe") && query.starts_with('/') {
            let core = query.split('&').next().unwrap_or(query);
            let normalized = core
                .replace("/m/", "/b/")
                .replace("/c/", "/b/")
                .replace("/s/", "/b/")
                .replace("/r/", "/b/");
            return format!("{}?{}", path, normalized);
        }
        path
    } else {
        path_and_query
    };
    // 剥离 QQ 空间 HLS/视频直链中随每次请求变化的动态签名段（如 /dis_kt_<hash>_<ts>/1075_xxx.f300.m3u8）
    if stable_path.starts_with("/dis_") {
        if let Some(rest) = stable_path[1..].split_once('/').map(|(_, r)| r) {
            return format!("/{}", rest);
        }
    }
    stable_path.to_string()
}

fn fnv1a_hex(data: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in data.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{:016x}:{}", hash, data.len())
}

fn moment_remote_sig(m: &Value, text: &str, parsed_ts: i64, is_repost: bool) -> String {
    let mut media_keys: Vec<String> = m
        .get("media")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|e| e.get("url").and_then(|v| v.as_str()))
                .filter(|u| !u.is_empty())
                .map(canonical_media_key)
                .collect()
        })
        .unwrap_or_default();
    media_keys.sort();
    let rt_text = m.get("rt_text").and_then(|v| v.as_str()).unwrap_or("").trim();
    let rt_author = m.get("rt_author").and_then(|v| v.as_str()).unwrap_or("").trim();
    let rt_uin = m.get("rt_uin").and_then(|v| v.as_str()).unwrap_or("").trim();
    let rt_tid = m.get("rt_tid").and_then(|v| v.as_str()).unwrap_or("").trim();
    let rt_ts = m.get("rt_created_at").and_then(|v| v.as_i64()).unwrap_or(0);
    let rt_url = m.get("rt_url").and_then(|v| v.as_str()).unwrap_or("").trim();
    let payload = serde_json::json!({
        "t": text,
        "ts": parsed_ts,
        "r": is_repost,
        "rt": [rt_tid, rt_uin, rt_author, rt_text, rt_ts, rt_url],
        "m": media_keys,
    });
    fnv1a_hex(&payload.to_string())
}

fn diary_remote_sig(title: &str, raw_html: &str, parsed_ts: i64) -> String {
    let payload = serde_json::json!({
        "title": title,
        "ts": parsed_ts,
        "html": raw_html,
    });
    fnv1a_hex(&payload.to_string())
}

async fn ensure_private_media_album_loaded<'a>(
    cache: &'a mut Option<Vec<MediaAlbumItem>>,
    cdp: &mut CdpClient,
    base_url: &str,
    qq: &str,
    media_album_name: &str,
) -> &'a [MediaAlbumItem] {
    if cache.is_none() {
        let loaded = match fetch_private_media_album_items(cdp, base_url, qq, media_album_name).await {
            Ok(items) => items,
            Err(e) => {
                eprintln!("[QZone Sync] 读取私密媒体相册「{}」失败: {}", media_album_name, e);
                Vec::new()
            }
        };
        *cache = Some(loaded);
    }
    cache.as_deref().unwrap_or(&[])
}

pub async fn sync_qzone_content(pool: &SqlitePool) -> Result<(usize, usize, usize), String> {
    sync_qzone_content_inner(pool, false).await
}

/// 全局重扫起始时间后的全部 QQ 空间说说，补录遗漏动态并规范化历史引用链接（不触发删除对账，不扫日志/相册）。
pub async fn rescan_qzone_moments_since_start(pool: &SqlitePool) -> Result<usize, String> {
    sync_qzone_content_inner(pool, true).await.map(|(m, _, _)| m)
}

async fn sync_qzone_content_inner(pool: &SqlitePool, only_moments: bool) -> Result<(usize, usize, usize), String> {
    if !config::qzone_sync_enabled() {
        return Ok((0, 0, 0));
    }
    let moments_max = if only_moments { 0 } else { config::qzone_moments_max() };
    let diaries_max = if only_moments { -1 } else { config::qzone_diaries_max() };
    let albums_max = if only_moments { -1 } else { config::qzone_albums_max() };
    let since_ts = config::qzone_since_ts();

    if moments_max < 0 && diaries_max < 0 && albums_max < 0 {
        return Ok((0, 0, 0));
    }

    if QZONE_SYNC_RUNNING.swap(true, Ordering::SeqCst) {
        return Err("QQ 空间同步任务正在进行中".into());
    }
    struct ResetFlag;
    impl Drop for ResetFlag {
        fn drop(&mut self) {
            QZONE_SYNC_RUNNING.store(false, Ordering::SeqCst);
        }
    }
    let _reset = ResetFlag;

    let qq = config::qq_number();
    let pwd = config::qq_password();
    let base_url = config::qzone_base_url();
    let media_album_name = config::qzone_media_album_name();
    let exe = tokio::task::spawn_blocking(ensure_chromium).await.map_err(|e| e.to_string())??;
    let (_guard, mut cdp) = ensure_logged_in_cdp(&exe, &base_url, &qq, &pwd).await?;
    let cookie_header = cdp.get_cookie_header(&base_url).await;

    // 惰性加载私密相册（如「说说和日志相册」），仅在有新增/变更且需要补齐缺失媒体时才拉取
    let mut private_media_album_cache: Option<Vec<MediaAlbumItem>> = None;
    let mut used_album_indices: std::collections::HashSet<usize> = std::collections::HashSet::new();

    let (mut m_cnt, mut d_cnt, mut a_cnt) = (0usize, 0usize, 0usize);
    let now = chrono::Utc::now().timestamp();

    // 1. 同步说说（失败不阻断日志和相册）
    if moments_max >= 0 {
        let existing_moments = content_db::list_qzone_moments_for_reconcile(pool).await;
        let existing_moment_ids: std::collections::HashSet<String> =
            existing_moments.iter().map(|(_, eid, _)| eid.clone()).collect();
        let backfill_key = "qzone_moments_backfilled_since";
        let target_since = since_ts.map(|t| t.to_string()).unwrap_or_default();
        let already_backfilled = content_db::get_sync_state(pool, backfill_key).await.as_deref()
            == Some(target_since.as_str())
            && !existing_moments.is_empty();
        let incremental_moments = !only_moments && already_backfilled && moments_max == 0;
        match tokio::time::timeout(
            Duration::from_secs(600),
            scrape_moments(
                &mut cdp,
                &base_url,
                &qq,
                moments_max,
                since_ts,
                &existing_moment_ids,
                incremental_moments,
            ),
        )
        .await
        {
            Ok(Ok(scrape_res)) => {
                let moments = scrape_res.items;
                let remote_count = moments.len();
                let mut remote_tids: std::collections::HashSet<String> = std::collections::HashSet::new();
                let mut min_remote_ts: i64 = i64::MAX;
                for m in moments {
                    let tid = m.get("tid").and_then(|v| v.as_str()).unwrap_or("").trim();
                    let text = m.get("content").and_then(|v| v.as_str()).unwrap_or("").trim();
                    let has_media = m.get("media").and_then(|v| v.as_array()).map(|a| !a.is_empty()).unwrap_or(false);
                    let is_repost = m.get("is_repost").and_then(|v| v.as_bool()).unwrap_or(false);
                    if tid.is_empty() || (text.is_empty() && !has_media && !is_repost) {
                        eprintln!("[QZone Sync] 跳过空说说 tid='{}' text_len={} has_media={}", tid, text.len(), has_media);
                        continue;
                    }
                    remote_tids.insert(tid.to_string());
                    let parsed_ts = m.get("created_at").and_then(|v| v.as_i64()).unwrap_or(0);
                    if parsed_ts > 0 && parsed_ts < min_remote_ts {
                        min_remote_ts = parsed_ts;
                    }
                    if let Some(min_ts) = since_ts {
                        if parsed_ts > 0 && parsed_ts < min_ts {
                            eprintln!("[QZone Sync] 跳过早于时间限制的说说 tid='{}' ts={} min_ts={}", tid, parsed_ts, min_ts);
                            continue;
                        }
                    }
                    let sig_key = format!("qzone_moment_sig:{}", tid);
                    let new_sig = moment_remote_sig(&m, text, parsed_ts, is_repost);
                    let remote_media_count = m.get("media").and_then(|v| v.as_array()).map(|a| a.len()).unwrap_or(0);
                    if existing_moment_ids.contains(tid) {
                        // 只有确实缺失图片/视频时才重新拉取；本地文件完备且数量不少于远端时直接跳过
                        if content_db::is_qzone_moment_complete(pool, tid, remote_media_count).await {
                            if is_repost {
                                let rt_url_raw = m.get("rt_url").and_then(|v| v.as_str()).unwrap_or("").trim();
                                let rt_url = normalize_qzone_external_url(rt_url_raw);
                                if !rt_url.is_empty() {
                                    let _ = content_db::backfill_qzone_moment_quote_url(pool, tid, &rt_url).await;
                                }
                            }
                            if content_db::get_sync_state(pool, &sig_key).await.as_deref() != Some(new_sig.as_str()) {
                                let _ = content_db::set_sync_state(pool, &sig_key, &new_sig).await;
                            }
                            continue;
                        }
                    }
                    let ts = if parsed_ts > 0 { parsed_ts } else { now };
                    let ts_dir = uuid::Uuid::new_v4().simple().to_string();
                    let dest_dir = PathBuf::from(config::ZONE_SOURCE_DIR).join("text").join(&ts_dir);
                    let url_prefix = format!("/{}/text/{}", config::ZONE_SOURCE_DIR, ts_dir);

                    let mut local_media = Vec::new();
                    let mut downloaded_video_count = 0usize;
                    if let Some(arr) = m.get("media").and_then(|v| v.as_array()) {
                        for (idx, entry) in arr.iter().enumerate() {
                            let raw_u = entry.get("url").and_then(|v| v.as_str()).unwrap_or("");
                            let is_vid = entry.get("is_video").and_then(|v| v.as_bool()).unwrap_or(false);
                            let stem = uuid::Uuid::new_v4().simple().to_string();
                            let mut saved: Option<String> = None;
                            if !raw_u.is_empty() {
                                saved = download_qzone_media(
                                    raw_u,
                                    &dest_dir,
                                    &stem,
                                    &url_prefix,
                                    &base_url,
                                    &cookie_header,
                                    is_vid,
                                )
                                .await;
                            }
                            // 若直链下载失败，或视频未能拿到可播放的 mp4，自动从私密媒体相册按时间+类型匹配补齐
                            if saved.is_none() {
                                let private_media_album_items = ensure_private_media_album_loaded(
                                    &mut private_media_album_cache,
                                    &mut cdp,
                                    &base_url,
                                    &qq,
                                    &media_album_name,
                                )
                                .await;
                                if !private_media_album_items.is_empty() {
                                if let Some(cand_idx) = pick_best_album_item(
                                    private_media_album_items,
                                    &used_album_indices,
                                    ts,
                                    is_vid,
                                    86400,
                                ) {
                                    let cand = &private_media_album_items[cand_idx];
                                    if let Some(local) = download_qzone_media(
                                        &cand.url,
                                        &dest_dir,
                                        &stem,
                                        &url_prefix,
                                        &base_url,
                                        &cookie_header,
                                        cand.is_video,
                                    )
                                    .await
                                    {
                                        used_album_indices.insert(cand_idx);
                                        println!(
                                            "[QZone Sync] 说说 {} 第 {} 项{}已从私密相册「{}」补齐",
                                            tid,
                                            idx + 1,
                                            if cand.is_video { "视频" } else { "图片" },
                                            media_album_name
                                        );
                                        saved = Some(local);
                                    }
                                }
                                }
                            }
                            if let Some(local) = saved {
                                let lower_local = local.to_lowercase();
                                if lower_local.ends_with(".mp4")
                                    || lower_local.ends_with(".mov")
                                    || lower_local.ends_with(".webm")
                                    || lower_local.ends_with(".m4v")
                                {
                                    downloaded_video_count += 1;
                                }
                                local_media.push(local);
                            }
                        }
                    }
                    // 兜底：部分说说在 emotion_cgi_msglist_v6 中只返回了视频封面图（0 个视频），
                    // 若私密相册在发布时间 ±10 分钟内有视频，则自动下载并附加到该说说
                    if downloaded_video_count == 0 && parsed_ts > 0 {
                        let private_media_album_items = ensure_private_media_album_loaded(
                            &mut private_media_album_cache,
                            &mut cdp,
                            &base_url,
                            &qq,
                            &media_album_name,
                        )
                        .await;
                        if !private_media_album_items.is_empty() {
                        let vid_cands = pick_matching_album_indices(
                            private_media_album_items,
                            &used_album_indices,
                            parsed_ts,
                            true,
                            600,
                            9,
                        );
                        for cand_idx in vid_cands {
                            let cand = &private_media_album_items[cand_idx];
                            let stem = uuid::Uuid::new_v4().simple().to_string();
                            if let Some(local) = download_qzone_media(
                                &cand.url,
                                &dest_dir,
                                &stem,
                                &url_prefix,
                                &base_url,
                                &cookie_header,
                                true,
                            )
                            .await
                            {
                                used_album_indices.insert(cand_idx);
                                println!(
                                    "[QZone Sync] 说说 {} 视频已从私密相册「{}」补齐: {}",
                                    tid, media_album_name, local
                                );
                                local_media.push(local);
                            }
                        }
                        }
                    }
                    // 自动消除与视频首帧匹配的视频预览图，并将视频原位替换到预览图所在位置
                    dedup_video_preview_thumbnails(&mut local_media).await;

                    // 若为转发说说，封装为 QuotedTweet 存入 quoted_json，并将被转发媒体放入引用卡片内部
                    let (save_media, quoted_json) = if is_repost {
                        let rt_text_raw = m.get("rt_text").and_then(|v| v.as_str()).unwrap_or("").trim();
                        let rt_text = normalize_urls_in_text(rt_text_raw);
                        let rt_author = m.get("rt_author").and_then(|v| v.as_str()).unwrap_or("").trim();
                        let rt_uin = m.get("rt_uin").and_then(|v| v.as_str()).unwrap_or("").trim();
                        let rt_tid = m.get("rt_tid").and_then(|v| v.as_str()).unwrap_or("").trim();
                        let rt_created_at = m.get("rt_created_at").and_then(|v| v.as_i64()).unwrap_or(0);
                        let rt_url_raw = m.get("rt_url").and_then(|v| v.as_str()).unwrap_or("").trim();
                        let rt_url = normalize_qzone_external_url(rt_url_raw);
                        let qt = content_db::QuotedTweet {
                            id: rt_tid.to_string(),
                            author_name: if rt_author.is_empty() { "QQ空间用户".to_string() } else { rt_author.to_string() },
                            author_username: rt_uin.to_string(),
                            author_avatar: String::new(),
                            text: rt_text,
                            media_urls: local_media.clone(),
                            created_at: rt_created_at,
                            url: rt_url,
                            quoted: None,
                        };
                        let qj = serde_json::to_string(&qt).unwrap_or_default();
                        (Vec::new(), qj)
                    } else {
                        (local_media.clone(), String::new())
                    };

                    let clean_text = normalize_urls_in_text(text);
                    println!("[QZone Sync] 说说 {} 抓取到 {} 个本地媒体文件{}", tid, local_media.len(), if is_repost { "（转发）" } else { "" });
                    match content_db::create_qzone_moment(pool, tid, &clean_text, &save_media, ts, &quoted_json).await {
                        Ok(Some(_)) => {
                            m_cnt += 1;
                            let _ = content_db::set_sync_state(pool, &sig_key, &new_sig).await;
                        }
                        Ok(None) => {
                            let _ = content_db::set_sync_state(pool, &sig_key, &new_sig).await;
                        }
                        Err(e) => eprintln!("[QZone Sync] 保存说说 {} 失败: {}", tid, e),
                    }
                }
                if scrape_res.complete_scan && moments_max == 0 && !remote_tids.is_empty() {
                    let _ = content_db::set_sync_state(pool, backfill_key, &target_since).await;
                }
                // 同步删除：全局补漏重扫时不执行删除对账；常规同步在官方 API 完整扫描或时间窗口内对账
                if !only_moments && !remote_tids.is_empty() {
                    let full_scan = scrape_res.via_api
                        && scrape_res.complete_scan
                        && (moments_max == 0 || (moments_max > 0 && remote_count < moments_max as usize));
                    let existing_total = existing_moments.len();
                    let mut to_delete: Vec<(i64, String)> = Vec::new();
                    for (local_id, ext_id, created_at) in existing_moments {
                        if let Some(min_ts) = since_ts {
                            if created_at < min_ts {
                                continue;
                            }
                        }
                        if remote_tids.contains(&ext_id) {
                            continue;
                        }
                        let covered = full_scan || (min_remote_ts < i64::MAX && created_at > min_remote_ts);
                        if covered {
                            to_delete.push((local_id, ext_id));
                        }
                    }
                    if existing_total >= 10 && to_delete.len() * 2 > existing_total {
                        eprintln!(
                            "[QZone Sync] 熔断保护：本次待删除说说 {} 条超过本地总数 {} 条的一半，已跳过删除对账",
                            to_delete.len(),
                            existing_total
                        );
                    } else {
                        let mut del_m = 0usize;
                        for (local_id, ext_id) in to_delete {
                            if let Err(e) = content_db::delete_moment_by_id(pool, local_id).await {
                                eprintln!("[QZone Sync] 同步删除说说 {} 失败: {}", ext_id, e);
                            } else {
                                content_db::delete_sync_state(pool, &format!("qzone_moment_sig:{}", ext_id)).await;
                                del_m += 1;
                                println!("[QZone Sync] 检测到说说 {} 已在 QQ 空间删除，已同步移除本地记录", ext_id);
                            }
                        }
                        if del_m > 0 {
                            println!("[QZone Sync] 本次同步删除说说 {} 条", del_m);
                        }
                    }
                }
            }
            Ok(Err(e)) => eprintln!("[QZone Sync] 抓取说说失败（继续同步日志/相册）: {}", e),
            Err(_) => eprintln!("[QZone Sync] 抓取说说超时（继续同步日志/相册）"),
        }
    }

    // 2. 同步日志（失败或超时不阻断相册）
    if diaries_max >= 0 {
        let existing_diaries = content_db::list_qzone_diaries_for_reconcile(pool).await;
        let existing_diary_ids: std::collections::HashSet<String> =
            existing_diaries.iter().map(|(_, eid, _)| eid.clone()).collect();
        match tokio::time::timeout(
            Duration::from_secs(180),
            scrape_diaries(&mut cdp, &base_url, &qq, diaries_max, since_ts, &existing_diary_ids),
        )
        .await
        {
            Ok(Ok(diaries)) => {
                let mut remote_bids: std::collections::HashSet<String> = std::collections::HashSet::new();
                let mut min_remote_ts: i64 = i64::MAX;
                for d in diaries {
                    let bid = d.get("id").and_then(|v| v.as_str()).unwrap_or("").trim();
                    let title = d.get("title").and_then(|v| v.as_str()).unwrap_or("无题日志").trim();
                    let raw_html = d.get("html").and_then(|v| v.as_str()).unwrap_or("");
                    if bid.is_empty() { continue; }
                    remote_bids.insert(bid.to_string());
                    let parsed_ts = d.get("created_at").and_then(|v| v.as_i64()).unwrap_or(0);
                    if parsed_ts > 0 && parsed_ts < min_remote_ts {
                        min_remote_ts = parsed_ts;
                    }
                    if d.get("skipped_existing").and_then(|v| v.as_bool()).unwrap_or(false) {
                        continue;
                    }
                    if let Some(min_ts) = since_ts {
                        if parsed_ts > 0 && parsed_ts < min_ts { continue; }
                    }
                    let sig_key = format!("qzone_diary_sig:{}", bid);
                    let new_sig = diary_remote_sig(title, raw_html, parsed_ts);
                    if existing_diary_ids.contains(bid) {
                        if let Some(prev_sig) = content_db::get_sync_state(pool, &sig_key).await {
                            if prev_sig == new_sig {
                                continue;
                            }
                        }
                    }
                    let ts = if parsed_ts > 0 { parsed_ts } else { now };
                    let private_media_album_items = ensure_private_media_album_loaded(
                        &mut private_media_album_cache,
                        &mut cdp,
                        &base_url,
                        &qq,
                        &media_album_name,
                    )
                    .await;
                    let local_html = localize_diary_html_images(
                        raw_html,
                        bid,
                        &base_url,
                        &cookie_header,
                        ts,
                        private_media_album_items,
                        &mut used_album_indices,
                    )
                    .await;
                    let md = format!("---\ntitle: \"{}\"\n---\n\n{}", title.replace('"', "\\\""), local_html);
                    match content_db::create_qzone_diary(pool, bid, &md, ts).await {
                        Ok(Some(_)) => {
                            d_cnt += 1;
                            let _ = content_db::set_sync_state(pool, &sig_key, &new_sig).await;
                        }
                        Ok(None) => {
                            let _ = content_db::set_sync_state(pool, &sig_key, &new_sig).await;
                        }
                        Err(e) => eprintln!("[QZone Sync] 保存日志 {} 失败: {}", bid, e),
                    }
                }
                if !remote_bids.is_empty() {
                    // 日志抓取目前仅覆盖 DOM 第一页，绝不做全量删除，仅在本次时间窗口内对账
                    let existing_total = existing_diaries.len();
                    let mut to_delete: Vec<(i64, String)> = Vec::new();
                    for (local_id, ext_id, created_at) in existing_diaries {
                        if let Some(min_ts) = since_ts {
                            if created_at < min_ts {
                                continue;
                            }
                        }
                        if remote_bids.contains(&ext_id) {
                            continue;
                        }
                        if min_remote_ts < i64::MAX && created_at > min_remote_ts {
                            to_delete.push((local_id, ext_id));
                        }
                    }
                    if existing_total >= 5 && to_delete.len() * 2 > existing_total {
                        eprintln!(
                            "[QZone Sync] 熔断保护：本次待删除日志 {} 篇超过本地总数 {} 篇的一半，已跳过删除对账",
                            to_delete.len(),
                            existing_total
                        );
                    } else {
                        let mut del_d = 0usize;
                        for (local_id, ext_id) in to_delete {
                            if let Err(e) = content_db::delete_diary_by_id(pool, local_id).await {
                                eprintln!("[QZone Sync] 同步删除日志 {} 失败: {}", ext_id, e);
                            } else {
                                content_db::delete_sync_state(pool, &format!("qzone_diary_sig:{}", ext_id)).await;
                                del_d += 1;
                                println!("[QZone Sync] 检测到日志 {} 已在 QQ 空间删除，已同步移除本地记录", ext_id);
                            }
                        }
                        if del_d > 0 {
                            println!("[QZone Sync] 本次同步删除日志 {} 篇", del_d);
                        }
                    }
                }
            }
            Ok(Err(e)) => eprintln!("[QZone Sync] 抓取日志失败（继续同步相册）: {}", e),
            Err(_) => eprintln!("[QZone Sync] 抓取日志超时（继续同步相册）"),
        }
    }

    // 3. 同步相册（独立执行）
    if albums_max >= 0 {
        let existing_albums = content_db::list_qzone_albums_for_reconcile(pool).await;
        let existing_album_ids: std::collections::HashSet<String> =
            existing_albums.iter().map(|(_, eid, _)| eid.clone()).collect();
        match tokio::time::timeout(
            Duration::from_secs(1800),
            scrape_albums(&mut cdp, &base_url, &qq, albums_max, since_ts, pool, &existing_album_ids),
        )
        .await
        {
            Ok(Ok(scrape_res)) => {
                let albums = scrape_res.items;
                let remote_count = albums.len();
                let mut remote_aids: std::collections::HashSet<String> = std::collections::HashSet::new();
                let mut min_remote_ts: i64 = i64::MAX;
                for a in albums {
                    let aid = a.get("id").and_then(|v| v.as_str()).unwrap_or("").trim();
                    let name = a.get("name").and_then(|v| v.as_str()).unwrap_or("QQ空间相册").trim();
                    let desc = a.get("desc").and_then(|v| v.as_str()).unwrap_or("").trim();
                    if aid.is_empty() { continue; }
                    remote_aids.insert(aid.to_string());
                    let parsed_ts = a.get("created_at").and_then(|v| v.as_i64()).unwrap_or(0);
                    if parsed_ts > 0 && parsed_ts < min_remote_ts {
                        min_remote_ts = parsed_ts;
                    }
                    if a.get("unchanged").and_then(|v| v.as_bool()).unwrap_or(false) {
                        continue;
                    }
                    if let Some(min_ts) = since_ts {
                        if parsed_ts > 0 && parsed_ts < min_ts { continue; }
                    }
                    let meta_sig = a.get("meta_sig").and_then(|v| v.as_str()).unwrap_or("").trim();
                    let meta_sig_key = format!("qzone_album_meta_sig:{}", aid);
                    let ts = if parsed_ts > 0 { parsed_ts } else { now };
                    let media_arr = a.get("media").and_then(|v| v.as_array());
                    let mut remote_keys: Vec<String> = media_arr
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|e| e.get("url").and_then(|v| v.as_str()))
                                .filter(|u| !u.is_empty())
                                .map(canonical_media_key)
                                .collect()
                        })
                        .unwrap_or_default();
                    remote_keys.sort();
                    let sig_key = format!("qzone_album_media_sig:{}", aid);
                    let new_sig = serde_json::to_string(&remote_keys).unwrap_or_default();
                    let already_exists = existing_album_ids.contains(aid);

                    if already_exists {
                        let prev_sig_opt = content_db::get_sync_state(pool, &sig_key).await;
                        let sig_matches = match prev_sig_opt.as_deref() {
                            Some(prev_sig) if prev_sig == new_sig => true,
                            Some(prev_sig) => {
                                if let Ok(old_keys) = serde_json::from_str::<Vec<String>>(prev_sig) {
                                    let mut migrated: Vec<String> = old_keys.iter().map(|k| canonical_media_key(k)).collect();
                                    migrated.sort();
                                    serde_json::to_string(&migrated).ok().as_deref() == Some(new_sig.as_str())
                                } else {
                                    false
                                }
                            }
                            None => false,
                        };
                        // 只有当相册确实缺失图片/视频（本地文件缺失或本地数量少于远端）时才重新拉取
                        let local_complete_count = content_db::get_qzone_album_localized_count(pool, aid).await;
                        let album_media_intact = local_complete_count
                            .map(|cnt| cnt == remote_keys.len())
                            .unwrap_or(false);
                        if (sig_matches && local_complete_count.is_some()) || album_media_intact {
                            if prev_sig_opt.as_deref() != Some(new_sig.as_str()) {
                                let _ = content_db::set_sync_state(pool, &sig_key, &new_sig).await;
                            }
                            if !meta_sig.is_empty() {
                                let _ = content_db::set_sync_state(pool, &meta_sig_key, meta_sig).await;
                            }
                            continue;
                        }
                    }

                    let ts_dir = uuid::Uuid::new_v4().simple().to_string();
                    let dest_dir = PathBuf::from(config::ZONE_SOURCE_DIR).join("image").join(&ts_dir);
                    let url_prefix = format!("/{}/image/{}", config::ZONE_SOURCE_DIR, ts_dir);

                    let mut local_media = Vec::new();
                    if let Some(arr) = media_arr {
                        for entry in arr.iter() {
                            let raw_u = entry.get("url").and_then(|v| v.as_str()).unwrap_or("");
                            let is_vid = entry.get("is_video").and_then(|v| v.as_bool()).unwrap_or(false);
                            if raw_u.is_empty() { continue; }
                            let stem = uuid::Uuid::new_v4().simple().to_string();
                            if let Some(local) = download_qzone_media(
                                raw_u,
                                &dest_dir,
                                &stem,
                                &url_prefix,
                                &base_url,
                                &cookie_header,
                                is_vid,
                            )
                            .await
                            {
                                local_media.push(local);
                            }
                        }
                    }

                    if already_exists {
                        let remote_expected = remote_keys.len();
                        let download_ok = (remote_expected == 0) || !local_media.is_empty();
                        if download_ok {
                            match content_db::replace_qzone_album_media(pool, aid, name, desc, &local_media, ts).await {
                                Ok((old_len, new_len)) => {
                                    let _ = content_db::set_sync_state(pool, &sig_key, &new_sig).await;
                                    if !meta_sig.is_empty() {
                                        let _ = content_db::set_sync_state(pool, &meta_sig_key, meta_sig).await;
                                    }
                                    if old_len != new_len {
                                        println!(
                                            "[QZone Sync] 相册「{}」照片变更已同步：{} -> {} 项",
                                            name, old_len, new_len
                                        );
                                    }
                                }
                                Err(e) => eprintln!("[QZone Sync] 更新相册 {} 失败: {}", aid, e),
                            }
                        }
                    } else {
                        println!("[QZone Sync] 相册「{}」保存 {} 个媒体文件（描述长度 {}）", name, local_media.len(), desc.chars().count());
                        match content_db::create_qzone_album(pool, aid, name, desc, &local_media, ts).await {
                            Ok(Some(_)) => {
                                a_cnt += 1;
                                let _ = content_db::set_sync_state(pool, &sig_key, &new_sig).await;
                                if !meta_sig.is_empty() {
                                    let _ = content_db::set_sync_state(pool, &meta_sig_key, meta_sig).await;
                                }
                            }
                            Ok(None) => {}
                            Err(e) => eprintln!("[QZone Sync] 保存相册 {} 失败: {}", aid, e),
                        }
                    }
                }
                if scrape_res.via_api && !remote_aids.is_empty() {
                    let full_scan = scrape_res.complete_scan
                        && (albums_max == 0 || (albums_max > 0 && remote_count < albums_max as usize));
                    let existing_total = existing_albums.len();
                    let mut to_delete: Vec<(i64, String)> = Vec::new();
                    for (local_id, ext_id, created_at) in existing_albums {
                        if let Some(min_ts) = since_ts {
                            if created_at < min_ts {
                                continue;
                            }
                        }
                        if remote_aids.contains(&ext_id) {
                            continue;
                        }
                        let covered = full_scan || (min_remote_ts < i64::MAX && created_at > min_remote_ts);
                        if covered {
                            to_delete.push((local_id, ext_id));
                        }
                    }
                    if existing_total >= 5 && to_delete.len() * 2 > existing_total {
                        eprintln!(
                            "[QZone Sync] 熔断保护：本次待删除相册 {} 个超过本地总数 {} 个的一半，已跳过删除对账",
                            to_delete.len(),
                            existing_total
                        );
                    } else {
                        let mut del_a = 0usize;
                        for (local_id, ext_id) in to_delete {
                            if let Err(e) = content_db::permanently_delete_album(pool, local_id).await {
                                eprintln!("[QZone Sync] 同步删除相册 {} 失败: {}", ext_id, e);
                            } else {
                                content_db::delete_sync_state(pool, &format!("qzone_album_media_sig:{}", ext_id)).await;
                                content_db::delete_sync_state(pool, &format!("qzone_album_meta_sig:{}", ext_id)).await;
                                del_a += 1;
                                println!("[QZone Sync] 检测到相册 {} 已在 QQ 空间删除，已同步移除本地记录", ext_id);
                            }
                        }
                        if del_a > 0 {
                            println!("[QZone Sync] 本次同步删除相册 {} 个", del_a);
                        }
                    }
                }
            }
            Ok(Err(e)) => eprintln!("[QZone Sync] 抓取相册失败: {}", e),
            Err(_) => eprintln!("[QZone Sync] 抓取相册超时"),
        }
    }

    println!("[QZone Sync] 同步完成：新增说说 {} 条、日志 {} 篇、相册 {} 个", m_cnt, d_cnt, a_cnt);
    Ok((m_cnt, d_cnt, a_cnt))
}

pub fn spawn_qzone_sync_loop(pool: SqlitePool) {
    tokio::spawn(async move {
        // 服务器启动 15 秒后首次检测，随后每 30 分钟检查一次新增与删除（降低高频访问 QQ 空间的风控风险）
        tokio::time::sleep(Duration::from_secs(15)).await;
        loop {
            if config::qzone_sync_enabled() {
                if let Err(e) = sync_qzone_content(&pool).await {
                    eprintln!("[QZone Sync] 同步失败: {}", e);
                }
            }
            tokio::time::sleep(Duration::from_secs(config::qzone_sync_interval_secs())).await;
        }
    });
}

pub async fn api_owner_qzone_sync(State(state): State<AppState>) -> impl IntoResponse {
    if !config::qzone_sync_enabled() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "未在 setting.json 中配置 qq_number、qq_password 和 qzone_base_url" })),
        ).into_response();
    }
    match sync_qzone_content(&state.content_pool).await {
        Ok((moments, diaries, albums)) => (
            StatusCode::OK,
            Json(json!({ "ok": true, "moments": moments, "diaries": diaries, "albums": albums })),
        ).into_response(),
        Err(msg) => (StatusCode::BAD_GATEWAY, Json(json!({ "ok": false, "error": msg }))).into_response(),
    }
}

fn join_host(parts: &[&str]) -> String {
    parts.join(".")
}

fn https_origin(parts: &[&str]) -> String {
    format!("https://{}", join_host(parts))
}

fn pct_decode_lossy(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn parse_query_kv(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|seg| !seg.is_empty())
        .map(|seg| match seg.split_once('=') {
            Some((k, v)) => (pct_decode_lossy(k), pct_decode_lossy(v)),
            None => (pct_decode_lossy(seg), String::new()),
        })
        .collect()
}

fn query_param<'a>(pairs: &'a [(String, String)], keys: &[&str]) -> Option<&'a str> {
    for wanted in keys {
        if let Some((_, v)) = pairs.iter().find(|(k, v)| k.eq_ignore_ascii_case(wanted) && !v.trim().is_empty()) {
            return Some(v.trim());
        }
    }
    None
}

fn extract_bvid(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    for i in 0..bytes.len().saturating_sub(11) {
        if (bytes[i] == b'B' || bytes[i] == b'b') && (bytes[i + 1] == b'V' || bytes[i + 1] == b'v') {
            let cand = &text[i..i + 12];
            if cand[2..].bytes().all(|b| b.is_ascii_alphanumeric()) {
                return Some(format!("BV{}", &cand[2..]));
            }
        }
    }
    None
}

struct SimpleUrl {
    host: String,
    path: String,
    query: String,
    fragment: Option<String>,
}

impl SimpleUrl {
    fn parse(raw: &str) -> Option<Self> {
        let rest = raw
            .strip_prefix("https://")
            .or_else(|| raw.strip_prefix("http://"))?;
        let (before_frag, fragment) = match rest.split_once('#') {
            Some((a, b)) => (a, Some(b.to_string())),
            None => (rest, None),
        };
        let (before_query, query) = match before_frag.split_once('?') {
            Some((a, b)) => (a, b.to_string()),
            None => (before_frag, String::new()),
        };
        let (authority, path) = match before_query.split_once('/') {
            Some((a, b)) => (a, format!("/{}", b)),
            None => (before_query, String::from("/")),
        };
        let host_port = authority.rsplit('@').next().unwrap_or(authority);
        let host = host_port.split(':').next().unwrap_or("").trim().to_ascii_lowercase();
        if host.is_empty() {
            return None;
        }
        Some(Self {
            host,
            path,
            query,
            fragment,
        })
    }

    fn host_str(&self) -> Option<&str> {
        Some(self.host.as_str())
    }

    fn path(&self) -> &str {
        self.path.as_str()
    }

    fn fragment(&self) -> Option<&str> {
        self.fragment.as_deref()
    }

    fn query_pairs(&self) -> Vec<(String, String)> {
        parse_query_kv(&self.query)
    }

    fn to_https_with_host(&self, new_host: &str, custom_query: Option<&str>) -> String {
        let mut out = format!("https://{}{}", new_host, self.path);
        let q = custom_query.unwrap_or(self.query.as_str());
        if !q.is_empty() {
            out.push('?');
            out.push_str(q);
        }
        if let Some(frag) = &self.fragment {
            if !frag.is_empty() {
                out.push('#');
                out.push_str(frag);
            }
        }
        out
    }
}

fn resolve_qq_miniprogram_url(parsed: &SimpleUrl) -> Option<String> {
    let host = parsed.host_str()?.to_ascii_lowercase();
    let is_mini_host = host == join_host(&["m", "q", "qq", "com"])
        || host == join_host(&["q", "qq", "com"])
        || host == join_host(&["miniapp", "qq", "com"]);
    if !is_mini_host {
        return None;
    }
    let path = parsed.path();
    let appid = path
        .split('/')
        .find(|seg| seg.len() >= 9 && seg.bytes().all(|b| b.is_ascii_digit()))
        .unwrap_or("");
    let top_pairs = parsed.query_pairs();
    let inner_raw = query_param(&top_pairs, &["s", "path", "page", "url", "target", "jump_url"])?;
    let inner = pct_decode_lossy(inner_raw);
    let (inner_path, inner_qs) = match inner.split_once('?') {
        Some((p, q)) => (p.trim(), q.trim()),
        None => (inner.trim(), ""),
    };
    let inner_pairs = parse_query_kv(inner_qs);

    // 通用内嵌 http(s) 跳转链接
    if let Some(u) = query_param(&inner_pairs, &["url", "jump_url", "web_url", "target", "link"]) {
        if u.starts_with("http://") || u.starts_with("https://") {
            return Some(u.to_string());
        }
    }

    // 哔哩哔哩 QQ 小程序 (1109937557 / 1109937556)
    if appid == "1109937557"
        || appid == "1109937556"
        || inner_path.contains("pages/video/video")
        || inner_path.contains("pages/bangumi/")
        || inner_path.contains("pages/live/")
        || inner_path.contains("pages/dynamic/")
    {
        let bili = https_origin(&["www", "bilibili", "com"]);
        if let Some(bvid) = query_param(&inner_pairs, &["bvid", "bv"])
            .and_then(extract_bvid)
            .or_else(|| extract_bvid(&inner))
        {
            let mut out = format!("{}/video/{}", bili, bvid);
            let mut extra = Vec::new();
            if let Some(p) = query_param(&inner_pairs, &["p", "page"]) {
                if p.bytes().all(|b| b.is_ascii_digit()) && p != "1" {
                    extra.push(format!("p={}", p));
                }
            }
            if let Some(t) = query_param(&inner_pairs, &["t", "start_progress"]) {
                if t.bytes().all(|b| b.is_ascii_digit()) && t != "0" {
                    extra.push(format!("t={}", t));
                }
            }
            if !extra.is_empty() {
                out.push('?');
                out.push_str(&extra.join("&"));
            }
            return Some(out);
        }
        if let Some(aid) = query_param(&inner_pairs, &["avid", "aid"]) {
            let digits = aid.trim_start_matches("av").trim_start_matches("AV");
            if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                return Some(format!("{}/video/av{}", bili, digits));
            }
        }
        if let Some(ep) = query_param(&inner_pairs, &["ep_id", "epid"]) {
            let digits = ep.trim_start_matches("ep").trim_start_matches("EP");
            if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                return Some(format!("{}/bangumi/play/ep{}", bili, digits));
            }
        }
        if let Some(ss) = query_param(&inner_pairs, &["season_id", "ssid"]) {
            let digits = ss.trim_start_matches("ss").trim_start_matches("SS");
            if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                return Some(format!("{}/bangumi/play/ss{}", bili, digits));
            }
        }
        if inner_path.contains("live") {
            if let Some(room) = query_param(&inner_pairs, &["roomid", "room_id", "id"]) {
                if room.bytes().all(|b| b.is_ascii_digit()) {
                    return Some(format!("{}/{}", https_origin(&["live", "bilibili", "com"]), room));
                }
            }
        }
        if inner_path.contains("article") || inner_path.contains("read") {
            if let Some(cv) = query_param(&inner_pairs, &["id", "cvid"]) {
                let digits = cv.trim_start_matches("cv").trim_start_matches("CV");
                if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                    return Some(format!("{}/read/cv{}", bili, digits));
                }
            }
        }
        if inner_path.contains("dynamic") || inner_path.contains("opus") {
            if let Some(did) = query_param(&inner_pairs, &["id", "dyn_id", "dynamic_id"]) {
                if did.bytes().all(|b| b.is_ascii_digit()) {
                    return Some(format!("{}/{}", https_origin(&["t", "bilibili", "com"]), did));
                }
            }
        }
    }

    // 网易云音乐 QQ 小程序 (1108338344)
    if appid == "1108338344" {
        let music = https_origin(&["music", "163", "com"]);
        if let Some(id) = query_param(&inner_pairs, &["id", "songId", "song_id"]) {
            if id.bytes().all(|b| b.is_ascii_digit()) {
                let kind = if inner_path.contains("playlist") {
                    "playlist"
                } else if inner_path.contains("album") {
                    "album"
                } else {
                    "song"
                };
                return Some(format!("{}/#/{}?id={}", music, kind, id));
            }
        }
    }

    // 知乎 QQ 小程序 (1109978752)
    if appid == "1109978752" {
        let zhihu = https_origin(&["www", "zhihu", "com"]);
        if let Some(qid) = query_param(&inner_pairs, &["question_id", "qid"]) {
            if let Some(aid) = query_param(&inner_pairs, &["answer_id", "id"]) {
                return Some(format!("{}/question/{}/answer/{}", zhihu, qid, aid));
            }
            return Some(format!("{}/question/{}", zhihu, qid));
        }
        if let Some(aid) = query_param(&inner_pairs, &["article_id", "id"]) {
            if inner_path.contains("article") {
                return Some(format!("{}/p/{}", https_origin(&["zhuanlan", "zhihu", "com"]), aid));
            }
        }
    }

    // 微博 QQ 小程序 (1109964015)
    if appid == "1109964015" {
        if let Some(mid) = query_param(&inner_pairs, &["id", "mid", "blog_id"]) {
            return Some(format!("{}/detail/{}", https_origin(&["weibo", "com"]), mid));
        }
    }

    // 小红书 QQ 小程序 (1109907872)
    if appid == "1109907872" {
        if let Some(nid) = query_param(&inner_pairs, &["id", "note_id", "noteId"]) {
            return Some(format!("{}/explore/{}", https_origin(&["www", "xiaohongshu", "com"]), nid));
        }
    }

    None
}

fn resolve_mobile_qzone_url(parsed: &SimpleUrl) -> Option<String> {
    let host = parsed.host_str()?.to_ascii_lowercase();
    let is_mobile_qzone = host == join_host(&["h5", "qzone", "qq", "com"])
        || host == join_host(&["m", "qzone", "com"])
        || host == join_host(&["m", "qzone", "qq", "com"])
        || host == join_host(&["rc", "qzone", "qq", "com"])
        || host == join_host(&["mobile", "qzone", "qq", "com"])
        || host == join_host(&["sns", "qzone", "qq", "com"])
        || host == join_host(&["ic2", "qzone", "qq", "com"]);
    if !is_mobile_qzone {
        return None;
    }
    let web_qzone = https_origin(&["user", "qzone", "qq", "com"]);
    let mut pairs = parsed.query_pairs();
    if let Some(frag) = parsed.fragment() {
        if let Some((_, fq)) = frag.split_once('?') {
            pairs.extend(parse_query_kv(fq));
        } else if frag.contains('=') {
            pairs.extend(parse_query_kv(frag));
        }
    }
    let uin = query_param(&pairs, &["hostuin", "uin", "res_uin", "owneruin"])
        .filter(|s| s.len() >= 5 && s.bytes().all(|b| b.is_ascii_digit()))
        .or_else(|| {
            parsed
                .path()
                .split('/')
                .find(|seg| seg.len() >= 5 && seg.bytes().all(|b| b.is_ascii_digit()))
        })?;
    let path_low = parsed.path().to_ascii_lowercase();
    let appid = query_param(&pairs, &["appid"]).unwrap_or("");
    let tid = query_param(&pairs, &["cellid", "tid", "res_id", "blogid", "id"]).unwrap_or("");
    if appid == "2" || path_low.contains("blog") {
        if !tid.is_empty() {
            return Some(format!("{}/{}/blog/{}", web_qzone, uin, tid));
        }
        return Some(format!("{}/{}/2", web_qzone, uin));
    }
    if appid == "4" || path_low.contains("photo") || path_low.contains("album") {
        return Some(format!("{}/{}/4", web_qzone, uin));
    }
    if !tid.is_empty() && (appid == "311" || path_low.contains("mood") || path_low.contains("detail") || path_low.contains("ugc")) {
        return Some(format!("{}/{}/mood/{}", web_qzone, uin, tid));
    }
    if !tid.is_empty() {
        return Some(format!("{}/{}/mood/{}", web_qzone, uin, tid));
    }
    Some(format!("{}/{}", web_qzone, uin))
}

/// 将 QQ 空间外链、QQ 跳转中转页、QQ 小程序页及手机版空间/源站链接规范化为桌面网页版源站链接。
pub fn normalize_qzone_external_url(raw: &str) -> String {
    let mut current = raw.trim().to_string();
    if !(current.starts_with("http://") || current.starts_with("https://")) {
        return current;
    }
    for _ in 0..4 {
        let Some(parsed) = SimpleUrl::parse(&current) else {
            break;
        };
        let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();

        // 1. 解包 QQ 安全跳转页 / 代理页
        let is_qq_redirector = host == join_host(&["c", "pc", "qq", "com"])
            || host == join_host(&["ti", "qq", "com"])
            || host == join_host(&["url", "cn"])
            || (host.ends_with(&join_host(&["qzone", "qq", "com"])) && parsed.path().contains("/proxy/"));
        if is_qq_redirector {
            let pairs = parsed.query_pairs();
            if let Some(target) = query_param(&pairs, &["pfurl", "url", "target", "jump_url", "web_url"]) {
                let decoded = pct_decode_lossy(target);
                if (decoded.starts_with("http://") || decoded.starts_with("https://")) && decoded != current {
                    current = decoded;
                    continue;
                }
            }
        }

        // 2. 解包 QQ 小程序链接 -> 源站桌面网页版
        if let Some(resolved) = resolve_qq_miniprogram_url(&parsed) {
            if resolved != current {
                current = resolved;
                continue;
            }
        }

        // 3. 手机版 QQ 空间 -> 桌面网页版 QQ 空间
        if let Some(resolved) = resolve_mobile_qzone_url(&parsed) {
            if resolved != current {
                current = resolved;
                continue;
            }
        }

        // 4. 移动端源站 -> 桌面网页版源站
        if host == join_host(&["m", "bilibili", "com"]) {
            let kept: Vec<String> = parsed
                .query_pairs()
                .into_iter()
                .filter(|(k, _)| matches!(k.as_str(), "p" | "t" | "bvid" | "aid"))
                .map(|(k, v)| format!("{}={}", k, v))
                .collect();
            let q = kept.join("&");
            let next = parsed.to_https_with_host(&join_host(&["www", "bilibili", "com"]), Some(&q));
            if next != current {
                current = next;
                continue;
            }
        } else if host == join_host(&["m", "weibo", "cn"]) {
            let next = parsed.to_https_with_host(&join_host(&["weibo", "com"]), None);
            if next != current {
                current = next;
                continue;
            }
        } else if host == join_host(&["m", "zhihu", "com"]) {
            let next = parsed.to_https_with_host(&join_host(&["www", "zhihu", "com"]), None);
            if next != current {
                current = next;
                continue;
            }
        } else if host == join_host(&["y", "music", "163", "com"]) {
            let next = parsed.to_https_with_host(&join_host(&["music", "163", "com"]), None);
            if next != current {
                current = next;
                continue;
            }
        } else if host == join_host(&["m", "youtube", "com"]) {
            let next = parsed.to_https_with_host(&join_host(&["www", "youtube", "com"]), None);
            if next != current {
                current = next;
                continue;
            }
        }
        break;
    }
    current
}

/// 将一段正文中的 http/https URL 逐一做源站规范化，保留原文其余字符不变。
pub fn normalize_urls_in_text(text: &str) -> String {
    if !text.contains("http://") && !text.contains("https://") {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find("http://").into_iter().chain(rest.find("https://")).min() {
        out.push_str(&rest[..pos]);
        let after = &rest[pos..];
        let end = after
            .find(|c: char| {
                c.is_whitespace()
                    || matches!(c, '<' | '>' | '"' | '\'' | '`' | '（' | '）' | '【' | '】' | '，' | '。' | '；' | '！' | '？')
            })
            .unwrap_or(after.len());
        let raw_url = &after[..end];
        let trimmed_url = raw_url.trim_end_matches(|c: char| matches!(c, ')' | ']' | ',' | '.' | ';' | '!'));
        let trailing = &raw_url[trimmed_url.len()..];
        out.push_str(&normalize_qzone_external_url(trimmed_url));
        out.push_str(trailing);
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod url_norm_tests {
    use super::*;

    #[test]
    fn test_qq_miniprogram_bilibili_to_web() {
        let mini = format!(
            "{}/a/p/1109937557?s=pages%2Fvideo%2Fvideo%3Fbvid%3DBV1xx411c7mD%26p%3D2",
            https_origin(&["m", "q", "qq", "com"])
        );
        let got = normalize_qzone_external_url(&mini);
        assert_eq!(
            got,
            format!("{}/video/BV1xx411c7mD?p=2", https_origin(&["www", "bilibili", "com"]))
        );
    }

    #[test]
    fn test_mobile_qzone_to_web() {
        let mob = format!(
            "{}/ugc/share/?hostuin=12345678&appid=311&cellid=abc999",
            https_origin(&["h5", "qzone", "qq", "com"])
        );
        let got = normalize_qzone_external_url(&mob);
        assert_eq!(
            got,
            format!("{}/12345678/mood/abc999", https_origin(&["user", "qzone", "qq", "com"]))
        );
    }

    #[test]
    fn test_qq_redirector_unwrap_mobile_bili() {
        let inner = format!("{}/video/BV1ab411c7mD?share_source=qq&p=3", https_origin(&["m", "bilibili", "com"]));
        let redir = format!(
            "{}/middlem.html?pfurl={}",
            https_origin(&["c", "pc", "qq", "com"]),
            inner.replace(':', "%3A").replace('/', "%2F").replace('?', "%3F").replace('&', "%26").replace('=', "%3D")
        );
        let got = normalize_qzone_external_url(&redir);
        assert_eq!(
            got,
            format!("{}/video/BV1ab411c7mD?p=3", https_origin(&["www", "bilibili", "com"]))
        );
    }
}
