//! QQ 空间日志采集。

use super::*;
use super::super::browser::*;
use super::super::*;

pub(crate) async fn scrape_diaries(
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
            if let Ok(val) = cdp.eval_js(&body_js).await
                && let Some(obj) = item.as_object_mut() {
                    if let Some(html) = val.get("html").and_then(|v| v.as_str()) {
                        obj.insert("html".into(), json!(html));
                    }
                    if let Some(t) = val.get("title").and_then(|v| v.as_str())
                        && !t.is_empty() {
                            obj.insert("title".into(), json!(t));
                        }
                    let detail_ts = val.get("created_at").and_then(|v| v.as_i64()).unwrap_or(0);
                    if detail_ts > 0 {
                        obj.insert("created_at".into(), json!(detail_ts));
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
