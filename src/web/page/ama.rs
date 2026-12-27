//! 匿名问答箱页（`/ama`）。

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
                    format!(
                        r#" ondblclick="editAmaAnswer({id}, this)" title="双击编辑回答" style="cursor:pointer;""#,
                        id = q.id
                    )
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
                          <button type="button" class="like-pill-btn" onclick="event.stopPropagation();sendLike('ama', ${{qId}}, this)"><svg class="like-heart-svg" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M20.84 4.61a5.5 5.5 0 0 0-7.78 0L12 5.67l-1.06-1.06a5.5 5.5 0 0 0-7.78 7.78l1.06 1.06L12 21.23l7.78-7.78 1.06-1.06a5.5 5.5 0 0 0 0-7.78z"/></svg><span class="like-count">0</span></button>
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

    Html(m3_shell_with_context(
        &format!("匿问我答 - {}", blog_title),
        blog_title,
        &action_btn,
        &body,
        PageShellContext::new("ama", PageLayout::Default),
        None,
    ))
}
