//! # OBS RTMP / SRT 推流接入服务（纯 Rust 协议层 + 零重编码封装）
//!
//! 为直播间提供免第三方流媒体服务器的 OBS Studio 直推兼容：
//! - **RTMP 1.0 TCP 服务**（默认 `:1935`，OBS 推流地址 `rtmp://<host>:1935/live`）：
//!   - 原生流式写入 [`LiveHub::push_flv_tag`] 直供 HTTP-FLV；
//!   - 零重编码提取 H.264 NAL 打包为 RFC 6184 RTP 写入 [`LiveHub::push_webrtc_rtp_only`] 直供 WebRTC WHEP；
//!   - 通过 `ffmpeg -c:v copy -f mp4` 零重编码封装 fMP4 写入 [`LiveHub::push_chunk`] 供 LL-HLS 与 WS-fMP4。
//! - **SRT v5 UDP 服务**（默认 `:9000`，OBS 推流地址
//!   `srt://<host>:9000?streamid=#!::r=<key>,m=publish`）：
//!   - 完成 SRT v5 Induction / Conclusion 握手、StreamID 鉴权、周期 ACK 与保活；
//!   - 将解包后的 MPEG-TS 经 `ffmpeg -c:v copy -f mp4` 零重编码封装并分发至 WS-fMP4、LL-HLS 与按需 HTTP-FLV。

use crate::hub::{FLV_HEADER_BYTES, LiveHub, SRTP_KIND_VIDEO, encode_flv_tag};
use crate::runtime::new_background_tokio_command;
use std::{
    collections::HashMap,
    net::SocketAddr,
    process::Stdio,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream, UdpSocket},
    sync::{Semaphore, mpsc},
};

/// 启动后台 RTMP（TCP）与 SRT（UDP）推流监听服务。端口为 `0` 或被占用时仅记录日志，不影响主站启动。
pub fn spawn_ingest_servers(live: LiveHub) {
    let rtmp_port = live.hooks().rtmp_port();
    if rtmp_port > 0 {
        let hub = live.clone();
        tokio::spawn(async move {
            run_rtmp_server(hub, rtmp_port).await;
        });
    }
    let srt_port = live.hooks().srt_port();
    if srt_port > 0 {
        tokio::spawn(async move {
            run_srt_server(live, srt_port).await;
        });
    }
}

/// 校验推流密钥（兼容纯密钥、`name?key=xxx`、`name?token=xxx` 以及 SRT `#!::r=xxx,m=publish`）。
pub fn verify_stream_key(candidate: &str, expected: &str) -> bool {
    let expected = expected.trim();
    if expected.is_empty() {
        return true;
    }
    let raw = candidate.trim();
    if raw == expected {
        return true;
    }
    if let Some(extracted) = extract_srt_stream_key(raw) {
        if extracted == expected {
            return true;
        }
    }
    if let Some((_, query)) = raw.split_once('?') {
        for pair in query.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                if matches!(k, "key" | "token" | "secret" | "streamkey") && v.trim() == expected {
                    return true;
                }
            }
        }
    }
    if let Some(last) = raw.rsplit('/').next() {
        let clean = last.split('?').next().unwrap_or(last).trim();
        if clean == expected {
            return true;
        }
    }
    false
}

/// 从 SRT StreamID 中提取资源键（支持 `#!::r=<key>,m=publish`、`streamid=<key>` 或纯字符串）。
pub fn extract_srt_stream_key(stream_id: &str) -> Option<String> {
    let s = stream_id.trim().trim_end_matches('\0');
    if s.is_empty() {
        return None;
    }
    if let Some(rest) = s.strip_prefix("#!::") {
        for part in rest.split(',') {
            if let Some((k, v)) = part.split_once('=') {
                if matches!(k.trim(), "r" | "h" | "u" | "key") {
                    let clean = v.trim().rsplit('/').next().unwrap_or(v.trim());
                    if !clean.is_empty() {
                        return Some(clean.to_string());
                    }
                }
            }
        }
        return None;
    }
    Some(s.rsplit('/').next().unwrap_or(s).to_string())
}

// ============================================================================
//  AMF0 编解码器（覆盖 RTMP connect / publish / onStatus 所需子集）
// ============================================================================

#[derive(Debug, Clone, PartialEq)]
enum Amf0Value {
    Number(f64),
    Boolean(bool),
    String(String),
    Object(Vec<(String, Amf0Value)>),
    Null,
}

fn amf0_encode_value(val: &Amf0Value, out: &mut Vec<u8>) {
    match val {
        Amf0Value::Number(n) => {
            out.push(0x00);
            out.extend_from_slice(&n.to_be_bytes());
        }
        Amf0Value::Boolean(b) => {
            out.push(0x01);
            out.push(if *b { 1 } else { 0 });
        }
        Amf0Value::String(s) => {
            let bytes = s.as_bytes();
            out.push(0x02);
            out.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
            out.extend_from_slice(bytes);
        }
        Amf0Value::Object(props) => {
            out.push(0x03);
            for (k, v) in props {
                let kb = k.as_bytes();
                out.extend_from_slice(&(kb.len() as u16).to_be_bytes());
                out.extend_from_slice(kb);
                amf0_encode_value(v, out);
            }
            out.extend_from_slice(&[0x00, 0x00, 0x09]);
        }
        Amf0Value::Null => {
            out.push(0x05);
        }
    }
}

fn amf0_decode_one(data: &[u8], pos: &mut usize) -> Option<Amf0Value> {
    if *pos >= data.len() {
        return None;
    }
    let marker = data[*pos];
    *pos += 1;
    match marker {
        0x00 => {
            if *pos + 8 > data.len() {
                return None;
            }
            let n = f64::from_be_bytes(data[*pos..*pos + 8].try_into().ok()?);
            *pos += 8;
            Some(Amf0Value::Number(n))
        }
        0x01 => {
            if *pos >= data.len() {
                return None;
            }
            let b = data[*pos] != 0;
            *pos += 1;
            Some(Amf0Value::Boolean(b))
        }
        0x02 => {
            if *pos + 2 > data.len() {
                return None;
            }
            let len = u16::from_be_bytes([data[*pos], data[*pos + 1]]) as usize;
            *pos += 2;
            if *pos + len > data.len() {
                return None;
            }
            let s = String::from_utf8_lossy(&data[*pos..*pos + len]).into_owned();
            *pos += len;
            Some(Amf0Value::String(s))
        }
        0x03 => {
            let mut props = Vec::new();
            while *pos + 3 <= data.len() {
                if data[*pos] == 0 && data[*pos + 1] == 0 && data[*pos + 2] == 0x09 {
                    *pos += 3;
                    break;
                }
                let klen = u16::from_be_bytes([data[*pos], data[*pos + 1]]) as usize;
                *pos += 2;
                if *pos + klen > data.len() {
                    return None;
                }
                let k = String::from_utf8_lossy(&data[*pos..*pos + klen]).into_owned();
                *pos += klen;
                let v = amf0_decode_one(data, pos)?;
                props.push((k, v));
            }
            Some(Amf0Value::Object(props))
        }
        0x05 | 0x06 => Some(Amf0Value::Null),
        0x08 => {
            if *pos + 4 > data.len() {
                return None;
            }
            *pos += 4;
            let mut props = Vec::new();
            while *pos + 3 <= data.len() {
                if data[*pos] == 0 && data[*pos + 1] == 0 && data[*pos + 2] == 0x09 {
                    *pos += 3;
                    break;
                }
                let klen = u16::from_be_bytes([data[*pos], data[*pos + 1]]) as usize;
                *pos += 2;
                if *pos + klen > data.len() {
                    return None;
                }
                let k = String::from_utf8_lossy(&data[*pos..*pos + klen]).into_owned();
                *pos += klen;
                let v = amf0_decode_one(data, pos)?;
                props.push((k, v));
            }
            Some(Amf0Value::Object(props))
        }
        _ => None,
    }
}

