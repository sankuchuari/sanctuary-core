//! 全站 HTML 外壳与公共交互容器：Material 3 顶栏、导航栏、SEO 元数据、博主快捷按钮与全局弹窗。

#[allow(unused_imports)]
use super::{cards::*, common::*, markdown::*, shell_css_asset, shell_js_asset};
#[allow(unused_imports)]
use crate::{AppState, config::load_zone_setting, content_db, db, live::LiveSession};
#[allow(unused_imports)]
use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, header},
    response::{Html, IntoResponse, Redirect, Response},
};

pub(super) struct ArticleSeoMeta<'a> {
    pub(super) canonical_path: &'a str,
    pub(super) description: &'a str,
    pub(super) headline: &'a str,
    pub(super) published_iso: &'a str,
    pub(super) modified_iso: &'a str,
}

/// 页面语义布局契约（映射至 `<body data-sc-layout="...">`）。
///
/// 核心标准布局：`default` / `wide` / `blank`；同时保留细粒度布局 `article` / `editor`
/// 供主题包精确控制侧栏、阅读宽度与编辑区沉浸模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub(super) enum PageLayout {
    Default,
    Wide,
    Blank,
    Article,
    Editor,
}

impl PageLayout {
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Wide => "wide",
            Self::Blank => "blank",
            Self::Article => "article",
            Self::Editor => "editor",
        }
    }
}

/// 页面壳层语义上下文（映射至 `<body data-sc-route="..." data-sc-layout="...">`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PageShellContext<'a> {
    pub(super) route: &'a str,
    pub(super) layout: PageLayout,
}

impl<'a> PageShellContext<'a> {
    pub(super) const DEFAULT: Self = Self {
        route: "default",
        layout: PageLayout::Default,
    };

    pub(super) const fn new(route: &'a str, layout: PageLayout) -> Self {
        Self { route, layout }
    }
}

/// 生成 `<head>` 主题/动效/无障碍初始化脚本。
///
/// 动效优先级：主题强制总开关（`motion.enabled = false`） > 用户手动设置（`sanctuary_motion`） > 操作系统偏好（受 `respect_reduced_motion` 控制）。
fn build_theme_policy_init_script(
    motion: &crate::style_pack::StyleMotionConfig,
    a11y: &crate::style_pack::StyleAccessibilityConfig,
) -> String {
    let motion_enabled = motion.enabled;
    let respect_reduced_motion = a11y.respect_reduced_motion;
    let high_contrast = a11y.high_contrast;
    format!(
        r#"  (() => {{
    const policy = {{
      motionEnabled: {motion_enabled},
      respectReducedMotion: {respect_reduced_motion},
      highContrast: {high_contrast}
    }};
    window.__SANCTUARY_THEME_POLICY__ = policy;
    const savedTheme = localStorage.getItem('sanctuary_theme');
    const savedHue = localStorage.getItem('sanctuary_hue');
    const savedMotion = localStorage.getItem('sanctuary_motion');
    const savedContrast = localStorage.getItem('sanctuary_contrast');
    const prefersDark = window.matchMedia && window.matchMedia('(prefers-color-scheme: dark)').matches;
    const prefersReducedMotion = window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    const prefersMoreContrast = window.matchMedia && window.matchMedia('(prefers-contrast: more)').matches;
    if (savedTheme === 'dark' || (!savedTheme && prefersDark)) {{
      document.documentElement.setAttribute('data-theme', 'dark');
    }}
    if (savedHue) {{
      document.documentElement.style.setProperty('--brand-hue', savedHue);
    }}
    const isReducedMotion = !policy.motionEnabled
      ? true
      : savedMotion === 'reduced'
        ? true
        : savedMotion === 'normal'
          ? false
          : (policy.respectReducedMotion && prefersReducedMotion);
    if (isReducedMotion) {{
      document.documentElement.setAttribute('data-motion', 'reduced');
    }}
    const isHighContrast = savedContrast === 'high'
      ? true
      : savedContrast === 'normal'
        ? false
        : (policy.highContrast || prefersMoreContrast);
    if (isHighContrast) {{
      document.documentElement.setAttribute('data-contrast', 'high');
    }}
    if (!isReducedMotion) {{
      window.__SPLASH_T0__ = performance.now();
      document.documentElement.classList.add('sanctuary-splash-active');
    }}
  }})();"#
    )
}

