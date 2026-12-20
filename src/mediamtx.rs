//! # MediaMTX 媒体服务器桥接模块
//!
//! 将 `sanctuary-core` 收到的 `SRTP` 原始 RTP 包（H.264 + Opus）通过本机 RTSP Interleaved TCP
//! 零重封装推送至 [MediaMTX](https://github.com/bluenviron/mediamtx)，并将观众端
//! `POST /api/live/whep` 信令反向代理至 MediaMTX 的 WHEP 端点：
//! - 复用 MediaMTX 内置的 Pion WebRTC 栈，同时支持 **IPv4 + IPv6** 与 **UDP + TCP（`:8189`）**，
//!   解决手机端 Chrome 在 VPN / 复杂 NAT 环境下 UDP 丢包或 DTLS 握手卡死的问题；
//! - `sanctuary-deck` 无需任何改动，继续通过单条已鉴权的 `/ws/deck` WebSocket 推流；
//! - 支持自动拉起本机 `mediamtx` 进程（或在检测到已运行的外部 MediaMTX 时直接复用），
//!   若本机未安装 MediaMTX 则自动回退到内置 `webrtc-rs` 引擎。

use std::{
    net::IpAddr,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Mutex,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpStream, tcp::OwnedWriteHalf},
    sync::Mutex as TokioMutex,
    task::JoinHandle,
};

/// MediaMTX 连接与自托管配置。
#[derive(Clone, Debug)]
pub struct MediaMtxConfig {
    /// RTSP 推流地址（默认 `127.0.0.1:8554`）。
    pub rtsp_addr: String,
    /// WHEP HTTP 地址（默认 `127.0.0.1:8889`）。
    pub whep_addr: String,
    /// 流路径名（默认 `live`）。
    pub path_name: String,
    /// WebRTC ICE 媒体端口（同时监听 UDP 与 TCP，默认 `8189`）。
    pub webrtc_port: u16,
    /// 可选公网/frp TCP 转发地址（`SANCTUARY_MEDIAMTX_PUBLIC_TCP=host:port`，映射到本机 `8189` TCP 端口）。
    pub public_tcp_addr: Option<String>,
    /// 是否显式禁用 MediaMTX 桥接（`SANCTUARY_MEDIAMTX_DISABLE=1`）。
    pub disabled: bool,
}

