//! 共享信息流与内容卡片组件：说说卡片、动态卡片、日志预览卡片、媒体九宫格、引用卡片、点赞/评论区与留言弹幕墙。

#[allow(unused_imports)]
use super::{common::*, markdown::*, shell::*, shell_css_asset, shell_js_asset};
#[allow(unused_imports)]
use crate::{AppState, config::load_zone_setting, content_db, db, live::LiveSession};
#[allow(unused_imports)]
use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, header},
    response::{Html, IntoResponse, Redirect, Response},
};

pub(super) fn render_diary_meta_items(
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
    parts.push(format!(
        "<span>发布于 {}</span>",
        format_cn_full_date(created_at)
    ));
    if updated_at > created_at + 60 {
        parts.push(format!(
            r#"<span style="display:inline-flex;align-items:center;gap:4px;">{}更新于 {}</span>"#,
            refresh_svg(),
            format_cn_full_date(updated_at)
        ));
    }
    parts.push(format!(
        "<span>约 {} 字 · {} 分钟阅读</span>",
        char_count, read_mins
    ));
    if source == "qzone" {
        parts.push(qzone_source_badge_html());
    }
    format!(r#"<div class="log-card-dates">{}</div>"#, parts.join(""))
}

pub(super) fn render_diary_preview_card(
    d: &content_db::DiaryRecord,
    owner_name: &str,
    _show_timeline_id: bool,
    is_owner: bool,
) -> String {
    let meta = parse_diary_front_matter(&d.markdown, d.id);
    let dates_html =
        render_diary_meta_items(None, d.created_at, d.updated_at, &meta.body, &d.source);
    let summary_html = if meta.summary.is_empty() {
        String::new()
    } else {
        format!(
            r#"<p class="log-card-summary">{}</p>"#,
            escape_html(&meta.summary)
        )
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

pub(super) fn home_activity_script() -> &'static str {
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

pub(super) fn like_heart_svg() -> &'static str {
    r#"<svg class="like-heart-svg" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M20.84 4.61a5.5 5.5 0 0 0-7.78 0L12 5.67l-1.06-1.06a5.5 5.5 0 0 0-7.78 7.78l1.06 1.06L12 21.23l7.78-7.78 1.06-1.06a5.5 5.5 0 0 0 0-7.78z"/></svg>"#
}

pub(super) fn render_like_pill_btn(
    target_type: &str,
    target_id: i64,
    likes: i64,
    liked: bool,
) -> String {
    let active_cls = if liked { " liked" } else { "" };
    let active_style = if liked {
        "background:var(--md-sys-color-secondary-container);color:var(--md-sys-color-on-secondary-container);border-color:var(--md-sys-color-primary);"
    } else {
        ""
    };
    format!(
        r####"<button type="button" class="like-pill-btn{active_cls}" style="{active_style}" onclick="event.stopPropagation();sendLike('{target_type}', {target_id}, this)">{heart_svg}<span class="like-count">{likes}</span></button>"####,
        active_cls = active_cls,
        active_style = active_style,
        target_type = escape_html(target_type),
        target_id = target_id,
        heart_svg = like_heart_svg(),
        likes = likes,
    )
}

pub(super) fn render_comments_section(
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

pub(super) fn render_media_grid(urls: &[String]) -> String {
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
                    r#"<div class="m3-media-tile single" data-lb-src="{u}" data-lb-video="1" onclick="event.stopPropagation();openFeedLightbox(this)"><img src="{p}" loading="lazy" decoding="async" alt="视频封面" width="480" height="360" class="m3-video-poster-img" style="max-width:100%;max-height:480px;width:auto;height:auto;display:block;"><span class="m3-video-play-badge" aria-hidden="true"><svg width="22" height="22" viewBox="0 0 24 24" fill="currentColor"><polygon points="7 4 20 12 7 20 7 4"/></svg></span></div>"#,
                    u = esc,
                    p = p,
                ),
                None => format!(
                    r#"<div class="m3-media-tile single" data-lb-src="{u}" data-lb-video="1" onclick="event.stopPropagation();openFeedLightbox(this)"><video src="{u}#t=0.1" muted playsinline preload="metadata" style="max-width:100%;max-height:480px;width:auto;height:auto;display:block;"></video><span class="m3-video-play-badge" aria-hidden="true"><svg width="22" height="22" viewBox="0 0 24 24" fill="currentColor"><polygon points="7 4 20 12 7 20 7 4"/></svg></span></div>"#,
                    u = esc,
                ),
            }
        } else {
            let thumb = feed_image_thumb_url(url);
            let full = feed_image_full_url(url);
            format!(
                r#"<img src="{thumb}" data-lb-src="{u}" data-lb-video="0" loading="lazy" decoding="async" alt="动态配图" width="480" height="360" onclick="event.stopPropagation();openFeedLightbox(this)" style="max-width:100%;max-height:480px;width:auto;height:auto;border-radius:16px;border:1px solid var(--md-sys-color-outline-variant);display:block;cursor:zoom-in;background:var(--md-sys-color-surface-container-high);">"#,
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
                        r#"<div class="m3-media-tile grid-item" data-lb-src="{u}" data-lb-video="1" onclick="event.stopPropagation();openFeedLightbox(this)"><img src="{p}" loading="lazy" decoding="async" alt="视频封面" width="480" height="360" class="m3-video-poster-img" style="width:100%;height:100%;object-fit:cover;display:block;"><span class="m3-video-play-badge" aria-hidden="true"><svg width="20" height="20" viewBox="0 0 24 24" fill="currentColor"><polygon points="7 4 20 12 7 20 7 4"/></svg></span></div>"#,
                        u = esc,
                        p = p,
                    ),
                    None => format!(
                        r#"<div class="m3-media-tile grid-item" data-lb-src="{u}" data-lb-video="1" onclick="event.stopPropagation();openFeedLightbox(this)"><video src="{u}#t=0.1" muted playsinline preload="metadata" style="width:100%;height:100%;object-fit:cover;display:block;"></video><span class="m3-video-play-badge" aria-hidden="true"><svg width="20" height="20" viewBox="0 0 24 24" fill="currentColor"><polygon points="7 4 20 12 7 20 7 4"/></svg></span></div>"#,
                        u = esc,
                    ),
                }
            } else {
                let thumb = feed_image_thumb_url(url);
                let full = feed_image_full_url(url);
                format!(r#"<img src="{thumb}" data-lb-src="{u}" data-lb-video="0" loading="lazy" decoding="async" alt="动态配图" width="360" height="360" onclick="event.stopPropagation();openFeedLightbox(this)" style="cursor:zoom-in;background:var(--md-sys-color-surface-container-high);">"#, thumb = thumb, u = full)
            }
        })
        .collect();
    let cols_cls = if urls.len() == 2 || urls.len() == 4 {
        "cols-2"
    } else {
        "cols-3"
    };
    format!(r#"<div class="img-grid {cols_cls}">{items}</div>"#)
}