#[allow(dead_code)]
pub(super) fn m3_shell(
    page_title: &str,
    blog_title: &str,
    right_action_html: &str,
    body_html: &str,
) -> String {
    m3_shell_with_context(
        page_title,
        blog_title,
        right_action_html,
        body_html,
        PageShellContext::DEFAULT,
        None,
    )
}

#[allow(dead_code)]
pub(super) fn m3_shell_with_seo(
    page_title: &str,
    blog_title: &str,
    right_action_html: &str,
    body_html: &str,
    article_seo: Option<ArticleSeoMeta<'_>>,
) -> String {
    m3_shell_with_context(
        page_title,
        blog_title,
        right_action_html,
        body_html,
        PageShellContext::DEFAULT,
        article_seo,
    )
}

pub(super) fn m3_shell_with_context(
    page_title: &str,
    blog_title: &str,
    right_action_html: &str,
    body_html: &str,
    ctx: PageShellContext<'_>,
    article_seo: Option<ArticleSeoMeta<'_>>,
) -> String {
    let zone = crate::config::load_zone_setting_sync();
    let seo_title_raw = if page_title.trim().is_empty() || page_title.trim() == "Sanctuary" {
        if !zone.blog_name.trim().is_empty() && !zone.nickname.trim().is_empty() {
            format!("{} - {}", zone.blog_name.trim(), zone.nickname.trim())
        } else if !blog_title.trim().is_empty() {
            blog_title.trim().to_string()
        } else {
            "Sanctuary".to_string()
        }
    } else {
        page_title.trim().to_string()
    };
    let owner_label = if !zone.nickname.trim().is_empty() {
        zone.nickname.trim()
    } else if !blog_title.trim().is_empty() {
        blog_title.trim()
    } else {
        "Sanctuary"
    };
    let pt_trim = page_title.trim();
    let (default_canonical_path, page_desc_fallback) = if pt_trim.contains("说说") {
        (
            "/moments",
            format!(
                "{} 的日常说说与动态碎片，同步自 QQ空间与 X，记录生活瞬间。",
                owner_label
            ),
        )
    } else if pt_trim.contains("日志") {
        (
            "/logs",
            format!(
                "{} 的技术笔记、随笔与长文日志，涵盖开发实践与日常思考。",
                owner_label
            ),
        )
    } else if pt_trim.contains("相册") {
        (
            "/albums",
            format!(
                "{} 的个人相册与影像记录，收集生活中的照片与视频回忆。",
                owner_label
            ),
        )
    } else if pt_trim.contains("留言") {
        (
            "/guestbook",
            format!(
                "{} 的留言板，欢迎来访打卡、交流想法或留下脚印。",
                owner_label
            ),
        )
    } else if pt_trim.contains("匿问") || pt_trim.contains("问答") || pt_trim.contains("提问")
    {
        (
            "/ama",
            format!("向 {} 匿名提问或交流技术、生活与有趣的想法。", owner_label),
        )
    } else {
        (
            "/",
            format!(
                "{} 的个人空间：记录日常动态说说、技术随笔与长文日志、摄影相册与匿问我答。",
                blog_title.trim()
            ),
        )
    };
    let canonical_path = article_seo
        .as_ref()
        .map(|s| s.canonical_path)
        .unwrap_or(default_canonical_path);
    let seo_desc_raw = if let Some(ref seo) = article_seo {
        if !seo.description.trim().is_empty() {
            seo.description.trim().to_string()
        } else {
            page_desc_fallback
        }
    } else if canonical_path == "/" && !zone.bio.trim().is_empty() {
        let bio_trim = zone.bio.trim();
        if bio_trim.chars().count() < 35 {
            format!("{} {}", bio_trim, page_desc_fallback)
        } else {
            bio_trim.chars().take(150).collect::<String>()
        }
    } else {
        page_desc_fallback
    };
    let (shell_css_hash, _) = shell_css_asset();
    let (shell_js_hash, _) = shell_js_asset();
    let (runtime_js_hash, _) = crate::web::runtime::runtime_js_asset();
    let site_origin = crate::config::site_origin();
    let full_url = if site_origin.is_empty() {
        canonical_path.to_string()
    } else {
        format!("{}{}", site_origin, canonical_path)
    };
    let seo_img_raw = format!("{}/owner_source/avatar.jpg", site_origin);
    let og_type = if article_seo.is_some() {
        "article"
    } else {
        "website"
    };
    let schema_ctx = ["https", "://schema.org"].join("");
    let schema_json = if let Some(ref seo) = article_seo {
        serde_json::json!({
            "@context": schema_ctx,
            "@type": "BlogPosting",
            "headline": seo.headline,
            "description": seo_desc_raw,
            "url": full_url,
            "mainEntityOfPage": full_url,
            "datePublished": seo.published_iso,
            "dateModified": seo.modified_iso,
            "author": {
                "@type": "Person",
                "name": owner_label,
                "url": site_origin,
                "image": &seo_img_raw
            }
        })
    } else {
        serde_json::json!({
            "@context": schema_ctx,
            "@type": "WebSite",
            "name": blog_title.trim(),
            "url": full_url,
            "description": seo_desc_raw,
            "author": {
                "@type": "Person",
                "name": owner_label,
                "url": site_origin,
                "image": &seo_img_raw
            }
        })
    }
    .to_string()
    .replace("</", r"<\/");
    let theme_policy_init_script = build_theme_policy_init_script(
        crate::style_pack::active_motion_config(),
        crate::style_pack::active_accessibility_config(),
    );
    let route_raw = ctx.route.trim();
    let route_val = if route_raw.is_empty() {
        "default"
    } else {
        route_raw
    };
    let vm = crate::web::template_engine::LayoutViewModel {
        shell_css_hash: shell_css_hash.to_string(),
        shell_js_hash: shell_js_hash.to_string(),
        runtime_js_hash: runtime_js_hash.to_string(),
        seo_url: full_url,
        seo_title: seo_title_raw,
        seo_desc: seo_desc_raw,
        seo_site: blog_title.trim().to_string(),
        seo_img: seo_img_raw,
        og_type: og_type.to_string(),
        schema_json,
        theme_policy_init_script,
        route: route_val.to_string(),
        layout: ctx.layout.as_str().to_string(),
        blog_title: blog_title.to_string(),
        right_action_html: right_action_html.to_string(),
        body_html: body_html.to_string(),
    };
    crate::web::template_engine::TemplateEngine::from_active_runtime()
        .render_with_fallback(crate::web::template_engine::TEMPLATE_LAYOUT, &vm)
}

