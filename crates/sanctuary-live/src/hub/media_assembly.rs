//! 直播媒体封装与解包状态机：H.264 RTP 解包、fMP4/WebM/FLV/LL-HLS 分片装配与 RTP 序号平滑。

use super::types::{
    FLV_HEADER_BYTES, MAX_CACHED_SEGMENTS_BYTES, MAX_FLV_GOP_BYTES, MAX_FLV_GOP_TAGS,
    MAX_LLHLS_SEGMENTS, MAX_PENDING_BYTES, SequencedCluster, SequencedFlvTag, StreamContainer,
    WEBM_CLUSTER_ID,
};
use std::{
    collections::VecDeque,
    sync::Arc,
    time::Instant,
};
use webrtc::rtp::packet::Packet as RtpPacket;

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


#[derive(Default)]
pub(super) struct FlvAssemblyState {
    pub(super) script_tag: Option<Vec<u8>>,
    pub(super) video_seq_header: Option<Vec<u8>>,
    pub(super) audio_seq_header: Option<Vec<u8>>,
    pub(super) gop_tags: VecDeque<SequencedFlvTag>,
    pub(super) gop_bytes: usize,
    pub(super) next_seq: u64,
}

impl FlvAssemblyState {
    pub(super) fn reset_keep_seq(&mut self) {
        self.script_tag = None;
        self.video_seq_header = None;
        self.audio_seq_header = None;
        self.gop_tags.clear();
        self.gop_bytes = 0;
    }

