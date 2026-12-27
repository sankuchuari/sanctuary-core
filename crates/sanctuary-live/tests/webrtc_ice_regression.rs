//! 离线确定性 WebRTC / `patches/webrtc-ice` 回归测试套件。
//!
//! 全部基于 `webrtc::util::vnet` 内存虚拟网络运行，不依赖真实 OS UDP 端口绑定，
//! 在受限沙箱与离线 CI 环境中均会真实执行（绝不静默跳过），用于锁定以下三条本地补丁行为：
//! 1. `agent_internal.rs`: IPv6 `prflx` 远端候选继承 `local.network_type()`（`NetworkType::Udp6`），不再硬编码 `Udp4`；
//! 2. `agent_internal.rs`: 入站 STUN Binding Request 提前调用 `rc.seen(false)` 刷新候选活跃时间；
//! 3. `agent_selector.rs`: ICE 被控端收到针对新候选对的 `USE-CANDIDATE` 时切换 `selected_pair`。

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use tokio::sync::{Mutex, mpsc};
use webrtc::api::APIBuilder;
use webrtc::api::interceptor_registry::register_default_interceptors;
use webrtc::api::media_engine::{MIME_TYPE_H264, MediaEngine};
use webrtc::api::setting_engine::SettingEngine;
use webrtc::ice::agent::Agent;
use webrtc::ice::agent::agent_config::AgentConfig;
use webrtc::ice::candidate::CandidateType;
use webrtc::ice::candidate::candidate_base::unmarshal_candidate;
use webrtc::ice::control::AttrControlling;
use webrtc::ice::mdns::MulticastDnsMode;
use webrtc::ice::network_type::NetworkType;
use webrtc::ice::priority::PriorityAttr;
use webrtc::ice::use_candidate::UseCandidateAttr;
use webrtc::interceptor::registry::Registry;
use webrtc::peer_connection::configuration::RTCConfiguration;
use webrtc::peer_connection::sdp::session_description::RTCSessionDescription;
use webrtc::rtp::packet::Packet as RtpPacket;
use webrtc::rtp_transceiver::RTCRtpTransceiverInit;
use webrtc::rtp_transceiver::rtp_codec::{
    RTCRtpCodecCapability, RTCRtpCodecParameters, RTPCodecType,
};
use webrtc::rtp_transceiver::rtp_transceiver_direction::RTCRtpTransceiverDirection;
use webrtc::stun::agent::TransactionId;
use webrtc::stun::attributes::ATTR_USERNAME;
use webrtc::stun::fingerprint::FINGERPRINT;
use webrtc::stun::integrity::MessageIntegrity;
use webrtc::stun::message::{BINDING_REQUEST, BINDING_SUCCESS, CLASS_REQUEST, Message};
use webrtc::stun::textattrs::Username;
use webrtc::stun::xoraddr::XorMappedAddress;
use webrtc::track::track_local::track_local_static_rtp::TrackLocalStaticRTP;
use webrtc::track::track_local::{TrackLocal, TrackLocalWriter};
use webrtc::util::Conn;
use webrtc::util::vnet::net::{Net, NetConfig};
use webrtc::util::vnet::router::{Router, RouterConfig};

async fn build_vnet_pair(cidr: &str, ips: &[&str]) -> (Arc<Mutex<Router>>, Vec<Arc<Net>>) {
    let router = Arc::new(Mutex::new(
        Router::new(RouterConfig {
            cidr: cidr.to_owned(),
            ..Default::default()
        })
        .expect("create vnet router"),
    ));

    let mut nets = Vec::with_capacity(ips.len());
    for ip in ips {
        let net = Arc::new(Net::new(Some(NetConfig {
            static_ips: vec![(*ip).to_owned()],
            ..Default::default()
        })));
        let nic = net.get_nic().expect("get vnet nic");
        {
            let mut r = router.lock().await;
            r.add_net(Arc::clone(&nic)).await.expect("router add_net");
        }
        {
            let n = nic.lock().await;
            n.set_router(Arc::clone(&router))
                .await
                .expect("nic set_router");
        }
        nets.push(net);
    }

    {
        let mut r = router.lock().await;
        r.start().await.expect("start vnet router");
    }

    (router, nets)
}

