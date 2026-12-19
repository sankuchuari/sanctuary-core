//! # 实时直播广播模块
//!
//! 提供 [`LiveHub`] 状态管理与 `/ws/live` 观众 WebSocket 处理器：
//! - 将控制端推送的原始 WebM 字节流按 `Cluster`（`0x1F 0x43 0xB6 0x75`）边界重组为完整、自包含的分片；
//! - 缓存 WebM 初始化头（`EBML + Segment + Info + Tracks`）与最近若干个完整 `Cluster`，
//!   确保主页实时预览（`/ws/live?mode=preview`）与中途进房观众都能无断层秒开解码；
//! - 统计实时观看人数，并在观众与 `sanctuary-deck` 博主端之间双向同步实时直播间评论。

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
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc, RwLock as StdRwLock,
    },
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::sync::{broadcast, RwLock};

/// WebM EBML 文件头魔数（`0x1A45DFA3`），用于检测推流端重启后的新流边界。
const WEBM_EBML_ID: [u8; 4] = [0x1A, 0x45, 0xDF, 0xA3];
/// WebM Cluster 元素魔数（`0x1F43B675`），用于划分初始化头与完整媒体 Cluster 边界。
const WEBM_CLUSTER_ID: [u8; 4] = [0x1F, 0x43, 0xB6, 0x75];
/// 单个 WebM 初始化头最大缓存字节数（512 KiB）。
const MAX_INIT_SEGMENT_BYTES: usize = 512 * 1024;
/// 单个 Cluster 组装缓冲最大字节数（4 MiB，防止异常流耗尽内存）。
const MAX_PENDING_BYTES: usize = 4 * 1024 * 1024;
/// 最近完整 Cluster 缓存总字节上限（3 MiB，保证覆盖至少一个完整 GOP 关键帧）。
const MAX_CACHED_CLUSTERS_BYTES: usize = 3 * 1024 * 1024;
/// 最多保留的最近完整 Cluster 数量。
const MAX_CACHED_CLUSTERS_COUNT: usize = 8;

/// 当前进行中的直播会话元数据。
#[derive(Clone, Debug)]
pub struct LiveSession {
    pub title: String,
    pub stream_url: Option<String>,
    pub started_at: i64,
    pub has_video: bool,
    pub has_audio: bool,
}

impl LiveSession {
    /// 返回与当前音视频轨道匹配的浏览器 MSE `MediaSource` MIME 字符串。
    pub fn mse_mime(&self) -> &'static str {
        match (self.has_video, self.has_audio) {
            (true, true) => "video/webm; codecs=\"vp8, opus\"",
            (true, false) => "video/webm; codecs=\"vp8\"",
            (false, true) => "audio/webm; codecs=\"opus\"",
            (false, false) => "video/webm; codecs=\"vp8, opus\"",
        }
    }
}

/// 直播间实时评论消息。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LiveChatMessage {
    #[serde(default)]
    pub id: u64,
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

/// 带单调递增序号的完整 WebM Cluster 分片。
#[derive(Clone, Debug)]
pub struct SequencedCluster {
    pub seq: u64,
    pub data: Arc<Vec<u8>>,
}

#[derive(Default)]
struct WebmStreamState {
    init_segment: Vec<u8>,
    init_ready: bool,
    pending: Vec<u8>,
    recent_clusters: VecDeque<SequencedCluster>,
    recent_bytes: usize,
    next_seq: u64,
}

/// 直播状态、完整 WebM Cluster 广播与实时评论中心。
#[derive(Clone)]
pub struct LiveHub {
    pub current: Arc<RwLock<Option<LiveSession>>>,
    /// 向所有在线观众广播完整的 WebM Cluster（按序号去重，避免半截分片破坏 MSE 解码）。
    pub chunk_tx: broadcast::Sender<SequencedCluster>,
    /// 广播直播间实时评论给在线观众与 `sanctuary-deck` 博主端。
    pub chat_tx: broadcast::Sender<LiveChatMessage>,
    /// 内存保留最近 100 条直播间评论。
    pub recent_chat: Arc<RwLock<VecDeque<LiveChatMessage>>>,
    pub viewers: Arc<AtomicUsize>,
    next_chat_id: Arc<AtomicU64>,
    media: Arc<StdRwLock<WebmStreamState>>,
}

