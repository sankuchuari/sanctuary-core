//! # 内置 Web 管理后台模块
//!
//! 提供 `/admin` 控制台页面及 `/api/admin/*` 管理接口，涵盖运行状态监控、实时日志
//! WebSocket、可视化配置文件编辑（`setting.json` / `zone_setting.toml`）、资源文件管理、
//! 手动触发 X / QQ 空间同步及 Chromium 调试会话控制。

use crate::{AppState, config, db, logger, qzone_sync, x_sync};
use axum::{
    Json, Router,
    extract::{
        Multipart, Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::{get, post, put},
};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::{Component, Path, PathBuf},
    sync::OnceLock,
    time::{Duration, Instant, UNIX_EPOCH},
};
use tokio::fs;

const ADMIN_COOKIE_NAME: &str = "sanctuary_admin_token";

static START_INSTANT: OnceLock<Instant> = OnceLock::new();

pub fn init_uptime() {
    let _ = START_INSTANT.get_or_init(Instant::now);
}

fn uptime_secs() -> u64 {
    START_INSTANT.get().map(|i| i.elapsed().as_secs()).unwrap_or(0)
}

fn project_root() -> PathBuf {
    config::app_base_dir()
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/admin", get(admin_page))
        .route("/api/admin/auth", post(api_admin_auth))
        .route("/api/admin/logout", post(api_admin_logout))
        .route("/api/admin/status", get(api_admin_status))
        .route("/api/admin/settings", get(api_admin_get_settings))
        .route("/api/admin/settings/app", put(api_admin_save_app_settings))
        .route("/api/admin/settings/zone", put(api_admin_save_zone_settings))
        .route("/api/admin/logs", get(api_admin_get_logs).delete(api_admin_clear_logs))
        .route("/api/admin/logs/ws", get(api_admin_logs_ws))
        .route("/api/admin/sync/qzone", post(api_admin_sync_qzone))
        .route("/api/admin/sync/x", post(api_admin_sync_x))
        .route("/api/admin/files", get(api_admin_files_list).delete(api_admin_files_delete))
        .route("/api/admin/files/read", get(api_admin_files_read))
        .route("/api/admin/files/write", put(api_admin_files_write))
        .route("/api/admin/files/raw", get(api_admin_files_raw))
        .route("/api/admin/files/mkdir", post(api_admin_files_mkdir))
        .route("/api/admin/files/rename", post(api_admin_files_rename))
        .route(
            "/api/admin/files/upload",
            post(api_admin_files_upload)
                .layer(axum::extract::DefaultBodyLimit::max(config::max_upload_bytes())),
        )
        .route("/api/admin/chromium/status", get(api_admin_chromium_status))
        .route("/api/admin/chromium/start", post(api_admin_chromium_start))
        .route("/api/admin/chromium/stop", post(api_admin_chromium_stop))
        .route("/api/admin/chromium/ws", get(api_admin_chromium_ws))
}

fn extract_cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    let prefix = format!("{}=", name);
    raw.split(';')
        .map(str::trim)
        .find_map(|pair| pair.strip_prefix(&prefix))
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

fn ct_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

const ADMIN_SESSION_TTL: Duration = Duration::from_secs(30 * 24 * 3600);
const MAX_ADMIN_SESSIONS: usize = 64;

fn admin_sessions() -> &'static std::sync::Mutex<std::collections::HashMap<String, Instant>> {
    static SESSIONS: OnceLock<std::sync::Mutex<std::collections::HashMap<String, Instant>>> =
        OnceLock::new();
    SESSIONS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn issue_admin_session() -> String {
    let token = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let now = Instant::now();
    let mut map = admin_sessions().lock().unwrap_or_else(|e| e.into_inner());
    map.retain(|_, exp| *exp > now);
    if map.len() >= MAX_ADMIN_SESSIONS {
        if let Some(oldest_k) = map
            .iter()
            .min_by_key(|(_, exp)| **exp)
            .map(|(k, _)| k.clone())
        {
            map.remove(&oldest_k);
        }
    }
    map.insert(token.clone(), now + ADMIN_SESSION_TTL);
    token
}

fn verify_admin_session(token: &str) -> bool {
    let now = Instant::now();
    let mut map = admin_sessions().lock().unwrap_or_else(|e| e.into_inner());
    map.retain(|_, exp| *exp > now);
    map.keys().any(|k| ct_eq(k, token))
}

fn revoke_admin_session(token: &str) {
    let mut map = admin_sessions().lock().unwrap_or_else(|e| e.into_inner());
    map.retain(|k, _| !ct_eq(k, token));
}

async fn verify_admin(state: &AppState, headers: &HeaderMap) -> bool {
    let secret = config::owner_secret();
    if !secret.is_empty() {
        if let Some(h) = headers.get(config::OWNER_HEADER).and_then(|v| v.to_str().ok()) {
            if ct_eq(h.trim(), secret) {
                return true;
            }
        }
    }
    if let Some(c) = extract_cookie(headers, ADMIN_COOKIE_NAME) {
        if verify_admin_session(c) {
            return true;
        }
    }
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    matches!(
        db::get_user_by_cookie(&state.pool, cookie).await,
        Some(u) if config::is_owner_username(&u.username)
    )
}

fn unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({ "ok": false, "error": "未授权：请先以博主账号登录或输入管理密钥" })),
    )
        .into_response()
}

#[derive(Deserialize)]
struct AdminAuthReq {
    secret: String,
}

async fn api_admin_auth(Json(req): Json<AdminAuthReq>) -> Response {
    let expected = config::owner_secret();
    if expected.is_empty() || !ct_eq(req.secret.trim(), expected) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "ok": false, "error": "管理密钥（owner_secret）不正确" })),
        )
            .into_response();
    }
    let token = issue_admin_session();
    let mut res = Json(json!({ "ok": true })).into_response();
    let val = format!(
        "{}={}; Path=/; HttpOnly; SameSite=Lax; Max-Age=2592000{}",
        ADMIN_COOKIE_NAME,
        token,
        crate::cookie_secure_attr()
    );
    if let Ok(hv) = HeaderValue::from_str(&val) {
        res.headers_mut().insert(header::SET_COOKIE, hv);
    }
    logger::info("[Admin] 管理员通过密钥验证进入后台");
    res
}

async fn api_admin_logout(headers: HeaderMap) -> Response {
    if let Some(c) = extract_cookie(&headers, ADMIN_COOKIE_NAME) {
        revoke_admin_session(c);
    }
    let mut res = Json(json!({ "ok": true })).into_response();
    let val = format!(
        "{}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0{}",
        ADMIN_COOKIE_NAME,
        crate::cookie_secure_attr()
    );
    if let Ok(hv) = HeaderValue::from_str(&val) {
        res.headers_mut().insert(header::SET_COOKIE, hv);
    }
    res
}

async fn admin_page(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !verify_admin(&state, &headers).await {
        return Html(ADMIN_AUTH_HTML).into_response();
    }
    Html(ADMIN_GUI_HTML).into_response()
}

async fn api_admin_status(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !verify_admin(&state, &headers).await {
        return unauthorized();
    }
    let db_dir = project_root().join(config::DATABASE_DIR);
    let sanctuary_db_size = fs::metadata(db_dir.join("sanctuary.db"))
        .await
        .map(|m| m.len())
        .unwrap_or(0);
    let content_db_size = fs::metadata(db_dir.join("zone_content.db"))
        .await
        .map(|m| m.len())
        .unwrap_or(0);

    let moment_cnt: i64 = sqlx::query_as::<_, (i64,)>("SELECT COUNT(*) FROM moments")
        .fetch_one(&state.content_pool)
        .await
        .map(|r| r.0)
        .unwrap_or(0);
    let diary_cnt: i64 = sqlx::query_as::<_, (i64,)>("SELECT COUNT(*) FROM diaries")
        .fetch_one(&state.content_pool)
        .await
        .map(|r| r.0)
        .unwrap_or(0);
    let album_cnt: i64 = sqlx::query_as::<_, (i64,)>("SELECT COUNT(*) FROM albums WHERE COALESCE(is_deleted, 0) = 0")
        .fetch_one(&state.content_pool)
        .await
        .map(|r| r.0)
        .unwrap_or(0);
    let user_cnt: i64 = sqlx::query_as::<_, (i64,)>("SELECT COUNT(*) FROM users")
        .fetch_one(&state.pool)
        .await
        .map(|r| r.0)
        .unwrap_or(0);

    Json(json!({
        "ok": true,
        "pid": std::process::id(),
        "uptime_secs": uptime_secs(),
        "bind_addr": config::bind_addr(),
        "root_dir": project_root().to_string_lossy(),
        "qzone_enabled": config::qzone_sync_enabled(),
        "sanctuary_db_size": sanctuary_db_size,
        "content_db_size": content_db_size,
        "counts": {
            "users": user_cnt,
            "moments": moment_cnt,
            "diaries": diary_cnt,
            "albums": album_cnt,
        },
        "chromium": qzone_sync::chromium_status_json(),
    }))
    .into_response()
}

async fn api_admin_get_settings(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !verify_admin(&state, &headers).await {
        return unauthorized();
    }
    let app = config::load_app_setting_fresh();
    let zone = config::load_zone_setting().await;
    Json(json!({
        "ok": true,
        "app_setting": app,
        "zone_setting": zone,
    }))
    .into_response()
}

async fn api_admin_save_app_settings(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(setting): Json<config::AppSetting>,
) -> Response {
    if !verify_admin(&state, &headers).await {
        return unauthorized();
    }
    let prev = config::load_app_setting_fresh();
    let needs_restart = prev.owner_username.trim() != setting.owner_username.trim()
        || prev.owner_secret.trim() != setting.owner_secret.trim()
        || prev.server_host.trim() != setting.server_host.trim()
        || prev.server_port != setting.server_port
        || prev.enable_ipv6 != setting.enable_ipv6
        || prev.tls_cert_path.trim() != setting.tls_cert_path.trim()
        || prev.tls_key_path.trim() != setting.tls_key_path.trim()
        || prev.max_body_mb != setting.max_body_mb
        || prev.max_upload_mb != setting.max_upload_mb
        || prev.enable_html_minify != setting.enable_html_minify
        || prev.enable_compression != setting.enable_compression
        || prev.ddos_enabled != setting.ddos_enabled
        || prev.ddos_max_concurrent != setting.ddos_max_concurrent
        || prev.ddos_global_max_req != setting.ddos_global_max_req
        || prev.ddos_global_window_secs != setting.ddos_global_window_secs
        || prev.ddos_auth_max_req != setting.ddos_auth_max_req
        || prev.ddos_auth_window_secs != setting.ddos_auth_window_secs
        || prev.ddos_write_max_req != setting.ddos_write_max_req
        || prev.ddos_write_window_secs != setting.ddos_write_window_secs
        || prev.ddos_ban_strikes != setting.ddos_ban_strikes
        || prev.ddos_ban_secs != setting.ddos_ban_secs;
    let text = match serde_json::to_string_pretty(&setting) {
        Ok(t) => t,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "ok": false, "error": format!("序列化配置失败: {}", e) })),
            )
                .into_response();
        }
    };
    let path = config::setting_json_path();
    if let Err(e) = fs::write(&path, text).await {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": format!("写入 setting.json 失败: {}", e) })),
        )
            .into_response();
    }
    logger::info("[Admin] setting.json 已更新保存");
    Json(json!({
        "ok": true,
        "needs_restart": needs_restart,
        "message": if needs_restart {
            "setting.json 已保存；端口/监听/TLS/上传限制/压缩/反DDoS/博主凭据改动需重启服务后生效，其余配置已即时生效"
        } else {
            "setting.json 已保存并即时生效"
        }
    }))
    .into_response()
}