async fn gather_candidates_sync(agent: &Arc<Agent>) {
    let (done_tx, mut done_rx) = mpsc::channel::<()>(1);
    let done_tx = Arc::new(Mutex::new(Some(done_tx)));
    agent.on_candidate(Box::new(move |cand| {
        let tx = Arc::clone(&done_tx);
        Box::pin(async move {
            if cand.is_none()
                && let Some(ch) = tx.lock().await.take()
            {
                let _ = ch.send(()).await;
            }
        })
    }));
    agent.gather_candidates().expect("gather_candidates");
    tokio::time::timeout(Duration::from_secs(3), done_rx.recv())
        .await
        .expect("gather candidates timeout");
}

#[tokio::test]
async fn vnet_ipv6_prflx_inherits_udp6_and_updates_last_received() {
    let (router, nets) = build_vnet_pair("fd00:1234::/64", &["fd00:1234::1", "fd00:1234::2"]).await;
    let net_server = Arc::clone(&nets[0]);
    let net_client = Arc::clone(&nets[1]);

    let server_agent = Arc::new(
        Agent::new(AgentConfig {
            network_types: vec![NetworkType::Udp6],
            multicast_dns_mode: MulticastDnsMode::Disabled,
            net: Some(net_server),
            ..Default::default()
        })
        .await
        .expect("create IPv6 server ICE agent"),
    );

    let client_agent = Arc::new(
        Agent::new(AgentConfig {
            network_types: vec![NetworkType::Udp6],
            multicast_dns_mode: MulticastDnsMode::Disabled,
            net: Some(net_client),
            ..Default::default()
        })
        .await
        .expect("create IPv6 client ICE agent"),
    );

    gather_candidates_sync(&server_agent).await;
    gather_candidates_sync(&client_agent).await;

    // 仅把服务端 IPv6 候选交给客户端；不给服务端添加客户端候选，强制服务端通过 prflx 发现 IPv6 客户端
    let server_cands = server_agent
        .get_local_candidates()
        .await
        .expect("server local candidates");
    assert!(
        server_cands
            .iter()
            .any(|c| c.network_type() == NetworkType::Udp6),
        "server should gather at least one Udp6 host candidate"
    );
    for c in server_cands {
        let remote = Arc::new(unmarshal_candidate(&c.marshal()).expect("unmarshal server cand"));
        client_agent
            .add_remote_candidate(
                &(remote as Arc<dyn webrtc::ice::candidate::Candidate + Send + Sync>),
            )
            .expect("add server cand to client");
    }

    let (server_ufrag, server_pwd) = server_agent.get_local_user_credentials().await;
    let (client_ufrag, client_pwd) = client_agent.get_local_user_credentials().await;

    let (_server_cancel_tx, server_cancel_rx) = mpsc::channel(1);
    let (_client_cancel_tx, client_cancel_rx) = mpsc::channel(1);

    let srv_clone = Arc::clone(&server_agent);
    let accept_task = tokio::spawn(async move {
        srv_clone
            .accept(server_cancel_rx, client_ufrag, client_pwd)
            .await
    });

    let client_conn = tokio::time::timeout(
        Duration::from_secs(5),
        client_agent.dial(client_cancel_rx, server_ufrag, server_pwd),
    )
    .await
    .expect("IPv6 prflx dial timeout")
    .expect("IPv6 prflx dial should succeed");

    let server_conn = tokio::time::timeout(Duration::from_secs(5), accept_task)
        .await
        .expect("IPv6 prflx accept join timeout")
        .expect("accept task panicked")
        .expect("IPv6 prflx accept should succeed");

    // 补丁 1 回归断言：远端候选必须为 prflx 且继承 NetworkType::Udp6（而非上游硬编码的 Udp4）
    let selected = server_agent
        .get_selected_candidate_pair()
        .expect("server must have a selected candidate pair");
    assert_eq!(
        selected.remote.candidate_type(),
        CandidateType::PeerReflexive,
        "remote candidate should be discovered as PeerReflexive"
    );
    assert_eq!(
        selected.remote.network_type(),
        NetworkType::Udp6,
        "IPv6 prflx candidate must inherit local NetworkType::Udp6"
    );
    assert_eq!(selected.remote.address(), "fd00:1234::2");

    // 补丁 2 回归断言：入站 STUN Binding Request 必须通过 rc.seen(false) 刷新 last_received
    let age = SystemTime::now()
        .duration_since(selected.remote.last_received())
        .unwrap_or(Duration::from_secs(999));
    assert!(
        age < Duration::from_secs(5),
        "prflx remote candidate last_received should be freshly updated, got age={:?}",
        age
    );

    // 验证双向数据包畅通
    let payload = b"sanctuary-ipv6-prflx-ok";
    client_conn.send(payload).await.expect("client send");
    let mut buf = vec![0u8; 64];
    let n = tokio::time::timeout(Duration::from_secs(2), server_conn.recv(&mut buf))
        .await
        .expect("server recv timeout")
        .expect("server recv");
    assert_eq!(&buf[..n], payload);

    let _ = server_agent.close().await;
    let _ = client_agent.close().await;
    let _ = router.lock().await.stop().await;
}

