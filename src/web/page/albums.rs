//! 相册画廊页（`/albums`）与相册详情页（`/album/:id`）。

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
          .album-stack-back > img,
          .album-stack-back > video {{
            width: 100%;
            height: 100%;
            object-fit: cover;
            display: block;
            dynamic-range-limit: high;
          }}
          .album-stack-back > video {{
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
          .album-stack-front > img,
          .album-stack-front > video {{
            width: 100%;
            height: 100%;
            object-fit: cover;
            display: block;
            dynamic-range-limit: high;
          }}
          .album-stack-front > video {{
            background: #000;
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
          .lb-stage-card .m3-video-wrap:fullscreen,
          .lb-stage-card .m3-video-wrap:-webkit-full-screen {{
            width: 100vw !important;
            height: 100vh !important;
            max-width: 100vw !important;
            max-height: 100vh !important;
            border-radius: 0 !important;
            border: none !important;
            background: #000 !important;
          }}
          .lb-stage-card .m3-video-wrap:fullscreen video,
          .lb-stage-card .m3-video-wrap:-webkit-full-screen video {{
            width: 100% !important;
            height: 100% !important;
            max-width: 100vw !important;
            max-height: 100vh !important;
            border-radius: 0 !important;
            object-fit: contain !important;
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
          <button type="button" id="lbPrevBtn" class="lb-nav-btn lb-prev" onclick="stepPhotoLightbox(-1)" aria-label="上一张"><svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m15 18-6-6 6-6"/></svg></button>
          <button type="button" id="lbNextBtn" class="lb-nav-btn lb-next" onclick="stepPhotoLightbox(1)" aria-label="下一张"><svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m9 18 6-6-6-6"/></svg></button>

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