async fn api_admin_save_zone_settings(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(mut setting): Json<config::ZoneSetting>,
) -> Response {
    if !verify_admin(&state, &headers).await {
        return unauthorized();
    }
    setting.socials = setting
        .socials
        .into_iter()
        .filter(|s| !s.url.trim().is_empty())
        .map(|mut s| {
            if s.name.trim().is_empty() {
                let resolved = config::resolve_social_name_from_url(&s.url);
                if !resolved.is_empty() {
                    s.name = resolved;
                }
            }
            s
        })
        .collect();
    if let Err(e) = config::save_zone_setting(&setting).await {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": format!("写入 zone_setting.toml 失败: {}", e) })),
        )
            .into_response();
    }
    logger::info("[Admin] owner_source/zone_setting.toml 已更新保存");
    Json(json!({ "ok": true, "message": "zone_setting.toml 已保存并即时生效" })).into_response()
}

#[derive(Deserialize)]
struct LogQuery {
    #[serde(default)]
    limit: Option<usize>,
}

async fn api_admin_get_logs(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<LogQuery>,
) -> Response {
    if !verify_admin(&state, &headers).await {
        return unauthorized();
    }
    let entries = logger::recent(q.limit.unwrap_or(500));
    Json(json!({ "ok": true, "logs": entries })).into_response()
}

async fn api_admin_clear_logs(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !verify_admin(&state, &headers).await {
        return unauthorized();
    }
    logger::clear();
    Json(json!({ "ok": true })).into_response()
}

async fn api_admin_logs_ws(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Response {
    if !verify_admin(&state, &headers).await {
        return unauthorized();
    }
    ws.on_upgrade(handle_logs_ws).into_response()
}

async fn handle_logs_ws(mut socket: WebSocket) {
    // 先推送历史日志
    let backlog = logger::recent(400);
    if let Ok(text) = serde_json::to_string(&json!({ "type": "backlog", "logs": backlog })) {
        if socket.send(Message::Text(text)).await.is_err() {
            return;
        }
    }
    let mut rx = logger::subscribe();
    loop {
        tokio::select! {
            res = rx.recv() => {
                match res {
                    Ok(entry) => {
                        if let Ok(text) = serde_json::to_string(&json!({ "type": "entry", "entry": entry })) {
                            if socket.send(Message::Text(text)).await.is_err() {
                                break;
                            }
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            }
            msg = socket.recv() => {
                match msg {
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(Message::Ping(p))) => {
                        let _ = socket.send(Message::Pong(p)).await;
                    }
                    _ => {}
                }
            }
        }
    }
}

async fn api_admin_sync_qzone(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !verify_admin(&state, &headers).await {
        return unauthorized();
    }
    if !config::qzone_sync_enabled() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "请先在配置中填写 qq_number、qq_password 与 qzone_base_url" })),
        )
            .into_response();
    }
    if qzone_sync::is_sync_running() {
        return Json(json!({ "ok": false, "error": "QQ 空间同步任务已在运行中" })).into_response();
    }
    let pool = state.content_pool.clone();
    tokio::spawn(async move {
        logger::info("[Admin] 已手动触发 QQ 空间同步任务");
        if let Err(e) = qzone_sync::sync_qzone_content(&pool).await {
            logger::error(format!("[QZone Sync] 手动同步失败: {}", e));
        }
    });
    Json(json!({ "ok": true, "message": "已启动后台 QQ 空间同步，请在「命令行输出」与「Chromium 浏览器」面板查看进度" })).into_response()
}

async fn api_admin_sync_x(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !verify_admin(&state, &headers).await {
        return unauthorized();
    }
    let pool = state.content_pool.clone();
    tokio::spawn(async move {
        logger::info("[Admin] 已手动触发 X 同步任务");
        if let Err(e) = x_sync::sync_owner_x_tweets(&pool).await {
            logger::error(format!("[X Sync] 手动同步失败: {}", e));
        }
    });
    Json(json!({ "ok": true, "message": "已启动后台 X 同步，请在「命令行输出」面板查看结果" })).into_response()
}

// ============================================================
// 文件管理器（严格限制在项目根目录内）
// ============================================================

fn resolve_safe_path(rel: &str) -> Result<(PathBuf, String), String> {
    let root = project_root()
        .canonicalize()
        .map_err(|e| format!("无法解析根目录: {}", e))?;
    let trimmed = rel.trim().trim_start_matches('/').trim_start_matches('\\');
    let mut normalized = PathBuf::new();
    for comp in Path::new(trimmed).components() {
        match comp {
            Component::Normal(p) => normalized.push(p),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err("非法路径：不允许越界访问项目根目录以外的位置".to_string());
            }
        }
    }
    let target = root.join(&normalized);
    if target.exists() {
        let canon = target.canonicalize().map_err(|e| e.to_string())?;
        if !canon.starts_with(&root) {
            return Err("非法路径：符号链接越界".to_string());
        }
        let clean_rel = canon
            .strip_prefix(&root)
            .unwrap_or(Path::new(""))
            .to_string_lossy()
            .replace('\\', "/");
        return Ok((canon, clean_rel));
    }
    // 新建目标：校验其父目录在根目录内
    if let Some(parent) = target.parent() {
        if parent.exists() {
            let p_canon = parent.canonicalize().map_err(|e| e.to_string())?;
            if !p_canon.starts_with(&root) {
                return Err("非法路径：父目录越界".to_string());
            }
        }
    }
    let clean_rel = normalized.to_string_lossy().replace('\\', "/");
    Ok((target, clean_rel))
}

#[derive(Deserialize)]
struct FilePathQuery {
    #[serde(default)]
    path: String,
    #[serde(default)]
    download: Option<u8>,
}

#[derive(Serialize)]
struct FileEntryItem {
    name: String,
    path: String,
    is_dir: bool,
    size: u64,
    modified_ts: i64,
    kind: String,
}

fn classify_file_kind(name: &str, is_dir: bool) -> &'static str {
    if is_dir {
        return "dir";
    }
    let ext = Path::new(name)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "avif" | "ico" | "svg" | "bmp" => "image",
        "mp4" | "mov" | "m4v" | "webm" | "mkv" => "video",
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "ncm" => "audio",
        "json" | "toml" | "md" | "txt" | "log" | "rs" | "js" | "css" | "html" | "yml" | "yaml" | "xml" | "csv" | "gitignore" | "lock" => "text",
        "db" | "db-wal" | "db-shm" | "sqlite" => "db",
        _ => {
            if name.starts_with('.') {
                "text"
            } else {
                "binary"
            }
        }
    }
}

async fn api_admin_files_list(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<FilePathQuery>,
) -> Response {
    if !verify_admin(&state, &headers).await {
        return unauthorized();
    }
    let (dir, rel) = match resolve_safe_path(&q.path) {
        Ok(v) => v,
        Err(e) => return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": e }))).into_response(),
    };
    if !dir.is_dir() {
        return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": "目标不是目录" }))).into_response();
    }
    let mut rd = match fs::read_dir(&dir).await {
        Ok(r) => r,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "ok": false, "error": e.to_string() }))).into_response(),
    };
    let mut items = Vec::new();
    while let Ok(Some(entry)) = rd.next_entry().await {
        let name = entry.file_name().to_string_lossy().to_string();
        let Ok(meta) = entry.metadata().await else { continue };
        let is_dir = meta.is_dir();
        let size = if is_dir { 0 } else { meta.len() };
        let modified_ts = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let item_rel = if rel.is_empty() {
            name.clone()
        } else {
            format!("{}/{}", rel, name)
        };
        items.push(FileEntryItem {
            kind: classify_file_kind(&name, is_dir).to_string(),
            name,
            path: item_rel,
            is_dir,
            size,
            modified_ts,
        });
    }
    items.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Json(json!({ "ok": true, "path": rel, "entries": items })).into_response()
}

async fn api_admin_files_read(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<FilePathQuery>,
) -> Response {
    if !verify_admin(&state, &headers).await {
        return unauthorized();
    }
    let (file_path, rel) = match resolve_safe_path(&q.path) {
        Ok(v) => v,
        Err(e) => return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": e }))).into_response(),
    };
    let Ok(meta) = fs::metadata(&file_path).await else {
        return (StatusCode::NOT_FOUND, Json(json!({ "ok": false, "error": "文件不存在" }))).into_response();
    };
    if !meta.is_file() {
        return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": "目标不是文件" }))).into_response();
    }
    if meta.len() > 2 * 1024 * 1024 {
        return (StatusCode::PAYLOAD_TOO_LARGE, Json(json!({ "ok": false, "error": "文本文件超过 2MB，请直接下载查看" }))).into_response();
    }
    match fs::read(&file_path).await {
        Ok(bytes) => {
            let content = String::from_utf8_lossy(&bytes).to_string();
            Json(json!({ "ok": true, "path": rel, "content": content, "size": meta.len() })).into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "ok": false, "error": e.to_string() }))).into_response(),
    }
}

#[derive(Deserialize)]
struct WriteFileReq {
    path: String,
    content: String,
}

async fn api_admin_files_write(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<WriteFileReq>,
) -> Response {
    if !verify_admin(&state, &headers).await {
        return unauthorized();
    }
    let (file_path, rel) = match resolve_safe_path(&req.path) {
        Ok(v) => v,
        Err(e) => return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": e }))).into_response(),
    };
    if rel.is_empty() {
        return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": "文件路径不能为空" }))).into_response();
    }
    if let Some(parent) = file_path.parent() {
        let _ = fs::create_dir_all(parent).await;
    }
    match fs::write(&file_path, req.content.as_bytes()).await {
        Ok(_) => {
            logger::info(format!("[Admin Files] 已保存文件: {}", rel));
            Json(json!({ "ok": true, "path": rel })).into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "ok": false, "error": e.to_string() }))).into_response(),
    }
}

async fn api_admin_files_raw(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<FilePathQuery>,
) -> Response {
    if !verify_admin(&state, &headers).await {
        return unauthorized();
    }
    let (file_path, _rel) = match resolve_safe_path(&q.path) {
        Ok(v) => v,
        Err(e) => return (StatusCode::BAD_REQUEST, e).into_response(),
    };
    let mut res = crate::serve_static_file_pub(file_path.clone(), &headers).await;
    if q.download == Some(1) {
        let fname = file_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file")
            .replace('"', "_");
        if let Ok(hv) = HeaderValue::from_str(&format!("attachment; filename=\"{}\"", fname)) {
            res.headers_mut().insert(header::CONTENT_DISPOSITION, hv);
        }
    }
    res
}

#[derive(Deserialize)]
struct MkdirReq {
    path: String,
}

async fn api_admin_files_mkdir(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<MkdirReq>,
) -> Response {
    if !verify_admin(&state, &headers).await {
        return unauthorized();
    }
    let (target, rel) = match resolve_safe_path(&req.path) {
        Ok(v) => v,
        Err(e) => return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": e }))).into_response(),
    };
    if rel.is_empty() {
        return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": "目录名不能为空" }))).into_response();
    }
    match fs::create_dir_all(&target).await {
        Ok(_) => {
            logger::info(format!("[Admin Files] 已创建目录: {}", rel));
            Json(json!({ "ok": true, "path": rel })).into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "ok": false, "error": e.to_string() }))).into_response(),
    }
}

#[derive(Deserialize)]
struct RenameReq {
    from: String,
    to: String,
}

