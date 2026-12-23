//! # Sanctuary Core
//!
//! 基于 Rust（`axum` + `tokio` + `sqlx`）构建的自托管个人空间与博客引擎。
//!
//! ## 模块目录结构
//!
//! 源码按业务职责划分为 7 个功能目录，并在根 crate 保留扁平重导出以兼容外部调用：
//! - [`core`]（[`config`]、[`auth`]、[`logger`]、[`paths`]、[`protocol`]）：配置加载、鉴权、日志落盘、跨平台目录解析与控制协议；
//! - [`storage`]（[`db`]、[`content_db`]）：双 SQLite 数据库（用户/留言板 + 说说/日志/相册/评论/提问箱）；
//! - [`net`]（[`ddos`]、[`net_probe`]）：分片限流防护与 IPv4/IPv6 公网连通性探测；
//! - [`media`]（[`live`]、[`live_ingest`]、`music`、[`link_preview`]）：OBS RTMP/SRT 直播推流、WebRTC/LL-HLS/FLV 播放、可选音乐曲库与外链预览；
//! - [`sync`]（`x_sync`、`qzone_sync`）：可选的 X 与 QQ 空间内容同步；
//! - [`web`]（[`page`]、[`style_pack`]、[`minify`]）：服务端渲染页面、可迁移 `.style` 样式组件包与轻量压缩；
//! - [`app`]（[`gui`]）：原生 Material 3 服务端管理界面。

pub mod app;
pub mod core;
pub mod media;
pub mod net;
pub mod storage;
pub mod sync;
pub mod web;

#[cfg(feature = "gui")]
pub use app::gui;
pub use app::{cli, setup_wizard};
pub use core::{auth, config, logger, paths, protocol};
pub use media::{link_preview, live};
pub use media::live::ingest as live_ingest;
#[cfg(feature = "music")]
pub use media::music;
pub use net::{ddos, net_probe};
pub use storage::{content_db, db};
pub use sync::qzone_sync;
#[cfg(feature = "sync")]
pub use sync::x_sync;
pub use web::{minify, page, style_pack};

use auth::require_owner;
use axum::{
    Json, Router,
    body::{Body, HttpBody},
    extract::{
        DefaultBodyLimit, Multipart, Path, Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware,
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use config::{
    OWNER_SOURCE_DIR, USER_SOURCE_DIR, ZONE_SOURCE_DIR,
    load_zone_setting, save_zone_setting,
};
use live::LiveHub;
use protocol::DeckPacket;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, AtomicI64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use axum::routing::delete;
use tokio::{fs, net::{TcpListener, UdpSocket}};
use tower_http::compression::{CompressionLayer, Predicate};

static TIME_OFFSET_MS: AtomicI64 = AtomicI64::new(0);
static TIME_SYNCED: AtomicBool = AtomicBool::new(false);

async fn query_ntp_offset_ms(host: &str) -> Option<i64> {
    let addr = format!("{}:123", host);
    let sock = UdpSocket::bind("0.0.0.0:0").await.ok()?;
    sock.connect(&addr).await.ok()?;

    let mut pkt = [0u8; 48];
    pkt[0] = 0x1B;
    let t1_ms = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_millis() as i64;
    sock.send(&pkt).await.ok()?;

    let mut buf = [0u8; 48];
    let len = tokio::time::timeout(Duration::from_millis(1800), sock.recv(&mut buf))
        .await
        .ok()?
        .ok()?;
    let t4_ms = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_millis() as i64;
    if len < 48 {
        return None;
    }
    const NTP_EPOCH_DIFF_SECS: i64 = 2_208_988_800;
    let to_unix_ms = |off: usize| -> i64 {
        let secs = u32::from_be_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]) as i64;
        let frac = u32::from_be_bytes([buf[off + 4], buf[off + 5], buf[off + 6], buf[off + 7]]) as u64;
        let ms = ((frac * 1000) >> 32) as i64;
        (secs - NTP_EPOCH_DIFF_SECS) * 1000 + ms
    };
    let t2_ms = to_unix_ms(32);
    let t3_ms = to_unix_ms(40);
    if t2_ms <= 0 || t3_ms <= 0 {
        return None;
    }
    Some(((t2_ms - t1_ms) + (t3_ms - t4_ms)) / 2)
}

async fn sync_standard_time_once() {
    for host in config::ntp_servers() {
        if let Some(offset) = query_ntp_offset_ms(&host).await {
            TIME_OFFSET_MS.store(offset, Ordering::Relaxed);
            TIME_SYNCED.store(true, Ordering::Relaxed);
            return;
        }
    }
}

async fn api_standard_time() -> impl IntoResponse {
    let local_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64;
    let offset = TIME_OFFSET_MS.load(Ordering::Relaxed);
    let synced = TIME_SYNCED.load(Ordering::Relaxed);
    Json(serde_json::json!({
        "server_utc_ms": local_ms + offset,
        "synced": synced
    }))
}

/// 整个 Web 服务共享的全局应用状态。
#[derive(Clone)]
pub struct AppState {
    /// 账号、会话与留言板数据库（`sanctuary.db`）。
    pub pool: SqlitePool,
    /// 说说、日志、相册、评论、点赞与提问箱数据库（`zone_content.db`）。
    pub content_pool: SqlitePool,
    /// 直播状态与二进制分片广播中心。
    pub live: LiveHub,
}

#[derive(Deserialize)]
struct CheckUserQuery {
    username: String,
}

#[derive(Serialize)]
struct CheckUserResp {
    exists: bool,
}

#[derive(Deserialize)]
struct GuestbookForm {
    content: String,
}

#[derive(Deserialize)]
struct CommentReq {
    target_type: String,
    target_id: i64,
    content: String,
    #[serde(default)]
    parent_id: Option<String>,
    #[serde(default)]
    reply_to: Option<String>,
}

#[derive(Deserialize)]
struct LikeReq {
    target_type: String,
    target_id: i64,
}

