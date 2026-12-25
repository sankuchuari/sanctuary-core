//! QQ 空间图片/视频媒体下载、HLS 转封装与视频预览缩略图去重。

use super::*;

pub(super) const MEDIA_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

fn guess_media_ext(url: &str, is_video_hint: bool) -> &'static str {
    let lower = url.split('?').next().unwrap_or(url).to_lowercase();
    if lower.ends_with(".mp4") || lower.contains(".mp4/") {
        "mp4"
    } else if lower.ends_with(".mov") {
        "mov"
    } else if lower.ends_with(".m4v") {
        "m4v"
    } else if lower.ends_with(".webm") {
        "webm"
    } else if is_video_hint {
        "mp4"
    } else if lower.ends_with(".png") {
        "png"
    } else if lower.ends_with(".gif") {
        "gif"
    } else if lower.ends_with(".webp") {
        "webp"
    } else {
        "jpg"
    }
}

pub(super) fn upgrade_qzone_img_url(url: &str) -> String {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut u = if trimmed.starts_with("//") {
        format!("https:{}", trimmed)
    } else {
        trimmed.to_string()
    };
    if is_probably_video_url(&u) {
        return u;
    }
    // 将 QQ 空间常见缩略图路径替换为原图/大图
    if u.contains("qpic.cn") || u.contains("photo.store.qq.com") {
        u = u
            .replace("&rf=viewer_311", "")
            .replace("&rf=viewer_4", "")
            .replace("rf=viewer_311&", "")
            .replace("rf=viewer_4&", "");
        if u.contains("/psbe?")
            || u.contains("/psb?")
            || u.contains("/m/")
            || u.contains("/c/")
            || u.contains("/s/")
            || u.contains("/r/")
        {
            u = u
                .replace("/m/", "/b/")
                .replace("/c/", "/b/")
                .replace("/s/", "/b/")
                .replace("/r/", "/b/");
        }
        // 移除强制缩略尺寸参数（如 &w=200&h=200）
        if let Some(qpos) = u.find('?') {
            let base = &u[..qpos];
            let query = &u[qpos + 1..];
            let kept: Vec<&str> = query
                .split('&')
                .filter(|kv| {
                    let lower = kv.to_lowercase();
                    !(lower.starts_with("w=")
                        || lower.starts_with("h=")
                        || lower.starts_with("t=5"))
                })
                .collect();
            u = if kept.is_empty() {
                base.to_string()
            } else {
                format!("{}?{}", base, kept.join("&"))
            };
        }
    }
    u
}

pub(super) fn is_probably_video_url(url: &str) -> bool {
    let lower = url.to_lowercase();
    lower.contains(".mp4")
        || lower.contains(".m3u8")
        || lower.contains(".mov")
        || lower.contains(".webm")
        || lower.contains("video.qq.com")
        || lower.contains("ugcbsy.qq.com")
        || lower.contains("v.qq.com")
}

