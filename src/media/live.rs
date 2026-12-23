//! # 实时直播广播模块
//!
//! 提供 [`LiveHub`] 状态管理、内置纯 Rust **WebRTC WHEP 超低延迟分发**（`/api/live/whep`）
//! 以及 `/ws/live` 观众 WebSocket 处理器：
//! - **WebRTC 超低延迟主通道（局域网 < 150ms）**：接收 `sanctuary-deck` 通过 `/ws/deck`
//!   推送的 `SRTP` 帧（H.264 Baseline + 20ms 低延迟 Opus 原始 RTP 包），零重封装直接写入
//!   [`TrackLocalStaticRTP`] 向所有在线观众扇出；
//! - **MSE 自动兜底通道**：完整保留 fMP4（`ftyp+moov` + `moof+mdat`）与 WebM（`EBML` + `Cluster`）
//!   重组与关键帧缓存，供不支持 WebRTC 或 UDP 受限的环境无缝回退；
//! - 统计实时观看人数，并在观众与 `sanctuary-deck` 博主端之间双向同步带唯一序号的实时评论。

use crate::AppState;
use axum::{
    Json,
    body::Body,
    extract::{
        ConnectInfo, FromRequestParts, Path, Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode, header, request::Parts},
    response::IntoResponse,
};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, VecDeque},
    net::{IpAddr, SocketAddr, UdpSocket},
    process::Stdio,
    sync::{
        Arc, RwLock as StdRwLock,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    sync::{Mutex as TokioMutex, Notify, RwLock, broadcast, mpsc, oneshot, watch},
};
use tokio_stream::wrappers::ReceiverStream;
use webrtc::{
    api::{
        APIBuilder,
        interceptor_registry::register_default_interceptors,
        media_engine::{MIME_TYPE_H264, MIME_TYPE_OPUS, MediaEngine},
        setting_engine::SettingEngine,
    },
    dtls_transport::dtls_transport_state::RTCDtlsTransportState,
    ice::{mdns::MulticastDnsMode, network_type::NetworkType},
    ice_transport::ice_connection_state::RTCIceConnectionState,
    interceptor::registry::Registry,
    peer_connection::{
        RTCPeerConnection,
        configuration::RTCConfiguration,
        peer_connection_state::RTCPeerConnectionState,
        sdp::session_description::RTCSessionDescription,
    },
    rtp::packet::Packet as RtpPacket,
    rtp_transceiver::{
        RTCPFeedback,
        rtp_codec::{RTCRtpCodecCapability, RTCRtpCodecParameters, RTPCodecType},
    },
    track::track_local::{
        TrackLocal, TrackLocalWriter, track_local_static_rtp::TrackLocalStaticRTP,
    },
    util::Unmarshal,
};

/// `sanctuary-deck` 推送至 `/ws/deck` 的原始 RTP 帧前缀魔数：`b"SRTP"` + `track_kind(1=video, 2=audio)` + RTP 包体。
pub const SRTP_FRAME_MAGIC: &[u8; 4] = b"SRTP";
/// RTP 轨道类型：视频（H.264）。
pub const SRTP_KIND_VIDEO: u8 = 1;
/// RTP 轨道类型：音频（Opus）。
pub const SRTP_KIND_AUDIO: u8 = 2;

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
    /// 推流来源标识：`"deck"` / `"obs_rtmp"` / `"obs_srt"`。
    pub ingest_source: String,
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

/// 校验并规范化弹幕自定义十六进制颜色（仅允许 `#RGB` 或 `#RRGGBB`）。
pub fn sanitize_chat_color(raw: Option<&str>) -> Option<String> {
    let s = raw?.trim();
    let hex = s.strip_prefix('#')?;
    if (hex.len() == 3 || hex.len() == 6) && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(format!("#{}", hex.to_ascii_lowercase()))
    } else {
        None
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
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
    /// 可选路由模式：`deck_direct`（网页直连输出端）、`server_direct`（网页直连服务端）、`server_frp`（内网穿透兜底）、`auto`。
    #[serde(default)]
    pub route: Option<String>,
}

/// 输出端与服务端的公网 IPv4 / IPv6 探测及直连能力快照（供 `/api/live/status` 下发给浏览器智能选路）。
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
    /// 源站 HTTP/WebSocket 兜底共享端口（默认 `30087`，未配置 frp 参数时自动通过该端口 `/ws/live` 共享 fMP4 直播流）。
    pub origin_relay_port: u16,
    /// 源站兜底转封装通道是否已就绪或正在运行。
    pub origin_relay_ready: bool,
    /// 源站兜底转封装实时状态摘要（便于前端展示具体状态或报错原因）。
    pub origin_relay_status: String,
}

/// 纯 Rust RFC 6184 H.264 RTP 解包器：将单 NAL、STAP-A 与 FU-A 分片重组为标准 Annex-B（`00 00 00 01`）裸流，
/// 用于在本地 UDP/SDP 不可达或挂起时，通过零 UDP 管道（`pipe:0`）直喂 `ffmpeg` 封装 fMP4。
#[derive(Default)]
pub struct H264RtpDepayloader {
    fu_buf: Vec<u8>,
    fu_active: bool,
    last_fu_seq: Option<u16>,
}

impl H264RtpDepayloader {
    pub fn reset(&mut self) {
        self.fu_buf.clear();
        self.fu_active = false;
        self.last_fu_seq = None;
    }

    /// 输入单个原始 RTP 包，输出 0 或多个完整的 Annex-B NAL 单元字节。
    pub fn push_rtp(&mut self, rtp: &[u8]) -> Vec<u8> {
        const MAX_FU_NAL_BYTES: usize = 2 * 1024 * 1024;
        if rtp.len() < 12 || ((rtp[0] >> 6) & 0x03) != 2 {
            return Vec::new();
        }
        let padding = (rtp[0] & 0x20) != 0;
        let extension = (rtp[0] & 0x10) != 0;
        let cc = (rtp[0] & 0x0F) as usize;
        let seq = u16::from_be_bytes([rtp[2], rtp[3]]);
        let mut offset = 12 + cc * 4;
        if extension {
            if offset + 4 > rtp.len() {
                return Vec::new();
            }
            let ext_words = u16::from_be_bytes([rtp[offset + 2], rtp[offset + 3]]) as usize;
            offset += 4 + ext_words * 4;
        }
        let end = if padding {
            let pad = *rtp.last().unwrap_or(&0) as usize;
            rtp.len().saturating_sub(pad)
        } else {
            rtp.len()
        };
        if offset >= end {
            return Vec::new();
        }
        let payload = &rtp[offset..end];
        let nal_type = payload[0] & 0x1F;
        let mut out = Vec::new();
        match nal_type {
            1..=23 => {
                self.reset();
                out.reserve(4 + payload.len());
                out.extend_from_slice(&[0, 0, 0, 1]);
                out.extend_from_slice(payload);
            }
            24 => {
                // STAP-A 聚合包
                self.reset();
                let mut pos = 1usize;
                while pos + 2 <= payload.len() {
                    let sz = u16::from_be_bytes([payload[pos], payload[pos + 1]]) as usize;
                    pos += 2;
                    if sz == 0 || pos + sz > payload.len() {
                        break;
                    }
                    out.extend_from_slice(&[0, 0, 0, 1]);
                    out.extend_from_slice(&payload[pos..pos + sz]);
                    pos += sz;
                }
            }
            28 => {
                // FU-A 分片包
                if payload.len() < 2 {
                    return Vec::new();
                }
                let fu_indicator = payload[0];
                let fu_header = payload[1];
                let start_bit = (fu_header & 0x80) != 0;
                let end_bit = (fu_header & 0x40) != 0;
                let orig_nal = (fu_indicator & 0xE0) | (fu_header & 0x1F);
                let frag = &payload[2..];
                if start_bit {
                    self.fu_buf.clear();
                    self.fu_buf.extend_from_slice(&[0, 0, 0, 1, orig_nal]);
                    self.fu_buf.extend_from_slice(frag);
                    self.fu_active = true;
                    self.last_fu_seq = Some(seq);
                    if end_bit {
                        self.fu_active = false;
                        out = std::mem::take(&mut self.fu_buf);
                    }
                } else if self.fu_active {
                    let seq_ok = self.last_fu_seq.map(|s| s.wrapping_add(1)) == Some(seq);
                    if seq_ok && self.fu_buf.len() + frag.len() <= MAX_FU_NAL_BYTES {
                        self.fu_buf.extend_from_slice(frag);
                        self.last_fu_seq = Some(seq);
                        if end_bit {
                            self.fu_active = false;
                            out = std::mem::take(&mut self.fu_buf);
                        }
                    } else {
                        self.reset();
                    }
                }
            }
            _ => {}
        }
        out
    }
}

/// 源站穿透兜底直喂通道状态：优先经本机回环 UDP 喂给 `ffmpeg`（音视频全轨道），
/// 若 4 秒内未出首帧则自动切换为零 UDP 裸 H.264 管道（`pipe:0`）兜底。
#[derive(Default)]
struct OriginRelayFeeder {
    sender: Option<UdpSocket>,
    video_target: Option<SocketAddr>,
    audio_target: Option<SocketAddr>,
    fwd_video_pkts: AtomicU64,
    fwd_audio_pkts: AtomicU64,
    pipe_tx: Option<mpsc::Sender<Vec<u8>>>,
    pipe_bytes: AtomicU64,
    h264_depay: H264RtpDepayloader,
    sps: Option<Vec<u8>>,
    pps: Option<Vec<u8>>,
    video_pt: Option<u8>,
    audio_pt: Option<u8>,
    status: String,
}

impl OriginRelayFeeder {
    fn reset(&mut self) {
        self.video_target = None;
        self.audio_target = None;
        self.fwd_video_pkts.store(0, Ordering::Relaxed);
        self.fwd_audio_pkts.store(0, Ordering::Relaxed);
        self.pipe_tx = None;
        self.pipe_bytes.store(0, Ordering::Relaxed);
        self.h264_depay.reset();
        self.sps = None;
        self.pps = None;
        self.video_pt = None;
        self.audio_pt = None;
        self.status = "未启动".to_string();
    }
}

#[derive(Clone, Debug)]
struct LiveNetworkState {
    server_net: crate::net_probe::PublicNetInfo,
    deck_ipv4: Option<String>,
    deck_ipv6: Option<String>,
    deck_direct_port: u16,
    deck_direct_ready: bool,
}

impl Default for LiveNetworkState {
    fn default() -> Self {
        Self {
            server_net: crate::net_probe::PublicNetInfo::default(),
            deck_ipv4: None,
            deck_ipv6: None,
            deck_direct_port: 8190,
            deck_direct_ready: false,
        }
    }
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

/// 标准 13 字节 FLV 文件头（含音频+视频标志位，PreviousTagSize0 = 0）。
pub const FLV_HEADER_BYTES: [u8; 13] = [
    b'F', b'L', b'V', 0x01, 0x05, 0x00, 0x00, 0x00, 0x09, 0x00, 0x00, 0x00, 0x00,
];

const MAX_FLV_GOP_TAGS: usize = 360;
const MAX_FLV_GOP_BYTES: usize = 4 * 1024 * 1024;
const MAX_LLHLS_SEGMENTS: usize = 6;

/// 带单调递增序号的完整 FLV Tag（含 11 字节 Tag Header + Body + 4 字节 PreviousTagSize）。
#[derive(Clone, Debug)]
pub struct SequencedFlvTag {
    pub seq: u64,
    pub data: Arc<Vec<u8>>,
}

/// HTTP-FLV 内存组装与 GOP 缓存状态。
#[derive(Default)]
struct FlvAssemblyState {
    script_tag: Option<Vec<u8>>,
    video_seq_header: Option<Vec<u8>>,
    audio_seq_header: Option<Vec<u8>>,
    gop_tags: VecDeque<SequencedFlvTag>,
    gop_bytes: usize,
    next_seq: u64,
}

impl FlvAssemblyState {
    fn reset_keep_seq(&mut self) {
        self.script_tag = None;
        self.video_seq_header = None;
        self.audio_seq_header = None;
        self.gop_tags.clear();
        self.gop_bytes = 0;
    }

    fn push_tag(&mut self, tag_type: u8, encoded_tag: Vec<u8>, payload: &[u8]) -> Option<SequencedFlvTag> {
        if encoded_tag.len() < 15 {
            return None;
        }
        match tag_type {
            18 => {
                self.script_tag = Some(encoded_tag.clone());
            }
            9 if payload.len() >= 2 => {
                let frame_type = (payload[0] >> 4) & 0x0F;
                let codec_id = payload[0] & 0x0F;
                let avc_packet_type = payload[1];
                if codec_id == 7 && avc_packet_type == 0 {
                    self.video_seq_header = Some(encoded_tag.clone());
                } else if frame_type == 1 && (codec_id != 7 || avc_packet_type == 1) {
                    // 收到新的关键帧时清空旧 GOP 缓存，确保新观众首屏秒开
                    self.gop_tags.clear();
                    self.gop_bytes = 0;
                }
            }
            8 if payload.len() >= 2 => {
                let sound_format = (payload[0] >> 4) & 0x0F;
                let aac_packet_type = payload[1];
                if sound_format == 10 && aac_packet_type == 0 {
                    self.audio_seq_header = Some(encoded_tag.clone());
                }
            }
            _ => {}
        }

        self.next_seq += 1;
        let item = SequencedFlvTag {
            seq: self.next_seq,
            data: Arc::new(encoded_tag),
        };
        // 序列头与脚本标签由 bootstrap 前置发送，媒体帧写入 GOP 缓冲
        let is_seq_header = match tag_type {
            18 => true,
            9 => payload.len() >= 2 && (payload[0] & 0x0F) == 7 && payload[1] == 0,
            8 => payload.len() >= 2 && ((payload[0] >> 4) & 0x0F) == 10 && payload[1] == 0,
            _ => false,
        };
        if !is_seq_header {
            self.gop_bytes += item.data.len();
            self.gop_tags.push_back(item.clone());
            while self.gop_tags.len() > MAX_FLV_GOP_TAGS
                || (self.gop_bytes > MAX_FLV_GOP_BYTES && self.gop_tags.len() > 1)
            {
                if let Some(old) = self.gop_tags.pop_front() {
                    self.gop_bytes = self.gop_bytes.saturating_sub(old.data.len());
                }
            }
        }
        Some(item)
    }

    fn bootstrap_snapshot(&self) -> (Vec<u8>, Vec<SequencedFlvTag>, u64) {
        let mut prefix = Vec::with_capacity(256);
        prefix.extend_from_slice(&FLV_HEADER_BYTES);
        if let Some(ref s) = self.script_tag {
            prefix.extend_from_slice(s);
        }
        if let Some(ref v) = self.video_seq_header {
            prefix.extend_from_slice(v);
        }
        if let Some(ref a) = self.audio_seq_header {
            prefix.extend_from_slice(a);
        }
        let tags: Vec<SequencedFlvTag> = self.gop_tags.iter().cloned().collect();
        let last_seq = tags.last().map(|t| t.seq).unwrap_or(self.next_seq);
        (prefix, tags, last_seq)
    }
}

/// LL-HLS Partial Segment（对应单个 fMP4 `moof+mdat` 分片）。
#[derive(Clone)]
struct LlhlsPart {
    seq: u64,
    duration: f64,
    independent: bool,
    data: Arc<Vec<u8>>,
}

/// LL-HLS Media Segment（聚合多个连续 Partial Segments）。
#[derive(Clone)]
struct LlhlsSegment {
    msn: u64,
    parts: Vec<LlhlsPart>,
    duration: f64,
    complete: bool,
    /// 段封口后的拼接字节（供 `seg_<msn>.m4s` 直接返回）。
    full_data: Option<Arc<Vec<u8>>>,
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
    /// 纯内存 LL-HLS 滑动窗口（保留最近 6 个分片，供 iOS/Safari 原生低延迟播放）。
    llhls_segments: VecDeque<LlhlsSegment>,
    llhls_next_msn: u64,
    llhls_next_part_seq: u64,
    llhls_last_part_time: Option<Instant>,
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
        self.llhls_segments.clear();
        self.llhls_last_part_time = None;
    }