fn extract_first_http_url(text: &str) -> Option<String> {
    for raw_tok in text.split_whitespace() {
        let idx = raw_tok.find("https://").or_else(|| raw_tok.find("http://"));
        let Some(start) = idx else { continue };
        let cand = raw_tok[start..].trim_end_matches(|c: char| {
            matches!(
                c,
                '.' | ','
                    | '!'
                    | '?'
                    | ';'
                    | ':'
                    | ')'
                    | ']'
                    | '}'
                    | '\''
                    | '"'
                    | '>'
                    | '。'
                    | '，'
                    | '！'
                    | '？'
                    | '；'
                    | '：'
                    | '）'
                    | '】'
                    | '》'
                    | '」'
                    | '』'
            )
        });
        if cand.len() > 10 && (cand.starts_with("https://") || cand.starts_with("http://")) {
            return Some(cand.to_string());
        }
    }
    None
}

pub(super) fn render_quoted_tweet_node(
    q: &content_db::QuotedTweet,
    depth: usize,
    is_qzone: bool,
) -> String {
    if depth >= 3 {
        return String::new();
    }
    let host = ["x", "com"].join(".");
    let user_seg = q.author_username.trim().trim_start_matches('@');
    let explicit_url = q.url.trim();
    let raw_url = if explicit_url.starts_with("http://") || explicit_url.starts_with("https://") {
        explicit_url.to_string()
    } else if let Some(u) = extract_first_http_url(&q.text) {
        u
    } else if is_qzone {
        if !user_seg.is_empty() && !q.id.trim().is_empty() {
            format!(
                "https://user.qzone.qq.com/{}/mood/{}",
                user_seg,
                q.id.trim()
            )
        } else {
            String::new()
        }
    } else if !q.id.trim().is_empty() {
        let u = if user_seg.is_empty() {
            "i/web"
        } else {
            user_seg
        };
        format!("https://{}/{}/status/{}", host, u, q.id.trim())
    } else {
        String::new()
    };
    let url = if raw_url.is_empty() {
        String::new()
    } else {
        crate::sync::qzone_sync::normalize_qzone_external_url(&raw_url)
    };

    let avatar_html = if !q.author_avatar.trim().is_empty() {
        let av_src = if crate::is_allowed_ext_img_url(q.author_avatar.trim()) {
            format!(
                "/api/thumb?src={}&w=64",
                url_encode_component(q.author_avatar.trim())
            )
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
        format!(
            r#"<span class="x-quote-meta">{}</span>"#,
            meta_parts.join(" · ")
        )
    };

    let header_inner =
        format!(r#"{avatar_html}<span class="x-quote-name">{display_name}</span>{meta_html}"#);
    let header_html = if !url.is_empty() {
        format!(
            r#"<a class="x-quote-header" href="{}" target="_blank" rel="noopener noreferrer" title="打开引用链接">{}{}</a>"#,
            escape_html(&url),
            header_inner,
            external_link_svg()
        )
    } else {
        format!(r#"<div class="x-quote-header">{}</div>"#, header_inner)
    };

    let cleaned_text = if is_qzone {
        q.text.trim().to_string()
    } else {
        strip_tco_links(&q.text)
    };
    let dup_title = !q.author_name.trim().is_empty() && cleaned_text == q.author_name.trim();
    let text_html = if !cleaned_text.is_empty() && !dup_title {
        format!(
            r#"<div class="x-quote-text">{}</div>"#,
            if is_qzone {
                render_text_with_qzone_em(&cleaned_text)
            } else {
                escape_html(&cleaned_text)
            }
        )
    } else {
        String::new()
    };

    let media_html = if !q.media_urls.is_empty() {
        format!(
            r#"<div class="x-quote-media">{}</div>"#,
            render_media_grid(&q.media_urls)
        )
    } else {
        String::new()
    };

    let nested_html = match q.quoted.as_deref() {
        Some(inner) => render_quoted_tweet_node(inner, depth + 1, is_qzone),
        None => String::new(),
    };

    let base_cls = if depth == 0 {
        "x-quote-card"
    } else {
        "x-quote-card is-nested"
    };
    if !url.is_empty() {
        let js_url = escape_html(&url.replace('\\', "\\\\").replace('\'', "\\'"));
        format!(
            r#"<div class="{base_cls} is-clickable" onclick="if(!event.target.closest('a,button,video,img,input,.x-quote-media,.m3-media-tile,.qz-media-tile'))window.open('{js_url}','_blank','noopener,noreferrer')">{header_html}{text_html}{media_html}{nested_html}</div>"#
        )
    } else {
        format!(
            r#"<div class="{base_cls}">{header_html}{text_html}{media_html}{nested_html}</div>"#
        )
    }
}

pub(super) fn render_quoted_tweet_html(quoted_json: &str, source: &str) -> String {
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

pub(super) fn render_moment_card(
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
            format!(
                "{} 等{}人赞了",
                head,
                m.likes.max(m.liked_users.len() as i64)
            )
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
              <span class="qz-views-text" id="qz-heat-{id}" data-comments="{comment_cnt}" data-likes="{likes}" data-views="{views}">{heat_svg}热度 {heat}°C</span>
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
        heat_svg = heat_flame_svg(),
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

pub(super) fn render_activity_card(
    item: &content_db::ActivityFeedItem,
    can_comment: bool,
    is_owner: bool,
    current_username: Option<&str>,
    current_user_id: Option<&str>,
    liked: bool,
) -> String {
    let comments_html = render_comments_section(
        "activity",
        item.id,
        &item.comments,
        can_comment,
        current_username,
        current_user_id,
        is_owner,
    );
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

/// 渲染多行随机横向滚动留言墙
pub(super) fn render_marquee_wall(entries: &[db::GuestbookEntry], owner_name: &str) -> String {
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