impl MediaMtxConfig {
    /// 从环境变量加载配置（缺省使用本机标准端口）。
    pub fn from_env() -> Self {
        let disabled = std::env::var("SANCTUARY_MEDIAMTX_DISABLE")
            .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
            .unwrap_or(false);
        let rtsp_addr = std::env::var("SANCTUARY_MEDIAMTX_RTSP_ADDR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "127.0.0.1:8554".to_string());
        let whep_addr = std::env::var("SANCTUARY_MEDIAMTX_WHEP_ADDR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "127.0.0.1:8889".to_string());
        let path_name = std::env::var("SANCTUARY_MEDIAMTX_PATH")
            .ok()
            .map(|s| s.trim().trim_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "live".to_string());
        let webrtc_port = std::env::var("SANCTUARY_MEDIAMTX_WEBRTC_PORT")
            .ok()
            .and_then(|s| s.trim().parse::<u16>().ok())
            .filter(|&p| p > 0)
            .unwrap_or(8189);
        let public_tcp_addr = std::env::var("SANCTUARY_MEDIAMTX_PUBLIC_TCP")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        Self {
            rtsp_addr,
            whep_addr,
            path_name,
            webrtc_port,
            public_tcp_addr,
            disabled,
        }
    }

    /// 生成供自托管 `mediamtx` 进程使用的最小 YAML 配置。
    pub fn render_yaml(&self) -> String {
        format!(
            concat!(
                "logLevel: warn\n",
                "readTimeout: 60s\n",
                "writeTimeout: 60s\n",
                "rtsp: yes\n",
                "rtspTransports: [tcp]\n",
                "rtspAddress: {rtsp}\n",
                "rtmp: no\n",
                "hls: no\n",
                "srt: no\n",
                "webrtc: yes\n",
                "webrtcAddress: {whep}\n",
                "webrtcLocalUDPAddress: :{port}\n",
                "webrtcLocalTCPAddress: :{port}\n",
                "webrtcIPsFromInterfaces: yes\n",
                "paths:\n",
                "  {path}:\n",
                "    overridePublisher: yes\n"
            ),
            rtsp = self.rtsp_addr,
            whep = self.whep_addr,
            port = self.webrtc_port,
            path = self.path_name,
        )
    }
}

/// 在常见路径中查找 `mediamtx` 可执行文件。
pub fn find_mediamtx_binary() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("SANCTUARY_MEDIAMTX_BIN") {
        let p = PathBuf::from(explicit.trim());
        if p.is_file() {
            return Some(p);
        }
    }

    let bin_name = if cfg!(windows) {
        "mediamtx.exe"
    } else {
        "mediamtx"
    };

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join(bin_name));
            candidates.push(dir.join("bin").join(bin_name));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join(bin_name));
        candidates.push(cwd.join("bin").join(bin_name));
        candidates.push(cwd.join("tools").join(bin_name));
    }
    #[cfg(not(windows))]
    {
        candidates.push(PathBuf::from("/opt/homebrew/bin/mediamtx"));
        candidates.push(PathBuf::from("/usr/local/bin/mediamtx"));
        candidates.push(PathBuf::from("/usr/bin/mediamtx"));
    }

    for c in candidates {
        if c.is_file() {
            return Some(c);
        }
    }

    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let p = dir.join(bin_name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// 构造推送至 MediaMTX 的 RTSP `ANNOUNCE` SDP（H.264 PT=96 + Opus PT=111）。
pub fn build_rtsp_announce_sdp(has_video: bool, has_audio: bool) -> String {
    let mut sdp = String::from(
        "v=0\r\n\
o=- 0 0 IN IP4 127.0.0.1\r\n\
s=sanctuary-live\r\n\
c=IN IP4 127.0.0.1\r\n\
t=0 0\r\n",
    );
    let mut track_id = 0usize;
    if has_video {
        sdp.push_str(&format!(
            "m=video 0 RTP/AVP 96\r\n\
a=rtpmap:96 H264/90000\r\n\
a=fmtp:96 packetization-mode=1\r\n\
a=control:trackID={}\r\n",
            track_id
        ));
        track_id += 1;
    }
    if has_audio {
        sdp.push_str(&format!(
            "m=audio 0 RTP/AVP 111\r\n\
a=rtpmap:111 opus/48000/2\r\n\
a=fmtp:111 minptime=10;useinbandfec=1\r\n\
a=control:trackID={}\r\n",
            track_id
        ));
    }
    sdp
}

/// 从 MediaMTX 返回的 WHEP SDP Answer 中过滤掉不可路由的 VPN Fake-IP 与链路本地候选，
/// 同时保留全部合法的 IPv4/IPv6 UDP 与 TCP 候选；若过滤后无候选则回退保留原 SDP。
pub fn filter_whep_answer_sdp<F>(sdp: &str, is_allowed_ip: F) -> String
where
    F: Fn(IpAddr) -> bool,
{
    let mut kept_candidates = 0usize;
    let mut total_candidates = 0usize;
    let mut out = String::with_capacity(sdp.len());
    for line in sdp.split('\n') {
        let trimmed = line.trim_end_matches('\r');
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with("a=candidate:") {
            total_candidates += 1;
            let keep = trimmed
                .split_whitespace()
                .nth(4)
                .and_then(|s| s.parse::<IpAddr>().ok())
                .map(&is_allowed_ip)
                .unwrap_or(true);
            if !keep {
                continue;
            }
            kept_candidates += 1;
        }
        out.push_str(trimmed);
        out.push_str("\r\n");
    }
    if total_candidates > 0 && kept_candidates == 0 {
        return sdp.to_string();
    }
    out
}

/// 判断 IP 是否为代理软件（Clash/Mihomo 等）常见的 Fake-IP 或 RFC 基准测试段（`198.18.0.0/15`、`2001:2::/48`）。
pub fn is_fake_or_benchmark_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            o[0] == 198 && (o[1] == 18 || o[1] == 19)
        }
        IpAddr::V6(v6) => {
            let s = v6.segments();
            s[0] == 0x2001 && s[1] == 0x0002 && s[2] == 0x0000
        }
    }
}

/// WHEP 协商时的候选链路模式：
/// - `Auto`：保留局域网/公网直连候选，并在配置了 `SANCTUARY_MEDIAMTX_PUBLIC_TCP` 时同时附加 frp TCP 候选；
/// - `ServerDirect`：仅保留局域网候选与自动探测到的服务端公网 IPv4/IPv6 直连候选（UDP + TCP），不注入 frp；
/// - `ServerFrp`：剔除全部直连候选，仅下发 frp 公网 TCP 候选，确保降级到内网穿透时快速建链。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhepRouteMode {
    Auto,
    ServerDirect,
    ServerFrp,
}

/// 向 WHEP Answer SDP 注入自动探测到的服务端公网 IPv4/IPv6 直连候选（UDP + TCP passive）。
pub fn inject_public_direct_candidates(sdp: &str, public_ips: &[IpAddr], port: u16) -> String {
    if public_ips.is_empty() || port == 0 {
        return sdp.to_string();
    }
    let mut injected = String::new();
    for (idx, ip) in public_ips.iter().enumerate() {
        if is_fake_or_benchmark_ip(*ip) {
            continue;
        }
        let needle = format!(" {} {} ", ip, port);
        if sdp.contains(&needle) {
            continue;
        }
        let udp_prio = 2122260200u32.saturating_sub((idx * 2) as u32);
        let tcp_prio = 2105524400u32.saturating_sub((idx * 2) as u32);
        injected.push_str(&format!(
            "a=candidate:pubudp{} 1 udp {} {} {} typ host\r\n",
            idx + 1, udp_prio, ip, port
        ));
        injected.push_str(&format!(
            "a=candidate:pubtcp{} 1 tcp {} {} {} typ host tcptype passive\r\n",
            idx + 1, tcp_prio, ip, port
        ));
    }
    if injected.is_empty() {
        return sdp.to_string();
    }
    insert_candidates_in_sdp(sdp, &injected)
}

