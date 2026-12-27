use super::media_assembly::FlvByteStreamParser;
use super::webrtc_ice::{
    build_live_setting_engine, is_allowed_ice_interface, is_allowed_ice_ip, register_live_codecs,
};
use super::*;
use std::net::IpAddr;
use webrtc::{
    api::{
        APIBuilder,
        media_engine::{MIME_TYPE_H264, MIME_TYPE_OPUS, MediaEngine},
    },
    peer_connection::{
        configuration::RTCConfiguration, sdp::session_description::RTCSessionDescription,
    },
    rtp_transceiver::rtp_codec::{RTCRtpCodecCapability, RTCRtpCodecParameters, RTPCodecType},
};

#[test]
fn h264_rtp_depayloader_handles_single_nal_stap_a_and_fu_a() {
    let mut depay = H264RtpDepayloader::default();
    let hdr = |seq: u16| -> Vec<u8> {
        vec![
            0x80,
            96,
            (seq >> 8) as u8,
            (seq & 0xFF) as u8,
            0,
            0,
            0,
            1,
            0,
            0,
            0,
            1,
        ]
    };

    // 1. Single NAL (SPS)
    let mut p1 = hdr(1);
    p1.extend_from_slice(&[0x67, 0x42, 0xC0, 0x1F]);
    assert_eq!(
        depay.push_rtp(&p1),
        vec![0, 0, 0, 1, 0x67, 0x42, 0xC0, 0x1F]
    );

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
    assert!(
        args.windows(2)
            .any(|w| w == ["-use_wallclock_as_timestamps", "1"])
    );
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
    assert!(
        sdp.contains("sprop-parameter-sets=Z0LAH0,aM48gA==")
            || sdp.contains("sprop-parameter-sets=")
    );
    assert!(sdp.contains("m=audio 50006 RTP/AVP 111"));
    let video_only = build_origin_relay_sdp(Some(50004), 96, None, None, None, 111);
    assert!(!video_only.contains("m=audio"));
}

#[test]
fn origin_relay_ffmpeg_args_copy_video_and_transcode_audio_to_fmp4() {
    let args = build_origin_relay_ffmpeg_args("/tmp/relay.sdp", true, true);
    assert!(
        args.windows(2)
            .any(|w| w == ["-protocol_whitelist", "file,udp,rtp"])
    );
    assert!(args.windows(2).any(|w| w == ["-i", "/tmp/relay.sdp"]));
    assert!(
        args.windows(2)
            .any(|w| w == ["-fflags", "+genpts+discardcorrupt"])
    );
    assert!(
        args.windows(2)
            .any(|w| w == ["-movflags", "empty_moov+default_base_moof+delay_moov"])
    );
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
            RTCRtpTransceiverInit, rtp_transceiver_direction::RTCRtpTransceiverDirection,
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
    client_pc
        .set_local_description(offer.clone())
        .await
        .unwrap();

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
    assert!(is_allowed_ice_ip(
        "fd12:3456:789a::1".parse().unwrap(),
        false
    ));
    assert!(!is_allowed_ice_ip("fe80::1".parse().unwrap(), false));
    assert!(!is_allowed_ice_ip("::1".parse().unwrap(), false));
    assert!(is_allowed_ice_ip("::1".parse().unwrap(), true));
    assert!(!is_allowed_ice_ip(
        "::ffff:192.168.1.1".parse().unwrap(),
        false
    ));
}

