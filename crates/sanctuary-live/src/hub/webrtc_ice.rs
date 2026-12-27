//! WebRTC 轨道/编解码器配置、ICE 网卡过滤与观众端 WHEP 协商。

use super::LiveHub;
use super::types::MAX_WEBRTC_PEERS;
use std::{net::IpAddr, sync::Arc, time::Duration};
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
        configuration::RTCConfiguration,
        peer_connection_state::RTCPeerConnectionState,
        sdp::session_description::RTCSessionDescription,
    },
    rtp_transceiver::{
        RTCPFeedback,
        rtp_codec::{RTCRtpCodecCapability, RTCRtpCodecParameters, RTPCodecType},
    },
    track::track_local::{TrackLocal, track_local_static_rtp::TrackLocalStaticRTP},
};

pub(super) fn new_webrtc_tracks() -> (Arc<TrackLocalStaticRTP>, Arc<TrackLocalStaticRTP>) {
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
pub(super) fn register_live_codecs(media_engine: &mut MediaEngine) -> webrtc::error::Result<()> {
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

pub(super) fn is_allowed_ice_interface(name: &str, allow_loopback: bool) -> bool {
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

pub(super) fn is_allowed_ice_ip(ip: IpAddr, allow_loopback: bool) -> bool {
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
pub(super) fn build_live_setting_engine(allow_loopback: bool) -> SettingEngine {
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


impl LiveHub {
    /// 完成一次观众端 WebRTC WHEP Offer -> Answer 协商（默认自动模式）。
    pub async fn negotiate_whep_offer(
        &self,
        offer_sdp: String,
        has_video: bool,
        has_audio: bool,
    ) -> Result<String, (u16, String)> {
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
    ) -> Result<(String, &'static str), (u16, String)> {
        if offer_sdp.trim().is_empty() {
            return Err((400, "缺少 SDP Offer".into()));
        }

        let route_key = route.unwrap_or("auto").trim();
        if route_key == "deck_direct" {
            let ans = self.request_deck_whep(offer_sdp).await?;
            let cands = ans
                .lines()
                .filter(|l| l.starts_with("a=candidate:"))
                .count();
            self.hooks.log_info(format!(
                "[DirectDeck] WHEP 协商成功 (SDP={}B, 候选={})",
                ans.len(),
                cands
            ));
            return Ok((ans, "deck_direct"));
        }

        if route_key == "server_frp" {
            return Err((503, "服务端未启用独立内网穿透通道".into()));
        }

        {
            let mut peers = self.webrtc_peers.lock().await;
            peers.retain(|p| {
                !matches!(
                    p.connection_state(),
                    RTCPeerConnectionState::Closed | RTCPeerConnectionState::Failed
                )
            });
            if peers.len() >= MAX_WEBRTC_PEERS {
                return Err((
                    503,
                    format!("当前 WebRTC 观众连接数已达上限（{}）", MAX_WEBRTC_PEERS),
                ));
            }
        }

        let mut media_engine = MediaEngine::default();
        register_live_codecs(&mut media_engine)
            .map_err(|e| (500, format!("注册 WebRTC 编解码器失败: {}", e)))?;
        let registry = Registry::new();
        let registry = register_default_interceptors(registry, &mut media_engine)
            .map_err(|_| (500, "初始化 WebRTC 拦截器失败".into()))?;
        let setting_engine = build_live_setting_engine(cfg!(test));
        let api = APIBuilder::new()
            .with_media_engine(media_engine)
            .with_interceptor_registry(registry)
            .with_setting_engine(setting_engine)
            .build();

        let pc = Arc::new(
            api.new_peer_connection(RTCConfiguration::default())
                .await
                .map_err(|e| (500, format!("创建 PeerConnection 失败: {}", e)))?,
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
                    self.hooks
                        .log_warn(format!("[WebRTC] 绑定视频轨道失败: {}", e));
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
                    self.hooks
                        .log_warn(format!("[WebRTC] 绑定音频轨道失败: {}", e));
                }
            }
        }

        let ice_state_ref = Arc::clone(&self.webrtc_server_ice);
        let ice_hooks = Arc::clone(&self.hooks);
        pc.on_ice_connection_state_change(Box::new(move |s: RTCIceConnectionState| {
            let ice_ref = Arc::clone(&ice_state_ref);
            let hooks = Arc::clone(&ice_hooks);
            Box::pin(async move {
                let label = format!("{:?}", s);
                if let Ok(mut g) = ice_ref.write() {
                    *g = label.clone();
                }
                hooks.log_info(format!("[WebRTC] ICE 状态 -> {}", label));
            })
        }));

        let pair_hooks = Arc::clone(&self.hooks);
        pc.sctp()
            .transport()
            .ice_transport()
            .on_selected_candidate_pair_change(Box::new(move |pair| {
                let hooks = Arc::clone(&pair_hooks);
                Box::pin(async move {
                    hooks.log_info(format!("[WebRTC] ICE 选中候选对 -> {}", pair));
                })
            }));

        let dtls_state_ref = Arc::clone(&self.webrtc_server_dtls);
        let dtls_hooks = Arc::clone(&self.hooks);
        pc.sctp()
            .transport()
            .on_state_change(Box::new(move |s: RTCDtlsTransportState| {
                let dtls_ref = Arc::clone(&dtls_state_ref);
                let hooks = Arc::clone(&dtls_hooks);
                Box::pin(async move {
                    let label = format!("{:?}", s);
                    if let Ok(mut g) = dtls_ref.write() {
                        *g = label.clone();
                    }
                    if matches!(s, RTCDtlsTransportState::Failed) {
                        hooks.log_warn(format!("[WebRTC] DTLS 状态 -> {}", label));
                    } else {
                        hooks.log_info(format!("[WebRTC] DTLS 状态 -> {}", label));
                    }
                })
            }));

        let pc_weak = Arc::downgrade(&pc);
        let pc_ptr = Arc::as_ptr(&pc) as usize;
        let peers_ref = Arc::clone(&self.webrtc_peers);
        let pc_state_ref = Arc::clone(&self.webrtc_server_pc);
        let pc_hooks = Arc::clone(&self.hooks);
        pc.on_peer_connection_state_change(Box::new(move |s: RTCPeerConnectionState| {
            let pc_w = pc_weak.clone();
            let peers_ref = Arc::clone(&peers_ref);
            let pc_ref = Arc::clone(&pc_state_ref);
            let hooks = Arc::clone(&pc_hooks);
            Box::pin(async move {
                let label = format!("{:?}", s);
                if let Ok(mut g) = pc_ref.write() {
                    *g = label.clone();
                }
                if matches!(
                    s,
                    RTCPeerConnectionState::Failed | RTCPeerConnectionState::Closed
                ) {
                    if matches!(s, RTCPeerConnectionState::Failed) {
                        hooks.log_warn(format!("[WebRTC] PeerConnection 状态 -> {}", label));
                    } else {
                        hooks.log_info(format!("[WebRTC] PeerConnection 状态 -> {}", label));
                    }
                    tokio::spawn(async move {
                        if matches!(s, RTCPeerConnectionState::Failed)
                            && let Some(p) = pc_w.upgrade() {
                                let _ =
                                    tokio::time::timeout(Duration::from_millis(500), p.close())
                                        .await;
                            }
                        let mut peers = peers_ref.lock().await;
                        peers.retain(|p| {
                            (Arc::as_ptr(p) as usize) != pc_ptr
                                && !matches!(
                                    p.connection_state(),
                                    RTCPeerConnectionState::Closed
                                        | RTCPeerConnectionState::Failed
                                )
                        });
                    });
                } else {
                    hooks.log_info(format!("[WebRTC] PeerConnection 状态 -> {}", label));
                }
            })
        }));

        let offer = RTCSessionDescription::offer(offer_sdp)
            .map_err(|e| (400, format!("无效的 SDP Offer: {}", e)))?;
        if let Err(e) = pc.set_remote_description(offer).await {
            let _ = pc.close().await;
            return Err((400, format!("设置远端 SDP 失败: {}", e)));
        }

        let answer = match pc.create_answer(None).await {
            Ok(a) => a,
            Err(e) => {
                let _ = pc.close().await;
                return Err((500, format!("生成 SDP Answer 失败: {}", e)));
            }
        };
        let mut gather_complete = pc.gathering_complete_promise().await;
        if let Err(e) = pc.set_local_description(answer).await {
            let _ = pc.close().await;
            return Err((500, format!("设置本地 SDP 失败: {}", e)));
        }
        let _ = tokio::time::timeout(Duration::from_millis(600), gather_complete.recv()).await;

        let Some(local_desc) = pc.local_description().await else {
            let _ = pc.close().await;
            return Err((500, "无法获取本地 ICE SDP".into()));
        };

        {
            let mut peers = self.webrtc_peers.lock().await;
            peers.retain(|p| {
                !matches!(
                    p.connection_state(),
                    RTCPeerConnectionState::Closed | RTCPeerConnectionState::Failed
                )
            });
            if peers.len() >= MAX_WEBRTC_PEERS {
                drop(peers);
                let _ = pc.close().await;
                return Err((
                    503,
                    format!("当前 WebRTC 观众连接数已达上限（{}）", MAX_WEBRTC_PEERS),
                ));
            }
            peers.push(pc);
        }

        Ok((local_desc.sdp, "server_direct"))
    }
}