/// 剔除 SDP 中原有的直连候选，仅保留 frp 公网 TCP 候选（`tcptype passive`）。
pub fn replace_with_frp_tcp_candidates(sdp: &str, addrs: &[(IpAddr, u16)]) -> String {
    if addrs.is_empty() {
        return sdp.to_string();
    }
    let mut stripped = String::with_capacity(sdp.len());
    for line in sdp.split('\n') {
        let trimmed = line.trim_end_matches('\r');
        if trimmed.is_empty() || trimmed.starts_with("a=candidate:") {
            continue;
        }
        stripped.push_str(trimmed);
        stripped.push_str("\r\n");
    }
    inject_public_tcp_candidates(&stripped, addrs)
}

/// 向 WHEP Answer SDP 注入公网/frp TCP ICE 候选（`tcptype passive`），使外网访客可通过 frp TCP 转发直连 MediaMTX `:8189`。
pub fn inject_public_tcp_candidates(sdp: &str, addrs: &[(IpAddr, u16)]) -> String {
    if addrs.is_empty() {
        return sdp.to_string();
    }
    let mut injected = String::new();
    for (idx, (ip, port)) in addrs.iter().enumerate() {
        let prio = 2105524479u32.saturating_sub(idx as u32);
        injected.push_str(&format!(
            "a=candidate:frptcp{} 1 tcp {} {} {} typ host tcptype passive\r\n",
            idx + 1, prio, ip, port
        ));
    }
    insert_candidates_in_sdp(sdp, &injected)
}

fn insert_candidates_in_sdp(sdp: &str, injected: &str) -> String {
    if let Some(pos) = sdp.find("a=end-of-candidates") {
        let mut out = String::with_capacity(sdp.len() + injected.len());
        out.push_str(&sdp[..pos]);
        out.push_str(injected);
        out.push_str(&sdp[pos..]);
        return out;
    }
    let mut out = String::with_capacity(sdp.len() + injected.len());
    out.push_str(sdp);
    if !out.ends_with("\r\n") {
        out.push_str("\r\n");
    }
    out.push_str(injected);
    out
}

/// 活跃的 RTSP Interleaved TCP 推流会话。
struct RtspSession {
    writer: OwnedWriteHalf,
    reader_task: JoinHandle<()>,
    video_channel: Option<u8>,
    audio_channel: Option<u8>,
    rtsp_url: String,
    session_id: String,
    next_cseq: u32,
}

impl RtspSession {
    async fn connect(
        rtsp_addr: &str,
        path_name: &str,
        has_video: bool,
        has_audio: bool,
    ) -> Result<Self, String> {
        if !has_video && !has_audio {
            return Err("至少需要视频或音频轨道".into());
        }
        let mut stream = tokio::time::timeout(
            Duration::from_secs(2),
            TcpStream::connect(rtsp_addr),
        )
        .await
        .map_err(|_| format!("连接 MediaMTX RTSP ({}) 超时", rtsp_addr))?
        .map_err(|e| format!("连接 MediaMTX RTSP ({}) 失败: {}", rtsp_addr, e))?;
        let _ = stream.set_nodelay(true);

        let rtsp_url = format!("rtsp://{}/{}", rtsp_addr, path_name);
        let sdp = build_rtsp_announce_sdp(has_video, has_audio);

        let mut cseq = 1u32;
        let announce_req = format!(
            "ANNOUNCE {url} RTSP/1.0\r\n\
CSeq: {cseq}\r\n\
Content-Type: application/sdp\r\n\
Content-Length: {len}\r\n\
\r\n\
{sdp}",
            url = rtsp_url,
            cseq = cseq,
            len = sdp.len(),
            sdp = sdp
        );
        let (code, _) = rtsp_roundtrip(&mut stream, &announce_req).await?;
        if code != 200 {
            return Err(format!("MediaMTX RTSP ANNOUNCE 返回 {}", code));
        }

        let mut session_id = String::new();
        let mut track_id = 0usize;
        let mut video_channel = None;
        let mut audio_channel = None;

        if has_video {
            cseq += 1;
            let ch = (track_id * 2) as u8;
            let req = format!(
                "SETUP {url}/trackID={tid} RTSP/1.0\r\n\
CSeq: {cseq}\r\n\
Transport: RTP/AVP/TCP;unicast;interleaved={ch}-{rtcp};mode=record\r\n\
\r\n",
                url = rtsp_url,
                tid = track_id,
                cseq = cseq,
                ch = ch,
                rtcp = ch + 1
            );
            let (code, headers) = rtsp_roundtrip(&mut stream, &req).await?;
            if code != 200 {
                return Err(format!("MediaMTX RTSP SETUP(video) 返回 {}", code));
            }
            if let Some(sid) = extract_rtsp_session(&headers) {
                session_id = sid;
            }
            video_channel = Some(ch);
            track_id += 1;
        }

        if has_audio {
            cseq += 1;
            let ch = (track_id * 2) as u8;
            let mut req = format!(
                "SETUP {url}/trackID={tid} RTSP/1.0\r\n\
CSeq: {cseq}\r\n\
Transport: RTP/AVP/TCP;unicast;interleaved={ch}-{rtcp};mode=record\r\n",
                url = rtsp_url,
                tid = track_id,
                cseq = cseq,
                ch = ch,
                rtcp = ch + 1
            );
            if !session_id.is_empty() {
                req.push_str(&format!("Session: {}\r\n", session_id));
            }
            req.push_str("\r\n");
            let (code, headers) = rtsp_roundtrip(&mut stream, &req).await?;
            if code != 200 {
                return Err(format!("MediaMTX RTSP SETUP(audio) 返回 {}", code));
            }
            if session_id.is_empty() {
                if let Some(sid) = extract_rtsp_session(&headers) {
                    session_id = sid;
                }
            }
            audio_channel = Some(ch);
        }

        cseq += 1;
        let mut record_req = format!(
            "RECORD {url} RTSP/1.0\r\n\
CSeq: {cseq}\r\n\
Range: npt=0.000-\r\n",
            url = rtsp_url,
            cseq = cseq
        );
        if !session_id.is_empty() {
            record_req.push_str(&format!("Session: {}\r\n", session_id));
        }
        record_req.push_str("\r\n");
        let (code, _) = rtsp_roundtrip(&mut stream, &record_req).await?;
        if code != 200 {
            return Err(format!("MediaMTX RTSP RECORD 返回 {}", code));
        }

        let (mut reader, writer) = stream.into_split();
        let reader_task = tokio::spawn(async move {
            let mut sink = [0u8; 2048];
            while let Ok(n) = reader.read(&mut sink).await {
                if n == 0 {
                    break;
                }
            }
        });

        Ok(Self {
            writer,
            reader_task,
            video_channel,
            audio_channel,
            rtsp_url,
            session_id,
            next_cseq: cseq + 1,
        })
    }

