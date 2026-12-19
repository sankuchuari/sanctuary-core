//! # 实时直播广播模块
//!
//! 提供 [`LiveHub`] 状态管理与 `/ws/live` 观众 WebSocket 处理器，
//! 负责将控制端推送的直播流分片实时广播至所有在线观众、统计实时观看人数，
//! 并在观众与 `sanctuary-deck` 博主端之间双向同步实时直播间评论。

use crate::AppState;
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        State,
    },
    response::IntoResponse,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::sync::{broadcast, RwLock};

/// 当前进行中的直播会话元数据。
#[derive(Clone, Debug)]
pub struct LiveSession {
    pub title: String,
    pub stream_url: Option<String>,
}

/// 直播间实时评论消息。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LiveChatMessage {
    pub username: String,
    pub content: String,
    pub ts: i64,
}

#[derive(Deserialize)]
struct IncomingViewerChat {
    #[serde(default)]
    username: String,
    #[serde(default)]
    content: String,
}

/// 直播状态、媒体分片广播与实时评论中心。
#[derive(Clone)]
pub struct LiveHub {
    pub current: Arc<RwLock<Option<LiveSession>>>,
    /// 广播视频/音频二进制分片给所有正在观看的访客。
    pub chunk_tx: broadcast::Sender<Vec<u8>>,
    /// 广播直播间实时评论给在线观众与 `sanctuary-deck` 博主端。
    pub chat_tx: broadcast::Sender<LiveChatMessage>,
    /// 内存保留最近 100 条直播间评论。
    pub recent_chat: Arc<RwLock<VecDeque<LiveChatMessage>>>,
    pub viewers: Arc<AtomicUsize>,
}

impl LiveHub {
    pub fn new() -> Self {
        let (chunk_tx, _) = broadcast::channel(64);
        let (chat_tx, _) = broadcast::channel(128);
        Self {
            current: Arc::new(RwLock::new(None)),
            chunk_tx,
            chat_tx,
            recent_chat: Arc::new(RwLock::new(VecDeque::with_capacity(100))),
            viewers: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub async fn start(&self, title: String, stream_url: Option<String>) {
        *self.current.write().await = Some(LiveSession { title, stream_url });
        self.recent_chat.write().await.clear();
    }

    pub async fn stop(&self) {
        *self.current.write().await = None;
    }

    pub fn push_chunk(&self, data: Vec<u8>) {
        // 忽略无观众时的 SendError
        let _ = self.chunk_tx.send(data);
    }

    /// 推送一条直播间实时评论至所有观众和已连接的 `sanctuary-deck` 客户端。
    pub async fn push_chat(&self, username: String, content: String) -> Option<LiveChatMessage> {
        let clean_content = content.trim().chars().take(300).collect::<String>();
        if clean_content.is_empty() {
            return None;
        }
        let clean_user = {
            let u = username.trim().chars().take(40).collect::<String>();
            if u.is_empty() { "匿名观众".to_string() } else { u }
        };
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let msg = LiveChatMessage {
            username: clean_user,
            content: clean_content,
            ts,
        };
        {
            let mut q = self.recent_chat.write().await;
            if q.len() >= 100 {
                q.pop_front();
            }
            q.push_back(msg.clone());
        }
        let _ = self.chat_tx.send(msg.clone());
        Some(msg)
    }

    /// 获取最近缓存的直播间评论列表。
    pub async fn recent_chats(&self) -> Vec<LiveChatMessage> {
        self.recent_chat.read().await.iter().cloned().collect()
    }

    pub fn viewer_count(&self) -> usize {
        self.viewers.load(Ordering::Relaxed)
    }
}

/// 访客观看直播流与实时评论 WebSocket：`/ws/live`
pub async fn viewer_ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_viewer_socket(socket, state.live))
}

async fn handle_viewer_socket(mut socket: WebSocket, hub: LiveHub) {
    hub.viewers.fetch_add(1, Ordering::Relaxed);
    let mut chunk_rx = hub.chunk_tx.subscribe();
    let mut chat_rx = hub.chat_tx.subscribe();

    // 新进入观众先同步最近的直播间评论
    for old in hub.recent_chats().await {
        if let Ok(text) = serde_json::to_string(&old) {
            if socket.send(Message::Text(text)).await.is_err() {
                hub.viewers.fetch_sub(1, Ordering::Relaxed);
                return;
            }
        }
    }

    loop {
        tokio::select! {
            res = chunk_rx.recv() => {
                match res {
                    Ok(bytes) => {
                        if socket.send(Message::Binary(bytes)).await.is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            res = chat_rx.recv() => {
                match res {
                    Ok(chat) => {
                        if let Ok(text) = serde_json::to_string(&chat) {
                            if socket.send(Message::Text(text)).await.is_err() {
                                break;
                            }
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            msg = socket.recv() => {
                match msg {
                    Some(Ok(Message::Text(raw))) => {
                        if let Ok(inc) = serde_json::from_str::<IncomingViewerChat>(&raw) {
                            let _ = hub.push_chat(inc.username, inc.content).await;
                        }
                    }
                    None | Some(Ok(Message::Close(_))) | Some(Err(_)) => break,
                    _ => {}
                }
            }
        }
    }

    hub.viewers.fetch_sub(1, Ordering::Relaxed);
}