fn amf0_decode_all(data: &[u8]) -> Vec<Amf0Value> {
    let mut pos = 0;
    let mut vals = Vec::new();
    while pos < data.len() {
        match amf0_decode_one(data, &mut pos) {
            Some(v) => vals.push(v),
            None => break,
        }
    }
    vals
}

// ============================================================================
//  RTMP 1.0 Chunk 流解析器与 TCP 服务
// ============================================================================

#[derive(Debug, Clone)]
struct RtmpMessage {
    msg_type: u8,
    timestamp: u32,
    #[allow(dead_code)]
    stream_id: u32,
    payload: Vec<u8>,
}

#[derive(Default, Clone)]
struct ChunkStreamState {
    timestamp: u32,
    timestamp_delta: u32,
    msg_len: usize,
    msg_type: u8,
    stream_id: u32,
    has_ext_ts: bool,
    buf: Vec<u8>,
}

/// 单个 RTMP 连接允许同时追踪的最大 Chunk Stream ID 数量（防止恶意构造大量 csid 耗尽内存）。
const MAX_RTMP_CHUNK_STREAMS: usize = 64;
/// 单个 RTMP 连接所有未组装完成分片与待解析缓冲的总字节上限（16 MiB）。
const MAX_RTMP_TOTAL_BUFFER_BYTES: usize = 16 * 1024 * 1024;
/// RTMP 推流监听允许的最大并发 TCP 连接数。
const MAX_RTMP_CONCURRENT_CONNS: usize = 16;

struct RtmpChunkDemuxer {
    in_chunk_size: usize,
    streams: HashMap<u32, ChunkStreamState>,
    pending: Vec<u8>,
}

impl Default for RtmpChunkDemuxer {
    fn default() -> Self {
        Self {
            in_chunk_size: 128,
            streams: HashMap::new(),
            pending: Vec::new(),
        }
    }
}

impl RtmpChunkDemuxer {
    fn total_buffered_bytes(&self) -> usize {
        self.pending.len()
            + self.streams.values().map(|s| s.buf.len()).sum::<usize>()
    }

    fn push(&mut self, data: &[u8]) -> Vec<RtmpMessage> {
        if self.total_buffered_bytes().saturating_add(data.len()) > MAX_RTMP_TOTAL_BUFFER_BYTES {
            self.pending.clear();
            self.streams.clear();
            return Vec::new();
        }
        self.pending.extend_from_slice(data);
        let mut out = Vec::new();
        loop {
            let Some((consumed, maybe_msg)) = self.try_parse_one_chunk() else {
                break;
            };
            self.pending.drain(..consumed);
            if let Some(msg) = maybe_msg {
                if msg.msg_type == 1 && msg.payload.len() >= 4 {
                    let sz = u32::from_be_bytes([
                        msg.payload[0],
                        msg.payload[1],
                        msg.payload[2],
                        msg.payload[3],
                    ]) & 0x7FFF_FFFF;
                    self.in_chunk_size = (sz as usize).clamp(128, MAX_RTMP_TOTAL_BUFFER_BYTES);
                }
                out.push(msg);
            }
        }
        out
    }

    fn try_parse_one_chunk(&mut self) -> Option<(usize, Option<RtmpMessage>)> {
        if self.pending.is_empty() {
            return None;
        }
        let b0 = self.pending[0];
        let fmt = (b0 >> 6) & 0x03;
        let mut pos = 1usize;
        let csid: u32 = match b0 & 0x3F {
            0 => {
                if self.pending.len() < 2 {
                    return None;
                }
                pos = 2;
                64 + self.pending[1] as u32
            }
            1 => {
                if self.pending.len() < 3 {
                    return None;
                }
                pos = 3;
                64 + self.pending[1] as u32 + (self.pending[2] as u32) * 256
            }
            v => v as u32,
        };
        if !self.streams.contains_key(&csid) && self.streams.len() >= MAX_RTMP_CHUNK_STREAMS {
            self.streams.retain(|_, s| !s.buf.is_empty());
            if self.streams.len() >= MAX_RTMP_CHUNK_STREAMS {
                self.pending.clear();
                return None;
            }
        }

        let header_len = match fmt {
            0 => 11,
            1 => 7,
            2 => 3,
            _ => 0,
        };
        if self.pending.len() < pos + header_len {
            return None;
        }

        let prev = self.streams.get(&csid).cloned().unwrap_or_default();
        let mut st = prev;
        let mut ext_ts_needed = false;

        match fmt {
            0 => {
                let ts = ((self.pending[pos] as u32) << 16)
                    | ((self.pending[pos + 1] as u32) << 8)
                    | (self.pending[pos + 2] as u32);
                let len = ((self.pending[pos + 3] as usize) << 16)
                    | ((self.pending[pos + 4] as usize) << 8)
                    | (self.pending[pos + 5] as usize);
                st.msg_type = self.pending[pos + 6];
                st.stream_id = u32::from_le_bytes([
                    self.pending[pos + 7],
                    self.pending[pos + 8],
                    self.pending[pos + 9],
                    self.pending[pos + 10],
                ]);
                st.msg_len = len;
                st.timestamp_delta = 0;
                if ts == 0x00FF_FFFF {
                    ext_ts_needed = true;
                } else {
                    st.timestamp = ts;
                }
                st.has_ext_ts = ext_ts_needed;
                st.buf.clear();
            }
            1 => {
                let delta = ((self.pending[pos] as u32) << 16)
                    | ((self.pending[pos + 1] as u32) << 8)
                    | (self.pending[pos + 2] as u32);
                let len = ((self.pending[pos + 3] as usize) << 16)
                    | ((self.pending[pos + 4] as usize) << 8)
                    | (self.pending[pos + 5] as usize);
                st.msg_type = self.pending[pos + 6];
                st.msg_len = len;
                if delta == 0x00FF_FFFF {
                    ext_ts_needed = true;
                } else {
                    st.timestamp_delta = delta;
                    st.timestamp = st.timestamp.wrapping_add(delta);
                }
                st.has_ext_ts = ext_ts_needed;
                st.buf.clear();
            }
            2 => {
                let delta = ((self.pending[pos] as u32) << 16)
                    | ((self.pending[pos + 1] as u32) << 8)
                    | (self.pending[pos + 2] as u32);
                if delta == 0x00FF_FFFF {
                    ext_ts_needed = true;
                } else {
                    st.timestamp_delta = delta;
                    st.timestamp = st.timestamp.wrapping_add(delta);
                }
                st.has_ext_ts = ext_ts_needed;
                st.buf.clear();
            }
            _ => {
                if st.buf.is_empty() {
                    if st.has_ext_ts {
                        ext_ts_needed = true;
                    } else {
                        st.timestamp = st.timestamp.wrapping_add(st.timestamp_delta);
                    }
                } else if st.has_ext_ts {
                    ext_ts_needed = true;
                }
            }
        }
        pos += header_len;

        if ext_ts_needed {
            if self.pending.len() < pos + 4 {
                return None;
            }
            let ext = u32::from_be_bytes([
                self.pending[pos],
                self.pending[pos + 1],
                self.pending[pos + 2],
                self.pending[pos + 3],
            ]);
            pos += 4;
            if fmt == 0 {
                st.timestamp = ext;
            } else if st.buf.is_empty() {
                st.timestamp_delta = ext;
                st.timestamp = st.timestamp.wrapping_add(ext);
            }
        }

        if st.msg_len > MAX_RTMP_TOTAL_BUFFER_BYTES {
            self.pending.clear();
            return None;
        }
        let remain = st.msg_len.saturating_sub(st.buf.len());
        let chunk_payload_len = remain.min(self.in_chunk_size);
        if self.pending.len() < pos + chunk_payload_len {
            return None;
        }

        st.buf
            .extend_from_slice(&self.pending[pos..pos + chunk_payload_len]);
        pos += chunk_payload_len;

        let completed = if st.buf.len() >= st.msg_len {
            let payload = std::mem::take(&mut st.buf);
            Some(RtmpMessage {
                msg_type: st.msg_type,
                timestamp: st.timestamp,
                stream_id: st.stream_id,
                payload,
            })
        } else {
            None
        };
        self.streams.insert(csid, st);
        Some((pos, completed))
    }
}

