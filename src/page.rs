//! # 页面服务端渲染（SSR）模块
//!
//! 负责渲染 Sanctuary Core 的全部公开与博主编辑页面（首页动态流、说说、日志、相册、
//! 留言板、提问箱、直播间、登录/个人设置及内置 Material 3 样式与客户端脚本），
//! 同时提供首页/说说分页 JSON API（`/api/home_feed`、`/api/moments`）。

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
                mediaEl.alt = '';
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

fn fnv1a_hex8(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{:08x}", (h ^ (h >> 32)) as u32)
}

pub fn shell_css_asset() -> (&'static str, &'static str) {
    static ASSET: std::sync::OnceLock<(String, String)> = std::sync::OnceLock::new();
    let (h, b) = ASSET.get_or_init(|| {
        let min = crate::minify::minify_css(include_str!("assets/shell.css"));
        let hash = fnv1a_hex8(min.as_bytes());
        (hash, min)
    });
    (h.as_str(), b.as_str())
}

pub fn shell_js_asset() -> (&'static str, &'static str) {
    static ASSET: std::sync::OnceLock<(String, String)> = std::sync::OnceLock::new();
    let (h, b) = ASSET.get_or_init(|| {
        let min = crate::minify::minify_js_safe(include_str!("assets/shell.js"));
        let hash = fnv1a_hex8(min.as_bytes());
        (hash, min)
    });
    (h.as_str(), b.as_str())
}

struct ArticleSeoMeta<'a> {
    canonical_path: &'a str,
    description: &'a str,
    headline: &'a str,
    published_iso: &'a str,
    modified_iso: &'a str,
}

fn m3_shell(page_title: &str, blog_title: &str, right_action_html: &str, body_html: &str) -> String {
    m3_shell_with_seo(page_title, blog_title, right_action_html, body_html, None)
}

fn m3_shell_with_seo(
    page_title: &str,
    blog_title: &str,
    right_action_html: &str,
    body_html: &str,
    article_seo: Option<ArticleSeoMeta<'_>>,
) -> String {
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
    let (default_canonical_path, page_desc_fallback) = if pt_trim.contains("说说") {
        ("/moments", format!("{} 的日常说说与动态碎片，同步自 QQ空间与 X，记录生活瞬间。", owner_label))
    } else if pt_trim.contains("日志") {
        ("/logs", format!("{} 的技术笔记、随笔与长文日志，涵盖开发实践与日常思考。", owner_label))
    } else if pt_trim.contains("相册") {
        ("/albums", format!("{} 的个人相册与影像记录，收集生活中的照片与视频回忆。", owner_label))
    } else if pt_trim.contains("留言") {
        ("/guestbook", format!("{} 的留言板，欢迎来访打卡、交流想法或留下脚印。", owner_label))
    } else if pt_trim.contains("匿问") || pt_trim.contains("问答") || pt_trim.contains("提问") {
        ("/ama", format!("向 {} 匿名提问或交流技术、生活与有趣的想法。", owner_label))
    } else {
        ("/", format!("{} 的个人空间：记录日常动态说说、技术随笔与长文日志、摄影相册与匿问我答。", blog_title.trim()))
    };
    let canonical_path = article_seo
        .as_ref()
        .map(|s| s.canonical_path)
        .unwrap_or(default_canonical_path);
    let seo_desc_raw = if let Some(ref seo) = article_seo {
        if !seo.description.trim().is_empty() {
            seo.description.trim().to_string()
        } else {
            page_desc_fallback
        }
    } else if canonical_path == "/" && !zone.bio.trim().is_empty() {
        let bio_trim = zone.bio.trim();
        if bio_trim.chars().count() < 35 {
            format!("{} {}", bio_trim, page_desc_fallback)
        } else {
            bio_trim.chars().take(150).collect::<String>()
        }
    } else {
        page_desc_fallback
    };
    let (shell_css_hash, _) = shell_css_asset();
    let (shell_js_hash, _) = shell_js_asset();
    let site_origin = crate::config::site_origin();
    let full_url = if site_origin.is_empty() {
        canonical_path.to_string()
    } else {
        format!("{}{}", site_origin, canonical_path)
    };
    let seo_url = escape_html(&full_url);
    let seo_title = escape_html(&seo_title_raw);
    let seo_desc = escape_html(&seo_desc_raw);
    let seo_site = escape_html(blog_title.trim());
    let seo_img = escape_html(&format!("{}/owner_source/avatar.jpg", site_origin));
    let og_type = if article_seo.is_some() { "article" } else { "website" };
    let schema_ctx = ["https", "://schema.org"].join("");
    let schema_json = if let Some(ref seo) = article_seo {
        serde_json::json!({
            "@context": schema_ctx,
            "@type": "BlogPosting",
            "headline": seo.headline,
            "description": seo_desc_raw,
            "url": full_url,
            "mainEntityOfPage": full_url,
            "datePublished": seo.published_iso,
            "dateModified": seo.modified_iso,
            "author": {
                "@type": "Person",
                "name": owner_label,
                "url": site_origin,
                "image": format!("{}/owner_source/avatar.jpg", site_origin)
            }
        })
    } else {
        serde_json::json!({
            "@context": schema_ctx,
            "@type": "WebSite",
            "name": blog_title.trim(),
            "url": full_url,
            "description": seo_desc_raw,
            "author": {
                "@type": "Person",
                "name": owner_label,
                "url": site_origin,
                "image": format!("{}/owner_source/avatar.jpg", site_origin)
            }
        })
    }.to_string().replace("</", r"<\/");
    format!(
        r#"<!DOCTYPE html>
<html lang="zh-CN">
<head>
<meta charset="UTF-8">
<link rel="stylesheet" href="/static/shell-css/{shell_css_hash}.css">
<link rel="preload" href="/static/shell-js/{shell_js_hash}.js" as="script">
<meta name="viewport" content="width=device-width, initial-scale=1.0, interactive-widget=resizes-content">
<link rel="icon" href="/favicon.ico" sizes="48x48" type="image/x-icon">
<link rel="icon" href="/favicon-96.png" sizes="96x96" type="image/png">
<link rel="shortcut icon" href="/favicon.ico" type="image/x-icon">
<link rel="apple-touch-icon" href="/owner_source/avatar.jpg">
<link rel="canonical" href="{seo_url}">
<title>{seo_title}</title>
<meta name="description" content="{seo_desc}">
<meta name="robots" content="index, follow">
<meta property="og:type" content="{og_type}">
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
<script>
  (() => {{
    const savedTheme = localStorage.getItem('sanctuary_theme');
    const savedHue = localStorage.getItem('sanctuary_hue');
    const prefersDark = window.matchMedia && window.matchMedia('(prefers-color-scheme: dark)').matches;
    const reducedMotion = window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    if (savedTheme === 'dark' || (!savedTheme && prefersDark)) {{
      document.documentElement.setAttribute('data-theme', 'dark');
    }}
    if (savedHue) {{
      document.documentElement.style.setProperty('--brand-hue', savedHue);
    }}
    if (!reducedMotion) {{
      window.__SPLASH_T0__ = performance.now();
      document.documentElement.classList.add('sanctuary-splash-active');
    }}
  }})();
</script>
<noscript><style>#sanctuarySplash,#sanctuarySplashCanvas{{display:none!important;}}</style></noscript>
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
                <input id="mpSeekBar" class="mp-seek" type="range" min="0" max="1000" value="0" aria-label="播放进度">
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
          <span id="hueValueLabel">32°</span>
        </div>
        <input id="hueRangeInput" class="hue-slider" type="range" min="0" max="360" value="32" aria-label="主题色相">
      </div>
    </header>

    <main id="pjaxMain">{body_html}</main>
  </div>

  <script defer src="/static/shell-js/{shell_js_hash}.js"></script>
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
    Some(format!("/api/video_poster?src={}&v=2", enc))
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
                let em_remote = format!("https://qzonestyle.gtimg.cn/qzone/em/{code}.gif");
                let em_src = ext_img_proxy_url(&em_remote);
                out.push_str(&format!(
                    r#"<img class="qz-emoji" src="{em_src}" alt="" aria-hidden="true" width="22" height="22" loading="lazy" decoding="async" style="width:1.35em;height:1.35em;vertical-align:-0.25em;display:inline-block;margin:0 1px;" onerror="this.remove()">"#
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
                format!(r#"<img class="avatar-sm" src="{}" alt="用户头像" width="32" height="32" decoding="async">"#, user.avatar_url)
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
        r####"<div style="margin-top:8px;font-size:12px;color:var(--md-sys-color-outline);"><a href="/login" style="color:var(--md-sys-color-primary);text-decoration:underline;text-underline-offset:2px;">登录</a> 后可参与评论</div>"####.to_string()
    };

    format!("{}{}", items_html, input_html)
}

fn owner_avatar_thumb_url(filename: &str) -> String {
    let mut enc = String::with_capacity(filename.len() + 16);
    for b in filename.trim().bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => enc.push(b as char),
            _ => enc.push_str(&format!("%{:02X}", b)),
        }
    }
    format!("/api/thumb?src=%2Fowner_source%2F{}&w=168", enc)
}

fn url_encode_component(raw: &str) -> String {
    let mut enc = String::with_capacity(raw.len() + 16);
    for b in raw.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => enc.push(b as char),
            _ => enc.push_str(&format!("%{:02X}", b)),
        }
    }
    enc
}

