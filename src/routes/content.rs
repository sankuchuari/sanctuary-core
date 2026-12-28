//! 点赞、评论、留言板、提问箱（AMA）以及博主端说说/日志/相册/空间配置管理路由。

use super::seo_static::generate_circular_favicon;
use super::{
    check_effective_mute, current_user, enforce_anti_spam_after_post, format_hhmmss,
    verify_web_owner,
};
use crate::{
    AppState, config,
    config::{OWNER_SOURCE_DIR, load_zone_setting, save_zone_setting},
    content_db, db, live,
};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use serde::Deserialize;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::fs;

#[derive(Deserialize)]
pub(crate) struct SearchQuery {
    #[serde(default)]
    q: String,
    #[serde(default)]
    limit: Option<i64>,
}

/// 站内全文检索接口（基于 SQLite FTS5 trigram 索引，走只读连接池）。
pub(crate) async fn api_search_content(
    State(state): State<AppState>,
    Query(query): Query<SearchQuery>,
) -> impl IntoResponse {
    let q = query.q.trim();
    if q.is_empty() {
        return Json(serde_json::json!({
            "ok": true,
            "query": "",
            "hits": []
        }));
    }
    let limit = query.limit.unwrap_or(20).clamp(1, 50);
    let hits = content_db::search_content(&state.content_read_pool, q, limit).await;
    Json(serde_json::json!({
        "ok": true,
        "query": q,
        "hits": hits
    }))
}

#[derive(Deserialize)]
pub(crate) struct GuestbookForm {
    content: String,
}

#[derive(Deserialize)]
pub(crate) struct CommentReq {
    target_type: String,
    target_id: i64,
    content: String,
    #[serde(default)]
    parent_id: Option<String>,
    #[serde(default)]
    reply_to: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct LikeReq {
    target_type: String,
    target_id: i64,
}

pub(crate) async fn api_toggle_like(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<LikeReq>,
) -> impl IntoResponse {
    let Some(user) = current_user(&state, &headers).await else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "error": "请先登录" })),
        )
            .into_response();
    };
    match content_db::toggle_like(
        &state.content_pool,
        &user.id,
        &user.username,
        &req.target_type,
        req.target_id,
    )
    .await
    {
        Ok((likes, liked, liked_users)) => Json(serde_json::json!({
            "ok": true,
            "likes": likes,
            "liked": liked,
            "liked_users": liked_users
        }))
        .into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e })),
        )
            .into_response(),
    }
}

pub(crate) async fn api_add_comment(
    State(state): State<AppState>,
    headers: HeaderMap,
    live::OptionalClientIp(client_ip): live::OptionalClientIp,
    Json(req): Json<CommentReq>,
) -> impl IntoResponse {
    let Some(user) = current_user(&state, &headers).await else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "error": "请先登录" })),
        )
            .into_response();
    };
    if !config::is_owner_username(&user.username)
        && let Some(until) = check_effective_mute(&state, Some(&user.id), &client_ip).await
    {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let msg = format!("您已被禁言 {}", format_hhmmss(until - now));
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "error": msg, "muted_until": until })),
        )
            .into_response();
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
    )
    .await
    {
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
            }))
            .into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e })),
        )
            .into_response(),
    }
}

pub(crate) async fn api_delete_comment(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(comment_uid): Path<String>,
) -> impl IntoResponse {
    let Some(user) = current_user(&state, &headers).await else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "error": "请先登录" })),
        )
            .into_response();
    };
    let is_owner = config::is_owner_username(&user.username);
    match content_db::delete_comment(
        &state.content_pool,
        &comment_uid,
        &user.id,
        &user.username,
        is_owner,
    )
    .await
    {
        Ok(_) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "error": e })),
        )
            .into_response(),
    }
}