fn rtmp_build_chunks(
    csid: u8,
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
            out.extend_from_slice(&[0x00, 0x00, 0x00]);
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

// ============================================================================
//  AVCC (FLV Video Tag) -> RFC 6184 H.264 RTP 零重编码打包器（供 WebRTC WHEP）
// ============================================================================

struct AvccRtpPacketizer {
    nal_len_size: usize,
    sps: Vec<Vec<u8>>,
    pps: Vec<Vec<u8>>,
    seq: u16,
    ssrc: u32,
}

impl Default for AvccRtpPacketizer {
    fn default() -> Self {
        Self {
            nal_len_size: 4,
            sps: Vec::new(),
            pps: Vec::new(),
            seq: 1,
            ssrc: 0x5341_4E43,
        }
    }
}

impl AvccRtpPacketizer {
    fn process_flv_video(&mut self, ts_ms: u32, payload: &[u8]) -> Vec<Vec<u8>> {
        if payload.len() < 5 {
            return Vec::new();
        }
        let codec_id = payload[0] & 0x0F;
        if codec_id != 7 {
            return Vec::new();
        }
        let avc_pkt_type = payload[1];
        if avc_pkt_type == 0 {
            self.parse_avcc(&payload[5..]);
            return Vec::new();
        }
        if avc_pkt_type != 1 {
            return Vec::new();
        }
        let cts_raw =
            ((payload[2] as i32) << 16) | ((payload[3] as i32) << 8) | (payload[4] as i32);
        let cts_ms = if (cts_raw & 0x0080_0000) != 0 {
            cts_raw | !0x00FF_FFFF
        } else {
            cts_raw
        };
        let pts_ms = (ts_ms as i64).saturating_add(cts_ms as i64).max(0) as u64;
        let rtp_ts = ((pts_ms * 90) & 0xFFFF_FFFF) as u32;

        let mut nals: Vec<&[u8]> = Vec::new();
        let mut p = 5usize;
        let nls = self.nal_len_size.clamp(1, 4);
        while p + nls <= payload.len() {
            let mut nlen = 0usize;
            for b in &payload[p..p + nls] {
                nlen = (nlen << 8) | (*b as usize);
            }
            p += nls;
            if nlen == 0 || p + nlen > payload.len() {
                break;
            }
            nals.push(&payload[p..p + nlen]);
            p += nlen;
        }
        if nals.is_empty() {
            return Vec::new();
        }

        let has_idr = nals.iter().any(|n| !n.is_empty() && (n[0] & 0x1F) == 5);
        let mut ordered: Vec<Vec<u8>> = Vec::with_capacity(nals.len() + 4);
        if has_idr {
            for s in &self.sps {
                ordered.push(s.clone());
            }
            for pp in &self.pps {
                ordered.push(pp.clone());
            }
        }
        for n in nals {
            if !n.is_empty() {
                let ntype = n[0] & 0x1F;
                if ntype == 9 {
                    continue;
                }
                ordered.push(n.to_vec());
            }
        }

        let mut packets = Vec::new();
        let last_idx = ordered.len().saturating_sub(1);
        for (i, nal) in ordered.iter().enumerate() {
            let is_last_nal = i == last_idx;
            self.packetize_nal(nal, rtp_ts, is_last_nal, &mut packets);
        }
        packets
    }

    fn parse_avcc(&mut self, cfg: &[u8]) {
        if cfg.len() < 7 {
            return;
        }
        self.nal_len_size = ((cfg[4] & 0x03) as usize) + 1;
        let num_sps = (cfg[5] & 0x1F) as usize;
        let mut pos = 6usize;
        self.sps.clear();
        for _ in 0..num_sps {
            if pos + 2 > cfg.len() {
                return;
            }
            let len = u16::from_be_bytes([cfg[pos], cfg[pos + 1]]) as usize;
            pos += 2;
            if pos + len > cfg.len() {
                return;
            }
            self.sps.push(cfg[pos..pos + len].to_vec());
            pos += len;
        }
        if pos >= cfg.len() {
            return;
        }
        let num_pps = cfg[pos] as usize;
        pos += 1;
        self.pps.clear();
        for _ in 0..num_pps {
            if pos + 2 > cfg.len() {
                return;
            }
            let len = u16::from_be_bytes([cfg[pos], cfg[pos + 1]]) as usize;
            pos += 2;
            if pos + len > cfg.len() {
                return;
            }
            self.pps.push(cfg[pos..pos + len].to_vec());
            pos += len;
        }
    }

    fn packetize_nal(
        &mut self,
        nal: &[u8],
        rtp_ts: u32,
        is_last_nal: bool,
        out: &mut Vec<Vec<u8>>,
    ) {
        const MAX_RTP_PAYLOAD: usize = 1180;
        if nal.is_empty() {
            return;
        }
        if nal.len() <= MAX_RTP_PAYLOAD {
            out.push(self.build_rtp_packet(rtp_ts, is_last_nal, nal));
            return;
        }
        let nri = nal[0] & 0x60;
        let nal_type = nal[0] & 0x1F;
        let fu_indicator = nri | 28;
        let mut offset = 1usize;
        while offset < nal.len() {
            let end = (offset + (MAX_RTP_PAYLOAD - 2)).min(nal.len());
            let is_start = offset == 1;
            let is_end = end == nal.len();
            let mut fu_hdr = nal_type;
            if is_start {
                fu_hdr |= 0x80;
            }
            if is_end {
                fu_hdr |= 0x40;
            }
            let mut payload = Vec::with_capacity(2 + (end - offset));
            payload.push(fu_indicator);
            payload.push(fu_hdr);
            payload.extend_from_slice(&nal[offset..end]);
            out.push(self.build_rtp_packet(rtp_ts, is_last_nal && is_end, &payload));
            offset = end;
        }
    }

    fn build_rtp_packet(&mut self, rtp_ts: u32, marker: bool, payload: &[u8]) -> Vec<u8> {
        let seq = self.seq;
        self.seq = self.seq.wrapping_add(1);
        let mut pkt = Vec::with_capacity(12 + payload.len());
        pkt.push(0x80);
        pkt.push((if marker { 0x80 } else { 0x00 }) | 96);
        pkt.extend_from_slice(&seq.to_be_bytes());
        pkt.extend_from_slice(&rtp_ts.to_be_bytes());
        pkt.extend_from_slice(&self.ssrc.to_be_bytes());
        pkt.extend_from_slice(payload);
        pkt
    }
}

/// 在已绑定的 TCP 监听器上持续接受 OBS RTMP 1.0 推流连接（可用于生产双栈服务与本地回环集成测试）。
pub async fn serve_rtmp_listener(listener: TcpListener, live: LiveHub) {
    let sem = Arc::new(Semaphore::new(MAX_RTMP_CONCURRENT_CONNS));
    loop {
        match listener.accept().await {
            Ok((stream, peer)) => {
                let Ok(permit) = Arc::clone(&sem).try_acquire_owned() else {
                    live.hooks().log_warn(format!(
                        "[RTMP] 拒绝推流连接 {}：并发连接数已达上限（{}）",
                        peer, MAX_RTMP_CONCURRENT_CONNS
                    ));
                    drop(stream);
                    continue;
                };
                let hub = live.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    if let Err(e) = handle_rtmp_client(stream, peer, hub.clone()).await {
                        hub.hooks()
                            .log_warn(format!("[RTMP] 推流连接 {} 结束: {}", peer, e));
                    }
                });
            }
            Err(e) => {
                live.hooks().log_warn(format!("[RTMP] accept 异常: {}", e));
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
    }
}

async fn run_rtmp_server(live: LiveHub, port: u16) {
    let v4_addr = format!("0.0.0.0:{}", port);
    let v6_addr = format!("[::]:{}", port);
    if !live.hooks().enable_ipv6() {
        match TcpListener::bind(&v4_addr).await {
            Ok(l) => {
                live.hooks().log_info(format!(
                    "[RTMP] OBS 推流接入服务已启动，监听 {} (IPv4 only)",
                    v4_addr
                ));
                serve_rtmp_listener(l, live).await;
            }
            Err(e) => {
                live.hooks().log_warn(format!(
                    "[RTMP] 监听 {} 失败（跳过 RTMP 接入）: {}",
                    v4_addr, e
                ));
            }
        }
        return;
    }
    match TcpListener::bind(&v6_addr).await {
        Ok(v6_listener) => match TcpListener::bind(&v4_addr).await {
            Ok(v4_listener) => {
                live.hooks().log_info(format!(
                    "[RTMP] OBS 推流接入服务已启动，监听 {} (IPv6) 与 {} (IPv4)",
                    v6_addr, v4_addr
                ));
                tokio::join!(
                    serve_rtmp_listener(v6_listener, live.clone()),
                    serve_rtmp_listener(v4_listener, live),
                );
            }
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                live.hooks().log_info(format!(
                    "[RTMP] OBS 推流接入服务已启动，双栈监听 {} (IPv4 + IPv6)",
                    v6_addr
                ));
                serve_rtmp_listener(v6_listener, live).await;
            }
            Err(e) => {
                live.hooks().log_warn(format!(
                    "[RTMP] IPv4 绑定 {} 失败 ({})，仅监听 IPv6 {}",
                    v4_addr, e, v6_addr
                ));
                serve_rtmp_listener(v6_listener, live).await;
            }
        },
        Err(e) => {
            live.hooks().log_warn(format!(
                "[RTMP] IPv6 绑定 {} 不可用 ({})，回退到 IPv4 {}",
                v6_addr, e, v4_addr
            ));
            match TcpListener::bind(&v4_addr).await {
                Ok(v4_listener) => {
                    live.hooks()
                        .log_info(format!("[RTMP] OBS 推流接入服务已启动，监听 {}", v4_addr));
                    serve_rtmp_listener(v4_listener, live).await;
                }
                Err(bind_err) => {
                    live.hooks().log_warn(format!(
                        "[RTMP] 监听 {} 失败（跳过 RTMP 接入）: {}",
                        v4_addr, bind_err
                    ));
                }
            }
        }
    }
}