async fn api_admin_files_rename(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<RenameReq>,
) -> Response {
    if !verify_admin(&state, &headers).await {
        return unauthorized();
    }
    let (src, src_rel) = match resolve_safe_path(&req.from) {
        Ok(v) => v,
        Err(e) => return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": e }))).into_response(),
    };
    let (dst, dst_rel) = match resolve_safe_path(&req.to) {
        Ok(v) => v,
        Err(e) => return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": e }))).into_response(),
    };
    if src_rel.is_empty() || dst_rel.is_empty() {
        return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": "路径不能为空" }))).into_response();
    }
    if let Some(parent) = dst.parent() {
        let _ = fs::create_dir_all(parent).await;
    }
    match fs::rename(&src, &dst).await {
        Ok(_) => {
            logger::info(format!("[Admin Files] 已重命名: {} -> {}", src_rel, dst_rel));
            Json(json!({ "ok": true })).into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "ok": false, "error": e.to_string() }))).into_response(),
    }
}

async fn api_admin_files_delete(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<FilePathQuery>,
) -> Response {
    if !verify_admin(&state, &headers).await {
        return unauthorized();
    }
    let (target, rel) = match resolve_safe_path(&q.path) {
        Ok(v) => v,
        Err(e) => return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": e }))).into_response(),
    };
    if rel.is_empty() {
        return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": "不允许删除项目根目录" }))).into_response();
    }
    let res = if target.is_dir() {
        fs::remove_dir_all(&target).await
    } else {
        fs::remove_file(&target).await
    };
    match res {
        Ok(_) => {
            logger::warn(format!("[Admin Files] 已删除: {}", rel));
            Json(json!({ "ok": true })).into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "ok": false, "error": e.to_string() }))).into_response(),
    }
}

async fn api_admin_files_upload(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<FilePathQuery>,
    mut multipart: Multipart,
) -> Response {
    if !verify_admin(&state, &headers).await {
        return unauthorized();
    }
    let (dir, dir_rel) = match resolve_safe_path(&q.path) {
        Ok(v) => v,
        Err(e) => return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": e }))).into_response(),
    };
    if !dir.is_dir() {
        return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": "目标不是目录" }))).into_response();
    }
    let mut saved = Vec::new();
    while let Ok(Some(field)) = multipart.next_field().await {
        let orig_name = field.file_name().unwrap_or("upload.bin").to_string();
        let safe_name = orig_name
            .replace(['/', '\\'], "_")
            .trim_start_matches('.')
            .to_string();
        let fname = if safe_name.is_empty() {
            "upload.bin".to_string()
        } else {
            safe_name
        };
        let bytes = match field.bytes().await {
            Ok(b) => b,
            Err(e) => return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": e.to_string() }))).into_response(),
        };
        let dest = dir.join(&fname);
        if let Err(e) = fs::write(&dest, &bytes).await {
            return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "ok": false, "error": e.to_string() }))).into_response();
        }
        saved.push(fname);
    }
    logger::info(format!("[Admin Files] 上传 {} 个文件到 /{}", saved.len(), dir_rel));
    Json(json!({ "ok": true, "files": saved })).into_response()
}

// ============================================================
// 内置无头 Chromium 实时画面与远程交互桥接
// ============================================================

async fn api_admin_chromium_status(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !verify_admin(&state, &headers).await {
        return unauthorized();
    }
    Json(json!({ "ok": true, "chromium": qzone_sync::chromium_status_json() })).into_response()
}

#[derive(Deserialize, Default)]
struct ChromiumStartReq {
    #[serde(default)]
    url: Option<String>,
}

async fn api_admin_chromium_start(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<ChromiumStartReq>,
) -> Response {
    if !verify_admin(&state, &headers).await {
        return unauthorized();
    }
    match qzone_sync::start_manual_chromium(req.url).await {
        Ok(port) => Json(json!({
            "ok": true,
            "port": port,
            "chromium": qzone_sync::chromium_status_json()
        }))
        .into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({ "ok": false, "error": e }))).into_response(),
    }
}

async fn api_admin_chromium_stop(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !verify_admin(&state, &headers).await {
        return unauthorized();
    }
    let stopped = qzone_sync::stop_manual_chromium();
    Json(json!({
        "ok": true,
        "stopped": stopped,
        "chromium": qzone_sync::chromium_status_json()
    }))
    .into_response()
}

