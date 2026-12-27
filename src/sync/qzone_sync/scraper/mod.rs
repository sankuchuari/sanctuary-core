//! QQ 空间说说、日志、相册的 CDP 页面采集与 JSONP API 抓取逻辑。

mod albums;
mod diaries;
mod moments;

pub(super) use albums::scrape_albums;
pub(super) use diaries::scrape_diaries;
pub(super) use moments::scrape_moments;

use super::browser::*;
use super::media::MEDIA_UA;
use super::*;

const PARSE_CN_TS_JS: &str = r#"
function parseQzoneTs(raw) {
  const s = (raw || '').replace(/\s+/g, ' ').trim();
  if (!s) return 0;
  let m = s.match(/(\d{4})年(\d{1,2})月(\d{1,2})日(?:\s*(\d{1,2}):(\d{2}))?/);
  if (m) {
    const dt = `${m[1]}-${String(m[2]).padStart(2,'0')}-${String(m[3]).padStart(2,'0')}T${String(m[4]||'0').padStart(2,'0')}:${m[5]||'00'}:00+08:00`;
    const t = Math.floor(Date.parse(dt) / 1000);
    return Number.isFinite(t) ? t : 0;
  }
  m = s.match(/(\d{4})[-/](\d{1,2})[-/](\d{1,2})(?:\s*(\d{1,2}):(\d{2}))?/);
  if (m) {
    const dt = `${m[1]}-${String(m[2]).padStart(2,'0')}-${String(m[3]).padStart(2,'0')}T${String(m[4]||'0').padStart(2,'0')}:${m[5]||'00'}:00+08:00`;
    const t = Math.floor(Date.parse(dt) / 1000);
    return Number.isFinite(t) ? t : 0;
  }
  const nowCn = new Date(Date.now() + 8 * 3600 * 1000);
  const year = nowCn.getUTCFullYear();
  m = s.match(/(\d{1,2})月(\d{1,2})日(?:\s*(\d{1,2}):(\d{2}))?/);
  if (m) {
    const dt = `${year}-${String(m[1]).padStart(2,'0')}-${String(m[2]).padStart(2,'0')}T${String(m[3]||'0').padStart(2,'0')}:${m[4]||'00'}:00+08:00`;
    const t = Math.floor(Date.parse(dt) / 1000);
    return Number.isFinite(t) ? t : 0;
  }
  if (/今天|刚刚|分钟前|小时前/.test(s)) {
    const hm = s.match(/(\d{1,2}):(\d{2})/);
    if (hm) {
      const mo = String(nowCn.getUTCMonth() + 1).padStart(2, '0');
      const da = String(nowCn.getUTCDate()).padStart(2, '0');
      const t = Math.floor(Date.parse(`${year}-${mo}-${da}T${String(hm[1]).padStart(2,'0')}:${hm[2]}:00+08:00`) / 1000);
      return Number.isFinite(t) ? t : 0;
    }
    return Math.floor(Date.now() / 1000);
  }
  if (/昨天/.test(s)) {
    const yCn = new Date(Date.now() + (8 - 24) * 3600 * 1000);
    const hm = s.match(/(\d{1,2}):(\d{2})/);
    const y = yCn.getUTCFullYear();
    const mo = String(yCn.getUTCMonth() + 1).padStart(2, '0');
    const da = String(yCn.getUTCDate()).padStart(2, '0');
    const t = Math.floor(Date.parse(`${y}-${mo}-${da}T${String(hm ? hm[1] : '0').padStart(2,'0')}:${hm ? hm[2] : '00'}:00+08:00`) / 1000);
    return Number.isFinite(t) ? t : 0;
  }
  return 0;
}
function isUsefulMediaUrl(u) {
  if (!u || typeof u !== 'string') return false;
  if (u.startsWith('//')) u = 'https:' + u;
  if (!/^https?:\/\//.test(u)) return false;
  if (/qzonestyle\.gtimg\.cn|\/face\/|emoji|qlogo\.cn|vip_icon|icon_|\/ac\/b\.gif|blank\.gif|spacer\.gif|pic-none\.png/i.test(u)) return false;
  return true;
}
function normMediaUrl(u) {
  if (!u) return '';
  return u.startsWith('//') ? 'https:' + u : u;
}
"#;


#[allow(dead_code)]
const QZONE_API_HELPERS_JS: &str = r#"
function getQzoneCookie(name) {
  const m = document.cookie.match(new RegExp('(?:^|;\\s*)' + name + '=([^;]*)'));
  return m ? decodeURIComponent(m[1]) : '';
}
function calcGtk(skey) {
  let h = 5381;
  for (let i = 0; i < skey.length; i++) h += (h << 5) + skey.charCodeAt(i);
  return h & 0x7fffffff;
}
function parseJsonp(txt) {
  const s = (txt || '').trim();
  const l = s.indexOf('('), r = s.lastIndexOf(')');
  if (l >= 0 && r > l) return JSON.parse(s.slice(l + 1, r));
  return JSON.parse(s);
}
"#;

fn extract_cookie_value(cookie_header: &str, name: &str) -> Option<String> {
    let prefix = format!("{}=", name);
    for part in cookie_header.split(';') {
        let trimmed = part.trim();
        if let Some(val) = trimmed.strip_prefix(&prefix) {
            let v = val.trim();
            if !v.is_empty() {
                return Some(v.to_string());
            }
        }
    }
    None
}

fn calc_qzone_gtk(skey: &str) -> u32 {
    let mut h: u32 = 5381;
    for b in skey.bytes() {
        h = h.wrapping_add((h << 5).wrapping_add(b as u32));
    }
    h & 0x7fff_ffff
}

fn parse_jsonp_value(raw: &str) -> Result<Value, String> {
    let s = raw.trim();
    if let (Some(l), Some(r)) = (s.find('('), s.rfind(')'))
        && r > l {
            return serde_json::from_str(&s[l + 1..r]).map_err(|e| e.to_string());
        }
    serde_json::from_str(s).map_err(|e| e.to_string())
}

async fn fetch_qzone_api_jsonp(
    url: &str,
    referer: &str,
    cookie_header: &str,
) -> Result<Value, String> {
    let url_owned = url.to_string();
    let referer_arg = format!("{}/", referer.trim_end_matches('/'));
    let cookie_owned = cookie_header.to_string();
    let raw = tokio::task::spawn_blocking(move || {
        let mut cmd = crate::core::new_background_command("curl");
        cmd.args([
            "-fsSL",
            "--max-time",
            "20",
            "-A",
            MEDIA_UA,
            "-e",
            &referer_arg,
            "-H",
            &format!("Referer: {}", referer_arg),
        ]);
        if !cookie_owned.is_empty() {
            cmd.args(["-H", &format!("Cookie: {}", cookie_owned)]);
        }
        cmd.arg(&url_owned);
        let out = cmd.output().map_err(|e| format!("curl exec: {}", e))?;
        if !out.status.success() {
            return Err(format!(
                "curl status {}: {}",
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    parse_jsonp_value(&raw)
}

/// 使用与 QzonePhoto 同源的 QQ 空间官方接口拉取说说（Rust 侧 curl 直调，绕过 aegis.min.js 对 window.fetch 的拦截）
pub(crate) struct ScrapeResult {
    pub(crate) items: Vec<Value>,
    pub(super) via_api: bool,
    pub(crate) complete_scan: bool,
}


#[derive(Debug, Clone)]
pub(crate) struct MediaAlbumItem {
    pub(crate) url: String,
    pub(crate) is_video: bool,
    pub(super) upload_ts: i64,
    pub(super) shoot_ts: i64,
}

impl MediaAlbumItem {
    pub(super) fn ref_ts(&self) -> i64 {
        if self.upload_ts > 0 {
            self.upload_ts
        } else {
            self.shoot_ts
        }
    }
}

fn parse_qzone_api_ts(val: Option<&Value>) -> i64 {
    let Some(v) = val else { return 0 };
    if let Some(n) = v.as_i64() {
        return n;
    }
    if let Some(s) = v.as_str() {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return 0;
        }
        if let Ok(n) = trimmed.parse::<i64>() {
            return n;
        }
        use chrono::TimeZone;
        if let Ok(ndt) = chrono::NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S")
            && let Some(offset) = chrono::FixedOffset::east_opt(8 * 3600)
                && let Some(dt) = offset.from_local_datetime(&ndt).single() {
                    return dt.timestamp();
                }
        if let Ok(nd) = chrono::NaiveDate::parse_from_str(trimmed, "%Y-%m-%d")
            && let Some(ndt) = nd.and_hms_opt(0, 0, 0)
                && let Some(offset) = chrono::FixedOffset::east_opt(8 * 3600)
                    && let Some(dt) = offset.from_local_datetime(&ndt).single() {
                        return dt.timestamp();
                    }
    }
    0
}

pub(super) fn pick_matching_album_indices(
    items: &[MediaAlbumItem],
    used: &std::collections::HashSet<usize>,
    target_ts: i64,
    want_video: bool,
    max_window_secs: i64,
    max_count: usize,
) -> Vec<usize> {
    if target_ts <= 0 || items.is_empty() || max_count == 0 {
        return Vec::new();
    }
    let windows: &[i64] = if max_window_secs <= 600 {
        &[600]
    } else if max_window_secs <= 3600 {
        &[600, 3600]
    } else {
        &[600, 3600, max_window_secs]
    };

    for &win in windows {
        let mut cands: Vec<(i64, usize)> = items
            .iter()
            .enumerate()
            .filter(|(idx, it)| !used.contains(idx) && it.is_video == want_video && it.ref_ts() > 0)
            .filter_map(|(idx, it)| {
                let diff = (it.ref_ts() - target_ts).abs();
                if diff <= win { Some((diff, idx)) } else { None }
            })
            .collect();
        if !cands.is_empty() {
            cands.sort_by_key(|&(diff, idx)| (diff, idx));
            return cands
                .into_iter()
                .take(max_count)
                .map(|(_, idx)| idx)
                .collect();
        }
    }
    Vec::new()
}

pub(super) fn pick_best_album_item(
    items: &[MediaAlbumItem],
    used: &std::collections::HashSet<usize>,
    target_ts: i64,
    want_video: bool,
    max_window_secs: i64,
) -> Option<usize> {
    pick_matching_album_indices(items, used, target_ts, want_video, max_window_secs, 1)
        .into_iter()
        .next()
}

/// 从 setting.json 指定的私密相册（如「说说和日志相册」）中读取全部照片/视频及上传时间，用于补齐说说与日志媒体
pub(super) async fn fetch_private_media_album_items(
    cdp: &mut CdpClient,
    base_url: &str,
    qq: &str,
    album_name: &str,
) -> Result<Vec<MediaAlbumItem>, String> {
    let target_name = album_name.trim();
    if target_name.is_empty() {
        return Ok(Vec::new());
    }
    let cookie_header = cdp.get_cookie_header(base_url).await;
    let skey = extract_cookie_value(&cookie_header, "p_skey")
        .or_else(|| extract_cookie_value(&cookie_header, "skey"))
        .or_else(|| extract_cookie_value(&cookie_header, "rv2"))
        .ok_or_else(|| "missing p_skey/skey cookie".to_string())?;
    let gtk = calc_qzone_gtk(&skey);
    let uin = qq.trim();
    let base = base_url.trim_end_matches('/');

    let t = chrono::Utc::now()
        .timestamp_millis()
        .rem_euclid(1_000_000_000);
    let list_url = format!(
        "{}/proxy/domain/photo.qzone.qq.com/fcgi-bin/fcg_list_album_v3?g_tk={}&callback=shine0_Callback&t={}&hostUin={}&uin={}&appid=4&inCharset=utf-8&outCharset=utf-8&source=qzone&plat=qzone&format=jsonp&notice=0&filter=1&handset=4&pageNumModeSort=40&pageNumModeClass=15&needUserInfo=1&idcNum=4&callbackFun=shine0",
        base, gtk, t, uin, uin
    );
    let list_data = fetch_qzone_api_jsonp(&list_url, base, &cookie_header).await?;
    let raw_albums = list_data
        .get("data")
        .and_then(|d| {
            d.get("albumListModeSort")
                .or_else(|| d.get("albumList"))
                .and_then(|v| v.as_array())
        })
        .cloned()
        .unwrap_or_default();

    let mut matched_id = String::new();
    let mut all_names = Vec::new();
    for alb in &raw_albums {
        let name = alb
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        let id = alb.get("id").and_then(|v| v.as_str()).unwrap_or("").trim();
        if !name.is_empty() {
            all_names.push(name.to_string());
        }
        if name == target_name && !id.is_empty() {
            matched_id = id.to_string();
            break;
        }
    }
    if matched_id.is_empty() {
        eprintln!(
            "[QZone Sync] 未找到私密媒体相册「{}」（可在 setting.json 的 qzone_media_album_name 中修改），当前可见相册列表: {:?}",
            target_name, all_names
        );
        return Ok(Vec::new());
    }

    let mut out = Vec::new();
    let mut page_start = 0usize;
    let page_num = 100usize;
    loop {
        let pt = chrono::Utc::now()
            .timestamp_millis()
            .rem_euclid(1_000_000_000);
        let p_url = format!(
            "{}/proxy/domain/photo.qzone.qq.com/fcgi-bin/cgi_list_photo?g_tk={}&callback=shine0_Callback&t={}&mode=0&idcNum=4&hostUin={}&topicId={}&noTopic=0&uin={}&pageStart={}&pageNum={}&skipCmtCount=0&singleurl=1&batchId=&notice=0&appid=4&inCharset=utf-8&outCharset=utf-8&source=qzone&plat=qzone&outstyle=json&format=jsonp&json_esc=1&callbackFun=shine0",
            base, gtk, pt, uin, matched_id, uin, page_start, page_num
        );
        let Ok(pd) = fetch_qzone_api_jsonp(&p_url, base, &cookie_header).await else {
            break;
        };
        let photos = pd
            .get("data")
            .and_then(|d| d.get("photoList"))
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        if photos.is_empty() {
            break;
        }
        for p in &photos {
            let upload_ts = parse_qzone_api_ts(p.get("uploadtime"));
            let shoot_ts = parse_qzone_api_ts(p.get("rawshoottime").or_else(|| p.get("shoottime")));
            let is_vid = p.get("is_video").and_then(|v| v.as_i64()).unwrap_or(0) == 1
                || p.get("is_video").and_then(|v| v.as_bool()).unwrap_or(false)
                || p.get("phototype").and_then(|v| v.as_str()) == Some("video")
                || p.get("video_info").is_some();
            if is_vid {
                let mut v_url = p
                    .get("video_info")
                    .and_then(|vi| {
                        ["video_url", "url", "play_url", "org_url"]
                            .iter()
                            .find_map(|k| {
                                vi.get(*k)
                                    .and_then(|v| v.as_str())
                                    .filter(|s| !s.trim().is_empty())
                            })
                    })
                    .or_else(|| {
                        ["video_url", "video_play_url", "raw_video_url"]
                            .iter()
                            .find_map(|k| {
                                p.get(*k)
                                    .and_then(|v| v.as_str())
                                    .filter(|s| !s.trim().is_empty())
                            })
                    })
                    .unwrap_or("")
                    .to_string();
                if v_url.is_empty() {
                    let pic_key = ["lloc", "sloc"]
                        .iter()
                        .find_map(|k| {
                            p.get(*k)
                                .and_then(|v| v.as_str())
                                .filter(|s| !s.trim().is_empty())
                        })
                        .unwrap_or("");
                    if !pic_key.is_empty() {
                        let ft = chrono::Utc::now()
                            .timestamp_millis()
                            .rem_euclid(1_000_000_000);
                        let fv_url = format!(
                            "{}/proxy/domain/photo.qzone.qq.com/fcgi-bin/cgi_floatview_photo_list_v2?g_tk={}&t={}&topicId={}&picKey={}&shootTime=&cmtOrder=1&fupdate=1&plat=qzone&source=qzone&cmtNum=0&likeNum=0&inCharset=utf-8&outCharset=utf-8&callbackFun=viewer&offset=0&number=1&appid=4&isFirst=1&hostUin={}&uin={}&format=jsonp",
                            base, gtk, ft, matched_id, pic_key, uin, uin
                        );
                        if let Ok(fv) = fetch_qzone_api_jsonp(&fv_url, base, &cookie_header).await
                            && let Some(fp_list) = fv
                                .get("data")
                                .and_then(|d| d.get("photos"))
                                .and_then(|v| v.as_array())
                            {
                                let target = fp_list
                                    .iter()
                                    .find(|fp| {
                                        fp.get("lloc").and_then(|v| v.as_str()) == Some(pic_key)
                                            || fp.get("sloc").and_then(|v| v.as_str())
                                                == Some(pic_key)
                                    })
                                    .or_else(|| fp_list.first());
                                if let Some(fp) = target
                                    && let Some(found_v) = fp.get("video_info").and_then(|vi| {
                                        ["video_url", "url", "play_url", "org_url"].iter().find_map(
                                            |k| {
                                                vi.get(*k)
                                                    .and_then(|v| v.as_str())
                                                    .filter(|s| !s.trim().is_empty())
                                            },
                                        )
                                    }) {
                                        v_url = found_v.to_string();
                                    }
                            }
                    }
                }
                if !v_url.is_empty() {
                    let u = if v_url.starts_with("//") {
                        format!("https:{}", v_url)
                    } else {
                        v_url
                    };
                    out.push(MediaAlbumItem {
                        url: u,
                        is_video: true,
                        upload_ts,
                        shoot_ts,
                    });
                    continue;
                }
            }
            let img_url = ["raw", "origin_url", "url", "pre"]
                .iter()
                .find_map(|k| {
                    p.get(*k)
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                })
                .unwrap_or("");
            if !img_url.is_empty() {
                let u = if img_url.starts_with("//") {
                    format!("https:{}", img_url)
                } else {
                    img_url.to_string()
                };
                out.push(MediaAlbumItem {
                    url: u,
                    is_video: false,
                    upload_ts,
                    shoot_ts,
                });
            }
        }
        let total_in_album = pd
            .get("data")
            .and_then(|d| d.get("totalInAlbum"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize;
        page_start += photos.len();
        if photos.len() < page_num || (total_in_album > 0 && page_start >= total_in_album) {
            break;
        }
    }

    println!(
        "[QZone Sync] 已索引私密媒体相册「{}」：共 {} 个媒体项（其中视频 {} 个）",
        target_name,
        out.len(),
        out.iter().filter(|x| x.is_video).count()
    );
    Ok(out)
}
