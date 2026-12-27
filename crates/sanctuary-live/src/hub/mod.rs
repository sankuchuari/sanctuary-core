//! # 实时直播核心引擎（`hub`）
//!
//! 提供 [`LiveHub`] 状态管理、内置纯 Rust WebRTC WHEP 超低延迟分发、
//! fMP4/WebM 分片缓存、HTTP-FLV GOP 缓存、LL-HLS 滑动窗口以及实时弹幕防刷屏。


mod media_assembly;
mod origin_relay;
mod types;
mod webrtc_ice;

pub use media_assembly::{H264RtpDepayloader, encode_flv_tag, extract_h264_sps_pps_from_rtp};
pub use origin_relay::{
    build_origin_relay_ffmpeg_args, build_origin_relay_h264_pipe_args, build_origin_relay_sdp,
};
pub use types::{
    FLV_HEADER_BYTES, LIVE_SPAM_LIMIT_1M, LIVE_SPAM_LIMIT_2M, LIVE_SPAM_LIMIT_5M,
    LIVE_SPAM_MUTE_SECS, LiveChatMessage, LiveNetworkSnapshot, LiveSession, MAX_MUTED_IPS,
    MAX_SPAM_TRACKED_KEYS, MAX_WEBRTC_PEERS, SRTP_FRAME_MAGIC, SRTP_KIND_AUDIO, SRTP_KIND_VIDEO,
    SequencedCluster, SequencedFlvTag, format_mute_hhmmss, sanitize_chat_color,
};

use crate::runtime::{DefaultLiveHooks, LivePublicNet, LiveRuntimeHooks};
use media_assembly::{
    FlvAssemblyState, RtpTrackNormalizer, StreamAssemblyState, find_magic, find_webm_cluster,
    mp4_moof_is_video_keyframe, peek_mp4_box,
};
use origin_relay::OriginRelayFeeder;
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc, RwLock as StdRwLock,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{Mutex as TokioMutex, Notify, RwLock, broadcast, mpsc, oneshot, watch};
use types::{
    LiveChatSpamGuard, LiveNetworkState, MAX_CACHED_FMP4_COUNT, MAX_CACHED_WEBM_COUNT,
    MAX_INIT_SEGMENT_BYTES, MAX_PENDING_BYTES, StreamContainer, WEBM_CLUSTER_ID, WEBM_EBML_ID,
};
use webrtc::{
    peer_connection::RTCPeerConnection,
    rtp::packet::Packet as RtpPacket,
    track::track_local::{TrackLocalWriter, track_local_static_rtp::TrackLocalStaticRTP},
    util::Unmarshal,
};
use webrtc_ice::new_webrtc_tracks;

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
    #[allow(clippy::type_complexity)]
    deck_whep_tx: Arc<TokioMutex<Option<mpsc::UnboundedSender<(String, String)>>>>,
    /// 向当前已连接的 `sanctuary-deck` 下发自适应清晰度/帧率指令的通道（`(max_height, target_fps)`）。
    #[allow(clippy::type_complexity)]
    deck_quality_tx: Arc<TokioMutex<Option<mpsc::UnboundedSender<(Option<u32>, u32)>>>>,
    /// 等待 `sanctuary-deck` 回传 WHEP Answer 的挂起表。
    #[allow(clippy::type_complexity)]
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
    pub flv_tx: broadcast::Sender<SequencedFlvTag>,
    /// 按需启动的 fMP4 -> FLV 零重编码转封装后台任务（供 Deck/SRT 推流时的 HTTP-FLV 观众使用）。
    flv_relay_task: Arc<TokioMutex<Option<tokio::task::JoinHandle<()>>>>,
    /// 标记按需 FLV 转封装任务是否运行中。
    flv_relay_active: Arc<AtomicBool>,
    /// LL-HLS 新分片到达通知（驱动 RFC 8216bis 阻塞式播放列表重载与预加载提示）。
    llhls_notify: Arc<Notify>,
    /// 直播会话代际通知通道（每次停播自增，立即唤醒所有观众 WebSocket 与后台转封装任务退出）。
    session_gen: Arc<watch::Sender<u64>>,
    /// 当前活跃直播会话的单调递增 ID（开播、切换推流源或停播时均递增，用于防旧连接误杀新会话）。
    active_session_id: Arc<AtomicU64>,
    /// 直播间滑动窗口刷屏检测与 IP 级全站禁言状态。
    chat_spam: Arc<StdRwLock<LiveChatSpamGuard>>,
    /// 宿主运行时钩子。
    hooks: Arc<dyn LiveRuntimeHooks>,
}


