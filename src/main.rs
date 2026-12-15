mod auth;
mod config;
mod content_db;
mod db;
mod live;
mod page;
mod protocol;


use auth::require_owner;
use axum::{
    Json, Router,
    body::Body,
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
    time::{SystemTime, UNIX_EPOCH},
};
use axum::routing::delete;
use tokio::{fs, net::TcpListener};

#[derive(Clone)]
pub struct AppState {
    pub pool: SqlitePool,
    pub content_pool: SqlitePool,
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
}

#[derive(Deserialize)]
struct LikeReq {
    target_type: String,
    target_id: i64,
}

#[derive(Deserialize)]
struct FeedLikeReq {
    target_type: String,
    target_id: i64,
}

#[derive(Deserialize)]
struct FeedCommentReq {
    target_type: String,
    target_id: i64,
    content: String,
}

#[derive(Serialize)]
struct FeedLikeResp {
    ok: bool,
    likes: i64,
    liked: bool,
}

// 注册到主 Router 中：

async fn api_feed_like(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<FeedLikeReq>,
) -> impl IntoResponse {
    let cookie = headers
        .get(axum::http::header::COOKIE)
        .and_then(|v| v.to_str().ok());
    // 把下面 `&state.db` 改成你 AppState 里实际的连接池字段名（如 `&state.pool` / `&state.auth_db`）
    let user = db::get_user_by_cookie(&state.pool, cookie).await;
    let _ = (user, req);
    Json(FeedLikeResp {
        ok: true,
        likes: 0,
        liked: false,
    })
}

async fn api_feed_comment(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<FeedCommentReq>,
) -> impl IntoResponse {
    let cookie = headers
        .get(axum::http::header::COOKIE)
        .and_then(|v| v.to_str().ok());
    // 同样把 `&state.db` 改成你 AppState 里实际的连接池字段名
    let user = db::get_user_by_cookie(&state.pool, cookie).await;
    let _ = (user, req);
    Json(serde_json::json!({ "ok": true }))
}