async fn api_toggle_like(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<LikeReq>,
) -> impl IntoResponse {
    let Some(user) = current_user(&state, &headers).await else {
        return (StatusCode::UNAUTHORIZED, Json(serde_json::json!({ "error": "请先登录" }))).into_response();
    };
    match content_db::toggle_like(&state.content_pool, &user.id, &user.username, &req.target_type, req.target_id).await {
        Ok((likes, liked, liked_users)) => Json(serde_json::json!({
            "ok": true,
            "likes": likes,
            "liked": liked,
            "liked_users": liked_users
        })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

/// 将非负秒数格式化为 `HH:MM:SS` 字符串（常用于禁言倒计时提示）。
pub fn format_hhmmss(secs: i64) -> String {
    let s = secs.max(0);
    let h = s / 3600;
    let m = (s % 3600) / 60;
    let sec = s % 60;
    format!("{:02}:{:02}:{:02}", h, m, sec)
}

async fn check_user_mute(state: &AppState, uid: &str) -> Option<i64> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
    let until = db::get_user_mute_until(&state.pool, uid).await;
    if until > now { Some(until) } else { None }
}

/// 综合检查账号级数据库禁言与 IP 级全站禁言，返回最晚截止时间。
async fn check_effective_mute(state: &AppState, uid: Option<&str>, ip: &str) -> Option<i64> {
    let db_mute = match uid {
        Some(id) => check_user_mute(state, id).await,
        None => None,
    };
    let ip_mute = state.live.check_ip_mute(ip);
    match (db_mute, ip_mute) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

/// 检测访客短时间内是否触发反刷屏阈值（阈值与禁言时长可在 `setting.json` 配置）。
async fn enforce_anti_spam_after_post(state: &AppState, user: &db::User) -> Option<i64> {
    if config::is_owner_username(&user.username) {
        return None;
    }
    let max_1m = config::spam_max_per_min();
    let max_5m = config::spam_max_per_5min();
    if max_1m <= 0 && max_5m <= 0 {
        return None;
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
    let (gb1, uc1, gb5, uc5) = tokio::join!(
        db::count_recent_guestbook(&state.pool, &user.id, now - 60),
        content_db::count_recent_user_content(&state.content_pool, &user.id, now - 60),
        db::count_recent_guestbook(&state.pool, &user.id, now - 300),
        content_db::count_recent_user_content(&state.content_pool, &user.id, now - 300),
    );
    let c1 = gb1 + uc1;
    let c5 = gb5 + uc5;
    if (max_1m > 0 && c1 > max_1m) || (max_5m > 0 && c5 > max_5m) {
        let until = now + config::spam_mute_secs();
        tokio::join!(
            db::delete_recent_guestbook(&state.pool, &user.id, now - 60),
            content_db::delete_recent_user_content(&state.content_pool, &user.id, now - 60),
            db::set_user_mute_until(&state.pool, &user.id, until),
        );
        return Some(until);
    }
    None
}

async fn api_add_comment(
    State(state): State<AppState>,
    headers: HeaderMap,
    live::OptionalClientIp(client_ip): live::OptionalClientIp,
    Json(req): Json<CommentReq>,
) -> impl IntoResponse {
    let Some(user) = current_user(&state, &headers).await else {
        return (StatusCode::UNAUTHORIZED, Json(serde_json::json!({ "error": "请先登录" }))).into_response();
    };
    if !config::is_owner_username(&user.username) {
        if let Some(until) = check_effective_mute(&state, Some(&user.id), &client_ip).await {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
            let msg = format!("您已被禁言 {}", format_hhmmss(until - now));
            return (StatusCode::FORBIDDEN, Json(serde_json::json!({ "error": msg, "muted_until": until }))).into_response();
        }
    }
    match content_db::add_comment(
        &state.content_pool,
        &req.target_type,
        req.target_id,
        &user.id,
        &user.username,
        &user.avatar_url,
        &req.content,
        req.parent_id.as_deref(),
        req.reply_to.as_deref(),
    ).await {
        Ok((comment_uid, created_at)) => {
            if let Some(until) = enforce_anti_spam_after_post(&state, &user).await {
                return (StatusCode::FORBIDDEN, Json(serde_json::json!({
                    "error": format!("短时间内发布过多消息，已自动删除1分钟内发言并禁言 {}", format_hhmmss(config::spam_mute_secs())),
                    "muted_until": until
                }))).into_response();
            }
            Json(serde_json::json!({
                "ok": true,
                "comment_uid": comment_uid,
                "username": user.username,
                "avatar_url": user.avatar_url,
                "content": req.content.trim(),
                "parent_id": req.parent_id,
                "reply_to": req.reply_to,
                "created_at": created_at
            })).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

async fn api_delete_comment(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(comment_uid): Path<String>,
) -> impl IntoResponse {
    let Some(user) = current_user(&state, &headers).await else {
        return (StatusCode::UNAUTHORIZED, Json(serde_json::json!({ "error": "请先登录" }))).into_response();
    };
    let is_owner = config::is_owner_username(&user.username);
    match content_db::delete_comment(&state.content_pool, &comment_uid, &user.id, &user.username, is_owner).await {
        Ok(_) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => (StatusCode::FORBIDDEN, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}


async fn guestbook_submit(
    State(state): State<AppState>,
    headers: HeaderMap,
    live::OptionalClientIp(client_ip): live::OptionalClientIp,
    axum::Form(form): axum::Form<GuestbookForm>,
) -> Response {
    let wants_json = headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.contains("application/json"))
        .unwrap_or(false);

    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    let Some(user) = db::get_user_by_cookie(&state.pool, cookie).await else {
        if wants_json {
            return (StatusCode::UNAUTHORIZED, Json(serde_json::json!({ "error": "请先登录后再留言" }))).into_response();
        }
        return (StatusCode::UNAUTHORIZED, "请先登录后再留言").into_response();
    };
    if !config::is_owner_username(&user.username) {
        if let Some(until) = check_effective_mute(&state, Some(&user.id), &client_ip).await {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
            let msg = format!("您已被禁言 {}", format_hhmmss(until - now));
            if wants_json {
                return (StatusCode::FORBIDDEN, Json(serde_json::json!({ "error": msg, "muted_until": until }))).into_response();
            }
            return (StatusCode::FORBIDDEN, msg).into_response();
        }
    }

    match db::add_guestbook_entry(
        &state.pool,
        &user.id,
        &user.username,
        &user.avatar_url,
        &form.content,
    )
        .await
    {
        Ok(_) => {
            if let Some(until) = enforce_anti_spam_after_post(&state, &user).await {
                let msg = format!("短时间内发布过多消息，已自动删除1分钟内发言并禁言 {}", format_hhmmss(config::spam_mute_secs()));
                if wants_json {
                    return (StatusCode::FORBIDDEN, Json(serde_json::json!({ "error": msg, "muted_until": until }))).into_response();
                }
                return (StatusCode::FORBIDDEN, msg).into_response();
            }
            if wants_json {
                let ts = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs() as i64;
                Json(serde_json::json!({
                    "ok": true,
                    "entry": {
                        "username": user.username,
                        "avatar_url": user.avatar_url,
                        "content": form.content.trim(),
                        "created_at": ts
                    }
                })).into_response()
            } else {
                Redirect::to("/guestbook").into_response()
            }
        }
        Err(msg) => {
            if wants_json {
                (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": msg }))).into_response()
            } else {
                (StatusCode::BAD_REQUEST, msg).into_response()
            }
        }
    }
}

#[derive(Deserialize)]
struct DeleteActivityReq {
    #[serde(default)]
    delete_media: bool,
}

async fn web_update_moment(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(req): Json<WebMomentReq>,
) -> Response {
    if !verify_web_owner(&state, &headers).await {
        return (StatusCode::FORBIDDEN, "仅博主本人可修改说说").into_response();
    }
    match content_db::update_moment(&state.content_pool, id, &req.text, &req.images).await {
        Ok(_) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e).into_response(),
    }
}



async fn web_delete_activity(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(req): Json<DeleteActivityReq>,
) -> Response {
    if !verify_web_owner(&state, &headers).await {
        return (StatusCode::FORBIDDEN, "仅博主本人可删除动态").into_response();
    }
    match content_db::delete_activity_cascade(&state.content_pool, id, req.delete_media).await {
        Ok(_) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e).into_response(),
    }
}

/// 启动 Sanctuary Core HTTP/HTTPS 服务与后台同步任务。
///
/// 初始化运行期目录、默认配置模板、SQLite 数据库、音乐目录及可选的 X / QQ 空间同步循环，
/// 并在配置了有效 TLS 证书时自动以 `rustls` 启用 HTTPS。
pub async fn run() {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let _ = tokio::join!(
        fs::create_dir_all(USER_SOURCE_DIR),
        fs::create_dir_all(OWNER_SOURCE_DIR),
    );
    config::ensure_default_config_files();
    tokio::spawn(async {
        loop {
            sync_standard_time_once().await;
            tokio::time::sleep(Duration::from_secs(config::ntp_sync_interval_secs())).await;
        }
    });

    let (_, _, pool, content_pool) = tokio::join!(
        generate_circular_favicon(),
        async {
            #[cfg(feature = "music")]
            if config::enable_music() {
                music::sync_music_list().await;
            }
        },
        db::init_db(),
        content_db::init_content_db(),
    );
    db::ensure_owner_account(&pool).await;
    let all_users = db::list_all_users_basic(&pool).await;
    content_db::backfill_user_bindings(&content_pool, &all_users).await;

    if config::enable_sync() {
        sync::register_global_sync_pool(tokio::runtime::Handle::current(), content_pool.clone());
        sync::default_registry().spawn_all(content_pool.clone());
    }

    let state = AppState {
        pool,
        content_pool,
        live: live::new_live_hub(),
    };
    live_ingest::spawn_ingest_servers(state.live.clone());
    {
        let live_probe = state.live.clone();
        tokio::spawn(async move {
            let info = live_probe.refresh_server_public_net().await;
            logger::info(format!("[NetProbe] 服务端公网探测完成: {}", info.summary()));
            let mut tick = tokio::time::interval(Duration::from_secs(600));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            tick.tick().await;
            loop {
                tick.tick().await;
                let updated = live_probe.refresh_server_public_net().await;
                logger::info(format!("[NetProbe] 服务端公网定时刷新: {}", updated.summary()));
            }
        });
    }

    let deck_routes = Router::new()
        .route("/ws/deck", get(deck_ws_handler))
        .route_layer(middleware::from_fn(require_owner));

    #[allow(unused_mut)]
    let mut app = Router::new()
        .route("/api/time", get(api_standard_time));
    if config::enable_sync() {
        app = app
            .route("/api/owner/sync/providers", get(sync::api_owner_sync_providers))
            .route("/api/owner/sync/trigger/:id", post(sync::api_owner_sync_trigger))
            .route("/api/owner/sync/rescan", post(sync::api_owner_global_rescan));
        #[cfg(feature = "sync")]
        {
            app = app
                .route("/api/owner/x/sync", post(x_sync::api_owner_x_sync))
                .route("/api/owner/qzone/sync", post(qzone_sync::api_owner_qzone_sync));
        }
    }
    #[cfg(feature = "music")]
    if config::enable_music() {
        app = app
            .route("/api/music/list", get(music::api_music_list))
            .route("/api/music/stream/:filename", get(music::api_music_stream))
            .route("/api/music/cover/:filename", get(music::api_music_cover))
            .route("/api/owner/music/upload", post(music::api_owner_music_upload).layer(DefaultBodyLimit::max(config::max_upload_bytes())))
            .route("/api/owner/music/reorder", axum::routing::put(music::api_owner_music_reorder));
    }
    let app = app
        .route("/api/like", post(api_toggle_like))
        .route("/api/comment", post(api_add_comment))
        .route("/api/comment/:comment_uid", delete(api_delete_comment))
        .route("/log/:id", get(page::log_detail_page))
        .route(
            "/api/owner/album/:id/photo_desc",
            axum::routing::put(web_update_album_photo_desc),
        )
        .route(
            "/api/owner/album/:id",
            axum::routing::put(web_update_album_meta).delete(web_delete_album),
        )
        .route("/api/owner/album/:id/restore", post(web_restore_album))
        .route(
            "/api/owner/album/:id/permanent",
            axum::routing::delete(web_permanent_delete_album),
        )
        .route(
            "/api/owner/diary/:id",
            axum::routing::put(web_update_diary).delete(web_delete_diary),
        )
        .route(
            "/api/owner/moment/:id",
            axum::routing::put(web_update_moment).delete(web_delete_moment),
        )
        .route(
            "/api/owner/activity/:id",
            axum::routing::delete(web_delete_activity),
        )
        .route(
            "/api/owner/album/:id/photo/remove",
            post(web_remove_album_photo_item),
        )
        .route(
            "/api/owner/album/:id/activity/:aid/append",
            post(web_append_album_activity_photos),
        )
        .route("/album/:id", get(page::album_detail_page))
        .route("/activity/:id", get(page::activity_detail_page))
        .route("/edit/moments", get(page::edit_moments_page))
        .route("/edit/diaries", get(page::edit_diaries_page))
        .route("/edit/albums", get(page::edit_albums_page))
        .route("/api/owner/moment", post(web_create_moment))
        .route("/api/owner/diary", post(web_create_diary))
        .route("/api/owner/album", post(web_create_album))
        .route("/api/owner/album/append", post(web_append_album))
        .route("/api/owner/zone_setting", post(web_update_zone_setting))
        .route("/api/owner/upload_media", post(api_owner_upload_media).layer(DefaultBodyLimit::max(config::max_upload_bytes())))
        .route("/", get(page::index_page))
        .route("/moments", get(page::moments_page))
        .route("/logs", get(page::logs_page))
        .route("/albums", get(page::albums_page))
        .route("/ama", get(page::ama_page))
        .route("/api/ama", post(api_create_ama))
        .route("/api/owner/ama/:id/answer", post(api_answer_ama).put(api_answer_ama))
        .route("/api/owner/ama/:id", delete(api_delete_ama))
        .route("/api/social_icon", get(api_social_icon))
        .route("/guestbook", get(page::guestbook_page).post(guestbook_submit))
        .route("/live", get(page::live_page))
        .route("/ws/live", get(live::viewer_ws_handler))
        .route("/api/live/whep", post(live::whep_handler))
        .route("/api/live/flv", get(live::http_flv_handler))
        .route("/api/live/hls/index.m3u8", get(live::llhls_playlist_handler))
        .route("/api/live/hls/:name", get(live::llhls_asset_handler))
        .route("/api/live/status", get(api_live_status))
        .route("/api/live/chat", post(api_live_chat))
        .route("/api/live/description", post(api_live_description))
        .route("/api/live/quality", post(api_live_quality))
        .route("/login", get(page::login_page).post(login_submit))
        .route("/api/auth/x", post(api_auth_x))
        .route("/api/user/bind_x", post(api_bind_x))
        .route("/logout", get(logout_action))
        .route("/api/check_username", get(check_username_api))
        .route("/favicon.ico", get(serve_favicon))
        .route("/favicon-96.png", get(serve_favicon_png))
        .route("/static/shell-css/:file", get(serve_shell_css))
        .route("/static/shell-js/:file", get(serve_shell_js))
        .route("/style-assets/*path", get(serve_style_asset))
        .route("/sitemap.xml", get(serve_sitemap_xml))
        .route("/robots.txt", get(serve_robots_txt))
        .route("/api/video_poster", get(api_video_poster))
        .route("/api/thumb", get(api_thumb))
        .route("/api/ext_img", get(api_ext_img))
        .route("/api/link_preview", get(link_preview::api_link_preview))
        .route("/api/link_preview/img/:name", get(link_preview::api_link_preview_img))
        .route("/api/home_feed", get(page::api_home_feed))
        .route("/api/moments", get(page::api_moments_page))
        .route("/user_source/:uid/:filename", get(serve_user_source))
        .route("/owner_source/:filename", get(serve_owner_source))
        .route("/zone_source/:kind/:ts/:filename", get(serve_zone_source))
        .merge(deck_routes)
        .layer(middleware::from_fn(security_and_minify_middleware))
        .layer(
            CompressionLayer::new()
                .br(true)
                .gzip(true)
                .compress_when(TextOnlyCompressionPredicate),
        )
        .layer(middleware::from_fn(ddos::anti_ddos_middleware))
        .layer(DefaultBodyLimit::max(config::max_body_bytes()))
        .with_state(state);

    if config::owner_secret() == "owner-local-dev-secret" {
        logger::warn("[Security] 检测到 owner_secret 仍为默认占位密钥，请尽快在 setting.json 中更换为高熵随机密钥");
    }

    let port = config::server_port();
    let use_v6 = config::enable_ipv6();
    let v6_addr = format!("[::]:{}", port);
    let v4_addr = config::bind_addr();

    let tls_config: Option<axum_server::tls_rustls::RustlsConfig> = match config::tls_paths() {
        Some((cert_path, key_path)) => {
            if !cert_path.exists() || !key_path.exists() {
                logger::error(format!(
                    "[TLS] 证书或私钥文件不存在: cert={:?}, key={:?}，回退为 HTTP 模式",
                    cert_path, key_path
                ));
                None
            } else {
                match axum_server::tls_rustls::RustlsConfig::from_pem_file(&cert_path, &key_path).await {
                    Ok(c) => {
                        logger::info(format!("[TLS] 已加载 rustls 证书: cert={:?}", cert_path));
                        Some(c)
                    }
                    Err(e) => {
                        logger::error(format!("[TLS] 加载 rustls 证书失败: {}，回退为 HTTP 模式", e));
                        None
                    }
                }
            }
        }
        None => None,
    };

    if let Some(tls_cfg) = tls_config {
        if !use_v6 {
            let v4_std = match std::net::TcpListener::bind(&v4_addr) {
                Ok(l) => l,
                Err(e) => {
                    logger::tagged_exception("main", format!("HTTPS 绑定 {} 失败: {}", v4_addr, e));
                    return;
                }
            };
            logger::tagged_info("main", format!("Sanctuary Core HTTPS listening on https://{} (IPv4 only)", v4_addr));
            if let Err(e) = axum_server::from_tcp_rustls(v4_std, tls_cfg)
                .serve(app.into_make_service_with_connect_info::<std::net::SocketAddr>())
                .await
            {
                logger::tagged_exception("main", format!("HTTPS 服务异常退出: {}", e));
            }
            return;
        }
        match std::net::TcpListener::bind(&v6_addr) {
            Ok(v6_std) => {
                logger::tagged_info("main", format!("Sanctuary Core HTTPS listening on https://[::1]:{} (IPv6)", port));
                match std::net::TcpListener::bind(&v4_addr) {
                    Ok(v4_std) => {
                        logger::tagged_info("main", format!("Sanctuary Core HTTPS listening on https://{} (IPv4)", v4_addr));
                        let v6_fut = axum_server::from_tcp_rustls(v6_std, tls_cfg.clone())
                            .serve(app.clone().into_make_service_with_connect_info::<std::net::SocketAddr>());
                        let v4_fut = axum_server::from_tcp_rustls(v4_std, tls_cfg)
                            .serve(app.into_make_service_with_connect_info::<std::net::SocketAddr>());
                        tokio::select! {
                            r = v6_fut => {
                                if let Err(e) = r {
                                    logger::tagged_exception("main", format!("IPv6 HTTPS 服务异常退出: {}", e));
                                }
                            }
                            r = v4_fut => {
                                if let Err(e) = r {
                                    logger::tagged_exception("main", format!("IPv4 HTTPS 服务异常退出: {}", e));
                                }
                            }
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                        logger::tagged_info("main", format!("Sanctuary Core HTTPS dual-stack listening on https://{} (IPv4 + IPv6)", v6_addr));
                        if let Err(e) = axum_server::from_tcp_rustls(v6_std, tls_cfg)
                            .serve(app.into_make_service_with_connect_info::<std::net::SocketAddr>())
                            .await
                        {
                            logger::tagged_exception("main", format!("HTTPS 双栈服务异常退出: {}", e));
                        }
                    }
                    Err(e) => {
                        logger::warn(format!("[main] IPv4 HTTPS 绑定失败 ({}), 仅使用 IPv6: {}", e, v6_addr));
                        if let Err(e) = axum_server::from_tcp_rustls(v6_std, tls_cfg)
                            .serve(app.into_make_service_with_connect_info::<std::net::SocketAddr>())
                            .await
                        {
                            logger::tagged_exception("main", format!("IPv6 HTTPS 服务异常退出: {}", e));
                        }
                    }
                }
            }
            Err(e) => {
                logger::warn(format!("[main] IPv6 HTTPS 绑定不可用 ({}), 回退到 IPv4: {}", e, v4_addr));
                let v4_std = match std::net::TcpListener::bind(&v4_addr) {
                    Ok(l) => l,
                    Err(bind_err) => {
                        logger::tagged_exception("main", format!("HTTPS 绑定 {} 失败: {}", v4_addr, bind_err));
                        return;
                    }
                };
                logger::tagged_info("main", format!("Sanctuary Core HTTPS listening on https://{}", v4_addr));
                if let Err(e) = axum_server::from_tcp_rustls(v4_std, tls_cfg)
                    .serve(app.into_make_service_with_connect_info::<std::net::SocketAddr>())
                    .await
                {
                    logger::tagged_exception("main", format!("HTTPS 服务异常退出: {}", e));
                }
            }
        }
        return;
    }

    if !use_v6 {
        let listener = match TcpListener::bind(&v4_addr).await {
            Ok(l) => l,
            Err(e) => {
                logger::tagged_exception("main", format!("HTTP 绑定 {} 失败: {}", v4_addr, e));
                return;
            }
        };
        logger::tagged_info("main", format!("Sanctuary Core listening on http://{} (IPv4 only)", v4_addr));
        if let Err(e) = axum::serve(listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>()).await {
            logger::tagged_exception("main", format!("HTTP 服务异常退出: {}", e));
        }
        return;
    }

    match TcpListener::bind(&v6_addr).await {
        Ok(v6_listener) => {
            logger::tagged_info("main", format!("Sanctuary Core listening on http://[::1]:{} (IPv6)", port));
            match TcpListener::bind(&v4_addr).await {
                Ok(v4_listener) => {
                    logger::tagged_info("main", format!("Sanctuary Core listening on http://{} (IPv4)", v4_addr));
                    let app_v4 = app.clone();
                    tokio::select! {
                        r = axum::serve(v6_listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>()) => {
                            if let Err(e) = r {
                                logger::tagged_exception("main", format!("IPv6 HTTP 服务异常退出: {}", e));
                            }
                        }
                        r = axum::serve(v4_listener, app_v4.into_make_service_with_connect_info::<std::net::SocketAddr>()) => {
                            if let Err(e) = r {
                                logger::tagged_exception("main", format!("IPv4 HTTP 服务异常退出: {}", e));
                            }
                        }
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                    logger::tagged_info("main", format!("Sanctuary Core dual-stack listening on http://{} (IPv4 + IPv6)", v6_addr));
                    if let Err(e) = axum::serve(v6_listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>()).await {
                        logger::tagged_exception("main", format!("HTTP 双栈服务异常退出: {}", e));
                    }
                }
                Err(e) => {
                    logger::warn(format!("[main] IPv4 绑定失败 ({}), 仅使用 IPv6: {}", e, v6_addr));
                    if let Err(e) = axum::serve(v6_listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>()).await {
                        logger::tagged_exception("main", format!("IPv6 HTTP 服务异常退出: {}", e));
                    }
                }
            }
        }
        Err(e) => {
            logger::warn(format!("[main] IPv6 绑定不可用 ({}), 回退到 IPv4: {}", e, v4_addr));
            let listener = match TcpListener::bind(&v4_addr).await {
                Ok(l) => l,
                Err(bind_err) => {
                    logger::tagged_exception("main", format!("HTTP 绑定 {} 失败: {}", v4_addr, bind_err));
                    return;
                }
            };
            logger::tagged_info("main", format!("Sanctuary Core listening on http://{}", v4_addr));
            if let Err(e) = axum::serve(listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>()).await {
                logger::tagged_exception("main", format!("HTTP 服务异常退出: {}", e));
            }
        }
    }
}

async fn check_username_api(
    State(state): State<AppState>,
    Query(q): Query<CheckUserQuery>,
) -> Json<CheckUserResp> {
    let exists = if q.username.trim().is_empty() {
        false
    } else {
        db::username_exists(&state.pool, &q.username).await
    };
    Json(CheckUserResp { exists })
}

pub(crate) fn cookie_secure_attr() -> &'static str {
    if config::tls_paths().is_some() {
        "; Secure"
    } else {
        ""
    }
}

/// 校验单个路径段是否安全（非空且不含 `..`、斜杠、反斜杠或空字节）。
pub fn is_safe_path_segment(s: &str) -> bool {
    !s.is_empty()
        && !s.contains("..")
        && !s.contains('/')
        && !s.contains('\\')
        && !s.contains('\0')
}

fn ensure_within_dir(base: &std::path::Path, candidate: &std::path::Path) -> bool {
    let Ok(base_canon) = base.canonicalize() else {
        return false;
    };
    let Ok(cand_canon) = candidate.canonicalize() else {
        return false;
    };
    cand_canon.starts_with(&base_canon)
}

#[derive(Clone, Copy)]
struct TextOnlyCompressionPredicate;

impl Predicate for TextOnlyCompressionPredicate {
    fn should_compress<B>(&self, response: &axum::http::Response<B>) -> bool
    where
        B: HttpBody,
    {
        if !config::enable_compression() {
            return false;
        }
        if response.status() != StatusCode::OK {
            return false;
        }
        let headers = response.headers();
        if headers.contains_key(header::CONTENT_ENCODING)
            || headers.contains_key(header::CONTENT_RANGE)
        {
            return false;
        }
        if let Some(len) = headers
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok())
        {
            if len < 256 {
                return false;
            }
        } else if let Some(exact) = response.body().size_hint().exact() {
            if exact < 256 {
                return false;
            }
        }
        let Some(ct) = headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
        else {
            return false;
        };
        let mime = ct.split(';').next().unwrap_or("").trim();
        mime.eq_ignore_ascii_case("text/html")
            || mime.eq_ignore_ascii_case("text/css")
            || mime.eq_ignore_ascii_case("text/javascript")
            || mime.eq_ignore_ascii_case("application/javascript")
            || mime.eq_ignore_ascii_case("application/json")
            || mime.eq_ignore_ascii_case("image/svg+xml")
            || mime.eq_ignore_ascii_case("text/plain")
            || mime.eq_ignore_ascii_case("application/xml")
            || mime.eq_ignore_ascii_case("text/xml")
            || mime.eq_ignore_ascii_case("text/markdown")
    }
}

async fn security_and_minify_middleware(
    req: axum::extract::Request,
    next: middleware::Next,
) -> Response {
    if let (Some(apex_host), Some(host_val)) = (
        config::apex_redirect_host(),
        req.headers().get(header::HOST).and_then(|v| v.to_str().ok()),
    ) {
        let host_only = host_val.trim().split(':').next().unwrap_or("");
        if host_only.eq_ignore_ascii_case(&apex_host) {
            let pq = req
                .uri()
                .path_and_query()
                .map(|x| x.as_str())
                .unwrap_or("/");
            let target = format!("{}{}", config::site_origin(), pq);
            return Response::builder()
                .status(StatusCode::MOVED_PERMANENTLY)
                .header(header::LOCATION, target)
                .header(header::CACHE_CONTROL, "public, max-age=3600")
                .body(Body::empty())
                .unwrap();
        }
    }
    let mut res = next.run(req).await;
    let headers = res.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::X_FRAME_OPTIONS,
        HeaderValue::from_static("SAMEORIGIN"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("strict-origin-when-cross-origin"),
    );
    headers.insert(
        axum::http::HeaderName::from_static("permissions-policy"),
        HeaderValue::from_static("geolocation=(), microphone=(), camera=()"),
    );
    headers.insert(
        axum::http::HeaderName::from_static("x-xss-protection"),
        HeaderValue::from_static("0"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'self'; script-src 'self' 'unsafe-inline' https://cdn.jsdelivr.net https://static.cloudflareinsights.com; style-src 'self' 'unsafe-inline' https://cdn.jsdelivr.net; img-src 'self' data: blob: https:; media-src 'self' blob: https:; font-src 'self' data: https:; connect-src 'self' ws: wss: https:; frame-ancestors 'self'; base-uri 'self'; object-src 'none'",
        ),
    );
    if config::tls_paths().is_some() {
        headers.insert(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000; includeSubDomains"),
        );
    }

    let is_html = res
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|ct| ct.to_ascii_lowercase().starts_with("text/html"))
        .unwrap_or(false);

    if is_html && config::enable_html_minify() {
        let (mut parts, body) = res.into_parts();
        if let Ok(bytes) = axum::body::to_bytes(body, 8 * 1024 * 1024).await {
            if bytes.len() >= 32 * 1024 {
                if let Ok(html) = String::from_utf8(bytes.to_vec()) {
                    let minified = tokio::task::spawn_blocking(move || minify::minify_html(&html))
                        .await
                        .unwrap_or_else(|_| String::from_utf8_lossy(&bytes).into_owned());
                    parts.headers.remove(header::CONTENT_LENGTH);
                    return Response::from_parts(parts, Body::from(minified));
                }
            } else if let Ok(html) = std::str::from_utf8(&bytes) {
                let minified = minify::minify_html(html);
                parts.headers.remove(header::CONTENT_LENGTH);
                return Response::from_parts(parts, Body::from(minified));
            }
            return Response::from_parts(parts, Body::from(bytes));
        }
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }

    res
}

async fn serve_user_source(
    Path((uid, filename)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    if !is_safe_path_segment(&uid) || !is_safe_path_segment(&filename) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let base_dir = PathBuf::from(USER_SOURCE_DIR);
    let file_path = base_dir.join(&uid).join(&filename);
    if !ensure_within_dir(&base_dir, &file_path) {
        return StatusCode::NOT_FOUND.into_response();
    }
    serve_static_file(file_path, &headers).await
}

async fn generate_circular_favicon() {
    let src_path = config::app_base_dir()
        .join(OWNER_SOURCE_DIR)
        .join("avatar.jpg");
    let dst_ico = config::app_base_dir().join("favicon.ico");
    let dst_png = config::app_base_dir().join("favicon-96.png");

    let _ = tokio::task::spawn_blocking(move || {
        let Ok(src_meta) = std::fs::metadata(&src_path) else {
            return;
        };
        let src_mtime = src_meta.modified().unwrap_or(UNIX_EPOCH);
        let ico_fresh = std::fs::metadata(&dst_ico)
            .and_then(|m| m.modified())
            .map(|t| t >= src_mtime)
            .unwrap_or(false);
        let png_fresh = std::fs::metadata(&dst_png)
            .and_then(|m| m.modified())
            .map(|t| t >= src_mtime)
            .unwrap_or(false);
        if ico_fresh && png_fresh {
            return;
        }
        let Ok(bytes) = std::fs::read(&src_path) else {
            return;
        };
        let Ok(img) = image::load_from_memory(&bytes) else {
            return;
        };
        let (w, h) = (img.width(), img.height());
        let side = w.min(h);
        if side == 0 {
            return;
        }
        let cropped = img.crop_imm((w - side) / 2, (h - side) / 2, side, side);

        let make_circle = |size: u32| {
            let mut rgba = cropped
                .resize_exact(size, size, image::imageops::FilterType::Lanczos3)
                .to_rgba8();
            let center = (size as f32 - 1.0) / 2.0;
            let radius = size as f32 / 2.0;
            for (x, y, px) in rgba.enumerate_pixels_mut() {
                let dx = x as f32 - center;
                let dy = y as f32 - center;
                let dist = (dx * dx + dy * dy).sqrt();
                if dist >= radius {
                    px[3] = 0;
                } else if dist > radius - 1.2 {
                    let alpha_factor = ((radius - dist) / 1.2).clamp(0.0, 1.0);
                    px[3] = (px[3] as f32 * alpha_factor).round() as u8;
                }
            }
            image::DynamicImage::ImageRgba8(rgba)
        };

        let mut ico_buf = std::io::Cursor::new(Vec::new());
        if make_circle(48)
            .write_to(&mut ico_buf, image::ImageFormat::Ico)
            .is_ok()
        {
            let _ = std::fs::write(&dst_ico, ico_buf.into_inner());
        }

        let mut png_buf = std::io::Cursor::new(Vec::new());
        if make_circle(96)
            .write_to(&mut png_buf, image::ImageFormat::Png)
            .is_ok()
        {
            let _ = std::fs::write(&dst_png, png_buf.into_inner());
        }
    })
    .await;
}

/// 对 XML 文本节点与属性值进行基础实体转义。
pub fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

fn site_origin_from_headers(headers: &HeaderMap) -> String {
    let configured = config::site_origin();
    if !configured.is_empty() {
        return configured;
    }
    let scheme = if config::tls_paths().is_some() { "https" } else { "http" };
    if let Some(h) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) {
        let host = h.trim();
        let valid = !host.is_empty()
            && host.len() <= 253
            && host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b':');
        if valid {
            return format!("{}://{}", scheme, host);
        }
    }
    format!("{}://localhost:{}", scheme, config::server_port())
}

/// 将 Unix 秒级或毫秒级时间戳格式化为 Sitemap 使用的 `YYYY-MM-DD` 日期。
pub fn format_lastmod(ts: i64) -> Option<String> {
    if ts <= 0 {
        return None;
    }
    let secs = if ts > 1_000_000_000_000 { ts / 1000 } else { ts };
    chrono::DateTime::from_timestamp(secs, 0).map(|dt| dt.format("%Y-%m-%d").to_string())
}

async fn serve_sitemap_xml(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let origin = site_origin_from_headers(&headers);
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n",
    );

    let static_pages = [
        ("/", "daily", "1.0"),
        ("/moments", "daily", "0.9"),
        ("/logs", "weekly", "0.9"),
        ("/albums", "weekly", "0.8"),
        ("/ama", "weekly", "0.6"),
        ("/guestbook", "weekly", "0.6"),
    ];
    for (path, freq, prio) in static_pages {
        xml.push_str(&format!(
            "  <url><loc>{}{}</loc><changefreq>{}</changefreq><priority>{}</priority></url>\n",
            xml_escape(&origin),
            path,
            freq,
            prio
        ));
    }

    let (diaries_res, albums_res) = tokio::join!(
        sqlx::query_as::<_, (i64, i64, i64)>(
            "SELECT id, created_at, updated_at FROM diaries ORDER BY id DESC LIMIT 1000",
        )
        .fetch_all(&state.content_pool),
        sqlx::query_as::<_, (i64, i64, i64)>(
            "SELECT id, created_at, last_upload_at FROM albums WHERE deleted_at IS NULL ORDER BY id DESC LIMIT 1000",
        )
        .fetch_all(&state.content_pool),
    );
    let diaries = diaries_res.unwrap_or_default();
    let albums = albums_res.unwrap_or_default();

    for (id, created_at, updated_at) in diaries {
        let ts = if updated_at > 0 { updated_at } else { created_at };
        let lastmod_tag = format_lastmod(ts)
            .map(|d| format!("<lastmod>{}</lastmod>", d))
            .unwrap_or_default();
        xml.push_str(&format!(
            "  <url><loc>{}/log/{}</loc>{}<changefreq>monthly</changefreq><priority>0.7</priority></url>\n",
            xml_escape(&origin),
            id,
            lastmod_tag
        ));
    }

    for (id, created_at, last_upload_at) in albums {
        let ts = if last_upload_at > 0 { last_upload_at } else { created_at };
        let lastmod_tag = format_lastmod(ts)
            .map(|d| format!("<lastmod>{}</lastmod>", d))
            .unwrap_or_default();
        xml.push_str(&format!(
            "  <url><loc>{}/album/{}</loc>{}<changefreq>monthly</changefreq><priority>0.6</priority></url>\n",
            xml_escape(&origin),
            id,
            lastmod_tag
        ));
    }

    xml.push_str("</urlset>\n");

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/xml; charset=utf-8")
        .header(header::CACHE_CONTROL, "public, max-age=3600")
        .body(Body::from(xml))
        .unwrap()
}

async fn serve_robots_txt(headers: HeaderMap) -> Response {
    let origin = site_origin_from_headers(&headers);
    let body = format!(
        "User-agent: *\n\
         Allow: /\n\
         Disallow: /api/\n\
         Disallow: /edit/\n\
         Disallow: /settings\n\
         Disallow: /login\n\
         Disallow: /logout\n\
         \n\
         Sitemap: {}/sitemap.xml\n",
        origin
    );
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(header::CACHE_CONTROL, "public, max-age=86400")
        .body(Body::from(body))
        .unwrap()
}

async fn serve_favicon() -> Response {
    let file_path = config::app_base_dir().join("favicon.ico");
    if !fs::try_exists(&file_path).await.unwrap_or(false) {
        generate_circular_favicon().await;
    }
    match fs::read(&file_path).await {
        Ok(bytes) => Response::builder()
            .header(header::CONTENT_TYPE, "image/x-icon")
            .header(header::CACHE_CONTROL, "public, max-age=86400")
            .body(Body::from(bytes))
            .unwrap(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn serve_favicon_png() -> Response {
    let file_path = config::app_base_dir().join("favicon-96.png");
    if !fs::try_exists(&file_path).await.unwrap_or(false) {
        generate_circular_favicon().await;
    }
    match fs::read(&file_path).await {
        Ok(bytes) => Response::builder()
            .header(header::CONTENT_TYPE, "image/png")
            .header(header::CACHE_CONTROL, "public, max-age=86400")
            .body(Body::from(bytes))
            .unwrap(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn serve_shell_css(Path(req_hash): Path<String>, headers: HeaderMap) -> Response {
    let (hash, css) = page::shell_css_asset();
    let etag = format!("\"css-{}\"", hash);
    if let Some(inm) = headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()) {
        if inm.trim() == "*" || inm.split(',').any(|t| t.trim() == etag) {
            return Response::builder()
                .status(StatusCode::NOT_MODIFIED)
                .header(header::ETAG, &etag)
                .header(header::CACHE_CONTROL, "public, max-age=31536000, immutable")
                .body(Body::empty())
                .unwrap();
        }
    }
    let clean_hash = req_hash.strip_suffix(".css").unwrap_or(&req_hash);
    let cache_ctrl = if clean_hash == hash {
        "public, max-age=31536000, immutable"
    } else {
        "public, max-age=300"
    };
    Response::builder()
        .header(header::CONTENT_TYPE, "text/css; charset=utf-8")
        .header(header::ETAG, &etag)
        .header(header::CACHE_CONTROL, cache_ctrl)
        .body(Body::from(css))
        .unwrap()
}

async fn serve_style_asset(Path(rel): Path<String>) -> Response {
    let Some(file_path) = style_pack::resolve_style_asset_file(&rel) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(bytes) = fs::read(&file_path).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mime = match file_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        Some("avif") => "image/avif",
        Some("gif") => "image/gif",
        Some("svg") => "image/svg+xml",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("ttf") => "font/ttf",
        Some("otf") => "font/otf",
        _ => "application/octet-stream",
    };
    let mut resp = Response::new(Body::from(bytes));
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    resp.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=86400"),
    );
    resp
}

async fn serve_shell_js(Path(req_hash): Path<String>, headers: HeaderMap) -> Response {
    let (hash, js) = page::shell_js_asset();
    let etag = format!("\"js-{}\"", hash);
    if let Some(inm) = headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()) {
        if inm.trim() == "*" || inm.split(',').any(|t| t.trim() == etag) {
            return Response::builder()
                .status(StatusCode::NOT_MODIFIED)
                .header(header::ETAG, &etag)
                .header(header::CACHE_CONTROL, "public, max-age=31536000, immutable")
                .body(Body::empty())
                .unwrap();
        }
    }
    let clean_hash = req_hash.strip_suffix(".js").unwrap_or(&req_hash);
    let cache_ctrl = if clean_hash == hash {
        "public, max-age=31536000, immutable"
    } else {
        "public, max-age=300"
    };
    Response::builder()
        .header(header::CONTENT_TYPE, "application/javascript; charset=utf-8")
        .header(header::ETAG, &etag)
        .header(header::CACHE_CONTROL, cache_ctrl)
        .body(Body::from(js))
        .unwrap()
}

async fn ensure_optimized_owner_avatar(src_path: PathBuf) -> PathBuf {
    let Ok(src_meta) = fs::metadata(&src_path).await else {
        return src_path;
    };
    if src_meta.len() <= 45 * 1024 {
        return src_path;
    }
    let src_mtime = src_meta.modified().unwrap_or(UNIX_EPOCH);
    let opt_path = src_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join(".avatar_400.jpg");
    if let Ok(opt_meta) = fs::metadata(&opt_path).await {
        if opt_meta.len() > 256 && opt_meta.modified().unwrap_or(UNIX_EPOCH) >= src_mtime {
            return opt_path;
        }
    }
    let src_clone = src_path.clone();
    let opt_clone = opt_path.clone();
    let ok = tokio::task::spawn_blocking(move || {
        let Ok(bytes) = std::fs::read(&src_clone) else {
            return false;
        };
        let Ok(img) = image::load_from_memory(&bytes) else {
            return false;
        };
        let resized = if img.width() > 400 || img.height() > 400 {
            img.resize(400, 400, image::imageops::FilterType::Lanczos3)
        } else {
            img
        };
        let rgb = resized.to_rgb8();
        let tmp_path = opt_clone.with_extension("tmp.jpg");
        if let Ok(mut f) = std::fs::File::create(&tmp_path) {
            let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut f, 84);
            if enc.encode_image(&rgb).is_ok() {
                drop(f);
                if std::fs::rename(&tmp_path, &opt_clone).is_ok() {
                    return true;
                }
            }
        }
        let _ = std::fs::remove_file(&tmp_path);
        false
    })
    .await
    .unwrap_or(false);
    if ok { opt_path } else { src_path }
}

async fn serve_owner_source(Path(filename): Path<String>, headers: HeaderMap) -> Response {
    if !is_safe_path_segment(&filename) || filename.to_ascii_lowercase().ends_with(".toml") {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let base_dir = config::app_base_dir().join(OWNER_SOURCE_DIR);
    let file_path = base_dir.join(&filename);
    if !ensure_within_dir(&base_dir, &file_path) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let serve_path = if filename.eq_ignore_ascii_case("avatar.jpg") {
        ensure_optimized_owner_avatar(file_path).await
    } else {
        file_path
    };
    serve_static_file_with_cache(serve_path, &headers, "public, max-age=86400").await
}

async fn serve_zone_source(
    Path((kind, ts, filename)): Path<(String, String, String)>,
    headers: HeaderMap,
) -> Response {
    if !matches!(kind.as_str(), "image" | "text" | "diary" | "comment" | "media")
        || !is_safe_path_segment(&ts)
        || !is_safe_path_segment(&filename)
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let base_dir = PathBuf::from(ZONE_SOURCE_DIR);
    let file_path = base_dir.join(&kind).join(&ts).join(&filename);
    if !ensure_within_dir(&base_dir, &file_path) {
        return StatusCode::NOT_FOUND.into_response();
    }
    serve_static_file(file_path, &headers).await
}

/// 解析 HTTP `Range` 请求头（支持 `bytes=start-end`、`bytes=start-`、`bytes=-suffix`）。
pub fn parse_byte_range(range_header: &str, file_size: u64) -> Option<(u64, u64)> {
    let s = range_header.trim().strip_prefix("bytes=")?;
    let first = s.split(',').next()?.trim();
    let (start_s, end_s) = first.split_once('-')?;
    if file_size == 0 {
        return None;
    }
    if start_s.is_empty() {
        let suffix: u64 = end_s.parse().ok()?;
        if suffix == 0 {
            return None;
        }
        let start = file_size.saturating_sub(suffix);
        return Some((start, file_size - 1));
    }
    let start: u64 = start_s.parse().ok()?;
    if start >= file_size {
        return None;
    }
    // 对未指定结束字节的开放式 Range（如 bytes=0-），限制单次分片上限为 2MB，减少首帧与拖动等待
    const MAX_CHUNK: u64 = 2 * 1024 * 1024;
    let end = if end_s.is_empty() {
        (start.saturating_add(MAX_CHUNK - 1)).min(file_size - 1)
    } else {
        end_s.parse::<u64>().ok()?.min(file_size - 1)
    };
    if end < start {
        return None;
    }
    Some((start, end))
}

#[derive(Deserialize)]
struct VideoPosterQuery {
    src: String,
}

static POSTER_SEM: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();

fn poster_semaphore() -> &'static tokio::sync::Semaphore {
    POSTER_SEM.get_or_init(|| {
        let n = std::thread::available_parallelism()
            .map(|c| c.get() / 2)
            .unwrap_or(2)
            .clamp(2, 6);
        tokio::sync::Semaphore::new(n)
    })
}

fn is_local_video_ext(ext: &str) -> bool {
    matches!(ext, "mp4" | "m4v" | "webm" | "mov" | "mkv")
}

fn resolve_safe_zone_video(src: &str) -> Option<PathBuf> {
    let clean = src.split('#').next().unwrap_or(src).split('?').next().unwrap_or(src).trim();
    let rel = clean.strip_prefix(&format!("/{}/", ZONE_SOURCE_DIR))?;
    let mut parts = rel.split('/');
    let kind = parts.next()?;
    let ts = parts.next()?;
    let filename = parts.next()?;
    if parts.next().is_some()
        || !matches!(kind, "image" | "text" | "diary" | "comment" | "media")
        || ts.is_empty() || filename.is_empty()
        || ts.contains("..") || ts.contains('\\')
        || filename.contains("..") || filename.contains('\\')
    {
        return None;
    }
    let ext = filename.rsplit('.').next()?.to_lowercase();
    if !is_local_video_ext(&ext) {
        return None;
    }
    Some(PathBuf::from(ZONE_SOURCE_DIR).join(kind).join(ts).join(filename))
}

fn poster_cache_path_for(video_path: &std::path::Path, webp: bool) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    video_path.to_string_lossy().hash(&mut hasher);
    let ext = if webp { "webp" } else { "jpg" };
    PathBuf::from(ZONE_SOURCE_DIR)
        .join(".posters")
        .join(format!("{:016x}_v2.{}", hasher.finish(), ext))
}

async fn ensure_video_poster(video_path: PathBuf, wants_webp: bool) -> Option<PathBuf> {
    let v_meta = fs::metadata(&video_path).await.ok()?;
    if !v_meta.is_file() {
        return None;
    }
    let v_mtime = v_meta.modified().unwrap_or(UNIX_EPOCH);
    let poster_path = poster_cache_path_for(&video_path, wants_webp);

    if let Ok(p_meta) = fs::metadata(&poster_path).await {
        let p_mtime = p_meta.modified().unwrap_or(UNIX_EPOCH);
        if p_meta.len() > 128 && p_mtime >= v_mtime {
            return Some(poster_path);
        }
    }

    let _permit = poster_semaphore().acquire().await.ok()?;
    if let Ok(p_meta) = fs::metadata(&poster_path).await {
        let p_mtime = p_meta.modified().unwrap_or(UNIX_EPOCH);
        if p_meta.len() > 128 && p_mtime >= v_mtime {
            return Some(poster_path);
        }
    }

    let ffmpeg = crate::core::find_ffmpeg()?;
    if let Some(parent) = poster_path.parent() {
        let _ = fs::create_dir_all(parent).await;
    }
    let tmp_path = poster_path.with_extension(if wants_webp { "tmp.webp" } else { "tmp.jpg" });
    let v_owned = video_path.clone();
    let p_owned = poster_path.clone();
    let t_owned = tmp_path.clone();

    let ok = tokio::task::spawn_blocking(move || {
        for seek in ["0.5", "0"] {
            let _ = std::fs::remove_file(&t_owned);
            let mut cmd = crate::core::new_background_command(&ffmpeg);
            cmd.args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-ss",
                seek,
                "-i",
                &v_owned.to_string_lossy(),
                "-frames:v",
                "1",
                "-vf",
                "scale='min(560,iw)':'min(756,ih)':force_original_aspect_ratio=decrease",
            ]);
            if wants_webp {
                cmd.args(["-c:v", "libwebp", "-quality", "75", "-compression_level", "4"]);
            } else {
                cmd.args(["-q:v", "6"]);
            }
            cmd.arg(&t_owned);
            let status = cmd.status();
            if status.map(|s| s.success()).unwrap_or(false)
                && std::fs::metadata(&t_owned).map(|m| m.len() > 128).unwrap_or(false)
            {
                if std::fs::rename(&t_owned, &p_owned).is_ok() {
                    return true;
                }
            }
        }
        let _ = std::fs::remove_file(&t_owned);
        false
    })
    .await
    .unwrap_or(false);

    if ok { Some(poster_path) } else { None }
}

async fn api_video_poster(Query(q): Query<VideoPosterQuery>, headers: HeaderMap) -> Response {
    let Some(video_path) = resolve_safe_zone_video(&q.src) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let wants_webp = headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .map(|a| a.contains("image/webp"))
        .unwrap_or(false);
    let Some(poster_path) = ensure_video_poster(video_path, wants_webp).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mut resp = serve_static_file_with_cache(
        poster_path,
        &headers,
        "public, max-age=31536000, immutable",
    )
    .await;
    resp.headers_mut()
        .insert(header::VARY, HeaderValue::from_static("Accept"));
    resp
}

#[derive(serde::Deserialize)]
struct ThumbQuery {
    src: String,
    w: Option<u32>,
}

fn resolve_safe_zone_image(raw_src: &str) -> Option<PathBuf> {
    let trimmed = raw_src.trim();
    let is_safe_img = |name: &str| {
        let lower = name.to_lowercase();
        lower.ends_with(".jpg")
            || lower.ends_with(".jpeg")
            || lower.ends_with(".png")
            || lower.ends_with(".webp")
            || lower.ends_with(".heic")
            || lower.ends_with(".heif")
            || lower.ends_with(".avif")
    };
    if let Some(filename) = trimmed.strip_prefix("/owner_source/") {
        if filename.is_empty()
            || filename.contains('/')
            || filename.contains("..")
            || filename.contains('\\')
            || filename.contains('\0')
            || !is_safe_img(filename)
        {
            return None;
        }
        return Some(PathBuf::from(OWNER_SOURCE_DIR).join(filename));
    }
    let rel = trimmed.strip_prefix("/zone_source/")?;
    let mut parts = rel.split('/');
    let kind = parts.next()?;
    let ts = parts.next()?;
    let filename = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    if kind.is_empty() || ts.is_empty() || filename.is_empty() {
        return None;
    }
    if [kind, ts, filename]
        .iter()
        .any(|s| s.contains("..") || s.contains('\\') || s.contains('\0'))
    {
        return None;
    }
    if !is_safe_img(filename) {
        return None;
    }
    Some(PathBuf::from(ZONE_SOURCE_DIR).join(kind).join(ts).join(filename))
}

fn thumb_semaphore() -> &'static tokio::sync::Semaphore {
    static SEM: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    SEM.get_or_init(|| {
        let n = std::thread::available_parallelism()
            .map(|c| c.get())
            .unwrap_or(4)
            .clamp(4, 12);
        tokio::sync::Semaphore::new(n)
    })
}

fn thumb_cache_path_for(img_path: &std::path::Path, max_w: u32, webp: bool) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    img_path.to_string_lossy().hash(&mut hasher);
    let ext = if webp { "webp" } else { "jpg" };
    PathBuf::from(ZONE_SOURCE_DIR)
        .join(".thumbs")
        .join(format!("{:016x}_w{}_v3.{}", hasher.finish(), max_w, ext))
}

