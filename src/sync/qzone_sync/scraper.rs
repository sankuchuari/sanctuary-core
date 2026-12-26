//! QQ 空间说说、日志、相册的 CDP 页面采集与 JSONP API 抓取逻辑。

use super::browser::*;
use super::media::*;
use super::url_norm::join_host;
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

async fn enrich_moments_time_from_main(
    cdp: &mut CdpClient,
    base_url: &str,
    qq: &str,
    items: &mut [Value],
) {
    let needs_time = items.iter().any(|it| {
        let ts = it.get("created_at").and_then(|v| v.as_i64()).unwrap_or(0);
        ts <= 0 || (ts + 8 * 3600).rem_euclid(86400) == 0
    });
    if !needs_time {
        return;
    }
    let main_url = format!("{}/{}/main", base_url.trim_end_matches('/'), qq.trim());
    if cdp.navigate(&main_url).await.is_err() {
        return;
    }
    let ready_js = r#"(() => {
      const docs = [document];
      document.querySelectorAll('iframe').forEach(f => { try { const d = f.contentDocument || f.contentWindow?.document; if (d) docs.push(d); } catch (_) {} });
      return docs.some(d => d.querySelectorAll('#feed_me_list li, .f-single, .feed_list > li, [data-tid]').length > 0);
    })()"#;
    let _ = cdp.wait_for_js_truthy(ready_js, 12).await;
    let _ = cdp
        .eval_js("window.scrollTo(0, document.body.scrollHeight * 0.45);")
        .await;
    tokio::time::sleep(Duration::from_millis(800)).await;

    let js = format!(
        r#"(() => {{
      {PARSE_CN_TS_JS}
      const norm = (s) => (s || '').replace(/\s+/g, '').replace(/展开查看全文|展开全文|收起/g, '');
      const out = [], seen = new Set(), docs = [document];
      document.querySelectorAll('iframe').forEach(f => {{ try {{ const d = f.contentDocument || f.contentWindow?.document; if (d) docs.push(d); }} catch (_) {{}} }});
      for (const doc of docs) {{
        doc.querySelectorAll('#feed_me_list > li, .f-single, .feed_list > li, [data-tid]').forEach(el => {{
          const tid = (el.getAttribute('data-tid') || el.getAttribute('data-fkey') || '').trim();
          const txtEl = el.querySelector('.f-info, .content, .bd .content, pre.content');
          const txt = norm(txtEl?.innerText || '').slice(0, 60);
          if (!txt && !tid) return;
          const timeNodes = Array.from(el.querySelectorAll('.info-detail, .ui-mr8.state, .f-single-head .state, .state, .goDetail, .c_tx3, time'));
          let bestTs = 0;
          for (const tn of timeNodes) {{
            const raw = (tn.innerText || tn.getAttribute('title') || '').trim();
            if (!/\d{{1,2}}:\d{{2}}/.test(raw)) continue;
            const t = parseQzoneTs(raw);
            if (t > 0 && ((t + 8 * 3600) % 86400) !== 0) {{
              bestTs = t;
              break;
            }}
          }}
          if (bestTs <= 0) {{
            const headText = (el.innerText || '').slice(0, 260);
            if (/\d{{1,2}}:\d{{2}}/.test(headText)) {{
              const t = parseQzoneTs(headText);
              if (t > 0 && ((t + 8 * 3600) % 86400) !== 0) bestTs = t;
            }}
          }}
          if (bestTs <= 0) return;
          const key = tid + '|' + txt.slice(0, 24);
          if (seen.has(key)) return;
          seen.add(key);
          out.push({{ tid, prefix: txt, created_at: bestTs }});
        }});
      }}
      return out;
    }})()"#
    );
    let Ok(Value::Array(main_items)) = cdp.eval_js(&js).await else {
        return;
    };
    if main_items.is_empty() {
        return;
    }

    let norm_txt = |s: &str| -> String {
        s.chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .replace("展开查看全文", "")
            .replace("展开全文", "")
            .replace("…", "")
            .replace("...", "")
    };

    for item in items.iter_mut() {
        let cur_ts = item.get("created_at").and_then(|v| v.as_i64()).unwrap_or(0);
        if cur_ts > 0 && (cur_ts + 8 * 3600).rem_euclid(86400) != 0 {
            continue;
        }
        let tid = item.get("tid").and_then(|v| v.as_str()).unwrap_or("");
        let content_norm = norm_txt(item.get("content").and_then(|v| v.as_str()).unwrap_or(""));
        let mut matched_ts = 0i64;
        for mi in &main_items {
            let m_tid = mi.get("tid").and_then(|v| v.as_str()).unwrap_or("");
            let m_prefix = norm_txt(mi.get("prefix").and_then(|v| v.as_str()).unwrap_or(""));
            let m_ts = mi.get("created_at").and_then(|v| v.as_i64()).unwrap_or(0);
            if m_ts <= 0 {
                continue;
            }
            if !tid.is_empty() && !m_tid.is_empty() && (tid == m_tid || m_tid.contains(tid)) {
                matched_ts = m_ts;
                break;
            }
            let c18: String = content_norm.chars().take(18).collect();
            let m18: String = m_prefix.chars().take(18).collect();
            if c18.chars().count() >= 6
                && m18.chars().count() >= 6
                && (content_norm.starts_with(&m18)
                    || m_prefix.starts_with(&c18)
                    || content_norm.contains(&m18))
            {
                matched_ts = m_ts;
                break;
            }
        }
        if matched_ts > 0 {
            if let Some(obj) = item.as_object_mut() {
                obj.insert("created_at".into(), json!(matched_ts));
            }
        }
    }
}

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
    if let (Some(l), Some(r)) = (s.find('('), s.rfind(')')) {
        if r > l {
            return serde_json::from_str(&s[l + 1..r]).map_err(|e| e.to_string());
        }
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
pub(super) struct ScrapeResult {
    pub(super) items: Vec<Value>,
    pub(super) via_api: bool,
    pub(super) complete_scan: bool,
}

#[allow(dead_code)]
async fn scrape_moments_via_api(
    cdp: &mut CdpClient,
    base_url: &str,
    qq: &str,
    max_items: i64,
    since_ts: Option<i64>,
    existing_ids: &std::collections::HashSet<String>,
    incremental: bool,
) -> Result<ScrapeResult, String> {
    let cookie_header = cdp.get_cookie_header(base_url).await;
    let skey = extract_cookie_value(&cookie_header, "p_skey")
        .or_else(|| extract_cookie_value(&cookie_header, "skey"))
        .or_else(|| extract_cookie_value(&cookie_header, "rv2"))
        .ok_or_else(|| "missing p_skey/skey cookie".to_string())?;
    let gtk = calc_qzone_gtk(&skey);
    let limit = if max_items > 0 {
        max_items as usize
    } else {
        usize::MAX
    };
    let uin = qq.trim();
    let base = base_url.trim_end_matches('/');

    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut pos = 0usize;
    let num = 20usize;
    let mut consecutive_existing_pages = 0usize;
    let mut stopped_early = false;

    while out.len() < limit {
        let api_url = format!(
            "{}/proxy/domain/taotao.qq.com/cgi-bin/emotion_cgi_msglist_v6?uin={}&ftype=0&sort=0&pos={}&num={}&replynum=0&g_tk={}&callback=_preloadCallback&code_version=1&format=jsonp&need_private_comment=0",
            base, uin, pos, num, gtk
        );
        let data = fetch_qzone_api_jsonp(&api_url, base, &cookie_header).await?;
        if let Some(code) = data.get("code").and_then(|v| v.as_i64()) {
            if code != 0 {
                let msg = data.get("message").and_then(|v| v.as_str()).unwrap_or("");
                return Err(format!("code {} {}", code, msg));
            }
        }
        let total = data.get("total").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let Some(list) = data.get("msglist").and_then(|v| v.as_array()) else {
            break;
        };
        if list.is_empty() {
            break;
        }
        let mut hit_old = false;
        let mut page_newer = 0usize;
        let mut page_valid = 0usize;
        let mut page_new = 0usize;
        for m in list {
            let tid = m.get("tid").and_then(|v| v.as_str()).unwrap_or("").trim();
            let content = m
                .get("content")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            let created_at = m.get("created_time").and_then(|v| v.as_i64()).unwrap_or(0);
            if let Some(min_ts) = since_ts {
                if created_at > 0 && created_at < min_ts {
                    hit_old = true;
                    continue;
                }
            }
            page_newer += 1;
            if tid.is_empty() || seen.contains(tid) {
                continue;
            }
            if m.get("secret").and_then(|v| v.as_i64()).unwrap_or(0) == 1 {
                continue;
            }
            seen.insert(tid.to_string());
            page_valid += 1;
            if !existing_ids.contains(tid) {
                page_new += 1;
            }

            let mut media = Vec::new();
            let mut mseen = std::collections::HashSet::new();
            let mut push_m = |raw: &str, is_vid: bool| {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return;
                }
                let u = if trimmed.starts_with("//") {
                    format!("https:{}", trimmed)
                } else {
                    trimmed.to_string()
                };
                if (!u.starts_with("http://") && !u.starts_with("https://")) || mseen.contains(&u) {
                    return;
                }
                mseen.insert(u.clone());
                media.push(json!({ "url": u, "is_video": is_vid }));
            };

            if let Some(pic_list) = m.get("pic").and_then(|v| v.as_array()) {
                for p in pic_list {
                    let is_vid = p.get("is_video").and_then(|v| v.as_i64()).unwrap_or(0) == 1
                        || p.get("is_video").and_then(|v| v.as_bool()).unwrap_or(false)
                        || p.get("video_info").is_some();
                    if is_vid {
                        let v_url = p
                            .get("video_info")
                            .and_then(|vi| {
                                vi.get("video_url")
                                    .or_else(|| vi.get("url"))
                                    .and_then(|v| v.as_str())
                            })
                            .or_else(|| p.get("video_url").and_then(|v| v.as_str()))
                            .unwrap_or("");
                        if !v_url.is_empty() {
                            push_m(v_url, true);
                            continue;
                        }
                    }
                    let img_url = p
                        .get("raw")
                        .or_else(|| p.get("url3"))
                        .or_else(|| p.get("url2"))
                        .or_else(|| p.get("url1"))
                        .or_else(|| p.get("smallurl"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    push_m(img_url, false);
                }
            }
            if let Some(vids) = m.get("video").and_then(|v| v.as_array()) {
                for v in vids {
                    let v_url = v
                        .get("url3")
                        .or_else(|| v.get("video_url"))
                        .or_else(|| v.get("url"))
                        .and_then(|x| x.as_str())
                        .unwrap_or("");
                    if !v_url.is_empty() {
                        push_m(v_url, true);
                    }
                }
            }
            // 解析 QQ 空间转发/分享卡片（兼容 rt_con 对象/字符串/conlist、rt_sum、rt_pic、rt_source）
            let rt_con_val = m.get("rt_con");
            let rt_con_obj = rt_con_val.and_then(|v| v.as_object());
            let rt_con_str = rt_con_val.and_then(|v| v.as_str()).unwrap_or("").trim();
            let mut rt_text = rt_con_obj
                .and_then(|o| o.get("content").or_else(|| o.get("con")))
                .and_then(|v| v.as_str())
                .unwrap_or(rt_con_str)
                .trim()
                .to_string();
            if rt_text.is_empty() {
                if let Some(conlist) = rt_con_obj
                    .and_then(|o| o.get("conlist"))
                    .and_then(|v| v.as_array())
                {
                    let parts: Vec<&str> = conlist
                        .iter()
                        .filter_map(|item| item.get("con").and_then(|v| v.as_str()))
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .collect();
                    if !parts.is_empty() {
                        rt_text = parts.join("");
                    }
                }
            }
            if rt_text.is_empty() {
                rt_text = m
                    .get("rt_sum")
                    .or_else(|| m.get("rt_title"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
            }
            // 补充提取转发/分享卡片内的图片（rt_pic / rt_con.pic）
            let mut extra_rt_pics: Vec<serde_json::Value> = Vec::new();
            if let Some(arr) = m.get("rt_pic").and_then(|v| v.as_array()) {
                extra_rt_pics.extend(arr.iter().cloned());
            }
            if let Some(arr) = rt_con_obj
                .and_then(|o| o.get("pic"))
                .and_then(|v| v.as_array())
            {
                extra_rt_pics.extend(arr.iter().cloned());
            }
            for p in extra_rt_pics {
                let img_url = p
                    .get("raw")
                    .or_else(|| p.get("url3"))
                    .or_else(|| p.get("url2"))
                    .or_else(|| p.get("url1"))
                    .or_else(|| p.get("smallurl"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                push_m(img_url, false);
            }
            let rt_author = m
                .get("rt_uinname")
                .or_else(|| m.get("rt_source").and_then(|s| s.get("name")))
                .or_else(|| rt_con_obj.and_then(|o| o.get("nick")))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let rt_uin = m
                .get("rt_uin")
                .and_then(|v| {
                    v.as_str()
                        .map(String::from)
                        .or_else(|| v.as_i64().map(|n| n.to_string()))
                })
                .unwrap_or_default();
            let rt_tid = m
                .get("rt_tid")
                .and_then(|v| {
                    v.as_str()
                        .map(str::trim)
                        .map(String::from)
                        .or_else(|| v.as_i64().map(|n| n.to_string()))
                })
                .unwrap_or_default();
            let rt_created_at =
                parse_qzone_api_ts(m.get("rt_created_time").or_else(|| m.get("rt_createTime")));
            let pick_normalized_rt_url = |raw: &str| -> Option<String> {
                let norm = normalize_qzone_external_url(raw);
                let s = norm.trim();
                if !(s.starts_with("http://") || s.starts_with("https://")) {
                    return None;
                }
                let low = s.to_ascii_lowercase();
                if low.contains(&join_host(&["qzonestyle", "gtimg", "cn"]))
                    || low.contains(&join_host(&["qlogo", "cn"]))
                {
                    return None;
                }
                let web_qzone = join_host(&["user", "qzone", "qq", "com"]);
                if low.contains(&format!("{}/", web_qzone))
                    && !low.contains("/mood/")
                    && !low.contains("/blog/")
                {
                    return None;
                }
                Some(s.to_string())
            };
            let mut rt_url = m
                .get("rt_url")
                .or_else(|| m.get("rt_source").and_then(|s| s.get("url")))
                .or_else(|| rt_con_obj.and_then(|o| o.get("url")))
                .or_else(|| m.get("share_url"))
                .or_else(|| m.get("url"))
                .and_then(|v| v.as_str())
                .and_then(pick_normalized_rt_url)
                .unwrap_or_default();
            if rt_url.is_empty() {
                for list_opt in [
                    m.pointer("/rt_con/conlist").and_then(|v| v.as_array()),
                    m.get("conlist").and_then(|v| v.as_array()),
                ] {
                    if let Some(arr) = list_opt {
                        for item in arr {
                            if let Some(u) = item
                                .get("url")
                                .or_else(|| item.get("href"))
                                .and_then(|v| v.as_str())
                                .and_then(pick_normalized_rt_url)
                            {
                                rt_url = u;
                                break;
                            }
                        }
                    }
                    if !rt_url.is_empty() {
                        break;
                    }
                }
            }
            let is_repost = !rt_text.is_empty()
                || !rt_author.is_empty()
                || !rt_tid.is_empty()
                || !rt_url.is_empty();

            out.push(json!({
                "tid": tid,
                "content": content,
                "created_at": created_at,
                "media": media,
                "is_repost": is_repost,
                "rt_text": rt_text,
                "rt_author": rt_author,
                "rt_uin": rt_uin,
                "rt_tid": rt_tid,
                "rt_created_at": rt_created_at,
                "rt_url": rt_url
            }));
            if out.len() >= limit {
                break;
            }
        }
        if incremental {
            if page_valid > 0 && page_new == 0 {
                consecutive_existing_pages += 1;
                if consecutive_existing_pages >= 2 {
                    stopped_early = true;
                    println!(
                        "[QZone Sync] 增量模式连续 {} 页均为已同步说说，提前结束翻页（本次检查 {} 条）",
                        consecutive_existing_pages,
                        out.len()
                    );
                    break;
                }
            } else if page_new > 0 {
                consecutive_existing_pages = 0;
            }
        }
        let stop_by_old = hit_old && (pos > 0 || page_newer == 0);
        let stop_by_end = (total > 0 && pos + num >= total) || (total == 0 && list.len() < num);
        if stop_by_old || stop_by_end {
            break;
        }
        pos += num;
        if pos >= 200_000 {
            stopped_early = true;
            break;
        }
    }

    println!(
        "[QZone Sync] 官方接口成功获取 {} 条说说（{}）",
        out.len(),
        if stopped_early {
            "增量截断"
        } else {
            "完整扫描"
        }
    );
    Ok(ScrapeResult {
        items: out,
        via_api: true,
        complete_scan: !stopped_early,
    })
}

pub(super) async fn scrape_moments(
    cdp: &mut CdpClient,
    base_url: &str,
    qq: &str,
    max_items: i64,
    since_ts: Option<i64>,
    existing_ids: &std::collections::HashSet<String>,
    incremental: bool,
) -> Result<ScrapeResult, String> {
    if max_items < 0 {
        return Ok(ScrapeResult {
            items: vec![],
            via_api: true,
            complete_scan: false,
        });
    }
    // 直接从 /{qq}/1 页面进入：默认打开「个人资料」，需先点击「空间动态」标签页再读取动态流
    let feed_url = qzone_tab_url(base_url, qq, QZONE_TAB_MOMENT);
    cdp.navigate(&feed_url).await?;
    // 递归收集页面及所有多层嵌套 iframe 的 document（/1 的空间动态位于 #ttinfo -> #frameFeedList 第二层 iframe）
    const COLLECT_NESTED_DOCS_JS: &str = r#"
      const collectAllFrames = () => {
        const out = [];
        const visited = new Set();
        const walk = (doc, win, ox, oy) => {
          if (!doc || visited.has(doc)) return;
          visited.add(doc);
          out.push({ doc, win, ox, oy });
          doc.querySelectorAll('iframe').forEach(f => {
            try {
              const cw = f.contentWindow;
              const cd = f.contentDocument || cw?.document;
              if (cd) {
                const fr = f.getBoundingClientRect();
                walk(cd, cw, ox + fr.left, oy + fr.top);
              }
            } catch (_) {}
          });
        };
        walk(document, window, 0, 0);
        return out;
      };
    "#;

    let tab_ready_js = format!(
        r#"(() => {{
      {COLLECT_NESTED_DOCS_JS}
      for (const f of collectAllFrames()) {{
        if (f.doc.getElementById('feed_link')) return true;
        for (const el of f.doc.querySelectorAll('a, button, span, li')) {{
          if ((el.innerText || '').trim() === '空间动态') return true;
        }}
      }}
      return false;
    }})()"#
    );
    let _ = cdp.wait_for_js_truthy(&tab_ready_js, 12).await;
    // 优先精准点击 #ttinfo 内的 A#feed_link（「空间动态」标签）
    let click_tab_point_js = format!(
        r#"(() => {{
      {COLLECT_NESTED_DOCS_JS}
      for (const f of collectAllFrames()) {{
        const a = f.doc.getElementById('feed_link');
        if (a) {{
          try {{ a.scrollIntoView({{ block: 'center', behavior: 'instant' }}); }} catch (_) {{}}
          const r = a.getBoundingClientRect();
          if (r.width > 0 && r.height > 0) {{
            return {{ x: f.ox + r.left + r.width / 2, y: f.oy + r.top + r.height / 2 }};
          }}
          try {{ a.click(); }} catch (_) {{}}
          return {{ x: 0, y: 0 }};
        }}
      }}
      for (const f of collectAllFrames()) {{
        for (const el of f.doc.querySelectorAll('a, button, span, li')) {{
          if ((el.innerText || '').trim() === '空间动态') {{
            try {{ el.scrollIntoView({{ block: 'center', behavior: 'instant' }}); }} catch (_) {{}}
            const r = el.getBoundingClientRect();
            if (r.width > 0 && r.height > 0) {{
              return {{ x: f.ox + r.left + r.width / 2, y: f.oy + r.top + r.height / 2 }};
            }}
            try {{ el.click(); }} catch (_) {{}}
            return {{ x: 0, y: 0 }};
          }}
        }}
      }}
      return null;
    }})()"#
    );
    let clicked_tab = cdp.click_from_point_js(&click_tab_point_js).await;
    let click_tab_direct_js = format!(
        r#"(() => {{
      {COLLECT_NESTED_DOCS_JS}
      for (const f of collectAllFrames()) {{
        const tab = f.doc.getElementById('feed_tab');
        if (tab && tab.classList.contains('nowtag')) return true;
        const a = f.doc.getElementById('feed_link');
        if (a) {{ try {{ a.click(); return true; }} catch (_) {{}} }}
      }}
      for (const f of collectAllFrames()) {{
        for (const el of f.doc.querySelectorAll('a, button, span, li')) {{
          if ((el.innerText || '').trim() === '空间动态') {{
            try {{ el.click(); return true; }} catch (_) {{}}
          }}
        }}
      }}
      return false;
    }})()"#
    );
    if !clicked_tab {
        let _ = cdp.eval_js(&click_tab_direct_js).await;
    } else {
        // 若坐标点击未成功切换（例如元素被遮挡），再补一次直接 DOM click
        tokio::time::sleep(Duration::from_millis(300)).await;
        let _ = cdp.eval_js(&click_tab_direct_js).await;
    }
    tokio::time::sleep(Duration::from_millis(800)).await;
    let ready_js = format!(
        r#"(() => {{
      {COLLECT_NESTED_DOCS_JS}
      return collectAllFrames().some(f => f.doc.querySelectorAll('#feed_me_list > li, #host_home_feeds > li, li.f-single, .f-single, #msgList > li, .feed_list > li').length > 0);
    }})()"#
    );
    let _ = cdp.wait_for_js_truthy(&ready_js, 15).await;

    // 滚动加载空间动态（增量模式遇到连续已同步条目提前停止，全量模式滚动到 since_ts 或底部）
    let max_scrolls: usize = if incremental {
        6
    } else if max_items > 0 {
        ((max_items as usize) / 8 + 4).clamp(4, 40)
    } else {
        40
    };
    let mut prev_dom_count = 0usize;
    let mut stagnant_rounds = 0usize;
    let mut existing_only_rounds = 0usize;
    let mut seen_probe_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut hit_end = false;
    let mut hit_old = false;

    let probe_js = format!(
        r#"(() => {{
      {PARSE_CN_TS_JS}
      {COLLECT_NESTED_DOCS_JS}
      const ids = [];
      let oldestTs = 0;
      for (const f of collectAllFrames()) {{
        const doc = f.doc;
        const nodes = doc.querySelectorAll('#feed_me_list > li, #host_home_feeds > li, li.f-single, .f-single, #msgList > li, .feed_list > li');
        nodes.forEach(el => {{
          if (el.parentElement && el.parentElement.closest('#feed_me_list > li, #host_home_feeds > li, li.f-single, .f-single, #msgList > li, .feed_list > li')) return;
          const tid = (el.getAttribute('data-tid') || el.getAttribute('data-fkey') || el.querySelector('[data-tid]:not([data-tid=""])')?.getAttribute('data-tid') || el.querySelector('[data-fkey]:not([data-fkey=""])')?.getAttribute('data-fkey') || el.querySelector('[data-key]:not([data-key=""])')?.getAttribute('data-key') || el.id?.replace(/^fct_|^msg_|^feed_/, '') || '').trim();
          if (tid) ids.push(tid);
          const abs = parseInt(el.getAttribute('data-abstime') || el.querySelector('[data-abstime]:not([data-abstime=""])')?.getAttribute('data-abstime') || '0', 10) || 0;
          let ts = abs > 1000000000 ? abs : 0;
          if (!ts) {{
            const tn = el.querySelector('.info-detail, .ui-mr8.state, .f-single-head .state, .state, .goDetail, .c_tx3.goDetail, .info .c_tx3, time, .ft .c_tx3');
            ts = parseQzoneTs(tn?.innerText || tn?.getAttribute('title') || '');
          }}
          if (ts > 0 && (oldestTs === 0 || ts < oldestTs)) oldestTs = ts;
        }});
      }}
      return {{ total: ids.length, ids, oldest_ts: oldestTs }};
    }})()"#
    );

    let scroll_js = format!(
        r#"(() => {{
      {COLLECT_NESTED_DOCS_JS}
      for (const f of collectAllFrames()) {{
        const d = f.doc;
        try {{
          const h = Math.max(d.documentElement?.scrollHeight || 0, d.body?.scrollHeight || 0);
          if (f.win && h > 0) f.win.scrollTo(0, h);
        }} catch (_) {{}}
        d.querySelectorAll('a, button').forEach(btn => {{
          const t = (btn.innerText || '').trim();
          if (t === '查看更多' || t === '加载更多' || t === '点击查看更多') {{
            try {{ btn.click(); }} catch (_) {{}}
          }}
        }});
      }}
      return true;
    }})()"#
    );

    for round in 0..max_scrolls {
        if let Ok(val) = cdp.eval_js(&probe_js).await {
            let total = val.get("total").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let oldest_ts = val.get("oldest_ts").and_then(|v| v.as_i64()).unwrap_or(0);
            let mut round_unseen_total = 0usize;
            let mut round_new = 0usize;
            if let Some(arr) = val.get("ids").and_then(|v| v.as_array()) {
                for idv in arr {
                    if let Some(id) = idv.as_str() {
                        if seen_probe_ids.insert(id.to_string()) {
                            round_unseen_total += 1;
                            if !existing_ids.contains(id) {
                                round_new += 1;
                            }
                        }
                    }
                }
            }
            if let Some(min_ts) = since_ts {
                if oldest_ts > 0 && oldest_ts < min_ts {
                    hit_old = true;
                    break;
                }
            }
            if max_items > 0 && total >= max_items as usize {
                break;
            }
            if incremental && round == 0 && total > 0 && round_new == 0 {
                println!(
                    "[QZone Sync] 空间动态(/1)增量模式首屏 {} 条均已同步，无需向下滚动",
                    total
                );
                break;
            }
            if incremental && round >= 1 && round_unseen_total > 0 && round_new == 0 {
                existing_only_rounds += 1;
                if existing_only_rounds >= 2 {
                    println!(
                        "[QZone Sync] 空间动态(/1)增量模式连续 {} 轮均为已同步条目，提前停止滚动（已加载 {} 条）",
                        existing_only_rounds, total
                    );
                    break;
                }
            } else if round_new > 0 {
                existing_only_rounds = 0;
            }
            if total == prev_dom_count && round > 0 {
                stagnant_rounds += 1;
                if stagnant_rounds >= 3 {
                    hit_end = true;
                    break;
                }
            } else {
                stagnant_rounds = 0;
                prev_dom_count = total;
            }
        }
        let _ = cdp.eval_js(&scroll_js).await;
        tokio::time::sleep(Duration::from_millis(900)).await;
    }

    // 先展开所有“展开查看全文”，再抓取完整正文
    let expand_js = format!(
        r#"(() => {{
      {COLLECT_NESTED_DOCS_JS}
      let clicked = 0;
      for (const f of collectAllFrames()) {{
        f.doc.querySelectorAll('a, button, span').forEach(el => {{
          const t = (el.innerText || '').trim();
          if (t === '展开查看全文' || t === '展开全文') {{
            try {{ el.click(); clicked++; }} catch (_) {{}}
          }}
        }});
      }}
      return clicked;
    }})()"#
    );
    if let Ok(Value::Number(n)) = cdp.eval_js(&expand_js).await {
        if n.as_i64().unwrap_or(0) > 0 {
            tokio::time::sleep(Duration::from_millis(700)).await;
        }
    }

    let js = format!(
        r#"(() => {{
      {PARSE_CN_TS_JS}
      {COLLECT_NESTED_DOCS_JS}
      const results = [], seen = new Set();
      const docs = collectAllFrames().map(f => f.doc);
      const unesc = (s) => (s || '').replace(/\\\//g, '/').replace(/&amp;/g, '&').replace(/\\u0026/g, '&');
      const VIDEO_SEL = '.video-box, .video_box, .f-video, .video-player, .video-wrap, .js-video-box, [data-video-url], [data-mp4], [data-videourl]';
      const isVideoTile = (node) => {{
        if (!node) return false;
        // 严禁把包含多张图片的父级网格容器误判成单个视频槽位！
        const innerImgs = node.querySelectorAll ? node.querySelectorAll('img').length : 0;
        if (innerImgs > 1) return false;
        if (node.matches && node.matches(VIDEO_SEL)) return true;
        return !!(node.querySelector && node.querySelector('video, .play-btn, .icon-play, .video_play, .icon-video, [class*="video-play"], [class*="play-icon"], [class*="btn-play"]'));
      }};
      for (const doc of docs) {{
        doc.querySelectorAll('#feed_me_list > li, #host_home_feeds > li, li.f-single, .f-single, #msgList > li, .feed_list > li').forEach(el => {{
          if (el.parentElement && el.parentElement.closest('#feed_me_list > li, #host_home_feeds > li, li.f-single, .f-single, #msgList > li, .feed_list > li')) return;
          if (/仅自己可见|私密说说|部分好友可见/.test(el.innerText || '')) return;
          const idAppMatch = (el.id || '').match(/^fct_\d+_(\d+)_/);
          const appid = (el.getAttribute('data-appid') || el.querySelector('[data-appid]:not([data-appid=""])')?.getAttribute('data-appid') || (idAppMatch ? idAppMatch[1] : '') || '').trim();
          const headText = (el.querySelector('.f-single-head, .f-nick, .user-info')?.innerText || '').trim();
          if (appid === '2' || appid === '4' || appid === '334' || /上传了.*照片到|新建了相册|创建了相册|发表了日志|转载了日志/.test(headText)) return;
          const tid = (el.getAttribute('data-tid') || el.getAttribute('data-fkey') || el.querySelector('[data-tid]:not([data-tid=""])')?.getAttribute('data-tid') || el.querySelector('[data-fkey]:not([data-fkey=""])')?.getAttribute('data-fkey') || el.querySelector('[data-key]:not([data-key=""])')?.getAttribute('data-key') || el.id?.replace(/^fct_|^msg_|^feed_/, '') || '').trim();
          if (!tid || seen.has(tid)) return;
          const isDeviceTailLine = (line) => {{
            const t = (line || '').replace(/\u00a0/g, ' ').trim();
            if (!t || t.length > 64) return false;
            return /^来自\s+\S/.test(t) && !/[。，！？；]/.test(t);
          }};
          const cleanNodeText = (node) => {{
            if (!node) return '';
            const clone = node.cloneNode(true);
            clone.querySelectorAll('.phone-style, .f-single-foot, .f-detail, .f-op-detail, .info-detail, [class*="phone-style"], [class*="device"]').forEach(n => n.remove());
            return (clone.innerText || '')
              .split(/\r?\n/)
              .map(l => l.trim())
              .filter(l => l && !isDeviceTailLine(l))
              .join('\n')
              .trim();
          }};
          const explicitRtBox = el.querySelector('.f-reprint, .f-ct-forward');
          let rtBox = explicitRtBox;
          if (!rtBox) {{
            const boxes = Array.from(el.querySelectorAll('.txt-box')).filter(b =>
              !b.closest('.f-single-foot, .f-detail, .f-single-head, .f-op-wrap, .mod-comments, .comments-list')
            );
            rtBox = boxes[0] || null;
          }}
          let rt_author = '';
          let rt_text = '';
          let rt_url = '';
          let is_repost = false;
          const extractExternalUrl = (raw) => {{
            let s = (raw || '').trim();
            if (!s || s.startsWith('javascript:') || s.startsWith('#')) return '';
            if (s.startsWith('//')) s = 'https:' + s;
            if (!/^https?:\/\//i.test(s)) return '';
            try {{
              const u = new URL(s);
              const host = u.hostname.toLowerCase();
              if (host.includes('qzonestyle.gtimg.cn') || host.includes('qlogo.cn')) return '';
              if (host === 'z.qzone.com' || host === 'm.qzone.com' || host === 'z.qzone.qq.com' || host === 'rc.qzone.qq.com' || host === 'qzs.qq.com' || host === 'qzs.qzone.qq.com') return '';
              if ((host === 'c.pc.qq.com' || host.endsWith('.qzone.qq.com') || host === 'url.cn') && u.searchParams.get('url')) {{
                const inner = u.searchParams.get('url').trim();
                if (/^https?:\/\//i.test(inner)) s = inner;
              }}
              const u2 = new URL(s);
              const h2 = u2.hostname.toLowerCase();
              if (h2 === 'z.qzone.com' || h2 === 'm.qzone.com' || h2 === 'z.qzone.qq.com' || h2 === 'rc.qzone.qq.com' || h2 === 'qzs.qq.com' || h2 === 'qzs.qzone.qq.com') return '';
              if (h2 === 'user.qzone.qq.com' && !u2.pathname.includes('/mood/') && !u2.pathname.includes('/blog/')) return '';
              return s;
            }} catch (_) {{
              return '';
            }}
          }};
          const findRtUrlIn = (root) => {{
            if (!root) return '';
            const anchors = Array.from(root.querySelectorAll('a[href], [data-url], [data-href], [data-link]'));
            for (const a of anchors) {{
              if (a.closest('.phone-style, .f-single-foot, .f-detail, .info-detail, [class*="phone-style"], [class*="device"]')) continue;
              if (isDeviceTailLine(a.innerText || '')) continue;
              for (const attr of ['href', 'data-url', 'data-href', 'data-link']) {{
                const cand = extractExternalUrl(a.getAttribute(attr));
                if (cand) return cand;
              }}
            }}
            return '';
          }};
          if (rtBox) {{
            const rawAuthor = (rtBox.querySelector('.txt-box-title a, .f-nick a, .nickname')?.innerText || '').trim();
            rt_author = isDeviceTailLine(rawAuthor) ? '' : rawAuthor;
            const rtTextNode = rtBox.querySelector('.txt-box-title, .f-info, .content') || rtBox;
            rt_text = cleanNodeText(rtTextNode);
            rt_url = findRtUrlIn(rtBox);
            if (explicitRtBox && !rt_url) {{
              rt_url = findRtUrlIn(el.querySelector('.f-ct-txtimg, .f-single-content, .f-info, .f-ct-txt'));
            }}
            const hasExplicitRt = !!explicitRtBox && !!(rt_author || rt_text || rt_url);
            const hasTxtBoxRt = !explicitRtBox && !!(rt_author || rt_url || (rtBox.querySelector('.txt-box-title') && rt_text));
            if (hasExplicitRt || hasTxtBoxRt) {{
              is_repost = true;
            }} else {{
              rt_author = '';
              rt_text = '';
              rt_url = '';
              is_repost = false;
            }}
          }}
          const contentEl = el.querySelector('.f-info, .f-ct-txt, .content, .bd .content, pre.content');
          let contentRaw = '';
          if (contentEl && (!is_repost || !rtBox || !rtBox.contains(contentEl))) {{
            contentRaw = cleanNodeText(contentEl);
          }}
          const content = contentRaw.replace(/\n?\s*(展开查看全文|展开全文|收起)\s*$/g, '').trim();
          if (is_repost && !explicitRtBox && !rt_author && !rt_url && rt_text && rt_text === content) {{
            is_repost = false;
            rt_text = '';
          }}
          const absTs = parseInt(el.getAttribute('data-abstime') || el.querySelector('[data-abstime]')?.getAttribute('data-abstime') || '0', 10) || 0;
          let created_at = absTs > 1000000000 ? absTs : 0;
          if (!created_at) {{
            const timeNodes = Array.from(el.querySelectorAll('.info-detail, .ui-mr8.state, .f-single-head .state, .state, .goDetail, .c_tx3.goDetail, .info .c_tx3, time, .ft .c_tx3'));
            for (const tn of timeNodes) {{
              const raw = (tn.innerText || tn.getAttribute('title') || '').trim();
              const t = parseQzoneTs(raw);
              if (t > 0) {{
                created_at = t;
                if (((t + 8 * 3600) % 86400) !== 0) break;
              }}
            }}
          }}
          if (!created_at) {{
            created_at = parseQzoneTs((el.innerText || '').slice(0, 300));
          }}

          // 按原始 DOM 顺序收集所有图片和视频槽位，避免丢失多图或多视频
          const media = [];
          const mseen = new Set();
          const visitedContainers = new Set();
          const videoClickTasks = [];

          // 递归解包外层网格容器，拿到真正的叶子媒体项（每项至多包含 1 张图或 1 个视频）
          const collectLeafTiles = (root, out) => {{
            const kids = Array.from(root.querySelectorAll(':scope > a, :scope > li, :scope > div, :scope > span'));
            if (kids.length === 0) {{
              root.querySelectorAll('img, video').forEach(n => out.push(n));
              return;
            }}
            kids.forEach(k => {{
              const imgCnt = k.querySelectorAll('img').length;
              const vidCnt = k.querySelectorAll('video').length;
              if (imgCnt > 1 || vidCnt > 1) {{
                collectLeafTiles(k, out);
              }} else if (imgCnt === 1 || vidCnt === 1 || k.tagName === 'IMG' || k.tagName === 'VIDEO' || k.matches?.(VIDEO_SEL)) {{
                out.push(k);
              }}
            }});
          }};
          const attachContainers = el.querySelectorAll('.f-ct-txtimg, .img-attachments, .img-box, .md-pic, .pic-list, .f-single-pic, .img-list, .img-item-inherit');
          const candidates = [];
          if (attachContainers.length > 0) {{
            attachContainers.forEach(c => collectLeafTiles(c, candidates));
          }} else {{
            el.querySelectorAll('.pic-box, .photo-item, .video-box, .video_box, .f-video, .bd img, .bd video').forEach(n => candidates.push(n));
          }}

          // 给本条说说里的视频触发元素打标索引，便于逐个点击抓直链
          let triggerIdx = 0;
          candidates.forEach(node => {{
            if (visitedContainers.has(node)) return;
            // 跳过已被父级处理的节点
            let p = node.parentElement;
            while (p && p !== el) {{
              if (visitedContainers.has(p)) return;
              p = p.parentElement;
            }}
            const isVid = isVideoTile(node);
            if (isVid) {{
              visitedContainers.add(node);
              const img = node.tagName === 'IMG' ? node : node.querySelector('img');
              const cover = normMediaUrl(unesc(img?.getAttribute('data-raw') || img?.getAttribute('data-origin') || img?.getAttribute('data-ll') || img?.getAttribute('data-big') || img?.getAttribute('data-src') || img?.getAttribute('data-url') || img?.currentSrc || img?.src || ''));
              let directVid = '';
              const vEl = node.tagName === 'VIDEO' ? node : node.querySelector('video, video source');
              if (vEl) directVid = normMediaUrl(unesc(vEl.currentSrc || vEl.getAttribute('src') || vEl.getAttribute('data-src') || ''));
              if (!directVid) {{
                const attrHolder = node.matches?.('[data-video-url],[data-mp4],[data-videourl],[data-play-url],[data-video]')
                  ? node
                  : node.querySelector?.('[data-video-url],[data-mp4],[data-videourl],[data-play-url],[data-video]');
                if (attrHolder) {{
                  const cand = unesc(attrHolder.getAttribute('data-video-url') || attrHolder.getAttribute('data-mp4') || attrHolder.getAttribute('data-videourl') || attrHolder.getAttribute('data-play-url') || attrHolder.getAttribute('data-video') || '');
                  if (/^https?:\/\/|^\/\//.test(cand)) directVid = normMediaUrl(cand);
                }}
              }}
              if (!directVid) {{
                const m = unesc(node.innerHTML || '').match(/https?:\/\/[^"'\s<>)]+?(?:\.mp4[^"'\s<>)]*|ugcbsy\.qq\.com\/[^"'\s<>)]+)/i);
                if (m) directVid = normMediaUrl(m[0]);
              }}
              if (directVid && isUsefulMediaUrl(directVid) && !mseen.has(directVid)) {{
                mseen.add(directVid);
                media.push({{ url: directVid, is_video: true }});
              }} else {{
                const slotIdx = media.length;
                const myTrigger = triggerIdx++;
                node.setAttribute('data-qz-vid-trigger', tid + ':' + myTrigger);
                media.push({{ url: isUsefulMediaUrl(cover) ? cover : '', is_video: false, pending_video: true }});
                videoClickTasks.push({{ slot_idx: slotIdx, trigger_id: tid + ':' + myTrigger }});
              }}
            }} else {{
              const imgs = node.tagName === 'IMG' ? [node] : Array.from(node.querySelectorAll('img'));
              imgs.forEach(img => {{
                if (visitedContainers.has(img)) return;
                visitedContainers.add(img);
                const w = img.naturalWidth || img.width || 0;
                const h = img.naturalHeight || img.height || 0;
                if ((w > 0 && w < 40) && (h > 0 && h < 40)) return;
                const s = normMediaUrl(unesc(img.getAttribute('data-raw') || img.getAttribute('data-origin') || img.getAttribute('data-ll') || img.getAttribute('data-big') || img.getAttribute('data-src') || img.getAttribute('data-url') || img.currentSrc || img.src || ''));
                if (isUsefulMediaUrl(s) && !mseen.has(s)) {{
                  mseen.add(s);
                  media.push({{ url: s, is_video: false }});
                }}
              }});
            }}
          }});

          if (!content && media.length === 0 && !is_repost) return;
          seen.add(tid);
          results.push({{ tid, content, created_at, media, is_repost, rt_author, rt_text, rt_url, video_tasks: videoClickTasks }});
        }});
      }}
      return results;
    }})()"#
    );
    let mut items = cdp
        .eval_js(&js)
        .await?
        .as_array()
        .cloned()
        .unwrap_or_default();
    if let Some(min_ts) = since_ts {
        items.retain(|it| {
            let ts = it.get("created_at").and_then(|v| v.as_i64()).unwrap_or(0);
            ts <= 0 || ts >= min_ts
        });
    }
    if max_items > 0 {
        items.truncate(max_items as usize);
    }

    // 逐个点击视频槽位并仅替换对应槽位，保留全部其他图片和视频的原始顺序（已同步说说直接跳过，不触发视频播放请求）
    for item in items.iter_mut() {
        let tid = item
            .get("tid")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if !tid.is_empty() && existing_ids.contains(tid) {
            continue;
        }
        let tasks = item
            .get("video_tasks")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        if tasks.is_empty() {
            continue;
        }
        let mut known_urls: std::collections::HashSet<String> = std::collections::HashSet::new();
        for task in tasks {
            let Some(slot_idx) = task
                .get("slot_idx")
                .and_then(|v| v.as_u64())
                .map(|n| n as usize)
            else {
                continue;
            };
            let Some(trigger_id) = task.get("trigger_id").and_then(|v| v.as_str()) else {
                continue;
            };
            let trig_json = serde_json::to_string(trigger_id).unwrap_or_else(|_| "\"\"".into());

            // 点击前先快照当前页面及嵌套 iframe 已知的所有视频 URL，避免重复匹配前一个视频
            let snap_js = format!(
                r#"(() => {{
              {COLLECT_NESTED_DOCS_JS}
              const s = [];
              for (const f of collectAllFrames()) {{
                f.doc.querySelectorAll('video, video source').forEach(v => {{
                  const u = v.currentSrc || v.getAttribute('src') || '';
                  if (u) s.push(u.startsWith('//') ? 'https:' + u : u);
                }});
                try {{
                  f.win?.performance?.getEntriesByType('resource')?.forEach(e => {{
                    const n = e.name || '';
                    if (/\.mp4|ugcbsy\.qq\.com|video\.qq\.com.*mp4/i.test(n)) s.push(n.startsWith('//') ? 'https:' + n : n);
                  }});
                }} catch (_) {{}}
              }}
              return s;
            }})()"#
            );
            if let Ok(Value::Array(arr)) = cdp.eval_js(&snap_js).await {
                for v in arr {
                    if let Some(u) = v.as_str() {
                        known_urls.insert(u.to_string());
                    }
                }
            }

            let point_js = format!(
                r#"(() => {{
                  {COLLECT_NESTED_DOCS_JS}
                  const id = {trig_json};
                  for (const t of collectAllFrames()) {{
                    const el = t.doc.querySelector(`[data-qz-vid-trigger="${{id}}"]`);
                    if (el) {{
                      const btn = el.querySelector('.play-btn, .icon-play, .video_play, [class*="video-play"], [class*="play-icon"], [class*="btn-play"]') || el;
                      try {{ btn.scrollIntoView({{ block: 'center', behavior: 'instant' }}); }} catch (_) {{}}
                      const r = btn.getBoundingClientRect();
                      if (r.width > 0 && r.height > 0) {{
                        return {{ x: t.ox + r.left + r.width / 2, y: t.oy + r.top + r.height / 2 }};
                      }}
                      btn.click();
                      return {{ x: 0, y: 0 }};
                    }}
                  }}
                  return null;
                }})()"#
            );
            if !cdp.click_from_point_js(&point_js).await {
                continue;
            }

            let mut captured = String::new();
            for _ in 0..8 {
                tokio::time::sleep(Duration::from_millis(350)).await;
                if let Ok(Value::Array(arr)) = cdp.eval_js(&snap_js).await {
                    for v in arr {
                        if let Some(u) = v.as_str() {
                            if u.starts_with("http") && !known_urls.contains(u) {
                                captured = u.to_string();
                                known_urls.insert(u.to_string());
                                break;
                            }
                        }
                    }
                }
                if !captured.is_empty() {
                    break;
                }
            }

            // 关闭可能弹出的视频浮层
            let close_dialog_js = format!(
                r#"(() => {{
              {COLLECT_NESTED_DOCS_JS}
              for (const f of collectAllFrames()) {{
                f.doc.querySelectorAll('video').forEach(v => {{ try {{ v.pause(); }} catch (_) {{}} }});
                const closeBtn = f.doc.querySelector('.qz_dialog_layer_close, .ui_dialog_close, .close-btn, .dialog-close, button[aria-label="关闭"], .j-pl-close');
                if (closeBtn) {{ try {{ closeBtn.click(); }} catch (_) {{}} }}
              }}
            }})()"#
            );
            let _ = cdp.eval_js(&close_dialog_js).await;

            if !captured.is_empty() {
                if let Some(media_arr) = item.get_mut("media").and_then(|v| v.as_array_mut()) {
                    if slot_idx < media_arr.len() {
                        media_arr[slot_idx] = json!({ "url": captured, "is_video": true });
                    } else {
                        media_arr.push(json!({ "url": captured, "is_video": true }));
                    }
                }
            }
        }
    }

    // 仅当存在「新增说说」缺少精确时分时，才跳转到 /main 补齐（避免无新增时多访问一次 /main）
    let has_new_needing_time = items.iter().any(|it| {
        let tid = it.get("tid").and_then(|v| v.as_str()).unwrap_or("").trim();
        if !tid.is_empty() && existing_ids.contains(tid) {
            return false;
        }
        let ts = it.get("created_at").and_then(|v| v.as_i64()).unwrap_or(0);
        ts <= 0 || (ts + 8 * 3600).rem_euclid(86400) == 0
    });
    if has_new_needing_time {
        enrich_moments_time_from_main(cdp, base_url, qq, &mut items).await;
    }
    let complete_scan = hit_end || hit_old;
    println!(
        "[QZone Sync] 从空间动态(/{})获取 {} 条说说（{}）",
        QZONE_TAB_MOMENT,
        items.len(),
        if complete_scan {
            "完整扫描"
        } else {
            "增量/截断"
        }
    );
    Ok(ScrapeResult {
        items,
        via_api: false,
        complete_scan,
    })
}

