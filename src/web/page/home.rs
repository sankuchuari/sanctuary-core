//! 首页（`/`）、首页信息流分页接口（`/api/home_feed`）与动态详情页（`/activity/:id`）。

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

pub(super) const FEED_PAGE_SIZE: i64 = 20;

#[derive(serde::Deserialize)]
pub struct FeedPageQuery {
    pub offset: Option<i64>,
    pub limit: Option<i64>,
    pub ym: Option<String>,
    pub jump: Option<u8>,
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
                  <div class="home-moment-body" style="font-size:15px;line-height:1.65;white-space:pre-wrap;word-break:break-word;">{body_text}</div>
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

    let live_session_opt: Option<LiveSession> = state.live.current.read().await.clone();
    let live_viewers = state.live.viewer_count();
    let initial_live_active = live_session_opt.is_some();
    let initial_live_webrtc = state.live.is_webrtc_active();
    let initial_live_title = live_session_opt
        .as_ref()
        .map(|s| s.title.clone())
        .unwrap_or_default();
    let initial_live_stream_url = live_session_opt
        .as_ref()
        .and_then(|s| s.stream_url.clone())
        .unwrap_or_default();
    let initial_live_mime = live_session_opt
        .as_ref()
        .map(|s| s.mse_mime())
        .unwrap_or("");