async fn ensure_image_thumb(img_path: PathBuf, req_w: Option<u32>, wants_webp: bool) -> Option<PathBuf> {
    let i_meta = fs::metadata(&img_path).await.ok()?;
    if !i_meta.is_file() {
        return None;
    }
    let max_w = req_w.unwrap_or(560).clamp(64, 960);
    let max_h = ((max_w as f64) * 1.35).round() as u32;
    let orig_len = i_meta.len();
    // 极小图且无需显式缩放或 WebP 转换时直接返回原图
    if orig_len <= 15 * 1024 && req_w.is_none() && !wants_webp {
        return Some(img_path);
    }
    let i_mtime = i_meta.modified().unwrap_or(UNIX_EPOCH);
    let ffmpeg_opt = crate::core::find_ffmpeg();
    let use_webp = wants_webp && ffmpeg_opt.is_some();
    let thumb_path = thumb_cache_path_for(&img_path, max_w, use_webp);

    if let Ok(t_meta) = fs::metadata(&thumb_path).await {
        let t_mtime = t_meta.modified().unwrap_or(UNIX_EPOCH);
        if t_meta.len() > 128 && t_mtime >= i_mtime {
            return Some(thumb_path);
        }
    }

    let _permit = thumb_semaphore().acquire().await.ok()?;
    if let Ok(t_meta) = fs::metadata(&thumb_path).await {
        let t_mtime = t_meta.modified().unwrap_or(UNIX_EPOCH);
        if t_meta.len() > 128 && t_mtime >= i_mtime {
            return Some(thumb_path);
        }
    }

    if let Some(parent) = thumb_path.parent() {
        let _ = fs::create_dir_all(parent).await;
    }
    let tmp_path = thumb_path.with_extension(if use_webp { "tmp.webp" } else { "tmp.jpg" });
    let i_owned = img_path.clone();
    let t_owned = thumb_path.clone();
    let tmp_owned = tmp_path.clone();

    let ok = tokio::task::spawn_blocking(move || {
        let vf = format!(
            "scale='min({max_w},iw)':'min({max_h},ih)':force_original_aspect_ratio=decrease"
        );
        // 浏览器支持 WebP 时优先用 ffmpeg 输出 WebP
        if use_webp {
            if let Some(ref ffmpeg) = ffmpeg_opt {
                let _ = std::fs::remove_file(&tmp_owned);
                let status = crate::core::new_background_command(ffmpeg)
                    .args([
                        "-y",
                        "-hide_banner",
                        "-loglevel",
                        "error",
                        "-i",
                        &i_owned.to_string_lossy(),
                        "-frames:v",
                        "1",
                        "-vf",
                        &vf,
                        "-c:v",
                        "libwebp",
                        "-quality",
                        "75",
                        "-compression_level",
                        "4",
                        &tmp_owned.to_string_lossy(),
                    ])
                    .status();
                if status.map(|s| s.success()).unwrap_or(false)
                    && std::fs::metadata(&tmp_owned).map(|m| m.len() > 128).unwrap_or(false)
                    && std::fs::rename(&tmp_owned, &t_owned).is_ok()
                {
                    return true;
                }
                let _ = std::fs::remove_file(&tmp_owned);
            }
            return false;
        }
        // JPEG 路径：优先使用 Rust image crate 快速解码缩放 JPEG/PNG
        let lower = i_owned.to_string_lossy().to_lowercase();
        if lower.ends_with(".jpg") || lower.ends_with(".jpeg") || lower.ends_with(".png") {
            if let Ok(img) = image::open(&i_owned) {
                let (w, h) = (img.width(), img.height());
                let resized = if w > max_w || h > max_h {
                    img.resize(max_w, max_h, image::imageops::FilterType::Triangle)
                } else {
                    img
                };
                let rgb = resized.to_rgb8();
                let mut out = std::fs::File::create(&tmp_owned).ok();
                if let Some(ref mut f) = out {
                    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(f, 74);
                    if enc.encode_image(&rgb).is_ok() {
                        drop(out);
                        if std::fs::rename(&tmp_owned, &t_owned).is_ok() {
                            return true;
                        }
                    }
                }
                let _ = std::fs::remove_file(&tmp_owned);
            }
        }
        // WebP/HEIC/AVIF 等格式走 ffmpeg 兜底转 JPEG
        if let Some(ffmpeg) = ffmpeg_opt {
            let _ = std::fs::remove_file(&tmp_owned);
            let status = crate::core::new_background_command(&ffmpeg)
                .args([
                    "-y",
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-i",
                    &i_owned.to_string_lossy(),
                    "-frames:v",
                    "1",
                    "-vf",
                    &vf,
                    "-q:v",
                    "4",
                    &tmp_owned.to_string_lossy(),
                ])
                .status();
            if status.map(|s| s.success()).unwrap_or(false)
                && std::fs::metadata(&tmp_owned).map(|m| m.len() > 128).unwrap_or(false)
                && std::fs::rename(&tmp_owned, &t_owned).is_ok()
            {
                return true;
            }
            let _ = std::fs::remove_file(&tmp_owned);
        }
        false
    })
    .await
    .unwrap_or(false);

    if ok { Some(thumb_path) } else { Some(img_path) }
}