pub(crate) fn find_ffmpeg() -> Option<PathBuf> {
    let candidates = [
        "/opt/homebrew/bin/ffmpeg",
        "/usr/local/bin/ffmpeg",
        "/usr/bin/ffmpeg",
    ];
    for c in candidates {
        let p = PathBuf::from(c);
        if p.exists() {
            return Some(p);
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(out) = crate::core::new_background_command("where")
            .arg("ffmpeg")
            .output()
        {
            if out.status.success() {
                if let Some(line) = String::from_utf8_lossy(&out.stdout).lines().next() {
                    let p = PathBuf::from(line.trim());
                    if p.exists() {
                        return Some(p);
                    }
                }
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(out) = crate::core::new_background_command("which")
            .arg("ffmpeg")
            .output()
        {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    let p = PathBuf::from(s);
                    if p.exists() {
                        return Some(p);
                    }
                }
            }
        }
    }
    None
}

fn is_m3u8_file(path: &Path) -> bool {
    use std::io::Read;
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    let mut buf = [0u8; 32];
    let Ok(n) = f.read(&mut buf) else {
        return false;
    };
    let slice = &buf[..n];
    // 跳过可能的 UTF-8 BOM 和空白字符
    let trimmed = slice.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(slice);
    let trimmed = trimmed
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .map(|i| &trimmed[i..])
        .unwrap_or(&[]);
    trimmed.starts_with(b"#EXTM3U")
}

async fn download_hls_with_ffmpeg(
    url: &str,
    dest_path: &Path,
    referer_arg: &str,
    cookie_header: &str,
) -> Result<(), String> {
    let ffmpeg = find_ffmpeg()
        .ok_or_else(|| "未检测到 ffmpeg，请先安装: brew install ffmpeg".to_string())?;
    let mut headers = format!("Referer: {}\r\nUser-Agent: {}\r\n", referer_arg, MEDIA_UA);
    if !cookie_header.is_empty() {
        headers.push_str(&format!("Cookie: {}\r\n", cookie_header));
    }
    let tmp_path = dest_path.with_extension("tmp.mp4");
    let url_owned = url.to_string();
    let tmp_owned = tmp_path.clone();
    let headers_owned = headers;
    let dest_owned = dest_path.to_path_buf();

    tokio::task::spawn_blocking(move || {
        // 先尝试无损流拷贝封装为 MP4
        let copy_ok = crate::core::new_background_command(&ffmpeg)
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-headers",
                &headers_owned,
                "-i",
                &url_owned,
                "-c",
                "copy",
                "-bsf:a",
                "aac_adtstoasc",
                "-movflags",
                "+faststart",
                &tmp_owned.to_string_lossy(),
            ])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);

        let valid_copy = copy_ok
            && std::fs::metadata(&tmp_owned)
                .map(|m| m.len() > 1024)
                .unwrap_or(false)
            && !is_m3u8_file(&tmp_owned);

        if !valid_copy {
            let _ = std::fs::remove_file(&tmp_owned);
            // 流拷贝失败时回退为标准 H.264/AAC 转码
            let enc_out = crate::core::new_background_command(&ffmpeg)
                .args([
                    "-y",
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-headers",
                    &headers_owned,
                    "-i",
                    &url_owned,
                    "-c:v",
                    "libx264",
                    "-preset",
                    "fast",
                    "-crf",
                    "23",
                    "-c:a",
                    "aac",
                    "-movflags",
                    "+faststart",
                    &tmp_owned.to_string_lossy(),
                ])
                .output()
                .map_err(|e| format!("执行 ffmpeg 失败: {}", e))?;
            if !enc_out.status.success() {
                let _ = std::fs::remove_file(&tmp_owned);
                return Err(format!(
                    "ffmpeg 转换 HLS 失败: {}",
                    String::from_utf8_lossy(&enc_out.stderr).trim()
                ));
            }
        }

        let len = std::fs::metadata(&tmp_owned).map(|m| m.len()).unwrap_or(0);
        if len <= 1024 || is_m3u8_file(&tmp_owned) {
            let _ = std::fs::remove_file(&tmp_owned);
            return Err("ffmpeg 输出文件无效".to_string());
        }
        std::fs::rename(&tmp_owned, &dest_owned)
            .map_err(|e| format!("写入最终 MP4 文件失败: {}", e))?;
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

pub(super) async fn download_qzone_media(
    raw_url: &str,
    dest_dir: &Path,
    stem: &str,
    url_prefix: &str,
    referer: &str,
    cookie_header: &str,
    is_video_hint: bool,
) -> Option<String> {
    let url = upgrade_qzone_img_url(raw_url);
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return None;
    }
    let lower_u = url.to_lowercase();
    if lower_u.contains("pic-none.png") || lower_u.contains("blank.gif") {
        return None;
    }
    let _ = tokio::fs::create_dir_all(dest_dir).await;
    let ext = guess_media_ext(&url, is_video_hint || is_probably_video_url(&url));
    let is_vid_ext = ext == "mp4" || ext == "mov" || ext == "webm" || ext == "m4v";
    let filename = format!("{}.{}", stem, ext);
    let dest_path = dest_dir.join(&filename);
    // 只有已缓存文件足够大（>= 60KB，非缩略图）或是有效的非 m3u8 视频时才直接复用；
    // 旧版误存为 .mp4 的 #EXTM3U 播放列表必须作废并重新封装下载
    if let Ok(meta) = tokio::fs::metadata(&dest_path).await {
        if is_vid_ext {
            if meta.len() > 1024 && !is_m3u8_file(&dest_path) {
                return Some(format!("{}/{}", url_prefix, filename));
            }
            if is_m3u8_file(&dest_path) {
                let _ = tokio::fs::remove_file(&dest_path).await;
            }
        } else if meta.len() >= 60 * 1024 {
            return Some(format!("{}/{}", url_prefix, filename));
        }
    }

    let referer_arg = format!("{}/", referer.trim_end_matches('/'));

    // URL 明确为 HLS .m3u8 时直接调用 ffmpeg 封装为可播放 MP4
    if lower_u.contains(".m3u8") {
        match download_hls_with_ffmpeg(&url, &dest_path, &referer_arg, cookie_header).await {
            Ok(()) => {
                println!("[QZone Sync] HLS 视频已封装为 MP4: {}", filename);
                return Some(format!("{}/{}", url_prefix, filename));
            }
            Err(e) => {
                eprintln!("[QZone Sync] HLS 视频下载失败 ({}): {}", e, url);
                return None;
            }
        }
    }

    let referer_owned = referer_arg.clone();
    let cookie_owned = cookie_header.to_string();
    let dest_owned = dest_path.clone();
    let url_owned = url.clone();

    let ok = tokio::task::spawn_blocking(move || {
        let mut cmd = crate::core::new_background_command("curl");
        cmd.args([
            "-fsSL",
            "--max-time",
            "120",
            "--retry",
            "2",
            "-A",
            MEDIA_UA,
            "-e",
            &referer_owned,
            "-H",
            &format!("Referer: {}", referer_owned),
        ]);
        if !cookie_owned.is_empty() {
            cmd.args(["-H", &format!("Cookie: {}", cookie_owned)]);
        }
        cmd.args(["-o", &dest_owned.to_string_lossy(), &url_owned]);
        cmd.status().map(|s| s.success()).unwrap_or(false)
    })
    .await
    .unwrap_or(false);

    if ok {
        // 若响应体实际为 #EXTM3U 播放列表（URL 未带 .m3u8 后缀），立即改用 ffmpeg 拉取并封装为真 MP4
        if is_vid_ext && is_m3u8_file(&dest_path) {
            let _ = tokio::fs::remove_file(&dest_path).await;
            match download_hls_with_ffmpeg(&url, &dest_path, &referer_arg, cookie_header).await {
                Ok(()) => {
                    println!("[QZone Sync] 检测到隐藏 HLS 流，已封装为 MP4: {}", filename);
                    return Some(format!("{}/{}", url_prefix, filename));
                }
                Err(e) => {
                    eprintln!("[QZone Sync] HLS 视频下载失败 ({}): {}", e, url);
                    return None;
                }
            }
        }
        if let Ok(meta) = tokio::fs::metadata(&dest_path).await {
            if meta.len() > 1024 {
                return Some(format!("{}/{}", url_prefix, filename));
            }
        }
    }
    let _ = tokio::fs::remove_file(&dest_path).await;
    eprintln!("[QZone Sync] 媒体下载失败: {}", url);
    None
}