    async fn send_rtp(&mut self, is_video: bool, rtp_bytes: &[u8]) -> Result<(), String> {
        let Some(ch) = (if is_video {
            self.video_channel
        } else {
            self.audio_channel
        }) else {
            return Ok(());
        };
        if rtp_bytes.is_empty() || rtp_bytes.len() > u16::MAX as usize {
            return Ok(());
        }
        let len = rtp_bytes.len() as u16;
        let header = [b'$', ch, (len >> 8) as u8, (len & 0xFF) as u8];
        tokio::time::timeout(Duration::from_millis(500), async {
            self.writer
                .write_all(&header)
                .await
                .map_err(|e| format!("RTSP 写入帧头失败: {}", e))?;
            self.writer
                .write_all(rtp_bytes)
                .await
                .map_err(|e| format!("RTSP 写入 RTP 包失败: {}", e))?;
            Ok::<(), String>(())
        })
        .await
        .map_err(|_| "RTSP 写入 RTP 包超时".to_string())??;
        Ok(())
    }

    async fn close(mut self) {
        let mut req = format!(
            "TEARDOWN {} RTSP/1.0\r\nCSeq: {}\r\n",
            self.rtsp_url, self.next_cseq
        );
        if !self.session_id.is_empty() {
            req.push_str(&format!("Session: {}\r\n", self.session_id));
        }
        req.push_str("\r\n");
        self.reader_task.abort();
        let _ = tokio::time::timeout(
            Duration::from_millis(200),
            self.writer.write_all(req.as_bytes()),
        )
        .await;
        let _ = tokio::time::timeout(Duration::from_millis(200), self.writer.shutdown()).await;
    }
}

async fn rtsp_roundtrip(
    stream: &mut TcpStream,
    request: &str,
) -> Result<(u16, Vec<(String, String)>), String> {
    tokio::time::timeout(Duration::from_secs(2), stream.write_all(request.as_bytes()))
        .await
        .map_err(|_| "发送 RTSP 请求超时".to_string())?
        .map_err(|e| format!("发送 RTSP 请求失败: {}", e))?;

    let mut raw = Vec::with_capacity(512);
    let mut byte = [0u8; 1];
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let n = stream
                .read(&mut byte)
                .await
                .map_err(|e| format!("读取 RTSP 响应失败: {}", e))?;
            if n == 0 {
                return Err("MediaMTX RTSP 连接提前关闭".to_string());
            }
            raw.push(byte[0]);
            if raw.len() >= 4 && &raw[raw.len() - 4..] == b"\r\n\r\n" {
                break;
            }
            if raw.len() > 16 * 1024 {
                return Err("RTSP 响应头过长".to_string());
            }
        }
        Ok::<(), String>(())
    })
    .await
    .map_err(|_| "读取 RTSP 响应超时".to_string())??;

    let text = String::from_utf8_lossy(&raw);
    let mut lines = text.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| format!("无效 RTSP 状态行: {}", status_line))?;

    let mut headers = Vec::new();
    let mut content_len = 0usize;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if key == "content-length" {
                content_len = val.parse::<usize>().unwrap_or(0);
            }
            headers.push((key, val));
        }
    }
    if content_len > 0 && content_len <= 64 * 1024 {
        let mut body = vec![0u8; content_len];
        let _ = tokio::time::timeout(Duration::from_secs(2), stream.read_exact(&mut body)).await;
    }
    Ok((code, headers))
}

fn extract_rtsp_session(headers: &[(String, String)]) -> Option<String> {
    headers
        .iter()
        .find(|(k, _)| k == "session")
        .map(|(_, v)| v.split(';').next().unwrap_or("").trim().to_string())
        .filter(|s| !s.is_empty())
}

/// MediaMTX 桥接器：管理可选的本地 `mediamtx` 子进程、RTSP 推流通道与 WHEP 代理。
pub struct MediaMtxBridge {
    config: MediaMtxConfig,
    child: Mutex<Option<Child>>,
    last_stderr: std::sync::Arc<Mutex<String>>,
    publisher: TokioMutex<Option<RtspSession>>,
}

