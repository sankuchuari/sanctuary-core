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
use axum::extract::Path;
use crate::config::ZoneSetting;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use crate::content_db::CommentRecord;

fn format_photo_ts(ts: i64) -> String {
    format_utc8_ts(ts)
}



fn render_diary_meta_items(
    author: Option<&str>,
    created_at: i64,
    updated_at: i64,
    markdown_body: &str,
) -> String {
    let char_count = markdown_body.chars().filter(|c| !c.is_whitespace()).count();
    let read_mins = (char_count / 350).max(1);
    let mut parts = Vec::new();
    if let Some(name) = author {
        parts.push(format!("<span>✍ {}</span>", escape_html(name)));
    }
    parts.push(format!("<span>发布于 {}</span>", format_cn_full_date(created_at)));
    if updated_at > created_at + 60 {
        parts.push(format!("<span>↻ 更新于 {}</span>", format_cn_full_date(updated_at)));
    }
    parts.push(format!("<span>约 {} 字 · {} 分钟阅读</span>", char_count, read_mins));
    format!(r#"<div class="log-card-dates">{}</div>"#, parts.join(""))
}

fn render_diary_preview_card(
    d: &content_db::DiaryRecord,
    owner_name: &str,
    _show_timeline_id: bool,
    is_owner: bool,
) -> String {
    let meta = parse_diary_front_matter(&d.markdown, d.id);
    let dates_html = render_diary_meta_items(None, d.created_at, d.updated_at, &meta.body);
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
window.toggleQzoneLike = async (targetType, targetId, btn) => {
  try {
    const res = await fetch('/api/like', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ target_type: targetType, target_id: targetId })
    });
    if (!res.ok) return;
    const data = await res.json();
    btn.classList.toggle('liked', !!data.liked);
    const svg = btn.querySelector('svg');
    if (svg) svg.setAttribute('fill', data.liked ? 'currentColor' : 'none');

    const row = document.getElementById(`qz-likes-row-${targetId}`);
    if (!row) return;
    const users = data.liked_users || [];
    if (users.length === 0 && (!data.likes || data.likes <= 0)) {
      row.style.display = 'none';
      return;
    }
    row.style.display = 'flex';
    const text = users.length > 1
      ? `${users.slice(0, 12).join('、')} 等${Math.max(data.likes, users.length)}人赞了`
      : users.length === 1
        ? `${users[0]} 赞了`
        : `${data.likes} 人赞了`;
    row.innerHTML = `
      <svg class="qz-likes-icon" width="16" height="16" viewBox="0 0 24 24" fill="currentColor">
        <path d="M2 20h2c.55 0 1-.45 1-1v-9c0-.55-.45-1-1-1H2v11zm19.83-7.12c.11-.25.17-.52.17-.8V11c0-1.1-.9-2-2-2h-5.5l.92-4.65c.05-.22.02-.46-.08-.66-.23-.45-.52-.86-.88-1.22L14 2 7.59 8.41C7.21 8.79 7 9.3 7 9.83v7.84C7 18.95 8.05 20 9.34 20h8.11c.7 0 1.36-.37 1.72-.97l2.66-6.15z"/>
      </svg>
      <span>${text}</span>
    `;
  } catch (e) {
    console.error(e);
  }
};

window.submitQzoneComment = async (ev, targetType, targetId) => {
  ev.preventDefault();
  const input = document.getElementById(`qz-comment-input-${targetId}`);
  if (!input) return false;
  const content = input.value.trim();
  if (!content) return false;

  input.disabled = true;
  try {
    const res = await fetch('/api/comment', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ target_type: targetType, target_id: targetId, content })
    });
    if (!res.ok) {
      alert(await res.text());
      return false;
    }
    // 局部追加一条评论行，无需整页刷新
    const list = document.getElementById(`qz-comments-list-${targetId}`);
    if (list) {
      list.style.display = 'flex';
      const line = document.createElement('div');
      line.className = 'qz-comment-line';
      const authorSpan = document.createElement('span');
      authorSpan.className = 'qz-comment-author';
      authorSpan.textContent = window.__CURRENT_USERNAME__ || '我';
      line.appendChild(authorSpan);
      line.appendChild(document.createTextNode(`: ${content}`));
      list.appendChild(line);
    }
    input.value = '';
  } finally {
    input.disabled = false;
    input.focus();
  }
  return false;
};
</script>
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
          location.reload();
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
            if (res.ok) location.reload();
            else alert(await res.text());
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
            if (res.ok) location.reload();
            else alert(await res.text());
          }
        });
      }
    };
    </script>
    "#
}


/// 统一的 Material 3 样式表 + 顶栏（含日/夜间切换、自定义色调控制器与通用 Markdown/评论引擎）