async fn handle_rtmp_client(
    mut stream: TcpStream,
    peer: SocketAddr,
    live: LiveHub,
) -> Result<(), String> {
    let _ = stream.set_nodelay(true);

    let mut c0c1 = vec![0u8; 1537];
    tokio::time::timeout(Duration::from_secs(10), stream.read_exact(&mut c0c1))
        .await
        .map_err(|_| "握手读取超时".to_string())?
        .map_err(|e| format!("握手读取失败: {}", e))?;
    if c0c1[0] != 0x03 {
        return Err(format!("不支持的 RTMP 版本: {}", c0c1[0]));
    }
    let mut s0s1s2 = vec![0u8; 1 + 1536 + 1536];
    s0s1s2[0] = 0x03;
    s0s1s2[1537..].copy_from_slice(&c0c1[1..1537]);
    stream
        .write_all(&s0s1s2)
        .await
        .map_err(|e| format!("握手发送失败: {}", e))?;

    let mut c2 = vec![0u8; 1536];
    tokio::time::timeout(Duration::from_secs(10), stream.read_exact(&mut c2))
        .await
        .map_err(|_| "C2 读取超时".to_string())?
        .map_err(|e| format!("C2 读取失败: {}", e))?;

    let mut demuxer = RtmpChunkDemuxer::default();
    let mut out_chunk_size = 4096usize;
    let mut published = false;
    let mut my_session_id: Option<u64> = None;
    let mut flv_pipe_tx: Option<mpsc::Sender<Vec<u8>>> = None;
    let mut rtp_packetizer = AvccRtpPacketizer::default();
    let mut buf = [0u8; 32 * 1024];

    let result: Result<(), String> = 'outer: loop {
        let n = match tokio::time::timeout(Duration::from_secs(30), stream.read(&mut buf)).await {
            Ok(Ok(0)) => break 'outer Ok(()),
            Ok(Ok(n)) => n,
            Ok(Err(e)) => break 'outer Err(format!("读取失败: {}", e)),
            Err(_) => break 'outer Err("推流连接空闲超时".to_string()),
        };

        for msg in demuxer.push(&buf[..n]) {
            match msg.msg_type {
                20 => {
                    let vals = amf0_decode_all(&msg.payload);
                    let cmd = match vals.first() {
                        Some(Amf0Value::String(s)) => s.as_str(),
                        _ => continue,
                    };
                    let txn_id = match vals.get(1) {
                        Some(Amf0Value::Number(n)) => *n,
                        _ => 0.0,
                    };
                    match cmd {
                        "connect" => {
                            let mut ctrl = Vec::new();
                            ctrl.extend_from_slice(&rtmp_build_chunks(
                                2,
                                5,
                                0,
                                &2_500_000u32.to_be_bytes(),
                                128,
                            ));
                            let mut bw = Vec::with_capacity(5);
                            bw.extend_from_slice(&2_500_000u32.to_be_bytes());
                            bw.push(2);
                            ctrl.extend_from_slice(&rtmp_build_chunks(2, 6, 0, &bw, 128));
                            out_chunk_size = 4096;
                            ctrl.extend_from_slice(&rtmp_build_chunks(
                                2,
                                1,
                                0,
                                &(out_chunk_size as u32).to_be_bytes(),
                                128,
                            ));
                            let mut res_body = Vec::new();
                            amf0_encode_value(&Amf0Value::String("_result".into()), &mut res_body);
                            amf0_encode_value(&Amf0Value::Number(txn_id), &mut res_body);
                            amf0_encode_value(
                                &Amf0Value::Object(vec![
                                    ("fmsVer".into(), Amf0Value::String("FMS/3,0,1,123".into())),
                                    ("capabilities".into(), Amf0Value::Number(31.0)),
                                ]),
                                &mut res_body,
                            );
                            amf0_encode_value(
                                &Amf0Value::Object(vec![
                                    ("level".into(), Amf0Value::String("status".into())),
                                    (
                                        "code".into(),
                                        Amf0Value::String("NetConnection.Connect.Success".into()),
                                    ),
                                    (
                                        "description".into(),
                                        Amf0Value::String("Connection succeeded.".into()),
                                    ),
                                    ("objectEncoding".into(), Amf0Value::Number(0.0)),
                                ]),
                                &mut res_body,
                            );
                            ctrl.extend_from_slice(&rtmp_build_chunks(
                                3,
                                20,
                                0,
                                &res_body,
                                out_chunk_size,
                            ));
                            if let Err(e) = stream.write_all(&ctrl).await {
                                break 'outer Err(format!("发送 connect 响应失败: {}", e));
                            }
                        }
                        "releaseStream" | "FCPublish" => {
                            let mut res = Vec::new();
                            amf0_encode_value(&Amf0Value::String("_result".into()), &mut res);
                            amf0_encode_value(&Amf0Value::Number(txn_id), &mut res);
                            amf0_encode_value(&Amf0Value::Null, &mut res);
                            amf0_encode_value(&Amf0Value::Null, &mut res);
                            let _ = stream
                                .write_all(&rtmp_build_chunks(3, 20, 0, &res, out_chunk_size))
                                .await;
                        }
                        "createStream" => {
                            let mut res = Vec::new();
                            amf0_encode_value(&Amf0Value::String("_result".into()), &mut res);
                            amf0_encode_value(&Amf0Value::Number(txn_id), &mut res);
                            amf0_encode_value(&Amf0Value::Null, &mut res);
                            amf0_encode_value(&Amf0Value::Number(1.0), &mut res);
                            let _ = stream
                                .write_all(&rtmp_build_chunks(3, 20, 0, &res, out_chunk_size))
                                .await;
                        }
                        "publish" => {
                            let stream_key = match vals.get(3) {
                                Some(Amf0Value::String(s)) => s.clone(),
                                _ => String::new(),
                            };
                            let expected = live.hooks().stream_key();
                            if !verify_stream_key(&stream_key, &expected) {
                                live.hooks().log_warn(format!(
                                    "[RTMP] 拒绝未授权推流 {} (key={:?})",
                                    peer, stream_key
                                ));
                                let mut rej = Vec::new();
                                amf0_encode_value(&Amf0Value::String("onStatus".into()), &mut rej);
                                amf0_encode_value(&Amf0Value::Number(0.0), &mut rej);
                                amf0_encode_value(&Amf0Value::Null, &mut rej);
                                amf0_encode_value(
                                    &Amf0Value::Object(vec![
                                        ("level".into(), Amf0Value::String("error".into())),
                                        (
                                            "code".into(),
                                            Amf0Value::String("NetStream.Publish.BadName".into()),
                                        ),
                                        (
                                            "description".into(),
                                            Amf0Value::String("Invalid stream key".into()),
                                        ),
                                    ]),
                                    &mut rej,
                                );
                                let _ = stream
                                    .write_all(&rtmp_build_chunks(5, 20, 1, &rej, out_chunk_size))
                                    .await;
                                break 'outer Err("推流密钥校验失败".to_string());
                            }

                            let mut ok_status = Vec::new();
                            amf0_encode_value(
                                &Amf0Value::String("onStatus".into()),
                                &mut ok_status,
                            );
                            amf0_encode_value(&Amf0Value::Number(0.0), &mut ok_status);
                            amf0_encode_value(&Amf0Value::Null, &mut ok_status);
                            amf0_encode_value(
                                &Amf0Value::Object(vec![
                                    ("level".into(), Amf0Value::String("status".into())),
                                    (
                                        "code".into(),
                                        Amf0Value::String("NetStream.Publish.Start".into()),
                                    ),
                                    (
                                        "description".into(),
                                        Amf0Value::String("Start publishing".into()),
                                    ),
                                ]),
                                &mut ok_status,
                            );
                            if let Err(e) = stream
                                .write_all(&rtmp_build_chunks(5, 20, 1, &ok_status, out_chunk_size))
                                .await
                            {
                                break 'outer Err(format!("发送 publish onStatus 失败: {}", e));
                            }

                            live.start_external_ingest(
                                "obs_rtmp",
                                "OBS 直播中".to_string(),
                                String::new(),
                                true,
                                true,
                            )
                            .await;
                            my_session_id = Some(live.active_session_id());
                            published = true;
                            flv_pipe_tx = spawn_ffmpeg_remux_to_fmp4(live.clone(), "flv");
                            if let Some(ref tx) = flv_pipe_tx {
                                let _ = tx.try_send(FLV_HEADER_BYTES.to_vec());
                            }
                            live.hooks()
                                .log_info(format!("[RTMP] OBS 推流已建立: {}", peer));
                        }
                        "FCUnpublish" | "deleteStream" => {
                            break 'outer Ok(());
                        }
                        _ => {}
                    }
                }
                8 | 9 | 18 if published => {
                    live.push_flv_tag(msg.msg_type, msg.timestamp, &msg.payload);
                    if let Some(ref tx) = flv_pipe_tx {
                        let encoded = encode_flv_tag(msg.msg_type, msg.timestamp, &msg.payload);
                        let _ = tx.try_send(encoded);
                    }
                    if msg.msg_type == 9 {
                        let pkts = rtp_packetizer.process_flv_video(msg.timestamp, &msg.payload);
                        for rtp in pkts {
                            live.push_webrtc_rtp_only(SRTP_KIND_VIDEO, &rtp).await;
                        }
                    }
                }
                _ => {}
            }
        }
    };

    drop(flv_pipe_tx);
    if let Some(session_id) = my_session_id {
        if live.stop_if_session(session_id).await {
            live.hooks()
                .log_info(format!("[RTMP] OBS 推流已结束: {}", peer));
        }
    }
    result
}

