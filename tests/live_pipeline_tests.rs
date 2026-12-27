#![cfg(feature = "live")]
//! 直播推流与分发链路集成测试（RTMP / SRT / HTTP-FLV / WebRTC RTP / LL-HLS）
//!
//! 全部测试通过本地回环（`127.0.0.1:0`）完成协议级端到端验证，不依赖公网、外部流媒体服务器或 FFmpeg 进程，
//! 在启用 `live` 特性时确定性运行。

use sanctuary_core::{
    config,
    live::{FLV_HEADER_BYTES, new_live_hub},
    live_ingest::{serve_rtmp_listener, serve_srt_socket},
};
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream, UdpSocket},
};

// ============================================================================
//  最小 RTMP 1.0 + AMF0 客户端辅助函数（用于回环集成测试）
// ============================================================================

fn amf0_str(s: &str, out: &mut Vec<u8>) {
    out.push(0x02);
    out.extend_from_slice(&(s.len() as u16).to_be_bytes());
    out.extend_from_slice(s.as_bytes());
}

fn amf0_num(n: f64, out: &mut Vec<u8>) {
    out.push(0x00);
    out.extend_from_slice(&n.to_be_bytes());
}

fn amf0_null(out: &mut Vec<u8>) {
    out.push(0x05);
}

fn amf0_empty_obj(out: &mut Vec<u8>) {
    out.push(0x03);
    out.extend_from_slice(&[0x00, 0x00, 0x09]);
}

/// 构造单个 FMT 0 RTMP Chunk（适用于长度 <= 128 字节或已设置足够 chunk size 的控制/媒体消息）。
fn build_rtmp_chunk_fmt0(
    csid: u8,
    ts_ms: u32,
    msg_type: u8,
    stream_id: u32,
    payload: &[u8],
    chunk_size: usize,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 32);
    let total = payload.len();
    let mut offset = 0usize;
    let mut first = true;
    while offset < total || first {
        let take = (total - offset).min(chunk_size);
        if first {
            out.push(csid & 0x3F);
            out.push(((ts_ms >> 16) & 0xFF) as u8);
            out.push(((ts_ms >> 8) & 0xFF) as u8);
            out.push((ts_ms & 0xFF) as u8);
            out.push(((total >> 16) & 0xFF) as u8);
            out.push(((total >> 8) & 0xFF) as u8);
            out.push((total & 0xFF) as u8);
            out.push(msg_type);
            out.extend_from_slice(&stream_id.to_le_bytes());
            first = false;
        } else {
            out.push(0xC0 | (csid & 0x3F));
        }
        out.extend_from_slice(&payload[offset..offset + take]);
        offset += take;
        if total == 0 {
            break;
        }
    }
    out
}

async fn rtmp_handshake_and_publish(stream: &mut TcpStream, publish_key: &str) -> Vec<u8> {
    // 1. C0 + C1
    let mut c0c1 = vec![0u8; 1537];
    c0c1[0] = 0x03;
    stream.write_all(&c0c1).await.expect("write C0C1");

    // 2. S0 + S1 + S2
    let mut s0s1s2 = vec![0u8; 1 + 1536 + 1536];
    tokio::time::timeout(Duration::from_secs(3), stream.read_exact(&mut s0s1s2))
        .await
        .expect("read S0S1S2 timeout")
        .expect("read S0S1S2");
    assert_eq!(s0s1s2[0], 0x03);

    // 3. C2
    stream.write_all(&s0s1s2[1..1537]).await.expect("write C2");

    // 4. Set Chunk Size (4096) + connect + createStream + publish
    let chunk_size = 4096usize;
    let mut wire = Vec::new();
    wire.extend_from_slice(&build_rtmp_chunk_fmt0(
        2,
        0,
        1,
        0,
        &(chunk_size as u32).to_be_bytes(),
        128,
    ));

    let mut connect_body = Vec::new();
    amf0_str("connect", &mut connect_body);
    amf0_num(1.0, &mut connect_body);
    amf0_empty_obj(&mut connect_body);
    wire.extend_from_slice(&build_rtmp_chunk_fmt0(
        3,
        0,
        20,
        0,
        &connect_body,
        chunk_size,
    ));

    let mut create_body = Vec::new();
    amf0_str("createStream", &mut create_body);
    amf0_num(2.0, &mut create_body);
    amf0_null(&mut create_body);
    wire.extend_from_slice(&build_rtmp_chunk_fmt0(
        3,
        0,
        20,
        0,
        &create_body,
        chunk_size,
    ));

    let mut publish_body = Vec::new();
    amf0_str("publish", &mut publish_body);
    amf0_num(3.0, &mut publish_body);
    amf0_null(&mut publish_body);
    amf0_str(publish_key, &mut publish_body);
    amf0_str("live", &mut publish_body);
    wire.extend_from_slice(&build_rtmp_chunk_fmt0(
        5,
        0,
        20,
        1,
        &publish_body,
        chunk_size,
    ));

    stream.write_all(&wire).await.expect("write RTMP commands");

    // 读取服务端返回的控制帧与 onStatus 响应
    let mut resp = Vec::new();
    let mut buf = [0u8; 4096];
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(120), stream.read(&mut buf)).await {
            Ok(Ok(0)) => break,
            Ok(Ok(n)) => {
                resp.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&resp);
                if text.contains("NetStream.Publish.Start")
                    || text.contains("NetStream.Publish.BadName")
                {
                    break;
                }
            }
            Ok(Err(_)) | Err(_) => break,
        }
    }
    resp
}

