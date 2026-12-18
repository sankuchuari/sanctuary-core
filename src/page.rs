use crate::{
    AppState,
    config::load_zone_setting,
    content_db, db,
    live::LiveSession,
};
use axum::{
    extract::State,
    http::{HeaderMap, header},
    response::Html,
};
use axum::extract::{Path, Query};
use axum::Json;
use axum::response::{IntoResponse, Redirect, Response};

fn format_photo_ts(ts: i64) -> String {
    format_utc8_ts(ts)
}



fn qzone_star_svg() -> &'static str {
    r#"<svg class="qzone-svg" viewBox="0 0 24 24" width="13" height="13" fill="currentColor" aria-hidden="true"><path d="M12 2.4l2.74 5.98 6.53.75-4.86 4.46 1.3 6.45L12 16.82l-5.71 3.22 1.3-6.45L2.73 9.13l6.53-.75L12 2.4z"/></svg>"#
}

fn qzone_source_badge_html() -> String {
    format!(
        r#"<span class="x-source-badge qzone-source-badge" title="同步自 QQ空间">来自QQ空间{}</span>"#,
        qzone_star_svg()
    )
}

fn render_diary_meta_items(
    author: Option<&str>,
    created_at: i64,
    updated_at: i64,
    markdown_body: &str,
    source: &str,
) -> String {
    let char_count = markdown_body.chars().filter(|c| !c.is_whitespace()).count();
    let read_mins = (char_count / 350).max(1);
    let mut parts = Vec::new();
    if let Some(name) = author {
        parts.push(format!(
            r#"<span style="display:inline-flex;align-items:center;gap:4px;"><svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" style="opacity:0.86;flex-shrink:0;"><path d="M12 20h9"/><path d="M16.5 3.5a2.12 2.12 0 1 1 3 3L7 19l-4 1 1-4Z"/></svg>{}</span>"#,
            escape_html(name)
        ));
    }
    parts.push(format!("<span>发布于 {}</span>", format_cn_full_date(created_at)));
    if updated_at > created_at + 60 {
        parts.push(format!("<span>↻ 更新于 {}</span>", format_cn_full_date(updated_at)));
    }
    parts.push(format!("<span>约 {} 字 · {} 分钟阅读</span>", char_count, read_mins));
    if source == "qzone" {
        parts.push(qzone_source_badge_html());
    }
    format!(r#"<div class="log-card-dates">{}</div>"#, parts.join(""))
}

fn render_diary_preview_card(
    d: &content_db::DiaryRecord,
    owner_name: &str,
    _show_timeline_id: bool,
    is_owner: bool,
) -> String {
    let meta = parse_diary_front_matter(&d.markdown, d.id);
    let dates_html = render_diary_meta_items(None, d.created_at, d.updated_at, &meta.body, &d.source);
    let summary_html = if meta.summary.is_empty() {
        String::new()
    } else {
        format!(r#"<p class="log-card-summary">{}</p>"#, escape_html(&meta.summary))
    };
    let tags_html: String = meta
        .tags
        .iter()
        .map(|t| format!(r#"<span class="log-tag-pill">{}</span>"#, escape_html(t)))
        .collect::<Vec<_>>()
        .join("");
    let owner_btns = if is_owner {
        format!(
            r#"
            <a href="/edit/diaries?id={id}" class="like-pill-btn" style="text-decoration:none;">编辑</a>
            <button type="button" class="like-pill-btn" style="color:var(--md-sys-color-error);border-color:var(--md-sys-color-error);" onclick="deleteDiaryCard({id}, this)">删除</button>
            "#,
            id = d.id
        )
    } else {
        String::new()
    };

    format!(
        r#"
        <article class="log-timeline-card" id="log-card-{id}">
          <div class="log-card-top">
            {dates_html}
            <span class="log-card-author">{owner}</span>
          </div>
          <a href="/log/{id}" class="log-card-title-link">
            <h3 class="log-card-title">{title}</h3>
          </a>
          {summary_html}
          <div class="log-card-footer">
            <div style="display:flex;align-items:center;gap:10px;flex-wrap:wrap;">
              <a href="/log/{id}" class="log-read-more">阅读全文 →</a>
              {owner_btns}
            </div>
            <div class="log-tags-wrap">{tags_html}</div>
          </div>
        </article>
        "#,
        id = d.id,
        dates_html = dates_html,
        owner = escape_html(owner_name),
        title = escape_html(&meta.title),
        summary_html = summary_html,
        owner_btns = owner_btns,
        tags_html = tags_html,
    )
}

fn global_confirm_modal_html() -> String {
    r#"
    <div id="sanctuaryConfirmModal" onclick="if(event.target===this)closeSanctuaryDeleteModal()"
         style="display:none;position:fixed;inset:0;z-index:220;background:rgba(0,0,0,0.62);backdrop-filter:blur(6px);align-items:center;justify-content:center;padding:20px;">
      <div class="m3-card" style="width:100%;max-width:340px;margin:0;padding:24px;border-radius:28px;">
        <div id="scModalTitle" style="font-size:18px;font-weight:700;margin-bottom:8px;">确认删除？</div>
        <p id="scModalDesc" style="font-size:13px;color:var(--md-sys-color-on-surface-variant);line-height:1.55;margin-bottom:16px;"></p>
        <label id="scModalChkRow" style="display:none;align-items:center;gap:8px;font-size:13px;margin-bottom:18px;cursor:pointer;">
          <input type="checkbox" id="scModalChk">
          <span id="scModalChkLabel">同步删除相册中的对应照片</span>
        </label>
        <div style="display:flex;justify-content:flex-end;gap:8px;">
          <button type="button" onclick="closeSanctuaryDeleteModal()" class="m3-btn m3-btn-tonal" style="height:36px;padding:0 16px;">取消</button>
          <button type="button" id="scModalConfirmBtn" class="m3-btn" style="height:36px;padding:0 18px;background:#C62828;color:#fff;">确认删除</button>
        </div>
      </div>
    </div>
    <script>
    (() => {
      const modal = document.getElementById('sanctuaryConfirmModal');
      const titleEl = document.getElementById('scModalTitle');
      const descEl = document.getElementById('scModalDesc');
      const chkRow = document.getElementById('scModalChkRow');
      const chkEl = document.getElementById('scModalChk');
      const confirmBtn = document.getElementById('scModalConfirmBtn');
      let onConfirmFn = null;

      window.openSanctuaryDeleteModal = ({ title, desc, showCheckbox, onConfirm }) => {
        titleEl.textContent = title || '确认删除？';
        descEl.textContent = desc || '';
        chkEl.checked = false;
        chkRow.style.display = showCheckbox ? 'flex' : 'none';
        onConfirmFn = onConfirm;
        modal.style.display = 'flex';
      };
      window.closeSanctuaryDeleteModal = () => {
        modal.style.display = 'none';
        onConfirmFn = null;
      };
      confirmBtn.onclick = async () => {
        if (!onConfirmFn) return;
        confirmBtn.disabled = true;
        try {
          await onConfirmFn(!!chkEl.checked);
          closeSanctuaryDeleteModal();
        } finally {
          confirmBtn.disabled = false;
        }
      };
    })();
    </script>
    "#
        .to_string()
}

fn home_activity_script() -> &'static str {
    r#"
    <script>
    window.toggleAlbumActivityEdit = (aid, editing) => {
      const viewEl = document.getElementById('album-view-panel-' + aid);
      const editEl = document.getElementById('album-edit-panel-' + aid);
      if (viewEl) viewEl.style.display = editing ? 'none' : 'block';
      if (editEl) editEl.style.display = editing ? 'block' : 'none';
    };

    window.confirmRemoveActivityPhoto = (albumId, activityId, url, domId) => {
      openSanctuaryDeleteModal({
        title: '移除这张照片？',
        desc: '将同时从该相册及此条动态中移除该照片。',
        showCheckbox: false,
        onConfirm: async () => {
          const res = await fetch('/api/owner/album/' + albumId + '/photo/remove', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ url, activity_id: activityId })
          });
          if (res.ok) {
            const el = document.getElementById(domId);
            if (el) el.remove();
          } else {
            alert(await res.text());
          }
        }
      });
    };

    window.appendPhotosToAlbumActivity = async (albumId, activityId, inputEl) => {
      const files = Array.from(inputEl.files || []);
      if (!files.length) return;
      try {
        const fd = new FormData();
        files.forEach((f) => fd.append('files', f, f.name));
        const up = await fetch('/api/owner/upload_media', { method: 'POST', body: fd });
        if (!up.ok) return alert(await up.text());
        const { urls } = await up.json();
        const res = await fetch(`/api/owner/album/${albumId}/activity/${activityId}/append`, {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ urls: urls || [] })
        });
        if (res.ok) {
          const added = urls || [];
          const isVideoUrl = (u) => /\.(mp4|webm|mov|m4v|mkv)(\?|#|$)/i.test(u || '');
          const viewPanel = document.getElementById(`album-view-panel-${activityId}`);
          if (viewPanel && added.length) {
            let grid = viewPanel.querySelector('.img-grid');
            if (!grid) {
              grid = document.createElement('div');
              grid.className = 'img-grid';
              viewPanel.appendChild(grid);
            }
            added.forEach((u) => {
              if (isVideoUrl(u)) {
                const v = document.createElement('video');
                v.src = u;
                v.controls = true;
                v.playsInline = true;
                v.preload = 'metadata';
                v.style.cssText = 'width:100%;aspect-ratio:1/1;object-fit:cover;border-radius:14px;border:1px solid var(--md-sys-color-outline-variant);background:#000;display:block;';
                grid.appendChild(v);
              } else {
                const img = document.createElement('img');
                img.src = u;
                img.alt = '';
                img.style.cursor = 'zoom-in';
                img.onclick = () => window.openLightbox && window.openLightbox(u);
                grid.appendChild(img);
              }
            });
            if (window.initSanctuaryVideoPlayers) window.initSanctuaryVideoPlayers(viewPanel);
          }
          const editPanel = document.getElementById(`album-edit-panel-${activityId}`);
          if (editPanel && added.length) {
            const flexRow = editPanel.firstElementChild;
            const addLabel = flexRow ? flexRow.querySelector('label') : null;
            added.forEach((u) => {
              const domId = `act-${activityId}-photo-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
              const wrap = document.createElement('div');
              wrap.id = domId;
              wrap.style.cssText = 'position:relative;width:116px;height:116px;border-radius:14px;overflow:hidden;border:1px solid var(--md-sys-color-outline-variant);';
              let mediaEl;
              if (isVideoUrl(u)) {
                mediaEl = document.createElement('video');
                mediaEl.src = u + '#t=0.1';
                mediaEl.muted = true;
                mediaEl.playsInline = true;
                mediaEl.preload = 'metadata';
                mediaEl.style.cssText = 'width:100%;height:100%;object-fit:cover;display:block;background:#000;';
              } else {
                mediaEl = document.createElement('img');
                mediaEl.src = u;
                mediaEl.style.cssText = 'width:100%;height:100%;object-fit:cover;display:block;';
              }
              const delBtn = document.createElement('button');
              delBtn.type = 'button';
              delBtn.title = '移除此照片';
              delBtn.style.cssText = 'position:absolute;top:6px;right:6px;width:24px;height:24px;border-radius:50%;border:1.5px solid #fff;background:rgba(20,18,24,0.78);color:#fff;display:flex;align-items:center;justify-content:center;cursor:pointer;padding:0;';
              delBtn.innerHTML = '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round"><line x1="6" y1="12" x2="18" y2="12"/></svg>';
              delBtn.onclick = () => window.confirmRemoveActivityPhoto(albumId, activityId, u, domId);
              wrap.appendChild(mediaEl);
              wrap.appendChild(delBtn);
              if (flexRow && addLabel) flexRow.insertBefore(wrap, addLabel);
              else if (flexRow) flexRow.appendChild(wrap);
            });
          }
        } else {
          alert(await res.text());
        }
      } finally {
        inputEl.value = '';
      }
    };

    window.deleteHomeActivity = (kind, targetId, activityId) => {
      if (kind === 'moment') {
        openSanctuaryDeleteModal({
          title: '删除这条说说？',
          desc: '删除后无法恢复，相关评论也会一并移除。',
          showCheckbox: false,
          onConfirm: async () => {
            const res = await fetch('/api/owner/moment/' + targetId, { method: 'DELETE' });
            if (res.ok) {
              const el = document.getElementById('home-moment-' + targetId);
              if (el) el.remove();
            } else {
              alert(await res.text());
            }
          }
        });
      } else if (kind === 'album') {
        openSanctuaryDeleteModal({
          title: '删除这条相册动态？',
          desc: '删除后无法恢复，相关评论也会一并移除。',
          showCheckbox: true,
          onConfirm: async (deleteMedia) => {
            const res = await fetch('/api/owner/activity/' + activityId, {
              method: 'DELETE',
              headers: { 'Content-Type': 'application/json' },
              body: JSON.stringify({ delete_media: deleteMedia })
            });
            if (res.ok) {
              const el = document.getElementById('activity-' + activityId);
              if (el) el.remove();
            } else {
              alert(await res.text());
            }
          }
        });
      }
    };
    </script>
    "#
}


/// 统一的 Material 3 样式表 + 顶栏（含日/夜间切换、自定义色调控制器与通用 Markdown/评论引擎）

fn m3_shell(page_title: &str, blog_title: &str, right_action_html: &str, body_html: &str) -> String {
    let fav_ver = std::fs::metadata("favicon.ico")
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(1);
    let zone = crate::config::load_zone_setting_sync();
    let seo_title_raw = if page_title.trim().is_empty() || page_title.trim() == "Sanctuary" {
        if !zone.blog_name.trim().is_empty() && !zone.nickname.trim().is_empty() {
            format!("{} - {}", zone.blog_name.trim(), zone.nickname.trim())
        } else if !blog_title.trim().is_empty() {
            blog_title.trim().to_string()
        } else {
            "Sanctuary".to_string()
        }
    } else {
        page_title.trim().to_string()
    };
    let owner_label = if !zone.nickname.trim().is_empty() {
        zone.nickname.trim()
    } else if !blog_title.trim().is_empty() {
        blog_title.trim()
    } else {
        "Sanctuary"
    };
    let pt_trim = page_title.trim();
    let (canonical_path, page_desc_fallback) = if pt_trim.contains("说说") {
        ("/moments", format!("{} 的日常说说与动态碎片，同步自 QQ空间与 X，记录生活瞬间。", owner_label))
    } else if pt_trim.contains("日志") {
        ("/logs", format!("{} 的技术笔记、随笔与长文日志，涵盖开发实践与日常思考。", owner_label))
    } else if pt_trim.contains("相册") {
        ("/albums", format!("{} 的个人相册与影像记录，收集生活中的照片与视频回忆。", owner_label))
    } else if pt_trim.contains("匿问") || pt_trim.contains("问答") || pt_trim.contains("留言") || pt_trim.contains("提问") {
        ("/ama", format!("向 {} 匿名提问或上墙留言，欢迎交流技术、生活与有趣的想法。", owner_label))
    } else {
        ("/", format!("{} 的个人空间：记录动态说说、长文日志、相册与问答。", blog_title.trim()))
    };
    let seo_desc_raw = if canonical_path == "/" && !zone.bio.trim().is_empty() {
        zone.bio.trim().chars().take(150).collect::<String>()
    } else {
        page_desc_fallback
    };
    let site_origin = ["https", "://www.sankuchuari.com"].join("");
    let seo_url = escape_html(&format!("{}{}", site_origin, canonical_path));
    let seo_title = escape_html(&seo_title_raw);
    let seo_desc = escape_html(&seo_desc_raw);
    let seo_site = escape_html(blog_title.trim());
    let seo_img = escape_html(&format!("{}/owner_source/avatar.jpg?v={}", site_origin, fav_ver));
    let schema_ctx = ["https", "://schema.org"].join("");
    let schema_json = serde_json::json!({
        "@context": schema_ctx,
        "@type": "WebSite",
        "name": blog_title.trim(),
        "url": format!("{}{}", site_origin, canonical_path),
        "description": seo_desc_raw,
        "author": {
            "@type": "Person",
            "name": owner_label,
            "url": site_origin,
            "image": format!("{}/owner_source/avatar.jpg?v={}", site_origin, fav_ver)
        }
    }).to_string().replace("</", r"<\/");
    format!(
        r#"<!DOCTYPE html>
<html lang="zh-CN">
<head>
<link rel="stylesheet" href="https://cdn.jsdelivr.net/npm/highlight.js@11.10.0/styles/atom-one-dark.min.css">
  <script src="https://cdn.jsdelivr.net/npm/highlight.js@11.10.0/lib/common.min.js"></script>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0, interactive-widget=resizes-content">
<link rel="icon" href="/favicon.ico?v={fav_ver}" sizes="any" type="image/x-icon">
<link rel="shortcut icon" href="/favicon.ico?v={fav_ver}" type="image/x-icon">
<link rel="apple-touch-icon" href="/owner_source/avatar.jpg?v={fav_ver}">
<link rel="canonical" href="{seo_url}">
<title>{seo_title}</title>
<meta name="description" content="{seo_desc}">
<meta name="robots" content="index, follow">
<meta property="og:type" content="website">
<meta property="og:url" content="{seo_url}">
<meta property="og:site_name" content="{seo_site}">
<meta property="og:title" content="{seo_title}">
<meta property="og:description" content="{seo_desc}">
<meta property="og:image" content="{seo_img}">
<meta name="twitter:card" content="summary">
<meta name="twitter:title" content="{seo_title}">
<meta name="twitter:description" content="{seo_desc}">
<meta name="twitter:image" content="{seo_img}">
<script type="application/ld+json">{schema_json}</script>
<style>
  :root {{
    /* 默认莫奈鼠尾草色相 (Hue: 95) */
    --brand-hue: 95;
    --md-sys-color-background: hsl(var(--brand-hue), 20%, 96%);
    --md-sys-color-surface: #FFFFFF;
    --md-sys-color-surface-container: hsl(var(--brand-hue), 18%, 92%);
    --md-sys-color-primary: hsl(var(--brand-hue), 22%, 34%);
    --md-sys-color-on-primary: #FFFFFF;
    --md-sys-color-secondary-container: hsl(var(--brand-hue), 34%, 86%);
    --md-sys-color-on-secondary-container: hsl(var(--brand-hue), 38%, 12%);
    --md-sys-color-tertiary-container: hsl(calc(var(--brand-hue) + 55), 42%, 85%);
    --md-sys-color-on-tertiary-container: hsl(calc(var(--brand-hue) + 55), 55%, 12%);
    --md-sys-color-on-surface: hsl(var(--brand-hue), 14%, 11%);
    --md-sys-color-on-surface-variant: hsl(var(--brand-hue), 10%, 28%);
    --md-sys-color-outline: hsl(var(--brand-hue), 8%, 46%);
    --md-sys-color-outline-variant: hsl(var(--brand-hue), 14%, 78%);
    --md-sys-color-error: #BA1A1A;
  }}

  /* Material 3 夜间模式自适应色阶 */
  html[data-theme="dark"] {{
    --md-sys-color-background: hsl(var(--brand-hue), 14%, 8%);
    --md-sys-color-surface: hsl(var(--brand-hue), 14%, 12%);
    --md-sys-color-surface-container: hsl(var(--brand-hue), 14%, 17%);
    --md-sys-color-primary: hsl(var(--brand-hue), 38%, 74%);
    --md-sys-color-on-primary: hsl(var(--brand-hue), 42%, 14%);
    --md-sys-color-secondary-container: hsl(var(--brand-hue), 24%, 24%);
    --md-sys-color-on-secondary-container: hsl(var(--brand-hue), 36%, 90%);
    --md-sys-color-tertiary-container: hsl(calc(var(--brand-hue) + 55), 32%, 24%);
    --md-sys-color-on-tertiary-container: hsl(calc(var(--brand-hue) + 55), 45%, 88%);
    --md-sys-color-on-surface: hsl(var(--brand-hue), 14%, 90%);
    --md-sys-color-on-surface-variant: hsl(var(--brand-hue), 12%, 74%);
    --md-sys-color-outline: hsl(var(--brand-hue), 10%, 56%);
    --md-sys-color-outline-variant: hsl(var(--brand-hue), 14%, 26%);
    --md-sys-color-error: #FFB4AB;
  }}

  * {{ box-sizing: border-box; margin: 0; padding: 0; }}
  body {{
    font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
    background: var(--md-sys-color-background);
    color: var(--md-sys-color-on-surface);
    min-height: 100vh;
    display: flex;
    justify-content: center;
    transition: background 0.2s ease, color 0.2s ease;
  }}

  .hl-kw   {{ color: #8250DF; font-weight: 600; }}
  .hl-type {{ color: #0550AE; }}
  .hl-fn   {{ color: #6639BA; }}
  .hl-str  {{ color: #0A3069; }}
  .hl-num  {{ color: #0550AE; }}
  .hl-com  {{ color: #6E7781; font-style: italic; }}
  .hl-mac  {{ color: #953800; }}
  .hl-attr {{ color: #116329; }}
  .hl-flag {{ color: #953800; }}
  .hl-life {{ color: #CF222E; }}

  html[data-theme="dark"] .hl-kw   {{ color: #CF8E6D; font-weight: 600; }}
  html[data-theme="dark"] .hl-type {{ color: #6FAFBD; }}
  html[data-theme="dark"] .hl-fn   {{ color: #56A8F5; }}
  html[data-theme="dark"] .hl-str  {{ color: #6AAB73; }}
  html[data-theme="dark"] .hl-num  {{ color: #2AACB8; }}
  html[data-theme="dark"] .hl-com  {{ color: #7A7E85; font-style: italic; }}
  html[data-theme="dark"] .hl-mac  {{ color: #B3AE60; }}
  html[data-theme="dark"] .hl-attr {{ color: #C77DBB; }}
  html[data-theme="dark"] .hl-flag {{ color: #BCBEC4; }}
  html[data-theme="dark"] .hl-life {{ color: #20999D; }}

  textarea {{
    resize: none !important;
    overflow-y: hidden;
  }}

  *, *::before, *::after {{
    -webkit-tap-highlight-color: transparent;
  }}

  img, video {{
    dynamic-range-limit: high;
  }}


    /* ===== QQ空间风格说说卡片 ===== */
.qz-moment-card {{
  position: relative;
  overflow: hidden;
  padding: 20px 22px 18px;
  border-radius: 22px;
  background: var(--md-sys-color-surface-container-low);
  border: 1px solid var(--md-sys-color-outline-variant);
  margin-bottom: 18px;
  box-shadow: 0 4px 20px rgba(0, 0, 0, 0.14);
}}
/* 顶部右侧微妙花瓣/渐变装饰光晕 */
.qz-moment-card::before {{
  content: "";
  position: absolute;
  top: 0;
  right: 0;
  width: 240px;
  height: 76px;
  background: radial-gradient(ellipse at top right, rgba(168, 199, 250, 0.16), transparent 72%);
  pointer-events: none;
  z-index: 0;
}}
.qz-moment-card > * {{
  position: relative;
  z-index: 1;
}}
/* 说说卡片主题样式：星辰 / 海洋 / 阳光 / 飘雪 / 垂雨 / 樱落 / 草甸 */
@keyframes qzTwinkle {{ 0%, 100% {{ opacity: .42; }} 50% {{ opacity: .92; }} }}
@keyframes qzOceanWave {{ 0% {{ transform: translateX(0) translateY(0); }} 50% {{ transform: translateX(-16px) translateY(4px); }} 100% {{ transform: translateX(0) translateY(0); }} }}
@keyframes qzSunPulse {{ 0%, 100% {{ opacity: .75; transform: scale(1); }} 50% {{ opacity: 1; transform: scale(1.06); }} }}
@keyframes qzSnowFall {{ 0% {{ background-position: 0 0, 24px -40px; }} 100% {{ background-position: 28px 180px, -18px 140px; }} }}
@keyframes qzRainFall {{ 0% {{ background-position: 0 0; }} 100% {{ background-position: -32px 120px; }} }}
@keyframes qzSakuraFall {{ 0% {{ background-position: 0 0, 36px -30px; }} 100% {{ background-position: 54px 160px, -24px 130px; }} }}
@keyframes qzMeadowBreeze {{ 0%, 100% {{ transform: translateX(0) scaleY(1); }} 50% {{ transform: translateX(-12px) scaleY(1.03); }} }}

.qz-moment-card.qz-style-stars {{
  background: linear-gradient(145deg, rgba(226, 232, 255, 0.72), rgba(242, 238, 255, 0.88));
  border-color: rgba(129, 140, 248, 0.34);
}}
html[data-theme="dark"] .qz-moment-card.qz-style-stars {{
  background: linear-gradient(145deg, #13182b, #1d1b36 60%, #151c2e);
  border-color: rgba(165, 180, 252, 0.28);
}}
.qz-moment-card.qz-style-stars::before {{
  width: 100%; height: 100%;
  background:
    radial-gradient(1.6px 1.6px at 14% 24%, rgba(255,255,255,0.9), transparent),
    radial-gradient(1.4px 1.4px at 36% 18%, rgba(199,210,254,0.85), transparent),
    radial-gradient(2px 2px at 62% 28%, rgba(255,255,255,0.95), transparent),
    radial-gradient(1.5px 1.5px at 84% 16%, rgba(165,180,252,0.85), transparent),
    radial-gradient(1.5px 1.5px at 76% 64%, rgba(255,255,255,0.75), transparent),
    radial-gradient(1.2px 1.2px at 24% 72%, rgba(196,181,253,0.8), transparent),
    radial-gradient(ellipse at top right, rgba(129,140,248,0.22), transparent 65%);
  animation: qzTwinkle 4.5s ease-in-out infinite;
}}

.qz-moment-card.qz-style-ocean {{
  background: linear-gradient(160deg, rgba(224, 244, 255, 0.85), rgba(207, 238, 248, 0.92));
  border-color: rgba(56, 189, 248, 0.36);
}}
html[data-theme="dark"] .qz-moment-card.qz-style-ocean {{
  background: linear-gradient(160deg, #0d2130, #102a3c 55%, #0e2436);
  border-color: rgba(56, 189, 248, 0.28);
}}
.qz-moment-card.qz-style-ocean::before {{
  top: auto; bottom: -28px; right: -20px; left: -20px; width: auto; height: 110px;
  background:
    radial-gradient(ellipse 60% 70% at 30% 90%, rgba(56, 189, 248, 0.22), transparent 70%),
    radial-gradient(ellipse 55% 65% at 75% 85%, rgba(45, 212, 191, 0.18), transparent 70%);
  animation: qzOceanWave 7s ease-in-out infinite;
}}

.qz-moment-card.qz-style-sunshine {{
  background: linear-gradient(145deg, rgba(255, 249, 232, 0.94), rgba(255, 239, 210, 0.88));
  border-color: rgba(245, 158, 11, 0.34);
}}
html[data-theme="dark"] .qz-moment-card.qz-style-sunshine {{
  background: linear-gradient(145deg, #272017, #2e2214 55%, #231d16);
  border-color: rgba(251, 191, 36, 0.28);
}}
.qz-moment-card.qz-style-sunshine::before {{
  width: 280px; height: 180px;
  background: radial-gradient(circle at top right, rgba(251, 191, 36, 0.32), rgba(253, 186, 116, 0.12) 45%, transparent 72%);
  animation: qzSunPulse 5.5s ease-in-out infinite;
}}

.qz-moment-card.qz-style-snow {{
  background: linear-gradient(165deg, rgba(240, 247, 255, 0.94), rgba(232, 241, 250, 0.9));
  border-color: rgba(147, 197, 253, 0.42);
}}
html[data-theme="dark"] .qz-moment-card.qz-style-snow {{
  background: linear-gradient(165deg, #17202b, #1c2734 60%, #151e28);
  border-color: rgba(186, 230, 253, 0.25);
}}
.qz-moment-card.qz-style-snow::before {{
  width: 100%; height: 100%;
  background-image:
    radial-gradient(2.5px 2.5px at 20px 30px, rgba(255,255,255,0.85), transparent),
    radial-gradient(2px 2px at 90px 70px, rgba(224,242,254,0.75), transparent);
  background-size: 140px 140px, 110px 110px;
  animation: qzSnowFall 9s linear infinite;
}}

.qz-moment-card.qz-style-rain {{
  background: linear-gradient(165deg, rgba(226, 235, 244, 0.9), rgba(214, 226, 238, 0.92));
  border-color: rgba(100, 116, 139, 0.34);
}}
html[data-theme="dark"] .qz-moment-card.qz-style-rain {{
  background: linear-gradient(165deg, #151c24, #19222d 60%, #131a22);
  border-color: rgba(148, 163, 184, 0.26);
}}
.qz-moment-card.qz-style-rain::before {{
  width: 100%; height: 100%;
  opacity: 0.45;
  background-image: repeating-linear-gradient(-72deg, transparent 0 18px, rgba(148, 163, 184, 0.24) 18px 19.5px, transparent 19.5px 42px);
  background-size: 120px 120px;
  animation: qzRainFall 2.4s linear infinite;
}}

.qz-moment-card.qz-style-sakura {{
  background: linear-gradient(155deg, rgba(255, 238, 244, 0.94), rgba(252, 228, 238, 0.9));
  border-color: rgba(244, 114, 182, 0.36);
}}
html[data-theme="dark"] .qz-moment-card.qz-style-sakura {{
  background: linear-gradient(155deg, #281720, #311a26 60%, #23141c);
  border-color: rgba(244, 114, 182, 0.28);
}}
.qz-moment-card.qz-style-sakura::before {{
  width: 100%; height: 100%;
  background-image:
    radial-gradient(ellipse 4px 2.4px at 22px 26px, rgba(244, 114, 182, 0.65), transparent),
    radial-gradient(ellipse 3.2px 2px at 84px 66px, rgba(251, 182, 206, 0.72), transparent);
  background-size: 130px 130px, 100px 100px;
  animation: qzSakuraFall 8s linear infinite;
}}

.qz-moment-card.qz-style-meadow {{
  background: linear-gradient(160deg, rgba(235, 248, 234, 0.94), rgba(220, 242, 224, 0.9));
  border-color: rgba(74, 222, 128, 0.34);
}}
html[data-theme="dark"] .qz-moment-card.qz-style-meadow {{
  background: linear-gradient(160deg, #132319, #172b1e 60%, #111f16);
  border-color: rgba(74, 222, 128, 0.26);
}}
.qz-moment-card.qz-style-meadow::before {{
  top: auto; bottom: -18px; left: -16px; right: -16px; width: auto; height: 96px;
  background:
    radial-gradient(ellipse 65% 75% at 25% 95%, rgba(74, 222, 128, 0.22), transparent 72%),
    radial-gradient(ellipse 60% 70% at 78% 90%, rgba(163, 230, 53, 0.18), transparent 72%);
  animation: qzMeadowBreeze 6.5s ease-in-out infinite;
}}

.social-m3-mask {{
  width: 15px;
  height: 15px;
  display: inline-block;
  flex-shrink: 0;
  background-color: currentColor;
  -webkit-mask-size: contain;
  mask-size: contain;
  -webkit-mask-repeat: no-repeat;
  mask-repeat: no-repeat;
  -webkit-mask-position: center;
  mask-position: center;
}}

.ama-masonry {{
  column-count: 2;
  column-gap: 16px;
}}
@media (max-width: 720px) {{
  .ama-masonry {{
    column-count: 1;
  }}
}}
@keyframes amaCardFloatIn {{
  0% {{ opacity: 0; transform: translateY(24px) scale(0.98); }}
  100% {{ opacity: 1; transform: translateY(0) scale(1); }}
}}
.ama-card-float-in {{
  animation: amaCardFloatIn 0.42s cubic-bezier(0.22, 1, 0.36, 1) forwards;
}}
.ama-card-wrap {{
  break-inside: avoid;
  -webkit-column-break-inside: avoid;
  margin-bottom: 16px;
}}
.ama-q-row, .ama-a-row {{
  display: flex;
  align-items: flex-start;
  gap: 10px;
}}
.ama-anon-avatar {{
  width: 34px;
  height: 34px;
  border-radius: 50%;
  display: flex;
  align-items: center;
  justify-content: center;
  color: #ffffff;
  flex-shrink: 0;
  box-shadow: 0 2px 6px rgba(0,0,0,0.12);
}}
.ama-divider {{
  height: 1px;
  background: var(--md-sys-color-outline-variant);
  margin: 12px 0;
  opacity: 0.7;
}}
.ama-footer-bar {{
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  margin-top: 12px;
  font-size: 12px;
  color: var(--md-sys-color-on-surface-variant);
}}
.ama-liked-users {{
  margin-top: 8px;
  padding-top: 8px;
  border-top: 1px dashed var(--md-sys-color-outline-variant);
  font-size: 12px;
  color: var(--md-sys-color-on-surface-variant);
  display: flex;
  align-items: center;
  gap: 6px;
  line-height: 1.5;
}}
.qz-header {{
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  margin-bottom: 14px;
  position: relative;
  z-index: 1;
}}
.qz-user-left {{
  display: flex;
  align-items: center;
  gap: 12px;
  min-width: 0;
}}
.qz-avatar-wrap {{
  position: relative;
  width: 46px;
  height: 46px;
  flex-shrink: 0;
}}
.qz-avatar-ring {{
  width: 46px;
  height: 46px;
  border-radius: 50%;
  padding: 2px;
  background: linear-gradient(135deg, #38bdf8, #818cf8, #c084fc);
  box-shadow: 0 0 12px rgba(56, 189, 248, 0.35);
  display: flex;
  align-items: center;
  justify-content: center;
  overflow: hidden;
}}
.qz-avatar-ring img {{
  width: 100%;
  height: 100%;
  border-radius: 50%;
  object-fit: cover;
  display: block;
}}
  .x-source-badge {{
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 1px 8px;
    border-radius: 999px;
    border: 1px solid var(--md-sys-color-outline);
    background: color-mix(in srgb, var(--md-sys-color-surface-container-high) 72%, transparent);
    color: var(--md-sys-color-on-surface);
    font-size: 11px;
    font-weight: 500;
    line-height: 1.45;
    letter-spacing: 0.01em;
    white-space: nowrap;
    flex-shrink: 0;
  }}
  .x-source-badge .x-glyph {{
    font-size: 12px;
    line-height: 1;
    margin-left: 1px;
  }}
  .qzone-source-badge {{
    gap: 3px;
  }}
  .qzone-source-badge .qzone-svg {{
    color: #F5C33B;
    flex-shrink: 0;
    display: block;
  }}
  .x-origin-btn {{
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 28px;
    padding: 0 11px;
    border-radius: 999px;
    border: 1px solid var(--md-sys-color-outline-variant);
    background: var(--md-sys-color-surface-container);
    color: var(--md-sys-color-on-surface);
    font-size: 12px;
    font-weight: 500;
    text-decoration: none;
    white-space: nowrap;
    flex-shrink: 0;
    transition: background 0.16s ease, border-color 0.16s ease, color 0.16s ease;
  }}
  .x-origin-btn:hover {{
    background: var(--md-sys-color-surface-container-high);
    border-color: var(--md-sys-color-outline);
    color: var(--md-sys-color-primary);
  }}
  .x-quote-card {{
    margin-top: 10px;
    padding: 12px 14px;
    border: 1px solid var(--md-sys-color-outline-variant);
    border-radius: 14px;
    background: color-mix(in srgb, var(--md-sys-color-surface-container-low) 78%, transparent);
    transition: border-color 0.16s ease, background 0.16s ease;
  }}
  .x-quote-card:hover {{
    border-color: var(--md-sys-color-outline);
    background: color-mix(in srgb, var(--md-sys-color-surface-container) 78%, transparent);
  }}
  .x-quote-card.is-nested {{
    margin-top: 10px;
    padding: 2px 0 2px 12px;
    border: none;
    border-left: 2.5px solid var(--md-sys-color-outline);
    border-radius: 0;
    background: transparent;
  }}
  .x-quote-card.is-nested:hover {{
    border-left-color: var(--md-sys-color-primary);
    background: transparent;
  }}
  .x-quote-header {{
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
    margin-bottom: 5px;
    text-decoration: none;
    color: inherit;
    min-width: 0;
  }}
  .x-quote-header:hover .x-quote-name {{
    text-decoration: underline;
  }}
  .x-quote-avatar {{
    width: 20px;
    height: 20px;
    border-radius: 50%;
    object-fit: cover;
    flex-shrink: 0;
    background: var(--md-sys-color-surface-container-highest);
  }}
  .x-quote-name {{
    font-size: 13.5px;
    font-weight: 700;
    color: var(--md-sys-color-on-surface);
    max-width: 220px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }}
  .x-quote-meta {{
    font-size: 12.5px;
    color: var(--md-sys-color-on-surface-variant);
    white-space: nowrap;
  }}
  .x-quote-text {{
    font-size: 14px;
    line-height: 1.55;
    color: var(--md-sys-color-on-surface);
    white-space: pre-wrap;
    word-break: break-word;
  }}
  .x-quote-media {{
    margin-top: 8px;
  }}
  .qz-name-row {{
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}}
.qz-username {{
  font-size: 16px;
  font-weight: 700;
  color: var(--md-sys-color-on-surface);
  letter-spacing: 0.2px;
}}
.qz-vip-badge {{
  display: inline-flex;
  align-items: center;
  gap: 2px;
  padding: 1px 7px;
  border-radius: 6px;
  font-size: 10px;
  font-weight: 800;
  font-style: italic;
  color: #422006;
  background: linear-gradient(135deg, #fde047, #f59e0b);
  box-shadow: 0 1px 6px rgba(245, 158, 11, 0.35);
  line-height: 1.4;
}}
.qz-meta-line {{
  display: flex;
  align-items: center;
  gap: 10px;
  font-size: 12px;
  color: var(--md-sys-color-on-surface-variant);
  margin-top: 3px;
}}
.qz-body-text {{
  font-size: 16px;
  line-height: 1.65;
  color: var(--md-sys-color-on-surface);
  white-space: pre-wrap;
  word-break: break-word;
  margin-bottom: 14px;
}}
/* 自适应网格图片（2图并排、单图大图、多图九宫格） */
.qz-media-grid {{
  display: grid;
  gap: 6px;
  border-radius: 12px;
  overflow: hidden;
  margin-bottom: 14px;
}}
.qz-media-grid.cols-1 {{ display: inline-block; max-width: 100%; }}
.qz-media-grid.cols-2 {{ grid-template-columns: repeat(2, minmax(0, 1fr)); }}
.qz-media-grid.cols-3 {{ grid-template-columns: repeat(3, minmax(0, 1fr)); }}
.qz-media-item {{
  width: 100%;
  aspect-ratio: 1 / 1;
  object-fit: cover;
  cursor: zoom-in;
  display: block;
  background: var(--md-sys-color-surface-container-high);
  transition: transform 0.2s ease, opacity 0.22s ease;
}}
@media (hover: hover) and (pointer: fine) {{
  .qz-media-item:not(.is-loaded):not(.is-error) {{
    background: linear-gradient(110deg, var(--md-sys-color-surface-container-high) 8%, var(--md-sys-color-surface-container-highest) 18%, var(--md-sys-color-surface-container-high) 33%);
    background-size: 220% 100%;
    animation: m3MediaShimmer 1.35s linear infinite;
  }}
}}
.qz-media-item.is-loaded {{
  background: var(--md-sys-color-surface-container-high);
  animation: none;
}}
.qz-media-item.is-error {{
  background: var(--md-sys-color-surface-container-high);
  animation: none;
  opacity: 0.5;
}}
.qz-media-grid.cols-1 .qz-media-item {{
  aspect-ratio: auto;
  min-height: 120px;
  max-height: 380px;
  border-radius: 12px;
}}
.qz-media-item:hover {{ opacity: 0.92; }}

/* 操作栏：左侧浏览量 / 右侧点赞、评论图标 */
.qz-action-bar {{
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 6px 0 12px;
}}
.qz-views-text {{
  font-size: 12.5px;
  color: var(--md-sys-color-on-surface-variant);
  display: inline-flex;
  align-items: center;
  gap: 5px;
}}
.qz-action-icons {{
  display: flex;
  align-items: center;
  gap: 20px;
}}
.qz-icon-btn {{
  background: none;
  border: none;
  padding: 4px;
  cursor: pointer;
  color: var(--md-sys-color-on-surface);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  border-radius: 50%;
  transition: transform 0.15s ease, color 0.15s ease;
}}
.qz-icon-btn:hover {{ transform: scale(1.1); }}
.qz-icon-btn.liked {{ color: #60a5fa; }}

.qz-divider {{
  height: 1px;
  background: var(--md-sys-color-outline-variant);
  opacity: 0.55;
  margin-bottom: 12px;
}}
.qz-comment-line {{
  display: flex;
  align-items: center;
  gap: 6px;
}}

.qz-comment-avatar {{
  width: 22px;
  height: 22px;
  border-radius: 50%;
  object-fit: cover;
  flex-shrink: 0;
}}

.qz-comment-avatar-fallback {{
  display: inline-flex;
  align-items: center;
  justify-content: center;
  font-size: 11px;
  font-weight: 600;
  background: rgba(128, 128, 128, 0.2);
}}


/* 点赞用户列表行 */
.qz-likes-row {{
  display: flex;
  align-items: flex-start;
  gap: 8px;
  font-size: 13.5px;
  line-height: 1.6;
  color: var(--md-sys-color-on-surface);
  margin-bottom: 10px;
}}
.qz-likes-icon {{
  color: #93c5fd;
  flex-shrink: 0;
  margin-top: 3px;
}}

/* 评论区列表 */
.qz-comments-list {{
  display: flex;
  flex-direction: column;
  gap: 6px;
  margin-bottom: 12px;
}}
.qz-comment-line {{
  font-size: 14px;
  line-height: 1.55;
  color: var(--md-sys-color-on-surface);
  word-break: break-word;
}}
.qz-comment-author {{
  font-weight: 600;
  color: #93c5fd;
}}

/* 底部 "说点什么吧..." 评论输入栏 */
.qz-comment-box {{
  display: flex;
  align-items: center;
  gap: 10px;
  margin-top: 8px;
}}
.qz-viewer-avatar {{
  width: 30px;
  height: 30px;
  border-radius: 50%;
  object-fit: cover;
  flex-shrink: 0;
  background: var(--md-sys-color-surface-container-highest);
}}
.qz-input-pill {{
  flex: 1;
  display: flex;
  align-items: center;
  background: var(--md-sys-color-surface-container-highest);
  border-radius: 10px;
  padding: 0 12px;
  height: 38px;
  border: 1px solid transparent;
  transition: border-color 0.2s ease;
}}
.qz-input-pill:focus-within {{
  border-color: var(--md-sys-color-primary);
}}
.qz-input-pill input {{
  flex: 1;
  background: transparent;
  border: none;
  outline: none;
  color: var(--md-sys-color-on-surface);
  font-size: 13.5px;
}}
.qz-input-pill input::placeholder {{
  color: var(--md-sys-color-on-surface-variant);
  opacity: 0.75;
}}
.qz-send-btn {{
  background: none;
  border: none;
  color: var(--md-sys-color-primary);
  font-size: 13px;
  font-weight: 600;
  cursor: pointer;
  padding: 4px 6px;
  opacity: 0.9;
}}
.qz-send-btn:hover {{ opacity: 1; }}

  .log-timeline-card {{
    background: var(--md-sys-color-surface);
    border: 1px solid var(--md-sys-color-outline-variant);
    border-radius: 20px;
    padding: 22px 24px;
    margin-bottom: 14px;
    transition: border-color 0.2s ease, box-shadow 0.2s ease;
  }}
  .log-timeline-card:hover {{
    border-color: var(--md-sys-color-outline);
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.12);
  }}
  .log-card-top {{
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    font-size: 12.5px;
    color: var(--md-sys-color-on-surface-variant);
    margin-bottom: 12px;
  }}
  .log-card-dates {{
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 12px;
  }}
  .log-card-author {{
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-weight: 500;
    flex-shrink: 0;
  }}
  .log-card-author img {{
    width: 20px;
    height: 20px;
    border-radius: 50%;
    object-fit: cover;
  }}
  .log-card-title-link {{
    display: block;
    text-decoration: none;
    color: inherit;
    border-radius: 10px;
    padding: 4px 8px;
    margin: -4px -8px 10px;
  }}
  .log-card-title {{
    font-size: 20px;
    font-weight: 800;
    line-height: 1.38;
    color: var(--md-sys-color-on-surface);
    margin: 0;
    transition: color 0.15s;
  }}
  .log-card-title-link:hover .log-card-title {{
    color: var(--md-sys-color-primary);
  }}
  .log-card-summary {{
    font-size: 14px;
    line-height: 1.7;
    color: var(--md-sys-color-on-surface-variant);
    margin: 0 0 18px;
  }}
  .log-card-footer {{
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
  }}
  .log-read-more {{
    font-size: 13.5px;
    font-weight: 600;
    color: var(--md-sys-color-primary);
    text-decoration: none;
  }}
  .log-tags-wrap {{
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
  }}
  .log-tag-pill {{
    display: inline-flex;
    align-items: center;
    height: 26px;
    padding: 0 11px;
    border-radius: 8px;
    background: var(--md-sys-color-secondary-container);
    color: var(--md-sys-color-on-secondary-container);
    font-size: 12px;
    font-weight: 600;
  }}
  #bgTrianglesCanvas {{
    position: fixed;
    inset: 0;
    width: 100vw;
    height: 100vh;
    height: 100lvh;
    z-index: 0;
    pointer-events: none;
    display: block;
  }}
  @media (max-width: 720px), (hover: none) and (pointer: coarse) {{
    #bgTrianglesCanvas {{
      display: none;
    }}
  }}
  ::view-transition-old(root),
  ::view-transition-new(root) {{
    animation: none;
    mix-blend-mode: normal;
  }}
  ::view-transition-old(root) {{ z-index: 1; }}
  ::view-transition-new(root) {{ z-index: 9999; }}
  .container {{
    position: relative;
    z-index: 1;
    width: min(68vw, 1080px);
    max-width: none;
    padding: 20px 16px 56px;
  }}
  #pjaxProgressBar {{
    position: fixed;
    top: 0;
    left: 0;
    height: 2px;
    width: 0;
    background: linear-gradient(90deg, var(--md-sys-color-primary), color-mix(in srgb, var(--md-sys-color-primary) 55%, #fff));
    z-index: 100000;
    opacity: 0;
    pointer-events: none;
    transition: width 0.22s ease, opacity 0.2s ease;
  }}
  #pjaxProgressBar.active {{
    opacity: 1;
  }}
  #pjaxMain.pjax-leaving > *:not(.nav-grid):not(#ownerFabBtn):not(#ownerFabMenu):not(script):not(style) {{
    opacity: 0;
    transform: translateY(10px);
    transition: opacity 0.22s cubic-bezier(0.4, 0, 1, 1), transform 0.22s cubic-bezier(0.4, 0, 1, 1);
    pointer-events: none;
  }}
  @keyframes m3FloatUp {{
    from {{ opacity: 0; transform: translateY(28px); }}
    to {{ opacity: 1; transform: translateY(0); }}
  }}
  #pjaxMain.pjax-entering > *:not(.nav-grid):not(#ownerFabBtn):not(#ownerFabMenu):not(script):not(style) {{
    animation: m3FloatUp 0.52s cubic-bezier(0.22, 1, 0.36, 1) backwards;
  }}
  @media (max-width: 900px) {{
    .container {{
      width: 94vw;
    }}
  }}
  .top-bar {{
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 6px 4px 14px;
    position: relative;
  }}
  .blog-title {{
    display: inline-block;
    padding: 4px 10px;
    margin-left: -10px;
    border-radius: 12px;
    font-size: 26px;
    font-weight: 700;
    letter-spacing: -0.5px;
    color: var(--md-sys-color-on-surface);
    text-decoration: none;
  }}
  .top-actions {{
    display: flex;
    align-items: center;
    gap: 8px;
  }}
  .icon-pill-btn {{
    width: 40px;
    height: 40px;
    border-radius: 50%;
    border: 1px solid var(--md-sys-color-outline-variant);
    background: var(--md-sys-color-surface);
    color: var(--md-sys-color-on-surface);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    cursor: pointer;
    transition: background 0.15s;
  }}
  .icon-pill-btn:hover {{
    border-color: var(--md-sys-color-primary);
  }}
  /* 色调自定义浮层卡片 */
  .theme-popover {{
    display: none;
    position: absolute;
    right: 4px;
    top: 54px;
    width: 260px;
    padding: 16px;
    border-radius: 20px;
    background: var(--md-sys-color-surface);
    border: 1px solid var(--md-sys-color-outline-variant);
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.14);
    z-index: 100;
  }}
  .theme-popover.open {{ display: block; }}
  .swatch-row {{
    display: flex;
    justify-content: space-between;
    margin: 10px 0 14px;
  }}
  .swatch-btn {{
    width: 30px;
    height: 30px;
    border-radius: 50%;
    border: 2px solid var(--md-sys-color-surface);
    box-shadow: 0 0 0 1.5px var(--md-sys-color-outline-variant);
    cursor: pointer;
  }}
  .hue-slider {{
    width: 100%;
    height: 10px;
    border-radius: 999px;
    appearance: none;
    background: linear-gradient(to right,
      hsl(0, 55%, 52%), hsl(60, 55%, 52%), hsl(120, 55%, 52%),
      hsl(180, 55%, 52%), hsl(240, 55%, 52%), hsl(300, 55%, 52%), hsl(360, 55%, 52%));
    outline: none;
    cursor: pointer;
  }}
  .m3-btn {{
    display: inline-flex;
    align-items: center;
    gap: 8px;
    height: 40px;
    padding: 0 18px;
    border-radius: 999px;
    border: none;
    background: var(--md-sys-color-primary);
    color: var(--md-sys-color-on-primary);
    font-size: 14px;
    font-weight: 500;
    text-decoration: none;
    cursor: pointer;
    transition: opacity 0.15s;
  }}
  .m3-btn:hover:not(:disabled) {{ opacity: 0.92; }}
  .m3-btn:disabled {{
    background: var(--md-sys-color-outline-variant);
    color: var(--md-sys-color-on-surface-variant);
    cursor: not-allowed;
    opacity: 0.7;
  }}
  .m3-btn-tonal {{
    background: var(--md-sys-color-secondary-container);
    color: var(--md-sys-color-on-secondary-container);
    padding: 0 14px 0 8px;
  }}
  .avatar-sm {{
    width: 26px;
    height: 26px;
    border-radius: 50%;
    object-fit: cover;
    background: var(--md-sys-color-primary);
    color: var(--md-sys-color-on-primary);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    font-size: 12px;
    font-weight: 600;
  }}
  .m3-card {{
    background: var(--md-sys-color-surface);
    border: 1px solid var(--md-sys-color-outline-variant);
    border-radius: 24px;
    padding: 20px;
    margin-bottom: 14px;
  }}
  .owner-profile {{
    display: flex;
    align-items: center;
    gap: 16px;
  }}
  .owner-avatar {{
    width: 68px;
    height: 68px;
    border-radius: 50%;
    object-fit: cover;
    background: var(--md-sys-color-secondary-container);
    color: var(--md-sys-color-on-secondary-container);
    display: flex;
    align-items: center;
    justify-content: center;
    font-size: 24px;
    font-weight: 700;
    flex-shrink: 0;
    border: 2px solid var(--md-sys-color-outline-variant);
  }}
  .owner-name {{
    font-size: 19px;
    font-weight: 700;
    display: flex;
    align-items: center;
    gap: 8px;
  }}
  .owner-badge {{
    font-size: 11px;
    font-weight: 600;
    padding: 2px 8px;
    border-radius: 999px;
    background: var(--md-sys-color-secondary-container);
    color: var(--md-sys-color-on-secondary-container);
  }}
  .owner-bio {{
    font-size: 14px;
    color: var(--md-sys-color-on-surface-variant);
    margin-top: 4px;
    line-height: 1.5;
  }}
  .socials-row {{
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-top: 14px;
    padding-top: 12px;
    border-top: 1px solid var(--md-sys-color-surface-container);
  }}
  .social-chip {{
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 30px;
    padding: 0 12px;
    border-radius: 999px;
    background: var(--md-sys-color-surface-container);
    color: var(--md-sys-color-on-surface);
    font-size: 12px;
    font-weight: 500;
    text-decoration: none;
  }}
  .social-chip:hover {{
    border-color: var(--md-sys-color-primary);
  }}
  .wall-header {{
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 8px;
  }}
  .wall-title {{
    font-size: 13px;
    font-weight: 600;
    color: var(--md-sys-color-on-surface-variant);
  }}
  .nav-grid {{
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 10px;
    margin-bottom: 14px;
  }}
  .bottom-composer-bar {{
    position: fixed;
    left: 0;
    right: 0;
    bottom: 0;
    z-index: 50;
    background: var(--md-sys-color-background);
    border-top: 1px solid var(--md-sys-color-outline-variant);
    padding: 10px 16px calc(10px + env(safe-area-inset-bottom));
    display: flex;
    justify-content: center;
    transition: transform 0.18s ease-out;
  }}
  .bottom-composer-inner {{
    position: relative;
    width: 100%;
    max-width: min(68vw, 1048px);
  }}
  @media (max-width: 768px) {{
    .bottom-composer-bar {{
      padding: 8px 8px calc(8px + env(safe-area-inset-bottom)) !important;
    }}
    .bottom-composer-inner {{
      max-width: 100% !important;
    }}
    #amaStyleSelect {{
      max-width: 76px !important;
      padding: 0 6px !important;
      font-size: 12px !important;
    }}
    #amaSendBtn, #guestbookForm button[type="submit"] {{
      padding: 0 14px !important;
    }}
  }}
  .nav-tile {{
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 6px;
    height: 76px;
    border-radius: 20px;
    background: var(--md-sys-color-surface);
    border: 1px solid var(--md-sys-color-outline-variant);
    color: var(--md-sys-color-on-surface);
    text-decoration: none;
    font-size: 14px;
    font-weight: 600;
    transition: background-color 0.25s ease, color 0.25s ease, border-color 0.2s ease, transform 0.1s;
  }}
  .nav-tile.active {{
    background: var(--md-sys-color-secondary-container);
    color: var(--md-sys-color-on-secondary-container);
  }}
  .nav-tile:hover {{
    border-color: var(--md-sys-color-primary);
  }}
  .nav-tile:active {{ transform: scale(0.98); }}
  .live-card {{
    background: var(--md-sys-color-tertiary-container);
    color: var(--md-sys-color-on-tertiary-container);
    border-radius: 24px;
    padding: 16px 20px;
    margin-bottom: 14px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }}
  .live-dot {{
    display: inline-block;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: #D93025;
    margin-right: 6px;
    animation: pulse 1.4s infinite;
  }}
  @keyframes pulse {{
    0%, 100% {{ opacity: 1; }}
    50% {{ opacity: 0.3; }}
  }}
  .empty-meteor {{
    text-align: center;
    padding: 56px 20px;
    color: var(--md-sys-color-on-surface-variant);
    font-size: 15px;
    letter-spacing: 0.5px;
  }}
  .subpage-header {{
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 14px;
  }}
  .back-link {{
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 14px;
    font-weight: 500;
    color: var(--md-sys-color-on-surface-variant);
    text-decoration: none;
    padding: 6px 12px;
    border-radius: 999px;
    background: var(--md-sys-color-surface-container);
  }}
  .back-link:hover {{
    color: var(--md-sys-color-on-surface);
  }}
  .img-grid {{
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(140px, 1fr));
    gap: 8px;
    margin-top: 12px;
  }}
  .img-grid img {{
    width: 100%;
    aspect-ratio: 1 / 1;
    object-fit: cover;
    border-radius: 14px;
    border: 1px solid var(--md-sys-color-outline-variant);
  }}
  .like-pill-btn {{
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 30px;
    padding: 0 12px;
    border-radius: 999px;
    border: 1px solid var(--md-sys-color-outline-variant);
    background: var(--md-sys-color-surface-container);
    color: var(--md-sys-color-on-surface-variant);
    font-size: 12px;
    font-weight: 500;
    cursor: pointer;
  }}
  .like-pill-btn:hover {{
    border-color: var(--md-sys-color-primary);
  }}
  /* 全站富文本渲染（表格、徽章、代码块、引用、居中容器防溢出） */
  .md-rich-body {{
    font-size: 15px;
    line-height: 1.75;
    overflow-x: hidden;
    overflow-wrap: anywhere;
    word-break: break-word;
  }}
  .md-rich-body h1 {{ font-size: 22px; font-weight: 700; margin: 8px 0 10px; }}
  .md-rich-body h2 {{ font-size: 19px; font-weight: 700; margin: 14px 0 6px; }}
  .md-rich-body h3 {{ font-size: 16px; font-weight: 700; margin: 10px 0 4px; }}
  .md-rich-body p {{ margin: 6px 0; }}
  .md-rich-body a {{ color: var(--md-sys-color-primary); text-decoration: underline; }}
  .md-rich-body blockquote {{
    border-left: 3px solid var(--md-sys-color-primary);
    padding-left: 12px;
    margin: 8px 0;
    color: var(--md-sys-color-on-surface-variant);
  }}
  .md-rich-body pre {{
    background: var(--md-sys-color-surface-container);
    border: 1px solid var(--md-sys-color-outline-variant);
    border-radius: 12px;
    padding: 12px 14px;
    overflow-x: auto;
    font-family: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
    font-size: 13px;
    line-height: 1.6;
    margin: 10px 0;
    white-space: pre;
    word-break: normal;
  }}
  .md-rich-body code {{
    background: var(--md-sys-color-surface-container);
    padding: 2px 6px;
    border-radius: 6px;
    font-family: monospace;
    font-size: 13px;
  }}
  .md-rich-body pre code {{
    background: transparent;
    padding: 0;
  }}
  .md-rich-body img {{
    max-width: 100%;
    border-radius: 12px;
    margin: 6px 0;
  }}
  .md-rich-body hr {{
    border: none;
    border-top: 1px solid var(--md-sys-color-outline-variant);
    margin: 14px 0;
  }}
  .md-table-wrap {{
    width: 100%;
    overflow-x: auto;
    margin: 10px 0;
  }}
  .md-table {{
    width: 100%;
    border-collapse: collapse;
    font-size: 13px;
  }}
  .md-table th, .md-table td {{
    border: 1px solid var(--md-sys-color-outline-variant);
    padding: 8px 10px;
    text-align: left;
  }}
  .md-table th {{
    background: var(--md-sys-color-surface-container);
    font-weight: 600;
  }}
  .activity-tag {{
    display: inline-flex;
    align-items: center;
    height: 24px;
    padding: 0 10px;
    border-radius: 999px;
    background: var(--md-sys-color-secondary-container);
    color: var(--md-sys-color-on-secondary-container);
    font-size: 11px;
    font-weight: 600;
    white-space: nowrap;
    flex-shrink: 0;
  }}
  /* 登录与表单样式 */
  .m3-segmented-track {{
    display: flex;
    padding: 4px;
    border-radius: 999px;
    background: var(--md-sys-color-surface-container);
    border: 1px solid var(--md-sys-color-outline-variant);
    margin-bottom: 20px;
  }}
  .m3-seg-btn {{
    flex: 1;
    height: 38px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--md-sys-color-on-surface-variant);
    font-size: 14px;
    font-weight: 500;
    cursor: pointer;
    transition: all 0.2s ease;
  }}
  .m3-seg-btn.active {{
    background: var(--md-sys-color-secondary-container);
    color: var(--md-sys-color-on-secondary-container);
    font-weight: 600;
  }}
  .m3-field {{
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin-bottom: 16px;
  }}
  .m3-field label {{
    font-size: 13px;
    color: var(--md-sys-color-on-surface-variant);
    font-weight: 500;
  }}
  .input-with-status {{
    position: relative;
    display: flex;
    align-items: center;
  }}
  .m3-input {{
    width: 100%;
    height: 48px;
    padding: 0 132px 0 16px;
    border-radius: 12px;
    border: 1px solid var(--md-sys-color-outline);
    background: var(--md-sys-color-surface);
    font-size: 15px;
    color: var(--md-sys-color-on-surface);
    outline: none;
  }}
  .m3-input:focus {{ border: 2px solid var(--md-sys-color-primary); }}
  .m3-input:disabled {{
    background: var(--md-sys-color-surface-container);
    border-color: var(--md-sys-color-outline-variant);
    color: var(--md-sys-color-outline);
    cursor: not-allowed;
  }}
  .field-badge {{
    position: absolute;
    right: 12px;
    font-size: 12px;
    font-weight: 500;
    pointer-events: none;
    white-space: nowrap;
  }}
  .badge-ok {{ color: #2E6B3E; }}
  html[data-theme="dark"] .badge-ok {{ color: #81C995; }}
  .badge-err {{ color: var(--md-sys-color-error); }}
  .cropper-panel {{
    display: none;
    flex-direction: column;
    align-items: center;
    gap: 12px;
    padding: 16px;
    border-radius: 16px;
    background: var(--md-sys-color-surface-container);
    margin-top: 8px;
  }}
  .cropper-panel.active {{ display: flex; }}
  .crop-stage {{
    position: relative;
    width: 220px;
    height: 220px;
    border-radius: 16px;
    overflow: hidden;
    background: #191D17;
    cursor: grab;
    touch-action: none;
    box-shadow: inset 0 0 0 2px var(--md-sys-color-primary);
  }}
  .crop-guide {{
    position: absolute;
    inset: 0;
    pointer-events: none;
    border: 1.5px dashed rgba(255, 255, 255, 0.75);
    border-radius: 50%;
  }}
  .zoom-row {{
    width: 220px;
    display: flex;
    align-items: center;
    gap: 10px;
    font-size: 12px;
    color: var(--md-sys-color-on-surface-variant);
  }}
  .zoom-row input[type="range"] {{
    flex: 1;
    accent-color: var(--md-sys-color-primary);
  }}
  /* 全站方向性径向光晕（移入扩散 / 点击涟漪 / 移出向离开点回缩） */
  .m3-ripple-host {{
    position: relative;
    overflow: hidden;
    isolation: isolate;
  }}
  .m3-ripple-glow {{
    position: absolute;
    left: var(--rx, 50%);
    top: var(--ry, 50%);
    width: var(--rsize, 200px);
    height: var(--rsize, 200px);
    border-radius: 50%;
    pointer-events: none;
    z-index: 0;
    background: radial-gradient(
      circle,
      hsla(var(--brand-hue), 42%, 52%, 0.24) 0%,
      hsla(var(--brand-hue), 36%, 56%, 0.10) 55%,
      transparent 100%
    );
    transform: translate(-50%, -50%) scale(var(--rscale, 0));
    opacity: var(--ropacity, 0);
    transition:
      transform 0.42s cubic-bezier(0.2, 0.8, 0.2, 1),
      opacity 0.35s ease;
    will-change: transform, opacity;
  }}
  html[data-theme="dark"] .m3-ripple-glow {{
    background: radial-gradient(
      circle,
      hsla(var(--brand-hue), 52%, 76%, 0.34) 0%,
      hsla(var(--brand-hue), 44%, 66%, 0.16) 55%,
      transparent 100%
    );
  }}
  .m3-ripple-host > :not(.m3-ripple-glow) {{
    position: relative;
    z-index: 1;
  }}
  /* M3 自定义视频播放控件 */
  .m3-video-wrap {{
    position: relative;
    display: inline-block;
    width: 100%;
    max-width: 100%;
    border-radius: 16px;
    overflow: hidden;
    background: #000;
    outline: none;
  }}
  .m3-video-wrap video {{
    width: 100%;
    height: 100%;
    display: block;
    object-fit: inherit;
    border-radius: inherit;
  }}
  .m3-video-osd {{
    position: absolute;
    top: 50%;
    left: 50%;
    transform: translate(-50%, -50%) scale(0.92);
    padding: 8px 16px;
    border-radius: 999px;
    background: rgba(18, 20, 26, 0.78);
    color: #fff;
    font-size: 13px;
    font-weight: 700;
    letter-spacing: 0.4px;
    pointer-events: none;
    opacity: 0;
    transition: opacity 0.18s ease, transform 0.18s ease;
    z-index: 5;
    backdrop-filter: blur(8px);
  }}
  .m3-video-osd.show {{
    opacity: 1;
    transform: translate(-50%, -50%) scale(1);
  }}
  .m3-video-controls {{
    position: absolute;
    left: 10px;
    right: 10px;
    bottom: 10px;
    z-index: 4;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 7px 11px;
    border-radius: 16px;
    background: rgba(16, 18, 22, 0.72);
    border: 1px solid rgba(255, 255, 255, 0.14);
    backdrop-filter: blur(12px);
    -webkit-backdrop-filter: blur(12px);
    color: #fff;
    opacity: 0;
    transform: translateY(4px);
    transition: opacity 0.22s ease, transform 0.22s ease;
  }}
  .m3-video-wrap:hover .m3-video-controls,
  .m3-video-wrap:focus-within .m3-video-controls,
  .m3-video-wrap.is-paused .m3-video-controls {{
    opacity: 1;
    transform: translateY(0);
  }}
  .m3-vbtn {{
    width: 28px;
    height: 28px;
    border-radius: 999px;
    border: none;
    background: transparent;
    color: #fff;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    cursor: pointer;
    padding: 0;
    flex-shrink: 0;
    transition: background 0.16s, color 0.16s;
  }}
  .m3-vbtn:hover {{
    background: hsla(var(--brand-hue), 70%, 62%, 0.28);
    color: var(--md-sys-color-primary);
  }}
  .m3-vtime {{
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
    color: rgba(255, 255, 255, 0.88);
    white-space: nowrap;
    flex-shrink: 0;
  }}
  .m3-vseek {{
    flex: 1;
    min-width: 50px;
    height: 4px;
    accent-color: var(--md-sys-color-primary);
    cursor: pointer;
  }}
  .m3-vvol-wrap {{
    display: flex;
    align-items: center;
    gap: 4px;
    flex-shrink: 0;
  }}
  .m3-vvol {{
    width: 52px;
    height: 4px;
    accent-color: var(--md-sys-color-primary);
    cursor: pointer;
  }}
  @media (max-width: 560px) {{
    .m3-vvol {{ display: none; }}
    .m3-video-controls {{ gap: 6px; padding: 6px 8px; }}
  }}

  /* 顶栏左侧标题 + 标准时间 */
  .top-left-group {{
    display: flex;
    align-items: center;
    gap: 12px;
    min-width: 0;
  }}
  .top-clock {{
    font-family: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
    font-size: 13px;
    font-weight: 600;
    color: var(--md-sys-color-on-surface-variant);
    letter-spacing: 0.4px;
    font-variant-numeric: tabular-nums;
    padding: 3px 10px;
    border-radius: 999px;
    background: var(--md-sys-color-surface-container);
    border: 1px solid var(--md-sys-color-outline-variant);
    user-select: none;
    white-space: nowrap;
  }}
  @media (max-width: 720px) {{
    .top-clock {{
      display: none;
    }}
  }}

  @keyframes m3MediaShimmer {{
    0% {{ background-position: 100% 0; }}
    100% {{ background-position: -120% 0; }}
  }}
  @keyframes m3Spin {{
    to {{ transform: rotate(360deg); }}
  }}

  /* 动态媒体预览（视频仅显示播放三角形，无控制条；桌面端启用骨架屏动画，移动端使用静态占位避免反复重绘闪烁） */
  .m3-media-tile,
  .qz-media-tile {{
    position: relative;
    overflow: hidden;
    cursor: zoom-in;
    display: block;
    background: var(--md-sys-color-surface-container-high);
  }}
  @media (hover: hover) and (pointer: fine) {{
    .m3-media-tile:not(.is-loaded):not(.is-error),
    .qz-media-tile:not(.is-loaded):not(.is-error) {{
      background: linear-gradient(110deg, var(--md-sys-color-surface-container-high) 8%, var(--md-sys-color-surface-container-highest) 18%, var(--md-sys-color-surface-container-high) 33%);
      background-size: 220% 100%;
      animation: m3MediaShimmer 1.35s linear infinite;
    }}
  }}
  .m3-media-tile.is-loaded,
  .qz-media-tile.is-loaded,
  .m3-media-tile.is-error,
  .qz-media-tile.is-error {{
    background: var(--md-sys-color-surface-container-high);
    animation: none;
  }}
  .m3-media-tile video,
  .qz-media-tile video {{
    opacity: 0;
    background: #000;
    transition: opacity 0.24s ease;
  }}
  @media (max-width: 720px), (hover: none) and (pointer: coarse) {{
    .m3-media-tile.single,
    .qz-media-grid.cols-1 .qz-media-tile {{
      min-width: 0;
      min-height: 120px;
    }}
    .m3-media-tile video,
    .qz-media-tile video {{
      transition: none;
    }}
    .qz-media-item {{
      transition: none;
    }}
  }}
  .m3-media-tile.is-loaded video,
  .qz-media-tile.is-loaded video {{
    opacity: 1;
  }}
  .m3-media-tile {{
    border-radius: 14px;
    border: 1px solid var(--md-sys-color-outline-variant);
  }}
  .m3-media-tile.single {{
    display: inline-block;
    min-width: 240px;
    min-height: 150px;
    max-width: 100%;
    max-height: 480px;
    border-radius: 16px;
  }}
  .m3-media-tile.single.is-loaded {{
    min-width: 0;
    min-height: 0;
  }}
  .m3-media-tile.single video,
  .m3-media-tile.single img {{
    max-width: 100%;
    max-height: 480px;
    width: auto;
    height: auto;
    display: block;
  }}
  .m3-media-tile.grid-item {{
    width: 100%;
    aspect-ratio: 1 / 1;
  }}
  .m3-media-tile.grid-item video,
  .m3-media-tile.grid-item img,
  .qz-media-tile video,
  .qz-media-tile img {{
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
    pointer-events: none;
  }}
  .qz-media-tile {{
    width: 100%;
    aspect-ratio: 1 / 1;
  }}
  .qz-media-grid.cols-1 .qz-media-tile {{
    aspect-ratio: auto;
    width: auto;
    min-width: 240px;
    min-height: 150px;
    max-width: 100%;
    max-height: 480px;
    border-radius: 12px;
    display: inline-block;
  }}
  .qz-media-grid.cols-1 .qz-media-tile.is-loaded {{
    min-width: 0;
    min-height: 0;
  }}
  .qz-media-grid.cols-1 .qz-media-tile video {{
    width: auto;
    height: auto;
    max-width: 100%;
    max-height: 480px;
    object-fit: contain;
    display: block;
  }}
  .m3-media-slow-hint {{
    position: absolute;
    left: 50%;
    bottom: 10px;
    transform: translateX(-50%);
    padding: 3px 9px;
    border-radius: 999px;
    background: rgba(18, 20, 26, 0.56);
    color: #fff;
    font-size: 11px;
    white-space: nowrap;
    pointer-events: none;
    backdrop-filter: blur(4px);
    z-index: 2;
  }}
  .m3-media-error {{
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    padding: 12px;
    background: var(--md-sys-color-surface-container-high);
    color: var(--md-sys-color-on-surface-variant);
    font-size: 12px;
    text-align: center;
    z-index: 3;
  }}
  .m3-media-retry-btn {{
    border: 1px solid var(--md-sys-color-outline-variant);
    background: var(--md-sys-color-surface);
    color: var(--md-sys-color-on-surface);
    border-radius: 999px;
    padding: 4px 12px;
    font-size: 12px;
    cursor: pointer;
  }}
  .m3-media-retry-btn:hover {{
    background: var(--md-sys-color-primary-container);
    color: var(--md-sys-color-on-primary-container);
  }}
  .m3-lb-loading,
  .m3-lb-error {{
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 12px;
    color: rgba(255, 255, 255, 0.88);
    font-size: 13.5px;
    min-width: 220px;
    min-height: 160px;
    padding: 20px;
    text-align: center;
  }}
  .m3-lb-spinner {{
    width: 30px;
    height: 30px;
    border-radius: 50%;
    border: 2.5px solid rgba(255, 255, 255, 0.25);
    border-top-color: #fff;
    animation: m3Spin 0.8s linear infinite;
  }}
  .m3-video-play-badge {{
    position: absolute;
    left: 50%;
    top: 50%;
    transform: translate(-50%, -50%);
    width: 46px;
    height: 46px;
    border-radius: 50%;
    background: rgba(18, 20, 26, 0.58);
    border: 1.5px solid rgba(255, 255, 255, 0.88);
    color: #fff;
    display: flex;
    align-items: center;
    justify-content: center;
    padding-left: 3px;
    backdrop-filter: blur(4px);
    pointer-events: none;
    box-shadow: 0 6px 20px rgba(0, 0, 0, 0.35);
    transition: transform 0.18s ease, background 0.18s ease;
    z-index: 2;
  }}
  @media (max-width: 720px), (hover: none) and (pointer: coarse) {{
    .m3-video-play-badge {{
      backdrop-filter: none;
      -webkit-backdrop-filter: none;
      background: rgba(18, 20, 26, 0.72);
      transition: none;
    }}
  }}
  .m3-media-tile:hover .m3-video-play-badge,
  .qz-media-tile:hover .m3-video-play-badge {{
    transform: translate(-50%, -50%) scale(1.08);
    background: var(--md-sys-color-primary);
  }}

  /* 通用相册风格灯箱 */
  .m3-lb-backdrop {{
    position: fixed;
    inset: 0;
    z-index: 320;
    display: none;
    background: rgba(8, 9, 12, 0.84);
    backdrop-filter: blur(14px);
    -webkit-backdrop-filter: blur(14px);
    align-items: center;
    justify-content: center;
    opacity: 0;
    transition: opacity 0.24s ease;
  }}
  .m3-lb-backdrop.open {{
    display: flex;
    opacity: 1;
  }}
  .m3-lb-close {{
    position: fixed;
    top: 20px;
    right: 22px;
    width: 38px;
    height: 38px;
    border-radius: 50%;
    border: none;
    background: rgba(255, 255, 255, 0.9);
    color: #1A1A1A;
    font-size: 20px;
    line-height: 1;
    display: flex;
    align-items: center;
    justify-content: center;
    cursor: pointer;
    z-index: 330;
    box-shadow: 0 4px 14px rgba(0, 0, 0, 0.3);
  }}
  .m3-lb-nav {{
    position: fixed;
    top: 50%;
    transform: translateY(-50%);
    width: 42px;
    height: 42px;
    border-radius: 50%;
    border: 1px solid rgba(255, 255, 255, 0.2);
    background: rgba(255, 255, 255, 0.14);
    color: #FFFFFF;
    font-size: 22px;
    display: flex;
    align-items: center;
    justify-content: center;
    cursor: pointer;
    z-index: 330;
    backdrop-filter: blur(6px);
    transition: background 0.18s ease;
  }}
  .m3-lb-nav:hover {{ background: rgba(255, 255, 255, 0.28); }}
  .m3-lb-prev {{ left: 20px; }}
  .m3-lb-next {{ right: 20px; }}
  .m3-lb-stage {{
    position: relative;
    max-width: min(88vw, 820px);
    max-height: 82vh;
    border-radius: 20px;
    overflow: hidden;
    background: #111;
    box-shadow: 0 24px 64px rgba(0, 0, 0, 0.55);
    display: flex;
    align-items: center;
    justify-content: center;
  }}
  .m3-lb-stage img,
  .m3-lb-stage video {{
    display: block;
    max-width: min(88vw, 820px);
    max-height: 82vh;
    width: auto;
    height: auto;
    object-fit: contain;
    dynamic-range-limit: high;
  }}
  .m3-lb-stage .m3-video-wrap {{
    max-width: min(88vw, 820px);
    max-height: 82vh;
    width: auto;
    height: auto;
    display: flex;
    align-items: center;
    justify-content: center;
  }}
  .m3-lb-stage .m3-video-wrap video {{
    width: auto !important;
    height: auto !important;
    max-width: min(88vw, 820px) !important;
    max-height: 82vh !important;
    object-fit: contain;
  }}
  .m3-lb-stage .m3-video-controls {{
    opacity: 1;
    transform: translateY(0);
  }}
  .m3-lb-dots {{
    position: fixed;
    bottom: 22px;
    left: 50%;
    transform: translateX(-50%);
    display: flex;
    align-items: center;
    gap: 8px;
    z-index: 330;
    padding: 6px 12px;
    border-radius: 999px;
    background: rgba(0, 0, 0, 0.35);
    backdrop-filter: blur(6px);
  }}
  .m3-lb-dot {{
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: rgba(255, 255, 255, 0.42);
    cursor: pointer;
    transition: transform 0.18s ease, background 0.18s ease;
  }}
  .m3-lb-dot.active {{
    background: #FFFFFF;
    transform: scale(1.3);
  }}

  /* 自定义光标（白点 + 半透明外环） */
  @media (hover: hover) and (pointer: fine) {{
    html.has-custom-cursor,
    html.has-custom-cursor * {{
      cursor: none !important;
    }}
    #sanctuaryCursorDot {{
      position: fixed;
      top: 0;
      left: 0;
      width: 8px;
      height: 8px;
      border-radius: 50%;
      background: #ffffff;
      box-shadow: 0 0 6px rgba(0, 0, 0, 0.42);
      pointer-events: none;
      z-index: 99999;
      transform: translate3d(-100px, -100px, 0) translate(-50%, -50%);
      opacity: 0;
      will-change: transform;
      transition: opacity 0.16s ease;
    }}
    #sanctuaryCursorRing {{
      position: fixed;
      top: 0;
      left: 0;
      width: 30px;
      height: 30px;
      border-radius: 50%;
      background: rgba(168, 174, 186, 0.34);
      border: 1px solid rgba(255, 255, 255, 0.32);
      backdrop-filter: blur(4px);
      -webkit-backdrop-filter: blur(4px);
      pointer-events: none;
      z-index: 99998;
      transform: translate3d(-100px, -100px, 0) translate(-50%, -50%);
      opacity: 0;
      will-change: transform, filter;
      transition: width 0.16s ease, height 0.16s ease, background 0.16s ease, border-color 0.16s ease, opacity 0.16s ease;
    }}
    #sanctuaryCursorRing.hovering {{
      width: 42px;
      height: 42px;
      background: rgba(185, 192, 206, 0.44);
      border-color: rgba(255, 255, 255, 0.55);
    }}
    #sanctuaryCursorRing.pressing {{
      width: 24px;
      height: 24px;
      background: rgba(255, 255, 255, 0.45);
    }}
  }}

  /* 顶端右侧音乐播放器 */
  @keyframes mpSpin {{
    from {{ transform: rotate(0deg); }}
    to {{ transform: rotate(360deg); }}
  }}
  .mp-wrap {{
    position: relative;
    display: none;
    align-items: center;
  }}
  .mp-wrap.ready {{
    display: inline-flex;
  }}
  .mp-pill {{
    display: flex;
    align-items: center;
    height: 40px;
    width: 40px;
    border-radius: 999px;
    border: 1px solid var(--md-sys-color-outline-variant);
    background: var(--md-sys-color-surface);
    box-shadow: 0 2px 10px rgba(0, 0, 0, 0.08);
    overflow: hidden;
    transition: width 0.36s cubic-bezier(0.22, 1, 0.36, 1), padding 0.36s cubic-bezier(0.22, 1, 0.36, 1), border-color 0.2s ease;
    padding: 0;
  }}
  .mp-wrap.expanded .mp-pill {{
    width: min(216px, calc(100vw - 148px));
    height: 40px;
    padding: 3px 7px 3px 4px;
    gap: 5px;
  }}
  .mp-cover-btn {{
    position: relative;
    width: 38px;
    height: 38px;
    border-radius: 50%;
    border: none;
    padding: 0;
    margin: 0;
    flex-shrink: 0;
    background: var(--md-sys-color-surface-container-high);
    color: var(--md-sys-color-primary);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    overflow: hidden;
    cursor: pointer;
  }}
  .mp-wrap.expanded .mp-cover-btn {{
    width: 32px;
    height: 32px;
  }}
  .mp-cover-img {{
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
    border-radius: 50%;
  }}
  .mp-wrap.is-playing .mp-cover-img {{
    animation: mpSpin 14s linear infinite;
  }}
  .mp-cover-play-overlay {{
    position: absolute;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    background: rgba(16, 18, 24, 0.36);
    color: #fff;
    padding-left: 2px;
    transition: opacity 0.2s ease;
  }}
  .mp-wrap.expanded .mp-cover-play-overlay,
  .mp-wrap.is-playing .mp-cover-play-overlay {{
    opacity: 0;
    pointer-events: none;
  }}
  .mp-expanded-body {{
    display: flex;
    flex-direction: column;
    justify-content: center;
    flex: 1;
    min-width: 0;
    opacity: 0;
    pointer-events: none;
    transition: opacity 0.22s ease;
  }}
  .mp-wrap.expanded .mp-expanded-body {{
    opacity: 1;
    pointer-events: auto;
  }}
  .mp-ctrl-row {{
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
  }}
  .mp-icon-btn {{
    border: none;
    background: transparent;
    color: var(--md-sys-color-on-surface);
    width: 21px;
    height: 19px;
    padding: 0;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border-radius: 6px;
    cursor: pointer;
    transition: color 0.16s ease, background 0.16s ease;
  }}
  .mp-icon-btn:hover {{
    color: var(--md-sys-color-primary);
    background: var(--md-sys-color-surface-container-high);
  }}
  .mp-prog-row {{
    display: flex;
    align-items: center;
    gap: 4px;
    margin-top: 1px;
  }}
  .mp-time {{
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-size: 9.5px;
    color: var(--md-sys-color-on-surface-variant);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }}
  .mp-seek {{
    flex: 1;
    min-width: 30px;
    height: 3px;
    accent-color: var(--md-sys-color-primary);
    cursor: pointer;
    margin: 0;
  }}
  .mp-list-btn {{
    border: none;
    background: transparent;
    color: var(--md-sys-color-on-surface-variant);
    width: 24px;
    height: 24px;
    border-radius: 50%;
    display: none;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
    cursor: pointer;
    transition: background 0.16s ease, color 0.16s ease;
  }}
  .mp-wrap.expanded .mp-list-btn {{
    display: inline-flex;
  }}
  .mp-list-btn:hover {{
    background: var(--md-sys-color-surface-container-high);
    color: var(--md-sys-color-primary);
  }}
  #sanctuarySplash {{
    position: fixed;
    inset: 0;
    z-index: 9999;
    display: flex;
    align-items: center;
    justify-content: center;
    background: var(--md-sys-color-background);
    will-change: clip-path;
  }}
  .splash-center {{
    display: flex;
    flex-direction: column;
    align-items: center;
    text-align: center;
    gap: 26px;
    padding: 24px;
    user-select: none;
  }}
  .splash-welcome {{
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 4px;
    font-size: clamp(28px, 5vw, 44px);
    font-weight: 800;
    line-height: 1.24;
    letter-spacing: 0.04em;
    color: var(--md-sys-color-primary);
    animation: splashHuePulse 1.15s ease-in-out infinite;
  }}
  .splash-blog-name {{
    color: hsl(var(--brand-hue, 260), 82%, 68%);
    text-shadow: 0 0 22px hsla(var(--brand-hue, 260), 90%, 64%, 0.45);
  }}
  @keyframes splashHuePulse {{
    0%, 100% {{
      opacity: 0.58;
      filter: drop-shadow(0 0 8px hsla(var(--brand-hue, 260), 85%, 60%, 0.25));
      transform: scale(0.992);
    }}
    50% {{
      opacity: 1;
      filter: drop-shadow(0 0 22px hsla(var(--brand-hue, 260), 92%, 65%, 0.65));
      transform: scale(1.01);
    }}
  }}
  .splash-loading-row {{
    display: inline-flex;
    align-items: center;
    gap: 10px;
    color: var(--md-sys-color-on-surface-variant);
    font-size: 13px;
    letter-spacing: 0.14em;
    text-transform: lowercase;
  }}
  .splash-ring {{
    width: 16px;
    height: 16px;
    border-radius: 50%;
    border: 2px solid hsla(var(--brand-hue, 260), 60%, 60%, 0.22);
    border-top-color: var(--md-sys-color-primary);
    animation: mpSpin 0.85s linear infinite;
  }}
  #sanctuarySplashCanvas {{
    position: fixed;
    inset: 0;
    z-index: 10000;
    pointer-events: none;
  }}
  .mp-playlist-pop {{
    position: absolute;
    top: calc(100% + 10px);
    right: 0;
    width: 286px;
    max-height: 380px;
    overflow-y: auto;
    background: var(--md-sys-color-surface);
    border: 1px solid var(--md-sys-color-outline-variant);
    border-radius: 18px;
    padding: 8px;
    box-shadow: 0 14px 36px rgba(0, 0, 0, 0.2);
    z-index: 160;
    display: none;
  }}
  .mp-playlist-pop.open {{
    display: block;
  }}
  .mp-track-row {{
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 6px;
    border-radius: 12px;
    cursor: pointer;
    user-select: none;
    transition: background 0.16s ease, transform 0.16s ease;
    border-bottom: 1px solid var(--md-sys-color-outline-variant);
  }}
  .mp-track-row:last-of-type {{
    border-bottom: none;
  }}
  .mp-track-row:hover {{
    background: var(--md-sys-color-surface-container);
  }}
  .mp-track-row.active .mp-track-title {{
    color: var(--md-sys-color-primary);
    font-weight: 700;
  }}
  .mp-track-row.is-owner-drag {{
    cursor: grab;
    touch-action: none;
  }}
  .mp-track-row.is-drag-source {{
    opacity: 0.34;
    background: var(--md-sys-color-surface-container);
  }}
  .mp-drop-indicator {{
    position: relative;
    height: 2px;
    margin: -1px 6px;
    border-radius: 999px;
    background: var(--md-sys-color-primary);
    box-shadow: 0 0 8px hsla(var(--brand-hue, 260), 90%, 64%, 0.55);
    pointer-events: none;
    z-index: 5;
  }}
  .mp-drop-indicator::before {{
    content: '';
    position: absolute;
    left: -3px;
    top: -3px;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--md-sys-color-primary);
  }}
  .mp-drag-ghost {{
    position: fixed;
    left: 0;
    top: 0;
    z-index: 9999;
    pointer-events: none;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 14px 8px 8px;
    min-width: 196px;
    max-width: 268px;
    border-radius: 14px;
    background: color-mix(in srgb, var(--md-sys-color-surface-container-high) 86%, transparent);
    backdrop-filter: blur(14px);
    -webkit-backdrop-filter: blur(14px);
    border: 1px solid var(--md-sys-color-outline-variant);
    box-shadow: 0 12px 32px rgba(0, 0, 0, 0.36);
    transform: translate3d(-9999px, -9999px, 0);
    user-select: none;
  }}
  .mp-drag-ghost-thumb {{
    width: 38px;
    height: 38px;
    border-radius: 8px;
    overflow: hidden;
    flex-shrink: 0;
    background: var(--md-sys-color-surface-container);
    display: flex;
    align-items: center;
    justify-content: center;
    color: var(--md-sys-color-primary);
  }}
  .mp-drag-ghost-meta {{
    min-width: 0;
    flex: 1;
  }}
  .mp-drag-ghost-title {{
    font-size: 13px;
    font-weight: 600;
    color: var(--md-sys-color-on-surface);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }}
  .mp-drag-ghost-sub {{
    font-size: 11px;
    color: var(--md-sys-color-on-surface-variant);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    margin-top: 2px;
  }}
  .mp-track-thumb {{
    width: 36px;
    height: 36px;
    border-radius: 50%;
    object-fit: cover;
    flex-shrink: 0;
    background: var(--md-sys-color-surface-container-high);
    display: flex;
    align-items: center;
    justify-content: center;
    color: var(--md-sys-color-primary);
    overflow: hidden;
  }}
  .mp-track-info {{
    flex: 1;
    min-width: 0;
  }}
  .mp-track-title {{
    font-size: 13px;
    font-weight: 600;
    color: var(--md-sys-color-on-surface);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }}
  .mp-track-dur {{
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-size: 11px;
    color: var(--md-sys-color-on-surface-variant);
    margin-top: 2px;
  }}
  .mp-upload-btn {{
    margin-top: 8px;
    width: 100%;
    height: 36px;
    border-radius: 12px;
    border: 1.5px dashed var(--md-sys-color-outline);
    background: var(--md-sys-color-surface-container);
    color: var(--md-sys-color-on-surface);
    display: flex;
    align-items: center;
    justify-content: center;
    cursor: pointer;
    font-size: 18px;
    font-weight: 600;
    transition: border-color 0.18s ease, background 0.18s ease;
  }}
  .mp-upload-btn:hover {{
    border-color: var(--md-sys-color-primary);
    background: var(--md-sys-color-secondary-container);
  }}
</style>
<script>
  (() => {{
    const savedTheme = localStorage.getItem('sanctuary_theme');
    const prefersDark = window.matchMedia && window.matchMedia('(prefers-color-scheme: dark)').matches;
    if (savedTheme === 'dark' || (!savedTheme && prefersDark)) {{
      document.documentElement.setAttribute('data-theme', 'dark');
    }}
    const savedHue = localStorage.getItem('sanctuary_hue');
    if (savedHue) {{
      document.documentElement.style.setProperty('--brand-hue', savedHue);
    }}
  }})();

    async function deleteDiaryCard(id, btn) {{
    const ok = await window.openM3ConfirmModal({{
      title: '删除日志',
      desc: '确定删除这篇日志吗？删除后无法恢复。',
      confirmText: '确认删除'
    }});
    if (!ok) return;
    if (btn) btn.disabled = true;
    try {{
      const res = await fetch('/api/owner/diary/' + id, {{ method: 'DELETE' }});
      if (res.ok) {{
        const card = document.getElementById('log-card-' + id);
        if (card) card.remove();
        const navItem = document.querySelector(`.tl-nav-item[data-target="log-card-${{id}}"]`);
        if (navItem) navItem.remove();
      }} else {{
        alert(await res.text());
      }}
    }} finally {{
      if (btn) btn.disabled = false;
    }}
  }}

  async function deleteMomentCard(id, btn) {{
    const ok = await window.openM3ConfirmModal({{
      title: '删除说说',
      desc: '确定彻底删除这条说说及关联动态和评论？',
      confirmText: '确认删除'
    }});
    if (!ok) return;
    if (btn) btn.disabled = true;
    try {{
      const res = await fetch('/api/owner/moment/' + id, {{ method: 'DELETE' }});
      if (res.ok) {{
        const m1 = document.getElementById('moment-' + id);
        if (m1) m1.remove();
        const m2 = document.getElementById('home-moment-' + id);
        if (m2) m2.remove();
      }} else {{
        alert(await res.text());
      }}
    }} finally {{
      if (btn) btn.disabled = false;
    }}
  }}

  async function sendLike(targetType, targetId, btnEl) {{
    try {{
      const res = await fetch('/api/like', {{
        method: 'POST',
        headers: {{ 'Content-Type': 'application/json' }},
        body: JSON.stringify({{ target_type: targetType, target_id: targetId }})
      }});
      if (res.status === 401) {{
        alert('请先登录后再点赞');
        return;
      }}
      if (res.ok) {{
        const data = await res.json();
        const span = btnEl.querySelector('.like-count');
        if (span) span.textContent = data.likes;
        btnEl.classList.toggle('liked', !!data.liked);
        if (data.liked) {{
          btnEl.style.background = 'var(--md-sys-color-secondary-container)';
          btnEl.style.color = 'var(--md-sys-color-on-secondary-container)';
          btnEl.style.borderColor = 'var(--md-sys-color-primary)';
        }} else {{
          btnEl.style.background = '';
          btnEl.style.color = '';
          btnEl.style.borderColor = '';
        }}
      }}
    }} catch (_) {{}}
  }}

  window.setCommentReply = (targetType, targetId, commentUid, username) => {{
    const inp = targetType === 'moment' && document.getElementById(`qz-comment-input-${{targetId}}`)
      ? document.getElementById(`qz-comment-input-${{targetId}}`)
      : document.getElementById(`card-comment-input-${{targetType}}-${{targetId}}`);
    const bar = targetType === 'moment' && document.getElementById(`qz-reply-bar-${{targetId}}`)
      ? document.getElementById(`qz-reply-bar-${{targetId}}`)
      : document.getElementById(`card-reply-bar-${{targetType}}-${{targetId}}`);
    if (!inp) return;
    inp.dataset.parentId = commentUid || '';
    inp.dataset.replyTo = username || '';
    if (bar) {{
      bar.style.display = 'flex';
      const label = bar.querySelector('.reply-target-name');
      if (label) label.textContent = `@${{username}}`;
    }}
    inp.focus();
  }};

  window.clearCommentReply = (targetType, targetId) => {{
    const inp = targetType === 'moment' && document.getElementById(`qz-comment-input-${{targetId}}`)
      ? document.getElementById(`qz-comment-input-${{targetId}}`)
      : document.getElementById(`card-comment-input-${{targetType}}-${{targetId}}`);
    const bar = targetType === 'moment' && document.getElementById(`qz-reply-bar-${{targetId}}`)
      ? document.getElementById(`qz-reply-bar-${{targetId}}`)
      : document.getElementById(`card-reply-bar-${{targetType}}-${{targetId}}`);
    if (inp) {{
      delete inp.dataset.parentId;
      delete inp.dataset.replyTo;
    }}
    if (bar) bar.style.display = 'none';
  }};

  window.deleteComment = async (commentUid, btnEl) => {{
    if (!commentUid) return;
    const ok = await window.openM3ConfirmModal({{
      title: '删除评论',
      desc: '确定删除这条评论吗？',
      confirmText: '确认删除'
    }});
    if (!ok) return;
    if (btnEl) btnEl.disabled = true;
    try {{
      const res = await fetch('/api/comment/' + encodeURIComponent(commentUid), {{ method: 'DELETE' }});
      if (!res.ok) {{
        alert(await res.text());
        return;
      }}
      const row = btnEl ? btnEl.closest('.qz-comment-line, .card-comment-item') : document.getElementById('comment-' + commentUid);
      const qzList = row ? row.closest('.qz-comments-list') : null;
      const cardList = row ? row.closest('.card-comments-list') : null;
      if (row) row.remove();
      if (qzList && qzList.id && qzList.id.startsWith('qz-comments-list-')) {{
        const tid = qzList.id.replace('qz-comments-list-', '');
        const heatEl = document.getElementById(`qz-heat-${{tid}}`);
        if (heatEl) {{
          const oldC = parseInt(heatEl.dataset.comments || '1', 10);
          window.updateQzoneHeat(tid, Math.max(0, oldC - 1), null, null);
        }}
        if (qzList.children.length === 0) qzList.style.display = 'none';
      }}
      if (cardList && cardList.children.length === 0) cardList.style.display = 'none';
    }} finally {{
      if (btnEl) btnEl.disabled = false;
    }}
  }};

  async function submitCardComment(targetType, targetId, btnEl) {{
    const inp = document.getElementById(`card-comment-input-${{targetType}}-${{targetId}}`) || btnEl.previousElementSibling;
    const content = (inp && inp.value || '').trim();
    if (!content) return;
    const parent_id = (inp && inp.dataset.parentId) || null;
    const reply_to = (inp && inp.dataset.replyTo) || null;
    btnEl.disabled = true;
    try {{
      const res = await fetch('/api/comment', {{
        method: 'POST',
        headers: {{ 'Content-Type': 'application/json' }},
        body: JSON.stringify({{ target_type: targetType, target_id: targetId, content, parent_id, reply_to }})
      }});
      if (res.ok) {{
        const data = await res.json();
        let listEl = document.getElementById(`card-comments-list-${{targetType}}-${{targetId}}`);
        if (!listEl) {{
          const replyBar = document.getElementById(`card-reply-bar-${{targetType}}-${{targetId}}`);
          listEl = document.createElement('div');
          listEl.id = `card-comments-list-${{targetType}}-${{targetId}}`;
          listEl.className = 'card-comments-list';
          listEl.style.cssText = 'margin-top:10px;padding:8px 12px;border-radius:14px;background:var(--md-sys-color-surface-container);';
          if (replyBar && replyBar.parentNode) replyBar.parentNode.insertBefore(listEl, replyBar);
        }}
        listEl.style.display = 'block';
        const row = document.createElement('div');
        row.className = 'card-comment-item';
        if (data.comment_uid) row.id = 'comment-' + data.comment_uid;
        row.style.cssText = 'font-size:13px;line-height:1.5;padding:4px 0;';
        const authorEl = document.createElement('strong');
        authorEl.style.color = 'var(--md-sys-color-primary)';
        authorEl.textContent = data.username || '';
        row.appendChild(authorEl);
        if (data.reply_to) {{
          const repSpan = document.createElement('span');
          repSpan.style.cssText = 'color:var(--md-sys-color-outline);font-size:12px;';
          repSpan.textContent = ` 回复 @${{data.reply_to}}`;
          row.appendChild(repSpan);
        }}
        row.appendChild(document.createTextNode('：'));
        const contentEl = document.createElement('span');
        contentEl.textContent = data.content || content;
        row.appendChild(contentEl);
        if (data.comment_uid) {{
          const repBtn = document.createElement('button');
          repBtn.type = 'button';
          repBtn.style.cssText = 'border:none;background:transparent;color:var(--md-sys-color-primary);font-size:11px;cursor:pointer;margin-left:8px;padding:0;';
          repBtn.textContent = '回复';
          repBtn.onclick = () => window.setCommentReply(targetType, targetId, data.comment_uid, data.username || '');
          row.appendChild(repBtn);
          const delBtn = document.createElement('button');
          delBtn.type = 'button';
          delBtn.style.cssText = 'border:none;background:transparent;color:var(--md-sys-color-error);font-size:11px;cursor:pointer;margin-left:6px;padding:0;';
          delBtn.textContent = '删除';
          delBtn.onclick = () => window.deleteComment(data.comment_uid, delBtn);
          row.appendChild(delBtn);
        }}
        listEl.appendChild(row);
        if (inp) inp.value = '';
        window.clearCommentReply(targetType, targetId);
      }} else {{
        let errMsg = '';
        try {{
          const rawErr = await res.text();
          try {{
            const parsed = JSON.parse(rawErr);
            if (parsed && parsed.muted_until) {{
              window.__USER_MUTED_UNTIL__ = Number(parsed.muted_until) || 0;
              if (typeof window.__syncMuteState === 'function') window.__syncMuteState();
            }}
            errMsg = (parsed && parsed.error) || rawErr;
          }} catch (_) {{
            errMsg = rawErr;
          }}
        }} catch (_) {{}}
        alert(errMsg || '发送失败');
      }}
    }} finally {{
      btnEl.disabled = false;
    }}
  }}

  function escHtml(s) {{
    return String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
  }}

  function sanitizeEmbedHtml(htmlStr, localImageMap) {{
    const map = localImageMap || {{}};
    let s = String(htmlStr || '');
    s = s.replace(/<(script|object|embed|applet|base|meta|link|form)\b[^>]*>[\s\S]*?<\/\1>/gi, '');
    s = s.replace(/<\/?(script|object|embed|applet|base|meta|link|form)\b[^>]*>/gi, '');
    s = s.replace(/\s(on[a-z]+|formaction)\s*=\s*("[^"]*"|'[^']*'|[^\s>]+)/gi, '');
    s = s.replace(/\s(href|src|xlink:href)\s*=\s*(["'])\s*(?:javascript|vbscript|data\s*:\s*text\/html):[^"']*\2/gi, '');
    s = s.replace(/\bsrc=(["'])([^"']+)\1/gi, (m, q, fname) => `src=${{q}}${{map[fname] || fname}}${{q}}`);
    return s;
  }}

  const SAFE_HTML_TAG_RE = /<\/?(?:a|abbr|article|aside|audio|b|bdi|bdo|big|blockquote|br|caption|center|cite|code|col|colgroup|data|dd|del|details|dfn|div|dl|dt|em|figcaption|figure|font|footer|h[1-6]|header|hr|i|iframe|img|ins|kbd|li|main|mark|nav|ol|p|pre|q|rp|rt|ruby|s|samp|section|small|source|span|strong|style|sub|summary|sup|svg|path|circle|rect|line|polygon|polyline|g|table|tbody|td|tfoot|th|thead|time|tr|u|ul|var|video|wbr)\b[^>]*>/gi;

  function renderInlineRich(raw, localImageMap) {{
    const map = localImageMap || {{}};
    const tokens = [];
    const pushTok = (html) => {{
      tokens.push(html);
      return `@@TOK_${{tokens.length - 1}}@@`;
    }};

    // 1. 保护内嵌 HTML 标签及 <style>/<svg> 块
    let s = raw.replace(/<(style|svg)\b[^>]*>[\s\S]*?<\/\1>/gi, (blk) => pushTok(sanitizeEmbedHtml(blk, map)));
    s = s.replace(SAFE_HTML_TAG_RE, (tag) => pushTok(sanitizeEmbedHtml(tag, map)));

    // 2. 保护嵌套徽章链接 [![alt](imgUrl)](linkUrl)
    s = s.replace(/\[!\[([^\]]*)\]\(([^)]+)\)\]\(([^)]+)\)/g, (_, alt, imgUrl, linkUrl) => {{
      const cleanImg = imgUrl.replace(/\\&/g, '&');
      const cleanLink = linkUrl.replace(/\\&/g, '&');
      return pushTok(
        `<a href="${{escHtml(cleanLink)}}" target="_blank" rel="noopener" style="display:inline-block;vertical-align:middle;margin:2px 4px 2px 0;"><img src="${{escHtml(cleanImg)}}" alt="${{escHtml(alt)}}" style="height:24px;width:auto;border-radius:4px;margin:0;"></a>`
      );
    }});

    // 3. 保护独立 Markdown 图片 / Shields.io 徽章 ![alt](imgUrl)
    s = s.replace(/!\[([^\]]*)\]\(([^)]+)\)/g, (_, alt, imgUrl) => {{
      const cleanImg = imgUrl.replace(/\\&/g, '&');
      const isBadge = cleanImg.includes('shields.io') || cleanImg.includes('badge');
      const style = isBadge
        ? 'height:24px;width:auto;border-radius:4px;display:inline-block;vertical-align:middle;margin:2px 4px 2px 0;'
        : 'max-width:100%;border-radius:12px;margin:6px 0;';
      return pushTok(`<img src="${{escHtml(map[cleanImg] || cleanImg)}}" alt="${{escHtml(alt)}}" style="${{style}}">`);
    }});

    // 4. 行内代码、粗体、斜体、普通链接
    s = escHtml(s)
      .replace(/`([^`]+)`/g, '<code>$1</code>')
      .replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>')
      .replace(/\*([^*]+)\*/g, '<em>$1</em>')
      .replace(/\[([^\]]+)\]\(([^)]+)\)/g, '<a href="$2" target="_blank" rel="noopener">$1</a>');

    tokens.forEach((t, i) => {{
      s = s.replace(`@@TOK_${{i}}@@`, t);
    }});
    return s;
  }}

  function highlightCodeBlock(code, lang) {{
    const l = (lang || '').toLowerCase().trim();
    if (window.hljs) {{
      try {{
        if (l && window.hljs.getLanguage(l)) {{
          return window.hljs.highlight(code, {{ language: l, ignoreIllegals: true }}).value;
        }}
        return window.hljs.highlightAuto(code).value;
      }} catch (_) {{}}
    }}
    return escHtml(code);
  }}

  function renderMarkdownFull(md, localImageMap) {{
    const lines = md.split('\n');
    const out = [];
    let i = 0;
    const BLOCK_HTML_RE = /^<(div|section|article|aside|header|footer|nav|main|details|summary|table|figure|figcaption|center|style|svg|blockquote|pre|ul|ol|dl|form|iframe|video|audio|h[1-6]|p)\b/i;
    const VOID_HTML_RE = /^<(img|br|hr|source|input|meta|link)\b/i;

    while (i < lines.length) {{
      const raw = lines[i];
      const t = raw.trim();

      // A. 多行代码块 ```
      if (t.startsWith('```')) {{
        const lang = t.slice(3).trim();
        const buf = [];
        i++;
        while (i < lines.length && !lines[i].trim().startsWith('```')) {{
          buf.push(lines[i]);
          i++;
        }}
        if (i < lines.length) i++;
        const badge = lang
          ? `<div style="font-size:11px;color:var(--md-sys-color-primary);margin-bottom:4px;font-weight:600;">${{escHtml(lang)}}</div>`
          : '';
        out.push(`<pre>${{badge}}<code>${{highlightCodeBlock(buf.join('\n'), lang)}}</code></pre>`);
        continue;
      }}

      // B. Markdown 表格 (| col1 | col2 | + | --- | --- |)
      if (
        t.startsWith('|') &&
        i + 1 < lines.length &&
        /^\|?[\s:-]+\|[\s|:-]+\|?$/.test(lines[i + 1].trim())
      ) {{
        const parseRow = (rowStr) =>
          rowStr
            .trim()
            .replace(/^\|/, '')
            .replace(/\|$/, '')
            .split('|')
            .map((c) => c.trim());

        const headers = parseRow(raw);
        i += 2;
        const bodyRows = [];
        while (i < lines.length && lines[i].trim().startsWith('|')) {{
          bodyRows.push(parseRow(lines[i]));
          i++;
        }}

        const ths = headers.map((h) => `<th>${{renderInlineRich(h, localImageMap)}}</th>`).join('');
        const trs = bodyRows
          .map(
            (r) =>
              `<tr>${{r.map((c) => `<td>${{renderInlineRich(c, localImageMap)}}</td>`).join('')}}</tr>`
          )
          .join('');
        out.push(`<div class="md-table-wrap"><table class="md-table"><thead><tr>${{ths}}</tr></thead><tbody>${{trs}}</tbody></table></div>`);
        continue;
      }}

      // C. 内嵌 HTML 块（支持单行或多行嵌套标签：div/details/table/style/svg/section/center 等）
      const htmlMatch = t.match(BLOCK_HTML_RE);
      if (htmlMatch) {{
        const tagName = htmlMatch[1].toLowerCase();
        const openRe = new RegExp(`<${{tagName}}\\b(?![^>]*\\/>)`, 'gi');
        const closeRe = new RegExp(`<\\/${{tagName}}\\s*>`, 'gi');
        let depth = 0;
        const countBalance = (line) => {{
          const opens = (line.match(openRe) || []).length;
          const closes = (line.match(closeRe) || []).length;
          return opens - closes;
        }};
        depth += countBalance(raw);
        if (depth <= 0) {{
          out.push(sanitizeEmbedHtml(raw, localImageMap));
          i++;
          continue;
        }}
        const buf = [raw];
        let j = i + 1;
        while (j < lines.length && depth > 0) {{
          buf.push(lines[j]);
          depth += countBalance(lines[j]);
          j++;
        }}
        const blockText = buf.join('\n');
        const simpleWrap = blockText.match(/^<(div|center)\b([^>]*)>\n([\s\S]*)\n<\/\1>$/i);
        if (simpleWrap && !/<[a-z][\s\S]*>/i.test(simpleWrap[3])) {{
          const inner = simpleWrap[3]
            .split('\n')
            .map((l) => renderInlineRich(l, localImageMap))
            .join('<br>');
          out.push(sanitizeEmbedHtml(`<${{simpleWrap[1]}}${{simpleWrap[2]}}>${{inner}}</${{simpleWrap[1]}}>`, localImageMap));
        }} else {{
          out.push(sanitizeEmbedHtml(blockText, localImageMap));
        }}
        i = j;
        continue;
      }}
      if (VOID_HTML_RE.test(t) || t.startsWith('<!--')) {{
        out.push(sanitizeEmbedHtml(raw, localImageMap));
        i++;
        continue;
      }}

      if (!t) {{
        out.push('<div style="height:8px;"></div>');
      }} else if (t === '---' || t === '***') {{
        out.push('<hr>');
      }} else if (raw.startsWith('### ')) {{
        out.push(`<h3>${{renderInlineRich(raw.slice(4), localImageMap)}}</h3>`);
      }} else if (raw.startsWith('## ')) {{
        out.push(`<h2>${{renderInlineRich(raw.slice(3), localImageMap)}}</h2>`);
      }} else if (raw.startsWith('# ')) {{
        out.push(`<h1>${{renderInlineRich(raw.slice(2), localImageMap)}}</h1>`);
      }} else if (raw.startsWith('> ')) {{
        out.push(`<blockquote>${{renderInlineRich(raw.slice(2), localImageMap)}}</blockquote>`);
      }} else if (raw.startsWith('- ') || raw.startsWith('* ')) {{
        out.push(`<div>• ${{renderInlineRich(raw.slice(2), localImageMap)}}</div>`);
      }} else {{
        out.push(`<div>${{renderInlineRich(raw, localImageMap)}}</div>`);
      }}
      i++;
    }}
    return out.join('');
  }}
    window.updateQzoneHeat = (targetId, commentCnt, likesCnt, viewsCnt) => {{
      const el = document.getElementById(`qz-heat-${{targetId}}`);
      if (!el) return;
      const c = typeof commentCnt === 'number' ? commentCnt : parseInt(el.dataset.comments || '0', 10);
      el.dataset.comments = String(c);
      const l = typeof likesCnt === 'number' ? likesCnt : parseInt(el.dataset.likes || '0', 10);
      el.dataset.likes = String(l);
      const v = typeof viewsCnt === 'number' ? viewsCnt : parseInt(el.dataset.views || '0', 10);
      el.dataset.views = String(v);
      const heat = Math.pow(2, Math.min(c, 30)) + 3 * l + v;
      el.textContent = `🔥 热度 ${{heat}}°C`;
    }};

    window.toggleQzoneLike = async (targetType, targetId, btn) => {{
      try {{
        const res = await fetch('/api/like', {{
          method: 'POST',
          headers: {{ 'Content-Type': 'application/json' }},
          body: JSON.stringify({{ target_type: targetType, target_id: targetId }})
        }});
        if (res.status === 401) {{
          alert('请先登录后再点赞');
          return;
        }}
        if (!res.ok) {{
          alert(await res.text());
          return;
        }}
        const data = await res.json();
        btn.classList.toggle('liked', !!data.liked);
        const svg = btn.querySelector('svg');
        if (svg) svg.setAttribute('fill', data.liked ? 'currentColor' : 'none');

        window.updateQzoneHeat(targetId, null, data.likes || 0, null);

        const row = document.getElementById(`qz-likes-row-${{targetId}}`);
        if (!row) return;
        const users = data.liked_users || [];
        if (users.length === 0 && (!data.likes || data.likes <= 0)) {{
          row.style.display = 'none';
          return;
        }}
        row.style.display = 'flex';
        const text = users.length > 1
          ? `${{users.slice(0, 12).join('、')}} 等${{Math.max(data.likes, users.length)}}人赞了`
          : users.length === 1
            ? `${{users[0]}} 赞了`
            : `${{data.likes}} 人赞了`;
        row.innerHTML = `
          <svg class="qz-likes-icon" width="16" height="16" viewBox="0 0 24 24" fill="currentColor">
            <path d="M2 20h2c.55 0 1-.45 1-1v-9c0-.55-.45-1-1-1H2v11zm19.83-7.12c.11-.25.17-.52.17-.8V11c0-1.1-.9-2-2-2h-5.5l.92-4.65c.05-.22.02-.46-.08-.66-.23-.45-.52-.86-.88-1.22L14 2 7.59 8.41C7.21 8.79 7 9.3 7 9.83v7.84C7 18.95 8.05 20 9.34 20h8.11c.7 0 1.36-.37 1.72-.97l2.66-6.15z"/>
          </svg>
          <span>${{text}}</span>
        `;
      }} catch (e) {{
        console.error(e);
      }}
    }};

    window.submitQzoneComment = async (targetType, targetId) => {{
      const input = document.getElementById(`qz-comment-input-${{targetId}}`);
      if (!input) return;
      const content = input.value.trim();
      if (!content) return;
      const parent_id = input.dataset.parentId || null;
      const reply_to = input.dataset.replyTo || null;

      input.disabled = true;
      try {{
        const res = await fetch('/api/comment', {{
          method: 'POST',
          headers: {{ 'Content-Type': 'application/json' }},
          body: JSON.stringify({{ target_type: targetType, target_id: targetId, content, parent_id, reply_to }})
        }});
        if (res.status === 401) {{
          alert('请先登录后再评论');
          return;
        }}
        if (!res.ok) {{
          alert(await res.text());
          return;
        }}
        const data = await res.json();
        const list = document.getElementById(`qz-comments-list-${{targetId}}`);
        if (list) {{
          list.style.display = 'flex';
          const line = document.createElement('div');
          line.className = 'qz-comment-line';
          if (data.comment_uid) line.id = `comment-${{data.comment_uid}}`;

          const uname = data.username || window.__CURRENT_USERNAME__ || '我';
          const av = (data.avatar_url || '').trim();
          if (av) {{
            const img = document.createElement('img');
            img.className = 'qz-comment-avatar';
            img.src = av;
            img.alt = uname;
            line.appendChild(img);
          }} else {{
            const badge = document.createElement('span');
            badge.className = 'qz-comment-avatar qz-comment-avatar-fallback';
            badge.textContent = uname.slice(0, 1);
            line.appendChild(badge);
          }}

          const authorSpan = document.createElement('span');
          authorSpan.className = 'qz-comment-author';
          authorSpan.textContent = uname;
          line.appendChild(authorSpan);

          if (data.reply_to) {{
            const rep = document.createElement('span');
            rep.style.cssText = 'color:var(--md-sys-color-outline);margin:0 4px;font-size:12px;';
            rep.textContent = `回复 @${{data.reply_to}}`;
            line.appendChild(rep);
          }}

          line.appendChild(document.createTextNode(': '));
          const textSpan = document.createElement('span');
          textSpan.className = 'qz-comment-text';
          textSpan.textContent = data.content || content;
          line.appendChild(textSpan);

          if (data.comment_uid) {{
            const replyBtn = document.createElement('button');
            replyBtn.type = 'button';
            replyBtn.textContent = '回复';
            replyBtn.style.cssText = 'border:none;background:transparent;color:var(--md-sys-color-primary);font-size:11px;cursor:pointer;margin-left:8px;padding:0;';
            replyBtn.onclick = () => window.setCommentReply(targetType, targetId, data.comment_uid, uname);
            line.appendChild(replyBtn);

            const delBtn = document.createElement('button');
            delBtn.type = 'button';
            delBtn.textContent = '删除';
            delBtn.style.cssText = 'border:none;background:transparent;color:var(--md-sys-color-error);font-size:11px;cursor:pointer;margin-left:6px;padding:0;';
            delBtn.onclick = () => window.deleteComment(data.comment_uid, delBtn);
            line.appendChild(delBtn);
          }}

          list.appendChild(line);

          const heatEl = document.getElementById(`qz-heat-${{targetId}}`);
          const oldComments = parseInt(heatEl?.dataset.comments || '0', 10);
          window.updateQzoneHeat(targetId, oldComments + 1, null, null);
        }}
        input.value = '';
        window.clearCommentReply(targetType, targetId);
      }} finally {{
        input.disabled = false;
        input.focus();
      }}
    }};

    (() => {{
      let lbItems = [];
      let lbIdx = 0;
      let lbAnimating = false;

      function ensureLightboxDom() {{
        let lb = document.getElementById('m3GalleryLightbox');
        if (lb) return lb;
        lb = document.createElement('div');
        lb.id = 'm3GalleryLightbox';
        lb.className = 'm3-lb-backdrop';
        lb.innerHTML = `
          <button type="button" class="m3-lb-close" id="m3LbClose" aria-label="关闭">×</button>
          <button type="button" class="m3-lb-nav m3-lb-prev" id="m3LbPrev" aria-label="上一张">‹</button>
          <button type="button" class="m3-lb-nav m3-lb-next" id="m3LbNext" aria-label="下一张">›</button>
          <div class="m3-lb-stage" id="m3LbStage"></div>
          <div class="m3-lb-dots" id="m3LbDots"></div>
        `;
        document.body.appendChild(lb);
        lb.addEventListener('click', (e) => {{ if (e.target === lb) closeGalleryLightbox(); }});
        document.getElementById('m3LbClose').onclick = closeGalleryLightbox;
        document.getElementById('m3LbPrev').onclick = (e) => {{ e.stopPropagation(); stepGalleryLightbox(-1); }};
        document.getElementById('m3LbNext').onclick = (e) => {{ e.stopPropagation(); stepGalleryLightbox(1); }};
        document.addEventListener('keydown', (e) => {{
          const box = document.getElementById('m3GalleryLightbox');
          if (!box || !box.classList.contains('open')) return;
          if (e.key === 'Escape') closeGalleryLightbox();
          else if (e.key === 'ArrowLeft') stepGalleryLightbox(-1);
          else if (e.key === 'ArrowRight') stepGalleryLightbox(1);
        }});
        return lb;
      }}

      function closeGalleryLightbox() {{
        const lb = document.getElementById('m3GalleryLightbox');
        if (!lb) return;
        lb.querySelectorAll('video').forEach((v) => {{ try {{ v.pause(); }} catch (_) {{}} }});
        lb.classList.remove('open');
        setTimeout(() => {{ if (!lb.classList.contains('open')) lb.style.display = 'none'; }}, 220);
      }}

      function renderGalleryLightboxItem() {{
        const stage = document.getElementById('m3LbStage');
        const prevBtn = document.getElementById('m3LbPrev');
        const nextBtn = document.getElementById('m3LbNext');
        const dotsRow = document.getElementById('m3LbDots');
        if (!stage || !lbItems.length) return;
        const item = lbItems[lbIdx];
        stage.querySelectorAll('video').forEach((v) => {{ try {{ v.pause(); }} catch (_) {{}} }});
        stage.innerHTML = '';
        const loadingEl = document.createElement('div');
        loadingEl.className = 'm3-lb-loading';
        loadingEl.style.cssText = 'position:absolute;inset:0;z-index:5;background:rgba(17,17,17,0.72);pointer-events:none;';
        loadingEl.innerHTML = `<span class="m3-lb-spinner"></span><span>${{item.isVideo ? '正在缓冲视频预览…' : '正在加载图片…'}}</span>`;
        stage.appendChild(loadingEl);
        const showLbError = (msg) => {{
          loadingEl.remove();
          const errEl = document.createElement('div');
          errEl.className = 'm3-lb-error';
          errEl.innerHTML = `<span>${{msg}}</span>`;
          const retryBtn = document.createElement('button');
          retryBtn.type = 'button';
          retryBtn.className = 'm3-media-retry-btn';
          retryBtn.textContent = '重新加载';
          retryBtn.onclick = (ev) => {{ ev.stopPropagation(); renderGalleryLightboxItem(); }};
          errEl.appendChild(retryBtn);
          stage.appendChild(errEl);
        }};
        if (item.isVideo) {{
          const v = document.createElement('video');
          v.src = item.url;
          v.controls = true;
          v.autoplay = true;
          v.playsInline = true;
          v.preload = 'metadata';
          const markReady = () => {{ loadingEl.remove(); }};
          v.addEventListener('loadedmetadata', markReady, {{ once: true }});
          v.addEventListener('loadeddata', markReady, {{ once: true }});
          v.addEventListener('canplay', markReady, {{ once: true }});
          v.addEventListener('error', () => showLbError('视频加载失败，可能是网络较慢或连接中断'), {{ once: true }});
          stage.appendChild(v);
          if (window.initSanctuaryVideoPlayers) window.initSanctuaryVideoPlayers(stage);
        }} else {{
          const img = document.createElement('img');
          img.alt = '';
          img.decoding = 'async';
          img.style.opacity = '0';
          img.style.transition = 'opacity 0.22s ease';
          img.onload = () => {{ loadingEl.remove(); img.style.opacity = '1'; }};
          img.onerror = () => {{ img.remove(); showLbError('图片加载失败，请检查网络后重试'); }};
          img.src = item.url;
          stage.appendChild(img);
          if (img.complete && img.naturalWidth > 0) {{ loadingEl.remove(); img.style.opacity = '1'; }}
        }}
        const multi = lbItems.length > 1;
        if (prevBtn) prevBtn.style.display = multi ? 'flex' : 'none';
        if (nextBtn) nextBtn.style.display = multi ? 'flex' : 'none';
        if (dotsRow) {{
          dotsRow.style.display = multi ? 'flex' : 'none';
          dotsRow.innerHTML = multi
            ? lbItems.map((_, idx) => `<span class="m3-lb-dot${{idx === lbIdx ? ' active' : ''}}" data-idx="${{idx}}"></span>`).join('')
            : '';
          dotsRow.querySelectorAll('.m3-lb-dot').forEach((d) => {{
            d.onclick = (e) => {{
              e.stopPropagation();
              const nextIdx = parseInt(d.dataset.idx, 10) || 0;
              if (nextIdx === lbIdx || lbAnimating) return;
              const dir = nextIdx > lbIdx ? 1 : -1;
              animateGalleryTransition(nextIdx, dir);
            }};
          }});
        }}
      }}

      function animateGalleryTransition(nextIdx, dir) {{
        const stage = document.getElementById('m3LbStage');
        if (!stage) {{ lbIdx = nextIdx; renderGalleryLightboxItem(); return; }}
        lbAnimating = true;
        const outX = dir > 0 ? '-13%' : '13%';
        const inX = dir > 0 ? '13%' : '-13%';
        stage.style.transition = 'transform 0.16s cubic-bezier(0.4, 0, 1, 1), opacity 0.16s ease';
        stage.style.transform = `translateX(${{outX}})`;
        stage.style.opacity = '0';
        setTimeout(() => {{
          lbIdx = nextIdx;
          renderGalleryLightboxItem();
          stage.style.transition = 'none';
          stage.style.transform = `translateX(${{inX}})`;
          stage.style.opacity = '0';
          void stage.offsetWidth;
          stage.style.transition = 'transform 0.24s cubic-bezier(0.22, 1, 0.36, 1), opacity 0.24s ease';
          stage.style.transform = 'translateX(0)';
          stage.style.opacity = '1';
          setTimeout(() => {{ lbAnimating = false; }}, 245);
        }}, 160);
      }}

      function stepGalleryLightbox(delta) {{
        if (lbItems.length <= 1 || lbAnimating) return;
        const nextIdx = (lbIdx + delta + lbItems.length) % lbItems.length;
        animateGalleryTransition(nextIdx, delta);
      }}

      window.openLightboxGroup = (items, startIdx) => {{
        if (!items || !items.length) return;
        lbItems = items;
        lbIdx = Math.max(0, Math.min(startIdx || 0, items.length - 1));
        const lb = ensureLightboxDom();
        renderGalleryLightboxItem();
        lb.style.display = 'flex';
        void lb.offsetWidth;
        lb.classList.add('open');
      }};

      window.openFeedLightbox = (el) => {{
        if (!el) return;
        const scope = el.closest('.m3-card, .qz-moment-card, .img-grid, .qz-media-grid') || el.parentElement;
        const nodes = scope ? Array.from(scope.querySelectorAll('[data-lb-src]')) : [el];
        const items = nodes.map((n) => ({{
          url: n.dataset.lbSrc || n.getAttribute('src') || '',
          isVideo: n.dataset.lbVideo === '1'
        }})).filter((x) => x.url);
        const idx = Math.max(0, nodes.indexOf(el));
        window.openLightboxGroup(items, idx);
      }};

      window.openLightbox = (url) => {{
        if (!url) return;
        const lower = url.toLowerCase();
        const isV = lower.endsWith('.mp4') || lower.endsWith('.webm') || lower.endsWith('.mov') || lower.endsWith('.m4v') || lower.endsWith('.mkv');
        window.openLightboxGroup([{{ url, isVideo: isV }}], 0);
      }};
    }})();
</script>
</head>
<body>
  <div id="sanctuarySplash" aria-hidden="true">
    <div class="splash-center">
      <div class="splash-welcome">
        <span>Welcome</span>
        <span>to</span>
        <span class="splash-blog-name">{blog_title}</span>
      </div>
      <div class="splash-loading-row">
        <span class="splash-ring"></span>
        <span class="splash-loading-text">loading</span>
      </div>
    </div>
  </div>
  <div id="pjaxProgressBar" aria-hidden="true"></div>
  <canvas id="sanctuarySplashCanvas" aria-hidden="true"></canvas>
  <canvas id="bgTrianglesCanvas" aria-hidden="true"></canvas>
  <div id="sanctuaryCursorDot" aria-hidden="true"></div>
  <div id="sanctuaryCursorRing" aria-hidden="true"></div>
  <div class="container">
    <header class="top-bar">
      <div class="top-left-group">
        <a href="/" class="blog-title">{blog_title}</a>
        <span id="stdClock" class="top-clock" title="标准授时中心校准 · 本地时区">--:--:--</span>
      </div>
      <div class="top-actions">
        <div id="musicPlayerWrap" class="mp-wrap">
          <div class="mp-pill">
            <button type="button" id="mpCoverBtn" class="mp-cover-btn" title="播放 / 暂停">
              <span id="mpCoverSlot" style="width:100%;height:100%;display:flex;align-items:center;justify-content:center;">
                <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 18V5l12-2v13"/><circle cx="6" cy="18" r="3"/><circle cx="18" cy="16" r="3"/></svg>
              </span>
              <span class="mp-cover-play-overlay">
                <svg width="14" height="14" viewBox="0 0 24 24" fill="currentColor"><polygon points="7 4 20 12 7 20 7 4"/></svg>
              </span>
            </button>
            <div class="mp-expanded-body">
              <div class="mp-ctrl-row">
                <button type="button" id="mpPrevBtn" class="mp-icon-btn" title="上一首">
                  <svg width="14" height="14" viewBox="0 0 24 24" fill="currentColor"><rect x="4" y="5" width="2.5" height="14" rx="1"/><polygon points="19 5 8 12 19 19 19 5"/></svg>
                </button>
                <button type="button" id="mpPlayPauseBtn" class="mp-icon-btn" title="播放 / 暂停">
                  <svg width="15" height="15" viewBox="0 0 24 24" fill="currentColor"><polygon points="7 4 20 12 7 20 7 4"/></svg>
                </button>
                <button type="button" id="mpNextBtn" class="mp-icon-btn" title="下一首">
                  <svg width="14" height="14" viewBox="0 0 24 24" fill="currentColor"><polygon points="5 5 16 12 5 19 5 5"/><rect x="17.5" y="5" width="2.5" height="14" rx="1"/></svg>
                </button>
              </div>
              <div class="mp-prog-row">
                <span id="mpTimeText" class="mp-time">0:00/0:00</span>
                <input id="mpSeekBar" class="mp-seek" type="range" min="0" max="1000" value="0">
              </div>
            </div>
            <button type="button" id="mpListBtn" class="mp-list-btn" title="播放列表">
              <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><line x1="4" y1="7" x2="20" y2="7"/><line x1="4" y1="12" x2="20" y2="12"/><line x1="4" y1="17" x2="20" y2="17"/></svg>
            </button>
          </div>
          <div id="mpPlaylistPop" class="mp-playlist-pop"></div>
        </div>
        <button type="button" id="paletteToggleBtn" class="icon-pill-btn" title="自定义网站色调" aria-label="自定义网站色调">
          <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
            <circle cx="13.5" cy="6.5" r=".5" fill="currentColor"/><circle cx="17.5" cy="10.5" r=".5" fill="currentColor"/><circle cx="8.5" cy="7.5" r=".5" fill="currentColor"/><circle cx="6.5" cy="12.5" r=".5" fill="currentColor"/>
            <path d="M12 2C6.5 2 2 6.5 2 12s4.5 10 10 10c.926 0 1.648-.746 1.648-1.688 0-.437-.18-.835-.437-1.125-.29-.289-.438-.652-.438-1.125a1.64 1.64 0 0 1 1.668-1.668h1.996c3.051 0 5.555-2.503 5.555-5.554C21.965 6.012 17.461 2 12 2z"/>
          </svg>
        </button>

        <button type="button" id="themeModeBtn" class="icon-pill-btn" title="切换日/夜间模式" aria-label="切换日/夜间模式">
          <svg id="iconSun" width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" style="display:none;">
            <circle cx="12" cy="12" r="4"/><path d="M12 2v2"/><path d="M12 20v2"/><path d="m4.93 4.93 1.41 1.41"/><path d="m17.66 17.66 1.41 1.41"/><path d="M2 12h2"/><path d="M20 12h2"/><path d="m6.34 17.66-1.41 1.41"/><path d="m19.07 4.93-1.41 1.41"/>
          </svg>
          <svg id="iconMoon" width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
            <path d="M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z"/>
          </svg>
        </button>

        {right_action_html}
      </div>

      <div id="themePopover" class="theme-popover">
        <div style="font-size:13px;font-weight:600;color:var(--md-sys-color-on-surface);">自定义空间色调</div>
        <div style="font-size:11px;color:var(--md-sys-color-on-surface-variant);margin-top:2px;">仅保存在你的当前浏览器中</div>
        <div class="swatch-row">
          <button type="button" class="swatch-btn" data-hue="95" style="background:hsl(95, 28%, 42%);" title="莫奈鼠尾草"></button>
          <button type="button" class="swatch-btn" data-hue="210" style="background:hsl(210, 48%, 48%);" title="晴空湛蓝"></button>
          <button type="button" class="swatch-btn" data-hue="345" style="background:hsl(345, 48%, 52%);" title="樱落绯红"></button>
          <button type="button" class="swatch-btn" data-hue="265" style="background:hsl(265, 42%, 52%);" title="暮色薰衣草"></button>
          <button type="button" class="swatch-btn" data-hue="32" style="background:hsl(32, 55%, 48%);" title="暖阳琥珀"></button>
        </div>
        <div style="display:flex;align-items:center;justify-content:space-between;font-size:12px;color:var(--md-sys-color-on-surface-variant);margin-bottom:6px;">
          <span>自由色相调节</span>
          <span id="hueValueLabel">95°</span>
        </div>
        <input id="hueRangeInput" class="hue-slider" type="range" min="0" max="360" value="95">
      </div>
    </header>

    <main id="pjaxMain">{body_html}</main>
  </div>

  <script>
  (() => {{
    function syncThemeIcons() {{
      const iconSun = document.getElementById('iconSun');
      const iconMoon = document.getElementById('iconMoon');
      if (!iconSun || !iconMoon) return;
      const isDark = document.documentElement.getAttribute('data-theme') === 'dark';
      iconSun.style.display = isDark ? 'block' : 'none';
      iconMoon.style.display = isDark ? 'none' : 'block';
    }}

    function applyHue(h) {{
      document.documentElement.style.setProperty('--brand-hue', h);
      localStorage.setItem('sanctuary_hue', h);
      const hueSlider = document.getElementById('hueRangeInput');
      const hueLabel = document.getElementById('hueValueLabel');
      if (hueSlider) hueSlider.value = h;
      if (hueLabel) hueLabel.textContent = h + '°';
    }}

    function autoGrowTextarea(ta) {{
      ta.style.height = 'auto';
      ta.style.height = Math.max(ta.scrollHeight, 48) + 'px';
    }}

    function fmtVideoTime(sec) {{
      if (!isFinite(sec) || sec < 0) return '0:00';
      const s = Math.floor(sec);
      const m = Math.floor(s / 60);
      const r = s % 60;
      return m + ':' + String(r).padStart(2, '0');
    }}

    window.initSanctuaryVideoPlayers = (root = document) => {{
      const scope = root || document;
      scope.querySelectorAll('video[controls]').forEach((video) => {{
        if (video.dataset.m3PlayerReady === '1') return;
        if (video.classList.contains('album-hero-bg-media')) return;
        video.dataset.m3PlayerReady = '1';
        video.removeAttribute('controls');

        const wrap = document.createElement('div');
        wrap.className = 'm3-video-wrap is-paused';
        wrap.tabIndex = 0;
        const inlineStyle = video.getAttribute('style') || '';
        if (inlineStyle) {{
          wrap.setAttribute('style', inlineStyle);
          wrap.style.opacity = '';
          wrap.style.transition = '';
        }}
        video.style.width = '100%';
        video.style.height = '100%';
        video.style.maxWidth = '100%';
        video.style.maxHeight = 'inherit';
        video.style.border = 'none';
        video.style.margin = '0';
        if (video.parentNode) {{
          video.parentNode.insertBefore(wrap, video);
          wrap.appendChild(video);
        }}

        const osd = document.createElement('div');
        osd.className = 'm3-video-osd';
        wrap.appendChild(osd);
        let osdTimer = null;
        const showOsd = (txt) => {{
          osd.textContent = txt;
          osd.classList.add('show');
          clearTimeout(osdTimer);
          osdTimer = setTimeout(() => osd.classList.remove('show'), 750);
        }};

        const bar = document.createElement('div');
        bar.className = 'm3-video-controls';
        bar.addEventListener('click', (e) => e.stopPropagation());

        const playSvg = '<svg width="15" height="15" viewBox="0 0 24 24" fill="currentColor"><polygon points="6 4 20 12 6 20 6 4"/></svg>';
        const pauseSvg = '<svg width="15" height="15" viewBox="0 0 24 24" fill="currentColor"><rect x="6" y="4" width="4" height="16" rx="1"/><rect x="14" y="4" width="4" height="16" rx="1"/></svg>';
        const volOnSvg = '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5" fill="currentColor" stroke="none"/><path d="M15.54 8.46a5 5 0 0 1 0 7.07"/></svg>';
        const volMuteSvg = '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5" fill="currentColor" stroke="none"/><line x1="23" y1="9" x2="17" y2="15"/><line x1="17" y1="9" x2="23" y2="15"/></svg>';
        const pipSvg = '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><rect x="2" y="4" width="20" height="16" rx="2"/><rect x="11" y="11" width="8" height="6" rx="1" fill="currentColor" stroke="none"/></svg>';
        const fsSvg = '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><polyline points="15 3 21 3 21 9"/><polyline points="9 21 3 21 3 15"/><line x1="21" y1="3" x2="14" y2="10"/><line x1="3" y1="21" x2="10" y2="14"/></svg>';

        const playBtn = document.createElement('button');
        playBtn.type = 'button';
        playBtn.className = 'm3-vbtn';
        playBtn.title = '播放 / 暂停';
        playBtn.innerHTML = playSvg;

        const timeEl = document.createElement('span');
        timeEl.className = 'm3-vtime';
        timeEl.textContent = '0:00 / 0:00';

        const seek = document.createElement('input');
        seek.type = 'range';
        seek.className = 'm3-vseek';
        seek.min = '0';
        seek.max = '1000';
        seek.value = '0';

        const volWrap = document.createElement('div');
        volWrap.className = 'm3-vvol-wrap';
        const muteBtn = document.createElement('button');
        muteBtn.type = 'button';
        muteBtn.className = 'm3-vbtn';
        muteBtn.title = '静音 / 取消静音';
        muteBtn.innerHTML = video.muted ? volMuteSvg : volOnSvg;
        const volSlider = document.createElement('input');
        volSlider.type = 'range';
        volSlider.className = 'm3-vvol';
        volSlider.min = '0';
        volSlider.max = '1';
        volSlider.step = '0.02';
        volSlider.value = String(video.muted ? 0 : video.volume);
        volWrap.appendChild(muteBtn);
        volWrap.appendChild(volSlider);

        const pipBtn = document.createElement('button');
        pipBtn.type = 'button';
        pipBtn.className = 'm3-vbtn';
        pipBtn.title = '小窗播放';
        pipBtn.innerHTML = pipSvg;
        if (!document.pictureInPictureEnabled || video.disablePictureInPicture) {{
          pipBtn.style.display = 'none';
        }}

        const fsBtn = document.createElement('button');
        fsBtn.type = 'button';
        fsBtn.className = 'm3-vbtn';
        fsBtn.title = '全屏';
        fsBtn.innerHTML = fsSvg;

        bar.appendChild(playBtn);
        bar.appendChild(timeEl);
        bar.appendChild(seek);
        bar.appendChild(volWrap);
        bar.appendChild(pipBtn);
        bar.appendChild(fsBtn);
        wrap.appendChild(bar);

        const syncPlay = () => {{
          const paused = video.paused;
          wrap.classList.toggle('is-paused', paused);
          playBtn.innerHTML = paused ? playSvg : pauseSvg;
        }};
        const syncTime = () => {{
          const d = video.duration || 0;
          const c = video.currentTime || 0;
          timeEl.textContent = `${{fmtVideoTime(c)}} / ${{fmtVideoTime(d)}}`;
          if (d > 0) seek.value = String(Math.round((c / d) * 1000));
        }};
        const togglePlay = () => {{
          if (video.paused) video.play().catch(() => {{}}); else video.pause();
        }};

        playBtn.onclick = togglePlay;
        video.addEventListener('click', (e) => {{ e.stopPropagation(); wrap.focus(); togglePlay(); }});
        video.addEventListener('dblclick', (e) => {{ e.stopPropagation(); fsBtn.click(); }});
        video.addEventListener('play', syncPlay);
        video.addEventListener('pause', syncPlay);
        video.addEventListener('loadedmetadata', syncTime);
        video.addEventListener('timeupdate', syncTime);
        seek.addEventListener('input', () => {{
          if (video.duration > 0) video.currentTime = (Number(seek.value) / 1000) * video.duration;
        }});
        muteBtn.onclick = () => {{
          video.muted = !video.muted;
          muteBtn.innerHTML = (video.muted || video.volume === 0) ? volMuteSvg : volOnSvg;
          volSlider.value = video.muted ? '0' : String(video.volume);
        }};
        volSlider.addEventListener('input', () => {{
          const v = Number(volSlider.value);
          video.volume = v;
          video.muted = v === 0;
          muteBtn.innerHTML = video.muted ? volMuteSvg : volOnSvg;
        }});
        pipBtn.onclick = async () => {{
          try {{
            if (document.pictureInPictureElement === video) await document.exitPictureInPicture();
            else if (video.requestPictureInPicture) await video.requestPictureInPicture();
          }} catch (_) {{}}
        }};
        fsBtn.onclick = () => {{
          if (document.fullscreenElement) document.exitFullscreen().catch(() => {{}});
          else if (wrap.requestFullscreen) wrap.requestFullscreen().catch(() => {{}});
          else if (video.webkitEnterFullscreen) video.webkitEnterFullscreen();
        }};
        wrap.addEventListener('keydown', (e) => {{
          if (e.key === 'ArrowLeft') {{
            e.preventDefault(); e.stopPropagation();
            video.currentTime = Math.max(0, (video.currentTime || 0) - 15);
            showOsd('-15s');
          }} else if (e.key === 'ArrowRight') {{
            e.preventDefault(); e.stopPropagation();
            const maxT = isFinite(video.duration) ? video.duration : (video.currentTime || 0) + 15;
            video.currentTime = Math.min(maxT, (video.currentTime || 0) + 15);
            showOsd('+15s');
          }} else if (e.key === ' ') {{
            e.preventDefault(); e.stopPropagation();
            togglePlay();
          }}
        }});
        wrap.addEventListener('mouseenter', () => {{ window.__HOVERED_M3_VIDEO__ = {{ video, showOsd }}; }});
        wrap.addEventListener('mouseleave', () => {{ if (window.__HOVERED_M3_VIDEO__?.video === video) window.__HOVERED_M3_VIDEO__ = null; }});
        syncPlay();
        syncTime();
      }});
    }};

    if (!window.__M3_VIDEO_KEY_BOUND__) {{
      window.__M3_VIDEO_KEY_BOUND__ = true;
      document.addEventListener('keydown', (e) => {{
        if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return;
        const tag = (e.target && e.target.tagName) || '';
        if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT' || e.target?.isContentEditable) return;
        const active = window.__HOVERED_M3_VIDEO__;
        if (active && active.video && document.contains(active.video)) {{
          e.preventDefault();
          e.stopPropagation();
          const delta = e.key === 'ArrowLeft' ? -15 : 15;
          const maxT = isFinite(active.video.duration) ? active.video.duration : (active.video.currentTime || 0) + 15;
          active.video.currentTime = Math.min(maxT, Math.max(0, (active.video.currentTime || 0) + delta));
          active.showOsd(delta < 0 ? '-15s' : '+15s');
        }}
      }}, true);
    }}

    if (!window.__BG_TRIANGLES_READY__) {{
      window.__BG_TRIANGLES_READY__ = true;
      const canvas = document.getElementById('bgTrianglesCanvas');
      const _isTouchMobile = window.matchMedia && window.matchMedia('(hover: none) and (pointer: coarse)').matches;
      const _isSmallViewport = window.matchMedia && window.matchMedia('(max-width: 720px)').matches;
      if (canvas && (_isTouchMobile || _isSmallViewport)) {{
        canvas.style.display = 'none';
      }} else if (canvas) {{
        const ctx = canvas.getContext('2d');
        let w = 0, h = 0, cols = 0, rows = 0, pts = [];
        const mouse = {{ x: -9999, y: -9999, active: false }};
        const cell = 128;
        const isTouchMobile = false;
        const reduced = window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
        const useStaticBg = reduced;
        let cachedHue = parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--brand-hue')) || 95;
        let cachedDark = document.documentElement.getAttribute('data-theme') === 'dark';

        const syncBgThemeCache = () => {{
          cachedHue = parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--brand-hue')) || 95;
          cachedDark = document.documentElement.getAttribute('data-theme') === 'dark';
        }};

        const buildMesh = (force) => {{
          const newW = window.innerWidth;
          const newH = isTouchMobile ? Math.max(window.innerHeight, window.screen ? window.screen.height : 0) : window.innerHeight;
          // 移动端上下滑动时地址栏伸缩只会触发高度微变 resize；忽略此类变化避免清空画布导致整屏闪烁
          if (!force && isTouchMobile && w > 0 && Math.abs(newW - w) < 2) {{
            return;
          }}
          w = newW;
          h = newH;
          const dpr = Math.min(window.devicePixelRatio || 1, isTouchMobile ? 1.5 : 2);
          canvas.width = w * dpr;
          canvas.height = h * dpr;
          ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
          cols = Math.ceil(w / cell) + 3;
          rows = Math.ceil(h / cell) + 3;
          pts = [];
          for (let r = 0; r < rows; r++) {{
            for (let c = 0; c < cols; c++) {{
              const bx = (c - 1) * cell + (Math.random() - 0.5) * cell * 0.58;
              const by = (r - 1) * cell + (Math.random() - 0.5) * cell * 0.58;
              pts.push({{
                bx, by, x: bx, y: by,
                px: Math.random() * Math.PI * 2,
                py: Math.random() * Math.PI * 2,
                sx: 0.35 + Math.random() * 0.45,
                sy: 0.35 + Math.random() * 0.45,
                amp: 10 + Math.random() * 14
              }});
            }}
          }}
        }};

        const renderFrame = (t) => {{
          const sec = (t || 0) * 0.001;
          ctx.clearRect(0, 0, w, h);
          const hue = cachedHue;
          const isDark = cachedDark;
          const radius = 260;

          for (let i = 0; i < pts.length; i++) {{
            const p = pts[i];
            let nx = p.bx + Math.sin(sec * p.sx + p.px) * p.amp;
            let ny = p.by + Math.cos(sec * p.sy + p.py) * p.amp;
            if (!useStaticBg && mouse.active) {{
              const dx = mouse.x - nx;
              const dy = mouse.y - ny;
              const dist = Math.hypot(dx, dy);
              if (dist > 1 && dist < radius) {{
                const f = Math.pow(1 - dist / radius, 1.8) * 16;
                nx += (dx / dist) * f;
                ny += (dy / dist) * f;
              }}
            }}
            p.x = nx;
            p.y = ny;
          }}

          for (let r = 0; r < rows - 1; r++) {{
            for (let c = 0; c < cols - 1; c++) {{
              const p0 = pts[r * cols + c];
              const p1 = pts[r * cols + c + 1];
              const p2 = pts[(r + 1) * cols + c];
              const p3 = pts[(r + 1) * cols + c + 1];
              const tris = (r + c) % 2 === 0 ? [[p0, p1, p3], [p0, p3, p2]] : [[p0, p1, p2], [p1, p3, p2]];
              for (let k = 0; k < 2; k++) {{
                const [a, b, d] = tris[k];
                let glow = 0;
                if (!useStaticBg && mouse.active) {{
                  const cx = (a.x + b.x + d.x) / 3;
                  const cy = (a.y + b.y + d.y) / 3;
                  const dist = Math.hypot(mouse.x - cx, mouse.y - cy);
                  if (dist < radius) glow = Math.pow(1 - dist / radius, 1.6);
                }}
                const shade = ((r * 7 + c * 13 + k * 5) % 11) / 10;
                const fillAlpha = (isDark ? 0.025 + shade * 0.032 : 0.035 + shade * 0.04) + glow * (isDark ? 0.11 : 0.12);
                const strokeAlpha = (isDark ? 0.055 : 0.065) + glow * 0.16;
                const lightPct = isDark ? (26 + shade * 18 + glow * 26) : (62 - shade * 12 + glow * 16);
                ctx.beginPath();
                ctx.moveTo(a.x, a.y);
                ctx.lineTo(b.x, b.y);
                ctx.lineTo(d.x, d.y);
                ctx.closePath();
                ctx.fillStyle = `hsla(${{hue}}, 38%, ${{lightPct}}%, ${{fillAlpha.toFixed(3)}})`;
                ctx.fill();
                ctx.strokeStyle = `hsla(${{hue}}, 42%, ${{isDark ? 68 : 48}}%, ${{strokeAlpha.toFixed(3)}})`;
                ctx.lineWidth = 0.7;
                ctx.stroke();
              }}
            }}
          }}
          if (!useStaticBg) requestAnimationFrame(renderFrame);
        }};

        buildMesh(true);
        window.addEventListener('resize', () => {{
          buildMesh(false);
          if (useStaticBg) renderFrame(0);
        }}, {{ passive: true }});
        if (!useStaticBg) {{
          window.addEventListener('pointermove', (e) => {{ mouse.x = e.clientX; mouse.y = e.clientY; mouse.active = true; }});
          window.addEventListener('pointerleave', () => {{ mouse.active = false; }});
        }}
        if (window.MutationObserver) {{
          const mo = new MutationObserver(() => {{
            syncBgThemeCache();
            if (useStaticBg) renderFrame(0);
          }});
          mo.observe(document.documentElement, {{ attributes: true, attributeFilter: ['data-theme', 'style'] }});
        }}
        requestAnimationFrame(renderFrame);
      }}
    }}

    function initShellDynamicParts() {{
      document.querySelectorAll('.md-rich-target').forEach((box) => {{
        const srcEl = box.previousElementSibling;
        if (!srcEl || !srcEl.classList.contains('md-json-source')) return;
        try {{
          const raw = JSON.parse(srcEl.textContent || '""');
          box.innerHTML = renderMarkdownFull(raw);
        }} catch (_) {{}}
      }});

      document.querySelectorAll('textarea').forEach((ta) => {{
        autoGrowTextarea(ta);
        if (!ta.dataset.autogrowReady) {{
          ta.dataset.autogrowReady = '1';
          ta.addEventListener('input', () => autoGrowTextarea(ta));
        }}
      }});

      window.initSanctuaryMediaPreviews = (root = document) => {{
        const scope = root || document;
        scope.querySelectorAll('.m3-media-tile, .qz-media-tile').forEach((tile) => {{
          if (tile.dataset.m3PreviewReady === '1') return;
          tile.dataset.m3PreviewReady = '1';
          const v = tile.querySelector('video');
          if (!v) {{
            const posterImg = tile.querySelector('img.m3-video-poster-img');
            if (!posterImg) return;
            if (posterImg.complete && posterImg.naturalWidth > 0) {{
              tile.classList.add('is-loaded');
              return;
            }}
            posterImg.addEventListener('load', () => {{
              tile.classList.remove('is-error');
              tile.classList.add('is-loaded');
            }}, {{ once: true }});
            posterImg.addEventListener('error', () => {{
              tile.classList.remove('is-loaded');
              tile.classList.add('is-error');
            }}, {{ once: true }});
            return;
          }}
          let slowTimer = null;
          const clearHints = () => {{
            if (slowTimer) {{ clearTimeout(slowTimer); slowTimer = null; }}
            const hint = tile.querySelector('.m3-media-slow-hint');
            if (hint) hint.remove();
            const err = tile.querySelector('.m3-media-error');
            if (err) err.remove();
          }};
          const markLoaded = () => {{
            clearHints();
            tile.classList.remove('is-error');
            tile.classList.add('is-loaded');
          }};
          const markError = () => {{
            clearHints();
            tile.classList.remove('is-loaded');
            tile.classList.add('is-error');
            const err = document.createElement('div');
            err.className = 'm3-media-error';
            err.innerHTML = '<span>视频预览加载失败</span>';
            const btn = document.createElement('button');
            btn.type = 'button';
            btn.className = 'm3-media-retry-btn';
            btn.textContent = '重试';
            btn.onclick = (ev) => {{
              ev.stopPropagation();
              tile.classList.remove('is-error');
              clearHints();
              startSlowTimer();
              try {{ v.load(); }} catch (_) {{}}
            }};
            err.appendChild(btn);
            tile.appendChild(err);
          }};
          const startSlowTimer = () => {{
            if (slowTimer) clearTimeout(slowTimer);
            slowTimer = setTimeout(() => {{
              if (tile.classList.contains('is-loaded') || tile.classList.contains('is-error')) return;
              if (!tile.querySelector('.m3-media-slow-hint')) {{
                const hint = document.createElement('span');
                hint.className = 'm3-media-slow-hint';
                hint.textContent = '网络较慢，正在加载预览…';
                tile.appendChild(hint);
              }}
            }}, 3200);
          }};
          const attachVideoListeners = () => {{
            startSlowTimer();
            v.addEventListener('loadeddata', markLoaded);
            v.addEventListener('canplay', markLoaded);
            v.addEventListener('loadedmetadata', () => {{
              if (v.videoWidth > 0) markLoaded();
            }});
            v.addEventListener('error', markError);
          }};
          if (v.readyState >= 2 || (v.videoWidth > 0 && v.readyState >= 1)) {{
            markLoaded();
          }} else if (v.poster) {{
            startSlowTimer();
            const probe = new Image();
            probe.decoding = 'async';
            probe.onload = () => {{ markLoaded(); }};
            probe.onerror = () => {{
              if (v.dataset.posterFallbackDone === '1') return;
              v.dataset.posterFallbackDone = '1';
              v.removeAttribute('poster');
              if (v.preload === 'none') {{
                v.preload = 'metadata';
              }}
              attachVideoListeners();
              if (v.readyState === 0) {{
                try {{ v.load(); }} catch (_) {{}}
              }}
            }};
            probe.src = v.poster;
          }} else {{
            attachVideoListeners();
          }}
        }});
        scope.querySelectorAll('img.qz-media-item, .img-grid img').forEach((img) => {{
          if (img.dataset.m3ImgReady === '1') return;
          img.dataset.m3ImgReady = '1';
          if (!img.getAttribute('decoding')) img.decoding = 'async';
          if (img.complete && img.naturalWidth > 0) {{
            img.classList.add('is-loaded');
          }} else {{
            img.addEventListener('load', () => {{
              img.classList.remove('is-error');
              img.classList.add('is-loaded');
            }});
            img.addEventListener('error', () => {{
              img.classList.remove('is-loaded');
              img.classList.add('is-error');
            }});
          }}
        }});
      }};
      window.initSanctuaryVideoPlayers(document);
      window.initSanctuaryMediaPreviews(document);
      syncThemeIcons();
      const initialHue = localStorage.getItem('sanctuary_hue') || '95';
      applyHue(initialHue);

      const sysDarkMq = window.matchMedia && window.matchMedia('(prefers-color-scheme: dark)');
      if (sysDarkMq && !window.__SYS_THEME_MQ_BOUND__) {{
        window.__SYS_THEME_MQ_BOUND__ = true;
        sysDarkMq.addEventListener('change', (ev) => {{
          if (localStorage.getItem('sanctuary_theme')) return;
          if (ev.matches) document.documentElement.setAttribute('data-theme', 'dark');
          else document.documentElement.removeAttribute('data-theme');
          syncThemeIcons();
        }});
      }}

      const themeBtn = document.getElementById('themeModeBtn');
      if (themeBtn && !themeBtn.dataset.bound) {{
        themeBtn.dataset.bound = '1';
        themeBtn.addEventListener('click', () => {{
          const applyToggle = () => {{
            const isDark = document.documentElement.getAttribute('data-theme') === 'dark';
            if (isDark) {{
              document.documentElement.removeAttribute('data-theme');
              localStorage.setItem('sanctuary_theme', 'light');
            }} else {{
              document.documentElement.setAttribute('data-theme', 'dark');
              localStorage.setItem('sanctuary_theme', 'dark');
            }}
            syncThemeIcons();
          }};
          const rect = themeBtn.getBoundingClientRect();
          const x = rect.left + rect.width / 2;
          const y = rect.top + rect.height / 2;
          const endRadius = Math.hypot(Math.max(x, window.innerWidth - x), Math.max(y, window.innerHeight - y));
          const reduced = window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
          if (!document.startViewTransition || reduced) {{
            applyToggle();
            return;
          }}
          const transition = document.startViewTransition(() => applyToggle());
          transition.ready.then(() => {{
            document.documentElement.animate(
              {{
                clipPath: [
                  `circle(0px at ${{x}}px ${{y}}px)`,
                  `circle(${{endRadius}}px at ${{x}}px ${{y}}px)`
                ]
              }},
              {{
                duration: 520,
                easing: 'cubic-bezier(0.22, 1, 0.36, 1)',
                pseudoElement: '::view-transition-new(root)'
              }}
            );
          }}).catch(() => {{}});
        }});
      }}

      const paletteBtn = document.getElementById('paletteToggleBtn');
      const popover = document.getElementById('themePopover');
      if (paletteBtn && popover && !paletteBtn.dataset.bound) {{
        paletteBtn.dataset.bound = '1';
        paletteBtn.addEventListener('click', (e) => {{
          e.stopPropagation();
          popover.classList.toggle('open');
        }});
      }}

      document.querySelectorAll('.swatch-btn').forEach((btn) => {{
        if (btn.dataset.bound) return;
        btn.dataset.bound = '1';
        btn.addEventListener('click', () => applyHue(btn.dataset.hue));
      }});

      const hueSlider = document.getElementById('hueRangeInput');
      if (hueSlider && !hueSlider.dataset.bound) {{
        hueSlider.dataset.bound = '1';
        hueSlider.addEventListener('input', () => applyHue(hueSlider.value));
      }}
    }}

    initShellDynamicParts();

    document.addEventListener('click', (e) => {{
      const popover = document.getElementById('themePopover');
      const paletteBtn = document.getElementById('paletteToggleBtn');
      if (popover && !popover.contains(e.target) && e.target !== paletteBtn) {{
        popover.classList.remove('open');
      }}
    }});

    const PJAX_CACHE_TTL = 60000;
    const PJAX_CACHE_MAX = 24;
    const pjaxCache = new Map();
    const pjaxInflight = new Map();
    let navAbortCtrl = null;
    let pjaxBarTimer = null;

    function pjaxSetBar(pct, active) {{
      const bar = document.getElementById('pjaxProgressBar');
      if (!bar) return;
      if (active) {{
        bar.classList.add('active');
        bar.style.width = pct + '%';
      }} else {{
        bar.style.width = '100%';
        clearTimeout(pjaxBarTimer);
        pjaxBarTimer = setTimeout(() => {{
          bar.classList.remove('active');
          bar.style.width = '0';
        }}, 180);
      }}
    }}

    function pjaxCacheKey(u) {{
      return u.pathname + u.search;
    }}

    function pjaxCanCache(u) {{
      return u.origin === location.origin
        && u.pathname !== '/logout'
        && u.pathname !== '/login'
        && !u.pathname.startsWith('/admin');
    }}

    function pjaxCacheSet(key, entry) {{
      if (pjaxCache.has(key)) pjaxCache.delete(key);
      pjaxCache.set(key, entry);
      if (pjaxCache.size > PJAX_CACHE_MAX) {{
        const oldest = pjaxCache.keys().next().value;
        if (oldest !== undefined) pjaxCache.delete(oldest);
      }}
    }}

    function pjaxCacheGet(key) {{
      const item = pjaxCache.get(key);
      if (!item) return null;
      if (Date.now() - item.ts > PJAX_CACHE_TTL) {{
        pjaxCache.delete(key);
        return null;
      }}
      return item;
    }}

    function pjaxPrefetch(rawUrl) {{
      let u;
      try {{ u = new URL(rawUrl, location.href); }} catch (_) {{ return; }}
      if (!pjaxCanCache(u)) return;
      const key = pjaxCacheKey(u);
      if (key === pjaxCacheKey(location) || pjaxCacheGet(key) || pjaxInflight.has(key)) return;
      const p = fetch(u.href, {{ credentials: 'same-origin' }})
        .then((res) => (res.ok ? res.text().then((html) => ({{ html, url: res.url || u.href, ts: Date.now() }})) : null))
        .then((entry) => {{
          if (entry) pjaxCacheSet(key, entry);
          return entry;
        }})
        .catch(() => null)
        .finally(() => {{ pjaxInflight.delete(key); }});
      pjaxInflight.set(key, p);
    }}

    document.addEventListener('submit', () => {{ pjaxCache.clear(); }}, true);

    ['pointerenter', 'pointerdown'].forEach((evt) => {{
      document.addEventListener(evt, (e) => {{
        const a = e.target && e.target.closest ? e.target.closest('a[href]') : null;
        if (!a || a.target === '_blank' || a.hasAttribute('download') || a.dataset.noPjax !== undefined) return;
        const rawHref = a.getAttribute('href');
        if (!rawHref || rawHref.startsWith('#') || rawHref.startsWith('mailto:') || rawHref.startsWith('tel:') || rawHref.startsWith('javascript:')) return;
        pjaxPrefetch(a.href);
      }}, {{ capture: true, passive: true }});
    }});

    window.addEventListener('load', () => {{
      const tabs = ['/', '/moments', '/logs', '/albums', '/ama'];
      const run = () => {{
        tabs.forEach((p, idx) => {{
          setTimeout(() => pjaxPrefetch(p), idx * 350);
        }});
      }};
      if (window.requestIdleCallback) window.requestIdleCallback(run, {{ timeout: 1500 }});
      else setTimeout(run, 800);
    }});

    window.pjaxNavigate = async (rawUrl, push = true) => {{
      let url;
      try {{
        url = new URL(rawUrl, location.href);
      }} catch (_) {{
        location.href = rawUrl;
        return;
      }}
      if (url.origin !== location.origin || url.pathname === '/logout') {{
        location.href = url.href;
        return;
      }}

      const curMain = document.getElementById('pjaxMain');
      if (!curMain) {{
        location.href = url.href;
        return;
      }}

      if (navAbortCtrl) navAbortCtrl.abort();
      navAbortCtrl = new AbortController();
      const signal = navAbortCtrl.signal;
      const key = pjaxCacheKey(url);

      try {{
        let entry = pjaxCanCache(url) ? pjaxCacheGet(key) : null;
        if (!entry) {{
          pjaxSetBar(32, true);
          if (pjaxInflight.has(key)) {{
            entry = await pjaxInflight.get(key);
          }} else {{
            const res = await fetch(url.href, {{ credentials: 'same-origin', signal }});
            if (!res.ok) {{
              pjaxSetBar(100, false);
              location.href = url.href;
              return;
            }}
            const html = await res.text();
            entry = {{ html, url: res.url || url.href, ts: Date.now() }};
            if (pjaxCanCache(url)) pjaxCacheSet(key, entry);
          }}
        }}
        if (!entry || signal.aborted) {{
          pjaxSetBar(100, false);
          return;
        }}

        const doc = new DOMParser().parseFromString(entry.html, 'text/html');
        const nextMain = doc.getElementById('pjaxMain');
        if (!nextMain) {{
          pjaxSetBar(100, false);
          location.href = url.href;
          return;
        }}

        if (typeof window.__pjaxCleanup === 'function') {{
          try {{ window.__pjaxCleanup(); }} catch (_) {{}}
          window.__pjaxCleanup = null;
        }}

        curMain.innerHTML = nextMain.innerHTML;
        document.title = doc.title || document.title;
        const nextDesc = doc.querySelector('meta[name="description"]');
        const curDesc = document.querySelector('meta[name="description"]');
        if (nextDesc && curDesc) curDesc.setAttribute('content', nextDesc.getAttribute('content') || '');
        const nextCanon = doc.querySelector('link[rel="canonical"]');
        const curCanon = document.querySelector('link[rel="canonical"]');
        if (nextCanon && curCanon) curCanon.setAttribute('href', nextCanon.getAttribute('href') || '');

        const finalUrl = entry.url || url.href;
        if (push && finalUrl !== location.href) {{
          history.pushState({{ pjax: true }}, '', finalUrl);
        }}

        let floatIdx = 0;
        Array.from(curMain.children).forEach((child) => {{
          const tag = child.tagName;
          if (tag === 'SCRIPT' || tag === 'STYLE' || child.classList.contains('nav-grid') || child.id === 'ownerFabBtn' || child.id === 'ownerFabMenu') {{
            return;
          }}
          child.style.animationDelay = Math.min(floatIdx * 28, 140) + 'ms';
          floatIdx += 1;
        }});

        curMain.classList.remove('pjax-leaving');
        void curMain.offsetWidth;
        curMain.classList.add('pjax-entering');

        initShellDynamicParts();

        curMain.querySelectorAll('script').forEach((oldScript) => {{
          if (oldScript.type && oldScript.type !== 'text/javascript' && oldScript.type !== 'module') return;
          const s = document.createElement('script');
          if (oldScript.type) s.type = oldScript.type;
          if (oldScript.src) {{ s.src = oldScript.src; }} else {{ s.textContent = oldScript.textContent; }}
          oldScript.replaceWith(s);
        }});

        if (url.hash) {{
          const target = document.getElementById(url.hash.slice(1));
          if (target) target.scrollIntoView();
          else window.scrollTo(0, 0);
        }} else {{
          window.scrollTo(0, 0);
        }}
        pjaxSetBar(100, false);
      }} catch (err) {{
        pjaxSetBar(100, false);
        if (err && err.name === 'AbortError') return;
        location.href = url.href;
      }}
    }};

    document.addEventListener('click', (e) => {{
      if (e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
      const a = e.target.closest('a[href]');
      if (!a || a.target === '_blank' || a.hasAttribute('download') || a.dataset.noPjax !== undefined) return;
      const rawHref = a.getAttribute('href');
      if (!rawHref || rawHref.startsWith('#') || rawHref.startsWith('mailto:') || rawHref.startsWith('tel:') || rawHref.startsWith('javascript:')) return;
      let url;
      try {{ url = new URL(a.href, location.href); }} catch (_) {{ return; }}
      if (url.origin !== location.origin || url.pathname === '/logout') return;
      if (url.pathname === location.pathname && url.search === location.search && url.hash) return;
      e.preventDefault();
      window.pjaxNavigate(url.href, true);
    }});

    window.addEventListener('popstate', () => {{
      window.pjaxNavigate(location.href, false);
    }});

    // =========================================================================
    // 自定义光标（隐藏原生指针；白点 0 延迟跟随 + 高帧率自适应模糊动效外环）
    // =========================================================================
    (() => {{
      if (!window.matchMedia || !window.matchMedia('(hover: hover) and (pointer: fine)').matches) return;
      const dot = document.getElementById('sanctuaryCursorDot');
      const ring = document.getElementById('sanctuaryCursorRing');
      if (!dot || !ring) return;
      document.documentElement.classList.add('has-custom-cursor');

      let mx = -100, my = -100;
      let rx = -100, ry = -100;
      let lastTs = 0;
      let visible = false;
      const HOVER_SEL = 'a, button, [role="button"], input, textarea, select, label, .m3-media-tile, .qz-media-tile, .mp-track-row, .m3-lb-dot, .album-card, .photo-tile';

      document.addEventListener('mousemove', (e) => {{
        mx = e.clientX;
        my = e.clientY;
        dot.style.transform = `translate3d(${{mx}}px, ${{my}}px, 0) translate(-50%, -50%)`;
        if (!visible) {{
          rx = mx;
          ry = my;
          visible = true;
          dot.style.opacity = '1';
          ring.style.opacity = '1';
        }}
        const hit = e.target && e.target.closest ? e.target.closest(HOVER_SEL) : null;
        ring.classList.toggle('hovering', !!hit);
      }}, {{ passive: true }});

      document.addEventListener('mouseleave', () => {{
        visible = false;
        dot.style.opacity = '0';
        ring.style.opacity = '0';
      }});

      document.addEventListener('mousedown', () => {{
        ring.classList.add('pressing');
        dot.style.transform = `translate3d(${{mx}}px, ${{my}}px, 0) translate(-50%, -50%) scale(0.8)`;
      }});
      document.addEventListener('mouseup', () => {{
        ring.classList.remove('pressing');
        dot.style.transform = `translate3d(${{mx}}px, ${{my}}px, 0) translate(-50%, -50%)`;
      }});

      function tickCursor(ts) {{
        const dt = lastTs ? Math.min(0.05, Math.max(0.001, (ts - lastTs) / 1000)) : 1 / 120;
        lastTs = ts;
        if (visible) {{
          const ease = 1 - Math.exp(-26 * dt);
          rx += (mx - rx) * ease;
          ry += (my - ry) * ease;
          const dx = mx - rx;
          const dy = my - ry;
          const dist = Math.hypot(dx, dy);
          if (dist > 0.6) {{
            const angle = Math.atan2(dy, dx);
            const stretch = Math.min(0.28, dist * 0.008);
            const blurPx = Math.min(3.2, dist * 0.09);
            ring.style.transform = `translate3d(${{rx.toFixed(2)}}px, ${{ry.toFixed(2)}}px, 0) translate(-50%, -50%) rotate(${{angle.toFixed(3)}}rad) scale(${{(1 + stretch).toFixed(3)}}, ${{(1 - stretch * 0.55).toFixed(3)}})`;
            ring.style.filter = blurPx > 0.25 ? `blur(${{blurPx.toFixed(2)}}px)` : 'none';
          }} else {{
            rx = mx;
            ry = my;
            ring.style.transform = `translate3d(${{rx.toFixed(2)}}px, ${{ry.toFixed(2)}}px, 0) translate(-50%, -50%)`;
            ring.style.filter = 'none';
          }}
        }}
        requestAnimationFrame(tickCursor);
      }}
      requestAnimationFrame(tickCursor);
    }})();

    // =========================================================================
    // 顶端左侧：访问者本地时区 + 标准授时中心时间校准 (HH:MM:SS)
    // =========================================================================
    (() => {{
      const clockEl = document.getElementById('stdClock');
      if (!clockEl) return;
      let offsetMs = 0;

      async function syncClock() {{
        try {{
          const t0 = Date.now();
          const res = await fetch('/api/time', {{ cache: 'no-store' }});
          const t1 = Date.now();
          if (!res.ok) return;
          const data = await res.json();
          if (typeof data.server_utc_ms === 'number') {{
            const serverNow = data.server_utc_ms + (t1 - t0) / 2;
            offsetMs = serverNow - t1;
            clockEl.title = data.synced
              ? '已与国家授时中心标准时间同步 · 当前为您的本地时区'
              : '服务端时间同步中 · 当前为您的本地时区';
          }}
        }} catch (_) {{}}
      }}

      function renderClock() {{
        const d = new Date(Date.now() + offsetMs);
        const hh = String(d.getHours()).padStart(2, '0');
        const mm = String(d.getMinutes()).padStart(2, '0');
        const ss = String(d.getSeconds()).padStart(2, '0');
        const txt = `${{hh}}:${{mm}}:${{ss}}`;
        if (clockEl.textContent !== txt) clockEl.textContent = txt;
      }}

      syncClock();
      setInterval(syncClock, 300000);
      renderClock();
      setInterval(renderClock, 250);
    }})();

    // =========================================================================
    // 顶端右侧：音乐播放器控件（支持默认折叠、展开控制、列表循环、博主上传与长按拖拽排序）
    // =========================================================================
    (() => {{
      const wrap = document.getElementById('musicPlayerWrap');
      const coverBtn = document.getElementById('mpCoverBtn');
      const coverSlot = document.getElementById('mpCoverSlot');
      const prevBtn = document.getElementById('mpPrevBtn');
      const playPauseBtn = document.getElementById('mpPlayPauseBtn');
      const nextBtn = document.getElementById('mpNextBtn');
      const timeText = document.getElementById('mpTimeText');
      const seekBar = document.getElementById('mpSeekBar');
      const listBtn = document.getElementById('mpListBtn');
      const playlistPop = document.getElementById('mpPlaylistPop');
      if (!wrap || !coverBtn || !playlistPop) return;

      const audio = new Audio();
      audio.preload = 'metadata';

      let tracks = [];
      let curIdx = 0;
      let isOwner = false;
      let isSeeking = false;

      const NOTE_SVG = '<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 18V5l12-2v13"/><circle cx="6" cy="18" r="3"/><circle cx="18" cy="16" r="3"/></svg>';
      const PLAY_SVG = '<svg width="15" height="15" viewBox="0 0 24 24" fill="currentColor"><polygon points="7 4 20 12 7 20 7 4"/></svg>';
      const PAUSE_SVG = '<svg width="15" height="15" viewBox="0 0 24 24" fill="currentColor"><rect x="6" y="4" width="4" height="16" rx="1"/><rect x="14" y="4" width="4" height="16" rx="1"/></svg>';

      function fmtSec(sec) {{
        if (!Number.isFinite(sec) || sec < 0) sec = 0;
        const s = Math.floor(sec);
        const m = Math.floor(s / 60);
        const r = s % 60;
        return m + ':' + String(r).padStart(2, '0');
      }}

      function coverUrl(track) {{
        return '/api/music/cover/' + encodeURIComponent(track.filename);
      }}

      function streamUrl(track) {{
        return '/api/music/stream/' + encodeURIComponent(track.filename);
      }}

      function updateCoverView() {{
        const t = tracks[curIdx];
        if (!t || !t.has_cover) {{
          coverSlot.innerHTML = NOTE_SVG;
          return;
        }}
        const url = coverUrl(t);
        const img = document.createElement('img');
        img.className = 'mp-cover-img';
        img.alt = t.title || '';
        img.src = url;
        img.onerror = () => {{ coverSlot.innerHTML = NOTE_SVG; }};
        coverSlot.innerHTML = '';
        coverSlot.appendChild(img);
      }}

      function updatePlayStateUi() {{
        const playing = !audio.paused && !audio.ended;
        wrap.classList.toggle('is-playing', playing);
        if (playing) wrap.classList.add('expanded');
        playPauseBtn.innerHTML = playing ? PAUSE_SVG : PLAY_SVG;
      }}

      function updateTimeUi() {{
        const cur = audio.currentTime || 0;
        const t = tracks[curIdx];
        const dur = Number.isFinite(audio.duration) && audio.duration > 0 ? audio.duration : (t ? (t.duration_sec || 0) : 0);
        timeText.textContent = `${{fmtSec(cur)}}/${{fmtSec(dur)}}`;
        if (!isSeeking && dur > 0) {{
          seekBar.value = String(Math.round((cur / dur) * 1000));
        }}
      }}

      function loadTrack(idx, autoPlay) {{
        if (!tracks.length) return;
        curIdx = ((idx % tracks.length) + tracks.length) % tracks.length;
        const t = tracks[curIdx];
        const nextSrc = streamUrl(t);
        if (!audio.src || !audio.src.endsWith(nextSrc)) {{
          audio.src = nextSrc;
        }}
        updateCoverView();
        updateTimeUi();
        renderPlaylist();
        if (autoPlay) {{
          wrap.classList.add('expanded');
          audio.play().then(updatePlayStateUi).catch(() => updatePlayStateUi());
        }} else {{
          updatePlayStateUi();
        }}
      }}

      function togglePlayPause() {{
        if (!tracks.length) return;
        if (!audio.src) loadTrack(curIdx, true);
        else if (audio.paused) {{
          wrap.classList.add('expanded');
          audio.play().then(updatePlayStateUi).catch(() => updatePlayStateUi());
        }} else {{
          audio.pause();
          updatePlayStateUi();
        }}
      }}

      function renderPlaylist() {{
        if (!tracks.length) {{
          playlistPop.innerHTML = '';
          return;
        }}
        let html = tracks.map((t, i) => {{
          const thumbHtml = t.has_cover
            ? `<img class="mp-cover-img" src="${{escHtml(coverUrl(t))}}" draggable="false" style="width:100%;height:100%;object-fit:cover;display:block;pointer-events:none;">`
            : NOTE_SVG;
          const durStr = fmtSec(t.duration_sec || 0);
          const ownerCls = isOwner ? ' is-owner-drag' : '';
          return `
            <div class="mp-track-row${{i === curIdx ? ' active' : ''}}${{ownerCls}}" data-idx="${{i}}" data-filename="${{escHtml(t.filename)}}">
              <div class="mp-track-thumb">${{thumbHtml}}</div>
              <div class="mp-track-info">
                <div class="mp-track-title">${{escHtml(t.title || t.filename)}}</div>
                <div class="mp-track-dur">${{t.artist ? escHtml(t.artist) + ' · ' : ''}}${{durStr}}</div>
              </div>
            </div>
          `;
        }}).join('');

        if (isOwner) {{
          html += `
            <label class="mp-upload-btn" title="上传音乐文件">
              +
              <input type="file" id="mpUploadInput" accept=".mp3,.flac,.ncm,.wav,.ogg,.m4a,.aac,.opus" multiple style="display:none;">
            </label>
          `;
        }}
        playlistPop.innerHTML = html;
        playlistPop.querySelectorAll('.mp-cover-img').forEach((img) => {{
          img.addEventListener('error', () => {{
            if (img.parentElement) img.parentElement.innerHTML = NOTE_SVG;
          }}, {{ once: true }});
        }});

        // 绑定点击播放 & 博主悬浮卡片拖拽排序（桌面端按住拖动即触发，移动端短按180ms触发）
        const rows = Array.from(playlistPop.querySelectorAll('.mp-track-row'));
        rows.forEach((row) => {{
          const dragIdx = parseInt(row.dataset.idx, 10) || 0;
          const track = tracks[dragIdx];
          row.addEventListener('dragstart', (e) => e.preventDefault());

          row.addEventListener('pointerdown', (e) => {{
            if (e.button !== 0 && e.pointerType === 'mouse') return;
            const startX = e.clientX;
            const startY = e.clientY;
            let dragging = false;
            let movedEnough = false;
            let ghost = null;
            let indicator = null;
            let dropBeforeRow = null;
            let insertIndex = dragIdx;
            let pressTimer = null;

            function moveGhost(cx, cy) {{
              if (!ghost) return;
              const gw = ghost.offsetWidth || 220;
              const gh = ghost.offsetHeight || 54;
              const x = Math.min(Math.max(8, cx + 14), window.innerWidth - gw - 8);
              const y = Math.min(Math.max(8, cy - gh / 2), window.innerHeight - gh - 8);
              ghost.style.transform = `translate3d(${{x}}px, ${{y}}px, 0)`;
            }}

            function updateIndicator(cy) {{
              const allRows = Array.from(playlistPop.querySelectorAll('.mp-track-row'));
              let targetRow = null;
              let placeAfter = false;
              let bestIdx = allRows.length;

              for (let i = 0; i < allRows.length; i++) {{
                const r = allRows[i];
                const rect = r.getBoundingClientRect();
                const mid = rect.top + rect.height / 2;
                if (cy < mid) {{
                  targetRow = r;
                  placeAfter = false;
                  bestIdx = i;
                  break;
                }}
              }}
              if (!targetRow && allRows.length > 0) {{
                targetRow = allRows[allRows.length - 1];
                placeAfter = true;
                bestIdx = allRows.length;
              }}

              insertIndex = bestIdx;
              if (!indicator) {{
                indicator = document.createElement('div');
                indicator.className = 'mp-drop-indicator';
              }}
              if (targetRow) {{
                if (placeAfter) {{
                  targetRow.after(indicator);
                }} else {{
                  targetRow.before(indicator);
                }}
                dropBeforeRow = targetRow;
              }}

              // 列表自动边缘滚动
              const popRect = playlistPop.getBoundingClientRect();
              if (cy < popRect.top + 36) {{
                playlistPop.scrollTop -= 6;
              }} else if (cy > popRect.bottom - 36) {{
                playlistPop.scrollTop += 6;
              }}
            }}

            function beginDrag(cx, cy) {{
              if (dragging || !isOwner || !track) return;
              dragging = true;
              row.classList.add('is-drag-source');
              document.body.style.cursor = 'grabbing';
              document.body.style.userSelect = 'none';

              ghost = document.createElement('div');
              ghost.className = 'mp-drag-ghost';
              const gThumb = track.has_cover
                ? `<img src="${{coverUrl(track)}}" style="width:100%;height:100%;object-fit:cover;display:block;">`
                : NOTE_SVG;
              const gSub = track.artist ? escHtml(track.artist) : fmtSec(track.duration_sec || 0);
              ghost.innerHTML = `
                <div class="mp-drag-ghost-thumb">${{gThumb}}</div>
                <div class="mp-drag-ghost-meta">
                  <div class="mp-drag-ghost-title">${{escHtml(track.title || track.filename)}}</div>
                  <div class="mp-drag-ghost-sub">${{gSub}}</div>
                </div>
              `;
              document.body.appendChild(ghost);
              moveGhost(cx, cy);
              updateIndicator(cy);
            }}

            function onMove(ev) {{
              const dx = ev.clientX - startX;
              const dy = ev.clientY - startY;
              const dist = Math.hypot(dx, dy);
              if (dist >= 6) movedEnough = true;

              if (!dragging) {{
                if (isOwner && e.pointerType === 'mouse' && movedEnough) {{
                  if (pressTimer) {{ clearTimeout(pressTimer); pressTimer = null; }}
                  beginDrag(ev.clientX, ev.clientY);
                }} else if (e.pointerType !== 'mouse' && dist > 12 && pressTimer) {{
                  clearTimeout(pressTimer);
                  pressTimer = null;
                }}
              }}
              if (!dragging) return;
              ev.preventDefault();
              moveGhost(ev.clientX, ev.clientY);
              updateIndicator(ev.clientY);
            }}

            async function onUp(ev) {{
              window.removeEventListener('pointermove', onMove);
              window.removeEventListener('pointerup', onUp);
              window.removeEventListener('pointercancel', onCancel);
              if (pressTimer) {{
                clearTimeout(pressTimer);
                pressTimer = null;
              }}
              if (dragging) {{
                dragging = false;
                row.classList.remove('is-drag-source');
                document.body.style.cursor = '';
                document.body.style.userSelect = '';
                if (ghost) {{ ghost.remove(); ghost = null; }}
                if (indicator) {{ indicator.remove(); indicator = null; }}

                let targetIdx = insertIndex;
                if (targetIdx > dragIdx) targetIdx -= 1;
                targetIdx = Math.max(0, Math.min(tracks.length - 1, targetIdx));

                if (targetIdx !== dragIdx) {{
                  const curName = tracks[curIdx] ? tracks[curIdx].filename : null;
                  const moved = tracks.splice(dragIdx, 1)[0];
                  tracks.splice(targetIdx, 0, moved);
                  if (curName) {{
                    const ni = tracks.findIndex((t) => t.filename === curName);
                    if (ni >= 0) curIdx = ni;
                  }}
                  const newOrder = tracks.map((t) => t.filename);
                  renderPlaylist();
                  try {{
                    await fetch('/api/owner/music/reorder', {{
                      method: 'PUT',
                      headers: {{ 'Content-Type': 'application/json' }},
                      body: JSON.stringify({{ filenames: newOrder }})
                    }});
                  }} catch (_) {{}}
                }}
                return;
              }}
              if (!movedEnough && ev.type === 'pointerup') {{
                loadTrack(dragIdx, true);
              }}
            }}

            function onCancel() {{
              window.removeEventListener('pointermove', onMove);
              window.removeEventListener('pointerup', onUp);
              window.removeEventListener('pointercancel', onCancel);
              if (pressTimer) {{ clearTimeout(pressTimer); pressTimer = null; }}
              if (dragging) {{
                dragging = false;
                row.classList.remove('is-drag-source');
                document.body.style.cursor = '';
                document.body.style.userSelect = '';
                if (ghost) {{ ghost.remove(); ghost = null; }}
                if (indicator) {{ indicator.remove(); indicator = null; }}
              }}
            }}

            if (isOwner && e.pointerType !== 'mouse') {{
              pressTimer = setTimeout(() => {{
                beginDrag(startX, startY);
              }}, 180);
            }}

            window.addEventListener('pointermove', onMove, {{ passive: false }});
            window.addEventListener('pointerup', onUp);
            window.addEventListener('pointercancel', onCancel);
          }});
        }});

        const uploadInput = document.getElementById('mpUploadInput');
        if (uploadInput) {{
          uploadInput.addEventListener('change', async () => {{
            const files = Array.from(uploadInput.files || []);
            if (!files.length) return;
            const fd = new FormData();
            files.forEach((f) => fd.append('file', f));
            try {{
              const res = await fetch('/api/owner/music/upload', {{ method: 'POST', body: fd }});
              if (res.ok) {{
                const data = await res.json();
                if (Array.isArray(data.tracks)) {{
                  const playing = !audio.paused;
                  const curName = tracks[curIdx] ? tracks[curIdx].filename : null;
                  tracks = data.tracks;
                  wrap.classList.toggle('ready', tracks.length > 0);
                  if (curName) {{
                    const ni = tracks.findIndex((t) => t.filename === curName);
                    curIdx = ni >= 0 ? ni : 0;
                  }} else {{
                    curIdx = 0;
                  }}
                  if (!playing) updateCoverView();
                  renderPlaylist();
                }}
              }} else {{
                alert(await res.text());
              }}
            }} finally {{
              uploadInput.value = '';
            }}
          }});
        }}
      }}

      let autoCollapseTimer = null;
      let pauseCollapseTimer = null;
      let isPointerInside = false;
      function clearAutoCollapse() {{
        if (autoCollapseTimer) {{
          clearTimeout(autoCollapseTimer);
          autoCollapseTimer = null;
        }}
      }}
      function clearPauseCollapse() {{
        if (pauseCollapseTimer) {{
          clearTimeout(pauseCollapseTimer);
          pauseCollapseTimer = null;
        }}
      }}
      function schedulePauseCollapse() {{
        clearPauseCollapse();
        if (audio.paused && !isPointerInside && !playlistPop.classList.contains('open') && wrap.classList.contains('expanded')) {{
          pauseCollapseTimer = setTimeout(() => {{
            if (audio.paused && !isPointerInside && !playlistPop.classList.contains('open')) {{
              wrap.classList.remove('expanded');
            }}
          }}, 5000);
        }}
      }}
      function scheduleAutoCollapse() {{
        clearAutoCollapse();
        if (!audio.paused && !audio.ended && !isPointerInside && !playlistPop.classList.contains('open') && wrap.classList.contains('expanded')) {{
          autoCollapseTimer = setTimeout(() => {{
            if (!audio.paused && !audio.ended && !isPointerInside && !playlistPop.classList.contains('open')) {{
              wrap.classList.remove('expanded');
            }}
          }}, 15000);
        }}
      }}

      wrap.addEventListener('mouseenter', () => {{
        isPointerInside = true;
        clearAutoCollapse();
        clearPauseCollapse();
        if (!audio.paused && !audio.ended) wrap.classList.add('expanded');
      }});
      wrap.addEventListener('mouseleave', () => {{
        isPointerInside = false;
        if (audio.paused) schedulePauseCollapse();
        else scheduleAutoCollapse();
      }});

      coverBtn.addEventListener('click', (e) => {{
        e.stopPropagation();
        if (!audio.paused && !audio.ended && !wrap.classList.contains('expanded')) {{
          wrap.classList.add('expanded');
          clearAutoCollapse();
          return;
        }}
        togglePlayPause();
      }});
      playPauseBtn.addEventListener('click', (e) => {{
        e.stopPropagation();
        togglePlayPause();
      }});
      prevBtn.addEventListener('click', (e) => {{
        e.stopPropagation();
        loadTrack(curIdx - 1, true);
      }});
      nextBtn.addEventListener('click', (e) => {{
        e.stopPropagation();
        loadTrack(curIdx + 1, true);
      }});
      listBtn.addEventListener('click', (e) => {{
        e.stopPropagation();
        playlistPop.classList.toggle('open');
        if (playlistPop.classList.contains('open')) {{ clearAutoCollapse(); clearPauseCollapse(); }}
        else if (audio.paused) schedulePauseCollapse();
        else scheduleAutoCollapse();
      }});
      document.addEventListener('click', (e) => {{
        if (!wrap.contains(e.target) && playlistPop.classList.contains('open')) {{
          playlistPop.classList.remove('open');
          if (audio.paused) schedulePauseCollapse();
          else scheduleAutoCollapse();
        }}
      }});

      seekBar.addEventListener('input', () => {{
        isSeeking = true;
        const dur = Number.isFinite(audio.duration) && audio.duration > 0 ? audio.duration : 0;
        if (dur > 0) {{
          const target = (Number(seekBar.value) / 1000) * dur;
          timeText.textContent = `${{fmtSec(target)}}/${{fmtSec(dur)}}`;
        }}
      }});
      seekBar.addEventListener('change', () => {{
        const dur = Number.isFinite(audio.duration) && audio.duration > 0 ? audio.duration : 0;
        if (dur > 0) audio.currentTime = (Number(seekBar.value) / 1000) * dur;
        isSeeking = false;
      }});

      audio.addEventListener('timeupdate', updateTimeUi);
      audio.addEventListener('loadedmetadata', updateTimeUi);
      audio.addEventListener('play', () => {{ updatePlayStateUi(); clearPauseCollapse(); scheduleAutoCollapse(); }});
      audio.addEventListener('pause', () => {{ updatePlayStateUi(); clearAutoCollapse(); schedulePauseCollapse(); }});
      audio.addEventListener('ended', () => {{
        if (tracks.length) loadTrack(curIdx + 1, true);
      }});

      async function initMusicPlayer() {{
        try {{
          const res = await fetch('/api/music/list', {{ cache: 'no-store' }});
          if (!res.ok) return;
          const data = await res.json();
          tracks = Array.isArray(data.tracks) ? data.tracks : [];
          isOwner = !!data.is_owner;
          if (!tracks.length) {{
            wrap.classList.remove('ready');
            return;
          }}
          wrap.classList.add('ready');
          curIdx = 0;
          updateCoverView();
          updateTimeUi();
          renderPlaylist();
        }} catch (_) {{}}
      }}
      initMusicPlayer();
    }})();

    // 全站可交互元素：移入点扩散变亮 / 点击点涟漪 / 移出点回缩变暗
    const INTERACTIVE_SELECTOR = [
      'button:not(:disabled)',
      'a[href]',
      '.m3-card',
      '.nav-tile',
      '.social-chip',
      '.like-pill-btn',
      '.icon-pill-btn',
      '.back-link',
      '.swatch-btn',
      '.m3-seg-btn',
      '.fab-menu-item',
      '.toc-item',
      '#uploadTriggerCard'
    ].join(',');

    function initDirectionalRipple(el) {{
      if (!el || el.dataset.rippleReady) return;
      el.dataset.rippleReady = '1';

      const compPos = getComputedStyle(el).position;
      if (compPos === 'static') {{
        el.style.position = 'relative';
      }}
      el.classList.add('m3-ripple-host');

      const glow = document.createElement('span');
      glow.className = 'm3-ripple-glow';
      el.insertBefore(glow, el.firstChild);

      function calcMetrics(clientX, clientY) {{
        const rect = el.getBoundingClientRect();
        const x = clientX - rect.left;
        const y = clientY - rect.top;
        const dx = Math.max(x, rect.width - x);
        const dy = Math.max(y, rect.height - y);
        const radius = Math.hypot(dx, dy);
        return {{ x, y, size: Math.ceil(radius * 2.1) }};
      }}

      el.addEventListener('pointerenter', (e) => {{
        const {{ x, y, size }} = calcMetrics(e.clientX, e.clientY);
        glow.style.transition = 'none';
        glow.style.setProperty('--rx', x + 'px');
        glow.style.setProperty('--ry', y + 'px');
        glow.style.setProperty('--rsize', size + 'px');
        glow.style.setProperty('--rscale', '0');
        glow.style.setProperty('--ropacity', '0.85');
        void glow.offsetWidth;
        glow.style.transition = 'transform 0.42s cubic-bezier(0.2, 0.8, 0.2, 1), opacity 0.32s ease';
        glow.style.setProperty('--rscale', '1');
      }});

      el.addEventListener('pointerdown', (e) => {{
        const {{ x, y, size }} = calcMetrics(e.clientX, e.clientY);
        glow.style.transition = 'none';
        glow.style.setProperty('--rx', x + 'px');
        glow.style.setProperty('--ry', y + 'px');
        glow.style.setProperty('--rsize', size + 'px');
        glow.style.setProperty('--rscale', '0.15');
        glow.style.setProperty('--ropacity', '1');
        void glow.offsetWidth;
        glow.style.transition = 'transform 0.36s cubic-bezier(0.2, 0.8, 0.2, 1), opacity 0.3s ease';
        glow.style.setProperty('--rscale', '1.08');
      }});

      el.addEventListener('pointerup', () => {{
        glow.style.setProperty('--ropacity', '0.82');
        glow.style.setProperty('--rscale', '1');
      }});

      el.addEventListener('pointerleave', (e) => {{
        const {{ x, y }} = calcMetrics(e.clientX, e.clientY);
        glow.style.setProperty('--rx', x + 'px');
        glow.style.setProperty('--ry', y + 'px');
        glow.style.transition = 'transform 0.38s cubic-bezier(0.4, 0, 0.2, 1), opacity 0.36s ease';
        glow.style.setProperty('--rscale', '0');
        glow.style.setProperty('--ropacity', '0');
      }});
    }}

    // 移动端可交互按钮短震动（Android: navigator.vibrate(15) / iOS 17.4+: 隐藏 <input type="checkbox" switch>）
    (() => {{
      if (!document.getElementById('iosHapticSwitch')) {{
        const lbl = document.createElement('label');
        lbl.id = 'iosHapticLabel';
        lbl.setAttribute('aria-hidden', 'true');
        lbl.style.cssText = 'position:fixed;left:-9999px;top:-9999px;width:1px;height:1px;opacity:0.001;pointer-events:none;overflow:hidden;';
        const sw = document.createElement('input');
        sw.id = 'iosHapticSwitch';
        sw.type = 'checkbox';
        sw.setAttribute('switch', '');
        sw.style.margin = '0';
        lbl.appendChild(sw);
        document.body.appendChild(lbl);
      }}

      function triggerMobileHaptic() {{
        try {{
          const isTouch = window.matchMedia('(pointer: coarse)').matches || ('ontouchstart' in window) || (navigator.maxTouchPoints > 0);
          if (!isTouch) return;
          const ua = navigator.userAgent || '';
          const isIOS = /iP(hone|ad|od)/i.test(ua) || (navigator.platform === 'MacIntel' && navigator.maxTouchPoints > 1);
          if (isIOS) {{
            const lbl = document.getElementById('iosHapticLabel');
            if (lbl) lbl.click();
          }} else if (typeof navigator.vibrate === 'function') {{
            navigator.vibrate(15);
          }}
        }} catch (_) {{}}
      }}

      document.addEventListener('click', (e) => {{
        if (!e.isTrusted) return;
        const t = e.target;
        if (!t || !t.closest) return;
        if (t.id === 'iosHapticSwitch' || t.id === 'iosHapticLabel') return;
        if (t.closest(INTERACTIVE_SELECTOR)) {{
          triggerMobileHaptic();
        }}
      }}, true);
    }})();

    window.__syncMuteState = function() {{
      const until = Number(window.__USER_MUTED_UNTIL__ || 0);
      const nowSec = Math.floor(Date.now() / 1000);
      const inputs = document.querySelectorAll('.comment-input-box, #gbInput, #amaQuestionInput');
      if (until > nowSec) {{
        let rem = until - nowSec;
        const h = String(Math.floor(rem / 3600)).padStart(2, '0');
        rem %= 3600;
        const m = String(Math.floor(rem / 60)).padStart(2, '0');
        const s = String(rem % 60).padStart(2, '0');
        const msg = `您已被禁言 ${{h}}:${{m}}:${{s}}`;
        inputs.forEach((inp) => {{
          if (!inp.dataset.origPlaceholder) {{
            inp.dataset.origPlaceholder = inp.getAttribute('placeholder') || '';
          }}
          inp.value = '';
          inp.disabled = true;
          inp.placeholder = msg;
          const formOrRow = inp.closest('form') || inp.parentElement;
          if (formOrRow) {{
            formOrRow.querySelectorAll('button[type="submit"], .comment-send-btn, #amaSendBtn').forEach((b) => {{ b.disabled = true; }});
          }}
        }});
      }} else {{
        inputs.forEach((inp) => {{
          if (inp.disabled && inp.dataset.origPlaceholder !== undefined) {{
            inp.disabled = false;
            inp.placeholder = inp.dataset.origPlaceholder;
            const formOrRow = inp.closest('form') || inp.parentElement;
            if (formOrRow) {{
              formOrRow.querySelectorAll('button[type="submit"], .comment-send-btn, #amaSendBtn').forEach((b) => {{ b.disabled = false; }});
            }}
          }}
        }});
      }}
    }};
    window.__syncMuteState();
    setInterval(window.__syncMuteState, 1000);

    window.__bindKeyboardLift = function(barId, inputId) {{
      const bar = document.getElementById(barId);
      const inp = document.getElementById(inputId);
      if (!bar || !inp) return;
      let lockedScrollY = null;
      const updateLift = () => {{
        if (!window.visualViewport) return;
        const vv = window.visualViewport;
        const kb = Math.max(0, window.innerHeight - vv.height - vv.offsetTop);
        bar.style.transform = kb > 8 ? `translateY(-${{kb}}px)` : '';
        if (kb > 8 && lockedScrollY !== null) {{
          window.scrollTo(0, lockedScrollY);
        }}
      }};
      inp.addEventListener('focus', () => {{
        lockedScrollY = window.scrollY;
        [50, 150, 300].forEach((ms) => setTimeout(() => {{
          if (lockedScrollY !== null) window.scrollTo(0, lockedScrollY);
          updateLift();
        }}, ms));
      }});
      inp.addEventListener('blur', () => {{
        lockedScrollY = null;
        setTimeout(() => {{ bar.style.transform = ''; }}, 100);
      }});
      if (window.visualViewport) {{
        window.visualViewport.addEventListener('resize', updateLift);
        window.visualViewport.addEventListener('scroll', updateLift);
      }}
    }};

    window.__bindAutoGrowTextarea = function(inputId, formId) {{
      const el = document.getElementById(inputId);
      const form = formId ? document.getElementById(formId) : null;
      if (!el) return;
      const resize = () => {{
        el.style.height = 'auto';
        el.style.height = Math.min(el.scrollHeight, 120) + 'px';
      }};
      el.addEventListener('input', resize);
      el.addEventListener('keydown', (e) => {{
        if (e.key === 'Enter' && !e.shiftKey) {{
          e.preventDefault();
          if (form) {{
            if (typeof form.requestSubmit === 'function') form.requestSubmit();
            else form.dispatchEvent(new Event('submit', {{ cancelable: true, bubbles: true }}));
          }}
        }}
      }});
      resize();
    }};

    window.openM3ConfirmModal = function(opts) {{
      return new Promise((resolve) => {{
        const {{ title = '确认操作', desc = '', confirmText = '确认', cancelText = '取消' }} = opts || {{}};
        let modal = document.getElementById('m3GlobalConfirmModal');
        if (!modal) {{
          modal = document.createElement('div');
          modal.id = 'm3GlobalConfirmModal';
          modal.style.cssText = 'position:fixed;inset:0;z-index:9999;display:none;align-items:center;justify-content:center;background:rgba(0,0,0,0.48);backdrop-filter:blur(4px);padding:20px;';
          modal.innerHTML = `
            <div class="m3-card" style="width:100%;max-width:340px;padding:22px 24px;border-radius:24px;box-shadow:0 16px 40px rgba(0,0,0,0.28);">
              <div id="m3ConfirmTitle" style="font-size:17px;font-weight:700;margin-bottom:8px;color:var(--md-sys-color-on-surface);"></div>
              <div id="m3ConfirmDesc" style="font-size:14px;line-height:1.6;color:var(--md-sys-color-on-surface-variant);margin-bottom:20px;"></div>
              <div style="display:flex;justify-content:flex-end;gap:10px;">
                <button type="button" id="m3ConfirmCancelBtn" class="m3-btn m3-btn-tonal" style="height:36px;padding:0 16px;font-size:13px;"></button>
                <button type="button" id="m3ConfirmOkBtn" class="m3-btn" style="height:36px;padding:0 16px;font-size:13px;background:var(--md-sys-color-error);color:var(--md-sys-color-on-error);"></button>
              </div>
            </div>
          `;
          document.body.appendChild(modal);
        }}
        const titleEl = modal.querySelector('#m3ConfirmTitle');
        const descEl = modal.querySelector('#m3ConfirmDesc');
        const cancelBtn = modal.querySelector('#m3ConfirmCancelBtn');
        const okBtn = modal.querySelector('#m3ConfirmOkBtn');
        titleEl.textContent = title;
        descEl.textContent = desc;
        cancelBtn.textContent = cancelText;
        okBtn.textContent = confirmText;

        const cleanup = (val) => {{
          modal.style.display = 'none';
          cancelBtn.onclick = null;
          okBtn.onclick = null;
          modal.onclick = null;
          resolve(val);
        }};
        cancelBtn.onclick = () => cleanup(false);
        okBtn.onclick = () => cleanup(true);
        modal.onclick = (e) => {{ if (e.target === modal) cleanup(false); }};
        modal.style.display = 'flex';
      }});
    }};

    document.querySelectorAll(INTERACTIVE_SELECTOR).forEach(initDirectionalRipple);
    new MutationObserver((mutations) => {{
      mutations.forEach((m) => {{
        m.addedNodes.forEach((node) => {{
          if (node.nodeType !== 1) return;
          if (node.matches && node.matches(INTERACTIVE_SELECTOR)) initDirectionalRipple(node);
          if (node.querySelectorAll) node.querySelectorAll(INTERACTIVE_SELECTOR).forEach(initDirectionalRipple);
        }});
      }});
    }}).observe(document.body, {{ childList: true, subtree: true }});

    (() => {{
      const splash = document.getElementById('sanctuarySplash');
      const splashCanvas = document.getElementById('sanctuarySplashCanvas');
      if (!splash || !splashCanvas) return;

      let started = false;
      function triggerDisintegrate() {{
        if (started) return;
        started = true;
        setTimeout(() => {{
          const ctx = splashCanvas.getContext('2d');
          const dpr = Math.min(window.devicePixelRatio || 1, 2);
          const w = window.innerWidth;
          const h = window.innerHeight;
          splashCanvas.width = Math.floor(w * dpr);
          splashCanvas.height = Math.floor(h * dpr);
          if (ctx) ctx.setTransform(dpr, 0, 0, dpr, 0, 0);

          const hueStr = getComputedStyle(document.documentElement).getPropertyValue('--brand-hue').trim() || '260';
          const hue = parseFloat(hueStr) || 260;
          const particles = [];
          const duration = 500;
          const startTime = performance.now();

          function spawnEdgeParticles(edgeY, count) {{
            for (let i = 0; i < count; i++) {{
              particles.push({{
                x: Math.random() * w,
                y: edgeY + (Math.random() - 0.5) * 14,
                vx: (Math.random() - 0.5) * 2.4,
                vy: -(1.6 + Math.random() * 4.2),
                size: 2.5 + Math.random() * 5.5,
                alpha: 0.75 + Math.random() * 0.25,
                decay: 0.028 + Math.random() * 0.03,
                rot: Math.random() * Math.PI * 2,
                vrot: (Math.random() - 0.5) * 0.18,
                light: 55 + Math.random() * 25
              }});
            }}
          }}

          function frame(now) {{
            const elapsed = now - startTime;
            const p = Math.min(1, elapsed / duration);
            const eased = p < 0.5 ? 2 * p * p : 1 - Math.pow(-2 * p + 2, 2) / 2;
            splash.style.clipPath = `inset(0 0 ${{(eased * 100).toFixed(2)}}% 0)`;

            if (p < 1) {{
              spawnEdgeParticles(h * (1 - eased), 22);
            }}
            if (ctx) {{
              ctx.clearRect(0, 0, w, h);
              for (let i = particles.length - 1; i >= 0; i--) {{
                const pt = particles[i];
                pt.x += pt.vx;
                pt.y += pt.vy;
                pt.rot += pt.vrot;
                pt.alpha -= pt.decay;
                if (pt.alpha <= 0) {{
                  particles.splice(i, 1);
                  continue;
                }}
                ctx.save();
                ctx.translate(pt.x, pt.y);
                ctx.rotate(pt.rot);
                ctx.fillStyle = `hsla(${{hue}}, 85%, ${{pt.light}}%, ${{pt.alpha.toFixed(3)}})`;
                ctx.beginPath();
                ctx.moveTo(0, -pt.size);
                ctx.lineTo(pt.size * 0.86, pt.size * 0.65);
                ctx.lineTo(-pt.size * 0.86, pt.size * 0.65);
                ctx.closePath();
                ctx.fill();
                ctx.restore();
              }}
            }}
            if (p < 1 || particles.length > 0) {{
              requestAnimationFrame(frame);
            }} else {{
              splash.remove();
              splashCanvas.remove();
            }}
          }}
          requestAnimationFrame(frame);
        }}, 1500);
      }}

      if (document.readyState === 'complete') {{
        triggerDisintegrate();
      }} else {{
        window.addEventListener('load', triggerDisintegrate, {{ once: true }});
        setTimeout(triggerDisintegrate, 4000);
      }}
    }})();
  }})();
  </script>
</body>
</html>"#
    )
}

fn is_video_url(url: &str) -> bool {
    let lower = url.to_lowercase();
    lower.ends_with(".mp4")
        || lower.ends_with(".webm")
        || lower.ends_with(".mov")
        || lower.ends_with(".m4v")
        || lower.ends_with(".mkv")
}

fn video_poster_url(url: &str) -> Option<String> {
    let clean = url.split('#').next().unwrap_or(url).split('?').next().unwrap_or(url).trim();
    if !clean.starts_with("/zone_source/") {
        return None;
    }
    let mut enc = String::with_capacity(clean.len() + 16);
    for b in clean.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => enc.push(b as char),
            _ => enc.push_str(&format!("%{:02X}", b)),
        }
    }
    Some(format!("/api/video_poster?src={}", enc))
}

fn escape_html(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn render_text_with_qzone_em(raw: &str) -> String {
    let escaped = escape_html(raw);
    if !escaped.contains("[em]") {
        return escaped;
    }
    let mut out = String::with_capacity(escaped.len());
    let mut rest = escaped.as_str();
    while let Some(start) = rest.find("[em]") {
        out.push_str(&rest[..start]);
        let after_open = &rest[start + 4..];
        if let Some(end) = after_open.find("[/em]") {
            let code = &after_open[..end];
            if !code.is_empty()
                && code.len() <= 16
                && code.chars().all(|c| c.is_ascii_alphanumeric())
            {
                out.push_str(&format!(
                    r#"<img class="qz-emoji" src="https://qzonestyle.gtimg.cn/qzone/em/{code}.gif" alt="[{code}]" loading="lazy" referrerpolicy="no-referrer" style="width:1.35em;height:1.35em;vertical-align:-0.25em;display:inline-block;margin:0 1px;" onerror="this.replaceWith(document.createTextNode(this.alt))">"#
                ));
            } else {
                out.push_str("[em]");
                out.push_str(code);
                out.push_str("[/em]");
            }
            rest = &after_open[end + 5..];
        } else {
            out.push_str(&rest[start..]);
            rest = "";
        }
    }
    out.push_str(rest);
    out
}

/// 将字符串安全嵌入 `<script type="application/json">` 中，避免 `</script>` 闭合注入
fn safe_json_script_tag(raw: &str) -> String {
    let json = serde_json::to_string(raw)
        .unwrap_or_else(|_| "\"\"".into())
        .replace("</", "<\\/");
    format!(
        r#"<script type="application/json" class="md-json-source">{}</script>"#,
        json
    )
}

#[allow(dead_code)]
async fn is_logged_in(state: &AppState, headers: &HeaderMap) -> bool {
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    db::get_user_by_cookie(&state.pool, cookie).await.is_some()
}

pub(crate) async fn is_owner_logged_in(state: &AppState, headers: &HeaderMap) -> bool {
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    matches!(
        db::get_user_by_cookie(&state.pool, cookie).await,
        Some(u) if crate::config::is_owner_username(&u.username)
    )
}

/// 生成右上角访客登录/资料胶囊按钮
async fn user_action_btn(state: &AppState, headers: &HeaderMap) -> String {
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    match db::get_user_by_cookie(&state.pool, cookie).await {
        Some(user) => {
            let initial = user.username.chars().next().unwrap_or('U');
            let avatar_html = if user.avatar_url.is_empty() {
                format!(r#"<span class="avatar-sm">{}</span>"#, initial)
            } else {
                format!(r#"<img class="avatar-sm" src="{}" alt="">"#, user.avatar_url)
            };
            format!(
                r#"<script>window.__USER_MUTED_UNTIL__={};</script><a href="/login" class="m3-btn m3-btn-tonal">{}{}</a>"#,
                user.muted_until, avatar_html, user.username
            )
        }
        None => r#"<script>window.__USER_MUTED_UNTIL__=0;</script><a href="/login" class="m3-btn">登录 / 注册</a>"#.to_string(),
    }
}

/// 仅当登录账号为博主时渲染右下角圆形 ➕ 悬浮按钮及其左上方弹出选择菜单
async fn owner_fab_html(state: &AppState, headers: &HeaderMap, extra_bottom_px: u32) -> String {
    if !is_owner_logged_in(state, headers).await {
        return String::new();
    }

    let bottom_px = 28 + extra_bottom_px;
    let menu_bottom_px = bottom_px + 4;

    format!(
        r####"
        <button type="button" id="ownerFabBtn" title="新建内容" style="position:fixed;right:24px;bottom:{bottom_px}px;width:56px;height:56px;border-radius:50%;border:none;background:var(--md-sys-color-primary);color:var(--md-sys-color-on-primary);font-size:28px;line-height:1;box-shadow:0 6px 20px rgba(0,0,0,0.24);cursor:pointer;z-index:95;display:flex;align-items:center;justify-content:center;transition:transform 0.2s ease;">
          +
        </button>

        <div id="ownerFabMenu" style="display:none;position:fixed;right:92px;bottom:{menu_bottom_px}px;width:196px;padding:8px;border-radius:20px;background:var(--md-sys-color-surface);border:1px solid var(--md-sys-color-outline-variant);box-shadow:0 10px 28px rgba(0,0,0,0.18);z-index:94;flex-direction:column;gap:4px;">
          <a href="/edit/moments" class="fab-menu-item">
            <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/></svg>
            <span>发说说</span>
          </a>
          <a href="/edit/diaries" class="fab-menu-item">
            <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 19.5v-15A2.5 2.5 0 0 1 6.5 2H20v20H6.5a2.5 2.5 0 0 1 0-5H20"/></svg>
            <span>写日志</span>
          </a>
          <a href="/edit/albums" class="fab-menu-item">
            <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2" ry="2"/><circle cx="9" cy="9" r="2"/><path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/></svg>
            <span>相册 / 加图</span>
          </a>
        </div>

        <style>
          .fab-menu-item {{
            display: flex;
            align-items: center;
            gap: 12px;
            height: 44px;
            padding: 0 14px;
            border-radius: 14px;
            color: var(--md-sys-color-on-surface);
            text-decoration: none;
            font-size: 14px;
            font-weight: 600;
            transition: background 0.15s;
          }}
          .fab-menu-item:hover {{
            background: var(--md-sys-color-secondary-container);
            color: var(--md-sys-color-on-secondary-container);
          }}
        </style>

        <script>
        (() => {{
          const fab = document.getElementById('ownerFabBtn');
          const menu = document.getElementById('ownerFabMenu');
          if (!fab || !menu) return;

          fab.addEventListener('click', (e) => {{
            e.stopPropagation();
            const isOpen = menu.style.display === 'flex';
            menu.style.display = isOpen ? 'none' : 'flex';
            fab.style.transform = isOpen ? 'rotate(0deg)' : 'rotate(45deg)';
          }});

          document.addEventListener('click', (e) => {{
            if (!menu.contains(e.target) && e.target !== fab) {{
              menu.style.display = 'none';
              fab.style.transform = 'rotate(0deg)';
            }}
          }});
        }})();
        </script>
        "####
    )
}

/// 四项核心分区导航栏（active_tab: "" | "moments" | "logs" | "albums" | "guestbook"）
fn nav_grid_html(active_tab: &str) -> String {
    let cls = |name: &str| {
        if active_tab == name {
            "nav-tile active"
        } else {
            "nav-tile"
        }
    };
    format!(
        r#"
        <nav class="nav-grid" aria-label="空间分区">
          <a href="/moments" class="{c_moments}">
            <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/></svg>
            <span>说说</span>
          </a>
          <a href="/logs" class="{c_logs}">
            <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 19.5v-15A2.5 2.5 0 0 1 6.5 2H20v20H6.5a2.5 2.5 0 0 1 0-5H20"/></svg>
            <span>日志</span>
          </a>
          <a href="/albums" class="{c_albums}">
            <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2" ry="2"/><circle cx="9" cy="9" r="2"/><path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/></svg>
            <span>相册</span>
          </a>
          <a href="/ama" class="{c_ama}">
            <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><path d="M9.09 9a3 3 0 0 1 5.83 1c0 2-3 3-3 3"/><line x1="12" x2="12.01" y1="17" y2="17"/></svg>
            <span>匿问我答</span>
          </a>
        </nav>
        "#,
        c_moments = cls("moments"),
        c_logs = cls("logs"),
        c_albums = cls("albums"),
        c_ama = cls("ama"),
    )
}

fn render_like_pill_btn(target_type: &str, target_id: i64, likes: i64, liked: bool) -> String {
    let active_cls = if liked { " liked" } else { "" };
    let active_style = if liked {
        "background:var(--md-sys-color-secondary-container);color:var(--md-sys-color-on-secondary-container);border-color:var(--md-sys-color-primary);"
    } else {
        ""
    };
    format!(
        r####"<button type="button" class="like-pill-btn{active_cls}" style="{active_style}" onclick="event.stopPropagation();sendLike('{target_type}', {target_id}, this)">♥ <span class="like-count">{likes}</span></button>"####,
        active_cls = active_cls,
        active_style = active_style,
        target_type = escape_html(target_type),
        target_id = target_id,
        likes = likes,
    )
}

fn render_comments_section(
    target_type: &str,
    target_id: i64,
    comments: &[content_db::CommentRecord],
    can_comment: bool,
    current_username: Option<&str>,
    current_user_id: Option<&str>,
    is_owner: bool,
) -> String {
    let items_html: String = if comments.is_empty() {
        format!(
            r####"<div id="card-comments-list-{t_type}-{t_id}" class="card-comments-list" style="display:none;margin-top:10px;padding:8px 12px;border-radius:14px;background:var(--md-sys-color-surface-container);"></div>"####,
            t_type = escape_html(target_type),
            t_id = target_id,
        )
    } else {
        let rows: String = comments
            .iter()
            .map(|c| {
                let uid_esc = escape_html(&c.comment_uid);
                let user_esc = escape_html(&c.username);
                let user_js = user_esc.replace('\'', "\\'");
                let reply_html = c
                    .reply_to
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(|r| {
                        format!(
                            r####" <span style="color:var(--md-sys-color-outline);font-size:12px;">回复 @{}</span>"####,
                            escape_html(r)
                        )
                    })
                    .unwrap_or_default();
                let reply_btn = if can_comment && !c.comment_uid.is_empty() {
                    format!(
                        r####"<button type="button" style="border:none;background:transparent;color:var(--md-sys-color-primary);font-size:11px;cursor:pointer;margin-left:8px;padding:0;" onclick="setCommentReply('{target_type}', {target_id}, '{uid}', '{user_js}')">回复</button>"####,
                        target_type = escape_html(target_type),
                        target_id = target_id,
                        uid = uid_esc,
                        user_js = user_js,
                    )
                } else {
                    String::new()
                };
                let can_del = (is_owner
                    || (!c.user_id.is_empty() && current_user_id == Some(c.user_id.as_str()))
                    || (c.user_id.is_empty() && current_username == Some(c.username.as_str())))
                    && !c.comment_uid.is_empty();
                let del_btn = if can_del {
                    format!(
                        r####"<button type="button" style="border:none;background:transparent;color:var(--md-sys-color-error);font-size:11px;cursor:pointer;margin-left:6px;padding:0;" onclick="deleteComment('{uid}', this)">删除</button>"####,
                        uid = uid_esc,
                    )
                } else {
                    String::new()
                };
                let id_attr = if c.comment_uid.is_empty() {
                    String::new()
                } else {
                    format!(r####" id="comment-{}""####, uid_esc)
                };
                format!(
                    r####"<div class="card-comment-item"{id_attr} style="font-size:13px;line-height:1.5;padding:4px 0;">
                            <strong style="color:var(--md-sys-color-primary);">{user}</strong>{reply_html}：<span>{content}</span>{reply_btn}{del_btn}
                          </div>"####,
                    id_attr = id_attr,
                    user = user_esc,
                    reply_html = reply_html,
                    content = escape_html(&c.content),
                    reply_btn = reply_btn,
                    del_btn = del_btn,
                )
            })
            .collect();
        format!(
            r####"<div id="card-comments-list-{t_type}-{t_id}" class="card-comments-list" style="margin-top:10px;padding:8px 12px;border-radius:14px;background:var(--md-sys-color-surface-container);">{rows}</div>"####,
            t_type = escape_html(target_type),
            t_id = target_id,
            rows = rows,
        )
    };

    let input_html = if can_comment {
        format!(
            r####"
            <div id="card-reply-bar-{t_type}-{t_id}" style="display:none;align-items:center;justify-content:space-between;margin-top:8px;padding:4px 10px;border-radius:10px;background:var(--md-sys-color-surface-container);font-size:12px;color:var(--md-sys-color-on-surface-variant);">
              <span>正在回复 <strong class="reply-target-name" style="color:var(--md-sys-color-primary);"></strong></span>
              <button type="button" style="border:none;background:transparent;color:var(--md-sys-color-outline);font-size:12px;cursor:pointer;" onclick="clearCommentReply('{t_type}', {t_id})">取消</button>
            </div>
            <div style="display:flex;gap:8px;margin-top:10px;">
              <input type="text" id="card-comment-input-{t_type}-{t_id}" maxlength="200" placeholder="写下评论..." class="comment-input-box"
                     onkeydown="if(event.key==='Enter'){{event.preventDefault();submitCardComment('{t_type}', {t_id}, this.nextElementSibling);}}"
                     style="flex:1;height:34px;padding:0 12px;border-radius:999px;border:1px solid var(--md-sys-color-outline-variant);background:var(--md-sys-color-surface-container);color:var(--md-sys-color-on-surface);font-size:13px;outline:none;">
              <button type="button" class="m3-btn" style="height:34px;padding:0 14px;font-size:12px;"
                      onclick="submitCardComment('{t_type}', {t_id}, this)">发送</button>
            </div>
            "####,
            t_type = escape_html(target_type),
            t_id = target_id,
        )
    } else {
        r####"<div style="margin-top:8px;font-size:12px;color:var(--md-sys-color-outline);"><a href="/login" style="color:var(--md-sys-color-primary);text-decoration:none;">登录</a> 后可参与评论</div>"####.to_string()
    };

    format!("{}{}", items_html, input_html)
}

fn feed_image_thumb_url(url: &str) -> String {
    let trimmed = url.trim();
    if !trimmed.starts_with("/zone_source/") {
        return escape_html(trimmed);
    }
    let lower = trimmed.to_lowercase();
    let is_thumbable = lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".png")
        || lower.ends_with(".webp")
        || lower.ends_with(".heic")
        || lower.ends_with(".heif")
        || lower.ends_with(".avif");
    if !is_thumbable {
        return escape_html(trimmed);
    }
    let clean = trimmed.split('#').next().unwrap_or(trimmed).split('?').next().unwrap_or(trimmed).trim();
    let mut enc = String::with_capacity(clean.len() + 16);
    for b in clean.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => enc.push(b as char),
            _ => enc.push_str(&format!("%{:02X}", b)),
        }
    }
    format!("/api/thumb?src={}", enc)
}

fn render_media_grid(urls: &[String]) -> String {
    if urls.is_empty() {
        return String::new();
    }
    if urls.len() == 1 {
        let url = &urls[0];
        let esc = escape_html(url);
        let is_video = is_video_url(url);
        let inner = if is_video {
            match video_poster_url(url) {
                Some(p) => format!(
                    r#"<div class="m3-media-tile single" data-lb-src="{u}" data-lb-video="1" onclick="openFeedLightbox(this)"><img src="{p}" loading="lazy" decoding="async" alt="" class="m3-video-poster-img" style="max-width:100%;max-height:480px;width:auto;height:auto;display:block;"><span class="m3-video-play-badge" aria-hidden="true"><svg width="22" height="22" viewBox="0 0 24 24" fill="currentColor"><polygon points="7 4 20 12 7 20 7 4"/></svg></span></div>"#,
                    u = esc,
                    p = p,
                ),
                None => format!(
                    r#"<div class="m3-media-tile single" data-lb-src="{u}" data-lb-video="1" onclick="openFeedLightbox(this)"><video src="{u}#t=0.1" muted playsinline preload="metadata" style="max-width:100%;max-height:480px;width:auto;height:auto;display:block;"></video><span class="m3-video-play-badge" aria-hidden="true"><svg width="22" height="22" viewBox="0 0 24 24" fill="currentColor"><polygon points="7 4 20 12 7 20 7 4"/></svg></span></div>"#,
                    u = esc,
                ),
            }
        } else {
            let thumb = feed_image_thumb_url(url);
            format!(
                r#"<img src="{thumb}" data-lb-src="{u}" data-lb-video="0" loading="lazy" decoding="async" alt="" onclick="openFeedLightbox(this)" style="max-width:100%;max-height:480px;width:auto;height:auto;border-radius:16px;border:1px solid var(--md-sys-color-outline-variant);display:block;cursor:zoom-in;background:var(--md-sys-color-surface-container-high);">"#,
                thumb = thumb,
                u = esc
            )
        };
        return format!(r#"<div style="margin-top:12px;">{}</div>"#, inner);
    }

    let items: String = urls
        .iter()
        .map(|url| {
            let esc = escape_html(url);
            if is_video_url(url) {
                match video_poster_url(url) {
                    Some(p) => format!(
                        r#"<div class="m3-media-tile grid-item" data-lb-src="{u}" data-lb-video="1" onclick="openFeedLightbox(this)"><img src="{p}" loading="lazy" decoding="async" alt="" class="m3-video-poster-img" style="width:100%;height:100%;object-fit:cover;display:block;"><span class="m3-video-play-badge" aria-hidden="true"><svg width="20" height="20" viewBox="0 0 24 24" fill="currentColor"><polygon points="7 4 20 12 7 20 7 4"/></svg></span></div>"#,
                        u = esc,
                        p = p,
                    ),
                    None => format!(
                        r#"<div class="m3-media-tile grid-item" data-lb-src="{u}" data-lb-video="1" onclick="openFeedLightbox(this)"><video src="{u}#t=0.1" muted playsinline preload="metadata" style="width:100%;height:100%;object-fit:cover;display:block;"></video><span class="m3-video-play-badge" aria-hidden="true"><svg width="20" height="20" viewBox="0 0 24 24" fill="currentColor"><polygon points="7 4 20 12 7 20 7 4"/></svg></span></div>"#,
                        u = esc,
                    ),
                }
            } else {
                let thumb = feed_image_thumb_url(url);
                format!(r#"<img src="{thumb}" data-lb-src="{u}" data-lb-video="0" loading="lazy" decoding="async" alt="" onclick="openFeedLightbox(this)" style="cursor:zoom-in;background:var(--md-sys-color-surface-container-high);">"#, thumb = thumb, u = esc)
            }
        })
        .collect();
    format!(r#"<div class="img-grid">{}</div>"#, items)
}

fn strip_tco_links(text: &str) -> String {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut kept = Vec::new();
        for token in line.split_whitespace() {
            let lower = token.to_lowercase();
            if lower.starts_with("https://t.co/") || lower.starts_with("http://t.co/") {
                continue;
            }
            kept.push(token);
        }
        out.push(kept.join(" "));
    }
    out.join("\n").trim().to_string()
}

fn x_origin_btn_html(source: &str, external_id: &str, x_handle: Option<&str>) -> String {
    let ext = external_id.trim();
    if source != "x" || ext.is_empty() {
        return String::new();
    }
    let host = ["x", "com"].join(".");
    let user_seg = x_handle
        .map(|s| s.trim().trim_start_matches('@'))
        .filter(|s| !s.is_empty())
        .unwrap_or("i/web");
    let url = format!("https://{}/{}/status/{}", host, user_seg, ext);
    format!(
        r#"<a href="{}" target="_blank" rel="noopener noreferrer" class="x-origin-btn" title="打开 X 原文">查看𝕏原文 ↗</a>"#,
        escape_html(&url)
    )
}

fn moment_source_badge_html(source: &str) -> String {
    match source {
        "x" => r#"<span class="x-source-badge" title="同步自 X">来自<span class="x-glyph">𝕏</span></span>"#.to_string(),
        "qzone" => qzone_source_badge_html(),
        _ => String::new(),
    }
}

fn qzone_origin_btn_html(source: &str, external_id: &str) -> String {
    let ext = external_id.trim();
    if source != "qzone" || ext.is_empty() {
        return String::new();
    }
    let qq = crate::config::qq_number();
    if qq.is_empty() {
        return String::new();
    }
    let host = ["user", "qzone", "qq", "com"].join(".");
    let url = format!("https://{}/{}/mood/{}", host, qq, ext);
    format!(
        r#"<a href="{}" target="_blank" rel="noopener noreferrer" class="x-origin-btn" title="打开 QQ空间 原文">查看QQ空间原文 ↗</a>"#,
        escape_html(&url)
    )
}

fn render_quoted_tweet_node(q: &content_db::QuotedTweet, depth: usize, is_qzone: bool) -> String {
    if depth >= 3 {
        return String::new();
    }
    let host = ["x", "com"].join(".");
    let user_seg = q.author_username.trim().trim_start_matches('@');
    let url = if is_qzone {
        String::new()
    } else if !q.id.trim().is_empty() {
        let u = if user_seg.is_empty() { "i/web" } else { user_seg };
        format!("https://{}/{}/status/{}", host, u, q.id.trim())
    } else {
        String::new()
    };

    let avatar_html = if !q.author_avatar.trim().is_empty() {
        format!(
            r#"<img class="x-quote-avatar" src="{}" onerror="this.style.display='none'" alt="" loading="lazy" referrerpolicy="no-referrer">"#,
            escape_html(q.author_avatar.trim())
        )
    } else {
        String::new()
    };

    let display_name = if !q.author_name.trim().is_empty() {
        escape_html(q.author_name.trim())
    } else if !is_qzone && !user_seg.is_empty() {
        format!("@{}", escape_html(user_seg))
    } else if is_qzone {
        "QQ空间用户".to_string()
    } else {
        "𝕏 用户".to_string()
    };

    let mut meta_parts = Vec::new();
    if !is_qzone && !user_seg.is_empty() {
        meta_parts.push(format!("@{}", escape_html(user_seg)));
    }
    if q.created_at > 0 {
        meta_parts.push(format_cn_full_date(q.created_at));
    }
    let meta_html = if meta_parts.is_empty() {
        String::new()
    } else {
        format!(r#"<span class="x-quote-meta">{}</span>"#, meta_parts.join(" · "))
    };

    let header_inner = format!(r#"{avatar_html}<span class="x-quote-name">{display_name}</span>{meta_html}"#);
    let header_html = if !url.is_empty() {
        format!(
            r#"<a class="x-quote-header" href="{}" target="_blank" rel="noopener noreferrer" title="查看被引用的原帖">{}</a>"#,
            escape_html(&url),
            header_inner
        )
    } else {
        format!(r#"<div class="x-quote-header">{}</div>"#, header_inner)
    };

    let cleaned_text = if is_qzone { q.text.trim().to_string() } else { strip_tco_links(&q.text) };
    let text_html = if !cleaned_text.is_empty() {
        format!(r#"<div class="x-quote-text">{}</div>"#, if is_qzone { render_text_with_qzone_em(&cleaned_text) } else { escape_html(&cleaned_text) })
    } else {
        String::new()
    };

    let media_html = if !q.media_urls.is_empty() {
        format!(r#"<div class="x-quote-media">{}</div>"#, render_media_grid(&q.media_urls))
    } else {
        String::new()
    };

    let nested_html = match q.quoted.as_deref() {
        Some(inner) => render_quoted_tweet_node(inner, depth + 1, is_qzone),
        None => String::new(),
    };

    let cls = if depth == 0 { "x-quote-card" } else { "x-quote-card is-nested" };
    format!(
        r#"<div class="{cls}">{header_html}{text_html}{media_html}{nested_html}</div>"#
    )
}

fn render_quoted_tweet_html(quoted_json: &str, source: &str) -> String {
    let raw = quoted_json.trim();
    if raw.is_empty() || raw == "none" {
        return String::new();
    }
    let is_qzone = source == "qzone";
    match serde_json::from_str::<content_db::QuotedTweet>(raw) {
        Ok(q) => render_quoted_tweet_node(&q, 0, is_qzone),
        Err(_) => String::new(),
    }
}

fn render_moment_card(
    m: &content_db::MomentSyncItem,
    comments: &[content_db::CommentRecord],
    can_comment: bool,
    is_owner: bool,
    owner_name: &str,
    avatar_src: &str,
    viewer: Option<&db::User>,
    liked: bool,
    views: i64,
    card_style: &str,
    x_handle: Option<&str>,
) -> String {
    let time_label = if let Some(upd) = m.updated_at.filter(|&u| u > m.created_at + 5) {
        format!("编辑于 {}", format_utc8_ts(upd))
    } else {
        format_utc8_ts(m.created_at)
    };

    // 热度公式：2^评论数 + 3 * 点赞数 + 浏览数
    let heat = 2i64
        .saturating_pow(comments.len().min(60) as u32)
        .saturating_add(3i64.saturating_mul(m.likes))
        .saturating_add(views);

    let owner_menu = if is_owner {
        format!(
            r#"
            <div style="display:flex;align-items:center;gap:6px;">
              <a href="/edit/moments?id={id}" class="like-pill-btn" style="text-decoration:none;font-size:12px;">编辑</a>
              <button type="button" class="like-pill-btn" style="font-size:12px;color:var(--md-sys-color-error);border-color:var(--md-sys-color-error);"
                      onclick="deleteMomentCard({id}, this)">删除</button>
            </div>
            "#,
            id = m.id
        )
    } else {
        String::new()
    };

    let media_html = if m.images.is_empty() {
        String::new()
    } else {
        let cols_cls = match m.images.len() {
            1 => "cols-1",
            2 | 4 => "cols-2",
            _ => "cols-3",
        };
        let imgs: String = m
            .images
            .iter()
            .map(|url| {
                let esc = escape_html(url);
                if is_video_url(url) {
                    let vstyle = if m.images.len() == 1 {
                        "max-width:100%;max-height:480px;width:auto;height:auto;object-fit:contain;display:block;"
                    } else {
                        "width:100%;height:100%;object-fit:cover;display:block;"
                    };
                    match video_poster_url(url) {
                        Some(p) => format!(
                            r#"<div class="qz-media-tile" data-lb-src="{u}" data-lb-video="1" onclick="openFeedLightbox(this)"><img src="{p}" loading="lazy" decoding="async" alt="" class="m3-video-poster-img" style="{vstyle}"><span class="m3-video-play-badge" aria-hidden="true"><svg width="20" height="20" viewBox="0 0 24 24" fill="currentColor"><polygon points="7 4 20 12 7 20 7 4"/></svg></span></div>"#,
                            u = esc,
                            p = p,
                            vstyle = vstyle
                        ),
                        None => format!(
                            r#"<div class="qz-media-tile" data-lb-src="{u}" data-lb-video="1" onclick="openFeedLightbox(this)"><video src="{u}#t=0.1" muted playsinline preload="metadata" style="{vstyle}"></video><span class="m3-video-play-badge" aria-hidden="true"><svg width="20" height="20" viewBox="0 0 24 24" fill="currentColor"><polygon points="7 4 20 12 7 20 7 4"/></svg></span></div>"#,
                            u = esc,
                            vstyle = vstyle
                        ),
                    }
                } else {
                    let thumb = feed_image_thumb_url(url);
                    format!(
                        r#"<img src="{thumb}" data-lb-src="{u}" data-lb-video="0" class="qz-media-item" loading="lazy" decoding="async" onclick="openFeedLightbox(this)" alt="说说配图">"#,
                        thumb = thumb,
                        u = esc
                    )
                }
            })
            .collect::<Vec<_>>()
            .join("");
        format!(r#"<div class="qz-media-grid {cols_cls}">{imgs}</div>"#)
    };

    let likes_section = if m.liked_users.is_empty() && m.likes <= 0 {
        format!(
            r#"<div class="qz-likes-row" id="qz-likes-row-{id}" style="display:none;"></div>"#,
            id = m.id
        )
    } else {
        let names = if m.liked_users.is_empty() {
            format!("{} 人赞了", m.likes)
        } else if m.liked_users.len() > 12 {
            let head = m.liked_users[..12]
                .iter()
                .map(|n| escape_html(n))
                .collect::<Vec<_>>()
                .join("、");
            format!("{} 等{}人赞了", head, m.likes.max(m.liked_users.len() as i64))
        } else {
            let all = m
                .liked_users
                .iter()
                .map(|n| escape_html(n))
                .collect::<Vec<_>>()
                .join("、");
            if m.likes > 1 {
                format!("{} 等{}人赞了", all, m.likes)
            } else {
                format!("{} 赞了", all)
            }
        };
        format!(
            r#"
            <div class="qz-likes-row" id="qz-likes-row-{id}">
              <svg class="qz-likes-icon" width="16" height="16" viewBox="0 0 24 24" fill="currentColor">
                <path d="M2 20h2c.55 0 1-.45 1-1v-9c0-.55-.45-1-1-1H2v11zm19.83-7.12c.11-.25.17-.52.17-.8V11c0-1.1-.9-2-2-2h-5.5l.92-4.65c.05-.22.02-.46-.08-.66-.23-.45-.52-.86-.88-1.22L14 2 7.59 8.41C7.21 8.79 7 9.3 7 9.83v7.84C7 18.95 8.05 20 9.34 20h8.11c.7 0 1.36-.37 1.72-.97l2.66-6.15z"/>
              </svg>
              <span>{names}</span>
            </div>
            "#,
            id = m.id,
            names = names
        )
    };

    let viewer_user_id = viewer.map(|u| u.id.as_str());
    let viewer_username = viewer.map(|u| u.username.as_str());
    let comments_items: String = comments
        .iter()
        .map(|c| {
            let avatar_html = if !c.avatar_url.trim().is_empty() {
                format!(
                    r#"<img class="qz-comment-avatar" src="{}" alt="{}">"#,
                    escape_html(c.avatar_url.trim()),
                    escape_html(&c.username),
                )
            } else {
                let initial = c.username.chars().next().unwrap_or('?').to_string();
                format!(
                    r#"<span class="qz-comment-avatar qz-comment-avatar-fallback">{}</span>"#,
                    escape_html(&initial),
                )
            };
            let uid_esc = escape_html(&c.comment_uid);
            let user_esc = escape_html(&c.username);
            let user_js = user_esc.replace('\'', "\\'");
            let reply_html = c
                .reply_to
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(|r| {
                    format!(
                        r#" <span style="color:var(--md-sys-color-outline);font-size:12px;">回复 @{}</span>"#,
                        escape_html(r)
                    )
                })
                .unwrap_or_default();
            let reply_btn = if can_comment && !c.comment_uid.is_empty() {
                format!(
                    r#"<button type="button" style="border:none;background:transparent;color:var(--md-sys-color-primary);font-size:11px;cursor:pointer;margin-left:8px;padding:0;" onclick="setCommentReply('moment', {id}, '{uid}', '{user_js}')">回复</button>"#,
                    id = m.id,
                    uid = uid_esc,
                    user_js = user_js,
                )
            } else {
                String::new()
            };
            let can_del = (is_owner
                || (!c.user_id.is_empty() && viewer_user_id == Some(c.user_id.as_str()))
                || (c.user_id.is_empty() && viewer_username == Some(c.username.as_str())))
                && !c.comment_uid.is_empty();
            let del_btn = if can_del {
                format!(
                    r#"<button type="button" style="border:none;background:transparent;color:var(--md-sys-color-error);font-size:11px;cursor:pointer;margin-left:6px;padding:0;" onclick="deleteComment('{uid}', this)">删除</button>"#,
                    uid = uid_esc,
                )
            } else {
                String::new()
            };
            let id_attr = if c.comment_uid.is_empty() {
                String::new()
            } else {
                format!(r#" id="comment-{}""#, uid_esc)
            };

            format!(
                r#"<div class="qz-comment-line"{id_attr}>{avatar}<span class="qz-comment-author">{user}</span>{reply_html}: <span class="qz-comment-text">{text}</span>{reply_btn}{del_btn}</div>"#,
                id_attr = id_attr,
                avatar = avatar_html,
                user = user_esc,
                reply_html = reply_html,
                text = escape_html(&c.content),
                reply_btn = reply_btn,
                del_btn = del_btn,
            )
        })
        .collect::<Vec<_>>()
        .join("");
    let comments_display = if comments.is_empty() { "none" } else { "flex" };

    let viewer_avatar = if let Some(u) = viewer {
        if !u.avatar_url.trim().is_empty() {
            format!(
                r#"<img src="{}" class="qz-viewer-avatar" alt="我">"#,
                escape_html(u.avatar_url.trim())
            )
        } else {
            let initial = u.username.chars().next().unwrap_or('我').to_string();
            format!(
                r#"<div class="qz-viewer-avatar" style="display:flex;align-items:center;justify-content:center;font-size:12px;font-weight:700;">{}</div>"#,
                escape_html(&initial)
            )
        }
    } else {
        r#"<div class="qz-viewer-avatar" style="display:flex;align-items:center;justify-content:center;font-size:12px;font-weight:700;">我</div>"#.to_string()
    };

    let comment_bar = if can_comment {
        format!(
            r#"
            <div id="qz-reply-bar-{id}" style="display:none;align-items:center;justify-content:space-between;margin:8px 0 4px;padding:4px 10px;border-radius:10px;background:var(--md-sys-color-surface-container);font-size:12px;color:var(--md-sys-color-on-surface-variant);">
              <span>正在回复 <strong class="reply-target-name" style="color:var(--md-sys-color-primary);"></strong></span>
              <button type="button" style="border:none;background:transparent;color:var(--md-sys-color-outline);font-size:12px;cursor:pointer;" onclick="clearCommentReply('moment', {id})">取消</button>
            </div>
            <div class="qz-comment-box">
              {viewer_avatar}
              <div class="qz-input-pill">
                <input type="text" id="qz-comment-input-{id}" placeholder="说点什么吧..." maxlength="500" autocomplete="off"
                       onkeydown="if(event.key==='Enter'){{event.preventDefault();submitQzoneComment('moment',{id});}}">
                <button type="button" class="qz-send-btn" onclick="submitQzoneComment('moment', {id})">发送</button>
              </div>
            </div>
            "#,
            id = m.id,
            viewer_avatar = viewer_avatar,
        )
    } else {
        r#"
        <div class="qz-comment-box" onclick="location.href='/login'" style="cursor:pointer;">
          <div class="qz-viewer-avatar" style="display:flex;align-items:center;justify-content:center;font-size:12px;font-weight:700;">访</div>
          <div class="qz-input-pill">
            <input type="text" placeholder="登录后说点什么吧..." readonly style="cursor:pointer;">
          </div>
        </div>
        "#
            .to_string()
    };

    let like_cls = if liked { " liked" } else { "" };
    let like_fill = if liked { "currentColor" } else { "none" };
    let (ym_y, ym_m) = utc8_year_month(m.created_at);
    let ym_key = format!("{:04}-{:02}", ym_y, ym_m);
    let style_cls = if card_style.is_empty() || card_style == "default" {
        String::new()
    } else {
        format!(" qz-style-{}", card_style)
    };
    let x_badge = moment_source_badge_html(&m.source);
    let x_origin_btn = if m.source == "qzone" {
        qzone_origin_btn_html(&m.source, &m.external_id)
    } else {
        x_origin_btn_html(&m.source, &m.external_id, x_handle)
    };
    let moment_body_text = if m.source == "x" {
        strip_tco_links(&m.text)
    } else {
        m.text.clone()
    };
    let quoted_html = if m.source == "x" || m.source == "qzone" {
        render_quoted_tweet_html(&m.quoted_json, &m.source)
    } else {
        String::new()
    };

    format!(
        r#"
        <article class="qz-moment-card{style_cls}" id="moment-{id}" data-ym="{ym_key}">
          <div class="qz-header">
            <div class="qz-user-left">
              <div class="qz-avatar-wrap">
                <div class="qz-avatar-ring">
                    <img src="{avatar_src}" onerror="this.style.display='none'" alt="头像">
                </div>
              </div>
              <div style="min-width:0;">
                <div class="qz-name-row">
                  <span class="qz-username">{owner}</span>
                  {x_badge}
                </div>
                <div class="qz-meta-line">
                  <span>{time_label}</span>
                </div>
              </div>
            </div>
            {owner_menu}
          </div>

          <div class="qz-body-text">{body}</div>
          {media_html}
          {quoted_html}

          <div class="qz-action-bar">
            <div style="display:flex;align-items:center;gap:10px;flex-wrap:wrap;">
              <span class="qz-views-text" id="qz-heat-{id}" data-comments="{comment_cnt}" data-likes="{likes}" data-views="{views}">🔥 热度 {heat}°C</span>
              {x_origin_btn}
            </div>
            <div class="qz-action-icons">
              <button type="button" class="qz-icon-btn{like_cls}" id="qz-like-btn-{id}" title="点赞"
                      onclick="toggleQzoneLike('moment', {id}, this)">
                <svg width="21" height="21" viewBox="0 0 24 24" fill="{like_fill}" stroke="currentColor" stroke-width="2">
                  <path d="M14 9V5a3 3 0 0 0-3-3l-4 9v11h11.28a2 2 0 0 0 2-1.7l1.38-9a2 2 0 0 0-2-2.3zM7 22H4a2 2 0 0 1-2-2v-7a2 2 0 0 1 2-2h3"/>
                </svg>
              </button>
              <button type="button" class="qz-icon-btn" title="评论"
                      onclick="document.getElementById('qz-comment-input-{id}')?.focus()">
                <svg width="21" height="21" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
                  <path d="M21 11.5a8.38 8.38 0 0 1-.9 3.8 8.5 8.5 0 0 1-7.6 4.7 8.38 8.38 0 0 1-3.8-.9L3 21l1.9-5.7a8.38 8.38 0 0 1-.9-3.8 8.5 8.5 0 0 1 4.7-7.6 8.38 8.38 0 0 1 3.8-.9h.5a8.48 8.48 0 0 1 8 8v.5z"/>
                </svg>
              </button>
            </div>
          </div>

          <div class="qz-divider"></div>

          {likes_section}

          <div class="qz-comments-list" id="qz-comments-list-{id}" style="display:{comments_display};">
            {comments_items}
          </div>

          {comment_bar}
        </article>
        "#,
        likes = m.likes,
        views = views,
        id = m.id,
        avatar_src = escape_html(avatar_src),
        x_badge = x_badge,
        owner = escape_html(owner_name),
        time_label = escape_html(&time_label),
        owner_menu = owner_menu,
        x_origin_btn = x_origin_btn,
        body = render_text_with_qzone_em(&moment_body_text),
        media_html = media_html,
        quoted_html = quoted_html,
        comment_cnt = comments.len(),
        heat = heat,
        like_cls = like_cls,
        like_fill = like_fill,
        likes_section = likes_section,
        comments_display = comments_display,
        comments_items = comments_items,
        comment_bar = comment_bar,
        style_cls = style_cls,
        ym_key = ym_key,
    )
}




fn format_utc8_ts(ts: i64) -> String {
    if ts <= 0 {
        return String::new();
    }
    let s = ts + 8 * 3600;
    let days = s.div_euclid(86400);
    let rem = s.rem_euclid(86400);
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;

    // Howard Hinnant civil_from_days 算法（无外部依赖）
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{:04}/{:02}/{:02}-{:02}:{:02}", y, m, d, hh, mm)
}

fn utc8_year_month(ts: i64) -> (i64, u64) {
    if ts <= 0 {
        return (1970, 1);
    }
    let s = ts + 8 * 3600;
    let days = s.div_euclid(86400);
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m)
}

fn render_activity_card(
    item: &content_db::ActivityFeedItem,
    can_comment: bool,
    is_owner: bool,
    current_username: Option<&str>,
    current_user_id: Option<&str>,
    liked: bool,
) -> String {
    let comments_html =
        render_comments_section("activity", item.id, &item.comments, can_comment, current_username, current_user_id, is_owner);
    let like_btn_html = render_like_pill_btn(&item.target_type, item.target_id, item.likes, liked);
    let imgs_html = render_media_grid(&item.images);

    let time_label = match item.updated_at {
        Some(t) if t > 0 => format!("修改于 {}", format_utc8_ts(t)),
        _ => {
            if item.created_at <= 0 {
                String::new()
            } else {
                format!("发布于 {}", format_utc8_ts(item.created_at))
            }
        }
    };

    let owner_ops_html = if is_owner {
        let edit_btn = match item.kind.as_str() {
            "moment" => format!(
                r#"<a href="/edit/moments?id={}" onclick="event.stopPropagation()" class="like-pill-btn" style="text-decoration:none;">修改</a>"#,
                item.target_id
            ),
            "diary" => format!(
                r#"<a href="/edit/diaries?id={}" onclick="event.stopPropagation()" class="like-pill-btn" style="text-decoration:none;">修改</a>"#,
                item.target_id
            ),
            _ => String::new(),
        };
        format!(
            r#"<div style="display:inline-flex;align-items:center;gap:6px;" onclick="event.stopPropagation()">
                 {edit_btn}
                 <button type="button" class="like-pill-btn" style="color:var(--md-sys-color-error);border-color:var(--md-sys-color-error);" onclick="openDeleteActivityModal({act_id}, '{act_kind}')">删除</button>
               </div>"#,
            edit_btn = edit_btn,
            act_id = item.id,
            act_kind = escape_html(&item.kind),
        )
    } else {
        String::new()
    };

    let (badge_text, body_html, link_html) = match item.kind.as_str() {
        "diary" => {
            let script_tag = safe_json_script_tag(&item.summary);
            (
                "发表了日志",
                format!(
                    r#"
                    <div style="max-height:360px;overflow:hidden;position:relative;">
                      {script_tag}
                      <div class="md-rich-body md-rich-target"></div>
                    </div>
                    "#
                ),
                r#"<a href="/logs" onclick="event.stopPropagation()" style="font-size:12px;color:var(--md-sys-color-primary);text-decoration:none;font-weight:500;">查看完整日志 →</a>"#,
            )
        }
        "album_create" => {
            let desc = if item.summary.trim().is_empty() {
                String::new()
            } else {
                format!(
                    r#"<p style="font-size:13px;color:var(--md-sys-color-on-surface-variant);margin-top:4px;">{}</p>"#,
                    escape_html(item.summary.trim())
                )
            };
            (
                "创建了新相册",
                format!(
                    r#"
                    <h3 style="font-size:16px;font-weight:700;">《{}》</h3>
                    {desc}
                    {imgs_html}
                    "#,
                    escape_html(&item.title)
                ),
                r#"<a href="/albums" onclick="event.stopPropagation()" style="font-size:12px;color:var(--md-sys-color-primary);text-decoration:none;font-weight:500;">进入相册 →</a>"#,
            )
        }
        "album_append" => (
            "更新了相册",
            format!(
                r#"
                <div style="font-size:14px;font-weight:600;">{}</div>
                {imgs_html}
                "#,
                escape_html(&item.summary)
            ),
            r#"<a href="/albums" onclick="event.stopPropagation()" style="font-size:12px;color:var(--md-sys-color-primary);text-decoration:none;font-weight:500;">查看该相册 →</a>"#,
        ),
        _ => (
            "发布了说说",
            format!(
                r#"
                <div style="font-size:15px;line-height:1.65;white-space:pre-wrap;word-break:break-word;">{}</div>
                {imgs_html}
                "#,
                render_text_with_qzone_em(&item.summary)
            ),
            "",
        ),
    };

    format!(
        r#"
        <section class="m3-card" style="cursor:pointer;" onclick="if(!event.target.closest('button,a,input,video,label')) location.href='/activity/{act_id}'">
          <div style="display:flex;align-items:center;justify-content:space-between;gap:8px;margin-bottom:10px;">
            <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap;">
              <span class="activity-tag">{badge_text}</span>
              <span style="font-size:12px;color:var(--md-sys-color-outline);">{time_label}</span>
            </div>
            <div style="display:flex;align-items:center;gap:8px;">
              {link_html}
              {owner_ops_html}
            </div>
          </div>
          {body_html}
          <div style="display:flex;align-items:center;justify-content:space-between;margin-top:14px;padding-top:10px;border-top:1px solid var(--md-sys-color-surface-container);">
            <span style="font-size:12px;color:var(--md-sys-color-outline);">浏览 {views} 次</span>
            {like_btn_html}
          </div>
          <div onclick="event.stopPropagation()">
            {comments_html}
          </div>
        </section>
        "#,
        act_id = item.id,
        badge_text = badge_text,
        time_label = time_label,
        link_html = link_html,
        owner_ops_html = owner_ops_html,
        body_html = body_html,
        views = item.views,
        like_btn_html = like_btn_html,
        comments_html = comments_html,
    )
}
fn owner_delete_modal_html() -> &'static str {
    r#"
    <style>
      .m3-circle-chk {
        appearance: none;
        -webkit-appearance: none;
        width: 18px;
        height: 18px;
        border-radius: 50%;
        border: 1.5px solid var(--md-sys-color-outline);
        background: transparent;
        cursor: pointer;
        flex-shrink: 0;
        position: relative;
        transition: background 0.15s, border-color 0.15s;
      }
      .m3-circle-chk:checked {
        background: var(--md-sys-color-primary);
        border-color: var(--md-sys-color-primary);
      }
      .m3-circle-chk:checked::after {
        content: '';
        position: absolute;
        left: 5px;
        top: 2px;
        width: 4px;
        height: 8px;
        border: solid var(--md-sys-color-on-primary);
        border-width: 0 2px 2px 0;
        transform: rotate(45deg);
      }
    </style>

    <div id="delActivityModal" onclick="if(event.target===this)closeDeleteActivityModal()"
         style="display:none;position:fixed;inset:0;z-index:200;background:rgba(0,0,0,0.62);backdrop-filter:blur(6px);-webkit-backdrop-filter:blur(6px);align-items:center;justify-content:center;padding:20px;">
      <div class="m3-card" style="width:100%;max-width:320px;margin:0;padding:24px;border-radius:28px;box-shadow:0 16px 40px rgba(0,0,0,0.36);">
        <div style="font-size:18px;font-weight:700;letter-spacing:-0.2px;margin-bottom:8px;">删除这条动态？</div>
        <p style="font-size:13px;color:var(--md-sys-color-on-surface-variant);line-height:1.55;margin-bottom:18px;">
          删除后无法恢复，相关评论也会一并移除。
        </p>

        <label id="delSyncMediaRow" style="display:none;align-items:center;gap:10px;font-size:13px;color:var(--md-sys-color-on-surface-variant);cursor:pointer;user-select:none;margin-bottom:22px;">
          <input type="checkbox" id="delSyncMediaChk" class="m3-circle-chk">
          <span>同步删除相册中的对应照片</span>
        </label>

        <div style="display:flex;justify-content:flex-end;gap:8px;">
          <button type="button" onclick="closeDeleteActivityModal()"
                  style="height:38px;padding:0 16px;border-radius:999px;border:none;background:transparent;color:var(--md-sys-color-primary);font-size:14px;font-weight:600;cursor:pointer;">
            取消
          </button>
          <button type="button" id="confirmDelActivityBtn"
                  style="height:38px;padding:0 18px;border-radius:999px;border:none;background:#C62828;color:#FFFFFF;font-size:14px;font-weight:600;cursor:pointer;">
            删除
          </button>
        </div>
      </div>
    </div>
    <script>
    (() => {
      let pendingDelId = null;
      const modal = document.getElementById('delActivityModal');
      const mediaRow = document.getElementById('delSyncMediaRow');
      const chk = document.getElementById('delSyncMediaChk');
      const confirmBtn = document.getElementById('confirmDelActivityBtn');

      window.openDeleteActivityModal = (id, kind) => {
        pendingDelId = id;
        const isAlbumAct = (kind === 'album_create' || kind === 'album_append');
        if (chk) chk.checked = false;
        if (mediaRow) mediaRow.style.display = isAlbumAct ? 'flex' : 'none';
        if (modal) modal.style.display = 'flex';
      };
      window.closeDeleteActivityModal = () => {
        pendingDelId = null;
        if (modal) modal.style.display = 'none';
      };
      if (confirmBtn) {
        confirmBtn.onclick = async () => {
          if (!pendingDelId) return;
          confirmBtn.disabled = true;
          try {
            const res = await fetch('/api/owner/activity/' + pendingDelId, {
              method: 'DELETE',
              headers: { 'Content-Type': 'application/json' },
              body: JSON.stringify({ delete_media: !!(chk && chk.checked) })
            });
            if (res.ok) {
              closeDeleteActivityModal();
              window.location.href = '/';
            } else {
              alert(await res.text());
            }
          } finally {
            confirmBtn.disabled = false;
          }
        };
      }
    })();
    </script>
    "#
}

/// 4. 相册列表页 `/albums`（含 3 天内上传新图右上角 `New!` 角标 + 博主专属相册回收站）
pub async fn albums_page(State(state): State<AppState>, headers: HeaderMap) -> Html<String> {
    let zone = load_zone_setting().await;
    let blog_title = zone.display_blog_name();
    let action_btn = user_action_btn(&state, &headers).await;
    let fab = owner_fab_html(&state, &headers, 0).await;
    let is_owner = is_owner_logged_in(&state, &headers).await;
    let albums = content_db::list_all_albums(&state.content_pool).await;

    let now_ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    const THREE_DAYS_SECS: i64 = 3 * 86400;

    let mut cards_html = String::new();
    for a in albums {
        let urls = &a.images;
        let cover = urls.first().cloned().unwrap_or_default();
        let back_img = if urls.len() > 1 {
            if is_video_url(&urls[1]) {
                format!(
                    r#"<div class="album-stack-back"><video src="{src}#t=0.1" muted playsinline preload="metadata"></video></div>"#,
                    src = escape_html(&urls[1])
                )
            } else {
                format!(
                    r#"<div class="album-stack-back"><img src="{src}" alt="" loading="lazy"></div>"#,
                    src = escape_html(&urls[1])
                )
            }
        } else {
            String::new()
        };

        let front_media = if cover.is_empty() {
            r#"<div class="album-empty-cover">暂无照片</div>"#.to_string()
        } else if is_video_url(&cover) {
            format!(
                r#"<video src="{src}#t=0.1" muted playsinline preload="metadata"></video><span class="album-video-badge">▶ 视频</span>"#,
                src = escape_html(&cover)
            )
        } else {
            format!(
                r#"<img src="{src}" alt="{title}" loading="lazy">"#,
                src = escape_html(&cover),
                title = escape_html(&a.album_name)
            )
        };

        // 3 天内有新图片上传时在封面右上角显示 New!
        let is_new = a.image_count > 0
            && a.last_upload_at > 0
            && now_ts.saturating_sub(a.last_upload_at) <= THREE_DAYS_SECS;
        let new_badge_html = if is_new {
            r#"<span class="album-new-badge">New!</span>"#
        } else {
            ""
        };

        let dt = format_utc8_ts(a.created_at);
        cards_html.push_str(&format!(
            r#"
            <a href="/album/{id}" class="album-showcase-item">
              <div class="album-stack-stage">
                {back_img}
                <div class="album-stack-front">
                  {new_badge_html}
                  {front_media}
                </div>
              </div>
              <div class="album-meta-row">
                <span style="display:inline-flex;align-items:center;gap:6px;min-width:0;flex-wrap:wrap;">
                  <span class="album-meta-title">{title}</span>
                  {qzone_badge}
                </span>
                <span class="album-meta-time">{dt}</span>
              </div>
            </a>
            "#,
            id = a.id,
            back_img = back_img,
            new_badge_html = new_badge_html,
            front_media = front_media,
            title = escape_html(&a.album_name),
            qzone_badge = if a.source == "qzone" { qzone_source_badge_html() } else { String::new() },
            dt = escape_html(&dt),
        ));
    }

    if cards_html.is_empty() {
        cards_html = r#"<section class="m3-card empty-meteor" style="grid-column:1/-1;padding:44px 12px;">相册里还没有照片～📷</section>"#.to_string();
    }

    // 博主专属：+ 新建相册 左侧加入「回收站」按钮及恢复弹窗
    let (owner_actions, recycle_modal_and_js) = if is_owner {
        let deleted_albums = content_db::list_deleted_albums(&state.content_pool).await;
        let del_count = deleted_albums.len();
        let count_pill = if del_count > 0 {
            format!(
                r#"<span id="albumTrashCountBadge" style="margin-left:4px;padding:1px 6px;border-radius:999px;background:var(--md-sys-color-primary);color:var(--md-sys-color-on-primary);font-size:11px;">{}</span>"#,
                del_count
            )
        } else {
            String::new()
        };

        let btns = format!(
            r#"
            <button type="button" onclick="openAlbumTrashModal()" class="m3-btn m3-btn-tonal" style="height:34px;padding:0 14px;font-size:13px;">
              回收站{count_pill}
            </button>
            <a href="/edit/albums" class="m3-btn" style="height:34px;padding:0 14px;font-size:13px;">+ 新建相册</a>
            "#
        );

        let trash_list_html = if deleted_albums.is_empty() {
            r#"<div style="text-align:center;padding:36px 12px;color:var(--md-sys-color-on-surface-variant);font-size:13px;">回收站空空如也～✨</div>"#.to_string()
        } else {
            deleted_albums
                .iter()
                .map(|da| {
                    let thumb = match da.images.first() {
                        Some(u) if !u.is_empty() && is_video_url(u) => format!(
                            r#"<video src="{}#t=0.1" muted playsinline preload="metadata" style="width:48px;height:48px;border-radius:12px;object-fit:cover;flex-shrink:0;background:#000;border:1px solid var(--md-sys-color-outline-variant);"></video>"#,
                            escape_html(u)
                        ),
                        Some(u) if !u.is_empty() => format!(
                            r#"<img src="{}" style="width:48px;height:48px;border-radius:12px;object-fit:cover;flex-shrink:0;border:1px solid var(--md-sys-color-outline-variant);" alt="">"#,
                            escape_html(u)
                        ),
                        _ => r#"<div style="width:48px;height:48px;border-radius:12px;background:var(--md-sys-color-surface-container);display:flex;align-items:center;justify-content:center;font-size:11px;color:var(--md-sys-color-outline);flex-shrink:0;">无图</div>"#.to_string(),
                    };
                    let del_time = da
                        .deleted_at
                        .map(format_utc8_ts)
                        .unwrap_or_default();
                    format!(
                        r#"
                        <div style="display:flex;align-items:center;justify-content:space-between;gap:12px;padding:10px 12px;border-radius:16px;background:var(--md-sys-color-surface-container);">
                          <div style="display:flex;align-items:center;gap:10px;min-width:0;">
                            {thumb}
                            <div style="min-width:0;">
                              <div style="font-size:14px;font-weight:600;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;">{name}</div>
                              <div style="font-size:11.5px;color:var(--md-sys-color-on-surface-variant);margin-top:2px;">共 {cnt} 张 · 删除于 {del_time}</div>
                            </div>
                          </div>
                          <div style="display:flex;align-items:center;gap:6px;flex-shrink:0;">
                            <button type="button" class="m3-btn" style="height:30px;padding:0 12px;font-size:12px;" onclick="restoreAlbum({id}, this)">恢复</button>
                            <button type="button" class="like-pill-btn" style="height:30px;color:var(--md-sys-color-error);border-color:var(--md-sys-color-error);" onclick="permDeleteAlbum({id}, this)">彻底删除</button>
                          </div>
                        </div>
                        "#,
                        thumb = thumb,
                        name = escape_html(&da.album_name),
                        cnt = da.image_count,
                        del_time = escape_html(&del_time),
                        id = da.id,
                    )
                })
                .collect::<Vec<_>>()
                .join("")
        };

        let modal = format!(
            r#"
            <div id="albumTrashModal" onclick="if(event.target===this)closeAlbumTrashModal()"
                 style="display:none;position:fixed;inset:0;z-index:200;background:rgba(0,0,0,0.62);backdrop-filter:blur(6px);-webkit-backdrop-filter:blur(6px);align-items:center;justify-content:center;padding:20px;">
              <div class="m3-card" style="width:100%;max-width:460px;max-height:80vh;display:flex;flex-direction:column;margin:0;padding:22px;border-radius:28px;box-shadow:0 16px 40px rgba(0,0,0,0.36);">
                <div style="display:flex;align-items:center;justify-content:space-between;margin-bottom:14px;">
                  <div>
                    <div style="font-size:18px;font-weight:700;">相册回收站</div>
                    <div style="font-size:12px;color:var(--md-sys-color-on-surface-variant);margin-top:2px;">已删除的相册可随时恢复到相册列表</div>
                  </div>
                  <button type="button" onclick="closeAlbumTrashModal()" class="icon-pill-btn" style="width:32px;height:32px;font-size:16px;">×</button>
                </div>
                <div style="overflow-y:auto;display:flex;flex-direction:column;gap:10px;padding-right:2px;">
                  {trash_list_html}
                </div>
              </div>
            </div>

            <script>
            (() => {{
              const trashModal = document.getElementById('albumTrashModal');
              let restoredAny = false;
              function removeTrashRow(btn) {{
                const row = btn && btn.parentElement ? btn.parentElement.parentElement : null;
                if (row) row.remove();
                const badge = document.getElementById('albumTrashCountBadge');
                if (badge) {{
                  const left = Math.max(0, (parseInt(badge.textContent || '0', 10) || 0) - 1);
                  if (left > 0) badge.textContent = String(left);
                  else badge.remove();
                }}
              }}
              window.openAlbumTrashModal = () => {{
                if (trashModal) trashModal.style.display = 'flex';
              }};
              window.closeAlbumTrashModal = () => {{
                if (trashModal) trashModal.style.display = 'none';
                if (restoredAny) {{
                  if (window.pjaxNavigate) window.pjaxNavigate('/albums');
                  else location.reload();
                }}
              }};
              window.restoreAlbum = async (id, btn) => {{
                btn.disabled = true;
                try {{
                  const res = await fetch('/api/owner/album/' + id + '/restore', {{ method: 'POST' }});
                  if (res.ok) {{
                    restoredAny = true;
                    removeTrashRow(btn);
                  }} else {{
                    alert(await res.text());
                  }}
                }} finally {{
                  btn.disabled = false;
                }}
              }};
              window.permDeleteAlbum = async (id, btn) => {{
  if (btn.dataset.confirmState !== 'ready') {{
    if (btn.dataset.confirmState === 'counting') return;
    btn.dataset.confirmState = 'counting';
    btn.disabled = true;
    let sec = 3;
    btn.textContent = `确认删除(${{sec}})`;
    const timer = setInterval(() => {{
      sec -= 1;
      if (sec > 0) {{
        btn.textContent = `确认删除(${{sec}})`;
      }} else {{
        clearInterval(timer);
        btn.textContent = '确认删除';
        btn.disabled = false;
        btn.dataset.confirmState = 'ready';
      }}
    }}, 1000);
    return;
  }}

  btn.disabled = true;
  btn.textContent = '删除中...';
  try {{
    const res = await fetch('/api/owner/album/' + id + '/permanent', {{ method: 'DELETE' }});
    if (res.ok) {{
      removeTrashRow(btn);
    }} else {{
      alert(await res.text());
    }}
  }} finally {{
    btn.disabled = false;
  }}
}};
            }})();
            </script>
            "#
        );

        (btns, modal)
    } else {
        (String::new(), String::new())
    };

    let body = format!(
        r#"
        <style>
          .albums-header {{
            display: flex;
            align-items: flex-end;
            justify-content: space-between;
            gap: 12px;
            margin: 6px 4px 20px;
          }}
          .albums-header-title {{
            display: flex;
            align-items: center;
            gap: 10px;
            font-size: 24px;
            font-weight: 800;
            letter-spacing: -0.3px;
            color: var(--md-sys-color-on-surface);
          }}
          .albums-header-sub {{
            font-size: 13px;
            color: var(--md-sys-color-on-surface-variant);
            margin-top: 4px;
          }}
          .albums-showcase-grid {{
            display: grid;
            grid-template-columns: repeat(2, minmax(0, 1fr));
            gap: 26px 20px;
            padding: 2px;
          }}
          @media (max-width: 560px) {{
            .albums-showcase-grid {{
              grid-template-columns: 1fr;
              gap: 24px;
            }}
          }}
          .album-showcase-item {{
            display: block;
            text-decoration: none;
            color: inherit;
          }}
          .album-stack-stage {{
            position: relative;
            width: 100%;
            aspect-ratio: 3 / 4;
            padding-right: 10px;
            padding-top: 6px;
          }}
          .album-stack-back {{
            position: absolute;
            top: 0;
            right: 2px;
            width: calc(100% - 14px);
            height: calc(100% - 10px);
            border-radius: 18px;
            overflow: hidden;
            transform: rotate(3.2deg);
            opacity: 0.72;
            background: var(--md-sys-color-surface-container);
            border: 1px solid var(--md-sys-color-outline-variant);
            box-shadow: 0 6px 18px rgba(0, 0, 0, 0.18);
            transition: transform 0.25s ease;
          }}
          .album-stack-back img,
          .album-stack-back video {{
            width: 100%;
            height: 100%;
            object-fit: cover;
            display: block;
            dynamic-range-limit: high;
          }}
          .album-stack-back video {{
            background: #000;
          }}
          .album-stack-front {{
            position: relative;
            z-index: 1;
            width: 100%;
            height: 100%;
            border-radius: 18px;
            overflow: hidden;
            background: var(--md-sys-color-surface);
            border: 1px solid var(--md-sys-color-outline-variant);
            box-shadow: 0 10px 24px rgba(0, 0, 0, 0.22);
            transition: transform 0.25s ease;
          }}
          .album-stack-front img,
          .album-stack-front video {{
            width: 100%;
            height: 100%;
            object-fit: cover;
            display: block;
            dynamic-range-limit: high;
          }}
          .album-stack-front video {{
            background: #000;
          }}
          .album-video-badge {{
            position: absolute;
            left: 10px;
            bottom: 10px;
            z-index: 3;
            padding: 3px 9px;
            border-radius: 999px;
            background: rgba(0, 0, 0, 0.62);
            backdrop-filter: blur(8px);
            -webkit-backdrop-filter: blur(8px);
            color: #FFFFFF;
            font-size: 11px;
            font-weight: 700;
            letter-spacing: 0.3px;
            pointer-events: none;
          }}
          .album-new-badge {{
            position: absolute;
            top: 10px;
            right: 10px;
            z-index: 3;
            padding: 3px 10px;
            border-radius: 999px;
            background: linear-gradient(135deg, #FF5252, #FF1744);
            color: #FFFFFF;
            font-size: 11px;
            font-weight: 800;
            letter-spacing: 0.4px;
            box-shadow: 0 4px 12px rgba(255, 23, 68, 0.45);
            pointer-events: none;
          }}
          .album-showcase-item:hover .album-stack-front {{
            transform: translateY(-3px);
          }}
          .album-showcase-item:hover .album-stack-back {{
            transform: rotate(5deg) translate(2px, -2px);
          }}
          .album-empty-cover {{
            width: 100%;
            height: 100%;
            display: flex;
            align-items: center;
            justify-content: center;
            font-size: 13px;
            color: var(--md-sys-color-on-surface-variant);
          }}
          .album-meta-row {{
            display: flex;
            align-items: baseline;
            justify-content: space-between;
            gap: 10px;
            margin-top: 10px;
            padding: 0 12px 0 2px;
          }}
          .album-meta-title {{
            font-size: 13.5px;
            font-weight: 600;
            color: var(--md-sys-color-on-surface-variant);
            white-space: nowrap;
            overflow: hidden;
            text-overflow: ellipsis;
          }}
          .album-meta-time {{
            font-size: 12px;
            font-variant-numeric: tabular-nums;
            color: var(--md-sys-color-outline);
            flex-shrink: 0;
          }}
        </style>

        {nav}
        <div class="albums-header">
          <div>
            <div class="albums-header-title">
              <svg width="26" height="26" viewBox="0 0 24 24" fill="none" stroke="var(--md-sys-color-primary)" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M14.5 4h-5L7 7H4a2 2 0 0 0-2 2v9a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2V9a2 2 0 0 0-2-2h-3l-2.5-3z"/><circle cx="12" cy="13" r="3"/></svg>
              <span>相册</span>
            </div>
            <div class="albums-header-sub">用镜头记录生活中的美好瞬间</div>
          </div>
          <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap;justify-content:flex-end;">
            {owner_actions}
            <a href="/" class="back-link">← 返回主页</a>
          </div>
        </div>

        <div class="albums-showcase-grid">
          {cards_html}
        </div>
        {recycle_modal_and_js}
        {fab}
        "#,
        nav = nav_grid_html("albums"),
        owner_actions = owner_actions,
        cards_html = cards_html,
        recycle_modal_and_js = recycle_modal_and_js,
        fab = fab,
    );

    Html(m3_shell(
        &format!("相册 - {}", blog_title),
        blog_title,
        &action_btn,
        &body,
    ))
}

/// 相册详情页 `/album/:id`（管理弹窗左侧加入「删除相册」按钮）
pub async fn album_detail_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::extract::Path(id): axum::extract::Path<i64>,
) -> Html<String> {
    let zone = load_zone_setting().await;
    let blog_title = zone.display_blog_name();
    let action_btn = user_action_btn(&state, &headers).await;
    let fab = owner_fab_html(&state, &headers, 0).await;
    let is_owner = is_owner_logged_in(&state, &headers).await;
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    let current_user = db::get_user_by_cookie(&state.pool, cookie).await;
    let current_username = current_user.as_ref().map(|u| u.username.as_str());
    let current_user_id = current_user.as_ref().map(|u| u.id.as_str());
    let can_comment = current_user.is_some();

    let Some(album) = content_db::get_album_by_id(&state.content_pool, id).await else {
        return Html(m3_shell(
            &format!("相册不存在 - {}", blog_title),
            blog_title,
            &action_btn,
            r#"
            <div class="subpage-header">
              <a href="/albums" class="back-link">← 返回相册</a>
            </div>
            <section class="m3-card empty-meteor" style="padding:56px 20px;">
              该相册不存在或已移入回收站～✨
            </section>
            "#,
        ));
    };

    let urls: Vec<String> = serde_json::from_str(&album.images_json).unwrap_or_default();
    let meta_map: std::collections::HashMap<String, content_db::PhotoMeta> =
        serde_json::from_str(&album.photo_meta_json).unwrap_or_default();

    let hero_bg_url = urls.first().cloned().unwrap_or_default();
    let hero_bg_media_html = if hero_bg_url.is_empty() {
        String::new()
    } else if is_video_url(&hero_bg_url) {
        format!(
            r#"<video class="album-hero-bg-media" src="{url}#t=0.1" muted autoplay loop playsinline preload="metadata"></video>"#,
            url = escape_html(&hero_bg_url)
        )
    } else {
        format!(
            r#"<img class="album-hero-bg-media" src="{url}" alt="">"#,
            url = escape_html(&hero_bg_url)
        )
    };

    let intro_text = if album.description.trim().is_empty() {
        format!("共 {} 张照片", urls.len())
    } else {
        album.description.clone()
    };

    let comments = content_db::list_comments_for_album(&state.content_pool, album.id).await;
    let album_liked = if let Some(u) = &current_user {
        content_db::has_user_liked(&state.content_pool, &u.id, "album", album.id).await
    } else {
        false
    };
    let album_like_btn = render_like_pill_btn("album", album.id, album.likes, album_liked);
    let comments_section_html =
        render_comments_section("album", album.id, &comments, can_comment, current_username, current_user_id, is_owner);

    // 序列化每张图片的元数据供前端灯箱使用
    let lightbox_items_json: String = {
        let arr: Vec<String> = urls
            .iter()
            .map(|u| {
                let is_video = is_video_url(u);
                let meta = meta_map.get(u);
                let desc = meta.map(|m| m.description.as_str()).unwrap_or("");
                let ts = meta
                    .map(|m| m.uploaded_at)
                    .filter(|&t| t > 0)
                    .unwrap_or(album.created_at);
                let time_str = format_photo_ts(ts);
                format!(
                    r#"{{"url":{},"isVideo":{},"desc":{},"time":{}}}"#,
                    serde_json::to_string(u).unwrap_or_else(|_| "\"\"".into()),
                    is_video,
                    serde_json::to_string(desc).unwrap_or_else(|_| "\"\"".into()),
                    serde_json::to_string(&time_str).unwrap_or_else(|_| "\"\"".into()),
                )
            })
            .collect();
        format!("[{}]", arr.join(","))
    };
    let safe_lightbox_script = format!(
        r#"<script type="application/json" id="albumLightboxData">{}</script>"#,
        lightbox_items_json.replace("</", "<\\/")
    );

    let (owner_manage_btn, owner_manage_modal_and_js) = if is_owner {
        let btn = r#"<div style="display:flex;align-items:center;gap:8px;">
          <button type="button" id="deleteAlbumHeroBtn" class="album-hero-edit-btn" style="display:none;background:rgba(198,40,40,0.88);border-color:rgba(255,255,255,0.35);color:#fff;" onclick="confirmDeleteAlbum()">删除相册</button>
          <button type="button" id="toggleAlbumManageBtn" class="album-hero-edit-btn" onclick="toggleAlbumManageMode()">管理</button>
        </div>"#;
        let confirm_modal = global_confirm_modal_html();
        let modal = format!(
            r#"
            {confirm_modal}
            <script>
            (() => {{
              let isManaging = false;
              let currentAlbumName = {name_json};
              let currentAlbumDesc = {desc_json};

              window.toggleAlbumManageMode = () => {{
                isManaging = !isManaging;
                document.body.classList.toggle('album-managing', isManaging);
                const toggleBtn = document.getElementById('toggleAlbumManageBtn');
                const delHeroBtn = document.getElementById('deleteAlbumHeroBtn');
                if (toggleBtn) toggleBtn.textContent = isManaging ? '退出管理' : '管理';
                if (delHeroBtn) delHeroBtn.style.display = isManaging ? 'inline-flex' : 'none';
                const titleEl = document.querySelector('.album-hero-title');
                const introEl = document.querySelector('.album-hero-intro');
                if (titleEl) titleEl.title = isManaging ? '双击编辑相册名称' : '';
                if (introEl) introEl.title = isManaging ? '双击编辑相册简介' : '';
              }};

              window.confirmDeleteAlbum = () => {{
                openSanctuaryDeleteModal({{
                  title: '确认删除相册？',
                  desc: '删除后该相册及其包含的照片动态将无法在空间中显示。',
                  showCheckbox: false,
                  onConfirm: async () => {{
                    const res = await fetch('/api/owner/album/{album_id}', {{ method: 'DELETE' }});
                    if (res.ok) {{
                      if (window.pjaxNavigate) window.pjaxNavigate('/albums');
                      else window.location.href = '/albums';
                    }} else {{
                      alert(await res.text());
                    }}
                  }}
                }});
              }};

              window.confirmDeleteAlbumPhoto = (tileEl) => {{
                if (!tileEl) return;
                const url = tileEl.dataset.url;
                if (!url) return;
                openSanctuaryDeleteModal({{
                  title: '确认删除这张相片？',
                  desc: '将从当前相册中移除该媒体文件。',
                  showCheckbox: false,
                  onConfirm: async () => {{
                    const res = await fetch('/api/owner/album/{album_id}/photo/remove', {{
                      method: 'POST',
                      headers: {{ 'Content-Type': 'application/json' }},
                      body: JSON.stringify({{ url }})
                    }});
                    if (res.ok) {{
                      tileEl.remove();
                      const tiles = Array.from(document.querySelectorAll('.album-media-tile'));
                      tiles.forEach((t, i) => {{ t.dataset.idx = String(i); }});
                      if (window.removeAlbumLightboxItem) window.removeAlbumLightboxItem(url);
                      const introEl = document.querySelector('.album-hero-intro');
                      if (introEl && !currentAlbumDesc) {{
                        introEl.textContent = `共 ${{tiles.length}} 张照片`;
                      }}
                    }} else {{
                      alert(await res.text());
                    }}
                  }}
                }});
              }};

              async function saveAlbumMetaInline(newName, newDesc) {{
                const res = await fetch('/api/owner/album/{album_id}', {{
                  method: 'PUT',
                  headers: {{ 'Content-Type': 'application/json' }},
                  body: JSON.stringify({{ album_name: newName, description: newDesc }})
                }});
                if (!res.ok) throw new Error(await res.text());
                currentAlbumName = newName;
                currentAlbumDesc = newDesc;
                const parts = document.title.split(' - ');
                if (parts.length > 1) document.title = `${{newName}} - ${{parts.slice(1).join(' - ')}}`;
              }}

              const titleEl = document.querySelector('.album-hero-title');
              if (titleEl) {{
                titleEl.addEventListener('dblclick', () => {{
                  if (!isManaging || titleEl.querySelector('input')) return;
                  const inp = document.createElement('input');
                  inp.type = 'text';
                  inp.value = currentAlbumName;
                  inp.className = 'album-inline-edit-input';
                  inp.style.cssText = 'font-size:inherit;font-weight:inherit;color:#fff;background:rgba(0,0,0,0.45);border:1px solid rgba(255,255,255,0.65);border-radius:10px;padding:2px 10px;outline:none;width:min(360px, 80vw);';
                  titleEl.textContent = '';
                  titleEl.appendChild(inp);
                  inp.focus();
                  inp.select();
                  let committed = false;
                  const commit = async () => {{
                    if (committed) return;
                    committed = true;
                    const val = inp.value.trim();
                    if (!val) {{ titleEl.textContent = currentAlbumName; return; }}
                    if (val !== currentAlbumName) {{
                      try {{ await saveAlbumMetaInline(val, currentAlbumDesc); }} catch (e) {{ alert(e.message || '保存失败'); }}
                    }}
                    titleEl.textContent = currentAlbumName;
                  }};
                  inp.addEventListener('blur', commit);
                  inp.addEventListener('keydown', (e) => {{
                    if (e.key === 'Enter') {{ e.preventDefault(); inp.blur(); }}
                    else if (e.key === 'Escape') {{ committed = true; titleEl.textContent = currentAlbumName; }}
                  }});
                }});
              }}

              const introEl = document.querySelector('.album-hero-intro');
              if (introEl) {{
                introEl.addEventListener('dblclick', () => {{
                  if (!isManaging || introEl.querySelector('input')) return;
                  const inp = document.createElement('input');
                  inp.type = 'text';
                  inp.value = currentAlbumDesc;
                  inp.placeholder = '输入相册简介...';
                  inp.style.cssText = 'font-size:inherit;color:#fff;background:rgba(0,0,0,0.45);border:1px solid rgba(255,255,255,0.65);border-radius:8px;padding:2px 10px;outline:none;width:min(420px, 82vw);';
                  introEl.textContent = '';
                  introEl.appendChild(inp);
                  inp.focus();
                  inp.select();
                  let committed = false;
                  const commit = async () => {{
                    if (committed) return;
                    committed = true;
                    const val = inp.value.trim();
                    if (val !== currentAlbumDesc) {{
                      try {{ await saveAlbumMetaInline(currentAlbumName, val); }} catch (e) {{ alert(e.message || '保存失败'); }}
                    }}
                    const cnt = document.querySelectorAll('.album-media-tile').length;
                    introEl.textContent = currentAlbumDesc || `共 ${{cnt}} 张照片`;
                  }};
                  inp.addEventListener('blur', commit);
                  inp.addEventListener('keydown', (e) => {{
                    if (e.key === 'Enter') {{ e.preventDefault(); inp.blur(); }}
                    else if (e.key === 'Escape') {{
                      committed = true;
                      const cnt = document.querySelectorAll('.album-media-tile').length;
                      introEl.textContent = currentAlbumDesc || `共 ${{cnt}} 张照片`;
                    }}
                  }});
                }});
              }}

              const quickBtn = document.getElementById('albumQuickAddBtn');
              const quickInp = document.getElementById('albumQuickAddFiles');
              if (quickBtn && quickInp) {{
                quickBtn.onclick = () => quickInp.click();
                quickInp.addEventListener('change', async () => {{
                  const files = Array.from(quickInp.files || []);
                  if (!files.length) return;
                  quickBtn.disabled = true;
                  const labelEl = quickBtn.querySelector('.album-add-label');
                  if (labelEl) labelEl.textContent = '上传中...';
                  try {{
                    const fd = new FormData();
                    files.forEach((f) => fd.append('files', f, f.name));
                    const upRes = await fetch('/api/owner/upload_media', {{ method: 'POST', body: fd }});
                    if (!upRes.ok) {{
                      alert(await upRes.text());
                      return;
                    }}
                    const upData = await upRes.json();
                    const urls = upData.urls || [];
                    if (!urls.length) return;

                    const appRes = await fetch('/api/owner/album/append', {{
                      method: 'POST',
                      headers: {{ 'Content-Type': 'application/json' }},
                      body: JSON.stringify({{ album_id: {album_id}, images: urls }})
                    }});
                    if (appRes.ok) {{
                      const startIdx = document.querySelectorAll('.album-media-tile').length;
                      const grid = quickBtn.parentElement;
                      urls.forEach((u, offset) => {{
                        const idx = startIdx + offset;
                        const lower = u.toLowerCase();
                        const isVideo = lower.endsWith('.mp4') || lower.endsWith('.webm') || lower.endsWith('.mov') || lower.endsWith('.m4v') || lower.endsWith('.mkv');
                        const tile = document.createElement('div');
                        tile.className = 'album-square-tile album-media-tile';
                        tile.dataset.idx = String(idx);
                        tile.dataset.url = u;
                        tile.onclick = () => window.openPhotoLightbox && window.openPhotoLightbox(Number(tile.dataset.idx), tile);
                        if (isVideo) {{
                          const v = document.createElement('video');
                          v.src = u + '#t=0.1';
                          v.muted = true;
                          v.playsInline = true;
                          v.preload = 'metadata';
                          v.style.cssText = 'width:100%;height:100%;object-fit:cover;background:#000;';
                          tile.appendChild(v);
                        }} else {{
                          const img = document.createElement('img');
                          img.src = u;
                          img.alt = '';
                          img.loading = 'lazy';
                          tile.appendChild(img);
                        }}
                        const delBtnEl = document.createElement('button');
                        delBtnEl.type = 'button';
                        delBtnEl.className = 'album-tile-del-btn';
                        delBtnEl.title = '删除相片';
                        delBtnEl.innerHTML = '×';
                        delBtnEl.onclick = (ev) => {{ ev.stopPropagation(); window.confirmDeleteAlbumPhoto(tile); }};
                        tile.appendChild(delBtnEl);
                        if (grid) grid.insertBefore(tile, quickBtn);
                      }});
                      if (window.appendAlbumLightboxItems) window.appendAlbumLightboxItems(urls);
                      const heroEl = document.querySelector('.album-detail-hero');
                      if (heroEl && !heroEl.querySelector('.album-hero-bg-media') && urls.length) {{
                        const firstUrl = urls[0];
                        const fl = firstUrl.toLowerCase();
                        const isV = fl.endsWith('.mp4') || fl.endsWith('.webm') || fl.endsWith('.mov') || fl.endsWith('.m4v') || fl.endsWith('.mkv');
                        const mediaEl = document.createElement(isV ? 'video' : 'img');
                        mediaEl.className = 'album-hero-bg-media';
                        if (isV) {{
                          mediaEl.src = firstUrl + '#t=0.1';
                          mediaEl.muted = true;
                          mediaEl.autoplay = true;
                          mediaEl.loop = true;
                          mediaEl.playsInline = true;
                          mediaEl.preload = 'metadata';
                        }} else {{
                          mediaEl.src = firstUrl;
                          mediaEl.alt = '';
                        }}
                        heroEl.insertBefore(mediaEl, heroEl.firstChild);
                      }}
                    }} else {{
                      alert(await appRes.text());
                    }}
                  }} finally {{
                    quickBtn.disabled = false;
                    if (labelEl) labelEl.textContent = '添加照片';
                    quickInp.value = '';
                  }}
                }});
              }}
            }})();
            </script>
            "#,
            confirm_modal = confirm_modal,
            name_json = serde_json::to_string(&album.album_name).unwrap_or_default(),
            desc_json = serde_json::to_string(&album.description).unwrap_or_default(),
            album_id = album.id,
        );
        (btn, modal)
    } else {
        ("", String::new())
    };

    let mut photos_html = String::new();
    for (idx, u) in urls.iter().enumerate() {
        let del_tile_btn = if is_owner {
            r#"<button type="button" class="album-tile-del-btn" title="删除相片" onclick="event.stopPropagation();confirmDeleteAlbumPhoto(this.closest('.album-media-tile'))">×</button>"#
        } else {
            ""
        };
        let esc_u = escape_html(u);
        if is_video_url(u) {
            photos_html.push_str(&format!(
                r#"
                <div class="album-square-tile album-media-tile" data-idx="{idx}" data-url="{u}" onclick="openPhotoLightbox(Number(this.dataset.idx), this)">
                  <video src="{u}#t=0.1" muted playsinline preload="metadata" style="width:100%;height:100%;object-fit:cover;background:#000;"></video>
                  {del_tile_btn}
                </div>
                "#,
                idx = idx,
                u = esc_u,
                del_tile_btn = del_tile_btn
            ));
        } else {
            photos_html.push_str(&format!(
                r#"
                <div class="album-square-tile album-media-tile" data-idx="{idx}" data-url="{u}" onclick="openPhotoLightbox(Number(this.dataset.idx), this)">
                  <img src="{u}" alt="" loading="lazy">
                  {del_tile_btn}
                </div>
                "#,
                idx = idx,
                u = esc_u,
                del_tile_btn = del_tile_btn
            ));
        }
    }

    if is_owner {
        photos_html.push_str(
            r#"
            <input id="albumQuickAddFiles" type="file" accept="image/*,video/*,.heic,.heif,.avif,.jxl,.mkv" multiple hidden>
            <button type="button" id="albumQuickAddBtn" class="album-square-tile album-add-tile" title="添加照片并发布动态">
              <span style="font-size:36px;line-height:1;font-weight:300;">+</span>
              <span class="album-add-label" style="font-size:13px;font-weight:600;margin-top:6px;">添加照片</span>
            </button>
            "#,
        );
    } else if photos_html.is_empty() {
        photos_html = r#"<section class="m3-card empty-meteor" style="grid-column:1/-1;padding:36px 20px;">该相册暂无照片～📷</section>"#.to_string();
    }

    let body = format!(
        r#"
        <style>
          .album-detail-hero {{
            position: relative;
            width: 100%;
            min-height: 250px;
            border-radius: 26px;
            overflow: hidden;
            background: var(--md-sys-color-surface-container);
            border: 1px solid var(--md-sys-color-outline-variant);
            display: flex;
            flex-direction: column;
            justify-content: flex-end;
            margin-bottom: 14px;
            box-shadow: 0 10px 28px rgba(0, 0, 0, 0.22);
          }}
          .album-hero-bg-media {{
            position: absolute;
            inset: 0;
            width: 100%;
            height: 100%;
            object-fit: cover;
            z-index: 0;
            dynamic-range-limit: high;
            pointer-events: none;
          }}
          .album-detail-hero::after {{
            content: '';
            position: absolute;
            inset: 0;
            z-index: 1;
            background: linear-gradient(
              to bottom,
              rgba(0, 0, 0, 0.14) 0%,
              rgba(0, 0, 0, 0.46) 55%,
              rgba(0, 0, 0, 0.85) 100%
            );
            pointer-events: none;
          }}
          .album-hero-topbar {{
            position: absolute;
            top: 16px;
            left: 16px;
            right: 16px;
            z-index: 2;
            display: flex;
            align-items: center;
            justify-content: space-between;
          }}
          .album-hero-pill {{
            display: inline-flex;
            align-items: center;
            gap: 4px;
            height: 32px;
            padding: 0 14px;
            border-radius: 999px;
            background: rgba(0, 0, 0, 0.42);
            backdrop-filter: blur(8px);
            -webkit-backdrop-filter: blur(8px);
            color: #FFFFFF;
            font-size: 13px;
            font-weight: 600;
            text-decoration: none;
          }}
          .album-hero-edit-btn {{
            display: inline-flex;
            align-items: center;
            height: 32px;
            padding: 0 14px;
            border-radius: 999px;
            border: 1px solid rgba(255, 255, 255, 0.25);
            background: rgba(255, 255, 255, 0.18);
            backdrop-filter: blur(8px);
            -webkit-backdrop-filter: blur(8px);
            color: #FFFFFF;
            font-size: 12.5px;
            font-weight: 600;
            cursor: pointer;
          }}
          .album-hero-content {{
            position: relative;
            z-index: 2;
            padding: 28px 24px 22px;
            color: #FFFFFF;
          }}
          .album-hero-title-wrap {{
            display: inline-block;
            min-width: 180px;
            max-width: 100%;
            padding-bottom: 10px;
            border-bottom: 2px solid rgba(255, 255, 255, 0.78);
            margin-bottom: 10px;
          }}
          .album-hero-title {{
            font-size: 24px;
            font-weight: 800;
            letter-spacing: -0.3px;
            line-height: 1.25;
            text-shadow: 0 2px 10px rgba(0, 0, 0, 0.4);
          }}
          .album-hero-intro {{
            font-size: 14px;
            line-height: 1.6;
            color: rgba(255, 255, 255, 0.88);
            text-shadow: 0 1px 6px rgba(0, 0, 0, 0.35);
          }}
          .album-square-grid {{
            display: grid;
            grid-template-columns: repeat(2, minmax(0, 1fr));
            gap: 14px;
          }}
          .album-square-tile {{
            position: relative;
            display: block;
            width: 100%;
            aspect-ratio: 1 / 1;
            border-radius: 20px;
            overflow: hidden;
            background: var(--md-sys-color-surface);
            border: 1px solid var(--md-sys-color-outline-variant);
            box-shadow: 0 4px 14px rgba(0, 0, 0, 0.14);
            cursor: zoom-in;
          }}
          .album-square-tile img,
          .album-square-tile video {{
            width: 100%;
            height: 100%;
            object-fit: cover;
            display: block;
            dynamic-range-limit: high;
            transition: transform 0.25s ease;
          }}
          .album-square-tile:hover img,
          .album-square-tile:hover video {{
            transform: scale(1.03);
          }}
          .album-tile-del-btn {{
            display: none;
            position: absolute;
            top: 8px;
            right: 8px;
            z-index: 5;
            width: 26px;
            height: 26px;
            border-radius: 50%;
            border: 1.5px solid rgba(255, 255, 255, 0.85);
            background: rgba(20, 18, 24, 0.78);
            color: #fff;
            font-size: 16px;
            line-height: 1;
            align-items: center;
            justify-content: center;
            cursor: pointer;
            box-shadow: 0 2px 8px rgba(0,0,0,0.35);
            transition: transform 0.15s ease, background 0.15s ease;
          }}
          .album-tile-del-btn:hover {{
            background: #C62828;
            transform: scale(1.08);
          }}
          body.album-managing .album-tile-del-btn {{
            display: inline-flex;
          }}
          body.album-managing .album-hero-title,
          body.album-managing .album-hero-intro {{
            cursor: text;
            border-bottom: 1px dashed rgba(255,255,255,0.45);
          }}
          .album-add-tile {{
            display: flex;
            flex-direction: column;
            align-items: center;
            justify-content: center;
            background: var(--md-sys-color-surface-container);
            border: 1.5px dashed var(--md-sys-color-outline);
            color: var(--md-sys-color-primary);
            box-shadow: none;
            cursor: pointer;
            transition: background 0.15s, border-color 0.15s;
          }}
          .album-add-tile:hover {{
            background: var(--md-sys-color-secondary-container);
            color: var(--md-sys-color-on-secondary-container);
            border-color: var(--md-sys-color-primary);
          }}

          /* 图片查看灯箱（原位扩大动画 + 左下角行内描述 + 右下角上传时间） */
          .photo-lightbox-backdrop {{
            display: none;
            position: fixed;
            inset: 0;
            z-index: 260;
            background: rgba(12, 12, 14, 0.86);
            backdrop-filter: blur(14px);
            -webkit-backdrop-filter: blur(14px);
            align-items: center;
            justify-content: center;
            opacity: 0;
            transition: opacity 0.28s ease;
          }}
          .photo-lightbox-backdrop.open {{
            display: flex;
            opacity: 1;
          }}
          .lb-close-btn {{
            position: fixed;
            top: 20px;
            right: 22px;
            width: 38px;
            height: 38px;
            border-radius: 50%;
            border: none;
            background: rgba(255, 255, 255, 0.88);
            color: #1A1A1A;
            font-size: 20px;
            line-height: 1;
            display: flex;
            align-items: center;
            justify-content: center;
            cursor: pointer;
            z-index: 270;
            box-shadow: 0 4px 14px rgba(0, 0, 0, 0.3);
          }}
          .lb-nav-btn {{
            position: fixed;
            top: 50%;
            transform: translateY(-50%);
            width: 42px;
            height: 42px;
            border-radius: 50%;
            border: 1px solid rgba(255, 255, 255, 0.18);
            background: rgba(255, 255, 255, 0.14);
            color: #FFFFFF;
            font-size: 20px;
            display: flex;
            align-items: center;
            justify-content: center;
            cursor: pointer;
            z-index: 270;
            backdrop-filter: blur(6px);
          }}
          .lb-nav-btn:hover {{
            background: rgba(255, 255, 255, 0.26);
          }}
          .lb-prev {{ left: 20px; }}
          .lb-next {{ right: 20px; }}
          .lb-stage-card {{
            position: relative;
            max-width: min(86vw, 760px);
            max-height: 82vh;
            border-radius: 20px;
            overflow: hidden;
            background: #111;
            box-shadow: 0 24px 64px rgba(0, 0, 0, 0.55);
            transform-origin: center center;
            will-change: transform, opacity;
          }}
          .lb-stage-card img,
          .lb-stage-card video {{
            display: block;
            max-width: min(86vw, 760px);
            max-height: 82vh;
            width: auto;
            height: auto;
            object-fit: contain;
            dynamic-range-limit: high;
          }}
          .lb-stage-card .m3-video-wrap {{
            max-width: min(86vw, 760px);
            max-height: 82vh;
            width: auto;
            height: auto;
            display: flex;
            align-items: center;
            justify-content: center;
          }}
          .lb-stage-card .m3-video-wrap video {{
            width: auto !important;
            height: auto !important;
            max-width: min(86vw, 760px) !important;
            max-height: 82vh !important;
            object-fit: contain;
          }}
          .lb-stage-card .m3-video-controls {{
            opacity: 1;
            transform: translateY(0);
            z-index: 6;
          }}
          .lb-stage-card.is-video .lb-bottom-gradient {{
            display: none;
          }}
          .lb-stage-card.is-video .lb-desc-zone,
          .lb-stage-card.is-video .lb-time-label {{
            bottom: 58px;
          }}
          .lb-bottom-gradient {{
            position: absolute;
            left: 0;
            right: 0;
            bottom: 0;
            height: 76px;
            background: linear-gradient(to top, rgba(0, 0, 0, 0.68) 0%, rgba(0, 0, 0, 0) 100%);
            pointer-events: none;
          }}
          .lb-desc-zone {{
            position: absolute;
            left: 16px;
            bottom: 14px;
            z-index: 3;
            min-width: 140px;
            max-width: 62%;
            min-height: 26px;
            display: flex;
            align-items: center;
          }}
          .lb-desc-text {{
            font-size: 13.5px;
            font-weight: 500;
            color: rgba(255, 255, 255, 0.94);
            text-shadow: 0 1px 4px rgba(0, 0, 0, 0.65);
            white-space: nowrap;
            overflow: hidden;
            text-overflow: ellipsis;
            user-select: none;
          }}
          .lb-desc-inline-input {{
            width: 100%;
            min-width: 160px;
            height: 28px;
            padding: 0 8px;
            border-radius: 8px;
            border: 1px solid rgba(255, 255, 255, 0.55);
            background: rgba(0, 0, 0, 0.52);
            color: #FFFFFF;
            font-size: 13.5px;
            outline: none;
          }}
          .lb-time-label {{
            position: absolute;
            right: 16px;
            bottom: 15px;
            z-index: 3;
            font-size: 12.5px;
            font-variant-numeric: tabular-nums;
            color: rgba(255, 255, 255, 0.85);
            text-shadow: 0 1px 4px rgba(0, 0, 0, 0.65);
            pointer-events: none;
          }}
          .lb-dots-row {{
            position: fixed;
            bottom: 22px;
            left: 50%;
            transform: translateX(-50%);
            display: flex;
            align-items: center;
            gap: 7px;
            z-index: 270;
          }}
          .lb-dot {{
            width: 6px;
            height: 6px;
            border-radius: 50%;
            background: rgba(255, 255, 255, 0.35);
            transition: transform 0.2s, background 0.2s;
          }}
          .lb-dot.active {{
            background: #FFFFFF;
            transform: scale(1.3);
          }}
        </style>

        <div class="album-detail-hero">
          {hero_bg_media_html}
          <div class="album-hero-topbar">
            <a href="/albums" class="album-hero-pill">← 返回相册</a>
            {owner_manage_btn}
          </div>
          <div class="album-hero-content">
            <div class="album-hero-title-wrap">
              <div class="album-hero-title">{title}</div>
            </div>
            <div class="album-hero-intro">{intro_text}</div>
          </div>
        </div>

        <section class="m3-card" style="padding:14px 18px;">
          <div style="display:flex;align-items:center;justify-content:space-between;margin-bottom:4px;">
            <span style="font-size:13px;font-weight:600;color:var(--md-sys-color-on-surface-variant);">
              相册评论 ({comment_count})
            </span>
            {album_like_btn}
          </div>
          {comments_section_html}
        </section>

        <div class="album-square-grid">
          {photos_html}
        </div>

        <!-- 图片查看灯箱 -->
        <div id="photoLightbox" class="photo-lightbox-backdrop" onclick="if(event.target===this)closePhotoLightbox()">
          <button type="button" class="lb-close-btn" onclick="closePhotoLightbox()" aria-label="关闭">×</button>
          <button type="button" id="lbPrevBtn" class="lb-nav-btn lb-prev" onclick="stepPhotoLightbox(-1)">‹</button>
          <button type="button" id="lbNextBtn" class="lb-nav-btn lb-next" onclick="stepPhotoLightbox(1)">›</button>

          <div id="lbStageCard" class="lb-stage-card">
            <div id="lbMediaSlot"></div>
            <div class="lb-bottom-gradient"></div>
            <div id="lbDescZone" class="lb-desc-zone" title="{desc_hint}">
              <span id="lbDescText" class="lb-desc-text"></span>
              <input id="lbDescInput" class="lb-desc-inline-input" type="text" maxlength="120" style="display:none;">
            </div>
            <div id="lbTimeLabel" class="lb-time-label"></div>
          </div>

          <div id="lbDotsRow" class="lb-dots-row"></div>
        </div>

        {safe_lightbox_script}
        <script>
        (() => {{
          const isOwner = {is_owner_js};
          const albumId = {album_id};
          let items = [];
          try {{
            items = JSON.parse(document.getElementById('albumLightboxData').textContent || '[]');
          }} catch (_) {{}}
          window.appendAlbumLightboxItems = (urls) => {{
            (urls || []).forEach((u) => {{
              const lower = u.toLowerCase();
              const isVideo = lower.endsWith('.mp4') || lower.endsWith('.webm') || lower.endsWith('.mov') || lower.endsWith('.m4v') || lower.endsWith('.mkv');
              items.push({{ url: u, isVideo, desc: '', time: '刚刚' }});
            }});
          }};
          window.removeAlbumLightboxItem = (url) => {{
            const idx = items.findIndex((it) => it.url === url);
            if (idx !== -1) items.splice(idx, 1);
          }};

          const backdrop = document.getElementById('photoLightbox');
          const stageCard = document.getElementById('lbStageCard');
          const mediaSlot = document.getElementById('lbMediaSlot');
          const descZone = document.getElementById('lbDescZone');
          const descText = document.getElementById('lbDescText');
          const descInput = document.getElementById('lbDescInput');
          const timeLabel = document.getElementById('lbTimeLabel');
          const dotsRow = document.getElementById('lbDotsRow');
          const prevBtn = document.getElementById('lbPrevBtn');
          const nextBtn = document.getElementById('lbNextBtn');

          let curIdx = 0;
          let isEditingDesc = false;

          if (isOwner && descZone) {{
            descZone.style.cursor = 'text';
          }}

          function renderDots() {{
            if (!dotsRow) return;
            if (items.length <= 1) {{
              dotsRow.innerHTML = '';
              if (prevBtn) prevBtn.style.display = 'none';
              if (nextBtn) nextBtn.style.display = 'none';
              return;
            }}
            if (prevBtn) prevBtn.style.display = 'flex';
            if (nextBtn) nextBtn.style.display = 'flex';
            dotsRow.innerHTML = items
              .map((_, i) => `<span class="lb-dot ${{i === curIdx ? 'active' : ''}}"></span>`)
              .join('');
          }}

          function renderSlide(idx) {{
            if (!items.length) return;
            curIdx = (idx + items.length) % items.length;
            const it = items[curIdx];
            isEditingDesc = false;

            if (stageCard) stageCard.classList.toggle('is-video', !!it.isVideo);
            if (it.isVideo) {{
              mediaSlot.innerHTML = `<video src="${{escHtml(it.url)}}" controls autoplay playsinline preload="metadata"></video>`;
              if (window.initSanctuaryVideoPlayers) window.initSanctuaryVideoPlayers(mediaSlot);
            }} else {{
              mediaSlot.innerHTML = `<img src="${{escHtml(it.url)}}" alt="">`;
            }}

            // 无描述时不显示任何文字，但保留左下角点击区域
            descInput.style.display = 'none';
            descText.style.display = 'inline-block';
            descText.textContent = it.desc || '';
            timeLabel.textContent = it.time || '';
            renderDots();
          }}

          function startInlineEditDesc() {{
            if (!isOwner || isEditingDesc || !items.length) return;
            isEditingDesc = true;
            const it = items[curIdx];
            descText.style.display = 'none';
            descInput.style.display = 'block';
            descInput.value = it.desc || '';
            descInput.focus();
            descInput.select();
          }}

          async function commitInlineEditDesc() {{
            if (!isEditingDesc) return;
            isEditingDesc = false;
            const it = items[curIdx];
            const newDesc = descInput.value.trim();
            descInput.style.display = 'none';
            descText.style.display = 'inline-block';
            descText.textContent = newDesc;

            if (newDesc === (it.desc || '')) return;
            it.desc = newDesc;
            try {{
              await fetch(`/api/owner/album/${{albumId}}/photo_desc`, {{
                method: 'PUT',
                headers: {{ 'Content-Type': 'application/json' }},
                body: JSON.stringify({{ photo_url: it.url, description: newDesc }})
              }});
            }} catch (_) {{}}
          }}

          if (descZone) {{
            descZone.addEventListener('click', (e) => {{
              e.stopPropagation();
              startInlineEditDesc();
            }});
          }}
          if (descInput) {{
            descInput.addEventListener('click', (e) => e.stopPropagation());
            descInput.addEventListener('keydown', (e) => {{
              e.stopPropagation();
              if (e.key === 'Enter') {{
                e.preventDefault();
                commitInlineEditDesc();
              }} else if (e.key === 'Escape') {{
                isEditingDesc = false;
                descInput.style.display = 'none';
                descText.style.display = 'inline-block';
              }}
            }});
            descInput.addEventListener('blur', commitInlineEditDesc);
          }}

          window.openPhotoLightbox = (idx, originEl) => {{
            if (!items.length) return;
            renderSlide(idx);

            const originRect = originEl ? originEl.getBoundingClientRect() : null;
            backdrop.style.display = 'flex';
            stageCard.style.transition = 'none';
            stageCard.style.transform = 'none';
            void backdrop.offsetWidth;
            backdrop.classList.add('open');

            if (originRect) {{
              const targetRect = stageCard.getBoundingClientRect();
              if (targetRect.width > 0 && targetRect.height > 0) {{
                const dx = (originRect.left + originRect.width / 2) - (targetRect.left + targetRect.width / 2);
                const dy = (originRect.top + originRect.height / 2) - (targetRect.top + targetRect.height / 2);
                const sx = Math.max(0.15, originRect.width / targetRect.width);
                const sy = Math.max(0.15, originRect.height / targetRect.height);

                stageCard.style.transform = `translate(${{dx}}px, ${{dy}}px) scale(${{sx}}, ${{sy}})`;
                stageCard.style.opacity = '0.6';
                void stageCard.offsetWidth;

                stageCard.style.transition = 'transform 0.34s cubic-bezier(0.2, 0.85, 0.25, 1), opacity 0.26s ease';
                stageCard.style.transform = 'translate(0px, 0px) scale(1, 1)';
                stageCard.style.opacity = '1';
              }}
            }}
          }};

          window.closePhotoLightbox = () => {{
            if (isEditingDesc) commitInlineEditDesc();
            const originTile = document.querySelector(`.album-media-tile[data-idx="${{curIdx}}"]`);
            const originRect = originTile ? originTile.getBoundingClientRect() : null;
            const targetRect = stageCard.getBoundingClientRect();

            backdrop.classList.remove('open');
            if (originRect && targetRect.width > 0) {{
              const dx = (originRect.left + originRect.width / 2) - (targetRect.left + targetRect.width / 2);
              const dy = (originRect.top + originRect.height / 2) - (targetRect.top + targetRect.height / 2);
              const sx = Math.max(0.15, originRect.width / targetRect.width);
              const sy = Math.max(0.15, originRect.height / targetRect.height);
              stageCard.style.transition = 'transform 0.26s cubic-bezier(0.4, 0, 0.2, 1), opacity 0.22s ease';
              stageCard.style.transform = `translate(${{dx}}px, ${{dy}}px) scale(${{sx}}, ${{sy}})`;
              stageCard.style.opacity = '0';
            }}

            setTimeout(() => {{
              backdrop.style.display = 'none';
              stageCard.style.transition = 'none';
              stageCard.style.transform = 'none';
              stageCard.style.opacity = '1';
              mediaSlot.innerHTML = '';
            }}, 260);
          }};

          let isStepAnimating = false;
          window.stepPhotoLightbox = (delta) => {{
            if (items.length <= 1 || isStepAnimating) return;
            if (isEditingDesc) commitInlineEditDesc();
            isStepAnimating = true;
            mediaSlot.querySelectorAll('video').forEach((v) => {{ try {{ v.pause(); }} catch (_) {{}} }});
            const outX = delta > 0 ? '-13%' : '13%';
            const inX = delta > 0 ? '13%' : '-13%';
            stageCard.style.transition = 'transform 0.16s cubic-bezier(0.4, 0, 1, 1), opacity 0.16s ease';
            stageCard.style.transform = `translateX(${{outX}})`;
            stageCard.style.opacity = '0';
            setTimeout(() => {{
              renderSlide(curIdx + delta);
              stageCard.style.transition = 'none';
              stageCard.style.transform = `translateX(${{inX}})`;
              stageCard.style.opacity = '0';
              void stageCard.offsetWidth;
              stageCard.style.transition = 'transform 0.24s cubic-bezier(0.22, 1, 0.36, 1), opacity 0.24s ease';
              stageCard.style.transform = 'translateX(0)';
              stageCard.style.opacity = '1';
              setTimeout(() => {{ isStepAnimating = false; }}, 245);
            }}, 160);
          }};

          document.addEventListener('keydown', (e) => {{
            if (backdrop.style.display !== 'flex' || isEditingDesc) return;
            if (e.key === 'Escape') closePhotoLightbox();
            if (e.key === 'ArrowLeft') stepPhotoLightbox(-1);
            if (e.key === 'ArrowRight') stepPhotoLightbox(1);
          }});
        }})();
        </script>

        {owner_manage_modal_and_js}
        {fab}
        "#,
        hero_bg_media_html = hero_bg_media_html,
        owner_manage_btn = owner_manage_btn,
        title = escape_html(&album.album_name),
        intro_text = escape_html(&intro_text),
        comment_count = comments.len(),
        album_like_btn = album_like_btn,
        comments_section_html = comments_section_html,
        photos_html = photos_html,
        desc_hint = if is_owner { "点击编辑图片描述" } else { "" },
        safe_lightbox_script = safe_lightbox_script,
        is_owner_js = if is_owner { "true" } else { "false" },
        album_id = album.id,
        owner_manage_modal_and_js = owner_manage_modal_and_js,
        fab = fab,
    );

    Html(m3_shell(
        &format!("{} - {}", album.album_name, blog_title),
        blog_title,
        &action_btn,
        &body,
    ))
}

const FEED_PAGE_SIZE: i64 = 20;

#[derive(serde::Deserialize)]
pub struct FeedPageQuery {
    pub offset: Option<i64>,
    pub limit: Option<i64>,
    pub ym: Option<String>,
    pub jump: Option<u8>,
}

fn utc8_ym_end_ts(ym: &str) -> Option<i64> {
    let parts: Vec<&str> = ym.split('-').collect();
    if parts.len() != 2 {
        return None;
    }
    let year: i32 = parts[0].parse().ok()?;
    let month: u32 = parts[1].parse().ok()?;
    if !(1..=12).contains(&month) {
        return None;
    }
    let (next_y, next_m) = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
    let naive = chrono::NaiveDate::from_ymd_opt(next_y, next_m, 1)?.and_hms_opt(0, 0, 0)?;
    // UTC+8 -> UTC
    Some(naive.and_utc().timestamp() - 8 * 3600)
}

async fn render_home_feed_cards(
    state: &AppState,
    keys: &[content_db::HomeFeedKey],
    owner_name: &str,
    avatar_src: &str,
    owner_x_handle: Option<&str>,
    current_user: Option<&db::User>,
    is_owner: bool,
) -> String {
    let current_username = current_user.map(|u| u.username.as_str());
    let current_user_id = current_user.map(|u| u.id.as_str());
    let can_comment = current_user.is_some();

    let mut cards = Vec::with_capacity(keys.len());
    for key in keys {
        let card_html = match key {
            content_db::HomeFeedKey::Diary(id) => {
                let Some(d) = content_db::get_diary_by_id(&state.content_pool, *id).await else {
                    continue;
                };
                let card = render_diary_preview_card(&d, owner_name, false, is_owner);
                let liked = if let Some(u) = current_user {
                    content_db::has_user_liked(&state.content_pool, &u.id, "diary", d.id).await
                } else {
                    false
                };
                let like_btn = render_like_pill_btn("diary", d.id, d.likes, liked);
                let comments = content_db::list_comments_with_activity(&state.content_pool, "diary", d.id).await;
                let comments_html = render_comments_section("diary", d.id, &comments, can_comment, current_username, current_user_id, is_owner);
                let interaction = format!(
                    r#"<div style="display:flex;align-items:center;justify-content:flex-end;margin-top:10px;">{like_btn}</div>{comments_html}"#
                );
                card.replacen("</article>", &format!("{}</article>", interaction), 1)
            }
            content_db::HomeFeedKey::Moment(id) => {
                let Some(m) = content_db::get_moment_by_id(&state.content_pool, *id).await else {
                    continue;
                };
                let time_str = format_cn_full_date(m.created_at);
                let imgs_html = render_media_grid(&m.images);

                let liked = if let Some(u) = current_user {
                    content_db::has_user_liked(&state.content_pool, &u.id, "moment", m.id).await
                } else {
                    false
                };
                let like_btn = render_like_pill_btn("moment", m.id, m.likes, liked);
                let comments = content_db::list_comments_with_activity(&state.content_pool, "moment", m.id).await;
                let comments_html = render_comments_section("moment", m.id, &comments, can_comment, current_username, current_user_id, is_owner);

                let x_origin_btn = if m.source == "qzone" {
                    qzone_origin_btn_html(&m.source, &m.external_id)
                } else {
                    x_origin_btn_html(&m.source, &m.external_id, owner_x_handle)
                };
                let moment_body_text = if m.source == "x" {
                    strip_tco_links(&m.text)
                } else {
                    m.text.clone()
                };
                let quoted_html = if m.source == "x" || m.source == "qzone" {
                    render_quoted_tweet_html(&m.quoted_json, &m.source)
                } else {
                    String::new()
                };
                let owner_btns = if is_owner {
                    format!(
                        r#"<div style="display:flex;align-items:center;justify-content:space-between;gap:8px;margin-top:14px;padding-top:10px;border-top:1px solid var(--md-sys-color-outline-variant);flex-wrap:wrap;">
                        <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap;">
                          <a href="/moments#moment-{id}" class="back-link">查看说说 →</a>
                          {x_origin_btn}
                          <a href="/edit/moments?id={id}" class="like-pill-btn" style="text-decoration:none;">修改</a>
                          <button type="button" class="like-pill-btn" style="color:var(--md-sys-color-error);border-color:var(--md-sys-color-error);" onclick="deleteHomeActivity('moment', {id}, 0)">删除</button>
                        </div>
                        {like_btn}
                      </div>"#,
                        id = m.id,
                        x_origin_btn = x_origin_btn,
                        like_btn = like_btn,
                    )
                } else {
                    format!(
                        r#"<div style="display:flex;align-items:center;justify-content:space-between;gap:8px;margin-top:14px;padding-top:10px;border-top:1px solid var(--md-sys-color-outline-variant);flex-wrap:wrap;">
                        <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap;">
                          <a href="/moments#moment-{id}" class="back-link">查看说说 →</a>
                          {x_origin_btn}
                        </div>
                        {like_btn}
                      </div>"#,
                        id = m.id,
                        x_origin_btn = x_origin_btn,
                        like_btn = like_btn,
                    )
                };

                format!(
                    r#"
                <article class="m3-card" id="home-moment-{id}">
                  <div style="display:flex;align-items:center;justify-content:space-between;flex-wrap:wrap;gap:6px 10px;margin-bottom:10px;">
                    <div style="display:flex;align-items:center;flex-wrap:wrap;gap:6px 8px;min-width:0;">
                      <img class="avatar-sm" src="{avatar_src}" onerror="this.style.display='none'" alt="">
                      <span style="font-size:14px;font-weight:600;white-space:nowrap;">{owner_name}</span>
                      <span class="activity-tag">随记</span>
                      {x_badge}
                    </div>
                    <span style="font-size:12px;color:var(--md-sys-color-on-surface-variant);white-space:nowrap;flex-shrink:0;">{time_str}</span>
                  </div>
                  <div style="font-size:15px;line-height:1.65;white-space:pre-wrap;word-break:break-word;">{body_text}</div>
                  {imgs_html}
                  {quoted_html}
                  {owner_btns}
                  {comments_html}
                </article>
                "#,
                    id = m.id,
                    avatar_src = escape_html(avatar_src),
                    owner_name = escape_html(owner_name),
                    x_badge = moment_source_badge_html(&m.source),
                    time_str = escape_html(&time_str),
                    body_text = render_text_with_qzone_em(&moment_body_text),
                    imgs_html = imgs_html,
                    quoted_html = quoted_html,
                    comments_html = comments_html,
                    owner_btns = owner_btns,
                )
            }
            content_db::HomeFeedKey::AlbumActivity(id) => {
                let Some(act) = content_db::get_activity_by_id(&state.content_pool, *id).await else {
                    continue;
                };
                let time_str = format_cn_full_date(act.created_at);
                let view_imgs_html = render_media_grid(&act.preview_images);

                let edit_panel_html = if is_owner {
                    let mut edit_items = String::new();
                    for (idx, url) in act.preview_images.iter().enumerate() {
                        let esc_url = escape_html(url);
                        let thumb_media = if is_video_url(url) {
                            format!(r#"<video src="{esc_url}#t=0.1" muted playsinline preload="metadata" style="width:100%;height:100%;object-fit:cover;display:block;background:#000;"></video>"#)
                        } else {
                            format!(r#"<img src="{esc_url}" style="width:100%;height:100%;object-fit:cover;display:block;">"#)
                        };
                        edit_items.push_str(&format!(
                            r#"
                        <div id="act-{aid}-photo-{idx}" style="position:relative;width:116px;height:116px;border-radius:14px;overflow:hidden;border:1px solid var(--md-sys-color-outline-variant);">
                          {thumb_media}
                          <button type="button" title="移除此媒体" onclick="confirmRemoveActivityPhoto({tid}, {aid}, '{esc_url}', 'act-{aid}-photo-{idx}')" style="position:absolute;top:6px;right:6px;width:24px;height:24px;border-radius:50%;border:1.5px solid #fff;background:rgba(20,18,24,0.78);color:#fff;display:flex;align-items:center;justify-content:center;cursor:pointer;padding:0;">
                            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round"><line x1="6" y1="12" x2="18" y2="12"/></svg>
                          </button>
                        </div>
                        "#,
                            aid = act.id,
                            tid = act.target_id,
                            idx = idx,
                            esc_url = esc_url,
                            thumb_media = thumb_media,
                        ));
                    }

                    format!(
                        r#"
                    <div id="album-edit-panel-{aid}" style="display:none;margin-top:12px;">
                      <div style="display:flex;gap:10px;flex-wrap:wrap;align-items:center;">
                        {edit_items}
                        <label style="width:116px;height:116px;border-radius:14px;border:1.5px dashed var(--md-sys-color-outline);background:var(--md-sys-color-surface-container-low);display:flex;flex-direction:column;align-items:center;justify-content:center;cursor:pointer;color:var(--md-sys-color-on-surface-variant);">
                          <input type="file" multiple accept="image/*,video/*,.heic,.heif,.avif,.jxl,.mkv" style="display:none;" onchange="appendPhotosToAlbumActivity({tid}, {aid}, this)">
                          <svg width="32" height="32" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><line x1="12" y1="5" x2="12" y2="19"/><line x1="5" y1="12" x2="19" y2="12"/></svg>
                          <span style="font-size:11px;margin-top:4px;">添加相片</span>
                        </label>
                      </div>
                      <div style="margin-top:10px;">
                        <button type="button" class="like-pill-btn" onclick="toggleAlbumActivityEdit({aid}, false)">完成修改</button>
                      </div>
                    </div>
                    "#,
                        aid = act.id,
                        tid = act.target_id,
                        edit_items = edit_items,
                    )
                } else {
                    String::new()
                };

                let liked = if let Some(u) = current_user {
                    content_db::has_user_liked(&state.content_pool, &u.id, "activity", act.id).await
                } else {
                    false
                };
                let like_btn = render_like_pill_btn("activity", act.id, act.likes, liked);
                let interaction_html = render_comments_section("activity", act.id, &act.comments, can_comment, current_username, current_user_id, is_owner);

                let owner_btns = if is_owner {
                    format!(
                        r#"<div style="display:flex;align-items:center;justify-content:space-between;gap:8px;margin-top:14px;padding-top:10px;border-top:1px solid var(--md-sys-color-outline-variant);flex-wrap:wrap;">
                        <div style="display:flex;align-items:center;gap:8px;">
                          <a href="/album/{tid}" class="back-link">进入相册 →</a>
                          <button type="button" class="like-pill-btn" onclick="toggleAlbumActivityEdit({aid}, true)">修改</button>
                          <button type="button" class="like-pill-btn" style="color:var(--md-sys-color-error);border-color:var(--md-sys-color-error);" onclick="deleteHomeActivity('album', {tid}, {aid})">删除</button>
                        </div>
                        {like_btn}
                      </div>"#,
                        tid = act.target_id,
                        aid = act.id,
                        like_btn = like_btn,
                    )
                } else {
                    format!(
                        r#"<div style="display:flex;align-items:center;justify-content:space-between;gap:8px;margin-top:14px;padding-top:10px;border-top:1px solid var(--md-sys-color-outline-variant);flex-wrap:wrap;">
                        <a href="/album/{tid}" class="back-link">进入相册 →</a>
                        {like_btn}
                      </div>"#,
                        tid = act.target_id,
                        like_btn = like_btn,
                    )
                };

                format!(
                    r#"
                <article class="m3-card" id="activity-{aid}">
                  <div style="display:flex;align-items:center;justify-content:space-between;margin-bottom:10px;">
                    <div style="display:flex;align-items:center;gap:8px;">
                      <img class="avatar-sm" src="{avatar_src}" onerror="this.style.display='none'" alt="">
                      <span style="font-size:14px;font-weight:600;">{owner_name}</span>
                      <span class="activity-tag">相册</span>
                    </div>
                    <span style="font-size:12px;color:var(--md-sys-color-on-surface-variant);">{time_str}</span>
                  </div>
                  <div style="font-size:14px;line-height:1.7;">{summary}</div>
                  <div id="album-view-panel-{aid}">{view_imgs_html}</div>
                  {edit_panel_html}
                  {interaction_html}
                  {owner_btns}
                </article>
                "#,
                    aid = act.id,
                    avatar_src = escape_html(avatar_src),
                    owner_name = escape_html(owner_name),
                    time_str = escape_html(&time_str),
                    summary = escape_html(&act.summary),
                    view_imgs_html = view_imgs_html,
                    edit_panel_html = edit_panel_html,
                    interaction_html = interaction_html,
                    owner_btns = owner_btns,
                )
            }
        };
        cards.push(card_html);
    }
    cards.join("")
}

/// 分页获取主页动态流 API：`GET /api/home_feed?offset=20&limit=20`
pub async fn api_home_feed(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<FeedPageQuery>,
) -> Json<serde_json::Value> {
    let zone = load_zone_setting().await;
    let owner_name = zone.display_owner_name();
    let owner_x_handle = crate::config::x_username(&zone);
    let is_owner = is_owner_logged_in(&state, &headers).await;
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    let current_user = db::get_user_by_cookie(&state.pool, cookie).await;
    let raw_avatar = zone.avatar.trim();
    let avatar_src = if raw_avatar.is_empty() {
        "/owner_source/avatar.jpg".to_string()
    } else if raw_avatar.starts_with('/') || raw_avatar.starts_with("http") {
        raw_avatar.to_string()
    } else {
        format!("/owner_source/{}", raw_avatar)
    };

    let limit = q.limit.unwrap_or(FEED_PAGE_SIZE).clamp(1, 100);
    let offset = q.offset.unwrap_or(0).max(0);
    let total = content_db::count_home_feed(&state.content_pool).await;
    let keys = content_db::list_home_feed_keys(&state.content_pool, limit, offset).await;
    let count = keys.len() as i64;
    let html = render_home_feed_cards(
        &state,
        &keys,
        owner_name,
        &avatar_src,
        owner_x_handle.as_deref(),
        current_user.as_ref(),
        is_owner,
    )
    .await;
    let next_offset = offset + count;
    Json(serde_json::json!({
        "html": html,
        "count": count,
        "offset": next_offset,
        "total": total,
        "has_more": next_offset < total,
    }))
}

/// 分页获取说说列表 API：`GET /api/moments?offset=20&limit=20&ym=YYYY-MM`
pub async fn api_moments_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<FeedPageQuery>,
) -> Json<serde_json::Value> {
    let zone = load_zone_setting().await;
    let owner_name = zone.display_owner_name();
    let is_owner = is_owner_logged_in(&state, &headers).await;
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    let current_user = db::get_user_by_cookie(&state.pool, cookie).await;
    let can_comment = current_user.is_some();
    let raw_avatar = zone.avatar.trim();
    let avatar_src = if raw_avatar.is_empty() {
        "/owner_source/avatar.jpg".to_string()
    } else if raw_avatar.starts_with('/') || raw_avatar.starts_with("http") {
        raw_avatar.to_string()
    } else {
        format!("/owner_source/{}", raw_avatar)
    };
    let card_style = zone.normalized_moment_card_style();
    let zone_x_handle = crate::config::x_username(&zone);

    let mut offset = q.offset.unwrap_or(0).max(0);
    let mut limit = q.limit.unwrap_or(FEED_PAGE_SIZE).clamp(1, 200);
    let mut jumped = false;
    if let Some(ym) = q.ym.as_deref() {
        if let Some(ym_end_ts) = utc8_ym_end_ts(ym) {
            let after_cnt = content_db::count_moments_after_ts(&state.content_pool, ym_end_ts - 1).await;
            if q.jump == Some(1) {
                offset = after_cnt.max(0);
                limit = q.limit.unwrap_or(FEED_PAGE_SIZE).clamp(1, 50);
                jumped = true;
            } else {
                let want = (after_cnt + FEED_PAGE_SIZE - offset).clamp(FEED_PAGE_SIZE, 5000);
                limit = limit.max(want);
            }
        }
    }

    let total = content_db::count_moments(&state.content_pool).await;
    let moments = content_db::list_moments_page(&state.content_pool, limit, offset).await;
    let views_map = content_db::list_moment_views_map(&state.content_pool).await;
    let mut html = String::new();
    for m in &moments {
        let comments = content_db::list_comments_with_activity(&state.content_pool, "moment", m.id).await;
        let liked = if let Some(u) = &current_user {
            content_db::has_user_liked(&state.content_pool, &u.id, "moment", m.id).await
        } else {
            false
        };
        let views = views_map.get(&m.id).copied().unwrap_or(0);
        html.push_str(&render_moment_card(
            m,
            &comments,
            can_comment,
            is_owner,
            owner_name,
            &avatar_src,
            current_user.as_ref(),
            liked,
            views,
            card_style,
            zone_x_handle.as_deref(),
        ));
    }
    let count = moments.len() as i64;
    let next_offset = offset + count;
    Json(serde_json::json!({
        "html": html,
        "count": count,
        "offset": next_offset,
        "start_offset": offset,
        "total": total,
        "has_more": next_offset < total,
        "jumped": jumped,
    }))
}

/// 1. 空间主页 `/`（首屏仅加载 20 条动态，支持“加载更多”按需加载）
pub async fn index_page(State(state): State<AppState>, headers: HeaderMap) -> Html<String> {
    let zone = load_zone_setting().await;
    let blog_title = zone.display_blog_name();
    let owner_name = zone.display_owner_name();
    let owner_x_handle = crate::config::x_username(&zone);
    let action_btn = user_action_btn(&state, &headers).await;
    let fab = owner_fab_html(&state, &headers, 0).await;
    let is_owner = is_owner_logged_in(&state, &headers).await;
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    let current_user = db::get_user_by_cookie(&state.pool, cookie).await;

    let entries = db::list_guestbook_entries(&state.pool).await;
    let total_feed = content_db::count_home_feed(&state.content_pool).await;
    let feed_keys = content_db::list_home_feed_keys(&state.content_pool, FEED_PAGE_SIZE, 0).await;
    let loaded_feed = feed_keys.len() as i64;
    let has_more_feed = loaded_feed < total_feed;

    let badge_html = if zone.badge.trim().is_empty() {
        String::new()
    } else {
        format!(r#"<span class="owner-badge">{}</span>"#, escape_html(zone.badge.trim()))
    };

    let socials_html: String = zone
        .socials
        .iter()
        .filter(|s| !s.url.trim().is_empty())
        .map(|s| {
            let auto_name = crate::config::resolve_social_name_from_url(&s.url);
            let icon_html = social_icon_svg_or_m3(&s.url);
            format!(
                r#"<a href="{}" target="_blank" rel="noopener" class="social-chip">{}{}</a>"#,
                escape_html(&s.url),
                icon_html,
                escape_html(&auto_name),
            )
        })
        .collect::<Vec<_>>()
        .join("");

    let socials_block = if socials_html.is_empty() {
        String::new()
    } else {
        format!(r#"<div class="socials-row">{}</div>"#, socials_html)
    };

    let raw_avatar = zone.avatar.trim();
    let avatar_src = if raw_avatar.is_empty() {
        "/owner_source/avatar.jpg".to_string()
    } else if raw_avatar.starts_with('/') || raw_avatar.starts_with("http") {
        raw_avatar.to_string()
    } else {
        format!("/owner_source/{}", raw_avatar)
    };

    let intro_block = if zone.intro_md.trim().is_empty() {
        String::new()
    } else {
        let intro_json =
            serde_json::to_string(zone.intro_md.trim()).unwrap_or_else(|_| "\"\"".to_string());
        format!(
            r#"
            <div style="margin-top:14px;padding-top:14px;border-top:1px solid var(--md-sys-color-outline-variant);">
              <script type="application/json" class="md-json-source">{intro_json}</script>
              <div class="md-rich-body md-rich-target"></div>
            </div>
            "#,
            intro_json = intro_json
        )
    };

    let feed_html = if feed_keys.is_empty() {
        r#"<section class="m3-card empty-meteor">这里还没有动态，去逛逛留言板吧～✨</section>"#.to_string()
    } else {
        render_home_feed_cards(
            &state,
            &feed_keys,
            owner_name,
            &avatar_src,
            owner_x_handle.as_deref(),
            current_user.as_ref(),
            is_owner,
        )
        .await
    };

    let load_more_html = if has_more_feed {
        let remaining = (total_feed - loaded_feed).max(0);
        format!(
            r#"<div id="home-load-more-wrap" style="display:flex;justify-content:center;margin:18px 0 10px;">
              <button type="button" id="home-load-more-btn" class="m3-btn m3-btn-tonal" style="border-radius:999px;padding:0 24px;height:40px;font-size:14px;" data-offset="{loaded_feed}" data-total="{total_feed}" onclick="loadMoreHomeFeed(this)">加载更多动态（剩余 {remaining} 条）</button>
            </div>"#,
            loaded_feed = loaded_feed,
            total_feed = total_feed,
            remaining = remaining,
        )
    } else {
        String::new()
    };

    let load_more_script = r#"
    <script>
      window.loadMoreHomeFeed = async (btn) => {
        if (!btn || btn.disabled) return;
        const offset = parseInt(btn.dataset.offset || '0', 10);
        const origText = btn.textContent;
        btn.disabled = true;
        btn.textContent = '加载中...';
        try {
          const res = await fetch('/api/home_feed?limit=20&offset=' + offset);
          if (!res.ok) throw new Error('请求失败');
          const data = await res.json();
          const container = document.getElementById('home-feed-container');
          if (container && data.html) {
            const tpl = document.createElement('div');
            tpl.innerHTML = data.html;
            const added = Array.from(tpl.children);
            added.forEach((el) => container.appendChild(el));
            if (window.initSanctuaryVideoPlayers) window.initSanctuaryVideoPlayers(container);
            if (window.initSanctuaryMediaPreviews) window.initSanctuaryMediaPreviews(container);
            if (window.renderAllMarkdownRich) window.renderAllMarkdownRich(container);
          }
          if (data.has_more) {
            const rem = Math.max(0, (data.total || 0) - (data.offset || 0));
            btn.dataset.offset = String(data.offset || (offset + (data.count || 0)));
            btn.dataset.total = String(data.total || 0);
            btn.textContent = '加载更多动态（剩余 ' + rem + ' 条）';
            btn.disabled = false;
          } else {
            const wrap = document.getElementById('home-load-more-wrap');
            if (wrap) wrap.remove();
          }
        } catch (e) {
          btn.textContent = origText;
          btn.disabled = false;
          alert('加载更多失败：' + (e && e.message ? e.message : String(e)));
        }
      };
    </script>
    "#;

    let modal_html = if is_owner {
        global_confirm_modal_html()
    } else {
        String::new()
    };

    let owner_script = if is_owner {
        home_activity_script()
    } else {
        ""
    };

    let body = format!(
        r#"
        <section class="m3-card">
          <div class="owner-profile">
            <img class="owner-avatar" src="{avatar_src}" onerror="this.style.display='none'" alt="">
            <div>
              <div class="owner-name">
                <span>{owner_name}</span>
                {badge_html}
              </div>
              <p class="owner-bio">{bio}</p>
            </div>
          </div>
          {socials_block}
          {intro_block}
        </section>

        {nav}

        <section class="m3-card" style="padding:16px 18px;">
          <div class="wall-header" style="margin-bottom:6px;">
            <span class="wall-title">最新留言</span>
            <a href="/guestbook" style="font-size:12px;color:var(--md-sys-color-primary);text-decoration:none;">点这儿留个言吧～</a>
          </div>
          {marquee}
        </section>

        <div id="home-feed-container">{feed_html}</div>
        {load_more_html}
        {load_more_script}
        {modal_html}
        {owner_script}
        {fab}
        "#,
        avatar_src = escape_html(&*avatar_src),
        owner_name = escape_html(owner_name),
        badge_html = badge_html,
        bio = escape_html(&zone.bio),
        socials_block = socials_block,
        intro_block = intro_block,
        nav = nav_grid_html("home"),
        marquee = render_marquee_wall(&entries, owner_name),
        feed_html = feed_html,
        load_more_html = load_more_html,
        load_more_script = load_more_script,
        modal_html = modal_html,
        owner_script = owner_script,
        fab = fab,
    );

    Html(m3_shell(blog_title, blog_title, &action_btn, &body))
}

/// 独立动态详情页 `/activity/:id`（每次访问 views + 1）
pub async fn activity_detail_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Html<String> {
    let zone = load_zone_setting().await;
    let blog_title = zone.display_blog_name();
    let action_btn = user_action_btn(&state, &headers).await;
    let is_owner = is_owner_logged_in(&state, &headers).await;
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    let current_user = db::get_user_by_cookie(&state.pool, cookie).await;
    let current_username = current_user.as_ref().map(|u| u.username.as_str());
    let current_user_id = current_user.as_ref().map(|u| u.id.as_str());
    let can_comment = current_user.is_some();

    let body = match content_db::get_activity_and_inc_view(&state.content_pool, id).await {
        Some(act) => {
            let liked = if let Some(u) = &current_user {
                content_db::has_user_liked(&state.content_pool, &u.id, &act.target_type, act.target_id).await
            } else {
                false
            };
            let card = render_activity_card(&act, can_comment, is_owner, current_username, current_user_id, liked);
            let del_modal = if is_owner { owner_delete_modal_html() } else { "" };
            format!(
                r#"
                <div class="subpage-header">
                  <a href="/" class="back-link">← 返回主页</a>
                  <span style="font-size:13px;color:var(--md-sys-color-on-surface-variant);">动态详情</span>
                </div>
                {card}
                {del_modal}
                "#
            )
        }
        None => r#"
            <div class="subpage-header">
              <a href="/" class="back-link">← 返回主页</a>
            </div>
            <section class="m3-card empty-meteor" style="padding:56px 20px;">
              该动态不存在或已被删除～✨
            </section>
            "#
            .to_string(),
    };

    Html(m3_shell(
        &format!("动态详情 - {}", blog_title),
        blog_title,
        &action_btn,
        &body,
    ))
}

/// 说说页 `/moments`
pub async fn moments_page(State(state): State<AppState>, headers: HeaderMap) -> Html<String> {
    let zone = load_zone_setting().await;
    let blog_title = zone.display_blog_name();
    let owner_name = zone.display_owner_name();
    let raw_avatar = zone.avatar.trim();
    let avatar_src = if raw_avatar.is_empty() {
        "/owner_source/avatar.jpg".to_string()
    } else if raw_avatar.starts_with('/') || raw_avatar.starts_with("http") {
        raw_avatar.to_string()
    } else {
        format!("/owner_source/{}", raw_avatar)
    };
    let action_btn = user_action_btn(&state, &headers).await;
    let fab = owner_fab_html(&state, &headers, 0).await;
    let is_owner = is_owner_logged_in(&state, &headers).await;
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    let current_user = db::get_user_by_cookie(&state.pool, cookie).await;
    let can_comment = current_user.is_some();

    let edit_svg = r#"<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" style="color:var(--md-sys-color-primary);flex-shrink:0;"><path d="M12 20h9"/><path d="M16.5 3.5a2.121 2.121 0 0 1 3 3L7 19l-4 1 1-4L16.5 3.5z"/></svg>"#;
    let image_svg = r#"<svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" style="flex-shrink:0;"><rect x="3" y="3" width="18" height="18" rx="3" ry="3"/><circle cx="8.5" cy="8.5" r="1.5"/><polyline points="21 15 16 10 5 21"/></svg>"#;

    let publisher_html = if is_owner {
        format!(
            r#"
            <section id="moment-publisher-card" class="m3-card" style="margin-bottom:16px;">
              <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:12px;">
                <div style="display:flex;align-items:center;gap:8px;">
                  {edit_svg}
                  <strong style="font-size:15px;">发布新说说</strong>
                </div>
                <a href="/edit/moments?manage=1" class="back-link">批量管理 →</a>
              </div>
              <textarea id="new-moment-text" rows="3" placeholder="记录此刻的想法..." style="width:100%;padding:12px 14px;border-radius:16px;border:1px solid var(--md-sys-color-outline-variant);background:var(--md-sys-color-surface-container-low);color:var(--md-sys-color-on-surface);font-size:14px;line-height:1.6;resize:vertical;outline:none;margin-bottom:12px;"></textarea>
              <div style="display:flex;justify-content:space-between;align-items:center;gap:12px;flex-wrap:wrap;">
                <div style="display:flex;align-items:center;gap:10px;">
                  <input type="file" id="new-moment-files" multiple accept="image/*,video/*,.heic,.heif,.avif,.jxl,.mkv" style="display:none;" onchange="updateMomentFileLabel(this)">
                  <button type="button" class="m3-btn m3-btn-tonal" style="height:36px;padding:0 16px;font-size:13px;display:inline-flex;align-items:center;gap:6px;border-radius:999px;" onclick="document.getElementById('new-moment-files').click()">
                    {image_svg}
                    <span>添加图片/视频</span>
                  </button>
                  <span id="moment-file-count" style="font-size:13px;color:var(--md-sys-color-on-surface-variant);">未选择文件</span>
                </div>
                <button type="button" class="m3-btn" style="height:36px;padding:0 20px;font-size:13px;border-radius:999px;" onclick="submitNewMoment(this)">发布说说</button>
              </div>
            </section>
            "#
        )
    } else {
        String::new()
    };

    let total_moments = content_db::count_moments(&state.content_pool).await;
    let all_ts = content_db::list_moment_timestamps(&state.content_pool).await;
    let moments = content_db::list_moments_page(&state.content_pool, FEED_PAGE_SIZE, 0).await;
    let loaded_moments = moments.len() as i64;
    let has_more_moments = loaded_moments < total_moments;
    let views_map = content_db::list_moment_views_map(&state.content_pool).await;
    let card_style = zone.normalized_moment_card_style();
    let zone_x_handle = crate::config::x_username(&zone);
    let mut cards_html = String::new();
    let mut ym_groups: Vec<(i64, Vec<u64>)> = Vec::new();

    for ts in &all_ts {
        let (ym_y, ym_m) = utc8_year_month(*ts);
        if let Some(last) = ym_groups.last_mut().filter(|(y, _)| *y == ym_y) {
            if !last.1.contains(&ym_m) {
                last.1.push(ym_m);
            }
        } else {
            ym_groups.push((ym_y, vec![ym_m]));
        }
    }

    for m in &moments {
        let comments = content_db::list_comments_with_activity(&state.content_pool, "moment", m.id).await;
        let liked = if let Some(u) = &current_user {
            content_db::has_user_liked(&state.content_pool, &u.id, "moment", m.id).await
        } else {
            false
        };
        let views = views_map.get(&m.id).copied().unwrap_or(0);
        cards_html.push_str(&render_moment_card(
            m,
            &comments,
            can_comment,
            is_owner,
            owner_name,
            &avatar_src,
            current_user.as_ref(),
            liked,
            views,
            card_style,
            zone_x_handle.as_deref(),
        ));
    }

    let load_more_moments_html = if has_more_moments {
        let remaining = (total_moments - loaded_moments).max(0);
        format!(
            r#"<div id="moments-load-more-wrap" style="display:flex;justify-content:center;margin:18px 0 10px;">
              <button type="button" id="moments-load-more-btn" class="m3-btn m3-btn-tonal" style="border-radius:999px;padding:0 24px;height:40px;font-size:14px;" data-offset="{loaded_moments}" data-total="{total_moments}" onclick="loadMoreMoments(this)">加载更多说说（剩余 {remaining} 条）</button>
            </div>"#,
            loaded_moments = loaded_moments,
            total_moments = total_moments,
            remaining = remaining,
        )
    } else {
        String::new()
    };

    let has_moments = !all_ts.is_empty();
    let mut timeline_html = String::new();
    for (y_idx, (year, months)) in ym_groups.iter().enumerate() {
        let year_active_cls = if y_idx == 0 { " active" } else { "" };
        timeline_html.push_str(&format!(
            r#"<div class="moments-tl-year{year_active_cls}" data-year="{year}">{year} 年</div>"#,
            year_active_cls = year_active_cls,
            year = year
        ));
        for (m_idx, month) in months.iter().enumerate() {
            let m_active_cls = if y_idx == 0 && m_idx == 0 { " active" } else { "" };
            timeline_html.push_str(&format!(
                r#"<button type="button" class="moments-tl-month{m_active_cls}" data-ym="{year:04}-{month:02}" data-year="{year}" onclick="scrollToMomentYm('{year:04}-{month:02}', this)"><span class="moments-tl-num">{month}</span><span class="moments-tl-unit">月</span></button>"#,
                m_active_cls = m_active_cls,
                year = year,
                month = month
            ));
        }
    }

    if cards_html.is_empty() {
        cards_html = r#"<section class="m3-card empty-meteor" style="padding:56px 20px;">还没有发布过说说～✨</section>"#.to_string();
    }

    let modal_html = if is_owner {
        global_confirm_modal_html()
    } else {
        String::new()
    };

    let owner_script = if is_owner {
        r#"
        <script>
        function updateMomentFileLabel(input) {
          const label = document.getElementById('moment-file-count');
          if (!input.files || input.files.length === 0) {
            label.textContent = '未选择文件';
          } else {
            label.textContent = `已选择 ${input.files.length} 个文件`;
          }
        }

        async function submitNewMoment(btn) {
          const textEl = document.getElementById('new-moment-text');
          const filesEl = document.getElementById('new-moment-files');
          const text = textEl.value.trim();
          const files = filesEl.files;
          if (!text && (!files || files.length === 0)) {
            alert('请输入说说内容或选择配图');
            return;
          }
          btn.disabled = true;
          try {
            let images = [];
            if (files && files.length > 0) {
              const fd = new FormData();
              for (const f of files) fd.append('files', f, f.name);
              const up = await fetch('/api/owner/upload_media', { method: 'POST', body: fd });
              if (!up.ok) throw new Error(await up.text());
              const data = await up.json();
              images = data.urls || [];
            }
            const res = await fetch('/api/owner/moment', {
              method: 'POST',
              headers: { 'Content-Type': 'application/json' },
              body: JSON.stringify({ text, images })
            });
            if (!res.ok) throw new Error(await res.text());
            const created = await res.json();
            const newId = created.id;
            const pubCard = document.getElementById('moment-publisher-card');
            const emptyEl = document.querySelector('.empty-meteor');
            if (emptyEl) emptyEl.remove();
            if (pubCard && newId) {
              const colsCls = images.length === 1 ? 'cols-1' : (images.length === 2 || images.length === 4 ? 'cols-2' : 'cols-3');
              const imgsHtml = images.length
                ? `<div class="qz-media-grid ${colsCls}">${images.map((u) => {
                    const lower = u.toLowerCase();
                    const isV = lower.endsWith('.mp4') || lower.endsWith('.webm') || lower.endsWith('.mov') || lower.endsWith('.m4v') || lower.endsWith('.mkv');
                    return isV
                      ? (() => { const isLocalV = u.startsWith('/zone_source/'); const pAttr = isLocalV ? ` poster="/api/video_poster?src=${encodeURIComponent(u)}"` : ''; const vSrc = isLocalV ? escHtml(u) : `${escHtml(u)}#t=0.1`; const pLoad = isLocalV ? 'none' : 'metadata'; return `<div class="qz-media-tile" data-lb-src="${escHtml(u)}" data-lb-video="1" onclick="openFeedLightbox(this)"><video src="${vSrc}"${pAttr} muted playsinline preload="${pLoad}" style="${images.length === 1 ? 'max-width:100%;max-height:480px;width:auto;height:auto;object-fit:contain;display:block;' : 'width:100%;height:100%;object-fit:cover;display:block;'}"></video><span class="m3-video-play-badge" aria-hidden="true"><svg width="20" height="20" viewBox="0 0 24 24" fill="currentColor"><polygon points="7 4 20 12 7 20 7 4"/></svg></span></div>`; })()
                      : `<img src="${escHtml(u)}" data-lb-src="${escHtml(u)}" data-lb-video="0" class="qz-media-item" loading="lazy" decoding="async" onclick="openFeedLightbox(this)" alt="说说配图">`;
                  }).join('')}</div>`
                : '';
              const card = document.createElement('article');
              const st = window.__MOMENT_CARD_STYLE__;
              card.className = 'qz-moment-card' + (st && st !== 'default' ? ' qz-style-' + st : '');
              card.id = 'moment-' + newId;
              card.innerHTML = `
                <div class="qz-header">
                  <div class="qz-user-left">
                    <div class="qz-avatar-wrap"><div class="qz-avatar-ring"><img src="/owner_source/avatar.jpg" onerror="this.style.display='none'" alt="头像"></div></div>
                    <div style="min-width:0;">
                      <div class="qz-name-row"><span class="qz-username">${escHtml(window.__CURRENT_USERNAME__ || '博主')}</span></div>
                      <div class="qz-meta-line"><span>刚刚</span></div>
                    </div>
                  </div>
                  <div class="qz-owner-actions">
                    <a href="/edit/moments?id=${newId}" class="like-pill-btn" style="text-decoration:none;height:28px;font-size:12px;">修改</a>
                    <button type="button" class="like-pill-btn" style="height:28px;font-size:12px;color:var(--md-sys-color-error);border-color:var(--md-sys-color-error);" onclick="deleteMomentCard(${newId})">删除</button>
                  </div>
                </div>
                <div class="qz-body-text">${escHtml(text)}</div>
                ${imgsHtml}
                <div class="qz-action-bar">
                  <span class="qz-views-text" id="qz-heat-${newId}" data-comments="0" data-likes="0" data-views="0">🔥 热度 0°C</span>
                  <div class="qz-action-icons">
                    <button type="button" class="qz-icon-btn" id="qz-like-btn-${newId}" title="点赞" onclick="toggleQzoneLike('moment', ${newId}, this)">
                      <svg width="21" height="21" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M14 9V5a3 3 0 0 0-3-3l-4 9v11h11.28a2 2 0 0 0 2-1.7l1.38-9a2 2 0 0 0-2-2.3zM7 22H4a2 2 0 0 1-2-2v-7a2 2 0 0 1 2-2h3"/></svg>
                    </button>
                    <button type="button" class="qz-icon-btn" title="评论" onclick="document.getElementById('qz-comment-input-${newId}')?.focus()">
                      <svg width="21" height="21" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M21 11.5a8.38 8.38 0 0 1-.9 3.8 8.5 8.5 0 0 1-7.6 4.7 8.38 8.38 0 0 1-3.8-.9L3 21l1.9-5.7a8.38 8.38 0 0 1-.9-3.8 8.5 8.5 0 0 1 4.7-7.6 8.38 8.38 0 0 1 3.8-.9h.5a8.48 8.48 0 0 1 8 8v.5z"/></svg>
                    </button>
                  </div>
                </div>
                <div class="qz-divider"></div>
                <div class="qz-likes-row" id="qz-likes-row-${newId}" style="display:none;"></div>
                <div class="qz-comments-list" id="qz-comments-list-${newId}" style="display:none;"></div>
                <div id="qz-reply-bar-${newId}" style="display:none;align-items:center;justify-content:space-between;margin:8px 0 4px;padding:4px 10px;border-radius:10px;background:var(--md-sys-color-surface-container);font-size:12px;color:var(--md-sys-color-on-surface-variant);">
                  <span>正在回复 <strong class="reply-target-name" style="color:var(--md-sys-color-primary);"></strong></span>
                  <button type="button" style="border:none;background:transparent;color:var(--md-sys-color-outline);font-size:12px;cursor:pointer;" onclick="clearCommentReply('moment', ${newId})">取消</button>
                </div>
                <div class="qz-comment-box">
                  <div class="qz-input-pill">
                    <input type="text" id="qz-comment-input-${newId}" placeholder="说点什么吧..." maxlength="500" autocomplete="off" onkeydown="if(event.key==='Enter'){event.preventDefault();submitQzoneComment('moment',${newId});}">
                    <button type="button" class="qz-send-btn" onclick="submitQzoneComment('moment', ${newId})">发送</button>
                  </div>
                </div>`;
              pubCard.insertAdjacentElement('afterend', card);
              if (window.initSanctuaryVideoPlayers) window.initSanctuaryVideoPlayers(card);
              if (window.initSanctuaryMediaPreviews) window.initSanctuaryMediaPreviews(card);
            }
            textEl.value = '';
            if (filesEl) filesEl.value = '';
            const countEl = document.getElementById('moment-file-count');
            if (countEl) countEl.textContent = '未选择文件';
            btn.disabled = false;
          } catch (e) {
            alert(e.message || '发布失败');
            btn.disabled = false;
          }
        }

        function deleteMomentCard(id) {
          openSanctuaryDeleteModal({
            title: '是否确认删除？',
            desc: '删除后该说说及其关联动态和评论将无法恢复。',
            showCheckbox: false,
            onConfirm: async () => {
              const res = await fetch('/api/owner/moment/' + id, { method: 'DELETE' });
              if (res.ok) {
                const el = document.getElementById('moment-' + id);
                if (el) el.remove();
              } else {
                alert(await res.text());
              }
            }
          });
        }
        </script>
        "#
    } else {
        ""
    };

    let viewer_json = serde_json::to_string(
        current_user.as_ref().map(|u| u.username.as_str()).unwrap_or(""),
    )
    .unwrap_or_default();
    let style_json = serde_json::to_string(card_style).unwrap_or_default();
    let moments_layout_html = if has_moments {
        format!(
            r#"
            <div class="moments-layout">
              <aside class="moments-timeline-aside" aria-label="说说时间轴">
                <nav class="moments-tl-nav" id="momentsTimelineNav">
                  {timeline_html}
                </nav>
              </aside>
              <div class="moments-cards-col">
                {publisher_html}
                <div id="moments-cards-list">{cards_html}</div>
                {load_more_moments_html}
              </div>
            </div>
            "#,
            timeline_html = timeline_html,
            publisher_html = publisher_html,
            cards_html = cards_html,
            load_more_moments_html = load_more_moments_html,
        )
    } else {
        format!(
            r#"
            <div class="moments-layout" style="grid-template-columns:1fr;">
              <div class="moments-cards-col">
                {publisher_html}
                {cards_html}
              </div>
            </div>
            "#,
            publisher_html = publisher_html,
            cards_html = cards_html,
        )
    };
    let body = format!(
        r#"
        <style>
          .moments-layout {{
            display: grid;
            grid-template-columns: 108px minmax(0, 1fr);
            gap: 22px;
            align-items: start;
            margin-top: 4px;
          }}
          @media (max-width: 720px) {{
            .moments-layout {{
              grid-template-columns: 1fr;
            }}
            .moments-timeline-aside {{
              display: none;
            }}
          }}
          .moments-timeline-aside {{
            position: sticky;
            top: 20px;
            max-height: calc(100vh - 40px);
            overflow-y: auto;
            overflow-x: hidden;
            overscroll-behavior: contain;
            scrollbar-width: none;
            -ms-overflow-style: none;
            padding: 6px 0 18px;
          }}
          .moments-timeline-aside::-webkit-scrollbar {{
            display: none;
          }}
          .moments-tl-nav {{
            display: flex;
            flex-direction: column;
            align-items: flex-start;
            gap: 4px;
            padding-left: 4px;
          }}
          .moments-tl-year {{
            font-size: 13.5px;
            font-weight: 700;
            color: var(--md-sys-color-on-surface-variant);
            margin-top: 10px;
            margin-bottom: 2px;
            padding: 2px 6px;
            transition: color 0.2s;
          }}
          .moments-tl-year:first-child {{
            margin-top: 0;
          }}
          .moments-tl-year.active {{
            color: var(--md-sys-color-primary);
          }}
          .moments-tl-month {{
            display: inline-flex;
            align-items: baseline;
            gap: 3px;
            padding: 4px 10px;
            border: none;
            border-radius: 10px;
            background: transparent;
            color: var(--md-sys-color-on-surface-variant);
            cursor: pointer;
            font-variant-numeric: tabular-nums;
            transition: color 0.2s, background 0.2s, transform 0.15s;
          }}
          .moments-tl-month:hover {{
            color: var(--md-sys-color-on-surface);
            background: var(--md-sys-color-surface-container-high);
          }}
          .moments-tl-month.active {{
            color: var(--md-sys-color-primary);
            background: hsla(var(--brand-hue), 55%, 52%, 0.14);
          }}
          .moments-tl-num {{
            font-size: 22px;
            font-weight: 500;
            line-height: 1.15;
          }}
          .moments-tl-unit {{
            font-size: 12px;
            font-weight: 500;
          }}
          .moments-cards-col {{
            min-width: 0;
          }}
        </style>
        <script>window.__CURRENT_USERNAME__={viewer_json};window.__IS_OWNER__={is_owner_js};window.__MOMENT_CARD_STYLE__={style_json};</script>
        {nav}
        <div class="subpage-header">
          <h2 style="font-size:18px;font-weight:700;">说说</h2>
          <a href="/" class="back-link">← 返回主页</a>
        </div>
        {moments_layout_html}
        {modal_html}
        {owner_script}
        <script>
        (() => {{
          const asideEl = document.querySelector('.moments-timeline-aside');
          let isHoveringTimeline = false;
          let lastActiveYm = null;
          let isLoadingMoments = false;

          if (asideEl) {{
            asideEl.addEventListener('pointerenter', () => {{ isHoveringTimeline = true; }});
            asideEl.addEventListener('pointerleave', () => {{ isHoveringTimeline = false; }});
          }}

          function syncTimelineScroll(activeEl, force) {{
            if (!asideEl || !activeEl) return;
            if (!force && isHoveringTimeline) return;
            const maxScroll = asideEl.scrollHeight - asideEl.clientHeight;
            if (maxScroll <= 0) return;
            const months = Array.from(asideEl.querySelectorAll('.moments-tl-month'));
            const idx = months.indexOf(activeEl);
            let targetTop;
            if (idx <= 0) {{
              targetTop = 0;
            }} else if (idx >= months.length - 1) {{
              targetTop = maxScroll;
            }} else {{
              const elTop = activeEl.offsetTop;
              const elHeight = activeEl.offsetHeight;
              targetTop = elTop - (asideEl.clientHeight - elHeight) / 2;
              targetTop = Math.max(0, Math.min(maxScroll, targetTop));
            }}
            if (Math.abs(asideEl.scrollTop - targetTop) > 2) {{
              asideEl.scrollTo({{ top: targetTop, behavior: 'smooth' }});
            }}
          }}

          let ymJumpAbortCtrl = null;

          function ensureMomentsLoadMoreWrap() {{
            let wrap = document.getElementById('moments-load-more-wrap');
            if (!wrap) {{
              const list = document.getElementById('moments-cards-list');
              if (!list || !list.parentElement) return null;
              wrap = document.createElement('div');
              wrap.id = 'moments-load-more-wrap';
              wrap.style.cssText = 'text-align:center;margin:20px 0 8px;';
              wrap.innerHTML = '<button type="button" id="moments-load-more-btn" class="m3-btn m3-btn-tonal" style="border-radius:999px;padding:0 24px;height:40px;font-size:14px;" data-offset="0" data-total="0" onclick="loadMoreMoments(this)">加载更多说说</button>';
              list.insertAdjacentElement('afterend', wrap);
            }}
            return wrap;
          }}

          function setYmJumpBanner(ym, loading) {{
            const list = document.getElementById('moments-cards-list');
            if (!list) return null;
            let banner = document.getElementById('moments-ym-jump-banner');
            if (!ym) {{
              if (banner) banner.remove();
              return null;
            }}
            if (!banner) {{
              banner = document.createElement('div');
              banner.id = 'moments-ym-jump-banner';
              banner.style.cssText = 'display:flex;align-items:center;justify-content:space-between;gap:10px;flex-wrap:wrap;padding:10px 16px;margin-bottom:14px;border-radius:14px;background:color-mix(in srgb,var(--md-sys-color-surface-container-high) 85%,transparent);border:1px solid var(--md-sys-color-outline-variant);font-size:13px;';
              list.insertAdjacentElement('beforebegin', banner);
            }}
            const label = ym.replace('-', '年') + '月';
            if (loading) {{
              banner.innerHTML = `<span>正在直达 <strong>${{label}}</strong> 的说说...</span>`;
            }} else {{
              banner.innerHTML = `<span>已直达 <strong>${{label}}</strong> 的说说</span><button type="button" class="m3-btn m3-btn-tonal" style="height:30px;padding:0 12px;font-size:12px;border-radius:999px;" onclick="resetMomentsToLatest()">返回最新说说 ↑</button>`;
            }}
            return banner;
          }}

          function appendMomentsHtml(html, replaceAll) {{
            const list = document.getElementById('moments-cards-list');
            if (!list) return;
            if (replaceAll) list.innerHTML = '';
            if (!html) return;
            const tpl = document.createElement('div');
            tpl.innerHTML = html;
            Array.from(tpl.children).forEach((el) => list.appendChild(el));
            if (window.initSanctuaryVideoPlayers) window.initSanctuaryVideoPlayers(list);
            if (window.initSanctuaryMediaPreviews) window.initSanctuaryMediaPreviews(list);
          }}

          function updateMomentsLoadMoreBtn(data) {{
            let wrap = document.getElementById('moments-load-more-wrap');
            if (data.has_more) {{
              wrap = ensureMomentsLoadMoreWrap();
              const btn = document.getElementById('moments-load-more-btn');
              if (btn) {{
                const rem = Math.max(0, (data.total || 0) - (data.offset || 0));
                btn.dataset.offset = String(data.offset || 0);
                btn.dataset.total = String(data.total || 0);
                btn.textContent = '加载更多说说（剩余 ' + rem + ' 条）';
                btn.disabled = false;
              }}
            }} else if (wrap) {{
              wrap.remove();
            }}
          }}

          window.resetMomentsToLatest = async () => {{
            if (ymJumpAbortCtrl) ymJumpAbortCtrl.abort();
            ymJumpAbortCtrl = new AbortController();
            if (typeof pjaxSetBar === 'function') pjaxSetBar(35, true);
            try {{
              const res = await fetch('/api/moments?limit=20&offset=0', {{ signal: ymJumpAbortCtrl.signal }});
              if (!res.ok) throw new Error('请求失败');
              const data = await res.json();
              setYmJumpBanner(null, false);
              appendMomentsHtml(data.html, true);
              updateMomentsLoadMoreBtn(data);
              const firstCard = document.querySelector('.qz-moment-card[data-ym]');
              if (firstCard) setActiveYm(firstCard.dataset.ym, true);
              window.scrollTo({{ top: 0, behavior: 'smooth' }});
            }} catch (e) {{
              if (e && e.name === 'AbortError') return;
              alert('返回最新说说失败：' + (e && e.message ? e.message : String(e)));
            }} finally {{
              if (typeof pjaxSetBar === 'function') pjaxSetBar(100, false);
            }}
          }};

          window.loadMoreMoments = async (btn, ymTarget) => {{
            if (isLoadingMoments) return null;
            const el = btn || document.getElementById('moments-load-more-btn');
            if (!el) return null;
            const offset = parseInt(el.dataset.offset || '0', 10);
            const origText = el.textContent;
            isLoadingMoments = true;
            el.disabled = true;
            el.textContent = ymTarget ? '正在定位月份...' : '加载中...';
            try {{
              let url = '/api/moments?limit=20&offset=' + offset;
              if (ymTarget) url += '&ym=' + encodeURIComponent(ymTarget);
              const res = await fetch(url);
              if (!res.ok) throw new Error('请求失败');
              const data = await res.json();
              appendMomentsHtml(data.html, false);
              updateMomentsLoadMoreBtn(data);
              return data;
            }} catch (e) {{
              if (el) {{
                el.textContent = origText;
                el.disabled = false;
              }}
              alert('加载更多说说失败：' + (e && e.message ? e.message : String(e)));
              return null;
            }} finally {{
              isLoadingMoments = false;
            }}
          }};

          window.scrollToMomentYm = async (ym, btn) => {{
            if (btn) setActiveYm(ym, true);
            let target = document.querySelector(`.qz-moment-card[data-ym="${{ym}}"]`);
            if (target) {{
              target.scrollIntoView({{ behavior: 'smooth', block: 'start' }});
              return;
            }}
            if (ymJumpAbortCtrl) ymJumpAbortCtrl.abort();
            ymJumpAbortCtrl = new AbortController();
            const signal = ymJumpAbortCtrl.signal;
            const banner = setYmJumpBanner(ym, true);
            if (typeof pjaxSetBar === 'function') pjaxSetBar(35, true);
            if (banner) banner.scrollIntoView({{ behavior: 'smooth', block: 'nearest' }});
            try {{
              const url = '/api/moments?jump=1&limit=20&ym=' + encodeURIComponent(ym);
              const res = await fetch(url, {{ signal }});
              if (!res.ok) throw new Error('请求失败');
              const data = await res.json();
              if (signal.aborted) return;
              appendMomentsHtml(data.html, true);
              updateMomentsLoadMoreBtn(data);
              if ((data.start_offset || 0) === 0) {{
                setYmJumpBanner(null, false);
              }} else {{
                setYmJumpBanner(ym, false);
              }}
              target = document.querySelector(`.qz-moment-card[data-ym="${{ym}}"]`) || document.querySelector('.qz-moment-card[data-ym]');
              const anchor = document.getElementById('moments-ym-jump-banner') || target;
              if (anchor) anchor.scrollIntoView({{ behavior: 'smooth', block: 'start' }});
            }} catch (e) {{
              if (e && e.name === 'AbortError') return;
              setYmJumpBanner(null, false);
              alert('跳转月份失败：' + (e && e.message ? e.message : String(e)));
            }} finally {{
              if (typeof pjaxSetBar === 'function') pjaxSetBar(100, false);
            }}
          }};

          function setActiveYm(ym, forceScroll) {{
            if (!ym) return;
            const changed = ym !== lastActiveYm;
            lastActiveYm = ym;
            let activeYear = null;
            let activeBtn = null;
            document.querySelectorAll('.moments-tl-month').forEach((el) => {{
              const hit = el.dataset.ym === ym;
              el.classList.toggle('active', hit);
              if (hit) {{
                activeYear = el.dataset.year;
                activeBtn = el;
              }}
            }});
            if (activeYear) {{
              document.querySelectorAll('.moments-tl-year').forEach((el) => {{
                el.classList.toggle('active', el.dataset.year === activeYear);
              }});
            }}
            if (activeBtn && (changed || forceScroll)) {{
              syncTimelineScroll(activeBtn, !!forceScroll);
            }}
          }}

          let ticking = false;
          window.addEventListener('scroll', () => {{
            if (ticking) return;
            ticking = true;
            requestAnimationFrame(() => {{
              ticking = false;
              const cards = document.querySelectorAll('.qz-moment-card[data-ym]');
              let bestYm = null;
              let bestDist = Infinity;
              cards.forEach((c) => {{
                const rect = c.getBoundingClientRect();
                const dist = Math.abs(rect.top - 90);
                if (rect.bottom > 40 && dist < bestDist) {{
                  bestDist = dist;
                  bestYm = c.dataset.ym;
                }}
              }});
              if (bestYm) setActiveYm(bestYm, false);
            }});
          }}, {{ passive: true }});
        }})();
        </script>
        {fab}
        "#,
        viewer_json = viewer_json,
        is_owner_js = if is_owner { "true" } else { "false" },
        style_json = style_json,
        nav = nav_grid_html("moments"),
        moments_layout_html = moments_layout_html,
        modal_html = modal_html,
        owner_script = owner_script,
        fab = fab,
    );

    Html(m3_shell(
        &format!("说说 - {}", blog_title),
        blog_title,
        &action_btn,
        &body,
    ))
}


struct DiaryFrontMatter {
    title: String,
    summary: String, // 优先读取 description，兼容 summary
    tags: Vec<String>,
    body: String,    // 剥离 YAML Front Matter 后的正文
}

fn parse_diary_front_matter(markdown: &str, fallback_id: i64) -> DiaryFrontMatter {
    let normalized = markdown.replace("\r\n", "\n");
    let trimmed = normalized.trim_start();

    let mut title = String::new();
    let mut summary = String::new();
    let mut tags: Vec<String> = Vec::new();
    let mut body = normalized.clone();

    if let Some(rest) = trimmed.strip_prefix("---\n") {
        if let Some(end_idx) = rest.find("\n---") {
            let yaml_block = &rest[..end_idx];
            let after_yaml = &rest[end_idx + 4..];
            body = after_yaml.strip_prefix('\n').unwrap_or(after_yaml).to_string();

            let mut in_tags_list = false;
            for raw_line in yaml_block.lines() {
                let line = raw_line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }

                // 支持 YAML 多行数组写法:
                // tags:
                //   - markdown
                //   - 工具
                if in_tags_list {
                    if let Some(item) = line.strip_prefix("- ") {
                        let clean = item.trim().trim_matches('"').trim_matches('\'').to_string();
                        if !clean.is_empty() {
                            tags.push(clean);
                        }
                        continue;
                    } else {
                        in_tags_list = false;
                    }
                }

                if let Some((k, v)) = line.split_once(':') {
                    let key = k.trim();
                    let val = v.trim();
                    match key {
                        "title" => {
                            title = val.trim_matches('"').trim_matches('\'').to_string();
                        }
                        "description" | "summary" => {
                            if summary.is_empty() || key == "description" {
                                summary = val.trim_matches('"').trim_matches('\'').to_string();
                            }
                        }
                        "tags" => {
                            if val.is_empty() {
                                in_tags_list = true;
                            } else {
                                let inner = val.trim_start_matches('[').trim_end_matches(']');
                                tags = inner
                                    .split(|c| c == ',' || c == '，')
                                    .map(|s| s.trim().trim_matches('"').trim_matches('\'').to_string())
                                    .filter(|s| !s.is_empty())
                                    .collect();
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    // 兜底：若 YAML 未写 title，则取正文第一行非空文本
    if title.is_empty() {
        title = body
            .lines()
            .map(|l| l.trim())
            .find(|l| !l.is_empty() && !l.starts_with('<'))
            .map(|l| l.trim_start_matches('#').trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("日志 #{}", fallback_id));
    }

    DiaryFrontMatter {
        title,
        summary,
        tags,
        body,
    }
}

/// 返回 (年, 月, 日)（UTC+8）
fn utc8_ymd(ts: i64) -> (i64, u64, u64) {
    let s = ts.max(0) + 8 * 3600;
    let days = s.div_euclid(86400);
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d)
}

fn format_cn_full_date(ts: i64) -> String {
    let (y, m, d) = utc8_ymd(ts);
    format!("{}年{}月{}日", y, m, d)
}

fn format_cn_short_ym(ts: i64) -> String {
    let (y, m, d) = utc8_ymd(ts);
    format!("{:02}.{:02}.{:02}", y.rem_euclid(100), m, d)
}

/// 3. 日志列表页 `/logs`（左侧 TIMELINE 滚动高亮侧边栏 + 右侧时间线卡片）
/// 3. 日志列表页 `/logs`（左侧 TIMELINE 滚动高亮侧边栏 + 右侧时间线卡片）
pub async fn logs_page(State(state): State<AppState>, headers: HeaderMap) -> Html<String> {
    let zone = load_zone_setting().await;
    let blog_title = zone.display_blog_name();
    let owner_name = zone.display_owner_name();
    let action_btn = user_action_btn(&state, &headers).await;
    let fab = owner_fab_html(&state, &headers, 0).await;
    let is_owner = is_owner_logged_in(&state, &headers).await;

    let diaries = content_db::list_all_diaries(&state.content_pool).await;

    let mut timeline_items_html = String::new();
    let mut cards_html = String::new();

    for (idx, d) in diaries.iter().enumerate() {
        let meta = parse_diary_front_matter(&d.markdown, d.id);
        let short_ym = format_cn_short_ym(d.created_at);
        let _created_str = format_cn_full_date(d.created_at);
        let _updated_str = if d.updated_at > d.created_at + 60 {
            format!(
                r#"<span class="log-meta-updated">↻ 更新于 {}</span>"#,
                format_cn_full_date(d.updated_at)
            )
        } else {
            String::new()
        };

        let active_cls = if idx == 0 { " active" } else { "" };
        timeline_items_html.push_str(&format!(
            r##"
            <a href="#log-card-{id}" class="tl-nav-item{active_cls}" data-target="log-card-{id}">
              <div class="tl-nav-ym">{short_ym}</div>
              <div class="tl-nav-title-clip">
                <span class="tl-nav-title-track">{title}</span>
              </div>
            </a>
            "##,
            id = d.id,
            active_cls = active_cls,
            short_ym = escape_html(&short_ym),
            title = escape_html(&meta.title),
        ));

        let _tags_html: String = meta
            .tags
            .iter()
            .map(|t| format!(r#"<span class="log-tag-pill">{}</span>"#, escape_html(t)))
            .collect::<Vec<_>>()
            .join("");

        let _summary_block = if meta.summary.is_empty() {
            String::new()
        } else {
            format!(
                r#"<p class="log-card-summary">{}</p>"#,
                escape_html(&meta.summary)
            )
        };

        cards_html.push_str(&render_diary_preview_card(d, owner_name, true,is_owner));
    }

    let logs_layout_html = if diaries.is_empty() {
        cards_html = r#"<section class="m3-card empty-meteor" style="padding:56px 20px;">主人还没有写下长文日志～📖</section>"#.to_string();
        format!(
            r#"<div class="logs-layout" style="grid-template-columns:1fr;"><div class="logs-cards-col">{cards_html}</div></div>"#,
            cards_html = cards_html
        )
    } else {
        format!(
            r#"<div class="logs-layout">
          <aside class="logs-timeline-aside">
            <nav class="tl-nav-list" id="logsTimelineNav">
              <div class="tl-active-pill" id="tlActivePill"></div>
              {timeline_items_html}
            </nav>
          </aside>
          <div class="logs-cards-col">
            {cards_html}
          </div>
        </div>"#,
            timeline_items_html = timeline_items_html,
            cards_html = cards_html
        )
    };

    let body = format!(
        r#"
        <style>
          .logs-layout {{
            display: grid;
            grid-template-columns: 196px minmax(0, 1fr);
            gap: 26px;
            align-items: start;
            margin-top: 8px;
          }}
          @media (max-width: 720px) {{
            .logs-layout {{
              grid-template-columns: 1fr;
            }}
            .logs-timeline-aside {{
              display: none;
            }}
          }}
          .logs-timeline-aside {{
            position: sticky;
            top: 24px;
            padding-top: 2px;
          }}
          .tl-nav-list {{
            position: relative;
            display: flex;
            flex-direction: column;
            gap: 4px;
            padding-left: 18px;
          }}
          /* 左侧连续暗色基准线 */
          .tl-progress-track {{
            position: absolute;
            left: 2px;
            top: 4px;
            bottom: 4px;
            width: 3px;
            border-radius: 999px;
            background: var(--md-sys-color-outline-variant);
            opacity: 0.4;
            overflow: hidden;
            pointer-events: none;
          }}
          .tl-progress-bar {{
            width: 100%;
            height: 54px;
            border-radius: 999px;
            background: var(--md-sys-color-primary);
            box-shadow: 0 0 8px hsla(var(--brand-hue), 65%, 65%, 0.55);
            transition: height 0.32s cubic-bezier(0.22, 1, 0.36, 1);
          }}

          /* 平滑上下滑动的高亮胶囊 + 左侧指示条 */
          .tl-active-pill {{
            position: absolute;
            left: 14px;
            right: 0;
            top: 0;
            height: 54px;
            border-radius: 12px;
            background: hsla(var(--brand-hue), 38%, 55%, 0.14);
            pointer-events: none;
            z-index: 0;
            transition: transform 0.32s cubic-bezier(0.22, 1, 0.36, 1), height 0.25s ease;
          }}
          .tl-active-pill::before {{
            content: "";
            position: absolute;
            left: -8px;
            top: 10px;
            bottom: 10px;
            width: 3px;
            border-radius: 999px;
            background: var(--md-sys-color-primary);
          }}
          .tl-nav-item {{
            position: relative;
            z-index: 1;
            display: block;
            padding: 9px 12px;
            border: none;
            border-left: none !important;
            border-radius: 12px;
            text-decoration: none;
            overflow: hidden;
          }}
          .tl-nav-ym {{
            font-size: 13px;
            font-weight: 700;
            color: var(--md-sys-color-outline);
            transition: color 0.25s ease;
          }}
          .tl-nav-item.active .tl-nav-ym {{
            color: var(--md-sys-color-primary);
          }}
          /* 标题跑马灯裁剪窗口与边缘渐隐遮罩 */
          .tl-nav-title-clip {{
            position: relative;
            width: 100%;
            overflow: hidden;
            margin-top: 3px;
            -webkit-mask-image: linear-gradient(to right, #000 84%, transparent 100%);
            mask-image: linear-gradient(to right, #000 84%, transparent 100%);
          }}
          .tl-nav-title-track {{
            display: inline-block;
            white-space: nowrap;
            font-size: 12px;
            color: var(--md-sys-color-outline);
            will-change: transform;
            transition: color 0.25s ease;
          }}
          .tl-nav-item.active .tl-nav-title-track {{
            color: var(--md-sys-color-on-surface);
            font-weight: 500;
            animation: none !important;
            transform: translateX(0) !important;
          }}
          @keyframes tlMarqueeScroll {{
            0%, 15% {{ transform: translateX(0); }}
            85%, 100% {{ transform: translateX(var(--marquee-dist, 0px)); }}
          }}
          .tl-aside-header {{
            font-size: 11.5px;
            font-weight: 700;
            letter-spacing: 1.4px;
            color: var(--md-sys-color-outline);
            margin-bottom: 14px;
            padding-left: 14px;
          }}
          .tl-nav-item:hover {{
            border-left-color: var(--md-sys-color-outline);
          }}
          .tl-nav-item.active {{
            border-left: 2.5px solid var(--md-sys-color-primary);
          }}
          .tl-nav-title {{
            font-size: 12px;
            color: var(--md-sys-color-outline);
            margin-top: 2px;
            white-space: nowrap;
            overflow: hidden;
            text-overflow: ellipsis;
            transition: color 0.2s;
          }}
          .tl-nav-item.active .tl-nav-title {{
            color: var(--md-sys-color-on-surface-variant);
          }}
          .logs-cards-col {{
            display: flex;
            flex-direction: column;
            gap: 18px;
          }}
          .log-timeline-card {{
            background: var(--md-sys-color-surface-container-low);
            border: 1px solid var(--md-sys-color-outline-variant);
            border-radius: 20px;
            padding: 22px 24px;
            transition: border-color 0.2s ease, transform 0.2s ease, box-shadow 0.2s ease;
          }}
          .log-timeline-card:hover {{
            border-color: var(--md-sys-color-outline);
            box-shadow: 0 8px 24px rgba(0, 0, 0, 0.16);
          }}
          .log-card-top {{
            display: flex;
            align-items: center;
            justify-content: space-between;
            gap: 12px;
            font-size: 12.5px;
            color: var(--md-sys-color-on-surface-variant);
            margin-bottom: 12px;
          }}
          .log-card-dates {{
            display: flex;
            align-items: center;
            flex-wrap: wrap;
            gap: 12px;
          }}
          .log-card-author {{
            display: inline-flex;
            align-items: center;
            gap: 6px;
            font-weight: 500;
            flex-shrink: 0;
          }}
          .log-card-author img {{
            width: 20px;
            height: 20px;
            border-radius: 50%;
            object-fit: cover;
          }}
          .log-card-title-link {{
            display: block;
            text-decoration: none;
            color: inherit;
            border-radius: 10px;
            padding: 4px 8px;
            margin: -4px -8px 10px;
          }}
          .log-card-title {{
            font-size: 20px;
            font-weight: 800;
            line-height: 1.38;
            color: var(--md-sys-color-on-surface);
            margin: 0;
            transition: color 0.15s;
          }}
          .log-card-title-link:hover .log-card-title {{
            color: var(--md-sys-color-primary);
          }}
          .log-card-summary {{
            font-size: 14px;
            line-height: 1.7;
            color: var(--md-sys-color-on-surface-variant);
            margin: 0 0 18px;
          }}
          .log-card-footer {{
            display: flex;
            align-items: center;
            justify-content: space-between;
            gap: 12px;
            flex-wrap: wrap;
          }}
          .log-read-more {{
            font-size: 13.5px;
            font-weight: 600;
            color: var(--md-sys-color-on-surface-variant);
            text-decoration: none;
            transition: color 0.15s;
          }}
          .log-read-more:hover {{
            color: var(--md-sys-color-primary);
          }}
          .log-tags-wrap {{
            display: flex;
            align-items: center;
            flex-wrap: wrap;
            gap: 6px;
          }}
          .log-tag-pill {{
            display: inline-flex;
            align-items: center;
            height: 24px;
            padding: 0 10px;
            border-radius: 7px;
            background: var(--md-sys-color-secondary-container);
            color: var(--md-sys-color-on-secondary-container);
            font-size: 12px;
            font-weight: 600;
          }}
        </style>

        {nav}
        <div class="subpage-header">
          <h2 style="font-size:15px;font-weight:700;letter-spacing:1.4px;color:var(--md-sys-color-outline);">TIMELINE</h2>
          <a href="/" class="back-link">← 返回主页</a>
        </div>

        {logs_layout_html}

        <script>
        (() => {{
        window.deleteDiaryCard = async (id, btn) => {{
  const ok = await window.openM3ConfirmModal({{
    title: '删除日志',
    desc: '确定删除这篇日志吗？删除后无法恢复。',
    confirmText: '确认删除'
  }});
  if (!ok) return;
  btn.disabled = true;
  try {{
    const res = await fetch('/api/owner/diary/' + id, {{ method: 'DELETE' }});
    if (res.ok) {{
      const card = document.getElementById('log-card-' + id);
      if (card) card.remove();
      const navItem = document.querySelector(`.tl-nav-item[data-target="log-card-${{id}}"]`);
      if (navItem) navItem.remove();
    }} else {{
      alert(await res.text());
    }}
  }} finally {{
    btn.disabled = false;
  }}
}};
          const pillEl = document.getElementById('tlActivePill');
          const progressBarEl = document.getElementById('tlProgressBar');
          const navItems = Array.from(document.querySelectorAll('#logsTimelineNav .tl-nav-item'));
          const cards = Array.from(document.querySelectorAll('.log-timeline-card'));
          if (!navItems.length || !cards.length) return;

          let isHoveringCard = false;

          function setupMarquees() {{
            navItems.forEach((item) => {{
              const clip = item.querySelector('.tl-nav-title-clip');
              const track = item.querySelector('.tl-nav-title-track');
              if (!clip || !track) return;
              const overflow = track.scrollWidth - clip.clientWidth;
              if (overflow > 4) {{
                const dist = -(overflow + 12);
                const duration = Math.max(5, Math.abs(dist) / 14);
                track.style.setProperty('--marquee-dist', dist + 'px');
                track.style.animation = `tlMarqueeScroll ${{duration.toFixed(1)}}s linear infinite alternate`;
              }} else {{
                track.style.animation = 'none';
                clip.style.webkitMaskImage = 'none';
                clip.style.maskImage = 'none';
              }}
            }});
          }}

          function setActive(id) {{
            let activeEl = null;
            navItems.forEach((el) => {{
              const isAct = el.dataset.target === id;
              el.classList.toggle('active', isAct);
              if (isAct) activeEl = el;
            }});
            if (activeEl) {{
              if (pillEl) {{
                pillEl.style.transform = `translateY(${{activeEl.offsetTop}}px)`;
                pillEl.style.height = activeEl.offsetHeight + 'px';
              }}
              if (progressBarEl) {{
                const reachBottom = Math.max(0, activeEl.offsetTop + activeEl.offsetHeight - 4);
                progressBarEl.style.height = reachBottom + 'px';
              }}
            }}
          }}

          function updateByScroll() {{
            if (isHoveringCard) return;

            const scrollTop = window.scrollY || document.documentElement.scrollTop;
            const maxScroll = document.documentElement.scrollHeight - window.innerHeight;

            // 1. 处于页面顶部（或内容不足一屏且未滚动到底）时，默认亮起最上方第一条
            if (scrollTop <= 24) {{
              setActive(cards[0].id);
              return;
            }}

            // 2. 向下滑到最底部时，亮起最下方最后一条
            if (maxScroll > 24 && scrollTop >= maxScroll - 24) {{
              setActive(cards[cards.length - 1].id);
              return;
            }}

            // 3. 中间区域滚动时，按视口上方 120px 基准线匹配当前阅读卡片
            let activeId = cards[0].id;
            for (const card of cards) {{
              const rect = card.getBoundingClientRect();
              if (rect.top <= 120) {{
                activeId = card.id;
              }} else {{
                break;
              }}
            }}
            setActive(activeId);
          }}

          // 鼠标移入右侧某条日志卡片时，左侧胶囊平滑滑到对应条目
          cards.forEach((card) => {{
            card.addEventListener('mouseenter', () => {{
              isHoveringCard = true;
              setActive(card.id);
            }});
            card.addEventListener('mouseleave', () => {{
              isHoveringCard = false;
              updateByScroll();
            }});
          }});

          // 点击左侧时间轴平滑跳转
          navItems.forEach((item) => {{
            item.addEventListener('click', (e) => {{
              e.preventDefault();
              const target = document.getElementById(item.dataset.target);
              if (target) {{
                target.scrollIntoView({{ behavior: 'smooth', block: 'start' }});
                setActive(target.id);
              }}
            }});
          }});

          setupMarquees();
          window.addEventListener('resize', setupMarquees);
          window.addEventListener('scroll', updateByScroll, {{ passive: true }});
          window.__pjaxCleanup = () => {{
            window.removeEventListener('resize', setupMarquees);
            window.removeEventListener('scroll', updateByScroll);
          }};
          updateByScroll();
        }})();
        </script>
        {fab}
        "#,
        nav = nav_grid_html("logs"),
        logs_layout_html = logs_layout_html,
        fab = fab,
    );

    Html(m3_shell(
        &format!("日志 - {}", blog_title),
        blog_title,
        &action_btn,
        &body,
    ))
}

fn build_log_toc_aside(markdown_body: &str) -> String {
    let mut items_html = String::new();
    let mut in_fence = false;
    let mut idx = 0usize;

    for raw_line in markdown_body.lines() {
        let t = raw_line.trim();
        if t.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }

        let (level, title) = if let Some(rest) = t.strip_prefix("### ") {
            (3, rest.trim())
        } else if let Some(rest) = t.strip_prefix("## ") {
            (2, rest.trim())
        } else if let Some(rest) = t.strip_prefix("# ") {
            (1, rest.trim())
        } else {
            continue;
        };

        if title.is_empty() {
            continue;
        }

        let active_cls = if idx == 0 { " active" } else { "" };
        items_html.push_str(&format!(
            r##"
            <a href="#sec-h-{idx}" class="tl-nav-item toc-lv-{level}{active_cls}" data-target="sec-h-{idx}">
              <div class="tl-nav-title-clip">
                <span class="tl-nav-title-track">{title}</span>
              </div>
            </a>
            "##,
            idx = idx,
            level = level,
            active_cls = active_cls,
            title = escape_html(title),
        ));
        idx += 1;
    }

    if items_html.is_empty() {
        return String::new();
    }

    format!(
        r#"
        <aside class="logs-timeline-aside">
          <div style="font-size:11.5px;font-weight:700;letter-spacing:1.4px;color:var(--md-sys-color-outline);margin-bottom:10px;padding-left:14px;">CONTENTS</div>
          <nav class="tl-nav-list" id="logTocNav">
            <div class="tl-progress-track">
              <div class="tl-progress-bar" id="tocProgressBar"></div>
            </div>
            <div class="tl-active-pill" id="tocActivePill"></div>
            {items_html}
          </nav>
        </aside>
        "#
    )
}

/// 日志详情页 `/log/:id`（左侧 CONTENTS 章节滚动高亮 + 自动统计字数/阅读时间 + 底部评论区）
/// 4. 日志阅读全文页 `/log/{id}`
pub async fn log_detail_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::extract::Path(id): axum::extract::Path<i64>,
) -> Html<String> {
    let zone = load_zone_setting().await;
    let blog_title = zone.display_blog_name();
    let owner_name = zone.display_owner_name();
    let action_btn = user_action_btn(&state, &headers).await;
    let is_owner = is_owner_logged_in(&state, &headers).await;
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    let current_user = db::get_user_by_cookie(&state.pool, cookie).await;
    let current_username = current_user.as_ref().map(|u| u.username.as_str());
    let current_user_id = current_user.as_ref().map(|u| u.id.as_str());
    let can_comment = current_user.is_some();

    let Some(diary) = content_db::get_diary_by_id(&state.content_pool, id).await else {
        let not_found = format!(
            r#"
            {nav}
            <section class="m3-card empty-meteor">
              未找到该篇日志～
              <div style="margin-top:14px;"><a href="/logs" class="back-link">← 返回日志列表</a></div>
            </section>
            "#,
            nav = nav_grid_html("logs")
        );
        return Html(m3_shell(
            &format!("未找到日志 - {}", blog_title),
            blog_title,
            &action_btn,
            &not_found,
        ));
    };

    let meta = parse_diary_front_matter(&diary.markdown, diary.id);
    let _created_str = format_cn_full_date(diary.created_at);
    let _updated_str = if diary.updated_at > diary.created_at + 60 {
        format!(
            r#"<span>↻ 更新于 {}</span>"#,
            format_cn_full_date(diary.updated_at)
        )
    } else {
        String::new()
    };

    let toc_aside_html = build_log_toc_aside(&meta.body);
    let grid_cols_css = if toc_aside_html.is_empty() {
        "1fr"
    } else {
        "210px minmax(0, 1fr)"
    };

    let tags_html: String = meta
        .tags
        .iter()
        .map(|t| format!(r#"<span class="log-tag-pill">{}</span>"#, escape_html(t)))
        .collect::<Vec<_>>()
        .join("");

    let meta_row_html =
        render_diary_meta_items(Some(owner_name), diary.created_at, diary.updated_at, &meta.body, &diary.source);

    let edit_btn_html = if is_owner {
        format!(
            r#"<a href="/edit/diaries?id={}" class="back-link">✎ 编辑文章</a>"#,
            diary.id
        )
    } else {
        String::new()
    };

    let raw_body_json = serde_json::to_string(&meta.body).unwrap_or_else(|_| "\"\"".to_string());
    let liked = if let Some(u) = &current_user {
        content_db::has_user_liked(&state.content_pool, &u.id, "diary", diary.id).await
    } else {
        false
    };
    let comments = content_db::list_comments_with_activity(&state.content_pool, "diary", diary.id).await;
    let diary_like_btn = render_like_pill_btn("diary", diary.id, diary.likes, liked);
    let comments_section_html =
        render_comments_section("diary", diary.id, &comments, can_comment, current_username, current_user_id, is_owner);

    let body = format!(
        r#"
        <style>
          .container {{
            width: min(92vw, 1440px);
          }}
          .log-detail-layout {{
            display: grid;
            grid-template-columns: {grid_cols_css};
            gap: 26px;
            align-items: start;
          }}
          @media (max-width: 900px) {{
            .container {{
              width: 94vw;
            }}
            .log-detail-layout {{
              grid-template-columns: 1fr;
            }}
            .logs-timeline-aside {{
              display: none;
            }}
          }}

          /* 复用 logs_page 同款侧边栏样式 */
          .logs-timeline-aside {{
            position: sticky;
            top: 24px;
            padding-top: 2px;
            max-height: calc(100vh - 48px); overflow-y: auto; scrollbar-width: none;
          }}
          .tl-nav-list {{
            position: relative;
            display: flex;
            flex-direction: column;
            gap: 4px;
            padding-left: 14px;
          }}
          /* 左侧暗色轨道底线 */
          .tl-progress-track {{
            position: absolute;
            left: 2px;
            top: 4px;
            bottom: 4px;
            width: 3px;
            border-radius: 999px;
            background: var(--md-sys-color-outline-variant);
            opacity: 0.4;
            overflow: hidden;
            pointer-events: none;
          }}
          /* 随滚动向下延伸的高亮指示条 */
          .tl-progress-bar {{
            width: 100%;
            height: 32px;
            border-radius: 999px;
            background: var(--md-sys-color-primary);
            box-shadow: 0 0 8px hsla(var(--brand-hue), 65%, 65%, 0.5);
            transition: height 0.32s cubic-bezier(0.22, 1, 0.36, 1);
          }}
          /* 滑动圆角胶囊：用 top/left/width/height 完整包裹当前条目 */
          .tl-active-pill {{
            position: absolute;
            left: 14px;
            right: 0;
            top: 0;
            height: 34px;
            border-radius: 10px;
            background: hsla(var(--brand-hue), 38%, 55%, 0.16);
            pointer-events: none;
            z-index: 0;
            transition: transform 0.32s cubic-bezier(0.22, 1, 0.36, 1), height 0.25s ease;
          }}
          .tl-nav-item {{
            position: relative;
            z-index: 1;
            display: flex;
            align-items: center;
            min-height: 34px;
            padding: 7px 12px;
            border: none;
            border-radius: 10px;
            text-decoration: none;
            overflow: hidden;
          }}
          /* 通过小缩进与字体粗细/大小区分标题层级 */
          .tl-nav-item.toc-lv-1 {{
            padding-left: 12px;
          }}
          .tl-nav-item.toc-lv-1 .tl-nav-title-track {{
            font-size: 13px;
            font-weight: 700;
            color: var(--md-sys-color-on-surface-variant);
          }}
          .tl-nav-item.toc-lv-2 {{
            padding-left: 22px;
          }}
          .tl-nav-item.toc-lv-2 .tl-nav-title-track {{
            font-size: 12.5px;
            font-weight: 500;
            color: var(--md-sys-color-outline);
          }}
          .tl-nav-item.toc-lv-3 {{
            padding-left: 32px;
          }}
          .tl-nav-item.toc-lv-3 .tl-nav-title-track {{
            font-size: 12px;
            font-weight: 400;
            color: var(--md-sys-color-outline);
            opacity: 0.88;
          }}
          .tl-nav-title-clip {{
            position: relative;
            width: 100%;
            overflow: hidden;
            -webkit-mask-image: linear-gradient(to right, #000 84%, transparent 100%);
            mask-image: linear-gradient(to right, #000 84%, transparent 100%);
          }}
          .tl-nav-title-track {{
            display: inline-block;
            white-space: nowrap;
            will-change: transform;
            transition: color 0.25s ease;
          }}
          .tl-nav-item.active .tl-nav-title-track {{
            color: var(--md-sys-color-primary);
            font-weight: 600;
            opacity: 1;
            animation: none !important;
            transform: translateX(0) !important;
          }}
          @keyframes tlMarqueeScroll {{
            0%, 15% {{ transform: translateX(0); }}
            85%, 100% {{ transform: translateX(var(--marquee-dist, 0px)); }}
          }}
        </style>

        {nav}
        <div class="subpage-header">
          <a href="/logs" class="back-link">← 返回日志列表</a>
          <div style="display:flex;align-items:center;gap:8px;">
            {edit_btn_html}
          </div>
        </div>

        <div class="log-detail-layout">
          {toc_aside_html}

          <article class="m3-card" style="padding:28px 32px;">
            <header style="margin-bottom:20px;padding-bottom:16px;border-bottom:1px solid var(--md-sys-color-outline-variant);">
              <h1 style="font-size:26px;font-weight:800;line-height:1.35;margin-bottom:12px;">{title}</h1>
              <div style="display:flex;align-items:center;justify-content:space-between;flex-wrap:wrap;gap:10px;font-size:13px;color:var(--md-sys-color-on-surface-variant);">
                {meta_row_html}
                <div class="log-tags-wrap">{tags_html}</div>
              </div>
            </header>

            <script type="application/json" class="md-json-source">{raw_body_json}</script>
            <div id="logArticleBody" class="md-rich-body md-rich-target"></div>
          </article>
        </div>

        <section class="m3-card" style="margin-top:20px;padding:18px 22px;">
          <div style="display:flex;align-items:center;justify-content:space-between;margin-bottom:8px;">
            <span style="font-size:14px;font-weight:700;">评论与互动 ({comment_count})</span>
            {diary_like_btn}
          </div>
          {comments_section_html}
        </section>

        <script>
        (() => {{
          const articleEl = document.getElementById('logArticleBody');
          const pillEl = document.getElementById('tocActivePill');
          const progressBarEl = document.getElementById('tocProgressBar');
          const navItems = Array.from(document.querySelectorAll('#logTocNav .tl-nav-item'));
          if (!articleEl || !navItems.length) return;

          // 给正文渲染出的 h1/h2/h3 绑定与目录对应的 id
          const headings = Array.from(articleEl.querySelectorAll('h1, h2, h3'));
          headings.forEach((h, i) => {{
            h.id = 'sec-h-' + i;
            h.style.scrollMarginTop = '24px';
          }});

          function setupMarquees() {{
            navItems.forEach((item) => {{
              const clip = item.querySelector('.tl-nav-title-clip');
              const track = item.querySelector('.tl-nav-title-track');
              if (!clip || !track) return;
              const overflow = track.scrollWidth - clip.clientWidth;
              if (overflow > 4) {{
                const dist = -(overflow + 12);
                const duration = Math.max(5, Math.abs(dist) / 14);
                track.style.setProperty('--marquee-dist', dist + 'px');
                track.style.animation = `tlMarqueeScroll ${{duration.toFixed(1)}}s linear infinite alternate`;
              }} else {{
                track.style.animation = 'none';
                clip.style.webkitMaskImage = 'none';
                clip.style.maskImage = 'none';
              }}
            }});
          }}

          function setActive(id) {{
            let activeEl = null;
            navItems.forEach((el) => {{
              const isAct = el.dataset.target === id;
              el.classList.toggle('active', isAct);
              if (isAct) activeEl = el;
            }});
            if (activeEl) {{
              if (pillEl) {{
                pillEl.style.transform = `translateY(${{activeEl.offsetTop}}px)`;
                pillEl.style.height = activeEl.offsetHeight + 'px';
              }}
              if (progressBarEl) {{
                const reachBottom = Math.max(0, activeEl.offsetTop + activeEl.offsetHeight - 4);
                progressBarEl.style.height = reachBottom + 'px';
              }}
              // 如果目录过长超过视口高度，让当前高亮项自动保持在侧边栏视野内
              const rect = activeEl.getBoundingClientRect();
              if (rect.top < 24 || rect.bottom > window.innerHeight - 24) {{
                activeEl.scrollIntoView({{ block: 'nearest', behavior: 'smooth' }});
              }}
            }}
          }}

          function updateByScroll() {{
            if (!headings.length || !navItems.length) return;
            const scrollTop = window.scrollY || document.documentElement.scrollTop;
            const docHeight = Math.max(
              document.body.scrollHeight,
              document.documentElement.scrollHeight
            );

            // 1. 处于页面最顶部时，默认亮起最上方第一条
            if (scrollTop <= 24) {{
              setActive(navItems[0].dataset.target);
              return;
            }}

            // 2. 向下滑到最底部（留 60px 容差兼容高分屏缩放亚像素）时，亮起最下方最后一条
            if (docHeight > window.innerHeight + 24 && scrollTop + window.innerHeight >= docHeight - 60) {{
              setActive(navItems[navItems.length - 1].dataset.target);
              return;
            }}

            // 3. 一般情况下：以屏幕正中部（50% 视口高度）为阅读焦点线，匹配当前正在阅读的章节
            const midLine = window.innerHeight * 0.5;
            let activeId = headings[0].id;
            for (const h of headings) {{
              if (h.getBoundingClientRect().top <= midLine) {{
                activeId = h.id;
              }} else {{
                break;
              }}
            }}
            setActive(activeId);
          }}

          navItems.forEach((item) => {{
            item.addEventListener('click', (e) => {{
              e.preventDefault();
              const target = document.getElementById(item.dataset.target);
              if (target) {{
                target.scrollIntoView({{ behavior: 'smooth', block: 'start' }});
                setActive(target.id);
              }}
            }});
          }});

          setupMarquees();
          window.addEventListener('resize', setupMarquees);
          window.addEventListener('scroll', updateByScroll, {{ passive: true }});
          window.__pjaxCleanup = () => {{
            window.removeEventListener('resize', setupMarquees);
            window.removeEventListener('scroll', updateByScroll);
          }};
          updateByScroll();
        }})();
        </script>
        "#,
        grid_cols_css = grid_cols_css,
        nav = nav_grid_html("logs"),
        edit_btn_html = edit_btn_html,
        toc_aside_html = toc_aside_html,
        title = escape_html(&meta.title),
        meta_row_html = meta_row_html,
        tags_html = tags_html,
        raw_body_json = raw_body_json,
        comment_count = comments.len(),
        diary_like_btn = diary_like_btn,
        comments_section_html = comments_section_html,
    );

    Html(m3_shell(
        &format!("{} - {}", meta.title, blog_title),
        blog_title,
        &action_btn,
        &body,
    ))
}


/// 5. 留言页 `/guestbook`
/// 5. 留言页 `/guestbook`
pub async fn guestbook_page(State(state): State<AppState>, headers: HeaderMap) -> Html<String> {
    let zone = load_zone_setting().await;
    let blog_title = zone.display_blog_name();
    let owner_name = zone.display_owner_name();
    let action_btn = user_action_btn(&state, &headers).await;
    let fab = owner_fab_html(&state, &headers, 64).await;

    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    let current_user = db::get_user_by_cookie(&state.pool, cookie).await;
    let entries = db::list_guestbook_entries(&state.pool).await;
    let count_label = if entries.len() > 99 {
        "99+ 留言".to_string()
    } else {
        format!("{} 留言", entries.len())
    };

    let list_html = if entries.is_empty() {
        r#"<section class="m3-card empty-meteor" style="padding:56px 16px;">这里只有流星划过～✨</section>"#.to_string()
    } else {
        entries
            .iter()
            .map(|e| {
                let initial = e.username.chars().next().unwrap_or('U');
                let avatar = if e.avatar_url.is_empty() {
                    format!(
                        r#"<span class="avatar-sm" style="width:36px;height:36px;font-size:14px;">{}</span>"#,
                        initial
                    )
                } else {
                    format!(
                        r#"<img class="avatar-sm" style="width:36px;height:36px;" src="{}" alt="">"#,
                        e.avatar_url
                    )
                };
                format!(
                    r#"<section class="m3-card" style="padding:16px 18px;">
                         <div style="display:flex;align-items:center;gap:10px;margin-bottom:10px;">
                           {avatar}
                           <div style="font-size:14px;font-weight:600;">{user}</div>
                         </div>
                         <div style="font-size:14px;line-height:1.6;white-space:pre-wrap;word-break:break-word;">{content}</div>
                       </section>"#,
                    avatar = avatar,
                    user = escape_html(&e.username),
                    content = escape_html(&e.content),
                )
            })
            .collect()
    };

    let bottom_bar_html = match current_user {
        Some(_) => format!(
            r#"
            <div id="gbBottomBar" class="bottom-composer-bar">
              <div class="bottom-composer-inner">
                <div id="emojiPickerPopover" style="display:none;position:absolute;left:0;bottom:54px;width:296px;padding:12px;border-radius:20px;background:var(--md-sys-color-surface);border:1px solid var(--md-sys-color-outline-variant);box-shadow:0 8px 24px rgba(0,0,0,0.14);z-index:60;">
                  <div style="font-size:12px;font-weight:600;color:var(--md-sys-color-on-surface-variant);margin-bottom:8px;">选择表情</div>
                  <div id="emojiGrid" style="display:grid;grid-template-columns:repeat(7,1fr);gap:4px;"></div>
                </div>

                <form id="guestbookForm" method="post" action="/guestbook" style="width:100%;display:flex;align-items:flex-end;gap:8px;">
                  <div style="flex:1;min-width:0;min-height:44px;border-radius:22px;background:var(--md-sys-color-surface-container);border:1px solid var(--md-sys-color-outline-variant);padding:9px 14px;display:flex;align-items:flex-end;gap:10px;">
                    <button type="button" id="emojiToggleBtn" title="选择表情" style="border:none;background:transparent;color:var(--md-sys-color-on-surface-variant);display:flex;align-items:center;cursor:pointer;padding:2px;margin-bottom:1px;flex-shrink:0;">
                      <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><path d="M8 14s1.5 2 4 2 4-2 4-2"/><line x1="9" x2="9.01" y1="9" y2="9"/><line x1="15" x2="15.01" y1="9" y2="9"/></svg>
                    </button>
                    <textarea id="gbInput" name="content" rows="1" maxlength="300" placeholder="留个言吧，写给 {owner_name}~" required style="flex:1;border:none;background:transparent;color:var(--md-sys-color-on-surface);font-size:14px;line-height:20px;outline:none;min-width:0;resize:none;overflow-y:auto;max-height:120px;font-family:inherit;padding:1px 0;"></textarea>
                  </div>
                  <button type="submit" class="m3-btn" style="height:44px;padding:0 20px;font-size:14px;flex-shrink:0;">发送</button>
                </form>
              </div>
            </div>

            <script>
            (() => {{
              const btn = document.getElementById('emojiToggleBtn');
              const popover = document.getElementById('emojiPickerPopover');
              const grid = document.getElementById('emojiGrid');
              const input = document.getElementById('gbInput');
              if (typeof window.__bindKeyboardLift === 'function') window.__bindKeyboardLift('gbBottomBar', 'gbInput');
              if (typeof window.__bindAutoGrowTextarea === 'function') window.__bindAutoGrowTextarea('gbInput', 'guestbookForm');
              if (!btn || !popover || !grid || !input) return;

              const emojis = [
                '✨','😊','😄','🥳','🥰','😎','🤗',
                '👍','❤️','🎉','🌟','🍀','🌸','🐱',
                '🐶','🦊','☕','🍰','🥤','🎵','📷',
                '💻','🚀','💡','🔥','🌈','🌙','👋'
              ];

              emojis.forEach((em) => {{
                const item = document.createElement('button');
                item.type = 'button';
                item.textContent = em;
                item.style.cssText = 'height:34px;border:none;border-radius:10px;background:transparent;font-size:18px;cursor:pointer;display:flex;align-items:center;justify-content:center;';
                item.onmouseenter = () => {{ item.style.background = 'var(--md-sys-color-secondary-container)'; }};
                item.onmouseleave = () => {{ item.style.background = 'transparent'; }};
                item.onclick = () => {{
                  const start = input.selectionStart ?? input.value.length;
                  const end = input.selectionEnd ?? input.value.length;
                  input.value = input.value.slice(0, start) + em + input.value.slice(end);
                  input.focus();
                  input.setSelectionRange(start + em.length, start + em.length);
                  input.dispatchEvent(new Event('input'));
                }};
                grid.appendChild(item);
              }});

              btn.addEventListener('click', (e) => {{
                e.stopPropagation();
                popover.style.display = popover.style.display === 'none' ? 'block' : 'none';
              }});

              document.addEventListener('click', (e) => {{
                if (!popover.contains(e.target) && !btn.contains(e.target)) {{
                  popover.style.display = 'none';
                }}
              }});

              const gbForm = document.getElementById('guestbookForm');
              if (gbForm) {{
                gbForm.addEventListener('submit', async (e) => {{
                  e.preventDefault();
                  const content = input.value.trim();
                  if (!content) return;
                  const submitBtn = gbForm.querySelector('button[type="submit"]');
                  if (submitBtn) submitBtn.disabled = true;
                  try {{
                    const res = await fetch('/guestbook', {{
                      method: 'POST',
                      headers: {{
                        'Accept': 'application/json',
                        'Content-Type': 'application/x-www-form-urlencoded'
                      }},
                      body: new URLSearchParams({{ content }})
                    }});
                    if (!res.ok) {{
                      let errMsg = '';
                      try {{
                        const rawErr = await res.text();
                        try {{
                          const parsed = JSON.parse(rawErr);
                          if (parsed && parsed.muted_until) {{
                            window.__USER_MUTED_UNTIL__ = Number(parsed.muted_until) || 0;
                            if (typeof window.__syncMuteState === 'function') window.__syncMuteState();
                          }}
                          errMsg = (parsed && parsed.error) || rawErr;
                        }} catch (_) {{
                          errMsg = rawErr;
                        }}
                      }} catch (_) {{}}
                      alert(errMsg || '发送失败');
                      return;
                    }}
                    const data = await res.json();
                    const entry = data.entry || {{}};
                    const listEl = document.getElementById('guestbookList');
                    if (listEl) {{
                      const emptyEl = listEl.querySelector('.empty-meteor');
                      if (emptyEl) emptyEl.remove();
                      const card = document.createElement('section');
                      card.className = 'm3-card';
                      card.style.padding = '16px 18px';
                      const head = document.createElement('div');
                      head.style.cssText = 'display:flex;align-items:center;gap:10px;margin-bottom:10px;';
                      const uname = entry.username || '我';
                      if (entry.avatar_url) {{
                        const img = document.createElement('img');
                        img.className = 'avatar-sm';
                        img.style.cssText = 'width:36px;height:36px;';
                        img.src = entry.avatar_url;
                        img.alt = '';
                        head.appendChild(img);
                      }} else {{
                        const sp = document.createElement('span');
                        sp.className = 'avatar-sm';
                        sp.style.cssText = 'width:36px;height:36px;font-size:14px;';
                        sp.textContent = uname.slice(0, 1);
                        head.appendChild(sp);
                      }}
                      const nameDiv = document.createElement('div');
                      nameDiv.style.cssText = 'font-size:14px;font-weight:600;';
                      nameDiv.textContent = uname;
                      head.appendChild(nameDiv);
                      const bodyDiv = document.createElement('div');
                      bodyDiv.style.cssText = 'font-size:14px;line-height:1.6;white-space:pre-wrap;word-break:break-word;';
                      bodyDiv.textContent = entry.content || content;
                      card.appendChild(head);
                      card.appendChild(bodyDiv);
                      listEl.prepend(card);
                    }}
                    const cntEl = document.getElementById('gbCountLabel');
                    if (cntEl) {{
                      const m = cntEl.textContent.match(/\d+/);
                      if (m) {{
                        const next = parseInt(m[0], 10) + 1;
                        cntEl.textContent = next > 99 ? '99+ 留言' : `${{next}} 留言`;
                      }}
                    }}
                    input.value = '';
                    input.style.height = 'auto';
                  }} finally {{
                    if (submitBtn) submitBtn.disabled = false;
                  }}
                }});
              }}
            }})();
            </script>
            "#,
            owner_name = escape_html(owner_name)
        ),
        None => format!(
            r#"
            <div style="position:fixed;left:0;right:0;bottom:0;z-index:50;background:var(--md-sys-color-background);border-top:1px solid var(--md-sys-color-outline-variant);padding:10px 16px calc(10px + env(safe-area-inset-bottom));display:flex;justify-content:center;">
              <div style="width:100%;max-width:min(68vw, 1328px);display:flex;align-items:center;gap:10px;">
                <a href="/login" style="flex:1;height:44px;border-radius:999px;background:var(--md-sys-color-surface-container);border:1px solid var(--md-sys-color-outline-variant);padding:0 16px;display:flex;align-items:center;gap:10px;text-decoration:none;color:var(--md-sys-color-outline);font-size:14px;">
                  <span>登录后即可留个言给 {owner_name}~</span>
                </a>
                <a href="/login" class="m3-btn" style="height:44px;padding:0 22px;font-size:14px;flex-shrink:0;">登录</a>
              </div>
            </div>
            "#,
            owner_name = escape_html(owner_name)
        ),
    };

    let body = format!(
        r#"<div style="padding-bottom:68px;">
             <div style="display:flex;align-items:center;justify-content:space-between;padding:4px 4px 14px;">
               <a href="/" class="back-link">← 返回</a>
               <h2 style="font-size:18px;font-weight:700;">留言板</h2>
               <span id="gbCountLabel" style="font-size:13px;color:var(--md-sys-color-on-surface-variant);min-width:64px;text-align:right;">{count_label}</span>
             </div>
             <section class="m3-card" style="padding:16px 18px;">
               <div class="wall-header" style="margin-bottom:6px;">
                 <span class="wall-title">横向滚动留言墙</span>
                 <span style="font-size:12px;color:var(--md-sys-color-outline);">··· →</span>
               </div>
               {marquee}
             </section>
             <div id="guestbookList">{list_html}</div>
           </div>
           {bottom_bar_html}
           {fab}"#,
        count_label = count_label,
        marquee = render_marquee_wall(&entries, owner_name),
        list_html = list_html,
        bottom_bar_html = bottom_bar_html,
        fab = fab,
    );

    Html(m3_shell(
        &format!("留言板 - {}", blog_title),
        blog_title,
        &action_btn,
        &body,
    ))
}

fn avatar_section_html(current_avatar: &str, hidden_by_default: bool) -> String {
    let display_style = if hidden_by_default { "display:none;" } else { "" };
    let preview_inner = if current_avatar.is_empty() {
        r#"<div style="width:48px;height:48px;border-radius:50%;background:var(--md-sys-color-secondary-container);color:var(--md-sys-color-on-secondary-container);display:flex;align-items:center;justify-content:center;flex-shrink:0;">
             <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
               <path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="17 8 12 3 7 8"/><line x1="12" y1="3" x2="12" y2="15"/>
             </svg>
           </div>"#
            .to_string()
    } else {
        format!(
            r#"<img src="{}" style="width:48px;height:48px;border-radius:50%;object-fit:cover;border:1px solid var(--md-sys-color-outline-variant);flex-shrink:0;">"#,
            current_avatar
        )
    };

    format!(
        r#"
        <div id="avatarFieldBlock" class="m3-field" style="{display_style}">
          <label>头像（可选）</label>
          <input id="avatarFileInput" type="file" accept="image/*" hidden>
          <div id="uploadTriggerCard" style="display:flex;align-items:center;justify-content:space-between;gap:12px;padding:12px 16px;border-radius:16px;background:var(--md-sys-color-surface-container);border:1px dashed var(--md-sys-color-outline);cursor:pointer;">
            <div style="display:flex;align-items:center;gap:12px;min-width:0;">
              {preview_inner}
              <div style="min-width:0;">
                <div id="uploadFileName" style="font-size:14px;font-weight:500;color:var(--md-sys-color-on-surface);white-space:nowrap;overflow:hidden;text-overflow:ellipsis;">
                  选择头像图片
                </div>
                <div style="font-size:12px;color:var(--md-sys-color-on-surface-variant);margin-top:2px;">
                  支持 1:1 裁切，自动压缩至 300×300
                </div>
              </div>
            </div>
            <span class="m3-btn m3-btn-tonal" style="height:34px;padding:0 14px;font-size:13px;flex-shrink:0;">浏览</span>
          </div>
          <div id="cropperPanel" class="cropper-panel">
            <div id="cropStage" class="crop-stage">
              <canvas id="cropCanvas" width="220" height="220"></canvas>
              <div class="crop-guide"></div>
            </div>
            <div class="zoom-row">
              <span>缩放</span>
              <input id="zoomSlider" type="range" min="1" max="3" step="0.02" value="1">
            </div>
            <span style="font-size:12px;color:var(--md-sys-color-on-surface-variant);">拖动画面调整 1:1 取景范围（虚线圆为展示区）</span>
          </div>
        </div>
        "#
    )
}

/// 6. 登录 / 注册 / 个人资料页（含博主专属 zone_setting.toml 编辑器）`/login`
pub async fn login_page(State(state): State<AppState>, headers: HeaderMap) -> Html<String> {
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    let current_user = db::get_user_by_cookie(&state.pool, cookie).await;
    let zone = load_zone_setting().await;
    let blog_title = zone.display_blog_name();

    let card_body = match current_user {
        Some(user) => {
            let owner_zone_editor_html = if crate::config::is_owner_username(&user.username) {
                let socials_text: String = zone
                    .socials
                    .iter()
                    .map(|s| s.url.trim())
                    .filter(|u| !u.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");

                format!(
                    r#"
                    <div style="margin-top:24px;padding-top:20px;border-top:2px dashed var(--md-sys-color-outline-variant);">
                      <h3 style="font-size:18px;font-weight:700;margin-bottom:4px;">空间配置（zone_setting.toml）</h3>
                      <p style="font-size:12px;color:var(--md-sys-color-on-surface-variant);margin-bottom:16px;">
                        仅博主账号可见，保存后直接写回 owner_source/zone_setting.toml。
                      </p>
                      <div class="m3-field">
                        <label>博客标题 (blog_name)</label>
                        <input id="zsBlogName" class="m3-input" style="padding-right:16px;" type="text" value="{blog_name}">
                      </div>
                      <div class="m3-field">
                        <label>主人昵称 (nickname)</label>
                        <input id="zsNickname" class="m3-input" style="padding-right:16px;" type="text" value="{nickname}">
                      </div>
                      <div class="m3-field">
                        <label>个性徽章 (badge，留空不显示)</label>
                        <input id="zsBadge" class="m3-input" style="padding-right:16px;" type="text" value="{badge}">
                      </div>
                      <div class="m3-field">
                        <label>说说卡片样式 (moment_card_style)</label>
                        <select id="zsMomentCardStyle" class="m3-input" style="padding-right:16px;">
                          <option value="default" {sel_default}>默认简约</option>
                          <option value="stars" {sel_stars}>星辰</option>
                          <option value="ocean" {sel_ocean}>海洋</option>
                          <option value="sunshine" {sel_sunshine}>阳光</option>
                          <option value="snow" {sel_snow}>飘雪</option>
                          <option value="rain" {sel_rain}>垂雨</option>
                          <option value="sakura" {sel_sakura}>樱落</option>
                          <option value="meadow" {sel_meadow}>草甸</option>
                        </select>
                      </div>
                      <div class="m3-field">
                        <label>个人简介 (bio)</label>
                        <textarea id="zsBio" rows="3" style="width:100%;padding:12px;border-radius:12px;border:1px solid var(--md-sys-color-outline);background:var(--md-sys-color-surface);color:var(--md-sys-color-on-surface);font-size:14px;">{bio}</textarea>
                      </div>
                      <div class="m3-field">
                        <label>主页详细自我介绍（支持 Markdown、表格、徽章与代码块）</label>
                        <textarea id="zsIntroMd" rows="2" placeholder="支持完整 Markdown 语法，留空则主页不显示此区块..." style="width:100%;padding:12px;border-radius:12px;border:1px solid var(--md-sys-color-outline);background:var(--md-sys-color-surface);color:var(--md-sys-color-on-surface);font-size:13px;font-family:ui-monospace,SFMono-Regular,Menlo,monospace;line-height:1.6;">{intro_md}</textarea>
                        <div style="margin-top:8px;padding:14px 16px;border-radius:16px;background:var(--md-sys-color-surface-container);border:1px solid var(--md-sys-color-outline-variant);">
                          <div style="font-size:11px;font-weight:600;color:var(--md-sys-color-primary);margin-bottom:6px;">实时效果预览</div>
                          <div id="zsIntroPreview" class="md-rich-body"></div>
                        </div>
                      </div>
                      <div class="m3-field">
                        <label>社交链接（每行一条网址，系统将自动解析平台名称与图标）</label>
                        <textarea id="zsSocials" rows="4" placeholder="每行输入一个完整链接，例如某个开源主页或社交账号地址" style="width:100%;padding:12px;border-radius:12px;border:1px solid var(--md-sys-color-outline);background:var(--md-sys-color-surface);color:var(--md-sys-color-on-surface);font-size:13px;font-family:monospace;">{socials_text}</textarea>
                      </div>

                      <button type="button" id="saveZoneSettingBtn" class="m3-btn" style="width:100%;justify-content:center;">保存空间配置</button>
                    </div>

                    <script>
                    (() => {{
                      const btn = document.getElementById('saveZoneSettingBtn');
                      const introTa = document.getElementById('zsIntroMd');
                      const introPreview = document.getElementById('zsIntroPreview');
                      function syncIntroPreview() {{
                        if (!introTa || !introPreview) return;
                        const val = introTa.value;
                        if (!val.trim()) {{
                          introPreview.innerHTML = '<span style="font-size:12px;color:var(--md-sys-color-outline);">留空时主页不显示此区块</span>';
                        }} else {{
                          introPreview.innerHTML = renderMarkdownFull(val);
                        }}
                      }}
                      if (introTa) {{
                        syncIntroPreview();
                        introTa.addEventListener('input', syncIntroPreview);
                      }}
                      if (!btn) return;
                      btn.onclick = async () => {{
                        btn.disabled = true;
                        try {{
                          const socialsRaw = document.getElementById('zsSocials').value.split('\n');
                          const socials = socialsRaw
                            .map(line => line.trim())
                            .filter(Boolean)
                            .map(line => {{
                              const idx = line.indexOf('|');
                              const url = idx === -1 ? line : line.slice(idx + 1).trim();
                              return {{ name: '', url }};
                            }});

                          const res = await fetch('/api/owner/zone_setting', {{
                            method: 'POST',
                            headers: {{ 'Content-Type': 'application/json' }},
                            body: JSON.stringify({{
                              blog_name: document.getElementById('zsBlogName').value,
                              nickname: document.getElementById('zsNickname').value,
                              badge: document.getElementById('zsBadge').value,
                              moment_card_style: document.getElementById('zsMomentCardStyle')?.value || 'default',
                              bio: document.getElementById('zsBio').value,
                              intro_md: document.getElementById('zsIntroMd').value,
                              socials,
                              avatar_base64: null
                            }})
                          }});
                          if (res.ok) {{
                            const bName = document.getElementById('zsBlogName').value.trim();
                            const titleEl = document.querySelector('.blog-title');
                            if (titleEl && bName) titleEl.textContent = bName;
                            const oldText = btn.textContent;
                            btn.textContent = '已保存 ✓';
                            setTimeout(() => {{ btn.textContent = oldText; }}, 2000);
                          }} else {{
                            alert(await res.text());
                          }}
                        }} finally {{
                          btn.disabled = false;
                        }}
                      }};
                    }})();
                    </script>
                    "#,
                    blog_name = escape_html(&zone.blog_name),
                    nickname = escape_html(&zone.nickname),
                    badge = escape_html(&zone.badge),
                    sel_default = if zone.normalized_moment_card_style() == "default" { "selected" } else { "" },
                    sel_stars = if zone.normalized_moment_card_style() == "stars" { "selected" } else { "" },
                    sel_ocean = if zone.normalized_moment_card_style() == "ocean" { "selected" } else { "" },
                    sel_sunshine = if zone.normalized_moment_card_style() == "sunshine" { "selected" } else { "" },
                    sel_snow = if zone.normalized_moment_card_style() == "snow" { "selected" } else { "" },
                    sel_rain = if zone.normalized_moment_card_style() == "rain" { "selected" } else { "" },
                    sel_sakura = if zone.normalized_moment_card_style() == "sakura" { "selected" } else { "" },
                    sel_meadow = if zone.normalized_moment_card_style() == "meadow" { "selected" } else { "" },
                    bio = escape_html(&zone.bio),
                    socials_text = escape_html(&socials_text),
                    intro_md = escape_html(&zone.intro_md)
                )
            } else {
                String::new()
            };

            format!(
                r#"
                <div class="subpage-header">
                  <h2 style="font-size:20px;">个人资料设置</h2>
                  <a href="/" class="back-link">← 返回主页</a>
                </div>
                <p style="font-size:13px;color:var(--md-sys-color-on-surface-variant);margin-bottom:20px;">
                  修改后的昵称与头像将在留言和评论中实时生效。
                </p>
                <form id="authForm">
                  <div class="m3-field">
                    <label>昵称</label>
                    <input class="m3-input" style="padding-right:16px;" type="text" name="username" value="{username}" required>
                  </div>

                  {avatar_block}

                  <div style="margin-top:8px;padding-top:16px;border-top:1px solid var(--md-sys-color-outline-variant);">
                    <div style="font-size:14px;font-weight:600;margin-bottom:12px;">修改密码（不改请留空）</div>
                    <div class="m3-field">
                      <label>原密码</label>
                      <input class="m3-input" style="padding-right:16px;" type="password" name="old_password" placeholder="输入当前使用的密码">
                    </div>
                    <div class="m3-field">
                      <label>新密码</label>
                      <div class="input-with-status">
                        <input id="profileNewPwd" class="m3-input" type="password" name="new_password" placeholder="设置新密码">
                        <span id="profilePwdBadge" class="field-badge"></span>
                      </div>
                    </div>
                    <div style="font-size:12px;color:var(--md-sys-color-on-surface-variant);background:var(--md-sys-color-surface-container);padding:10px 12px;border-radius:12px;line-height:1.6;">
                      密码要求：不少于 8 位，含<strong>大写字母、小写字母、数字、标点符号</strong>，且不含连续 3 个字母或数字（如 123、abc）。
                    </div>
                  </div>

                  <div style="margin-top:16px;padding-top:16px;border-top:1px solid var(--md-sys-color-outline-variant);">
                    <div style="font-size:14px;font-weight:600;margin-bottom:10px;">第三方账号绑定</div>
                    <div style="display:flex;align-items:center;justify-content:space-between;gap:12px;padding:10px 14px;border-radius:14px;background:var(--md-sys-color-surface-container);">
                      <div style="display:flex;align-items:center;gap:8px;font-size:13px;color:var(--md-sys-color-on-surface);">
                        <svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor" style="flex-shrink:0;"><path d="M18.244 2.25h3.308l-7.227 8.26 8.502 11.24H16.17l-5.214-6.817L4.99 21.75H1.68l7.73-8.835L1.254 2.25H8.08l4.713 6.231zm-1.161 17.52h1.833L7.084 4.126H5.117z"/></svg>
                        <span>{x_bind_label}</span>
                      </div>
                      <button type="button" id="bindXBtn" class="m3-btn m3-btn-tonal" style="height:34px;padding:0 14px;font-size:12px;">{x_bind_btn}</button>
                    </div>
                  </div>

                  <div style="display:flex;gap:12px;margin-top:24px;">
                    <button id="submitBtn" type="submit" class="m3-btn" style="flex:1;justify-content:center;">保存修改</button>
                    <a href="/logout" class="m3-btn m3-btn-tonal" style="padding:0 20px;">退出登录</a>
                  </div>
                </form>

                {owner_zone_editor_html}
                "#,
                username = escape_html(&user.username),
                avatar_block = avatar_section_html(&user.avatar_url, false),
                owner_zone_editor_html = owner_zone_editor_html,
                x_bind_label = if user.x_uid.is_empty() { "未绑定 X 账号".to_string() } else { format!("已绑定 X：@{}", escape_html(&user.x_handle)) },
                x_bind_btn = if user.x_uid.is_empty() { "绑定 X 账号" } else { "换绑 X 账号" },
            )
        }

        None => format!(
            r#"
            <div class="subpage-header">
              <span style="font-size:14px;font-weight:600;color:var(--md-sys-color-on-surface-variant);">访客通行证</span>
              <a href="/" class="back-link">← 返回主页</a>
            </div>

            <div class="m3-segmented-track">
              <button type="button" id="tabLogin" class="m3-seg-btn active">登录</button>
              <button type="button" id="tabRegister" class="m3-seg-btn">注册</button>
            </div>

            <form id="authForm">
              <input type="hidden" id="modeInput" name="mode" value="login">

              <div class="m3-field">
                <label>用户名</label>
                <div class="input-with-status">
                  <input id="usernameInput" class="m3-input" type="text" name="username" placeholder="请先输入用户名" autocomplete="off" required>
                  <span id="usernameBadge" class="field-badge"></span>
                </div>
              </div>

              <div class="m3-field">
                <label>密码</label>
                <div class="input-with-status">
                  <input id="passwordInput" class="m3-input" type="password" name="password" placeholder="请先输入有效用户名" disabled required>
                  <span id="passwordBadge" class="field-badge"></span>
                </div>
                <div id="pwdRuleBox" style="display:none;font-size:12px;color:var(--md-sys-color-on-surface-variant);background:var(--md-sys-color-surface-container);padding:10px 12px;border-radius:12px;line-height:1.6;margin-top:4px;">
                  密码要求：不少于 8 位，需同时包含<strong>大写字母、小写字母、数字、标点符号</strong>，且不允许出现连续 3 个字母或数字（如 123、abc）。
                </div>
              </div>

              {avatar_block}

              <button id="submitBtn" type="submit" class="m3-btn" style="width:100%;justify-content:center;margin-top:8px;" disabled>登录</button>
            </form>

            <div style="display:flex;align-items:center;gap:10px;margin:18px 0 14px;color:var(--md-sys-color-on-surface-variant);font-size:12px;">
              <div style="flex:1;height:1px;background:var(--md-sys-color-outline-variant);"></div>
              <span>或</span>
              <div style="flex:1;height:1px;background:var(--md-sys-color-outline-variant);"></div>
            </div>

            <button type="button" id="xAuthBtn" class="m3-btn m3-btn-tonal" style="width:100%;justify-content:center;gap:8px;">
              <svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor" style="flex-shrink:0;"><path d="M18.244 2.25h3.308l-7.227 8.26 8.502 11.24H16.17l-5.214-6.817L4.99 21.75H1.68l7.73-8.835L1.254 2.25H8.08l4.713 6.231zm-1.161 17.52h1.833L7.084 4.126H5.117z"/></svg>
              <span>使用 X 账号登录 / 注册</span>
            </button>
            "#,
            avatar_block = avatar_section_html("", true)
        ),
    };

    let body = format!(
        r#"
        <div style="max-width:440px;margin:0 auto;">
          <section class="m3-card">
            {card_body}
          </section>
        </div>

        <script>
        (() => {{
          function checkPwdStrength(pwd) {{
            if (pwd.length < 8) return false;
            if (!/[A-Z]/.test(pwd)) return false;
            if (!/[a-z]/.test(pwd)) return false;
            if (!/[0-9]/.test(pwd)) return false;
            if (!/[^a-zA-Z0-9\s]/.test(pwd)) return false;

            for (let i = 0; i <= pwd.length - 3; i++) {{
              const a = pwd[i], b = pwd[i + 1], c = pwd[i + 2];
              if (/[0-9]/.test(a) && /[0-9]/.test(b) && /[0-9]/.test(c)) {{
                const x = a.charCodeAt(0), y = b.charCodeAt(0), z = c.charCodeAt(0);
                if ((y - x === 1 && z - y === 1) || (x - y === 1 && y - z === 1)) return false;
              }}
              if (/[a-zA-Z]/.test(a) && /[a-zA-Z]/.test(b) && /[a-zA-Z]/.test(c)) {{
                const x = a.toLowerCase().charCodeAt(0);
                const y = b.toLowerCase().charCodeAt(0);
                const z = c.toLowerCase().charCodeAt(0);
                if ((y - x === 1 && z - y === 1) || (x - y === 1 && y - z === 1)) return false;
              }}
            }}
            return true;
          }}

          function setBadge(el, status, text) {{
            if (!el) return;
            el.style.color = '';
            if (!text) {{
              el.textContent = '';
              el.className = 'field-badge';
              return;
            }}
            if (status === 'pending') {{
              el.className = 'field-badge';
              el.style.color = 'var(--md-sys-color-outline)';
              el.textContent = text;
              return;
            }}
            el.className = 'field-badge ' + (status === 'ok' ? 'badge-ok' : 'badge-err');
            el.textContent = (status === 'ok' ? '✓ ' : '✗ ') + text;
          }}

          const tabLogin = document.getElementById('tabLogin');
          const tabRegister = document.getElementById('tabRegister');
          const modeInput = document.getElementById('modeInput');
          const usernameInput = document.getElementById('usernameInput');
          const usernameBadge = document.getElementById('usernameBadge');
          const passwordInput = document.getElementById('passwordInput');
          const passwordBadge = document.getElementById('passwordBadge');
          const pwdRuleBox = document.getElementById('pwdRuleBox');
          const avatarFieldBlock = document.getElementById('avatarFieldBlock');
          const submitBtn = document.getElementById('submitBtn');

          let currentMode = 'login';
          let usernameValid = false;
          let passwordValid = false;
          let userCheckTimer = null;
          let pwdCheckTimer = null;

          function syncFormState() {{
            if (!usernameInput) return;
            if (!usernameValid) {{
              passwordInput.disabled = true;
              passwordInput.value = '';
              passwordInput.placeholder = '请先输入有效用户名';
              setBadge(passwordBadge, 'none', '');
              passwordValid = false;
              if (avatarFieldBlock) avatarFieldBlock.style.display = 'none';
              submitBtn.disabled = true;
            }} else {{
              passwordInput.disabled = false;
              passwordInput.placeholder = currentMode === 'register' ? '请设置强密码' : '请输入登录密码';
              if (avatarFieldBlock) {{
                avatarFieldBlock.style.display = currentMode === 'register' ? 'flex' : 'none';
              }}
              if (currentMode === 'login') {{
                submitBtn.disabled = passwordInput.value.length === 0;
              }} else {{
                submitBtn.disabled = !passwordValid;
              }}
            }}
          }}

          async function validateUsernameNow() {{
            if (!usernameInput) return;
            const name = usernameInput.value.trim();
            if (!name) {{
              usernameValid = false;
              setBadge(usernameBadge, 'none', '');
              syncFormState();
              return;
            }}
            try {{
              const res = await fetch('/api/check_username?username=' + encodeURIComponent(name));
              const data = await res.json();
              if (currentMode === 'register') {{
                if (data.exists) {{
                  usernameValid = false;
                  setBadge(usernameBadge, 'err', '用户名已存在');
                }} else {{
                  usernameValid = true;
                  setBadge(usernameBadge, 'ok', '用户名可用');
                }}
              }} else {{
                if (data.exists) {{
                  usernameValid = true;
                  setBadge(usernameBadge, 'ok', '用户名有效');
                }} else {{
                  usernameValid = false;
                  setBadge(usernameBadge, 'err', '用户不存在');
                }}
              }}
            }} catch (_) {{
              usernameValid = false;
            }}
            syncFormState();
          }}

          function validatePasswordNow() {{
            if (!passwordInput) return;
            const val = passwordInput.value;
            if (currentMode === 'register') {{
              if (!val) {{
                passwordValid = false;
                setBadge(passwordBadge, 'none', '');
              }} else if (checkPwdStrength(val)) {{
                passwordValid = true;
                setBadge(passwordBadge, 'ok', '密码可用');
              }} else {{
                passwordValid = false;
                setBadge(passwordBadge, 'err', '密码不符合要求');
              }}
            }} else {{
              setBadge(passwordBadge, 'none', '');
            }}
            syncFormState();
          }}

          if (tabLogin && tabRegister) {{
            tabLogin.addEventListener('click', () => {{
              currentMode = 'login';
              modeInput.value = 'login';
              tabLogin.classList.add('active');
              tabRegister.classList.remove('active');
              submitBtn.textContent = '登录';
              pwdRuleBox.style.display = 'none';
              clearTimeout(pwdCheckTimer);
              setBadge(passwordBadge, 'none', '');
              validateUsernameNow();
            }});

            function _showRegisterNotice() {{
              if (window.__regNoticeShown) return;
              window.__regNoticeShown = true;
              const modal = document.createElement('div');
              modal.style.cssText = 'position:fixed;inset:0;z-index:200;background:rgba(0,0,0,0.48);backdrop-filter:blur(4px);display:flex;align-items:center;justify-content:center;padding:16px;';
              modal.innerHTML = `<div class="m3-card" style="max-width:400px;width:100%;padding:24px;box-shadow:0 16px 40px rgba(0,0,0,0.28);">
                <div style="font-size:18px;font-weight:700;margin-bottom:10px;color:var(--md-sys-color-on-surface);">社区发言规范提示</div>
                <div style="font-size:14px;line-height:1.65;color:var(--md-sys-color-on-surface-variant);margin-bottom:18px;">
                  为维护良好的交流环境，请勿在短时间内刷屏：<br>
                  · 评论、留言与匿名提问总计若 <strong>1 分钟内超过 10 条</strong> 或 <strong>5 分钟内超过 25 条</strong>，系统将自动删除最近 1 分钟内发表的所有内容，并<strong>禁言 2 小时</strong>。
                </div>
                <button type="button" id="regNoticeOkBtn" class="m3-btn" style="width:100%;justify-content:center;">我已知晓</button>
              </div>`;
              document.body.appendChild(modal);
              modal.querySelector('#regNoticeOkBtn').onclick = () => modal.remove();
            }}

            tabRegister.addEventListener('click', () => {{
              currentMode = 'register';
              modeInput.value = 'register';
              tabRegister.classList.add('active');
              tabLogin.classList.remove('active');
              submitBtn.textContent = '注册并进入';
              pwdRuleBox.style.display = 'block';
              validateUsernameNow();
              _showRegisterNotice();
            }});

            function onUsernameActivity() {{
              clearTimeout(userCheckTimer);
              usernameValid = false;
              if (usernameInput.value.trim().length > 0) {{
                setBadge(usernameBadge, 'pending', '检测中...');
              }} else {{
                setBadge(usernameBadge, 'none', '');
              }}
              syncFormState();
              userCheckTimer = setTimeout(validateUsernameNow, 1500);
            }}

            function onPasswordActivity() {{
              clearTimeout(pwdCheckTimer);
              if (currentMode === 'register') {{
                passwordValid = false;
                if (passwordInput.value.length > 0) {{
                  setBadge(passwordBadge, 'pending', '输入中...');
                }} else {{
                  setBadge(passwordBadge, 'none', '');
                }}
                syncFormState();
                pwdCheckTimer = setTimeout(validatePasswordNow, 1500);
              }} else {{
                setBadge(passwordBadge, 'none', '');
                syncFormState();
              }}
            }}

            usernameInput.addEventListener('input', onUsernameActivity);
            usernameInput.addEventListener('change', onUsernameActivity);
            passwordInput.addEventListener('input', onPasswordActivity);
            passwordInput.addEventListener('keyup', onPasswordActivity);
            passwordInput.addEventListener('change', onPasswordActivity);
          }}

          const profileNewPwd = document.getElementById('profileNewPwd');
          const profilePwdBadge = document.getElementById('profilePwdBadge');
          let profilePwdTimer = null;
          if (profileNewPwd) {{
            function onProfilePwdActivity() {{
              clearTimeout(profilePwdTimer);
              const val = profileNewPwd.value;
              if (!val) {{
                setBadge(profilePwdBadge, 'none', '');
                submitBtn.disabled = false;
                return;
              }}
              setBadge(profilePwdBadge, 'pending', '输入中...');
              submitBtn.disabled = true;
              profilePwdTimer = setTimeout(() => {{
                if (checkPwdStrength(profileNewPwd.value)) {{
                  setBadge(profilePwdBadge, 'ok', '密码可用');
                  submitBtn.disabled = false;
                }} else {{
                  setBadge(profilePwdBadge, 'err', '密码不符合要求');
                  submitBtn.disabled = true;
                }}
              }}, 1500);
            }}

            profileNewPwd.addEventListener('input', onProfilePwdActivity);
            profileNewPwd.addEventListener('keyup', onProfilePwdActivity);
            profileNewPwd.addEventListener('change', onProfilePwdActivity);
          }}

          const form = document.getElementById('authForm');
          const fileInput = document.getElementById('avatarFileInput');
          const triggerCard = document.getElementById('uploadTriggerCard');
          const fileNameLabel = document.getElementById('uploadFileName');
          const panel = document.getElementById('cropperPanel');
          const stage = document.getElementById('cropStage');
          const canvas = document.getElementById('cropCanvas');
          const zoomSlider = document.getElementById('zoomSlider');

          const VIEW = 220;
          const EXPORT_SIZE = 300;
          let img = null;
          let baseScale = 1, zoom = 1, offsetX = 0, offsetY = 0;
          let dragging = false, startX = 0, startY = 0;

          if (triggerCard && fileInput) {{
            const ctx = canvas.getContext('2d');
            triggerCard.addEventListener('click', () => fileInput.click());

            function draw() {{
              if (!img) return;
              const w = img.width * baseScale * zoom;
              const h = img.height * baseScale * zoom;
              const maxX = Math.max(0, (w - VIEW) / 2);
              const maxY = Math.max(0, (h - VIEW) / 2);
              offsetX = Math.min(maxX, Math.max(-maxX, offsetX));
              offsetY = Math.min(maxY, Math.max(-maxY, offsetY));
              ctx.clearRect(0, 0, VIEW, VIEW);
              ctx.drawImage(img, (VIEW - w) / 2 + offsetX, (VIEW - h) / 2 + offsetY, w, h);
            }}

            fileInput.addEventListener('change', (e) => {{
              const file = e.target.files[0];
              if (!file) return;
              fileNameLabel.textContent = file.name;
              const reader = new FileReader();
              reader.onload = (ev) => {{
                const loaded = new Image();
                loaded.onload = () => {{
                  img = loaded;
                  baseScale = Math.max(VIEW / img.width, VIEW / img.height);
                  zoom = 1;
                  zoomSlider.value = '1';
                  offsetX = 0;
                  offsetY = 0;
                  panel.classList.add('active');
                  draw();
                }};
                loaded.src = ev.target.result;
              }};
              reader.readAsDataURL(file);
            }});

            zoomSlider.addEventListener('input', () => {{
              zoom = parseFloat(zoomSlider.value);
              draw();
            }});

            stage.addEventListener('pointerdown', (e) => {{
              dragging = true;
              startX = e.clientX - offsetX;
              startY = e.clientY - offsetY;
              stage.setPointerCapture(e.pointerId);
            }});
            stage.addEventListener('pointermove', (e) => {{
              if (!dragging) return;
              offsetX = e.clientX - startX;
              offsetY = e.clientY - startY;
              draw();
            }});
            stage.addEventListener('pointerup', () => {{ dragging = false; }});
          }}

          if (form) {{
            form.addEventListener('submit', async (e) => {{
              e.preventDefault();
              const fd = new FormData(form);

              if (img && (!avatarFieldBlock || avatarFieldBlock.style.display !== 'none')) {{
                const out = document.createElement('canvas');
                out.width = EXPORT_SIZE;
                out.height = EXPORT_SIZE;
                const octx = out.getContext('2d');
                const ratio = EXPORT_SIZE / VIEW;
                const w = img.width * baseScale * zoom * ratio;
                const h = img.height * baseScale * zoom * ratio;
                const x = (EXPORT_SIZE - w) / 2 + offsetX * ratio;
                const y = (EXPORT_SIZE - h) / 2 + offsetY * ratio;
                octx.fillStyle = '#FFFFFF';
                octx.fillRect(0, 0, EXPORT_SIZE, EXPORT_SIZE);
                octx.drawImage(img, x, y, w, h);

                const blob = await new Promise((resolve) => out.toBlob(resolve, 'image/jpeg', 0.85));
                fd.set('avatar', blob, 'avatar.jpg');
              }}

              const resp = await fetch('/login', {{ method: 'POST', body: fd }});
              if (resp.ok) {{
                window.location.href = '/';
              }} else {{
                alert(await resp.text());
              }}
            }});
          }}

          const xAuthBtn = document.getElementById('xAuthBtn');
          const bindXBtn = document.getElementById('bindXBtn');
          const urlParams = new URLSearchParams(window.location.search);
          const xAction = urlParams.get('x_action');
          if (xAuthBtn || bindXBtn || xAction === 'login' || xAction === 'bind') {{
            const SUPABASE_URL = {supabase_url_js};
            const SUPABASE_KEY = {supabase_key_js};
            let _supaClient = null;
            async function getSupabase() {{
              if (_supaClient) return _supaClient;
              const mod = await import('https://cdn.jsdelivr.net/npm/@supabase/supabase-js@2/+esm');
              _supaClient = mod.createClient(SUPABASE_URL, SUPABASE_KEY);
              return _supaClient;
            }}

            async function startSupabaseXAuth(action, btnEl) {{
              if (btnEl) btnEl.disabled = true;
              try {{
                const supabase = await getSupabase();
                const redirectTo = window.location.origin + '/login?x_action=' + encodeURIComponent(action);
                const {{ error }} = await supabase.auth.signInWithOAuth({{
                  provider: 'x',
                  options: {{ redirectTo }}
                }});
                if (error) {{
                  alert('X 授权发起失败：' + error.message);
                  if (btnEl) btnEl.disabled = false;
                }}
              }} catch (err) {{
                alert('X 授权失败：' + (err && err.message ? err.message : String(err)));
                if (btnEl) btnEl.disabled = false;
              }}
            }}

            if (xAuthBtn) xAuthBtn.addEventListener('click', () => startSupabaseXAuth('login', xAuthBtn));
            if (bindXBtn) bindXBtn.addEventListener('click', () => startSupabaseXAuth('bind', bindXBtn));

            if (xAction === 'login' || xAction === 'bind') {{
              (async () => {{
                const activeBtn = xAction === 'login' ? xAuthBtn : bindXBtn;
                if (activeBtn) {{
                  activeBtn.disabled = true;
                  activeBtn.dataset.origText = activeBtn.textContent;
                  activeBtn.textContent = '正在完成 X 授权...';
                }}
                try {{
                  const supabase = await getSupabase();
                  const errParam = urlParams.get('error_description') || urlParams.get('error');
                  if (errParam) {{
                    throw new Error(errParam);
                  }}
                  let accessToken = null;
                  const {{ data: sessData }} = await supabase.auth.getSession();
                  if (sessData && sessData.session && sessData.session.access_token) {{
                    accessToken = sessData.session.access_token;
                  }} else {{
                    accessToken = await new Promise((resolve) => {{
                      const timer = setTimeout(() => resolve(null), 6000);
                      const {{ data: sub }} = supabase.auth.onAuthStateChange((_ev, session) => {{
                        if (session && session.access_token) {{
                          clearTimeout(timer);
                          sub.subscription.unsubscribe();
                          resolve(session.access_token);
                        }}
                      }});
                    }});
                  }}
                  if (!accessToken) {{
                    throw new Error('未获取到有效的 Supabase 会话令牌，请检查回调 URL 配置');
                  }}
                  const endpoint = xAction === 'login' ? '/api/auth/x' : '/api/user/bind_x';
                  const res = await fetch(endpoint, {{
                    method: 'POST',
                    headers: {{ 'Content-Type': 'application/json' }},
                    body: JSON.stringify({{ access_token: accessToken }})
                  }});
                  await supabase.auth.signOut().catch(() => {{}});
                  if (res.ok) {{
                    window.location.replace(xAction === 'login' ? '/' : '/login');
                  }} else {{
                    alert(await res.text());
                    window.history.replaceState({{}}, '', '/login');
                  }}
                }} catch (err) {{
                  alert('X 授权失败：' + (err && err.message ? err.message : String(err)));
                  window.history.replaceState({{}}, '', '/login');
                }} finally {{
                  if (activeBtn) {{
                    activeBtn.disabled = false;
                    if (activeBtn.dataset.origText) activeBtn.textContent = activeBtn.dataset.origText;
                  }}
                }}
              }})();
            }}
          }}
        }})();
        </script>
        "#,
        supabase_url_js = serde_json::to_string(&crate::config::supabase_url()).unwrap_or_else(|_| "\"\"".into()),
        supabase_key_js = serde_json::to_string(&crate::config::supabase_publishable_key()).unwrap_or_else(|_| "\"\"".into()),
    );

    Html(m3_shell(
        &format!("登录 / 注册 - {}", blog_title),
        blog_title,
        "",
        &body,
    ))
}

/// 7. 直播间页面 `/live`
pub async fn live_page(State(state): State<AppState>, headers: HeaderMap) -> Html<String> {
    let zone = load_zone_setting().await;
    let blog_title = zone.display_blog_name();
    let owner_name = zone.display_owner_name();
    let action_btn = user_action_btn(&state, &headers).await;

    let session_opt: Option<LiveSession> = state.live.current.read().await.clone();
    let viewers = state.live.viewer_count();

    let body = match session_opt {
        Some(session) => {
            let stream_url = session.stream_url.unwrap_or_default();
            format!(
                r#"
                <div class="subpage-header">
                  <a href="/" class="back-link">← 返回主页</a>
                  <span style="font-size:13px;color:var(--md-sys-color-on-surface-variant);">
                    <span class="live-dot"></span>{viewers} 人正在观看
                  </span>
                </div>

                <section class="m3-card" style="padding:16px;">
                  <div style="margin-bottom:12px;">
                    <div style="font-size:12px;font-weight:700;color:var(--md-sys-color-primary);margin-bottom:4px;">
                      {owner_name} 的直播间
                    </div>
                    <h2 style="font-size:18px;font-weight:700;">{title}</h2>
                  </div>

                  <div style="position:relative;width:100%;aspect-ratio:16/9;background:#111310;border-radius:16px;overflow:hidden;">
                    <video id="liveVideo" controls autoplay muted playsinline style="width:100%;height:100%;object-fit:contain;"></video>
                    <div id="streamStatus" style="position:absolute;left:12px;bottom:12px;padding:4px 10px;border-radius:999px;background:rgba(0,0,0,0.65);color:#fff;font-size:12px;">
                      正在连接画面流...
                    </div>
                  </div>
                </section>

                <script>
                (() => {{
                  const video = document.getElementById('liveVideo');
                  const statusEl = document.getElementById('streamStatus');
                  const externalUrl = {stream_url_json};

                  if (externalUrl) {{
                    video.src = externalUrl;
                    video.play().catch(() => {{}});
                    statusEl.textContent = '已连接外部直播流';
                    return;
                  }}

                  const proto = location.protocol === 'https:' ? 'wss://' : 'ws://';
                  const ws = new WebSocket(proto + location.host + '/ws/live');
                  ws.binaryType = 'arraybuffer';

                  const mime = 'video/webm; codecs="vp8, opus"';
                  if (!window.MediaSource || !MediaSource.isTypeSupported(mime)) {{
                    statusEl.textContent = '当前浏览器不支持内置 MSE 实时流解码';
                    return;
                  }}

                  const ms = new MediaSource();
                  video.src = URL.createObjectURL(ms);
                  const queue = [];
                  let sourceBuffer = null;

                  function flushQueue() {{
                    if (sourceBuffer && !sourceBuffer.updating && queue.length > 0) {{
                      sourceBuffer.appendBuffer(queue.shift());
                    }}
                  }}

                  ms.addEventListener('sourceopen', () => {{
                    sourceBuffer = ms.addSourceBuffer(mime);
                    sourceBuffer.mode = 'sequence';
                    sourceBuffer.addEventListener('updateend', flushQueue);
                  }});

                  ws.onopen = () => {{
                    statusEl.textContent = 'LIVE · 实时传输中（点击播放器可取消静音）';
                    video.play().catch(() => {{}});
                  }};

                  ws.onmessage = (ev) => {{
                    if (ev.data instanceof ArrayBuffer) {{
                      queue.push(new Uint8Array(ev.data));
                      flushQueue();
                    }}
                  }};

                  ws.onclose = () => {{
                    statusEl.textContent = '直播信号已断开';
                  }};
                }})();
                </script>
                "#,
                viewers = viewers,
                owner_name = escape_html(owner_name),
                title = escape_html(&session.title),
                stream_url_json = serde_json::to_string(&stream_url).unwrap_or_else(|_| "\"\"".into()),
            )
        }
        None => format!(
            r#"
            <div class="subpage-header">
              <a href="/" class="back-link">← 返回主页</a>
            </div>
            <section class="m3-card empty-meteor" style="padding:64px 20px;">
              {owner_name} 当前没有在直播，去看看其他动态吧～✨
            </section>
            "#,
            owner_name = escape_html(owner_name)
        ),
    };

    Html(m3_shell(
        &format!("直播间 - {}", blog_title),
        blog_title,
        &action_btn,
        &body,
    ))
}

/// 渲染多行随机横向滚动留言墙
fn render_marquee_wall(entries: &[db::GuestbookEntry], owner_name: &str) -> String {
    let pinned: Vec<&db::GuestbookEntry> = entries.iter().filter(|e| e.is_pinned == 1).collect();
    if pinned.is_empty() {
        return format!(
            r#"<div style="font-size:13px;color:var(--md-sys-color-on-surface-variant);padding:10px 0;">
                 暂无上墙留言，成为第一个给 {} 留言的人吧～
               </div>"#,
            escape_html(owner_name)
        );
    }

    let items_json: Vec<String> = pinned
        .iter()
        .map(|e| {
            format!(
                r#"{{"id":{},"user":{},"avatar":{},"text":{}}}"#,
                e.id,
                serde_json::to_string(&e.username).unwrap_or_else(|_| "\"\"".into()),
                serde_json::to_string(&e.avatar_url).unwrap_or_else(|_| "\"\"".into()),
                serde_json::to_string(&e.content).unwrap_or_else(|_| "\"\"".into()),
            )
        })
        .collect();
    let data_attr = escape_html(&format!("[{}]", items_json.join(",")));

    format!(
        r#"
        <div class="gb-wall-stage" data-entries="{data_attr}" style="position:relative;width:100%;height:112px;overflow:hidden;margin-top:4px;"></div>
        <style>
          .gb-danmaku-pill {{
            position: absolute;
            left: 0;
            height: 30px;
            display: inline-flex;
            align-items: center;
            gap: 6px;
            padding: 0 12px 0 5px;
            border-radius: 999px;
            background: var(--md-sys-color-surface-container);
            border: 1px solid var(--md-sys-color-outline-variant);
            color: var(--md-sys-color-on-surface);
            font-size: 13px;
            white-space: nowrap;
            will-change: transform;
            user-select: none;
          }}
        </style>
        <script>
        (() => {{
          document.querySelectorAll('.gb-wall-stage').forEach((stage) => {{
            if (stage.dataset.inited) return;
            stage.dataset.inited = '1';

            let items = [];
            try {{ items = JSON.parse(stage.dataset.entries || '[]'); }} catch (_) {{}}
            if (!items.length) return;

            const ROW_COUNT = 3;
            const ROW_TOPS = [4, 41, 78];
            const SPEED = 58;
            const GAP = 28;

            const activeIds = new Set();
            const rowItems = Array.from({{ length: ROW_COUNT }}, () => []);
            let pool = [];

            function refillPool() {{
              pool = items.slice();
              for (let i = pool.length - 1; i > 0; i--) {{
                const j = Math.floor(Math.random() * (i + 1));
                [pool[i], pool[j]] = [pool[j], pool[i]];
              }}
            }}

            function pickNextEntry() {{
              if (!pool.length) refillPool();
              const idx = pool.findIndex((it) => !activeIds.has(it.id));
              if (idx === -1) return null;
              return pool.splice(idx, 1)[0];
            }}

            function spawnPill(item, rowIdx) {{
              const stageW = stage.clientWidth || 600;
              const pill = document.createElement('div');
              pill.className = 'gb-danmaku-pill';
              pill.style.top = ROW_TOPS[rowIdx] + 'px';

              if (item.avatar) {{
                const img = document.createElement('img');
                img.className = 'avatar-sm';
                img.style.cssText = 'width:20px;height:20px;';
                img.src = item.avatar;
                pill.appendChild(img);
              }} else {{
                const sp = document.createElement('span');
                sp.className = 'avatar-sm';
                sp.style.cssText = 'width:20px;height:20px;font-size:10px;';
                sp.textContent = (item.user || 'U').charAt(0);
                pill.appendChild(sp);
              }}

              const txt = document.createElement('span');
              txt.textContent = item.text;
              pill.appendChild(txt);

              stage.appendChild(pill);
              const w = pill.offsetWidth || 80;
              const obj = {{ id: item.id, el: pill, x: stageW, w }};
              pill.style.transform = `translate3d(${{obj.x}}px, 0, 0)`;

              activeIds.add(item.id);
              rowItems[rowIdx].push(obj);
            }}

            let lastTime = performance.now();
            let spawnCooldown = 0;

            function tick(now) {{
              const dt = Math.min(0.05, (now - lastTime) / 1000);
              lastTime = now;
              const stageW = stage.clientWidth || 600;

              for (let r = 0; r < ROW_COUNT; r++) {{
                const list = rowItems[r];
                for (let i = list.length - 1; i >= 0; i--) {{
                  const it = list[i];
                  it.x -= SPEED * dt;
                  if (it.x + it.w < 0) {{
                    it.el.remove();
                    activeIds.delete(it.id);
                    list.splice(i, 1);
                  }} else {{
                    it.el.style.transform = `translate3d(${{it.x}}px, 0, 0)`;
                  }}
                }}
              }}

              spawnCooldown -= dt;
              if (spawnCooldown <= 0) {{
                const freeRows = [];
                for (let r = 0; r < ROW_COUNT; r++) {{
                  const list = rowItems[r];
                  const tail = list[list.length - 1];
                  if (!tail || tail.x + tail.w + GAP <= stageW) {{
                    freeRows.push(r);
                  }}
                }}
                if (freeRows.length > 0) {{
                  const nextItem = pickNextEntry();
                  if (nextItem) {{
                    const randomRow = freeRows[Math.floor(Math.random() * freeRows.length)];
                    spawnPill(nextItem, randomRow);
                    spawnCooldown = 0.65;
                  }} else {{
                    spawnCooldown = 0.25;
                  }}
                }}
              }}

              requestAnimationFrame(tick);
            }}

            requestAnimationFrame(tick);
          }});
        }})();
        </script>
        "#
    )
}

fn forbidden_edit_page(blog_title: &str) -> Html<String> {
    Html(m3_shell(
        &format!("无权限 - {}", blog_title),
        blog_title,
        "",
        r####"
        <section class="m3-card empty-meteor" style="padding:56px 20px;">
          仅博主账号可访问编辑页面～
          <div style="margin-top:16px;"><a href="/login" class="m3-btn">前往登录</a></div>
        </section>
        "####,
    ))
}

fn shared_image_picker_script() -> &'static str {
    r####"
    <style>
      .circle-add-btn {
        width: 56px;
        height: 56px;
        border-radius: 50%;
        border: 1.5px dashed var(--md-sys-color-outline);
        background: var(--md-sys-color-surface-container);
        color: var(--md-sys-color-primary);
        font-size: 26px;
        line-height: 1;
        display: inline-flex;
        align-items: center;
        justify-content: center;
        cursor: pointer;
        transition: background 0.15s, transform 0.1s;
      }
      .circle-add-btn:hover {
        background: var(--md-sys-color-secondary-container);
        color: var(--md-sys-color-on-secondary-container);
      }
      .circle-add-btn:active { transform: scale(0.95); }
      .thumb-wrap {
        position: relative;
        width: 84px;
        height: 84px;
        border-radius: 14px;
        overflow: hidden;
        border: 1px solid var(--md-sys-color-outline-variant);
      }
      .thumb-wrap img {
        width: 100%;
        height: 100%;
        object-fit: cover;
      }
      .thumb-del {
        position: absolute;
        top: 4px;
        right: 4px;
        width: 20px;
        height: 20px;
        border-radius: 50%;
        border: none;
        background: rgba(0, 0, 0, 0.65);
        color: #fff;
        font-size: 12px;
        cursor: pointer;
        display: flex;
        align-items: center;
        justify-content: center;
      }
    </style>
    <script>
    function createCircleImageStore(btnId, inputId, listId, onAddedCallback) {
  const btn = document.getElementById(btnId);
  const inp = document.getElementById(inputId);
  const listEl = document.getElementById(listId);
  const items = []; // { name, url, isVideo }

  function render() {
    if (!listEl) return;
    listEl.innerHTML = '';
    items.forEach((it, idx) => {
      const wrap = document.createElement('div');
      wrap.className = 'thumb-wrap';
      const media = document.createElement(it.isVideo ? 'video' : 'img');
      media.src = it.url;
      media.title = it.name;
      if (it.isVideo) {
        media.muted = true;
        media.style.cssText = 'width:100%;height:100%;object-fit:cover;';
      }
      const del = document.createElement('button');
      del.type = 'button';
      del.className = 'thumb-del';
      del.textContent = '×';
      del.onclick = () => {
        items.splice(idx, 1);
        render();
      };
      wrap.appendChild(media);
      wrap.appendChild(del);
      listEl.appendChild(wrap);
    });
  }

  if (btn && inp) {
    btn.onclick = () => inp.click();
    inp.addEventListener('change', async () => {
      const files = Array.from(inp.files || []);
      if (!files.length) return;
      btn.disabled = true;
      btn.textContent = '…';
      try {
        const fd = new FormData();
        files.forEach((f) => fd.append('files', f, f.name));
        const res = await fetch('/api/owner/upload_media', { method: 'POST', body: fd });
        if (!res.ok) {
          alert(await res.text());
          return;
        }
        const data = await res.json();
        (data.urls || []).forEach((url, i) => {
          const f = files[i] || { name: url, type: '' };
          const isVideo = /\.(mp4|webm|mov|m4v)(\?|$)/i.test(url) || (f.type || '').startsWith('video/');
          const newIndex = items.length;
          items.push({ name: f.name, url, isVideo });
          if (onAddedCallback) {
            onAddedCallback({ index: newIndex, name: f.name, base64: url, isVideo });
          }
        });
      } finally {
        btn.disabled = false;
        btn.textContent = '+';
        inp.value = '';
        render();
      }
    });
  }

  return {
    getBase64List: () => items.map((x) => x.url),
    getCount: () => items.length,
    loadExisting: (urls) => {
      (urls || []).forEach((url) => {
        const isVideo = /\.(mp4|webm|mov|m4v)(\?|$)/i.test(url);
        items.push({ name: url.split('/').pop() || 'file', url, isVideo });
      });
      render();
    }
  };
}
    </script>
    "####
}

/// 8. 全屏写说说 / 编辑说说 / 管理说说页面 `/edit/moments`
pub async fn edit_moments_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Response {
    let zone = load_zone_setting().await;
    let blog_title = zone.display_blog_name();
    if !is_owner_logged_in(&state, &headers).await {
        return Redirect::to("/login").into_response();
    }
    let action_btn = user_action_btn(&state, &headers).await;
    let moments = content_db::list_all_moments(&state.content_pool).await;

    let is_manage = q.get("manage").map(|v| v == "1").unwrap_or(false);
    if !is_manage {
        let edit_id: i64 = q.get("id").and_then(|s| s.parse().ok()).unwrap_or(0);
        let target_moment = if edit_id > 0 {
            moments.iter().find(|m| m.id == edit_id)
        } else {
            None
        };
        let page_title = if target_moment.is_some() { "编辑说说" } else { "写说说" };
        let btn_label = if target_moment.is_some() { "保存" } else { "发表" };
        let init_text = target_moment.map(|m| escape_html(&m.text)).unwrap_or_default();
        let init_images_json = target_moment
            .map(|m| serde_json::to_string(&m.images).unwrap_or_else(|_| "[]".into()))
            .unwrap_or_else(|| "[]".into());

        let body = format!(
            r####"
            <style>
              .compose-topbar {{
                display: flex;
                align-items: center;
                justify-content: space-between;
                margin: 4px 0 16px;
                padding: 4px 2px;
              }}
              .compose-cancel-btn {{
                background: none;
                border: none;
                color: var(--md-sys-color-on-surface-variant);
                font-size: 15px;
                font-weight: 500;
                cursor: pointer;
                padding: 6px 10px;
                border-radius: 10px;
                transition: background 0.16s, color 0.16s;
              }}
              .compose-cancel-btn:hover {{
                background: var(--md-sys-color-surface-container);
                color: var(--md-sys-color-on-surface);
              }}
              .compose-title {{
                font-size: 17px;
                font-weight: 700;
                color: var(--md-sys-color-on-surface);
              }}
              .compose-pub-btn {{
                height: 36px;
                padding: 0 18px;
                border-radius: 12px;
                border: none;
                background: var(--md-sys-color-primary);
                color: var(--md-sys-color-on-primary);
                font-size: 14px;
                font-weight: 600;
                cursor: pointer;
                transition: opacity 0.16s, transform 0.16s;
              }}
              .compose-pub-btn:disabled {{
                opacity: 0.55;
                cursor: not-allowed;
              }}
              .compose-card {{
                padding: 20px;
                border-radius: 20px;
                background: var(--md-sys-color-surface);
                border: 1px solid var(--md-sys-color-outline-variant);
              }}
              .compose-textarea {{
                width: 100%;
                min-height: 168px;
                border: none;
                outline: none;
                resize: vertical;
                background: transparent;
                color: var(--md-sys-color-on-surface);
                font-size: 16px;
                line-height: 1.75;
                font-family: inherit;
              }}
              .compose-textarea::placeholder {{
                color: var(--md-sys-color-primary);
                opacity: 0.72;
              }}
              .compose-media-grid {{
                display: flex;
                flex-wrap: wrap;
                gap: 10px;
                margin-top: 16px;
                align-items: center;
              }}
              .compose-tile {{
                position: relative;
                width: 104px;
                height: 104px;
                border-radius: 14px;
                overflow: hidden;
                background: var(--md-sys-color-surface-container);
                border: 1px solid var(--md-sys-color-outline-variant);
              }}
              .compose-tile img,
              .compose-tile video {{
                width: 100%;
                height: 100%;
                object-fit: cover;
                display: block;
              }}
              .compose-tile-del {{
                position: absolute;
                top: 4px;
                right: 4px;
                width: 22px;
                height: 22px;
                border-radius: 50%;
                border: none;
                background: rgba(0, 0, 0, 0.65);
                color: #fff;
                font-size: 13px;
                line-height: 1;
                cursor: pointer;
                display: flex;
                align-items: center;
                justify-content: center;
              }}
              .compose-add-tile {{
                width: 104px;
                height: 104px;
                border-radius: 14px;
                background: var(--md-sys-color-surface-container);
                border: 1px solid var(--md-sys-color-outline-variant);
                color: var(--md-sys-color-on-surface-variant);
                display: flex;
                flex-direction: column;
                align-items: center;
                justify-content: center;
                gap: 6px;
                cursor: pointer;
                font-size: 12.5px;
                user-select: none;
                transition: background 0.16s, border-color 0.16s;
              }}
              .compose-add-tile:hover {{
                background: var(--md-sys-color-secondary-container);
                border-color: var(--md-sys-color-primary);
              }}
            </style>
            <div class="compose-topbar">
              <button type="button" class="compose-cancel-btn" onclick="cancelCompose()">取消</button>
              <span class="compose-title">{page_title}</span>
              <button type="button" id="composePublishBtn" class="compose-pub-btn" onclick="submitCompose()">{btn_label}</button>
            </div>
            <section class="compose-card">
              <textarea id="composeText" class="compose-textarea" placeholder="分享新鲜事...">{init_text}</textarea>
              <div id="composeMediaGrid" class="compose-media-grid">
                <label class="compose-add-tile">
                  <input type="file" id="composeMediaInput" multiple accept="image/*,video/*,.heic,.heif,.avif,.jxl,.mkv" style="display:none;">
                  <svg width="26" height="26" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2" ry="2"/><circle cx="9" cy="9" r="2"/><path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/></svg>
                  <span>照片/视频</span>
                </label>
              </div>
            </section>
            <script>
              const EDIT_MOMENT_ID = {edit_id};
              let existingUrls = {init_images_json};
              let pendingFiles = [];

              function cancelCompose() {{
                if (document.referrer && document.referrer.includes(location.host) && history.length > 1) {{
                  history.back();
                }} else {{
                  location.href = '/moments';
                }}
              }}

              function isVideoName(name) {{
                return /\.(mp4|webm|mov|m4v|mkv)$/i.test(name || '');
              }}

              function renderComposeMedia() {{
                const grid = document.getElementById('composeMediaGrid');
                const addTile = grid.querySelector('.compose-add-tile');
                grid.querySelectorAll('.compose-tile').forEach((el) => el.remove());

                existingUrls.forEach((url, idx) => {{
                  const tile = document.createElement('div');
                  tile.className = 'compose-tile';
                  const media = document.createElement(isVideoName(url) ? 'video' : 'img');
                  media.src = url;
                  if (media.tagName === 'VIDEO') media.muted = true;
                  const del = document.createElement('button');
                  del.type = 'button';
                  del.className = 'compose-tile-del';
                  del.textContent = '×';
                  del.onclick = () => {{ existingUrls.splice(idx, 1); renderComposeMedia(); }};
                  tile.appendChild(media);
                  tile.appendChild(del);
                  grid.insertBefore(tile, addTile);
                }});

                pendingFiles.forEach((item, idx) => {{
                  const tile = document.createElement('div');
                  tile.className = 'compose-tile';
                  const isVid = (item.file.type && item.file.type.startsWith('video/')) || isVideoName(item.file.name);
                  const media = document.createElement(isVid ? 'video' : 'img');
                  media.src = item.previewUrl;
                  if (isVid) media.muted = true;
                  const del = document.createElement('button');
                  del.type = 'button';
                  del.className = 'compose-tile-del';
                  del.textContent = '×';
                  del.onclick = () => {{
                    URL.revokeObjectURL(item.previewUrl);
                    pendingFiles.splice(idx, 1);
                    renderComposeMedia();
                  }};
                  tile.appendChild(media);
                  tile.appendChild(del);
                  grid.insertBefore(tile, addTile);
                }});
              }}

              document.getElementById('composeMediaInput').addEventListener('change', (e) => {{
                const files = Array.from(e.target.files || []);
                files.forEach((file) => {{
                  pendingFiles.push({{ file, previewUrl: URL.createObjectURL(file) }});
                }});
                e.target.value = '';
                renderComposeMedia();
              }});

              async function submitCompose() {{
                const btn = document.getElementById('composePublishBtn');
                const text = document.getElementById('composeText').value;
                if (!text.trim() && existingUrls.length === 0 && pendingFiles.length === 0) {{
                  alert('请输入说说内容或选择照片/视频');
                  return;
                }}
                btn.disabled = true;
                const oldText = btn.textContent;
                btn.textContent = '发送中...';
                try {{
                  let images = existingUrls.slice();
                  if (pendingFiles.length > 0) {{
                    const fd = new FormData();
                    pendingFiles.forEach((item) => fd.append('files', item.file, item.file.name));
                    const upRes = await fetch('/api/owner/upload_media', {{ method: 'POST', body: fd }});
                    if (!upRes.ok) {{
                      alert(await upRes.text());
                      return;
                    }}
                    const upData = await upRes.json();
                    images = images.concat(upData.urls || []);
                  }}
                  const url = EDIT_MOMENT_ID > 0 ? ('/api/owner/moment/' + EDIT_MOMENT_ID) : '/api/owner/moment';
                  const method = EDIT_MOMENT_ID > 0 ? 'PUT' : 'POST';
                  const res = await fetch(url, {{
                    method,
                    headers: {{ 'Content-Type': 'application/json' }},
                    body: JSON.stringify({{ text, images }})
                  }});
                  if (res.ok) {{
                    location.href = '/moments';
                  }} else {{
                    alert(await res.text());
                  }}
                }} finally {{
                  btn.disabled = false;
                  btn.textContent = oldText;
                }}
              }}

              renderComposeMedia();
            </script>
            "####,
            page_title = page_title,
            btn_label = btn_label,
            init_text = init_text,
            edit_id = if target_moment.is_some() { edit_id } else { 0 },
            init_images_json = init_images_json,
        );

        return Html(m3_shell(
            &format!("{} - {}", page_title, blog_title),
            blog_title,
            &action_btn,
            &body,
        ))
        .into_response();
    }
    let mut rows = String::new();

    for m in &moments {
        let img_hint = if m.images.is_empty() {
            String::new()
        } else {
            format!(r#"<span style="font-size:12px;color:var(--md-sys-color-outline);">（含 {} 张配图）</span>"#, m.images.len())
        };
        let imgs_json = escape_html(&serde_json::to_string(&m.images).unwrap_or_else(|_| "[]".into()));
        let thumbs_html: String = m
            .images
            .iter()
            .enumerate()
            .map(|(idx, url)| {
                let esc_u = escape_html(url);
                format!(
                    r#"<div style="position:relative;width:76px;height:76px;border-radius:10px;overflow:hidden;border:1px solid var(--md-sys-color-outline-variant);">
                         <img src="{esc_u}" style="width:100%;height:100%;object-fit:cover;display:block;">
                         <button type="button" title="移除" onclick="removeMomentImage({id}, {idx})" style="position:absolute;top:4px;right:4px;width:20px;height:20px;border-radius:50%;border:none;background:rgba(0,0,0,0.68);color:#fff;font-size:12px;line-height:1;cursor:pointer;">×</button>
                       </div>"#,
                    esc_u = esc_u,
                    id = m.id,
                    idx = idx,
                )
            })
            .collect();

        rows.push_str(&format!(
            r#"
            <section class="m3-card" id="moment-item-{id}" data-images="{imgs_json}" style="margin-bottom:12px;">
              <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:8px;">
                <span style="font-size:13px;color:var(--md-sys-color-on-surface-variant);">#{id} · {time} {img_hint}</span>
                <div style="display:flex;gap:8px;">
                  <button type="button" class="m3-btn m3-btn-tonal" style="height:32px;padding:0 14px;font-size:13px;" onclick="saveMoment({id}, this)">保存修改</button>
                  <button type="button" class="like-pill-btn" style="height:32px;color:var(--md-sys-color-error);border-color:var(--md-sys-color-error);" onclick="delMoment({id})">删除</button>
                </div>
              </div>
              <textarea id="moment-text-{id}" rows="3" style="width:100%;padding:12px;border-radius:12px;border:1px solid var(--md-sys-color-outline);background:var(--md-sys-color-surface);color:var(--md-sys-color-on-surface);font-size:14px;">{content}</textarea>
              <div id="moment-thumbs-{id}" style="display:flex;flex-wrap:wrap;gap:8px;align-items:center;margin-top:10px;">
                {thumbs_html}
                <label style="width:76px;height:76px;border-radius:10px;border:1.5px dashed var(--md-sys-color-outline);display:flex;flex-direction:column;align-items:center;justify-content:center;cursor:pointer;font-size:12px;color:var(--md-sys-color-primary);">
                  <input type="file" id="moment-add-files-{id}" multiple accept="image/*,video/*,.heic,.heif,.avif,.jxl,.mkv" style="display:none;" onchange="updateEditMomentFileHint({id}, this)">
                  <span>+ 传图</span>
                  <span id="moment-add-hint-{id}" style="font-size:10px;color:var(--md-sys-color-outline);"></span>
                </label>
              </div>
            </section>
            "#,
            id = m.id,
            imgs_json = imgs_json,
            time = escape_html(&format_utc8_ts(m.created_at)),
            img_hint = img_hint,
            content = escape_html(&m.text),
            thumbs_html = thumbs_html,
        ));
    }

    if rows.is_empty() {
        rows = r#"<section class="m3-card empty-meteor">暂无说说记录</section>"#.into();
    }

    let body = format!(
        r#"
        <div class="subpage-header">
          <h2 style="font-size:18px;font-weight:700;">管理说说</h2>
          <a class="back-link" href="/moments">← 返回说说页</a>
        </div>
        {rows}
        <script>
        function removeMomentImage(id, idx) {{
          const card = document.getElementById('moment-item-' + id);
          if (!card) return;
          const imgs = JSON.parse(card.dataset.images || '[]');
          imgs.splice(idx, 1);
          card.dataset.images = JSON.stringify(imgs);
          const wrap = document.getElementById('moment-thumbs-' + id);
          if (wrap) {{
            const label = wrap.querySelector('label');
            wrap.innerHTML = '';
            imgs.forEach((u, i) => {{
              const box = document.createElement('div');
              box.style.cssText = 'position:relative;width:76px;height:76px;border-radius:10px;overflow:hidden;border:1px solid var(--md-sys-color-outline-variant);';
              const img = document.createElement('img');
              img.src = u;
              img.style.cssText = 'width:100%;height:100%;object-fit:cover;display:block;';
              const btn = document.createElement('button');
              btn.type = 'button';
              btn.textContent = '×';
              btn.style.cssText = 'position:absolute;top:4px;right:4px;width:20px;height:20px;border-radius:50%;border:none;background:rgba(0,0,0,0.68);color:#fff;font-size:12px;line-height:1;cursor:pointer;';
              btn.onclick = () => removeMomentImage(id, i);
              box.appendChild(img);
              box.appendChild(btn);
              wrap.appendChild(box);
            }});
            if (label) wrap.appendChild(label);
          }}
        }}
        function updateEditMomentFileHint(id, input) {{
          const hint = document.getElementById('moment-add-hint-' + id);
          if (hint) hint.textContent = input.files && input.files.length ? `${{input.files.length}} 个` : '';
        }}
        async function saveMoment(id, btn) {{
          const card = document.getElementById('moment-item-' + id);
          const text = document.getElementById('moment-text-' + id).value;
          let images = JSON.parse(card.dataset.images || '[]');
          const fileInp = document.getElementById('moment-add-files-' + id);
          if (btn) btn.disabled = true;
          try {{
            if (fileInp && fileInp.files && fileInp.files.length > 0) {{
              const fd = new FormData();
              for (const f of fileInp.files) fd.append('files', f, f.name);
              const upRes = await fetch('/api/owner/upload_media', {{ method: 'POST', body: fd }});
              if (!upRes.ok) {{
                alert(await upRes.text());
                return;
              }}
              const upData = await upRes.json();
              images = images.concat(upData.urls || []);
            }}
            const res = await fetch('/api/owner/moment/' + id, {{
              method: 'PUT',
              headers: {{ 'Content-Type': 'application/json' }},
              body: JSON.stringify({{ text, images }})
            }});
            if (res.ok) {{
              card.dataset.images = JSON.stringify(images);
              if (typeof renderMomentThumbs === 'function') renderMomentThumbs(id);
              if (fileInp) fileInp.value = '';
              const hint = document.getElementById('moment-add-hint-' + id);
              if (hint) hint.textContent = '';
              if (btn) {{
                const oldText = btn.textContent;
                btn.textContent = '已保存 ✓';
                setTimeout(() => {{ btn.textContent = oldText; }}, 2000);
              }}
            }} else {{
              alert(await res.text());
            }}
          }} finally {{
            if (btn) btn.disabled = false;
          }}
        }}
        async function delMoment(id) {{
          const ok = await window.openM3ConfirmModal({{
            title: '删除说说',
            desc: '确定彻底删除这条说说及关联动态和评论？',
            confirmText: '确认删除'
          }});
          if (!ok) return;
          const res = await fetch('/api/owner/moment/' + id, {{ method: 'DELETE' }});
          if (res.ok) {{
            const el = document.getElementById('moment-item-' + id);
            if (el) el.remove();
          }} else {{
            alert(await res.text());
          }}
        }}
        </script>
        "#
    );

    Html(m3_shell(
        &format!("管理说说 - {}", blog_title),
        blog_title,
        &action_btn,
        &body,
    ))
        .into_response()
}

pub async fn edit_diaries_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Html<String> {
    let zone = load_zone_setting().await;
    let blog_title = zone.display_blog_name();
    if !is_owner_logged_in(&state, &headers).await {
        return forbidden_edit_page(blog_title);
    }
    let action_btn = user_action_btn(&state, &headers).await;

    let edit_id: Option<i64> = q.get("id").and_then(|s| s.parse().ok());
    let existing_record = match edit_id {
        Some(id) => content_db::get_diary_by_id(&state.content_pool, id).await,
        None => None,
    };

    let existing_tuple = existing_record
        .as_ref()
        .map(|d| (d.id, "", d.markdown.as_str(), &[][..]));

    Html(render_edit_diaries_page(blog_title, &action_btn, existing_tuple))
}

/// 9. 全屏写日志页面（M3 矢量图标栏 + 行号槽 + 可拖拽双栏 + 当前行高亮 + 同步滚动）`/edit/diaries`
pub fn render_edit_diaries_page(
    blog_title: &str,
    action_btn: &str,
    existing: Option<(i64, &str, &str, &[String])>,
) -> String {
    let (page_heading, api_url, api_method, init_md, init_imgs_json) =
        if let Some((id, title, markdown, images)) = existing {
            let mut full_md = markdown.to_string();
            if !full_md.trim_start().starts_with("---") && !title.trim().is_empty() {
                full_md = format!("---\ntitle: {}\n---\n\n{}", title.trim(), full_md);
            }
            let imgs_json = serde_json::to_string(images).unwrap_or_else(|_| "[]".to_string());
            (
                "修改日志",
                format!("/api/owner/diary/{}", id),
                "PUT",
                escape_html(&full_md),
                imgs_json,
            )
        } else {
            let default_tpl = "---\ntitle: 示例文档\ntags: [markdown, 工具, 效率]\n---\n\n# 欢迎使用 Sanctuary 日志编辑器\n\n支持 **YAML Front Matter**、多语言代码块高亮、实时大纲导航以及自动语法规范检查。";
            (
                "新建日志",
                "/api/owner/diary".to_string(),
                "POST",
                escape_html(default_tpl),
                "[]".to_string(),
            )
        };

    let helper_js = r####"
        <script>
        function createCircleImageStore(btnId, inputId, previewId, onAdded) {
          const btn = document.getElementById(btnId);
          const input = document.getElementById(inputId);
          const preview = document.getElementById(previewId);
          const items = [];

          function renderThumbs() {
            if (!preview) return;
            preview.innerHTML = items.map((it, idx) => `
              <span style="display:inline-flex;align-items:center;gap:4px;padding:2px 6px;border-radius:6px;background:var(--md-sys-color-surface);border:1px solid var(--md-sys-color-outline-variant);font-size:11px;">
                <span>${escHtml(it.name || ('图' + (idx + 1)))}</span>
                <button type="button" data-rm="${idx}" style="border:none;background:transparent;color:var(--md-sys-color-error);cursor:pointer;padding:0 2px;font-weight:700;">×</button>
              </span>
            `).join('');
            preview.querySelectorAll('button[data-rm]').forEach((b) => {
              b.onclick = () => {
                items.splice(Number(b.dataset.rm), 1);
                renderThumbs();
              };
            });
          }

          if (btn && input) {
            btn.onclick = () => input.click();
            input.onchange = async () => {
              const files = Array.from(input.files || []);
              for (const file of files) {
                const isVideo = file.type.startsWith('video/');
                const base64 = await new Promise((resolve, reject) => {
                  const reader = new FileReader();
                  reader.onload = () => resolve(reader.result);
                  reader.onerror = reject;
                  reader.readAsDataURL(file);
                });
                const info = {
                  index: items.length + 1,
                  name: file.name,
                  base64,
                  isVideo
                };
                items.push(info);
                if (onAdded) onAdded(info);
              }
              input.value = '';
              renderThumbs();
            };
          }

          return {
            loadExisting(arr) {
              if (!Array.isArray(arr)) return;
              arr.forEach((b64, i) => {
                items.push({ index: i + 1, name: `${i + 1}.jpg`, base64: b64, isVideo: false });
              });
              renderThumbs();
            },
            getBase64List() {
              return items.map((it) => it.base64);
            }
          };
        }
        </script>
    "####;
    let body = format!(
        r####"
        <style>
          .container {{
            width: min(96vw, 1640px);
            padding: 14px 16px 24px;
          }}
          .editor-workbench {{
            display: grid;
            grid-template-columns: 224px minmax(0, 1fr);
            gap: 14px;
            height: calc(100vh - 138px);
            min-height: 540px;
          }}
          @media (max-width: 960px) {{
            .editor-workbench {{
              grid-template-columns: 1fr;
              height: auto;
            }}
            .outline-sidebar {{
              max-height: 180px;
            }}
          }}
          .outline-sidebar {{
            background: var(--md-sys-color-surface);
            border: 1px solid var(--md-sys-color-outline-variant);
            border-radius: 18px;
            display: flex;
            flex-direction: column;
            overflow: hidden;
          }}
          .outline-header {{
            padding: 12px 16px;
            font-size: 13px;
            font-weight: 700;
            color: var(--md-sys-color-on-surface-variant);
            border-bottom: 1px solid var(--md-sys-color-outline-variant);
            display: flex;
            align-items: center;
            justify-content: space-between;
          }}
          .outline-list {{
            flex: 1;
            overflow-y: auto;
            padding: 8px;
            display: flex;
            flex-direction: column;
            gap: 2px;
          }}
          .toc-item {{
            display: flex;
            align-items: center;
            gap: 6px;
            padding: 6px 8px;
            border-radius: 8px;
            font-size: 12.5px;
            color: var(--md-sys-color-on-surface-variant);
            cursor: pointer;
            text-align: left;
          }}
          .toc-item:hover {{
            background: var(--md-sys-color-secondary-container);
            color: var(--md-sys-color-on-secondary-container);
          }}
          .toc-lvl-badge {{
            font-size: 10px;
            font-weight: 700;
            padding: 1px 4px;
            border-radius: 4px;
            background: var(--md-sys-color-surface-container);
            color: var(--md-sys-color-outline);
            flex-shrink: 0;
          }}
          .toc-text {{
            overflow: hidden;
            text-overflow: ellipsis;
            white-space: nowrap;
          }}

          .editor-main-pane {{
            background: var(--md-sys-color-surface);
            border: 1px solid var(--md-sys-color-outline-variant);
            border-radius: 18px;
            display: flex;
            flex-direction: column;
            overflow: hidden;
          }}
          .md-toolbar {{
            display: flex;
            align-items: center;
            justify-content: space-between;
            flex-wrap: wrap;
            gap: 8px;
            padding: 8px 14px;
            background: var(--md-sys-color-surface-container);
            border-bottom: 1px solid var(--md-sys-color-outline-variant);
          }}
          .tb-group {{
            display: flex;
            align-items: center;
            flex-wrap: wrap;
            gap: 3px;
          }}
          .tb-btn {{
            height: 32px;
            min-width: 32px;
            padding: 0 8px;
            border: none;
            border-radius: 8px;
            background: transparent;
            color: var(--md-sys-color-on-surface-variant);
            font-size: 12.5px;
            font-weight: 600;
            cursor: pointer;
            display: inline-flex;
            align-items: center;
            justify-content: center;
            gap: 5px;
            transition: background 0.15s, color 0.15s;
          }}
          .tb-btn:hover {{
            background: var(--md-sys-color-secondary-container);
            color: var(--md-sys-color-on-secondary-container);
          }}
          .tb-btn svg {{
            width: 17px;
            height: 17px;
            stroke-width: 2;
            flex-shrink: 0;
          }}
          .tb-sep {{
            width: 1px;
            height: 18px;
            background: var(--md-sys-color-outline-variant);
            margin: 0 5px;
          }}
          .view-mode-pills {{
            display: inline-flex;
            padding: 2px;
            border-radius: 999px;
            background: var(--md-sys-color-surface);
            border: 1px solid var(--md-sys-color-outline-variant);
          }}
          .vm-btn {{
            height: 26px;
            padding: 0 11px;
            border: none;
            border-radius: 999px;
            background: transparent;
            color: var(--md-sys-color-on-surface-variant);
            font-size: 12px;
            font-weight: 600;
            cursor: pointer;
          }}
          .vm-btn.active {{
            background: var(--md-sys-color-secondary-container);
            color: var(--md-sys-color-on-secondary-container);
          }}

          .editor-split-body {{
            --split-ratio: 50%;
            flex: 1;
            display: grid;
            grid-template-columns: minmax(180px, var(--split-ratio)) 8px minmax(180px, 1fr);
            min-height: 0;
            overflow: hidden;
          }}
          .editor-split-body.mode-edit {{
            grid-template-columns: 1fr;
          }}
          .editor-split-body.mode-edit .split-resizer,
          .editor-split-body.mode-edit .preview-col {{
            display: none;
          }}
          .editor-split-body.mode-preview {{
            grid-template-columns: 1fr;
          }}
          .editor-split-body.mode-preview .source-col,
          .editor-split-body.mode-preview .split-resizer {{
            display: none;
          }}
          @media (max-width: 960px) {{
            .editor-split-body {{
              grid-template-columns: 1fr;
            }}
            .split-resizer {{
              display: none;
            }}
            .source-col, .preview-col {{
              min-height: 360px;
            }}
          }}

          /* 中间分隔条去除底框，悬停/点击时仅高亮滑动手柄本身 */
          .split-resizer {{
            width: 8px;
            background: transparent;
            border: none;
            cursor: col-resize;
            display: flex;
            align-items: center;
            justify-content: center;
            user-select: none;
            touch-action: none;
          }}
          .split-resizer::after {{
            content: "";
            width: 3px;
            height: 32px;
            border-radius: 999px;
            background: var(--md-sys-color-outline-variant);
            opacity: 0.7;
            transition: background 0.15s, height 0.15s, opacity 0.15s;
          }}
          .split-resizer:hover,
          .split-resizer.dragging {{
            background: transparent;
          }}
          .split-resizer:hover::after,
          .split-resizer.dragging::after {{
            background: var(--md-sys-color-primary);
            height: 48px;
            opacity: 1;
          }}

          /* 去除中间编辑区与右侧预览区滚动条底框，点击/拖动时仅高亮滑块 */
          .unified-md-box,
          .preview-col {{
            scrollbar-width: thin;
            scrollbar-color: hsla(var(--brand-hue), 20%, 60%, 0.25) transparent;
          }}
          .unified-md-box:hover,
          .unified-md-box:active,
          .preview-col:hover,
          .preview-col:active {{
            scrollbar-color: var(--md-sys-color-primary) transparent;
          }}
          .unified-md-box::-webkit-scrollbar,
          .preview-col::-webkit-scrollbar {{
            width: 6px;
            height: 6px;
            background: transparent;
          }}
          .unified-md-box::-webkit-scrollbar-track,
          .preview-col::-webkit-scrollbar-track,
          .unified-md-box::-webkit-scrollbar-corner,
          .preview-col::-webkit-scrollbar-corner,
          .unified-md-box::-webkit-scrollbar-button,
          .preview-col::-webkit-scrollbar-button {{
            background: transparent !important;
            border: none !important;
          }}
          .unified-md-box::-webkit-scrollbar-thumb,
          .preview-col::-webkit-scrollbar-thumb {{
            border-radius: 999px;
            background: hsla(var(--brand-hue), 20%, 60%, 0.24);
            transition: background 0.15s ease;
          }}
          .unified-md-box::-webkit-scrollbar-thumb:hover,
          .preview-col::-webkit-scrollbar-thumb:hover {{
            background: hsla(var(--brand-hue), 35%, 62%, 0.55);
          }}
          .unified-md-box::-webkit-scrollbar-thumb:active,
          .preview-col::-webkit-scrollbar-thumb:active {{
            background: var(--md-sys-color-primary) !important;
          }}

          /* 左侧源码 + 语法高亮镜像叠层（禁止自动折行，行号 1:1 对应） */
          .source-col {{
            display: flex;
            min-height: 0;
            background: var(--md-sys-color-surface);
            overflow: hidden;
          }}
          .line-gutter {{
            width: 46px;
            padding: 18px 8px 34px 4px;
            background: var(--md-sys-color-surface-container);
            border-right: 1px solid var(--md-sys-color-outline-variant);
            color: var(--md-sys-color-outline);
            font-family: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
            font-size: 14px;
            line-height: 1.75;
            text-align: right;
            user-select: none;
            overflow: hidden;
            flex-shrink: 0;
          }}
          .line-num {{
            height: 24.5px;
            padding-right: 2px;
            border-radius: 4px;
          }}
          .line-num.active-line {{
            color: var(--md-sys-color-primary);
            font-weight: 700;
            background: var(--md-sys-color-secondary-container);
          }}

          .editor-stack {{
            position: relative;
            flex: 1;
            min-width: 0;
            height: 100%;
            overflow: hidden;
            background: var(--md-sys-color-surface);
          }}
          .editor-backdrop,
          .unified-md-box {{
            position: absolute;
            inset: 0;
            width: 100%;
            height: 100% !important;
            margin: 0;
            padding: 18px 20px;
            border: none;
            font-family: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
            font-size: 14px;
            line-height: 1.75;
            letter-spacing: 0;
            tab-size: 4;
            white-space: pre;
            word-wrap: normal;
            overflow-wrap: normal;
          }}
          .editor-backdrop {{
            z-index: 1;
            overflow: hidden;
            pointer-events: none;
            color: var(--md-sys-color-on-surface);
            background: transparent;
          }}
          .unified-md-box {{
            z-index: 2;
            overflow-x: auto !important;
            overflow-y: auto !important;
            background: transparent;
            color: transparent;
            caret-color: var(--md-sys-color-primary);
            outline: none;
          }}
          .unified-md-box::selection {{
            background: hsla(var(--brand-hue), 55%, 52%, 0.30);
          }}

          /* Markdown 源码语法高亮配色 */
          .md-syn-fm-delim {{ color: var(--md-sys-color-outline); font-weight: 700; }}
          .md-syn-fm-key   {{ color: #CF8E6D; font-weight: 600; }}
          .md-syn-h        {{ color: #56A8F5; font-weight: 700; }}
          .md-syn-bold     {{ color: #E5C07B; font-weight: 700; }}
          .md-syn-italic   {{ color: #C77DBB; font-style: italic; }}
          .md-syn-code     {{ color: #6AAB73; background: hsla(var(--brand-hue), 20%, 50%, 0.12); border-radius: 4px; }}
          .md-syn-link-txt {{ color: #6FAFBD; text-decoration: underline; }}
          .md-syn-link-url {{ color: var(--md-sys-color-outline); }}
          .md-syn-quote    {{ color: #7A7E85; font-style: italic; }}
          .md-syn-list     {{ color: #CF8E6D; font-weight: 700; }}
          .md-syn-html     {{ color: #E06C75; }}
          .md-syn-fence    {{ color: #B3AE60; font-weight: 600; }}

          /* 可自动修改的波浪下划线 */
          .md-diag-warn {{
            pointer-events: auto;
            text-decoration-line: underline;
            text-decoration-style: wavy;
            text-decoration-color: #F59E0B;
            text-decoration-thickness: 1.5px;
            text-underline-offset: 3px;
            background: rgba(245, 158, 11, 0.12);
            border-radius: 3px;
            cursor: help;
          }}

          /* 仿 IntelliJ IDEA 悬停自动修改浮层卡片 */
          .idea-quickfix-pop {{
            display: none;
            position: fixed;
            z-index: 320;
            min-width: 280px;
            max-width: 460px;
            border-radius: 12px;
            background: #2B2D30;
            color: #DFE1E5;
            border: 1px solid #43454A;
            box-shadow: 0 12px 32px rgba(0, 0, 0, 0.45);
            font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
            font-size: 13px;
            overflow: hidden;
          }}
          .idea-qf-top {{
            padding: 11px 14px;
            display: flex;
            flex-direction: column;
            gap: 8px;
          }}
          .idea-qf-msg {{
            color: #DFE1E5;
            line-height: 1.45;
            font-weight: 500;
          }}
          .idea-qf-actions {{
            display: flex;
            align-items: center;
            gap: 14px;
            flex-wrap: wrap;
          }}
          .idea-qf-fix-btn {{
            border: none;
            background: transparent;
            padding: 0;
            color: #589DF6;
            font-size: 13px;
            font-weight: 600;
            cursor: pointer;
            display: inline-flex;
            align-items: center;
            gap: 6px;
          }}
          .idea-qf-fix-btn:hover {{
            text-decoration: underline;
          }}
          .idea-qf-kbd {{
            font-size: 11.5px;
            color: #868A91;
            font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
          }}
          .idea-qf-bottom {{
            padding: 8px 14px;
            background: #1E1F22;
            border-top: 1px solid #393B40;
            font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
            font-size: 12.5px;
            color: #BCBEC4;
            white-space: nowrap;
            overflow: hidden;
            text-overflow: ellipsis;
          }}

          /* 右侧实时渲染区与输入行高亮（无左侧竖线） */
          .preview-col {{
            overflow-y: auto;
            padding: 18px 24px;
            background: var(--md-sys-color-surface);
          }}
          .preview-block {{
            border-radius: 8px;
            padding: 2px 6px;
            margin: 0 -6px;
            transition: background 0.15s ease;
          }}
          .preview-block.preview-active-block {{
            background: hsla(var(--brand-hue), 38%, 52%, 0.12);
          }}
          .fm-preview-banner {{
            padding: 12px 16px;
            margin-bottom: 14px;
            border-radius: 12px;
            background: var(--md-sys-color-surface-container);
            border: 1px solid var(--md-sys-color-outline-variant);
          }}
          .editor-statusbar {{
            padding: 6px 16px;
            border-top: 1px solid var(--md-sys-color-outline-variant);
            background: var(--md-sys-color-surface-container);
            display: flex;
            align-items: center;
            justify-content: space-between;
            font-size: 12px;
            color: var(--md-sys-color-on-surface-variant);
          }}
          .status-left-group {{
            display: flex;
            align-items: center;
            gap: 12px;
            min-width: 0;
          }}
          .cursor-pos-pill {{
            font-family: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
            font-variant-numeric: tabular-nums;
            font-weight: 600;
            color: var(--md-sys-color-on-surface);
            padding: 2px 8px;
            border-radius: 6px;
            background: var(--md-sys-color-surface);
            border: 1px solid var(--md-sys-color-outline-variant);
            flex-shrink: 0;
          }}
          .diag-count-pill {{
            font-size: 11.5px;
            color: #F59E0B;
            font-weight: 600;
            cursor: pointer;
          }}
        </style>

        <div class="subpage-header" style="margin-bottom:10px;">
          <a href="/logs" class="back-link">← 取消并返回</a>
          <h2 style="font-size:18px;font-weight:700;">{page_heading}</h2>
          <button type="button" id="publishDiaryBtn" class="m3-btn" style="height:36px;padding:0 20px;">发布文章</button>
        </div>

        <div class="editor-workbench">
          <aside class="outline-sidebar">
            <div class="outline-header">
              <span>大纲</span>
              <span id="outlineCount" style="font-size:11px;color:var(--md-sys-color-outline);">0 节</span>
            </div>
            <div id="diaryTocList" class="outline-list">
              <span style="font-size:12px;color:var(--md-sys-color-outline);padding:8px;">输入 # 标题自动生成</span>
            </div>
          </aside>

          <section class="editor-main-pane">
            <div class="md-toolbar">
              <div class="tb-group">
                <button type="button" class="tb-btn" data-prefix="# " title="一级标题">H1</button>
                <button type="button" class="tb-btn" data-prefix="## " title="二级标题">H2</button>
                <button type="button" class="tb-btn" data-prefix="### " title="三级标题">H3</button>
                <span class="tb-sep"></span>
                <button type="button" class="tb-btn" data-wrap="**" title="加粗">
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"><path d="M6 4h8a4 4 0 0 1 4 4 4 4 0 0 1-4 4H6z"/><path d="M6 12h9a4 4 0 0 1 4 4 4 4 0 0 1-4 4H6z"/></svg>
                </button>
                <button type="button" class="tb-btn" data-wrap="*" title="斜体">
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"><line x1="19" y1="4" x2="10" y2="4"/><line x1="14" y1="20" x2="5" y2="20"/><line x1="15" y1="4" x2="9" y2="20"/></svg>
                </button>
                <button type="button" class="tb-btn" data-wrap="~~" title="删除线">
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"><path d="M16 4H9a3 3 0 0 0-2.83 4"/><path d="M14 12a4 4 0 0 1 0 8H6"/><line x1="4" y1="12" x2="20" y2="12"/></svg>
                </button>
                <button type="button" class="tb-btn" data-wrap="`" title="行内代码">
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"><polyline points="16 18 22 12 16 6"/><polyline points="8 6 2 12 8 18"/></svg>
                </button>
                <span class="tb-sep"></span>
                <button type="button" class="tb-btn" data-tpl="[链接文字](https://)" title="插入链接">
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"><path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71"/><path d="M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71"/></svg>
                </button>
                <button type="button" class="tb-btn" data-prefix="- " title="无序列表">
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"><line x1="8" y1="6" x2="21" y2="6"/><line x1="8" y1="12" x2="21" y2="12"/><line x1="8" y1="18" x2="21" y2="18"/><line x1="3" y1="6" x2="3.01" y2="6"/><line x1="3" y1="12" x2="3.01" y2="12"/><line x1="3" y1="18" x2="3.01" y2="18"/></svg>
                </button>
                <button type="button" class="tb-btn" data-prefix="> " title="引用">
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"><path d="M3 21c3 0 7-1 7-8V5c0-1.25-.756-2.017-2-2H4c-1.25 0-2 .75-2 1.972V11c0 1.25.75 2 2 2 1 0 1 0 1 1v1c0 1-1 2-2 2s-1 .008-1 1.031V20c0 1 0 1 1 1z"/><path d="M15 21c3 0 7-1 7-8V5c0-1.25-.757-2.017-2-2h-4c-1.25 0-2 .75-2 1.972V11c0 1.25.75 2 2 2h.75c0 2.25.25 4-2.75 4v3c0 1 0 1 1 1z"/></svg>
                </button>
                <button type="button" class="tb-btn" data-tpl="&#10;```rust&#10;&#10;```&#10;" title="代码块">
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="16" rx="3"/><polyline points="9 9 6 12 9 15"/><polyline points="15 9 18 12 15 15"/></svg>
                  <span>代码块</span>
                </button>
                <button type="button" class="tb-btn" data-tpl="&#10;| 列1 | 列2 |&#10;| --- | --- |&#10;| 内容 | 内容 |&#10;" title="插入表格">
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="18" height="18" rx="2"/><line x1="3" y1="9" x2="21" y2="9"/><line x1="3" y1="15" x2="21" y2="15"/><line x1="12" y1="3" x2="12" y2="21"/></svg>
                  <span>表格</span>
                </button>
                <span class="tb-sep"></span>
                <button type="button" id="diaryAddBtn" class="tb-btn" title="插入图片到光标处">
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="18" height="18" rx="2"/><circle cx="8.5" cy="8.5" r="1.5"/><polyline points="21 15 16 10 5 21"/></svg>
                  <span>插图</span>
                </button>
                <input id="diaryFiles" type="file" accept="image/*,video/*,.heic,.heif,.avif,.jxl,.mkv" multiple hidden>
              </div>

              <div class="view-mode-pills">
                <button type="button" class="vm-btn active" data-mode="split">双栏对照</button>
                <button type="button" class="vm-btn" data-mode="edit">仅编辑</button>
                <button type="button" class="vm-btn" data-mode="preview">仅预览</button>
              </div>
            </div>

            <div id="editorSplitBody" class="editor-split-body">
              <div class="source-col">
                <div id="lineGutter" class="line-gutter" aria-hidden="true"></div>
                <div class="editor-stack">
                  <pre id="editorBackdrop" class="editor-backdrop" aria-hidden="true"></pre>
                  <textarea id="diaryTextarea" class="unified-md-box" spellcheck="false" placeholder="---&#10;title: 文章标题&#10;tags: [标签1, 标签2]&#10;description: 列表页展示的简介&#10;---&#10;&#10;# 正文开始...">{init_md}</textarea>
                </div>
              </div>
              <div id="splitResizer" class="split-resizer" title="左右拖动调节编辑区与预览区比例"></div>
              <div id="diaryLivePreview" class="preview-col md-rich-body"></div>
            </div>

            <div class="editor-statusbar">
              <div class="status-left-group">
                <span id="cursorPosLabel" class="cursor-pos-pill" title="当前光标位置（行:列）">1:1</span>
                <span id="diagSummaryBtn" class="diag-count-pill" style="display:none;" title="点击跳转到下一处可优化建议"></span>
                <div id="diaryPreview" style="display:flex;align-items:center;gap:6px;overflow-x:auto;"></div>
              </div>
              <span id="wordCountLabel">0 字</span>
            </div>
          </section>
        </div>

        <!-- 仿 IDEA 自动修改建议悬浮卡片 -->
        <div id="ideaQuickFixPop" class="idea-quickfix-pop">
          <div class="idea-qf-top">
            <div id="ideaQfMsg" class="idea-qf-msg"></div>
            <div class="idea-qf-actions">
              <button type="button" id="ideaQfApplyBtn" class="idea-qf-fix-btn">
                <span id="ideaQfActionLabel"></span>
                <span class="idea-qf-kbd">⌥⇧⏎</span>
              </button>
              <button type="button" id="ideaQfFixAllBtn" class="idea-qf-fix-btn" style="font-weight:500;">
                全部自动修复 <span class="idea-qf-kbd">⌥⏎</span>
              </button>
            </div>
          </div>
          <div id="ideaQfPreview" class="idea-qf-bottom"></div>
        </div>

        {helper_js}
        <script>
        (() => {{
          const ta = document.getElementById('diaryTextarea');
          const backdropEl = document.getElementById('editorBackdrop');
          const gutterEl = document.getElementById('lineGutter');
          const previewEl = document.getElementById('diaryLivePreview');
          const tocEl = document.getElementById('diaryTocList');
          const outlineCountEl = document.getElementById('outlineCount');
          const wordCountEl = document.getElementById('wordCountLabel');
          const cursorPosEl = document.getElementById('cursorPosLabel');
          const diagSummaryBtn = document.getElementById('diagSummaryBtn');
          const splitBody = document.getElementById('editorSplitBody');
          const resizerEl = document.getElementById('splitResizer');

          const qfPop = document.getElementById('ideaQuickFixPop');
          const qfMsg = document.getElementById('ideaQfMsg');
          const qfActionLabel = document.getElementById('ideaQfActionLabel');
          const qfApplyBtn = document.getElementById('ideaQfApplyBtn');
          const qfFixAllBtn = document.getElementById('ideaQfFixAllBtn');
          const qfPreview = document.getElementById('ideaQfPreview');

          const localImageMap = {{}};
          let currentDiags = [];
          let activeDiag = null;
          let hidePopTimer = null;

          // 1. 中间拖拽调节左右比例
          let isDraggingSplit = false;
          resizerEl.addEventListener('pointerdown', (e) => {{
            isDraggingSplit = true;
            resizerEl.classList.add('dragging');
            resizerEl.setPointerCapture(e.pointerId);
          }});
          resizerEl.addEventListener('pointermove', (e) => {{
            if (!isDraggingSplit) return;
            const rect = splitBody.getBoundingClientRect();
            const pct = Math.min(80, Math.max(20, ((e.clientX - rect.left) / rect.width) * 100));
            splitBody.style.setProperty('--split-ratio', pct.toFixed(1) + '%');
          }});
          const stopDragSplit = () => {{
            if (!isDraggingSplit) return;
            isDraggingSplit = false;
            resizerEl.classList.remove('dragging');
          }};
          resizerEl.addEventListener('pointerup', stopDragSplit);
          resizerEl.addEventListener('pointercancel', stopDragSplit);

          // 2. 视图模式切换
          document.querySelectorAll('.vm-btn').forEach((btn) => {{
            btn.addEventListener('click', () => {{
              document.querySelectorAll('.vm-btn').forEach((b) => b.classList.remove('active'));
              btn.classList.add('active');
              splitBody.className = 'editor-split-body' + (btn.dataset.mode === 'split' ? '' : ' mode-' + btn.dataset.mode);
            }});
          }});

          // 3. 工具栏快捷插入
          document.querySelectorAll('.tb-btn[data-wrap], .tb-btn[data-prefix], .tb-btn[data-tpl]').forEach((btn) => {{
            btn.addEventListener('click', () => {{
              const start = ta.selectionStart ?? ta.value.length;
              const end = ta.selectionEnd ?? ta.value.length;
              const selected = ta.value.slice(start, end);
              let insertText = '';
              let cursorOffset = 0;

              if (btn.dataset.wrap) {{
                const w = btn.dataset.wrap;
                insertText = w + (selected || '文本') + w;
                cursorOffset = selected ? insertText.length : w.length;
              }} else if (btn.dataset.prefix) {{
                const p = btn.dataset.prefix;
                insertText = p + selected;
                cursorOffset = insertText.length;
              }} else if (btn.dataset.tpl) {{
                insertText = btn.dataset.tpl;
                cursorOffset = insertText.length;
              }}

              ta.value = ta.value.slice(0, start) + insertText + ta.value.slice(end);
              ta.focus();
              ta.setSelectionRange(start + cursorOffset, start + cursorOffset);
              syncAll(true);
            }});
          }});

          // 4. 源码滚动同步行号槽 + 高亮镜像层 + 右侧预览区
          let scrollSyncLock = false;
          ta.addEventListener('scroll', () => {{
            gutterEl.scrollTop = ta.scrollTop;
            backdropEl.scrollTop = ta.scrollTop;
            backdropEl.scrollLeft = ta.scrollLeft;
            hideQuickFixPop();

            if (scrollSyncLock) return;
            const maxTa = ta.scrollHeight - ta.clientHeight;
            const maxPv = previewEl.scrollHeight - previewEl.clientHeight;
            if (maxTa > 0 && maxPv > 0) {{
              scrollSyncLock = true;
              previewEl.scrollTop = (ta.scrollTop / maxTa) * maxPv;
              requestAnimationFrame(() => {{ scrollSyncLock = false; }});
            }}
          }});

          previewEl.addEventListener('scroll', () => {{
            if (scrollSyncLock) return;
            const maxTa = ta.scrollHeight - ta.clientHeight;
            const maxPv = previewEl.scrollHeight - previewEl.clientHeight;
            if (maxTa > 0 && maxPv > 0) {{
              scrollSyncLock = true;
              ta.scrollTop = (previewEl.scrollTop / maxPv) * maxTa;
              gutterEl.scrollTop = ta.scrollTop;
              backdropEl.scrollTop = ta.scrollTop;
              requestAnimationFrame(() => {{ scrollSyncLock = false; }});
            }}
          }});

          // 5. 计算光标 行:列
          function updateCursorPos() {{
            const pos = ta.selectionStart ?? 0;
            const before = ta.value.slice(0, pos);
            const parts = before.split('\n');
            const line = parts.length;
            const col = parts[parts.length - 1].length + 1;
            if (cursorPosEl) {{
              cursorPosEl.textContent = `${{line}}:${{col}}`;
            }}
            return line - 1;
          }}

          // 6. 调用专用 markdownlint 检查库进行标准 Markdown 语法与格式检查
          function collectMarkdownDiagnostics(rawVal, lines, bodyStartLine) {{
            const lintFn = window.markdownlint?.sync || window.markdownlint?.default?.sync;
            if (!lintFn) return [];
            if (!window.markdownlint) return [];

            const lineOffsets = [];
            let acc = 0;
            for (const l of lines) {{
              lineOffsets.push(acc);
              acc += l.length + 1;
            }}

            let results = [];
            try {{
              const out = lintFn({{
                strings: {{ doc: rawVal }},
                config: {{
                  default: true,
                  MD013: false,
                  MD033: false,
                  MD041: false
                }}
              }});
              results = out.doc || [];
            }} catch (_) {{
              return [];
            }}

            const diags = [];
            for (const err of results) {{
              const lineIdx = err.lineNumber - 1;
              if (lineIdx < bodyStartLine || lineIdx >= lines.length) continue;

              const lineText = lines[lineIdx];
              const lineStart = lineOffsets[lineIdx];
              const ruleCode = err.ruleNames ? err.ruleNames[0] : 'MD';
              const desc = err.ruleDescription || 'Markdown 语法规范建议';
              const detail = err.errorDetail ? `（${{err.errorDetail}}）` : '';

              if (err.fixInfo) {{
                const fixLineIdx = (err.fixInfo.lineNumber || err.lineNumber) - 1;
                if (fixLineIdx < 0 || fixLineIdx >= lines.length) continue;
                const targetLine = lines[fixLineIdx];
                const targetLineStart = lineOffsets[fixLineIdx];

                const col0 = Math.max(0, (err.fixInfo.editColumn || 1) - 1);
                const delCount = err.fixInfo.deleteCount || 0;
                const insText = err.fixInfo.insertText || '';

                let start, end, replacement, previewText;
                if (delCount === -1) {{
                  start = targetLineStart;
                  end = Math.min(rawVal.length, targetLineStart + targetLine.length + 1);
                  replacement = '';
                  previewText = '(移除冗余空行)';
                }} else {{
                  start = targetLineStart + col0;
                  end = delCount > 0
                    ? Math.min(targetLineStart + targetLine.length, start + delCount)
                    : Math.min(targetLineStart + targetLine.length, start + 1);
                  const originalSlice = rawVal.slice(start, end);
                  replacement = delCount > 0 ? insText : (insText + originalSlice);
                  previewText = targetLine.slice(0, col0) + replacement + targetLine.slice(col0 + (end - start));
                }}

                diags.push({{
                  start,
                  end: Math.max(start + 1, end),
                  message: `[${{ruleCode}}] ${{desc}}${{detail}}`,
                  actionLabel: `应用 ${{ruleCode}} 自动修复`,
                  replacement,
                  previewText: previewText.trim() || '(应用修复)'
                }});
              }} else if (err.errorRange) {{
                const [col1, len] = err.errorRange;
                const start = lineStart + Math.max(0, col1 - 1);
                const end = Math.min(lineStart + lineText.length, start + Math.max(1, len));
                diags.push({{
                  start,
                  end,
                  message: `[${{ruleCode}}] ${{desc}}${{detail}}`,
                  actionLabel: `定位到 ${{ruleCode}} 问题处`,
                  replacement: rawVal.slice(start, end),
                  previewText: lineText
                }});
              }}
            }}

            diags.sort((a, b) => a.start - b.start);
            return diags;
          }}

          // 7. 源码单行词法着色
          function highlightMarkdownLine(line, lineIdx, bodyStartLine, inFence) {{
            if (bodyStartLine > 0 && lineIdx < bodyStartLine) {{
              if (line.trim() === '---') {{
                return `<span class="md-syn-fm-delim">${{escHtml(line)}}</span>`;
              }}
              const colon = line.indexOf(':');
              if (colon !== -1) {{
                const k = line.slice(0, colon);
                const rest = line.slice(colon);
                return `<span class="md-syn-fm-key">${{escHtml(k)}}</span><span class="md-syn-str">${{escHtml(rest)}}</span>`;
              }}
              return `<span class="md-syn-fm-key">${{escHtml(line)}}</span>`;
            }}

            if (line.trim().startsWith('```')) {{
              return `<span class="md-syn-fence">${{escHtml(line)}}</span>`;
            }}
            if (inFence) {{
              return escHtml(line);
            }}

            if (/^#{{1,6}}\s+/.test(line)) {{
              return `<span class="md-syn-h">${{escHtml(line)}}</span>`;
            }}
            if (/^>\s*/.test(line)) {{
              return `<span class="md-syn-quote">${{escHtml(line)}}</span>`;
            }}

            let s = escHtml(line);
            s = s.replace(/^(\s*(?:[-*+]|\d+\.)\s+)/, '<span class="md-syn-list">$1</span>');
            s = s.replace(/(&lt;\/?[a-zA-Z0-9-]+(?:\s[^&]*?)?\/?&gt;)/g, '<span class="md-syn-html">$1</span>');
            s = s.replace(/(`[^`]+`)/g, '<span class="md-syn-code">$1</span>');
            s = s.replace(/(\*\*[^*]+\*\*)/g, '<span class="md-syn-bold">$1</span>');
            s = s.replace(/(\*[^*\s][^*]*\*)/g, '<span class="md-syn-italic">$1</span>');
            s = s.replace(/(!?\[[^\]]*\])(\([^)]*\))/g, '<span class="md-syn-link-txt">$1</span><span class="md-syn-link-url">$2</span>');
            return s;
          }}

          // 8. 渲染底层高亮镜像层（含多语言代码块与波浪线标记）
          function renderBackdrop(rawVal, lines, bodyStartLine, diags) {{
            const outLines = [];
            let offset = 0;
            let inFence = false;
            let fenceLang = '';
            let fenceLines = [];
            let fenceStartOffset = 0;

            function flushFence() {{
              const rawBlock = fenceLines.join('\n');
              const highlighted = highlightCodeBlock(rawBlock, fenceLang);
              const blockDiags = diags.filter((d) => d.start >= fenceStartOffset && d.end <= fenceStartOffset + rawBlock.length);
              if (!blockDiags.length) {{
                outLines.push(highlighted);
              }} else {{
                outLines.push(renderLineWithDiags(rawBlock, fenceStartOffset, blockDiags, (seg) => escHtml(seg)));
              }}
              fenceLines = [];
            }}

            lines.forEach((line, idx) => {{
              const lineStart = offset;
              offset += line.length + 1;
              const trimmed = line.trim();

              if (trimmed.startsWith('```')) {{
                if (!inFence) {{
                  inFence = true;
                  fenceLang = trimmed.slice(3).trim();
                  fenceStartOffset = offset;
                  const lineDiags = diags.filter((d) => d.start >= lineStart && d.end <= lineStart + line.length);
                  outLines.push(
                    lineDiags.length
                      ? renderLineWithDiags(line, lineStart, lineDiags, (seg) => `<span class="md-syn-fence">${{escHtml(seg)}}</span>`)
                      : highlightMarkdownLine(line, idx, bodyStartLine, false)
                  );
                }} else {{
                  flushFence();
                  inFence = false;
                  fenceLang = '';
                  outLines.push(highlightMarkdownLine(line, idx, bodyStartLine, false));
                }}
                return;
              }}

              if (inFence) {{
                fenceLines.push(line);
                return;
              }}

              const lineDiags = diags.filter((d) => d.start >= lineStart && d.end <= lineStart + line.length);
              if (!lineDiags.length) {{
                outLines.push(highlightMarkdownLine(line, idx, bodyStartLine, false));
              }} else {{
                outLines.push(
                  renderLineWithDiags(line, lineStart, lineDiags, (seg) =>
                    highlightMarkdownLine(seg, idx, bodyStartLine, false)
                  )
                );
              }}
            }});

            if (inFence && fenceLines.length) {{
              flushFence();
            }}

            backdropEl.innerHTML = outLines.join('\n') + '\n';
            backdropEl.scrollTop = ta.scrollTop;
            backdropEl.scrollLeft = ta.scrollLeft;
          }}

          function renderLineWithDiags(text, baseOffset, lineDiags, stylerFn) {{
            let cursor = 0;
            let html = '';
            for (const d of lineDiags) {{
              const relS = Math.max(0, d.start - baseOffset);
              const relE = Math.min(text.length, d.end - baseOffset);
              if (relS > cursor) {{
                html += stylerFn(text.slice(cursor, relS));
              }}
              const badChunk = text.slice(relS, relE);
              html += `<span class="md-diag-warn" data-diag-start="${{d.start}}">${{escHtml(badChunk)}}</span>`;
              cursor = relE;
            }}
            if (cursor < text.length) {{
              html += stylerFn(text.slice(cursor));
            }}
            return html;
          }}

          // 9. IDEA 风格悬浮卡片显示与一键替换
          function showQuickFixPop(diag, anchorRect) {{
            clearTimeout(hidePopTimer);
            activeDiag = diag;
            qfMsg.textContent = diag.message;
            qfActionLabel.textContent = diag.actionLabel;
            qfPreview.textContent = diag.previewText;

            qfPop.style.display = 'block';
            const popW = qfPop.offsetWidth || 320;
            const popH = qfPop.offsetHeight || 96;
            let left = Math.min(window.innerWidth - popW - 12, Math.max(12, anchorRect.left));
            let top = anchorRect.bottom + 6;
            if (top + popH > window.innerHeight - 12) {{
              top = Math.max(12, anchorRect.top - popH - 6);
            }}
            qfPop.style.left = left + 'px';
            qfPop.style.top = top + 'px';
          }}

          function hideQuickFixPop() {{
            activeDiag = null;
            qfPop.style.display = 'none';
          }}

          function applySingleDiag(diag) {{
            if (!diag) return;
            const val = ta.value;
            ta.value = val.slice(0, diag.start) + diag.replacement + val.slice(diag.end);
            const nextPos = diag.start + diag.replacement.length;
            ta.focus();
            ta.setSelectionRange(nextPos, nextPos);
            hideQuickFixPop();
            syncAll(true);
          }}

          function applyAllDiags() {{
            if (!currentDiags.length) return;
            let val = ta.value;
            const sortedDesc = [...currentDiags].sort((a, b) => b.start - a.start);
            for (const d of sortedDesc) {{
              val = val.slice(0, d.start) + d.replacement + val.slice(d.end);
            }}
            ta.value = val;
            ta.focus();
            hideQuickFixPop();
            syncAll(true);
          }}

          qfApplyBtn.addEventListener('click', () => applySingleDiag(activeDiag));
          qfFixAllBtn.addEventListener('click', applyAllDiags);
          qfPop.addEventListener('mouseenter', () => clearTimeout(hidePopTimer));
          qfPop.addEventListener('mouseleave', () => {{
            hidePopTimer = setTimeout(hideQuickFixPop, 220);
          }});

          ta.addEventListener('mousemove', (e) => {{
            const hits = document.elementsFromPoint(e.clientX, e.clientY);
            const warnEl = hits.find((el) => el.classList && el.classList.contains('md-diag-warn'));
            if (warnEl) {{
              const startPos = Number(warnEl.dataset.diagStart);
              const found = currentDiags.find((d) => d.start === startPos);
              if (found) {{
                showQuickFixPop(found, warnEl.getBoundingClientRect());
                return;
              }}
            }}
            if (qfPop.style.display === 'block') {{
              clearTimeout(hidePopTimer);
              hidePopTimer = setTimeout(hideQuickFixPop, 240);
            }}
          }});

          ta.addEventListener('mouseleave', () => {{
            clearTimeout(hidePopTimer);
            hidePopTimer = setTimeout(hideQuickFixPop, 260);
          }});

          ta.addEventListener('keydown', (e) => {{
            if (e.altKey && e.key === 'Enter') {{
              e.preventDefault();
              if (e.shiftKey) {{
                const pos = ta.selectionStart ?? 0;
                const hit = currentDiags.find((d) => pos >= d.start && pos <= d.end) || activeDiag || currentDiags[0];
                if (hit) applySingleDiag(hit);
              }} else {{
                applyAllDiags();
              }}
            }}
          }});

          if (diagSummaryBtn) {{
            diagSummaryBtn.addEventListener('click', () => {{
              if (!currentDiags.length) return;
              const pos = ta.selectionStart ?? 0;
              const next = currentDiags.find((d) => d.start > pos) || currentDiags[0];
              ta.focus();
              ta.setSelectionRange(next.start, next.end);
              const lineIdx = updateCursorPos();
              const ratio = lineIdx / Math.max(ta.value.split('\n').length, 1);
              ta.scrollTop = Math.max(0, ratio * ta.scrollHeight - 100);
              gutterEl.scrollTop = ta.scrollTop;
              backdropEl.scrollTop = ta.scrollTop;
              updateHighlightOnly(lineIdx);
            }});
          }}

          const commaSplitRe = new RegExp('[,，]');
          const quoteTrimRe = new RegExp('^["\']' + '|' + '["\']$', 'g');
          const bracketTrimRe = new RegExp('^\\[' + '|' + '\\]$', 'g');
          const tableSepRe = new RegExp('^\\|?[\\s:-]+\\|[\\s|:-]+\\|?$');

          function parseYamlRange(lines) {{
            if (lines.length < 3 || lines[0].trim() !== '---') {{
              return {{ meta: null, bodyStartLine: 0 }};
            }}
            let endIdx = -1;
            for (let i = 1; i < lines.length; i++) {{
              if (lines[i].trim() === '---') {{
                endIdx = i;
                break;
              }}
            }}
            if (endIdx === -1) return {{ meta: null, bodyStartLine: 0 }};

            const meta = {{ title: '', description: '', tags: [] }};
            for (let i = 1; i < endIdx; i++) {{
              const line = lines[i];
              const idx = line.indexOf(':');
              if (idx === -1) continue;
              const k = line.slice(0, idx).trim();
              const v = line.slice(idx + 1).trim().replace(quoteTrimRe, '');
              if (k === 'title') meta.title = v;
              if (k === 'description' || k === 'summary') meta.description = v;
              if (k === 'tags') {{
                meta.tags = v
                  .replace(bracketTrimRe, '')
                  .split(commaSplitRe)
                  .map((s) => s.trim().replace(quoteTrimRe, ''))
                  .filter(Boolean);
              }}
            }}
            return {{ meta, bodyStartLine: endIdx + 1 }};
          }}

          let lastRenderedSource = null;

          function updateHighlightOnly(activeLine) {{
            const numNodes = gutterEl.children;
            for (let i = 0; i < numNodes.length; i++) {{
              numNodes[i].classList.toggle('active-line', i === activeLine);
            }}

            let activeBlock = null;
            previewEl.querySelectorAll('.preview-block').forEach((blk) => {{
              const s = Number(blk.dataset.lineStart);
              const e = Number(blk.dataset.lineEnd);
              const hit = activeLine >= s && activeLine <= e;
              blk.classList.toggle('preview-active-block', hit);
              if (hit) activeBlock = blk;
            }});

            if (activeBlock) {{
              const pvRect = previewEl.getBoundingClientRect();
              const bkRect = activeBlock.getBoundingClientRect();
              if (bkRect.top < pvRect.top + 24 || bkRect.bottom > pvRect.bottom - 24) {{
                activeBlock.scrollIntoView({{ block: 'nearest', behavior: 'smooth' }});
              }}
            }}
          }}

          function syncAll(forceRerender) {{
            const rawVal = ta.value;
            const activeLine = updateCursorPos();

            if (!forceRerender && rawVal === lastRenderedSource) {{
              updateHighlightOnly(activeLine);
              return;
            }}
            lastRenderedSource = rawVal;

            const lines = rawVal.split('\n');
            const charCount = rawVal.replace(/\s/g, '').length;
            wordCountEl.textContent = charCount.toLocaleString() + ' 字';

            gutterEl.innerHTML = lines
              .map((_, idx) => `<div class="line-num${{idx === activeLine ? ' active-line' : ''}}">${{idx + 1}}</div>`)
              .join('');
            gutterEl.scrollTop = ta.scrollTop;

            const {{ meta, bodyStartLine }} = parseYamlRange(lines);

            currentDiags = collectMarkdownDiagnostics(rawVal, lines, bodyStartLine);
            if (diagSummaryBtn) {{
              if (currentDiags.length > 0) {{
                diagSummaryBtn.style.display = 'inline-block';
                diagSummaryBtn.textContent = `⚠ ${{currentDiags.length}} 处可优化`;
              }} else {{
                diagSummaryBtn.style.display = 'none';
              }}
            }}
            renderBackdrop(rawVal, lines, bodyStartLine, currentDiags);

            tocEl.innerHTML = '';
            let headingCount = 0;
            let charOffset = 0;
            let inFence = false;

            lines.forEach((line, idx) => {{
              const lineStart = charOffset;
              charOffset += line.length + 1;
              if (idx < bodyStartLine) return;
              const t = line.trim();
              if (t.startsWith('```')) {{ inFence = !inFence; return; }}
              if (inFence) return;

              const m = line.match(/^(#{{1,3}})\s+(.+)$/);
              if (m) {{
                headingCount++;
                const level = m[1].length;
                const item = document.createElement('div');
                item.className = 'toc-item';
                item.style.paddingLeft = (6 + (level - 1) * 12) + 'px';
                item.innerHTML = `<span class="toc-lvl-badge">H${{level}}</span><span class="toc-text">${{escHtml(m[2])}}</span>`;
                item.onclick = () => {{
                  ta.focus();
                  ta.setSelectionRange(lineStart, lineStart + line.length);
                  const ratio = idx / Math.max(lines.length, 1);
                  ta.scrollTop = ratio * ta.scrollHeight - 80;
                  gutterEl.scrollTop = ta.scrollTop;
                  backdropEl.scrollTop = ta.scrollTop;
                  updateCursorPos();
                  updateHighlightOnly(idx);
                }};
                tocEl.appendChild(item);
              }}
            }});

            outlineCountEl.textContent = headingCount + ' 节';
            if (headingCount === 0) {{
              tocEl.innerHTML = '<span style="font-size:12px;color:var(--md-sys-color-outline);padding:8px;">输入 # 标题自动生成</span>';
            }}

            if (!rawVal.trim()) {{
              previewEl.innerHTML = '<span style="font-size:13px;color:var(--md-sys-color-outline);">右侧实时预览区（支持 YAML Front Matter、表格、徽章、代码块）</span>';
              return;
            }}

            const parts = [];
            if (meta && (meta.title || meta.description || meta.tags.length)) {{
              const tagsBadges = meta.tags.map((t) => `<span class="log-tag-pill">${{escHtml(t)}}</span>`).join(' ');
              parts.push(
                `<div class="preview-block fm-preview-banner" data-line-start="0" data-line-end="${{Math.max(0, bodyStartLine - 1)}}">
                  ${{meta.title ? `<div style="font-size:20px;font-weight:800;margin-bottom:4px;">${{escHtml(meta.title)}}</div>` : ''}}
                  ${{meta.description ? `<div style="font-size:13px;color:var(--md-sys-color-on-surface-variant);margin-bottom:8px;">${{escHtml(meta.description)}}</div>` : ''}}
                  ${{tagsBadges ? `<div style="display:flex;flex-wrap:wrap;gap:6px;">${{tagsBadges}}</div>` : ''}}
                </div>`
              );
            }}

            let i = bodyStartLine;
            while (i < lines.length) {{
              const t = lines[i].trim();

              if (t.startsWith('```')) {{
                let endIdx = i + 1;
                while (endIdx < lines.length && !lines[endIdx].trim().startsWith('```')) {{
                  endIdx++;
                }}
                const blockEnd = Math.min(endIdx, lines.length - 1);
                const html = renderMarkdownFull(lines.slice(i, blockEnd + 1).join('\n'), localImageMap);
                parts.push(`<div class="preview-block" data-line-start="${{i}}" data-line-end="${{blockEnd}}">${{html}}</div>`);
                i = blockEnd + 1;
                continue;
              }}

              if (t.startsWith('|') && i + 1 < lines.length && tableSepRe.test(lines[i + 1].trim())) {{
                let tblEnd = i + 2;
                while (tblEnd < lines.length && lines[tblEnd].trim().startsWith('|')) {{
                  tblEnd++;
                }}
                const blockEnd = tblEnd - 1;
                const html = renderMarkdownFull(lines.slice(i, tblEnd).join('\n'), localImageMap);
                parts.push(`<div class="preview-block" data-line-start="${{i}}" data-line-end="${{blockEnd}}">${{html}}</div>`);
                i = tblEnd;
                continue;
              }}

              const htmlOpenMatch = t.match(/^<(div|section|article|aside|header|footer|nav|main|details|summary|table|figure|figcaption|center|style|svg|blockquote|pre|ul|ol|dl|form|iframe|video|audio)\b/i);
              if (htmlOpenMatch) {{
                const tagName = htmlOpenMatch[1].toLowerCase();
                const openRe = new RegExp(`<${{tagName}}\\\\b(?![^>]*\\\\/>)`, 'gi');
                const closeRe = new RegExp(`<\\\\/${{tagName}}\\\\s*>`, 'gi');
                const countBal = (ln) => ((ln.match(openRe) || []).length - (ln.match(closeRe) || []).length);
                let depth = countBal(lines[i]);
                let closeIdx = i;
                while (depth > 0 && closeIdx + 1 < lines.length) {{
                  closeIdx++;
                  depth += countBal(lines[closeIdx]);
                }}
                const html = renderMarkdownFull(lines.slice(i, closeIdx + 1).join('\n'), localImageMap);
                parts.push(`<div class="preview-block" data-line-start="${{i}}" data-line-end="${{closeIdx}}">${{html}}</div>`);
                i = closeIdx + 1;
                continue;
              }}

              const html = renderMarkdownFull(lines[i], localImageMap);
              parts.push(`<div class="preview-block" data-line-start="${{i}}" data-line-end="${{i}}">${{html}}</div>`);
              i++;
            }}

            previewEl.innerHTML = parts.join('');
            updateHighlightOnly(activeLine);
          }}

          ['input', 'click', 'keyup', 'select'].forEach((evt) => {{
            ta.addEventListener(evt, () => syncAll(evt === 'input'));
          }});

          const diaryStore = createCircleImageStore('diaryAddBtn', 'diaryFiles', 'diaryPreview', (info) => {{
            const cleanAlt = info.name.replace(/\.[^.]+$/, '');
            let tag = '';
            if (info.isVideo) {{
              tag = `<video src="${{info.base64}}" controls style="max-width:100%;border-radius:12px;"></video>`;
            }} else {{
              const fname = `${{info.index}}.jpg`;
              localImageMap[fname] = info.base64;
              tag = `<img src="${{fname}}" alt="${{cleanAlt}}" />`;
            }}

            const start = ta.selectionStart ?? ta.value.length;
            const end = ta.selectionEnd ?? ta.value.length;
            ta.value = ta.value.slice(0, start) + tag + ta.value.slice(end);
            ta.focus();
            ta.setSelectionRange(start + tag.length, start + tag.length);
            syncAll(true);
          }});

          diaryStore.loadExisting({init_imgs_json});
          syncAll(true);

          const btn = document.getElementById('publishDiaryBtn');
          btn.onclick = async () => {{
            const markdown = ta.value;
            if (!markdown.trim()) return alert('请输入日志内容');

            const lines = markdown.split('\n');
            const {{ meta, bodyStartLine }} = parseYamlRange(lines);
            const fallbackLine = lines.slice(bodyStartLine).map((l) => l.trim()).find((l) => l.length > 0 && !l.startsWith('<')) || '无题日志';
            const title = (meta && meta.title) ? meta.title : (fallbackLine.replace(/^#+\s*/, '').slice(0, 60) || '无题日志');

            btn.disabled = true;
            try {{
              const images = diaryStore.getBase64List();
              const res = await fetch('{api_url}', {{
                method: '{api_method}',
                headers: {{ 'Content-Type': 'application/json' }},
                body: JSON.stringify({{ title, markdown, images }})
              }});
              if (res.ok) {{
                window.location.href = '/logs';
              }} else {{
                alert(await res.text());
              }}
            }} finally {{
              btn.disabled = false;
            }}
          }};
        }})();
        </script>
        "####
    );

    m3_shell(page_heading, blog_title, action_btn, &body)
}

/// 10. 全屏相册创建与加图页面（含相册简介 + 圆形 + 号选图）`/edit/albums`
pub async fn edit_albums_page(State(state): State<AppState>, headers: HeaderMap) -> Html<String> {
    let zone = load_zone_setting().await;
    let blog_title = zone.display_blog_name();
    if !is_owner_logged_in(&state, &headers).await {
        return forbidden_edit_page(blog_title);
    }
    let action_btn = user_action_btn(&state, &headers).await;
    let helper_js = shared_image_picker_script();

    let albums = content_db::list_all_albums(&state.content_pool).await;
    let album_options: String = if albums.is_empty() {
        r####"<option value="">暂无已有相册，请先创建新相册</option>"####.to_string()
    } else {
        albums
            .iter()
            .map(|a| {
                format!(
                    r####"<option value="{}">{}（当前 {} 张）</option>"####,
                    a.id,
                    escape_html(&a.album_name),
                    a.image_count
                )
            })
            .collect()
    };

    let body = format!(
        r####"
        <div class="subpage-header">
          <a href="/albums" class="back-link">← 取消并返回</a>
          <h2 style="font-size:18px;font-weight:700;">相册管理</h2>
          <span style="width:72px;"></span>
        </div>

        <section class="m3-card" style="padding:24px;">
          <div class="m3-segmented-track">
            <button type="button" id="tabNewAlbum" class="m3-seg-btn active">新建相册</button>
            <button type="button" id="tabAppendAlbum" class="m3-seg-btn">给已有相册加图</button>
          </div>

          <!-- 模式一：新建相册 -->
          <div id="paneNewAlbum">
            <div class="m3-field">
              <label>新相册名称</label>
              <input id="newAlbumName" class="m3-input" style="padding-right:16px;" type="text" placeholder="例如：2026 冬日胶片">
            </div>
            <div class="m3-field">
              <label>相册简介</label>
              <textarea id="newAlbumDesc" rows="3" placeholder="写几句关于这组照片的故事或拍摄地点..." style="width:100%;padding:12px;border-radius:14px;border:1px solid var(--md-sys-color-outline);background:var(--md-sys-color-surface);color:var(--md-sys-color-on-surface);font-size:14px;outline:none;"></textarea>
            </div>
            <div class="m3-field">
              <label>添加照片（支持多选）</label>
              <input id="newAlbumFiles" type="file" accept="image/*,video/*,.heic,.heif,.avif,.jxl,.mkv" multiple hidden>
              <div style="display:flex;flex-wrap:wrap;align-items:center;gap:12px;margin-top:4px;">
                <div id="newAlbumPreview" style="display:flex;flex-wrap:wrap;gap:10px;"></div>
                <button type="button" id="newAlbumAddBtn" class="circle-add-btn" title="添加照片">+</button>
              </div>
            </div>
            <button type="button" id="createAlbumBtn" class="m3-btn" style="width:100%;justify-content:center;margin-top:8px;">创建相册并上传</button>
          </div>

          <!-- 模式二：给已有相册追加照片 -->
          <div id="paneAppendAlbum" style="display:none;">
            <div class="m3-field">
              <label>选择目标相册</label>
              <select id="targetAlbumSelect" class="m3-input" style="padding-right:16px;">
                {album_options}
              </select>
            </div>
            <div class="m3-field">
              <label>追加照片（支持多选）</label>
              <input id="appendAlbumFiles" type="file" accept="image/*,video/*,.heic,.heif,.avif,.jxl,.mkv" multiple hidden>
              <div style="display:flex;flex-wrap:wrap;align-items:center;gap:12px;margin-top:4px;">
                <div id="appendAlbumPreview" style="display:flex;flex-wrap:wrap;gap:10px;"></div>
                <button type="button" id="appendAlbumAddBtn" class="circle-add-btn" title="追加照片">+</button>
              </div>
            </div>
            <button type="button" id="appendAlbumBtn" class="m3-btn" style="width:100%;justify-content:center;margin-top:8px;">上传并加入该相册</button>
          </div>
        </section>

        {helper_js}
        <script>
        (() => {{
          const newStore = createCircleImageStore('newAlbumAddBtn', 'newAlbumFiles', 'newAlbumPreview');
          const appendStore = createCircleImageStore('appendAlbumAddBtn', 'appendAlbumFiles', 'appendAlbumPreview');

          const tabNew = document.getElementById('tabNewAlbum');
          const tabApp = document.getElementById('tabAppendAlbum');
          const paneNew = document.getElementById('paneNewAlbum');
          const paneApp = document.getElementById('paneAppendAlbum');

          tabNew.onclick = () => {{
            tabNew.classList.add('active');
            tabApp.classList.remove('active');
            paneNew.style.display = 'block';
            paneApp.style.display = 'none';
          }};
          tabApp.onclick = () => {{
            tabApp.classList.add('active');
            tabNew.classList.remove('active');
            paneApp.style.display = 'block';
            paneNew.style.display = 'none';
          }};

          document.getElementById('createAlbumBtn').onclick = async function() {{
            const album_name = document.getElementById('newAlbumName').value.trim();
            const description = document.getElementById('newAlbumDesc').value.trim();
            if (!album_name) return alert('请输入相册名称');
            this.disabled = true;
            try {{
              const images = newStore.getBase64List();
              const res = await fetch('/api/owner/album', {{
                method: 'POST',
                headers: {{ 'Content-Type': 'application/json' }},
                body: JSON.stringify({{ album_name, description, images }})
              }});
              if (res.ok) {{
                window.location.href = '/albums';
              }} else {{
                alert(await res.text());
              }}
            }} finally {{
              this.disabled = false;
            }}
          }};

          document.getElementById('appendAlbumBtn').onclick = async function() {{
            const album_id = parseInt(document.getElementById('targetAlbumSelect').value, 10);
            if (!album_id) return alert('请选择目标相册');
            const images = appendStore.getBase64List();
            if (!images.length) return alert('请至少选择一张照片');
            this.disabled = true;
            try {{
              const res = await fetch('/api/owner/album/append', {{
                method: 'POST',
                headers: {{ 'Content-Type': 'application/json' }},
                body: JSON.stringify({{ album_id, images }})
              }});
              if (res.ok) {{
                window.location.href = '/albums';
              }} else {{
                alert(await res.text());
              }}
            }} finally {{
              this.disabled = false;
            }}
          }};
        }})();
        </script>
        "####
    );

    Html(m3_shell(
        &format!("相册管理 - {}", blog_title),
        blog_title,
        &action_btn,
        &body,
    ))
}



#[allow(dead_code)]
fn calc_reading_stats(markdown_body: &str) -> (usize, usize) {
    let words = markdown_body.chars().filter(|c| !c.is_whitespace()).count();
    let minutes = (words / 350).max(1);
    (words, minutes)
}
fn social_icon_svg_or_m3(raw_url: &str) -> String {
    let u = raw_url.trim().to_lowercase();
    if u.starts_with("mailto:") {
        return r#"<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="20" height="16" x="2" y="4" rx="2"/><path d="m22 7-8.97 5.7a1.94 1.94 0 0 1-2.06 0L2 7"/></svg>"#.to_string();
    }
    let host = u.split_once("://").map(|(_, rest)| rest).unwrap_or(&u)
        .split('/').next().unwrap_or("")
        .split(':').next().unwrap_or("");
    let parts: Vec<&str> = host.split('.').collect();
    let has = |k: &str| parts.iter().any(|&p| p == k);

    if has("github") {
        return r#"<svg width="15" height="15" viewBox="0 0 24 24" fill="currentColor"><path d="M12 .3a12 12 0 0 0-3.8 23.4c.6.1.8-.3.8-.6v-2.2c-3.3.7-4-1.6-4-1.6-.6-1.4-1.4-1.8-1.4-1.8-1-.7.1-.7.1-.7 1.2.1 1.8 1.2 1.8 1.2 1 1.8 2.8 1.3 3.5 1 .1-.8.4-1.3.8-1.6-2.7-.3-5.5-1.3-5.5-5.9 0-1.3.5-2.4 1.2-3.2-.1-.3-.5-1.5.1-3.2 0 0 1-.3 3.3 1.2a11.5 11.5 0 0 1 6 0c2.3-1.5 3.3-1.2 3.3-1.2.6 1.7.2 2.9.1 3.2.8.8 1.2 1.9 1.2 3.2 0 4.6-2.8 5.6-5.5 5.9.4.4.8 1.1.8 2.2v3.3c0 .3.2.7.8.6A12 12 0 0 0 12 .3"/></svg>"#.to_string();
    }
    if has("x") || has("twitter") {
        return r#"<svg width="14" height="14" viewBox="0 0 24 24" fill="currentColor"><path d="M18.244 2.25h3.308l-7.227 8.26 8.502 11.24H16.17l-5.214-6.817L4.99 21.75H1.68l7.73-8.835L1.254 2.25H8.08l4.713 6.231zm-1.161 17.52h1.833L7.084 4.126H5.117z"/></svg>"#.to_string();
    }
    if has("bilibili") || host == "b23.tv" {
        return r#"<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="6" width="18" height="14" rx="4"/><path d="M8 3l3 3"/><path d="M16 3l-3 3"/><path d="M9 12v2"/><path d="M15 12v2"/></svg>"#.to_string();
    }
    if has("youtube") || host == "youtu.be" {
        return r#"<svg width="15" height="15" viewBox="0 0 24 24" fill="currentColor"><path d="M23.5 6.2a3 3 0 0 0-2.1-2.1C19.5 3.5 12 3.5 12 3.5s-7.5 0-9.4.6A3 3 0 0 0 .5 6.2 31.2 31.2 0 0 0 0 12a31.2 31.2 0 0 0 .5 5.8 3 3 0 0 0 2.1 2.1c1.9.6 9.4.6 9.4.6s7.5 0 9.4-.6a3 3 0 0 0 2.1-2.1A31.2 31.2 0 0 0 24 12a31.2 31.2 0 0 0-.5-5.8ZM9.6 15.6V8.4l6.3 3.6-6.3 3.6Z"/></svg>"#.to_string();
    }
    if has("weibo") {
        return r#"<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><ellipse cx="11" cy="14" rx="7" ry="5"/><path d="M15 6c2.5 0 4.5 2 4.5 4.5"/><path d="M15 3c4.1 0 7.5 3.4 7.5 7.5"/><circle cx="10" cy="14.5" r="1.5" fill="currentColor"/></svg>"#.to_string();
    }
    if has("zhihu") {
        return r#"<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 5h6v14H4z"/><path d="M13 5h7v14h-7z"/><path d="M7 10h2"/><path d="M16 12h2"/></svg>"#.to_string();
    }
    if has("instagram") {
        return r#"<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="20" height="20" x="2" y="2" rx="5" ry="5"/><path d="M16 11.37A4 4 0 1 1 12.63 8 4 4 0 0 1 16 11.37z"/><line x1="17.5" x2="17.51" y1="6.5" y2="6.5"/></svg>"#.to_string();
    }
    if host == "t.me" || has("telegram") {
        return r#"<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m22 2-7 20-4-9-9-4Z"/><path d="M22 2 11 13"/></svg>"#.to_string();
    }
    if has("discord") {
        return r#"<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M8 10h.01"/><path d="M16 10h.01"/><path d="M6.5 6.5c3-1.5 8-1.5 11 0 1.5 3 2 6.5 1.5 10-2 1.5-4 2-4 2l-1-1.5c-1.3.3-2.7.3-4 0L9 18.5s-2-.5-4-2c-.5-3.5 0-7 1.5-10Z"/></svg>"#.to_string();
    }
    if has("steampowered") || has("steamcommunity") {
        return r#"<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><circle cx="15" cy="9" r="2.5"/><path d="m7.5 14.5 5.5-3.5"/></svg>"#.to_string();
    }
    if has("music") && has("163") {
        return r#"<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 18V5l12-2v13"/><circle cx="6" cy="18" r="3"/><circle cx="18" cy="16" r="3"/></svg>"#.to_string();
    }
    if has("qq") {
        return r#"<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3a6 6 0 0 0-6 6c0 2.5-1.5 5-1.5 7 0 1.5 1.5 2 3 1.5.5 1.5 2.5 2.5 4.5 2.5s4-1 4.5-2.5c1.5.5 3 0 3-1.5 0-2-1.5-4.5-1.5-7a6 6 0 0 0-6-6Z"/></svg>"#.to_string();
    }
    if has("xiaohongshu") {
        return r#"<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 19.5v-15A2.5 2.5 0 0 1 6.5 2H20v20H6.5a2.5 2.5 0 0 1 0-5H20"/></svg>"#.to_string();
    }

    if raw_url.trim().starts_with("http") {
        let mut encoded = String::new();
        for b in raw_url.trim().as_bytes() {
            match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => encoded.push(*b as char),
                _ => encoded.push_str(&format!("%{:02X}", b)),
            }
        }
        let icon_api = format!("/api/social_icon?url={}", encoded);
        return format!(
            r#"<span class="social-m3-mask" style="-webkit-mask-image:url('{0}');mask-image:url('{0}');"><img src="{0}" alt="" style="width:0;height:0;opacity:0;position:absolute;" onerror="this.parentElement.remove()"></span>"#,
            icon_api
        );
    }
    String::new()
}

/// 7. 匿问我答页面 `/ama`
pub async fn ama_page(State(state): State<AppState>, headers: HeaderMap) -> Html<String> {
    let zone = load_zone_setting().await;
    let blog_title = zone.display_blog_name();
    let owner_name = zone.display_owner_name();
    let action_btn = user_action_btn(&state, &headers).await;
    let is_owner = is_owner_logged_in(&state, &headers).await;
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    let current_user = db::get_user_by_cookie(&state.pool, cookie).await;
    let fab = owner_fab_html(&state, &headers, 64).await;

    content_db::inc_all_ama_views(&state.content_pool).await;
    let questions = content_db::list_ama_questions(&state.content_pool).await;
    let count_label = format!("{} 问答", questions.len());

    let cards_html = if questions.is_empty() {
        r#"<section id="amaEmptyState" class="m3-card empty-meteor" style="padding:56px 16px;">还没有人匿名提问过哦～快来抢沙发✨</section>"#.to_string()
    } else {
        let mut items = Vec::with_capacity(questions.len());
        for q in &questions {
            let liked_users = content_db::list_like_users(&state.content_pool, "ama", q.id).await;
            let likes = liked_users.len() as i64;
            let liked = if let Some(u) = current_user.as_ref() {
                content_db::has_user_liked(&state.content_pool, &u.id, "ama", q.id).await
            } else {
                false
            };
            let comments = content_db::list_comments_for(&state.content_pool, "ama", q.id).await;
            let comments_html = render_comments_section(
                "ama",
                q.id,
                &comments,
                current_user.is_some(),
                current_user.as_ref().map(|u| u.username.as_str()),
                current_user.as_ref().map(|u| u.id.as_str()),
                is_owner,
            );

            let style_slug = crate::config::ZoneSetting::normalize_card_style(&q.card_style);
            let style_cls = if style_slug == "default" {
                String::new()
            } else {
                format!(" qz-style-{}", style_slug)
            };

            let del_btn_html = if is_owner {
                format!(
                    r#"<button type="button" onclick="deleteAmaCard({id}, this)" style="margin-left:auto;border:none;background:transparent;color:var(--md-sys-color-error);font-size:12px;cursor:pointer;padding:2px 6px;border-radius:8px;flex-shrink:0;">删除</button>"#,
                    id = q.id
                )
            } else {
                String::new()
            };

            let liked_users_html = if liked_users.is_empty() {
                String::new()
            } else {
                format!(
                    r#"<div class="ama-liked-users">
                         <svg width="13" height="13" viewBox="0 0 24 24" fill="currentColor" style="opacity:0.72;flex-shrink:0;"><path d="M2 21h4V9H2v12zm20-11c0-1.1-.9-2-2-2h-6.31l.95-4.57.03-.32c0-.41-.17-.79-.44-1.06L13.17 1 6.59 7.59C6.22 7.95 6 8.45 6 9v10c0 1.1.9 2 2 2h9c.83 0 1.54-.5 1.84-1.22l3.02-7.05c.09-.23.14-.47.14-.73v-2z"/></svg>
                         <span>{}</span>
                       </div>"#,
                    escape_html(&liked_users.join("、"))
                )
            };

            let answer_section = if q.answer.trim().is_empty() {
                if is_owner {
                    format!(
                        r#"
                        <div class="ama-a-row" style="flex-direction:column;align-items:stretch;gap:8px;">
                          <textarea id="amaAnswerInput-{id}" rows="3" placeholder="回答这个疑问..." style="width:100%;padding:10px 12px;border-radius:14px;border:1px solid var(--md-sys-color-outline-variant);background:var(--md-sys-color-surface);color:var(--md-sys-color-on-surface);font-size:14px;resize:vertical;outline:none;font-family:inherit;"></textarea>
                          <div style="display:flex;justify-content:flex-end;">
                            <button type="button" class="m3-btn" style="height:34px;padding:0 16px;font-size:13px;" onclick="submitAmaAnswer({id}, this)">回答</button>
                          </div>
                        </div>
                        "#,
                        id = q.id
                    )
                } else {
                    format!(
                        r#"<div style="padding:10px 4px;text-align:center;font-size:13px;color:var(--md-sys-color-on-surface-variant);">{owner} 暂未回答哦~</div>"#,
                        owner = escape_html(&owner_name)
                    )
                }
            } else {
                let dbl_attr = if is_owner {
                    format!(r#" ondblclick="editAmaAnswer({id}, this)" title="双击编辑回答" style="cursor:pointer;""#, id = q.id)
                } else {
                    String::new()
                };
                format!(
                    r#"
                    <div class="ama-a-row">
                      <img src="/owner_source/avatar.jpg" alt="{owner}" class="avatar-sm" style="width:34px;height:34px;flex-shrink:0;">
                      <div style="flex:1;min-width:0;font-size:14px;line-height:1.65;word-break:break-word;">
                        <span style="font-weight:600;color:var(--md-sys-color-primary);">答：</span><span class="ama-answer-text" id="amaAnswerText-{id}"{dbl_attr}>{ans}</span>
                      </div>
                    </div>
                    "#,
                    id = q.id,
                    owner = escape_html(&owner_name),
                    ans = escape_html(&q.answer),
                    dbl_attr = dbl_attr
                )
            };

            let like_btn = render_like_pill_btn("ama", q.id, likes, liked);

            items.push(format!(
                r#"
                <div class="ama-card-wrap" id="amaCard-{id}">
                  <section class="m3-card qz-moment-card{style_cls}" style="padding:16px 18px;">
                    <div class="ama-q-row">
                      <div class="ama-anon-avatar" style="background:{bg};">
                        <svg width="20" height="20" viewBox="0 0 24 24" fill="currentColor"><path d="M12 2a5 5 0 0 0-5 5c0 1.4.6 2.7 1.5 3.6A7.97 7.97 0 0 0 4 17.8V20h16v-2.2a7.97 7.97 0 0 0-4.5-7.2A5 5 0 0 0 17 7a5 5 0 0 0-5-5z"/></svg>
                      </div>
                      <div style="flex:1;min-width:0;font-size:14px;line-height:1.65;word-break:break-word;">
                        <span style="font-weight:600;">问：</span>{question}
                      </div>
                      {del_btn_html}
                    </div>
                    <div class="ama-divider"></div>
                    {answer_section}
                    <div class="ama-footer-bar">
                      <div style="display:flex;align-items:center;gap:5px;">
                        <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M2 12s3-7 10-7 10 7 10 7-3 7-10 7-10-7-10-7Z"/><circle cx="12" cy="12" r="3"/></svg>
                        <span>浏览 {views} 次</span>
                      </div>
                      <div style="display:flex;align-items:center;gap:8px;">
                        {like_btn}
                        <button type="button" class="like-pill-btn" onclick="toggleAmaComments({id})" title="展开评论">
                          <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/></svg>
                        </button>
                      </div>
                    </div>
                    {liked_users_html}
                    <div id="amaCommentsBox-{id}" style="display:none;margin-top:8px;">
                      {comments_html}
                    </div>
                  </section>
                </div>
                "#,
                id = q.id,
                style_cls = style_cls,
                bg = escape_html(&q.avatar_bg),
                question = escape_html(&q.question),
                del_btn_html = del_btn_html,
                answer_section = answer_section,
                views = q.views,
                like_btn = like_btn,
                liked_users_html = liked_users_html,
                comments_html = comments_html,
            ));
        }
        format!(r#"<div class="ama-masonry">{}</div>"#, items.join("\n"))
    };

    let bottom_bar = match current_user {
        Some(_) => format!(
            r#"
            <div id="amaBottomBar" class="bottom-composer-bar">
              <form id="amaForm" class="bottom-composer-inner" style="display:flex;align-items:flex-end;gap:6px;flex-wrap:nowrap;">
                <select id="amaStyleSelect" title="选择提问卡片样式" style="height:40px;border-radius:999px;background:var(--md-sys-color-surface-container);border:1px solid var(--md-sys-color-outline-variant);color:var(--md-sys-color-on-surface);padding:0 10px;font-size:12px;outline:none;cursor:pointer;flex-shrink:0;max-width:94px;">
                  <option value="default">默认简约</option>
                  <option value="stars">星辰</option>
                  <option value="ocean">海洋</option>
                  <option value="sunshine">阳光</option>
                  <option value="snow">飘雪</option>
                  <option value="rain">垂雨</option>
                  <option value="sakura">樱落</option>
                  <option value="meadow">草甸</option>
                </select>
                <div style="flex:1;min-width:0;min-height:40px;border-radius:20px;background:var(--md-sys-color-surface-container);border:1px solid var(--md-sys-color-outline-variant);padding:8px 12px;display:flex;align-items:center;">
                  <textarea id="amaQuestionInput" rows="1" maxlength="300" placeholder="向 {owner} 匿名提问" required style="flex:1;border:none;background:transparent;color:var(--md-sys-color-on-surface);font-size:14px;line-height:20px;outline:none;min-width:0;resize:none;overflow-y:auto;max-height:120px;font-family:inherit;padding:1px 0;"></textarea>
                </div>
                <button id="amaSendBtn" type="submit" class="m3-btn" style="height:40px;padding:0 16px;font-size:13px;flex-shrink:0;white-space:nowrap;">发送</button>
              </form>
            </div>
            "#,
            owner = escape_html(&owner_name)
        ),
        None => r#"
            <div style="position:fixed;left:0;right:0;bottom:0;z-index:50;background:var(--md-sys-color-background);border-top:1px solid var(--md-sys-color-outline-variant);padding:12px 16px calc(12px + env(safe-area-inset-bottom));display:flex;justify-content:center;">
              <a href="/login" class="m3-btn" style="height:42px;padding:0 24px;">登录后即可匿名提问 ~</a>
            </div>
        "#.to_string(),
    };

    let nav_bar = nav_grid_html("ama");
    let body = format!(
        r#"
        <div class="subpage-layout">
          {nav_bar}
          <div class="subpage-header">
            <div style="display:flex;align-items:center;gap:10px;">
              <h2>匿问我答</h2>
              <span id="amaCountBadge" class="m3-badge">{count_label}</span>
            </div>
            <a href="/" class="m3-btn m3-btn-tonal" style="height:36px;padding:0 16px;font-size:13px;">← 返回主页</a>
          </div>
          <div id="amaListContainer" style="padding-bottom:92px;">
            {cards_html}
          </div>
        </div>
        {bottom_bar}
        {fab}
        <script>
        window.toggleAmaComments = function(id) {{
          const box = document.getElementById('amaCommentsBox-' + id);
          if (!box) return;
          box.style.display = box.style.display === 'none' ? 'block' : 'none';
        }};

        window.submitAmaAnswer = async function(id, btn) {{
          const ta = document.getElementById('amaAnswerInput-' + id);
          const ans = (ta && ta.value || '').trim();
          if (!ans) return;
          if (btn) btn.disabled = true;
          try {{
            const res = await fetch('/api/owner/ama/' + id + '/answer', {{
              method: 'POST',
              headers: {{ 'Content-Type': 'application/json' }},
              body: JSON.stringify({{ answer: ans }})
            }});
            if (res.ok) {{
              location.reload();
            }} else {{
              alert(await res.text());
            }}
          }} finally {{
            if (btn) btn.disabled = false;
          }}
        }};

        window.editAmaAnswer = function(id, spanEl) {{
          if (!spanEl || spanEl.dataset.editing === '1') return;
          spanEl.dataset.editing = '1';
          const oldText = spanEl.textContent || '';
          const ta = document.createElement('textarea');
          ta.value = oldText;
          ta.rows = 3;
          ta.style.cssText = 'width:100%;margin-top:6px;padding:8px 10px;border-radius:12px;border:1px solid var(--md-sys-color-primary);background:var(--md-sys-color-surface);color:var(--md-sys-color-on-surface);font-size:14px;font-family:inherit;outline:none;';
          const actRow = document.createElement('div');
          actRow.style.cssText = 'display:flex;gap:8px;justify-content:flex-end;margin-top:6px;';
          const cancelBtn = document.createElement('button');
          cancelBtn.type = 'button';
          cancelBtn.className = 'm3-btn m3-btn-tonal';
          cancelBtn.style.cssText = 'height:30px;padding:0 12px;font-size:12px;';
          cancelBtn.textContent = '取消';
          const saveBtn = document.createElement('button');
          saveBtn.type = 'button';
          saveBtn.className = 'm3-btn';
          saveBtn.style.cssText = 'height:30px;padding:0 14px;font-size:12px;';
          saveBtn.textContent = '保存';
          actRow.appendChild(cancelBtn);
          actRow.appendChild(saveBtn);

          const wrap = document.createElement('div');
          wrap.appendChild(ta);
          wrap.appendChild(actRow);
          spanEl.style.display = 'none';
          spanEl.parentNode.appendChild(wrap);
          ta.focus();

          cancelBtn.onclick = () => {{
            wrap.remove();
            spanEl.style.display = '';
            delete spanEl.dataset.editing;
          }};
          saveBtn.onclick = async () => {{
            const nextVal = ta.value.trim();
            if (!nextVal) return;
            saveBtn.disabled = true;
            const res = await fetch('/api/owner/ama/' + id + '/answer', {{
              method: 'POST',
              headers: {{ 'Content-Type': 'application/json' }},
              body: JSON.stringify({{ answer: nextVal }})
            }});
            if (res.ok) {{
              spanEl.textContent = nextVal;
              wrap.remove();
              spanEl.style.display = '';
              delete spanEl.dataset.editing;
            }} else {{
              saveBtn.disabled = false;
              alert(await res.text());
            }}
          }};
        }};

        window.deleteAmaCard = async function(id, btn) {{
          const ok = await window.openM3ConfirmModal({{
            title: '删除匿名提问',
            desc: '确定要删除这条匿名提问吗？',
            confirmText: '确认删除'
          }});
          if (!ok) return;
          if (btn) btn.disabled = true;
          const res = await fetch('/api/owner/ama/' + id, {{ method: 'DELETE' }});
          if (res.ok) {{
            const el = document.getElementById('amaCard-' + id);
            if (el) el.remove();
          }} else {{
            if (btn) btn.disabled = false;
            alert(await res.text());
          }}
        }};

        (() => {{
          if (typeof window.__bindKeyboardLift === 'function') window.__bindKeyboardLift('amaBottomBar', 'amaQuestionInput');
          if (typeof window.__bindAutoGrowTextarea === 'function') window.__bindAutoGrowTextarea('amaQuestionInput', 'amaForm');
          const amaForm = document.getElementById('amaForm');
          const amaInput = document.getElementById('amaQuestionInput');
          const amaStyle = document.getElementById('amaStyleSelect');
          const amaBtn = document.getElementById('amaSendBtn');
          if (!amaForm || !amaInput) return;
          const isOwnerFlag = {is_owner_js};
          const ownerDisplayName = {owner_js};

          amaForm.addEventListener('submit', async (e) => {{
            e.preventDefault();
            const q = amaInput.value.trim();
            if (!q) return;
            if (amaBtn) amaBtn.disabled = true;
            try {{
              const res = await fetch('/api/ama', {{
                method: 'POST',
                headers: {{ 'Content-Type': 'application/json' }},
                body: JSON.stringify({{
                  question: q,
                  card_style: amaStyle ? amaStyle.value : 'default'
                }})
              }});
              if (res.ok) {{
                const data = await res.json();
                amaInput.value = '';
                amaInput.style.height = 'auto';
                const container = document.getElementById('amaListContainer');
                if (container) {{
                  const emptyEl = document.getElementById('amaEmptyState');
                  if (emptyEl) emptyEl.remove();
                  let masonry = container.querySelector('.ama-masonry');
                  if (!masonry) {{
                    masonry = document.createElement('div');
                    masonry.className = 'ama-masonry';
                    container.appendChild(masonry);
                  }}
                  const styleSlug = (data.card_style && data.card_style !== 'default') ? ` qz-style-${{data.card_style}}` : '';
                  const qId = data.id;
                  const delHtml = isOwnerFlag
                    ? `<button type="button" onclick="deleteAmaCard(${{qId}}, this)" style="margin-left:auto;border:none;background:transparent;color:var(--md-sys-color-error);font-size:12px;cursor:pointer;padding:2px 6px;border-radius:8px;flex-shrink:0;">删除</button>`
                    : '';
                  const ansHtml = isOwnerFlag
                    ? `<div class="ama-a-row" style="flex-direction:column;align-items:stretch;gap:8px;">
                         <textarea id="amaAnswerInput-${{qId}}" rows="3" placeholder="回答这个疑问..." style="width:100%;padding:10px 12px;border-radius:14px;border:1px solid var(--md-sys-color-outline-variant);background:var(--md-sys-color-surface);color:var(--md-sys-color-on-surface);font-size:14px;resize:vertical;outline:none;font-family:inherit;"></textarea>
                         <div style="display:flex;justify-content:flex-end;">
                           <button type="button" class="m3-btn" style="height:34px;padding:0 16px;font-size:13px;" onclick="submitAmaAnswer(${{qId}}, this)">回答</button>
                         </div>
                       </div>`
                    : `<div style="padding:10px 4px;text-align:center;font-size:13px;color:var(--md-sys-color-on-surface-variant);">${{escHtml(ownerDisplayName)}} 暂未回答哦~</div>`;

                  const wrap = document.createElement('div');
                  wrap.className = 'ama-card-wrap ama-card-float-in';
                  wrap.id = 'amaCard-' + qId;
                  wrap.innerHTML = `
                    <section class="m3-card qz-moment-card${{styleSlug}}" style="padding:16px 18px;">
                      <div class="ama-q-row">
                        <div class="ama-anon-avatar" style="background:${{escHtml(data.avatar_bg || '#81C995')}};">
                          <svg width="20" height="20" viewBox="0 0 24 24" fill="currentColor"><path d="M12 2a5 5 0 0 0-5 5c0 1.4.6 2.7 1.5 3.6A7.97 7.97 0 0 0 4 17.8V20h16v-2.2a7.97 7.97 0 0 0-4.5-7.2A5 5 0 0 0 17 7a5 5 0 0 0-5-5z"/></svg>
                        </div>
                        <div style="flex:1;min-width:0;font-size:14px;line-height:1.65;word-break:break-word;">
                          <span style="font-weight:600;">问：</span>${{escHtml(data.question || q)}}
                        </div>
                        ${{delHtml}}
                      </div>
                      <div class="ama-divider"></div>
                      ${{ansHtml}}
                      <div class="ama-footer-bar">
                        <div style="display:flex;align-items:center;gap:5px;">
                          <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M2 12s3-7 10-7 10 7 10 7-3 7-10 7-10-7-10-7Z"/><circle cx="12" cy="12" r="3"/></svg>
                          <span>浏览 ${{data.views || 1}} 次</span>
                        </div>
                        <div style="display:flex;align-items:center;gap:8px;">
                          <button type="button" class="like-pill-btn" onclick="event.stopPropagation();sendLike('ama', ${{qId}}, this)">♥ <span class="like-count">0</span></button>
                          <button type="button" class="like-pill-btn" onclick="toggleAmaComments(${{qId}})" title="展开评论">
                            <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/></svg>
                          </button>
                        </div>
                      </div>
                      <div id="amaCommentsBox-${{qId}}" style="display:none;margin-top:8px;"></div>
                    </section>
                  `;
                  masonry.insertBefore(wrap, masonry.firstChild);
                  const badge = document.getElementById('amaCountBadge');
                  if (badge) {{
                    const m = badge.textContent.match(/\d+/);
                    const nextNum = (m ? parseInt(m[0], 10) : 0) + 1;
                    badge.textContent = `${{nextNum}} 问答`;
                  }}
                }}
              }} else {{
                let errMsg = '';
                try {{
                  const rawErr = await res.text();
                  try {{
                    const parsed = JSON.parse(rawErr);
                    if (parsed && parsed.muted_until) {{
                      window.__USER_MUTED_UNTIL__ = Number(parsed.muted_until) || 0;
                      if (typeof window.__syncMuteState === 'function') window.__syncMuteState();
                    }}
                    errMsg = (parsed && parsed.error) || rawErr;
                  }} catch (_) {{
                    errMsg = rawErr;
                  }}
                }} catch (_) {{}}
                alert(errMsg || '发送失败');
              }}
            }} finally {{
              if (amaBtn) amaBtn.disabled = false;
            }}
          }});
        }})();
        </script>
        "#,
        is_owner_js = if is_owner { "true" } else { "false" },
        owner_js = format!("{:?}", owner_name)
    );

    Html(m3_shell(
        &format!("匿问我答 - {}", blog_title),
        blog_title,
        &action_btn,
        &body,
    ))
}
