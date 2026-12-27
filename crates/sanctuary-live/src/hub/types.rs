//! 直播引擎公共数据结构、常量与实时弹幕防刷屏状态。

use crate::runtime::LivePublicNet;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
};

/// `sanctuary-deck` 推送至 `/ws/deck` 的原始 RTP 帧前缀魔数：`b"SRTP"` + `track_kind(1=video, 2=audio)` + RTP 包体。
pub const SRTP_FRAME_MAGIC: &[u8; 4] = b"SRTP";
/// RTP 轨道类型：视频（H.264）。
pub const SRTP_KIND_VIDEO: u8 = 1;
/// RTP 轨道类型：音频（Opus）。
pub const SRTP_KIND_AUDIO: u8 = 2;

/// WebM EBML 文件头魔数（`0x1A45DFA3`），用于识别 WebM 流及检测新流重置。
pub(super) const WEBM_EBML_ID: [u8; 4] = [0x1A, 0x45, 0xDF, 0xA3];
/// WebM Cluster 元素魔数（`0x1F43B675`），用于划分初始化头与完整媒体 Cluster 边界。
pub(super) const WEBM_CLUSTER_ID: [u8; 4] = [0x1F, 0x43, 0xB6, 0x75];
/// 单个初始化头最大缓存字节数（512 KiB）。
pub(super) const MAX_INIT_SEGMENT_BYTES: usize = 512 * 1024;
/// 单个分片组装缓冲最大字节数（6 MiB，防止异常流耗尽内存）。
pub(super) const MAX_PENDING_BYTES: usize = 6 * 1024 * 1024;
/// 最近完整分片缓存总字节上限（3 MiB）。
pub(super) const MAX_CACHED_SEGMENTS_BYTES: usize = 3 * 1024 * 1024;
/// fMP4 按最近 1 个 GOP 缓存（每收到新的 IDR 关键帧自动清空旧分片，上限 16 个 80ms 分片）；WebM 最多保留 4 个 Cluster。
pub(super) const MAX_CACHED_FMP4_COUNT: usize = 16;
pub(super) const MAX_CACHED_WEBM_COUNT: usize = 4;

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


#[derive(Clone, Debug)]
pub(super) struct LiveNetworkState {
    pub(super) server_net: LivePublicNet,
    pub(super) deck_ipv4: Option<String>,
    pub(super) deck_ipv6: Option<String>,
    pub(super) deck_direct_port: u16,
    pub(super) deck_direct_ready: bool,
}

impl Default for LiveNetworkState {
    fn default() -> Self {
        Self {
            server_net: LivePublicNet::default(),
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
pub(super) enum StreamContainer {
    #[default]
    Unknown,
    Fmp4,
    Webm,
}

/// 标准 13 字节 FLV 文件头（含音频+视频标志位，PreviousTagSize0 = 0）。
pub const FLV_HEADER_BYTES: [u8; 13] = [
    b'F', b'L', b'V', 0x01, 0x05, 0x00, 0x00, 0x00, 0x09, 0x00, 0x00, 0x00, 0x00,
];

pub(super) const MAX_FLV_GOP_TAGS: usize = 360;
pub(super) const MAX_FLV_GOP_BYTES: usize = 4 * 1024 * 1024;
pub(super) const MAX_LLHLS_SEGMENTS: usize = 6;

/// 带单调递增序号的完整 FLV Tag（含 11 字节 Tag Header + Body + 4 字节 PreviousTagSize）。
#[derive(Clone, Debug)]
pub struct SequencedFlvTag {
    pub seq: u64,
    pub data: Arc<Vec<u8>>,
}

/// 直播间刷屏检测阈值：每 1 分钟 15 条、每 2 分钟 25 条、每 5 分钟 40 条。
pub const LIVE_SPAM_LIMIT_1M: usize = 15;
pub const LIVE_SPAM_LIMIT_2M: usize = 25;
pub const LIVE_SPAM_LIMIT_5M: usize = 40;
/// 触发直播间刷屏规则后的全站禁言时长（2 小时 = 7200 秒）。
pub const LIVE_SPAM_MUTE_SECS: i64 = 7200;
/// 直播间刷屏检测最多同时追踪的发言键数（防止高并发随机 IP/账号撑爆内存）。
pub const MAX_SPAM_TRACKED_KEYS: usize = 2048;
/// 直播间全站禁言 IP 表最大容量。
pub const MAX_MUTED_IPS: usize = 4096;
/// 单场直播服务端 WebRTC 并发观众 PeerConnection 上限（防内存与 UDP 句柄耗尽）。
pub const MAX_WEBRTC_PEERS: usize = 64;

#[derive(Default)]
pub(super) struct LiveChatSpamGuard {
    /// 按用户键（`u:<id>` 或 `ip:<addr>`）记录最近 5 分钟内的发言时间戳（秒）。
    pub(super) timestamps: HashMap<String, VecDeque<i64>>,
    /// 按 IP 记录触发全站禁言后的截止时间戳（秒）。
    pub(super) ip_muted_until: HashMap<String, i64>,
}

impl LiveChatSpamGuard {
    pub(super) fn prune_timestamps(&mut self, now: i64) {
        let cutoff = now - 300;
        self.timestamps.retain(|_, q| {
            while let Some(&front) = q.front() {
                if front < cutoff {
                    q.pop_front();
                } else {
                    break;
                }
            }
            !q.is_empty()
        });
        while self.timestamps.len() >= MAX_SPAM_TRACKED_KEYS {
            let oldest_key = self
                .timestamps
                .iter()
                .min_by_key(|(_, q)| q.back().copied().unwrap_or(i64::MIN))
                .map(|(k, _)| k.clone());
            match oldest_key {
                Some(k) => {
                    self.timestamps.remove(&k);
                }
                None => break,
            }
        }
    }

    pub(super) fn prune_muted_ips(&mut self, now: i64) {
        self.ip_muted_until.retain(|_, &mut until| until > now);
        while self.ip_muted_until.len() >= MAX_MUTED_IPS {
            let earliest_ip = self
                .ip_muted_until
                .iter()
                .min_by_key(|(_, until)| **until)
                .map(|(ip, _)| ip.clone());
            match earliest_ip {
                Some(ip) => {
                    self.ip_muted_until.remove(&ip);
                }
                None => break,
            }
        }
    }
}

pub fn format_mute_hhmmss(secs: i64) -> String {
    let s = secs.max(0);
    let h = s / 3600;
    let m = (s % 3600) / 60;
    let sec = s % 60;
    format!("{:02}:{:02}:{:02}", h, m, sec)
}