fn m3_shell(page_title: &str, blog_title: &str, right_action_html: &str, body_html: &str) -> String {
    format!(
        r#"<!DOCTYPE html>
<html lang="zh-CN">
<head>
<link rel="stylesheet" href="https://cdn.jsdelivr.net/npm/highlight.js@11.10.0/styles/atom-one-dark.min.css">
  <script src="https://cdn.jsdelivr.net/npm/highlight.js@11.10.0/lib/common.min.js"></script>
  <script src="https://cdn.jsdelivr.net/npm/markdownlint@0.35.0/demo/markdownlint-browser.min.js"></script>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>{page_title}</title>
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
.qz-media-grid.cols-1 {{ grid-template-columns: minmax(0, 1fr); max-width: 72%; }}
.qz-media-grid.cols-2 {{ grid-template-columns: repeat(2, minmax(0, 1fr)); }}
.qz-media-grid.cols-3 {{ grid-template-columns: repeat(3, minmax(0, 1fr)); }}
.qz-media-item {{
  width: 100%;
  aspect-ratio: 1 / 1;
  object-fit: cover;
  cursor: zoom-in;
  display: block;
  background: var(--md-sys-color-surface-container-high);
  transition: transform 0.2s ease, opacity 0.2s ease;
}}
.qz-media-grid.cols-1 .qz-media-item {{
  aspect-ratio: auto;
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
  .container {{
    width: min(68vw, 1080px);
    max-width: none;
    padding: 20px 16px 56px;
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
    overflow: hidden;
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
    transition: border-color 0.15s, transform 0.1s;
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
</style>
<script>
  (() => {{

    async function onToggleLike(btn) {{
  const targetType = btn.dataset.targetType;
  const targetId = Number(btn.dataset.targetId);
  const res = await fetch('/api/like', {{
    method: 'POST',
    headers: {{ 'Content-Type': 'application/json' }},
    body: JSON.stringify({{ target_type: targetType, target_id: targetId }})
  }});
  const data = await res.json();
  if (!res.ok || !data.ok) {{
    alert(data.error || '点赞失败');
    return;
  }}
  const countEl = btn.querySelector('.like-count');
  if (countEl) countEl.textContent = data.likes;
  btn.classList.toggle('is-liked', Boolean(data.liked));
}}

async function onSubmitComment(targetType, targetId) {{
  const key = `${{targetType}}-${{targetId}}`;
  const input = document.getElementById(`cmt-input-${{key}}`);
  const list = document.getElementById(`cmt-list-${{key}}`);
  if (!input || !list) return;
  const content = input.value.trim();
  if (!content) return;

  const res = await fetch('/api/comment', {{
    method: 'POST',
    headers: {{ 'Content-Type': 'application/json' }},
    body: JSON.stringify({{ target_type: targetType, target_id: targetId, content }})
  }});
  const data = await res.json();
  if (!res.ok || !data.ok) {{
    alert(data.error || '评论失败');
    return;
  }}

  const item = document.createElement('div');
  item.className = 'cmt-item';
  const strong = document.createElement('strong');
  strong.textContent = data.username || '我';
  const span = document.createElement('span');
  span.textContent = `：${{data.content}}`;
  item.appendChild(strong);
  item.appendChild(span);
  list.appendChild(item);
  input.value = '';
}}


    const savedTheme = localStorage.getItem('sanctuary_theme');
    if (savedTheme === 'dark') {{
      document.documentElement.setAttribute('data-theme', 'dark');
    }}
    const savedHue = localStorage.getItem('sanctuary_hue');
    if (savedHue) {{
      document.documentElement.style.setProperty('--brand-hue', savedHue);
    }}
  }})();

    async function deleteDiaryCard(id, btn) {{
    if (!confirm('确定删除这篇日志吗？删除后无法恢复。')) return;
    if (btn) btn.disabled = true;
    try {{
      const res = await fetch('/api/owner/diary/' + id, {{ method: 'DELETE' }});
      if (res.ok) {{
        location.reload();
      }} else {{
        alert(await res.text());
      }}
    }} finally {{
      if (btn) btn.disabled = false;
    }}
  }}

  async function toggleFeedLike(targetType, targetId, btnEl) {{
  const res = await fetch("/api/like", {{
    method: "POST",
    headers: {{ "Content-Type": "application/json" }},
    body: JSON.stringify({{ target_type: targetType, target_id: targetId }}),
  }});
  const data = await res.json();
  if (!res.ok || data.ok === false) return;

  if (typeof data.liked === "boolean") {{
    btnEl.classList.toggle("is-liked", data.liked);
  }}
  const countEl = btnEl.querySelector(".qz-like-count");
  if (countEl && typeof data.likes === "number") {{
    countEl.textContent = String(data.likes);
  }}
}}

async function submitFeedComment(targetType, targetId, key) {{
  const inputEl = document.getElementById(`qz-comment-input-${{key}}`);
  const listEl = document.getElementById(`qz-comment-list-${{key}}`);
  if (!inputEl || !listEl) return;

  const content = inputEl.value.trim();
  if (!content) return;

  const res = await fetch("/api/comment", {{
    method: "POST",
    headers: {{ "Content-Type": "application/json" }},
    body: JSON.stringify({{
      target_type: targetType,
      target_id: targetId,
      content,
    }}),
  }});
  const data = await res.json();
  if (!res.ok || data.ok === false) return;

  const row = document.createElement("div");
  row.className = "qz-comment-line";

  if (data.avatar_url && data.avatar_url.trim()) {{
    const img = document.createElement("img");
    img.className = "qz-comment-avatar";
    img.src = data.avatar_url.trim();
    img.alt = data.username || "";
    row.appendChild(img);
  }} else {{
    const badge = document.createElement("span");
    badge.className = "qz-comment-avatar qz-comment-avatar-fallback";
    badge.textContent = (data.username || "?").slice(0, 1);
    row.appendChild(badge);
  }}

  const author = document.createElement("span");
  author.className = "qz-comment-author";
  author.textContent = data.username || "";

  const textNode = document.createElement("span");
  textNode.className = "qz-comment-text";
  textNode.textContent = `: ${{data.content || content}}`;

  row.append(author, textNode);
  listEl.appendChild(row);
  inputEl.value = "";
}}


  async function deleteMomentCard(id, btn) {{
    if (!confirm('确定彻底删除这条说说及关联动态和评论？')) return;
    if (btn) btn.disabled = true;
    try {{
      const res = await fetch('/api/owner/moment/' + id, {{ method: 'DELETE' }});
      if (res.ok) {{
        location.reload();
      }} else {{
        alert(await res.text());
      }}
    }}finally {{
      if (btn) btn.disabled = false;
    }}
  }}

  const row = document.createElement("div");
row.className = "qz-comment-line";

if (data.avatar_url && data.avatar_url.trim()) {{
  const img = document.createElement("img");
  img.className = "qz-comment-avatar";
  img.src = data.avatar_url.trim();
  img.alt = data.username || "";
  row.appendChild(img);
}} else {{
  const badge = document.createElement("span");
  badge.className = "qz-comment-avatar qz-comment-avatar-fallback";
  badge.textContent = (data.username || "?").slice(0, 1);
  row.appendChild(badge);
}}

const author = document.createElement("span");
author.className = "qz-comment-author";
author.textContent = data.username || "";

const sep = document.createTextNode(": ");

const body = document.createElement("span");
body.className = "qz-comment-text";
body.textContent = data.content || content;

row.append(author, sep, body);
listEl.appendChild(row);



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

  async function submitCardComment(targetType, targetId, btnEl) {{
    const inp = btnEl.previousElementSibling;
    const content = (inp && inp.value || '').trim();
    if (!content) return;
    btnEl.disabled = true;
    try {{
      const res = await fetch('/api/comment', {{
        method: 'POST',
        headers: {{ 'Content-Type': 'application/json' }},
        body: JSON.stringify({{ target_type: targetType, target_id: targetId, content }})
      }});
      if (res.ok) {{
        location.reload();
      }} else {{
        alert(await res.text());
      }}
    }} finally {{
      btnEl.disabled = false;
    }}
  }}

  function escHtml(s) {{
    return String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
  }}

  function renderInlineRich(raw, localImageMap) {{
    const map = localImageMap || {{}};
    const tokens = [];
   const pushTok = (html) => {{
      tokens.push(html);
      return `@@TOK_${{tokens.length - 1}}@@`;
    }};

    // 1. 保护安全 HTML 标签 (<img ...>, <div align="...">, </div>, <p>, <br>, <span>)
    let s = raw.replace(/<(img|div|\/div|p|\/p|br|span|\/span|video|\/video|source)\b[^>]*>/gi, (tag) => {{
      const mapped = tag.replace(/src=(["'])([^"']+)\1/i, (m, q, fname) => {{
        return `src=${{q}}${{map[fname] || fname}}${{q}}`;
      }});
      return pushTok(mapped);
    }});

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
      return pushTok(`<img src="${{escHtml(cleanImg)}}" alt="${{escHtml(alt)}}" style="${{style}}">`);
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

      // C. <div align="center"> ... </div> 居中/对齐容器
      const divOpen = t.match(/^<div\b([^>]*)>$/i);
      if (divOpen) {{
        let closeIdx = i + 1;
        while (closeIdx < lines.length && lines[closeIdx].trim().toLowerCase() !== '</div>') {{
          closeIdx++;
        }}
        if (closeIdx < lines.length) {{
          const inner = lines
            .slice(i + 1, closeIdx)
            .map((l) => renderInlineRich(l, localImageMap))
            .join('<br>');
          out.push(`<div${{divOpen[1]}}>${{inner}}</div>`);
          i = closeIdx + 1;
          continue;
        }}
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
     window.updateQzoneHeat = (targetId, commentCnt, likesCnt) => {{
      const el = document.getElementById(`qz-heat-${{targetId}}`);
      if (!el) return;
      const c = typeof commentCnt === 'number' ? commentCnt : parseInt(el.dataset.comments || '0', 10);
      el.dataset.comments = String(c);
      const l = typeof likesCnt === 'number' ? likesCnt : parseInt(el.dataset.likes || '0', 10);
      el.dataset.likes = String(l);
      const heat = Math.pow(2, Math.min(c, 30)) + 3 * l;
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

        window.updateQzoneHeat(targetId, null, data.likes || 0);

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

      input.disabled = true;
      try {{
        const res = await fetch('/api/comment', {{
          method: 'POST',
          headers: {{ 'Content-Type': 'application/json' }},
          body: JSON.stringify({{ target_type: targetType, target_id: targetId, content }})
        }});
        if (res.status === 401) {{
          alert('请先登录后再评论');
          return;
        }}
        if (!res.ok) {{
          alert(await res.text());
          return;
        }}
        const list = document.getElementById(`qz-comments-list-${{targetId}}`);
        if (list) {{
          list.style.display = 'flex';
          const line = document.createElement('div');
          line.className = 'qz-comment-line';
          const authorSpan = document.createElement('span');
          authorSpan.className = 'qz-comment-author';
          authorSpan.textContent = window.__CURRENT_USERNAME__ || 'Sankuchuari';
          line.appendChild(authorSpan);
          line.appendChild(document.createTextNode(`: ${{content}}`));
          list.appendChild(line);

          const heatEl = document.getElementById(`qz-heat-${{targetId}}`);
          const oldComments = parseInt(heatEl?.dataset.comments || '0', 10);
          window.updateQzoneHeat(targetId, oldComments + 1, null);
        }}
        input.value = '';
      }} finally {{
        input.disabled = false;
        input.focus();
      }}
    }};
</script>
</head>
<body>
  <main class="container">
    <header class="top-bar">
      <a href="/" class="blog-title">{blog_title}</a>
      <div class="top-actions">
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

    {body_html}
  </main>

  <script>
  (() => {{
    // 自动渲染页面上所有带 <script type="application/json" class="md-json-source"> 的富文本块
    document.querySelectorAll('.md-rich-target').forEach((box) => {{
      const srcEl = box.previousElementSibling;
      if (!srcEl || !srcEl.classList.contains('md-json-source')) return;
      try {{
        const raw = JSON.parse(srcEl.textContent || '""');
        box.innerHTML = renderMarkdownFull(raw);
      }} catch (_) {{}}
    }});

    const themeBtn = document.getElementById('themeModeBtn');
    const iconSun = document.getElementById('iconSun');
    const iconMoon = document.getElementById('iconMoon');
    const paletteBtn = document.getElementById('paletteToggleBtn');
    const popover = document.getElementById('themePopover');
    const hueSlider = document.getElementById('hueRangeInput');
    const hueLabel = document.getElementById('hueValueLabel');

    function syncThemeIcons() {{
      const isDark = document.documentElement.getAttribute('data-theme') === 'dark';
      iconSun.style.display = isDark ? 'block' : 'none';
      iconMoon.style.display = isDark ? 'none' : 'block';
    }}

    function applyHue(h) {{
      document.documentElement.style.setProperty('--brand-hue', h);
      localStorage.setItem('sanctuary_hue', h);
      if (hueSlider) hueSlider.value = h;
      if (hueLabel) hueLabel.textContent = h + '°';
    }}

    function autoGrowTextarea(ta) {{
      ta.style.height = 'auto';
      ta.style.height = Math.max(ta.scrollHeight, 48) + 'px';
    }}
    document.querySelectorAll('textarea').forEach((ta) => {{
      autoGrowTextarea(ta);
      ta.addEventListener('input', () => autoGrowTextarea(ta));
    }});

    syncThemeIcons();
    const initialHue = localStorage.getItem('sanctuary_hue') || '95';
    applyHue(initialHue);

    themeBtn.addEventListener('click', () => {{
      const isDark = document.documentElement.getAttribute('data-theme') === 'dark';
      if (isDark) {{
        document.documentElement.removeAttribute('data-theme');
        localStorage.setItem('sanctuary_theme', 'light');
      }} else {{
        document.documentElement.setAttribute('data-theme', 'dark');
        localStorage.setItem('sanctuary_theme', 'dark');
      }}
      syncThemeIcons();
    }});

    paletteBtn.addEventListener('click', (e) => {{
      e.stopPropagation();
      popover.classList.toggle('open');
    }});

    document.addEventListener('click', (e) => {{
      if (!popover.contains(e.target) && e.target !== paletteBtn) {{
        popover.classList.remove('open');
      }}
    }});

    document.querySelectorAll('.swatch-btn').forEach((btn) => {{
      btn.addEventListener('click', () => applyHue(btn.dataset.hue));
    }});

    hueSlider.addEventListener('input', () => applyHue(hueSlider.value));

    // 全站可交互元素：移入点扩散变亮 / 点击点涟漪 / 移出点回缩变暗
    const INTERACTIVE_SELECTOR = [
      'button:not(:disabled)',
      'a[href]',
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
  }})();
  </script>
</body>
</html>"#
    )
}

fn escape_html(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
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

async fn is_logged_in(state: &AppState, headers: &HeaderMap) -> bool {
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    db::get_user_by_cookie(&state.pool, cookie).await.is_some()
}

pub(crate) async fn is_owner_logged_in(state: &AppState, headers: &HeaderMap) -> bool {
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    matches!(
        db::get_user_by_cookie(&state.pool, cookie).await,
        Some(u) if u.username == "Sankuchuari"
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
                r#"<a href="/login" class="m3-btn m3-btn-tonal">{}{}</a>"#,
                avatar_html, user.username
            )
        }
        None => r#"<a href="/login" class="m3-btn">登录 / 注册</a>"#.to_string(),
    }
}

/// 仅当登录账号为 Sankuchuari 时渲染右下角圆形 ➕ 悬浮按钮及其左上方弹出选择菜单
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
          <a href="/guestbook" class="{c_guestbook}">
            <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 20h9"/><path d="M16.5 3.5a2.12 2.12 0 0 1 3 3L7 19l-4 1 1-4Z"/></svg>
            <span>留言</span>
          </a>
        </nav>
        "#,
        c_moments = cls("moments"),
        c_logs = cls("logs"),
        c_albums = cls("albums"),
        c_guestbook = cls("guestbook"),
    )
}

fn render_comments_section(
    target_type: &str,
    target_id: i64,
    comments: &[content_db::CommentRecord],
    can_comment: bool,
) -> String {
    let items_html: String = if comments.is_empty() {
        String::new()
    } else {
        let rows: String = comments
            .iter()
            .map(|c| {
                format!(
                    r####"<div style="font-size:13px;line-height:1.5;padding:4px 0;">
                            <strong style="color:var(--md-sys-color-primary);">{}</strong>：<span>{}</span>
                          </div>"####,
                    escape_html(&c.username),
                    escape_html(&c.content)
                )
            })
            .collect();
        format!(
            r####"<div style="margin-top:10px;padding:8px 12px;border-radius:14px;background:var(--md-sys-color-surface-container);">{}</div>"####,
            rows
        )
    };

    let input_html = if can_comment {
        format!(
            r####"
            <div style="display:flex;gap:8px;margin-top:10px;">
              <input type="text" maxlength="200" placeholder="写下评论..." class="comment-input-box"
                     style="flex:1;height:34px;padding:0 12px;border-radius:999px;border:1px solid var(--md-sys-color-outline-variant);background:var(--md-sys-color-surface-container);color:var(--md-sys-color-on-surface);font-size:13px;outline:none;">
              <button type="button" class="m3-btn" style="height:34px;padding:0 14px;font-size:12px;"
                      onclick="submitCardComment('{target_type}', {target_id}, this)">发送</button>
            </div>
            "####
        )
    } else {
        r####"<div style="margin-top:8px;font-size:12px;color:var(--md-sys-color-outline);"><a href="/login" style="color:var(--md-sys-color-primary);text-decoration:none;">登录</a> 后可参与评论</div>"####.to_string()
    };

    format!("{}{}", items_html, input_html)
}

fn render_media_grid(urls: &[String]) -> String {
    if urls.is_empty() {
        return String::new();
    }
    if urls.len() == 1 {
        let url = &urls[0];
        let lower = url.to_lowercase();
        let is_video = lower.ends_with(".mp4")
            || lower.ends_with(".webm")
            || lower.ends_with(".mov")
            || lower.ends_with(".m4v");
        let inner = if is_video {
            format!(
                r#"<video src="{}" controls playsinline preload="metadata" style="max-width:100%;max-height:480px;width:auto;height:auto;border-radius:16px;border:1px solid var(--md-sys-color-outline-variant);background:#000;display:block;"></video>"#,
                escape_html(url)
            )
        } else {
            format!(
                r#"<img src="{}" alt="" style="max-width:100%;max-height:480px;width:auto;height:auto;border-radius:16px;border:1px solid var(--md-sys-color-outline-variant);display:block;">"#,
                escape_html(url)
            )
        };
        return format!(r#"<div style="margin-top:12px;">{}</div>"#, inner);
    }

    let items: String = urls
        .iter()
        .map(|url| {
            let lower = url.to_lowercase();
            if lower.ends_with(".mp4")
                || lower.ends_with(".webm")
                || lower.ends_with(".mov")
                || lower.ends_with(".m4v")
            {
                format!(
                    r#"<video src="{}" controls playsinline preload="metadata" style="width:100%;aspect-ratio:1/1;object-fit:cover;border-radius:14px;border:1px solid var(--md-sys-color-outline-variant);background:#000;"></video>"#,
                    escape_html(url)
                )
            } else {
                format!(r#"<img src="{}" alt="">"#, escape_html(url))
            }
        })
        .collect();
    format!(r#"<div class="img-grid">{}</div>"#, items)
}

fn render_moment_card(
    m: &content_db::MomentSyncItem,
    comments: &[content_db::CommentRecord],
    can_comment: bool,
    is_owner: bool,
) -> String {
    let owner_name = "Sankuchuari";
    let time_label = if let Some(upd) = m.updated_at.filter(|&u| u > m.created_at + 5) {
        format!("编辑于 {}", format_utc8_ts(upd))
    } else {
        format_utc8_ts(m.created_at)
    };

    // 热度公式：2^评论数 + 3 * 点赞数
    let heat = 2i64
        .saturating_pow(comments.len().min(60) as u32)
        .saturating_add(3i64.saturating_mul(m.likes));

    let owner_menu = if is_owner {
        format!(
            r#"
            <div style="display:flex;align-items:center;gap:6px;">
              <a href="/edit/moments?id={id}" class="like-pill-btn" style="text-decoration:none;font-size:12px;">编辑</a>
              <button type="button" class="like-pill-btn" style="font-size:12px;color:var(--md-sys-color-error);border-color:var(--md-sys-color-error);"
                      onclick="deleteHomeActivity('moment', {id}, 0)">删除</button>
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
                format!(
                    r#"<img src="{u}" class="qz-media-item" loading="lazy" onclick="openLightbox('{u}')" alt="说说配图">"#,
                    u = esc
                )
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

            format!(
                r#"<div class="qz-comment-line">{avatar}<span class="qz-comment-author">{user}</span>: <span class="qz-comment-text">{text}</span></div>"#,
                avatar = avatar_html,
                user = escape_html(&c.username),
                text = escape_html(&c.content),
            )
        })
        .collect::<Vec<_>>()
        .join("");
    let comments_display = if comments.is_empty() { "none" } else { "flex" };

    // 如果当前是博主本人登录，评论框左侧直接显示博主头像；普通用户显示默认圆标
    let viewer_avatar = if is_owner {
        r#"<img src="/owner_source/avatar.jpg" class="qz-viewer-avatar" alt="我">"#.to_string()
    } else {
        r#"<div class="qz-viewer-avatar" style="display:flex;align-items:center;justify-content:center;font-size:12px;font-weight:700;">我</div>"#.to_string()
    };

    let comment_bar = if can_comment {
        format!(
            r#"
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


    format!(
        r#"
        <article class="qz-moment-card" id="moment-card-{id}">
          <div class="qz-header">
            <div class="qz-user-left">
              <div class="qz-avatar-wrap">
                <div class="qz-avatar-ring">
                    <img src="/owner_source/avatar.jpg" onerror="this.style.display='none'" alt="头像">
                </div>
              </div>
              <div style="min-width:0;">
                <div class="qz-name-row">
                  <span class="qz-username">{owner}</span>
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

          <div class="qz-action-bar">
            <span class="qz-views-text" id="qz-heat-{id}" data-comments="{comment_cnt}" data-likes="{likes}">🔥 热度 {heat}°C</span>
            <div class="qz-action-icons">
              <button type="button" class="qz-icon-btn" id="qz-like-btn-{id}" title="点赞"
                      onclick="toggleQzoneLike('moment', {id}, this)">
                <svg width="21" height="21" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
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
        id = m.id,
        owner = escape_html(owner_name),
        time_label = escape_html(&time_label),
        owner_menu = owner_menu,
        body = escape_html(&m.text),
        media_html = media_html,
        comment_cnt = comments.len(),
        heat = heat,
        likes_section = likes_section,
        comments_display = comments_display,
        comments_items = comments_items,
        comment_bar = comment_bar,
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

fn render_activity_card(
    item: &content_db::ActivityFeedItem,
    can_comment: bool,
    is_owner: bool,
) -> String {
    let comments_html =
        render_comments_section("activity", item.id, &item.comments, can_comment);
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
                escape_html(&item.summary)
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
            <button type="button" class="like-pill-btn" onclick="event.stopPropagation();sendLike('{target_type}', {target_id}, this)">
              ♥ <span class="like-count">{likes}</span>
            </button>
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
        target_type = escape_html(&item.target_type),
        target_id = item.target_id,
        likes = item.likes,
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
              location.reload();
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
            format!(
                r#"<div class="album-stack-back"><img src="{src}" alt="" loading="lazy"></div>"#,
                src = escape_html(&urls[1])
            )
        } else {
            String::new()
        };

        let front_media = if cover.is_empty() {
            r#"<div class="album-empty-cover">暂无照片</div>"#.to_string()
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
                <span class="album-meta-title">{title}</span>
                <span class="album-meta-time">{dt}</span>
              </div>
            </a>
            "#,
            id = a.id,
            back_img = back_img,
            new_badge_html = new_badge_html,
            front_media = front_media,
            title = escape_html(&a.album_name),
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
                r#"<span style="margin-left:4px;padding:1px 6px;border-radius:999px;background:var(--md-sys-color-primary);color:var(--md-sys-color-on-primary);font-size:11px;">{}</span>"#,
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
              window.openAlbumTrashModal = () => {{
                if (trashModal) trashModal.style.display = 'flex';
              }};
              window.closeAlbumTrashModal = () => {{
                if (trashModal) trashModal.style.display = 'none';
              }};
              window.restoreAlbum = async (id, btn) => {{
                btn.disabled = true;
                try {{
                  const res = await fetch('/api/owner/album/' + id + '/restore', {{ method: 'POST' }});
                  if (res.ok) {{
                    location.reload();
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
      location.reload();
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
          .album-stack-back img {{
            width: 100%;
            height: 100%;
            object-fit: cover;
            display: block;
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
          .album-stack-front img {{
            width: 100%;
            height: 100%;
            object-fit: cover;
            display: block;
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
    let can_comment = is_logged_in(&state, &headers).await;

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
    let hero_bg_style = if hero_bg_url.is_empty() {
        "background: var(--md-sys-color-surface-container);".to_string()
    } else {
        format!(
            "background-image: url('{url}');",
            url = escape_html(&hero_bg_url)
        )
    };

    let intro_text = if album.description.trim().is_empty() {
        format!("共 {} 张照片", urls.len())
    } else {
        album.description.clone()
    };

    let comments = content_db::list_comments_for_album(&state.content_pool, album.id).await;
    let comments_section_html =
        render_comments_section("album", album.id, &comments, can_comment);

    // 序列化每张图片的元数据供前端灯箱使用
    let lightbox_items_json: String = {
        let arr: Vec<String> = urls
            .iter()
            .map(|u| {
                let lower = u.to_lowercase();
                let is_video = lower.ends_with(".mp4")
                    || lower.ends_with(".webm")
                    || lower.ends_with(".mov")
                    || lower.ends_with(".m4v");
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
        let btn = r#"<button type="button" class="album-hero-edit-btn" onclick="openAlbumManageModal()">管理</button>"#;
        let modal = format!(
            r#"
            <div id="albumManageModal" onclick="if(event.target===this)closeAlbumManageModal()"
                 style="display:none;position:fixed;inset:0;z-index:200;background:rgba(0,0,0,0.62);backdrop-filter:blur(6px);-webkit-backdrop-filter:blur(6px);align-items:center;justify-content:center;padding:20px;">
              <div class="m3-card" style="width:100%;max-width:400px;margin:0;padding:24px;border-radius:28px;box-shadow:0 16px 40px rgba(0,0,0,0.36);">
                <div style="font-size:18px;font-weight:700;margin-bottom:16px;">管理相册信息</div>
                <div class="m3-field">
                  <label>相册名称</label>
                  <input id="editAlbumNameInput" class="m3-input" style="padding-right:16px;" type="text" value="{raw_name}">
                </div>
                <div class="m3-field" style="margin-bottom:20px;">
                  <label>相册简介</label>
                  <textarea id="editAlbumDescInput" rows="3" placeholder="写几句关于这组照片的故事..." style="width:100%;padding:12px;border-radius:14px;border:1px solid var(--md-sys-color-outline);background:var(--md-sys-color-surface);color:var(--md-sys-color-on-surface);font-size:14px;outline:none;">{raw_desc}</textarea>
                </div>
                <div style="display:flex;align-items:center;justify-content:space-between;gap:8px;">
                  <button type="button" id="deleteAlbumBtn"
                          style="height:38px;padding:0 16px;border-radius:999px;border:1px solid #C62828;background:transparent;color:#EF5350;font-size:13.5px;font-weight:600;cursor:pointer;">
                    删除相册
                  </button>
                  <div style="display:flex;align-items:center;gap:8px;">
                    <button type="button" onclick="closeAlbumManageModal()" class="m3-btn m3-btn-tonal" style="padding:0 16px;">取消</button>
                    <button type="button" id="saveAlbumMetaBtn" class="m3-btn">保存修改</button>
                  </div>
                </div>
              </div>
            </div>

            <script>
            (() => {{
              const modal = document.getElementById('albumManageModal');
              const saveBtn = document.getElementById('saveAlbumMetaBtn');
              const delBtn = document.getElementById('deleteAlbumBtn');
              let delTimer = null;

              function resetDeleteBtn() {{
                if (delTimer) {{
                  clearInterval(delTimer);
                  delTimer = null;
                }}
                if (delBtn) {{
                  delBtn.dataset.confirmState = '';
                  delBtn.disabled = false;
                  delBtn.textContent = '删除相册';
                }}
              }}

              window.openAlbumManageModal = () => {{
                resetDeleteBtn();
                if (modal) modal.style.display = 'flex';
              }};
              window.closeAlbumManageModal = () => {{
                resetDeleteBtn();
                if (modal) modal.style.display = 'none';
              }};

              if (delBtn) {{
                delBtn.onclick = async () => {{
                  if (delBtn.dataset.confirmState !== 'ready') {{
                    if (delBtn.dataset.confirmState === 'counting') return;
                    delBtn.dataset.confirmState = 'counting';
                    delBtn.disabled = true;
                    let sec = 3;
                    delBtn.textContent = `确认删除(${{sec}})`;
                    delTimer = setInterval(() => {{
                      sec -= 1;
                      if (sec > 0) {{
                        delBtn.textContent = `确认删除(${{sec}})`;
                      }} else {{
                        clearInterval(delTimer);
                        delTimer = null;
                        delBtn.textContent = '确认删除';
                        delBtn.disabled = false;
                        delBtn.dataset.confirmState = 'ready';
                      }}
                    }}, 1000);
                    return;
                  }}

                  delBtn.disabled = true;
                  delBtn.textContent = '删除中...';
                  try {{
                    const res = await fetch('/api/owner/album/{album_id}', {{
                      method: 'DELETE'
                    }});
                    if (res.ok) {{
                      window.location.href = '/albums';
                    }} else {{
                      alert(await res.text());
                      resetDeleteBtn();
                    }}
                  }} catch (_) {{
                    resetDeleteBtn();
                  }}
                }};
              }}

              if (saveBtn) {{
                saveBtn.onclick = async () => {{
                  const album_name = document.getElementById('editAlbumNameInput').value.trim();
                  const description = document.getElementById('editAlbumDescInput').value.trim();
                  if (!album_name) return alert('相册名称不能为空');
                  saveBtn.disabled = true;
                  try {{
                    const res = await fetch('/api/owner/album/{album_id}', {{
                      method: 'PUT',
                      headers: {{ 'Content-Type': 'application/json' }},
                      body: JSON.stringify({{ album_name, description }})
                    }});
                    if (res.ok) {{
                      location.reload();
                    }} else {{
                      alert(await res.text());
                    }}
                  }} finally {{
                    saveBtn.disabled = false;
                  }}
                }};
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
                      location.reload();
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
            raw_name = escape_html(&album.album_name),
            raw_desc = escape_html(&album.description),
            album_id = album.id,
        );
        (btn, modal)
    } else {
        ("", String::new())
    };

    let mut photos_html = String::new();
    for (idx, u) in urls.iter().enumerate() {
        let lower = u.to_lowercase();
        if lower.ends_with(".mp4")
            || lower.ends_with(".webm")
            || lower.ends_with(".mov")
            || lower.ends_with(".m4v")
        {
            photos_html.push_str(&format!(
                r#"
                <div class="album-square-tile album-media-tile" data-idx="{idx}" onclick="openPhotoLightbox({idx}, this)">
                  <video src="{u}" playsinline preload="metadata" style="width:100%;height:100%;object-fit:cover;background:#000;"></video>
                </div>
                "#,
                idx = idx,
                u = escape_html(u)
            ));
        } else {
            photos_html.push_str(&format!(
                r#"
                <div class="album-square-tile album-media-tile" data-idx="{idx}" onclick="openPhotoLightbox({idx}, this)">
                  <img src="{u}" alt="" loading="lazy">
                </div>
                "#,
                idx = idx,
                u = escape_html(u)
            ));
        }
    }

    if is_owner {
        photos_html.push_str(
            r#"
            <input id="albumQuickAddFiles" type="file" accept="image/*,video/*" multiple hidden>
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
            background-size: cover;
            background-position: center;
            border: 1px solid var(--md-sys-color-outline-variant);
            display: flex;
            flex-direction: column;
            justify-content: flex-end;
            margin-bottom: 14px;
            box-shadow: 0 10px 28px rgba(0, 0, 0, 0.22);
          }}
          .album-detail-hero::after {{
            content: '';
            position: absolute;
            inset: 0;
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
          .album-square-tile img {{
            width: 100%;
            height: 100%;
            object-fit: cover;
            display: block;
            transition: transform 0.25s ease;
          }}
          .album-square-tile:hover img {{
            transform: scale(1.03);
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

        <div class="album-detail-hero" style="{hero_bg_style}">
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
          <div style="font-size:13px;font-weight:600;color:var(--md-sys-color-on-surface-variant);margin-bottom:4px;">
            相册评论 ({comment_count})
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

            if (it.isVideo) {{
              mediaSlot.innerHTML = `<video src="${{escHtml(it.url)}}" controls autoplay playsinline></video>`;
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

          window.stepPhotoLightbox = (delta) => {{
            if (isEditingDesc) commitInlineEditDesc();
            renderSlide(curIdx + delta);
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
        hero_bg_style = hero_bg_style,
        owner_manage_btn = owner_manage_btn,
        title = escape_html(&album.album_name),
        intro_text = escape_html(&intro_text),
        comment_count = comments.len(),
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

/// 1. 访客主页 `/`（展示全站动态流：说说、日志、新建相册、相册更新照片 + 聚合评论）
/// 1. 空间主页 `/`
pub async fn index_page(State(state): State<AppState>, headers: HeaderMap) -> Html<String> {
    let zone = load_zone_setting().await;
    let blog_title = zone.display_blog_name();
    let owner_name = zone.display_owner_name();
    let action_btn = user_action_btn(&state, &headers).await;
    let fab = owner_fab_html(&state, &headers, 0).await;
    let is_owner = is_owner_logged_in(&state, &headers).await;
    let can_comment = is_logged_in(&state, &headers).await;


    let entries = db::list_guestbook_entries(&state.pool).await;
    let diaries = content_db::list_all_diaries(&state.content_pool).await;
    let moments = content_db::list_all_moments(&state.content_pool).await;
    let activities = content_db::list_all_activities(&state.content_pool).await;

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
            format!(
                r#"<a href="{}" target="_blank" rel="noopener" class="social-chip">{}</a>"#,
                escape_html(&s.url),
                escape_html(&s.name),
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

    // 合并动态（Moments）、日志（Diaries）与相册动态（Album Activities），按创建时间倒序排列
    enum FeedItem<'a> {
        Diary(&'a content_db::DiaryRecord),
        Moment(&'a content_db::MomentSyncItem),
        AlbumActivity(&'a content_db::ActivityFeedItem),
    }

    let mut feed: Vec<(i64, FeedItem)> = Vec::new();
    for d in &diaries {
        feed.push((d.created_at, FeedItem::Diary(d)));
    }
    for m in &moments {
        feed.push((m.created_at, FeedItem::Moment(m)));
    }
    for act in &activities {
        if act.target_type == "album" {
            feed.push((act.created_at, FeedItem::AlbumActivity(act)));
        }
    }
    feed.sort_by(|a, b| b.0.cmp(&a.0));


    let feed_html = if feed.is_empty() {
        r#"<section class="m3-card empty-meteor">这里还没有动态，去逛逛留言板吧～✨</section>"#.to_string()
    } else {
            let mut cards = Vec::with_capacity(feed.len());
            for (_, item) in feed {
                let card_html = match item {
                    FeedItem::Diary(d) => {
                        let card = render_diary_preview_card(d, owner_name, false, is_owner);
                        let comments = content_db::list_comments_with_activity(&state.content_pool, "diary", d.id).await;
                        let interaction = render_comments_section("diary", d.id, &comments, can_comment);
                        card.replacen("</article>", &format!("{}</article>", interaction), 1)
                    }
                    FeedItem::Moment(m) => {
                        let time_str = format_cn_full_date(m.created_at);
                        let content_json =
                            serde_json::to_string(&m.text).unwrap_or_else(|_| "\"\"".to_string());
                        let imgs_html = if m.images.is_empty() {
                            String::new()
                        } else {
                            let items: String = m
                                .images
                                .iter()
                                .map(|src| format!(r#"<img src="{}" alt="">"#, escape_html(src)))
                                .collect::<Vec<_>>()
                                .join("");
                            format!(r#"<div class="img-grid">{}</div>"#, items)
                        };

                        let comments = content_db::list_comments_with_activity(&state.content_pool, "moment", m.id).await;
                        let interaction_html = render_comments_section("moment", m.id, &comments, can_comment);

                        let owner_btns = if is_owner {
                            format!(
                                r#"<div style="display:flex;align-items:center;gap:8px;margin-top:14px;padding-top:10px;border-top:1px solid var(--md-sys-color-outline-variant);">
                        <a href="/moments#moment-{id}" class="back-link">查看说说 →</a>
                        <a href="/edit/moments#moment-item-{id}" class="like-pill-btn" style="text-decoration:none;">修改</a>
                        <button type="button" class="like-pill-btn" style="color:var(--md-sys-color-error);border-color:var(--md-sys-color-error);" onclick="deleteHomeActivity('moment', {id}, 0)">删除</button>
                      </div>"#,
                                id = m.id
                            )
                        } else {
                            format!(
                                r#"<div style="display:flex;align-items:center;gap:8px;margin-top:14px;padding-top:10px;border-top:1px solid var(--md-sys-color-outline-variant);">
                        <a href="/moments#moment-{id}" class="back-link">查看说说 →</a>
                      </div>"#,
                                id = m.id
                            )
                        };

                        format!(
                            r#"
                <article class="m3-card" id="home-moment-{id}">
                  <div style="display:flex;align-items:center;justify-content:space-between;margin-bottom:10px;">
                    <div style="display:flex;align-items:center;gap:8px;">
                      <img class="avatar-sm" src="{avatar_src}" onerror="this.style.display='none'" alt="">
                      <span style="font-size:14px;font-weight:600;">{owner_name}</span>
                      <span class="activity-tag">随记</span>
                    </div>
                    <span style="font-size:12px;color:var(--md-sys-color-on-surface-variant);">{time_str}</span>
                  </div>
                  <script type="application/json" class="md-json-source">{content_json}</script>
                  <div class="md-rich-body md-rich-target"></div>
                  {imgs_html}
                  {interaction_html}
                  {owner_btns}
                </article>
                "#,
                            id = m.id,
                            avatar_src = escape_html(&avatar_src),
                            owner_name = escape_html(owner_name),
                            time_str = escape_html(&time_str),
                            content_json = content_json,
                            imgs_html = imgs_html,
                            interaction_html = interaction_html,
                            owner_btns = owner_btns,
                        )
                    }
                    FeedItem::AlbumActivity(act) => {
                        let time_str = format_cn_full_date(act.created_at);
                        let view_imgs_html = if act.preview_images.is_empty() {
                            String::new()
                        } else {
                            let items: String = act
                                .preview_images
                                .iter()
                                .map(|src| format!(r#"<img src="{}" alt="">"#, escape_html(src)))
                                .collect::<Vec<_>>()
                                .join("");
                            format!(r#"<div class="img-grid">{}</div>"#, items)
                        };

                        let edit_panel_html = if is_owner {
                            let mut edit_items = String::new();
                            for (idx, url) in act.preview_images.iter().enumerate() {
                                let esc_url = escape_html(url);
                                edit_items.push_str(&format!(
                                    r#"
                        <div id="act-{aid}-photo-{idx}" style="position:relative;width:116px;height:116px;border-radius:14px;overflow:hidden;border:1px solid var(--md-sys-color-outline-variant);">
                          <img src="{esc_url}" style="width:100%;height:100%;object-fit:cover;display:block;">
                          <button type="button" title="移除此照片" onclick="confirmRemoveActivityPhoto({tid}, {aid}, '{esc_url}', 'act-{aid}-photo-{idx}')" style="position:absolute;top:6px;right:6px;width:24px;height:24px;border-radius:50%;border:1.5px solid #fff;background:rgba(20,18,24,0.78);color:#fff;display:flex;align-items:center;justify-content:center;cursor:pointer;padding:0;">
                            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round"><line x1="6" y1="12" x2="18" y2="12"/></svg>
                          </button>
                        </div>
                        "#,
                                    aid = act.id,
                                    tid = act.target_id,
                                    idx = idx,
                                    esc_url = esc_url,
                                ));
                            }

                            format!(
                                r#"
                    <div id="album-edit-panel-{aid}" style="display:none;margin-top:12px;">
                      <div style="display:flex;gap:10px;flex-wrap:wrap;align-items:center;">
                        {edit_items}
                        <label style="width:116px;height:116px;border-radius:14px;border:1.5px dashed var(--md-sys-color-outline);background:var(--md-sys-color-surface-container-low);display:flex;flex-direction:column;align-items:center;justify-content:center;cursor:pointer;color:var(--md-sys-color-on-surface-variant);">
                          <input type="file" multiple accept="image/*" style="display:none;" onchange="appendPhotosToAlbumActivity({tid}, {aid}, this)">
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

                        let interaction_html = render_comments_section("activity", act.id, &act.comments, can_comment);

                        let owner_btns = if is_owner {
                            format!(
                                r#"<div style="display:flex;align-items:center;gap:8px;margin-top:14px;padding-top:10px;border-top:1px solid var(--md-sys-color-outline-variant);">
                        <a href="/album/{tid}" class="back-link">进入相册 →</a>
                        <button type="button" class="like-pill-btn" onclick="toggleAlbumActivityEdit({aid}, true)">修改</button>
                        <button type="button" class="like-pill-btn" style="color:var(--md-sys-color-error);border-color:var(--md-sys-color-error);" onclick="deleteHomeActivity('album', {tid}, {aid})">删除</button>
                      </div>"#,
                                tid = act.target_id,
                                aid = act.id,
                            )
                        } else {
                            format!(
                                r#"<div style="display:flex;align-items:center;gap:8px;margin-top:14px;padding-top:10px;border-top:1px solid var(--md-sys-color-outline-variant);">
                        <a href="/album/{tid}" class="back-link">进入相册 →</a>
                      </div>"#,
                                tid = act.target_id,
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
                            avatar_src = escape_html(&avatar_src),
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
        };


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
            <a href="/guestbook" style="font-size:12px;color:var(--md-sys-color-primary);text-decoration:none;">去留言 →</a>
          </div>
          {marquee}
        </section>

        {feed_html}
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
    let can_comment = is_logged_in(&state, &headers).await;
    let is_owner = is_owner_logged_in(&state, &headers).await;

    let body = match content_db::get_activity_and_inc_view(&state.content_pool, id).await {
        Some(act) => {
            let card = render_activity_card(&act, can_comment, is_owner);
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
    let action_btn = user_action_btn(&state, &headers).await;
    let fab = owner_fab_html(&state, &headers, 0).await;
    let can_comment = is_logged_in(&state, &headers).await;
    let is_owner = is_owner_logged_in(&state, &headers).await;

    let edit_svg = r#"<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" style="color:var(--md-sys-color-primary);flex-shrink:0;"><path d="M12 20h9"/><path d="M16.5 3.5a2.121 2.121 0 0 1 3 3L7 19l-4 1 1-4L16.5 3.5z"/></svg>"#;
    let image_svg = r#"<svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" style="flex-shrink:0;"><rect x="3" y="3" width="18" height="18" rx="3" ry="3"/><circle cx="8.5" cy="8.5" r="1.5"/><polyline points="21 15 16 10 5 21"/></svg>"#;

    let publisher_html = if is_owner {
        format!(
            r#"
            <section class="m3-card" style="margin-bottom:16px;">
              <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:12px;">
                <div style="display:flex;align-items:center;gap:8px;">
                  {edit_svg}
                  <strong style="font-size:15px;">发布新说说</strong>
                </div>
                <a href="/edit/moments" class="back-link">批量管理 →</a>
              </div>
              <textarea id="new-moment-text" rows="3" placeholder="记录此刻的想法..." style="width:100%;padding:12px 14px;border-radius:16px;border:1px solid var(--md-sys-color-outline-variant);background:var(--md-sys-color-surface-container-low);color:var(--md-sys-color-on-surface);font-size:14px;line-height:1.6;resize:vertical;outline:none;margin-bottom:12px;"></textarea>
              <div style="display:flex;justify-content:space-between;align-items:center;gap:12px;flex-wrap:wrap;">
                <div style="display:flex;align-items:center;gap:10px;">
                  <input type="file" id="new-moment-files" multiple accept="image/*,video/*" style="display:none;" onchange="updateMomentFileLabel(this)">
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

    let moments = content_db::list_all_moments(&state.content_pool).await;
    let mut cards_html = String::new();

    for m in &moments {
        let comments = content_db::list_comments_with_activity(&state.content_pool, "moment", m.id).await;
        cards_html.push_str(&render_moment_card(m, &comments, can_comment, is_owner));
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
            location.reload();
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

    let body = format!(
        r#"
        {nav}
        <div class="subpage-header">
          <h2 style="font-size:18px;font-weight:700;">说说</h2>
          <a href="/" class="back-link">← 返回主页</a>
        </div>
        {publisher_html}
        {cards_html}
        {modal_html}
        {owner_script}
        {fab}
        "#,
        nav = nav_grid_html("moments"),
        publisher_html = publisher_html,
        cards_html = cards_html,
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

    if cards_html.is_empty() {
        cards_html = r#"<section class="m3-card empty-meteor" style="padding:56px 20px;">主人还没有写下长文日志～📖</section>"#.to_string();
    }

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

        <div class="logs-layout">
          <aside class="logs-timeline-aside">
            <nav class="tl-nav-list" id="logsTimelineNav">
              <div class="tl-active-pill" id="tlActivePill"></div>
              {timeline_items_html}
            </nav>
          </aside>

          <div class="logs-cards-col">
            {cards_html}
          </div>
        </div>

        <script>
        (() => {{
        window.deleteDiaryCard = async (id, btn) => {{
  if (!confirm('确定删除这篇日志吗？删除后无法恢复。')) return;
  btn.disabled = true;
  try {{
    const res = await fetch('/api/owner/diary/' + id, {{ method: 'DELETE' }});
    if (res.ok) {{
      location.reload();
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
          updateByScroll();
        }})();
        </script>
        {fab}
        "#,
        nav = nav_grid_html("logs"),
        timeline_items_html = timeline_items_html,
        cards_html = cards_html,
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
        render_diary_meta_items(Some(owner_name), diary.created_at, diary.updated_at, &meta.body);

    let edit_btn_html = if is_owner {
        format!(
            r#"<a href="/edit/diaries?id={}" class="back-link">✎ 编辑文章</a>"#,
            diary.id
        )
    } else {
        String::new()
    };

    let raw_body_json = serde_json::to_string(&meta.body).unwrap_or_else(|_| "\"\"".to_string());

    let body = format!(
        r#"
        <style>
          main.container {{
            width: min(92vw, 1440px);
          }}
          .log-detail-layout {{
            display: grid;
            grid-template-columns: {grid_cols_css};
            gap: 26px;
            align-items: start;
          }}
          @media (max-width: 900px) {{
            main.container {{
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

        <script>
        window.addEventListener('DOMContentLoaded', () => {{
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
          updateByScroll();
        }});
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
            <div style="position:fixed;left:0;right:0;bottom:0;z-index:50;background:var(--md-sys-color-background);border-top:1px solid var(--md-sys-color-outline-variant);padding:10px 16px calc(10px + env(safe-area-inset-bottom));display:flex;justify-content:center;">
              <div style="position:relative;width:100%;max-width:min(68vw, 1048px);">
                <div id="emojiPickerPopover" style="display:none;position:absolute;left:0;bottom:54px;width:296px;padding:12px;border-radius:20px;background:var(--md-sys-color-surface);border:1px solid var(--md-sys-color-outline-variant);box-shadow:0 8px 24px rgba(0,0,0,0.14);z-index:60;">
                  <div style="font-size:12px;font-weight:600;color:var(--md-sys-color-on-surface-variant);margin-bottom:8px;">选择表情</div>
                  <div id="emojiGrid" style="display:grid;grid-template-columns:repeat(7,1fr);gap:4px;"></div>
                </div>

                <form method="post" action="/guestbook" style="width:100%;display:flex;align-items:center;gap:10px;">
                  <div style="flex:1;height:44px;border-radius:999px;background:var(--md-sys-color-surface-container);border:1px solid var(--md-sys-color-outline-variant);padding:0 14px;display:flex;align-items:center;gap:10px;">
                    <button type="button" id="emojiToggleBtn" title="选择表情" style="border:none;background:transparent;color:var(--md-sys-color-on-surface-variant);display:flex;align-items:center;cursor:pointer;padding:2px;">
                      <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><path d="M8 14s1.5 2 4 2 4-2 4-2"/><line x1="9" x2="9.01" y1="9" y2="9"/><line x1="15" x2="15.01" y1="9" y2="9"/></svg>
                    </button>
                    <input id="gbInput" name="content" type="text" maxlength="300" placeholder="留个言吧，写给 {owner_name}~" required style="flex:1;border:none;background:transparent;color:var(--md-sys-color-on-surface);font-size:14px;outline:none;min-width:0;">
                  </div>
                  <button type="submit" class="m3-btn" style="height:44px;padding:0 22px;font-size:14px;flex-shrink:0;">发送</button>
                </form>
              </div>
            </div>

            <script>
            (() => {{
              const btn = document.getElementById('emojiToggleBtn');
              const popover = document.getElementById('emojiPickerPopover');
              const grid = document.getElementById('emojiGrid');
              const input = document.getElementById('gbInput');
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
               <span style="font-size:13px;color:var(--md-sys-color-on-surface-variant);min-width:64px;text-align:right;">{count_label}</span>
             </div>
             <section class="m3-card" style="padding:16px 18px;">
               <div class="wall-header" style="margin-bottom:6px;">
                 <span class="wall-title">横向滚动留言墙</span>
                 <span style="font-size:12px;color:var(--md-sys-color-outline);">··· →</span>
               </div>
               {marquee}
             </section>
             {list_html}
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
            let owner_zone_editor_html = if user.username == "Sankuchuari" {
                let socials_text: String = zone
                    .socials
                    .iter()
                    .map(|s| format!("{}|{}", s.name, s.url))
                    .collect::<Vec<_>>()
                    .join("\n");

                format!(
                    r#"
                    <div style="margin-top:24px;padding-top:20px;border-top:2px dashed var(--md-sys-color-outline-variant);">
                      <h3 style="font-size:18px;font-weight:700;margin-bottom:4px;">空间主页配置（zone_setting.toml）</h3>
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
                        <label>社交链接（每行一条，格式：名称|网址）</label>
                        <textarea id="zsSocials" rows="4" style="width:100%;padding:12px;border-radius:12px;border:1px solid var(--md-sys-color-outline);background:var(--md-sys-color-surface);color:var(--md-sys-color-on-surface);font-size:13px;font-family:monospace;">{socials_text}</textarea>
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
                              if (idx === -1) return {{ name: line, url: '#' }};
                              return {{ name: line.slice(0, idx).trim(), url: line.slice(idx + 1).trim() }};
                            }});

                          const res = await fetch('/api/owner/zone_setting', {{
                            method: 'POST',
                            headers: {{ 'Content-Type': 'application/json' }},
                            body: JSON.stringify({{
                              blog_name: document.getElementById('zsBlogName').value,
                              nickname: document.getElementById('zsNickname').value,
                              badge: document.getElementById('zsBadge').value,
                              bio: document.getElementById('zsBio').value,
                              intro_md: document.getElementById('zsIntroMd').value,
                              socials,
                              avatar_base64: null
                            }})
                          }});
                          if (res.ok) {{
                            alert('zone_setting.toml 已保存！');
                            location.reload();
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

            tabRegister.addEventListener('click', () => {{
              currentMode = 'register';
              modeInput.value = 'register';
              tabRegister.classList.add('active');
              tabLogin.classList.remove('active');
              submitBtn.textContent = '注册并进入';
              pwdRuleBox.style.display = 'block';
              validateUsernameNow();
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
        }})();
        </script>
        "#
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
          仅博主账号（Sankuchuari）可访问编辑页面～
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

/// 8. 全屏发说说页面 `/edit/moments`
/// 8. 全屏管理说说页面 `/edit/moments`
pub async fn edit_moments_page(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Response {
    let zone = load_zone_setting().await;
    let blog_title = zone.display_blog_name();
    if !is_owner_logged_in(&state, &headers).await {
        return Redirect::to("/login").into_response();
    }
    let action_btn = user_action_btn(&state, &headers).await;

    let moments = content_db::list_all_moments(&state.content_pool).await;
    let mut rows = String::new();

    for m in &moments {
        let img_hint = if m.images.is_empty() {
            String::new()
        } else {
            format!(r#"<span style="font-size:12px;color:var(--md-sys-color-outline);">（含 {} 张配图）</span>"#, m.images.len())
        };
        let imgs_json = escape_html(&serde_json::to_string(&m.images).unwrap_or_else(|_| "[]".into()));

        rows.push_str(&format!(
            r#"
            <section class="m3-card" id="moment-item-{id}" data-images="{imgs_json}" style="margin-bottom:12px;">
              <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:8px;">
                <span style="font-size:13px;color:var(--md-sys-color-on-surface-variant);">#{id} · {time} {img_hint}</span>
                <div style="display:flex;gap:8px;">
                  <button type="button" class="m3-btn m3-btn-tonal" style="height:32px;padding:0 14px;font-size:13px;" onclick="saveMoment({id})">保存修改</button>
                  <button type="button" class="like-pill-btn" style="height:32px;color:var(--md-sys-color-error);border-color:var(--md-sys-color-error);" onclick="delMoment({id})">删除</button>
                </div>
              </div>
              <textarea id="moment-text-{id}" rows="3" style="width:100%;padding:12px;border-radius:12px;border:1px solid var(--md-sys-color-outline);background:var(--md-sys-color-surface);color:var(--md-sys-color-on-surface);font-size:14px;">{content}</textarea>
            </section>
            "#,
            id = m.id,
            imgs_json = imgs_json,
            time = escape_html(&format_utc8_ts(m.created_at)),
            img_hint = img_hint,
            content = escape_html(&m.text),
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
        async function saveMoment(id) {{
          const card = document.getElementById('moment-item-' + id);
          const text = document.getElementById('moment-text-' + id).value;
          const images = JSON.parse(card.dataset.images || '[]');
          const res = await fetch('/api/owner/moment/' + id, {{
            method: 'PUT',
            headers: {{ 'Content-Type': 'application/json' }},
            body: JSON.stringify({{ text, images }})
          }});
          if (res.ok) {{
            alert('已保存');
          }} else {{
            alert(await res.text());
          }}
        }}
        async function delMoment(id) {{
          if (!confirm('确定彻底删除这条说说及关联动态和评论？')) return;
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

    let edit_id: Option<i64> = q.get("id").and_then(|s| s.parse().ok());
    let existing_record = match edit_id {
        Some(id) => content_db::get_diary_by_id(&state.content_pool, id).await,
        None => None,
    };

    let existing_tuple = existing_record
        .as_ref()
        .map(|d| (d.id, "", d.markdown.as_str(), &[][..]));

    Html(render_edit_diaries_page(blog_title, existing_tuple))
}

/// 9. 全屏写日志页面（M3 矢量图标栏 + 行号槽 + 可拖拽双栏 + 当前行高亮 + 同步滚动）`/edit/diaries`
pub fn render_edit_diaries_page(
    blog_title: &str,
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
          main.container {{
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
                <input id="diaryFiles" type="file" accept="image/*,video/*" multiple hidden>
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

              if (/^<div\b[^>]*>$/i.test(t)) {{
                let closeIdx = i + 1;
                while (closeIdx < lines.length && lines[closeIdx].trim().toLowerCase() !== '</div>') {{
                  closeIdx++;
                }}
                if (closeIdx < lines.length) {{
                  const html = renderMarkdownFull(lines.slice(i, closeIdx + 1).join('\n'), localImageMap);
                  parts.push(`<div class="preview-block" data-line-start="${{i}}" data-line-end="${{closeIdx}}">${{html}}</div>`);
                  i = closeIdx + 1;
                  continue;
                }}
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

    m3_shell(page_heading, blog_title, "", &body)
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
              <input id="newAlbumFiles" type="file" accept="image/*,video/*" multiple hidden>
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
              <input id="appendAlbumFiles" type="file" accept="image/*,video/*" multiple hidden>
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



fn calc_reading_stats(markdown_body: &str) -> (usize, usize) {
    let words = markdown_body.chars().filter(|c| !c.is_whitespace()).count();
    let minutes = (words / 350).max(1);
    (words, minutes)
}






/// 渲染主页单条动态卡片（日志 / 说说 / 相册均带修改与删除；相册动态支持内联图片编辑）
fn render_home_activity_card(
    item: &content_db::ActivityFeedItem,
    owner_name: &str,
    owner_avatar_html: &str,
    is_owner: bool,
) -> String {
    let time_str = escape_html(&format_utc8_ts(item.created_at));


    match item.kind.as_str() {
        "diary" => {
            let owner_btns = if is_owner {
                format!(
                    r#"
                    <a href="/edit/diary/{tid}" class="like-pill-btn" style="text-decoration:none;">修改</a>
                    <button type="button" class="like-pill-btn" style="color:var(--md-sys-color-error);border-color:var(--md-sys-color-error);" onclick="deleteHomeActivity('diary', {tid}, {aid})">删除</button>
                    "#,
                    tid = item.target_id,
                    aid = item.id,
                )
            } else {
                String::new()
            };

            let mut tags_html = String::new();
            for tag in &item.tags {
                tags_html.push_str(&format!(r#"<span class="tag-pill">{}</span>"#, escape_html(tag)));
            }

            format!(
                r#"
                <article class="m3-card" id="activity-{aid}" style="margin-bottom:14px;">
                  <div style="display:flex;justify-content:space-between;align-items:center;font-size:12px;color:var(--md-sys-color-on-surface-variant);margin-bottom:10px;gap:8px;flex-wrap:wrap;">
                    <span>创建于 {time_str}</span>
                    <span style="display:inline-flex;align-items:center;gap:6px;">{owner_avatar_html}{owner_name}</span>
                  </div>
                  <h3 style="font-size:18px;font-weight:700;margin-bottom:8px;">
                    <a href="/diary/{tid}" style="color:inherit;text-decoration:none;">{title}</a>
                  </h3>
                  <p style="font-size:14px;color:var(--md-sys-color-on-surface-variant);line-height:1.6;margin-bottom:14px;">{summary}</p>
                  <div style="display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:8px;">
                    <div style="display:flex;align-items:center;gap:8px;">
                      <a href="/diary/{tid}" class="back-link">阅读全文 →</a>
                      {owner_btns}
                    </div>
                    <div style="display:flex;align-items:center;gap:6px;flex-wrap:wrap;">{tags_html}</div>
                  </div>
                </article>
                "#,
                aid = item.id,
                tid = item.target_id,
                time_str = time_str,
                owner_avatar_html = owner_avatar_html,
                owner_name = escape_html(owner_name),
                title = escape_html(&item.title),
                summary = escape_html(&item.summary),
                owner_btns = owner_btns,
                tags_html = tags_html,
            )
        }
        "moment" => {
            let mut media_html = String::new();
            if !item.preview_images.is_empty() {
                media_html.push_str(r#"<div style="display:flex;gap:8px;flex-wrap:wrap;margin-top:10px;">"#);
                for url in item.preview_images.iter().take(4) {
                    let esc_url = escape_html(url);
                    media_html.push_str(&format!(
                        r#"<a href="/moments#moment-{tid}" style="display:block;width:120px;height:120px;border-radius:12px;overflow:hidden;"><img src="{esc_url}" loading="lazy" style="width:100%;height:100%;object-fit:cover;display:block;"></a>"#,
                        tid = item.target_id,
                        esc_url = esc_url
                    ));
                }
                media_html.push_str("</div>");
            }

            let owner_btns = if is_owner {
                format!(
                    r#"
                    <a href="/edit/moments#moment-item-{tid}" class="like-pill-btn" style="text-decoration:none;">修改</a>
                    <button type="button" class="like-pill-btn" style="color:var(--md-sys-color-error);border-color:var(--md-sys-color-error);" onclick="deleteHomeActivity('moment', {tid}, {aid})">删除</button>
                    "#,
                    tid = item.target_id,
                    aid = item.id,
                )
            } else {
                String::new()
            };

            format!(
                r#"
                <article class="m3-card" id="activity-{aid}" style="margin-bottom:14px;">
                  <div style="display:flex;justify-content:space-between;align-items:center;font-size:12px;color:var(--md-sys-color-on-surface-variant);margin-bottom:10px;">
                    <span style="display:inline-flex;align-items:center;gap:6px;">
                      {owner_avatar_html}
                      <strong style="color:var(--md-sys-color-on-surface);font-size:13px;">{owner_name}</strong>
                      <span class="tag-pill">随记</span>
                    </span>
                    <span>{time_str}</span>
                  </div>
                  <div style="font-size:14px;line-height:1.7;white-space:pre-wrap;word-break:break-word;">{summary}</div>
                  {media_html}
                  <div style="display:flex;justify-content:space-between;align-items:center;margin-top:14px;padding-top:10px;border-top:1px solid var(--md-sys-color-outline-variant);flex-wrap:wrap;gap:8px;">
                    <div style="display:flex;align-items:center;gap:8px;">
                      <a href="/moments#moment-{tid}" class="back-link">查看说说 →</a>
                      {owner_btns}
                    </div>
                  </div>
                </article>
                "#,
                aid = item.id,
                tid = item.target_id,
                owner_avatar_html = owner_avatar_html,
                owner_name = escape_html(owner_name),
                time_str = time_str,
                summary = escape_html(&item.summary),
                media_html = media_html,
                owner_btns = owner_btns,
            )
        }
        "album" => {
            let mut view_media_html = String::new();
            if !item.preview_images.is_empty() {
                view_media_html.push_str(r#"<div style="display:flex;gap:8px;flex-wrap:wrap;margin-top:10px;">"#);
                for url in &item.preview_images {
                    let esc_url = escape_html(url);
                    view_media_html.push_str(&format!(
                        r#"<a href="/album/{tid}" style="display:block;width:120px;height:120px;border-radius:12px;overflow:hidden;"><img src="{esc_url}" loading="lazy" style="width:100%;height:100%;object-fit:cover;display:block;"></a>"#,
                        tid = item.target_id,
                        esc_url = esc_url
                    ));
                }
                view_media_html.push_str("</div>");
            }

            let edit_panel_html = if is_owner {
                let mut edit_items = String::new();
                for (idx, url) in item.preview_images.iter().enumerate() {
                    let esc_url = escape_html(url);
                    edit_items.push_str(&format!(
                        r#"
                        <div id="act-{aid}-photo-{idx}" style="position:relative;width:120px;height:120px;border-radius:14px;overflow:hidden;border:1px solid var(--md-sys-color-outline-variant);">
                          <img src="{esc_url}" style="width:100%;height:100%;object-fit:cover;display:block;">
                          <button type="button" title="移除此照片" onclick="confirmRemoveActivityPhoto({tid}, {aid}, '{esc_url}', 'act-{aid}-photo-{idx}')" style="position:absolute;top:6px;right:6px;width:24px;height:24px;border-radius:50%;border:1.5px solid #fff;background:rgba(20,18,24,0.78);color:#fff;display:flex;align-items:center;justify-content:center;cursor:pointer;padding:0;">
                            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round"><line x1="6" y1="12" x2="18" y2="12"/></svg>
                          </button>
                        </div>
                        "#,
                        aid = item.id,
                        tid = item.target_id,
                        idx = idx,
                        esc_url = esc_url,
                    ));
                }

                format!(
                    r#"
                    <div id="album-edit-panel-{aid}" style="display:none;margin-top:12px;">
                      <div style="display:flex;gap:10px;flex-wrap:wrap;align-items:center;">
                        {edit_items}
                        <label style="width:120px;height:120px;border-radius:14px;border:1.5px dashed var(--md-sys-color-outline);background:var(--md-sys-color-surface-container-low);display:flex;flex-direction:column;align-items:center;justify-content:center;cursor:pointer;color:var(--md-sys-color-on-surface-variant);">
                          <input type="file" multiple accept="image/*" style="display:none;" onchange="appendPhotosToAlbumActivity({tid}, {aid}, this)">
                          <svg width="32" height="32" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><line x1="12" y1="5" x2="12" y2="19"/><line x1="5" y1="12" x2="19" y2="12"/></svg>
                          <span style="font-size:11px;margin-top:4px;">添加相片</span>
                        </label>
                      </div>
                      <div style="margin-top:10px;">
                        <button type="button" class="like-pill-btn" onclick="toggleAlbumActivityEdit({aid}, false)">完成修改</button>
                      </div>
                    </div>
                    "#,
                    aid = item.id,
                    tid = item.target_id,
                    edit_items = edit_items,
                )
            } else {
                String::new()
            };

            let owner_btns = if is_owner {
                format!(
                    r#"
                    <button type="button" class="like-pill-btn" onclick="toggleAlbumActivityEdit({aid}, true)">修改</button>
                    <button type="button" class="like-pill-btn" style="color:var(--md-sys-color-error);border-color:var(--md-sys-color-error);" onclick="deleteHomeActivity('album', {tid}, {aid})">删除</button>
                    "#,
                    tid = item.target_id,
                    aid = item.id,
                )
            } else {
                String::new()
            };

            format!(
                r#"
                <article class="m3-card" id="activity-{aid}" style="margin-bottom:14px;">
                  <div style="display:flex;justify-content:space-between;align-items:center;font-size:12px;color:var(--md-sys-color-on-surface-variant);margin-bottom:10px;">
                    <span style="display:inline-flex;align-items:center;gap:6px;">
                      {owner_avatar_html}
                      <strong style="color:var(--md-sys-color-on-surface);font-size:13px;">{owner_name}</strong>
                      <span class="tag-pill">相册</span>
                    </span>
                    <span>{time_str}</span>
                  </div>
                  <div style="font-size:14px;line-height:1.7;">{summary}</div>
                  <div id="album-view-panel-{aid}">{view_media_html}</div>
                  {edit_panel_html}
                  <div style="display:flex;justify-content:space-between;align-items:center;margin-top:14px;padding-top:10px;border-top:1px solid var(--md-sys-color-outline-variant);flex-wrap:wrap;gap:8px;">
                    <div style="display:flex;align-items:center;gap:8px;">
                      <a href="/album/{tid}" class="back-link">进入相册 →</a>
                      {owner_btns}
                    </div>
                  </div>
                </article>
                "#,
                aid = item.id,
                tid = item.target_id,
                owner_avatar_html = owner_avatar_html,
                owner_name = escape_html(owner_name),
                time_str = time_str,
                summary = escape_html(&item.summary),
                view_media_html = view_media_html,
                edit_panel_html = edit_panel_html,
                owner_btns = owner_btns,
            )
        }
        _ => String::new(),
    }
}

fn render_interaction_bar(target_type: &str, target_id: i64, likes: i64, comments: &[CommentRecord]) -> String {
    let key = format!("{}-{}", target_type, target_id);
    let mut comments_html = String::new();
    for c in comments {
        comments_html.push_str(&format!(
            r#"<div class="cmt-item"><strong>{}</strong>：{}</div>"#,
            escape_html(&c.username),
            escape_html(&c.content)
        ));
    }

    format!(
        r#"
        <div class="interaction-box" id="box-{key}">
          <div class="action-row">
            <button type="button" class="btn-like" data-target-type="{target_type}" data-target-id="{target_id}" onclick="onToggleLike(this)">
              赞 <span class="like-count">{likes}</span>
            </button>
          </div>
          <div class="comment-list" id="cmt-list-{key}">{comments_html}</div>
          <div class="comment-form">
            <input type="text" class="cmt-input" id="cmt-input-{key}" placeholder="写下评论..." />
            <button type="button" class="btn-cmt" onclick="onSubmitComment('{target_type}', {target_id})">发送</button>
          </div>
        </div>
        "#,
        key = key,
        target_type = target_type,
        target_id = target_id,
        likes = likes,
        comments_html = comments_html
    )
}

fn render_feed_interactions(
    target_type: &str, // "moment" | "activity" | "diary"
    target_id: i64,
    likes: i64,
    liked: bool,
    comments_html: &str,
) -> String {
    let dom_key = format!("{}-{}", escape_html(target_type), target_id);
    let active_cls = if liked { " is-liked" } else { "" };

    format!(
        r#"<div class="feed-interactions" data-target-type="{t_type}" data-target-id="{t_id}">
  <button type="button" class="feed-like-btn{active}" onclick="toggleFeedLike('{t_type}', {t_id}, this)">
    赞 <span class="feed-like-count">{likes}</span>
  </button>
  <div class="feed-comments" id="feed-comments-{key}">{comments}</div>
  <div class="feed-comment-form">
    <input type="text" id="feed-comment-input-{key}" placeholder="写下评论..." onkeydown="if(event.key==='Enter')submitFeedComment('{t_type}', {t_id}, '{key}')">
    <button type="button" onclick="submitFeedComment('{t_type}', {t_id}, '{key}')">发送</button>
  </div>
</div>"#,
        t_type = escape_html(target_type),
        t_id = target_id,
        key = dom_key,
        active = active_cls,
        likes = likes,
        comments = comments_html,
    )
}

fn render_feed_interaction_block(
    target_type: &str, // "moment" | "activity" | "diary"
    target_id: i64,
    likes: i64,
    liked: bool,
    comments_html: &str,
) -> String {
    let key = format!("{}-{}", escape_html(target_type), target_id);
    let active = if liked { " is-liked" } else { "" };

    format!(
        r#"<div class="qz-feed-actions" data-target-type="{t_type}" data-target-id="{t_id}">
  <button type="button" class="qz-like-btn{active}" onclick="toggleFeedLike('{t_type}', {t_id}, this)">
    点赞 <span class="qz-like-count">{likes}</span>
  </button>
  <div class="qz-comment-list" id="qz-comment-list-{key}">{comments}</div>
  <div class="qz-comment-box">
    <input type="text" id="qz-comment-input-{key}" placeholder="写评论..." onkeydown="if(event.key==='Enter')submitFeedComment('{t_type}', {t_id}, '{key}')">
    <button type="button" onclick="submitFeedComment('{t_type}', {t_id}, '{key}')">评论</button>
  </div>
</div>"#,
        t_type = escape_html(target_type),
        t_id = target_id,
        key = key,
        active = active,
        likes = likes,
        comments = comments_html,
    )
}