    fn push_complete_segment(
        &mut self,
        segment: Vec<u8>,
        max_count: usize,
        out: &mut Vec<SequencedCluster>,
    ) -> Option<SequencedCluster> {
        if segment.is_empty() {
            return None;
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
        out.push(item.clone());
        Some(item)
    }

    fn push_fmp4_llhls_part(&mut self, data: Arc<Vec<u8>>, is_kf: bool) {
        let now = Instant::now();
        let dur = match self.llhls_last_part_time {
            Some(prev) => now.duration_since(prev).as_secs_f64().clamp(0.05, 0.40),
            None => 0.10,
        };
        self.llhls_last_part_time = Some(now);

        let should_roll = match self.llhls_segments.back() {
            None => true,
            Some(seg) => (is_kf && seg.duration >= 0.80) || seg.duration >= 2.00,
        };
        if should_roll {
            if let Some(prev) = self.llhls_segments.back_mut() {
                if !prev.complete {
                    prev.complete = true;
                    let total_len: usize = prev.parts.iter().map(|p| p.data.len()).sum();
                    let mut buf = Vec::with_capacity(total_len);
                    for p in &prev.parts {
                        buf.extend_from_slice(&p.data);
                    }
                    prev.full_data = Some(Arc::new(buf));
                }
            }
            let msn = self.llhls_next_msn;
            self.llhls_next_msn += 1;
            self.llhls_segments.push_back(LlhlsSegment {
                msn,
                parts: Vec::new(),
                duration: 0.0,
                complete: false,
                full_data: None,
            });
            while self.llhls_segments.len() > MAX_LLHLS_SEGMENTS {
                self.llhls_segments.pop_front();
            }
        }

        let part_seq = self.llhls_next_part_seq;
        self.llhls_next_part_seq += 1;
        if let Some(cur) = self.llhls_segments.back_mut() {
            cur.parts.push(LlhlsPart {
                seq: part_seq,
                duration: dur,
                independent: is_kf,
                data,
            });
            cur.duration += dur;
        }
    }

    fn llhls_latest_cursor(&self) -> (u64, usize) {
        match self.llhls_segments.back() {
            Some(seg) => (seg.msn, seg.parts.len()),
            None => (0, 0),
        }
    }

    fn render_llhls_playlist(&self) -> Option<String> {
        if !self.init_ready || self.init_segment.is_empty() || self.llhls_segments.is_empty() {
            return None;
        }
        let media_seq = self.llhls_segments.front().map(|s| s.msn).unwrap_or(0);
        let mut max_seg_dur = 2.0_f64;
        let mut max_part_dur = 0.20_f64;
        for seg in &self.llhls_segments {
            if seg.duration > max_seg_dur {
                max_seg_dur = seg.duration;
            }
            for p in &seg.parts {
                if p.duration > max_part_dur {
                    max_part_dur = p.duration;
                }
            }
        }
        let target_dur = max_seg_dur.ceil().max(2.0) as u64;
        let part_target = max_part_dur.clamp(0.10, 0.50);
        let part_hold_back = (part_target * 2.5).max(0.35);

        let mut out = String::with_capacity(2048);
        out.push_str("#EXTM3U\n");
        out.push_str("#EXT-X-VERSION:9\n");
        out.push_str("#EXT-X-INDEPENDENT-SEGMENTS\n");
        out.push_str(&format!("#EXT-X-TARGETDURATION:{}\n", target_dur));
        out.push_str(&format!("#EXT-X-MEDIA-SEQUENCE:{}\n", media_seq));
        out.push_str(&format!(
            "#EXT-X-SERVER-CONTROL:CAN-BLOCK-RELOAD=YES,PART-HOLD-BACK={:.3}\n",
            part_hold_back
        ));
        out.push_str(&format!("#EXT-X-PART-INF:PART-TARGET={:.3}\n", part_target));
        out.push_str("#EXT-X-MAP:URI=\"/api/live/hls/init.mp4\"\n");

        let seg_count = self.llhls_segments.len();
        for (idx, seg) in self.llhls_segments.iter().enumerate() {
            let show_parts = idx + 3 >= seg_count;
            if show_parts {
                for p in &seg.parts {
                    let ind = if p.independent { ",INDEPENDENT=YES" } else { "" };
                    out.push_str(&format!(
                        "#EXT-X-PART:DURATION={:.3},URI=\"/api/live/hls/part_{}.m4s\"{}\n",
                        p.duration, p.seq, ind
                    ));
                }
            }
            if seg.complete {
                out.push_str(&format!("#EXTINF:{:.3},\n", seg.duration.max(0.1)));
                out.push_str(&format!("/api/live/hls/seg_{}.m4s\n", seg.msn));
            }
        }
        out.push_str(&format!(
            "#EXT-X-PRELOAD-HINT:TYPE=PART,URI=\"/api/live/hls/part_{}.m4s\"\n",
            self.llhls_next_part_seq
        ));
        Some(out)
    }

    fn llhls_get_asset(&self, name: &str) -> Option<(Vec<u8>, &'static str)> {
        if name == "init.mp4" {
            if self.init_ready && !self.init_segment.is_empty() {
                return Some((self.init_segment.clone(), "video/mp4"));
            }
            return None;
        }
        if let Some(msn_str) = name.strip_prefix("seg_").and_then(|s| s.strip_suffix(".m4s")) {
            let msn = msn_str.parse::<u64>().ok()?;
            let seg = self.llhls_segments.iter().find(|s| s.msn == msn)?;
            if let Some(ref full) = seg.full_data {
                return Some(((**full).clone(), "video/iso.segment"));
            }
            let total_len: usize = seg.parts.iter().map(|p| p.data.len()).sum();
            let mut buf = Vec::with_capacity(total_len);
            for p in &seg.parts {
                buf.extend_from_slice(&p.data);
            }
            return Some((buf, "video/iso.segment"));
        }
        if let Some(seq_str) = name.strip_prefix("part_").and_then(|s| s.strip_suffix(".m4s")) {
            let seq = seq_str.parse::<u64>().ok()?;
            for seg in self.llhls_segments.iter().rev() {
                if let Some(p) = seg.parts.iter().find(|p| p.seq == seq) {
                    return Some(((*p.data).clone(), "video/iso.segment"));
                }
            }
            return None;
        }
        None
    }
}

fn new_webrtc_tracks() -> (Arc<TrackLocalStaticRTP>, Arc<TrackLocalStaticRTP>) {
    // 不硬编码 sdp_fmtp_line，兼容 Android Chrome（42001f）与桌面端（42e01f）等全部 H.264/Opus 变体协商
    let video = Arc::new(TrackLocalStaticRTP::new(
        RTCRtpCodecCapability {
            mime_type: MIME_TYPE_H264.to_owned(),
            ..Default::default()
        },
        "video".to_owned(),
        "sanctuary-live".to_owned(),
    ));
    let audio = Arc::new(TrackLocalStaticRTP::new(
        RTCRtpCodecCapability {
            mime_type: MIME_TYPE_OPUS.to_owned(),
            ..Default::default()
        },
        "audio".to_owned(),
        "sanctuary-live".to_owned(),
    ));
    (video, audio)
}

/// 仅注册 H.264（`packetization-mode=1`，支持 FU-A 分片）与 Opus 48kHz，
/// 避免默认 MediaEngine 把 VP8/VP9/AV1 或 `packetization-mode=0` 放进 Answer SDP 导致移动端丢弃视频帧。
fn register_live_codecs(media_engine: &mut MediaEngine) -> webrtc::error::Result<()> {
    media_engine.register_codec(
        RTCRtpCodecParameters {
            capability: RTCRtpCodecCapability {
                mime_type: MIME_TYPE_OPUS.to_owned(),
                clock_rate: 48000,
                channels: 2,
                sdp_fmtp_line: "minptime=10;useinbandfec=1".to_owned(),
                rtcp_feedback: vec![],
            },
            payload_type: 111,
            ..Default::default()
        },
        RTPCodecType::Audio,
    )?;

    let video_rtcp_feedback = vec![
        RTCPFeedback {
            typ: "goog-remb".to_owned(),
            parameter: "".to_owned(),
        },
        RTCPFeedback {
            typ: "transport-cc".to_owned(),
            parameter: "".to_owned(),
        },
        RTCPFeedback {
            typ: "ccm".to_owned(),
            parameter: "fir".to_owned(),
        },
        RTCPFeedback {
            typ: "nack".to_owned(),
            parameter: "".to_owned(),
        },
        RTCPFeedback {
            typ: "nack".to_owned(),
            parameter: "pli".to_owned(),
        },
    ];

    for (pt, profile) in [
        (102u8, "42001f"),
        (125u8, "42e01f"),
        (104u8, "42c01f"),
        (106u8, "4d001f"),
        (108u8, "64001f"),
        (110u8, "640028"),
        (123u8, "640032"),
    ] {
        media_engine.register_codec(
            RTCRtpCodecParameters {
                capability: RTCRtpCodecCapability {
                    mime_type: MIME_TYPE_H264.to_owned(),
                    clock_rate: 90000,
                    channels: 0,
                    sdp_fmtp_line: format!(
                        "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id={}",
                        profile
                    ),
                    rtcp_feedback: video_rtcp_feedback.clone(),
                },
                payload_type: pt,
                ..Default::default()
            },
            RTPCodecType::Video,
        )?;
    }
    Ok(())
}

fn is_allowed_ice_interface(name: &str, allow_loopback: bool) -> bool {
    let low = name.to_ascii_lowercase();
    if !allow_loopback && (low == "lo" || low == "lo0") {
        return false;
    }
    !low.starts_with("utun")
        && !low.starts_with("tun")
        && !low.starts_with("tap")
        && !low.starts_with("wg")
        && !low.starts_with("tailscale")
        && !low.starts_with("awdl")
        && !low.starts_with("llw")
        && !low.starts_with("gif")
        && !low.starts_with("stf")
        && !low.starts_with("anpi")
        && !low.starts_with("bridge")
}

fn is_allowed_ice_ip(ip: IpAddr, allow_loopback: bool) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            let is_fake_ip_bench = o[0] == 198 && (o[1] == 18 || o[1] == 19);
            (allow_loopback || !v4.is_loopback())
                && !v4.is_link_local()
                && !v4.is_unspecified()
                && !v4.is_multicast()
                && !is_fake_ip_bench
        }
        IpAddr::V6(v6) => {
            let segs = v6.segments();
            let is_unicast_link_local = (segs[0] & 0xffc0) == 0xfe80;
            let is_ipv4_mapped = v6.to_ipv4_mapped().is_some();
            (allow_loopback || !v6.is_loopback())
                && !v6.is_unspecified()
                && !v6.is_multicast()
                && !is_unicast_link_local
                && !is_ipv4_mapped
        }
    }
}

/// 构造服务端 WebRTC `SettingEngine`：
/// - 同时启用 `Udp4` 与 `Udp6` 双栈（配合本地 `patches/webrtc-ice` 修复 `prflx` 硬编码 `Udp4`
///   及被控端收到新 `USE-CANDIDATE` 时未切换选中候选对的缺陷）；
/// - 关闭服务端 mDNS，直接下发真实局域网/公网 IPv4 与 IPv6 候选；
/// - 过滤 VPN/虚拟隧道网卡（`utun*`、`tun*`、`awdl*` 等）与 Fake-IP（`198.18.0.0/15`）、链路本地地址（`169.254.0.0/16`、`fe80::/10`）。
fn build_live_setting_engine(allow_loopback: bool) -> SettingEngine {
    let mut se = SettingEngine::default();
    se.set_network_types(vec![NetworkType::Udp4, NetworkType::Udp6]);
    se.set_ice_multicast_dns_mode(MulticastDnsMode::Disabled);
    if allow_loopback {
        se.set_include_loopback_candidate(true);
    }
    se.set_interface_filter(Box::new(move |name: &str| {
        is_allowed_ice_interface(name, allow_loopback)
    }));
    se.set_ip_filter(Box::new(move |ip: IpAddr| {
        is_allowed_ice_ip(ip, allow_loopback)
    }));
    se
}

/// 直播间刷屏检测阈值：每 1 分钟 15 条、每 2 分钟 25 条、每 5 分钟 40 条。
pub const LIVE_SPAM_LIMIT_1M: usize = 15;
pub const LIVE_SPAM_LIMIT_2M: usize = 25;
pub const LIVE_SPAM_LIMIT_5M: usize = 40;
/// 触发直播间刷屏规则后的全站禁言时长（2 小时 = 7200 秒）。
pub const LIVE_SPAM_MUTE_SECS: i64 = 7200;

/// 可选提取客户端真实 IP（依次检查 `X-Forwarded-For`、`X-Real-IP` 与 `ConnectInfo`），
/// 兼容不注入 `ConnectInfo` 的单元测试环境。
#[derive(Debug, Clone)] 
pub struct OptionalClientIp(pub String);

#[axum::async_trait]
impl<S: Send + Sync> FromRequestParts<S> for OptionalClientIp {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        if let Some(ip) = parts
            .headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.split(',').next())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Ok(Self(ip.to_string()));
        }
        if let Some(ip) = parts
            .headers
            .get("x-real-ip")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Ok(Self(ip.to_string()));
        }
        if let Some(ConnectInfo(addr)) = parts.extensions.get::<ConnectInfo<SocketAddr>>() {
            return Ok(Self(addr.ip().to_string()));
        }
        Ok(Self("unknown".to_string()))
    }
}

#[derive(Default)]
struct LiveChatSpamGuard {
    /// 按用户键（`u:<id>` 或 `ip:<addr>`）记录最近 5 分钟内的发言时间戳（秒）。
    timestamps: HashMap<String, VecDeque<i64>>,
    /// 按 IP 记录触发全站禁言后的截止时间戳（秒）。
    ip_muted_until: HashMap<String, i64>,
}

fn format_mute_hhmmss(secs: i64) -> String {
    let s = secs.max(0);
    let h = s / 3600;
    let m = (s % 3600) / 60;
    let sec = s % 60;
    format!("{:02}:{:02}:{:02}", h, m, sec)
}

/// 直播状态、WebRTC 实时 RTP 扇出、MSE 分片广播与实时评论中心。
#[derive(Clone)]
pub struct LiveHub {
    pub current: Arc<RwLock<Option<LiveSession>>>,
    /// 向所有在线观众广播完整的媒体分片（按序号去重，供 MSE 兜底通道使用）。
    pub chunk_tx: broadcast::Sender<SequencedCluster>,
    /// 广播直播间实时评论给在线观众与 `sanctuary-deck` 博主端。
    pub chat_tx: broadcast::Sender<LiveChatMessage>,
    /// 内存保留最近 100 条直播间评论。
    pub recent_chat: Arc<RwLock<VecDeque<LiveChatMessage>>>,
    pub viewers: Arc<AtomicUsize>,
    next_chat_id: Arc<AtomicU64>,
    media: Arc<StdRwLock<StreamAssemblyState>>,
    /// 共享 WebRTC 视频轨道（H.264 Baseline RTP）。
    webrtc_video: Arc<TrackLocalStaticRTP>,
    /// 共享 WebRTC 音频轨道（Opus 48kHz RTP）。
    webrtc_audio: Arc<TrackLocalStaticRTP>,
    /// 跨 FFmpeg 重启（清晰度/帧率切换）保持视频 RTP 序号与时间戳单调递增的重写器。
    video_rtp_norm: Arc<std::sync::Mutex<RtpTrackNormalizer>>,
    /// 跨 FFmpeg 重启保持音频 RTP 序号与时间戳单调递增的重写器。
    audio_rtp_norm: Arc<std::sync::Mutex<RtpTrackNormalizer>>,
    /// 标记当前推流端是否正在推送低延迟 RTP 帧。
    webrtc_active: Arc<AtomicBool>,
    /// 本场直播累计收到的视频/音频 RTP 包计数（供状态接口诊断）。
    webrtc_video_pkts: Arc<AtomicU64>,
    webrtc_audio_pkts: Arc<AtomicU64>,
    /// 本场直播实际通过 SRTP 成功向在线观众扇出的视频/音频 RTP 包计数。
    webrtc_video_sent: Arc<AtomicU64>,
    webrtc_audio_sent: Arc<AtomicU64>,
    /// 最近一次观众连接的服务端 ICE/DTLS/PC 状态（供状态接口诊断）。
    webrtc_server_ice: Arc<StdRwLock<String>>,
    webrtc_server_dtls: Arc<StdRwLock<String>>,
    webrtc_server_pc: Arc<StdRwLock<String>>,
    /// 当前活跃的观众 WebRTC PeerConnection 列表（下播时统一关闭）。
    webrtc_peers: Arc<TokioMutex<Vec<Arc<RTCPeerConnection>>>>,
    /// 服务端与输出端的公网 IPv4/IPv6 与直连能力状态。
    network: Arc<StdRwLock<LiveNetworkState>>,
    /// 向当前已连接的 `sanctuary-deck` 中转观众 WHEP Offer 的通道（`(request_id, offer_sdp)`）。
    deck_whep_tx: Arc<TokioMutex<Option<mpsc::UnboundedSender<(String, String)>>>>,
    /// 向当前已连接的 `sanctuary-deck` 下发自适应清晰度/帧率指令的通道（`(max_height, target_fps)`）。
    deck_quality_tx: Arc<TokioMutex<Option<mpsc::UnboundedSender<(Option<u32>, u32)>>>>,
    /// 等待 `sanctuary-deck` 回传 WHEP Answer 的挂起表。
    pending_deck_whep: Arc<TokioMutex<HashMap<String, oneshot::Sender<Result<String, String>>>>>,
    /// 输出端 WHEP 请求自增序号。
    next_whep_req_id: Arc<AtomicU64>,
    /// 源站端口（默认 `30087` `/ws/live`）直连 RTP -> fMP4 兜底转封装后台任务。
    origin_relay_task: Arc<TokioMutex<Option<tokio::task::JoinHandle<()>>>>,
    /// 标记源站兜底转封装任务是否已启动。
    origin_relay_active: Arc<AtomicBool>,
    /// 源站兜底直喂通道（缓存 SPS/PPS、回环 UDP 目标地址与诊断状态）。
    origin_relay_feeder: Arc<StdRwLock<OriginRelayFeeder>>,
    /// HTTP-FLV 内存组装与 GOP 缓存。
    flv: Arc<StdRwLock<FlvAssemblyState>>,
    /// 向所有 HTTP-FLV 观众广播完整 FLV Tag。
    flv_tx: broadcast::Sender<SequencedFlvTag>,
    /// 按需启动的 fMP4 -> FLV 零重编码转封装后台任务（供 Deck/SRT 推流时的 HTTP-FLV 观众使用）。
    flv_relay_task: Arc<TokioMutex<Option<tokio::task::JoinHandle<()>>>>,
    /// 标记按需 FLV 转封装任务是否运行中。
    flv_relay_active: Arc<AtomicBool>,
    /// LL-HLS 新分片到达通知（驱动 RFC 8216bis 阻塞式播放列表重载与预加载提示）。
    llhls_notify: Arc<Notify>,
    /// 直播会话代际通知通道（每次停播自增，立即唤醒所有观众 WebSocket 与后台转封装任务退出）。
    session_gen: Arc<watch::Sender<u64>>,
    /// 直播间滑动窗口刷屏检测与 IP 级全站禁言状态。
    chat_spam: Arc<StdRwLock<LiveChatSpamGuard>>,
}

/// 跨 FFmpeg 重启保持 RTP `sequence_number` 与 `timestamp` 单调连续的轻量重写器，
/// 防止清晰度/帧率热切换时新进程重置随机序号触发浏览器 SRTP 防重放丢包或解码器卡帧。
#[derive(Debug)]
struct RtpTrackNormalizer {
    initialized: bool,
    last_in_seq: u16,
    last_in_ts: u32,
    out_seq: u16,
    out_ts: u32,
    clock_rate: u32,
    fallback_ts_step: u32,
}

impl RtpTrackNormalizer {
    fn new(clock_rate: u32, fallback_ts_step: u32) -> Self {
        Self {
            initialized: false,
            last_in_seq: 0,
            last_in_ts: 0,
            out_seq: 0,
            out_ts: 0,
            clock_rate,
            fallback_ts_step,
        }
    }

    fn reset(&mut self) {
        self.initialized = false;
        self.last_in_seq = 0;
        self.last_in_ts = 0;
        self.out_seq = 0;
        self.out_ts = 0;
    }

