//! 网易云 `.ncm` 音频解密转换与 ID3v2 封面标签补全逻辑。

use std::path::Path as StdPath;
use tokio::fs;

use super::metadata::{detect_image_mime, parse_mp3_meta};

/// 使用 ncmdump 库将目录内的 `.ncm` 文件自动转换为 `.mp3`（含封面与元信息）。
pub(crate) async fn convert_ncm_files_in_dir(dir: &StdPath) {
    let Ok(mut rd) = fs::read_dir(dir).await else {
        return;
    };
    let mut ncm_paths = Vec::new();
    while let Ok(Some(entry)) = rd.next_entry().await {
        let fname = entry.file_name().to_string_lossy().to_string();
        if fname.to_lowercase().ends_with(".ncm") {
            if let Ok(meta) = entry.metadata().await {
                if meta.is_file() {
                    ncm_paths.push(entry.path());
                }
            }
        }
    }
    if ncm_paths.is_empty() {
        return;
    }

    tokio::task::spawn_blocking(move || {
        for ncm_path in ncm_paths {
            let Ok(file) = std::fs::File::open(&ncm_path) else {
                continue;
            };
            let Ok(mut ncm) = ncmdump::Ncmdump::from_reader(file) else {
                continue;
            };
            // ncmdump 0.8.0 的 from_reader 将游标停在音频起始处，而 get_info/get_image 会移动游标且 get_data 不会复位；
            // 必须最先调用 get_data() 读取完整解密音频，再读取元信息和封面。
            let Ok(audio_data) = ncm.get_data() else {
                continue;
            };
            if audio_data.is_empty() {
                continue;
            }
            let info = ncm.get_info().ok();
            let mut cover_bytes = ncm
                .get_image()
                .ok()
                .filter(|b| detect_image_mime(b).is_some());
            if cover_bytes.is_none() {
                let music_id = info.as_ref().map(|i| i.id).unwrap_or(0);
                if let Some(pic_url) = extract_ncm_album_pic_url(&ncm_path, music_id) {
                    cover_bytes = download_cover_bytes(&pic_url);
                }
            }

            let stem = ncm_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("track");
            let mp3_path = ncm_path.with_file_name(format!("{}.mp3", stem));

            let title = info.as_ref().map(|i| i.name.clone()).unwrap_or_default();
            let artist = info
                .as_ref()
                .map(|i| {
                    i.artist
                        .iter()
                        .map(|(name, _)| name.as_str())
                        .collect::<Vec<_>>()
                        .join(" / ")
                })
                .unwrap_or_default();

            let is_flac = audio_data.starts_with(b"fLaC");
            let mut converted_ok = false;

            if is_flac {
                // 若内部为 FLAC，优先尝试 ffmpeg 转为带封面/标签的 MP3
                let tmp_flac = ncm_path.with_file_name(format!(".{}.tmp.flac", stem));
                if std::fs::write(&tmp_flac, &audio_data).is_ok() {
                    let ff_ok = crate::core::new_background_command("ffmpeg")
                        .arg("-y")
                        .arg("-i")
                        .arg(&tmp_flac)
                        .arg("-codec:a")
                        .arg("libmp3lame")
                        .arg("-b:a")
                        .arg("320k")
                        .arg(&mp3_path)
                        .output()
                        .map(|o| o.status.success())
                        .unwrap_or(false);
                    let _ = std::fs::remove_file(&tmp_flac);
                    if ff_ok && mp3_path.exists() {
                        if let Ok(existing_mp3) = std::fs::read(&mp3_path) {
                            let with_tag = ensure_mp3_id3_tag(
                                &existing_mp3,
                                &title,
                                &artist,
                                cover_bytes.as_deref(),
                            );
                            let _ = std::fs::write(&mp3_path, with_tag);
                        }
                        converted_ok = true;
                    } else {
                        // 无 ffmpeg 时回退保存为 .flac
                        let flac_path = ncm_path.with_file_name(format!("{}.flac", stem));
                        if std::fs::write(&flac_path, &audio_data).is_ok() {
                            converted_ok = true;
                        }
                    }
                }
            } else {
                let final_mp3 = ensure_mp3_id3_tag(
                    &audio_data,
                    &title,
                    &artist,
                    cover_bytes.as_deref(),
                );
                if std::fs::write(&mp3_path, final_mp3).is_ok() {
                    converted_ok = true;
                }
            }

            if converted_ok {
                let _ = std::fs::remove_file(&ncm_path);
            }
        }
    })
    .await
    .ok();
}

