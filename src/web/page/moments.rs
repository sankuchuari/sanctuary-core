//! 说说时间线页（`/moments`）与说说分页接口（`/api/moments`）。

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

#[allow(unused_imports)]
use super::home::{FEED_PAGE_SIZE, FeedPageQuery};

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
            let after_cnt =
                content_db::count_moments_after_ts(&state.content_pool, ym_end_ts - 1).await;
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
        let comments =
            content_db::list_comments_with_activity(&state.content_pool, "moment", m.id).await;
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
              <div style="display:flex;justify-content:space-between;align-items:center;gap:8px;flex-wrap:wrap;margin-bottom:12px;">
                <div style="display:flex;align-items:center;gap:8px;">
                  {edit_svg}
                  <strong style="font-size:15px;">发布新说说</strong>
                </div>
                <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap;">
                  <button type="button" class="like-pill-btn" id="globalRescanMomentsBtn" onclick="triggerGlobalRescan(this)" title="重新扫描起始时间后的所有 QQ 空间说说与 X 推文并补录遗漏动态" style="height:28px;font-size:12px;">{rescan_svg}<span>重新扫描未同步动态</span></button>
                  <a href="/edit/moments?manage=1" class="back-link">批量管理 →</a>
                </div>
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
            "#,
            edit_svg = edit_svg,
            image_svg = image_svg,
            rescan_svg = refresh_svg(),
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
        let comments =
            content_db::list_comments_with_activity(&state.content_pool, "moment", m.id).await;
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
            let m_active_cls = if y_idx == 0 && m_idx == 0 {
                " active"
            } else {
                ""
            };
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
                  <span class="qz-views-text" id="qz-heat-${newId}" data-comments="0" data-likes="0" data-views="0"><svg class="ui-inline-svg heat-flame-svg" width="14" height="14" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M13.5 2.2c.4 2.5-.9 4.5-2.3 5.9-.5.5-1.1 1-1.6 1.6-.4-.7-.6-1.5-.5-2.4-1.8 1.5-3.1 3.9-3.1 6.4 0 3.7 2.8 6.5 6.4 6.5 3.6 0 6.6-2.8 6.6-6.7 0-3.9-2.2-8.4-5.5-11.3zm-1.1 15.5c-1.5 0-2.6-1.1-2.6-2.7 0-1.1.6-2.1 1.6-2.9.2 1.1.9 1.7 1.7 2.1.7.4 1.3 1 1.3 1.9 0 1-.8 1.6-2 1.6z"/></svg>热度 0°C</span>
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
        current_user
            .as_ref()
            .map(|u| u.username.as_str())
            .unwrap_or(""),
    )
    .unwrap_or_default();
    let style_json = serde_json::to_string(card_style).unwrap_or_default();
    let moments_layout_html = if has_moments {
        format!(
            r#"
            <div class="moments-layout">
              <aside class="moments-timeline-aside" data-sc-sidebar="expanded" data-sc-sidebar-kind="moments-timeline" aria-label="说说时间轴">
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

    Html(m3_shell_with_context(
        &format!("说说 - {}", blog_title),
        blog_title,
        &action_btn,
        &body,
        PageShellContext::new("moments", PageLayout::Default),
        None,
    ))
}