#[tokio::test]
async fn vnet_controlled_agent_switches_selected_pair_on_renomination() {
    let (router, nets) = build_vnet_pair(
        "192.168.50.0/24",
        &["192.168.50.1", "192.168.50.2", "192.168.50.3"],
    )
    .await;
    let net_server = Arc::clone(&nets[0]);
    let net_client_a = Arc::clone(&nets[1]);
    let net_client_b = Arc::clone(&nets[2]);

    let server_agent = Arc::new(
        Agent::new(AgentConfig {
            network_types: vec![NetworkType::Udp4],
            multicast_dns_mode: MulticastDnsMode::Disabled,
            net: Some(net_server),
            ..Default::default()
        })
        .await
        .expect("create server agent"),
    );

    let client_a = Arc::new(
        Agent::new(AgentConfig {
            network_types: vec![NetworkType::Udp4],
            multicast_dns_mode: MulticastDnsMode::Disabled,
            net: Some(net_client_a),
            ..Default::default()
        })
        .await
        .expect("create client A agent"),
    );

    gather_candidates_sync(&server_agent).await;
    gather_candidates_sync(&client_a).await;

    let server_cands = server_agent
        .get_local_candidates()
        .await
        .expect("server local candidates");
    let server_addr: SocketAddr = server_cands[0].addr();
    for c in &server_cands {
        let remote = Arc::new(unmarshal_candidate(&c.marshal()).expect("unmarshal server cand"));
        client_a
            .add_remote_candidate(
                &(remote as Arc<dyn webrtc::ice::candidate::Candidate + Send + Sync>),
            )
            .expect("add server cand");
    }

    let (server_ufrag, server_pwd) = server_agent.get_local_user_credentials().await;
    let (client_ufrag, client_pwd) = client_a.get_local_user_credentials().await;

    let (_server_cancel_tx, server_cancel_rx) = mpsc::channel(1);
    let (_client_cancel_tx, client_cancel_rx) = mpsc::channel(1);

    let srv_clone = Arc::clone(&server_agent);
    let accept_task = tokio::spawn(async move {
        srv_clone
            .accept(server_cancel_rx, client_ufrag, client_pwd)
            .await
    });

    let _client_a_conn = tokio::time::timeout(
        Duration::from_secs(5),
        client_a.dial(client_cancel_rx, server_ufrag.clone(), server_pwd.clone()),
    )
    .await
    .expect("client A dial timeout")
    .expect("client A dial");

    let _server_conn = tokio::time::timeout(Duration::from_secs(5), accept_task)
        .await
        .expect("server accept timeout")
        .expect("server accept join")
        .expect("server accept");

    let first_pair = server_agent
        .get_selected_candidate_pair()
        .expect("initial selected pair");
    assert_eq!(first_pair.remote.address(), "192.168.50.2");

    // 模拟控制端（浏览器）从新路径 192.168.50.3 发起连通性检查并重新提名（USE-CANDIDATE）
    let (client_ufrag, client_pwd) = client_a.get_local_user_credentials().await;
    let sock_b = net_client_b
        .bind("192.168.50.3:0".parse::<SocketAddr>().unwrap())
        .await
        .expect("bind client B vnet udp socket");

    let build_binding_req = |use_candidate: bool| -> Vec<u8> {
        let mut msg = Message::new();
        let username = format!("{server_ufrag}:{client_ufrag}");
        let mut setters: Vec<Box<dyn webrtc::stun::message::Setter>> = vec![
            Box::new(BINDING_REQUEST),
            Box::new(TransactionId::new()),
            Box::new(Username::new(ATTR_USERNAME, username)),
            Box::new(AttrControlling(999_999)),
            Box::new(PriorityAttr(1_853_824_767)),
        ];
        if use_candidate {
            setters.push(Box::<UseCandidateAttr>::default());
        }
        setters.push(Box::new(MessageIntegrity::new_short_term_integrity(
            server_pwd.clone(),
        )));
        setters.push(Box::new(FINGERPRINT));
        msg.build(&setters).expect("build STUN binding request");
        msg.raw
    };

    // 步骤 1：发送普通 Binding Request，触发被控端发现 192.168.50.3 并向其发起反向连通性检查
    let req1 = build_binding_req(false);
    sock_b
        .send_to(&req1, server_addr)
        .await
        .expect("send initial binding req from B");

    // 步骤 2：拦截被控端发往 192.168.50.3 的反向 Binding Request，并回复合法 Binding Success 使候选对进入 Succeeded 状态
    let mut recv_buf = vec![0u8; 1500];
    let mut answered_triggered_check = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let Ok(Ok((n, src))) =
            tokio::time::timeout(remaining, sock_b.recv_from(&mut recv_buf)).await
        else {
            break;
        };
        let mut incoming = Message {
            raw: recv_buf[..n].to_vec(),
            ..Default::default()
        };
        if incoming.decode().is_ok() && incoming.typ.class == CLASS_REQUEST {
            let mut resp = Message::new();
            resp.build(&[
                Box::new(incoming.clone()),
                Box::new(BINDING_SUCCESS),
                Box::new(XorMappedAddress {
                    ip: src.ip(),
                    port: src.port(),
                }),
                Box::new(MessageIntegrity::new_short_term_integrity(
                    client_pwd.clone(),
                )),
                Box::new(FINGERPRINT),
            ])
            .expect("build STUN binding success");
            sock_b
                .send_to(&resp.raw, src)
                .await
                .expect("send STUN binding success");
            answered_triggered_check = true;
            break;
        }
    }
    assert!(
        answered_triggered_check,
        "controlled agent should send a triggered connectivity check to 192.168.50.3"
    );

    // 给被控端处理 Binding Success 并将候选对置为 Succeeded 的微小时间片
    tokio::time::sleep(Duration::from_millis(50)).await;

    // 步骤 3：从 192.168.50.3 发送携带 USE-CANDIDATE 的 Binding Request（重新提名）
    let req_nom = build_binding_req(true);
    sock_b
        .send_to(&req_nom, server_addr)
        .await
        .expect("send USE-CANDIDATE re-nomination from B");

    // 等待并断言被控端成功将 selected_pair 切换为 192.168.50.3（未打补丁 3 时会永久停留在 192.168.50.2）
    let mut switched = false;
    for _ in 0..30 {
        if let Some(pair) = server_agent.get_selected_candidate_pair()
            && pair.remote.address() == "192.168.50.3"
        {
            switched = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(
        switched,
        "controlled agent must switch selected_pair to re-nominated 192.168.50.3, still on {:?}",
        server_agent
            .get_selected_candidate_pair()
            .map(|p| p.remote.address())
    );

    let _ = sock_b.close().await;
    let _ = server_agent.close().await;
    let _ = client_a.close().await;
    let _ = router.lock().await.stop().await;
}

#[tokio::test]
async fn vnet_whep_prflx_dtls_srtp_delivers_h264_rtp_without_os_sockets() {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();

    let (router, nets) = build_vnet_pair("10.20.0.0/24", &["10.20.0.1", "10.20.0.2"]).await;
    let net_server = Arc::clone(&nets[0]);
    let net_client = Arc::clone(&nets[1]);

    let make_api = |vnet: Arc<Net>| {
        let mut me = MediaEngine::default();
        me.register_codec(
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
        .expect("register H264");
        let reg =
            register_default_interceptors(Registry::new(), &mut me).expect("register interceptors");
        let mut se = SettingEngine::default();
        se.set_network_types(vec![NetworkType::Udp4]);
        se.set_ice_multicast_dns_mode(MulticastDnsMode::Disabled);
        se.set_vnet(Some(vnet));
        APIBuilder::new()
            .with_media_engine(me)
            .with_interceptor_registry(reg)
            .with_setting_engine(se)
            .build()
    };

    let server_api = make_api(net_server);
    let client_api = make_api(net_client);

    let server_pc = Arc::new(
        server_api
            .new_peer_connection(RTCConfiguration::default())
            .await
            .expect("server pc"),
    );
    let client_pc = Arc::new(
        client_api
            .new_peer_connection(RTCConfiguration::default())
            .await
            .expect("client pc"),
    );

    let video_track = Arc::new(TrackLocalStaticRTP::new(
        RTCRtpCodecCapability {
            mime_type: MIME_TYPE_H264.to_owned(),
            ..Default::default()
        },
        "video".to_owned(),
        "sanctuary-live".to_owned(),
    ));
    let rtp_sender = server_pc
        .add_track(Arc::clone(&video_track) as Arc<dyn TrackLocal + Send + Sync>)
        .await
        .expect("add video track");
    tokio::spawn(async move {
        let mut buf = vec![0u8; 1500];
        while rtp_sender.read(&mut buf).await.is_ok() {}
    });

    client_pc
        .add_transceiver_from_kind(
            RTPCodecType::Video,
            Some(RTCRtpTransceiverInit {
                direction: RTCRtpTransceiverDirection::Recvonly,
                send_encodings: vec![],
            }),
        )
        .await
        .expect("add recvonly transceiver");

    let (rx_tx, mut rx_rx) = mpsc::channel::<usize>(4);
    client_pc.on_track(Box::new(move |track, _, _| {
        let tx = rx_tx.clone();
        Box::pin(async move {
            if let Ok((pkt, _)) = track.read_rtp().await {
                let _ = tx.send(pkt.payload.len()).await;
            }
        })
    }));

    let offer = client_pc.create_offer(None).await.expect("create offer");
    client_pc
        .set_local_description(offer.clone())
        .await
        .expect("client set_local_description");

    // 剥离 Offer 中的全部 a=candidate 行，迫使服务端通过 prflx 完成 ICE + DTLS + SRTP
    let offer_no_cands: String = offer
        .sdp
        .lines()
        .filter(|l| !l.starts_with("a=candidate:"))
        .map(|l| format!("{l}\r\n"))
        .collect();

    server_pc
        .set_remote_description(RTCSessionDescription::offer(offer_no_cands).expect("offer sdp"))
        .await
        .expect("server set_remote_description");

    let answer = server_pc.create_answer(None).await.expect("create answer");
    let mut gather_complete = server_pc.gathering_complete_promise().await;
    server_pc
        .set_local_description(answer)
        .await
        .expect("server set_local_description");
    let _ = tokio::time::timeout(Duration::from_secs(2), gather_complete.recv()).await;
    let answer_sdp = server_pc
        .local_description()
        .await
        .expect("server local_description")
        .sdp;
    assert!(answer_sdp.contains("a=candidate:"));

    client_pc
        .set_remote_description(RTCSessionDescription::answer(answer_sdp).expect("answer sdp"))
        .await
        .expect("client set_remote_description");

    // 持续写入 H.264 RTP 包直至客户端成功收到解密后的 SRTP 载荷
    let mut received = None;
    for seq in 1u16..=80 {
        let mut pkt = RtpPacket::default();
        pkt.header.version = 2;
        pkt.header.payload_type = 102;
        pkt.header.sequence_number = seq;
        pkt.header.timestamp = (seq as u32) * 3000;
        pkt.header.ssrc = 0x1234_5678;
        pkt.payload = vec![0x65, 0x88, 0x84, 0x00].into();
        let _ = video_track.write_rtp(&pkt).await;
        if let Ok(n) = rx_rx.try_recv() {
            received = Some(n);
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    assert_eq!(
        received,
        Some(4),
        "client should receive decrypted H.264 SRTP payload over vnet prflx"
    );

    let _ = client_pc.close().await;
    let _ = server_pc.close().await;
    let _ = router.lock().await.stop().await;
}