fn find_magic(buf: &[u8], from: usize, magic: &[u8; 4]) -> Option<usize> {
    if from + magic.len() > buf.len() {
        return None;
    }
    buf[from..]
        .windows(magic.len())
        .position(|w| w == magic)
        .map(|off| from + off)
}

fn find_webm_cluster(buf: &[u8], from: usize) -> Option<usize> {
    find_magic(buf, from, &WEBM_CLUSTER_ID)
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
            next_chat_id: Arc::new(AtomicU64::new(1)),
            media: Arc::new(StdRwLock::new(WebmStreamState::default())),
        }
    }

    fn reset_media_cache(&self) {
        if let Ok(mut g) = self.media.write() {
            *g = WebmStreamState::default();
        }
    }

    pub async fn start(&self, title: String, stream_url: Option<String>) {
        self.start_with_tracks(title, stream_url, true, true).await;
    }

    pub async fn start_with_tracks(
        &self,
        title: String,
        stream_url: Option<String>,
        has_video: bool,
        has_audio: bool,
    ) {
        let started_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        self.reset_media_cache();
        let mut cur = self.current.write().await;
        let was_active = cur.is_some();
        *cur = Some(LiveSession {
            title,
            stream_url,
            started_at,
            has_video,
            has_audio,
        });
        drop(cur);
        if !was_active {
            self.recent_chat.write().await.clear();
        }
    }

    pub async fn stop(&self) {
        *self.current.write().await = None;
        self.reset_media_cache();
    }

    /// 接收来自 `sanctuary-deck` 的原始 WebM 字节流，按完整 Cluster 切分后广播给在线观众。
    pub fn push_chunk(&self, data: Vec<u8>) {
        if data.is_empty() {
            return;
        }
        let mut ready_to_broadcast: Vec<SequencedCluster> = Vec::new();

        if let Ok(mut st) = self.media.write() {
            // 若推流端重载采集管线并发送了全新的 EBML 头，立即重置旧流缓存，避免新旧流拼接损坏
            if st.init_ready {
                if let Some(ebml_pos) = find_magic(&data, 0, &WEBM_EBML_ID) {
                    st.init_segment.clear();
                    st.init_ready = false;
                    st.pending.clear();
                    st.recent_clusters.clear();
                    st.recent_bytes = 0;
                    st.pending.extend_from_slice(&data[ebml_pos..]);
                } else {
                    st.pending.extend_from_slice(&data);
                }
            } else {
                st.pending.extend_from_slice(&data);
            }

            // 1. 尚未提取到 WebM 初始化头：找到第一个 Cluster 魔数，其之前即为完整 Init Segment
            if !st.init_ready {
                if let Some(first_cluster) = find_webm_cluster(&st.pending, 0) {
                    if first_cluster > 0 && first_cluster <= MAX_INIT_SEGMENT_BYTES {
                        let rest = st.pending.split_off(first_cluster);
                        st.init_segment = std::mem::replace(&mut st.pending, rest);
                        st.init_ready = true;
                    } else if first_cluster == 0 {
                        // 异常情况：未见 EBML 头直接遇到 Cluster，丢弃等待重连
                        st.pending.clear();
                    }
                } else if st.pending.len() > MAX_INIT_SEGMENT_BYTES {
                    st.pending.clear();
                }
            }

            // 2. 初始化头已就绪：不断切出完整的 Cluster（从当前 0 处的 Cluster 魔数到下一个 Cluster 魔数之前）
            if st.init_ready {
                while let Some(next_pos) = find_webm_cluster(&st.pending, WEBM_CLUSTER_ID.len()) {
                    let tail = st.pending.split_off(next_pos);
                    let complete_cluster = std::mem::replace(&mut st.pending, tail);
                    if !complete_cluster.is_empty() {
                        st.next_seq += 1;
                        let item = SequencedCluster {
                            seq: st.next_seq,
                            data: Arc::new(complete_cluster),
                        };
                        st.recent_bytes += item.data.len();
                        st.recent_clusters.push_back(item.clone());
                        while st.recent_clusters.len() > MAX_CACHED_CLUSTERS_COUNT
                            || (st.recent_bytes > MAX_CACHED_CLUSTERS_BYTES
                                && st.recent_clusters.len() > 1)
                        {
                            if let Some(old) = st.recent_clusters.pop_front() {
                                st.recent_bytes = st.recent_bytes.saturating_sub(old.data.len());
                            }
                        }
                        ready_to_broadcast.push(item);
                    }
                }
                if st.pending.len() > MAX_PENDING_BYTES {
                    // 保护：异常超大未闭合分片，裁剪到最后一个 Cluster 起点
                    if let Some(last_pos) = st
                        .pending
                        .windows(WEBM_CLUSTER_ID.len())
                        .rposition(|w| w == WEBM_CLUSTER_ID)
                    {
                        let tail = st.pending.split_off(last_pos);
                        st.pending = tail;
                    } else {
                        st.pending.clear();
                    }
                }
            }
        }

        for item in ready_to_broadcast {
            let _ = self.chunk_tx.send(item);
        }
    }

    /// 原子快照当前 WebM 初始化头、最近完整 Cluster 列表以及最后一条已发送序号。
    pub fn bootstrap_snapshot(&self) -> (Option<Vec<u8>>, Vec<SequencedCluster>, u64) {
        let Ok(st) = self.media.read() else {
            return (None, Vec::new(), 0);
        };
        if !st.init_ready || st.init_segment.is_empty() {
            return (None, Vec::new(), 0);
        }
        let init = Some(st.init_segment.clone());
        let clusters: Vec<SequencedCluster> = st.recent_clusters.iter().cloned().collect();
        let last_seq = clusters.last().map(|c| c.seq).unwrap_or(0);
        (init, clusters, last_seq)
    }

    /// 获取供新观众 / 首页实时预览立即解码的 WebM 初始化头与最近分片快照（兼容测试与调用方）。
    pub fn bootstrap_media_chunks(&self) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
        let (init, clusters, _) = self.bootstrap_snapshot();
        let latest = clusters.last().map(|c| (*c.data).clone());
        (init, latest)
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
        let id = self.next_chat_id.fetch_add(1, Ordering::Relaxed);
        let msg = LiveChatMessage {
            id,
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

    // 1. 原子获取初始化头与完整 Cluster 历史快照，按序号严格去重避免 EBML 损坏
    let (init_seg, cached_clusters, mut last_sent_seq) = hub.bootstrap_snapshot();
    let mut sent_init = false;
    if let Some(init_bytes) = init_seg {
        if socket.send(Message::Binary(init_bytes)).await.is_err() {
            if !is_preview {
                hub.viewers.fetch_sub(1, Ordering::Relaxed);
            }
            return;
        }
        sent_init = true;
        for c in cached_clusters {
            if socket.send(Message::Binary((*c.data).clone())).await.is_err() {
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
                    Ok(cluster) => {
                        if !sent_init {
                            let (init_opt, _, _) = hub.bootstrap_snapshot();
                            if let Some(init_bytes) = init_opt {
                                if socket.send(Message::Binary(init_bytes)).await.is_err() {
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
                        if socket.send(Message::Binary((*cluster.data).clone())).await.is_err() {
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
        let mut rx = hub.chunk_tx.subscribe();

        // 模拟分片 1：EBML 初始化头 + Cluster 1 前半段
        let mut p1 = vec![0x1A, 0x45, 0xDF, 0xA3, 0x01, 0x02];
        p1.extend_from_slice(&WEBM_CLUSTER_ID);
        p1.extend_from_slice(&[0xAA, 0xBB]);
        hub.push_chunk(p1);

        // 模拟分片 2：Cluster 1 后半段 + Cluster 2 开头（触发 Cluster 1 完整产出）
        let mut p2 = vec![0xCC];
        p2.extend_from_slice(&WEBM_CLUSTER_ID);
        p2.extend_from_slice(&[0xDD, 0xEE]);
        hub.push_chunk(p2);

        let (init, cluster) = hub.bootstrap_media_chunks();
        assert_eq!(init.as_deref(), Some(&[0x1A, 0x45, 0xDF, 0xA3, 0x01, 0x02][..]));
        assert_eq!(
            cluster.as_deref(),
            Some(&[0x1F, 0x43, 0xB6, 0x75, 0xAA, 0xBB, 0xCC][..])
        );

        let received = rx.try_recv().expect("should broadcast complete cluster 1");
        assert_eq!(received.seq, 1);
        assert_eq!(
            received.data.as_slice(),
            &[0x1F, 0x43, 0xB6, 0x75, 0xAA, 0xBB, 0xCC]
        );
    }
}
