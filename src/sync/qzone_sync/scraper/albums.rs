//! QQ 空间相册采集（JSONP API 与 CDP 相册页降级）。

use super::super::browser::*;
use super::super::*;
use super::*;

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
    if let Some(code) = list_data.get("code").and_then(|v| v.as_i64())
        && code != 0
    {
        return Err(format!("album list code {}", code));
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
        if let Some(priv_val) = alb.get("priv").and_then(|v| v.as_i64())
            && priv_val != 1
        {
            continue;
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
        if let Some(min_ts) = since_ts
            && created_at > 0
            && created_at < min_ts
        {
            continue;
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
                                    })
                                {
                                    v_url = found_v.to_string();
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
            if page_added == 0
                && !photos.is_empty()
                && let Some(obj) = photos[0].as_object()
            {
                let keys: Vec<&str> = obj.keys().map(|k| k.as_str()).collect();
                eprintln!(
                    "[QZone Sync] 相册「{}」未提取到媒体 URL，首项字段: {:?}",
                    name, keys
                );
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

pub(crate) async fn scrape_albums(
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
                if let Some(d) = val.get("desc").and_then(|v| v.as_str())
                    && !d.trim().is_empty()
                    && let Some(obj) = item.as_object_mut()
                {
                    obj.insert("desc".into(), json!(d.trim()));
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
                        if let Ok(Value::String(orig)) = cdp.eval_js(find_orig_js).await
                            && orig.starts_with("http")
                        {
                            orig_found = orig;
                            break;
                        }
                    }
                    if !orig_found.is_empty()
                        && let Some(obj) = entry.as_object_mut()
                    {
                        obj.insert("url".into(), json!(orig_found));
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
        if cover.starts_with("http")
            && !cover.to_lowercase().contains("pic-none.png")
            && let Some(obj) = item.as_object_mut()
        {
            obj.insert("media".into(), json!([{ "url": cover, "is_video": false }]));
        }
    }

    Ok(ScrapeResult {
        items,
        via_api: false,
        complete_scan: false,
    })
}