#[derive(Deserialize)]
struct ExtImgQuery {
    url: String,
}

fn ext_img_semaphore() -> &'static tokio::sync::Semaphore {
    static SEM: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    SEM.get_or_init(|| {
        let n = std::thread::available_parallelism()
            .map(|c| c.get() * 2)
            .unwrap_or(6)
            .clamp(6, 16);
        tokio::sync::Semaphore::new(n)
    })
}

/// 判断外部图片主机是否在允许代理缓存的白名单内（防范 SSRF）。
pub fn is_allowed_ext_img_host(host: &str) -> bool {
    let h = host.trim().to_ascii_lowercase();
    let h = h.split(':').next().unwrap_or("");
    if h.is_empty() {
        return false;
    }
    const EXACT: &[&str] = &[
        "pbs.twimg.com",
        "abs.twimg.com",
        "ton.twimg.com",
        "video.twimg.com",
        "qzonestyle.gtimg.cn",
        "ali-imgs.acfun.cn",
        "cdn.jsdelivr.net",
    ];
    if EXACT.contains(&h) {
        return true;
    }
    const SUFFIXES: &[&str] = &[
        "qpic.cn",
        "photo.store.qq.com",
        "qlogo.cn",
    ];
    if SUFFIXES
        .iter()
        .any(|suf| h == *suf || h.ends_with(&format!(".{}", suf)))
    {
        return true;
    }
    config::ext_img_allowed_hosts().iter().any(|rule| {
        if let Some(suf) = rule.strip_prefix('.') {
            !suf.is_empty() && (h == suf || h.ends_with(&format!(".{}", suf)))
        } else {
            h == rule.as_str()
        }
    })
}