fn ext_img_proxy_url(url: &str) -> String {
    let trimmed = url.trim();
    if crate::is_allowed_ext_img_url(trimmed) {
        return format!("/api/ext_img?url={}", url_encode_component(trimmed));
    }
    escape_html(trimmed)
}

fn feed_image_full_url(url: &str) -> String {
    let trimmed = url.trim();
    if crate::is_allowed_ext_img_url(trimmed) {
        return format!("/api/ext_img?url={}", url_encode_component(trimmed));
    }
    escape_html(trimmed)
}

fn feed_image_thumb_url(url: &str) -> String {
    let trimmed = url.trim();
    if crate::is_allowed_ext_img_url(trimmed) {
        let lower = trimmed.to_ascii_lowercase();
        let path_part = lower.split('?').next().unwrap_or(&lower);
        if path_part.ends_with(".gif") || path_part.ends_with(".svg") {
            return format!("/api/ext_img?url={}", url_encode_component(trimmed));
        }
        return format!("/api/thumb?src={}&v=3", url_encode_component(trimmed));
    }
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
    format!("/api/thumb?src={}&v=3", url_encode_component(clean))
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
                    r#"<div class="m3-media-tile single" data-lb-src="{u}" data-lb-video="1" onclick="openFeedLightbox(this)"><img src="{p}" loading="lazy" decoding="async" alt="视频封面" width="480" height="360" class="m3-video-poster-img" style="max-width:100%;max-height:480px;width:auto;height:auto;display:block;"><span class="m3-video-play-badge" aria-hidden="true"><svg width="22" height="22" viewBox="0 0 24 24" fill="currentColor"><polygon points="7 4 20 12 7 20 7 4"/></svg></span></div>"#,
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
            let full = feed_image_full_url(url);
            format!(
                r#"<img src="{thumb}" data-lb-src="{u}" data-lb-video="0" loading="lazy" decoding="async" alt="动态配图" width="480" height="360" onclick="openFeedLightbox(this)" style="max-width:100%;max-height:480px;width:auto;height:auto;border-radius:16px;border:1px solid var(--md-sys-color-outline-variant);display:block;cursor:zoom-in;background:var(--md-sys-color-surface-container-high);">"#,
                thumb = thumb,
                u = full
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
                        r#"<div class="m3-media-tile grid-item" data-lb-src="{u}" data-lb-video="1" onclick="openFeedLightbox(this)"><img src="{p}" loading="lazy" decoding="async" alt="视频封面" width="480" height="360" class="m3-video-poster-img" style="width:100%;height:100%;object-fit:cover;display:block;"><span class="m3-video-play-badge" aria-hidden="true"><svg width="20" height="20" viewBox="0 0 24 24" fill="currentColor"><polygon points="7 4 20 12 7 20 7 4"/></svg></span></div>"#,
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
                let full = feed_image_full_url(url);
                format!(r#"<img src="{thumb}" data-lb-src="{u}" data-lb-video="0" loading="lazy" decoding="async" alt="动态配图" width="360" height="360" onclick="openFeedLightbox(this)" style="cursor:zoom-in;background:var(--md-sys-color-surface-container-high);">"#, thumb = thumb, u = full)
            }
        })
        .collect();
    let cols_cls = if urls.len() == 2 || urls.len() == 4 { "cols-2" } else { "cols-3" };
    format!(r#"<div class="img-grid {cols_cls}">{items}</div>"#)
}