/// 生成右上角访客登录/资料胶囊按钮
pub(super) async fn user_action_btn(state: &AppState, headers: &HeaderMap) -> String {
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    match db::get_user_by_cookie(&state.pool, cookie).await {
        Some(user) => {
            let initial = user.username.chars().next().unwrap_or('U');
            let avatar_html = if user.avatar_url.is_empty() {
                format!(r#"<span class="avatar-sm">{}</span>"#, initial)
            } else {
                format!(r#"<img class="avatar-sm" src="{}" alt="用户头像" width="32" height="32" decoding="async">"#, user.avatar_url)
            };
            format!(
                r#"<script>window.__USER_MUTED_UNTIL__={};</script><a href="/login" class="m3-btn m3-btn-tonal">{}{}</a>"#,
                user.muted_until, avatar_html, user.username
            )
        }
        None => r#"<script>window.__USER_MUTED_UNTIL__=0;</script><a href="/login" class="m3-btn">登录 / 注册</a>"#.to_string(),
    }
}

/// 仅当登录账号为博主时渲染右下角圆形 ➕ 悬浮按钮及其左上方弹出选择菜单
pub(super) async fn owner_fab_html(
    state: &AppState,
    headers: &HeaderMap,
    extra_bottom_px: u32,
) -> String {
    if !is_owner_logged_in(state, headers).await {
        return String::new();
    }

    let bottom_px = 28 + extra_bottom_px;
    let menu_bottom_px = bottom_px + 4;

    format!(
        r####"
        <button type="button" id="ownerFabBtn" class="sc-owner-fab" title="新建内容" style="bottom:{bottom_px}px;">
          +
        </button>

        <div id="ownerFabMenu" class="sc-owner-fab-menu" style="display:none;bottom:{menu_bottom_px}px;">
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
pub(super) fn nav_grid_html(active_tab: &str) -> String {
    let cls = |name: &str| {
        if active_tab == name {
            "nav-tile active"
        } else {
            "nav-tile"
        }
    };
    format!(
        r#"
        <nav class="nav-grid" data-sc-nav="tabs" aria-label="空间分区">
          <a href="/moments" class="{c_moments}" data-sc-nav-item="moments">
            <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/></svg>
            <span>说说</span>
          </a>
          <a href="/logs" class="{c_logs}" data-sc-nav-item="logs">
            <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 19.5v-15A2.5 2.5 0 0 1 6.5 2H20v20H6.5a2.5 2.5 0 0 1 0-5H20"/></svg>
            <span>日志</span>
          </a>
          <a href="/albums" class="{c_albums}" data-sc-nav-item="albums">
            <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2" ry="2"/><circle cx="9" cy="9" r="2"/><path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/></svg>
            <span>相册</span>
          </a>
          <a href="/ama" class="{c_ama}" data-sc-nav-item="ama">
            <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><path d="M9.09 9a3 3 0 0 1 5.83 1c0 2-3 3-3 3"/><line x1="12" x2="12.01" y1="17" y2="17"/></svg>
            <span>匿问我答</span>
          </a>
        </nav>
        "#,
        c_moments = cls("moments"),
        c_logs = cls("logs"),
        c_albums = cls("albums"),
        c_ama = cls("ama"),
    )
}

pub(super) fn global_confirm_modal_html() -> String {
    r#"
    <div id="sanctuaryConfirmModal" class="sc-dialog-backdrop is-confirm" data-sc-dialog="confirm" role="dialog" aria-modal="true" onclick="if(event.target===this)closeSanctuaryDeleteModal()" style="display:none;">
      <div class="m3-card sc-dialog-panel" data-sc-dialog-panel>
        <div id="scModalTitle" class="sc-dialog-title">确认删除？</div>
        <p id="scModalDesc" class="sc-dialog-desc"></p>
        <label id="scModalChkRow" class="sc-dialog-chk-row" style="display:none;">
          <input type="checkbox" id="scModalChk">
          <span id="scModalChkLabel">同步删除相册中的对应照片</span>
        </label>
        <div class="sc-dialog-actions">
          <button type="button" onclick="closeSanctuaryDeleteModal()" class="m3-btn m3-btn-tonal sc-btn-md">取消</button>
          <button type="button" id="scModalConfirmBtn" class="m3-btn sc-btn-danger">确认删除</button>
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

pub(super) fn owner_delete_modal_html() -> &'static str {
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

    <div id="delActivityModal" class="sc-dialog-backdrop" data-sc-dialog="delete-activity" role="dialog" aria-modal="true" onclick="if(event.target===this)closeDeleteActivityModal()" style="display:none;">
      <div class="m3-card sc-dialog-panel is-compact" data-sc-dialog-panel>
        <div class="sc-dialog-title">删除这条动态？</div>
        <p class="sc-dialog-desc">
          删除后无法恢复，相关评论也会一并移除。
        </p>

        <label id="delSyncMediaRow" class="sc-dialog-chk-row" style="display:none;">
          <input type="checkbox" id="delSyncMediaChk" class="m3-circle-chk">
          <span>同步删除相册中的对应照片</span>
        </label>

        <div class="sc-dialog-actions">
          <button type="button" onclick="closeDeleteActivityModal()" class="sc-btn-text">
            取消
          </button>
          <button type="button" id="confirmDelActivityBtn" class="sc-btn-danger-pill">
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
              closeDeleteActivityModal();
              window.location.href = '/';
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

pub(super) fn forbidden_edit_page(blog_title: &str) -> Html<String> {
    Html(m3_shell_with_context(
        &format!("无权限 - {}", blog_title),
        blog_title,
        "",
        r####"
        <section class="m3-card empty-meteor">
          仅博主账号可访问编辑页面～
          <div style="margin-top:16px;"><a href="/login" class="m3-btn">前往登录</a></div>
        </section>
        "####,
        PageShellContext::new("forbidden", PageLayout::Default),
        None,
    ))
}

pub(super) fn shared_image_picker_script() -> &'static str {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_embeds_core_dom_contract_hooks() {
        let html = m3_shell("测试页", "Sanctuary", "", "<p>hello</p>");
        for hook in [
            "<body data-sc-route=\"default\" data-sc-layout=\"default\">",
            "data-sc-container",
            "data-sc-nav=\"topbar\"",
            "data-sc-region=\"header\"",
            "data-sc-region=\"main\"",
            "/static/runtime/",
            "data-sc-player=\"music\"",
            "data-sc-player-controls",
            "data-sc-player-play",
            "data-sc-player-progress",
            "data-sc-popover=\"theme\"",
            "id=\"sanctuaryToastHost\"",
            "data-sc-toast-host",
            "data-motion",
            "data-contrast",
        ] {
            assert!(html.contains(hook), "m3_shell 缺少 DOM 契约钩子: {hook}");
        }
    }

    #[test]
    fn shell_emits_semantic_route_and_layout_contract() {
        for (route, layout, expected_layout) in [
            ("home", PageLayout::Default, "default"),
            ("live", PageLayout::Wide, "wide"),
            ("custom-blank", PageLayout::Blank, "blank"),
            ("log-detail", PageLayout::Article, "article"),
            ("edit-diaries", PageLayout::Editor, "editor"),
        ] {
            let html = m3_shell_with_context(
                "测试页",
                "Sanctuary",
                "",
                "<p>ok</p>",
                PageShellContext::new(route, layout),
                None,
            );
            let expected =
                format!("<body data-sc-route=\"{route}\" data-sc-layout=\"{expected_layout}\">");
            assert!(
                html.contains(&expected),
                "m3_shell_with_context 未输出预期语义布局属性: {expected}"
            );
        }

        // 空白 route 回退至 default，特殊字符需做 HTML 转义
        let blank_route_html = m3_shell_with_context(
            "测试页",
            "Sanctuary",
            "",
            "",
            PageShellContext::new("   ", PageLayout::Blank),
            None,
        );
        assert!(
            blank_route_html.contains("<body data-sc-route=\"default\" data-sc-layout=\"blank\">")
        );

        let escaped_route_html = m3_shell_with_context(
            "测试页",
            "Sanctuary",
            "",
            "",
            PageShellContext::new("a\"b<c>", PageLayout::Default),
            None,
        );
        assert!(escaped_route_html.contains("data-sc-route=\"a&quot;b&lt;c&gt;\""));

        let forbidden = forbidden_edit_page("Sanctuary").0;
        assert!(
            forbidden.contains("<body data-sc-route=\"forbidden\" data-sc-layout=\"default\">")
        );

        // core.js PJAX 导航需同步 document.body 上的语义属性
        let core_js = include_str!("../../../styles/Material-Design-3.style/scripts/core.js");
        assert!(core_js.contains("'data-sc-route'"));
        assert!(core_js.contains("'data-sc-layout'"));
    }

    #[test]
    fn nav_and_modals_embed_dom_contract_hooks() {
        let nav = nav_grid_html("logs");
        for hook in [
            "data-sc-nav=\"tabs\"",
            "data-sc-nav-item=\"moments\"",
            "data-sc-nav-item=\"logs\"",
            "data-sc-nav-item=\"albums\"",
            "data-sc-nav-item=\"ama\"",
        ] {
            assert!(
                nav.contains(hook),
                "nav_grid_html 缺少 DOM 契约钩子: {hook}"
            );
        }

        let confirm = global_confirm_modal_html();
        assert!(confirm.contains("data-sc-dialog=\"confirm\""));
        assert!(confirm.contains("data-sc-dialog-panel"));

        let del = owner_delete_modal_html();
        assert!(del.contains("data-sc-dialog=\"delete-activity\""));
        assert!(del.contains("data-sc-dialog-panel"));
    }

    #[test]
    fn toc_and_core_runtime_embed_dom_contract_hooks() {
        let toc = build_log_toc_aside("# 标题\n## 小节\n正文");
        assert!(toc.contains("data-sc-sidebar=\"expanded\""));
        assert!(toc.contains("data-sc-sidebar-kind=\"toc\""));
        assert!(toc.contains("data-sc-reader-toc"));

        let core_js = include_str!("../../../styles/Material-Design-3.style/scripts/core.js");
        for hook in [
            "showSanctuaryToast",
            "data-sc-dialog",
            "data-sc-dialog-panel",
            "data-sc-player",
            "data-sc-player-controls",
            "data-sc-player-play",
            "data-sc-player-progress",
            "prefers-contrast: more",
            "prefers-reduced-motion: reduce",
            "__isSanctuaryMotionReduced",
            "__SANCTUARY_THEME_POLICY__",
        ] {
            assert!(core_js.contains(hook), "core.js 缺少 DOM 契约钩子: {hook}");
        }
    }

    #[test]
    fn respects_reduced_motion_config() {
        let motion = crate::style_pack::StyleMotionConfig::default();
        let a11y_off = crate::style_pack::StyleAccessibilityConfig {
            respect_reduced_motion: false,
            ..Default::default()
        };
        let script_off = build_theme_policy_init_script(&motion, &a11y_off);
        assert!(script_off.contains("respectReducedMotion: false"));
        assert!(script_off.contains("policy.respectReducedMotion && prefersReducedMotion"));

        let a11y_on = crate::style_pack::StyleAccessibilityConfig {
            respect_reduced_motion: true,
            ..Default::default()
        };
        let script_on = build_theme_policy_init_script(&motion, &a11y_on);
        assert!(script_on.contains("respectReducedMotion: true"));

        let core_js = include_str!("../../../styles/Material-Design-3.style/scripts/core.js");
        assert!(core_js.contains("policy.respectReducedMotion === false"));
    }

    #[test]
    fn motion_disabled_blocks_js_animation() {
        let motion = crate::style_pack::StyleMotionConfig {
            enabled: false,
            ..Default::default()
        };
        let a11y = crate::style_pack::StyleAccessibilityConfig::default();
        let script = build_theme_policy_init_script(&motion, &a11y);
        assert!(script.contains("motionEnabled: false"));
        assert!(script.contains("!policy.motionEnabled"));

        let core_js = include_str!("../../../styles/Material-Design-3.style/scripts/core.js");
        assert!(core_js.contains("window.__isSanctuaryMotionReduced"));
        assert!(core_js.contains(
            "(window.__isSanctuaryMotionReduced && window.__isSanctuaryMotionReduced())"
        ));
        assert!(core_js.contains("if (!document.startViewTransition || reduced)"));
    }

    #[test]
    fn motion_disabled_stops_canvas_raf() {
        let bg_js = include_str!("../../../styles/Material-Design-3.style/scripts/background.js");
        assert!(bg_js.contains("window.__isSanctuaryMotionReduced"));
        assert!(bg_js.contains("cancelAnimationFrame(bgRafId)"));
        assert!(bg_js.contains("if (useStaticBg) {"));
        assert!(bg_js.contains("renderFrame(0);"));
        assert!(bg_js.contains("attributeFilter: ['data-theme', 'style', 'data-motion']"));
    }

    #[test]
    fn motion_disabled_stops_cursor_raf() {
        let cursor_js = include_str!("../../../styles/Material-Design-3.style/scripts/cursor.js");
        assert!(cursor_js.contains("window.__isSanctuaryMotionReduced"));
        assert!(cursor_js.contains("cancelAnimationFrame(cursorRafId)"));
        assert!(
            cursor_js.contains("document.documentElement.classList.remove('has-custom-cursor')")
        );
        assert!(cursor_js.contains("attributeFilter: ['data-motion']"));
    }

    #[test]
    fn motion_policy_overrides_saved_normal() {
        let motion = crate::style_pack::StyleMotionConfig {
            enabled: false,
            ..Default::default()
        };
        let a11y = crate::style_pack::StyleAccessibilityConfig::default();
        let script = build_theme_policy_init_script(&motion, &a11y);
        let kill_pos = script
            .find("!policy.motionEnabled")
            .expect("head script must check !policy.motionEnabled");
        let saved_normal_pos = script
            .find("savedMotion === 'normal'")
            .expect("head script must check savedMotion === 'normal'");
        assert!(
            kill_pos < saved_normal_pos,
            "theme motion.enabled=false kill-switch must take precedence over savedMotion === 'normal'"
        );

        let core_js = include_str!("../../../styles/Material-Design-3.style/scripts/core.js");
        let core_kill_pos = core_js
            .find("if (policy.motionEnabled === false) return true;")
            .expect("core.js must check policy.motionEnabled === false");
        let core_saved_pos = core_js
            .find("if (savedMotion === 'normal') return false;")
            .expect("core.js must check savedMotion === 'normal'");
        assert!(
            core_kill_pos < core_saved_pos,
            "core.js must evaluate policy.motionEnabled === false before savedMotion === 'normal'"
        );
    }

    #[test]
    fn theme_switch_preserves_motion_policy() {
        let core_js = include_str!("../../../styles/Material-Design-3.style/scripts/core.js");
        assert!(core_js.contains("window.__syncSanctuaryMotionPolicy = () =>"));
        assert!(
            core_js
                .matches("window.__syncSanctuaryMotionPolicy()")
                .count()
                >= 3,
            "initShellDynamicParts, theme toggle, and system preference listeners must all sync motion policy"
        );
    }
}
