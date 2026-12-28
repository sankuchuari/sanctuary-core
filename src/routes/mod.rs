//! 内部 HTTP / WebSocket 路由子模块与共享鉴权/反刷屏辅助函数。

pub(crate) mod auth;
pub(crate) mod content;
pub(crate) mod control_ws;
pub(crate) mod data_registry;
pub(crate) mod live;
pub(crate) mod media_assets;
pub(crate) mod middleware;
pub(crate) mod plugin;
pub(crate) mod seo_static;

use crate::{AppState, auth as core_auth, backup, config, content_db, db, ddos, page, sync};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode, header},
    response::IntoResponse,
    routing::{delete, get, post},
};
use std::{
    sync::atomic::{AtomicBool, AtomicI64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::net::UdpSocket;
use tower_http::compression::CompressionLayer;

static TIME_OFFSET_MS: AtomicI64 = AtomicI64::new(0);
static TIME_SYNCED: AtomicBool = AtomicBool::new(false);

async fn query_ntp_offset_ms(host: &str) -> Option<i64> {
    let addr = format!("{}:123", host);
    let sock = UdpSocket::bind("0.0.0.0:0").await.ok()?;
    sock.connect(&addr).await.ok()?;

    let mut pkt = [0u8; 48];
    pkt[0] = 0x1B;
    let t1_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_millis() as i64;
    sock.send(&pkt).await.ok()?;

    let mut buf = [0u8; 48];
    let len = tokio::time::timeout(Duration::from_millis(1800), sock.recv(&mut buf))
        .await
        .ok()?
        .ok()?;
    let t4_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_millis() as i64;
    if len < 48 {
        return None;
    }
    const NTP_EPOCH_DIFF_SECS: i64 = 2_208_988_800;
    let to_unix_ms = |off: usize| -> i64 {
        let secs = u32::from_be_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]) as i64;
        let frac =
            u32::from_be_bytes([buf[off + 4], buf[off + 5], buf[off + 6], buf[off + 7]]) as u64;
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

pub(crate) async fn sync_standard_time_once() {
    for host in config::ntp_servers() {
        if let Some(offset) = query_ntp_offset_ms(&host).await {
            TIME_OFFSET_MS.store(offset, Ordering::Relaxed);
            TIME_SYNCED.store(true, Ordering::Relaxed);
            return;
        }
    }
}

pub(crate) async fn api_standard_time() -> impl IntoResponse {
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

/// 将非负秒数格式化为 `HH:MM:SS` 字符串（常用于禁言倒计时提示）。
pub fn format_hhmmss(secs: i64) -> String {
    let s = secs.max(0);
    let h = s / 3600;
    let m = (s % 3600) / 60;
    let sec = s % 60;
    format!("{:02}:{:02}:{:02}", h, m, sec)
}

pub(crate) async fn check_user_mute(state: &AppState, uid: &str) -> Option<i64> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let until = db::get_user_mute_until(&state.pool, uid).await;
    if until > now { Some(until) } else { None }
}

/// 综合检查账号级数据库禁言与 IP 级全站禁言，返回最晚截止时间。
pub(crate) async fn check_effective_mute(
    state: &AppState,
    uid: Option<&str>,
    ip: &str,
) -> Option<i64> {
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
pub(crate) async fn enforce_anti_spam_after_post(state: &AppState, user: &db::User) -> Option<i64> {
    if config::is_owner_username(&user.username) {
        return None;
    }
    let max_1m = config::spam_max_per_min();
    let max_5m = config::spam_max_per_5min();
    if max_1m <= 0 && max_5m <= 0 {
        return None;
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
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

pub(crate) fn cookie_secure_attr() -> &'static str {
    if config::tls_paths().is_some() {
        "; Secure"
    } else {
        ""
    }
}

pub(crate) async fn verify_web_owner(state: &AppState, headers: &HeaderMap) -> bool {
    if core_auth::verify_owner_headers(headers) {
        return true;
    }
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    matches!(
        db::get_user_by_cookie(&state.pool, cookie).await,
        Some(u) if config::is_owner_username(&u.username)
    )
}

pub(crate) async fn current_user(state: &AppState, headers: &HeaderMap) -> Option<db::User> {
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    db::get_user_by_cookie(&state.pool, cookie).await
}

#[derive(serde::Deserialize, Default)]
struct OwnerBackupReq {
    #[serde(default)]
    keep_latest: Option<usize>,
}

async fn api_owner_create_backup(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Option<Json<OwnerBackupReq>>,
) -> impl IntoResponse {
    if !verify_web_owner(&state, &headers).await {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({"ok": false, "error": "仅博主可执行数据库热备份"})),
        );
    }
    let keep = body
        .and_then(|Json(req)| req.keep_latest)
        .unwrap_or_else(config::db_backup_keep_latest);
    let keep_opt = if keep == 0 { None } else { Some(keep) };
    let backup_root = backup::default_backup_dir();
    match backup::backup_all_databases(&state.pool, &state.content_pool, &backup_root, keep_opt)
        .await
    {
        Ok(snapshot) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "ok": true,
                "snapshot": snapshot
            })),
        ),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"ok": false, "error": e})),
        ),
    }
}