pub(crate) async fn guestbook_submit(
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
            return (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({ "error": "请先登录后再留言" })),
            )
                .into_response();
        }
        return (StatusCode::UNAUTHORIZED, "请先登录后再留言").into_response();
    };
    if !config::is_owner_username(&user.username)
        && let Some(until) = check_effective_mute(&state, Some(&user.id), &client_ip).await
    {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let msg = format!("您已被禁言 {}", format_hhmmss(until - now));
        if wants_json {
            return (
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({ "error": msg, "muted_until": until })),
            )
                .into_response();
        }
        return (StatusCode::FORBIDDEN, msg).into_response();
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
                let msg = format!(
                    "短时间内发布过多消息，已自动删除1分钟内发言并禁言 {}",
                    format_hhmmss(config::spam_mute_secs())
                );
                if wants_json {
                    return (
                        StatusCode::FORBIDDEN,
                        Json(serde_json::json!({ "error": msg, "muted_until": until })),
                    )
                        .into_response();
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
                }))
                .into_response()
            } else {
                Redirect::to("/guestbook").into_response()
            }
        }
        Err(msg) => {
            if wants_json {
                (
                    StatusCode::BAD_REQUEST,
                    Json(serde_json::json!({ "error": msg })),
                )
                    .into_response()
            } else {
                (StatusCode::BAD_REQUEST, msg).into_response()
            }
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct DeleteActivityReq {
    #[serde(default)]
    delete_media: bool,
}

pub(crate) async fn web_update_moment(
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

pub(crate) async fn web_delete_activity(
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

#[derive(Deserialize)]
pub(crate) struct WebMomentReq {
    text: String,
    #[serde(default)]
    images: Vec<String>,
}

#[allow(dead_code)]
#[derive(Deserialize)]
pub(crate) struct WebDiaryReq {
    title: String,
    markdown: String,
    #[serde(default)]
    images: Vec<String>,
}

#[derive(Deserialize)]
pub(crate) struct WebAlbumReq {
    album_name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    images: Vec<String>,
}

#[derive(Deserialize)]
pub(crate) struct WebAppendAlbumReq {
    album_id: i64,
    #[serde(default)]
    images: Vec<String>,
}

#[derive(Deserialize)]
pub(crate) struct WebZoneSettingReq {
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

pub(crate) async fn web_create_moment(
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

pub(crate) async fn web_create_diary(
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

pub(crate) async fn web_create_album(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<WebAlbumReq>,
) -> Response {
    if !verify_web_owner(&state, &headers).await {
        return (StatusCode::FORBIDDEN, "仅博主本人可创建相册").into_response();
    }

    match content_db::create_album(
        &state.content_pool,
        &req.album_name,
        &req.description,
        &req.images,
    )
    .await
    {
        Ok(id) => Json(serde_json::json!({ "ok": true, "id": id })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e).into_response(),
    }
}

pub(crate) async fn web_append_album(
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

pub(crate) async fn web_update_zone_setting(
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
    setting.socials = req
        .socials
        .into_iter()
        .map(|mut s| {
            let resolved = config::resolve_social_name_from_url(&s.url);
            if !resolved.is_empty() {
                s.name = resolved;
            }
            s
        })
        .collect();
    setting.intro_md = req.intro_md;
    if let Some(style) = req.moment_card_style {
        setting.moment_card_style = style;
    }

    if let Some(b64) = req.avatar_base64 {
        let clean = b64.split(',').next_back().unwrap_or(&b64).trim();
        if let Ok(bytes) = BASE64.decode(clean) {
            let avatar_path = config::app_base_dir()
                .join(OWNER_SOURCE_DIR)
                .join("avatar.jpg");
            if fs::write(&avatar_path, bytes).await.is_ok() {
                setting.avatar = "avatar.jpg".to_string();
                generate_circular_favicon().await;
                let _ = sqlx::query(
                    "UPDATE users SET avatar_url = '/owner_source/avatar.jpg' WHERE username = ?1",
                )
                .bind(config::owner_username())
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

#[derive(Deserialize)]
pub(crate) struct WebUpdateAlbumMetaReq {
    album_name: String,
    #[serde(default)]
    description: String,
}

pub(crate) async fn web_update_album_meta(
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

pub(crate) async fn web_delete_album(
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

pub(crate) async fn web_restore_album(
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

pub(crate) async fn web_permanent_delete_album(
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
pub(crate) struct WebUpdatePhotoDescReq {
    photo_url: String,
    #[serde(default)]
    description: String,
}

pub(crate) async fn web_update_album_photo_desc(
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
pub(crate) struct WebUpdateDiaryReq {
    markdown: String,
}

pub(crate) async fn web_update_diary(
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
pub(crate) async fn web_delete_diary(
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

pub(crate) async fn web_delete_moment(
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
pub(crate) struct RemoveAlbumPhotoReq {
    url: String,
    activity_id: Option<i64>,
}

pub(crate) async fn web_remove_album_photo_item(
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
pub(crate) struct AppendActivityPhotosReq {
    urls: Vec<String>,
}

pub(crate) async fn web_append_album_activity_photos(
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
pub(crate) struct AmaCreateReq {
    question: String,
    #[serde(default)]
    card_style: String,
}

#[derive(Deserialize)]
pub(crate) struct AmaAnswerReq {
    answer: String,
}

pub(crate) async fn api_create_ama(
    State(state): State<AppState>,
    headers: HeaderMap,
    live::OptionalClientIp(client_ip): live::OptionalClientIp,
    Json(req): Json<AmaCreateReq>,
) -> Response {
    let Some(user) = current_user(&state, &headers).await else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "error": "请先登录后再提问" })),
        )
            .into_response();
    };
    if !config::is_owner_username(&user.username)
        && let Some(until) = check_effective_mute(&state, Some(&user.id), &client_ip).await
    {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let msg = format!("您已被禁言 {}", format_hhmmss(until - now));
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "error": msg, "muted_until": until })),
        )
            .into_response();
    }

    const PALETTE: &[&str] = &[
        "#F28B82", "#FBBC04", "#81C995", "#78D9EC", "#A8C7FA", "#C58AF9", "#F48FB1", "#FFAB91",
        "#80CBC4", "#9FA8DA",
    ];
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_nanos() as usize;
    let bg = PALETTE[nanos % PALETTE.len()];

    match content_db::create_ama_question(
        &state.content_pool,
        &user.id,
        &req.question,
        &req.card_style,
        bg,
    )
    .await
    {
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
            }))
            .into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e })),
        )
            .into_response(),
    }
}

pub(crate) async fn api_answer_ama(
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
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e })),
        )
            .into_response(),
    }
}

pub(crate) async fn api_delete_ama(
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