/// 若 MP3 缺少封面或标题/歌手 ID3v2 标签，自动补全 ID3v2.3 头部。
pub(crate) fn ensure_mp3_id3_tag(
    mp3_bytes: &[u8],
    title: &str,
    artist: &str,
    cover: Option<&[u8]>,
) -> Vec<u8> {
    let (_, _, _, existing_cover) = parse_mp3_meta(mp3_bytes);
    if existing_cover.is_some() || (title.is_empty() && artist.is_empty() && cover.is_none()) {
        return mp3_bytes.to_vec();
    }

    // 剥离旧的（无封面的）ID3v2 头，并对齐到首个有效 MPEG 帧同步头
    let mut audio_body = if mp3_bytes.len() >= 10 && &mp3_bytes[0..3] == b"ID3" {
        let tag_size = (((mp3_bytes[6] & 0x7F) as usize) << 21)
            | (((mp3_bytes[7] & 0x7F) as usize) << 14)
            | (((mp3_bytes[8] & 0x7F) as usize) << 7)
            | ((mp3_bytes[9] & 0x7F) as usize);
        let end = (10 + tag_size).min(mp3_bytes.len());
        &mp3_bytes[end..]
    } else {
        mp3_bytes
    };
    if let Some(sync_off) = audio_body
        .windows(2)
        .take(4096)
        .position(|w| w[0] == 0xFF && (w[1] & 0xE0) == 0xE0)
    {
        audio_body = &audio_body[sync_off..];
    }

    let mut frames = Vec::new();
    let push_text_frame = |buf: &mut Vec<u8>, id: &[u8; 4], val: &str| {
        if val.is_empty() {
            return;
        }
        // ID3v2.3 标准 UTF-16LE + BOM 编码（0x01 0xFF 0xFE ...），兼容 macOS/系统播放器
        let mut payload = Vec::with_capacity(3 + val.len() * 2);
        payload.push(1);
        payload.push(0xFF);
        payload.push(0xFE);
        for u in val.encode_utf16() {
            payload.extend_from_slice(&u.to_le_bytes());
        }
        buf.extend_from_slice(id);
        buf.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        buf.extend_from_slice(&[0u8, 0u8]);
        buf.extend_from_slice(&payload);
    };

    push_text_frame(&mut frames, b"TIT2", title);
    push_text_frame(&mut frames, b"TPE1", artist);

    if let Some(img) = cover {
        if !img.is_empty() {
            let mime = match detect_image_mime(img).unwrap_or("image/jpeg") {
                "image/png" => b"image/png\0".as_slice(),
                "image/webp" => b"image/webp\0".as_slice(),
                "image/gif" => b"image/gif\0".as_slice(),
                _ => b"image/jpeg\0".as_slice(),
            };
            let mut payload = Vec::with_capacity(1 + mime.len() + 2 + img.len());
            payload.push(0); // ISO-8859-1
            payload.extend_from_slice(mime);
            payload.push(3); // Cover (front)
            payload.push(0); // Empty description
            payload.extend_from_slice(img);
            frames.extend_from_slice(b"APIC");
            frames.extend_from_slice(&(payload.len() as u32).to_be_bytes());
            frames.extend_from_slice(&[0u8, 0u8]);
            frames.extend_from_slice(&payload);
        }
    }

    if frames.is_empty() {
        return mp3_bytes.to_vec();
    }

    let sz = frames.len();
    let syncsafe = [
        ((sz >> 21) & 0x7F) as u8,
        ((sz >> 14) & 0x7F) as u8,
        ((sz >> 7) & 0x7F) as u8,
        (sz & 0x7F) as u8,
    ];
    let mut out = Vec::with_capacity(10 + frames.len() + audio_body.len());
    out.extend_from_slice(b"ID3");
    out.push(3); // ID3v2.3
    out.push(0);
    out.push(0);
    out.extend_from_slice(&syncsafe);
    out.extend_from_slice(&frames);
    out.extend_from_slice(audio_body);
    out
}