fn make_mp4_box(btype: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let len = (8 + payload.len()) as u32;
    let mut out = Vec::with_capacity(len as usize);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(btype);
    out.extend_from_slice(payload);
    out
}

fn build_srt_handshake_packet(hs_type: i32, peer_socket_id: u32, sid: Option<&str>) -> Vec<u8> {
    let mut pkt = vec![0u8; 64];
    // 16B Control Header: F=1, Type=0x0000 (Handshake)
    pkt[0..4].copy_from_slice(&0x8000_0000u32.to_be_bytes());
    // CIF: version=5, initial seq=100, hs_type, peer_socket_id
    pkt[16..20].copy_from_slice(&5u32.to_be_bytes());
    pkt[24..28].copy_from_slice(&100u32.to_be_bytes());
    pkt[36..40].copy_from_slice(&(hs_type as u32).to_be_bytes());
    pkt[40..44].copy_from_slice(&peer_socket_id.to_be_bytes());

    if let Some(s) = sid {
        let mut raw = s.as_bytes().to_vec();
        while raw.len() % 4 != 0 {
            raw.push(0);
        }
        let words = (raw.len() / 4) as u16;
        pkt.extend_from_slice(&5u16.to_be_bytes()); // SRT_CMD_SID
        pkt.extend_from_slice(&words.to_be_bytes());
        for chunk in raw.as_chunks::<4>().0 {
            pkt.extend_from_slice(&[chunk[3], chunk[2], chunk[1], chunk[0]]);
        }
    }
    pkt
}

// ============================================================================
//  1. RTMP 推流鉴权拒绝测试
// ============================================================================

#[tokio::test]
async fn rtmp_ingest_rejects_invalid_stream_key() {
    let expected_key = config::live_stream_key();
    if expected_key.trim().is_empty() {
        return;
    }
    let Ok(listener) = TcpListener::bind("127.0.0.1:0").await else {
        return;
    };
    let addr = listener.local_addr().unwrap();
    let hub = new_live_hub();
    let server = tokio::spawn(serve_rtmp_listener(listener, hub.clone()));

    let mut client = TcpStream::connect(addr).await.expect("connect RTMP");
    let resp = rtmp_handshake_and_publish(&mut client, "wrong-stream-key-999999").await;
    let resp_text = String::from_utf8_lossy(&resp);

    assert!(
        resp_text.contains("NetStream.Publish.BadName"),
        "expected NetStream.Publish.BadName, got: {:?}",
        resp_text
    );
    assert!(
        hub.current.read().await.is_none(),
        "unauthorized publish must not activate live session"
    );

    server.abort();
}

// ============================================================================
//  2. RTMP 推流 -> HTTP-FLV GOP 缓存 + WebRTC H.264 RTP 全链路测试
// ============================================================================

