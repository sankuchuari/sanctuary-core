//! 相册画廊页（`/albums`）与相册详情页（`/album/:id`）。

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

/// 4. 相册列表页 `/albums`（含 3 天内上传新图右上角 `New!` 角标 + 博主专属相册回收站）
const ALBUMS_LIST_CSS: &str = include_str!("assets/albums_list.css");
const ALBUM_DETAIL_CSS: &str = include_str!("assets/album_detail.css");
const ALBUM_DETAIL_OWNER_JS: &str = include_str!("assets/album_detail_owner.js");
const ALBUM_DETAIL_LIGHTBOX_JS: &str = include_str!("assets/album_detail_lightbox.js");

fn render_album_owner_script(album: &content_db::AlbumRecord) -> String {
    let name_json = serde_json::to_string(&album.album_name).unwrap_or_default();
    let desc_json = serde_json::to_string(&album.description).unwrap_or_default();
    ALBUM_DETAIL_OWNER_JS
        .replace("__ALBUM_NAME_JSON__", &name_json)
        .replace("__ALBUM_DESC_JSON__", &desc_json)
        .replace("__ALBUM_ID__", &album.id.to_string())
}

fn render_album_lightbox_script(is_owner: bool, album_id: i64) -> String {
    let is_owner_js = if is_owner { "true" } else { "false" };
    ALBUM_DETAIL_LIGHTBOX_JS
        .replace("__ALBUM_IS_OWNER__", is_owner_js)
        .replace("__ALBUM_ID__", &album_id.to_string())
}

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
                r#"<video src="{src}#t=0.1" muted playsinline preload="metadata"></video>"#,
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
            <div id="albumTrashModal" data-sc-dialog="album-trash" role="dialog" aria-modal="true" onclick="if(event.target===this)closeAlbumTrashModal()"
                 style="display:none;position:fixed;inset:0;z-index:200;background:rgba(0,0,0,0.62);backdrop-filter:blur(6px);-webkit-backdrop-filter:blur(6px);align-items:center;justify-content:center;padding:20px;">
              <div class="m3-card" data-sc-dialog-panel style="width:100%;max-width:460px;max-height:80vh;display:flex;flex-direction:column;margin:0;padding:22px;border-radius:28px;box-shadow:0 16px 40px rgba(0,0,0,0.36);">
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
{albums_list_css}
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
        albums_list_css = ALBUMS_LIST_CSS,
        recycle_modal_and_js = recycle_modal_and_js,
        fab = fab,
    );

    Html(m3_shell_with_context(
        &format!("相册 - {}", blog_title),
        blog_title,
        &action_btn,
        &body,
        PageShellContext::new("albums", PageLayout::Default),
        None,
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
        return Html(m3_shell_with_context(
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
            PageShellContext::new("album-not-found", PageLayout::Default),
            None,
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
    let comments_section_html = render_comments_section(
        "album",
        album.id,
        &comments,
        can_comment,
        current_username,
        current_user_id,
        is_owner,
    );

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
        let owner_manage_js = render_album_owner_script(&album);
        let modal = format!(
            r#"
            {confirm_modal}
            <script>
{owner_manage_js}
            </script>
            "#,
            confirm_modal = confirm_modal,
            owner_manage_js = owner_manage_js,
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
{album_detail_css}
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
        <div id="photoLightbox" class="photo-lightbox-backdrop" data-sc-dialog="lightbox" role="dialog" aria-modal="true" onclick="if(event.target===this)closePhotoLightbox()">
          <button type="button" class="lb-close-btn" onclick="closePhotoLightbox()" aria-label="关闭">×</button>
          <button type="button" id="lbPrevBtn" class="lb-nav-btn lb-prev" onclick="stepPhotoLightbox(-1)" aria-label="上一张"><svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m15 18-6-6 6-6"/></svg></button>
          <button type="button" id="lbNextBtn" class="lb-nav-btn lb-next" onclick="stepPhotoLightbox(1)" aria-label="下一张"><svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m9 18 6-6-6-6"/></svg></button>

          <div id="lbStageCard" class="lb-stage-card" data-sc-dialog-panel>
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
{album_lightbox_js}
        </script>

        {owner_manage_modal_and_js}
        {fab}
        "#,
        hero_bg_media_html = hero_bg_media_html,
        album_detail_css = ALBUM_DETAIL_CSS,
        album_lightbox_js = render_album_lightbox_script(is_owner, album.id),
        owner_manage_btn = owner_manage_btn,
        title = escape_html(&album.album_name),
        intro_text = escape_html(&intro_text),
        comment_count = comments.len(),
        album_like_btn = album_like_btn,
        comments_section_html = comments_section_html,
        photos_html = photos_html,
        desc_hint = if is_owner {
            "点击编辑图片描述"
        } else {
            ""
        },
        safe_lightbox_script = safe_lightbox_script,
        owner_manage_modal_and_js = owner_manage_modal_and_js,
        fab = fab,
    );

    Html(m3_shell_with_context(
        &format!("{} - {}", album.album_name, blog_title),
        blog_title,
        &action_btn,
        &body,
        PageShellContext::new("album-detail", PageLayout::Default),
        None,
    ))
}