fn strip_tco_links(text: &str) -> String {
    let mut out = Vec::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let mut rebuilt = String::with_capacity(line.len());
        let mut removed_any = false;
        let mut idx = 0;
        while idx < line.len() {
            let rest = &line[idx..];
            let ch = rest.chars().next().unwrap();
            if ch.is_whitespace() {
                rebuilt.push(ch);
                idx += ch.len_utf8();
                continue;
            }
            let tok_end = rest
                .find(|c: char| c.is_whitespace())
                .unwrap_or(rest.len());
            let token = &rest[..tok_end];
            let lower = token.to_ascii_lowercase();
            if lower.starts_with("https://t.co/") || lower.starts_with("http://t.co/") {
                removed_any = true;
            } else {
                rebuilt.push_str(token);
            }
            idx += tok_end;
        }
        if removed_any {
            out.push(rebuilt.trim_end_matches(|c: char| c == ' ' || c == '\t').to_string());
        } else {
            out.push(rebuilt);
        }
    }
    out.join("\n")
        .trim_matches(|c: char| c == '\n' || c == '\r')
        .to_string()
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
        let av_src = if crate::is_allowed_ext_img_url(q.author_avatar.trim()) {
            format!("/api/thumb?src={}&w=64", url_encode_component(q.author_avatar.trim()))
        } else {
            escape_html(q.author_avatar.trim())
        };
        format!(
            r#"<img class="x-quote-avatar" src="{}" onerror="this.style.display='none'" alt="引用作者头像" width="20" height="20" loading="lazy" decoding="async">"#,
            av_src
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
                            r#"<div class="qz-media-tile" data-lb-src="{u}" data-lb-video="1" onclick="openFeedLightbox(this)"><img src="{p}" loading="lazy" decoding="async" alt="视频封面" width="480" height="360" class="m3-video-poster-img" style="{vstyle}"><span class="m3-video-play-badge" aria-hidden="true"><svg width="20" height="20" viewBox="0 0 24 24" fill="currentColor"><polygon points="7 4 20 12 7 20 7 4"/></svg></span></div>"#,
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
                    let full = feed_image_full_url(url);
                    format!(
                        r#"<img src="{thumb}" data-lb-src="{u}" data-lb-video="0" class="qz-media-item" width="360" height="360" loading="lazy" decoding="async" onclick="openFeedLightbox(this)" alt="说说配图">"#,
                        thumb = thumb,
                        u = full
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
                    r#"<img class="qz-comment-avatar" src="{}" alt="{}" width="24" height="24" loading="lazy" decoding="async">"#,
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
                r#"<img src="{}" class="qz-viewer-avatar" alt="我" width="28" height="28" loading="lazy" decoding="async">"#,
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
                    <img src="{avatar_src}" onerror="this.style.display='none'" alt="头像" width="44" height="44" loading="lazy" decoding="async">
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
                    r#"<div class="album-stack-back"><img src="{src}" alt="相册预览" width="320" height="240" loading="lazy" decoding="async"></div>"#,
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
                r#"<img src="{src}" alt="{title}" width="320" height="240" loading="lazy" decoding="async">"#,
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
                            r#"<img src="{}" width="48" height="48" loading="lazy" decoding="async" style="width:48px;height:48px;border-radius:12px;object-fit:cover;flex-shrink:0;border:1px solid var(--md-sys-color-outline-variant);" alt="相册缩略图">"#,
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
            <h1 class="albums-header-title" style="margin:0;">
              <svg width="26" height="26" viewBox="0 0 24 24" fill="none" stroke="var(--md-sys-color-primary)" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M14.5 4h-5L7 7H4a2 2 0 0 0-2 2v9a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2V9a2 2 0 0 0-2-2h-3l-2.5-3z"/><circle cx="12" cy="13" r="3"/></svg>
              <span>相册</span>
            </h1>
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
            r#"<img class="album-hero-bg-media" src="{url}" alt="相册封面" width="1200" height="400" decoding="async">"#,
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
                  <img src="{u}" alt="相册照片" width="400" height="400" loading="lazy" decoding="async">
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
                      <img class="avatar-sm" src="{avatar_src}" onerror="this.style.display='none'" alt="头像" width="32" height="32" loading="lazy" decoding="async">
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
                            format!(r#"<img src="{esc_url}" alt="相册封面" width="320" height="240" loading="lazy" decoding="async" style="width:100%;height:100%;object-fit:cover;display:block;">"#)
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
                      <img class="avatar-sm" src="{avatar_src}" onerror="this.style.display='none'" alt="头像" width="32" height="32" loading="lazy" decoding="async">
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
        "/api/thumb?src=%2Fowner_source%2Favatar.jpg&w=168".to_string()
    } else if raw_avatar == "/owner_source/avatar.jpg" {
        "/api/thumb?src=%2Fowner_source%2Favatar.jpg&w=168".to_string()
    } else if raw_avatar.starts_with('/') || raw_avatar.starts_with("http") {
        raw_avatar.to_string()
    } else {
        owner_avatar_thumb_url(raw_avatar)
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
        "/api/thumb?src=%2Fowner_source%2Favatar.jpg&w=168".to_string()
    } else if raw_avatar == "/owner_source/avatar.jpg" {
        "/api/thumb?src=%2Fowner_source%2Favatar.jpg&w=168".to_string()
    } else if raw_avatar.starts_with('/') || raw_avatar.starts_with("http") {
        raw_avatar.to_string()
    } else {
        owner_avatar_thumb_url(raw_avatar)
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
            if auto_name == "AcFun" {
                let acfun_logo = ext_img_proxy_url("https://ali-imgs.acfun.cn/kos/nlav10360/static/common/widget/header/img/acfunlogo.11a9841251f31e1a3316.svg");
                return format!(
                    r#"<a href="{}" target="_blank" rel="noopener" class="social-chip social-chip-acfun" title="AcFun" aria-label="AcFun"><img src="{}" alt="AcFun" class="social-logo-acfun" loading="lazy" decoding="async"></a>"#,
                    escape_html(&s.url),
                    acfun_logo,
                );
            }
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
        "/api/thumb?src=%2Fowner_source%2Favatar.jpg&w=168".to_string()
    } else if raw_avatar == "/owner_source/avatar.jpg" {
        "/api/thumb?src=%2Fowner_source%2Favatar.jpg&w=168".to_string()
    } else if raw_avatar.starts_with('/') || raw_avatar.starts_with("http") {
        raw_avatar.to_string()
    } else {
        owner_avatar_thumb_url(raw_avatar)
    };

    let intro_block = if zone.intro_md.trim().is_empty() {
        String::new()
    } else {
        let intro_json =
            serde_json::to_string(zone.intro_md.trim()).unwrap_or_else(|_| "\"\"".to_string());
        let intro_ssr = render_markdown_ssr(zone.intro_md.trim());
        format!(
            r#"
            <div style="margin-top:14px;padding-top:14px;border-top:1px solid var(--md-sys-color-outline-variant);">
              <script type="application/json" class="md-json-source">{intro_json}</script>
              <div class="md-rich-body md-rich-target" data-ssr-rendered="1">{intro_ssr}</div>
            </div>
            "#,
            intro_json = intro_json,
            intro_ssr = intro_ssr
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
            <img class="owner-avatar" src="{avatar_src}" onerror="this.style.display='none'" alt="{owner_name} 的头像" width="84" height="84" fetchpriority="high" decoding="async">
            <div>
              <h1 class="owner-name" style="margin:0;">
                <span>{owner_name}</span>
                {badge_html}
              </h1>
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
        "/api/thumb?src=%2Fowner_source%2Favatar.jpg&w=168".to_string()
    } else if raw_avatar == "/owner_source/avatar.jpg" {
        "/api/thumb?src=%2Fowner_source%2Favatar.jpg&w=168".to_string()
    } else if raw_avatar.starts_with('/') || raw_avatar.starts_with("http") {
        raw_avatar.to_string()
    } else {
        owner_avatar_thumb_url(raw_avatar)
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
                      : `<img src="${escHtml(u)}" data-lb-src="${escHtml(u)}" data-lb-video="0" class="qz-media-item" width="360" height="360" loading="lazy" decoding="async" onclick="openFeedLightbox(this)" alt="说说配图">`;
                  }).join('')}</div>`
                : '';
              const card = document.createElement('article');
              const st = window.__MOMENT_CARD_STYLE__;
              card.className = 'qz-moment-card' + (st && st !== 'default' ? ' qz-style-' + st : '');
              card.id = 'moment-' + newId;
              card.innerHTML = `
                <div class="qz-header">
                  <div class="qz-user-left">
                    <div class="qz-avatar-wrap"><div class="qz-avatar-ring"><img src="/api/thumb?src=%2Fowner_source%2Favatar.jpg&w=96" onerror="this.style.display='none'" alt="头像" width="44" height="44" loading="lazy" decoding="async"></div></div>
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
          <h1 style="font-size:18px;font-weight:700;margin:0;">说说</h1>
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
          <h1 style="font-size:15px;font-weight:700;letter-spacing:1.4px;color:var(--md-sys-color-outline);margin:0;">TIMELINE</h1>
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

fn format_iso8601_utc8(ts: i64) -> String {
    let s = ts.max(0) + 8 * 3600;
    let rem = s.rem_euclid(86400);
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
    let ss = rem % 60;
    let (y, m, d) = utc8_ymd(ts);
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}+08:00", y, m, d, hh, mm, ss)
}