    let live_entry_slot = format!(
        r#"
        <div id="homeLiveEntrySlot" data-active="{active_flag}" data-webrtc="{webrtc_flag}" data-title="{title_attr}" data-stream-url="{stream_attr}" data-mime="{mime_attr}" data-viewers="{viewers}" data-owner="{owner_attr}" style="display:{display};">
          <section class="m3-card live-entry-card">
            <div class="live-entry-head">
              <div class="live-entry-head-left">
                <svg class="live-dot-svg" viewBox="0 0 12 12" width="10" height="10" aria-hidden="true"><circle cx="6" cy="6" r="5" fill="currentColor"/></svg>
                <span class="live-entry-host" id="homeLiveOwnerName">{owner_name}</span>
              </div>
              <div class="live-entry-head-right">
                <span class="live-viewers-chip" aria-label="正在观看" title="正在观看">
                  <svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7-10-7-10-7Z"/><circle cx="12" cy="12" r="3"/></svg>
                  <span id="homeLiveViewers">{viewers}</span>
                </span>
                <a href="/live" class="live-enter-icon-btn" aria-label="进入直播间" title="进入直播间">
                  <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 12h14m-7-7 7 7-7 7"/></svg>
                </a>
              </div>
            </div>
            <a href="/live" class="live-preview-stage" id="homeLivePreviewLink">
              <video id="homeLivePreviewVideo" autoplay muted playsinline></video>
              <div class="live-preview-topbar">
                <span class="live-status-badge" id="homeLiveStatus" aria-label="连接中" title="连接中"><svg class="live-spin-svg" viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" aria-hidden="true"><path d="M21 12a9 9 0 1 1-6.22-8.56"/></svg></span>
                <button type="button" id="homeLiveMuteBtn" class="live-icon-btn" aria-label="开启声音" title="开启声音"><svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M11 5 6 9H2v6h4l5 4V5Z"/><line x1="22" y1="9" x2="16" y2="15"/><line x1="16" y1="9" x2="22" y2="15"/></svg></button>
              </div>
              <div class="live-preview-footer">
                <div style="min-width:0;flex:1;">
                  <div class="live-preview-title" id="homeLiveTitle">{title_html}</div>
                </div>
              </div>
            </a>
          </section>
        </div>
        <script>
        (() => {{
          const slot = document.getElementById('homeLiveEntrySlot');
          if (!slot) return;
          const video = document.getElementById('homeLivePreviewVideo');
          const statusEl = document.getElementById('homeLiveStatus');
          const titleEl = document.getElementById('homeLiveTitle');
          const viewersEl = document.getElementById('homeLiveViewers');
          const ownerEl = document.getElementById('homeLiveOwnerName');
          const muteBtn = document.getElementById('homeLiveMuteBtn');

          const SVG_LIVE_DOT = '<svg class="live-dot-svg" viewBox="0 0 12 12" width="10" height="10" aria-hidden="true"><circle cx="6" cy="6" r="5" fill="currentColor"/></svg>';
          const SVG_SPIN = '<svg class="live-spin-svg" viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" aria-hidden="true"><path d="M21 12a9 9 0 1 1-6.22-8.56"/></svg>';
          const SVG_VOL_OFF = '<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M11 5 6 9H2v6h4l5 4V5Z"/><line x1="22" y1="9" x2="16" y2="15"/><line x1="16" y1="9" x2="22" y2="15"/></svg>';
          const SVG_VOL_ON = '<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M11 5 6 9H2v6h4l5 4V5Z"/><path d="M15.54 8.46a5 5 0 0 1 0 7.07"/><path d="M19.07 4.93a10 10 0 0 1 0 14.14"/></svg>';

          function setPreviewState(state) {{
            if (!statusEl) return;
            if (state === 'live') {{
              statusEl.innerHTML = SVG_LIVE_DOT;
              statusEl.setAttribute('aria-label', '直播中');
              statusEl.title = '直播中';
            }} else {{
              statusEl.innerHTML = SVG_SPIN;
              statusEl.setAttribute('aria-label', '连接中');
              statusEl.title = '连接中';
            }}
          }}

          let ws = null;
          let pc = null;
          let flvPlayer = null;
          let hlsHandle = null;
          let objectUrl = null;
          let pollTimer = null;
          let pollInflight = false;
          let pollAbortCtrl = null;
          let disposed = false;
          let activeStreamKey = null;
          let fetchAbortCtrl = null;
          let cancelPendingIce = null;

          function getFetchSignal() {{
            if (!fetchAbortCtrl) fetchAbortCtrl = new AbortController();
            return fetchAbortCtrl.signal;
          }}

          function stopPreviewStream() {{
            if (fetchAbortCtrl) {{
              try {{ fetchAbortCtrl.abort(); }} catch (_) {{}}
              fetchAbortCtrl = null;
            }}
            if (cancelPendingIce) {{
              const fn = cancelPendingIce;
              cancelPendingIce = null;
              try {{ fn(); }} catch (_) {{}}
            }}
            if (pc) {{
              try {{
                pc.ontrack = null;
                pc.oniceconnectionstatechange = null;
                pc.close();
              }} catch (_) {{}}
              pc = null;
            }}
            if (flvPlayer) {{
              try {{ flvPlayer.destroy(); }} catch (_) {{}}
              flvPlayer = null;
            }}
            if (hlsHandle) {{
              try {{ hlsHandle.destroy(); }} catch (_) {{}}
              hlsHandle = null;
            }}
            if (ws) {{
              try {{ ws.onopen = null; ws.onmessage = null; ws.onclose = null; ws.close(); }} catch (_) {{}}
              ws = null;
            }}
            if (video) {{
              try {{
                video.pause();
                video.srcObject = null;
                video.removeAttribute('src');
                video.load();
              }} catch (_) {{}}
            }}
            if (objectUrl) {{
              try {{ URL.revokeObjectURL(objectUrl); }} catch (_) {{}}
              objectUrl = null;
            }}
            activeStreamKey = null;
          }}

          function isInitHeader(bytes) {{
            if (!bytes || bytes.length < 8) return false;
            if (bytes[4] === 0x66 && bytes[5] === 0x74 && bytes[6] === 0x79 && bytes[7] === 0x70) return true;
            return bytes[0] === 0x1A && bytes[1] === 0x45 && bytes[2] === 0xDF && bytes[3] === 0xA3;
          }}

          function indexOfAscii(bytes, text) {{
            if (!bytes || bytes.length < text.length) return -1;
            for (let i = 0; i <= bytes.length - text.length; i++) {{
              let ok = true;
              for (let j = 0; j < text.length; j++) {{
                if (bytes[i + j] !== text.charCodeAt(j)) {{ ok = false; break; }}
              }}
              if (ok) return i;
            }}
            return -1;
          }}

          function startMsePreview(streamKey, preferredMime) {{
            if (!window.MediaSource) {{
              setPreviewState('loading');
              return;
            }}

            let ms = null;
            let sourceBuffer = null;
            let mseStarted = false;
            const queue = [];

            const flushQueue = () => {{
              if (disposed || activeStreamKey !== streamKey) return;
              if (!ms || ms.readyState !== 'open' || !sourceBuffer || sourceBuffer.updating || queue.length === 0) return;
              const chunk = queue.shift();
              try {{
                sourceBuffer.appendBuffer(chunk);
              }} catch (err) {{
                if (err && err.name === 'QuotaExceededError') {{
                  queue.unshift(chunk);
                  try {{
                    if (video.buffered && video.buffered.length > 0) {{
                      const end = video.buffered.end(video.buffered.length - 1);
                      sourceBuffer.remove(0, Math.max(0, end - 6));
                      return;
                    }}
                  }} catch (_) {{}}
                }}
                activeStreamKey = null;
              }}
            }};

            const initMse = (initBytes) => {{
              const mimes = [];
              const isMp4 = initBytes && initBytes.length >= 8
                && initBytes[4] === 0x66 && initBytes[5] === 0x74
                && initBytes[6] === 0x79 && initBytes[7] === 0x70;
              if (isMp4) {{
                const avccIdx = indexOfAscii(initBytes, 'avcC');
                let avcCodec = null;
                if (avccIdx !== -1 && avccIdx + 8 <= initBytes.length) {{
                  const p = initBytes[avccIdx + 5].toString(16).padStart(2, '0').toUpperCase();
                  const c = initBytes[avccIdx + 6].toString(16).padStart(2, '0').toUpperCase();
                  const l = initBytes[avccIdx + 7].toString(16).padStart(2, '0').toUpperCase();
                  avcCodec = 'avc1.' + p + c + l;
                }} else if (indexOfAscii(initBytes, 'avc1') !== -1) {{
                  avcCodec = 'avc1.42C01F';
                }}
                const hasAac = indexOfAscii(initBytes, 'mp4a') !== -1;
                if (avcCodec && hasAac) mimes.push('video/mp4; codecs="' + avcCodec + ', mp4a.40.2"');
                else if (avcCodec) mimes.push('video/mp4; codecs="' + avcCodec + '"');
                else if (hasAac) mimes.push('audio/mp4; codecs="mp4a.40.2"');
                mimes.push('video/mp4; codecs="avc1.42C01F, mp4a.40.2"', 'video/mp4; codecs="avc1.42C01F"');
              }} else {{
                const hasVp8 = indexOfAscii(initBytes, 'V_VP8') !== -1;
                const hasVp9 = indexOfAscii(initBytes, 'V_VP9') !== -1;
                const hasOpus = indexOfAscii(initBytes, 'A_OPUS') !== -1;
                if (hasVp8 && hasOpus) mimes.push('video/webm; codecs="vp8, opus"');
                else if (hasVp9 && hasOpus) mimes.push('video/webm; codecs="vp9, opus"');
                else if (hasVp8) mimes.push('video/webm; codecs="vp8"');
                else if (hasVp9) mimes.push('video/webm; codecs="vp9"');
                else if (hasOpus) mimes.push('audio/webm; codecs="opus"');
                mimes.push('video/webm; codecs="vp8, opus"', 'video/webm; codecs="vp8"', 'video/webm');
              }}
              if (preferredMime) mimes.push(preferredMime);
              const chosenMime = mimes.find((m) => MediaSource.isTypeSupported(m));
              if (!chosenMime) {{
                setPreviewState('loading');
                return;
              }}
              ms = new MediaSource();
              objectUrl = URL.createObjectURL(ms);
              video.src = objectUrl;
              video.preservesPitch = true;
              video.webkitPreservesPitch = true;
              let jumpedInitial = false;
              ms.addEventListener('sourceopen', () => {{
                if (disposed || activeStreamKey !== streamKey || ms.readyState !== 'open') return;
                try {{
                  sourceBuffer = ms.addSourceBuffer(chosenMime);
                  sourceBuffer.addEventListener('updateend', () => {{
                    if (disposed || activeStreamKey !== streamKey || !sourceBuffer || !ms || ms.readyState !== 'open') return;
                    try {{
                      if (video.buffered && video.buffered.length > 0) {{
                        const last = video.buffered.length - 1;
                        const start = video.buffered.start(last);
                        const end = video.buffered.end(last);
                        const lag = end - video.currentTime;
                        if (!jumpedInitial) {{
                          if (end - start >= 0.08 || lag >= 0.08) {{
                            jumpedInitial = true;
                            video.currentTime = Math.max(start, end - 0.10);
                            if (video.playbackRate !== 1.0) video.playbackRate = 1.0;
                          }}
                        }} else if (video.currentTime < start || lag > 0.90) {{
                          video.currentTime = Math.max(start, end - 0.12);
                          if (video.playbackRate !== 1.0) video.playbackRate = 1.0;
                        }} else if (lag > 0.32) {{
                          if (video.playbackRate !== 1.12) video.playbackRate = 1.12;
                        }} else if (lag > 0.18) {{
                          if (video.playbackRate !== 1.04) video.playbackRate = 1.04;
                        }} else if (lag <= 0.13 && video.playbackRate !== 1.0) {{
                          video.playbackRate = 1.0;
                        }}
                        if (video.paused && jumpedInitial) video.play().catch(() => {{}});
                        if (!sourceBuffer.updating && end - start > 15) {{
                          sourceBuffer.remove(0, end - 8);
                          return;
                        }}
                      }}
                    }} catch (_) {{}}
                    flushQueue();
                  }});
                  flushQueue();
                }} catch (_) {{
                  setPreviewState('loading');
                }}
              }});
            }};

            video.onplaying = () => {{
              if (!disposed) setPreviewState('live');
            }};
            video.onerror = () => {{
              if (!disposed && activeStreamKey === streamKey) {{
                activeStreamKey = null;
                setPreviewState('loading');
              }}
            }};

            const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
            ws = new WebSocket(proto + '//' + location.host + '/ws/live?mode=preview');
            ws.binaryType = 'arraybuffer';
            ws.onopen = () => {{
              setPreviewState('loading');
            }};
            ws.onmessage = (ev) => {{
              if (ev.data instanceof ArrayBuffer) {{
                const bytes = new Uint8Array(ev.data);
                if (!mseStarted) {{
                  if (!isInitHeader(bytes)) return;
                  mseStarted = true;
                  queue.push(bytes);
                  initMse(bytes);
                  return;
                }}
                queue.push(bytes);
                if (queue.length > 18) queue.splice(0, queue.length - 8);
                flushQueue();
              }} else if (typeof ev.data === 'string') {{
                try {{
                  const parsed = JSON.parse(ev.data);
                  if (parsed && parsed.type === 'live_ended') {{
                    slot.style.display = 'none';
                    slot.dataset.active = '0';
                    stopPreviewStream();
                    return;
                  }}
                }} catch (_) {{}}
              }}
            }};
            ws.onclose = () => {{
              if (!disposed && slot.dataset.active === '1' && activeStreamKey === streamKey) {{
                activeStreamKey = null;
                setPreviewState('loading');
              }}
            }};
          }}

          async function tryPreviewRoute(streamKey, route, timeoutMs) {{
            const peer = new RTCPeerConnection({{ iceServers: [] }});
            pc = peer;
            peer.addTransceiver('video', {{ direction: 'recvonly' }});
            peer.addTransceiver('audio', {{ direction: 'recvonly' }});
            const remoteStream = new MediaStream();
            peer.ontrack = (ev) => {{
              if (disposed || activeStreamKey !== streamKey || pc !== peer) return;
              if (ev.receiver) {{
                try {{
                  if ('playoutDelayHint' in ev.receiver) ev.receiver.playoutDelayHint = 0;
                  if ('jitterBufferTarget' in ev.receiver) ev.receiver.jitterBufferTarget = 0;
                }} catch (_) {{}}
              }}
              if (!remoteStream.getTracks().includes(ev.track)) {{
                remoteStream.addTrack(ev.track);
              }}
              if (video.srcObject !== remoteStream) {{
                video.srcObject = remoteStream;
              }}
              video.play().catch(() => {{}});
            }};
            try {{
              const offer = await peer.createOffer();
              await peer.setLocalDescription(offer);
              await new Promise((resolve) => {{
                if (peer.iceGatheringState === 'complete') return resolve();
                const done = () => {{
                  peer.removeEventListener('icegatheringstatechange', onState);
                  clearTimeout(t);
                  resolve();
                }};
                const onState = () => {{ if (peer.iceGatheringState === 'complete') done(); }};
                const t = setTimeout(done, 450);
                peer.addEventListener('icegatheringstatechange', onState);
              }});
              if (disposed || activeStreamKey !== streamKey) {{ peer.close(); return false; }}
              const resp = await fetch('/api/live/whep', {{
                method: 'POST',
                headers: {{ 'Content-Type': 'application/json' }},
                body: JSON.stringify({{ sdp: peer.localDescription.sdp, route }}),
                signal: getFetchSignal()
              }});
              if (!resp.ok) throw new Error('WHEP HTTP ' + resp.status);
              const ans = await resp.json();
              if (!ans || !ans.sdp) throw new Error('Empty SDP answer');
              if (disposed || activeStreamKey !== streamKey) {{ peer.close(); return false; }}
              await peer.setRemoteDescription({{ type: 'answer', sdp: ans.sdp }});
              const ok = await new Promise((resolve) => {{
                let settled = false;
                const finish = (v) => {{
                  if (settled) return;
                  settled = true;
                  clearTimeout(t);
                  peer.removeEventListener('iceconnectionstatechange', onIce);
                  if (cancelPendingIce === abortWait) cancelPendingIce = null;
                  resolve(v);
                }};
                const abortWait = () => finish(false);
                cancelPendingIce = abortWait;
                const onIce = () => {{
                  if (disposed || activeStreamKey !== streamKey) return finish(false);
                  const st = peer.iceConnectionState;
                  if (st === 'connected' || st === 'completed') return finish(true);
                  if (st === 'failed' || st === 'closed') return finish(false);
                }};
                const t = setTimeout(() => finish(peer.iceConnectionState === 'connected' || peer.iceConnectionState === 'completed'), timeoutMs);
                peer.addEventListener('iceconnectionstatechange', onIce);
                onIce();
              }});
              if (!ok) {{
                try {{ peer.ontrack = null; peer.oniceconnectionstatechange = null; peer.close(); }} catch (_) {{}}
                if (pc === peer) pc = null;
                return false;
              }}
              peer.oniceconnectionstatechange = () => {{
                if (disposed || activeStreamKey !== streamKey || pc !== peer) return;
                if (peer.iceConnectionState === 'failed' || peer.iceConnectionState === 'disconnected') {{
                  activeStreamKey = null;
                  setPreviewState('loading');
                }}
              }};
              return true;
            }} catch (_) {{
              try {{ peer.ontrack = null; peer.oniceconnectionstatechange = null; peer.close(); }} catch (_) {{}}
              if (pc === peer) pc = null;
              return false;
            }}
          }}

          async function startWebRtcPreview(streamKey, preferredMime) {{
            setPreviewState('loading');
            let net = {{}};
            try {{
              const r = await fetch('/api/live/status', {{ cache: 'no-store', signal: getFetchSignal() }});
              if (r.ok) {{
                const d = await r.json();
                if (d && d.active === false) {{
                  syncLiveState(d);
                  return;
                }}
                net = d.network || {{}};
              }}
            }} catch (_) {{}}
            if (disposed || activeStreamKey !== streamKey) return;

            const h = (location.hostname || '').toLowerCase();
            const isLan = h === 'localhost' || h === '127.0.0.1' || h === '[::1]' || h === '::1'
              || h.startsWith('192.168.') || h.startsWith('10.') || h.endsWith('.local')
              || /^172\.(1[6-9]|2\d|3[01])\./.test(h);
            const hasDeckPublic = !!(net.deck_ipv4 || net.deck_ipv6);
            const hasServerPublic = !!(net.server_ipv4 || net.server_ipv6);

            const plan = [];
            if (net.deck_direct_ready && (isLan || hasDeckPublic)) plan.push({{ route: 'deck_direct', label: '直连输出端', timeout: 2800 }});
            if (isLan || hasServerPublic) plan.push({{ route: 'server_direct', label: '直连服务端', timeout: 2800 }});
            if (net.server_frp_configured) plan.push({{ route: 'server_frp', label: '内网穿透', timeout: 6500 }});

            for (const step of plan) {{
              if (disposed || activeStreamKey !== streamKey) return;
              video.onplaying = () => {{
                if (!disposed) setPreviewState('live');
              }};
              const ok = await tryPreviewRoute(streamKey, step.route, step.timeout);
              if (ok) {{
                if (!disposed) setPreviewState('live');
                return;
              }}
            }}

            if (!disposed && activeStreamKey === streamKey) {{
              stopPreviewStream();
              const fallbackKey = 'fallback:live:' + (preferredMime || 'default');
              activeStreamKey = fallbackKey;
              startFlvOrHlsPreview(fallbackKey, preferredMime);
            }}
          }}

          function startFlvOrHlsPreview(streamKey, preferredMime) {{
            const helper = window.SanctuaryLiveHelper;
            const isIos = !!(helper && helper.isIosDevice());
            const canNativeHls = !!(helper && helper.canPlayNativeHls());
            const canFlv = !!(window.SanctuaryFlvPlayer && window.SanctuaryFlvPlayer.isSupported());

            if ((isIos || !canFlv) && canNativeHls) {{
              hlsHandle = helper.attachLlHls(video, '/api/live/hls/index.m3u8', {{
                onPlaying: () => {{ if (!disposed) setPreviewState('live'); }},
                onError: () => {{
                  if (!disposed && activeStreamKey === streamKey && window.MediaSource) {{
                    startMsePreview(streamKey, preferredMime);
                  }}
                }},
              }});
              return;
            }}
            if (canFlv) {{
              let flvStarted = false;
              const guard = setTimeout(() => {{
                if (!disposed && activeStreamKey === streamKey && !flvStarted && window.MediaSource) {{
                  if (flvPlayer) {{ try {{ flvPlayer.destroy(); }} catch (_) {{}} flvPlayer = null; }}
                  startMsePreview(streamKey, preferredMime);
                }}
              }}, 5500);
              flvPlayer = new window.SanctuaryFlvPlayer(video, '/api/live/flv', {{
                isLive: true,
                stutterSmoothBufferSec: 0.25,
                onPlaying: () => {{
                  flvStarted = true;
                  clearTimeout(guard);
                  if (!disposed) setPreviewState('live');
                }},
                onError: () => {{
                  clearTimeout(guard);
                  if (!disposed && activeStreamKey === streamKey && !flvStarted && window.MediaSource) {{
                    startMsePreview(streamKey, preferredMime);
                  }}
                }},
              }});
              flvPlayer.start();
              return;
            }}
            startMsePreview(streamKey, preferredMime);
          }}

          function startPreviewStream(externalUrl, preferredMime, useWebRtc) {{
            if (!video || disposed) return;
            const streamKey = externalUrl
              ? ('ext:' + externalUrl)
              : (useWebRtc && window.RTCPeerConnection
                ? 'webrtc:live'
                : ('fallback:live:' + (preferredMime || 'default')));
            if (activeStreamKey === streamKey) return;
            stopPreviewStream();
            activeStreamKey = streamKey;

            if (externalUrl) {{
              video.src = externalUrl;
              video.play().catch(() => {{}});
              setPreviewState('live');
              return;
            }}

            if (useWebRtc && window.RTCPeerConnection) {{
              startWebRtcPreview(streamKey, preferredMime);
            }} else {{
              startFlvOrHlsPreview(streamKey, preferredMime);
            }}
          }}

          function syncLiveState(data) {{
            if (disposed || !data) return;
            const isActive = !!data.active;
            slot.dataset.active = isActive ? '1' : '0';
            slot.dataset.webrtc = data.webrtc ? '1' : '0';
            if (isActive) {{
              if (titleEl) titleEl.textContent = data.title || '博主直播中';
              if (viewersEl && typeof data.viewers === 'number') viewersEl.textContent = String(data.viewers);
              if (ownerEl && data.owner_name) ownerEl.textContent = data.owner_name;
              slot.style.display = '';
              startPreviewStream(data.stream_url || '', data.mime || '', data.webrtc !== false);
            }} else {{
              slot.style.display = 'none';
              stopPreviewStream();
            }}
          }}

          if (muteBtn && video) {{
            muteBtn.addEventListener('click', (e) => {{
              e.preventDefault();
              e.stopPropagation();
              video.muted = !video.muted;
              if (!video.muted) video.play().catch(() => {{}});
              muteBtn.innerHTML = video.muted ? SVG_VOL_OFF : SVG_VOL_ON;
              muteBtn.setAttribute('aria-label', video.muted ? '开启声音' : '静音');
              muteBtn.title = video.muted ? '开启声音' : '静音';
            }});
          }}

          if (slot.dataset.active === '1') {{
            startPreviewStream(slot.dataset.streamUrl || '', slot.dataset.mime || '', slot.dataset.webrtc === '1');
          }}

          async function pollStatus() {{
            if (disposed || pollInflight) return;
            pollInflight = true;
            pollAbortCtrl = new AbortController();
            try {{
              const res = await fetch('/api/live/status', {{ cache: 'no-store', signal: pollAbortCtrl.signal }});
              if (!res.ok) return;
              const data = await res.json();
              syncLiveState(data);
            }} catch (_) {{}} finally {{
              pollInflight = false;
              pollAbortCtrl = null;
            }}
          }}

          pollStatus();
          pollTimer = setInterval(pollStatus, 8000);

          const abortPoll = () => {{
            if (pollAbortCtrl) {{
              try {{ pollAbortCtrl.abort(); }} catch (_) {{}}
              pollAbortCtrl = null;
            }}
            pollInflight = false;
          }};
          const cleanup = () => {{
            disposed = true;
            if (pollTimer) {{ clearInterval(pollTimer); pollTimer = null; }}
            abortPoll();
            stopPreviewStream();
          }};
          window.__pjaxBeforeNavigate = () => {{ abortPoll(); stopPreviewStream(); }};
          window.__pjaxCleanup = cleanup;
          window.addEventListener('pagehide', cleanup, {{ once: true }});
        }})();
        </script>
        "#,
        active_flag = if initial_live_active { "1" } else { "0" },
        webrtc_flag = if initial_live_webrtc { "1" } else { "0" },
        title_attr = escape_html(&initial_live_title),
        stream_attr = escape_html(&initial_live_stream_url),
        mime_attr = escape_html(initial_live_mime),
        viewers = live_viewers,
        owner_attr = escape_html(owner_name),
        display = if initial_live_active { "block" } else { "none" },
        owner_name = escape_html(owner_name),
        title_html = escape_html(if initial_live_title.is_empty() {
            "博主直播中"
        } else {
            &initial_live_title
        }),
    );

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

        {live_entry_slot}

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
        live_entry_slot = live_entry_slot,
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
