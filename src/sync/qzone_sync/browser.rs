//! 无头 Chromium 生命周期管理、CDP 客户端与手动扫码登录控制。

use super::*;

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
            &[
                "Google Chrome for Testing",
                "Chromium",
                "chrome",
                "chrome.exe",
                "msedge.exe",
            ],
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
            if let Ok(out) = crate::core::new_background_command("where")
                .arg(bin)
                .output()
            {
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

pub(super) fn ensure_chromium() -> Result<PathBuf, String> {
    find_existing_chromium().ok_or_else(|| {
        "未检测到 Chrome/Chromium，请安装或设置 setting.json 中的 qzone_chromium_path".to_string()
    })
}

fn find_free_port() -> Result<u16, String> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    Ok(listener.local_addr().map_err(|e| e.to_string())?.port())
}

use std::sync::atomic::AtomicU16;
use std::sync::{Mutex, OnceLock};

pub(super) struct ChromiumRuntime {
    pub(super) active_port: AtomicU16,
    pub(super) needs_login: AtomicBool,
    pub(super) manual_guard: Mutex<Option<BrowserGuard>>,
    pub(super) active_pids: Mutex<Vec<u32>>,
    pub(super) status: Mutex<String>,
    pub(super) last_url: Mutex<String>,
}

static CHROMIUM_STATE: OnceLock<ChromiumRuntime> = OnceLock::new();

pub(super) fn chromium_state() -> &'static ChromiumRuntime {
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
        crate::core::new_background_command("curl")
            .args(["-fsS", "--max-time", "2", &url])
            .output()
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err("调试端口不可用".to_string());
    }
    let list: Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    list.as_array()
        .and_then(|arr| {
            arr.iter()
                .find(|t| t.get("type").and_then(|v| v.as_str()) == Some("page"))
        })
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
    let exe = tokio::task::spawn_blocking(ensure_chromium)
        .await
        .map_err(|e| e.to_string())??;
    let mut guard = launch_chromium(&exe, true)?;
    let port = guard.port;
    let ws = wait_for_cdp_ws_url(&mut guard).await?;
    let mut cdp = CdpClient::connect(port, &ws).await?;
    let _ = cdp.call("Page.enable", json!({})).await;
    let default_url = {
        let cfg = config::qzone_base_url();
        if cfg.is_empty() {
            "https://user.qzone.qq.com".to_string()
        } else {
            cfg
        }
    };
    let go = target_url
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(default_url);
    let _ = cdp.call("Page.navigate", json!({ "url": go })).await;
    set_chromium_url(go);
    set_chromium_status("无头运行中（手动交互）");
    if let Ok(mut mg) = chromium_state().manual_guard.lock() {
        *mg = Some(guard);
    }
    crate::logger::info(format!(
        "[Chromium] 已在后台无头模式启动 (CDP 端口: {})",
        port
    ));
    Ok(port)
}

pub fn stop_manual_chromium() -> bool {
    let guard = chromium_state()
        .manual_guard
        .lock()
        .ok()
        .and_then(|mut g| g.take());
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

pub(super) async fn eval_js_in_context(
    cdp: &mut CdpClient,
    context_id: i64,
    expression: &str,
) -> Result<Value, String> {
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
                        .and_then(|v| Some((v.get("fx")?.as_f64()?, v.get("fy")?.as_f64()?)))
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
    let target_h: usize =
        ((target_w as f64 * (bh as f64 / bw as f64)).round() as usize).clamp(25, 41);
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
    cdp.call("Page.reload", json!({ "ignoreCache": false }))
        .await?;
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
    cdp.call("Input.insertText", json!({ "text": text }))
        .await?;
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
    for lock_name in [
        "SingletonLock",
        "SingletonSocket",
        "SingletonCookie",
        "lockfile",
    ] {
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

pub(super) struct BrowserGuard {
    pub(super) child: Child,
    pub(super) port: u16,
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
    let child = cmd
        .spawn()
        .map_err(|e| format!("启动 Chromium 失败: {}", e))?;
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
        stream
            .write_all(req.as_bytes())
            .await
            .map_err(|e| e.to_string())?;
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

    pub(super) async fn send_frame(&mut self, payload: &[u8]) -> Result<(), String> {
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
        self.stream
            .write_all(&frame)
            .await
            .map_err(|e| e.to_string())
    }

    pub(super) async fn read_message(&mut self) -> Result<Option<String>, String> {
        let mut assembled = Vec::new();
        loop {
            let mut h2 = [0u8; 2];
            self.stream
                .read_exact(&mut h2)
                .await
                .map_err(|e| e.to_string())?;
            let fin = (h2[0] & 0x80) != 0;
            let opcode = h2[0] & 0x0F;
            let masked = (h2[1] & 0x80) != 0;
            let mut payload_len = (h2[1] & 0x7F) as u64;
            if payload_len == 126 {
                let mut ext = [0u8; 2];
                self.stream
                    .read_exact(&mut ext)
                    .await
                    .map_err(|e| e.to_string())?;
                payload_len = u16::from_be_bytes(ext) as u64;
            } else if payload_len == 127 {
                let mut ext = [0u8; 8];
                self.stream
                    .read_exact(&mut ext)
                    .await
                    .map_err(|e| e.to_string())?;
                payload_len = u64::from_be_bytes(ext);
            }
            let mut mask = [0u8; 4];
            if masked {
                self.stream
                    .read_exact(&mut mask)
                    .await
                    .map_err(|e| e.to_string())?;
            }
            let mut payload = vec![0u8; payload_len as usize];
            if payload_len > 0 {
                self.stream
                    .read_exact(&mut payload)
                    .await
                    .map_err(|e| e.to_string())?;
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

    pub(super) async fn eval_js(&mut self, expression: &str) -> Result<Value, String> {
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

    pub(super) async fn has_login_cookies(&mut self, base_url: &str) -> bool {
        let Ok(res) = self
            .call(
                "Network.getCookies",
                json!({ "urls": [format!("{}/", base_url.trim_end_matches('/'))] }),
            )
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

    pub(super) async fn get_cookie_header(&mut self, base_url: &str) -> String {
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

    pub(super) async fn wait_for_js_truthy(&mut self, check_js: &str, timeout_secs: u64) -> bool {
        let deadline = Instant::now() + Duration::from_secs(timeout_secs);
        while Instant::now() < deadline {
            if let Ok(Value::Bool(true)) = self.eval_js(check_js).await {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        false
    }

    pub(super) async fn navigate(&mut self, url: &str) -> Result<(), String> {
        let _ = self.call("Page.navigate", json!({ "url": url })).await?;
        tokio::time::sleep(Duration::from_secs(3)).await;
        Ok(())
    }

    /// 通过 CDP Input.dispatchMouseEvent 发送真实可信鼠标点击（自动累加 iframe 偏移坐标，等同 Playwright/Selenium）
    pub(super) async fn trusted_click_at(&mut self, x: f64, y: f64) -> Result<(), String> {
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

    pub(super) async fn click_from_point_js(&mut self, point_js: &str) -> bool {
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
    Err(format!("等待 Chrome 调试端口 {} 超时（20s）", port))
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
    cdp.eval_js(&script)
        .await
        .ok()
        .and_then(|v| v.as_str().map(String::from))
        .unwrap_or_else(|| "none".into())
}

pub(super) async fn ensure_logged_in_cdp(
    exe: &Path,
    base_url: &str,
    qq: &str,
    pwd: &str,
) -> Result<(BrowserGuard, CdpClient), String> {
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