impl MediaMtxBridge {
    /// 创建 MediaMTX 桥接器（不阻塞、不立即启动子进程）。
    pub fn new() -> Self {
        Self {
            config: MediaMtxConfig::from_env(),
            child: Mutex::new(None),
            last_stderr: std::sync::Arc::new(Mutex::new(String::new())),
            publisher: TokioMutex::new(None),
        }
    }

    /// 返回当前 MediaMTX 配置引用。
    pub fn config(&self) -> &MediaMtxConfig {
        &self.config
    }

    /// 返回 MediaMTX WebRTC 媒体端口（默认 8189）。
    pub fn webrtc_port(&self) -> u16 {
        self.config.webrtc_port
    }

    /// 是否已配置服务端内网穿透 TCP 转发地址（`SANCTUARY_MEDIAMTX_PUBLIC_TCP`）。
    pub fn has_public_tcp_frp(&self) -> bool {
        self.config.public_tcp_addr.is_some()
    }

    /// 返回已配置的内网穿透 TCP 地址字符串（用于前端状态展示）。
    pub fn public_tcp_label(&self) -> Option<&str> {
        self.config.public_tcp_addr.as_deref()
    }

    /// 检测 MediaMTX 是否已经运行；若未运行且本机存在 `mediamtx` 可执行文件则自动拉起。
    pub async fn ensure_ready(&self) -> bool {
        if self.config.disabled || cfg!(test) {
            return false;
        }
        if tcp_reachable(&self.config.rtsp_addr).await
            && tcp_reachable(&self.config.whep_addr).await
        {
            return true;
        }

        let Some(bin) = find_mediamtx_binary() else {
            return false;
        };

        if let Err(e) = self.spawn_managed_child(&bin) {
            crate::logger::warn(format!("[MediaMTX] 启动本地进程失败: {}", e));
            return false;
        }

        for _ in 0..25 {
            if tcp_reachable(&self.config.rtsp_addr).await
                && tcp_reachable(&self.config.whep_addr).await
            {
                crate::logger::info(format!(
                    "[MediaMTX] 已就绪 (RTSP={}, WHEP={}, WebRTC UDP+TCP=:{})",
                    self.config.rtsp_addr, self.config.whep_addr, self.config.webrtc_port
                ));
                return true;
            }
            if let Some(err_msg) = self.check_child_exited_early() {
                crate::logger::warn(format!(
                    "[MediaMTX] 进程启动后立即退出（{}），将回退至内置 WebRTC",
                    err_msg
                ));
                return false;
            }
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
        crate::logger::warn("[MediaMTX] 进程已拉起但端口未在 3 秒内就绪，将回退至内置 WebRTC");
        false
    }

    fn check_child_exited_early(&self) -> Option<String> {
        let mut guard = self.child.lock().ok()?;
        let child = guard.as_mut()?;
        let status = child.try_wait().ok()??;
        *guard = None;
        let detail = self
            .last_stderr
            .lock()
            .ok()
            .map(|g| g.clone())
            .unwrap_or_default();
        if detail.is_empty() {
            Some(format!("status={}", status))
        } else {
            Some(format!("status={}, {}", status, detail))
        }
    }

    fn spawn_managed_child(&self, bin: &Path) -> Result<(), String> {
        let mut guard = self
            .child
            .lock()
            .map_err(|_| "MediaMTX 进程锁异常".to_string())?;
        if let Some(ref mut c) = *guard {
            if c.try_wait().ok().flatten().is_none() {
                return Ok(());
            }
        }
        if let Ok(mut g) = self.last_stderr.lock() {
            g.clear();
        }
        let cfg_path = std::env::temp_dir().join("sanctuary-mediamtx.yml");
        std::fs::write(&cfg_path, self.config.render_yaml())
            .map_err(|e| format!("写入 {} 失败: {}", cfg_path.display(), e))?;

        let mut child = Command::new(bin)
            .arg(&cfg_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("执行 {} 失败: {}", bin.display(), e))?;
        if let Some(stderr) = child.stderr.take() {
            let err_ref = std::sync::Arc::clone(&self.last_stderr);
            let _ = std::thread::Builder::new()
                .name("mediamtx-stderr".to_string())
                .spawn(move || {
                    use std::io::BufRead;
                    let reader = std::io::BufReader::new(stderr);
                    for line in reader.lines().map_while(Result::ok) {
                        let trimmed = line.trim();
                        if !trimmed.is_empty() {
                            if let Ok(mut g) = err_ref.lock() {
                                *g = trimmed.chars().take(200).collect();
                            }
                        }
                    }
                });
        }
        crate::logger::info(format!(
            "[MediaMTX] 自动拉起 {} (配置: {})",
            bin.display(),
            cfg_path.display()
        ));
        *guard = Some(child);
        Ok(())
    }

    /// 启动或重建 RTSP 推流会话（供直播开播时调用）。
    pub async fn start_publish(&self, has_video: bool, has_audio: bool) -> bool {
        self.stop_publish().await;
        if !self.ensure_ready().await {
            return false;
        }
        match RtspSession::connect(
            &self.config.rtsp_addr,
            &self.config.path_name,
            has_video,
            has_audio,
        )
        .await
        {
            Ok(sess) => {
                crate::logger::info(format!(
                    "[MediaMTX] RTSP 推流已建立 -> rtsp://{}/{} (video={}, audio={})",
                    self.config.rtsp_addr, self.config.path_name, has_video, has_audio
                ));
                *self.publisher.lock().await = Some(sess);
                true
            }
            Err(e) => {
                crate::logger::warn(format!("[MediaMTX] 建立 RTSP 推流失败，回退内置 WebRTC: {}", e));
                false
            }
        }
    }

    /// 停止当前 RTSP 推流会话（供直播结束时调用）。
    pub async fn stop_publish(&self) {
        let old = self.publisher.lock().await.take();
        if let Some(sess) = old {
            sess.close().await;
        }
    }

    /// 当前是否正活跃地向 MediaMTX 推送 RTP 媒体流。
    pub async fn is_publishing(&self) -> bool {
        self.publisher.lock().await.is_some()
    }

    /// 向 MediaMTX 转发一帧原始 RTP 包；若连接中断返回 `false`。
    pub async fn forward_rtp(&self, is_video: bool, rtp_bytes: &[u8]) -> bool {
        let mut guard = self.publisher.lock().await;
        let Some(ref mut sess) = *guard else {
            return false;
        };
        if let Err(e) = sess.send_rtp(is_video, rtp_bytes).await {
            crate::logger::warn(format!("[MediaMTX] RTSP 转发中断: {}", e));
            if let Some(dead) = guard.take() {
                dead.close().await;
            }
            return false;
        }
        true
    }

    /// 将观众端 SDP Offer 反向代理至 MediaMTX 的 WHEP 接口并返回过滤后的 SDP Answer（默认 `Auto` 模式）。
    pub async fn proxy_whep_offer<F>(
        &self,
        offer_sdp: &str,
        is_allowed_ip: F,
    ) -> Result<String, String>
    where
        F: Fn(IpAddr) -> bool,
    {
        self.proxy_whep_offer_with_route(offer_sdp, is_allowed_ip, WhepRouteMode::Auto, &[])
            .await
    }

    /// 按指定链路模式（直连服务端 / 仅内网穿透 / 自动混合）代理 WHEP 协商并注入对应 ICE 候选。
    pub async fn proxy_whep_offer_with_route<F>(
        &self,
        offer_sdp: &str,
        is_allowed_ip: F,
        mode: WhepRouteMode,
        server_public_ips: &[IpAddr],
    ) -> Result<String, String>
    where
        F: Fn(IpAddr) -> bool,
    {
        if mode == WhepRouteMode::ServerFrp && self.config.public_tcp_addr.is_none() {
            return Err("服务端未配置内网穿透通道 (SANCTUARY_MEDIAMTX_PUBLIC_TCP)".into());
        }
        let raw_answer = http_post_sdp(
            &self.config.whep_addr,
            &format!("/{}/whep", self.config.path_name),
            offer_sdp,
        )
        .await?;
        let mut ans = filter_whep_answer_sdp(&raw_answer, is_allowed_ip);

        if matches!(mode, WhepRouteMode::Auto | WhepRouteMode::ServerDirect)
            && !server_public_ips.is_empty()
        {
            ans = inject_public_direct_candidates(&ans, server_public_ips, self.config.webrtc_port);
        }

        if mode == WhepRouteMode::ServerDirect {
            return Ok(ans);
        }

        if let Some(ref pub_tcp) = self.config.public_tcp_addr {
            match tokio::time::timeout(
                Duration::from_secs(2),
                tokio::net::lookup_host(pub_tcp.as_str()),
            )
            .await
            {
                Ok(Ok(addrs)) => {
                    let all_resolved: Vec<(IpAddr, u16)> =
                        addrs.map(|a| (a.ip(), a.port())).collect();
                    let valid: Vec<(IpAddr, u16)> = all_resolved
                        .iter()
                        .copied()
                        .filter(|(ip, _)| !is_fake_or_benchmark_ip(*ip))
                        .collect();
                    if !valid.is_empty() {
                        crate::logger::info(format!(
                            "[MediaMTX] 已注入内网穿透 TCP 候选 ({}, mode={:?}) -> {:?}",
                            pub_tcp, mode, valid
                        ));
                        ans = if mode == WhepRouteMode::ServerFrp {
                            replace_with_frp_tcp_candidates(&ans, &valid)
                        } else {
                            inject_public_tcp_candidates(&ans, &valid)
                        };
                    } else if !all_resolved.is_empty() {
                        let msg = format!(
                            "检测到 {} 被本机代理解析为 Fake-IP ({:?})，请将 SANCTUARY_MEDIAMTX_PUBLIC_TCP 改为真实节点 IP:端口",
                            pub_tcp, all_resolved
                        );
                        crate::logger::warn(format!("[MediaMTX] {}", msg));
                        if mode == WhepRouteMode::ServerFrp {
                            return Err(msg);
                        }
                    }
                }
                Ok(Err(e)) => {
                    let msg = format!("解析 SANCTUARY_MEDIAMTX_PUBLIC_TCP={} 失败: {}", pub_tcp, e);
                    crate::logger::warn(format!("[MediaMTX] {}", msg));
                    if mode == WhepRouteMode::ServerFrp {
                        return Err(msg);
                    }
                }
                Err(_) => {
                    let msg = format!("解析 SANCTUARY_MEDIAMTX_PUBLIC_TCP={} 超时", pub_tcp);
                    crate::logger::warn(format!("[MediaMTX] {}", msg));
                    if mode == WhepRouteMode::ServerFrp {
                        return Err(msg);
                    }
                }
            }
        }
        Ok(ans)
    }
}

impl Drop for MediaMtxBridge {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.child.lock() {
            if let Some(mut c) = guard.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }
}

async fn tcp_reachable(addr: &str) -> bool {
    tokio::time::timeout(Duration::from_millis(180), TcpStream::connect(addr))
        .await
        .ok()
        .and_then(|r| r.ok())
        .is_some()
}

/// 零依赖 HTTP/1.1 `POST`（`Content-Type: application/sdp`）请求本机 MediaMTX WHEP 端点。
pub async fn http_post_sdp(addr: &str, path: &str, sdp: &str) -> Result<String, String> {
    let mut stream = tokio::time::timeout(Duration::from_secs(3), TcpStream::connect(addr))
        .await
        .map_err(|_| format!("连接 MediaMTX WHEP ({}) 超时", addr))?
        .map_err(|e| format!("连接 MediaMTX WHEP ({}) 失败: {}", addr, e))?;

    let req = format!(
        "POST {path} HTTP/1.1\r\n\
Host: {addr}\r\n\
Content-Type: application/sdp\r\n\
Accept: application/sdp\r\n\
Content-Length: {len}\r\n\
Connection: close\r\n\
\r\n\
{sdp}",
        path = path,
        addr = addr,
        len = sdp.len(),
        sdp = sdp
    );
    tokio::time::timeout(Duration::from_secs(3), stream.write_all(req.as_bytes()))
        .await
        .map_err(|_| "发送 WHEP 请求超时".to_string())?
        .map_err(|e| format!("发送 WHEP 请求失败: {}", e))?;

    let mut reader = BufReader::new(stream);
    let mut status_line = String::new();
    tokio::time::timeout(Duration::from_secs(4), reader.read_line(&mut status_line))
        .await
        .map_err(|_| "读取 MediaMTX WHEP 状态行超时".to_string())?
        .map_err(|e| format!("读取 MediaMTX WHEP 状态行失败: {}", e))?;

    let status_code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| format!("无效 WHEP HTTP 状态行: {}", status_line.trim()))?;