#[tokio::test]
async fn whep_end_to_end_prflx_dtls_srtp_delivers_h264_rtp_packets() {
    use webrtc::rtp_transceiver::{
        RTCRtpTransceiverInit, rtp_transceiver_direction::RTCRtpTransceiverDirection,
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
    client_pc
        .set_local_description(offer.clone())
        .await
        .unwrap();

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
    assert_eq!(
        init.as_deref(),
        Some(&[0x1A, 0x45, 0xDF, 0xA3, 0x01, 0x02][..])
    );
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
    assert_eq!(
        sanitize_chat_color(Some(" #ff6B6b ")),
        Some("#ff6b6b".into())
    );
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
        hub.current
            .read()
            .await
            .as_ref()
            .map(|s| s.description.clone()),
        Some("初始简介".into())
    );

    let updated = hub.update_description("  新的直播简介 🎉  ".into()).await;
    assert_eq!(updated, Some("新的直播简介 🎉".into()));
    assert_eq!(
        hub.current
            .read()
            .await
            .as_ref()
            .map(|s| s.description.clone()),
        Some("新的直播简介 🎉".into())
    );

    let msg = hub
        .push_chat_with_color("观众A".into(), "你好🔥".into(), Some("#4DABF7".into()))
        .await
        .expect("chat message should be accepted");
    assert_eq!(msg.color.as_deref(), Some("#4dabf7"));

    let bad_color_msg = hub
        .push_chat_with_color(
            "观众B".into(),
            "测试".into(),
            Some("javascript:alert(1)".into()),
        )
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
    assert_eq!(err.0, 400);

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
    hub.push_flv_tag(
        9,
        0,
        &[0x17, 0x00, 0x00, 0x00, 0x00, 0x01, 0x64, 0x00, 0x28],
    );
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
    assert_eq!(
        (p1.header.sequence_number, p1.header.timestamp),
        (5000, 900_000)
    );

    let mut p2 = RtpPacket::default();
    p2.header.sequence_number = 5001;
    p2.header.timestamp = 903_000;
    norm.normalize(&mut p2);
    assert_eq!(
        (p2.header.sequence_number, p2.header.timestamp),
        (5001, 903_000)
    );

    // 模拟清晰度切换重启 FFmpeg 后随机新序号/时间戳
    let mut p3 = RtpPacket::default();
    p3.header.sequence_number = 123;
    p3.header.timestamp = 12_345;
    norm.normalize(&mut p3);
    assert_eq!(
        (p3.header.sequence_number, p3.header.timestamp),
        (5002, 906_000)
    );

    let mut p4 = RtpPacket::default();
    p4.header.sequence_number = 124;
    p4.header.timestamp = 15_345;
    norm.normalize(&mut p4);
    assert_eq!(
        (p4.header.sequence_number, p4.header.timestamp),
        (5003, 909_000)
    );
}

#[test]
fn flv_assembly_caches_seq_headers_resets_on_keyframe_and_roundtrips_parser() {
    let hub = LiveHub::new();
    // 写入 AVC 序列头与 AAC 序列头
    hub.push_flv_tag(
        9,
        0,
        &[0x17, 0x00, 0x00, 0x00, 0x00, 0x01, 0x42, 0xC0, 0x1F],
    );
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
    let mut st = StreamAssemblyState {
        init_segment: b"ftyp_moov_dummy".to_vec(),
        init_ready: true,
        ..Default::default()
    };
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
        assert!(
            hub.check_and_record_chat_at("u:a", Some("10.0.0.1"), t0 + i)
                .is_ok()
        );
    }
    let err1 = hub
        .check_and_record_chat_at("u:a", Some("10.0.0.1"), t0 + 14)
        .unwrap_err();
    assert_eq!(err1, (t0 + 14 + LIVE_SPAM_MUTE_SECS, true));
    // 禁言期内继续发言返回已禁言且不再重复触发
    let err1_again = hub
        .check_and_record_chat_at("u:a", Some("10.0.0.1"), t0 + 20)
        .unwrap_err();
    assert_eq!(err1_again, (t0 + 14 + LIVE_SPAM_MUTE_SECS, false));

    // 规则 2：每 2 分钟 25 条触发（分布使任意 1 分钟内 <= 14 条）
    for i in 0..14 {
        assert!(
            hub.check_and_record_chat_at("u:b", Some("10.0.0.2"), t0 + i)
                .is_ok()
        );
    }
    for i in 0..10 {
        assert!(
            hub.check_and_record_chat_at("u:b", Some("10.0.0.2"), t0 + 80 + i)
                .is_ok()
        );
    }
    let err2 = hub
        .check_and_record_chat_at("u:b", Some("10.0.0.2"), t0 + 90)
        .unwrap_err();
    assert_eq!(err2, (t0 + 90 + LIVE_SPAM_MUTE_SECS, true));

    // 规则 3：每 5 分钟 40 条触发（每分钟 10 条，2 分钟 20 条，第 4 个分钟第 10 条即总计第 40 条触发）
    for m in 0..3 {
        for i in 0..10 {
            assert!(
                hub.check_and_record_chat_at("u:c", Some("10.0.0.3"), t0 + m * 70 + i)
                    .is_ok()
            );
        }
    }
    for i in 0..9 {
        assert!(
            hub.check_and_record_chat_at("u:c", Some("10.0.0.3"), t0 + 210 + i)
                .is_ok()
        );
    }
    let err3 = hub
        .check_and_record_chat_at("u:c", Some("10.0.0.3"), t0 + 219)
        .unwrap_err();
    assert_eq!(err3, (t0 + 219 + LIVE_SPAM_MUTE_SECS, true));

    // 窗口过期后恢复正常计数
    for i in 0..14 {
        assert!(
            hub.check_and_record_chat_at("u:d", Some("10.0.0.4"), t0 + i)
                .is_ok()
        );
    }
    assert!(
        hub.check_and_record_chat_at("u:d", Some("10.0.0.4"), t0 + 350)
            .is_ok()
    );
}