/// 校验外部图片 URL 是否符合安全协议与白名单主机要求。
pub fn is_allowed_ext_img_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 2048 || trimmed.chars().any(|c| c.is_control()) {
        return false;
    }
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return false;
    }
    let authority = rest.split('/').next().unwrap_or("").trim();
    if authority.is_empty()
        || authority.contains('@')
        || authority.contains(' ')
        || authority.contains("..")
        || authority.contains(':')
    {
        return false;
    }
    is_allowed_ext_img_host(authority)
}

/// 根据文件魔数嗅探常见图片格式扩展名（GIF / PNG / JPEG / WebP / AVIF / SVG）。
pub fn sniff_image_ext(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() < 8 {
        return None;
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some("gif");
    }
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some("png");
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("jpg");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("webp");
    }
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        let brand = &bytes[8..12];
        if brand == b"avif" || brand == b"avis" {
            return Some("avif");
        }
    }
    let head_len = bytes.len().min(512);
    let head = String::from_utf8_lossy(&bytes[..head_len]).to_ascii_lowercase();
    let trimmed = head.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    if trimmed.starts_with("<svg") || (trimmed.starts_with("<?xml") && head.contains("<svg")) {
        return Some("svg");
    }
    None
}

fn ext_cache_key(url: &str) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, url.as_bytes());
    let mut hex = String::with_capacity(32);
    for b in &digest.as_ref()[..16] {
        hex.push_str(&format!("{:02x}", b));
    }
    hex
}

async fn find_existing_ext_cache(cache_dir: &std::path::Path, key: &str) -> Option<PathBuf> {
    for ext in ["webp", "jpg", "png", "gif", "svg", "avif"] {
        let p = cache_dir.join(format!("{}.{}", key, ext));
        if fs::metadata(&p)
            .await
            .map(|m| m.is_file() && m.len() > 0)
            .unwrap_or(false)
        {
            return Some(p);
        }
    }
    None
}

async fn ensure_ext_image_cached(url: &str) -> Option<PathBuf> {
    let trimmed = url.trim();
    if !is_allowed_ext_img_url(trimmed) {
        return None;
    }
    let cache_dir = PathBuf::from(ZONE_SOURCE_DIR).join(".ext_cache");
    let key = ext_cache_key(trimmed);
    if let Some(hit) = find_existing_ext_cache(&cache_dir, &key).await {
        return Some(hit);
    }

    let fail_path = cache_dir.join(format!("{}.fail", key));
    if let Ok(meta) = fs::metadata(&fail_path).await {
        if let Ok(modified) = meta.modified() {
            if SystemTime::now()
                .duration_since(modified)
                .map(|d| d.as_secs() < 600)
                .unwrap_or(false)
            {
                return None;
            }
        }
    }

    let _permit = ext_img_semaphore().acquire().await.ok()?;
    if let Some(hit) = find_existing_ext_cache(&cache_dir, &key).await {
        return Some(hit);
    }
    let _ = fs::create_dir_all(&cache_dir).await;

    let url_owned = trimmed.to_string();
    let dir_owned = cache_dir.clone();
    let key_owned = key.clone();
    let fail_owned = fail_path.clone();

    tokio::task::spawn_blocking(move || -> Option<PathBuf> {
        let out = crate::core::new_background_command("curl")
            .args([
                "-fsSL",
                "--proto",
                "=http,https",
                "--connect-timeout",
                "4",
                "--max-time",
                "12",
                "--max-filesize",
                "15728640",
                "-A",
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36",
                &url_owned,
            ])
            .output()
            .ok();

        let bytes = match out {
            Some(o) if o.status.success() && !o.stdout.is_empty() => o.stdout,
            _ => {
                let _ = std::fs::write(&fail_owned, b"1");
                return None;
            }
        };
        let Some(ext) = sniff_image_ext(&bytes) else {
            let _ = std::fs::write(&fail_owned, b"1");
            return None;
        };
        let final_path = dir_owned.join(format!("{}.{}", key_owned, ext));
        let tmp_path = dir_owned.join(format!("{}.tmp.{}", key_owned, ext));
        if std::fs::write(&tmp_path, &bytes).is_ok() && std::fs::rename(&tmp_path, &final_path).is_ok() {
            let _ = std::fs::remove_file(&fail_owned);
            return Some(final_path);
        }
        let _ = std::fs::remove_file(&tmp_path);
        None
    })
    .await
    .ok()
    .flatten()
}

async fn api_ext_img(Query(q): Query<ExtImgQuery>, headers: HeaderMap) -> Response {
    let raw = q.url.trim();
    if !is_allowed_ext_img_url(raw) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(cached_path) = ensure_ext_image_cached(raw).await else {
        return StatusCode::BAD_GATEWAY.into_response();
    };
    serve_static_file_with_cache(
        cached_path,
        &headers,
        "public, max-age=31536000, immutable",
    )
    .await
}

async fn api_thumb(Query(q): Query<ThumbQuery>, headers: HeaderMap) -> Response {
    let trimmed_src = q.src.trim();
    let img_path = if trimmed_src.starts_with("http://") || trimmed_src.starts_with("https://") {
        if !is_allowed_ext_img_url(trimmed_src) {
            return StatusCode::FORBIDDEN.into_response();
        }
        let Some(cached) = ensure_ext_image_cached(trimmed_src).await else {
            return StatusCode::BAD_GATEWAY.into_response();
        };
        let ext = cached
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase());
        if matches!(ext.as_deref(), Some("gif") | Some("svg")) {
            return serve_static_file_with_cache(
                cached,
                &headers,
                "public, max-age=31536000, immutable",
            )
            .await;
        }
        cached
    } else {
        let Some(local) = resolve_safe_zone_image(trimmed_src) else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        local
    };
    let wants_webp = headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .map(|a| a.contains("image/webp"))
        .unwrap_or(false);
    let Some(serve_path) = ensure_image_thumb(img_path, q.w, wants_webp).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mut resp = serve_static_file_with_cache(
        serve_path,
        &headers,
        "public, max-age=31536000, immutable",
    )
    .await;
    resp.headers_mut()
        .insert(header::VARY, HeaderValue::from_static("Accept"));
    resp
}

fn build_etag(file_size: u64, mtime: SystemTime) -> String {
    let nanos = mtime
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("\"{:x}-{:x}\"", file_size, nanos)
}

async fn serve_static_file(file_path: PathBuf, headers: &HeaderMap) -> Response {
    let ext = file_path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_lowercase());
    let is_owner_asset = file_path
        .to_string_lossy()
        .contains(OWNER_SOURCE_DIR);
    let is_media = matches!(
        ext.as_deref(),
        Some("png") | Some("jpg") | Some("jpeg") | Some("webp") | Some("gif")
        | Some("avif") | Some("heic") | Some("heif") | Some("jxl")
        | Some("mp4") | Some("m4v") | Some("webm") | Some("mov") | Some("mkv")
    );
    let cache_ctrl = if is_owner_asset {
        "public, max-age=2592000"
    } else if is_media {
        "public, max-age=2592000"
    } else {
        "no-cache"
    };
    serve_static_file_with_cache(file_path, headers, cache_ctrl).await
}

pub(crate) async fn serve_static_file_with_cache(
    file_path: PathBuf,
    headers: &HeaderMap,
    cache_ctrl: &'static str,
) -> Response {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};

    let Ok(mut file) = fs::File::open(&file_path).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(meta) = file.metadata().await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !meta.is_file() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let file_size = meta.len();
    let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
    let etag = build_etag(file_size, mtime);

    if let Some(inm) = headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()) {
        if inm.trim() == "*" || inm.split(',').any(|t| t.trim() == etag) {
            return Response::builder()
                .status(StatusCode::NOT_MODIFIED)
                .header(header::ETAG, &etag)
                .header(header::CACHE_CONTROL, cache_ctrl)
                .body(Body::empty())
                .unwrap();
        }
    }

    let ext = file_path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_lowercase());
    let mime = match ext.as_deref() {
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("svg") => "image/svg+xml",
        Some("avif") => "image/avif",
        Some("heic") => "image/heic",
        Some("heif") => "image/heif",
        Some("jxl") => "image/jxl",
        Some("mp4") | Some("m4v") => "video/mp4",
        Some("webm") => "video/webm",
        Some("mov") => "video/quicktime",
        Some("mkv") => "video/x-matroska",
        Some("json") => "application/json; charset=utf-8",
        Some("md") => "text/markdown; charset=utf-8",
        Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    };

    if let Some(range_val) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        let Some((start, end)) = parse_byte_range(range_val, file_size) else {
            return Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{}", file_size))
                .header(header::ACCEPT_RANGES, "bytes")
                .body(Body::empty())
                .unwrap();
        };
        let chunk_len = end - start + 1;
        if file.seek(std::io::SeekFrom::Start(start)).await.is_err() {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
        let mut buf = vec![0u8; chunk_len as usize];
        if file.read_exact(&mut buf).await.is_err() {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
        return Response::builder()
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_TYPE, mime)
            .header(header::ACCEPT_RANGES, "bytes")
            .header(
                header::CONTENT_RANGE,
                format!("bytes {}-{}/{}", start, end, file_size),
            )
            .header(header::CONTENT_LENGTH, chunk_len.to_string())
            .header(header::ETAG, &etag)
            .header(header::CACHE_CONTROL, cache_ctrl)
            .body(Body::from(buf))
            .unwrap();
    }

    let mut bytes = Vec::with_capacity(file_size.min(64 * 1024 * 1024) as usize);
    if file.read_to_end(&mut bytes).await.is_err() {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    Response::builder()
        .header(header::CONTENT_TYPE, mime)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, file_size.to_string())
        .header(header::ETAG, &etag)
        .header(header::CACHE_CONTROL, cache_ctrl)
        .body(Body::from(bytes))
        .unwrap()
}

async fn save_user_avatar(pool: &SqlitePool, uid: &str, bytes: &[u8]) -> Result<String, &'static str> {
    let user_dir = PathBuf::from(USER_SOURCE_DIR).join(uid);
    fs::create_dir_all(&user_dir)
        .await
        .map_err(|_| "创建用户资源目录失败")?;

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let filename = format!("avatar_{}.jpg", ts);
    let file_path = user_dir.join(&filename);

    fs::write(&file_path, bytes)
        .await
        .map_err(|_| "保存头像文件失败")?;

    let public_url = format!("/{}/{}/{}", USER_SOURCE_DIR, uid, filename);
    db::update_avatar(pool, uid, &public_url).await;
    Ok(public_url)
}

async fn login_submit(
    State(state): State<AppState>,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> Response {
    let mut mode = String::from("login");
    let mut username = String::new();
    let mut password = String::new();
    let mut old_password = String::new();
    let mut new_password = String::new();
    let mut avatar_bytes: Option<Vec<u8>> = None;

    while let Ok(Some(field)) = multipart.next_field().await {
        match field.name() {
            Some("mode") => mode = field.text().await.unwrap_or_default(),
            Some("username") => username = field.text().await.unwrap_or_default(),
            Some("password") => password = field.text().await.unwrap_or_default(),
            Some("old_password") => old_password = field.text().await.unwrap_or_default(),
            Some("new_password") => new_password = field.text().await.unwrap_or_default(),
            Some("avatar") => {
                if let Ok(data) = field.bytes().await {
                    if !data.is_empty() {
                        avatar_bytes = Some(data.to_vec());
                    }
                }
            }
            _ => {}
        }
    }

    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());

    if let Some(user) = db::get_user_by_cookie(&state.pool, cookie).await {
        let mut profile_changed = false;
        let mut latest_username = user.username.clone();
        let mut latest_avatar = user.avatar_url.clone();

        if !username.trim().is_empty() {
            if let Err(msg) = db::update_username(&state.pool, &user.id, &username).await {
                return (StatusCode::BAD_REQUEST, msg).into_response();
            }
            let trimmed = username.trim().to_string();
            if trimmed != latest_username {
                latest_username = trimmed;
                profile_changed = true;
            }
        }
        if !old_password.is_empty() || !new_password.is_empty() {
            if let Err(msg) =
                db::update_password(&state.pool, &user.id, &old_password, &new_password).await
            {
                return (StatusCode::BAD_REQUEST, msg).into_response();
            }
        }
        if let Some(bytes) = avatar_bytes {
            match save_user_avatar(&state.pool, &user.id, &bytes).await {
                Ok(url) => {
                    latest_avatar = url;
                    profile_changed = true;
                }
                Err(msg) => return (StatusCode::INTERNAL_SERVER_ERROR, msg).into_response(),
            }
        }
        if profile_changed {
            content_db::sync_user_profile(
                &state.content_pool,
                &user.id,
                &user.username,
                &latest_username,
                &latest_avatar,
            )
            .await;
        }
        return StatusCode::OK.into_response();
    }

    let auth_res = if mode == "register" {
        db::register_user(&state.pool, &username, &password).await
    } else {
        db::login_user(&state.pool, &username, &password).await
    };

    match auth_res {
        Ok((uid, token)) => {
            if mode == "register" {
                if let Some(bytes) = avatar_bytes {
                    if let Err(msg) = save_user_avatar(&state.pool, &uid, &bytes).await {
                        return (StatusCode::INTERNAL_SERVER_ERROR, msg).into_response();
                    }
                }
            }
            let mut res = StatusCode::OK.into_response();
            let cookie_val = format!(
                "sanctuary_session={}; Path=/; HttpOnly; SameSite=Lax{}",
                token,
                cookie_secure_attr()
            );
            res.headers_mut()
                .insert(header::SET_COOKIE, HeaderValue::from_str(&cookie_val).unwrap());
            res
        }
        Err(msg) => (StatusCode::BAD_REQUEST, msg).into_response(),
    }
}