fn read_ncm_album_pic_from_meta(ncm_path: &StdPath) -> Option<String> {
    use base64::Engine as _;
    use std::io::{Read, Seek, SeekFrom, Write};

    let mut file = std::fs::File::open(ncm_path).ok()?;
    let mut magic = [0u8; 10];
    file.read_exact(&mut magic).ok()?;
    if !magic.starts_with(b"CTENFDAM") {
        return None;
    }

    let mut key_len_buf = [0u8; 4];
    file.read_exact(&mut key_len_buf).ok()?;
    let key_len = u32::from_le_bytes(key_len_buf) as i64;
    file.seek(SeekFrom::Current(key_len)).ok()?;

    let mut info_len_buf = [0u8; 4];
    file.read_exact(&mut info_len_buf).ok()?;
    let info_len = u32::from_le_bytes(info_len_buf) as usize;
    if info_len <= 22 || info_len > 1024 * 1024 {
        return None;
    }
    let mut info_raw = vec![0u8; info_len];
    file.read_exact(&mut info_raw).ok()?;
    for b in &mut info_raw {
        *b ^= 0x63;
    }
    let b64_slice = &info_raw[22..];
    let enc_bytes = base64::engine::general_purpose::STANDARD
        .decode(b64_slice)
        .ok()?;

    // INFO_KEY: #14ljk_!\]&0U<'(( -> hex 2331346c6a6b5f215c5d2630553c2728
    let mut child = crate::core::new_background_command("openssl")
        .args([
            "enc",
            "-d",
            "-aes-128-ecb",
            "-K",
            "2331346c6a6b5f215c5d2630553c2728",
            "-nopad",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(&enc_bytes).ok()?;
    }
    let out = child.wait_with_output().ok()?;
    if !out.status.success() || out.stdout.len() <= 6 {
        return None;
    }
    let mut dec = out.stdout;
    if let Some(&pad) = dec.last() {
        let p = pad as usize;
        if p > 0 && p <= 16 && p <= dec.len() && dec[dec.len() - p..].iter().all(|&x| x == pad) {
            dec.truncate(dec.len() - p);
        }
    }
    if dec.len() <= 6 || !dec.starts_with(b"music:") {
        return None;
    }
    let json_val: serde_json::Value = serde_json::from_slice(&dec[6..]).ok()?;
    let pic = json_val
        .get("albumPic")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| s.starts_with("http://") || s.starts_with("https://"))?;
    Some(pic.replace("http://", "https://"))
}

fn extract_ncm_album_pic_url(ncm_path: &StdPath, music_id: u64) -> Option<String> {
    if let Some(u) = read_ncm_album_pic_from_meta(ncm_path) {
        return Some(u);
    }
    if music_id == 0 {
        return None;
    }
    let api_host = ["music", "163", "com"].join(".");
    let api_url = format!("https://{}/api/song/detail/?ids=[{}]", api_host, music_id);
    let out = crate::core::new_background_command("curl")
        .args(["-fsSL", "--max-time", "8", "-A", "Mozilla/5.0", &api_url])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let val: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    let pic = val
        .pointer("/songs/0/album/picUrl")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| s.starts_with("http://") || s.starts_with("https://"))?;
    Some(pic.replace("http://", "https://"))
}

fn download_cover_bytes(url: &str) -> Option<Vec<u8>> {
    let out = crate::core::new_background_command("curl")
        .args(["-fsSL", "--max-time", "8", "-A", "Mozilla/5.0", url])
        .output()
        .ok()?;
    if !out.status.success() || out.stdout.is_empty() {
        return None;
    }
    detect_image_mime(&out.stdout)?;
    Some(out.stdout)
}
