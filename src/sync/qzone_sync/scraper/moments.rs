//! QQ 空间说说采集（JSONP API 与 CDP DOM 降级）。

use super::super::browser::*;
use super::super::url_norm::join_host;
use super::super::*;
use super::*;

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
        if matched_ts > 0
            && let Some(obj) = item.as_object_mut()
        {
            obj.insert("created_at".into(), json!(matched_ts));
        }
    }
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
        if let Some(code) = data.get("code").and_then(|v| v.as_i64())
            && code != 0
        {
            let msg = data.get("message").and_then(|v| v.as_str()).unwrap_or("");
            return Err(format!("code {} {}", code, msg));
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
            if let Some(min_ts) = since_ts
                && created_at > 0
                && created_at < min_ts
            {
                hit_old = true;
                continue;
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
            if rt_text.is_empty()
                && let Some(conlist) = rt_con_obj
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

pub(crate) async fn scrape_moments(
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
                    if let Some(id) = idv.as_str()
                        && seen_probe_ids.insert(id.to_string())
                    {
                        round_unseen_total += 1;
                        if !existing_ids.contains(id) {
                            round_new += 1;
                        }
                    }
                }
            }
            if let Some(min_ts) = since_ts
                && oldest_ts > 0
                && oldest_ts < min_ts
            {
                hit_old = true;
                break;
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
    if let Ok(Value::Number(n)) = cdp.eval_js(&expand_js).await
        && n.as_i64().unwrap_or(0) > 0
    {
        tokio::time::sleep(Duration::from_millis(700)).await;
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
                        if let Some(u) = v.as_str()
                            && u.starts_with("http")
                            && !known_urls.contains(u)
                        {
                            captured = u.to_string();
                            known_urls.insert(u.to_string());
                            break;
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

            if !captured.is_empty()
                && let Some(media_arr) = item.get_mut("media").and_then(|v| v.as_array_mut())
            {
                if slot_idx < media_arr.len() {
                    media_arr[slot_idx] = json!({ "url": captured, "is_video": true });
                } else {
                    media_arr.push(json!({ "url": captured, "is_video": true }));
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