async fn logout_action() -> Response {
    let mut res = Redirect::to("/").into_response();
    let cookie_val = format!(
        "sanctuary_session=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0{}",
        cookie_secure_attr()
    );
    res.headers_mut()
        .insert(header::SET_COOKIE, HeaderValue::from_str(&cookie_val).unwrap());
    res
}

/// 打包服务端当前全量数据快照（toml + 头像 + 说说 + 日志 + 相册），作为同步唯一基准
async fn build_full_sync_packet(state: &AppState) -> DeckPacket {
    let (zone_setting, moments, diary_records, albums) = tokio::join!(
        load_zone_setting(),
        content_db::list_all_moments(&state.content_pool),
        content_db::list_all_diaries(&state.content_pool),
        content_db::list_all_albums(&state.content_pool),
    );
    let avatar_base64 = if zone_setting.avatar.trim().is_empty() {
        None
    } else {
        let avatar_path = config::app_base_dir()
            .join(OWNER_SOURCE_DIR)
            .join(zone_setting.avatar.trim());
        fs::read(avatar_path).await.ok().map(|b| BASE64.encode(b))
    };
    let diaries: Vec<content_db::DiarySyncItem> = diary_records
        .into_iter()
        .map(|d| {
            let title = d
                .markdown
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty() && !l.starts_with('<'))
                .map(|l| l.trim_start_matches('#').trim().chars().take(60).collect())
                .unwrap_or_else(|| format!("日志 #{}", d.id));
            content_db::DiarySyncItem {
                id: d.id,
                title,
                markdown: d.markdown,
                md_url: d.md_url,
                images: Vec::new(),
                likes: d.likes,
                comments_json_url: d.comments_json_url,
                created_at: d.created_at,
            }
        })
        .collect();

    DeckPacket::FullSyncData {
        zone_setting,
        avatar_base64,
        moments,
        diaries,
        albums,
    }
}

async fn send_full_sync(socket: &mut WebSocket, state: &AppState) {
    let snapshot = build_full_sync_packet(state).await;
    if let Ok(json) = serde_json::to_string(&snapshot) {
        let _ = socket.send(Message::Text(json)).await;
    }
}

async fn deck_ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_deck_socket(socket, state))
}

async fn handle_deck_socket(mut socket: WebSocket, state: AppState) {
    logger::tagged_info("Deck", "sanctuary-deck 已连接，正在推送服务端全量基准数据...");
    // 客户端一连上就自动下发服务端最新全量数据（toml + 头像 + 说说 + 日志 + 相册）
    send_full_sync(&mut socket, &state).await;

    let (whep_tx, mut whep_rx) = tokio::sync::mpsc::unbounded_channel::<(String, String)>();
    state.live.register_deck_whep_sender(whep_tx).await;
    let (quality_tx, mut quality_rx) = tokio::sync::mpsc::unbounded_channel::<(Option<u32>, u32)>();
    state.live.register_deck_quality_sender(quality_tx).await;

    let mut chat_rx = state.live.chat_tx.subscribe();
    let mut status_tick = tokio::time::interval(Duration::from_secs(2));
    status_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        let msg = tokio::select! {
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(m)) => m,
                    _ => break,
                }
            }
            whep_req = whep_rx.recv() => {
                if let Some((request_id, offer_sdp)) = whep_req {
                    let pkt = DeckPacket::WhepOffer { request_id, offer_sdp };
                    if let Ok(raw) = serde_json::to_string(&pkt) {
                        if socket.send(Message::Text(raw)).await.is_err() {
                            break;
                        }
                    }
                }
                continue;
            }
            quality_req = quality_rx.recv() => {
                if let Some((max_height, target_fps)) = quality_req {
                    let pkt = DeckPacket::SetLiveQuality { max_height, target_fps };
                    if let Ok(raw) = serde_json::to_string(&pkt) {
                        if socket.send(Message::Text(raw)).await.is_err() {
                            break;
                        }
                    }
                }
                continue;
            }
            chat_res = chat_rx.recv() => {
                if let Ok(chat) = chat_res {
                    let pkt = DeckPacket::LiveChat {
                        username: chat.username,
                        content: chat.content,
                        ts: chat.ts,
                    };
                    if let Ok(raw) = serde_json::to_string(&pkt) {
                        if socket.send(Message::Text(raw)).await.is_err() {
                            break;
                        }
                    }
                }
                continue;
            }
            _ = status_tick.tick() => {
                let current = state.live.current.read().await.clone();
                let pkt = DeckPacket::LiveStatus {
                    active: current.is_some(),
                    viewers: state.live.viewer_count(),
                    title: current.map(|s| s.title).unwrap_or_default(),
                };
                if let Ok(raw) = serde_json::to_string(&pkt) {
                    if socket.send(Message::Text(raw)).await.is_err() {
                        break;
                    }
                }
                continue;
            }
        };
        match msg {
            Message::Text(text) => {
                if let Ok(packet) = serde_json::from_str::<DeckPacket>(&text) {
                    match packet {
                        DeckPacket::Ping => {
                            let reply = serde_json::to_string(&DeckPacket::Pong).unwrap();
                            let _ = socket.send(Message::Text(reply)).await;
                        }
                        DeckPacket::RequestFullSync => {
                            send_full_sync(&mut socket, &state).await;
                        }
                        DeckPacket::UpdateZoneSetting {
                            blog_name,
                            nickname,
                            badge,
                            bio,
                            socials,
                            avatar_base64,
                            intro_md,
                            moment_card_style,
                        } => {
                            let mut setting = load_zone_setting().await;
                            setting.blog_name = blog_name;
                            setting.nickname = nickname;
                            setting.badge = badge;
                            setting.bio = bio;
                            setting.socials = socials.into_iter().map(|mut s| {
                                let resolved = config::resolve_social_name_from_url(&s.url);
                                if !resolved.is_empty() { s.name = resolved; }
                                s
                            }).collect();
                            setting.intro_md = intro_md;
                            if let Some(style) = moment_card_style {
                                setting.moment_card_style = style;
                            }

                            if let Some(b64) = avatar_base64 {
                                let clean = b64.split(',').last().unwrap_or(&b64).trim();
                                if let Ok(bytes) = BASE64.decode(clean) {
                                    let avatar_path = config::app_base_dir()
                                        .join(OWNER_SOURCE_DIR)
                                        .join("avatar.jpg");
                                    if fs::write(&avatar_path, bytes).await.is_ok() {
                                        setting.avatar = "avatar.jpg".to_string();
                                        generate_circular_favicon().await;
                                    }
                                }
                            }

                            let resp = match save_zone_setting(&setting).await {
                                Ok(_) => DeckPacket::SettingUpdated {
                                    ok: true,
                                    message: "zone_setting.toml 已更新".to_string(),
                                },
                                Err(e) => DeckPacket::SettingUpdated {
                                    ok: false,
                                    message: e,
                                },
                            };
                            let _ = socket
                                .send(Message::Text(serde_json::to_string(&resp).unwrap()))
                                .await;
                            send_full_sync(&mut socket, &state).await;
                        }
                        DeckPacket::PublishMoment { text, images } => {
                            let resp = match content_db::create_moment(&state.content_pool, &text, &images).await {
                                Ok(id) => DeckPacket::ActionResult {
                                    ok: true,
                                    message: format!("说说 #{} 发布成功", id),
                                },
                                Err(e) => DeckPacket::ActionResult { ok: false, message: e },
                            };
                            let _ = socket
                                .send(Message::Text(serde_json::to_string(&resp).unwrap()))
                                .await;
                            send_full_sync(&mut socket, &state).await;
                        }
                        DeckPacket::PublishDiary {
                            title: _,
                            markdown,
                            images: _,
                        } => {
                            let resp = match content_db::create_diary(&state.content_pool, &markdown).await {
                                Ok(id) => DeckPacket::ActionResult {
                                    ok: true,
                                    message: format!("日志 #{} 发布成功", id),
                                },
                                Err(e) => DeckPacket::ActionResult { ok: false, message: e },
                            };
                            let _ = socket
                                .send(Message::Text(serde_json::to_string(&resp).unwrap()))
                                .await;
                            send_full_sync(&mut socket, &state).await;
                        }
                        DeckPacket::PublishAlbum { album_name,description, images,} => {
                            let resp = match content_db::create_album(&state.content_pool, &album_name, &description, &images).await {
                                Ok(id) => DeckPacket::ActionResult {
                                    ok: true,
                                    message: format!("相册 #{} 创建成功", id),
                                },
                                Err(e) => DeckPacket::ActionResult { ok: false, message: e },
                            };
                            let _ = socket
                                .send(Message::Text(serde_json::to_string(&resp).unwrap()))
                                .await;
                            send_full_sync(&mut socket, &state).await;
                        }
                        DeckPacket::StartLive {
                            title,
                            description,
                            stream_url,
                            share_screen,
                            share_system_audio,
                            share_mic,
                            share_camera,
                            public_ipv4,
                            public_ipv6,
                            direct_webrtc_port,
                            direct_ready,
                            source_width,
                            source_height,
                            source_fps,
                        } => {
                            logger::tagged_info(
                                "Deck",
                                format!(
                                    "直播开启: {} (screen={}, sys_audio={}, mic={}, cam={}, source={}x{}@{}fps, deck_v4={:?}, deck_v6={:?})",
                                    title, share_screen, share_system_audio, share_mic, share_camera,
                                    source_width, source_height, source_fps, public_ipv4, public_ipv6
                                ),
                            );
                            state.live.update_deck_network(
                                public_ipv4,
                                public_ipv6,
                                direct_webrtc_port,
                                direct_ready,
                            );
                            state
                                .live
                                .start_with_tracks_desc_and_source(
                                    title.clone(),
                                    description,
                                    stream_url,
                                    share_screen || share_camera,
                                    share_system_audio || share_mic,
                                    source_width,
                                    source_height,
                                    source_fps,
                                )
                                .await;
                            let status = DeckPacket::LiveStatus {
                                active: true,
                                viewers: state.live.viewer_count(),
                                title,
                            };
                            if let Ok(raw) = serde_json::to_string(&status) {
                                let _ = socket.send(Message::Text(raw)).await;
                            }
                        }
                        DeckPacket::LiveNetworkUpdate {
                            public_ipv4,
                            public_ipv6,
                            direct_webrtc_port,
                            direct_ready,
                        } => {
                            logger::info(format!(
                                "[NetProbe] 收到输出端网络更新: IPv4={:?}, IPv6={:?}, port={:?}, direct_ready={}",
                                public_ipv4, public_ipv6, direct_webrtc_port, direct_ready
                            ));
                            state.live.update_deck_network(
                                public_ipv4,
                                public_ipv6,
                                direct_webrtc_port,
                                direct_ready,
                            );
                        }
                        DeckPacket::WhepAnswer {
                            request_id,
                            answer_sdp,
                            error,
                        } => {
                            state
                                .live
                                .complete_deck_whep_answer(&request_id, answer_sdp, error)
                                .await;
                        }
                        DeckPacket::StopLive => {
                            logger::tagged_info("Deck", "直播结束");
                            state.live.stop().await;
                            let status = DeckPacket::LiveStatus {
                                active: false,
                                viewers: state.live.viewer_count(),
                                title: String::new(),
                            };
                            if let Ok(raw) = serde_json::to_string(&status) {
                                let _ = socket.send(Message::Text(raw)).await;
                            }
                        }
                        DeckPacket::LiveChat {
                            username,
                            content,
                            ..
                        } => {
                            let _ = state.live.push_chat(username, content).await;
                        }
                        _ => {}
                    }
                }
            }
            Message::Binary(chunk) => {
                state.live.push_chunk_async(chunk).await;
            }
            _ => {}
        }
    }
    state.live.clear_deck_whep_sender().await;
    state.live.stop().await;
    logger::tagged_info("Deck", "sanctuary-deck 已断开（已自动下播）");
}

#[derive(Deserialize)]
struct WebMomentReq {
    text: String,
    #[serde(default)]
    images: Vec<String>,
}

#[allow(dead_code)]
#[derive(Deserialize)]
struct WebDiaryReq {
    title: String,
    markdown: String,
    #[serde(default)]
    images: Vec<String>,
}

#[derive(Deserialize)]
struct WebAlbumReq {
    album_name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    images: Vec<String>,
}

#[derive(Deserialize)]
struct WebAppendAlbumReq {
    album_id: i64,
    #[serde(default)]
    images: Vec<String>,
}

#[derive(Deserialize)]
struct WebZoneSettingReq {
    blog_name: String,
    nickname: String,
    #[serde(default)]
    badge: String,
    bio: String,
    #[serde(default)]
    socials: Vec<config::SocialLink>,
    avatar_base64: Option<String>,
    #[serde(default)]
    intro_md: String,
    #[serde(default)]
    moment_card_style: Option<String>,
}

async fn verify_web_owner(state: &AppState, headers: &HeaderMap) -> bool {
    if auth::verify_owner_headers(headers) {
        return true;
    }
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    matches!(
        db::get_user_by_cookie(&state.pool, cookie).await,
        Some(u) if config::is_owner_username(&u.username)
    )
}

/// 公开查询当前直播状态与在线人数：`GET /api/live/status`（供首页实时直播入口轮询与预览挂载）。
async fn api_live_status(State(state): State<AppState>) -> Json<serde_json::Value> {
    let zone = load_zone_setting().await;
    let owner_name = zone.display_owner_name().to_string();
    let viewers = state.live.viewer_count();
    let (webrtc_video_pkts, webrtc_audio_pkts) = state.live.webrtc_packet_counts();
    let (webrtc_video_sent, webrtc_audio_sent) = state.live.webrtc_sent_counts();
    let webrtc_server_state = state.live.webrtc_server_state();
    let network = state.live.network_snapshot();
    let current = state.live.current.read().await.clone();
    match current {
        Some(session) => {
            let mime = session.mse_mime();
            Json(serde_json::json!({
                "active": true,
                "title": session.title,
                "description": session.description,
                "stream_url": session.stream_url.unwrap_or_default(),
                "mime": mime,
                "has_video": session.has_video,
                "has_audio": session.has_audio,
                "webrtc": state.live.is_webrtc_active(),
                "webrtc_video_pkts": webrtc_video_pkts,
                "webrtc_audio_pkts": webrtc_audio_pkts,
                "webrtc_video_sent": webrtc_video_sent,
                "webrtc_audio_sent": webrtc_audio_sent,
                "webrtc_server_state": webrtc_server_state,
                "network": network,
                "viewers": viewers,
                "owner_name": owner_name,
                "started_at": session.started_at,
                "source_width": session.source_width,
                "source_height": session.source_height,
                "source_fps": session.source_fps,
                "target_max_height": session.target_max_height,
                "target_fps": session.target_fps,
                "ingest_source": session.ingest_source,
                "flv_url": "/api/live/flv",
                "hls_url": "/api/live/hls/index.m3u8",
                "rtmp_port": config::live_rtmp_port(),
                "srt_port": config::live_srt_port(),
            }))
        }
        None => Json(serde_json::json!({
            "active": false,
            "title": "",
            "description": "",
            "stream_url": "",
            "mime": "",
            "has_video": false,
            "has_audio": false,
            "webrtc": false,
            "webrtc_video_pkts": 0,
            "webrtc_audio_pkts": 0,
            "webrtc_video_sent": 0,
            "webrtc_audio_sent": 0,
            "webrtc_server_state": "None/None/None",
            "network": network,
            "viewers": 0,
            "owner_name": owner_name,
            "started_at": 0,
            "source_width": 0,
            "source_height": 0,
            "source_fps": 30,
            "target_max_height": null,
            "target_fps": 30,
            "ingest_source": "",
            "flv_url": "/api/live/flv",
            "hls_url": "/api/live/hls/index.m3u8",
            "rtmp_port": config::live_rtmp_port(),
            "srt_port": config::live_srt_port(),
        })),
    }
}

