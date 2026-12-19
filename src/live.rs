//! # 实时直播广播模块
//!
//! 提供 [`LiveHub`] 状态管理与 `/ws/live` 观众 WebSocket 处理器，
//! 负责将控制端推送的直播流分片实时广播至所有在线观众、缓存 WebM 初始化头与最新关键帧分片
//! 以支持主页实时预览和观众中途秒开、统计实时观看人数，
//! 并在观众与 `sanctuary-deck` 博主端之间双向同步实时直播间评论。

use crate::AppState;
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Query, State,
    },
    response::IntoResponse,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, RwLock as StdRwLock,
    },
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::sync::{broadcast, RwLock};

/// WebM Cluster 元素魔数（`0x1F43B675`），用于划分初始化头与媒体分片边界。
const WEBM_CLUSTER_ID: [u8; 4] = [0x1F, 0x43, 0xB6, 0x75];
/// 单个 WebM 初始化头最大缓存字节数（512 KiB）。
const MAX_INIT_SEGMENT_BYTES: usize = 512 * 1024;
/// 最近一个 Cluster 的最大缓存字节数（2 MiB）。
const MAX_CLUSTER_CACHE_BYTES: usize = 2 * 1024 * 1024;

/// 当前进行中的直播会话元数据。
#[derive(Clone, Debug)]
pub struct LiveSession {
    pub title: String,
    pub stream_url: Option<String>,
    pub started_at: i64,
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

/// `/ws/live` 查询参数（支持 `?mode=preview` 轻量主页实时预览模式）。
#[derive(Deserialize, Default)]
pub struct ViewerWsQuery {
    #[serde(default)]
    pub mode: Option<String>,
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
    /// 缓存当前直播流的 WebM 初始化段（EBML + Segment + Info + Tracks），确保中途进入可立即解码。
    init_segment: Arc<StdRwLock<Vec<u8>>>,
    init_ready: Arc<AtomicBool>,
    /// 缓存最近一个 WebM Cluster，让主页实时预览与新观众免等下一关键帧即可出画面。
    latest_cluster: Arc<StdRwLock<Vec<u8>>>,
}

fn find_webm_cluster(buf: &[u8]) -> Option<usize> {
    buf.windows(WEBM_CLUSTER_ID.len())
        .position(|w| w == WEBM_CLUSTER_ID)
}

fn rfind_webm_cluster(buf: &[u8]) -> Option<usize> {
    buf.windows(WEBM_CLUSTER_ID.len())
        .rposition(|w| w == WEBM_CLUSTER_ID)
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
            init_segment: Arc::new(StdRwLock::new(Vec::new())),
            init_ready: Arc::new(AtomicBool::new(false)),
            latest_cluster: Arc::new(StdRwLock::new(Vec::new())),
        }
    }

    fn reset_media_cache(&self) {
        self.init_ready.store(false, Ordering::Release);
        if let Ok(mut g) = self.init_segment.write() {
            g.clear();
        }
        if let Ok(mut g) = self.latest_cluster.write() {
            g.clear();
        }
    }

    pub async fn start(&self, title: String, stream_url: Option<String>) {
        let started_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        self.reset_media_cache();
        *self.current.write().await = Some(LiveSession {
            title,
            stream_url,
            started_at,
        });
        self.recent_chat.write().await.clear();
    }

    pub async fn stop(&self) {
        *self.current.write().await = None;
        self.reset_media_cache();
    }

    pub fn push_chunk(&self, data: Vec<u8>) {
        if !data.is_empty() {
            self.cache_webm_chunk(&data);
        }
        // 忽略无观众时的 SendError
        let _ = self.chunk_tx.send(data);
    }

    fn cache_webm_chunk(&self, data: &[u8]) {
        if !self.init_ready.load(Ordering::Acquire) {
            if let Ok(mut init_buf) = self.init_segment.write() {
                if init_buf.len() + data.len() <= MAX_INIT_SEGMENT_BYTES {
                    init_buf.extend_from_slice(data);
                }
                if let Some(pos) = find_webm_cluster(&init_buf) {
                    if pos > 0 {
                        let first_cluster = init_buf.split_off(pos);
                        if let Ok(mut cluster_buf) = self.latest_cluster.write() {
                            cluster_buf.clear();
                            if first_cluster.len() <= MAX_CLUSTER_CACHE_BYTES {
                                cluster_buf.extend_from_slice(&first_cluster);
                            }
                        }
                        self.init_ready.store(true, Ordering::Release);
                    }
                }
            }
            return;
        }

        if let Ok(mut cluster_buf) = self.latest_cluster.write() {
            if let Some(pos) = rfind_webm_cluster(data) {
                cluster_buf.clear();
                let tail = &data[pos..];
                if tail.len() <= MAX_CLUSTER_CACHE_BYTES {
                    cluster_buf.extend_from_slice(tail);
                }
            } else if !cluster_buf.is_empty()
                && cluster_buf.len() + data.len() <= MAX_CLUSTER_CACHE_BYTES
            {
                cluster_buf.extend_from_slice(data);
            }
        }
    }

    /// 获取供新观众 / 首页实时预览立即解码的 WebM 初始化头与最近分片快照。
    pub fn bootstrap_media_chunks(&self) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
        if !self.init_ready.load(Ordering::Acquire) {
            return (None, None);
        }
        let init = self
            .init_segment
            .read()
            .ok()
            .filter(|v| !v.is_empty())
            .map(|v| v.clone());
        let cluster = self
            .latest_cluster
            .read()
            .ok()
            .filter(|v| !v.is_empty())
            .map(|v| v.clone());
        (init, cluster)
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