fn is_safe_url_ssr(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    !lower.starts_with("javascript:")
        && !lower.starts_with("vbscript:")
        && !lower.starts_with("data:text/html")
}

fn strip_qzone_hidden_placeholders(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut pos = 0usize;
    while pos < len {
        if bytes[pos] == b'<'
            && pos + 4 <= len
            && bytes[pos..pos + 4].eq_ignore_ascii_case(b"<div")
            && (pos + 4 == len
                || bytes[pos + 4].is_ascii_whitespace()
                || bytes[pos + 4] == b'>')
        {
            if let Some(gt_rel) = raw[pos..].find('>') {
                let open_end = pos + gt_rel + 1;
                let open_tag_lower = raw[pos..open_end].to_ascii_lowercase();
                if open_tag_lower.contains("sx-ct-s")
                    || open_tag_lower.contains("sx-ct-e")
                    || open_tag_lower.contains("sx-pr-s")
                    || open_tag_lower.contains("sx-pr-e")
                {
                    let mut k = open_end;
                    while k < len && bytes[k].is_ascii_whitespace() {
                        k += 1;
                    }
                    if k + 6 <= len && bytes[k..k + 6].eq_ignore_ascii_case(b"</div>") {
                        pos = k + 6;
                        continue;
                    }
                }
            }
        }
        let ch = raw[pos..].chars().next().unwrap();
        out.push(ch);
        pos += ch.len_utf8();
    }
    out
}

fn strip_trailing_nbsp_html(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut pos = 0usize;

    let trim_out_nbsp = |buf: &mut String| {
        let b = buf.as_bytes();
        let mut cut = b.len();
        let mut saw_nbsp = false;
        loop {
            if cut >= 6 && b[cut - 6..cut].eq_ignore_ascii_case(b"&nbsp;") {
                cut -= 6;
                saw_nbsp = true;
            } else if cut >= 6 && b[cut - 6..cut].eq_ignore_ascii_case(b"&#160;") {
                cut -= 6;
                saw_nbsp = true;
            } else if cut >= 1 && (b[cut - 1] == b' ' || b[cut - 1] == b'\t') {
                cut -= 1;
            } else {
                break;
            }
        }
        if saw_nbsp && cut > 0 && b[cut - 1] != b'>' {
            buf.truncate(cut);
        }
    };

    while pos < len {
        if bytes[pos] == b'<' {
            let rem = &bytes[pos..];
            let is_boundary = (rem.len() >= 6 && rem[..6].eq_ignore_ascii_case(b"</div>"))
                || (rem.len() >= 4 && rem[..4].eq_ignore_ascii_case(b"</p>"))
                || (rem.len() >= 7 && rem[..7].eq_ignore_ascii_case(b"</span>"))
                || (rem.len() >= 5 && rem[..5].eq_ignore_ascii_case(b"</li>"))
                || (rem.len() >= 3
                    && rem[..3].eq_ignore_ascii_case(b"<br")
                    && (rem.len() == 3 || matches!(rem[3], b' ' | b'/' | b'>')));
            if is_boundary {
                trim_out_nbsp(&mut out);
            }
        } else if bytes[pos] == b'\n' {
            trim_out_nbsp(&mut out);
        }
        let ch = raw[pos..].chars().next().unwrap();
        out.push(ch);
        pos += ch.len_utf8();
    }
    trim_out_nbsp(&mut out);
    out
}