#[derive(Deserialize)]
struct LiveQualityReq {
    #[serde(default)]
    max_height: Option<u32>,
    #[serde(default = "default_live_quality_fps")]
    fps: u32,
}

fn default_live_quality_fps() -> u32 {
    30
}

/// 观众端分辨率选择 / 自适应网络码率控制接口：`POST /api/live/quality`。
async fn api_live_quality(
    State(state): State<AppState>,
    Json(req): Json<LiveQualityReq>,
) -> Response {
    match state.live.request_quality(req.max_height, req.fps).await {
        Ok((max_height, fps)) => Json(serde_json::json!({
            "ok": true,
            "max_height": max_height,
            "fps": fps,
        }))
        .into_response(),
        Err((code, msg)) => {
            let status = StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            (status, Json(serde_json::json!({ "ok": false, "error": msg }))).into_response()
        }
    }
}

#[derive(Deserialize)]
struct LiveDescReq {
    #[serde(default)]
    description: String,
}

/// 博主实时更新直播简介：`POST /api/live/description`。
async fn api_live_description(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<LiveDescReq>,
) -> Response {
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    let is_owner = auth::verify_owner_headers(&headers)
        || db::get_user_by_cookie(&state.pool, cookie)
            .await
            .map(|u| config::is_owner_username(&u.username))
            .unwrap_or(false);
    if !is_owner {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "ok": false, "error": "仅博主可修改直播简介" })),
        )
            .into_response();
    }
    match state.live.update_description(req.description).await {
        Some(desc) => Json(serde_json::json!({ "ok": true, "description": desc })).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "ok": false, "error": "当前未在直播" })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct LiveChatPostReq {
    #[serde(default)]
    username: String,
    content: String,
    #[serde(default)]
    color: Option<String>,
}

async fn api_live_chat(
    State(state): State<AppState>,
    headers: HeaderMap,
    live::OptionalClientIp(client_ip): live::OptionalClientIp,
    Json(req): Json<LiveChatPostReq>,
) -> Response {
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    let is_owner_header = auth::verify_owner_headers(&headers);
    let current_u = if is_owner_header {
        None
    } else {
        db::get_user_by_cookie(&state.pool, cookie).await
    };
    let is_owner = is_owner_header
        || current_u
            .as_ref()
            .is_some_and(|u| config::is_owner_username(&u.username));
    if !is_owner && !req.content.trim().is_empty() {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
        if let Some(until) = check_effective_mute(&state, current_u.as_ref().map(|u| u.id.as_str()), &client_ip).await {
            let msg = format!("您已被禁言 {}", format_hhmmss(until - now));
            return (
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({ "ok": false, "error": msg, "muted_until": until })),
            )
                .into_response();
        }
        let spam_key = current_u
            .as_ref()
            .map(|u| format!("u:{}", u.id))
            .unwrap_or_else(|| format!("ip:{}", client_ip));
        if let Err((until, newly_triggered)) = state.live.check_and_record_chat(&spam_key, Some(&client_ip)) {
            if newly_triggered {
                if let Some(ref u) = current_u {
                    db::set_user_mute_until(&state.pool, &u.id, until).await;
                }
            }
            let msg = if newly_triggered {
                format!("触发刷屏规则，您已被全站禁言 2 小时（{}）", format_hhmmss(until - now))
            } else {
                format!("您已被禁言 {}", format_hhmmss(until - now))
            };
            return (
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({ "ok": false, "error": msg, "muted_until": until })),
            )
                .into_response();
        }
    }
    let sender_name = if is_owner_header {
        if req.username.trim().is_empty() {
            load_zone_setting().await.display_owner_name().to_string()
        } else {
            req.username
        }
    } else if let Some(u) = current_u {
        u.username
    } else {
        req.username
    };
    match state
        .live
        .push_chat_with_color(sender_name, req.content, req.color)
        .await
    {
        Some(msg) => Json(serde_json::json!({ "ok": true, "message": msg, "msg": msg })).into_response(),
        None => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": "评论内容不能为空" })),
        )
            .into_response(),
    }
}