    pub(super) fn push_tag(
        &mut self,
        tag_type: u8,
        encoded_tag: Vec<u8>,
        payload: &[u8],
    ) -> Option<SequencedFlvTag> {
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

    pub(super) fn bootstrap_snapshot(&self) -> (Vec<u8>, Vec<SequencedFlvTag>, u64) {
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
pub(super) struct LlhlsPart {
    seq: u64,
    duration: f64,
    independent: bool,
    data: Arc<Vec<u8>>,
}

/// LL-HLS Media Segment（聚合多个连续 Partial Segments）。
#[derive(Clone)]
pub(super) struct LlhlsSegment {
    msn: u64,
    parts: Vec<LlhlsPart>,
    duration: f64,
    complete: bool,
    /// 段封口后的拼接字节（供 `seg_<msn>.m4s` 直接返回）。
    full_data: Option<Arc<Vec<u8>>>,
}

#[derive(Default)]
pub(super) struct StreamAssemblyState {
    pub(super) container: StreamContainer,
    pub(super) init_segment: Vec<u8>,
    pub(super) init_ready: bool,
    pub(super) pending: Vec<u8>,
    /// fMP4 暂存已读完的 `ftyp`（等待紧随其后的 `moov`）。
    pub(super) fmp4_ftyp: Vec<u8>,
    /// fMP4 暂存已读完的 `moof`（等待紧随其后的 `mdat`）。
    pub(super) fmp4_moof: Vec<u8>,
    pub(super) recent_clusters: VecDeque<SequencedCluster>,
    pub(super) recent_bytes: usize,
    pub(super) next_seq: u64,
    /// 纯内存 LL-HLS 滑动窗口（保留最近 6 个分片，供 iOS/Safari 原生低延迟播放）。
    pub(super) llhls_segments: VecDeque<LlhlsSegment>,
    pub(super) llhls_next_msn: u64,
    pub(super) llhls_next_part_seq: u64,
    pub(super) llhls_last_part_time: Option<Instant>,
}

impl StreamAssemblyState {
    pub(super) fn reset_keep_seq(&mut self) {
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

    pub(super) fn push_complete_segment(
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

    pub(super) fn push_fmp4_llhls_part(&mut self, data: Arc<Vec<u8>>, is_kf: bool) {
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
            if let Some(prev) = self.llhls_segments.back_mut()
                && !prev.complete {
                    prev.complete = true;
                    let total_len: usize = prev.parts.iter().map(|p| p.data.len()).sum();
                    let mut buf = Vec::with_capacity(total_len);
                    for p in &prev.parts {
                        buf.extend_from_slice(&p.data);
                    }
                    prev.full_data = Some(Arc::new(buf));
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

    pub(super) fn llhls_latest_cursor(&self) -> (u64, usize) {
        match self.llhls_segments.back() {
            Some(seg) => (seg.msn, seg.parts.len()),
            None => (0, 0),
        }
    }

    pub(super) fn render_llhls_playlist(&self) -> Option<String> {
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
                    let ind = if p.independent {
                        ",INDEPENDENT=YES"
                    } else {
                        ""
                    };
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

    pub(super) fn llhls_get_asset(&self, name: &str) -> Option<(Vec<u8>, &'static str)> {
        if name == "init.mp4" {
            if self.init_ready && !self.init_segment.is_empty() {
                return Some((self.init_segment.clone(), "video/mp4"));
            }
            return None;
        }
        if let Some(msn_str) = name
            .strip_prefix("seg_")
            .and_then(|s| s.strip_suffix(".m4s"))
        {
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
        if let Some(seq_str) = name
            .strip_prefix("part_")
            .and_then(|s| s.strip_suffix(".m4s"))
        {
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

/// 跨 FFmpeg 重启保持 RTP `sequence_number` 与 `timestamp` 单调连续的轻量重写器，
/// 防止清晰度/帧率热切换时新进程重置随机序号触发浏览器 SRTP 防重放丢包或解码器卡帧。
#[derive(Debug)]
pub(super) struct RtpTrackNormalizer {
    initialized: bool,
    last_in_seq: u16,
    last_in_ts: u32,
    out_seq: u16,
    out_ts: u32,
    clock_rate: u32,
    fallback_ts_step: u32,
}

impl RtpTrackNormalizer {
    pub(super) fn new(clock_rate: u32, fallback_ts_step: u32) -> Self {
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

    pub(super) fn reset(&mut self) {
        self.initialized = false;
        self.last_in_seq = 0;
        self.last_in_ts = 0;
        self.out_seq = 0;
        self.out_ts = 0;
    }

    pub(super) fn normalize(&mut self, pkt: &mut RtpPacket) {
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
        if (1..=500).contains(&seq_delta) && ts_delta <= max_normal_ts {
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

pub(super) fn find_magic(buf: &[u8], from: usize, magic: &[u8; 4]) -> Option<usize> {
    if from + magic.len() > buf.len() {
        return None;
    }
    buf[from..]
        .windows(magic.len())
        .position(|w| w == magic)
        .map(|off| from + off)
}

pub(super) fn find_webm_cluster(buf: &[u8], from: usize) -> Option<usize> {
    find_magic(buf, from, &WEBM_CLUSTER_ID)
}

/// 读取 ISO-BMFF（MP4）盒子头部，返回 `(总字节数, 4字节类型)`；数据不足返回 `None`。
pub(super) fn peek_mp4_box(buf: &[u8]) -> Option<(usize, [u8; 4])> {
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
    if !(8..=MAX_PENDING_BYTES).contains(&total_size) {
        return Some((0, btype));
    }
    if buf.len() < total_size {
        return None;
    }
    Some((total_size, btype))
}

/// 解析 fMP4 `moof` 盒子中视频轨道（`track_id == 1`）的首帧是否为 IDR 关键帧。
pub(super) fn mp4_moof_is_video_keyframe(moof: &[u8]) -> Option<bool> {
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
                let csz =
                    u32::from_be_bytes([moof[o], moof[o + 1], moof[o + 2], moof[o + 3]]) as usize;
                if csz < 8 || o + csz > end {
                    break;
                }
                let ctp = &moof[o + 4..o + 8];
                let b = &moof[o + 8..o + csz];
                if ctp == b"tfhd" && b.len() >= 8 {
                    let fl = ((b[1] as u32) << 16) | ((b[2] as u32) << 8) | (b[3] as u32);
                    track_id = Some(u32::from_be_bytes([b[4], b[5], b[6], b[7]]));
                    let mut k = 8usize;
                    if fl & 0x01 != 0 {
                        k += 8;
                    }
                    if fl & 0x02 != 0 {
                        k += 4;
                    }
                    if fl & 0x08 != 0 {
                        k += 4;
                    }
                    if fl & 0x10 != 0 {
                        k += 4;
                    }
                    if fl & 0x20 != 0 && k + 4 <= b.len() {
                        default_flags = u32::from_be_bytes([b[k], b[k + 1], b[k + 2], b[k + 3]]);
                    }
                } else if ctp == b"trun" && b.len() >= 8 {
                    let fl = ((b[1] as u32) << 16) | ((b[2] as u32) << 8) | (b[3] as u32);
                    let mut k = 8usize;
                    if fl & 0x01 != 0 {
                        k += 4;
                    }
                    if fl & 0x04 != 0 && k + 4 <= b.len() {
                        first_sample_flags =
                            Some(u32::from_be_bytes([b[k], b[k + 1], b[k + 2], b[k + 3]]));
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
pub(super) struct FlvByteStreamParser {
    buf: Vec<u8>,
    header_parsed: bool,
}

impl FlvByteStreamParser {
    pub(super) fn push(&mut self, data: &[u8]) -> Vec<(u8, u32, Vec<u8>)> {
        self.buf.extend_from_slice(data);
        let mut tags = Vec::new();
        if !self.header_parsed {
            if self.buf.len() < 13 {
                return tags;
            }
            if &self.buf[0..3] == b"FLV" {
                let data_offset =
                    u32::from_be_bytes([self.buf[5], self.buf[6], self.buf[7], self.buf[8]])
                        as usize;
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
            let ts_low =
                ((self.buf[4] as u32) << 16) | ((self.buf[5] as u32) << 8) | (self.buf[6] as u32);
            let ts_ext = (self.buf[7] as u32) << 24;
            let ts_ms = ts_low | ts_ext;
            let payload = self.buf[11..11 + data_size].to_vec();
            self.buf.drain(..total);
            tags.push((tag_type, ts_ms, payload));
        }
        tags
    }
}
