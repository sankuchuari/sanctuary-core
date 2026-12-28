//! # 实时直播广播适配模块
//!
//! 启用 Cargo feature `live`（默认启用）时，复用独立工作区 crate [`sanctuary_live`] 并提供
//! Axum HTTP/WebSocket 路由处理器（`/api/live/whep`、`/ws/live`、`/api/live/flv`、`/api/live/hls/*`）；
//! 关闭 `live` 特性时提供零 WebRTC 依赖的轻量桩实现，保证核心博客与管理端路由正常编译运行。

pub use crate::net::OptionalClientIp;

/// OBS RTMP / SRT 推流接入适配层（向后兼容重导出为 `sanctuary_core::live_ingest`）。
pub mod ingest {
    #[cfg(feature = "live")]
    pub use sanctuary_live::ingest::*;

    /// 未启用 `live` 特性时的空推流服务启动函数。
    #[cfg(not(feature = "live"))]
    pub fn spawn_ingest_servers(_live: crate::live::LiveHub) {}
}

#[cfg(feature = "live")]
mod enabled {
    use crate::AppState;
    use axum::{
        Json,
        body::Body,
        extract::{
            Path, Query, State,
            ws::{Message, WebSocket, WebSocketUpgrade},
        },
        http::{HeaderMap, StatusCode, header},
        response::IntoResponse,
    };
    use bytes::Bytes;
    use serde::Deserialize;
    use std::{
        future::Future,
        path::PathBuf,
        pin::Pin,
        sync::{Arc, atomic::Ordering},
        time::{Duration, SystemTime, UNIX_EPOCH},
    };
    use tokio::sync::{broadcast, mpsc};
    use tokio_stream::wrappers::ReceiverStream;

    pub use sanctuary_live::hub::*;
    pub use sanctuary_live::runtime::{DefaultLiveHooks, LivePublicNet, LiveRuntimeHooks};

    use crate::net::OptionalClientIp;

    /// 将主站配置、日志与公网探测能力注入 `sanctuary-live` 引擎的宿主钩子实现。
    struct CoreLiveHooks;

    impl LiveRuntimeHooks for CoreLiveHooks {
        fn log_info(&self, msg: String) {
            crate::logger::info(msg);
        }

        fn log_warn(&self, msg: String) {
            crate::logger::warn(msg);
        }

        fn server_port(&self) -> u16 {
            crate::config::server_port()
        }

        fn rtmp_port(&self) -> u16 {
            crate::config::live_rtmp_port()
        }

        fn srt_port(&self) -> u16 {
            crate::config::live_srt_port()
        }

        fn enable_ipv6(&self) -> bool {
            crate::config::enable_ipv6()
        }

        fn stream_key(&self) -> String {
            crate::config::live_stream_key()
        }

        fn find_ffmpeg(&self) -> Option<PathBuf> {
            crate::core::find_ffmpeg()
        }