async fn web_create_moment(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<WebMomentReq>,
) -> Response {
    if !verify_web_owner(&state, &headers).await {
        return (StatusCode::FORBIDDEN, "仅博主本人可发布说说").into_response();
    }
    match content_db::create_moment(&state.content_pool, &req.text, &req.images).await {
        Ok(id) => Json(serde_json::json!({ "ok": true, "id": id })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn web_create_diary(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<WebDiaryReq>,
) -> Response {
    if !verify_web_owner(&state, &headers).await {
        return (StatusCode::FORBIDDEN, "仅博主本人可发布日志").into_response();
    }
    match content_db::create_diary(&state.content_pool, &req.markdown).await {
        Ok(id) => Json(serde_json::json!({ "ok": true, "id": id })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn web_create_album(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<WebAlbumReq>,
) -> Response {
    if !verify_web_owner(&state, &headers).await {
        return (StatusCode::FORBIDDEN, "仅博主本人可创建相册").into_response();
    }

    match content_db::create_album(&state.content_pool, &req.album_name, &req.description, &req.images).await {
        Ok(id) => Json(serde_json::json!({ "ok": true, "id": id })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn web_append_album(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<WebAppendAlbumReq>,
) -> Response {
    if !verify_web_owner(&state, &headers).await {
        return (StatusCode::FORBIDDEN, "仅博主本人可编辑相册").into_response();
    }
    match content_db::append_album_images(&state.content_pool, req.album_id, &req.images).await {
        Ok(count) => Json(serde_json::json!({ "ok": true, "image_count": count })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn web_update_zone_setting(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<WebZoneSettingReq>,
) -> Response {
    if !verify_web_owner(&state, &headers).await {
        return (StatusCode::FORBIDDEN, "仅博主本人可修改空间配置").into_response();
    }
    let mut setting = load_zone_setting().await;
    setting.blog_name = req.blog_name;
    setting.nickname = req.nickname;
    setting.badge = req.badge;
    setting.bio = req.bio;
    setting.socials = req.socials.into_iter().map(|mut s| {
        let resolved = config::resolve_social_name_from_url(&s.url);
        if !resolved.is_empty() { s.name = resolved; }
        s
    }).collect();
    setting.intro_md = req.intro_md;
    if let Some(style) = req.moment_card_style {
        setting.moment_card_style = style;
    }

    if let Some(b64) = req.avatar_base64 {
        let clean = b64.split(',').last().unwrap_or(&b64).trim();
        if let Ok(bytes) = BASE64.decode(clean) {
            let avatar_path = config::app_base_dir()
                .join(OWNER_SOURCE_DIR)
                .join("avatar.jpg");
            if fs::write(&avatar_path, bytes).await.is_ok() {
                setting.avatar = "avatar.jpg".to_string();
                generate_circular_favicon().await;
                let _ = sqlx::query("UPDATE users SET avatar_url = '/owner_source/avatar.jpg' WHERE username = ?1").bind(config::owner_username())
                    .execute(&state.pool)
                    .await;
                if let Some(owner) = current_user(&state, &headers).await {
                    content_db::sync_user_profile(
                        &state.content_pool,
                        &owner.id,
                        &owner.username,
                        &owner.username,
                        "/owner_source/avatar.jpg",
                    )
                    .await;
                }
            }
        }
    }

    match save_zone_setting(&setting).await {
        Ok(_) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    }
}

async fn api_owner_upload_media(
    State(state): State<AppState>,
    headers: HeaderMap,
    mut multipart: axum::extract::Multipart,
) -> impl IntoResponse {
    if !verify_web_owner(&state, &headers).await {
        return (StatusCode::FORBIDDEN, "无权限").into_response();
    }

    let dir_uid = uuid::Uuid::new_v4().simple().to_string();
    let dir = std::path::PathBuf::from(config::ZONE_SOURCE_DIR)
        .join("media")
        .join(&dir_uid);
    if let Err(e) = tokio::fs::create_dir_all(&dir).await {
        return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
    }

    let mut urls = Vec::new();

    while let Ok(Some(field)) = multipart.next_field().await {
        let orig_name = field.file_name().unwrap_or("file.bin").to_string();
        let ext = orig_name
            .rsplit('.')
            .next()
            .unwrap_or("bin")
            .to_lowercase();
        let safe_ext = match ext.as_str() {
            "jpg" | "jpeg" | "png" | "gif" | "webp" | "avif" | "heic" | "heif" | "jxl"
            | "mp4" | "webm" | "mov" | "m4v" | "mkv" => ext,
            _ => "bin".to_string(),
        };

        let bytes = match field.bytes().await {
            Ok(b) => b,
            Err(e) => return (StatusCode::BAD_REQUEST, format!("读取文件失败: {}", e)).into_response(),
        };

        let filename = format!("{}.{}", uuid::Uuid::new_v4().simple(), safe_ext);
        let saved_path = dir.join(&filename);
        if let Err(e) = tokio::fs::write(&saved_path, &bytes).await {
            return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
        }
        if is_local_video_ext(&safe_ext) {
            tokio::spawn(async move {
                let _ = ensure_video_poster(saved_path, true).await;
            });
        }
        urls.push(format!("/{}/media/{}/{}", config::ZONE_SOURCE_DIR, dir_uid, filename));
    }

    Json(serde_json::json!({ "ok": true, "urls": urls })).into_response()
}

#[derive(Deserialize)]
struct WebUpdateAlbumMetaReq {
    album_name: String,
    #[serde(default)]
    description: String,
}

async fn web_update_album_meta(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(req): Json<WebUpdateAlbumMetaReq>,
) -> Response {
    if !verify_web_owner(&state, &headers).await {
        return (StatusCode::FORBIDDEN, "仅博主本人可修改相册信息").into_response();
    }
    match content_db::update_album_meta(&state.content_pool, id, &req.album_name, &req.description)
        .await
    {
        Ok(_) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn web_delete_album(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    if !verify_web_owner(&state, &headers).await {
        return (StatusCode::FORBIDDEN, "仅博主本人可删除相册").into_response();
    }
    match content_db::soft_delete_album(&state.content_pool, id).await {
        Ok(_) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn web_restore_album(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    if !verify_web_owner(&state, &headers).await {
        return (StatusCode::FORBIDDEN, "仅博主本人可恢复相册").into_response();
    }
    match content_db::restore_album(&state.content_pool, id).await {
        Ok(_) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn web_permanent_delete_album(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    if !verify_web_owner(&state, &headers).await {
        return (StatusCode::FORBIDDEN, "仅博主本人可彻底删除相册").into_response();
    }
    match content_db::permanently_delete_album(&state.content_pool, id).await {
        Ok(_) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e).into_response(),
    }
}

#[derive(Deserialize)]
struct WebUpdatePhotoDescReq {
    photo_url: String,
    #[serde(default)]
    description: String,
}

async fn web_update_album_photo_desc(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(req): Json<WebUpdatePhotoDescReq>,
) -> Response {
    if !verify_web_owner(&state, &headers).await {
        return (StatusCode::FORBIDDEN, "仅博主本人可修改图片描述").into_response();
    }
    match content_db::update_album_photo_desc(
        &state.content_pool,
        id,
        &req.photo_url,
        &req.description,
    )
        .await
    {
        Ok(_) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e).into_response(),
    }
}
#[derive(Deserialize)]
struct WebUpdateDiaryReq {
    markdown: String,
}

async fn web_update_diary(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(req): Json<WebUpdateDiaryReq>,
) -> Response {
    if !verify_web_owner(&state, &headers).await {
        return (StatusCode::FORBIDDEN, "仅博主本人可编辑日志").into_response();
    }
    if req.markdown.trim().is_empty() {
        return (StatusCode::BAD_REQUEST, "日志内容不能为空").into_response();
    }
    match content_db::update_diary(&state.content_pool, id, &req.markdown).await {
        Ok(_) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e).into_response(),
    }
}
async fn web_delete_diary(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    if !verify_web_owner(&state, &headers).await {
        return (StatusCode::FORBIDDEN, "仅博主本人可删除日志").into_response();
    }
    match content_db::delete_diary_by_id(&state.content_pool, id).await {
        Ok(_) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn web_delete_moment(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    if !verify_web_owner(&state, &headers).await {
        return (StatusCode::FORBIDDEN, "仅博主本人可删除说说").into_response();
    }
    match content_db::delete_moment_by_id(&state.content_pool, id).await {
        Ok(_) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e).into_response(),
    }
}


// 删除 main.rs 第 636~663 行的 DeleteActivityQuery 和重复的 web_delete_activity，
// 并将文件最后两个函数替换为以下实现：

#[derive(serde::Deserialize)]
struct RemoveAlbumPhotoReq {
    url: String,
    activity_id: Option<i64>,
}

async fn web_remove_album_photo_item(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(album_id): Path<i64>,
    Json(req): Json<RemoveAlbumPhotoReq>,
) -> Response {
    if !verify_web_owner(&state, &headers).await {
        return (StatusCode::FORBIDDEN, "仅博主本人可操作").into_response();
    }
    match content_db::remove_single_photo_from_album_and_activity(
        &state.content_pool,
        album_id,
        req.activity_id,
        &req.url,
    )
        .await
    {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    }
}

#[derive(serde::Deserialize)]
struct AppendActivityPhotosReq {
    urls: Vec<String>,
}

async fn web_append_album_activity_photos(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((album_id, activity_id)): Path<(i64, i64)>,
    Json(req): Json<AppendActivityPhotosReq>,
) -> Response {
    if !verify_web_owner(&state, &headers).await {
        return (StatusCode::FORBIDDEN, "仅博主本人可操作").into_response();
    }
    match content_db::append_photos_to_album_activity(
        &state.content_pool,
        album_id,
        activity_id,
        &req.urls,
    )
        .await
    {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    }
}


#[derive(Deserialize)]
struct AmaCreateReq {
    question: String,
    #[serde(default)]
    card_style: String,
}

#[derive(Deserialize)]
struct AmaAnswerReq {
    answer: String,
}

#[derive(Deserialize)]
struct SocialIconQuery {
    url: String,
}

async fn api_create_ama(
    State(state): State<AppState>,
    headers: HeaderMap,
    live::OptionalClientIp(client_ip): live::OptionalClientIp,
    Json(req): Json<AmaCreateReq>,
) -> Response {
    let Some(user) = current_user(&state, &headers).await else {
        return (StatusCode::UNAUTHORIZED, Json(serde_json::json!({ "error": "请先登录后再提问" }))).into_response();
    };
    if !config::is_owner_username(&user.username) {
        if let Some(until) = check_effective_mute(&state, Some(&user.id), &client_ip).await {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
            let msg = format!("您已被禁言 {}", format_hhmmss(until - now));
            return (StatusCode::FORBIDDEN, Json(serde_json::json!({ "error": msg, "muted_until": until }))).into_response();
        }
    }

    const PALETTE: &[&str] = &[
        "#F28B82", "#FBBC04", "#81C995", "#78D9EC", "#A8C7FA",
        "#C58AF9", "#F48FB1", "#FFAB91", "#80CBC4", "#9FA8DA",
    ];
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().subsec_nanos() as usize;
    let bg = PALETTE[nanos % PALETTE.len()];

    match content_db::create_ama_question(&state.content_pool, &user.id, &req.question, &req.card_style, bg).await {
        Ok(id) => {
            if let Some(until) = enforce_anti_spam_after_post(&state, &user).await {
                return (StatusCode::FORBIDDEN, Json(serde_json::json!({
                    "error": format!("短时间内发布过多消息，已自动删除1分钟内发言并禁言 {}", format_hhmmss(config::spam_mute_secs())),
                    "muted_until": until
                }))).into_response();
            }
            let style_slug = config::ZoneSetting::normalize_card_style(&req.card_style);
            Json(serde_json::json!({
                "ok": true,
                "id": id,
                "question": req.question.trim(),
                "card_style": style_slug,
                "avatar_bg": bg,
                "views": 1
            })).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

async fn api_answer_ama(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(req): Json<AmaAnswerReq>,
) -> Response {
    if !verify_web_owner(&state, &headers).await {
        return (StatusCode::FORBIDDEN, "仅博主本人可回答").into_response();
    }
    match content_db::answer_ama_question(&state.content_pool, id, &req.answer).await {
        Ok(_) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

async fn api_delete_ama(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    if !verify_web_owner(&state, &headers).await {
        return (StatusCode::FORBIDDEN, "仅博主本人可删除").into_response();
    }
    match content_db::delete_ama_question(&state.content_pool, id).await {
        Ok(_) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e).into_response(),
    }
}

/// 判断 IP 地址是否属于回环、内网、链路本地或保留网段（用于 SSRF 防护）。
pub fn is_disallowed_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast()
                || v4.octets()[0] == 0
                || (v4.octets()[0] == 100 && (64..=127).contains(&v4.octets()[1]))
        }
        std::net::IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

pub(crate) fn is_safe_public_url(target: &str) -> bool {
    use std::net::ToSocketAddrs;
    let Some((scheme, rest)) = target.split_once("://") else {
        return false;
    };
    let scheme_low = scheme.to_ascii_lowercase();
    if scheme_low != "http" && scheme_low != "https" {
        return false;
    }
    let authority = rest.split('/').next().unwrap_or("").trim();
    if authority.is_empty()
        || authority.contains('@')
        || authority.contains(' ')
        || authority.contains("..")
        || authority.chars().any(|c| c.is_control())
    {
        return false;
    }
    let (host, port) = if authority.starts_with('[') {
        let Some(end_bracket) = authority.find(']') else {
            return false;
        };
        let h = &authority[1..end_bracket];
        let after = &authority[end_bracket + 1..];
        let p = if let Some(ps) = after.strip_prefix(':') {
            ps.parse::<u16>().ok()
        } else {
            Some(if scheme_low == "https" { 443 } else { 80 })
        };
        let Some(port) = p else { return false };
        (h, port)
    } else if let Some((h, ps)) = authority.rsplit_once(':') {
        let Ok(port) = ps.parse::<u16>() else { return false };
        (h, port)
    } else {
        (authority, if scheme_low == "https" { 443 } else { 80 })
    };
    if host.is_empty() || host.eq_ignore_ascii_case("localhost") {
        return false;
    }
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return !is_disallowed_ip(ip);
    }
    let Ok(addrs) = (host, port).to_socket_addrs() else {
        return false;
    };
    let mut found_any = false;
    for addr in addrs {
        found_any = true;
        if is_disallowed_ip(addr.ip()) {
            return false;
        }
    }
    found_any
}

async fn api_social_icon(Query(q): Query<SocialIconQuery>) -> Response {
    use std::hash::{Hash, Hasher};
    let raw = q.url.trim().to_string();
    if raw.is_empty() || raw.to_lowercase().starts_with("mailto:") {
        return StatusCode::NOT_FOUND.into_response();
    }
    let without_scheme = raw.split_once("://").map(|(_, r)| r).unwrap_or(&raw);
    let host_port = without_scheme.split('/').next().unwrap_or("").trim().to_string();
    if host_port.is_empty() || host_port.contains("..") || host_port.contains(' ') || host_port.contains('@') {
        return StatusCode::NOT_FOUND.into_response();
    }
    let scheme = raw
        .split_once("://")
        .map(|(s, _)| s.to_ascii_lowercase())
        .unwrap_or_else(|| "https".to_string());
    if scheme != "http" && scheme != "https" {
        return StatusCode::NOT_FOUND.into_response();
    }
    let origin = format!("{}://{}", scheme, host_port);

    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    origin.hash(&mut hasher);
    let key = format!("{:016x}", hasher.finish());

    let cache_dir = PathBuf::from(ZONE_SOURCE_DIR).join("social_icons");
    let _ = fs::create_dir_all(&cache_dir).await;
    let png_path = cache_dir.join(format!("{}.png", key));
    let fail_path = cache_dir.join(format!("{}.fail", key));

    if let Ok(bytes) = fs::read(&png_path).await {
        if !bytes.is_empty() {
            return Response::builder()
                .header(header::CONTENT_TYPE, "image/png")
                .header(header::CACHE_CONTROL, "public, max-age=86400")
                .body(Body::from(bytes))
                .unwrap();
        }
    }
    if fs::try_exists(&fail_path).await.unwrap_or(false) {
        return StatusCode::NOT_FOUND.into_response();
    }

    let png_bytes = tokio::task::spawn_blocking(move || -> Option<Vec<u8>> {
        if !is_safe_public_url(&origin) {
            return None;
        }
        let try_fetch = |target: &str| -> Option<Vec<u8>> {
            if !is_safe_public_url(target) {
                return None;
            }
            let out = crate::core::new_background_command("curl")
                .args([
                    "-s",
                    "--proto", "=http,https",
                    "--connect-timeout", "2",
                    "--max-time", "3",
                    "--max-filesize", "524288",
                    "-A", "Mozilla/5.0",
                    target,
                ])
                .output()
                .ok()?;
            if out.status.success() && !out.stdout.is_empty() {
                Some(out.stdout)
            } else {
                None
            }
        };

        let to_m3_png = |raw_img: &[u8]| -> Option<Vec<u8>> {
            let img = image::load_from_memory(raw_img).ok()?;
            let mut rgba = img.resize_exact(32, 32, image::imageops::FilterType::Lanczos3).to_rgba8();
            let has_alpha = rgba.pixels().any(|p| p[3] < 245);
            for p in rgba.pixels_mut() {
                let a = p[3];
                if has_alpha {
                    p[0] = 255;
                    p[1] = 255;
                    p[2] = 255;
                    p[3] = a;
                } else {
                    let luma = (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) as u8;
                    if luma > 235 {
                        p[3] = 0;
                    } else {
                        p[0] = 255;
                        p[1] = 255;
                        p[2] = 255;
                        p[3] = 255u8.saturating_sub((luma as f32 * 0.35) as u8);
                    }
                }
            }
            let mut buf = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(rgba).write_to(&mut buf, image::ImageFormat::Png).ok()?;
            Some(buf.into_inner())
        };

        let fav_url = format!("{}/favicon.ico", origin);
        if let Some(bytes) = try_fetch(&fav_url).and_then(|b| to_m3_png(&b)) {
            return Some(bytes);
        }

        if let Some(html_bytes) = try_fetch(&origin) {
            let html = String::from_utf8_lossy(&html_bytes);
            for tag in html.split('<').filter(|s| s.to_lowercase().starts_with("link")) {
                let low = tag.to_lowercase();
                if low.contains("icon") {
                    if let Some(pos) = low.find("href=") {
                        let rest = &tag[pos + 5..];
                        let quote = rest.chars().next().unwrap_or('"');
                        let href = if quote == '"' || quote == '\'' {
                            rest[1..].split(quote).next().unwrap_or("")
                        } else {
                            rest.split_whitespace().next().unwrap_or("")
                        };
                        if !href.is_empty() {
                            let icon_url = if href.starts_with("//") {
                                format!("{}:{}", scheme, href)
                            } else if href.contains("://") {
                                href.to_string()
                            } else if href.starts_with('/') {
                                format!("{}{}", origin, href)
                            } else {
                                format!("{}/{}", origin, href)
                            };
                            if let Some(bytes) = try_fetch(&icon_url).and_then(|b| to_m3_png(&b)) {
                                return Some(bytes);
                            }
                        }
                    }
                }
            }
        }
        None
    })
    .await
    .ok()
    .flatten();

    match png_bytes {
        Some(bytes) => {
            let _ = fs::write(&png_path, &bytes).await;
            Response::builder()
                .header(header::CONTENT_TYPE, "image/png")
                .header(header::CACHE_CONTROL, "public, max-age=86400")
                .body(Body::from(bytes))
                .unwrap()
        }
        None => {
            let _ = fs::write(&fail_path, b"1").await;
            StatusCode::NOT_FOUND.into_response()
        }
    }
}

async fn current_user(state: &AppState, headers: &HeaderMap) -> Option<db::User> {
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    db::get_user_by_cookie(&state.pool, cookie).await
}
#[derive(Deserialize)]
struct SupabaseXAuthReq {
    access_token: String,
}

async fn verify_supabase_x_token(
    access_token: &str,
) -> Result<(String, String, String, String), String> {
    let token = access_token.trim().to_string();
    if token.is_empty() {
        return Err("缺少认证令牌".into());
    }

    tokio::task::spawn_blocking(move || -> Result<(String, String, String, String), String> {
        let base_url = config::supabase_url();
        let api_key = config::supabase_publishable_key();
        if base_url.is_empty() || api_key.is_empty() {
            return Err("未在 setting.json 中配置 supabase_url 或 supabase_publishable_key".into());
        }
        let endpoint = format!("{}/auth/v1/user", base_url);
        let auth_header = format!("Authorization: Bearer {}", token);
        let apikey_header = format!("apikey: {}", api_key);
        let out = crate::core::new_background_command("curl")
            .args([
                "-sS",
                "--max-time",
                "8",
                "-H",
                &apikey_header,
                "-H",
                &auth_header,
                &endpoint,
            ])
            .output()
            .map_err(|e| format!("网络校验失败: {}", e))?;

        if !out.status.success() {
            return Err("无法连接到 Supabase 认证服务".into());
        }
        let val: serde_json::Value =
            serde_json::from_slice(&out.stdout).map_err(|_| "认证响应解析失败".to_string())?;
        if let Some(err_msg) = val.get("msg").or_else(|| val.get("error_description")).or_else(|| val.get("message")).and_then(|v| v.as_str()) {
            if val.get("id").is_none() {
                return Err(format!("认证失败: {}", err_msg));
            }
        }

        let supa_uid = val.get("id").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        let meta = val.get("user_metadata").cloned().unwrap_or(serde_json::Value::Null);

        let mut x_uid = String::new();
        let mut screen_name = meta
            .get("user_name")
            .or_else(|| meta.get("preferred_username"))
            .or_else(|| meta.get("screen_name"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .trim_start_matches('@')
            .to_string();
        let mut display_name = meta
            .get("full_name")
            .or_else(|| meta.get("name"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let mut photo_url = meta
            .get("avatar_url")
            .or_else(|| meta.get("picture"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();

        if let Some(identities) = val.get("identities").and_then(|v| v.as_array()) {
            for ident in identities {
                let provider = ident.get("provider").and_then(|v| v.as_str()).unwrap_or("");
                if provider == "x" || provider == "twitter" {
                    let id_data = ident.get("identity_data").cloned().unwrap_or(serde_json::Value::Null);
                    let pid = ident
                        .get("id")
                        .and_then(|v| v.as_str())
                        .or_else(|| id_data.get("provider_id").and_then(|v| v.as_str()))
                        .or_else(|| id_data.get("sub").and_then(|v| v.as_str()))
                        .unwrap_or("")
                        .trim();
                    if !pid.is_empty() {
                        x_uid = pid.to_string();
                    }
                    if screen_name.is_empty() {
                        if let Some(sn) = id_data
                            .get("user_name")
                            .or_else(|| id_data.get("preferred_username"))
                            .or_else(|| id_data.get("screen_name"))
                            .and_then(|v| v.as_str())
                        {
                            screen_name = sn.trim().trim_start_matches('@').to_string();
                        }
                    }
                    if display_name.is_empty() {
                        if let Some(dn) = id_data
                            .get("full_name")
                            .or_else(|| id_data.get("name"))
                            .and_then(|v| v.as_str())
                        {
                            display_name = dn.trim().to_string();
                        }
                    }
                    if photo_url.is_empty() {
                        if let Some(pu) = id_data
                            .get("avatar_url")
                            .or_else(|| id_data.get("picture"))
                            .and_then(|v| v.as_str())
                        {
                            photo_url = pu.trim().to_string();
                        }
                    }
                    break;
                }
            }
        }

        if x_uid.is_empty() {
            x_uid = supa_uid;
        }
        if x_uid.is_empty() {
            return Err("未获取到有效的 X 账号 ID".into());
        }
        if screen_name.is_empty() {
            screen_name = display_name.clone();
        }
        Ok((x_uid, screen_name, display_name, photo_url))
    })
    .await
    .map_err(|_| "校验任务异常".to_string())?
}

async fn api_auth_x(
    State(state): State<AppState>,
    Json(req): Json<SupabaseXAuthReq>,
) -> Response {
    if !config::enable_x_login() {
        return (StatusCode::FORBIDDEN, "当前站点未开启通过 X 登录功能").into_response();
    }
    let (x_uid, x_handle, display_name, avatar_url) =
        match verify_supabase_x_token(&req.access_token).await {
            Ok(v) => v,
            Err(e) => return (StatusCode::BAD_REQUEST, e).into_response(),
        };

    match db::login_or_register_with_x(&state.pool, &x_uid, &x_handle, &display_name, &avatar_url).await {
        Ok((_uid, token, _is_new)) => {
            let mut res = Json(serde_json::json!({ "ok": true, "x_handle": x_handle })).into_response();
            let cookie_val = format!(
                "sanctuary_session={}; Path=/; HttpOnly; SameSite=Lax{}",
                token,
                cookie_secure_attr()
            );
            res.headers_mut()
                .insert(header::SET_COOKIE, HeaderValue::from_str(&cookie_val).unwrap());
            res
        }
        Err(msg) => (StatusCode::BAD_REQUEST, msg).into_response(),
    }
}

async fn api_bind_x(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<SupabaseXAuthReq>,
) -> Response {
    if !config::enable_x_login() {
        return (StatusCode::FORBIDDEN, "当前站点未开启通过 X 登录与绑定功能").into_response();
    }
    let Some(user) = current_user(&state, &headers).await else {
        return (StatusCode::UNAUTHORIZED, "请先登录").into_response();
    };

    let (x_uid, x_handle, display_name, _avatar_url) =
        match verify_supabase_x_token(&req.access_token).await {
            Ok(v) => v,
            Err(e) => return (StatusCode::BAD_REQUEST, e).into_response(),
        };

    let final_handle = if !x_handle.is_empty() {
        x_handle
    } else {
        display_name
    };

    match db::bind_x_to_user(&state.pool, &user.id, &x_uid, &final_handle).await {
        Ok(_) => Json(serde_json::json!({ "ok": true, "x_handle": final_handle })).into_response(),
        Err(msg) => (StatusCode::BAD_REQUEST, msg).into_response(),
    }
}