fn sanitize_embed_html_ssr(raw: &str) -> String {
    let mut s = strip_trailing_nbsp_html(&strip_qzone_hidden_placeholders(raw));
    for tag in ["script", "object", "embed", "applet", "base", "meta", "link", "form"] {
        let open_pat = format!("<{} ", tag);
        let open_pat2 = format!("<{}>", tag);
        let close_pat = format!("</{}>", tag);
        loop {
            let lower = s.to_ascii_lowercase();
            let pos = lower.find(&open_pat).or_else(|| lower.find(&open_pat2));
            let Some(start) = pos else { break; };
            if let Some(rel_end) = lower[start..].find(&close_pat) {
                let end = start + rel_end + close_pat.len();
                s.replace_range(start..end, "");
            } else if let Some(rel_gt) = lower[start..].find('>') {
                s.replace_range(start..start + rel_gt + 1, "");
            } else {
                s.truncate(start);
                break;
            }
        }
    }
    // Strip inline event handlers like onclick=... / onerror=...
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace()
            && i + 3 < bytes.len()
            && (bytes[i + 1] == b'o' || bytes[i + 1] == b'O')
            && (bytes[i + 2] == b'n' || bytes[i + 2] == b'N')
            && bytes[i + 3].is_ascii_alphabetic()
        {
            let mut j = i + 3;
            while j < bytes.len() && bytes[j].is_ascii_alphabetic() {
                j += 1;
            }
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'=' {
                j += 1;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < bytes.len() && (bytes[j] == b'"' || bytes[j] == b'\'') {
                    let q = bytes[j];
                    j += 1;
                    while j < bytes.len() && bytes[j] != q {
                        j += 1;
                    }
                    if j < bytes.len() {
                        j += 1;
                    }
                } else {
                    while j < bytes.len() && !bytes[j].is_ascii_whitespace() && bytes[j] != b'>' {
                        j += 1;
                    }
                }
                i = j;
                continue;
            }
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn is_safe_inline_html_tag(tag_name: &str) -> bool {
    matches!(
        tag_name,
        "a" | "abbr" | "b" | "bdi" | "bdo" | "big" | "br" | "center" | "cite" | "code"
            | "data" | "del" | "dfn" | "div" | "em" | "font" | "hr" | "i" | "img" | "ins"
            | "kbd" | "mark" | "p" | "q" | "rp" | "rt" | "ruby" | "s" | "samp" | "small"
            | "span" | "strong" | "sub" | "sup" | "time" | "u" | "var" | "wbr"
    )
}

fn is_block_html_start(trimmed: &str) -> Option<&'static str> {
    if !trimmed.starts_with('<') {
        return None;
    }
    if trimmed.starts_with("<!--") {
        return Some("comment");
    }
    let rest = &trimmed[1..];
    let end = rest
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(rest.len());
    let tag = rest[..end].to_ascii_lowercase();
    match tag.as_str() {
        "div" => Some("div"),
        "section" => Some("section"),
        "article" => Some("article"),
        "aside" => Some("aside"),
        "header" => Some("header"),
        "footer" => Some("footer"),
        "nav" => Some("nav"),
        "main" => Some("main"),
        "details" => Some("details"),
        "summary" => Some("summary"),
        "table" => Some("table"),
        "figure" => Some("figure"),
        "figcaption" => Some("figcaption"),
        "center" => Some("center"),
        "style" => Some("style"),
        "svg" => Some("svg"),
        "blockquote" => Some("blockquote"),
        "pre" => Some("pre"),
        "ul" => Some("ul"),
        "ol" => Some("ol"),
        "dl" => Some("dl"),
        "iframe" => Some("iframe"),
        "video" => Some("video"),
        "audio" => Some("audio"),
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "p" => Some("p"),
        "img" | "br" | "hr" | "source" => Some("void"),
        _ => None,
    }
}

fn is_md_table_sep(line: &str) -> bool {
    let t = line.trim();
    if !t.contains('|') || !t.contains('-') {
        return false;
    }
    t.chars().all(|c| c == '|' || c == '-' || c == ':' || c.is_whitespace())
}

fn parse_md_table_row(row: &str) -> Vec<String> {
    let mut s = row.trim();
    if let Some(r) = s.strip_prefix('|') {
        s = r;
    }
    if let Some(r) = s.strip_suffix('|') {
        s = r;
    }
    s.split('|').map(|c| c.trim().to_string()).collect()
}

fn render_inline_markdown_ssr(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 32);
    let mut i = 0;
    let len = raw.len();

    while i < len {
        let rest = &raw[i..];

        // 1. Safe inline HTML tag pass-through
        if rest.starts_with('<') {
            if let Some(gt) = rest.find('>') {
                let candidate = &rest[..=gt];
                let inner = candidate[1..gt].trim();
                let inner_no_slash = inner.strip_prefix('/').unwrap_or(inner).trim_start();
                let name_end = inner_no_slash
                    .find(|c: char| !c.is_ascii_alphanumeric())
                    .unwrap_or(inner_no_slash.len());
                let tag_name = inner_no_slash[..name_end].to_ascii_lowercase();
                if !tag_name.is_empty() && is_safe_inline_html_tag(&tag_name) {
                    out.push_str(&sanitize_embed_html_ssr(candidate));
                    i += gt + 1;
                    continue;
                }
            }
        }

        // 2. Inline code `...`
        if rest.starts_with('`') {
            if let Some(end) = rest[1..].find('`') {
                if end > 0 {
                    out.push_str("<code>");
                    out.push_str(&escape_html(&rest[1..1 + end]));
                    out.push_str("</code>");
                    i += end + 2;
                    continue;
                }
            }
        }

        // 3. Nested badge link [![alt](imgUrl)](linkUrl)
        if rest.starts_with("[![") {
            if let Some(alt_end) = rest[3..].find("](") {
                let alt = &rest[3..3 + alt_end];
                let after_img_open = &rest[3 + alt_end + 2..];
                if let Some(img_end) = after_img_open.find(")](") {
                    let img_url = after_img_open[..img_end].replace("\\&", "&");
                    let after_link_open = &after_img_open[img_end + 3..];
                    if let Some(link_end) = after_link_open.find(')') {
                        let link_url = after_link_open[..link_end].replace("\\&", "&");
                        if is_safe_url_ssr(&img_url) && is_safe_url_ssr(&link_url) {
                            out.push_str(&format!(
                                r#"<a href="{}" target="_blank" rel="noopener" style="display:inline-block;vertical-align:middle;margin:2px 4px 2px 0;"><img src="{}" alt="{}" loading="lazy" decoding="async" style="height:24px;width:auto;border-radius:4px;margin:0;"></a>"#,
                                escape_html(&link_url),
                                escape_html(&img_url),
                                escape_html(alt),
                            ));
                            i += 3 + alt_end + 2 + img_end + 3 + link_end + 1;
                            continue;
                        }
                    }
                }
            }
        }

        // 4. Markdown image ![alt](url)
        if rest.starts_with("![") {
            if let Some(alt_end) = rest[2..].find("](") {
                let alt = &rest[2..2 + alt_end];
                let after_open = &rest[2 + alt_end + 2..];
                if let Some(url_end) = after_open.find(')') {
                    let img_url = after_open[..url_end].replace("\\&", "&");
                    if is_safe_url_ssr(&img_url) {
                        let is_badge = img_url.contains("shields.io") || img_url.contains("badge");
                        let style = if is_badge {
                            "height:24px;width:auto;border-radius:4px;display:inline-block;vertical-align:middle;margin:2px 4px 2px 0;"
                        } else {
                            "max-width:100%;border-radius:12px;margin:6px 0;"
                        };
                        out.push_str(&format!(
                            r#"<img src="{}" alt="{}" loading="lazy" decoding="async" style="{}">"#,
                            ext_img_proxy_url(&img_url),
                            escape_html(alt),
                            style,
                        ));
                        i += 2 + alt_end + 2 + url_end + 1;
                        continue;
                    }
                }
            }
        }

        // 5. Markdown link [text](url)
        if rest.starts_with('[') {
            if let Some(txt_end) = rest[1..].find("](") {
                let txt = &rest[1..1 + txt_end];
                if !txt.contains('[') {
                    let after_open = &rest[1 + txt_end + 2..];
                    if let Some(url_end) = after_open.find(')') {
                        let href = after_open[..url_end].trim();
                        if !href.is_empty() && is_safe_url_ssr(href) {
                            out.push_str(&format!(
                                r#"<a href="{}" target="_blank" rel="noopener">{}</a>"#,
                                escape_html(href),
                                render_inline_markdown_ssr(txt),
                            ));
                            i += 1 + txt_end + 2 + url_end + 1;
                            continue;
                        }
                    }
                }
            }
        }

        // 6. Bold **...**
        if rest.starts_with("**") {
            if let Some(end) = rest[2..].find("**") {
                if end > 0 {
                    out.push_str("<strong>");
                    out.push_str(&render_inline_markdown_ssr(&rest[2..2 + end]));
                    out.push_str("</strong>");
                    i += end + 4;
                    continue;
                }
            }
        }

        // 7. Strikethrough ~~...~~
        if rest.starts_with("~~") {
            if let Some(end) = rest[2..].find("~~") {
                if end > 0 {
                    out.push_str("<del>");
                    out.push_str(&render_inline_markdown_ssr(&rest[2..2 + end]));
                    out.push_str("</del>");
                    i += end + 4;
                    continue;
                }
            }
        }

        // 8. Italic *...*
        if rest.starts_with('*') && !rest.starts_with("**") {
            if let Some(end) = rest[1..].find('*') {
                if end > 0 && !rest[1..1 + end].starts_with(' ') {
                    out.push_str("<em>");
                    out.push_str(&render_inline_markdown_ssr(&rest[1..1 + end]));
                    out.push_str("</em>");
                    i += end + 2;
                    continue;
                }
            }
        }

        let ch = rest.chars().next().unwrap();
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
        i += ch.len_utf8();
    }
    out
}

