//! 源站兜底转封装（RTP -> fMP4 / fMP4 -> HTTP-FLV）与 FFmpeg 管道管理。

use super::LiveHub;
use super::media_assembly::{
    FlvByteStreamParser, H264RtpDepayloader, extract_h264_sps_pps_from_rtp,
};
use super::types::{SRTP_KIND_AUDIO, SRTP_KIND_VIDEO};
use crate::runtime::new_background_tokio_command;
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use std::{
    net::{SocketAddr, UdpSocket},
    process::Stdio,
    sync::{
        Arc, RwLock as StdRwLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    sync::{broadcast, mpsc},
};

/// 源站穿透兜底直喂通道状态：优先经本机回环 UDP 喂给 `ffmpeg`（音视频全轨道），
/// 若 4 秒内未出首帧则自动切换为零 UDP 裸 H.264 管道（`pipe:0`）兜底。
#[derive(Default)]
pub(super) struct OriginRelayFeeder {
    pub(super) sender: Option<UdpSocket>,
    pub(super) video_target: Option<SocketAddr>,
    pub(super) audio_target: Option<SocketAddr>,
    pub(super) fwd_video_pkts: AtomicU64,
    pub(super) fwd_audio_pkts: AtomicU64,
    pub(super) pipe_tx: Option<mpsc::Sender<Vec<u8>>>,
    pub(super) pipe_bytes: AtomicU64,
    pub(super) h264_depay: H264RtpDepayloader,
    pub(super) sps: Option<Vec<u8>>,
    pub(super) pps: Option<Vec<u8>>,
    pub(super) video_pt: Option<u8>,
    pub(super) audio_pt: Option<u8>,
    pub(super) status: String,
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

impl LiveHub {
    /// 停止并清理源站端口（`/ws/live` fMP4）兜底转封装后台任务。
    pub(super) async fn stop_origin_relay(&self) {
        self.origin_relay_active.store(false, Ordering::Relaxed);
        let handle = self.origin_relay_task.lock().await.take();
        if let Some(handle) = handle {
            handle.abort();
        }
        if let Ok(mut f) = self.origin_relay_feeder.write() {
            f.reset();
        }
    }

    pub(super) fn set_origin_relay_status(&self, status: impl Into<String>) {
        if let Ok(mut f) = self.origin_relay_feeder.write() {
            f.status = status.into();
        }
    }

    /// 从刚收到的原始 `SRTP` RTP 包中提取 H.264 SPS/PPS 与 Payload Type，
    /// 并按当前模式通过本机回环 UDP（阶段 1）或零 UDP 裸 H.264 管道（阶段 2）喂给 `ffmpeg`。
    pub(super) fn feed_origin_relay_rtp(&self, kind: u8, rtp: &[u8]) {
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
            if let (Some(sock), Some(dst)) = (&f.sender, send_target)
                && sock.send_to(rtp, dst).is_ok()
            {
                if kind == SRTP_KIND_VIDEO {
                    f.fwd_video_pkts.fetch_add(1, Ordering::Relaxed);
                } else {
                    f.fwd_audio_pkts.fetch_add(1, Ordering::Relaxed);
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
                if f.sender.is_none()
                    && (f.video_target.is_some() || f.audio_target.is_some())
                    && let Ok(sock) = UdpSocket::bind("127.0.0.1:0")
                {
                    let _ = sock.set_nonblocking(true);
                    f.sender = Some(sock);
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
                                if let Some(ref tx) = f.pipe_tx
                                    && tx.try_send(annex_b).is_ok()
                                {
                                    f.pipe_bytes.fetch_add(len, Ordering::Relaxed);
                                }
                            }
                        } else if let (Some(sock), Some(dst)) = (&f.sender, f.video_target)
                            && !has_sender
                            && sock.send_to(rtp, dst).is_ok()
                        {
                            f.fwd_video_pkts.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    SRTP_KIND_AUDIO => {
                        f.audio_pt = Some(pt);
                        if let (Some(sock), Some(dst)) = (&f.sender, f.audio_target)
                            && !has_sender
                            && sock.send_to(rtp, dst).is_ok()
                        {
                            f.fwd_audio_pkts.fetch_add(1, Ordering::Relaxed);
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
        if let Some(ref handle) = *guard
            && !handle.is_finished()
        {
            return;
        }
        let Some(ffmpeg_bin) = self.hooks.find_ffmpeg() else {
            self.set_origin_relay_status("服务端未找到 ffmpeg");
            self.hooks
                .log_warn("[OriginRelay] 未找到 ffmpeg，无法启用 30087 源站穿透兜底流".to_string());
            return;
        };
        let hub = self.clone();
        let port = self.hooks.server_port();
        self.origin_relay_active.store(true, Ordering::Relaxed);
        self.set_origin_relay_status("等待推流端首帧/SPS");
        self.hooks.log_info(format!(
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
            let sdp_path = std::env::temp_dir()
                .join(format!("sanctuary-origin-relay-{}.sdp", std::process::id()));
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
                        if prefer_h264_pipe
                            || !cur_sess.has_audio
                            || audio_ready
                            || waited_after_sps_ms >= 500
                        {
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
                    let mut cmd = new_background_tokio_command(&ffmpeg_bin);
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
                                        if !trimmed.is_empty()
                                            && let Ok(mut g) = err_ref.write()
                                        {
                                            *g = trimmed.chars().take(160).collect();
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
                                                hub.hooks().log_info(format!(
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
                                let detail =
                                    last_err.read().ok().map(|g| g.clone()).unwrap_or_default();
                                let fed = hub
                                    .origin_relay_feeder
                                    .read()
                                    .map(|f| f.pipe_bytes.load(Ordering::Relaxed))
                                    .unwrap_or(0);
                                let code_str = status
                                    .and_then(|s| s.code())
                                    .map(|c| c.to_string())
                                    .unwrap_or_else(|| "?".to_string());
                                if timed_out {
                                    hub.set_origin_relay_status(format!(
                                        "零UDP管道首帧超时(已喂{}B): {}",
                                        fed,
                                        detail.chars().take(60).collect::<String>()
                                    ));
                                    hub.hooks().log_warn(format!("[OriginRelay] 零UDP管道 6 秒未出首帧 (fed={}B, err={})，重试中", fed, detail));
                                } else if detail.is_empty() {
                                    hub.set_origin_relay_status(format!(
                                        "零UDP管道退出(code={}, {}B)",
                                        code_str, total_bytes
                                    ));
                                    hub.hooks().log_warn(format!("[OriginRelay] 零UDP管道 ffmpeg 已退出 (status={}, bytes={}, fed={}B)", code_str, total_bytes, fed));
                                } else {
                                    hub.set_origin_relay_status(format!(
                                        "零UDP管道错误({}): {}",
                                        code_str,
                                        detail.chars().take(72).collect::<String>()
                                    ));
                                    hub.hooks().log_warn(format!("[OriginRelay] 零UDP管道 ffmpeg 退出 (status={}, bytes={}, fed={}B): {}", code_str, total_bytes, fed, detail));
                                }
                            }
                        }
                        Err(e) => {
                            hub.set_origin_relay_status(format!("启动 ffmpeg 失败: {}", e));
                            hub.hooks().log_warn(format!(
                                "[OriginRelay] 启动零UDP管道 ffmpeg 失败: {}",
                                e
                            ));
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
                let v_port = if use_video {
                    pick_even_udp_port(None)
                } else {
                    None
                };
                let a_port = if use_audio {
                    pick_even_udp_port(v_port)
                } else {
                    None
                };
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
                let mut cmd = new_background_tokio_command(&ffmpeg_bin);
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
                            if f.sender.is_none()
                                && let Ok(sock) = UdpSocket::bind("127.0.0.1:0")
                            {
                                let _ = sock.set_nonblocking(true);
                                f.sender = Some(sock);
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
                                    if !trimmed.is_empty()
                                        && let Ok(mut g) = err_ref.write()
                                    {
                                        *g = trimmed.chars().take(160).collect();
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
                                            hub.hooks().log_info(format!(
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
                            .map(|f| {
                                (
                                    f.fwd_video_pkts.load(Ordering::Relaxed),
                                    f.fwd_audio_pkts.load(Ordering::Relaxed),
                                )
                            })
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
                            let detail =
                                last_err.read().ok().map(|g| g.clone()).unwrap_or_default();
                            let code_str = status
                                .and_then(|s| s.code())
                                .map(|c| c.to_string())
                                .unwrap_or_else(|| "?".to_string());
                            if (timed_out || total_bytes == 0) && use_video {
                                prefer_h264_pipe = true;
                                hub.set_origin_relay_status("UDP首帧超时，切换零UDP直连管道");
                                hub.hooks().log_warn(format!(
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
                                hub.hooks().log_warn(format!(
                                    "[OriginRelay] ffmpeg 已退出 (status={}, bytes={}, fwd V={}, A={})，1 秒后自动重试",
                                    code_str, total_bytes, fwd_v, fwd_a
                                ));
                            } else {
                                hub.set_origin_relay_status(format!(
                                    "ffmpeg错误({}): {}",
                                    code_str,
                                    detail.chars().take(80).collect::<String>()
                                ));
                                hub.hooks().log_warn(format!(
                                    "[OriginRelay] ffmpeg 退出 (status={}, bytes={}, fwd V={}, A={}): {}",
                                    code_str, total_bytes, fwd_v, fwd_a, detail
                                ));
                            }
                        }
                    }
                    Err(e) => {
                        hub.set_origin_relay_status(format!("启动 ffmpeg 失败: {}", e));
                        hub.hooks()
                            .log_warn(format!("[OriginRelay] 启动 ffmpeg 失败: {}", e));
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

    /// 若当前尚未产生原生 FLV 流（例如 Deck 或 SRT 推流），按需拉起零重编码 fMP4 -> FLV 后台转封装任务。
    pub async fn ensure_flv_relay_started(&self) {
        if self.flv_relay_active.swap(true, Ordering::AcqRel) {
            return;
        }
        let Some(ffmpeg_bin) = self.hooks.find_ffmpeg() else {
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

            let mut cmd = new_background_tokio_command(&ffmpeg_bin);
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
}

/// 探测一对空闲的本机回环偶数 UDP 端口 `(P, P+1)`（供 `ffmpeg` RTP/RTCP 绑定，避免冲突）。
fn pick_even_udp_port(exclude: Option<u16>) -> Option<u16> {
    for _ in 0..32 {
        let probe = UdpSocket::bind("127.0.0.1:0").ok()?;
        let raw = probe.local_addr().ok()?.port();
        drop(probe);
        let even = if raw % 2 == 0 {
            raw
        } else {
            raw.saturating_add(1)
        };
        if !(1024..65534).contains(&even) {
            continue;
        }
        if let Some(ex) = exclude
            && (even == ex || even == ex.saturating_add(1) || even.saturating_add(1) == ex)
        {
            continue;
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