pub(super) async fn scrape_diaries(
    cdp: &mut CdpClient,
    base_url: &str,
    qq: &str,
    max_items: i64,
    since_ts: Option<i64>,
    existing_diary_ids: &std::collections::HashSet<String>,
) -> Result<Vec<Value>, String> {
    if max_items < 0 {
        return Ok(vec![]);
    }
    cdp.navigate(&qzone_tab_url(base_url, qq, QZONE_TAB_DIARY))
        .await?;
    let ready_js = r#"(() => {
      const docs = [document];
      document.querySelectorAll('iframe').forEach(f => { try { const d = f.contentDocument || f.contentWindow?.document; if (d) docs.push(d); } catch (_) {} });
      return docs.some(d => d.querySelectorAll('a[href*="/blog/"], #listArea a, .list_tit a').length > 0);
    })()"#;
    let _ = cdp.wait_for_js_truthy(ready_js, 15).await;

    let js = format!(
        r#"(() => {{
      {PARSE_CN_TS_JS}
      const results = [], seen = new Set(), docs = [document];
      document.querySelectorAll('iframe').forEach(f => {{ try {{ const d = f.contentDocument || f.contentWindow?.document; if (d) docs.push(d); }} catch (_) {{}} }});
      for (const doc of docs) {{
        doc.querySelectorAll('a[href*="/blog/"]').forEach(a => {{
          const href = a.getAttribute('href') || a.href || '';
          const m = href.match(/\/blog\/(\d+)/);
          if (!m || seen.has(m[1])) return;
          const row = a.closest('li, tr, .list_item, .mod_wrap, .list_tit, p');
          const rowText = (row?.innerText || '').trim();
          const hasLock = !!(row && row.querySelector('.icon-lock, .i_lock, [class*="lock"], img[src*="lock"], [title*="私密"], [title*="加密"], [title*="仅自己"], [alt*="私密"], [alt*="加密"]'));
          if (hasLock || /私密|仅自己可见|草稿|加密/.test(rowText)) return;
          const rawTitle = (a.getAttribute('title') || a.innerText || '').trim();
          const title = rawTitle.replace(/\s*--\s*(?:发表于|编辑于).*$/g, '').replace(/\s*(?:发表于|编辑于)\s*\d{{4}}.*$/g, '').trim() || '无题日志';
          const fullUrl = href.startsWith('http') ? href : `https://user.qzone.qq.com/{qq}/blog/${{m[1]}}`;
          const created_at = parseQzoneTs(rawTitle) || parseQzoneTs(rowText);
          seen.add(m[1]);
          results.push({{ id: m[1], url: fullUrl, title, html: '', created_at }});
        }});
      }}
      return results;
    }})()"#
    );
    let mut items = cdp
        .eval_js(&js)
        .await?
        .as_array()
        .cloned()
        .unwrap_or_default();
    println!(
        "[QZone Sync] 在 /{} 目录发现 {} 篇公开日志链接",
        QZONE_TAB_DIARY,
        items.len()
    );

    if let Some(min_ts) = since_ts {
        items.retain(|it| {
            let ts = it.get("created_at").and_then(|v| v.as_i64()).unwrap_or(0);
            ts <= 0 || ts >= min_ts
        });
    }
    if max_items > 0 {
        items.truncate(max_items as usize);
    }

    let mut out = Vec::with_capacity(items.len());
    for mut item in items {
        let Some(bid) = item.get("id").and_then(|v| v.as_str()).map(String::from) else {
            continue;
        };
        if existing_diary_ids.contains(&bid) {
            if let Some(obj) = item.as_object_mut() {
                obj.insert("skipped_existing".into(), json!(true));
            }
            out.push(item);
            continue;
        }
        let detail_url = item
            .get("url")
            .and_then(|v| v.as_str())
            .filter(|u| u.starts_with("http"))
            .map(String::from)
            .unwrap_or_else(|| {
                format!(
                    "{}/{}/blog/{}",
                    base_url.trim_end_matches('/'),
                    qq.trim(),
                    bid
                )
            });

        if cdp.navigate(&detail_url).await.is_ok() {
            let body_ready_js = r#"(() => {
              const docs = [document];
              document.querySelectorAll('iframe').forEach(f => { try { const d = f.contentDocument || f.contentWindow?.document; if (d) docs.push(d); } catch (_) {} });
              return docs.some(d => {
                const el = d.querySelector('#blogDetailDiv, .blog_details_2012, .blog_content, .article_content');
                return !!(el && (el.innerHTML || '').trim().length > 0);
              });
            })()"#;
            let _ = cdp.wait_for_js_truthy(body_ready_js, 15).await;

            let body_js = format!(
                r#"(() => {{
              {PARSE_CN_TS_JS}
              const docs = [document];
              document.querySelectorAll('iframe').forEach(f => {{ try {{ const d = f.contentDocument || f.contentWindow?.document; if (d) docs.push(d); }} catch (_) {{}} }});
              for (const doc of docs) {{
                const div = doc.querySelector('#blogDetailDiv, .blog_details_2012, .blog_content, .article_content');
                if (div) {{
                  const clone = div.cloneNode(true);
                  clone.querySelectorAll('script, style').forEach(n => n.remove());
                  const titleEl = doc.querySelector('#blogTitle, .blog_tit_detail h1, .blog_title h1, .blog_tit_detail .title');
                  const pubEl = doc.querySelector('#pubTime, .blog_tit_detail .c_tx3, .blog_title .c_tx3, .blog_tit_detail, .blog_title');
                  const rawDetailTitle = (titleEl?.innerText || '').trim();
                  const cleanDetailTitle = rawDetailTitle.replace(/\s*--\s*(?:发表于|编辑于).*$/g, '').replace(/\s*(?:发表于|编辑于)\s*\d{{4}}.*$/g, '').trim();
                  const ts = parseQzoneTs(pubEl?.innerText || '') || parseQzoneTs(rawDetailTitle) || parseQzoneTs((doc.body?.innerText || '').slice(0, 600));
                  return {{
                    html: (clone.innerHTML || '').trim(),
                    title: cleanDetailTitle,
                    created_at: ts
                  }};
                }}
              }}
              return {{ html: '', title: '', created_at: 0 }};
            }})()"#
            );
            if let Ok(val) = cdp.eval_js(&body_js).await {
                if let Some(obj) = item.as_object_mut() {
                    if let Some(html) = val.get("html").and_then(|v| v.as_str()) {
                        obj.insert("html".into(), json!(html));
                    }
                    if let Some(t) = val.get("title").and_then(|v| v.as_str()) {
                        if !t.is_empty() {
                            obj.insert("title".into(), json!(t));
                        }
                    }
                    let detail_ts = val.get("created_at").and_then(|v| v.as_i64()).unwrap_or(0);
                    if detail_ts > 0 {
                        obj.insert("created_at".into(), json!(detail_ts));
                    }
                }
            }
        }
        let html_len = item
            .get("html")
            .and_then(|v| v.as_str())
            .map(|s| s.len())
            .unwrap_or(0);
        if html_len == 0 {
            eprintln!(
                "[QZone Sync] 日志 {} ({}) 未解析到正文内容",
                bid, detail_url
            );
        }
        if let Some(min_ts) = since_ts {
            let ts = item.get("created_at").and_then(|v| v.as_i64()).unwrap_or(0);
            if ts > 0 && ts < min_ts {
                continue;
            }
        }
        out.push(item);
    }
    Ok(out)
}