async fn api_admin_chromium_ws(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Response {
    if !verify_admin(&state, &headers).await {
        return unauthorized();
    }
    ws.on_upgrade(handle_chromium_ws).into_response()
}

async fn handle_chromium_ws(mut socket: WebSocket) {
    let mut connected_port: u16 = 0;
    let mut cdp: Option<qzone_sync::CdpClient> = None;
    let mut frame_tick = tokio::time::interval(Duration::from_millis(260));
    let mut meta_tick = tokio::time::interval(Duration::from_millis(1200));

    loop {
        tokio::select! {
            _ = meta_tick.tick() => {
                let active = qzone_sync::get_active_cdp_port();
                if active != connected_port {
                    cdp = None;
                    connected_port = active;
                }
                if active != 0 && cdp.is_none() {
                    if let Ok(ws_url) = qzone_sync::get_cdp_ws_url_once(active).await {
                        if let Ok(mut client) = qzone_sync::CdpClient::connect(active, &ws_url).await {
                            let _ = client.call("Page.enable", json!({})).await;
                            cdp = Some(client);
                        }
                    }
                }
                let mut status_val = qzone_sync::chromium_status_json();
                if let Some(client) = cdp.as_mut() {
                    if let Ok(nav) = client.call("Page.getNavigationHistory", json!({})).await {
                        let idx = nav.get("currentIndex").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                        if let Some(entry) = nav.get("entries").and_then(|v| v.as_array()).and_then(|a| a.get(idx)) {
                            if let Some(u) = entry.get("url").and_then(|v| v.as_str()) {
                                status_val["url"] = json!(u);
                                qzone_sync::set_chromium_url(u);
                            }
                            if let Some(t) = entry.get("title").and_then(|v| v.as_str()) {
                                status_val["title"] = json!(t);
                            }
                        }
                    }
                }
                status_val["type"] = json!("meta");
                if socket.send(Message::Text(status_val.to_string())).await.is_err() {
                    break;
                }
            }
            _ = frame_tick.tick() => {
                let active = qzone_sync::get_active_cdp_port();
                if active == 0 {
                    cdp = None;
                    connected_port = 0;
                    continue;
                }
                if active != connected_port {
                    cdp = None;
                    connected_port = active;
                }
                if cdp.is_none() {
                    if let Ok(ws_url) = qzone_sync::get_cdp_ws_url_once(active).await {
                        if let Ok(mut client) = qzone_sync::CdpClient::connect(active, &ws_url).await {
                            let _ = client.call("Page.enable", json!({})).await;
                            cdp = Some(client);
                        }
                    }
                }
                if let Some(client) = cdp.as_mut() {
                    match client.call(
                        "Page.captureScreenshot",
                        json!({ "format": "jpeg", "quality": 65, "fromSurface": true }),
                    ).await {
                        Ok(res) => {
                            if let Some(b64) = res.get("data").and_then(|v| v.as_str()) {
                                if let Ok(bytes) = BASE64.decode(b64) {
                                    if socket.send(Message::Binary(bytes)).await.is_err() {
                                        break;
                                    }
                                }
                            }
                        }
                        Err(_) => {
                            cdp = None;
                        }
                    }
                }
            }
            msg = socket.recv() => {
                let Some(Ok(msg)) = msg else { break };
                match msg {
                    Message::Close(_) => break,
                    Message::Ping(p) => {
                        let _ = socket.send(Message::Pong(p)).await;
                    }
                    Message::Text(txt) => {
                        let Ok(cmd) = serde_json::from_str::<Value>(&txt) else { continue };
                        let Some(client) = cdp.as_mut() else { continue };
                        let ctype = cmd.get("type").and_then(|v| v.as_str()).unwrap_or("");
                        match ctype {
                            "mouse" => {
                                let action = cmd.get("action").and_then(|v| v.as_str()).unwrap_or("");
                                let x = cmd.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0);
                                let y = cmd.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0);
                                match action {
                                    "move" => {
                                        let _ = client.call("Input.dispatchMouseEvent", json!({
                                            "type": "mouseMoved", "x": x, "y": y
                                        })).await;
                                    }
                                    "down" => {
                                        let btn = cmd.get("button").and_then(|v| v.as_str()).unwrap_or("left");
                                        let clicks = cmd.get("clickCount").and_then(|v| v.as_i64()).unwrap_or(1);
                                        let _ = client.call("Input.dispatchMouseEvent", json!({
                                            "type": "mousePressed", "x": x, "y": y, "button": btn, "clickCount": clicks
                                        })).await;
                                    }
                                    "up" => {
                                        let btn = cmd.get("button").and_then(|v| v.as_str()).unwrap_or("left");
                                        let clicks = cmd.get("clickCount").and_then(|v| v.as_i64()).unwrap_or(1);
                                        let _ = client.call("Input.dispatchMouseEvent", json!({
                                            "type": "mouseReleased", "x": x, "y": y, "button": btn, "clickCount": clicks
                                        })).await;
                                    }
                                    "wheel" => {
                                        let dx = cmd.get("deltaX").and_then(|v| v.as_f64()).unwrap_or(0.0);
                                        let dy = cmd.get("deltaY").and_then(|v| v.as_f64()).unwrap_or(0.0);
                                        let _ = client.call("Input.dispatchMouseEvent", json!({
                                            "type": "mouseWheel", "x": x, "y": y, "deltaX": dx, "deltaY": dy
                                        })).await;
                                    }
                                    _ => {}
                                }
                            }
                            "key" => {
                                let action = cmd.get("action").and_then(|v| v.as_str()).unwrap_or("down");
                                let key = cmd.get("key").and_then(|v| v.as_str()).unwrap_or("");
                                let code = cmd.get("code").and_then(|v| v.as_str()).unwrap_or("");
                                let text = cmd.get("text").and_then(|v| v.as_str()).unwrap_or("");
                                let vk = cmd.get("keyCode").and_then(|v| v.as_i64()).unwrap_or(0);
                                let mods = cmd.get("modifiers").and_then(|v| v.as_i64()).unwrap_or(0);
                                let ev_type = if action == "up" { "keyUp" } else { "keyDown" };
                                let mut params = json!({
                                    "type": ev_type,
                                    "key": key,
                                    "code": code,
                                    "windowsVirtualKeyCode": vk,
                                    "nativeVirtualKeyCode": vk,
                                    "modifiers": mods,
                                });
                                if !text.is_empty() && action != "up" {
                                    params["text"] = json!(text);
                                }
                                let _ = client.call("Input.dispatchKeyEvent", params).await;
                            }
                            "insert_text" => {
                                if let Some(t) = cmd.get("text").and_then(|v| v.as_str()) {
                                    let _ = client.call("Input.insertText", json!({ "text": t })).await;
                                }
                            }
                            "nav" => {
                                let action = cmd.get("action").and_then(|v| v.as_str()).unwrap_or("");
                                match action {
                                    "goto" => {
                                        if let Some(u) = cmd.get("url").and_then(|v| v.as_str()) {
                                            let url = if u.starts_with("http://") || u.starts_with("https://") || u == "about:blank" {
                                                u.to_string()
                                            } else {
                                                format!("https://{}", u)
                                            };
                                            let _ = client.call("Page.navigate", json!({ "url": url })).await;
                                            qzone_sync::set_chromium_url(&url);
                                        }
                                    }
                                    "reload" => {
                                        let _ = client.call("Page.reload", json!({})).await;
                                    }
                                    "back" => {
                                        if let Ok(nav) = client.call("Page.getNavigationHistory", json!({})).await {
                                            let idx = nav.get("currentIndex").and_then(|v| v.as_i64()).unwrap_or(0);
                                            if idx > 0 {
                                                if let Some(id) = nav.get("entries").and_then(|v| v.as_array()).and_then(|a| a.get((idx - 1) as usize)).and_then(|e| e.get("id")).and_then(|v| v.as_i64()) {
                                                    let _ = client.call("Page.navigateToHistoryEntry", json!({ "entryId": id })).await;
                                                }
                                            }
                                        }
                                    }
                                    "forward" => {
                                        if let Ok(nav) = client.call("Page.getNavigationHistory", json!({})).await {
                                            let idx = nav.get("currentIndex").and_then(|v| v.as_i64()).unwrap_or(0);
                                            if let Some(arr) = nav.get("entries").and_then(|v| v.as_array()) {
                                                if (idx + 1) < arr.len() as i64 {
                                                    if let Some(id) = arr.get((idx + 1) as usize).and_then(|e| e.get("id")).and_then(|v| v.as_i64()) {
                                                        let _ = client.call("Page.navigateToHistoryEntry", json!({ "entryId": id })).await;
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    _ => {}
                                }
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

const ADMIN_AUTH_HTML: &str = r#"<!DOCTYPE html>
<html lang="zh-CN">
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Sanctuary 服务端后台 · 身份验证</title>
<style>
  :root { color-scheme: dark; }
  * { box-sizing: border-box; margin: 0; padding: 0; }
  body {
    min-height: 100vh; display: flex; align-items: center; justify-content: center;
    background: radial-gradient(circle at 20% 20%, #1d2436 0%, #0d1017 55%);
    color: #e6eaf2; font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", "PingFang SC", sans-serif;
  }
  .card {
    width: 390px; max-width: 92vw; padding: 32px; border-radius: 18px;
    background: rgba(22, 26, 36, 0.92); border: 1px solid rgba(255,255,255,0.09);
    box-shadow: 0 24px 60px rgba(0,0,0,0.45);
  }
  h1 { font-size: 20px; font-weight: 600; margin-bottom: 6px; }
  p { font-size: 13px; color: #96a0b5; margin-bottom: 20px; line-height: 1.5; }
  label { display: block; font-size: 12px; color: #aab4c8; margin-bottom: 6px; }
  input {
    width: 100%; padding: 11px 13px; border-radius: 10px;
    background: #0f121a; border: 1px solid rgba(255,255,255,0.12);
    color: #fff; font-size: 14px; outline: none; margin-bottom: 14px;
  }
  input:focus { border-color: #8ab4f8; }
  button {
    width: 100%; padding: 11px; border-radius: 10px; border: none;
    background: #8ab4f8; color: #0c1220; font-size: 14px; font-weight: 600; cursor: pointer;
  }
  button:hover { background: #a3c5fa; }
  .alt {
    margin-top: 16px; text-align: center; font-size: 13px; color: #8c96ab;
  }
  .alt a { color: #8ab4f8; text-decoration: none; }
  .err { color: #ff8a80; font-size: 12px; min-height: 18px; margin-bottom: 8px; }
</style>
</head>
<body>
  <div class="card">
    <h1>Sanctuary 服务端后台</h1>
    <p>请输入 <code>setting.json</code> 中的 <code>owner_secret</code> 解锁，或先使用博主账号登录主站。</p>
    <form id="f">
      <label for="secret">管理密钥 (owner_secret)</label>
      <input id="secret" type="password" placeholder="输入管理密钥..." autocomplete="current-password" required>
      <div class="err" id="err"></div>
      <button type="submit">进入控制台</button>
    </form>
    <div class="alt"><a href="/login">前往主站账号登录 &rarr;</a></div>
  </div>
<script>
document.getElementById('f').addEventListener('submit', async (e) => {
  e.preventDefault();
  const err = document.getElementById('err');
  err.textContent = '';
  const secret = document.getElementById('secret').value;
  try {
    const res = await fetch('/api/admin/auth', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ secret })
    });
    const data = await res.json();
    if (res.ok && data.ok) {
      location.reload();
    } else {
      err.textContent = data.error || '验证失败';
    }
  } catch (ex) {
    err.textContent = '请求失败: ' + ex;
  }
});
</script>
</body>
</html>
"#;

const ADMIN_GUI_HTML: &str = r##"<!DOCTYPE html>
<html lang="zh-CN">
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Sanctuary 服务端控制台</title>
<style>
  :root {
    color-scheme: dark;
    --bg: #0c0f15;
    --surface: #141822;
    --surface-2: #1b2130;
    --border: rgba(255,255,255,0.08);
    --text: #e6eaf2;
    --muted: #8c96ab;
    --accent: #8ab4f8;
    --accent-dim: rgba(138,180,248,0.14);
    --ok: #7bd88f;
    --warn: #ffd166;
    --err: #ff7b7b;
    --mono: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
  }
  * { box-sizing: border-box; margin: 0; padding: 0; }
  html, body { height: 100%; background: var(--bg); color: var(--text); font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", "PingFang SC", sans-serif; font-size: 14px; }
  body { display: flex; overflow: hidden; }

  /* Sidebar */
  .sidebar {
    width: 224px; min-width: 224px; background: var(--surface);
    border-right: 1px solid var(--border); display: flex; flex-direction: column; padding: 16px 12px;
  }
  .brand { display: flex; align-items: center; gap: 10px; padding: 8px 10px 18px; border-bottom: 1px solid var(--border); margin-bottom: 12px; }
  .brand-dot { width: 10px; height: 10px; border-radius: 50%; background: var(--ok); box-shadow: 0 0 10px rgba(123,216,143,0.6); }
  .brand h1 { font-size: 15px; font-weight: 600; letter-spacing: 0.2px; }
  .brand small { display: block; font-size: 11px; color: var(--muted); }
  .nav-btn {
    width: 100%; display: flex; align-items: center; justify-content: space-between; gap: 8px;
    padding: 10px 12px; margin-bottom: 4px; border-radius: 10px; border: none; background: transparent;
    color: var(--muted); font-size: 13.5px; cursor: pointer; text-align: left; transition: all .15s;
  }
  .nav-btn:hover { background: rgba(255,255,255,0.04); color: var(--text); }
  .nav-btn.active { background: var(--accent-dim); color: var(--accent); font-weight: 600; }
  .badge {
    font-size: 10px; padding: 2px 6px; border-radius: 99px; font-weight: 600;
    background: rgba(255,255,255,0.08); color: var(--muted);
  }
  .badge.warn { background: rgba(255,209,102,0.2); color: var(--warn); animation: pulse 1.5s infinite; }
  .badge.ok { background: rgba(123,216,143,0.18); color: var(--ok); }
  @keyframes pulse { 0%,100% { opacity: 1; } 50% { opacity: .45; } }
  .sidebar-foot { margin-top: auto; padding-top: 12px; border-top: 1px solid var(--border); display: flex; flex-direction: column; gap: 6px; }
  .foot-link {
    display: block; padding: 8px 10px; border-radius: 8px; color: var(--muted); text-decoration: none;
    font-size: 12.5px; text-align: center; border: 1px solid var(--border); background: transparent; cursor: pointer;
  }
  .foot-link:hover { color: var(--text); border-color: rgba(255,255,255,0.18); }

  /* Main */
  .main { flex: 1; display: flex; flex-direction: column; overflow: hidden; }
  .topbar {
    height: 52px; min-height: 52px; padding: 0 20px; display: flex; align-items: center; justify-content: space-between;
    border-bottom: 1px solid var(--border); background: rgba(20,24,34,0.7); backdrop-filter: blur(8px);
  }
  .topbar-title { font-size: 15px; font-weight: 600; }
  .topbar-actions { display: flex; align-items: center; gap: 8px; }
  .content { flex: 1; overflow-y: auto; padding: 20px; }
  .tab-pane { display: none; height: 100%; }
  .tab-pane.active { display: flex; flex-direction: column; }

  /* Buttons & Inputs */
  .btn {
    padding: 7px 14px; border-radius: 8px; border: 1px solid var(--border);
    background: var(--surface-2); color: var(--text); font-size: 12.5px; cursor: pointer; transition: all .15s;
  }
  .btn:hover { border-color: rgba(255,255,255,0.22); }
  .btn.primary { background: var(--accent); color: #0c1220; border-color: transparent; font-weight: 600; }
  .btn.primary:hover { background: #a3c5fa; }
  .btn.danger { background: rgba(255,123,123,0.12); color: var(--err); border-color: rgba(255,123,123,0.25); }
  .btn.danger:hover { background: rgba(255,123,123,0.22); }
  .btn.sm { padding: 5px 10px; font-size: 12px; }
  input[type=text], input[type=password], input[type=number], select, textarea {
    background: #0d1018; border: 1px solid var(--border); color: var(--text);
    border-radius: 8px; padding: 8px 10px; font-size: 13px; outline: none; font-family: inherit;
  }
  input:focus, select:focus, textarea:focus { border-color: var(--accent); }

  /* Cards & Grid */
  .grid-4 { display: grid; grid-template-columns: repeat(auto-fit, minmax(190px, 1fr)); gap: 14px; margin-bottom: 18px; }
  .card { background: var(--surface); border: 1px solid var(--border); border-radius: 14px; padding: 16px; }
  .stat-label { font-size: 12px; color: var(--muted); margin-bottom: 6px; }
  .stat-value { font-size: 22px; font-weight: 600; font-family: var(--mono); }
  .stat-sub { font-size: 11.5px; color: var(--muted); margin-top: 4px; }
  .banner {
    padding: 12px 16px; border-radius: 12px; margin-bottom: 16px; display: flex; align-items: center; justify-content: space-between;
    background: rgba(255,209,102,0.12); border: 1px solid rgba(255,209,102,0.35); color: var(--warn); font-size: 13px;
  }
  .hidden { display: none !important; }

  /* Settings */
  .subtabs { display: flex; gap: 6px; margin-bottom: 14px; }
  .form-grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(280px, 1fr)); gap: 14px; }
  .field { display: flex; flex-direction: column; gap: 6px; }
  .field label { font-size: 12px; color: var(--muted); }
  .field small { font-size: 11px; color: #6c768b; }
  .pwd-wrap { display: flex; gap: 6px; }
  .pwd-wrap input { flex: 1; }
  .social-row { display: flex; gap: 8px; margin-bottom: 8px; }
  .social-row input { flex: 1; }

  /* Logs */
  .log-toolbar { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; margin-bottom: 10px; }
  .log-box {
    flex: 1; min-height: 360px; background: #090b10; border: 1px solid var(--border);
    border-radius: 12px; padding: 12px; overflow-y: auto; font-family: var(--mono); font-size: 12.2px; line-height: 1.55;
  }
  .log-line { display: flex; gap: 10px; padding: 1.5px 4px; border-radius: 4px; word-break: break-all; }
  .log-line:hover { background: rgba(255,255,255,0.03); }
  .log-time { color: #5f697d; flex-shrink: 0; }
  .log-lvl { flex-shrink: 0; font-weight: 700; width: 44px; }
  .lvl-INFO { color: var(--accent); }
  .lvl-WARN { color: var(--warn); }
  .lvl-ERROR { color: var(--err); }
  .log-msg { color: #d8dee9; white-space: pre-wrap; }

  /* Files */
  .files-layout { flex: 1; display: grid; grid-template-columns: minmax(320px, 1.1fr) minmax(320px, 1fr); gap: 14px; min-height: 0; }
  @media (max-width: 980px) { .files-layout { grid-template-columns: 1fr; } }
  .files-panel { background: var(--surface); border: 1px solid var(--border); border-radius: 12px; display: flex; flex-direction: column; overflow: hidden; min-height: 420px; }
  .files-bar { padding: 10px 12px; border-bottom: 1px solid var(--border); display: flex; align-items: center; gap: 6px; flex-wrap: wrap; }
  .crumb { font-family: var(--mono); font-size: 12px; color: var(--muted); flex: 1; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .file-list { flex: 1; overflow-y: auto; padding: 6px; }
  .file-row {
    display: flex; align-items: center; justify-content: space-between; gap: 10px;
    padding: 8px 10px; border-radius: 8px; cursor: pointer; font-size: 13px;
  }
  .file-row:hover { background: rgba(255,255,255,0.04); }
  .file-row.selected { background: var(--accent-dim); color: var(--accent); }
  .file-left { display: flex; align-items: center; gap: 8px; min-width: 0; flex: 1; }
  .file-name { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .file-meta { font-size: 11px; color: var(--muted); font-family: var(--mono); white-space: nowrap; }
  .file-preview-body { flex: 1; display: flex; flex-direction: column; padding: 12px; overflow: auto; gap: 10px; }
  .file-editor { flex: 1; width: 100%; min-height: 300px; font-family: var(--mono); font-size: 12.5px; line-height: 1.5; resize: none; }
  .media-preview { max-width: 100%; max-height: 60vh; border-radius: 10px; background: #000; align-self: center; }

  /* Chromium */
  .chr-toolbar { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; margin-bottom: 10px; }
  .chr-url { flex: 1; min-width: 200px; font-family: var(--mono); font-size: 12.5px; }
  .chr-stage {
    flex: 1; min-height: 420px; background: #06080c; border: 1px solid var(--border);
    border-radius: 12px; display: flex; align-items: center; justify-content: center; position: relative; overflow: hidden;
  }
  .chr-viewport {
    max-width: 100%; max-height: 100%; width: auto; height: auto; display: block;
    cursor: crosshair; outline: none; user-select: none; -webkit-user-drag: none;
    border-radius: 4px; background: #111;
  }
  .chr-empty { text-align: center; color: var(--muted); line-height: 1.8; font-size: 13px; }
  .chr-ime-bar { display: flex; gap: 8px; margin-top: 8px; align-items: center; }
  .chr-ime-bar input { flex: 1; }
  .toast {
    position: fixed; right: 20px; bottom: 20px; padding: 10px 16px; border-radius: 10px;
    background: #1f293d; border: 1px solid rgba(138,180,248,0.4); color: var(--text);
    font-size: 13px; box-shadow: 0 12px 30px rgba(0,0,0,0.4); z-index: 9999; display: none;
  }
</style>
</head>
<body>
  <aside class="sidebar">
    <div class="brand">
      <div class="brand-dot" id="srvDot"></div>
      <div>
        <h1>Sanctuary 后台</h1>
        <small id="srvAddr">本地服务控制台</small>
      </div>
    </div>
    <button class="nav-btn active" data-tab="overview">概览与状态 <span class="badge ok" id="bdgUp">运行中</span></button>
    <button class="nav-btn" data-tab="settings">服务器配置</button>
    <button class="nav-btn" data-tab="logs">命令行输出 <span class="badge" id="bdgLog">0</span></button>
    <button class="nav-btn" data-tab="files">文件管理</button>
    <button class="nav-btn" data-tab="chromium">Chromium 浏览器 <span class="badge" id="bdgChr">未运行</span></button>

    <div class="sidebar-foot">
      <a class="foot-link" href="/" target="_blank">打开主站前台 ↗</a>
      <button class="foot-link" onclick="adminLogout()">锁定后台</button>
    </div>
  </aside>

  <main class="main">
    <header class="topbar">
      <div class="topbar-title" id="pageTitle">概览与状态</div>
      <div class="topbar-actions">
        <button class="btn sm" onclick="triggerSync('qzone')">同步 QQ 空间</button>
        <button class="btn sm" onclick="triggerSync('x')">同步 X</button>
        <button class="btn sm" onclick="refreshStatus()">刷新状态</button>
      </div>
    </header>

    <div class="content">
      <div class="banner hidden" id="loginBanner">
        <span>⚠ QQ 空间同步需要完成扫码或验证码验证（已内置，不再弹出独立窗口）。</span>
        <button class="btn primary sm" onclick="switchTab('chromium')">前往 Chromium 完成验证</button>
      </div>

      <!-- 概览 -->
      <section class="tab-pane active" id="tab-overview">
        <div class="grid-4">
          <div class="card"><div class="stat-label">运行时长</div><div class="stat-value" id="stUptime">--</div><div class="stat-sub" id="stPid">PID --</div></div>
          <div class="card"><div class="stat-label">内容统计</div><div class="stat-value" id="stContent">--</div><div class="stat-sub" id="stUsers">访客 --</div></div>
          <div class="card"><div class="stat-label">数据库体积</div><div class="stat-value" id="stDb">--</div><div class="stat-sub">zone_source/database/</div></div>
          <div class="card"><div class="stat-label">内置 Chromium</div><div class="stat-value" style="font-size:15px" id="stChrState">未运行</div><div class="stat-sub" id="stChrUrl">--</div></div>
        </div>
        <div class="card">
          <div class="stat-label" style="margin-bottom:10px">项目目录与快速操作</div>
          <div style="font-family:var(--mono);font-size:12px;color:var(--muted);margin-bottom:14px" id="stRoot">--</div>
          <div style="display:flex;gap:10px;flex-wrap:wrap">
            <button class="btn primary" onclick="switchTab('settings')">修改配置 (setting.json / zone_setting.toml)</button>
            <button class="btn" onclick="switchTab('logs')">查看实时命令行输出</button>
            <button class="btn" onclick="switchTab('files')">管理服务器文件</button>
            <button class="btn" onclick="switchTab('chromium')">打开内置 Chromium</button>
          </div>
        </div>
      </section>

      <!-- 配置设置 -->
      <section class="tab-pane" id="tab-settings">
        <div class="subtabs">
          <button class="btn primary sm" id="btnSubApp" onclick="switchCfgSub('app')">setting.json (服务与同步)</button>
          <button class="btn sm" id="btnSubZone" onclick="switchCfgSub('zone')">zone_setting.toml (空间展示)</button>
        </div>

        <div class="card" id="cfgAppCard" style="overflow-y:auto">
          <div class="form-grid">
            <div class="field"><label>site_url (站点公开地址)</label><input id="cfg_site_url" type="text"><small>留空则按请求 Host 推导</small></div>
            <div class="field"><label>server_host (监听地址)</label><input id="cfg_server_host" type="text"><small>默认 0.0.0.0，重启生效</small></div>
            <div class="field"><label>server_port (监听端口)</label><input id="cfg_server_port" type="number"><small>默认 30087，重启生效</small></div>
            <div class="field"><label>enable_ipv6 (启用 IPv6 双栈)</label><select id="cfg_enable_ipv6"><option value="true">true (启用)</option><option value="false">false (仅 IPv4)</option></select><small>重启生效</small></div>
            <div class="field"><label>owner_username (博主用户名)</label><input id="cfg_owner_username" type="text"><small>修改后需重启服务生效</small></div>
            <div class="field"><label>owner_secret (管理密钥)</label><div class="pwd-wrap"><input id="cfg_owner_secret" type="password"><button class="btn sm" type="button" onclick="togglePwd('cfg_owner_secret')">显隐</button></div><small>修改后需重启服务生效</small></div>
            <div class="field"><label>tls_cert_path (TLS 证书路径)</label><input id="cfg_tls_cert" type="text"><small>留空为 HTTP，重启生效</small></div>
            <div class="field"><label>tls_key_path (TLS 私钥路径)</label><input id="cfg_tls_key" type="text"><small>留空为 HTTP，重启生效</small></div>
            <div class="field"><label>max_body_mb (普通请求上限 MB)</label><input id="cfg_max_body_mb" type="number"><small>默认 10，重启生效</small></div>
            <div class="field"><label>max_upload_mb (上传上限 MB)</label><input id="cfg_max_upload_mb" type="number"><small>默认 512，重启生效</small></div>
            <div class="field"><label>enable_html_minify (HTML 压缩)</label><select id="cfg_html_minify"><option value="true">true</option><option value="false">false</option></select><small>重启生效</small></div>
            <div class="field"><label>enable_compression (Brotli/Gzip)</label><select id="cfg_compression"><option value="true">true</option><option value="false">false</option></select><small>重启生效</small></div>
            <div class="field"><label>ddos_enabled (反 DDoS 限流)</label><select id="cfg_ddos_enabled"><option value="true">true</option><option value="false">false</option></select><small>细粒度规则可在 setting.json 编辑，重启生效</small></div>
            <div class="field"><label>spam_max_per_min (1分钟发言上限)</label><input id="cfg_spam_1m" type="number"><small>&lt;=0 关闭</small></div>
            <div class="field"><label>spam_max_per_5min (5分钟发言上限)</label><input id="cfg_spam_5m" type="number"><small>&lt;=0 关闭</small></div>
            <div class="field"><label>spam_mute_secs (刷屏禁言秒数)</label><input id="cfg_spam_mute" type="number"><small>默认 7200 (2小时)</small></div>
            <div class="field"><label>ntp_sync_interval_secs (NTP 间隔秒)</label><input id="cfg_ntp_interval" type="number"><small>默认 900</small></div>
            <div class="field"><label>supabase_url</label><input id="cfg_supabase_url" type="text"></div>
            <div class="field"><label>supabase_publishable_key</label><div class="pwd-wrap"><input id="cfg_supabase_key" type="password"><button class="btn sm" type="button" onclick="togglePwd('cfg_supabase_key')">显隐</button></div></div>
            <div class="field"><label>x_username</label><input id="cfg_x_username" type="text"></div>
            <div class="field"><label>x_bearer_token</label><div class="pwd-wrap"><input id="cfg_x_bearer" type="password"><button class="btn sm" type="button" onclick="togglePwd('cfg_x_bearer')">显隐</button></div></div>
            <div class="field"><label>x_rss_url</label><input id="cfg_x_rss" type="text"></div>
            <div class="field"><label>x_max_results (0=不限, -1=关闭)</label><input id="cfg_x_max" type="number"></div>
            <div class="field"><label>x_since_date (YYYYMMDD)</label><input id="cfg_x_since" type="text"></div>
            <div class="field"><label>x_sync_interval_secs (X 同步间隔秒)</label><input id="cfg_x_interval" type="number"><small>默认 180</small></div>
            <div class="field"><label>qq_number</label><input id="cfg_qq_num" type="text"></div>
            <div class="field"><label>qq_password</label><div class="pwd-wrap"><input id="cfg_qq_pwd" type="password"><button class="btn sm" type="button" onclick="togglePwd('cfg_qq_pwd')">显隐</button></div></div>
            <div class="field"><label>qzone_chromium_path (留空自动探测)</label><input id="cfg_qz_chr" type="text"></div>
            <div class="field"><label>qzone_base_url</label><input id="cfg_qz_base" type="text"></div>
            <div class="field"><label>qzone_media_album_name (私密媒体相册名)</label><input id="cfg_qz_media_album" type="text"></div>
            <div class="field"><label>qzone_moments_max (0=不限, -1=关闭)</label><input id="cfg_qz_mmax" type="number"></div>
            <div class="field"><label>qzone_diaries_max (0=不限, -1=关闭)</label><input id="cfg_qz_dmax" type="number"></div>
            <div class="field"><label>qzone_albums_max (0=不限, -1=关闭)</label><input id="cfg_qz_amax" type="number"></div>
            <div class="field"><label>qzone_since_date (YYYYMMDD)</label><input id="cfg_qz_since" type="text"></div>
            <div class="field"><label>qzone_sync_interval_secs (空间同步间隔秒)</label><input id="cfg_qz_interval" type="number"><small>默认 1800</small></div>
          </div>
          <div style="margin-top:16px;display:flex;gap:10px">
            <button class="btn primary" onclick="saveAppSettings()">保存 setting.json</button>
            <button class="btn" onclick="loadSettings()">重新读取</button>
          </div>
        </div>

        <div class="card hidden" id="cfgZoneCard" style="overflow-y:auto">
          <div class="form-grid">
            <div class="field"><label>blog_name (站点标题)</label><input id="z_blog_name" type="text"></div>
            <div class="field"><label>nickname (博主昵称)</label><input id="z_nickname" type="text"></div>
            <div class="field"><label>avatar (头像文件名)</label><input id="z_avatar" type="text"></div>
            <div class="field"><label>badge (徽章文字)</label><input id="z_badge" type="text"></div>
            <div class="field"><label>moment_card_style (卡片主题)</label>
              <select id="z_style">
                <option value="default">default</option>
                <option value="rain">rain (垂雨)</option>
                <option value="stars">stars (星辰)</option>
                <option value="ocean">ocean (海洋)</option>
                <option value="sunshine">sunshine (阳光)</option>
                <option value="snow">snow (飘雪)</option>
                <option value="sakura">sakura (樱落)</option>
                <option value="meadow">meadow (草甸)</option>
              </select>
            </div>
            <div class="field"><label>bio (个人简介)</label><input id="z_bio" type="text"></div>
          </div>
          <div class="field" style="margin-top:14px">
            <label>intro_md (首页 Markdown 介绍)</label>
            <textarea id="z_intro" rows="6" style="font-family:var(--mono)"></textarea>
          </div>
          <div class="field" style="margin-top:14px">
            <label>socials (社交链接)</label>
            <div id="z_socials"></div>
            <div><button class="btn sm" type="button" onclick="addSocialRow('','')">+ 添加链接</button></div>
          </div>
          <div style="margin-top:16px;display:flex;gap:10px">
            <button class="btn primary" onclick="saveZoneSettings()">保存 zone_setting.toml</button>
            <button class="btn" onclick="loadSettings()">重新读取</button>
          </div>
        </div>
      </section>

      <!-- 命令行输出 -->
      <section class="tab-pane" id="tab-logs">
        <div class="log-toolbar">
          <select id="logLevel" onchange="renderLogs()">
            <option value="ALL">全部级别</option>
            <option value="INFO">INFO</option>
            <option value="WARN">WARN</option>
            <option value="ERROR">ERROR</option>
          </select>
          <input id="logSearch" type="text" placeholder="搜索关键字 (如 QZone / Sync / 失败)..." oninput="renderLogs()" style="min-width:220px;flex:1">
          <label style="font-size:12px;color:var(--muted);display:flex;align-items:center;gap:5px;cursor:pointer">
            <input type="checkbox" id="logAutoScroll" checked> 自动滚动
          </label>
          <button class="btn sm" onclick="copyAllLogs()">复制全部</button>
          <button class="btn danger sm" onclick="clearLogs()">清空日志</button>
        </div>
        <div class="log-box" id="logBox"></div>
      </section>

      <!-- 文件管理 -->
      <section class="tab-pane" id="tab-files">
        <div class="files-layout">
          <div class="files-panel">
            <div class="files-bar">
              <button class="btn sm" onclick="goParentDir()">↑ 上级</button>
              <button class="btn sm" onclick="loadDir(currentDir)">刷新</button>
              <span class="crumb" id="fileCrumb">/</span>
              <button class="btn sm" onclick="mkdirPrompt()">+ 文件夹</button>
              <button class="btn sm primary" onclick="document.getElementById('fileUploadInput').click()">上传</button>
              <input type="file" id="fileUploadInput" multiple class="hidden" onchange="uploadFiles(this.files)">
            </div>
            <div class="file-list" id="fileList"></div>
          </div>

          <div class="files-panel">
            <div class="files-bar">
              <span class="crumb" id="previewTitle">选择左侧文件以预览或编辑</span>
              <button class="btn sm hidden" id="btnFileSave" onclick="saveCurrentFile()">保存修改</button>
              <button class="btn sm hidden" id="btnFileRename" onclick="renameCurrentItem()">重命名</button>
              <button class="btn sm hidden" id="btnFileDownload" onclick="downloadCurrentFile()">下载</button>
              <button class="btn danger sm hidden" id="btnFileDelete" onclick="deleteCurrentItem()">删除</button>
            </div>
            <div class="file-preview-body" id="filePreview">
              <div style="color:var(--muted);font-size:13px;margin:auto">支持在线编辑 JSON / TOML / MD / TXT / 日志等文本，以及直接预览图片与视频。</div>
            </div>
          </div>
        </div>
      </section>

      <!-- 内置 Chromium -->
      <section class="tab-pane" id="tab-chromium">
        <div class="chr-toolbar">
          <button class="btn sm" onclick="chrNav('back')">←</button>
          <button class="btn sm" onclick="chrNav('forward')">→</button>
          <button class="btn sm" onclick="chrNav('reload')">↻</button>
          <input class="chr-url" id="chrUrlInput" type="text" placeholder="https://user.qzone.qq.com" onkeydown="if(event.key==='Enter') chrGoto()">
          <button class="btn sm primary" onclick="chrGoto()">前往</button>
          <button class="btn sm" id="btnChrStart" onclick="startChromium()">启动浏览器</button>
          <button class="btn danger sm" id="btnChrStop" onclick="stopChromium()">关闭浏览器</button>
        </div>
        <div class="chr-stage" id="chrStage">
          <div class="chr-empty" id="chrEmpty">
            <div style="font-size:15px;color:var(--text);margin-bottom:6px">无头 Chromium 当前未运行</div>
            <div>点击上方「启动浏览器」或在同步 QQ 空间需要验证时自动挂载到这里。</div>
            <div style="font-size:12px;margin-top:4px;color:#6b7489">画面全程内嵌在后台中，不再单独弹出桌面窗口。</div>
          </div>
          <img id="chrViewport" class="chr-viewport hidden" tabindex="0" alt="Chromium 实时画面" draggable="false">
        </div>
        <div class="chr-ime-bar">
          <input id="chrTextInput" type="text" placeholder="粘贴中文或长文本/密码，按回车直接输入到页面当前焦点..." onkeydown="if(event.key==='Enter') sendChrText()">
          <button class="btn sm" onclick="sendChrText()">发送到页面</button>
          <span style="font-size:11.5px;color:var(--muted)" id="chrMetaInfo">1280×860</span>
        </div>
      </section>
    </div>
  </main>

  <div class="toast" id="toast"></div>

<script>
const TITLES = {
  overview: '概览与状态',
  settings: '服务器配置',
  logs: '命令行输出',
  files: '文件管理',
  chromium: 'Chromium 内置浏览器'
};

let allLogs = [];
let logWs = null;
let chrWs = null;
let currentDir = '';
let selectedFile = null;
let chrObjectUrl = null;
let activeTab = 'overview';

function toast(msg) {
  const el = document.getElementById('toast');
  el.textContent = msg;
  el.style.display = 'block';
  clearTimeout(window.__toastTimer);
  window.__toastTimer = setTimeout(() => { el.style.display = 'none'; }, 2800);
}

function fmtSize(bytes) {
  if (bytes < 1024) return bytes + ' B';
  if (bytes < 1024 * 1024) return (bytes / 1024).toFixed(1) + ' KB';
  if (bytes < 1024 * 1024 * 1024) return (bytes / 1024 / 1024).toFixed(2) + ' MB';
  return (bytes / 1024 / 1024 / 1024).toFixed(2) + ' GB';
}

function fmtUptime(s) {
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = s % 60;
  return h > 0 ? `${h}h ${m}m` : `${m}m ${sec}s`;
}

function esc(s) {
  return String(s).replace(/[&<>"']/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
}

function switchTab(tab) {
  activeTab = tab;
  document.querySelectorAll('.nav-btn').forEach(b => b.classList.toggle('active', b.dataset.tab === tab));
  document.querySelectorAll('.tab-pane').forEach(p => p.classList.toggle('active', p.id === 'tab-' + tab));
  document.getElementById('pageTitle').textContent = TITLES[tab] || tab;
  if (tab === 'settings') loadSettings();
  if (tab === 'files') loadDir(currentDir);
  if (tab === 'chromium') connectChrWs();
  if (tab === 'logs') renderLogs();
}

document.querySelectorAll('.nav-btn').forEach(b => b.addEventListener('click', () => switchTab(b.dataset.tab)));

function togglePwd(id) {
  const el = document.getElementById(id);
  el.type = el.type === 'password' ? 'text' : 'password';
}

function switchCfgSub(sub) {
  const isApp = sub === 'app';
  document.getElementById('cfgAppCard').classList.toggle('hidden', !isApp);
  document.getElementById('cfgZoneCard').classList.toggle('hidden', isApp);
  document.getElementById('btnSubApp').classList.toggle('primary', isApp);
  document.getElementById('btnSubZone').classList.toggle('primary', !isApp);
}

async function adminLogout() {
  await fetch('/api/admin/logout', { method: 'POST' });
  location.reload();
}

async function refreshStatus() {
  try {
    const res = await fetch('/api/admin/status');
    if (res.status === 401) { location.reload(); return; }
    const d = await res.json();
    if (!d.ok) return;
    document.getElementById('srvAddr').textContent = d.bind_addr;
    document.getElementById('stUptime').textContent = fmtUptime(d.uptime_secs);
    document.getElementById('stPid').textContent = 'PID ' + d.pid;
    document.getElementById('stContent').textContent = `${d.counts.moments}/${d.counts.diaries}/${d.counts.albums}`;
    document.getElementById('stUsers').textContent = `说说/日志/相册 · 访客 ${d.counts.users}`;
    document.getElementById('stDb').textContent = fmtSize(d.sanctuary_db_size + d.content_db_size);
    document.getElementById('stRoot').textContent = d.root_dir;

    const c = d.chromium || {};
    document.getElementById('stChrState').textContent = c.status || (c.running ? '运行中' : '未运行');
    document.getElementById('stChrUrl').textContent = c.url || (c.running ? `CDP :${c.port}` : '--');
    const bdg = document.getElementById('bdgChr');
    if (c.needs_login) {
      bdg.textContent = '需验证';
      bdg.className = 'badge warn';
      document.getElementById('loginBanner').classList.remove('hidden');
    } else if (c.running) {
      bdg.textContent = '运行中';
      bdg.className = 'badge ok';
      document.getElementById('loginBanner').classList.add('hidden');
    } else {
      bdg.textContent = '未运行';
      bdg.className = 'badge';
      document.getElementById('loginBanner').classList.add('hidden');
    }
  } catch (_) {}
}

async function triggerSync(kind) {
  const res = await fetch('/api/admin/sync/' + kind, { method: 'POST' });
  const d = await res.json();
  toast(d.message || d.error || '操作已发送');
  if (d.ok) setTimeout(refreshStatus, 1000);
}

// ===== Settings =====
function addSocialRow(name, url) {
  const box = document.getElementById('z_socials');
  const row = document.createElement('div');
  row.className = 'social-row';
  row.innerHTML = `<input type="text" class="s-name" placeholder="名称 (留空自动识别)" value="${esc(name)}">
    <input type="text" class="s-url" placeholder="https://..." value="${esc(url)}">
    <button class="btn danger sm" type="button">删除</button>`;
  row.querySelector('button').onclick = () => row.remove();
  box.appendChild(row);
}

let cachedAppSetting = {};
function parseIntOr(id, fallback) {
  const v = parseInt(document.getElementById(id).value, 10);
  return Number.isNaN(v) ? fallback : v;
}

async function loadSettings() {
  const res = await fetch('/api/admin/settings');
  const d = await res.json();
  if (!d.ok) { toast('读取配置失败'); return; }
  const a = d.app_setting || {};
  cachedAppSetting = a;
  document.getElementById('cfg_site_url').value = a.site_url || '';
  document.getElementById('cfg_server_host').value = a.server_host || '0.0.0.0';
  document.getElementById('cfg_server_port').value = a.server_port ?? 30087;
  document.getElementById('cfg_enable_ipv6').value = String(a.enable_ipv6 ?? true);
  document.getElementById('cfg_owner_username').value = a.owner_username || '';
  document.getElementById('cfg_owner_secret').value = a.owner_secret || '';
  document.getElementById('cfg_tls_cert').value = a.tls_cert_path || '';
  document.getElementById('cfg_tls_key').value = a.tls_key_path || '';
  document.getElementById('cfg_max_body_mb').value = a.max_body_mb ?? 10;
  document.getElementById('cfg_max_upload_mb').value = a.max_upload_mb ?? 512;
  document.getElementById('cfg_html_minify').value = String(a.enable_html_minify ?? true);
  document.getElementById('cfg_compression').value = String(a.enable_compression ?? true);
  document.getElementById('cfg_ddos_enabled').value = String(a.ddos_enabled ?? true);
  document.getElementById('cfg_spam_1m').value = a.spam_max_per_min ?? 10;
  document.getElementById('cfg_spam_5m').value = a.spam_max_per_5min ?? 25;
  document.getElementById('cfg_spam_mute').value = a.spam_mute_secs ?? 7200;
  document.getElementById('cfg_ntp_interval').value = a.ntp_sync_interval_secs ?? 900;
  document.getElementById('cfg_supabase_url').value = a.supabase_url || '';
  document.getElementById('cfg_supabase_key').value = a.supabase_publishable_key || '';
  document.getElementById('cfg_x_username').value = a.x_username || '';
  document.getElementById('cfg_x_bearer').value = a.x_bearer_token || '';
  document.getElementById('cfg_x_rss').value = a.x_rss_url || '';
  document.getElementById('cfg_x_max').value = a.x_max_results ?? 0;
  document.getElementById('cfg_x_since').value = a.x_since_date || '';
  document.getElementById('cfg_x_interval').value = a.x_sync_interval_secs ?? 180;
  document.getElementById('cfg_qq_num').value = a.qq_number || '';
  document.getElementById('cfg_qq_pwd').value = a.qq_password || '';
  document.getElementById('cfg_qz_chr').value = a.qzone_chromium_path || '';
  document.getElementById('cfg_qz_base').value = a.qzone_base_url || '';
  document.getElementById('cfg_qz_media_album').value = a.qzone_media_album_name || '';
  document.getElementById('cfg_qz_mmax').value = a.qzone_moments_max ?? -1;
  document.getElementById('cfg_qz_dmax').value = a.qzone_diaries_max ?? -1;
  document.getElementById('cfg_qz_amax').value = a.qzone_albums_max ?? -1;
  document.getElementById('cfg_qz_since').value = a.qzone_since_date || '';
  document.getElementById('cfg_qz_interval').value = a.qzone_sync_interval_secs ?? 1800;

  const z = d.zone_setting || {};
  document.getElementById('z_blog_name').value = z.blog_name || '';
  document.getElementById('z_nickname').value = z.nickname || '';
  document.getElementById('z_avatar').value = z.avatar || '';
  document.getElementById('z_badge').value = z.badge || '';
  document.getElementById('z_style').value = z.moment_card_style || 'default';
  document.getElementById('z_bio').value = z.bio || '';
  document.getElementById('z_intro').value = z.intro_md || '';
  const box = document.getElementById('z_socials');
  box.innerHTML = '';
  (z.socials || []).forEach(s => addSocialRow(s.name || '', s.url || ''));
}

async function saveAppSettings() {
  const payload = {
    ...cachedAppSetting,
    site_url: document.getElementById('cfg_site_url').value,
    server_host: document.getElementById('cfg_server_host').value || '0.0.0.0',
    server_port: parseIntOr('cfg_server_port', 30087),
    enable_ipv6: document.getElementById('cfg_enable_ipv6').value === 'true',
    owner_username: document.getElementById('cfg_owner_username').value,
    owner_secret: document.getElementById('cfg_owner_secret').value,
    tls_cert_path: document.getElementById('cfg_tls_cert').value,
    tls_key_path: document.getElementById('cfg_tls_key').value,
    max_body_mb: parseIntOr('cfg_max_body_mb', 10),
    max_upload_mb: parseIntOr('cfg_max_upload_mb', 512),
    enable_html_minify: document.getElementById('cfg_html_minify').value === 'true',
    enable_compression: document.getElementById('cfg_compression').value === 'true',
    ddos_enabled: document.getElementById('cfg_ddos_enabled').value === 'true',
    spam_max_per_min: parseIntOr('cfg_spam_1m', 10),
    spam_max_per_5min: parseIntOr('cfg_spam_5m', 25),
    spam_mute_secs: parseIntOr('cfg_spam_mute', 7200),
    ntp_sync_interval_secs: parseIntOr('cfg_ntp_interval', 900),
    supabase_url: document.getElementById('cfg_supabase_url').value,
    supabase_publishable_key: document.getElementById('cfg_supabase_key').value,
    x_username: document.getElementById('cfg_x_username').value,
    x_bearer_token: document.getElementById('cfg_x_bearer').value,
    x_rss_url: document.getElementById('cfg_x_rss').value,
    x_max_results: parseIntOr('cfg_x_max', 0),
    x_since_date: document.getElementById('cfg_x_since').value,
    x_sync_interval_secs: parseIntOr('cfg_x_interval', 180),
    qq_number: document.getElementById('cfg_qq_num').value,
    qq_password: document.getElementById('cfg_qq_pwd').value,
    qzone_chromium_path: document.getElementById('cfg_qz_chr').value,
    qzone_base_url: document.getElementById('cfg_qz_base').value,
    qzone_media_album_name: document.getElementById('cfg_qz_media_album').value,
    qzone_moments_max: parseIntOr('cfg_qz_mmax', -1),
    qzone_diaries_max: parseIntOr('cfg_qz_dmax', -1),
    qzone_albums_max: parseIntOr('cfg_qz_amax', -1),
    qzone_since_date: document.getElementById('cfg_qz_since').value,
    qzone_sync_interval_secs: parseIntOr('cfg_qz_interval', 1800),
  };
  const res = await fetch('/api/admin/settings/app', {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(payload)
  });
  const d = await res.json();
  if (d.ok) {
    cachedAppSetting = payload;
  }
  toast(d.message || d.error || '保存完成');
}

async function saveZoneSettings() {
  const socials = Array.from(document.querySelectorAll('#z_socials .social-row')).map(r => ({
    name: r.querySelector('.s-name').value.trim(),
    url: r.querySelector('.s-url').value.trim(),
  })).filter(s => s.url);
  const payload = {
    blog_name: document.getElementById('z_blog_name').value,
    nickname: document.getElementById('z_nickname').value,
    avatar: document.getElementById('z_avatar').value,
    badge: document.getElementById('z_badge').value,
    moment_card_style: document.getElementById('z_style').value,
    bio: document.getElementById('z_bio').value,
    intro_md: document.getElementById('z_intro').value,
    socials,
  };
  const res = await fetch('/api/admin/settings/zone', {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(payload)
  });
  const d = await res.json();
  toast(d.message || d.error || '保存完成');
}

// ===== Logs =====
function connectLogsWs() {
  if (logWs && (logWs.readyState === 0 || logWs.readyState === 1)) return;
  const proto = location.protocol === 'https:' ? 'wss://' : 'ws://';
  logWs = new WebSocket(proto + location.host + '/api/admin/logs/ws');
  logWs.onmessage = (ev) => {
    try {
      const msg = JSON.parse(ev.data);
      if (msg.type === 'backlog' && Array.isArray(msg.logs)) {
        allLogs = msg.logs;
        renderLogs();
      } else if (msg.type === 'entry' && msg.entry) {
        allLogs.push(msg.entry);
        if (allLogs.length > 1000) allLogs.shift();
        document.getElementById('bdgLog').textContent = allLogs.length;
        if (activeTab === 'logs') appendLogLine(msg.entry);
      }
    } catch (_) {}
  };
  logWs.onclose = () => { setTimeout(connectLogsWs, 2500); };
}

function matchesLogFilter(e) {
  const lvl = document.getElementById('logLevel').value;
  if (lvl !== 'ALL' && e.level !== lvl) return false;
  const kw = document.getElementById('logSearch').value.trim().toLowerCase();
  if (kw && !e.message.toLowerCase().includes(kw)) return false;
  return true;
}

function makeLogNode(e) {
  const div = document.createElement('div');
  div.className = 'log-line';
  div.innerHTML = `<span class="log-time">${esc(e.time_str)}</span><span class="log-lvl lvl-${esc(e.level)}">${esc(e.level)}</span><span class="log-msg">${esc(e.message)}</span>`;
  return div;
}

function appendLogLine(e) {
  if (!matchesLogFilter(e)) return;
  const box = document.getElementById('logBox');
  box.appendChild(makeLogNode(e));
  if (document.getElementById('logAutoScroll').checked) box.scrollTop = box.scrollHeight;
}

function renderLogs() {
  document.getElementById('bdgLog').textContent = allLogs.length;
  const box = document.getElementById('logBox');
  box.innerHTML = '';
  const frag = document.createDocumentFragment();
  allLogs.filter(matchesLogFilter).forEach(e => frag.appendChild(makeLogNode(e)));
  box.appendChild(frag);
  if (document.getElementById('logAutoScroll').checked) box.scrollTop = box.scrollHeight;
}

async function clearLogs() {
  await fetch('/api/admin/logs', { method: 'DELETE' });
  allLogs = [];
  renderLogs();
  toast('已清空日志');
}

function copyAllLogs() {
  const txt = allLogs.filter(matchesLogFilter).map(e => `[${e.time_str}] [${e.level}] ${e.message}`).join('\n');
  navigator.clipboard.writeText(txt).then(() => toast('已复制 ' + allLogs.length + ' 条日志'));
}

// ===== File Manager =====
async function loadDir(path) {
  const res = await fetch('/api/admin/files?path=' + encodeURIComponent(path || ''));
  const d = await res.json();
  if (!d.ok) { toast(d.error || '加载目录失败'); return; }
  currentDir = d.path || '';
  document.getElementById('fileCrumb').textContent = '/' + currentDir;
  const list = document.getElementById('fileList');
  list.innerHTML = '';
  (d.entries || []).forEach(it => {
    const row = document.createElement('div');
    row.className = 'file-row' + (selectedFile && selectedFile.path === it.path ? ' selected' : '');
    const icon = it.is_dir ? '📁' : (it.kind === 'image' ? '🖼️' : (it.kind === 'video' ? '🎬' : (it.kind === 'db' ? '🗄️' : (it.kind === 'text' ? '📄' : '📦'))));
    row.innerHTML = `<div class="file-left"><span>${icon}</span><span class="file-name">${esc(it.name)}</span></div><span class="file-meta">${it.is_dir ? '目录' : fmtSize(it.size)}</span>`;
    row.onclick = () => {
      if (it.is_dir) loadDir(it.path);
      else openFilePreview(it);
    };
    list.appendChild(row);
  });
}

function goParentDir() {
  if (!currentDir) return;
  const idx = currentDir.lastIndexOf('/');
  loadDir(idx >= 0 ? currentDir.slice(0, idx) : '');
}

async function openFilePreview(it) {
  selectedFile = it;
  document.getElementById('previewTitle').textContent = '/' + it.path;
  document.getElementById('btnFileRename').classList.remove('hidden');
  document.getElementById('btnFileDownload').classList.remove('hidden');
  document.getElementById('btnFileDelete').classList.remove('hidden');
  const saveBtn = document.getElementById('btnFileSave');
  saveBtn.classList.add('hidden');

  const body = document.getElementById('filePreview');
  body.innerHTML = '';
  const rawUrl = '/api/admin/files/raw?path=' + encodeURIComponent(it.path);

  if (it.kind === 'image') {
    body.innerHTML = `<img class="media-preview" src="${rawUrl}" alt="${esc(it.name)}">`;
  } else if (it.kind === 'video') {
    body.innerHTML = `<video class="media-preview" controls preload="metadata" src="${rawUrl}"></video>`;
  } else if (it.kind === 'audio') {
    body.innerHTML = `<audio controls style="width:100%;margin:auto" src="${rawUrl}"></audio>`;
  } else if (it.kind === 'text') {
    const res = await fetch('/api/admin/files/read?path=' + encodeURIComponent(it.path));
    const d = await res.json();
    if (!d.ok) {
      body.innerHTML = `<div style="color:var(--err);margin:auto">${esc(d.error || '读取失败')}</div>`;
      return;
    }
    const ta = document.createElement('textarea');
    ta.className = 'file-editor';
    ta.id = 'activeFileEditor';
    ta.value = d.content;
    body.appendChild(ta);
    saveBtn.classList.remove('hidden');
  } else {
    body.innerHTML = `<div style="color:var(--muted);margin:auto;text-align:center">二进制文件 (${fmtSize(it.size)})，可点击右上角「下载」。</div>`;
  }
  loadDir(currentDir);
}

async function saveCurrentFile() {
  if (!selectedFile) return;
  const ta = document.getElementById('activeFileEditor');
  if (!ta) return;
  const res = await fetch('/api/admin/files/write', {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ path: selectedFile.path, content: ta.value })
  });
  const d = await res.json();
  toast(d.ok ? '文件已保存' : (d.error || '保存失败'));
}

async function mkdirPrompt() {
  const name = prompt('新建文件夹名称：');
  if (!name || !name.trim()) return;
  const full = currentDir ? currentDir + '/' + name.trim() : name.trim();
  const res = await fetch('/api/admin/files/mkdir', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ path: full })
  });
  const d = await res.json();
  if (d.ok) { toast('已创建文件夹'); loadDir(currentDir); }
  else toast(d.error || '创建失败');
}

async function renameCurrentItem() {
  if (!selectedFile) return;
  const newName = prompt('重命名为：', selectedFile.name);
  if (!newName || !newName.trim() || newName.trim() === selectedFile.name) return;
  const parent = selectedFile.path.includes('/') ? selectedFile.path.slice(0, selectedFile.path.lastIndexOf('/')) : '';
  const to = parent ? parent + '/' + newName.trim() : newName.trim();
  const res = await fetch('/api/admin/files/rename', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ from: selectedFile.path, to })
  });
  const d = await res.json();
  if (d.ok) { toast('已重命名'); selectedFile.path = to; selectedFile.name = newName.trim(); loadDir(currentDir); }
  else toast(d.error || '重命名失败');
}

function downloadCurrentFile() {
  if (!selectedFile) return;
  window.open('/api/admin/files/raw?download=1&path=' + encodeURIComponent(selectedFile.path), '_blank');
}

async function deleteCurrentItem() {
  if (!selectedFile) return;
  if (!confirm('确认永久删除「' + selectedFile.path + '」？')) return;
  const res = await fetch('/api/admin/files?path=' + encodeURIComponent(selectedFile.path), { method: 'DELETE' });
  const d = await res.json();
  if (d.ok) {
    toast('已删除');
    selectedFile = null;
    document.getElementById('previewTitle').textContent = '已删除';
    document.getElementById('filePreview').innerHTML = '';
    ['btnFileSave','btnFileRename','btnFileDownload','btnFileDelete'].forEach(id => document.getElementById(id).classList.add('hidden'));
    loadDir(currentDir);
  } else toast(d.error || '删除失败');
}

async function uploadFiles(files) {
  if (!files || !files.length) return;
  const fd = new FormData();
  Array.from(files).forEach(f => fd.append('file', f));
  const res = await fetch('/api/admin/files/upload?path=' + encodeURIComponent(currentDir), { method: 'POST', body: fd });
  const d = await res.json();
  document.getElementById('fileUploadInput').value = '';
  if (d.ok) { toast(`已上传 ${d.files.length} 个文件`); loadDir(currentDir); }
  else toast(d.error || '上传失败');
}

// ===== Embedded Headless Chromium =====
function connectChrWs() {
  if (chrWs && (chrWs.readyState === 0 || chrWs.readyState === 1)) return;
  const proto = location.protocol === 'https:' ? 'wss://' : 'ws://';
  chrWs = new WebSocket(proto + location.host + '/api/admin/chromium/ws');
  chrWs.binaryType = 'arraybuffer';
  chrWs.onmessage = (ev) => {
    if (typeof ev.data === 'string') {
      try {
        const m = JSON.parse(ev.data);
        if (m.type === 'meta') {
          const vp = document.getElementById('chrViewport');
          const empty = document.getElementById('chrEmpty');
          if (m.running) {
            vp.classList.remove('hidden');
            empty.classList.add('hidden');
            if (m.url && document.activeElement !== document.getElementById('chrUrlInput')) {
              document.getElementById('chrUrlInput').value = m.url;
            }
            document.getElementById('chrMetaInfo').textContent = m.status || '运行中';
          } else {
            vp.classList.add('hidden');
            empty.classList.remove('hidden');
            document.getElementById('chrMetaInfo').textContent = '未运行';
          }
        }
      } catch (_) {}
      return;
    }
    const blob = new Blob([ev.data], { type: 'image/jpeg' });
    const nextUrl = URL.createObjectURL(blob);
    const vp = document.getElementById('chrViewport');
    const prev = chrObjectUrl;
    chrObjectUrl = nextUrl;
    vp.src = nextUrl;
    vp.classList.remove('hidden');
    document.getElementById('chrEmpty').classList.add('hidden');
    if (prev) setTimeout(() => URL.revokeObjectURL(prev), 300);
  };
  chrWs.onclose = () => {
    if (activeTab === 'chromium') setTimeout(connectChrWs, 2000);
  };
}

function sendChrCmd(obj) {
  if (chrWs && chrWs.readyState === 1) chrWs.send(JSON.stringify(obj));
}

async function startChromium() {
  const url = document.getElementById('chrUrlInput').value.trim();
  const res = await fetch('/api/admin/chromium/start', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ url: url || null })
  });
  const d = await res.json();
  if (d.ok) {
    toast('内置 Chromium 已启动 (CDP :' + d.port + ')');
    connectChrWs();
    refreshStatus();
  } else {
    toast(d.error || '启动失败');
  }
}

async function stopChromium() {
  const res = await fetch('/api/admin/chromium/stop', { method: 'POST' });
  const d = await res.json();
  toast(d.stopped ? '已关闭手动浏览器' : '当前无手动启动的浏览器（若正在同步，请等待同步完成）');
  refreshStatus();
}

function chrNav(action) { sendChrCmd({ type: 'nav', action }); }
function chrGoto() {
  const url = document.getElementById('chrUrlInput').value.trim();
  if (!url) return;
  sendChrCmd({ type: 'nav', action: 'goto', url });
}

function sendChrText() {
  const inp = document.getElementById('chrTextInput');
  const text = inp.value;
  if (!text) return;
  sendChrCmd({ type: 'insert_text', text });
  inp.value = '';
  toast('已发送文本到页面');
}

// Mouse / Wheel / Keyboard forwarding onto headless Chromium viewport
(function initChrInput() {
  const vp = document.getElementById('chrViewport');
  const toRemoteCoords = (e) => {
    const r = vp.getBoundingClientRect();
    const natW = vp.naturalWidth || 1280;
    const natH = vp.naturalHeight || 860;
    return {
      x: Math.round(((e.clientX - r.left) / r.width) * natW),
      y: Math.round(((e.clientY - r.top) / r.height) * natH),
    };
  };
  const btnName = (b) => b === 2 ? 'right' : (b === 1 ? 'middle' : 'left');
  vp.addEventListener('mousedown', (e) => {
    e.preventDefault();
    vp.focus();
    const p = toRemoteCoords(e);
    sendChrCmd({ type: 'mouse', action: 'down', x: p.x, y: p.y, button: btnName(e.button), clickCount: e.detail || 1 });
  });
  vp.addEventListener('mouseup', (e) => {
    e.preventDefault();
    const p = toRemoteCoords(e);
    sendChrCmd({ type: 'mouse', action: 'up', x: p.x, y: p.y, button: btnName(e.button), clickCount: e.detail || 1 });
  });
  let lastMove = 0;
  vp.addEventListener('mousemove', (e) => {
    const now = Date.now();
    if (now - lastMove < 35) return;
    lastMove = now;
    const p = toRemoteCoords(e);
    sendChrCmd({ type: 'mouse', action: 'move', x: p.x, y: p.y });
  });
  vp.addEventListener('wheel', (e) => {
    e.preventDefault();
    const p = toRemoteCoords(e);
    sendChrCmd({ type: 'mouse', action: 'wheel', x: p.x, y: p.y, deltaX: e.deltaX, deltaY: e.deltaY });
  }, { passive: false });
  vp.addEventListener('contextmenu', (e) => e.preventDefault());
  vp.addEventListener('keydown', (e) => {
    if (e.metaKey || e.ctrlKey) {
      if (e.key.toLowerCase() === 'v') return; // let paste event handle
    }
    e.preventDefault();
    const text = (e.key && e.key.length === 1 && !e.ctrlKey && !e.metaKey) ? e.key : '';
    const mods = (e.altKey ? 1 : 0) | (e.ctrlKey ? 2 : 0) | (e.metaKey ? 4 : 0) | (e.shiftKey ? 8 : 0);
    sendChrCmd({ type: 'key', action: 'down', key: e.key, code: e.code, text, keyCode: e.keyCode || 0, modifiers: mods });
  });
  vp.addEventListener('keyup', (e) => {
    e.preventDefault();
    sendChrCmd({ type: 'key', action: 'up', key: e.key, code: e.code, keyCode: e.keyCode || 0 });
  });
  vp.addEventListener('paste', (e) => {
    const t = e.clipboardData?.getData('text');
    if (t) { e.preventDefault(); sendChrCmd({ type: 'insert_text', text: t }); }
  });
})();

refreshStatus();
connectLogsWs();
setInterval(refreshStatus, 4000);
</script>
</body>
</html>
"##;