    fn normalize(&mut self, pkt: &mut RtpPacket) {
        let in_seq = pkt.header.sequence_number;
        let in_ts = pkt.header.timestamp;
        if !self.initialized {
            self.initialized = true;
            self.last_in_seq = in_seq;
            self.last_in_ts = in_ts;
            self.out_seq = in_seq;
            self.out_ts = in_ts;
            return;
        }
        let seq_delta = in_seq.wrapping_sub(self.last_in_seq);
        let ts_delta = in_ts.wrapping_sub(self.last_in_ts);
        let max_normal_ts = self.clock_rate.saturating_mul(5);
        if seq_delta >= 1 && seq_delta <= 500 && ts_delta <= max_normal_ts {
            self.out_seq = self.out_seq.wrapping_add(seq_delta);
            self.out_ts = self.out_ts.wrapping_add(ts_delta);
        } else {
            // 检测到推流端重启或时间戳跳变：平滑顺延序号与时间戳，避免浏览器 SRTP 拒收
            self.out_seq = self.out_seq.wrapping_add(1);
            self.out_ts = self.out_ts.wrapping_add(self.fallback_ts_step);
        }
        self.last_in_seq = in_seq;
        self.last_in_ts = in_ts;
        pkt.header.sequence_number = self.out_seq;
        pkt.header.timestamp = self.out_ts;
    }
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
        let (flv_tx, _) = broadcast::channel(256);
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let (session_gen, _) = watch::channel(0u64);
        let (webrtc_video, webrtc_audio) = new_webrtc_tracks();
        Self {
            current: Arc::new(RwLock::new(None)),
            chunk_tx,
            chat_tx,
            recent_chat: Arc::new(RwLock::new(VecDeque::with_capacity(100))),
            viewers: Arc::new(AtomicUsize::new(0)),
            next_chat_id: Arc::new(AtomicU64::new(1)),
            media: Arc::new(StdRwLock::new(StreamAssemblyState::default())),
            webrtc_video,
            webrtc_audio,
            video_rtp_norm: Arc::new(std::sync::Mutex::new(RtpTrackNormalizer::new(90_000, 3_000))),
            audio_rtp_norm: Arc::new(std::sync::Mutex::new(RtpTrackNormalizer::new(48_000, 960))),
            webrtc_active: Arc::new(AtomicBool::new(false)),
            webrtc_video_pkts: Arc::new(AtomicU64::new(0)),
            webrtc_audio_pkts: Arc::new(AtomicU64::new(0)),
            webrtc_video_sent: Arc::new(AtomicU64::new(0)),
            webrtc_audio_sent: Arc::new(AtomicU64::new(0)),
            webrtc_server_ice: Arc::new(StdRwLock::new("None".to_string())),
            webrtc_server_dtls: Arc::new(StdRwLock::new("None".to_string())),
            webrtc_server_pc: Arc::new(StdRwLock::new("None".to_string())),
            webrtc_peers: Arc::new(TokioMutex::new(Vec::new())),
            network: Arc::new(StdRwLock::new(LiveNetworkState::default())),
            deck_whep_tx: Arc::new(TokioMutex::new(None)),
            deck_quality_tx: Arc::new(TokioMutex::new(None)),
            pending_deck_whep: Arc::new(TokioMutex::new(HashMap::new())),
            next_whep_req_id: Arc::new(AtomicU64::new(1)),
            origin_relay_task: Arc::new(TokioMutex::new(None)),
            origin_relay_active: Arc::new(AtomicBool::new(false)),
            origin_relay_feeder: Arc::new(StdRwLock::new(OriginRelayFeeder {
                status: "未启动".to_string(),
                ..Default::default()
            })),
            flv: Arc::new(StdRwLock::new(FlvAssemblyState::default())),
            flv_tx,
            flv_relay_task: Arc::new(TokioMutex::new(None)),
            flv_relay_active: Arc::new(AtomicBool::new(false)),
            llhls_notify: Arc::new(Notify::new()),
            session_gen: Arc::new(session_gen),
            chat_spam: Arc::new(StdRwLock::new(LiveChatSpamGuard::default())),
        }
    }

    /// 查询指定 IP 是否处于全站禁言期内。
    pub fn check_ip_mute(&self, ip: &str) -> Option<i64> {
        if ip.is_empty() || ip == "unknown" {
            return None;
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let guard = self.chat_spam.read().ok()?;
        guard
            .ip_muted_until
            .get(ip)
            .copied()
            .filter(|&until| until > now)
    }

    /// 为指定 IP 写入全站禁言截止时间戳。
    pub fn set_ip_mute(&self, ip: &str, until: i64) {
        if ip.is_empty() || ip == "unknown" {
            return;
        }
        if let Ok(mut guard) = self.chat_spam.write() {
            let entry = guard.ip_muted_until.entry(ip.to_string()).or_insert(0);
            if until > *entry {
                *entry = until;
            }
        }
    }

    /// 检查并记录一次直播间发言；若当前已禁言或触发任一刷屏阈值，返回 `Err((muted_until, newly_triggered))`。
    pub fn check_and_record_chat(&self, key: &str, ip: Option<&str>) -> Result<(), (i64, bool)> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        self.check_and_record_chat_at(key, ip, now)
    }

    fn check_and_record_chat_at(
        &self,
        key: &str,
        ip: Option<&str>,
        now: i64,
    ) -> Result<(), (i64, bool)> {
        let valid_ip = ip.filter(|s| !s.is_empty() && *s != "unknown");
        let Ok(mut guard) = self.chat_spam.write() else {
            return Ok(());
        };
        if let Some(addr) = valid_ip {
            if let Some(&until) = guard.ip_muted_until.get(addr) {
                if until > now {
                    return Err((until, false));
                }
                guard.ip_muted_until.remove(addr);
            }
        }
        let deque = guard.timestamps.entry(key.to_string()).or_default();
        deque.push_back(now);
        while let Some(&front) = deque.front() {
            if front < now - 300 {
                deque.pop_front();
            } else {
                break;
            }
        }
        let c1 = deque.iter().filter(|&&ts| ts >= now - 60).count();
        let c2 = deque.iter().filter(|&&ts| ts >= now - 120).count();
        let c5 = deque.len();
        if c1 >= LIVE_SPAM_LIMIT_1M || c2 >= LIVE_SPAM_LIMIT_2M || c5 >= LIVE_SPAM_LIMIT_5M {
            let until = now + LIVE_SPAM_MUTE_SECS;
            deque.clear();
            if let Some(addr) = valid_ip {
                guard.ip_muted_until.insert(addr.to_string(), until);
            }
            return Err((until, true));
        }
        Ok(())
    }

    /// 订阅直播会话代际变更通知（停播时触发，用于立即优雅关闭观众连接与后台任务）。
    pub fn subscribe_session_gen(&self) -> watch::Receiver<u64> {
        self.session_gen.subscribe()
    }

    /// 自动探测服务端自身的公网 IPv4 与公网 IPv6 地址并缓存到 [`LiveHub`]。
    pub async fn refresh_server_public_net(&self) -> crate::net_probe::PublicNetInfo {
        let info =
            crate::net_probe::detect_public_net("SANCTUARY_PUBLIC_IPV4", "SANCTUARY_PUBLIC_IPV6")
                .await;
        if let Ok(mut g) = self.network.write() {
            g.server_net = info.clone();
        }
        info
    }

    /// 更新输出端（`sanctuary-deck`）上报的公网 IPv4/IPv6 及直连就绪状态。
    pub fn update_deck_network(
        &self,
        ipv4: Option<String>,
        ipv6: Option<String>,
        direct_port: Option<u16>,
        direct_ready: bool,
    ) {
        if let Ok(mut g) = self.network.write() {
            if ipv4.is_some() {
                g.deck_ipv4 = ipv4;
            }
            if ipv6.is_some() {
                g.deck_ipv6 = ipv6;
            }
            if let Some(port) = direct_port.filter(|&p| p > 0) {
                g.deck_direct_port = port;
            }
            g.deck_direct_ready = direct_ready;
        }
    }

    /// 重置输出端直连就绪状态（下播或 `sanctuary-deck` 断开时调用）。
    pub fn clear_deck_direct_ready(&self) {
        if let Ok(mut g) = self.network.write() {
            g.deck_direct_ready = false;
        }
    }

    /// 返回双端公网地址与路由可用性快照。
    pub fn network_snapshot(&self) -> LiveNetworkSnapshot {
        let g = self.network.read().ok();
        let (deck_ipv4, deck_ipv6, deck_direct_port, deck_direct_ready, server_ipv4, server_ipv6) =
            if let Some(st) = g {
                (
                    st.deck_ipv4.clone(),
                    st.deck_ipv6.clone(),
                    st.deck_direct_port,
                    st.deck_direct_ready,
                    st.server_net.ipv4.clone(),
                    st.server_net.ipv6.clone(),
                )
            } else {
                (None, None, 8190, false, None, None)
            };
        let init_ready = self.media.read().map(|st| st.init_ready).unwrap_or(false);
        let origin_relay_status = self
            .origin_relay_feeder
            .read()
            .map(|f| {
                if init_ready {
                    "已就绪".to_string()
                } else if f.status.is_empty() {
                    "未启动".to_string()
                } else {
                    f.status.clone()
                }
            })
            .unwrap_or_else(|_| "未启动".to_string());
        LiveNetworkSnapshot {
            deck_ipv4,
            deck_ipv6,
            deck_direct_port,
            deck_direct_ready,
            server_ipv4,
            server_ipv6,
            server_direct_port: 0,
            server_frp_configured: false,
            server_frp_addr: None,
            origin_relay_port: crate::config::server_port(),
            origin_relay_ready: self.origin_relay_active.load(Ordering::Relaxed) || init_ready,
            origin_relay_status,
        }
    }

    /// 注册当前活跃 `/ws/deck` 连接的 WHEP Offer 转发发送端。
    pub async fn register_deck_whep_sender(&self, tx: mpsc::UnboundedSender<(String, String)>) {
        *self.deck_whep_tx.lock().await = Some(tx);
    }

    /// 注册当前活跃 `/ws/deck` 连接的自适应画质调节指令发送端。
    pub async fn register_deck_quality_sender(&self, tx: mpsc::UnboundedSender<(Option<u32>, u32)>) {
        *self.deck_quality_tx.lock().await = Some(tx);
    }

    /// 校验并下发清晰度/帧率自适应调节请求到 `sanctuary-deck`。
    pub async fn request_quality(
        &self,
        requested_max_height: Option<u32>,
        requested_fps: u32,
    ) -> Result<(Option<u32>, u32), (StatusCode, String)> {
        let normalized_fps = if requested_fps >= 45 { 60 } else { 30 };
        if let Some(h) = requested_max_height {
            if !matches!(h, 480 | 720 | 1080 | 2160 | 4320) {
                return Err((StatusCode::BAD_REQUEST, format!("不支持的分辨率档位: {}p", h)));
            }
        }
        let mut cur = self.current.write().await;
        let Some(session) = cur.as_mut() else {
            return Err((StatusCode::NOT_FOUND, "当前未在直播".into()));
        };
        // OBS RTMP/SRT 外部推流不支持服务端反向切档，严禁清空已缓存的 FLV/fMP4 序列头与分片
        if session.ingest_source != "deck" {
            let fps = if session.source_fps == 0 { 30 } else { session.source_fps };
            return Ok((None, fps));
        }
        let effective_height = if session.source_height > 0 && session.source_height < 480 {
            None
        } else {
            match requested_max_height {
                Some(h) if session.source_height > 0 && h >= session.source_height => None,
                other => other,
            }
        };
        let changed = session.target_max_height != effective_height || session.target_fps != normalized_fps;
        session.target_max_height = effective_height;
        session.target_fps = normalized_fps;
        drop(cur);
        if changed {
            if let Some(tx) = self.deck_quality_tx.lock().await.as_ref() {
                self.stop_origin_relay().await;
                self.reset_media_cache();
                let _ = tx.send((effective_height, normalized_fps));
            }
        }
        Ok((effective_height, normalized_fps))
    }

    /// 清理 `/ws/deck` WHEP 与画质调节发送端并立即唤醒所有等待中的观众请求。
    pub async fn clear_deck_whep_sender(&self) {
        *self.deck_whep_tx.lock().await = None;
        *self.deck_quality_tx.lock().await = None;
        self.clear_deck_direct_ready();
        let pending = std::mem::take(&mut *self.pending_deck_whep.lock().await);
        for (_, tx) in pending {
            let _ = tx.send(Err("输出端连接已断开".into()));
        }
    }

    /// 接收输出端通过 `/ws/deck` 回传的 `WhepAnswer` 并唤醒对应的 HTTP 协商请求。
    pub async fn complete_deck_whep_answer(
        &self,
        request_id: &str,
        answer_sdp: Option<String>,
        error: Option<String>,
    ) {
        let tx_opt = self.pending_deck_whep.lock().await.remove(request_id);
        if let Some(tx) = tx_opt {
            let res = match answer_sdp {
                Some(sdp) if !sdp.trim().is_empty() => Ok(sdp),
                _ => Err(error.unwrap_or_else(|| "输出端未返回有效 SDP Answer".into())),
            };
            let _ = tx.send(res);
        }
    }

    /// 通过已连接的 `/ws/deck` 通道向输出端转发观众 WHEP Offer，获取直连输出端的 SDP Answer。
    pub async fn request_deck_whep(&self, offer_sdp: String) -> Result<String, (StatusCode, String)> {
        let ready = self
            .network
            .read()
            .map(|g| g.deck_direct_ready)
            .unwrap_or(false);
        if !ready {
            return Err((StatusCode::SERVICE_UNAVAILABLE, "输出端直连节点未就绪".into()));
        }
        let sender = self.deck_whep_tx.lock().await.clone().ok_or_else(|| {
            (StatusCode::SERVICE_UNAVAILABLE, "输出端未连接".into())
        })?;
        let req_id = format!("w{}", self.next_whep_req_id.fetch_add(1, Ordering::Relaxed));
        let (tx, rx) = oneshot::channel();
        self.pending_deck_whep.lock().await.insert(req_id.clone(), tx);
        if sender.send((req_id.clone(), offer_sdp)).is_err() {
            self.pending_deck_whep.lock().await.remove(&req_id);
            return Err((StatusCode::BAD_GATEWAY, "向输出端发送 WHEP 信令失败".into()));
        }
        match tokio::time::timeout(Duration::from_secs(4), rx).await {
            Ok(Ok(Ok(ans))) => Ok(ans),
            Ok(Ok(Err(e))) => Err((StatusCode::BAD_GATEWAY, e)),
            Ok(Err(_)) => Err((StatusCode::BAD_GATEWAY, "输出端 WHEP 通道中断".into())),
            Err(_) => {
                self.pending_deck_whep.lock().await.remove(&req_id);
                Err((StatusCode::GATEWAY_TIMEOUT, "等待输出端 WHEP 响应超时".into()))
            }
        }
    }

    /// 当前直播会话是否正在使用 WebRTC RTP 超低延迟推流。
    pub fn is_webrtc_active(&self) -> bool {
        self.webrtc_active.load(Ordering::Relaxed)
    }

    /// 返回本场直播累计收到的 `(视频 RTP 包数, 音频 RTP 包数)`。
    pub fn webrtc_packet_counts(&self) -> (u64, u64) {
        (
            self.webrtc_video_pkts.load(Ordering::Relaxed),
            self.webrtc_audio_pkts.load(Ordering::Relaxed),
        )
    }

    /// 返回本场直播实际通过 SRTP 发出的 `(视频 RTP 包数, 音频 RTP 包数)`。
    pub fn webrtc_sent_counts(&self) -> (u64, u64) {
        (
            self.webrtc_video_sent.load(Ordering::Relaxed),
            self.webrtc_audio_sent.load(Ordering::Relaxed),
        )
    }

    /// 返回服务端最近一次观众 WebRTC 连接的 `ICE/DTLS/PC` 状态摘要。
    pub fn webrtc_server_state(&self) -> String {
        let ice = self
            .webrtc_server_ice
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|_| "?".to_string());
        let dtls = self
            .webrtc_server_dtls
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|_| "?".to_string());
        let pc = self
            .webrtc_server_pc
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|_| "?".to_string());
        format!("{}/{}/{}", ice, dtls, pc)
    }

    fn reset_media_cache(&self) {
        self.webrtc_active.store(false, Ordering::Relaxed);
        self.webrtc_video_pkts.store(0, Ordering::Relaxed);
        self.webrtc_audio_pkts.store(0, Ordering::Relaxed);
        self.webrtc_video_sent.store(0, Ordering::Relaxed);
        self.webrtc_audio_sent.store(0, Ordering::Relaxed);
        if let Ok(mut g) = self.webrtc_server_ice.write() {
            *g = "None".to_string();
        }
        if let Ok(mut g) = self.webrtc_server_dtls.write() {
            *g = "None".to_string();
        }
        if let Ok(mut g) = self.webrtc_server_pc.write() {
            *g = "None".to_string();
        }
        if let Ok(mut g) = self.media.write() {
            g.reset_keep_seq();
        }
        if let Ok(mut g) = self.flv.write() {
            g.reset_keep_seq();
        }
        self.llhls_notify.notify_waiters();
    }

    async fn close_all_webrtc_peers(&self) {
        let peers = {
            let mut guard = self.webrtc_peers.lock().await;
            std::mem::take(&mut *guard)
        };
        if peers.is_empty() {
            return;
        }
        let mut handles = Vec::with_capacity(peers.len());
        for pc in peers {
            handles.push(tokio::spawn(async move {
                let _ = tokio::time::timeout(Duration::from_millis(500), pc.close()).await;
            }));
        }
        let _ = tokio::time::timeout(Duration::from_millis(600), async move {
            for h in handles {
                let _ = h.await;
            }
        })
        .await;
    }

    pub async fn start(&self, title: String, stream_url: Option<String>) {
        self.start_with_tracks(title, stream_url, true, true).await;
    }

    /// 停止并清理源站端口（`/ws/live` fMP4）兜底转封装后台任务。
    async fn stop_origin_relay(&self) {
        self.origin_relay_active.store(false, Ordering::Relaxed);
        let handle = self.origin_relay_task.lock().await.take();
        if let Some(handle) = handle {
            handle.abort();
        }
        if let Ok(mut f) = self.origin_relay_feeder.write() {
            f.reset();
        }
    }

    fn set_origin_relay_status(&self, status: impl Into<String>) {
        if let Ok(mut f) = self.origin_relay_feeder.write() {
            f.status = status.into();
        }
    }

    /// 从刚收到的原始 `SRTP` RTP 包中提取 H.264 SPS/PPS 与 Payload Type，
    /// 并按当前模式通过本机回环 UDP（阶段 1）或零 UDP 裸 H.264 管道（阶段 2）喂给 `ffmpeg`。
    fn feed_origin_relay_rtp(&self, kind: u8, rtp: &[u8]) {
        if rtp.len() < 12 {
            return;
        }
        let pt = rtp[1] & 0x7F;
        let mut need_meta_write = false;
        let mut need_pipe_feed = false;
        let (mut send_target, mut has_sender) = (None, false);
        if let Ok(f) = self.origin_relay_feeder.read() {
            has_sender = f.sender.is_some();
            match kind {
                SRTP_KIND_VIDEO => {
                    if f.pipe_tx.is_some() {
                        need_pipe_feed = true;
                    } else {
                        send_target = f.video_target;
                    }
                    if f.video_pt != Some(pt) || f.sps.is_none() || f.pps.is_none() {
                        need_meta_write = true;
                    }
                }
                SRTP_KIND_AUDIO => {
                    send_target = f.audio_target;
                    if f.audio_pt != Some(pt) {
                        need_meta_write = true;
                    }
                }
                _ => return,
            }
            if let (Some(sock), Some(dst)) = (&f.sender, send_target) {
                if sock.send_to(rtp, dst).is_ok() {
                    if kind == SRTP_KIND_VIDEO {
                        f.fwd_video_pkts.fetch_add(1, Ordering::Relaxed);
                    } else {
                        f.fwd_audio_pkts.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        }
        if need_pipe_feed || need_meta_write || (send_target.is_some() && !has_sender) {
            let (sps_opt, pps_opt) = if kind == SRTP_KIND_VIDEO && need_meta_write {
                let (_, s, p) = extract_h264_sps_pps_from_rtp(rtp);
                (s, p)
            } else {
                (None, None)
            };
            if let Ok(mut f) = self.origin_relay_feeder.write() {
                if f.sender.is_none() && (f.video_target.is_some() || f.audio_target.is_some()) {
                    if let Ok(sock) = UdpSocket::bind("127.0.0.1:0") {
                        let _ = sock.set_nonblocking(true);
                        f.sender = Some(sock);
                    }
                }
                match kind {
                    SRTP_KIND_VIDEO => {
                        f.video_pt = Some(pt);
                        if let Some(s) = sps_opt {
                            f.sps = Some(s);
                        }
                        if let Some(p) = pps_opt {
                            f.pps = Some(p);
                        }
                        if f.pipe_tx.is_some() {
                            let annex_b = f.h264_depay.push_rtp(rtp);
                            if !annex_b.is_empty() {
                                let len = annex_b.len() as u64;
                                if let Some(ref tx) = f.pipe_tx {
                                    if tx.try_send(annex_b).is_ok() {
                                        f.pipe_bytes.fetch_add(len, Ordering::Relaxed);
                                    }
                                }
                            }
                        } else if let (Some(sock), Some(dst)) = (&f.sender, f.video_target) {
                            if !has_sender && sock.send_to(rtp, dst).is_ok() {
                                f.fwd_video_pkts.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                    }
                    SRTP_KIND_AUDIO => {
                        f.audio_pt = Some(pt);
                        if let (Some(sock), Some(dst)) = (&f.sender, f.audio_target) {
                            if !has_sender && sock.send_to(rtp, dst).is_ok() {
                                f.fwd_audio_pkts.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    /// 确保源站穿透兜底通道已启动：
    /// - **阶段 1（双轨 UDP RTP + SDP）**：直接从 `/ws/deck` 收到的原始 `SRTP`（H.264 + Opus）提取真实
    ///   `sprop-parameter-sets` 经本机回环 UDP 喂给 `ffmpeg`，输出音视频完整 fMP4（视频零重编码）；
    /// - **阶段 2（零 UDP 纯 Rust H.264 管道兜底）**：若阶段 1 在 4 秒内未产出首帧（如本机回环 UDP 受阻
    ///   或音轨时间戳抖动导致 `sdp` 解封装器挂起），自动终止并无缝切换为纯 Rust RFC 6184 解包 ->
    ///   `ffmpeg -f h264 -i pipe:0` 直接输出 fMP4，彻底消除端口绑定与跨轨同步卡死风险。
    pub async fn ensure_origin_relay_started(&self) {
        if cfg!(test) {
            return;
        }
        let Some(sess) = self.current.read().await.clone() else {
            return;
        };
        let mut guard = self.origin_relay_task.lock().await;
        if let Some(ref handle) = *guard {
            if !handle.is_finished() {
                return;
            }
        }
        let Some(ffmpeg_bin) = crate::core::find_ffmpeg() else {
            self.set_origin_relay_status("服务端未找到 ffmpeg");
            crate::logger::warn("[OriginRelay] 未找到 ffmpeg，无法启用 30087 源站穿透兜底流");
            return;
        };
        let hub = self.clone();
        let port = crate::config::server_port();
        self.origin_relay_active.store(true, Ordering::Relaxed);
        self.set_origin_relay_status("等待推流端首帧/SPS");
        crate::logger::info(format!(
            "[OriginRelay] 已启用源站穿透兜底 (:{} /ws/live，直连 RTP 封装，video={}, audio={})",
            port, sess.has_video, sess.has_audio
        ));
        struct AbortOnDrop(Option<tokio::task::JoinHandle<()>>);
        impl Drop for AbortOnDrop {
            fn drop(&mut self) {
                if let Some(h) = self.0.take() {
                    h.abort();
                }
            }
        }
        let handle = tokio::spawn(async move {
            let mut gen_rx = hub.subscribe_session_gen();
            let sdp_path = std::env::temp_dir().join(format!(
                "sanctuary-origin-relay-{}.sdp",
                std::process::id()
            ));
            let mut prefer_h264_pipe = false;
            loop {
                let cur_sess = { hub.current.read().await.clone() };
                let Some(cur_sess) = cur_sess else {
                    break;
                };
                // 1. 等待推流端至少送出有效 SPS+PPS（视频）或音频 RTP 包，避免空轨道导致 ffmpeg 挂起
                let mut waited_after_sps_ms = 0u64;
                let (sps_opt, pps_opt, v_pt, a_pt, use_video, use_audio) = loop {
                    if hub.current.read().await.is_none() {
                        break (None, None, 96, 111, false, false);
                    }
                    let (s, p, vp, ap) = hub
                        .origin_relay_feeder
                        .read()
                        .map(|f| {
                            (
                                f.sps.clone(),
                                f.pps.clone(),
                                f.video_pt.unwrap_or(96),
                                f.audio_pt.unwrap_or(111),
                            )
                        })
                        .unwrap_or((None, None, 96, 111));
                    let (v_pkts, a_pkts) = hub.webrtc_packet_counts();
                    let video_ready = cur_sess.has_video && s.is_some() && p.is_some();
                    let audio_ready = cur_sess.has_audio && a_pkts > 0;
                    if video_ready {
                        if prefer_h264_pipe || !cur_sess.has_audio || audio_ready || waited_after_sps_ms >= 500 {
                            break (s, p, vp, ap, true, audio_ready && !prefer_h264_pipe);
                        }
                        waited_after_sps_ms += 100;
                    } else if !cur_sess.has_video && audio_ready {
                        break (None, None, vp, ap, false, true);
                    } else {
                        hub.set_origin_relay_status(format!(
                            "等待推流首帧/SPS (收包 V:{} A:{})",
                            v_pkts, a_pkts
                        ));
                    }
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_millis(100)) => {}
                        _ = gen_rx.changed() => {
                            if hub.current.read().await.is_none() {
                                break (None, None, 96, 111, false, false);
                            }
                        }
                    }
                };
                if !use_video && !use_audio {
                    break;
                }

                // 阶段 2：零 UDP 纯 Rust H.264 Annex-B 管道模式（无端口、无 SDP、无音轨互锁）
                if prefer_h264_pipe && use_video {
                    let args = build_origin_relay_h264_pipe_args();
                    hub.set_origin_relay_status("零UDP直连管道封装首帧中");
                    let mut cmd = crate::core::new_background_tokio_command(&ffmpeg_bin);
                    cmd.args(&args)
                        .stdin(Stdio::piped())
                        .stdout(Stdio::piped())
                        .stderr(Stdio::piped())
                        .kill_on_drop(true);
                    #[cfg(windows)]
                    {
                        use std::os::windows::process::CommandExt;
                        cmd.creation_flags(0x0800_0000);
                    }
                    match cmd.spawn() {
                        Ok(mut child) => {
                            let (pipe_tx, mut pipe_rx) = mpsc::channel::<Vec<u8>>(256);
                            if let (Some(s), Some(p)) = (sps_opt.as_deref(), pps_opt.as_deref()) {
                                let mut prime = Vec::with_capacity(8 + s.len() + p.len());
                                prime.extend_from_slice(&[0, 0, 0, 1]);
                                prime.extend_from_slice(s);
                                prime.extend_from_slice(&[0, 0, 0, 1]);
                                prime.extend_from_slice(p);
                                let _ = pipe_tx.try_send(prime);
                            }
                            if let Ok(mut f) = hub.origin_relay_feeder.write() {
                                f.video_target = None;
                                f.audio_target = None;
                                f.h264_depay.reset();
                                f.pipe_bytes.store(0, Ordering::Relaxed);
                                f.pipe_tx = Some(pipe_tx);
                            }
                            let stdin_guard = AbortOnDrop(child.stdin.take().map(|mut stdin| {
                                tokio::spawn(async move {
                                    while let Some(chunk) = pipe_rx.recv().await {
                                        if stdin.write_all(&chunk).await.is_err() {
                                            break;
                                        }
                                    }
                                })
                            }));
                            let last_err = Arc::new(StdRwLock::new(String::new()));
                            let mut stderr_guard = AbortOnDrop(child.stderr.take().map(|stderr| {
                                let err_ref = Arc::clone(&last_err);
                                tokio::spawn(async move {
                                    let mut lines = BufReader::new(stderr).lines();
                                    while let Ok(Some(line)) = lines.next_line().await {
                                        let trimmed = line.trim();
                                        if !trimmed.is_empty() {
                                            if let Ok(mut g) = err_ref.write() {
                                                *g = trimmed.chars().take(160).collect();
                                            }
                                        }
                                    }
                                })
                            }));
                            let mut total_bytes: u64 = 0;
                            let mut logged_ready = false;
                            let mut timed_out = false;
                            if let Some(mut stdout) = child.stdout.take() {
                                let mut buf = vec![0u8; 16 * 1024];
                                loop {
                                    let read_res = if !logged_ready {
                                        tokio::select! {
                                            res = tokio::time::timeout(Duration::from_secs(6), stdout.read(&mut buf)) => {
                                                match res {
                                                    Ok(r) => r,
                                                    Err(_) => {
                                                        timed_out = true;
                                                        let _ = child.kill().await;
                                                        break;
                                                    }
                                                }
                                            }
                                            _ = gen_rx.changed() => {
                                                if hub.current.read().await.is_none() {
                                                    let _ = child.kill().await;
                                                    break;
                                                }
                                                continue;
                                            }
                                        }
                                    } else {
                                        tokio::select! {
                                            r = stdout.read(&mut buf) => r,
                                            _ = gen_rx.changed() => {
                                                if hub.current.read().await.is_none() {
                                                    let _ = child.kill().await;
                                                    break;
                                                }
                                                continue;
                                            }
                                        }
                                    };
                                    match read_res {
                                        Ok(0) => break,
                                        Ok(n) => {
                                            total_bytes += n as u64;
                                            hub.push_chunk(buf[..n].to_vec());
                                            if !logged_ready {
                                                logged_ready = true;
                                                hub.set_origin_relay_status("运行中 (零UDP)");
                                                crate::logger::info(format!(
                                                    "[OriginRelay] 源站兜底流已收到首包 fMP4 数据 (零UDP管道模式, {}B)，正在通过 :{} /ws/live 分发",
                                                    n, port
                                                ));
                                            }
                                        }
                                        Err(_) => break,
                                    }
                                }
                            }
                            if let Ok(mut f) = hub.origin_relay_feeder.write() {
                                f.pipe_tx = None;
                            }
                            drop(stdin_guard);
                            let status = child.wait().await.ok();
                            if let Some(t) = stderr_guard.0.take() {
                                let _ = tokio::time::timeout(Duration::from_millis(200), t).await;
                            }
                            if hub.current.read().await.is_some() {
                                let detail = last_err.read().ok().map(|g| g.clone()).unwrap_or_default();
                                let fed = hub.origin_relay_feeder.read().map(|f| f.pipe_bytes.load(Ordering::Relaxed)).unwrap_or(0);
                                let code_str = status.and_then(|s| s.code()).map(|c| c.to_string()).unwrap_or_else(|| "?".to_string());
                                if timed_out {
                                    hub.set_origin_relay_status(format!("零UDP管道首帧超时(已喂{}B): {}", fed, detail.chars().take(60).collect::<String>()));
                                    crate::logger::warn(format!("[OriginRelay] 零UDP管道 6 秒未出首帧 (fed={}B, err={})，重试中", fed, detail));
                                } else if detail.is_empty() {
                                    hub.set_origin_relay_status(format!("零UDP管道退出(code={}, {}B)", code_str, total_bytes));
                                    crate::logger::warn(format!("[OriginRelay] 零UDP管道 ffmpeg 已退出 (status={}, bytes={}, fed={}B)", code_str, total_bytes, fed));
                                } else {
                                    hub.set_origin_relay_status(format!("零UDP管道错误({}): {}", code_str, detail.chars().take(72).collect::<String>()));
                                    crate::logger::warn(format!("[OriginRelay] 零UDP管道 ffmpeg 退出 (status={}, bytes={}, fed={}B): {}", code_str, total_bytes, fed, detail));
                                }
                            }
                        }
                        Err(e) => {
                            hub.set_origin_relay_status(format!("启动 ffmpeg 失败: {}", e));
                            crate::logger::warn(format!("[OriginRelay] 启动零UDP管道 ffmpeg 失败: {}", e));
                        }
                    }
                    if hub.current.read().await.is_none() {
                        break;
                    }
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                        _ = gen_rx.changed() => {}
                    }
                    continue;
                }

                // 阶段 1：分配本机回环偶数 UDP 端口并写入携带真实 sprop-parameter-sets 的临时 SDP
                let v_port = if use_video { pick_even_udp_port(None) } else { None };
                let a_port = if use_audio { pick_even_udp_port(v_port) } else { None };
                if (use_video && v_port.is_none()) || (use_audio && a_port.is_none()) {
                    if use_video {
                        prefer_h264_pipe = true;
                        hub.set_origin_relay_status("本地 UDP 不可用，切换零UDP直连管道");
                        continue;
                    }
                    hub.set_origin_relay_status("分配本地 UDP 端口失败");
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                        _ = gen_rx.changed() => {}
                    }
                    continue;
                }
                let sdp_text = build_origin_relay_sdp(
                    v_port,
                    v_pt,
                    sps_opt.as_deref(),
                    pps_opt.as_deref(),
                    a_port,
                    a_pt,
                );
                if let Err(e) = tokio::fs::write(&sdp_path, sdp_text.as_bytes()).await {
                    hub.set_origin_relay_status(format!("写入临时 SDP 失败: {}", e));
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                        _ = gen_rx.changed() => {}
                    }
                    continue;
                }

                let args = build_origin_relay_ffmpeg_args(
                    &sdp_path.to_string_lossy(),
                    v_port.is_some(),
                    a_port.is_some(),
                );
                hub.set_origin_relay_status("正在启动 ffmpeg 封装首帧");
                let mut cmd = crate::core::new_background_tokio_command(&ffmpeg_bin);
                cmd.args(&args)
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .kill_on_drop(true);
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    cmd.creation_flags(0x0800_0000);
                }
                match cmd.spawn() {
                    Ok(mut child) => {
                        // 先开启 UDP 目标转发，使即将到来的 RTP 包立即进入 ffmpeg
                        if let Ok(mut f) = hub.origin_relay_feeder.write() {
                            if f.sender.is_none() {
                                if let Ok(sock) = UdpSocket::bind("127.0.0.1:0") {
                                    let _ = sock.set_nonblocking(true);
                                    f.sender = Some(sock);
                                }
                            }
                            f.fwd_video_pkts.store(0, Ordering::Relaxed);
                            f.fwd_audio_pkts.store(0, Ordering::Relaxed);
                            f.video_target = v_port.map(|p| SocketAddr::from(([127, 0, 0, 1], p)));
                            f.audio_target = a_port.map(|p| SocketAddr::from(([127, 0, 0, 1], p)));
                        }

                        let last_err = Arc::new(StdRwLock::new(String::new()));
                        let mut stderr_guard = AbortOnDrop(child.stderr.take().map(|stderr| {
                            let err_ref = Arc::clone(&last_err);
                            tokio::spawn(async move {
                                let mut lines = BufReader::new(stderr).lines();
                                while let Ok(Some(line)) = lines.next_line().await {
                                    let trimmed = line.trim();
                                    if !trimmed.is_empty() {
                                        if let Ok(mut g) = err_ref.write() {
                                            *g = trimmed.chars().take(160).collect();
                                        }
                                    }
                                }
                            })
                        }));
                        let mut total_bytes: u64 = 0;
                        let mut logged_ready = false;
                        let mut timed_out = false;
                        if let Some(mut stdout) = child.stdout.take() {
                            let mut buf = vec![0u8; 16 * 1024];
                            loop {
                                let read_res = if !logged_ready {
                                    tokio::select! {
                                        res = tokio::time::timeout(Duration::from_secs(4), stdout.read(&mut buf)) => {
                                            match res {
                                                Ok(r) => r,
                                                Err(_) => {
                                                    timed_out = true;
                                                    let _ = child.kill().await;
                                                    break;
                                                }
                                            }
                                        }
                                        _ = gen_rx.changed() => {
                                            if hub.current.read().await.is_none() {
                                                let _ = child.kill().await;
                                                break;
                                            }
                                            continue;
                                        }
                                    }
                                } else {
                                    tokio::select! {
                                        r = stdout.read(&mut buf) => r,
                                        _ = gen_rx.changed() => {
                                            if hub.current.read().await.is_none() {
                                                let _ = child.kill().await;
                                                break;
                                            }
                                            continue;
                                        }
                                    }
                                };
                                match read_res {
                                    Ok(0) => break,
                                    Ok(n) => {
                                        total_bytes += n as u64;
                                        hub.push_chunk(buf[..n].to_vec());
                                        if !logged_ready {
                                            logged_ready = true;
                                            hub.set_origin_relay_status("运行中");
                                            crate::logger::info(format!(
                                                "[OriginRelay] 源站兜底流已收到首包 fMP4 数据 ({}B)，正在通过 :{} /ws/live 分发 (video={}, audio={})",
                                                n, port, v_port.is_some(), a_port.is_some()
                                            ));
                                        }
                                    }
                                    Err(_) => break,
                                }
                            }
                        }
                        let (fwd_v, fwd_a) = hub
                            .origin_relay_feeder
                            .read()
                            .map(|f| (
                                f.fwd_video_pkts.load(Ordering::Relaxed),
                                f.fwd_audio_pkts.load(Ordering::Relaxed),
                            ))
                            .unwrap_or((0, 0));
                        if let Ok(mut f) = hub.origin_relay_feeder.write() {
                            f.video_target = None;
                            f.audio_target = None;
                        }
                        let status = child.wait().await.ok();
                        if let Some(t) = stderr_guard.0.take() {
                            let _ = tokio::time::timeout(Duration::from_millis(200), t).await;
                        }
                        if hub.current.read().await.is_some() {
                            let detail = last_err
                                .read()
                                .ok()
                                .map(|g| g.clone())
                                .unwrap_or_default();
                            let code_str = status
                                .and_then(|s| s.code())
                                .map(|c| c.to_string())
                                .unwrap_or_else(|| "?".to_string());
                            if (timed_out || total_bytes == 0) && use_video {
                                prefer_h264_pipe = true;
                                hub.set_origin_relay_status("UDP首帧超时，切换零UDP直连管道");
                                crate::logger::warn(format!(
                                    "[OriginRelay] UDP/SDP 模式未产出首帧 (timeout={}, status={}, fwd V={}, A={}, err={})，自动切换零 UDP 裸 H.264 管道模式",
                                    timed_out, code_str, fwd_v, fwd_a, detail
                                ));
                                continue;
                            }
                            if detail.is_empty() {
                                hub.set_origin_relay_status(format!(
                                    "ffmpeg退出(code={}, {}B)",
                                    code_str, total_bytes
                                ));
                                crate::logger::warn(format!(
                                    "[OriginRelay] ffmpeg 已退出 (status={}, bytes={}, fwd V={}, A={})，1 秒后自动重试",
                                    code_str, total_bytes, fwd_v, fwd_a
                                ));
                            } else {
                                hub.set_origin_relay_status(format!(
                                    "ffmpeg错误({}): {}",
                                    code_str,
                                    detail.chars().take(80).collect::<String>()
                                ));
                                crate::logger::warn(format!(
                                    "[OriginRelay] ffmpeg 退出 (status={}, bytes={}, fwd V={}, A={}): {}",
                                    code_str, total_bytes, fwd_v, fwd_a, detail
                                ));
                            }
                        }
                    }
                    Err(e) => {
                        hub.set_origin_relay_status(format!("启动 ffmpeg 失败: {}", e));
                        crate::logger::warn(format!("[OriginRelay] 启动 ffmpeg 失败: {}", e));
                    }
                }
                if hub.current.read().await.is_none() {
                    break;
                }
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                    _ = gen_rx.changed() => {}
                }
            }
            let _ = tokio::fs::remove_file(&sdp_path).await;
            if let Ok(mut f) = hub.origin_relay_feeder.write() {
                f.video_target = None;
                f.audio_target = None;
                f.pipe_tx = None;
            }
            hub.origin_relay_active.store(false, Ordering::Relaxed);
        });
        *guard = Some(handle);
    }

    pub async fn start_with_tracks(
        &self,
        title: String,
        stream_url: Option<String>,
        has_video: bool,
        has_audio: bool,
    ) {
        self.start_with_tracks_and_desc(title, String::new(), stream_url, has_video, has_audio)
            .await;
    }

    /// 开启或热更新直播会话（支持自定义直播简介 `description`）。
    pub async fn start_with_tracks_and_desc(
        &self,
        title: String,
        description: String,
        stream_url: Option<String>,
        has_video: bool,
        has_audio: bool,
    ) {
        self.start_with_tracks_desc_and_source(
            title,
            description,
            stream_url,
            has_video,
            has_audio,
            0,
            0,
            30,
        )
        .await;
    }

    /// 开启或热更新直播会话（携带原画分辨率与帧率元数据）。
    #[allow(clippy::too_many_arguments)]
    pub async fn start_with_tracks_desc_and_source(
        &self,
        title: String,
        description: String,
        stream_url: Option<String>,
        has_video: bool,
        has_audio: bool,
        source_width: u32,
        source_height: u32,
        source_fps: u32,
    ) {
        let clean_desc = description.trim().chars().take(160).collect::<String>();
        let started_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        self.stop_origin_relay().await;
        self.stop_flv_relay().await;
        self.reset_media_cache();
        let mut cur = self.current.write().await;
        let prev = cur.clone();
        let was_active = prev.is_some();
        let (keep_started_at, prev_target_h, prev_target_fps) = match prev {
            Some(s) => (s.started_at, s.target_max_height, s.target_fps),
            None => (started_at, None, if source_fps >= 45 { 60 } else { 30 }),
        };
        *cur = Some(LiveSession {
            title,
            description: clean_desc,
            stream_url,
            started_at: keep_started_at,
            has_video,
            has_audio,
            source_width,
            source_height,
            source_fps: if source_fps == 0 { 30 } else { source_fps },
            target_max_height: prev_target_h,
            target_fps: prev_target_fps,
            ingest_source: "deck".to_string(),
        });
        drop(cur);
        if !was_active {
            self.recent_chat.write().await.clear();
        }
    }

    /// 由 OBS RTMP/SRT 外部推流服务启动直播会话。
    pub async fn start_external_ingest(
        &self,
        source: &str,
        title: String,
        description: String,
        has_video: bool,
        has_audio: bool,
    ) {
        let clean_desc = description.trim().chars().take(160).collect::<String>();
        let started_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        self.stop_origin_relay().await;
        self.stop_flv_relay().await;
        self.reset_media_cache();
        let mut cur = self.current.write().await;
        let was_active = cur.is_some();
        *cur = Some(LiveSession {
            title,
            description: clean_desc,
            stream_url: None,
            started_at,
            has_video,
            has_audio,
            source_width: 0,
            source_height: 0,
            source_fps: 30,
            target_max_height: None,
            target_fps: 30,
            ingest_source: source.to_string(),
        });
        drop(cur);
        if !was_active {
            self.recent_chat.write().await.clear();
        }
    }

    pub async fn stop(&self) {
        *self.current.write().await = None;
        self.session_gen.send_modify(|g| *g = g.wrapping_add(1));
        if let Ok(mut g) = self.video_rtp_norm.lock() {
            g.reset();
        }
        if let Ok(mut g) = self.audio_rtp_norm.lock() {
            g.reset();
        }
        self.stop_origin_relay().await;
        self.stop_flv_relay().await;
        self.clear_deck_direct_ready();
        self.reset_media_cache();
        self.close_all_webrtc_peers().await;
    }

    /// 仅向内置 WebRTC 共享轨道写入原始 RTP 包（不拉起 `OriginRelay` 兜底转封装）。
    /// 供已自带独立 fMP4 封装管道的 OBS RTMP 推流使用，避免两个 ffmpeg 同时写入 `push_chunk` 导致 fMP4 分片交错损坏。
    pub async fn push_webrtc_rtp_only(&self, kind: u8, payload: &[u8]) {
        if self.current.read().await.is_none() || payload.is_empty() {
            return;
        }
        self.webrtc_active.store(true, Ordering::Relaxed);
        let mut cursor = payload;
        let mut pkt = match RtpPacket::unmarshal(&mut cursor) {
            Ok(p) => p,
            Err(_) => return,
        };
        match kind {
            SRTP_KIND_VIDEO => {
                if let Ok(mut norm) = self.video_rtp_norm.lock() {
                    norm.normalize(&mut pkt);
                }
                let n = self.webrtc_video_pkts.fetch_add(1, Ordering::Relaxed);
                match self.webrtc_video.write_rtp(&pkt).await {
                    Ok(bytes) if bytes > 0 => {
                        self.webrtc_video_sent.fetch_add(1, Ordering::Relaxed);
                    }
                    Ok(_) => {}
                    Err(e) => {
                        if n == 0 || n % 200 == 0 {
                            crate::logger::warn(format!("[WebRTC] 写入视频 RTP 失败: {}", e));
                        }
                    }
                }
            }
            SRTP_KIND_AUDIO => {
                if let Ok(mut norm) = self.audio_rtp_norm.lock() {
                    norm.normalize(&mut pkt);
                }
                let n = self.webrtc_audio_pkts.fetch_add(1, Ordering::Relaxed);
                match self.webrtc_audio.write_rtp(&pkt).await {
                    Ok(bytes) if bytes > 0 => {
                        self.webrtc_audio_sent.fetch_add(1, Ordering::Relaxed);
                    }
                    Ok(_) => {}
                    Err(e) => {
                        if n == 0 || n % 200 == 0 {
                            crate::logger::warn(format!("[WebRTC] 写入音频 RTP 失败: {}", e));
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// 异步接收来自 `sanctuary-deck` 的二进制推流帧：
    /// - 以 `SRTP` 开头的 RTP 帧直接写入内置 Rust WebRTC 共享轨道，同时自动拉起源站穿透兜底任务（`/ws/live` fMP4）；
    /// - 其余 fMP4/WebM 字节流走传统 MSE 分片重组与广播通道。
    pub async fn push_chunk_async(&self, data: Vec<u8>) {
        if self.current.read().await.is_none() {
            return;
        }
        if data.len() > 5 && &data[0..4] == SRTP_FRAME_MAGIC {
            let kind = data[4];
            let payload = &data[5..];
            self.webrtc_active.store(true, Ordering::Relaxed);
            self.feed_origin_relay_rtp(kind, payload);
            if !self.origin_relay_active.load(Ordering::Relaxed) {
                self.ensure_origin_relay_started().await;
            }
            let mut cursor = payload;
            let mut pkt = match RtpPacket::unmarshal(&mut cursor) {
                Ok(p) => p,
                Err(e) => {
                    crate::logger::warn(format!("[WebRTC] 解析 RTP 包失败: {}", e));
                    return;
                }
            };
            match kind {
                SRTP_KIND_VIDEO => {
                    if let Ok(mut norm) = self.video_rtp_norm.lock() {
                        norm.normalize(&mut pkt);
                    }
                    let n = self.webrtc_video_pkts.fetch_add(1, Ordering::Relaxed);
                    match self.webrtc_video.write_rtp(&pkt).await {
                        Ok(bytes) if bytes > 0 => {
                            self.webrtc_video_sent.fetch_add(1, Ordering::Relaxed);
                        }
                        Ok(_) => {}
                        Err(e) => {
                            if n == 0 || n % 200 == 0 {
                                crate::logger::warn(format!("[WebRTC] 写入视频 RTP 失败: {}", e));
                            }
                        }
                    }
                }
                SRTP_KIND_AUDIO => {
                    if let Ok(mut norm) = self.audio_rtp_norm.lock() {
                        norm.normalize(&mut pkt);
                    }
                    let n = self.webrtc_audio_pkts.fetch_add(1, Ordering::Relaxed);
                    match self.webrtc_audio.write_rtp(&pkt).await {
                        Ok(bytes) if bytes > 0 => {
                            self.webrtc_audio_sent.fetch_add(1, Ordering::Relaxed);
                        }
                        Ok(_) => {}
                        Err(e) => {
                            if n == 0 || n % 200 == 0 {
                                crate::logger::warn(format!("[WebRTC] 写入音频 RTP 失败: {}", e));
                            }
                        }
                    }
                }
                _ => {}
            }
            return;
        }
        self.push_chunk(data);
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
                                        st.recent_clusters.clear();
                                        st.recent_bytes = 0;
                                    }
                                    let mut seg = std::mem::take(&mut st.fmp4_moof);
                                    seg.extend_from_slice(&box_bytes);
                                    if let Some(item) = st.push_complete_segment(
                                        seg,
                                        MAX_CACHED_FMP4_COUNT,
                                        &mut ready_to_broadcast,
                                    ) {
                                        st.push_fmp4_llhls_part(item.data, is_kf);
                                    }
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

        let had_new = !ready_to_broadcast.is_empty();
        for item in ready_to_broadcast {
            let _ = self.chunk_tx.send(item);
        }
        if had_new {
            self.llhls_notify.notify_waiters();
        }
    }

    /// 将一条原始 FLV Tag（音频=8 / 视频=9 / 脚本=18）编码并广播给所有 HTTP-FLV 观众。
    pub fn push_flv_tag(&self, tag_type: u8, timestamp_ms: u32, payload: &[u8]) {
        if payload.is_empty() {
            return;
        }
        let encoded = encode_flv_tag(tag_type, timestamp_ms, payload);
        let item = if let Ok(mut g) = self.flv.write() {
            g.push_tag(tag_type, encoded, payload)
        } else {
            None
        };
        if let Some(tag) = item {
            let _ = self.flv_tx.send(tag);
        }
    }

    /// 返回 HTTP-FLV 新观众首屏快照：`(FLV头+序列头字节, 最近 GOP 标签, 最新序号)`。
    pub fn flv_bootstrap_snapshot(&self) -> (Vec<u8>, Vec<SequencedFlvTag>, u64) {
        if let Ok(g) = self.flv.read() {
            g.bootstrap_snapshot()
        } else {
            (FLV_HEADER_BYTES.to_vec(), Vec::new(), 0)
        }
    }

    /// 检查 HTTP-FLV 是否已缓存视频或音频序列头（防止仅收到 `onMetaData` 时过早下发不完整的首屏头）。
    pub fn flv_has_codec_header(&self) -> bool {
        self.flv
            .read()
            .map(|g| g.video_seq_header.is_some() || g.audio_seq_header.is_some())
            .unwrap_or(false)
    }

    /// 若当前尚未产生原生 FLV 流（例如 Deck 或 SRT 推流），按需拉起零重编码 fMP4 -> FLV 后台转封装任务。
    pub async fn ensure_flv_relay_started(&self) {
        if self.flv_relay_active.swap(true, Ordering::AcqRel) {
            return;
        }
        let Some(ffmpeg_bin) = crate::core::find_ffmpeg() else {
            self.flv_relay_active.store(false, Ordering::Release);
            return;
        };
        let hub = self.clone();
        let handle = tokio::spawn(async move {
            let mut gen_rx = hub.subscribe_session_gen();
            let mut chunk_rx = hub.chunk_tx.subscribe();

            // 等待 fMP4 初始化头就绪（最长 8 秒）
            let mut init_bytes = None;
            let mut backlog = Vec::new();
            let mut last_seq = 0u64;
            for _ in 0..80 {
                if hub.current.read().await.is_none() {
                    hub.flv_relay_active.store(false, Ordering::Release);
                    return;
                }
                let (init, clusters, seq) = hub.bootstrap_snapshot();
                if let Some(ib) = init {
                    init_bytes = Some(ib);
                    backlog = clusters;
                    last_seq = seq;
                    break;
                }
                tokio::select! {
                    _ = gen_rx.changed() => {
                        hub.flv_relay_active.store(false, Ordering::Release);
                        return;
                    }
                    _ = tokio::time::sleep(Duration::from_millis(100)) => {}
                }
            }
            let Some(init_bytes) = init_bytes else {
                hub.flv_relay_active.store(false, Ordering::Release);
                return;
            };

            let mut cmd = crate::core::new_background_tokio_command(&ffmpeg_bin);
            cmd.args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-fflags",
                "+nobuffer+genpts",
                "-flags",
                "low_delay",
                "-f",
                "mp4",
                "-i",
                "pipe:0",
                "-c",
                "copy",
                "-flvflags",
                "no_duration_filesize",
                "-f",
                "flv",
                "pipe:1",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);

            let Ok(mut child) = cmd.spawn() else {
                hub.flv_relay_active.store(false, Ordering::Release);
                return;
            };
            let Some(mut stdin) = child.stdin.take() else {
                hub.flv_relay_active.store(false, Ordering::Release);
                return;
            };
            let Some(mut stdout) = child.stdout.take() else {
                hub.flv_relay_active.store(false, Ordering::Release);
                return;
            };

            let reader_hub = hub.clone();
            let reader_task = tokio::spawn(async move {
                let mut parser = FlvByteStreamParser::default();
                let mut buf = [0u8; 32 * 1024];
                loop {
                    match stdout.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            for (tag_type, ts_ms, payload) in parser.push(&buf[..n]) {
                                reader_hub.push_flv_tag(tag_type, ts_ms, &payload);
                            }
                        }
                    }
                }
            });

            let _ = stdin.write_all(&init_bytes).await;
            for c in backlog {
                if stdin.write_all(&c.data).await.is_err() {
                    break;
                }
            }

            loop {
                tokio::select! {
                    _ = gen_rx.changed() => break,
                    res = chunk_rx.recv() => {
                        match res {
                            Ok(item) => {
                                if item.seq <= last_seq {
                                    continue;
                                }
                                last_seq = item.seq;
                                if stdin.write_all(&item.data).await.is_err() {
                                    break;
                                }
                            }
                            Err(broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(broadcast::error::RecvError::Closed) => break,
                        }
                    }
                }
            }

            drop(stdin);
            let _ = child.kill().await;
            reader_task.abort();
            hub.flv_relay_active.store(false, Ordering::Release);
        });

        let mut guard = self.flv_relay_task.lock().await;
        if let Some(prev) = guard.replace(handle) {
            prev.abort();
        }
    }

    /// 停止按需 HTTP-FLV 后台转封装任务。
    pub async fn stop_flv_relay(&self) {
        self.flv_relay_active.store(false, Ordering::Release);
        let mut guard = self.flv_relay_task.lock().await;
        if let Some(handle) = guard.take() {
            handle.abort();
        }
    }

    /// 获取 LL-HLS 播放列表（支持 RFC 8216bis `_HLS_msn` + `_HLS_part` 阻塞式重载）。
    pub async fn llhls_playlist(&self, req_msn: Option<u64>, req_part: Option<usize>) -> Option<String> {
        let deadline = Instant::now() + Duration::from_millis(2500);
        loop {
            let (ready, playlist) = if let Ok(st) = self.media.read() {
                let (cur_msn, cur_parts) = st.llhls_latest_cursor();
                let satisfied = match req_msn {
                    Some(want_msn) => {
                        cur_msn > want_msn
                            || (cur_msn == want_msn && cur_parts > req_part.unwrap_or(0))
                    }
                    None => true,
                };
                (satisfied, st.render_llhls_playlist())
            } else {
                (true, None)
            };
            if ready && playlist.is_some() {
                return playlist;
            }
            let now = Instant::now();
            if now >= deadline || self.current.read().await.is_none() {
                return playlist;
            }
            let _ = tokio::time::timeout(deadline - now, self.llhls_notify.notified()).await;
        }
    }

    /// 获取 LL-HLS 分片资产（支持对预加载提示 `part_<next>.m4s` 短暂等待至到达）。
    pub async fn llhls_asset(&self, name: &str) -> Option<(Vec<u8>, &'static str)> {
        let deadline = Instant::now() + Duration::from_millis(2000);
        loop {
            if let Ok(st) = self.media.read() {
                if let Some(found) = st.llhls_get_asset(name) {
                    return Some(found);
                }
                // 仅当请求的是即将生成的下一个 Preload Hint part 时才阻塞等待
                let is_future_part = name
                    .strip_prefix("part_")
                    .and_then(|s| s.strip_suffix(".m4s"))
                    .and_then(|s| s.parse::<u64>().ok())
                    .is_some_and(|seq| seq >= st.llhls_next_part_seq && seq <= st.llhls_next_part_seq + 2);
                if !is_future_part {
                    return None;
                }
            } else {
                return None;
            }
            let now = Instant::now();
            if now >= deadline || self.current.read().await.is_none() {
                return None;
            }
            let _ = tokio::time::timeout(deadline - now, self.llhls_notify.notified()).await;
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
    /// 实时更新当前进行中直播的自定义简介，返回更新后的简介文本。若当前未开播返回 `None`。
    pub async fn update_description(&self, description: String) -> Option<String> {
        let clean = description.trim().chars().take(160).collect::<String>();
        let mut cur = self.current.write().await;
        if let Some(ref mut sess) = *cur {
            sess.description = clean.clone();
            Some(clean)
        } else {
            None
        }
    }

    pub async fn push_chat(&self, username: String, content: String) -> Option<LiveChatMessage> {
        self.push_chat_with_color(username, content, None).await
    }

    /// 写入并广播一条带可选自定义颜色的实时弹幕。
    pub async fn push_chat_with_color(
        &self,
        username: String,
        content: String,
        color: Option<String>,
    ) -> Option<LiveChatMessage> {
        let clean_content = content.trim().chars().take(300).collect::<String>();
        if clean_content.is_empty() {
            return None;
        }
        let clean_user = {
            let u = username.trim().chars().take(40).collect::<String>();
            if u.is_empty() { "匿名观众".to_string() } else { u }
        };
        let clean_color = sanitize_chat_color(color.as_deref());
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
            color: clean_color,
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

impl LiveHub {
    /// 完成一次观众端 WebRTC WHEP Offer -> Answer 协商（默认自动模式）。
    pub async fn negotiate_whep_offer(
        &self,
        offer_sdp: String,
        has_video: bool,
        has_audio: bool,
    ) -> Result<String, (StatusCode, String)> {
        self.negotiate_whep_offer_with_route(offer_sdp, has_video, has_audio, None)
            .await
            .map(|(sdp, _)| sdp)
    }

    /// 按指定路由（`deck_direct` / `server_direct` / `server_frp` / `auto`）完成 WebRTC WHEP 协商。
    pub async fn negotiate_whep_offer_with_route(
        &self,
        offer_sdp: String,
        has_video: bool,
        has_audio: bool,
        route: Option<&str>,
    ) -> Result<(String, &'static str), (StatusCode, String)> {
        if offer_sdp.trim().is_empty() {
            return Err((StatusCode::BAD_REQUEST, "缺少 SDP Offer".into()));
        }

        let route_key = route.unwrap_or("auto").trim();
        if route_key == "deck_direct" {
            let ans = self.request_deck_whep(offer_sdp).await?;
            let cands = ans.lines().filter(|l| l.starts_with("a=candidate:")).count();
            crate::logger::info(format!(
                "[DirectDeck] WHEP 协商成功 (SDP={}B, 候选={})",
                ans.len(),
                cands
            ));
            return Ok((ans, "deck_direct"));
        }

        if route_key == "server_frp" {
            return Err((
                StatusCode::SERVICE_UNAVAILABLE,
                "服务端未启用独立内网穿透通道".into(),
            ));
        }

        let mut media_engine = MediaEngine::default();
        register_live_codecs(&mut media_engine).map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("注册 WebRTC 编解码器失败: {}", e),
            )
        })?;
        let registry = Registry::new();
        let registry = register_default_interceptors(registry, &mut media_engine).map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "初始化 WebRTC 拦截器失败".into(),
            )
        })?;
        let setting_engine = build_live_setting_engine(cfg!(test));
        let api = APIBuilder::new()
            .with_media_engine(media_engine)
            .with_interceptor_registry(registry)
            .with_setting_engine(setting_engine)
            .build();

        let pc = Arc::new(
            api.new_peer_connection(RTCConfiguration::default())
                .await
                .map_err(|e| {
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        format!("创建 PeerConnection 失败: {}", e),
                    )
                })?,
        );

        if let Ok(mut g) = self.webrtc_server_ice.write() {
            *g = "New".to_string();
        }
        if let Ok(mut g) = self.webrtc_server_dtls.write() {
            *g = "New".to_string();
        }
        if let Ok(mut g) = self.webrtc_server_pc.write() {
            *g = "New".to_string();
        }

        if has_video {
            match pc
                .add_track(Arc::clone(&self.webrtc_video) as Arc<dyn TrackLocal + Send + Sync>)
                .await
            {
                Ok(sender) => {
                    tokio::spawn(async move {
                        let mut rtcp_buf = vec![0u8; 1500];
                        while sender.read(&mut rtcp_buf).await.is_ok() {}
                    });
                }
                Err(e) => {
                    crate::logger::warn(format!("[WebRTC] 绑定视频轨道失败: {}", e));
                }
            }
        }
        if has_audio {
            match pc
                .add_track(Arc::clone(&self.webrtc_audio) as Arc<dyn TrackLocal + Send + Sync>)
                .await
            {
                Ok(sender) => {
                    tokio::spawn(async move {
                        let mut rtcp_buf = vec![0u8; 1500];
                        while sender.read(&mut rtcp_buf).await.is_ok() {}
                    });
                }
                Err(e) => {
                    crate::logger::warn(format!("[WebRTC] 绑定音频轨道失败: {}", e));
                }
            }
        }

        let ice_state_ref = Arc::clone(&self.webrtc_server_ice);
        pc.on_ice_connection_state_change(Box::new(move |s: RTCIceConnectionState| {
            let ice_ref = Arc::clone(&ice_state_ref);
            Box::pin(async move {
                let label = format!("{:?}", s);
                if let Ok(mut g) = ice_ref.write() {
                    *g = label.clone();
                }
                crate::logger::info(format!("[WebRTC] ICE 状态 -> {}", label));
            })
        }));

        pc.sctp()
            .transport()
            .ice_transport()
            .on_selected_candidate_pair_change(Box::new(move |pair| {
                Box::pin(async move {
                    crate::logger::info(format!("[WebRTC] ICE 选中候选对 -> {}", pair));
                })
            }));

        let dtls_state_ref = Arc::clone(&self.webrtc_server_dtls);
        pc.sctp()
            .transport()
            .on_state_change(Box::new(move |s: RTCDtlsTransportState| {
                let dtls_ref = Arc::clone(&dtls_state_ref);
                Box::pin(async move {
                    let label = format!("{:?}", s);
                    if let Ok(mut g) = dtls_ref.write() {
                        *g = label.clone();
                    }
                    if matches!(s, RTCDtlsTransportState::Failed) {
                        crate::logger::warn(format!("[WebRTC] DTLS 状态 -> {}", label));
                    } else {
                        crate::logger::info(format!("[WebRTC] DTLS 状态 -> {}", label));
                    }
                })
            }));

        let pc_weak = Arc::downgrade(&pc);
        let pc_state_ref = Arc::clone(&self.webrtc_server_pc);
        pc.on_peer_connection_state_change(Box::new(move |s: RTCPeerConnectionState| {
            let pc_w = pc_weak.clone();
            let pc_ref = Arc::clone(&pc_state_ref);
            Box::pin(async move {
                let label = format!("{:?}", s);
                if let Ok(mut g) = pc_ref.write() {
                    *g = label.clone();
                }
                if matches!(s, RTCPeerConnectionState::Failed) {
                    crate::logger::warn(format!("[WebRTC] PeerConnection 状态 -> {}", label));
                    if let Some(p) = pc_w.upgrade() {
                        tokio::spawn(async move {
                            let _ = tokio::time::timeout(Duration::from_millis(500), p.close()).await;
                        });
                    }
                } else if matches!(s, RTCPeerConnectionState::Closed) {
                    crate::logger::info(format!("[WebRTC] PeerConnection 状态 -> {}", label));
                } else {
                    crate::logger::info(format!("[WebRTC] PeerConnection 状态 -> {}", label));
                }
            })
        }));

        let offer = RTCSessionDescription::offer(offer_sdp).map_err(|e| {
            (
                StatusCode::BAD_REQUEST,
                format!("无效的 SDP Offer: {}", e),
            )
        })?;
        if let Err(e) = pc.set_remote_description(offer).await {
            let _ = pc.close().await;
            return Err((
                StatusCode::BAD_REQUEST,
                format!("设置远端 SDP 失败: {}", e),
            ));
        }

        let answer = match pc.create_answer(None).await {
            Ok(a) => a,
            Err(e) => {
                let _ = pc.close().await;
                return Err((
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("生成 SDP Answer 失败: {}", e),
                ));
            }
        };
        let mut gather_complete = pc.gathering_complete_promise().await;
        if let Err(e) = pc.set_local_description(answer).await {
            let _ = pc.close().await;
            return Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("设置本地 SDP 失败: {}", e),
            ));
        }
        let _ = tokio::time::timeout(Duration::from_millis(600), gather_complete.recv()).await;

        let Some(local_desc) = pc.local_description().await else {
            let _ = pc.close().await;
            return Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                "无法获取本地 ICE SDP".into(),
            ));
        };

        {
            let mut peers = self.webrtc_peers.lock().await;
            peers.retain(|p| {
                !matches!(
                    p.connection_state(),
                    RTCPeerConnectionState::Closed | RTCPeerConnectionState::Failed
                )
            });
            peers.push(pc);
        }

        Ok((local_desc.sdp, "server_direct"))
    }
}