// ============================================================================
//  SRT v5 UDP 推流接入服务（纯 Rust 握手 + MPEG-TS 解包）
// ============================================================================

const SRT_MAGIC: u32 = 0x4A17;
const SRT_VERSION_V5: u32 = 0x0001_0404;

struct SrtClientSession {
    peer: SocketAddr,
    peer_socket_id: u32,
    local_socket_id: u32,
    session_id: u64,
    last_seq: u32,
    ack_seq: u32,
    last_seen: Instant,
    last_ack: Instant,
    ts_tx: Option<mpsc::Sender<Vec<u8>>>,
}

fn srt_parse_extensions_for_sid(pkt: &[u8]) -> Option<String> {
    let mut pos = 64usize;
    while pos + 4 <= pkt.len() {
        let ext_type = u16::from_be_bytes([pkt[pos], pkt[pos + 1]]);
        let ext_words = u16::from_be_bytes([pkt[pos + 2], pkt[pos + 3]]) as usize;
        pos += 4;
        let ext_bytes = ext_words * 4;
        if pos + ext_bytes > pkt.len() {
            break;
        }
        if ext_type == 5 {
            let mut decoded = Vec::with_capacity(ext_bytes);
            for chunk in pkt[pos..pos + ext_bytes].chunks_exact(4) {
                decoded.push(chunk[3]);
                decoded.push(chunk[2]);
                decoded.push(chunk[1]);
                decoded.push(chunk[0]);
            }
            let s = String::from_utf8_lossy(&decoded)
                .trim_end_matches('\0')
                .to_string();
            return Some(s);
        }
        pos += ext_bytes;
    }
    None
}