    let mut content_length: Option<usize> = None;
    let mut is_chunked = false;
    loop {
        let mut line = String::new();
        let n = tokio::time::timeout(Duration::from_secs(4), reader.read_line(&mut line))
            .await
            .map_err(|_| "读取 WHEP 响应头超时".to_string())?
            .map_err(|e| format!("读取 WHEP 响应头失败: {}", e))?;
        if n == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_ascii_lowercase();
            if key == "content-length" {
                content_length = val.parse::<usize>().ok();
            } else if key == "transfer-encoding" && val.contains("chunked") {
                is_chunked = true;
            }
        }
    }

    let body_bytes = if is_chunked {
        read_chunked_body(&mut reader).await?
    } else if let Some(len) = content_length {
        let mut buf = vec![0u8; len.min(256 * 1024)];
        tokio::time::timeout(Duration::from_secs(4), reader.read_exact(&mut buf))
            .await
            .map_err(|_| "读取 WHEP 响应体超时".to_string())?
            .map_err(|e| format!("读取 WHEP 响应体失败: {}", e))?;
        buf
    } else {
        let mut buf = Vec::new();
        tokio::time::timeout(Duration::from_secs(4), reader.read_to_end(&mut buf))
            .await
            .map_err(|_| "读取 WHEP 响应体超时".to_string())?
            .map_err(|e| format!("读取 WHEP 响应体失败: {}", e))?;
        buf
    };

    let body = String::from_utf8_lossy(&body_bytes).to_string();
    if status_code != 200 && status_code != 201 {
        return Err(format!(
            "MediaMTX WHEP 返回 HTTP {}: {}",
            status_code,
            body.trim()
        ));
    }
    Ok(body)
}