async fn api_owner_list_backups(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    if !verify_web_owner(&state, &headers).await {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({"ok": false, "error": "仅博主可查看数据库备份列表"})),
        );
    }
    let backup_root = backup::default_backup_dir();
    match backup::list_backup_snapshots(&backup_root).await {
        Ok(snapshots) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "ok": true,
                "backup_dir": backup_root.display().to_string(),
                "snapshots": snapshots
            })),
        ),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"ok": false, "error": e})),
        ),
    }
}

/// 组装主站全部 HTTP / WebSocket 路由与全局中间件栈。
pub fn build_router(state: AppState) -> Router {
    let control_ws_routes = Router::new()
        .route("/ws/deck", get(control_ws::deck_ws_handler))
        .route_layer(axum::middleware::from_fn(core_auth::require_owner));

    #[allow(unused_mut)]
    let mut app = Router::new().route("/api/time", get(api_standard_time));
    if config::enable_sync() {
        app = app
            .route(
                "/api/owner/sync/providers",
                get(sync::api_owner_sync_providers),
            )
            .route(
                "/api/owner/sync/trigger/{id}",
                post(sync::api_owner_sync_trigger),
            )
            .route(
                "/api/owner/sync/rescan",
                post(sync::api_owner_global_rescan),
            );
        #[cfg(feature = "sync")]
        {
            app = app
                .route("/api/owner/x/sync", post(crate::x_sync::api_owner_x_sync))
                .route(
                    "/api/owner/qzone/sync",
                    post(crate::qzone_sync::api_owner_qzone_sync),
                );
        }
    }
    #[cfg(feature = "music")]
    if config::enable_music() {
        app = app
            .route("/api/music/list", get(crate::music::api_music_list))
            .route(
                "/api/music/stream/{filename}",
                get(crate::music::api_music_stream),
            )
            .route(
                "/api/music/cover/{filename}",
                get(crate::music::api_music_cover),
            )
            .route(
                "/api/owner/music/upload",
                post(crate::music::api_owner_music_upload)
                    .layer(DefaultBodyLimit::max(config::max_upload_bytes())),
            )
            .route(
                "/api/owner/music/reorder",
                axum::routing::put(crate::music::api_owner_music_reorder),
            );
    }

    app.route("/api/like", post(content::api_toggle_like))
        .route("/api/comment", post(content::api_add_comment))
        .route(
            "/api/comment/{comment_uid}",
            delete(content::api_delete_comment),
        )
        .route("/log/{id}", get(page::log_detail_page))
        .route(
            "/api/owner/album/{id}/photo_desc",
            axum::routing::put(content::web_update_album_photo_desc),
        )
        .route(
            "/api/owner/album/{id}",
            axum::routing::put(content::web_update_album_meta).delete(content::web_delete_album),
        )
        .route(
            "/api/owner/album/{id}/restore",
            post(content::web_restore_album),
        )
        .route(
            "/api/owner/album/{id}/permanent",
            delete(content::web_permanent_delete_album),
        )
        .route(
            "/api/owner/diary/{id}",
            axum::routing::put(content::web_update_diary).delete(content::web_delete_diary),
        )
        .route(
            "/api/owner/moment/{id}",
            axum::routing::put(content::web_update_moment).delete(content::web_delete_moment),
        )
        .route(
            "/api/owner/activity/{id}",
            delete(content::web_delete_activity),
        )
        .route(
            "/api/owner/album/{id}/photo/remove",
            post(content::web_remove_album_photo_item),
        )
        .route(
            "/api/owner/album/{id}/activity/{aid}/append",
            post(content::web_append_album_activity_photos),
        )
        .route("/album/{id}", get(page::album_detail_page))
        .route("/activity/{id}", get(page::activity_detail_page))
        .route("/edit/moments", get(page::edit_moments_page))
        .route("/edit/diaries", get(page::edit_diaries_page))
        .route("/edit/albums", get(page::edit_albums_page))
        .route("/api/owner/moment", post(content::web_create_moment))
        .route("/api/owner/diary", post(content::web_create_diary))
        .route("/api/owner/album", post(content::web_create_album))
        .route("/api/owner/album/append", post(content::web_append_album))
        .route(
            "/api/owner/zone_setting",
            post(content::web_update_zone_setting),
        )
        .route("/api/owner/backup", post(api_owner_create_backup))
        .route("/api/owner/backups", get(api_owner_list_backups))
        .route("/api/query/{id}", get(data_registry::api_execute_query))
        .route("/api/action/{id}", post(data_registry::api_execute_action))
        .route(
            "/api/owner/data_registry",
            get(data_registry::api_owner_data_registry),
        )
        .route(
            "/api/owner/registry/tree",
            get(plugin::api_owner_registry_tree),
        )
        .route(
            "/api/owner/plugins/tasks",
            get(plugin::api_owner_plugin_tasks),
        )
        .route(
            "/api/owner/plugins/status",
            get(plugin::api_owner_plugin_status),
        )
        .route(
            "/api/owner/plugins/{plugin_id}/config",
            get(plugin::api_owner_get_plugin_config).put(plugin::api_owner_put_plugin_config),
        )
        .route(
            "/api/owner/upload_media",
            post(media_assets::api_owner_upload_media)
                .layer(DefaultBodyLimit::max(config::max_upload_bytes())),
        )
        .route("/", get(page::index_page))
        .route("/moments", get(page::moments_page))
        .route("/logs", get(page::logs_page))
        .route("/albums", get(page::albums_page))
        .route("/ama", get(page::ama_page))
        .route("/api/ama", post(content::api_create_ama))
        .route(
            "/api/owner/ama/{id}/answer",
            post(content::api_answer_ama).put(content::api_answer_ama),
        )
        .route("/api/owner/ama/{id}", delete(content::api_delete_ama))
        .route("/api/social_icon", get(media_assets::api_social_icon))
        .route(
            "/guestbook",
            get(page::guestbook_page).post(content::guestbook_submit),
        )
        .route("/live", get(page::live_page))
        .route("/ws/live", get(crate::live::viewer_ws_handler))
        .route("/api/live/whep", post(crate::live::whep_handler))
        .route("/api/live/flv", get(crate::live::http_flv_handler))
        .route(
            "/api/live/hls/index.m3u8",
            get(crate::live::llhls_playlist_handler),
        )
        .route(
            "/api/live/hls/{name}",
            get(crate::live::llhls_asset_handler),
        )
        .route("/api/live/status", get(live::api_live_status))
        .route("/api/live/chat", post(live::api_live_chat))
        .route("/api/live/description", post(live::api_live_description))
        .route("/api/live/quality", post(live::api_live_quality))
        .route(
            "/login",
            get(page::login_page).post(self::auth::login_submit),
        )
        .route("/api/auth/x", post(self::auth::api_auth_x))
        .route("/api/user/bind_x", post(self::auth::api_bind_x))
        .route("/logout", get(self::auth::logout_action))
        .route("/api/check_username", get(self::auth::check_username_api))
        .route("/favicon.ico", get(seo_static::serve_favicon))
        .route("/favicon-96.png", get(seo_static::serve_favicon_png))
        .route("/static/shell-css/{file}", get(seo_static::serve_shell_css))
        .route("/static/shell-js/{file}", get(seo_static::serve_shell_js))
        .route("/static/runtime/{file}", get(seo_static::serve_runtime_js))
        .route("/style-assets/{*path}", get(seo_static::serve_style_asset))
        .route("/sitemap.xml", get(seo_static::serve_sitemap_xml))
        .route("/robots.txt", get(seo_static::serve_robots_txt))
        .route("/api/video_poster", get(media_assets::api_video_poster))
        .route("/api/thumb", get(media_assets::api_thumb))
        .route("/api/ext_img", get(media_assets::api_ext_img))
        .route(
            "/api/link_preview",
            get(crate::link_preview::api_link_preview),
        )
        .route(
            "/api/link_preview/img/{name}",
            get(crate::link_preview::api_link_preview_img),
        )
        .route("/api/home_feed", get(page::api_home_feed))
        .route("/api/moments", get(page::api_moments_page))
        .route("/api/search", get(content::api_search_content))
        .route(
            "/user_source/{uid}/{filename}",
            get(seo_static::serve_user_source),
        )
        .route(
            "/owner_source/{filename}",
            get(seo_static::serve_owner_source),
        )
        .route(
            "/zone_source/{kind}/{ts}/{filename}",
            get(seo_static::serve_zone_source),
        )
        .merge(control_ws_routes)
        .layer(axum::middleware::from_fn(
            middleware::security_and_minify_middleware,
        ))
        .layer(
            CompressionLayer::new()
                .br(true)
                .gzip(true)
                .compress_when(middleware::TextOnlyCompressionPredicate),
        )
        .layer(axum::middleware::from_fn(ddos::anti_ddos_middleware))
        .layer(DefaultBodyLimit::max(config::max_body_bytes()))
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    async fn build_test_state() -> AppState {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        db::run_user_migrations(&pool).await.unwrap();

        let content_pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        content_db::run_content_migrations(&content_pool)
            .await
            .unwrap();

        let plugins = crate::plugin::PluginRuntime::default();
        plugins.register_builtin_defaults();
        AppState {
            read_pool: pool.clone(),
            pool,
            content_read_pool: content_pool.clone(),
            content_pool,
            live: crate::live::new_live_hub(),
            plugins,
            data_registry: crate::storage::data_registry::DataRegistry::new(),
        }
    }

    #[test]
    fn format_hhmmss_clamps_negative_and_handles_large_durations() {
        assert_eq!(format_hhmmss(-42), "00:00:00");
        assert_eq!(format_hhmmss(0), "00:00:00");
        assert_eq!(format_hhmmss(59), "00:00:59");
        assert_eq!(format_hhmmss(60), "00:01:00");
        assert_eq!(format_hhmmss(3599), "00:59:59");
        assert_eq!(format_hhmmss(360000), "100:00:00");
    }

    #[tokio::test]
    async fn mute_checks_and_verify_web_owner_boundaries() {
        let state = build_test_state().await;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;

        let owner_name = config::owner_username();
        sqlx::query(
            "INSERT INTO users (id, username, password, muted_until) VALUES ('u_owner', ?1, 'x', 0), ('u_guest', 'guest_1', 'x', ?2), ('u_expired', 'guest_2', 'x', ?3)",
        )
        .bind(owner_name)
        .bind(now + 600)
        .bind(now - 60)
        .execute(&state.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO sessions (token, user_id) VALUES ('tok_owner', 'u_owner'), ('tok_guest', 'u_guest')",
        )
        .execute(&state.pool)
        .await
        .unwrap();

        // 数据库禁言边界：生效中返回 Some，已过期或未禁言返回 None
        assert!(check_user_mute(&state, "u_guest").await.is_some());
        assert_eq!(check_user_mute(&state, "u_expired").await, None);
        assert_eq!(check_user_mute(&state, "u_owner").await, None);
        assert!(
            check_effective_mute(&state, Some("u_guest"), "203.0.113.1")
                .await
                .is_some()
        );
        assert_eq!(
            check_effective_mute(&state, None, "203.0.113.1").await,
            None
        );

        // current_user 会话 Cookie 解析边界
        let empty_headers = HeaderMap::new();
        assert!(current_user(&state, &empty_headers).await.is_none());

        let mut bad_cookie = HeaderMap::new();
        bad_cookie.insert(
            header::COOKIE,
            "sanctuary_session=nonexistent".parse().unwrap(),
        );
        assert!(current_user(&state, &bad_cookie).await.is_none());

        let mut guest_headers = HeaderMap::new();
        guest_headers.insert(
            header::COOKIE,
            "sanctuary_session=tok_guest".parse().unwrap(),
        );
        assert_eq!(
            current_user(&state, &guest_headers).await.unwrap().id,
            "u_guest"
        );

        let mut owner_headers = HeaderMap::new();
        owner_headers.insert(
            header::COOKIE,
            "sanctuary_session=tok_owner".parse().unwrap(),
        );
        assert_eq!(
            current_user(&state, &owner_headers).await.unwrap().id,
            "u_owner"
        );

        // Web 站长鉴权：无 Cookie、访客 Cookie 与错误密钥均拒绝；
        // 站长 Cookie 在 setting.json 未配置 owner_username 时默认 fail-closed 拒绝
        assert!(!verify_web_owner(&state, &empty_headers).await);
        assert!(!verify_web_owner(&state, &guest_headers).await);

        let mut bad_secret = HeaderMap::new();
        bad_secret.insert(
            config::OWNER_HEADER,
            "definitely-wrong-secret".parse().unwrap(),
        );
        assert!(!verify_web_owner(&state, &bad_secret).await);

        let expected_owner_ok = config::is_owner_username(owner_name);
        assert_eq!(
            verify_web_owner(&state, &owner_headers).await,
            expected_owner_ok
        );
    }
}