fn parse_ordered_list_item(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    let dot_idx = trimmed.find(". ")?;
    if dot_idx == 0 || dot_idx > 4 {
        return None;
    }
    if trimmed[..dot_idx].chars().all(|c| c.is_ascii_digit()) {
        Some(&trimmed[dot_idx + 2..])
    } else {
        None
    }
}

fn render_markdown_ssr(md: &str) -> String {
    let normalized = md.replace("\r\n", "\n");
    let owned_lines: Vec<String> = normalized
        .split('\n')
        .filter_map(|ln| {
            if ln.trim().is_empty() {
                return Some(ln.to_string());
            }
            let cleaned = strip_trailing_nbsp_html(&strip_qzone_hidden_placeholders(ln));
            if cleaned.trim().is_empty() {
                None
            } else {
                Some(cleaned)
            }
        })
        .collect();
    let lines: Vec<&str> = owned_lines.iter().map(|s| s.as_str()).collect();
    let mut out = String::with_capacity(normalized.len() + 256);
    let mut i = 0usize;
    let mut heading_idx = 0usize;

    while i < lines.len() {
        let raw = lines[i];
        let t = raw.trim();

        // A. Fenced code block ```
        if let Some(after_fence) = t.strip_prefix("```") {
            let lang = after_fence.trim();
            let mut buf = Vec::new();
            i += 1;
            while i < lines.len() && !lines[i].trim().starts_with("```") {
                buf.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            let badge = if !lang.is_empty() {
                format!(
                    r#"<div style="font-size:11px;color:var(--md-sys-color-primary);margin-bottom:4px;font-weight:600;">{}</div>"#,
                    escape_html(lang)
                )
            } else {
                String::new()
            };
            let lang_clean: String = lang
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_' || *c == '+')
                .collect();
            let cls_attr = if !lang_clean.is_empty() {
                format!(r#" class="language-{}""#, escape_html(&lang_clean))
            } else {
                String::new()
            };
            out.push_str(&format!(
                "<pre>{}<code{}>{}</code></pre>",
                badge,
                cls_attr,
                escape_html(&buf.join("\n"))
            ));
            continue;
        }

        // B. Markdown table
        if t.starts_with('|') && i + 1 < lines.len() && is_md_table_sep(lines[i + 1]) {
            let headers = parse_md_table_row(raw);
            i += 2;
            let mut body_rows = Vec::new();
            while i < lines.len() && lines[i].trim().starts_with('|') {
                body_rows.push(parse_md_table_row(lines[i]));
                i += 1;
            }
            let ths: String = headers
                .iter()
                .map(|h| format!("<th>{}</th>", render_inline_markdown_ssr(h)))
                .collect();
            let trs: String = body_rows
                .iter()
                .map(|r| {
                    let tds: String = r
                        .iter()
                        .map(|c| format!("<td>{}</td>", render_inline_markdown_ssr(c)))
                        .collect();
                    format!("<tr>{}</tr>", tds)
                })
                .collect();
            out.push_str(&format!(
                r#"<div class="md-table-wrap"><table class="md-table"><thead><tr>{}</tr></thead><tbody>{}</tbody></table></div>"#,
                ths, trs
            ));
            continue;
        }

        // C. Embedded HTML blocks
        if let Some(tag_kind) = is_block_html_start(t) {
            if tag_kind == "void" || tag_kind == "comment" {
                out.push_str(&sanitize_embed_html_ssr(raw));
                i += 1;
                continue;
            }
            let close_tag = format!("</{}>", tag_kind);
            let open_prefix = format!("<{}", tag_kind);
            let mut depth: isize = 0;
            let mut buf = Vec::new();
            while i < lines.len() {
                let ln = lines[i];
                let lower = ln.to_ascii_lowercase();
                depth += lower.matches(&open_prefix).count() as isize;
                depth -= lower.matches(&close_tag).count() as isize;
                buf.push(ln);
                i += 1;
                if depth <= 0 {
                    break;
                }
            }
            out.push_str(&sanitize_embed_html_ssr(&buf.join("\n")));
            continue;
        }

        if t.is_empty() {
            out.push_str(r#"<div style="height:8px;"></div>"#);
            i += 1;
            continue;
        }

        if t == "---" || t == "***" {
            out.push_str("<hr>");
            i += 1;
            continue;
        }

        if let Some(rest) = t.strip_prefix("#### ") {
            out.push_str(&format!("<h4>{}</h4>", render_inline_markdown_ssr(rest.trim())));
            i += 1;
            continue;
        }

        if let Some(rest) = t.strip_prefix("### ") {
            let id = heading_idx;
            if !rest.trim().is_empty() {
                heading_idx += 1;
            }
            out.push_str(&format!(
                r#"<h3 id="sec-h-{}" style="scroll-margin-top:24px;">{}</h3>"#,
                id,
                render_inline_markdown_ssr(rest.trim())
            ));
            i += 1;
            continue;
        }

        if let Some(rest) = t.strip_prefix("## ") {
            let id = heading_idx;
            if !rest.trim().is_empty() {
                heading_idx += 1;
            }
            out.push_str(&format!(
                r#"<h2 id="sec-h-{}" style="scroll-margin-top:24px;">{}</h2>"#,
                id,
                render_inline_markdown_ssr(rest.trim())
            ));
            i += 1;
            continue;
        }

        if let Some(rest) = t.strip_prefix("# ") {
            let id = heading_idx;
            if !rest.trim().is_empty() {
                heading_idx += 1;
            }
            out.push_str(&format!(
                r#"<h1 id="sec-h-{}" style="scroll-margin-top:24px;">{}</h1>"#,
                id,
                render_inline_markdown_ssr(rest.trim())
            ));
            i += 1;
            continue;
        }

        if let Some(rest) = raw.strip_prefix("> ") {
            out.push_str(&format!("<blockquote>{}</blockquote>", render_inline_markdown_ssr(rest)));
            i += 1;
            continue;
        }

        if raw.starts_with("- ") || raw.starts_with("* ") {
            out.push_str(r#"<ul style="margin:6px 0;padding-left:22px;">"#);
            while i < lines.len() && (lines[i].starts_with("- ") || lines[i].starts_with("* ")) {
                out.push_str(&format!("<li>{}</li>", render_inline_markdown_ssr(&lines[i][2..])));
                i += 1;
            }
            out.push_str("</ul>");
            continue;
        }

        if parse_ordered_list_item(raw).is_some() {
            out.push_str(r#"<ol style="margin:6px 0;padding-left:22px;">"#);
            while i < lines.len() {
                if let Some(item_txt) = parse_ordered_list_item(lines[i]) {
                    out.push_str(&format!("<li>{}</li>", render_inline_markdown_ssr(item_txt)));
                    i += 1;
                } else {
                    break;
                }
            }
            out.push_str("</ol>");
            continue;
        }

        let inline_html = render_inline_markdown_ssr(raw);
        if !inline_html.trim().is_empty() {
            out.push_str(&format!("<p>{}</p>", inline_html));
        }
        i += 1;
    }

    out
}

fn strip_markdown_plain(md: &str, max_chars: usize) -> String {
    let mut in_fence = false;
    let mut plain = String::new();
    for raw_line in md.lines() {
        let t = raw_line.trim();
        if t.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || t.is_empty() || t == "---" || t == "***" || is_md_table_sep(t) {
            continue;
        }
        let mut cleaned = t
            .trim_start_matches('#')
            .trim_start_matches('>')
            .trim_start_matches("- ")
            .trim_start_matches("* ")
            .trim()
            .to_string();
        // Strip simple HTML tags
        while let Some(lt) = cleaned.find('<') {
            if let Some(gt) = cleaned[lt..].find('>') {
                cleaned.replace_range(lt..lt + gt + 1, " ");
            } else {
                break;
            }
        }
        // Convert [text](url) and remove ![alt](url)
        while let Some(start) = cleaned.find("![") {
            if let Some(end) = cleaned[start..].find(')') {
                cleaned.replace_range(start..start + end + 1, "");
            } else {
                break;
            }
        }
        while let Some(start) = cleaned.find('[') {
            if let Some(mid) = cleaned[start + 1..].find("](") {
                let after = &cleaned[start + 1 + mid + 2..];
                if let Some(end) = after.find(')') {
                    let txt = cleaned[start + 1..start + 1 + mid].to_string();
                    cleaned.replace_range(start..start + 1 + mid + 2 + end + 1, &txt);
                    continue;
                }
            }
            break;
        }
        let cleaned = cleaned
            .replace("&nbsp;", " ")
            .replace("&#160;", " ")
            .replace("&ensp;", " ")
            .replace("&emsp;", " ")
            .replace("&quot;", "\"")
            .replace("&#39;", "'")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&")
            .replace("**", "")
            .replace("~~", "")
            .replace('`', "")
            .replace('*', "");
        for word in cleaned.split_whitespace() {
            if !plain.is_empty() {
                plain.push(' ');
            }
            plain.push_str(word);
            if plain.chars().count() >= max_chars + 10 {
                break;
            }
        }
        if plain.chars().count() >= max_chars + 10 {
            break;
        }
    }
    if plain.chars().count() > max_chars {
        let mut truncated: String = plain.chars().take(max_chars).collect();
        truncated.push('…');
        truncated
    } else {
        plain
    }
}

/// 日志详情页 `/log/:id`（左侧 CONTENTS 章节滚动高亮 + 自动统计字数/阅读时间 + 底部评论区）
/// 4. 日志阅读全文页 `/log/{id}`
pub async fn log_detail_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::extract::Path(id): axum::extract::Path<i64>,
) -> (axum::http::StatusCode, Html<String>) {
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
        return (
            axum::http::StatusCode::NOT_FOUND,
            Html(m3_shell(
                &format!("未找到日志 - {}", blog_title),
                blog_title,
                &action_btn,
                &not_found,
            )),
        );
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

    let rendered_body_html = render_markdown_ssr(&meta.body);
    let article_desc = if !meta.summary.trim().is_empty() {
        meta.summary.trim().chars().take(150).collect::<String>()
    } else {
        strip_markdown_plain(&meta.body, 150)
    };
    let canonical_path = format!("/log/{}", diary.id);
    let published_iso = format_iso8601_utc8(diary.created_at);
    let modified_iso = format_iso8601_utc8(diary.updated_at.max(diary.created_at));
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

            <div id="logArticleBody" class="md-rich-body">{rendered_body_html}</div>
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
        rendered_body_html = rendered_body_html,
        comment_count = comments.len(),
        diary_like_btn = diary_like_btn,
        comments_section_html = comments_section_html,
    );

    (
        axum::http::StatusCode::OK,
        Html(m3_shell_with_seo(
            &format!("{} - {}", meta.title, blog_title),
            blog_title,
            &action_btn,
            &body,
            Some(ArticleSeoMeta {
                canonical_path: &canonical_path,
                description: &article_desc,
                headline: &meta.title,
                published_iso: &published_iso,
                modified_iso: &modified_iso,
            }),
        )),
    )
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
                        r#"<img class="avatar-sm" style="width:36px;height:36px;" src="{}" alt="头像" width="36" height="36" loading="lazy" decoding="async">"#,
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
               <h1 style="font-size:18px;font-weight:700;margin:0;">留言板</h1>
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
            r#"<img src="{}" alt="头像" width="48" height="48" loading="lazy" decoding="async" style="width:48px;height:48px;border-radius:50%;object-fit:cover;border:1px solid var(--md-sys-color-outline-variant);flex-shrink:0;">"#,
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
        <div class="gb-wall-stage" data-entries="{data_attr}" style="position:relative;width:100%;height:112px;overflow:hidden;margin-top:4px;contain:layout style paint;"></div>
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

            let stageW = 600;
            const pillWidthMap = new WeakMap();
            let pillRo = null;
            if (typeof ResizeObserver !== 'undefined') {{
              new ResizeObserver((entries) => {{
                for (const entry of entries) {{
                  if (entry.contentRect && entry.contentRect.width > 0) {{
                    stageW = entry.contentRect.width;
                  }}
                }}
              }}).observe(stage);
              pillRo = new ResizeObserver((entries) => {{
                for (const entry of entries) {{
                  const obj = pillWidthMap.get(entry.target);
                  if (obj && entry.contentRect && entry.contentRect.width > 0) {{
                    obj.w = entry.contentRect.width + 24;
                  }}
                  pillRo.unobserve(entry.target);
                }}
              }});
            }} else {{
              stageW = stage.clientWidth || 600;
              window.addEventListener('resize', () => {{
                stageW = stage.clientWidth || 600;
              }}, {{ passive: true }});
            }}

            function spawnPill(item, rowIdx) {{
              const pill = document.createElement('div');
              pill.className = 'gb-danmaku-pill';
              pill.style.top = ROW_TOPS[rowIdx] + 'px';

              if (item.avatar) {{
                const img = document.createElement('img');
                img.className = 'avatar-sm';
                img.style.cssText = 'width:20px;height:20px;';
                img.src = item.avatar;
                img.alt = '';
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

              const estW = Math.max(96, (item.text || '').length * 14 + 48);
              const obj = {{ id: item.id, el: pill, x: stageW, w: estW }};
              pill.style.transform = `translate3d(${{obj.x}}px, 0, 0)`;
              stage.appendChild(pill);
              if (pillRo) {{
                pillWidthMap.set(pill, obj);
                pillRo.observe(pill);
              }}

              activeIds.add(item.id);
              rowItems[rowIdx].push(obj);
            }}

            let lastTime = performance.now();
            let spawnCooldown = 0;
            let rafId = 0;
            let inView = true;

            function startLoop() {{
              if (rafId || !inView || document.hidden || !stage.isConnected) return;
              lastTime = performance.now();
              rafId = requestAnimationFrame(tick);
            }}
            function stopLoop() {{
              if (rafId) {{
                cancelAnimationFrame(rafId);
                rafId = 0;
              }}
            }}

            function tick(now) {{
              rafId = 0;
              if (!inView || document.hidden || !stage.isConnected) return;
              const dt = Math.min(0.05, (now - lastTime) / 1000);
              lastTime = now;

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

              rafId = requestAnimationFrame(tick);
            }}

            if (typeof IntersectionObserver !== 'undefined') {{
              const io = new IntersectionObserver((entries) => {{
                const entry = entries[0];
                inView = !!(entry && entry.isIntersecting);
                if (inView) startLoop(); else stopLoop();
              }}, {{ rootMargin: '80px 0px' }});
              io.observe(stage);
            }}
            document.addEventListener('visibilitychange', () => {{
              if (document.hidden) stopLoop(); else startLoop();
            }});
            startLoop();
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
                         <img src="{esc_u}" alt="预览图" width="320" height="240" loading="lazy" decoding="async" style="width:100%;height:100%;object-fit:cover;display:block;">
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
              img.alt = '';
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
    if host == "wa.me" || has("whatsapp") {
        return r#"<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 11.5a8.38 8.38 0 0 1-.9 3.8 8.5 8.5 0 0 1-7.6 4.7 8.38 8.38 0 0 1-3.8-.9L3 21l1.9-5.7a8.38 8.38 0 0 1-.9-3.8 8.5 8.5 0 0 1 4.7-7.6 8.38 8.38 0 0 1 3.8-.9h.5a8.48 8.48 0 0 1 8 8v.5Z"/><path d="M9.5 9.2c.2-.4.5-.5.8-.5.2 0 .4 0 .6.4l.7 1.6c.1.3 0 .5-.1.7l-.5.6c-.1.1-.2.3-.1.5.3.6.9 1.4 1.8 1.9.2.1.4.1.5 0l.7-.5c.2-.1.4-.2.7-.1l1.5.7c.3.2.4.4.4.6 0 .4-.2.9-.7 1.2-.5.3-1.2.4-2.1.1-1.3-.4-2.8-1.4-4-3-.9-1.2-1.2-2.2-1.1-3.1.1-.4.3-.8.6-1.1Z"/></svg>"#.to_string();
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
            r#"<span class="social-m3-mask" style="-webkit-mask-image:url('{0}');mask-image:url('{0}');"><img src="{0}" alt="" width="1" height="1" loading="lazy" decoding="async" aria-hidden="true" style="width:0;height:0;opacity:0;position:absolute;" onerror="this.parentElement.remove()"></span>"#,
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
                      <img src="/api/thumb?src=%2Fowner_source%2Favatar.jpg&w=96" alt="{owner}" class="avatar-sm" width="34" height="34" loading="lazy" decoding="async" style="width:34px;height:34px;flex-shrink:0;">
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
              <h1 style="font-size:1.5em;font-weight:700;margin:0;">匿问我答</h1>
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