async fn read_chunked_body<R: AsyncBufReadExt + Unpin>(reader: &mut R) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    loop {
        let mut size_line = String::new();
        let n = reader
            .read_line(&mut size_line)
            .await
            .map_err(|e| format!("读取 chunked 块大小失败: {}", e))?;
        if n == 0 {
            break;
        }
        let hex = size_line
            .trim()
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let chunk_len = usize::from_str_radix(hex, 16)
            .map_err(|_| format!("无效 chunked 长度: {}", hex))?;
        if chunk_len == 0 {
            break;
        }
        let mut chunk = vec![0u8; chunk_len];
        reader
            .read_exact(&mut chunk)
            .await
            .map_err(|e| format!("读取 chunked 块体失败: {}", e))?;
        out.extend_from_slice(&chunk);
        let mut crlf = [0u8; 2];
        let _ = reader.read_exact(&mut crlf).await;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn announce_sdp_contains_h264_and_opus_tracks() {
        let sdp = build_rtsp_announce_sdp(true, true);
        assert!(sdp.contains("m=video 0 RTP/AVP 96"));
        assert!(sdp.contains("a=rtpmap:96 H264/90000"));
        assert!(sdp.contains("a=control:trackID=0"));
        assert!(sdp.contains("m=audio 0 RTP/AVP 111"));
        assert!(sdp.contains("a=rtpmap:111 opus/48000/2"));
        assert!(sdp.contains("a=control:trackID=1"));
    }

    #[test]
    fn filter_whep_sdp_keeps_dual_stack_udp_and_tcp_while_dropping_fake_ip() {
        let raw = "v=0\r\n\
m=video 9 UDP/TLS/RTP/SAVPF 96\r\n\
a=candidate:1 1 udp 2122260223 172.20.10.6 8189 typ host\r\n\
a=candidate:2 1 tcp 2105524479 172.20.10.6 8189 typ host tcptype passive\r\n\
a=candidate:3 1 udp 2122260222 2409:8907:1d3c:383:149e:15b:16ce:7531 8189 typ host\r\n\
a=candidate:4 1 udp 2122260221 198.18.0.1 8189 typ host\r\n\
a=candidate:5 1 udp 2122260220 fe80::1 8189 typ host\r\n";

        let filtered = filter_whep_answer_sdp(raw, |ip| match ip {
            IpAddr::V4(v4) => {
                let o = v4.octets();
                !(o[0] == 198 && (o[1] == 18 || o[1] == 19))
            }
            IpAddr::V6(v6) => (v6.segments()[0] & 0xffc0) != 0xfe80,
        });

        assert!(filtered.contains("172.20.10.6 8189 typ host\r\n"));
        assert!(filtered.contains("tcp 2105524479 172.20.10.6 8189 typ host tcptype passive"));
        assert!(filtered.contains("2409:8907:1d3c:383:149e:15b:16ce:7531"));
        assert!(!filtered.contains("198.18.0.1"));
        assert!(!filtered.contains("fe80::1"));
        assert!(filtered.ends_with("\r\n"));
        assert!(!filtered.ends_with("\r\n\r\n"));
    }

    #[test]
    fn rendered_yaml_enables_both_udp_and_tcp_webrtc_listeners() {
        let cfg = MediaMtxConfig {
            rtsp_addr: "127.0.0.1:8554".into(),
            whep_addr: "127.0.0.1:8889".into(),
            path_name: "live".into(),
            webrtc_port: 8189,
            public_tcp_addr: None,
            disabled: false,
        };
        let yaml = cfg.render_yaml();
        assert!(yaml.contains("webrtcLocalUDPAddress: :8189"));
        assert!(yaml.contains("webrtcLocalTCPAddress: :8189"));
        assert!(yaml.contains("webrtcAddress: 127.0.0.1:8889"));
        assert!(yaml.contains("rtspAddress: 127.0.0.1:8554"));
        assert!(yaml.contains("paths:\n  live:\n    overridePublisher: yes\n"));
    }

    #[test]
    fn inject_public_tcp_candidates_inserts_before_end_of_candidates() {
        let sdp = "v=0\r\nm=video 9 UDP/TLS/RTP/SAVPF 96\r\na=candidate:1 1 udp 100 172.20.10.6 8189 typ host\r\na=end-of-candidates\r\n";
        let out = inject_public_tcp_candidates(sdp, &[("1.2.3.4".parse().unwrap(), 30554)]);
        let cand_pos = out.find("a=candidate:frptcp1 1 tcp 2105524479 1.2.3.4 30554 typ host tcptype passive").unwrap();
        let eoc_pos = out.find("a=end-of-candidates").unwrap();
        assert!(cand_pos < eoc_pos);
    }

    #[test]
    fn detects_clash_fake_ip_v4_and_v6() {
        assert!(is_fake_or_benchmark_ip("198.18.6.3".parse().unwrap()));
        assert!(is_fake_or_benchmark_ip("198.19.0.1".parse().unwrap()));
        assert!(is_fake_or_benchmark_ip("2001:2::144".parse().unwrap()));
        assert!(!is_fake_or_benchmark_ip("179.255.157.69".parse().unwrap()));
        assert!(!is_fake_or_benchmark_ip("2409:8907::1".parse().unwrap()));
    }

    #[test]
    fn direct_and_frp_candidate_rewriters_work_as_expected() {
        let sdp = "v=0\r\nm=video 9 UDP/TLS/RTP/SAVPF 96\r\na=candidate:1 1 udp 100 172.20.10.6 8189 typ host\r\na=end-of-candidates\r\n";
        let direct = inject_public_direct_candidates(
            sdp,
            &["179.255.157.69".parse().unwrap(), "2409:8907::1".parse().unwrap()],
            8189,
        );
        assert!(direct.contains("172.20.10.6 8189"));
        assert!(direct.contains("udp 2122260200 179.255.157.69 8189 typ host"));
        assert!(direct.contains("tcp 2105524400 179.255.157.69 8189 typ host tcptype passive"));
        assert!(direct.contains("2409:8907::1 8189"));

        let frp = replace_with_frp_tcp_candidates(&direct, &[("1.2.3.4".parse().unwrap(), 35816)]);
        assert!(!frp.contains("172.20.10.6"));
        assert!(!frp.contains("179.255.157.69"));
        assert!(frp.contains("a=candidate:frptcp1 1 tcp 2105524479 1.2.3.4 35816 typ host tcptype passive"));
    }
}
