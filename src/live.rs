//! # 实时直播广播模块
//!
//! 提供 [`LiveHub`] 状态管理与 `/ws/live` 观众 WebSocket 处理器：
//! - 原生支持 **fMP4（ISO-BMFF：`ftyp+moov` 初始化头 + 精确长度解析的 `moof+mdat` 关键帧分片）**
//!   与 **WebM（`EBML` 初始化头 + 完整 `Cluster` 分片）** 双容器自动识别与重组；
//! - 缓存初始化头与最近若干个完整关键帧分片，确保主页实时预览（`/ws/live?mode=preview`）
//!   与中途进房观众都能无断层秒开解码；
//! - 统计实时观看人数，并在观众与 `sanctuary-deck` 博主端之间双向同步带唯一序号的实时评论。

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

/// WebM EBML 文件头魔数（`0x1A45DFA3`），用于识别 WebM 流及检测新流重置。
const WEBM_EBML_ID: [u8; 4] = [0x1A, 0x45, 0xDF, 0xA3];
/// WebM Cluster 元素魔数（`0x1F43B675`），用于划分初始化头与完整媒体 Cluster 边界。
const WEBM_CLUSTER_ID: [u8; 4] = [0x1F, 0x43, 0xB6, 0x75];
/// 单个初始化头最大缓存字节数（512 KiB）。
const MAX_INIT_SEGMENT_BYTES: usize = 512 * 1024;
/// 单个分片组装缓冲最大字节数（6 MiB，防止异常流耗尽内存）。
const MAX_PENDING_BYTES: usize = 6 * 1024 * 1024;
/// 最近完整分片缓存总字节上限（3 MiB）。
const MAX_CACHED_SEGMENTS_BYTES: usize = 3 * 1024 * 1024;
/// fMP4 按最近 1 个 GOP 缓存（每收到新的 IDR 关键帧自动清空旧分片，上限 16 个 80ms 分片）；WebM 最多保留 4 个 Cluster。
const MAX_CACHED_FMP4_COUNT: usize = 16;
const MAX_CACHED_WEBM_COUNT: usize = 4;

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
    /// 返回与当前音视频轨道匹配的浏览器 MSE `MediaSource` 默认 MIME 字符串（fMP4 H.264 + AAC）。
    pub fn mse_mime(&self) -> &'static str {
        match (self.has_video, self.has_audio) {
            (true, true) => "video/mp4; codecs=\"avc1.42C01F, mp4a.40.2\"",
            (true, false) => "video/mp4; codecs=\"avc1.42C01F\"",
            (false, true) => "audio/mp4; codecs=\"mp4a.40.2\"",
            (false, false) => "video/mp4; codecs=\"avc1.42C01F, mp4a.40.2\"",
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

/// 带单调递增序号的完整媒体分片（fMP4 `moof+mdat` 或 WebM `Cluster`）。
#[derive(Clone, Debug)]
pub struct SequencedCluster {
    pub seq: u64,
    pub data: Arc<Vec<u8>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum StreamContainer {
    #[default]
    Unknown,
    Fmp4,
    Webm,
}

#[derive(Default)]
struct StreamAssemblyState {
    container: StreamContainer,
    init_segment: Vec<u8>,
    init_ready: bool,
    pending: Vec<u8>,
    /// fMP4 暂存已读完的 `ftyp`（等待紧随其后的 `moov`）。
    fmp4_ftyp: Vec<u8>,
    /// fMP4 暂存已读完的 `moof`（等待紧随其后的 `mdat`）。
    fmp4_moof: Vec<u8>,
    recent_clusters: VecDeque<SequencedCluster>,
    recent_bytes: usize,
    next_seq: u64,
}

impl StreamAssemblyState {
    fn reset_keep_seq(&mut self) {
        self.container = StreamContainer::Unknown;
        self.init_segment.clear();
        self.init_ready = false;
        self.pending.clear();
        self.fmp4_ftyp.clear();
        self.fmp4_moof.clear();
        self.recent_clusters.clear();
        self.recent_bytes = 0;
    }

    fn push_complete_segment(
        &mut self,
        segment: Vec<u8>,
        max_count: usize,
        out: &mut Vec<SequencedCluster>,
    ) {
        if segment.is_empty() {
            return;
        }
        self.next_seq += 1;
        let item = SequencedCluster {
            seq: self.next_seq,
            data: Arc::new(segment),
        };
        self.recent_bytes += item.data.len();
        self.recent_clusters.push_back(item.clone());
        while self.recent_clusters.len() > max_count
            || (self.recent_bytes > MAX_CACHED_SEGMENTS_BYTES && self.recent_clusters.len() > 1)
        {
            if let Some(old) = self.recent_clusters.pop_front() {
                self.recent_bytes = self.recent_bytes.saturating_sub(old.data.len());
            }
        }
        out.push(item);
    }
}

/// 直播状态、完整媒体分片广播与实时评论中心。
#[derive(Clone)]
pub struct LiveHub {
    pub current: Arc<RwLock<Option<LiveSession>>>,
    /// 向所有在线观众广播完整的媒体分片（按序号去重，避免半截分片破坏 MSE 解码）。
    pub chunk_tx: broadcast::Sender<SequencedCluster>,
    /// 广播直播间实时评论给在线观众与 `sanctuary-deck` 博主端。
    pub chat_tx: broadcast::Sender<LiveChatMessage>,
    /// 内存保留最近 100 条直播间评论。
    pub recent_chat: Arc<RwLock<VecDeque<LiveChatMessage>>>,
    pub viewers: Arc<AtomicUsize>,
    next_chat_id: Arc<AtomicU64>,
    media: Arc<StdRwLock<StreamAssemblyState>>,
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

/// 读取 ISO-BMFF（MP4）盒子头部，返回 `(总字节数, 4字节类型)`；数据不足返回 `None`。
fn peek_mp4_box(buf: &[u8]) -> Option<(usize, [u8; 4])> {
    if buf.len() < 8 {
        return None;
    }
    let size32 = u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
    let btype = [buf[4], buf[5], buf[6], buf[7]];
    let total_size = if size32 == 1 {
        if buf.len() < 16 {
            return None;
        }
        u64::from_be_bytes([
            buf[8], buf[9], buf[10], buf[11], buf[12], buf[13], buf[14], buf[15],
        ]) as usize
    } else {
        size32
    };
    if total_size < 8 || total_size > MAX_PENDING_BYTES {
        return Some((0, btype));
    }
    if buf.len() < total_size {
        return None;
    }
    Some((total_size, btype))
}

/// 解析 fMP4 `moof` 盒子中视频轨道（`track_id == 1`）的首帧是否为 IDR 关键帧。
///
/// 返回 `Some(true)` 表示包含视频 IDR 关键帧，`Some(false)` 表示非关键帧，`None` 表示纯音频或无 `traf`。
fn mp4_moof_is_video_keyframe(moof: &[u8]) -> Option<bool> {
    let mut p = 8usize;
    while p + 8 <= moof.len() {
        let sz = u32::from_be_bytes([moof[p], moof[p + 1], moof[p + 2], moof[p + 3]]) as usize;
        if sz < 8 || p + sz > moof.len() {
            break;
        }
        if &moof[p + 4..p + 8] == b"traf" {
            let mut track_id: Option<u32> = None;
            let mut default_flags: u32 = 0;
            let mut first_sample_flags: Option<u32> = None;
            let mut o = p + 8;
            let end = p + sz;
            while o + 8 <= end {
                let csz = u32::from_be_bytes([moof[o], moof[o + 1], moof[o + 2], moof[o + 3]]) as usize;
                if csz < 8 || o + csz > end {
                    break;
                }
                let ctp = &moof[o + 4..o + 8];
                let b = &moof[o + 8..o + csz];
                if ctp == b"tfhd" && b.len() >= 8 {
                    let fl = ((b[1] as u32) << 16) | ((b[2] as u32) << 8) | (b[3] as u32);
                    track_id = Some(u32::from_be_bytes([b[4], b[5], b[6], b[7]]));
                    let mut k = 8usize;
                    if fl & 0x01 != 0 { k += 8; }
                    if fl & 0x02 != 0 { k += 4; }
                    if fl & 0x08 != 0 { k += 4; }
                    if fl & 0x10 != 0 { k += 4; }
                    if fl & 0x20 != 0 && k + 4 <= b.len() {
                        default_flags = u32::from_be_bytes([b[k], b[k + 1], b[k + 2], b[k + 3]]);
                    }
                } else if ctp == b"trun" && b.len() >= 8 {
                    let fl = ((b[1] as u32) << 16) | ((b[2] as u32) << 8) | (b[3] as u32);
                    let mut k = 8usize;
                    if fl & 0x01 != 0 { k += 4; }
                    if fl & 0x04 != 0 && k + 4 <= b.len() {
                        first_sample_flags = Some(u32::from_be_bytes([b[k], b[k + 1], b[k + 2], b[k + 3]]));
                    }
                }
                o += csz;
            }
            if track_id == Some(1) {
                let sf = first_sample_flags.unwrap_or(default_flags);
                // ISO-BMFF sample_is_non_sync_sample 位（0x0001_0000）为 0 即为同步关键帧
                return Some((sf & 0x0001_0000) == 0);
            }
        }
        p += sz;
    }
    None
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
            media: Arc::new(StdRwLock::new(StreamAssemblyState::default())),
        }
    }

    fn reset_media_cache(&self) {
        if let Ok(mut g) = self.media.write() {
            g.reset_keep_seq();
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

    /// 接收来自 `sanctuary-deck` 的原始 fMP4 或 WebM 字节流，按完整自包含分片切分后广播给在线观众。
    pub fn push_chunk(&self, data: Vec<u8>) {
        if data.is_empty() {
            return;
        }
        let mut ready_to_broadcast: Vec<SequencedCluster> = Vec::new();

        if let Ok(mut st) = self.media.write() {
            st.pending.extend_from_slice(&data);

            // 自动探测容器格式（支持 fMP4 与 WebM）
            if st.container == StreamContainer::Unknown && st.pending.len() >= 8 {
                if &st.pending[4..8] == b"ftyp" {
                    st.container = StreamContainer::Fmp4;
                } else if &st.pending[0..4] == WEBM_EBML_ID {
                    st.container = StreamContainer::Webm;
                } else if let Some(ftyp_pos) = find_magic(&st.pending, 0, b"ftyp") {
                    if ftyp_pos >= 4 {
                        st.pending.drain(..ftyp_pos - 4);
                        st.container = StreamContainer::Fmp4;
                    }
                } else if let Some(ebml_pos) = find_magic(&st.pending, 0, &WEBM_EBML_ID) {
                    st.pending.drain(..ebml_pos);
                    st.container = StreamContainer::Webm;
                } else if st.pending.len() > MAX_INIT_SEGMENT_BYTES {
                    st.pending.clear();
                }
            }

            match st.container {
                StreamContainer::Fmp4 => {
                    loop {
                        let Some((box_len, btype)) = peek_mp4_box(&st.pending) else {
                            break;
                        };
                        if box_len == 0 {
                            st.reset_keep_seq();
                            break;
                        }
                        let box_bytes: Vec<u8> = st.pending.drain(..box_len).collect();
                        match &btype {
                            b"ftyp" => {
                                st.init_segment.clear();
                                st.init_ready = false;
                                st.fmp4_moof.clear();
                                st.recent_clusters.clear();
                                st.recent_bytes = 0;
                                st.fmp4_ftyp = box_bytes;
                            }
                            b"moov" => {
                                if !st.fmp4_ftyp.is_empty()
                                    && st.fmp4_ftyp.len() + box_bytes.len() <= MAX_INIT_SEGMENT_BYTES
                                {
                                    let mut init = std::mem::take(&mut st.fmp4_ftyp);
                                    init.extend_from_slice(&box_bytes);
                                    st.init_segment = init;
                                    st.init_ready = true;
                                }
                            }
                            b"moof" => {
                                if st.init_ready {
                                    st.fmp4_moof = box_bytes;
                                }
                            }
                            b"mdat" => {
                                if st.init_ready && !st.fmp4_moof.is_empty() {
                                    let is_kf = mp4_moof_is_video_keyframe(&st.fmp4_moof) == Some(true);
                                    if is_kf {
                                        // 新的 IDR 关键帧到达，立即清空上一个 GOP 缓存，保证新观众永远从最新关键帧极低延迟起播
                                        st.recent_clusters.clear();
                                        st.recent_bytes = 0;
                                    }
                                    let mut seg = std::mem::take(&mut st.fmp4_moof);
                                    seg.extend_from_slice(&box_bytes);
                                    st.push_complete_segment(
                                        seg,
                                        MAX_CACHED_FMP4_COUNT,
                                        &mut ready_to_broadcast,
                                    );
                                }
                            }
                            _ => {}
                        }
                    }
                    if st.pending.len() > MAX_PENDING_BYTES {
                        st.pending.clear();
                    }
                }
                StreamContainer::Webm => {
                    if st.init_ready {
                        if let Some(ebml_pos) = find_magic(&st.pending, WEBM_CLUSTER_ID.len(), &WEBM_EBML_ID) {
                            let tail = st.pending.split_off(ebml_pos);
                            st.reset_keep_seq();
                            st.container = StreamContainer::Webm;
                            st.pending = tail;
                        }
                    }
                    if !st.init_ready {
                        if let Some(first_cluster) = find_webm_cluster(&st.pending, 0) {
                            if first_cluster > 0 && first_cluster <= MAX_INIT_SEGMENT_BYTES {
                                let rest = st.pending.split_off(first_cluster);
                                st.init_segment = std::mem::replace(&mut st.pending, rest);
                                st.init_ready = true;
                            } else if first_cluster == 0 {
                                st.pending.clear();
                            }
                        } else if st.pending.len() > MAX_INIT_SEGMENT_BYTES {
                            st.pending.clear();
                        }
                    }
                    if st.init_ready {
                        while let Some(next_pos) = find_webm_cluster(&st.pending, WEBM_CLUSTER_ID.len()) {
                            let tail = st.pending.split_off(next_pos);
                            let complete_cluster = std::mem::replace(&mut st.pending, tail);
                            st.push_complete_segment(
                                complete_cluster,
                                MAX_CACHED_WEBM_COUNT,
                                &mut ready_to_broadcast,
                            );
                        }
                        if st.pending.len() > MAX_PENDING_BYTES {
                            if let Some(last_pos) = st
                                .pending
                                .windows(WEBM_CLUSTER_ID.len())
                                .rposition(|w| w == WEBM_CLUSTER_ID)
                            {
                                st.pending = st.pending.split_off(last_pos);
                            } else {
                                st.pending.clear();
                            }
                        }
                    }
                }
                StreamContainer::Unknown => {}
            }
        }

        for item in ready_to_broadcast {
            let _ = self.chunk_tx.send(item);
        }
    }

    /// 原子快照当前初始化头、最近完整分片列表以及最后一条已发送序号。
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

    /// 获取供新观众 / 首页实时预览立即解码的初始化头与最近分片快照。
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

    // 1. 原子获取初始化头与完整关键帧分片快照，按序号严格去重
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

    fn make_mp4_box(btype: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let len = (8 + payload.len()) as u32;
        let mut out = Vec::with_capacity(len as usize);
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(btype);
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn live_hub_parses_fmp4_init_and_moof_mdat_segments() {
        let hub = LiveHub::new();
        let mut rx = hub.chunk_tx.subscribe();

        let ftyp = make_mp4_box(b"ftyp", b"iso5\x00\x00\x00\x01");
        let moov = make_mp4_box(b"moov", b"avc1mp4a");
        let moof = make_mp4_box(b"moof", b"frag1");
        let mdat = make_mp4_box(b"mdat", b"payload12345");

        let mut stream = Vec::new();
        stream.extend_from_slice(&ftyp);
        stream.extend_from_slice(&moov);
        stream.extend_from_slice(&moof);
        stream.extend_from_slice(&mdat);

        hub.push_chunk(stream[..11].to_vec());
        hub.push_chunk(stream[11..35].to_vec());
        hub.push_chunk(stream[35..].to_vec());

        let (init, seg) = hub.bootstrap_media_chunks();
        let mut expected_init = ftyp.clone();
        expected_init.extend_from_slice(&moov);
        let mut expected_seg = moof.clone();
        expected_seg.extend_from_slice(&mdat);

        assert_eq!(init.as_deref(), Some(expected_init.as_slice()));
        assert_eq!(seg.as_deref(), Some(expected_seg.as_slice()));
        let recv = rx.try_recv().expect("should broadcast fMP4 moof+mdat");
        assert_eq!(recv.seq, 1);
        assert_eq!(recv.data.as_slice(), expected_seg.as_slice());
    }

    #[test]
    fn live_hub_caches_webm_init_segment_and_latest_cluster() {
        let hub = LiveHub::new();
        let mut rx = hub.chunk_tx.subscribe();

        let mut p1 = vec![0x1A, 0x45, 0xDF, 0xA3, 0x01, 0x02];
        p1.extend_from_slice(&WEBM_CLUSTER_ID);
        p1.extend_from_slice(&[0xAA, 0xBB]);
        hub.push_chunk(p1);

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