/// 访客观看直播流与实时评论 WebSocket：`/ws/live`（支持 `?mode=preview` 主页实时预览）
pub async fn viewer_ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    Query(q): Query<ViewerWsQuery>,
) -> impl IntoResponse {
    let is_preview = q.mode.as_deref() == Some("preview");
    ws.on_upgrade(move |socket| handle_viewer_socket(socket, state.live, is_preview))
}

async fn handle_viewer_socket(mut socket: WebSocket, hub: LiveHub, is_preview: bool) {
    if !is_preview {
        hub.viewers.fetch_add(1, Ordering::Relaxed);
    }
    let mut chunk_rx = hub.chunk_tx.subscribe();
    let mut chat_rx = hub.chat_tx.subscribe();

    // 1. 先发送 WebM 初始化段和最近一个 Cluster，让主页实时预览与中途进入观众立刻出画面
    let (init_seg, latest_cluster) = hub.bootstrap_media_chunks();
    if let Some(init_bytes) = init_seg {
        if socket.send(Message::Binary(init_bytes)).await.is_err() {
            if !is_preview {
                hub.viewers.fetch_sub(1, Ordering::Relaxed);
            }
            return;
        }
        if let Some(cluster_bytes) = latest_cluster {
            if socket.send(Message::Binary(cluster_bytes)).await.is_err() {
                if !is_preview {
                    hub.viewers.fetch_sub(1, Ordering::Relaxed);
                }
                return;
            }
        }
    }

    // 2. 完整直播间模式同步最近评论
    if !is_preview {
        for old in hub.recent_chats().await {
            if let Ok(text) = serde_json::to_string(&old) {
                if socket.send(Message::Text(text)).await.is_err() {
                    hub.viewers.fetch_sub(1, Ordering::Relaxed);
                    return;
                }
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
            res = chat_rx.recv(), if !is_preview => {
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
                    Some(Ok(Message::Text(raw))) if !is_preview => {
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

    if !is_preview {
        hub.viewers.fetch_sub(1, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_hub_caches_webm_init_segment_and_latest_cluster() {
        let hub = LiveHub::new();
        let mut first = vec![0x1A, 0x45, 0xDF, 0xA3, 0x01, 0x02];
        first.extend_from_slice(&WEBM_CLUSTER_ID);
        first.extend_from_slice(&[0xAA, 0xBB]);
        hub.push_chunk(first);

        let (init, cluster) = hub.bootstrap_media_chunks();
        assert_eq!(init.as_deref(), Some(&[0x1A, 0x45, 0xDF, 0xA3, 0x01, 0x02][..]));
        assert_eq!(cluster.as_deref(), Some(&[0x1F, 0x43, 0xB6, 0x75, 0xAA, 0xBB][..]));

        let mut second = vec![0x99];
        second.extend_from_slice(&WEBM_CLUSTER_ID);
        second.extend_from_slice(&[0xCC, 0xDD]);
        hub.push_chunk(second);

        let (_, cluster2) = hub.bootstrap_media_chunks();
        assert_eq!(cluster2.as_deref(), Some(&[0x1F, 0x43, 0xB6, 0x75, 0xCC, 0xDD][..]));
    }
}
