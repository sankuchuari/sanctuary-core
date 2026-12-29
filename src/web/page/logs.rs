//! 日志列表页（`/logs`）与日志详情页（`/log/:id`）。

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
    let mut diary_summaries = Vec::with_capacity(diaries.len());

    for (idx, d) in diaries.iter().enumerate() {
        let meta = parse_diary_front_matter(&d.markdown, d.id);
        let short_ym = format_cn_short_ym(d.created_at);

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

        diary_summaries.push(crate::web::template_engine::DiarySummaryViewModel {
            id: d.id,
            title: meta.title,
            summary: meta.summary,
            tags: meta.tags,
            short_ym,
            created_at: d.created_at,
            updated_at: d.updated_at,
        });

        cards_html.push_str(&render_diary_preview_card(d, owner_name, true, is_owner));
    }

    if diaries.is_empty() {
        cards_html =
            r#"<section class="m3-card empty-meteor">主人还没有写下长文日志～📖</section>"#
                .to_string();
    }

    let diaries_vm = crate::web::template_engine::DiariesViewModel {
        owner_name: owner_name.to_string(),
        blog_title: blog_title.to_string(),
        has_diaries: !diaries.is_empty(),
        total_diaries: diaries.len(),
        is_owner,
        diaries: diary_summaries,
        nav_html: nav_grid_html("logs"),
        timeline_items_html,
        cards_html,
        fab_html: fab,
    };

    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    let current_user = db::get_user_by_cookie(&state.read_pool, cookie).await;
    let caller = if is_owner {
        crate::storage::data_registry::CallerContext::Owner {
            user_id: current_user.as_ref().map(|u| u.id.clone()),
        }
    } else if let Some(ref u) = current_user {
        crate::storage::data_registry::CallerContext::Authenticated {
            user_id: u.id.clone(),
        }
    } else {
        crate::storage::data_registry::CallerContext::Guest
    };

    let body = crate::web::template_engine::TemplateEngine::from_app_state(&state, caller)
        .render_with_fallback(crate::web::template_engine::TEMPLATE_DIARIES, &diaries_vm);

    Html(m3_shell_with_context(
        &format!("日志 - {}", blog_title),
        blog_title,
        &action_btn,
        &body,
        PageShellContext::new("logs", PageLayout::Default),
        None,
    ))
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
            Html(m3_shell_with_context(
                &format!("未找到日志 - {}", blog_title),
                blog_title,
                &action_btn,
                &not_found,
                PageShellContext::new("log-not-found", PageLayout::Default),
                None,
            )),
        );
    };

    let meta = parse_diary_front_matter(&diary.markdown, diary.id);
    let _created_str = format_cn_full_date(diary.created_at);
    let _updated_str = if diary.updated_at > diary.created_at + 60 {
        format!(
            r#"<span class="sc-inline-row-xs">{}更新于 {}</span>"#,
            refresh_svg(),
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

    let meta_row_html = render_diary_meta_items(
        Some(owner_name),
        diary.created_at,
        diary.updated_at,
        &meta.body,
        &diary.source,
    );

    let edit_btn_html = if is_owner {
        format!(
            r#"<a href="/edit/diaries?id={}" class="back-link" style="display:inline-flex;align-items:center;gap:5px;">{}编辑文章</a>"#,
            diary.id,
            edit_pencil_svg()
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
    let comments =
        content_db::list_comments_with_activity(&state.content_pool, "diary", diary.id).await;
    let diary_like_btn = render_like_pill_btn("diary", diary.id, diary.likes, liked);
    let comments_section_html = render_comments_section(
        "diary",
        diary.id,
        &comments,
        can_comment,
        current_username,
        current_user_id,
        is_owner,
    );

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
          .tl-nav-item.toc-lv-4 {{
            padding-left: 42px;
          }}
          .tl-nav-item.toc-lv-4 .tl-nav-title-track {{
            font-size: 11.5px;
            font-weight: 400;
            color: var(--md-sys-color-outline);
            opacity: 0.78;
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
          <div class="sc-row">
            {edit_btn_html}
          </div>
        </div>

        <div class="log-detail-layout" data-sc-reader-layout>
          {toc_aside_html}

          <article class="m3-card" data-sc-reader="article" style="padding:28px 32px;">
            <header style="margin-bottom:20px;padding-bottom:16px;border-bottom:1px solid var(--md-sys-color-outline-variant);">
              <h1 style="font-size:26px;font-weight:800;line-height:1.35;margin-bottom:12px;">{title}</h1>
              <div style="display:flex;align-items:center;justify-content:space-between;flex-wrap:wrap;gap:10px;font-size:13px;color:var(--md-sys-color-on-surface-variant);">
                {meta_row_html}
                <div class="log-tags-wrap">{tags_html}</div>
              </div>
            </header>

            <div id="logArticleBody" class="md-rich-body" data-sc-reader-body>{rendered_body_html}</div>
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

          // 给正文渲染出的 h1/h2/h3/h4 绑定与目录对应的 id
          const headings = Array.from(articleEl.querySelectorAll('h1, h2, h3, h4'));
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
        Html(m3_shell_with_context(
            &format!("{} - {}", meta.title, blog_title),
            blog_title,
            &action_btn,
            &body,
            PageShellContext::new("log-detail", PageLayout::Article),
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