fn srt_build_handshake_reply(
    req: &[u8],
    dest_socket_id: u32,
    local_socket_id: u32,
    hs_type: i32,
    cookie: u32,
    with_hsrsp: bool,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(if with_hsrsp { 80 } else { 64 });
    out.extend_from_slice(&0x8000_0000u32.to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&dest_socket_id.to_be_bytes());

    out.extend_from_slice(&5u32.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    let ext_field: u16 = if with_hsrsp { 0x0001 } else { SRT_MAGIC as u16 };
    out.extend_from_slice(&ext_field.to_be_bytes());
    if req.len() >= 28 {
        out.extend_from_slice(&req[24..28]);
    } else {
        out.extend_from_slice(&0u32.to_be_bytes());
    }
    out.extend_from_slice(&1500u32.to_be_bytes());
    out.extend_from_slice(&8192u32.to_be_bytes());
    out.extend_from_slice(&(hs_type as u32).to_be_bytes());
    out.extend_from_slice(&local_socket_id.to_be_bytes());
    out.extend_from_slice(&cookie.to_be_bytes());
    out.extend_from_slice(&[0u8; 16]);

    if with_hsrsp {
        out.extend_from_slice(&2u16.to_be_bytes());
        out.extend_from_slice(&3u16.to_be_bytes());
        out.extend_from_slice(&SRT_VERSION_V5.to_be_bytes());
        out.extend_from_slice(&0x0000_00BFu32.to_be_bytes());
        out.extend_from_slice(&((120u32 << 16) | 120u32).to_be_bytes());
    }
    out
}

fn srt_build_ack(dest_socket_id: u32, ack_seq: u32, next_expected_seq: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(44);
    out.extend_from_slice(&0x8002_0000u32.to_be_bytes());
    out.extend_from_slice(&ack_seq.to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&dest_socket_id.to_be_bytes());
    out.extend_from_slice(&next_expected_seq.to_be_bytes());
    out.extend_from_slice(&1000u32.to_be_bytes());
    out.extend_from_slice(&500u32.to_be_bytes());
    out.extend_from_slice(&8192u32.to_be_bytes());
    out.extend_from_slice(&10000u32.to_be_bytes());
    out.extend_from_slice(&10000u32.to_be_bytes());
    out.extend_from_slice(&500_000u32.to_be_bytes());
    out
}

async fn run_srt_server(live: LiveHub, port: u16) {
    let v4_addr = format!("0.0.0.0:{}", port);
    let v6_addr = format!("[::]:{}", port);
    if !live.hooks().enable_ipv6() {
        match UdpSocket::bind(&v4_addr).await {
            Ok(s) => {
                live.hooks().log_info(format!(
                    "[SRT] OBS SRT v5 推流接入服务已启动，监听 UDP {} (IPv4 only)",
                    v4_addr
                ));
                serve_srt_socket(s, live).await;
            }
            Err(e) => {
                live.hooks().log_warn(format!(
                    "[SRT] 监听 {} 失败（跳过 SRT 接入）: {}",
                    v4_addr, e
                ));
            }
        }
        return;
    }
    match UdpSocket::bind(&v6_addr).await {
        Ok(v6_sock) => match UdpSocket::bind(&v4_addr).await {
            Ok(v4_sock) => {
                live.hooks().log_info(format!(
                    "[SRT] OBS SRT v5 推流接入服务已启动，监听 UDP {} (IPv6) 与 {} (IPv4)",
                    v6_addr, v4_addr
                ));
                tokio::join!(
                    serve_srt_socket(v6_sock, live.clone()),
                    serve_srt_socket(v4_sock, live),
                );
            }
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                live.hooks().log_info(format!(
                    "[SRT] OBS SRT v5 推流接入服务已启动，双栈监听 UDP {} (IPv4 + IPv6)",
                    v6_addr
                ));
                serve_srt_socket(v6_sock, live).await;
            }
            Err(e) => {
                live.hooks().log_warn(format!(
                    "[SRT] IPv4 绑定 {} 失败 ({})，仅监听 IPv6 {}",
                    v4_addr, e, v6_addr
                ));
                serve_srt_socket(v6_sock, live).await;
            }
        },
        Err(e) => {
            live.hooks().log_warn(format!(
                "[SRT] IPv6 绑定 {} 不可用 ({})，回退到 IPv4 {}",
                v6_addr, e, v4_addr
            ));
            match UdpSocket::bind(&v4_addr).await {
                Ok(v4_sock) => {
                    live.hooks().log_info(format!(
                        "[SRT] OBS SRT v5 推流接入服务已启动，监听 UDP {}",
                        v4_addr
                    ));
                    serve_srt_socket(v4_sock, live).await;
                }
                Err(bind_err) => {
                    live.hooks().log_warn(format!(
                        "[SRT] 监听 {} 失败（跳过 SRT 接入）: {}",
                        v4_addr, bind_err
                    ));
                }
            }
        }
    }
}

