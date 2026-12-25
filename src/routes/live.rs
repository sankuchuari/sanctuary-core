//! 直播状态查询、码率/分辨率控制、简介更新与直播间聊天接口。

use super::{check_effective_mute, format_hhmmss};
use crate::{AppState, auth, config, config::load_zone_setting, db, live};
use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use std::time::{SystemTime, UNIX_EPOCH};

/// 公开查询当前直播状态与在线人数：`GET /api/live/status`（供首页实时直播入口轮询与预览挂载）。
pub(crate) async fn api_live_status(State(state): State<AppState>) -> Json<serde_json::Value> {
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
pub(crate) struct LiveQualityReq {
    #[serde(default)]
    max_height: Option<u32>,
    #[serde(default = "default_live_quality_fps")]
    fps: u32,
}

fn default_live_quality_fps() -> u32 {
    30
}

/// 观众端分辨率选择 / 自适应网络码率控制接口：`POST /api/live/quality`。
pub(crate) async fn api_live_quality(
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
            (
                status,
                Json(serde_json::json!({ "ok": false, "error": msg })),
            )
                .into_response()
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct LiveDescReq {
    #[serde(default)]
    description: String,
}

/// 博主实时更新直播简介：`POST /api/live/description`。
pub(crate) async fn api_live_description(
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
pub(crate) struct LiveChatPostReq {
    #[serde(default)]
    username: String,
    content: String,
    #[serde(default)]
    color: Option<String>,
}

pub(crate) async fn api_live_chat(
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
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        if let Some(until) = check_effective_mute(
            &state,
            current_u.as_ref().map(|u| u.id.as_str()),
            &client_ip,
        )
        .await
        {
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
        if let Err((until, newly_triggered)) = state
            .live
            .check_and_record_chat(&spam_key, Some(&client_ip))
        {
            if newly_triggered {
                if let Some(ref u) = current_u {
                    db::set_user_mute_until(&state.pool, &u.id, until).await;
                }
            }
            let msg = if newly_triggered {
                format!(
                    "触发刷屏规则，您已被全站禁言 2 小时（{}）",
                    format_hhmmss(until - now)
                )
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
        Some(msg) => {
            Json(serde_json::json!({ "ok": true, "message": msg, "msg": msg })).into_response()
        }
        None => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": "评论内容不能为空" })),
        )
            .into_response(),
    }
}
