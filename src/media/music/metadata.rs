//! 纯 Rust 音频元数据与封面解析器（MP3 ID3v2 / FLAC / WAV）。

pub(crate) fn detect_image_mime(data: &[u8]) -> Option<&'static str> {
    if data.len() >= 3 && data[0] == 0xFF && data[1] == 0xD8 && data[2] == 0xFF {
        return Some("image/jpeg");
    }
    if data.len() >= 8 && &data[0..8] == b"\x89PNG\r\n\x1a\n" {
        return Some("image/png");
    }
    if data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    if data.len() >= 6 && (&data[0..6] == b"GIF87a" || &data[0..6] == b"GIF89a") {
        return Some("image/gif");
    }
    None
}

pub(crate) fn parse_flac_meta(
    data: &[u8],
) -> (
    Option<String>,
    Option<String>,
    u32,
    Option<(&'static str, Vec<u8>)>,
) {
    if data.len() < 4 || &data[0..4] != b"fLaC" {
        return (None, None, 0, None);
    }
    let mut pos = 4usize;
    let mut title = None;
    let mut artist = None;
    let mut duration_sec = 0u32;
    let mut cover = None;

    while pos + 4 <= data.len() {
        let header = data[pos];
        let is_last = (header & 0x80) != 0;
        let block_type = header & 0x7F;
        let len = ((data[pos + 1] as usize) << 16)
            | ((data[pos + 2] as usize) << 8)
            | (data[pos + 3] as usize);
        pos += 4;
        if pos + len > data.len() {
            break;
        }
        let block = &data[pos..pos + len];
        match block_type {
            0 if block.len() >= 18 => {
                let val = u64::from_be_bytes(block[10..18].try_into().unwrap_or([0; 8]));
                let sample_rate = (val >> 44) as u32;
                let total_samples = val & ((1u64 << 36) - 1);
                if sample_rate > 0 {
                    duration_sec = (total_samples / sample_rate as u64) as u32;
                }
            }
            4 if block.len() >= 8 => {
                let mut vp = 0usize;
                let vendor_len =
                    u32::from_le_bytes(block[vp..vp + 4].try_into().unwrap_or([0; 4])) as usize;
                vp += 4 + vendor_len;
                if vp + 4 <= block.len() {
                    let count =
                        u32::from_le_bytes(block[vp..vp + 4].try_into().unwrap_or([0; 4])) as usize;
                    vp += 4;
                    for _ in 0..count {
                        if vp + 4 > block.len() {
                            break;
                        }
                        let clen =
                            u32::from_le_bytes(block[vp..vp + 4].try_into().unwrap_or([0; 4]))
                                as usize;
                        vp += 4;
                        if vp + clen > block.len() {
                            break;
                        }
                        if let Ok(s) = std::str::from_utf8(&block[vp..vp + clen]) {
                            if let Some((k, v)) = s.split_once('=') {
                                if k.eq_ignore_ascii_case("TITLE") && title.is_none() {
                                    title = Some(v.trim().to_string());
                                } else if k.eq_ignore_ascii_case("ARTIST") && artist.is_none() {
                                    artist = Some(v.trim().to_string());
                                }
                            }
                        }
                        vp += clen;
                    }
                }
            }
            6 if cover.is_none() && block.len() >= 32 => {
                let mut pp = 4usize;
                if pp + 4 <= block.len() {
                    let mime_len =
                        u32::from_be_bytes(block[pp..pp + 4].try_into().unwrap_or([0; 4])) as usize;
                    pp += 4;
                    if pp + mime_len + 4 <= block.len() {
                        let mime_str =
                            std::str::from_utf8(&block[pp..pp + mime_len]).unwrap_or("image/jpeg");
                        let mime: &'static str = if mime_str.contains("png") {
                            "image/png"
                        } else {
                            "image/jpeg"
                        };
                        pp += mime_len;
                        let desc_len =
                            u32::from_be_bytes(block[pp..pp + 4].try_into().unwrap_or([0; 4]))
                                as usize;
                        pp += 4 + desc_len + 16;
                        if pp + 4 <= block.len() {
                            let pic_len =
                                u32::from_be_bytes(block[pp..pp + 4].try_into().unwrap_or([0; 4]))
                                    as usize;
                            pp += 4;
                            if pp + pic_len <= block.len() && pic_len > 0 {
                                cover = Some((mime, block[pp..pp + pic_len].to_vec()));
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        pos += len;
        if is_last {
            break;
        }
    }

    (title, artist, duration_sec, cover)
}

pub(crate) fn parse_mp3_meta(
    data: &[u8],
) -> (
    Option<String>,
    Option<String>,
    u32,
    Option<(&'static str, Vec<u8>)>,
) {
    let mut title = None;
    let mut artist = None;
    let mut duration_sec = 0u32;
    let mut cover = None;
    let mut audio_start = 0usize;

    if data.len() >= 10 && &data[0..3] == b"ID3" {
        let ver = data[3];
        let tag_size = (((data[6] & 0x7F) as usize) << 21)
            | (((data[7] & 0x7F) as usize) << 14)
            | (((data[8] & 0x7F) as usize) << 7)
            | ((data[9] & 0x7F) as usize);
        let tag_end = (10 + tag_size).min(data.len());
        audio_start = tag_end;
        let mut pos = 10usize;
        while pos + 10 <= tag_end && ver >= 3 {
            let fid = &data[pos..pos + 4];
            if fid == [0, 0, 0, 0] {
                break;
            }
            let fsize = if ver == 4 {
                (((data[pos + 4] & 0x7F) as usize) << 21)
                    | (((data[pos + 5] & 0x7F) as usize) << 14)
                    | (((data[pos + 6] & 0x7F) as usize) << 7)
                    | ((data[pos + 7] & 0x7F) as usize)
            } else {
                u32::from_be_bytes(data[pos + 4..pos + 8].try_into().unwrap_or([0; 4])) as usize
            };
            pos += 10;
            if fsize == 0 || pos + fsize > tag_end {
                break;
            }
            let frame = &data[pos..pos + fsize];
            if fid == b"TIT2" {
                title = decode_id3_text(frame);
            } else if fid == b"TPE1" {
                artist = decode_id3_text(frame);
            } else if fid == b"TLEN" {
                if let Some(ms_str) = decode_id3_text(frame) {
                    if let Ok(ms) = ms_str.trim().parse::<u64>() {
                        duration_sec = (ms / 1000) as u32;
                    }
                }
            } else if fid == b"APIC" && cover.is_none() && frame.len() > 4 {
                cover = decode_id3_apic(frame);
            }
            pos += fsize;
        }
    }

    if duration_sec == 0 && audio_start + 4 < data.len() {
        duration_sec = estimate_mp3_duration(&data[audio_start..]);
    }

    (title, artist, duration_sec, cover)
}

fn decode_id3_text(frame: &[u8]) -> Option<String> {
    if frame.is_empty() {
        return None;
    }
    let enc = frame[0];
    let payload = &frame[1..];
    let s = match enc {
        0 | 3 => String::from_utf8_lossy(payload)
            .trim_end_matches('\0')
            .trim()
            .to_string(),
        1 | 2 => {
            let mut u16s = Vec::new();
            let (is_le, start) = if payload.len() >= 2 && payload[0] == 0xFF && payload[1] == 0xFE {
                (true, 2)
            } else if payload.len() >= 2 && payload[0] == 0xFE && payload[1] == 0xFF {
                (false, 2)
            } else {
                (enc == 1, 0)
            };
            let mut i = start;
            while i + 1 < payload.len() {
                let ch = if is_le {
                    u16::from_le_bytes([payload[i], payload[i + 1]])
                } else {
                    u16::from_be_bytes([payload[i], payload[i + 1]])
                };
                if ch == 0 {
                    break;
                }
                u16s.push(ch);
                i += 2;
            }
            String::from_utf16_lossy(&u16s).trim().to_string()
        }
        _ => String::new(),
    };
    if s.is_empty() { None } else { Some(s) }
}

fn decode_id3_apic(frame: &[u8]) -> Option<(&'static str, Vec<u8>)> {
    let enc = frame[0];
    let mut pos = 1usize;
    while pos < frame.len() && frame[pos] != 0 {
        pos += 1;
    }
    let mime_str = std::str::from_utf8(&frame[1..pos])
        .unwrap_or("image/jpeg")
        .to_lowercase();
    let fallback_mime = if mime_str.contains("png") {
        "image/png"
    } else if mime_str.contains("webp") {
        "image/webp"
    } else if mime_str.contains("gif") {
        "image/gif"
    } else {
        "image/jpeg"
    };
    pos += 2;
    if pos >= frame.len() {
        return None;
    }
    if enc == 1 || enc == 2 {
        while pos + 1 < frame.len() && !(frame[pos] == 0 && frame[pos + 1] == 0) {
            pos += 2;
        }
        pos += 2;
    } else {
        while pos < frame.len() && frame[pos] != 0 {
            pos += 1;
        }
        pos += 1;
    }
    if pos >= frame.len() {
        return None;
    }
    let img_bytes = frame[pos..].to_vec();
    let mime = detect_image_mime(&img_bytes).unwrap_or(fallback_mime);
    Some((mime, img_bytes))
}

fn estimate_mp3_duration(audio: &[u8]) -> u32 {
    const BITRATES_V1_L3: [u32; 16] = [
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0,
    ];
    const SAMPLE_RATES_V1: [u32; 4] = [44100, 48000, 32000, 0];
    let mut i = 0usize;
    while i + 4 <= audio.len().min(65536) {
        if audio[i] == 0xFF && (audio[i + 1] & 0xE0) == 0xE0 {
            let ver_bits = (audio[i + 1] >> 3) & 0x03;
            let layer_bits = (audio[i + 1] >> 1) & 0x03;
            let br_idx = ((audio[i + 2] >> 4) & 0x0F) as usize;
            let sr_idx = ((audio[i + 2] >> 2) & 0x03) as usize;
            if ver_bits == 3 && layer_bits == 1 && br_idx > 0 && br_idx < 15 && sr_idx < 3 {
                if i + 40 < audio.len() {
                    let xing_pos = i + 36;
                    if &audio[xing_pos..xing_pos + 4] == b"Xing"
                        || &audio[xing_pos..xing_pos + 4] == b"Info"
                    {
                        let flags = u32::from_be_bytes(
                            audio[xing_pos + 4..xing_pos + 8]
                                .try_into()
                                .unwrap_or([0; 4]),
                        );
                        if (flags & 1) != 0 && xing_pos + 12 <= audio.len() {
                            let frames = u32::from_be_bytes(
                                audio[xing_pos + 8..xing_pos + 12]
                                    .try_into()
                                    .unwrap_or([0; 4]),
                            );
                            let sr = SAMPLE_RATES_V1[sr_idx];
                            if sr > 0 && frames > 0 {
                                return ((frames as u64 * 1152) / sr as u64) as u32;
                            }
                        }
                    }
                }
                let kbps = BITRATES_V1_L3[br_idx];
                if kbps > 0 {
                    return ((audio.len() as u64 * 8) / (kbps as u64 * 1000)) as u32;
                }
            }
        }
        i += 1;
    }
    0
}

pub(crate) fn parse_wav_duration(data: &[u8]) -> u32 {
    if data.len() >= 44 && &data[0..4] == b"RIFF" && &data[8..12] == b"WAVE" {
        let byte_rate = u32::from_le_bytes(data[28..32].try_into().unwrap_or([0; 4]));
        if byte_rate > 0 {
            return ((data.len().saturating_sub(44)) as u32) / byte_rate;
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_image_mime_identifies_supported_signatures() {
        assert_eq!(
            detect_image_mime(&[0xFF, 0xD8, 0xFF, 0xE0]),
            Some("image/jpeg")
        );
        assert_eq!(detect_image_mime(b"\x89PNG\r\n\x1a\n00"), Some("image/png"));
        assert_eq!(detect_image_mime(b"RIFF1234WEBP"), Some("image/webp"));
        assert_eq!(detect_image_mime(b"GIF89a"), Some("image/gif"));
        assert_eq!(detect_image_mime(b"not-an-image"), None);
    }

    #[test]
    fn parse_wav_duration_computes_seconds_from_byte_rate() {
        let mut wav = vec![0u8; 44 + 88_200 * 3];
        wav[0..4].copy_from_slice(b"RIFF");
        wav[8..12].copy_from_slice(b"WAVE");
        wav[28..32].copy_from_slice(&88_200u32.to_le_bytes());
        assert_eq!(parse_wav_duration(&wav), 3);
        assert_eq!(parse_wav_duration(b"too-short"), 0);
    }
}
