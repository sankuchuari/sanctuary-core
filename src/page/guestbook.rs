//! 访客留言板页（`/guestbook`）。

#[allow(unused_imports)]
use crate::{
    AppState,
    config::load_zone_setting,
    content_db, db,
    live::LiveSession,
};
#[allow(unused_imports)]
use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, header},
    response::{Html, IntoResponse, Redirect, Response},
};
#[allow(unused_imports)]
use super::{
    cards::*,
    common::*,
    markdown::*,
    shell::*,
    shell_css_asset, shell_js_asset,
};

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