        fn detect_public_net(&self) -> Pin<Box<dyn Future<Output = LivePublicNet> + Send + '_>> {
            Box::pin(async {
                let info = crate::net_probe::detect_public_net(
                    "SANCTUARY_PUBLIC_IPV4",
                    "SANCTUARY_PUBLIC_IPV6",
                )
                .await;
                LivePublicNet {
                    ipv4: info.ipv4,
                    ipv6: info.ipv6,
                }
            })
        }
    }

    /// 创建绑定主站运行时钩子的 [`LiveHub`] 实例。
    pub fn new_live_hub() -> LiveHub {
        LiveHub::with_hooks(Arc::new(CoreLiveHooks))
    }

    #[derive(Deserialize)]
    struct IncomingViewerChat {
        #[serde(default)]
        username: String,
        #[serde(default)]
        content: String,
        #[serde(default)]
        color: Option<String>,
    }

    /// `/ws/live` 查询参数（支持 `?mode=preview` 轻量主页实时预览模式，以及 `?mode=chat` 纯弹幕模式）。
    #[derive(Deserialize, Default)]
    pub struct ViewerWsQuery {
        #[serde(default)]
        pub mode: Option<String>,
    }

    /// `POST /api/live/whep` 观众端 WebRTC SDP Offer 请求体。
    #[derive(Deserialize)]
    pub struct WhepOfferReq {
        /// 浏览器生成的 WebRTC SDP Offer。
        pub sdp: String,
        /// 可选路由模式：`deck_direct` / `server_direct` / `server_frp` / `auto`。
        #[serde(default)]
        pub route: Option<String>,
    }

    /// WebRTC WHEP 信令接口：`POST /api/live/whep`。
    pub async fn whep_handler(
        State(state): State<AppState>,
        Json(req): Json<WhepOfferReq>,
    ) -> impl IntoResponse {
        let session_opt = state.live.current.read().await.clone();
        let Some(session) = session_opt else {
            return (
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": "当前没有进行中的直播" })),
            )
                .into_response();
        };
        match state
            .live
            .negotiate_whep_offer_with_route(
                req.sdp,
                session.has_video,
                session.has_audio,
                req.route.as_deref(),
            )
            .await
        {
            Ok((sdp, route)) => Json(serde_json::json!({
                "sdp": sdp,
                "route": route,
                "has_video": session.has_video,
                "has_audio": session.has_audio,
            }))
            .into_response(),
            Err((code, error)) => {
                let status =
                    StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
                (status, Json(serde_json::json!({ "error": error }))).into_response()
            }
        }
    }

    /// RAII 观众在线计数守卫：离开作用域时自动扣减 `hub.viewers`，避免任意提前返回或 panic 导致计数漂移。
    struct ViewerGuard {
        hub: LiveHub,
        active: bool,
    }

    impl ViewerGuard {
        fn new(hub: LiveHub, active: bool) -> Self {
            if active {
                hub.viewers.fetch_add(1, Ordering::Relaxed);
            }
            Self { hub, active }
        }
    }

    impl Drop for ViewerGuard {
        fn drop(&mut self) {
            if self.active {
                self.hub.viewers.fetch_sub(1, Ordering::Relaxed);
            }
        }
    }

    /// 访客观看直播流与实时评论 WebSocket：`/ws/live`。
    pub async fn viewer_ws_handler(
        headers: HeaderMap,
        OptionalClientIp(client_ip): OptionalClientIp,
        ws: WebSocketUpgrade,
        State(state): State<AppState>,
        Query(q): Query<ViewerWsQuery>,
    ) -> impl IntoResponse {
        let mode = q.mode.unwrap_or_default();
        let is_preview = mode == "preview";
        let chat_only = mode == "chat";
        let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
        let current_user = crate::db::get_user_by_cookie(&state.pool, cookie).await;
        ws.max_message_size(64 * 1024)
            .max_frame_size(64 * 1024)
            .on_upgrade(move |socket| {
                handle_viewer_socket(
                    socket,
                    state,
                    current_user,
                    client_ip,
                    is_preview,
                    chat_only,
                )
            })
    }

    async fn handle_viewer_socket(
        mut socket: WebSocket,
        state: AppState,
        current_user: Option<crate::db::User>,
        client_ip: String,
        is_preview: bool,
        chat_only: bool,
    ) {
        let hub = state.live.clone();
        let _viewer_guard = ViewerGuard::new(hub.clone(), !is_preview);
        let mut session_gen_rx = hub.subscribe_session_gen();
        if hub.current.read().await.is_none() {
            let _ = socket
                .send(Message::Text(r#"{"type":"live_ended"}"#.into()))
                .await;
            let _ = socket.send(Message::Close(None)).await;
            return;
        }
        let mut chunk_rx = hub.chunk_tx.subscribe();
        let mut chat_rx = hub.chat_tx.subscribe();

        let is_deck_ingest = hub
            .current
            .read()
            .await
            .as_ref()
            .map(|s| s.ingest_source == "deck")
            .unwrap_or(false);
        let mut last_sent_seq = 0u64;
        let mut sent_init = false;
        if !chat_only {
            if is_deck_ingest {
                hub.ensure_origin_relay_started().await;
            }
            let (init_seg, cached_clusters, seq) = hub.bootstrap_snapshot();
            last_sent_seq = seq;
            if let Some(init_bytes) = init_seg {
                if socket
                    .send(Message::Binary(init_bytes.into()))
                    .await
                    .is_err()
                {
                    return;
                }
                sent_init = true;
                for c in cached_clusters {
                    if socket
                        .send(Message::Binary((*c.data).clone().into()))
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
            }
        }

        if !is_preview {
            for old in hub.recent_chats().await {
                if let Ok(text) = serde_json::to_string(&old)
                    && socket.send(Message::Text(text.into())).await.is_err()
                {
                    return;
                }
            }
        }

        loop {
            tokio::select! {
                changed = session_gen_rx.changed() => {
                    if changed.is_err() || hub.current.read().await.is_none() {
                        let _ = tokio::time::timeout(
                            Duration::from_secs(2),
                            socket.send(Message::Text(r#"{"type":"live_ended"}"#.into())),
                        )
                        .await;
                        let _ = tokio::time::timeout(
                            Duration::from_secs(1),
                            socket.send(Message::Close(None)),
                        )
                        .await;
                        break;
                    }
                }
                res = chunk_rx.recv(), if !chat_only => {
                    match res {
                        Ok(cluster) => {
                            if !sent_init {
                                let (init_opt, _, _) = hub.bootstrap_snapshot();
                                if let Some(init_bytes) = init_opt {
                                    if socket.send(Message::Binary(init_bytes.into())).await.is_err() {
                                        break;
                                    }
                                    sent_init = true;
                                } else {
                                    continue;
                                }
                            }
                            if cluster.seq <= last_sent_seq {
                                continue;
                            }
                            last_sent_seq = cluster.seq;
                            if socket.send(Message::Binary((*cluster.data).clone().into())).await.is_err() {
                                break;
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
                res = chat_rx.recv(), if !is_preview => {
                    match res {
                        Ok(chat) => {
                            if let Ok(text) = serde_json::to_string(&chat)
                                && socket.send(Message::Text(text.into())).await.is_err() {
                                    break;
                                }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
                msg = socket.recv() => {
                    match msg {
                        Some(Ok(Message::Text(raw))) if !is_preview => {
                            if let Ok(inc) = serde_json::from_str::<IncomingViewerChat>(&raw) {
                                if inc.content.trim().is_empty() {
                                    continue;
                                }
                                let is_owner = current_user
                                    .as_ref()
                                    .is_some_and(|u| crate::config::is_owner_username(&u.username));
                                if !is_owner {
                                    let now = SystemTime::now()
                                        .duration_since(UNIX_EPOCH)
                                        .unwrap_or_default()
                                        .as_secs() as i64;
                                    let db_mute = if let Some(ref u) = current_user {
                                        let u_until = crate::db::get_user_mute_until(&state.pool, &u.id).await;
                                        if u_until > now { Some(u_until) } else { None }
                                    } else {
                                        None
                                    };
                                    let ip_mute = hub.check_ip_mute(&client_ip);
                                    let existing_mute = match (db_mute, ip_mute) {
                                        (Some(a), Some(b)) => Some(a.max(b)),
                                        (a, b) => a.or(b),
                                    };
                                    if let Some(until) = existing_mute {
                                        let payload = serde_json::json!({
                                            "type": "muted",
                                            "error": format!("您已被禁言 {}", format_mute_hhmmss(until - now)),
                                            "muted_until": until,
                                        });
                                        let _ = socket.send(Message::Text(payload.to_string().into())).await;
                                        continue;
                                    }
                                    let spam_key = current_user
                                        .as_ref()
                                        .map(|u| format!("u:{}", u.id))
                                        .unwrap_or_else(|| format!("ip:{}", client_ip));
                                    if let Err((until, newly_triggered)) = hub.check_and_record_chat(&spam_key, Some(&client_ip)) {
                                        if newly_triggered
                                            && let Some(ref u) = current_user {
                                                crate::db::set_user_mute_until(&state.pool, &u.id, until).await;
                                            }
                                        let err_msg = if newly_triggered {
                                            format!(
                                                "触发刷屏规则，您已被全站禁言 2 小时（{}）",
                                                format_mute_hhmmss(until - now)
                                            )
                                        } else {
                                            format!("您已被禁言 {}", format_mute_hhmmss(until - now))
                                        };
                                        let payload = serde_json::json!({
                                            "type": "muted",
                                            "error": err_msg,
                                            "muted_until": until,
                                        });
                                        let _ = socket.send(Message::Text(payload.to_string().into())).await;
                                        continue;
                                    }
                                }
                                let sender_name = current_user
                                    .as_ref()
                                    .map(|u| u.username.clone())
                                    .unwrap_or(inc.username);
                                let _ = hub
                                    .push_chat_with_color(sender_name, inc.content, inc.color)
                                    .await;
                            }
                        }
                        None | Some(Ok(Message::Close(_))) | Some(Err(_)) => break,
                        _ => {}
                    }
                }
            }
        }
    }

    /// `GET /api/live/flv` — HTTP-FLV 低延迟持续流式分发。
    pub async fn http_flv_handler(State(state): State<AppState>) -> impl IntoResponse {
        let session = state.live.current.read().await.clone();
        let Some(sess) = session else {
            return (
                StatusCode::NOT_FOUND,
                [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
                Body::from("直播未开启"),
            )
                .into_response();
        };

        if sess.ingest_source != "obs_rtmp" {
            state.live.ensure_flv_relay_started().await;
        }

        let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(64);
        let hub = state.live.clone();
        tokio::spawn(async move {
            let mut gen_rx = hub.subscribe_session_gen();
            let mut flv_rx = hub.flv_tx.subscribe();

            let mut sent_header = false;
            let mut last_seq = 0u64;
            for attempt in 0..40 {
                let ready = hub.flv_has_codec_header();
                let (prefix, gop, seq) = hub.flv_bootstrap_snapshot();
                if ready || (attempt >= 20 && !gop.is_empty()) {
                    if tx.send(Ok(Bytes::from(prefix))).await.is_err() {
                        return;
                    }
                    for tag in gop {
                        if tx.send(Ok(Bytes::from((*tag.data).clone()))).await.is_err() {
                            return;
                        }
                    }
                    last_seq = seq;
                    sent_header = true;
                    break;
                }
                tokio::select! {
                    _ = gen_rx.changed() => return,
                    _ = tokio::time::sleep(Duration::from_millis(100)) => {}
                }
            }
            if !sent_header
                && tx
                    .send(Ok(Bytes::from_static(&FLV_HEADER_BYTES)))
                    .await
                    .is_err()
            {
                return;
            }

            loop {
                tokio::select! {
                    _ = gen_rx.changed() => break,
                    res = flv_rx.recv() => {
                        match res {
                            Ok(tag) => {
                                if tag.seq <= last_seq {
                                    continue;
                                }
                                last_seq = tag.seq;
                                if tx.send(Ok(Bytes::from((*tag.data).clone()))).await.is_err() {
                                    break;
                                }
                            }
                            Err(broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(broadcast::error::RecvError::Closed) => break,
                        }
                    }
                }
            }
        });

        let stream = ReceiverStream::new(rx);
        (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "video/x-flv"),
                (header::CACHE_CONTROL, "no-cache, no-store, must-revalidate"),
                (header::HeaderName::from_static("x-accel-buffering"), "no"),
            ],
            Body::from_stream(stream),
        )
            .into_response()
    }

    /// LL-HLS 播放列表阻塞重载查询参数（RFC 8216bis）。
    #[derive(Deserialize)]
    pub struct LlhlsPlaylistQuery {
        #[serde(rename = "_HLS_msn")]
        pub msn: Option<u64>,
        #[serde(rename = "_HLS_part")]
        pub part: Option<usize>,
    }

    /// `GET /api/live/hls/index.m3u8` — 纯内存 LL-HLS 播放列表。
    pub async fn llhls_playlist_handler(
        State(state): State<AppState>,
        Query(params): Query<LlhlsPlaylistQuery>,
    ) -> impl IntoResponse {
        if state.live.current.read().await.is_none() {
            return (
                StatusCode::NOT_FOUND,
                [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
                "直播未开启".to_string(),
            )
                .into_response();
        }
        match state.live.llhls_playlist(params.msn, params.part).await {
            Some(m3u8) => (
                StatusCode::OK,
                [
                    (
                        header::CONTENT_TYPE,
                        "application/vnd.apple.mpegurl; charset=utf-8",
                    ),
                    (header::CACHE_CONTROL, "no-cache, no-store, must-revalidate"),
                ],
                m3u8,
            )
                .into_response(),
            None => (
                StatusCode::SERVICE_UNAVAILABLE,
                [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
                "LL-HLS 分片尚未就绪".to_string(),
            )
                .into_response(),
        }
    }

    /// `GET /api/live/hls/:name` — 提供 LL-HLS 分片资产。
    pub async fn llhls_asset_handler(
        State(state): State<AppState>,
        Path(name): Path<String>,
    ) -> impl IntoResponse {
        if state.live.current.read().await.is_none() {
            return StatusCode::NOT_FOUND.into_response();
        }
        match state.live.llhls_asset(&name).await {
            Some((bytes, content_type)) => (
                StatusCode::OK,
                [
                    (header::CONTENT_TYPE, content_type),
                    (header::CACHE_CONTROL, "no-cache, max-age=0"),
                ],
                bytes,
            )
                .into_response(),
            None => StatusCode::NOT_FOUND.into_response(),
        }
    }
}

#[cfg(feature = "live")]
pub use enabled::*;

#[cfg(not(feature = "live"))]
mod disabled {
    use crate::AppState;
    use axum::{
        Json,
        extract::{Path, Query, State, ws::WebSocketUpgrade},
        http::{HeaderMap, StatusCode},
        response::IntoResponse,
    };
    use serde::{Deserialize, Serialize};
    use std::sync::Arc;
    use tokio::sync::{RwLock, broadcast, mpsc};

    use crate::net::OptionalClientIp;

    /// 公网 IPv4 / IPv6 探测结果摘要（未启用 `live` 特性时的占位类型）。
    #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    pub struct LivePublicNet {
        pub ipv4: Option<String>,
        pub ipv6: Option<String>,
    }

    impl LivePublicNet {
        pub fn summary(&self) -> String {
            "直播模块未启用".to_string()
        }
    }

    /// 当前进行中的直播会话元数据（未启用 `live` 特性时的占位类型）。
    #[derive(Clone, Debug)]
    pub struct LiveSession {
        pub title: String,
        pub description: String,
        pub stream_url: Option<String>,
        pub started_at: i64,
        pub has_video: bool,
        pub has_audio: bool,
        pub source_width: u32,
        pub source_height: u32,
        pub source_fps: u32,
        pub target_max_height: Option<u32>,
        pub target_fps: u32,
        pub ingest_source: String,
    }

    impl LiveSession {
        pub fn mse_mime(&self) -> &'static str {
            "video/mp4; codecs=\"avc1.42C01F, mp4a.40.2\""
        }
    }

    /// 直播间实时评论消息（未启用 `live` 特性时的占位类型）。
    #[derive(Clone, Debug, Serialize, Deserialize)]
    pub struct LiveChatMessage {
        #[serde(default)]
        pub id: u64,
        pub username: String,
        pub content: String,
        pub ts: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub color: Option<String>,
    }

    /// 双端公网探测快照（未启用 `live` 特性时的占位类型）。
    #[derive(Clone, Debug, Default, Serialize)]
    pub struct LiveNetworkSnapshot {
        pub deck_ipv4: Option<String>,
        pub deck_ipv6: Option<String>,
        pub deck_direct_port: u16,
        pub deck_direct_ready: bool,
        pub server_ipv4: Option<String>,
        pub server_ipv6: Option<String>,
        pub server_direct_port: u16,
        pub server_frp_configured: bool,
        pub server_frp_addr: Option<String>,
        pub origin_relay_port: u16,
        pub origin_relay_ready: bool,
        pub origin_relay_status: String,
    }

    /// 未启用 `live` 特性时的轻量空实现。
    #[derive(Clone)]
    pub struct LiveHub {
        pub current: Arc<RwLock<Option<LiveSession>>>,
        pub chat_tx: broadcast::Sender<LiveChatMessage>,
    }

    impl Default for LiveHub {
        fn default() -> Self {
            Self::new()
        }
    }

    impl LiveHub {
        pub fn new() -> Self {
            let (chat_tx, _) = broadcast::channel(8);
            Self {
                current: Arc::new(RwLock::new(None)),
                chat_tx,
            }
        }

        pub fn check_ip_mute(&self, _ip: &str) -> Option<i64> {
            None
        }

        pub fn set_ip_mute(&self, _ip: &str, _until: i64) {}

        pub fn check_and_record_chat(
            &self,
            _key: &str,
            _ip: Option<&str>,
        ) -> Result<(), (i64, bool)> {
            Ok(())
        }

        pub fn viewer_count(&self) -> usize {
            0
        }

        pub fn is_webrtc_active(&self) -> bool {
            false
        }

        pub fn webrtc_packet_counts(&self) -> (u64, u64) {
            (0, 0)
        }

        pub fn webrtc_sent_counts(&self) -> (u64, u64) {
            (0, 0)
        }

        pub fn webrtc_server_state(&self) -> String {
            "Disabled".to_string()
        }

        pub fn network_snapshot(&self) -> LiveNetworkSnapshot {
            LiveNetworkSnapshot {
                origin_relay_status: "当前构建未启用 live 特性".to_string(),
                ..Default::default()
            }
        }

        pub async fn refresh_server_public_net(&self) -> LivePublicNet {
            LivePublicNet::default()
        }

        pub async fn register_deck_whep_sender(
            &self,
            _tx: mpsc::UnboundedSender<(String, String)>,
        ) {
        }

        pub async fn register_deck_quality_sender(
            &self,
            _tx: mpsc::UnboundedSender<(Option<u32>, u32)>,
        ) {
        }

        pub async fn clear_deck_whep_sender(&self) {}

        pub fn update_deck_network(
            &self,
            _ipv4: Option<String>,
            _ipv6: Option<String>,
            _direct_port: Option<u16>,
            _direct_ready: bool,
        ) {
        }

        #[allow(clippy::too_many_arguments)]
        pub async fn start_with_tracks_desc_and_source(
            &self,
            _title: String,
            _description: String,
            _stream_url: Option<String>,
            _has_video: bool,
            _has_audio: bool,
            _source_width: u32,
            _source_height: u32,
            _source_fps: u32,
        ) {
        }

        pub async fn complete_deck_whep_answer(
            &self,
            _request_id: &str,
            _answer_sdp: Option<String>,
            _error: Option<String>,
        ) {
        }

        pub async fn stop(&self) {}

        pub async fn push_chat(
            &self,
            _username: String,
            _content: String,
        ) -> Option<LiveChatMessage> {
            None
        }

        pub async fn push_chat_with_color(
            &self,
            _username: String,
            _content: String,
            _color: Option<String>,
        ) -> Option<LiveChatMessage> {
            None
        }

        pub async fn push_chunk_async(&self, _data: Vec<u8>) {}

        pub async fn update_description(&self, _description: String) -> Option<String> {
            None
        }

        pub async fn request_quality(
            &self,
            _requested_max_height: Option<u32>,
            _requested_fps: u32,
        ) -> Result<(Option<u32>, u32), (u16, String)> {
            Err((501, "当前构建未启用 live 特性".to_string()))
        }
    }

    /// 创建占位 [`LiveHub`]。
    pub fn new_live_hub() -> LiveHub {
        LiveHub::new()
    }

    #[derive(Deserialize, Default)]
    pub struct ViewerWsQuery {
        #[serde(default)]
        pub mode: Option<String>,
    }

    #[derive(Deserialize)]
    pub struct WhepOfferReq {
        pub sdp: String,
        #[serde(default)]
        pub route: Option<String>,
    }

    #[derive(Deserialize)]
    pub struct LlhlsPlaylistQuery {
        #[serde(rename = "_HLS_msn")]
        pub msn: Option<u64>,
        #[serde(rename = "_HLS_part")]
        pub part: Option<usize>,
    }

    pub async fn whep_handler(
        State(_state): State<AppState>,
        Json(_req): Json<WhepOfferReq>,
    ) -> impl IntoResponse {
        (
            StatusCode::NOT_IMPLEMENTED,
            Json(serde_json::json!({ "error": "当前构建未启用 live 特性" })),
        )
    }

    pub async fn viewer_ws_handler(
        _headers: HeaderMap,
        OptionalClientIp(_client_ip): OptionalClientIp,
        _ws: WebSocketUpgrade,
        State(_state): State<AppState>,
        Query(_q): Query<ViewerWsQuery>,
    ) -> impl IntoResponse {
        (
            StatusCode::NOT_IMPLEMENTED,
            Json(serde_json::json!({ "error": "当前构建未启用 live 特性" })),
        )
    }

    pub async fn http_flv_handler(State(_state): State<AppState>) -> impl IntoResponse {
        (StatusCode::NOT_IMPLEMENTED, "当前构建未启用 live 特性")
    }

    pub async fn llhls_playlist_handler(
        State(_state): State<AppState>,
        Query(_params): Query<LlhlsPlaylistQuery>,
    ) -> impl IntoResponse {
        (StatusCode::NOT_IMPLEMENTED, "当前构建未启用 live 特性")
    }

    pub async fn llhls_asset_handler(
        State(_state): State<AppState>,
        Path(_name): Path<String>,
    ) -> impl IntoResponse {
        StatusCode::NOT_IMPLEMENTED
    }
}

#[cfg(not(feature = "live"))]
pub use disabled::*;