async fn api_toggle_like(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<LikeReq>,
) -> impl IntoResponse {
    let Some(user) = current_user(&state, &headers).await else {
        return (StatusCode::UNAUTHORIZED, Json(serde_json::json!({ "error": "请先登录" }))).into_response();
    };
    match content_db::toggle_like(&state.content_pool, &user.username, &req.target_type, req.target_id).await {
        Ok((likes, liked, liked_users)) => Json(serde_json::json!({
            "ok": true,
            "likes": likes,
            "liked": liked,
            "liked_users": liked_users
        })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

async fn api_add_comment(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<CommentReq>,
) -> impl IntoResponse {
    let Some(user) = current_user(&state, &headers).await else {
        return (StatusCode::UNAUTHORIZED, Json(serde_json::json!({ "error": "请先登录" }))).into_response();
    };
    match content_db::add_comment(
        &state.content_pool,
        &req.target_type,
        req.target_id,
        &user.username,
        &user.avatar_url,
        &req.content,
    ).await {
        Ok(comment_uid) => Json(serde_json::json!({
            "ok": true,
            "comment_uid": comment_uid,
            "username": user.username,
            "avatar_url": user.avatar_url,
            "content": req.content.trim()
        })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}


async fn guestbook_submit(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::Form(form): axum::Form<GuestbookForm>,
) -> Response {
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    let Some(user) = db::get_user_by_cookie(&state.pool, cookie).await else {
        return (StatusCode::UNAUTHORIZED, "请先登录后再留言").into_response();
    };

    match db::add_guestbook_entry(
        &state.pool,
        &user.id,
        &user.username,
        &user.avatar_url,
        &form.content,
    )
        .await
    {
        Ok(_) => Redirect::to("/guestbook").into_response(),
        Err(msg) => (StatusCode::BAD_REQUEST, msg).into_response(),
    }
}

/// 访客对说说 / 日志 / 相册发表评论（写入 comments 表并同步更新对应目录的 comments.json）
async fn submit_comment_api(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<CommentReq>,
) -> Response {
    let Some(user) = current_user(&state, &headers).await else {
        return (StatusCode::UNAUTHORIZED, "请先登录后再评论").into_response();
    };

    match content_db::add_comment(
        &state.content_pool,
        &req.target_type,
        req.target_id,
        &user.username,
        &user.avatar_url,
        &req.content,
    )
        .await
    {
        Ok(comment_uid) => Json(serde_json::json!({ "ok": true, "comment_uid": comment_uid })).into_response(),
        Err(msg) => (StatusCode::BAD_REQUEST, msg).into_response(),
    }
}

/// 对说说 / 日志 / 相册点赞
async fn submit_like_api(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<LikeReq>,
) -> Response {
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    let Some(user) = db::get_user_by_cookie(&state.pool, cookie).await else {
        return (StatusCode::UNAUTHORIZED, "请先登录后再点赞").into_response();
    };

    match content_db::toggle_like(&state.content_pool, &user.username, &req.target_type, req.target_id).await {
        Ok((likes, liked, liked_users)) => Json(serde_json::json!({
            "ok": true,
            "likes": likes,
            "liked": liked,
            "liked_users": liked_users
        }))
            .into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e).into_response(),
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

#[tokio::main]
async fn main() {
    fs::create_dir_all(USER_SOURCE_DIR).await.ok();
    fs::create_dir_all(OWNER_SOURCE_DIR).await.ok();

    let pool = db::init_db().await;
    db::ensure_owner_account(&pool).await;

    let state = AppState {
        pool,
        content_pool: content_db::init_content_db().await,
        live: LiveHub::new(),
    };

    let deck_routes = Router::new()
        .route("/ws/deck", get(deck_ws_handler))
        .route_layer(middleware::from_fn(require_owner));

    let app = Router::new()
        .route("/api/feed/like", post(api_feed_like))
        .route("/api/feed/comment", post(api_feed_comment))
        .route("/api/like", post(api_toggle_like))
        .route("/api/comment", post(api_add_comment))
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
        .route("/api/owner/upload_media", post(api_owner_upload_media))
        .route("/", get(page::index_page))
        .route("/moments", get(page::moments_page))
        .route("/logs", get(page::logs_page))
        .route("/albums", get(page::albums_page))
        .route("/guestbook", get(page::guestbook_page).post(guestbook_submit))
        .route("/live", get(page::live_page))
        .route("/ws/live", get(live::viewer_ws_handler))
        .route("/login", get(page::login_page).post(login_submit))
        .route("/logout", get(logout_action))
        .route("/api/check_username", get(check_username_api))
        // .route("/api/comment", post(submit_comment_api))
        // .route("/api/like", post(submit_like_api))
        .route("/user_sorce/:uid/:filename", get(serve_user_source))
        .route("/owner_source/:filename", get(serve_owner_source))
        .route("/zone_source/:kind/:ts/:filename", get(serve_zone_source))
        .merge(deck_routes)
        .layer(DefaultBodyLimit::max(40960 * 1024 * 1024))
        .with_state(state);

    let addr = config::bind_addr();
    let listener = TcpListener::bind(&addr).await.unwrap();
    println!("Sanctuary Core listening on http://{}", addr);
    axum::serve(listener, app).await.unwrap();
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

async fn serve_user_source(Path((uid, filename)): Path<(String, String)>) -> Response {
    if uid.contains("..") || uid.contains('/') || filename.contains("..") || filename.contains('/') {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let file_path = PathBuf::from(USER_SOURCE_DIR).join(&uid).join(&filename);
    serve_static_file(file_path).await
}

async fn serve_owner_source(Path(filename): Path<String>) -> Response {
    if filename.contains("..") || filename.contains('/') || filename.ends_with(".toml") {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let file_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(OWNER_SOURCE_DIR)
        .join(&filename);
    serve_static_file(file_path).await
}

async fn serve_zone_source(Path((kind, ts, filename)): Path<(String, String, String)>) -> Response {
    if !matches!(kind.as_str(), "image" | "text" | "diary" | "comment" | "media")
        || ts.contains("..")
        || ts.contains('/')
        || filename.contains("..")
        || filename.contains('/')
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let file_path = PathBuf::from(ZONE_SOURCE_DIR)
        .join(&kind)
        .join(&ts)
        .join(&filename);
    serve_static_file(file_path).await
}

async fn serve_static_file(file_path: PathBuf) -> Response {
    match fs::read(&file_path).await {
        Ok(bytes) => {
            let mime = match file_path.extension().and_then(|s| s.to_str()) {
                Some("png") => "image/png",
                Some("jpg") | Some("jpeg") => "image/jpeg",
                Some("webp") => "image/webp",
                Some("gif") => "image/gif",
                Some("mp4") | Some("m4v") => "video/mp4",
                Some("webm") => "video/webm",
                Some("mov") => "video/quicktime",
                Some("json") => "application/json; charset=utf-8",
                Some("md") => "text/markdown; charset=utf-8",
                Some("txt") => "text/plain; charset=utf-8",
                _ => "application/octet-stream",
            };
            Response::builder()
                .header(header::CONTENT_TYPE, mime)
                .header(header::CACHE_CONTROL, "no-cache")
                .body(Body::from(bytes))
                .unwrap()
        }
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn save_user_avatar(pool: &SqlitePool, uid: &str, bytes: &[u8]) -> Result<(), &'static str> {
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
    Ok(())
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
        if !username.trim().is_empty() {
            if let Err(msg) = db::update_username(&state.pool, &user.id, &username).await {
                return (StatusCode::BAD_REQUEST, msg).into_response();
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
            if let Err(msg) = save_user_avatar(&state.pool, &user.id, &bytes).await {
                return (StatusCode::INTERNAL_SERVER_ERROR, msg).into_response();
            }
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
            let cookie_val = format!("sanctuary_session={}; Path=/; HttpOnly; SameSite=Lax", token);
            res.headers_mut()
                .insert(header::SET_COOKIE, HeaderValue::from_str(&cookie_val).unwrap());
            res
        }
        Err(msg) => (StatusCode::BAD_REQUEST, msg).into_response(),
    }
}

async fn logout_action() -> Response {
    let mut res = Redirect::to("/").into_response();
    res.headers_mut().insert(
        header::SET_COOKIE,
        HeaderValue::from_static("sanctuary_session=; Path=/; Max-Age=0"),
    );
    res
}

/// 打包服务端当前全量数据快照（toml + 头像 + 说说 + 日志 + 相册），作为同步唯一基准
async fn build_full_sync_packet(state: &AppState) -> DeckPacket {
    let zone_setting = load_zone_setting().await;
    let avatar_base64 = if zone_setting.avatar.trim().is_empty() {
        None
    } else {
        let avatar_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(OWNER_SOURCE_DIR)
            .join(zone_setting.avatar.trim());
        fs::read(avatar_path).await.ok().map(|b| BASE64.encode(b))
    };

    let moments = content_db::list_all_moments(&state.content_pool).await;
    let diary_records = content_db::list_all_diaries(&state.content_pool).await;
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
    let albums = content_db::list_all_albums(&state.content_pool).await;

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
    println!("sanctuary-deck 已连接，正在推送服务端全量基准数据...");
    // 客户端一连上就自动下发服务端最新全量数据（toml + 头像 + 说说 + 日志 + 相册）
    send_full_sync(&mut socket, &state).await;

    while let Some(Ok(msg)) = socket.recv().await {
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
                        } => {
                            let mut setting = load_zone_setting().await;
                            setting.blog_name = blog_name;
                            setting.nickname = nickname;
                            setting.badge = badge;
                            setting.bio = bio;
                            setting.socials = socials;
                            setting.intro_md = intro_md;

                            if let Some(b64) = avatar_base64 {
                                let clean = b64.split(',').last().unwrap_or(&b64).trim();
                                if let Ok(bytes) = BASE64.decode(clean) {
                                    let avatar_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                                        .join(OWNER_SOURCE_DIR)
                                        .join("avatar.jpg");
                                    if fs::write(&avatar_path, bytes).await.is_ok() {
                                        setting.avatar = "avatar.jpg".to_string();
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
                        DeckPacket::StartLive { title, stream_url } => {
                            println!("直播开启: {}", title);
                            state.live.start(title, stream_url).await;
                        }
                        DeckPacket::StopLive => {
                            println!("直播结束");
                            state.live.stop().await;
                        }
                        _ => {}
                    }
                }
            }
            Message::Binary(chunk) => {
                state.live.push_chunk(chunk);
            }
            _ => {}
        }
    }
    state.live.stop().await;
    println!("sanctuary-deck 已断开（已自动下播）");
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
}

async fn verify_web_owner(state: &AppState, headers: &HeaderMap) -> bool {
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    matches!(
        db::get_user_by_cookie(&state.pool, cookie).await,
        Some(u) if u.username == "Sankuchuari"
    )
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
    setting.socials = req.socials;
    setting.intro_md = req.intro_md;

    if let Some(b64) = req.avatar_base64 {
        let clean = b64.split(',').last().unwrap_or(&b64).trim();
        if let Ok(bytes) = BASE64.decode(clean) {
            let avatar_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join(OWNER_SOURCE_DIR)
                .join("avatar.jpg");
            if fs::write(&avatar_path, bytes).await.is_ok() {
                setting.avatar = "avatar.jpg".to_string();
                let _ = sqlx::query("UPDATE users SET avatar_url = '/owner_source/avatar.jpg' WHERE username = 'Sankuchuari'")
                    .execute(&state.pool)
                    .await;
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
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    let is_owner = matches!(
        db::get_user_by_cookie(&state.pool, cookie).await,
        Some(u) if u.username == "Sankuchuari"
    );
    if !is_owner {
        return (StatusCode::FORBIDDEN, "无权限").into_response();
    }

    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let dir = std::path::PathBuf::from(config::ZONE_SOURCE_DIR)
        .join("media")
        .join(ts.to_string());
    if let Err(e) = tokio::fs::create_dir_all(&dir).await {
        return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
    }

    let mut urls = Vec::new();
    let mut idx = 0usize;

    while let Ok(Some(field)) = multipart.next_field().await {
        let orig_name = field.file_name().unwrap_or("file.bin").to_string();
        let ext = orig_name
            .rsplit('.')
            .next()
            .unwrap_or("bin")
            .to_lowercase();
        let safe_ext = match ext.as_str() {
            "jpg" | "jpeg" | "png" | "gif" | "webp" | "mp4" | "webm" | "mov" | "m4v" => ext,
            _ => "bin".to_string(),
        };

        let bytes = match field.bytes().await {
            Ok(b) => b,
            Err(e) => return (StatusCode::BAD_REQUEST, format!("读取文件失败: {}", e)).into_response(),
        };

        let filename = format!("{}.{}", idx, safe_ext);
        if let Err(e) = tokio::fs::write(dir.join(&filename), &bytes).await {
            return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
        }
        urls.push(format!("/{}/media/{}/{}", config::ZONE_SOURCE_DIR, ts, filename));
        idx += 1;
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


async fn current_user(state: &AppState, headers: &HeaderMap) -> Option<db::User> {
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    db::get_user_by_cookie(&state.pool, cookie).await
}