impl Default for LiveHub {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveHub {
    pub fn new() -> Self {
        Self::with_hooks(Arc::new(DefaultLiveHooks))
    }

    /// 使用自定义宿主运行时钩子创建 [`LiveHub`]。
    pub fn with_hooks(hooks: Arc<dyn LiveRuntimeHooks>) -> Self {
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
            video_rtp_norm: Arc::new(std::sync::Mutex::new(RtpTrackNormalizer::new(
                90_000, 3_000,
            ))),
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
            active_session_id: Arc::new(AtomicU64::new(0)),
            chat_spam: Arc::new(StdRwLock::new(LiveChatSpamGuard::default())),
            hooks,
        }
    }

    /// 获取当前绑定的宿主运行时钩子。
    pub fn hooks(&self) -> &dyn LiveRuntimeHooks {
        self.hooks.as_ref()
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
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        if until <= now {
            return;
        }
        if let Ok(mut guard) = self.chat_spam.write() {
            if !guard.ip_muted_until.contains_key(ip) && guard.ip_muted_until.len() >= MAX_MUTED_IPS
            {
                guard.prune_muted_ips(now);
            }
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
        if let Some(addr) = valid_ip
            && let Some(&until) = guard.ip_muted_until.get(addr) {
                if until > now {
                    return Err((until, false));
                }
                guard.ip_muted_until.remove(addr);
            }
        if !guard.timestamps.contains_key(key) && guard.timestamps.len() >= MAX_SPAM_TRACKED_KEYS {
            guard.prune_timestamps(now);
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
                if !guard.ip_muted_until.contains_key(addr)
                    && guard.ip_muted_until.len() >= MAX_MUTED_IPS
                {
                    guard.prune_muted_ips(now);
                }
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
    pub async fn refresh_server_public_net(&self) -> LivePublicNet {
        let info = self.hooks.detect_public_net().await;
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
            origin_relay_port: self.hooks.server_port(),
            origin_relay_ready: self.origin_relay_active.load(Ordering::Relaxed) || init_ready,
            origin_relay_status,
        }
    }

    /// 注册当前活跃 `/ws/deck` 连接的 WHEP Offer 转发发送端。
    pub async fn register_deck_whep_sender(&self, tx: mpsc::UnboundedSender<(String, String)>) {
        *self.deck_whep_tx.lock().await = Some(tx);
    }

    /// 注册当前活跃 `/ws/deck` 连接的自适应画质调节指令发送端。
    pub async fn register_deck_quality_sender(
        &self,
        tx: mpsc::UnboundedSender<(Option<u32>, u32)>,
    ) {
        *self.deck_quality_tx.lock().await = Some(tx);
    }

    /// 校验并下发清晰度/帧率自适应调节请求到 `sanctuary-deck`。
    pub async fn request_quality(
        &self,
        requested_max_height: Option<u32>,
        requested_fps: u32,
    ) -> Result<(Option<u32>, u32), (u16, String)> {
        let normalized_fps = if requested_fps >= 45 { 60 } else { 30 };
        if let Some(h) = requested_max_height
            && !matches!(h, 480 | 720 | 1080 | 2160 | 4320) {
                return Err((400, format!("不支持的分辨率档位: {}p", h)));
            }
        let mut cur = self.current.write().await;
        let Some(session) = cur.as_mut() else {
            return Err((404, "当前未在直播".into()));
        };
        // OBS RTMP/SRT 外部推流不支持服务端反向切档，严禁清空已缓存的 FLV/fMP4 序列头与分片
        if session.ingest_source != "deck" {
            let fps = if session.source_fps == 0 {
                30
            } else {
                session.source_fps
            };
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
        let changed =
            session.target_max_height != effective_height || session.target_fps != normalized_fps;
        session.target_max_height = effective_height;
        session.target_fps = normalized_fps;
        drop(cur);
        if changed
            && let Some(tx) = self.deck_quality_tx.lock().await.as_ref() {
                self.stop_origin_relay().await;
                self.reset_media_cache();
                let _ = tx.send((effective_height, normalized_fps));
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
    pub async fn request_deck_whep(&self, offer_sdp: String) -> Result<String, (u16, String)> {
        let ready = self
            .network
            .read()
            .map(|g| g.deck_direct_ready)
            .unwrap_or(false);
        if !ready {
            return Err((503, "输出端直连节点未就绪".into()));
        }
        let sender = self
            .deck_whep_tx
            .lock()
            .await
            .clone()
            .ok_or_else(|| (503, "输出端未连接".into()))?;
        let req_id = format!("w{}", self.next_whep_req_id.fetch_add(1, Ordering::Relaxed));
        let (tx, rx) = oneshot::channel();
        self.pending_deck_whep
            .lock()
            .await
            .insert(req_id.clone(), tx);
        if sender.send((req_id.clone(), offer_sdp)).is_err() {
            self.pending_deck_whep.lock().await.remove(&req_id);
            return Err((502, "向输出端发送 WHEP 信令失败".into()));
        }
        match tokio::time::timeout(Duration::from_secs(4), rx).await {
            Ok(Ok(Ok(ans))) => Ok(ans),
            Ok(Ok(Err(e))) => Err((502, e)),
            Ok(Err(_)) => Err((502, "输出端 WHEP 通道中断".into())),
            Err(_) => {
                self.pending_deck_whep.lock().await.remove(&req_id);
                Err((504, "等待输出端 WHEP 响应超时".into()))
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
        self.active_session_id.fetch_add(1, Ordering::AcqRel);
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
        self.active_session_id.fetch_add(1, Ordering::AcqRel);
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

    /// 返回当前活跃直播会话的单调递增 ID（供外部推流连接在断开时校验，避免旧连接误杀新会话）。
    pub fn active_session_id(&self) -> u64 {
        self.active_session_id.load(Ordering::Acquire)
    }

    /// 仅当当前直播会话 ID 与 `expected_id` 一致时执行停播，返回是否实际触发了停播。
    pub async fn stop_if_session(&self, expected_id: u64) -> bool {
        if expected_id == 0 {
            return false;
        }
        {
            let mut cur = self.current.write().await;
            if self.active_session_id.load(Ordering::Acquire) != expected_id || cur.is_none() {
                return false;
            }
            self.active_session_id.fetch_add(1, Ordering::AcqRel);
            *cur = None;
        }
        self.finish_stop_cleanup().await;
        true
    }

    pub async fn stop(&self) {
        {
            let mut cur = self.current.write().await;
            self.active_session_id.fetch_add(1, Ordering::AcqRel);
            *cur = None;
        }
        self.finish_stop_cleanup().await;
    }

    async fn finish_stop_cleanup(&self) {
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
                        if n == 0 || n.is_multiple_of(200) {
                            self.hooks
                                .log_warn(format!("[WebRTC] 写入视频 RTP 失败: {}", e));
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
                        if n == 0 || n.is_multiple_of(200) {
                            self.hooks
                                .log_warn(format!("[WebRTC] 写入音频 RTP 失败: {}", e));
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
                    self.hooks
                        .log_warn(format!("[WebRTC] 解析 RTP 包失败: {}", e));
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
                            if n == 0 || n.is_multiple_of(200) {
                                self.hooks
                                    .log_warn(format!("[WebRTC] 写入视频 RTP 失败: {}", e));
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
                            if n == 0 || n.is_multiple_of(200) {
                                self.hooks
                                    .log_warn(format!("[WebRTC] 写入音频 RTP 失败: {}", e));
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
                } else if st.pending[0..4] == WEBM_EBML_ID {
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
                    while let Some((box_len, btype)) = peek_mp4_box(&st.pending) {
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
                                    && st.fmp4_ftyp.len() + box_bytes.len()
                                        <= MAX_INIT_SEGMENT_BYTES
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
                            b"mdat"
                                if st.init_ready && !st.fmp4_moof.is_empty() => {
                                    let is_kf =
                                        mp4_moof_is_video_keyframe(&st.fmp4_moof) == Some(true);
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
                            _ => {}
                        }
                    }
                    if st.pending.len() > MAX_PENDING_BYTES {
                        st.pending.clear();
                    }
                }
                StreamContainer::Webm => {
                    if st.init_ready
                        && let Some(ebml_pos) =
                            find_magic(&st.pending, WEBM_CLUSTER_ID.len(), &WEBM_EBML_ID)
                        {
                            let tail = st.pending.split_off(ebml_pos);
                            st.reset_keep_seq();
                            st.container = StreamContainer::Webm;
                            st.pending = tail;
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
                        while let Some(next_pos) =
                            find_webm_cluster(&st.pending, WEBM_CLUSTER_ID.len())
                        {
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


    /// 获取 LL-HLS 播放列表（支持 RFC 8216bis `_HLS_msn` + `_HLS_part` 阻塞式重载）。
    pub async fn llhls_playlist(
        &self,
        req_msn: Option<u64>,
        req_part: Option<usize>,
    ) -> Option<String> {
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
                    .is_some_and(|seq| {
                        seq >= st.llhls_next_part_seq && seq <= st.llhls_next_part_seq + 2
                    });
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
            if u.is_empty() {
                "匿名观众".to_string()
            } else {
                u
            }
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

#[cfg(test)]
mod tests;
