//! 博主端 WebSocket 实时同步与控制通道。

use super::seo_static::generate_circular_favicon;
use crate::{
    AppState, config,
    config::{OWNER_SOURCE_DIR, load_zone_setting, save_zone_setting},
    content_db, logger,
    protocol::DeckPacket,
};
use axum::{
    extract::{
        State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    response::IntoResponse,
};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use std::time::Duration;
use tokio::fs;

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
        let _ = socket.send(Message::Text(json.into())).await;
    }
}

pub(crate) async fn deck_ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
) -> impl IntoResponse {
    ws.max_message_size(16 * 1024 * 1024)
        .max_frame_size(16 * 1024 * 1024)
        .on_upgrade(move |socket| handle_deck_socket(socket, state))
}

async fn handle_deck_socket(mut socket: WebSocket, state: AppState) {
    logger::tagged_info(
        "Deck",
        "sanctuary-deck 已连接，正在推送服务端全量基准数据...",
    );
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
                    if let Ok(raw) = serde_json::to_string(&pkt)
                        && socket.send(Message::Text(raw.into())).await.is_err() {
                            break;
                        }
                }
                continue;
            }
            quality_req = quality_rx.recv() => {
                if let Some((max_height, target_fps)) = quality_req {
                    let pkt = DeckPacket::SetLiveQuality { max_height, target_fps };
                    if let Ok(raw) = serde_json::to_string(&pkt)
                        && socket.send(Message::Text(raw.into())).await.is_err() {
                            break;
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
                    if let Ok(raw) = serde_json::to_string(&pkt)
                        && socket.send(Message::Text(raw.into())).await.is_err() {
                            break;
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
                if let Ok(raw) = serde_json::to_string(&pkt)
                    && socket.send(Message::Text(raw.into())).await.is_err() {
                        break;
                    }
                continue;
            }
        };
        match msg {
            Message::Text(text) => {
                if let Ok(packet) = serde_json::from_str::<DeckPacket>(&text) {
                    match packet {
                        DeckPacket::Ping => {
                            if let Ok(reply) = serde_json::to_string(&DeckPacket::Pong) {
                                let _ = socket.send(Message::Text(reply.into())).await;
                            }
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
                            setting.socials = socials
                                .into_iter()
                                .map(|mut s| {
                                    let resolved = config::resolve_social_name_from_url(&s.url);
                                    if !resolved.is_empty() {
                                        s.name = resolved;
                                    }
                                    s
                                })
                                .collect();
                            setting.intro_md = intro_md;
                            if let Some(style) = moment_card_style {
                                setting.moment_card_style = style;
                            }

                            if let Some(b64) = avatar_base64 {
                                let clean = b64.split(',').next_back().unwrap_or(&b64).trim();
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
                            if let Ok(raw) = serde_json::to_string(&resp) {
                                let _ = socket.send(Message::Text(raw.into())).await;
                            }
                            send_full_sync(&mut socket, &state).await;
                        }
                        DeckPacket::PublishMoment { text, images } => {
                            let resp = match content_db::create_moment(
                                &state.content_pool,
                                &text,
                                &images,
                            )
                            .await
                            {
                                Ok(id) => DeckPacket::ActionResult {
                                    ok: true,
                                    message: format!("说说 #{} 发布成功", id),
                                },
                                Err(e) => DeckPacket::ActionResult {
                                    ok: false,
                                    message: e,
                                },
                            };
                            if let Ok(raw) = serde_json::to_string(&resp) {
                                let _ = socket.send(Message::Text(raw.into())).await;
                            }
                            send_full_sync(&mut socket, &state).await;
                        }
                        DeckPacket::PublishDiary {
                            title: _,
                            markdown,
                            images: _,
                        } => {
                            let resp = match content_db::create_diary(
                                &state.content_pool,
                                &markdown,
                            )
                            .await
                            {
                                Ok(id) => DeckPacket::ActionResult {
                                    ok: true,
                                    message: format!("日志 #{} 发布成功", id),
                                },
                                Err(e) => DeckPacket::ActionResult {
                                    ok: false,
                                    message: e,
                                },
                            };
                            if let Ok(raw) = serde_json::to_string(&resp) {
                                let _ = socket.send(Message::Text(raw.into())).await;
                            }
                            send_full_sync(&mut socket, &state).await;
                        }
                        DeckPacket::PublishAlbum {
                            album_name,
                            description,
                            images,
                        } => {
                            let resp = match content_db::create_album(
                                &state.content_pool,
                                &album_name,
                                &description,
                                &images,
                            )
                            .await
                            {
                                Ok(id) => DeckPacket::ActionResult {
                                    ok: true,
                                    message: format!("相册 #{} 创建成功", id),
                                },
                                Err(e) => DeckPacket::ActionResult {
                                    ok: false,
                                    message: e,
                                },
                            };
                            if let Ok(raw) = serde_json::to_string(&resp) {
                                let _ = socket.send(Message::Text(raw.into())).await;
                            }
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
                                    title,
                                    share_screen,
                                    share_system_audio,
                                    share_mic,
                                    share_camera,
                                    source_width,
                                    source_height,
                                    source_fps,
                                    public_ipv4,
                                    public_ipv6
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
                                let _ = socket.send(Message::Text(raw.into())).await;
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
                                let _ = socket.send(Message::Text(raw.into())).await;
                            }
                        }
                        DeckPacket::LiveChat {
                            username, content, ..
                        } => {
                            let _ = state.live.push_chat(username, content).await;
                        }
                        _ => {}
                    }
                }
            }
            Message::Binary(chunk) => {
                state.live.push_chunk_async(chunk.to_vec()).await;
            }
            _ => {}
        }
    }
    state.live.clear_deck_whep_sender().await;
    state.live.stop().await;
    logger::tagged_info("Deck", "sanctuary-deck 已断开（已自动下播）");
}
