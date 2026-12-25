//! 普通网页无头浏览器首屏快照抓取与 1.9:1 裁剪回退逻辑。

use super::html_net::*;
use super::*;

fn find_headless_browser() -> Option<String> {
    let candidates = [
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        "/Applications/Chromium.app/Contents/MacOS/Chromium",
        "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
        "/usr/bin/google-chrome",
        "/usr/bin/chromium",
        "/usr/bin/chromium-browser",
        "google-chrome",
        "chromium",
        "chromium-browser",
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
    ];
    for c in candidates {
        if c.contains('/') || c.contains('\\') {
            if std::path::Path::new(c).exists() {
                return Some(c.to_string());
            }
        } else if crate::core::new_background_command(c)
            .arg("--version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
        {
            return Some(c.to_string());
        }
    }
    None
}

/// 将无头浏览器抓取的整页 PNG 快照裁切为 1.9:1 比例（`760×400` JPEG），保留页面顶部主视觉区域。
pub fn crop_snapshot_bytes(raw_png: &[u8]) -> Option<Vec<u8>> {
    let img = image::load_from_memory(raw_png).ok()?;
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 {
        return None;
    }
    let target_ratio = SNAPSHOT_TARGET_W as f64 / SNAPSHOT_TARGET_H as f64;
    let cur_ratio = w as f64 / h as f64;
    let (crop_x, crop_y, crop_w, crop_h) = if cur_ratio > target_ratio {
        let cw = ((h as f64) * target_ratio).round() as u32;
        let cw = cw.clamp(1, w);
        ((w - cw) / 2, 0, cw, h)
    } else {
        let ch = ((w as f64) / target_ratio).round() as u32;
        let ch = ch.clamp(1, h);
        (0, 0, w, ch)
    };
    let cropped = img.crop_imm(crop_x, crop_y, crop_w, crop_h);
    let resized = cropped.resize_exact(
        SNAPSHOT_TARGET_W,
        SNAPSHOT_TARGET_H,
        image::imageops::FilterType::Lanczos3,
    );
    let rgb = resized.to_rgb8();
    let mut out = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 82);
    enc.encode_image(&rgb).ok()?;
    Some(out)
}

fn capture_webpage_snapshot(target_url: &str) -> String {
    if !crate::is_safe_public_url(target_url) {
        return String::new();
    }
    let dir = preview_img_dir();
    let _ = std::fs::create_dir_all(&dir);
    let key = format!("snap_{}", sha256_hex_16(target_url));
    let final_path = dir.join(format!("{}.jpg", key));
    if std::fs::metadata(&final_path)
        .map(|m| m.is_file() && m.len() > 256)
        .unwrap_or(false)
    {
        return format!("/api/link_preview/img/{}.jpg", key);
    }

    let Some(browser) = find_headless_browser() else {
        return String::new();
    };

    let tmp_png = std::env::temp_dir().join(format!("sanctuary_snap_{}.png", key));
    let _ = std::fs::remove_file(&tmp_png);
    let screenshot_arg = format!("--screenshot={}", tmp_png.to_string_lossy());

    let status = crate::core::new_background_command(&browser)
        .args([
            "--headless=new",
            "--disable-gpu",
            "--no-sandbox",
            "--disable-dev-shm-usage",
            "--hide-scrollbars",
            "--mute-audio",
            "--window-size=1280,800",
            "--virtual-time-budget=6000",
            &screenshot_arg,
            target_url,
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();

    let result = if status.map(|s| s.success()).unwrap_or(false) {
        if let Ok(raw_png) = std::fs::read(&tmp_png) {
            if let Some(cropped_jpg) = crop_snapshot_bytes(&raw_png) {
                let tmp_jpg = dir.join(format!("{}.tmp.jpg", key));
                if std::fs::write(&tmp_jpg, &cropped_jpg).is_ok()
                    && std::fs::rename(&tmp_jpg, &final_path).is_ok()
                {
                    format!("/api/link_preview/img/{}.jpg", key)
                } else {
                    let _ = std::fs::remove_file(&tmp_jpg);
                    String::new()
                }
            } else {
                String::new()
            }
        } else {
            String::new()
        }
    } else {
        String::new()
    };

    let _ = std::fs::remove_file(&tmp_png);
    result
}

pub(super) async fn parse_web_snapshot(orig_url: &str, final_url: &str) -> LinkPreviewData {
    let domain = extract_host_and_path(final_url)
        .map(|(h, _)| h)
        .unwrap_or_default();
    let mut data = LinkPreviewData {
        url: orig_url.to_string(),
        final_url: final_url.to_string(),
        platform: "web".to_string(),
        card_type: "web_snapshot".to_string(),
        site_name: domain.clone(),
        domain: domain.clone(),
        ..Default::default()
    };

    let final_owned = final_url.to_string();
    let html_meta = tokio::task::spawn_blocking(move || {
        curl_fetch_text(&final_owned, None, 512 * 1024).map(|html| extract_html_meta(&html))
    })
    .await
    .ok()
    .flatten();

    let mut fallback_og_img = String::new();
    if let Some(meta) = html_meta {
        data.title = truncate_chars(&meta.title, 100);
        data.description = truncate_chars(&meta.description, 150);
        if !meta.site_name.is_empty() {
            data.site_name = meta.site_name;
        }
        if !meta.image.is_empty() {
            fallback_og_img = normalize_remote_url(&meta.image, final_url);
        }
    }

    if let Ok(_snap_permit) = snapshot_semaphore().acquire().await {
        let snap_url = final_url.to_string();
        let snap_img = tokio::task::spawn_blocking(move || capture_webpage_snapshot(&snap_url))
            .await
            .unwrap_or_default();
        if !snap_img.is_empty() {
            data.cover_image = snap_img;
            data.extra_meta
                .insert("snapshot".to_string(), "1".to_string());
        }
    }

    if data.cover_image.is_empty() && !fallback_og_img.is_empty() {
        let ref_url = final_url.to_string();
        let cached = tokio::task::spawn_blocking(move || {
            cache_remote_image(&fallback_og_img, Some(&ref_url))
        })
        .await
        .unwrap_or_default();
        if !cached.is_empty() {
            data.cover_image = cached;
        }
    }

    if data.title.is_empty() {
        data.title = data.domain.clone();
    }
    data
}