#[tokio::test]
async fn rtmp_ingest_to_http_flv_and_webrtc_rtp_pipeline() {
    let Ok(listener) = TcpListener::bind("127.0.0.1:0").await else {
        return;
    };
    let addr = listener.local_addr().unwrap();
    let hub = new_live_hub();
    let server = tokio::spawn(serve_rtmp_listener(listener, hub.clone()));

    let valid_key = config::live_stream_key();
    let mut client = TcpStream::connect(addr).await.expect("connect RTMP");
    let resp = rtmp_handshake_and_publish(&mut client, &valid_key).await;
    let resp_text = String::from_utf8_lossy(&resp);
    assert!(
        resp_text.contains("NetStream.Publish.Start"),
        "expected NetStream.Publish.Start, got: {:?}",
        resp_text
    );

    // 确认 LiveHub 已进入 obs_rtmp 直播会话
    {
        let cur = hub.current.read().await;
        let sess = cur.as_ref().expect("live session should be active");
        assert_eq!(sess.ingest_source, "obs_rtmp");
    }

    // 发送 AVC 序列头（SPS + PPS）、AAC 序列头与一个 IDR 关键帧（> 1180B 以覆盖 FU-A 分片）
    let avc_seq_header = vec![
        0x17, 0x00, 0x00, 0x00, 0x00, // FLV AVC sequence header
        0x01, 0x42, 0xC0, 0x1F, 0xFF, // version, profile, compat, level, len_size=4
        0xE1, 0x00, 0x04, 0x67, 0x42, 0xC0, 0x1F, // 1 SPS
        0x01, 0x00, 0x03, 0x68, 0xCE, 0x38, // 1 PPS
    ];
    let aac_seq_header = vec![0xAF, 0x00, 0x12, 0x10];
    let mut idr_nal = vec![0x65u8];
    idr_nal.resize(1500, 0xAA);
    let mut idr_tag = vec![0x17, 0x01, 0x00, 0x00, 0x00];
    idr_tag.extend_from_slice(&(idr_nal.len() as u32).to_be_bytes());
    idr_tag.extend_from_slice(&idr_nal);

    let mut media_wire = Vec::new();
    media_wire.extend_from_slice(&build_rtmp_chunk_fmt0(4, 0, 9, 1, &avc_seq_header, 4096));
    media_wire.extend_from_slice(&build_rtmp_chunk_fmt0(4, 0, 8, 1, &aac_seq_header, 4096));
    media_wire.extend_from_slice(&build_rtmp_chunk_fmt0(4, 33, 9, 1, &idr_tag, 4096));
    client
        .write_all(&media_wire)
        .await
        .expect("write RTMP media");

    // 轮询等待异步消费完成
    let mut ready = false;
    for _ in 0..30 {
        if hub.flv_has_codec_header() && hub.webrtc_packet_counts().0 >= 4 {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        ready,
        "RTMP media should populate both HTTP-FLV header and WebRTC RTP counts (counts={:?})",
        hub.webrtc_packet_counts()
    );

    // 验证 HTTP-FLV 首屏快照包含合法 FLV 头、序列头与 IDR GOP 标签
    let (prefix, gop, last_seq) = hub.flv_bootstrap_snapshot();
    assert!(prefix.starts_with(&FLV_HEADER_BYTES));
    assert!(prefix.len() > FLV_HEADER_BYTES.len());
    assert_eq!(gop.len(), 1);
    assert!(last_seq >= 3);

    // 验证 WebRTC H.264 轨道已收到 SPS + PPS + 2 个 FU-A 分片 = 4 个 RTP 包
    assert!(hub.is_webrtc_active());
    assert_eq!(hub.webrtc_packet_counts().0, 4);

    // 断开推流端后会话应自动回收
    drop(client);
    let mut stopped = false;
    for _ in 0..30 {
        if hub.current.read().await.is_none() {
            stopped = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(stopped, "dropping RTMP publisher should stop live session");

    server.abort();
}

// ============================================================================
//  3. SRT v5 UDP 握手、StreamID 鉴权、保活、ACK 与 Shutdown 生命周期测试
// ============================================================================

#[tokio::test]
async fn srt_v5_udp_handshake_auth_and_session_lifecycle() {
    let Ok(server_sock) = UdpSocket::bind("127.0.0.1:0").await else {
        return;
    };
    let server_addr = server_sock.local_addr().unwrap();
    let hub = new_live_hub();
    let server = tokio::spawn(serve_srt_socket(server_sock, hub.clone()));

    let client = UdpSocket::bind("127.0.0.1:0")
        .await
        .expect("bind UDP client");
    let peer_sock_id = 0x2233_4455u32;
    let mut buf = [0u8; 2048];

    // 1. Induction 握手（hs_type = 1）
    let ind = build_srt_handshake_packet(1, peer_sock_id, None);
    client.send_to(&ind, server_addr).await.unwrap();
    let (n, _) = tokio::time::timeout(Duration::from_secs(2), client.recv_from(&mut buf))
        .await
        .expect("SRT induction timeout")
        .unwrap();
    assert_eq!(n, 64);
    assert_eq!(&buf[0..4], &0x8000_0000u32.to_be_bytes());
    assert_eq!(
        u32::from_be_bytes([buf[12], buf[13], buf[14], buf[15]]),
        peer_sock_id
    );

    // 2. 错误 StreamID 的 Conclusion 握手应被拒绝（不开启会话）
    let expected_key = config::live_stream_key();
    if !expected_key.trim().is_empty() {
        let bad_concl =
            build_srt_handshake_packet(-1, peer_sock_id, Some("#!::r=invalid-srt-key,m=publish"));
        client.send_to(&bad_concl, server_addr).await.unwrap();
        let no_reply =
            tokio::time::timeout(Duration::from_millis(150), client.recv_from(&mut buf)).await;
        assert!(
            no_reply.is_err(),
            "unauthorized SRT conclusion must be ignored"
        );
        assert!(hub.current.read().await.is_none());
    }

    // 3. 合法 StreamID 的 Conclusion 握手（hs_type = -1）应返回 HSRSP 并启动 obs_srt 会话
    let valid_sid = format!("#!::r={},m=publish", expected_key);
    let ok_concl = build_srt_handshake_packet(-1, peer_sock_id, Some(&valid_sid));
    client.send_to(&ok_concl, server_addr).await.unwrap();
    let (n, _) = tokio::time::timeout(Duration::from_secs(2), client.recv_from(&mut buf))
        .await
        .expect("SRT conclusion timeout")
        .unwrap();
    assert_eq!(
        n, 80,
        "SRT conclusion reply should include 16B HSRSP extension"
    );
    let local_socket_id = u32::from_be_bytes([buf[40], buf[41], buf[42], buf[43]]);
    assert_ne!(local_socket_id, 0);

    {
        let cur = hub.current.read().await;
        let sess = cur.as_ref().expect("SRT session should be active");
        assert_eq!(sess.ingest_source, "obs_srt");
    }

    // 4. Keepalive 保活回显（ctrl_type = 0x0001）
    let mut ka = Vec::with_capacity(16);
    ka.extend_from_slice(&0x8001_0000u32.to_be_bytes());
    ka.extend_from_slice(&0u32.to_be_bytes());
    ka.extend_from_slice(&0u32.to_be_bytes());
    ka.extend_from_slice(&local_socket_id.to_be_bytes());
    client.send_to(&ka, server_addr).await.unwrap();
    let (n, _) = tokio::time::timeout(Duration::from_secs(2), client.recv_from(&mut buf))
        .await
        .expect("SRT keepalive timeout")
        .unwrap();
    assert_eq!(n, 16);
    assert_eq!(&buf[0..2], &[0x80, 0x01]);

    // 5. 发送数据包并等待周期 ACK（>= 25ms）
    tokio::time::sleep(Duration::from_millis(35)).await;
    let mut data_pkt = Vec::with_capacity(16 + 188);
    data_pkt.extend_from_slice(&101u32.to_be_bytes()); // F=0, seq=101
    data_pkt.extend_from_slice(&0xC000_0001u32.to_be_bytes());
    data_pkt.extend_from_slice(&1000u32.to_be_bytes());
    data_pkt.extend_from_slice(&local_socket_id.to_be_bytes());
    data_pkt.extend_from_slice(&[0x47u8; 188]); // MPEG-TS sync byte payload
    client.send_to(&data_pkt, server_addr).await.unwrap();

    let (n, _) = tokio::time::timeout(Duration::from_secs(2), client.recv_from(&mut buf))
        .await
        .expect("SRT ACK timeout")
        .unwrap();
    assert_eq!(n, 44);
    assert_eq!(&buf[0..2], &[0x80, 0x02]); // ACK control packet
    let next_expected = u32::from_be_bytes([buf[16], buf[17], buf[18], buf[19]]);
    assert_eq!(next_expected, 102);

    // 6. 发送 Shutdown 控制包（ctrl_type = 0x0005）正常下播
    let mut shutdown = Vec::with_capacity(16);
    shutdown.extend_from_slice(&0x8005_0000u32.to_be_bytes());
    shutdown.extend_from_slice(&0u32.to_be_bytes());
    shutdown.extend_from_slice(&0u32.to_be_bytes());
    shutdown.extend_from_slice(&local_socket_id.to_be_bytes());
    client.send_to(&shutdown, server_addr).await.unwrap();

    let mut stopped = false;
    for _ in 0..30 {
        if hub.current.read().await.is_none() {
            stopped = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    assert!(stopped, "SRT Shutdown should stop live session");

    server.abort();
}

// ============================================================================
//  4. fMP4 -> LL-HLS 播放列表、init.mp4 与 Partial Segment 阻塞重载链路测试
// ============================================================================

#[tokio::test]
async fn llhls_playlist_and_init_segment_pipeline() {
    let hub = new_live_hub();
    hub.start_external_ingest(
        "obs_rtmp",
        "LL-HLS 集成测试".into(),
        String::new(),
        true,
        true,
    )
    .await;

    let ftyp = make_mp4_box(b"ftyp", b"iso5\x00\x00\x00\x01");
    let moov = make_mp4_box(b"moov", b"avc1mp4a_init");
    let moof0 = make_mp4_box(b"moof", b"frag_0");
    let mdat0 = make_mp4_box(b"mdat", b"video_payload_0");

    let mut initial_stream = Vec::new();
    initial_stream.extend_from_slice(&ftyp);
    initial_stream.extend_from_slice(&moov);
    initial_stream.extend_from_slice(&moof0);
    initial_stream.extend_from_slice(&mdat0);
    hub.push_chunk(initial_stream);

    // 1. 验证播放列表符合 RFC 8216bis LL-HLS 规范
    let m3u8 = hub
        .llhls_playlist(None, None)
        .await
        .expect("LL-HLS playlist should be available");
    assert!(m3u8.contains("#EXTM3U"));
    assert!(m3u8.contains("#EXT-X-VERSION:9"));
    assert!(m3u8.contains("CAN-BLOCK-RELOAD=YES"));
    assert!(m3u8.contains("#EXT-X-MAP:URI=\"/api/live/hls/init.mp4\""));
    assert!(m3u8.contains("#EXT-X-PART:DURATION="));
    assert!(m3u8.contains("#EXT-X-PRELOAD-HINT:TYPE=PART,URI=\"/api/live/hls/part_1.m4s\""));

    // 2. 验证 init.mp4 与 part_0.m4s 资产内容与 MIME 类型
    let (init_bytes, init_ct) = hub
        .llhls_asset("init.mp4")
        .await
        .expect("init.mp4 should be served");
    assert_eq!(init_ct, "video/mp4");
    let mut expected_init = ftyp;
    expected_init.extend_from_slice(&moov);
    assert_eq!(init_bytes, expected_init);

    let (part0_bytes, part0_ct) = hub
        .llhls_asset("part_0.m4s")
        .await
        .expect("part_0.m4s should be served");
    assert_eq!(part0_ct, "video/iso.segment");
    let mut expected_part0 = moof0;
    expected_part0.extend_from_slice(&mdat0);
    assert_eq!(part0_bytes, expected_part0);

    // 3. 验证 Preload Hint 阻塞等待：请求尚未到达的 part_1.m4s，由后台推送新分片唤醒
    let waiter_hub = hub.clone();
    let waiter = tokio::spawn(async move { waiter_hub.llhls_asset("part_1.m4s").await });
    tokio::time::sleep(Duration::from_millis(60)).await;

    let moof1 = make_mp4_box(b"moof", b"frag_1");
    let mdat1 = make_mp4_box(b"mdat", b"video_payload_1");
    let mut next_seg = moof1.clone();
    next_seg.extend_from_slice(&mdat1);
    hub.push_chunk(next_seg.clone());

    let (part1_bytes, part1_ct) = tokio::time::timeout(Duration::from_secs(2), waiter)
        .await
        .expect("preload hint wait timeout")
        .expect("waiter join")
        .expect("part_1.m4s should be delivered once pushed");
    assert_eq!(part1_ct, "video/iso.segment");
    assert_eq!(part1_bytes, next_seg);

    hub.stop().await;
}