/// 使用与 QzonePhoto (11273/QzonePhoto) 同源的 QQ 空间官方接口拉取相册列表、完整简介、原图 URL 与视频直链（Rust 侧 curl 直调）
async fn scrape_albums_via_api(
    cdp: &mut CdpClient,
    base_url: &str,
    qq: &str,
    max_items: i64,
    since_ts: Option<i64>,
    pool: &SqlitePool,
    existing_album_ids: &std::collections::HashSet<String>,
) -> Result<ScrapeResult, String> {
    let cookie_header = cdp.get_cookie_header(base_url).await;
    let skey = extract_cookie_value(&cookie_header, "p_skey")
        .or_else(|| extract_cookie_value(&cookie_header, "skey"))
        .or_else(|| extract_cookie_value(&cookie_header, "rv2"))
        .ok_or_else(|| "missing p_skey/skey cookie".to_string())?;
    let gtk = calc_qzone_gtk(&skey);
    let limit = if max_items > 0 {
        max_items as usize
    } else {
        usize::MAX
    };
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
    if let Some(code) = list_data.get("code").and_then(|v| v.as_i64()) {
        if code != 0 {
            return Err(format!("album list code {}", code));
        }
    }
    let raw_albums = list_data
        .get("data")
        .and_then(|d| {
            d.get("albumListModeSort")
                .or_else(|| d.get("albumList"))
                .and_then(|v| v.as_array())
        })
        .cloned()
        .unwrap_or_default();

    let mut out = Vec::new();
    for alb in raw_albums {
        if out.len() >= limit {
            break;
        }
        // 仅同步公开相册（priv === 1）
        if let Some(priv_val) = alb.get("priv").and_then(|v| v.as_i64()) {
            if priv_val != 1 {
                continue;
            }
        }
        let id = alb.get("id").and_then(|v| v.as_str()).unwrap_or("").trim();
        if id.is_empty() {
            continue;
        }
        let name = alb
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("QQ空间相册")
            .trim();
        let desc = alb
            .get("desc")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        let created_at = alb
            .get("createtime")
            .or_else(|| alb.get("modifytime"))
            .or_else(|| alb.get("lastuploadtime"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        if let Some(min_ts) = since_ts {
            if created_at > 0 && created_at < min_ts {
                continue;
            }
        }

        let total_val = alb.get("total").and_then(|v| v.as_i64()).unwrap_or(0);
        let modify_ts = alb.get("modifytime").and_then(|v| v.as_i64()).unwrap_or(0);
        let upload_ts = alb
            .get("lastuploadtime")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let meta_sig = fnv1a_hex(&json!([name, desc, total_val, modify_ts, upload_ts]).to_string());
        if existing_album_ids.contains(id) {
            let meta_key = format!("qzone_album_meta_sig:{}", id);
            if content_db::get_sync_state(pool, &meta_key).await.as_deref()
                == Some(meta_sig.as_str())
            {
                out.push(json!({
                    "id": id,
                    "name": name,
                    "desc": desc,
                    "created_at": created_at,
                    "cover": "",
                    "media": [],
                    "unchanged": true,
                    "meta_sig": meta_sig
                }));
                continue;
            }
        }

        let mut media = Vec::new();
        let mut mseen = std::collections::HashSet::new();
        let mut push_m = |raw: &str, is_vid: bool| {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return;
            }
            let u = if trimmed.starts_with("//") {
                format!("https:{}", trimmed)
            } else {
                trimmed.to_string()
            };
            let lower = u.to_lowercase();
            if (!u.starts_with("http://") && !u.starts_with("https://"))
                || lower.contains("pic-none.png")
                || lower.contains("blank.gif")
                || mseen.contains(&u)
            {
                return;
            }
            mseen.insert(u.clone());
            media.push(json!({ "url": u, "is_video": is_vid }));
        };

        let mut page_start = 0usize;
        let page_num = 100usize;
        loop {
            let pt = chrono::Utc::now()
                .timestamp_millis()
                .rem_euclid(1_000_000_000);
            let p_url = format!(
                "{}/proxy/domain/photo.qzone.qq.com/fcgi-bin/cgi_list_photo?g_tk={}&callback=shine0_Callback&t={}&mode=0&idcNum=4&hostUin={}&topicId={}&noTopic=0&uin={}&pageStart={}&pageNum={}&skipCmtCount=0&singleurl=1&batchId=&notice=0&appid=4&inCharset=utf-8&outCharset=utf-8&source=qzone&plat=qzone&outstyle=json&format=jsonp&json_esc=1&callbackFun=shine0",
                base, gtk, pt, uin, id, uin, page_start, page_num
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
                let code = pd.get("code").and_then(|v| v.as_i64()).unwrap_or(0);
                let total = pd
                    .get("data")
                    .and_then(|d| d.get("totalInAlbum"))
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0);
                if page_start == 0 {
                    eprintln!(
                        "[QZone Sync] 相册「{}」cgi_list_photo 返回空 (code={}, totalInAlbum={})",
                        name, code, total
                    );
                }
                break;
            }
            let mut page_added = 0usize;
            for p in &photos {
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

                    // cgi_list_photo 通常不直接返回视频直链，需要用 lloc/sloc 调 cgi_floatview_photo_list_v2 拉取 video_info.video_url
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
                                base, gtk, ft, id, pic_key, uin, uin
                            );
                            if let Ok(fv) =
                                fetch_qzone_api_jsonp(&fv_url, base, &cookie_header).await
                            {
                                if let Some(fp_list) = fv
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
                                    if let Some(fp) = target {
                                        if let Some(found_v) = fp.get("video_info").and_then(|vi| {
                                            ["video_url", "url", "play_url", "org_url"]
                                                .iter()
                                                .find_map(|k| {
                                                    vi.get(*k)
                                                        .and_then(|v| v.as_str())
                                                        .filter(|s| !s.trim().is_empty())
                                                })
                                        }) {
                                            v_url = found_v.to_string();
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if !v_url.is_empty() {
                        push_m(&v_url, true);
                        page_added += 1;
                        continue;
                    }
                }
                // 修复 Bug：过滤空字符串 ""，否则 raw: "" 会阻止回退到 origin_url / url / pre
                let img_url = ["raw", "origin_url", "url", "pre"]
                    .iter()
                    .find_map(|k| {
                        p.get(*k)
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.trim().is_empty())
                    })
                    .unwrap_or("");
                if !img_url.is_empty() {
                    push_m(img_url, false);
                    page_added += 1;
                }
            }
            if page_added == 0 && !photos.is_empty() {
                if let Some(obj) = photos[0].as_object() {
                    let keys: Vec<&str> = obj.keys().map(|k| k.as_str()).collect();
                    eprintln!(
                        "[QZone Sync] 相册「{}」未提取到媒体 URL，首项字段: {:?}",
                        name, keys
                    );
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
        out.push(json!({
            "id": id,
            "name": name,
            "desc": desc,
            "created_at": created_at,
            "cover": "",
            "media": media,
            "unchanged": false,
            "meta_sig": meta_sig
        }));
    }

    println!("[QZone Sync] 官方相册接口成功获取 {} 个相册", out.len());
    Ok(ScrapeResult {
        items: out,
        via_api: true,
        complete_scan: true,
    })
}

pub(super) async fn scrape_albums(
    cdp: &mut CdpClient,
    base_url: &str,
    qq: &str,
    max_items: i64,
    since_ts: Option<i64>,
    pool: &SqlitePool,
    existing_album_ids: &std::collections::HashSet<String>,
) -> Result<ScrapeResult, String> {
    if max_items < 0 {
        return Ok(ScrapeResult {
            items: vec![],
            via_api: true,
            complete_scan: false,
        });
    }
    // 优先调用与 QzonePhoto 同源的 QQ 空间官方相册接口（原图 raw / 视频 video_info / 完整简介）
    match scrape_albums_via_api(
        cdp,
        base_url,
        qq,
        max_items,
        since_ts,
        pool,
        existing_album_ids,
    )
    .await
    {
        Ok(res) if !res.items.is_empty() => return Ok(res),
        Ok(_) => eprintln!("[QZone Sync] 相册官方接口返回空，回退 DOM 抓取"),
        Err(e) => eprintln!("[QZone Sync] 相册官方接口失败 ({})，回退 DOM 抓取", e),
    }
    cdp.navigate(&qzone_tab_url(base_url, qq, QZONE_TAB_ALBUM))
        .await?;
    let ready_js = r#"(() => {
      const docs = [document];
      document.querySelectorAll('iframe').forEach(f => { try { const d = f.contentDocument || f.contentWindow?.document; if (d) docs.push(d); } catch (_) {} });
      return docs.some(d => d.querySelectorAll('.js-album-item, .album-item, [data-albumid], a[href*="/photo/"]').length > 0);
    })()"#;
    let _ = cdp.wait_for_js_truthy(ready_js, 15).await;

    let js = format!(
        r#"(() => {{
      {PARSE_CN_TS_JS}
      const results = [], seen = new Set(), docs = [document];
      document.querySelectorAll('iframe').forEach(f => {{ try {{ const d = f.contentDocument || f.contentWindow?.document; if (d) docs.push(d); }} catch (_) {{}} }});
      for (const doc of docs) {{
        doc.querySelectorAll('.js-album-item, .album-item, [data-albumid]').forEach(card => {{
          const txt = card.innerText || '';
          const hasLock = !!card.querySelector('.icon-lock, .i_lock, [class*="lock"], [title*="私密"], [title*="密码"]');
          if (hasLock || /私密|仅自己可见|回答问题|密码/.test(txt)) return;
          const id = (card.getAttribute('data-albumid') || card.getAttribute('data-id') || '').trim();
          if (!id || seen.has(id)) return;
          seen.add(id);
          const nameEl = card.querySelector('.album-name, .album-tit, h4, a[title]');
          const name = (nameEl?.getAttribute('title') || nameEl?.innerText || '').trim() || 'QQ空间相册';
          const linkEl = card.querySelector('a[href*="/photo/"], a[href]');
          const href = linkEl?.getAttribute('href') || '';
          const cover = normMediaUrl(card.querySelector('img')?.getAttribute('data-src') || card.querySelector('img')?.src || '');
          const created_at = parseQzoneTs(txt);
          results.push({{ id, name, href, desc: '', created_at, cover, media: [] }});
        }});
      }}
      return results;
    }})()"#
    );
    let mut items = cdp
        .eval_js(&js)
        .await?
        .as_array()
        .cloned()
        .unwrap_or_default();
    if let Some(min_ts) = since_ts {
        items.retain(|it| {
            let ts = it.get("created_at").and_then(|v| v.as_i64()).unwrap_or(0);
            ts <= 0 || ts >= min_ts
        });
    }
    if max_items > 0 {
        items.truncate(max_items as usize);
    }

    // 进入每个相册详情页抓取全部照片和视频（已同步相册跳过，避免 DOM 回退时重复打开相册和点击视频）
    for item in items.iter_mut() {
        let Some(aid) = item.get("id").and_then(|v| v.as_str()).map(String::from) else {
            continue;
        };
        if existing_album_ids.contains(&aid) {
            if let Some(obj) = item.as_object_mut() {
                obj.insert("unchanged".into(), json!(true));
            }
            continue;
        }
        let href = item.get("href").and_then(|v| v.as_str()).unwrap_or("");
        let album_url = if href.starts_with("http") {
            href.to_string()
        } else {
            format!(
                "{}/{}/photo/{}",
                base_url.trim_end_matches('/'),
                qq.trim(),
                aid
            )
        };
        if cdp.navigate(&album_url).await.is_ok() {
            let photo_ready_js = r#"(() => {
              const docs = [document];
              document.querySelectorAll('iframe').forEach(f => { try { const d = f.contentDocument || f.contentWindow?.document; if (d) docs.push(d); } catch (_) {} });
              return docs.some(d => d.querySelectorAll('.item-wrap, .photo-item, .js-img-list li, #js-photo-list li, img[data-src], video').length > 0);
            })()"#;
            let _ = cdp.wait_for_js_truthy(photo_ready_js, 10).await;
            // 展开相册描述下拉箭头（如 “23张 / 所有人可见 / ... ⌄”）以获取完整未截断简介
            let _ = cdp.eval_js(r#"(() => {
              const docs = [document];
              document.querySelectorAll('iframe').forEach(f => { try { const d = f.contentDocument || f.contentWindow?.document; if (d) docs.push(d); } catch (_) {} });
              for (const doc of docs) {
                const toggles = doc.querySelectorAll('.j-pl-album-info-toggle, .js-toggle-desc, .album-info .icon-arrow, .album-info [class*="arrow"], .album-desc-toggle, [title*="相册信息"], .mod-photo-header [class*="arrow"]');
                toggles.forEach(t => {
                  try { t.dispatchEvent(new MouseEvent('mouseenter', { bubbles: true })); } catch (_) {}
                  try { t.dispatchEvent(new MouseEvent('mouseover', { bubbles: true })); } catch (_) {}
                  try { t.click(); } catch (_) {}
                });
              }
            })()"#).await;
            let _ = cdp
                .eval_js(r#"(() => {
                  const scrollDocs = [window];
                  document.querySelectorAll('iframe').forEach(f => { try { if (f.contentWindow) scrollDocs.push(f.contentWindow); } catch (_) {} });
                  for (const w of scrollDocs) {
                    try { w.scrollTo(0, w.document.body.scrollHeight); } catch (_) {}
                  }
                })()"#)
                .await;
            tokio::time::sleep(Duration::from_millis(1200)).await;

            let media_js = format!(
                r#"(() => {{
              {PARSE_CN_TS_JS}
              const media = [], seen = new Set(), videoTasks = [], docs = [document];
              let desc = '';
              document.querySelectorAll('iframe').forEach(f => {{ try {{ const d = f.contentDocument || f.contentWindow?.document; if (d) docs.push(d); }} catch (_) {{}} }});
              const push = (raw, isVideo) => {{
                const u = normMediaUrl(raw);
                if (!isUsefulMediaUrl(u) || seen.has(u)) return;
                seen.add(u);
                media.push({{ url: u, is_video: isVideo }});
              }};
              for (const doc of docs) {{
                // 尝试提取相册描述
                if (!desc) {{
                  const descEl = doc.querySelector('.album-desc, .j-pl-album-desc, .album-info .desc, [class*="album-desc"], .mod-photo-header .desc');
                  if (descEl && (descEl.innerText || '').trim()) {{
                    desc = descEl.innerText.trim();
                  }}
                }}
                if (!desc) {{
                  const headerText = (doc.body?.innerText || '').slice(0, 800);
                  const mDesc = headerText.match(/描述\s+([^\n]+)/);
                  if (mDesc && mDesc[1].trim() && !/所有人可见|编辑相册/.test(mDesc[1])) {{
                    desc = mDesc[1].trim();
                  }} else {{
                    const mSlash = headerText.match(/\d+张\s*\/\s*[^\/\n]+\s*\/\s*([^\n\^v]+)/);
                    if (mSlash && mSlash[1].trim()) {{
                      desc = mSlash[1].replace(/\s*[\^v]\s*$/, '').trim();
                    }}
                  }}
                }}
                // 遍历相册内的每个媒体卡片，识别视频与原图属性
                let trigIdx = 0;
                const tiles = doc.querySelectorAll('.item-wrap, .photo-item, .js-img-list li, #js-photo-list li, .j-pl-photolist li');
                if (tiles.length > 0) {{
                  tiles.forEach(tile => {{
                    const isVid = !!(tile.querySelector('video, .icon-play, .play-btn, .video-play, .video-icon, [class*="video"], [class*="play-btn"], [data-video-url], [data-mp4]') || tile.getAttribute('data-video') || tile.getAttribute('data-isvideo') === '1');
                    let directVid = '';
                    const vEl = tile.querySelector('video, video source');
                    if (vEl) directVid = normMediaUrl(vEl.currentSrc || vEl.getAttribute('src') || vEl.getAttribute('data-src') || '');
                    if (!directVid) {{
                      const vh = tile.querySelector('[data-video-url], [data-mp4], [data-videourl]');
                      if (vh) directVid = normMediaUrl(vh.getAttribute('data-video-url') || vh.getAttribute('data-mp4') || vh.getAttribute('data-videourl') || '');
                    }}
                    const img = tile.querySelector('img');
                    const imgUrl = normMediaUrl(img?.getAttribute('data-raw') || img?.getAttribute('data-origin') || img?.getAttribute('data-ll') || img?.getAttribute('data-big') || img?.getAttribute('data-original') || img?.getAttribute('data-url') || img?.getAttribute('data-src') || img?.currentSrc || img?.src || '');
                    if (isVid) {{
                      if (directVid && isUsefulMediaUrl(directVid)) {{
                        push(directVid, true);
                      }} else {{
                        const slotIdx = media.length;
                        const tid = 'alb:' + (trigIdx++);
                        tile.setAttribute('data-qz-alb-vid', tid);
                        media.push({{ url: isUsefulMediaUrl(imgUrl) ? imgUrl : '', is_video: false, pending_video: true }});
                        videoTasks.push({{ slot_idx: slotIdx, trigger_id: tid }});
                      }}
                    }} else if (imgUrl && isUsefulMediaUrl(imgUrl)) {{
                      push(imgUrl, false);
                    }}
                  }});
                }} else {{
                  doc.querySelectorAll('.pic-box img, img[data-raw], img[data-origin]').forEach(img => {{
                    const w = img.naturalWidth || img.width || 0;
                    const h = img.naturalHeight || img.height || 0;
                    if ((w > 0 && w < 45) && (h > 0 && h < 45)) return;
                    const s = img.getAttribute('data-raw') || img.getAttribute('data-origin') || img.getAttribute('data-ll') || img.getAttribute('data-big') || img.getAttribute('data-url') || img.getAttribute('data-src') || img.currentSrc || img.src || '';
                    push(s, false);
                  }});
                }}
              }}
              return {{ desc, media, video_tasks: videoTasks }};
            }})()"#
            );
            if let Ok(val) = cdp.eval_js(&media_js).await {
                if let Some(d) = val.get("desc").and_then(|v| v.as_str()) {
                    if !d.trim().is_empty() {
                        if let Some(obj) = item.as_object_mut() {
                            obj.insert("desc".into(), json!(d.trim()));
                        }
                    }
                }
                let mut media_arr = val
                    .get("media")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default();
                let video_tasks = val
                    .get("video_tasks")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default();
                if !video_tasks.is_empty() {
                    let mut known_urls: std::collections::HashSet<String> =
                        std::collections::HashSet::new();
                    let snap_js = r#"(() => {
                      const s = [];
                      const docs = [document];
                      document.querySelectorAll('iframe').forEach(f => { try { const d = f.contentDocument || f.contentWindow?.document; if (d) docs.push(d); } catch (_) {} });
                      for (const doc of docs) {
                        doc.querySelectorAll('video, video source').forEach(v => {
                          const u = v.currentSrc || v.getAttribute('src') || '';
                          if (u) s.push(u.startsWith('//') ? 'https:' + u : u);
                        });
                      }
                      try {
                        performance.getEntriesByType('resource').forEach(e => {
                          const n = e.name || '';
                          if (/\.mp4|ugcbsy\.qq\.com|video\.qq\.com.*mp4/i.test(n)) s.push(n.startsWith('//') ? 'https:' + n : n);
                        });
                      } catch (_) {}
                      return s;
                    })()"#;
                    for task in video_tasks {
                        let Some(slot_idx) = task
                            .get("slot_idx")
                            .and_then(|v| v.as_u64())
                            .map(|n| n as usize)
                        else {
                            continue;
                        };
                        let Some(trigger_id) = task.get("trigger_id").and_then(|v| v.as_str())
                        else {
                            continue;
                        };
                        if let Ok(Value::Array(arr)) = cdp.eval_js(snap_js).await {
                            for v in arr {
                                if let Some(u) = v.as_str() {
                                    known_urls.insert(u.to_string());
                                }
                            }
                        }
                        let trig_json =
                            serde_json::to_string(trigger_id).unwrap_or_else(|_| "\"\"".into());
                        let point_js = format!(
                            r#"(() => {{
                              const id = {trig_json};
                              const targets = [{{ doc: document, ox: 0, oy: 0 }}];
                              document.querySelectorAll('iframe').forEach(f => {{
                                try {{
                                  const d = f.contentDocument || f.contentWindow?.document;
                                  if (d) {{
                                    const fr = f.getBoundingClientRect();
                                    targets.push({{ doc: d, ox: fr.left, oy: fr.top }});
                                  }}
                                }} catch (_) {{}}
                              }});
                              for (const t of targets) {{
                                const el = t.doc.querySelector(`[data-qz-alb-vid="${{id}}"]`);
                                if (el) {{
                                  const btn = el.querySelector('.play-btn, .icon-play, .video-play, a, img') || el;
                                  try {{ btn.scrollIntoView({{ block: 'center', behavior: 'instant' }}); }} catch (_) {{}}
                                  const r = btn.getBoundingClientRect();
                                  if (r.width > 0 && r.height > 0) {{
                                    return {{ x: t.ox + r.left + r.width / 2, y: t.oy + r.top + r.height / 2 }};
                                  }}
                                  btn.click();
                                  return {{ x: 0, y: 0 }};
                                }}
                              }}
                              return null;
                            }})()"#
                        );
                        if !cdp.click_from_point_js(&point_js).await {
                            continue;
                        }
                        let mut captured = String::new();
                        for _ in 0..8 {
                            tokio::time::sleep(Duration::from_millis(350)).await;
                            if let Ok(Value::Array(arr)) = cdp.eval_js(snap_js).await {
                                for v in arr {
                                    if let Some(u) = v.as_str() {
                                        if u.starts_with("http") && !known_urls.contains(u) {
                                            captured = u.to_string();
                                            known_urls.insert(u.to_string());
                                            break;
                                        }
                                    }
                                }
                            }
                            if !captured.is_empty() {
                                break;
                            }
                        }
                        let _ = cdp.eval_js(r#"(() => {
                          const docs = [document];
                          document.querySelectorAll('iframe').forEach(f => { try { const d = f.contentDocument || f.contentWindow?.document; if (d) docs.push(d); } catch (_) {} });
                          for (const doc of docs) {
                            doc.querySelectorAll('video').forEach(v => { try { v.pause(); } catch (_) {} });
                            const closeBtn = doc.querySelector('.qz_dialog_layer_close, .ui_dialog_close, .close-btn, .dialog-close, button[aria-label="关闭"], .j-pl-close, .mod-photo-layer-close');
                            if (closeBtn) { try { closeBtn.click(); } catch (_) {} }
                          }
                        })()"#).await;
                        if !captured.is_empty() {
                            if slot_idx < media_arr.len() {
                                media_arr[slot_idx] = json!({ "url": captured, "is_video": true });
                            } else {
                                media_arr.push(json!({ "url": captured, "is_video": true }));
                            }
                        }
                    }
                }
                // 对相册中的全部照片尝试通过打开大图预览获取「查看原图」真实原图链接（单个相册独立限时 600 秒）
                let orig_deadline = std::time::Instant::now() + Duration::from_secs(600);
                for (slot_idx, entry) in media_arr.iter_mut().enumerate() {
                    if std::time::Instant::now() >= orig_deadline {
                        eprintln!(
                            "[QZone Sync] 相册 {} 原图抓取达到单相册时限，剩余照片保留大图升级地址",
                            aid
                        );
                        break;
                    }
                    let is_vid = entry
                        .get("is_video")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    let cur_url = entry
                        .get("url")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    if is_vid || cur_url.is_empty() {
                        continue;
                    }
                    // 仅当 URL 明确不含缩略图参数时跳过；否则都点开尝试「查看原图」
                    if cur_url.contains("r.photo.store.qq.com/psc?")
                        && cur_url.contains("/b/")
                        && !cur_url.contains("rf=viewer")
                        && !cur_url.contains("t=5")
                    {
                        continue;
                    }
                    let point_js = format!(
                        r#"(() => {{
                          const idx = {slot_idx};
                          const targets = [{{ doc: document, ox: 0, oy: 0 }}];
                          document.querySelectorAll('iframe').forEach(f => {{
                            try {{
                              const d = f.contentDocument || f.contentWindow?.document;
                              if (d) {{
                                const fr = f.getBoundingClientRect();
                                targets.push({{ doc: d, ox: fr.left, oy: fr.top }});
                              }}
                            }} catch (_) {{}}
                          }});
                          for (const t of targets) {{
                            const tiles = t.doc.querySelectorAll('.item-wrap, .photo-item, .js-img-list li, #js-photo-list li, .j-pl-photolist li');
                            if (idx < tiles.length) {{
                              const btn = tiles[idx].querySelector('img, a') || tiles[idx];
                              try {{ btn.scrollIntoView({{ block: 'center', behavior: 'instant' }}); }} catch (_) {{}}
                              const r = btn.getBoundingClientRect();
                              if (r.width > 0 && r.height > 0) {{
                                return {{ x: t.ox + r.left + r.width / 2, y: t.oy + r.top + r.height / 2 }};
                              }}
                              btn.click();
                              return {{ x: 0, y: 0 }};
                            }}
                          }}
                          return null;
                        }})()"#
                    );
                    if !cdp.click_from_point_js(&point_js).await {
                        continue;
                    }
                    let find_orig_js = r#"(() => {
                      const docs = [document];
                      document.querySelectorAll('iframe').forEach(f => { try { const d = f.contentDocument || f.contentWindow?.document; if (d) docs.push(d); } catch (_) {} });
                      for (const doc of docs) {
                        const links = Array.from(doc.querySelectorAll('a, button'));
                        for (const a of links) {
                          const txt = (a.innerText || a.getAttribute('title') || '').trim();
                          if (txt.includes('查看原图') || txt.includes('原图')) {
                            const href = a.getAttribute('href') || a.href || a.getAttribute('data-raw') || a.getAttribute('data-url') || '';
                            if (/^https?:\/\//.test(href) && /photo\.store\.qq\.com|qpic\.cn/.test(href)) {
                              return href;
                            }
                          }
                        }
                        const bigImg = doc.querySelector('.photo-view img, #js-img-border img, .j-pl-photo-img, .mod-photo-layer img, #js-photo-img, .viewer-img img, .photo_layer img');
                        if (bigImg) {
                          const s = bigImg.getAttribute('data-raw') || bigImg.getAttribute('data-origin') || bigImg.getAttribute('data-ll') || bigImg.currentSrc || bigImg.src || '';
                          if (/^https?:\/\//.test(s) && /photo\.store\.qq\.com|qpic\.cn/.test(s)) return s;
                        }
                      }
                      return '';
                    })()"#;
                    // 轮询等待原图链接出现，拿到后立即关闭弹窗，避免每张固定等待 650ms
                    let mut orig_found = String::new();
                    for _ in 0..8 {
                        tokio::time::sleep(Duration::from_millis(150)).await;
                        if let Ok(Value::String(orig)) = cdp.eval_js(find_orig_js).await {
                            if orig.starts_with("http") {
                                orig_found = orig;
                                break;
                            }
                        }
                    }
                    if !orig_found.is_empty() {
                        if let Some(obj) = entry.as_object_mut() {
                            obj.insert("url".into(), json!(orig_found));
                        }
                    }
                    let _ = cdp.eval_js(r#"(() => {
                      const docs = [document];
                      document.querySelectorAll('iframe').forEach(f => { try { const d = f.contentDocument || f.contentWindow?.document; if (d) docs.push(d); } catch (_) {} });
                      for (const doc of docs) {
                        const closeBtn = doc.querySelector('.qz_dialog_layer_close, .ui_dialog_close, .close-btn, .dialog-close, button[aria-label="关闭"], .j-pl-close, .mod-photo-layer-close, .photo_layer_close');
                        if (closeBtn) { try { closeBtn.click(); } catch (_) {} }
                      }
                    })()"#).await;
                }
                if !media_arr.is_empty() {
                    if let Some(obj) = item.as_object_mut() {
                        obj.insert("media".into(), Value::Array(media_arr));
                    }
                    continue;
                }
            }
        }
        // 回退到封面图
        let cover = item
            .get("cover")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if cover.starts_with("http") && !cover.to_lowercase().contains("pic-none.png") {
            if let Some(obj) = item.as_object_mut() {
                obj.insert("media".into(), json!([{ "url": cover, "is_video": false }]));
            }
        }
    }

    Ok(ScrapeResult {
        items,
        via_api: false,
        complete_scan: false,
    })
}

#[derive(Debug, Clone)]
pub(super) struct MediaAlbumItem {
    pub(super) url: String,
    pub(super) is_video: bool,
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
        if let Ok(ndt) = chrono::NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S") {
            if let Some(offset) = chrono::FixedOffset::east_opt(8 * 3600) {
                if let Some(dt) = offset.from_local_datetime(&ndt).single() {
                    return dt.timestamp();
                }
            }
        }
        if let Ok(nd) = chrono::NaiveDate::parse_from_str(trimmed, "%Y-%m-%d") {
            if let Some(ndt) = nd.and_hms_opt(0, 0, 0) {
                if let Some(offset) = chrono::FixedOffset::east_opt(8 * 3600) {
                    if let Some(dt) = offset.from_local_datetime(&ndt).single() {
                        return dt.timestamp();
                    }
                }
            }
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
                        if let Ok(fv) = fetch_qzone_api_jsonp(&fv_url, base, &cookie_header).await {
                            if let Some(fp_list) = fv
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
                                if let Some(fp) = target {
                                    if let Some(found_v) = fp.get("video_info").and_then(|vi| {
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