pub(super) async fn localize_diary_html_images(
    html: &str,
    bid: &str,
    base_url: &str,
    cookie_header: &str,
    diary_ts: i64,
    private_album_items: &[MediaAlbumItem],
    used_album_indices: &mut std::collections::HashSet<usize>,
) -> String {
    let ts_dir = uuid::Uuid::new_v4().simple().to_string();
    let dest_dir = PathBuf::from(config::ZONE_SOURCE_DIR)
        .join("diary")
        .join(&ts_dir);
    let url_prefix = format!("/{}/diary/{}", config::ZONE_SOURCE_DIR, ts_dir);

    let mut out = String::with_capacity(html.len());
    let mut rest = html;

    while let Some(pos) = rest.find("src=\"") {
        let before = &rest[..pos + 5];
        let after = &rest[pos + 5..];
        let Some(end_q) = after.find('"') else {
            out.push_str(rest);
            return out;
        };
        let src_val = &after[..end_q];
        out.push_str(before);
        if (src_val.starts_with("http://")
            || src_val.starts_with("https://")
            || src_val.starts_with("//"))
            && (src_val.contains("qpic.cn")
                || src_val.contains("photo.store.qq.com")
                || src_val.contains("qzone.qq.com"))
        {
            let stem = uuid::Uuid::new_v4().simple().to_string();
            if let Some(local) = download_qzone_media(
                src_val,
                &dest_dir,
                &stem,
                &url_prefix,
                base_url,
                cookie_header,
                false,
            )
            .await
            {
                out.push_str(&local);
            } else if let Some(cand_idx) = pick_best_album_item(
                private_album_items,
                used_album_indices,
                diary_ts,
                false,
                86400,
            ) {
                let cand = &private_album_items[cand_idx];
                if let Some(local) = download_qzone_media(
                    &cand.url,
                    &dest_dir,
                    &stem,
                    &url_prefix,
                    base_url,
                    cookie_header,
                    false,
                )
                .await
                {
                    used_album_indices.insert(cand_idx);
                    println!("[QZone Sync] 日志 {} 缺失图片已从私密相册补齐", bid);
                    out.push_str(&local);
                } else {
                    out.push_str(src_val);
                }
            } else {
                out.push_str(src_val);
            }
        } else {
            out.push_str(src_val);
        }
        rest = &after[end_q..];
    }
    out.push_str(rest);

    // 若日志包含视频标签/占位，或对应时间（10 分钟内）在私密相册中有视频，则自动下载并附加到日志正文
    let lower_html = out.to_lowercase();
    let has_video_hint = lower_html.contains("<video")
        || lower_html.contains("qz-video")
        || lower_html.contains("data-video")
        || lower_html.contains("video.qq.com");
    let already_has_local_video = lower_html.contains(".mp4\"") || lower_html.contains(".mov\"");
    if !already_has_local_video && !private_album_items.is_empty() && diary_ts > 0 {
        let max_window = if has_video_hint { 86400 } else { 600 };
        let vid_candidates = pick_matching_album_indices(
            private_album_items,
            used_album_indices,
            diary_ts,
            true,
            max_window,
            8,
        );
        for cand_idx in vid_candidates {
            let cand = &private_album_items[cand_idx];
            let stem = uuid::Uuid::new_v4().simple().to_string();
            if let Some(local) = download_qzone_media(
                &cand.url,
                &dest_dir,
                &stem,
                &url_prefix,
                base_url,
                cookie_header,
                true,
            )
            .await
            {
                used_album_indices.insert(cand_idx);
                out.push_str(&format!(
                    "\n<p><video controls preload=\"metadata\" style=\"max-width:100%;border-radius:10px;\" src=\"{}\"></video></p>",
                    local
                ));
                println!("[QZone Sync] 日志 {} 视频已从私密相册补齐: {}", bid, local);
            }
        }
    }

    out
}

