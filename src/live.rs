//! # 实时直播广播模块
//!
//! 提供 [`LiveHub`] 状态管理与 `/ws/live` 观众 WebSocket 处理器，
//! 负责将控制端推送的直播流分片实时广播至所有在线观众并统计实时观看人数。

use crate::AppState;
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        State,
    },
    response::IntoResponse,
};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use tokio::sync::{broadcast, RwLock};

#[derive(Clone, Debug)]
pub struct LiveSession {
    pub title: String,
    pub stream_url: Option<String>,
}

#[derive(Clone)]
pub struct LiveHub {
    pub current: Arc<RwLock<Option<LiveSession>>>,
    /// 广播视频二进制分片给所有正在观看的访客
    pub chunk_tx: broadcast::Sender<Vec<u8>>,
    pub viewers: Arc<AtomicUsize>,
}

impl LiveHub {
    pub fn new() -> Self {
        let (chunk_tx, _) = broadcast::channel(64);
        Self {
            current: Arc::new(RwLock::new(None)),
            chunk_tx,
            viewers: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub async fn start(&self, title: String, stream_url: Option<String>) {
        *self.current.write().await = Some(LiveSession { title, stream_url });
    }

    pub async fn stop(&self) {
        *self.current.write().await = None;
    }

    pub fn push_chunk(&self, data: Vec<u8>) {
        // 忽略无观众时的 SendError
        let _ = self.chunk_tx.send(data);
    }

    pub fn viewer_count(&self) -> usize {
        self.viewers.load(Ordering::Relaxed)
    }
}

/// 访客观看直播流 WebSocket：/ws/live
pub async fn viewer_ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_viewer_socket(socket, state.live))
}

async fn handle_viewer_socket(mut socket: WebSocket, hub: LiveHub) {
    hub.viewers.fetch_add(1, Ordering::Relaxed);
    let mut rx = hub.chunk_tx.subscribe();

    loop {
        tokio::select! {
            res = rx.recv() => {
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
            msg = socket.recv() => {
                // 访客断开连接或关闭窗口
                if msg.is_none() || matches!(msg, Some(Ok(Message::Close(_))) | Some(Err(_))) {
                    break;
                }
            }
        }
    }

    hub.viewers.fetch_sub(1, Ordering::Relaxed);
}
