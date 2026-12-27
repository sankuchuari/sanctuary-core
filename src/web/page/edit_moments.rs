//! 博主说说发布与编辑页（`/edit/moments`）。

#[allow(unused_imports)]
use super::{cards::*, common::*, markdown::*, shell::*, shell_css_asset, shell_js_asset};
#[allow(unused_imports)]
use crate::{AppState, config::load_zone_setting, content_db, db, live::LiveSession};
#[allow(unused_imports)]
use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, header},
    response::{Html, IntoResponse, Redirect, Response},
};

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
        let page_title = if target_moment.is_some() {
            "编辑说说"
        } else {
            "写说说"
        };
        let btn_label = if target_moment.is_some() {
            "保存"
        } else {
            "发表"
        };
        let init_text = target_moment
            .map(|m| escape_html(&m.text))
            .unwrap_or_default();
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

        return Html(m3_shell_with_context(
            &format!("{} - {}", page_title, blog_title),
            blog_title,
            &action_btn,
            &body,
            PageShellContext::new("edit-moments", PageLayout::Editor),
            None,
        ))
        .into_response();
    }
    let mut rows = String::new();

    for m in &moments {
        let img_hint = if m.images.is_empty() {
            String::new()
        } else {
            format!(
                r#"<span style="font-size:12px;color:var(--md-sys-color-outline);">（含 {} 张配图）</span>"#,
                m.images.len()
            )
        };
        let imgs_json =
            escape_html(&serde_json::to_string(&m.images).unwrap_or_else(|_| "[]".into()));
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
        <div class="subpage-header" style="gap:10px;flex-wrap:wrap;">
          <h2 style="font-size:18px;font-weight:700;">管理说说</h2>
          <div style="display:flex;align-items:center;gap:10px;flex-wrap:wrap;">
            <button type="button" class="like-pill-btn" onclick="triggerGlobalRescan(this)" title="重新扫描起始时间后的所有 QQ 空间说说与 X 推文并补录遗漏动态" style="height:30px;font-size:12px;"><svg class="ui-inline-svg" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M21 12a9 9 0 1 1-2.64-6.36"/><path d="M21 3v6h-6"/></svg><span>重新扫描未同步动态</span></button>
            <a class="back-link" href="/moments">← 返回说说页</a>
          </div>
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

    Html(m3_shell_with_context(
        &format!("管理说说 - {}", blog_title),
        blog_title,
        &action_btn,
        &body,
        PageShellContext::new("edit-moments", PageLayout::Editor),
        None,
    ))
    .into_response()
}