/// 使用 ffmpeg 提取图片或视频首帧的 16x16 灰度缩略特征（256 字节），用于识别并消除重复的视频预览图
fn extract_gray_thumb_16x16(ffmpeg: &Path, path: &Path, is_video: bool) -> Option<[u8; 256]> {
    let mut cmd = crate::core::new_background_command(ffmpeg);
    cmd.args(["-hide_banner", "-loglevel", "error"]);
    if is_video {
        cmd.args(["-ss", "0"]);
    }
    cmd.args([
        "-i",
        &path.to_string_lossy(),
        "-frames:v",
        "1",
        "-vf",
        "scale=16:16,format=gray",
        "-f",
        "rawvideo",
        "-",
    ]);
    let out = cmd.output().ok()?;
    if !out.status.success() || out.stdout.len() != 256 {
        return None;
    }
    let mut arr = [0u8; 256];
    arr.copy_from_slice(&out.stdout);
    Some(arr)
}

fn thumb_mad(a: &[u8; 256], b: &[u8; 256]) -> f64 {
    let sum: u32 = a
        .iter()
        .zip(b.iter())
        .map(|(&x, &y)| x.abs_diff(y) as u32)
        .sum();
    sum as f64 / 256.0
}

/// 自动检测同条说说中的视频预览图（封面 jpg/png）与对应 mp4 首帧，
/// 将原预览图位置原位替换为视频并删除冗余预览图文件
pub(super) async fn dedup_video_preview_thumbnails(local_media: &mut Vec<String>) {
    let is_vid_url = |u: &str| {
        let l = u.to_lowercase();
        l.ends_with(".mp4") || l.ends_with(".mov") || l.ends_with(".webm") || l.ends_with(".m4v")
    };
    let vid_indices: Vec<usize> = local_media
        .iter()
        .enumerate()
        .filter(|(_, u)| is_vid_url(u))
        .map(|(i, _)| i)
        .collect();
    let img_indices: Vec<usize> = local_media
        .iter()
        .enumerate()
        .filter(|(_, u)| !is_vid_url(u) && u.starts_with('/'))
        .map(|(i, _)| i)
        .collect();
    if vid_indices.is_empty() || img_indices.is_empty() {
        return;
    }
    let Some(ffmpeg) = find_ffmpeg() else {
        return;
    };

    let media_snapshot = local_media.clone();
    let matches = tokio::task::spawn_blocking(move || {
        let mut img_thumbs: Vec<(usize, PathBuf, [u8; 256])> = Vec::new();
        for &idx in &img_indices {
            let rel = media_snapshot[idx].trim_start_matches('/');
            let p = PathBuf::from(rel);
            if let Some(t) = extract_gray_thumb_16x16(&ffmpeg, &p, false) {
                img_thumbs.push((idx, p, t));
            }
        }
        let mut used_imgs = std::collections::HashSet::new();
        let mut pairs: Vec<(usize, usize, PathBuf, f64)> = Vec::new();
        for &v_idx in &vid_indices {
            let rel = media_snapshot[v_idx].trim_start_matches('/');
            let vp = PathBuf::from(rel);
            let Some(vt) = extract_gray_thumb_16x16(&ffmpeg, &vp, true) else {
                continue;
            };
            let best = img_thumbs
                .iter()
                .enumerate()
                .filter(|(pos, _)| !used_imgs.contains(pos))
                .map(|(pos, (_, _, it))| (pos, thumb_mad(&vt, it)))
                .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
            if let Some((best_pos, diff)) = best {
                // 实测同一视频封面与首帧差异度约 0.3~0.8，不同照片差异度 > 23，取 12.0 作为安全阈值
                if diff <= 12.0 {
                    used_imgs.insert(best_pos);
                    let (img_idx, img_path, _) = &img_thumbs[best_pos];
                    pairs.push((*img_idx, v_idx, img_path.clone(), diff));
                }
            }
        }
        pairs
    })
    .await
    .unwrap_or_default();

    if matches.is_empty() {
        return;
    }
    let mut remove_indices = std::collections::HashSet::new();
    for (img_idx, vid_idx, img_path, diff) in matches {
        if img_idx < local_media.len() && vid_idx < local_media.len() {
            let vid_url = local_media[vid_idx].clone();
            let old_img = local_media[img_idx].clone();
            local_media[img_idx] = vid_url.clone();
            remove_indices.insert(vid_idx);
            let _ = tokio::fs::remove_file(&img_path).await;
            println!(
                "[QZone Sync] 已移除视频预览图 {} -> 原位替换为 {} (帧差异 {:.2})",
                old_img, vid_url, diff
            );
        }
    }
    let mut new_media = Vec::with_capacity(local_media.len() - remove_indices.len());
    for (i, u) in local_media.drain(..).enumerate() {
        if !remove_indices.contains(&i) {
            new_media.push(u);
        }
    }
    *local_media = new_media;
}