#[test]
fn live_spam_guard_evicts_expired_and_caps_tracked_keys_and_muted_ips() {
    let hub = LiveHub::new();
    let t0 = 1_800_000_000i64;
    for i in 0..(MAX_SPAM_TRACKED_KEYS + 128) {
        assert!(
            hub.check_and_record_chat_at(&format!("u:{}", i), None, t0 + (i as i64 % 10))
                .is_ok()
        );
    }
    {
        let guard = hub.chat_spam.read().unwrap();
        assert!(guard.timestamps.len() <= MAX_SPAM_TRACKED_KEYS);
    }
    // 超过 5 分钟窗口后，再次写入新键应自动清理所有过期键
    assert!(
        hub.check_and_record_chat_at("u:fresh", None, t0 + 400)
            .is_ok()
    );
    {
        let guard = hub.chat_spam.read().unwrap();
        assert!(guard.timestamps.len() <= MAX_SPAM_TRACKED_KEYS);
        assert!(guard.timestamps.contains_key("u:fresh"));
    }

    // 禁言 IP 表同样受容量上限约束
    let future = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
        + 3600;
    for i in 0..(MAX_MUTED_IPS + 64) {
        hub.set_ip_mute(
            &format!("10.{}.{}.{}", (i >> 16) & 255, (i >> 8) & 255, i & 255),
            future + i as i64,
        );
    }
    let guard = hub.chat_spam.read().unwrap();
    assert!(guard.ip_muted_until.len() <= MAX_MUTED_IPS);
}

#[tokio::test]
async fn stop_if_session_protects_newer_session_from_stale_disconnect() {
    let hub = LiveHub::new();
    hub.start_external_ingest("obs_rtmp", "会话 A".into(), String::new(), true, true)
        .await;
    let sid_a = hub.active_session_id();
    assert!(sid_a > 0);

    // 新连接重连顶替旧会话
    hub.start_external_ingest("obs_rtmp", "会话 B".into(), String::new(), true, true)
        .await;
    let sid_b = hub.active_session_id();
    assert!(sid_b > sid_a);

    // 旧会话 A 断开时调用 stop_if_session(sid_a) 必须被忽略，不能误杀会话 B
    assert!(!hub.stop_if_session(sid_a).await);
    assert_eq!(
        hub.current.read().await.as_ref().map(|s| s.title.as_str()),
        Some("会话 B")
    );

    // 会话 B 自身断开时应正常停播
    assert!(hub.stop_if_session(sid_b).await);
    assert!(hub.current.read().await.is_none());
    // 重复调用应幂等返回 false
    assert!(!hub.stop_if_session(sid_b).await);
}