/// 在已绑定的 UDP 套接字上持续处理 OBS SRT v5 推流会话（可用于生产双栈服务与本地回环集成测试）。
pub async fn serve_srt_socket(sock: UdpSocket, live: LiveHub) {
    let mut active: Option<SrtClientSession> = None;
    let mut next_local_id: u32 = 0x1000_0001;
    let mut buf = [0u8; 2048];

    loop {
        let recv_res = tokio::time::timeout(Duration::from_secs(2), sock.recv_from(&mut buf)).await;
        let now = Instant::now();

        if let Some(ref sess) = active {
            if now.duration_since(sess.last_seen) > Duration::from_secs(8) {
                let old_sid = sess.session_id;
                live.hooks()
                    .log_info(format!("[SRT] 推流连接 {} 超时结束", sess.peer));
                active = None;
                let _ = live.stop_if_session(old_sid).await;
            }
        }

        let Ok(Ok((n, peer))) = recv_res else {
            continue;
        };
        if n < 16 {
            continue;
        }
        let pkt = &buf[..n];
        let is_control = (pkt[0] & 0x80) != 0;

        if is_control {
            let ctrl_type = u16::from_be_bytes([pkt[0] & 0x7F, pkt[1]]);
            match ctrl_type {
                0x0000 => {
                    if n < 64 {
                        continue;
                    }
                    let hs_type = i32::from_be_bytes([pkt[36], pkt[37], pkt[38], pkt[39]]);
                    let peer_sock_id = u32::from_be_bytes([pkt[40], pkt[41], pkt[42], pkt[43]]);
                    let cookie = 0x5A5A_1234u32 ^ peer_sock_id;
                    if hs_type == 1 {
                        let reply = srt_build_handshake_reply(
                            pkt,
                            peer_sock_id,
                            next_local_id,
                            1,
                            cookie,
                            false,
                        );
                        let _ = sock.send_to(&reply, peer).await;
                    } else if hs_type == -1 {
                        let sid = srt_parse_extensions_for_sid(pkt).unwrap_or_default();
                        let expected = live.hooks().stream_key();
                        if !verify_stream_key(&sid, &expected) {
                            live.hooks().log_warn(format!(
                                "[SRT] 拒绝未授权推流 {} (streamid={:?})",
                                peer, sid
                            ));
                            continue;
                        }
                        let local_id = next_local_id;
                        next_local_id = next_local_id.wrapping_add(1);
                        let reply = srt_build_handshake_reply(
                            pkt,
                            peer_sock_id,
                            local_id,
                            -1,
                            cookie,
                            true,
                        );
                        let _ = sock.send_to(&reply, peer).await;

                        live.start_external_ingest(
                            "obs_srt",
                            "OBS SRT 直播中".to_string(),
                            String::new(),
                            true,
                            true,
                        )
                        .await;
                        let session_id = live.active_session_id();
                        let ts_tx = spawn_ffmpeg_remux_to_fmp4(live.clone(), "mpegts");
                        active = Some(SrtClientSession {
                            peer,
                            peer_socket_id: peer_sock_id,
                            local_socket_id: local_id,
                            session_id,
                            last_seq: u32::from_be_bytes([pkt[24], pkt[25], pkt[26], pkt[27]]),
                            ack_seq: 1,
                            last_seen: now,
                            last_ack: now,
                            ts_tx,
                        });
                        live.hooks()
                            .log_info(format!("[SRT] OBS SRT 推流已建立: {}", peer));
                    }
                }
                0x0001 => {
                    if let Some(ref mut sess) = active {
                        if sess.peer == peer {
                            sess.last_seen = now;
                            let mut ka = Vec::with_capacity(16);
                            ka.extend_from_slice(&0x8001_0000u32.to_be_bytes());
                            ka.extend_from_slice(&0u32.to_be_bytes());
                            ka.extend_from_slice(&0u32.to_be_bytes());
                            ka.extend_from_slice(&sess.peer_socket_id.to_be_bytes());
                            let _ = sock.send_to(&ka, peer).await;
                        }
                    }
                }
                0x0005 => {
                    if active.as_ref().is_some_and(|s| s.peer == peer) {
                        let old_sid = active.take().map(|s| s.session_id).unwrap_or(0);
                        let _ = live.stop_if_session(old_sid).await;
                        live.hooks()
                            .log_info(format!("[SRT] OBS SRT 推流正常断开: {}", peer));
                    }
                }
                _ => {}
            }
        } else if let Some(ref mut sess) = active {
            let dest_id = u32::from_be_bytes([pkt[12], pkt[13], pkt[14], pkt[15]]);
            if sess.peer == peer && (dest_id == sess.local_socket_id || dest_id == 0) {
                let seq = u32::from_be_bytes([pkt[0] & 0x7F, pkt[1], pkt[2], pkt[3]]);
                sess.last_seq = seq;
                sess.last_seen = now;
                if n > 16 {
                    if let Some(ref tx) = sess.ts_tx {
                        let _ = tx.try_send(pkt[16..].to_vec());
                    }
                }
                if now.duration_since(sess.last_ack) >= Duration::from_millis(25) {
                    sess.last_ack = now;
                    let ack = srt_build_ack(
                        sess.peer_socket_id,
                        sess.ack_seq,
                        sess.last_seq.wrapping_add(1) & 0x7FFF_FFFF,
                    );
                    sess.ack_seq = sess.ack_seq.wrapping_add(1);
                    let _ = sock.send_to(&ack, peer).await;
                }
            }
        }
    }
}

// ============================================================================
//  共享零重编码管道：FLV / MPEG-TS -> fMP4（驱动 WS-fMP4 与 LL-HLS）
// ============================================================================