/// WebRTC WHEP 信令接口：`POST /api/live/whep`（支持 `deck_direct` / `server_direct` / `server_frp` / `auto` 路由协商）。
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
        Err((status, error)) => (status, Json(serde_json::json!({ "error": error }))).into_response(),
    }
}

/// 访客观看直播流与实时评论 WebSocket：`/ws/live`（支持 `?mode=preview` 主页预览与 `?mode=chat` 纯弹幕模式）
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
    ws.on_upgrade(move |socket| {
        handle_viewer_socket(socket, state, current_user, client_ip, is_preview, chat_only)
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
    if !is_preview {
        hub.viewers.fetch_add(1, Ordering::Relaxed);
    }
    let mut session_gen_rx = hub.subscribe_session_gen();
    if hub.current.read().await.is_none() {
        let _ = socket
            .send(Message::Text(r#"{"type":"live_ended"}"#.to_string()))
            .await;
        let _ = socket.send(Message::Close(None)).await;
        if !is_preview {
            hub.viewers.fetch_sub(1, Ordering::Relaxed);
        }
        return;
    }
    let mut chunk_rx = hub.chunk_tx.subscribe();
    let mut chat_rx = hub.chat_tx.subscribe();

    // 1. 非纯弹幕模式：仅 Deck 推流按需启动源站穿透兜底流（OBS 推流已有独立 fMP4 管道），并原子获取 MSE 初始化头与分片快照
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
            changed = session_gen_rx.changed() => {
                if changed.is_err() || hub.current.read().await.is_none() {
                    let _ = tokio::time::timeout(
                        Duration::from_secs(2),
                        socket.send(Message::Text(r#"{"type":"live_ended"}"#.to_string())),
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
                                    let _ = socket.send(Message::Text(payload.to_string())).await;
                                    continue;
                                }
                                let spam_key = current_user
                                    .as_ref()
                                    .map(|u| format!("u:{}", u.id))
                                    .unwrap_or_else(|| format!("ip:{}", client_ip));
                                if let Err((until, newly_triggered)) = hub.check_and_record_chat(&spam_key, Some(&client_ip)) {
                                    if newly_triggered {
                                        if let Some(ref u) = current_user {
                                            crate::db::set_user_mute_until(&state.pool, &u.id, until).await;
                                        }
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
                                    let _ = socket.send(Message::Text(payload.to_string())).await;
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

    if !is_preview {
        hub.viewers.fetch_sub(1, Ordering::Relaxed);
    }
}

/// 从原始 RFC 6184 H.264 RTP 包中提取 `(payload_type, SPS, PPS)`（支持单 NAL 与 STAP-A 聚合包）。
pub fn extract_h264_sps_pps_from_rtp(rtp: &[u8]) -> (Option<u8>, Option<Vec<u8>>, Option<Vec<u8>>) {
    if rtp.len() < 12 || ((rtp[0] >> 6) & 0x03) != 2 {
        return (None, None, None);
    }
    let padding = (rtp[0] & 0x20) != 0;
    let extension = (rtp[0] & 0x10) != 0;
    let cc = (rtp[0] & 0x0F) as usize;
    let pt = rtp[1] & 0x7F;
    let mut offset = 12 + cc * 4;
    if extension {
        if offset + 4 > rtp.len() {
            return (Some(pt), None, None);
        }
        let ext_words = u16::from_be_bytes([rtp[offset + 2], rtp[offset + 3]]) as usize;
        offset += 4 + ext_words * 4;
    }
    let end = if padding {
        let pad = *rtp.last().unwrap_or(&0) as usize;
        rtp.len().saturating_sub(pad)
    } else {
        rtp.len()
    };
    if offset >= end {
        return (Some(pt), None, None);
    }
    let payload = &rtp[offset..end];
    let nal_type = payload[0] & 0x1F;
    let mut sps = None;
    let mut pps = None;
    match nal_type {
        7 => sps = Some(payload.to_vec()),
        8 => pps = Some(payload.to_vec()),
        24 => {
            // STAP-A 聚合包：[1B header][2B len][NAL]...
            let mut pos = 1usize;
            while pos + 2 <= payload.len() {
                let sz = u16::from_be_bytes([payload[pos], payload[pos + 1]]) as usize;
                pos += 2;
                if sz == 0 || pos + sz > payload.len() {
                    break;
                }
                let nal = &payload[pos..pos + sz];
                match nal[0] & 0x1F {
                    7 => sps = Some(nal.to_vec()),
                    8 => pps = Some(nal.to_vec()),
                    _ => {}
                }
                pos += sz;
            }
        }
        _ => {}
    }
    (Some(pt), sps, pps)
}

/// 探测一对空闲的本机回环偶数 UDP 端口 `(P, P+1)`（供 `ffmpeg` RTP/RTCP 绑定，避免冲突）。
fn pick_even_udp_port(exclude: Option<u16>) -> Option<u16> {
    for _ in 0..32 {
        let probe = UdpSocket::bind("127.0.0.1:0").ok()?;
        let raw = probe.local_addr().ok()?.port();
        drop(probe);
        let even = if raw % 2 == 0 { raw } else { raw.saturating_add(1) };
        if even < 1024 || even >= 65534 {
            continue;
        }
        if let Some(ex) = exclude {
            if even == ex || even == ex.saturating_add(1) || even.saturating_add(1) == ex {
                continue;
            }
        }
        if let (Ok(s1), Ok(s2)) = (
            UdpSocket::bind(SocketAddr::from(([127, 0, 0, 1], even))),
            UdpSocket::bind(SocketAddr::from(([127, 0, 0, 1], even + 1))),
        ) {
            drop(s1);
            drop(s2);
            return Some(even);
        }
    }
    UdpSocket::bind("127.0.0.1:0")
        .ok()
        .and_then(|s| s.local_addr().ok().map(|a| a.port()))
}

/// 生成供源站穿透兜底 `ffmpeg` 直连读取的本机回环 RTP SDP（携带真实 H.264 `sprop-parameter-sets`）。
pub fn build_origin_relay_sdp(
    video_port: Option<u16>,
    video_pt: u8,
    sps: Option<&[u8]>,
    pps: Option<&[u8]>,
    audio_port: Option<u16>,
    audio_pt: u8,
) -> String {
    let mut sdp = String::from(
        "v=0\r\n\
o=- 0 0 IN IP4 127.0.0.1\r\n\
s=sanctuary-origin-relay\r\n\
c=IN IP4 127.0.0.1\r\n\
t=0 0\r\n",
    );
    if let Some(vp) = video_port {
        sdp.push_str(&format!(
            "m=video {vp} RTP/AVP {video_pt}\r\n\
a=rtpmap:{video_pt} H264/90000\r\n"
        ));
        if let (Some(s), Some(p)) = (sps, pps) {
            sdp.push_str(&format!(
                "a=fmtp:{video_pt} packetization-mode=1; sprop-parameter-sets={},{}\r\n",
                BASE64.encode(s),
                BASE64.encode(p)
            ));
        } else {
            sdp.push_str(&format!("a=fmtp:{video_pt} packetization-mode=1\r\n"));
        }
    }
    if let Some(ap) = audio_port {
        sdp.push_str(&format!(
            "m=audio {ap} RTP/AVP {audio_pt}\r\n\
a=rtpmap:{audio_pt} opus/48000/2\r\n\
a=fmtp:{audio_pt} minptime=10;useinbandfec=1\r\n"
        ));
    }
    sdp
}

/// 构造源站端口（`/ws/live`）fMP4 兜底转封装（阶段 1：本机回环 UDP RTP + SDP）的 `ffmpeg` 参数：
/// - 通过 `-protocol_whitelist file,udp,rtp -localaddr 127.0.0.1 -reorder_queue_size 0 -i <sdp>`
///   直接读取本机回环 RTP 流（零 MediaMTX 依赖），配合 SDP 内真实 `sprop-parameter-sets` 与 `delay_moov`
///   实现首包即解析分辨率并输出合法 `moov(avcC)`；
/// - 视频轨道零重编码（`-c:v copy`），保留原始画质与 BT.709 色彩且几乎不占 CPU；
/// - 音频轨道将 Opus 转为 AAC 48kHz 立体声，保证桌面端与移动端浏览器 MSE 通用解码。
pub fn build_origin_relay_ffmpeg_args(
    sdp_path: &str,
    has_video: bool,
    has_audio: bool,
) -> Vec<String> {
    let mut args = vec![
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "warning".to_string(),
        "-fflags".to_string(),
        "+genpts+discardcorrupt".to_string(),
        "-flags".to_string(),
        "low_delay".to_string(),
        "-analyzeduration".to_string(),
        "2000000".to_string(),
        "-probesize".to_string(),
        "2000000".to_string(),
        "-protocol_whitelist".to_string(),
        "file,udp,rtp".to_string(),
        "-localaddr".to_string(),
        "127.0.0.1".to_string(),
        "-reorder_queue_size".to_string(),
        "0".to_string(),
        "-i".to_string(),
        sdp_path.to_string(),
    ];
    if has_video {
        args.extend([
            "-map".to_string(),
            "0:v:0?".to_string(),
            "-c:v".to_string(),
            "copy".to_string(),
        ]);
    } else {
        args.push("-vn".to_string());
    }
    if has_audio {
        args.extend([
            "-map".to_string(),
            "0:a:0?".to_string(),
            "-c:a".to_string(),
            "aac".to_string(),
            "-ar".to_string(),
            "48000".to_string(),
            "-ac".to_string(),
            "2".to_string(),
            "-b:a".to_string(),
            "96k".to_string(),
        ]);
    } else {
        args.push("-an".to_string());
    }
    args.extend([
        "-avoid_negative_ts".to_string(),
        "make_zero".to_string(),
        "-max_interleave_delta".to_string(),
        "200000".to_string(),
        "-movflags".to_string(),
        "empty_moov+default_base_moof+delay_moov".to_string(),
        "-frag_duration".to_string(),
        "80000".to_string(),
        "-flush_packets".to_string(),
        "1".to_string(),
        "-f".to_string(),
        "mp4".to_string(),
        "pipe:1".to_string(),
    ]);
    args
}

/// 构造阶段 2（零 UDP 裸 H.264 Annex-B 管道直喂）的 `ffmpeg` 参数：
/// 直接从标准输入 `pipe:0` 读取纯 Rust RFC 6184 解包出的 H.264 Annex-B 裸流，
/// 使用墙钟时间戳并零重编码封装为低延迟 fMP4，彻底绕开本机 UDP/SDP 绑定与音轨互锁问题。
pub fn build_origin_relay_h264_pipe_args() -> Vec<String> {
    vec![
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "warning".to_string(),
        "-use_wallclock_as_timestamps".to_string(),
        "1".to_string(),
        "-fflags".to_string(),
        "+genpts+discardcorrupt".to_string(),
        "-flags".to_string(),
        "low_delay".to_string(),
        "-f".to_string(),
        "h264".to_string(),
        "-i".to_string(),
        "pipe:0".to_string(),
        "-c:v".to_string(),
        "copy".to_string(),
        "-an".to_string(),
        "-avoid_negative_ts".to_string(),
        "make_zero".to_string(),
        "-movflags".to_string(),
        "empty_moov+default_base_moof+delay_moov".to_string(),
        "-frag_duration".to_string(),
        "80000".to_string(),
        "-flush_packets".to_string(),
        "1".to_string(),
        "-f".to_string(),
        "mp4".to_string(),
        "pipe:1".to_string(),
    ]
}

/// 将单个 FLV Tag（类型 + 32 位毫秒时间戳 + 载荷）编码为标准 FLV 字节块（含末尾 4 字节 PreviousTagSize）。
pub fn encode_flv_tag(tag_type: u8, timestamp_ms: u32, payload: &[u8]) -> Vec<u8> {
    let data_size = payload.len() as u32;
    let mut out = Vec::with_capacity(11 + payload.len() + 4);
    out.push(tag_type);
    out.push(((data_size >> 16) & 0xFF) as u8);
    out.push(((data_size >> 8) & 0xFF) as u8);
    out.push((data_size & 0xFF) as u8);
    out.push(((timestamp_ms >> 16) & 0xFF) as u8);
    out.push(((timestamp_ms >> 8) & 0xFF) as u8);
    out.push((timestamp_ms & 0xFF) as u8);
    out.push(((timestamp_ms >> 24) & 0xFF) as u8);
    out.extend_from_slice(&[0x00, 0x00, 0x00]); // StreamID = 0
    out.extend_from_slice(payload);
    let prev_tag_size = 11 + data_size;
    out.extend_from_slice(&prev_tag_size.to_be_bytes());
    out
}

/// 流式 FLV 字节解析器（用于解析 `ffmpeg -f flv pipe:1` 输出并喂入 `LiveHub::push_flv_tag`）。
#[derive(Default)]
struct FlvByteStreamParser {
    buf: Vec<u8>,
    header_parsed: bool,
}

impl FlvByteStreamParser {
    fn push(&mut self, data: &[u8]) -> Vec<(u8, u32, Vec<u8>)> {
        self.buf.extend_from_slice(data);
        let mut tags = Vec::new();
        if !self.header_parsed {
            if self.buf.len() < 13 {
                return tags;
            }
            if &self.buf[0..3] == b"FLV" {
                let data_offset = u32::from_be_bytes([
                    self.buf[5],
                    self.buf[6],
                    self.buf[7],
                    self.buf[8],
                ]) as usize;
                let skip = data_offset.saturating_add(4);
                if self.buf.len() < skip {
                    return tags;
                }
                self.buf.drain(..skip);
                self.header_parsed = true;
            } else {
                self.buf.clear();
                return tags;
            }
        }
        loop {
            if self.buf.len() < 11 {
                break;
            }
            let tag_type = self.buf[0];
            let data_size = ((self.buf[1] as usize) << 16)
                | ((self.buf[2] as usize) << 8)
                | (self.buf[3] as usize);
            let total = 11 + data_size + 4;
            if data_size > 8 * 1024 * 1024 {
                self.buf.clear();
                break;
            }
            if self.buf.len() < total {
                break;
            }
            let ts_low = ((self.buf[4] as u32) << 16)
                | ((self.buf[5] as u32) << 8)
                | (self.buf[6] as u32);
            let ts_ext = (self.buf[7] as u32) << 24;
            let ts_ms = ts_low | ts_ext;
            let payload = self.buf[11..11 + data_size].to_vec();
            self.buf.drain(..total);
            tags.push((tag_type, ts_ms, payload));
        }
        tags
    }
}

/// `GET /api/live/flv` — HTTP-FLV 低延迟持续流式分发（供桌面端/Android MSE `SanctuaryFlvPlayer` 兜底播放）。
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

    // 若非原生 RTMP FLV 推流，则按需启动零重编码 fMP4 -> FLV 转封装
    if sess.ingest_source != "obs_rtmp" {
        state.live.ensure_flv_relay_started().await;
    }

    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(64);
    let hub = state.live.clone();
    tokio::spawn(async move {
        let mut gen_rx = hub.subscribe_session_gen();
        let mut flv_rx = hub.flv_tx.subscribe();

        // 等待首帧编解码序列头（最长 4 秒，避免仅收到 onMetaData 时提前发送导致缺 avcC）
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
        if !sent_header {
            if tx.send(Ok(Bytes::from_static(&FLV_HEADER_BYTES))).await.is_err() {
                return;
            }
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

/// `GET /api/live/hls/index.m3u8` — 纯内存 LL-HLS 播放列表（供 iOS / Safari 自动降级播放）。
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
                (header::CONTENT_TYPE, "application/vnd.apple.mpegurl; charset=utf-8"),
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

/// `GET /api/live/hls/:name` — 提供 LL-HLS `init.mp4`、`seg_<msn>.m4s`、`part_<seq>.m4s` 分片资产。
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn h264_rtp_depayloader_handles_single_nal_stap_a_and_fu_a() {
        let mut depay = H264RtpDepayloader::default();
        let hdr = |seq: u16| -> Vec<u8> {
            vec![
                0x80, 96, (seq >> 8) as u8, (seq & 0xFF) as u8,
                0, 0, 0, 1, 0, 0, 0, 1,
            ]
        };

        // 1. Single NAL (SPS)
        let mut p1 = hdr(1);
        p1.extend_from_slice(&[0x67, 0x42, 0xC0, 0x1F]);
        assert_eq!(depay.push_rtp(&p1), vec![0, 0, 0, 1, 0x67, 0x42, 0xC0, 0x1F]);

        // 2. STAP-A (SPS + PPS)
        let mut p2 = hdr(2);
        p2.push(24);
        p2.extend_from_slice(&2u16.to_be_bytes());
        p2.extend_from_slice(&[0x67, 0x42]);
        p2.extend_from_slice(&2u16.to_be_bytes());
        p2.extend_from_slice(&[0x68, 0xCE]);
        assert_eq!(
            depay.push_rtp(&p2),
            vec![0, 0, 0, 1, 0x67, 0x42, 0, 0, 0, 1, 0x68, 0xCE]
        );

        // 3. FU-A fragmented IDR (nal_ref_idc=3 => 0x60 | 28 = 0x7C, type=5)
        let mut f1 = hdr(3);
        f1.extend_from_slice(&[0x7C, 0x85, 0xAA, 0xBB]); // S=1, E=0
        assert!(depay.push_rtp(&f1).is_empty());
        let mut f2 = hdr(4);
        f2.extend_from_slice(&[0x7C, 0x05, 0xCC]); // S=0, E=0
        assert!(depay.push_rtp(&f2).is_empty());
        let mut f3 = hdr(5);
        f3.extend_from_slice(&[0x7C, 0x45, 0xDD]); // S=0, E=1
        assert_eq!(
            depay.push_rtp(&f3),
            vec![0, 0, 0, 1, 0x65, 0xAA, 0xBB, 0xCC, 0xDD]
        );

        // 4. FU-A with sequence gap should drop safely without corrupt output
        let mut g1 = hdr(10);
        g1.extend_from_slice(&[0x7C, 0x85, 0x11]);
        assert!(depay.push_rtp(&g1).is_empty());
        let mut g2 = hdr(12); // skipped seq 11
        g2.extend_from_slice(&[0x7C, 0x45, 0x22]);
        assert!(depay.push_rtp(&g2).is_empty());
    }

    #[test]
    fn origin_relay_h264_pipe_args_use_wallclock_and_zero_udp() {
        let args = build_origin_relay_h264_pipe_args();
        assert!(args.windows(2).any(|w| w == ["-use_wallclock_as_timestamps", "1"]));
        assert!(args.windows(2).any(|w| w == ["-f", "h264"]));
        assert!(args.windows(2).any(|w| w == ["-i", "pipe:0"]));
        assert!(args.windows(2).any(|w| w == ["-c:v", "copy"]));
        assert!(args.iter().any(|a| a == "-an"));
        assert_eq!(args.last().map(String::as_str), Some("pipe:1"));
    }

    #[test]
    fn extracts_h264_sps_and_pps_from_single_nal_and_stap_a_rtp() {
        let sps = [0x67u8, 0x42, 0xC0, 0x1F, 0xDA];
        let pps = [0x68u8, 0xCE, 0x3C, 0x80];
        let hdr = [0x80u8, 96, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1];

        let mut rtp_sps = hdr.to_vec();
        rtp_sps.extend_from_slice(&sps);
        assert_eq!(
            extract_h264_sps_pps_from_rtp(&rtp_sps),
            (Some(96), Some(sps.to_vec()), None)
        );

        let mut rtp_stap = hdr.to_vec();
        rtp_stap.push(24); // STAP-A
        rtp_stap.extend_from_slice(&(sps.len() as u16).to_be_bytes());
        rtp_stap.extend_from_slice(&sps);
        rtp_stap.extend_from_slice(&(pps.len() as u16).to_be_bytes());
        rtp_stap.extend_from_slice(&pps);
        assert_eq!(
            extract_h264_sps_pps_from_rtp(&rtp_stap),
            (Some(96), Some(sps.to_vec()), Some(pps.to_vec()))
        );
    }

    #[test]
    fn builds_origin_relay_sdp_with_sprop_parameter_sets() {
        let sdp = build_origin_relay_sdp(
            Some(50004),
            96,
            Some(&[0x67, 0x42, 0xC0, 0x1F]),
            Some(&[0x68, 0xCE, 0x3C, 0x80]),
            Some(50006),
            111,
        );
        assert!(sdp.contains("m=video 50004 RTP/AVP 96"));
        assert!(sdp.contains("sprop-parameter-sets=Z0LAH0,aM48gA==") || sdp.contains("sprop-parameter-sets="));
        assert!(sdp.contains("m=audio 50006 RTP/AVP 111"));
        let video_only = build_origin_relay_sdp(Some(50004), 96, None, None, None, 111);
        assert!(!video_only.contains("m=audio"));
    }

    #[test]
    fn origin_relay_ffmpeg_args_copy_video_and_transcode_audio_to_fmp4() {
        let args = build_origin_relay_ffmpeg_args("/tmp/relay.sdp", true, true);
        assert!(args.windows(2).any(|w| w == ["-protocol_whitelist", "file,udp,rtp"]));
        assert!(args.windows(2).any(|w| w == ["-i", "/tmp/relay.sdp"]));
        assert!(args.windows(2).any(|w| w == ["-fflags", "+genpts+discardcorrupt"]));
        assert!(args.windows(2).any(|w| w == ["-movflags", "empty_moov+default_base_moof+delay_moov"]));
        assert!(args.windows(2).any(|w| w == ["-c:v", "copy"]));
        assert!(args.windows(2).any(|w| w == ["-c:a", "aac"]));
        assert!(args.windows(2).any(|w| w == ["-f", "mp4"]));
        assert_eq!(args.last().map(String::as_str), Some("pipe:1"));

        let video_only = build_origin_relay_ffmpeg_args("/tmp/relay.sdp", true, false);
        assert!(video_only.iter().any(|a| a == "-an"));
        assert!(!video_only.iter().any(|a| a == "aac"));
    }

    fn make_mp4_box(btype: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let len = (8 + payload.len()) as u32;
        let mut out = Vec::with_capacity(len as usize);
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(btype);
        out.extend_from_slice(payload);
        out
    }

    #[tokio::test]
    async fn live_hub_routes_srtp_frames_to_webrtc_without_touching_mse_cache() {
        let hub = LiveHub::new();
        hub.start("test".into(), None).await;
        assert!(!hub.is_webrtc_active());
        let mut pkt = Vec::from(SRTP_FRAME_MAGIC.as_slice());
        pkt.push(SRTP_KIND_VIDEO);
        // 最小合法 12 字节 RTP 头部（V=2, PT=96, seq=1, ts=3000, ssrc=1）
        pkt.extend_from_slice(&[
            0x80, 96, 0x00, 0x01, 0x00, 0x00, 0x0B, 0xB8, 0x00, 0x00, 0x00, 0x01, 0x65,
        ]);
        hub.push_chunk_async(pkt).await;
        assert!(hub.is_webrtc_active());
        assert_eq!(hub.webrtc_packet_counts(), (1, 0));
        let (init, seg) = hub.bootstrap_media_chunks();
        assert!(init.is_none());
        assert!(seg.is_none());
    }

    #[tokio::test]
    async fn whep_negotiates_android_42001f_h264_and_opus_without_fmtp_mismatch() {
        use webrtc::{
            api::media_engine::MIME_TYPE_VP8,
            rtp_transceiver::{
                RTCRtpTransceiverInit,
                rtp_transceiver_direction::RTCRtpTransceiverDirection,
            },
        };

        let hub = LiveHub::new();
        let mut client_me = MediaEngine::default();
        // 模拟真实 Android Chrome Offer：同时包含 VP8、packetization-mode=0 和 packetization-mode=1 的 H.264 与 Opus
        client_me
            .register_codec(
                RTCRtpCodecParameters {
                    capability: RTCRtpCodecCapability {
                        mime_type: MIME_TYPE_VP8.to_owned(),
                        clock_rate: 90000,
                        channels: 0,
                        sdp_fmtp_line: "".to_owned(),
                        rtcp_feedback: vec![],
                    },
                    payload_type: 96,
                    ..Default::default()
                },
                RTPCodecType::Video,
            )
            .unwrap();
        client_me
            .register_codec(
                RTCRtpCodecParameters {
                    capability: RTCRtpCodecCapability {
                        mime_type: MIME_TYPE_H264.to_owned(),
                        clock_rate: 90000,
                        channels: 0,
                        sdp_fmtp_line:
                            "level-asymmetry-allowed=1;packetization-mode=0;profile-level-id=42001f"
                                .to_owned(),
                        rtcp_feedback: vec![],
                    },
                    payload_type: 127,
                    ..Default::default()
                },
                RTPCodecType::Video,
            )
            .unwrap();
        client_me
            .register_codec(
                RTCRtpCodecParameters {
                    capability: RTCRtpCodecCapability {
                        mime_type: MIME_TYPE_H264.to_owned(),
                        clock_rate: 90000,
                        channels: 0,
                        sdp_fmtp_line:
                            "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42001f"
                                .to_owned(),
                        rtcp_feedback: vec![],
                    },
                    payload_type: 102,
                    ..Default::default()
                },
                RTPCodecType::Video,
            )
            .unwrap();
        client_me
            .register_codec(
                RTCRtpCodecParameters {
                    capability: RTCRtpCodecCapability {
                        mime_type: MIME_TYPE_OPUS.to_owned(),
                        clock_rate: 48000,
                        channels: 2,
                        sdp_fmtp_line: "minptime=10;useinbandfec=1".to_owned(),
                        rtcp_feedback: vec![],
                    },
                    payload_type: 111,
                    ..Default::default()
                },
                RTPCodecType::Audio,
            )
            .unwrap();

        let client_api = APIBuilder::new().with_media_engine(client_me).build();
        let client_pc = client_api
            .new_peer_connection(RTCConfiguration::default())
            .await
            .unwrap();
        client_pc
            .add_transceiver_from_kind(
                RTPCodecType::Video,
                Some(RTCRtpTransceiverInit {
                    direction: RTCRtpTransceiverDirection::Recvonly,
                    send_encodings: vec![],
                }),
            )
            .await
            .unwrap();
        client_pc
            .add_transceiver_from_kind(
                RTPCodecType::Audio,
                Some(RTCRtpTransceiverInit {
                    direction: RTCRtpTransceiverDirection::Recvonly,
                    send_encodings: vec![],
                }),
            )
            .await
            .unwrap();
        let offer = client_pc.create_offer(None).await.unwrap();
        client_pc.set_local_description(offer.clone()).await.unwrap();

        let answer_sdp = hub
            .negotiate_whep_offer(offer.sdp, true, true)
            .await
            .expect("WHEP negotiation should succeed for Android 42001f H.264");
        assert!(
            answer_sdp.contains("m=video") && answer_sdp.contains("a=sendonly"),
            "Answer SDP missing sendonly video: {}",
            answer_sdp
        );
        assert!(
            answer_sdp.contains("H264/90000")
                && answer_sdp.contains("packetization-mode=1")
                && answer_sdp.contains("opus/48000"),
            "Answer SDP missing H264(pm=1)/Opus: {}",
            answer_sdp
        );
        assert!(
            !answer_sdp.contains("VP8") && !answer_sdp.contains("packetization-mode=0"),
            "Answer SDP should only negotiate H264 packetization-mode=1: {}",
            answer_sdp
        );
        // 确认服务端下发的双栈 IPv4/IPv6 候选均已过滤 VPN Fake-IP 与链路本地地址
        for line in answer_sdp.lines().filter(|l| l.starts_with("a=candidate:")) {
            let ip_str = line.split_whitespace().nth(4).unwrap_or("");
            let ip: IpAddr = ip_str
                .parse()
                .unwrap_or_else(|_| panic!("Answer SDP candidate should carry raw IP: {}", line));
            assert!(
                is_allowed_ice_ip(ip, true),
                "Answer SDP should filter disallowed candidate IP: {}",
                line
            );
        }
        // 确认浏览器可接受服务端 Answer SDP
        client_pc
            .set_remote_description(RTCSessionDescription::answer(answer_sdp).unwrap())
            .await
            .expect("client should accept server answer SDP");
        let _ = client_pc.close().await;
        hub.stop().await;
    }

    #[test]
    fn ice_filters_allow_dual_stack_and_reject_vpn_link_local_and_virtual_interfaces() {
        assert!(is_allowed_ice_interface("en0", false));
        assert!(is_allowed_ice_interface("eth0", false));
        assert!(!is_allowed_ice_interface("utun4", false));
        assert!(!is_allowed_ice_interface("awdl0", false));
        assert!(!is_allowed_ice_interface("llw0", false));
        assert!(!is_allowed_ice_interface("bridge0", false));
        assert!(!is_allowed_ice_interface("lo0", false));
        assert!(is_allowed_ice_interface("lo0", true));

        assert!(is_allowed_ice_ip("172.20.10.6".parse().unwrap(), false));
        assert!(is_allowed_ice_ip("192.168.1.20".parse().unwrap(), false));
        assert!(!is_allowed_ice_ip("198.18.0.1".parse().unwrap(), false));
        assert!(!is_allowed_ice_ip("169.254.12.34".parse().unwrap(), false));
        assert!(!is_allowed_ice_ip("127.0.0.1".parse().unwrap(), false));
        assert!(is_allowed_ice_ip("127.0.0.1".parse().unwrap(), true));
        assert!(is_allowed_ice_ip(
            "2409:8907:1d3c:383:149e:15b:16ce:7531".parse().unwrap(),
            false
        ));
        assert!(is_allowed_ice_ip("fd12:3456:789a::1".parse().unwrap(), false));
        assert!(!is_allowed_ice_ip("fe80::1".parse().unwrap(), false));
        assert!(!is_allowed_ice_ip("::1".parse().unwrap(), false));
        assert!(is_allowed_ice_ip("::1".parse().unwrap(), true));
        assert!(!is_allowed_ice_ip("::ffff:192.168.1.1".parse().unwrap(), false));
    }

    #[tokio::test]
    async fn whep_end_to_end_prflx_dtls_srtp_delivers_h264_rtp_packets() {
        use webrtc::rtp_transceiver::{
            RTCRtpTransceiverInit,
            rtp_transceiver_direction::RTCRtpTransceiverDirection,
        };

        if std::net::UdpSocket::bind("127.0.0.1:0").is_err() {
            // 受限沙箱禁用本地 UDP 端口绑定时跳过回环网络测试
            return;
        }

        let hub = LiveHub::new();
        hub.start("test".into(), None).await;
        let mut client_me = MediaEngine::default();
        register_live_codecs(&mut client_me).unwrap();
        let client_api = APIBuilder::new()
            .with_media_engine(client_me)
            .with_setting_engine(build_live_setting_engine(true))
            .build();
        let client_pc = client_api
            .new_peer_connection(RTCConfiguration::default())
            .await
            .unwrap();
        client_pc
            .add_transceiver_from_kind(
                RTPCodecType::Video,
                Some(RTCRtpTransceiverInit {
                    direction: RTCRtpTransceiverDirection::Recvonly,
                    send_encodings: vec![],
                }),
            )
            .await
            .unwrap();

        let (rx_tx, mut rx_rx) = tokio::sync::mpsc::channel::<usize>(4);
        client_pc.on_track(Box::new(move |track, _, _| {
            let tx = rx_tx.clone();
            Box::pin(async move {
                if let Ok((pkt, _)) = track.read_rtp().await {
                    let _ = tx.send(pkt.payload.len()).await;
                }
            })
        }));

        let offer = client_pc.create_offer(None).await.unwrap();
        client_pc.set_local_description(offer.clone()).await.unwrap();

        // 剥离 Offer 中的全部 a=candidate 行，模拟 HTTP 页面下浏览器只给 mDNS 候选导致服务端必须走 prflx 的真实场景
        let offer_no_cands: String = offer
            .sdp
            .lines()
            .filter(|l| !l.starts_with("a=candidate:"))
            .map(|l| format!("{}\r\n", l))
            .collect();

        let answer_sdp = hub
            .negotiate_whep_offer(offer_no_cands, true, false)
            .await
            .expect("WHEP negotiation with prflx-only offer should succeed");
        assert!(
            answer_sdp.contains("a=candidate:"),
            "Answer SDP should contain at least one IPv4 host candidate"
        );

        client_pc
            .set_remote_description(RTCSessionDescription::answer(answer_sdp).unwrap())
            .await
            .expect("client should accept answer SDP");

        // 持续推送 H.264 RTP 测试包，等待 ICE + DTLS + SRTP 建链完成并验证客户端真正收到 RTP 媒体包
        let mut received_bytes = None;
        for seq in 1u16..=80 {
            let mut frame = Vec::from(SRTP_FRAME_MAGIC.as_slice());
            frame.push(SRTP_KIND_VIDEO);
            let ts = (seq as u32) * 3000;
            frame.extend_from_slice(&[
                0x80,
                102,
                (seq >> 8) as u8,
                (seq & 0xFF) as u8,
                (ts >> 24) as u8,
                (ts >> 16) as u8,
                (ts >> 8) as u8,
                (ts & 0xFF) as u8,
                0x12,
                0x34,
                0x56,
                0x78,
                0x65,
                0x88,
                0x84,
                0x00,
            ]);
            hub.push_chunk_async(frame).await;
            if let Ok(n) = rx_rx.try_recv() {
                received_bytes = Some(n);
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        assert!(
            received_bytes.unwrap_or(0) > 0,
            "client did not receive SRTP video packet; server state={}, sent={:?}",
            hub.webrtc_server_state(),
            hub.webrtc_sent_counts()
        );
        assert!(
            hub.webrtc_sent_counts().0 > 0,
            "server webrtc_video_sent should be > 0"
        );
        let _ = client_pc.close().await;
        hub.stop().await;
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

    #[tokio::test]
    async fn live_hub_stop_notifies_session_gen_and_ignores_trailing_srtp_frames() {
        let hub = LiveHub::new();
        hub.start("test".into(), None).await;
        let mut gen_rx = hub.subscribe_session_gen();
        let before_gen = *gen_rx.borrow();

        let mut pkt = Vec::from(SRTP_FRAME_MAGIC.as_slice());
        pkt.push(SRTP_KIND_VIDEO);
        pkt.extend_from_slice(&[
            0x80, 96, 0x00, 0x01, 0x00, 0x00, 0x0B, 0xB8, 0x00, 0x00, 0x00, 0x01, 0x65,
        ]);
        hub.push_chunk_async(pkt.clone()).await;
        assert!(hub.is_webrtc_active());
        assert_eq!(hub.webrtc_packet_counts(), (1, 0));

        tokio::time::timeout(Duration::from_secs(1), hub.stop())
            .await
            .expect("LiveHub::stop should return promptly");
        assert!(hub.current.read().await.is_none());
        assert!(!hub.is_webrtc_active());
        assert!(gen_rx.has_changed().unwrap_or(false));
        assert_eq!(*gen_rx.borrow_and_update(), before_gen.wrapping_add(1));

        // 停播后残留的 SRTP 尾帧必须被丢弃，不能重新激活 webrtc_active 或计数
        hub.push_chunk_async(pkt).await;
        assert!(!hub.is_webrtc_active());
        assert_eq!(hub.webrtc_packet_counts(), (0, 0));
    }

    #[tokio::test]
    async fn live_hub_stop_closes_webrtc_peer_without_reentrant_deadlock() {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let hub = LiveHub::new();
        hub.start("webrtc-stop-test".into(), None).await;

        let mut media_engine = MediaEngine::default();
        register_live_codecs(&mut media_engine).expect("register codecs");
        let api = APIBuilder::new().with_media_engine(media_engine).build();
        let client_pc = api
            .new_peer_connection(RTCConfiguration::default())
            .await
            .expect("client pc");
        client_pc
            .add_transceiver_from_kind(
                webrtc::rtp_transceiver::rtp_codec::RTPCodecType::Video,
                None,
            )
            .await
            .expect("add video transceiver");
        let offer = client_pc.create_offer(None).await.expect("create offer");

        let (ans, route) = hub
            .negotiate_whep_offer_with_route(offer.sdp, true, false, Some("server_direct"))
            .await
            .expect("negotiate whep");
        assert_eq!(route, "server_direct");
        assert!(ans.contains("v=0"));

        tokio::time::timeout(Duration::from_secs(2), hub.stop())
            .await
            .expect("stop() must not deadlock when closing active WebRTC peers");
        assert!(hub.current.read().await.is_none());
        let _ = client_pc.close().await;
    }

    #[test]
    fn sanitize_chat_color_validates_hex_only() {
        assert_eq!(sanitize_chat_color(Some(" #ff6B6b ")), Some("#ff6b6b".into()));
        assert_eq!(sanitize_chat_color(Some("#ABC")), Some("#abc".into()));
        assert_eq!(sanitize_chat_color(Some("red")), None);
        assert_eq!(sanitize_chat_color(Some("#12345")), None);
        assert_eq!(sanitize_chat_color(Some("#zzzzzz")), None);
        assert_eq!(sanitize_chat_color(None), None);
    }

    #[tokio::test]
    async fn live_hub_description_and_colored_chat() {
        let hub = LiveHub::new();
        hub.start_with_tracks_and_desc("直播标题".into(), "初始简介".into(), None, true, true)
            .await;
        assert_eq!(
            hub.current.read().await.as_ref().map(|s| s.description.clone()),
            Some("初始简介".into())
        );

        let updated = hub.update_description("  新的直播简介 🎉  ".into()).await;
        assert_eq!(updated, Some("新的直播简介 🎉".into()));
        assert_eq!(
            hub.current.read().await.as_ref().map(|s| s.description.clone()),
            Some("新的直播简介 🎉".into())
        );

        let msg = hub
            .push_chat_with_color("观众A".into(), "你好🔥".into(), Some("#4DABF7".into()))
            .await
            .expect("chat message should be accepted");
        assert_eq!(msg.color.as_deref(), Some("#4dabf7"));

        let bad_color_msg = hub
            .push_chat_with_color("观众B".into(), "测试".into(), Some("javascript:alert(1)".into()))
            .await
            .expect("chat message with invalid color should still be accepted");
        assert_eq!(bad_color_msg.color, None);
    }

    #[tokio::test]
    async fn live_hub_request_quality_enforces_tier_rules_and_forwards_to_deck() {
        let hub = LiveHub::new();
        let (tx, mut rx) = mpsc::unbounded_channel();
        hub.register_deck_quality_sender(tx).await;

        hub.start_with_tracks_desc_and_source(
            "画质测试".into(),
            String::new(),
            None,
            true,
            true,
            1920,
            1080,
            60,
        )
        .await;

        // 合法低档位（720p < 1080p）与帧率归一化（44 -> 30, 50 -> 60）
        let (h, fps) = hub.request_quality(Some(720), 44).await.unwrap();
        assert_eq!((h, fps), (Some(720), 30));
        assert_eq!(rx.try_recv().unwrap(), (Some(720), 30));

        // 大于等于原画高度（1080p >= 1080p）自动归为原画 None
        let (h2, fps2) = hub.request_quality(Some(1080), 60).await.unwrap();
        assert_eq!((h2, fps2), (None, 60));
        assert_eq!(rx.try_recv().unwrap(), (None, 60));

        // 非法档位返回 400
        let err = hub.request_quality(Some(360), 30).await.unwrap_err();
        assert_eq!(err.0, StatusCode::BAD_REQUEST);

        // 原画 < 480p 时强制仅允许原画
        hub.start_with_tracks_desc_and_source(
            "小分辨率测试".into(),
            String::new(),
            None,
            true,
            false,
            640,
            360,
            30,
        )
        .await;
        let (h3, fps3) = hub.request_quality(Some(480), 30).await.unwrap();
        assert_eq!((h3, fps3), (None, 30));
    }

    #[tokio::test]
    async fn live_hub_request_quality_preserves_obs_flv_and_fmp4_headers() {
        let hub = LiveHub::new();
        hub.start_external_ingest("obs_rtmp", "OBS 直播".into(), String::new(), true, true)
            .await;
        // 写入 FLV AVC/AAC 序列头与 fMP4 init segment
        hub.push_flv_tag(9, 0, &[0x17, 0x00, 0x00, 0x00, 0x00, 0x01, 0x64, 0x00, 0x28]);
        hub.push_flv_tag(8, 0, &[0xAF, 0x00, 0x12, 0x10]);
        let mut fmp4 = make_mp4_box(b"ftyp", b"iso5\x00\x00\x00\x01");
        fmp4.extend_from_slice(&make_mp4_box(b"moov", b"avc1mp4a"));
        hub.push_chunk(fmp4);
        assert!(hub.flv_has_codec_header());
        assert!(hub.bootstrap_media_chunks().0.is_some());

        // 观众进房触发 request_quality 时不得清空 OBS 的 FLV/fMP4 头缓存
        let (h, fps) = hub.request_quality(Some(1080), 60).await.unwrap();
        assert_eq!((h, fps), (None, 30));
        assert!(hub.flv_has_codec_header());
        assert!(hub.bootstrap_media_chunks().0.is_some());
    }

    #[test]
    fn rtp_track_normalizer_bridges_ffmpeg_restart_monotonically() {
        let mut norm = RtpTrackNormalizer::new(90_000, 3_000);
        let mut p1 = RtpPacket::default();
        p1.header.sequence_number = 5000;
        p1.header.timestamp = 900_000;
        norm.normalize(&mut p1);
        assert_eq!((p1.header.sequence_number, p1.header.timestamp), (5000, 900_000));

        let mut p2 = RtpPacket::default();
        p2.header.sequence_number = 5001;
        p2.header.timestamp = 903_000;
        norm.normalize(&mut p2);
        assert_eq!((p2.header.sequence_number, p2.header.timestamp), (5001, 903_000));

        // 模拟清晰度切换重启 FFmpeg 后随机新序号/时间戳
        let mut p3 = RtpPacket::default();
        p3.header.sequence_number = 123;
        p3.header.timestamp = 12_345;
        norm.normalize(&mut p3);
        assert_eq!((p3.header.sequence_number, p3.header.timestamp), (5002, 906_000));

        let mut p4 = RtpPacket::default();
        p4.header.sequence_number = 124;
        p4.header.timestamp = 15_345;
        norm.normalize(&mut p4);
        assert_eq!((p4.header.sequence_number, p4.header.timestamp), (5003, 909_000));
    }

    #[test]
    fn flv_assembly_caches_seq_headers_resets_on_keyframe_and_roundtrips_parser() {
        let hub = LiveHub::new();
        // 写入 AVC 序列头与 AAC 序列头
        hub.push_flv_tag(9, 0, &[0x17, 0x00, 0x00, 0x00, 0x00, 0x01, 0x42, 0xC0, 0x1F]);
        hub.push_flv_tag(8, 0, &[0xAF, 0x00, 0x12, 0x10]);
        // 第一个 GOP（关键帧 + P 帧）
        hub.push_flv_tag(9, 33, &[0x17, 0x01, 0x00, 0x00, 0x00, 0xAA, 0xBB]);
        hub.push_flv_tag(9, 66, &[0x27, 0x01, 0x00, 0x00, 0x00, 0xCC, 0xDD]);
        let (prefix1, gop1, _) = hub.flv_bootstrap_snapshot();
        assert!(prefix1.starts_with(b"FLV"));
        assert_eq!(gop1.len(), 2);

        // 新的关键帧到来应清空旧 GOP 缓存
        hub.push_flv_tag(9, 1000, &[0x17, 0x01, 0x00, 0x00, 0x00, 0xEE, 0xFF]);
        let (prefix2, gop2, _) = hub.flv_bootstrap_snapshot();
        assert_eq!(gop2.len(), 1);

        // 用 FlvByteStreamParser 反向解析 prefix2 + gop2，确保 FLV 封装合法
        let mut stream = prefix2;
        for t in gop2 {
            stream.extend_from_slice(&t.data);
        }
        let mut parser = FlvByteStreamParser::default();
        let parsed = parser.push(&stream);
        assert_eq!(parsed.len(), 3); // AVC seq header + AAC seq header + keyframe
        assert_eq!(parsed[0].0, 9);
        assert_eq!(parsed[1].0, 8);
        assert_eq!(parsed[2].0, 9);
        assert_eq!(parsed[2].1, 1000);
    }

    #[test]
    fn llhls_assembly_renders_rfc8216bis_playlist_and_serves_assets() {
        let mut st = StreamAssemblyState::default();
        st.init_segment = b"ftyp_moov_dummy".to_vec();
        st.init_ready = true;
        st.push_fmp4_llhls_part(Arc::new(b"moof_mdat_0".to_vec()), true);
        st.push_fmp4_llhls_part(Arc::new(b"moof_mdat_1".to_vec()), false);

        let m3u8 = st.render_llhls_playlist().expect("应生成 LL-HLS 播放列表");
        assert!(m3u8.contains("#EXT-X-VERSION:9"));
        assert!(m3u8.contains("CAN-BLOCK-RELOAD=YES"));
        assert!(m3u8.contains("#EXT-X-MAP:URI=\"/api/live/hls/init.mp4\""));
        assert!(m3u8.contains("#EXT-X-PART:DURATION="));
        assert!(m3u8.contains("INDEPENDENT=YES"));
        assert!(m3u8.contains("#EXT-X-PRELOAD-HINT:TYPE=PART,URI=\"/api/live/hls/part_2.m4s\""));

        let (init, ct_init) = st.llhls_get_asset("init.mp4").expect("init.mp4");
        assert_eq!(ct_init, "video/mp4");
        assert_eq!(init, b"ftyp_moov_dummy");

        let (part0, ct_part) = st.llhls_get_asset("part_0.m4s").expect("part_0.m4s");
        assert_eq!(ct_part, "video/iso.segment");
        assert_eq!(part0, b"moof_mdat_0");
    }

    #[test]
    fn live_spam_guard_triggers_1m_2m_5m_thresholds_and_mutes_2h() {
        let hub = LiveHub::new();
        let t0 = 1_700_000_000i64;

        // 规则 1：每分钟 15 条触发 2 小时禁言
        for i in 0..14 {
            assert!(hub.check_and_record_chat_at("u:a", Some("10.0.0.1"), t0 + i).is_ok());
        }
        let err1 = hub.check_and_record_chat_at("u:a", Some("10.0.0.1"), t0 + 14).unwrap_err();
        assert_eq!(err1, (t0 + 14 + LIVE_SPAM_MUTE_SECS, true));
        // 禁言期内继续发言返回已禁言且不再重复触发
        let err1_again = hub.check_and_record_chat_at("u:a", Some("10.0.0.1"), t0 + 20).unwrap_err();
        assert_eq!(err1_again, (t0 + 14 + LIVE_SPAM_MUTE_SECS, false));

        // 规则 2：每 2 分钟 25 条触发（分布使任意 1 分钟内 <= 14 条）
        for i in 0..14 {
            assert!(hub.check_and_record_chat_at("u:b", Some("10.0.0.2"), t0 + i).is_ok());
        }
        for i in 0..10 {
            assert!(hub.check_and_record_chat_at("u:b", Some("10.0.0.2"), t0 + 80 + i).is_ok());
        }
        let err2 = hub.check_and_record_chat_at("u:b", Some("10.0.0.2"), t0 + 90).unwrap_err();
        assert_eq!(err2, (t0 + 90 + LIVE_SPAM_MUTE_SECS, true));

        // 规则 3：每 5 分钟 40 条触发（每分钟 10 条，2 分钟 20 条，第 4 个分钟第 10 条即总计第 40 条触发）
        for m in 0..3 {
            for i in 0..10 {
                assert!(hub.check_and_record_chat_at("u:c", Some("10.0.0.3"), t0 + m * 70 + i).is_ok());
            }
        }
        for i in 0..9 {
            assert!(hub.check_and_record_chat_at("u:c", Some("10.0.0.3"), t0 + 210 + i).is_ok());
        }
        let err3 = hub.check_and_record_chat_at("u:c", Some("10.0.0.3"), t0 + 219).unwrap_err();
        assert_eq!(err3, (t0 + 219 + LIVE_SPAM_MUTE_SECS, true));

        // 窗口过期后恢复正常计数
        for i in 0..14 {
            assert!(hub.check_and_record_chat_at("u:d", Some("10.0.0.4"), t0 + i).is_ok());
        }
        assert!(hub.check_and_record_chat_at("u:d", Some("10.0.0.4"), t0 + 350).is_ok());
    }
}