fn spawn_ffmpeg_remux_to_fmp4(
    live: LiveHub,
    input_fmt: &'static str,
) -> Option<mpsc::Sender<Vec<u8>>> {
    let ffmpeg_bin = live.hooks().find_ffmpeg()?;
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(256);

    tokio::spawn(async move {
        let mut cmd = new_background_tokio_command(&ffmpeg_bin);
        cmd.args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-fflags",
            "+nobuffer+genpts+discardcorrupt",
            "-flags",
            "low_delay",
            "-f",
            input_fmt,
            "-i",
            "pipe:0",
            "-c:v",
            "copy",
            "-c:a",
            "aac",
            "-b:a",
            "128k",
            "-movflags",
            "empty_moov+default_base_moof+delay_moov",
            "-frag_duration",
            "80000",
            "-flush_packets",
            "1",
            "-f",
            "mp4",
            "pipe:1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);

        let Ok(mut child) = cmd.spawn() else {
            live.hooks()
                .log_warn(format!("[Ingest] 启动 ffmpeg ({} -> fMP4) 失败", input_fmt));
            return;
        };
        let Some(mut stdin) = child.stdin.take() else {
            return;
        };
        let Some(mut stdout) = child.stdout.take() else {
            return;
        };

        let reader_hub = live.clone();
        let reader = tokio::spawn(async move {
            let mut buf = [0u8; 32 * 1024];
            loop {
                match stdout.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => reader_hub.push_chunk(buf[..n].to_vec()),
                }
            }
        });

        while let Some(chunk) = rx.recv().await {
            if stdin.write_all(&chunk).await.is_err() {
                break;
            }
        }
        drop(stdin);
        let _ = child.kill().await;
        reader.abort();
    });

    Some(tx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amf0_roundtrip_command_and_object() {
        let mut buf = Vec::new();
        amf0_encode_value(&Amf0Value::String("connect".into()), &mut buf);
        amf0_encode_value(&Amf0Value::Number(1.0), &mut buf);
        amf0_encode_value(
            &Amf0Value::Object(vec![
                ("app".into(), Amf0Value::String("live".into())),
                ("flashVer".into(), Amf0Value::String("FMLE/3.0".into())),
            ]),
            &mut buf,
        );
        amf0_encode_value(&Amf0Value::Null, &mut buf);

        let decoded = amf0_decode_all(&buf);
        assert_eq!(decoded.len(), 4);
        assert_eq!(decoded[0], Amf0Value::String("connect".into()));
        assert_eq!(decoded[1], Amf0Value::Number(1.0));
        assert_eq!(decoded[3], Amf0Value::Null);
    }

    #[test]
    fn rtmp_chunk_demuxer_reassembles_multi_chunk_message() {
        let payload: Vec<u8> = (0..300).map(|i| (i & 0xFF) as u8).collect();
        let wire = rtmp_build_chunks(4, 9, 1, &payload, 128);
        let mut demux = RtmpChunkDemuxer::default();
        let mut msgs = Vec::new();
        for piece in wire.chunks(37) {
            msgs.extend(demux.push(piece));
        }
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].msg_type, 9);
        assert_eq!(msgs[0].stream_id, 1);
        assert_eq!(msgs[0].payload, payload);
    }

    #[test]
    fn stream_key_verification_supports_raw_query_and_srt_sid() {
        assert!(verify_stream_key("my-secret", "my-secret"));
        assert!(verify_stream_key("live?key=my-secret", "my-secret"));
        assert!(verify_stream_key(
            "#!::r=live/my-secret,m=publish",
            "my-secret"
        ));
        assert!(!verify_stream_key(
            "#!::r=live/wrong,m=publish",
            "my-secret"
        ));
        assert!(verify_stream_key("anything", ""));
    }

    #[test]
    fn avcc_rtp_packetizer_emits_sps_pps_and_fua_for_large_idr() {
        let mut pktz = AvccRtpPacketizer::default();
        let seq_tag = vec![
            0x17, 0x00, 0x00, 0x00, 0x00, 0x01, 0x42, 0xC0, 0x1F, 0xFF, 0xE1, 0x00, 0x04, 0x67,
            0x42, 0xC0, 0x1F, 0x01, 0x00, 0x03, 0x68, 0xCE, 0x38,
        ];
        assert!(pktz.process_flv_video(0, &seq_tag).is_empty());

        let mut idr_nal = vec![0x65u8];
        idr_nal.resize(2500, 0xAB);
        let mut frame = vec![0x17, 0x01, 0x00, 0x00, 0x00];
        frame.extend_from_slice(&(idr_nal.len() as u32).to_be_bytes());
        frame.extend_from_slice(&idr_nal);

        let pkts = pktz.process_flv_video(33, &frame);
        assert_eq!(pkts.len(), 5);
        assert_eq!(pkts[0][12], 0x67);
        assert_eq!(pkts[1][12], 0x68);
        assert_eq!(pkts[2][12] & 0x1F, 28);
        assert_eq!(pkts[4][1] & 0x80, 0x80);
    }

    #[test]
    fn srt_sid_parser_decodes_word_swapped_extension() {
        let mut pkt = vec![0u8; 64];
        let sid = b"#!::r=abc,m=pub\0";
        pkt.extend_from_slice(&5u16.to_be_bytes());
        pkt.extend_from_slice(&4u16.to_be_bytes());
        for c in sid.chunks_exact(4) {
            pkt.extend_from_slice(&[c[3], c[2], c[1], c[0]]);
        }
        let parsed = srt_parse_extensions_for_sid(&pkt).expect("应解析出 SID");
        assert_eq!(parsed, "#!::r=abc,m=pub");
        assert_eq!(extract_srt_stream_key(&parsed).as_deref(), Some("abc"));
    }

    #[test]
    fn rtmp_chunk_demuxer_caps_chunk_streams_and_total_buffer() {
        let mut demux = RtmpChunkDemuxer::default();
        // 为超过 MAX_RTMP_CHUNK_STREAMS 个不同 csid 发送未完结首片（msg_len=256，首片仅给 128B）
        for i in 0..(MAX_RTMP_CHUNK_STREAMS + 20) {
            let csid = (64 + i) as u32;
            let mut chunk = Vec::with_capacity(142);
            chunk.push(0x00); // fmt=0, csid 编码=0（2 字节 csid）
            chunk.push((csid - 64) as u8);
            chunk.extend_from_slice(&[0x00, 0x00, 0x00]); // ts
            chunk.extend_from_slice(&[0x00, 0x01, 0x00]); // msg_len = 256
            chunk.push(9); // video
            chunk.extend_from_slice(&1u32.to_le_bytes()); // stream_id
            chunk.extend_from_slice(&vec![0xAA; 128]);
            let _ = demux.push(&chunk);
        }
        assert!(demux.streams.len() <= MAX_RTMP_CHUNK_STREAMS);

        // 超出总缓冲上限（16 MiB）时应安全清空而不继续增长
        let huge = vec![0x00u8; MAX_RTMP_TOTAL_BUFFER_BYTES + 1];
        assert!(demux.push(&huge).is_empty());
        assert_eq!(demux.total_buffered_bytes(), 0);
        assert!(demux.streams.is_empty());
    }
}
