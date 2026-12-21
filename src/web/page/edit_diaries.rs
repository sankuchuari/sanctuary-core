//! 博主日志 Markdown 创作与编辑页（`/edit/diaries`）。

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

pub async fn edit_diaries_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Html<String> {
    let zone = load_zone_setting().await;
    let blog_title = zone.display_blog_name();
    if !is_owner_logged_in(&state, &headers).await {
        return forbidden_edit_page(blog_title);
    }
    let action_btn = user_action_btn(&state, &headers).await;

    let edit_id: Option<i64> = q.get("id").and_then(|s| s.parse().ok());
    let existing_record = match edit_id {
        Some(id) => content_db::get_diary_by_id(&state.content_pool, id).await,
        None => None,
    };

    let existing_tuple = existing_record
        .as_ref()
        .map(|d| (d.id, "", d.markdown.as_str(), &[][..]));

    Html(render_edit_diaries_page(blog_title, &action_btn, existing_tuple))
}

/// 9. 全屏写日志页面（M3 矢量图标栏 + 行号槽 + 可拖拽双栏 + 当前行高亮 + 同步滚动）`/edit/diaries`
pub fn render_edit_diaries_page(
    blog_title: &str,
    action_btn: &str,
    existing: Option<(i64, &str, &str, &[String])>,
) -> String {
    let (page_heading, api_url, api_method, init_md, init_imgs_json) =
        if let Some((id, title, markdown, images)) = existing {
            let mut full_md = markdown.to_string();
            if !full_md.trim_start().starts_with("---") && !title.trim().is_empty() {
                full_md = format!("---\ntitle: {}\n---\n\n{}", title.trim(), full_md);
            }
            let imgs_json = serde_json::to_string(images).unwrap_or_else(|_| "[]".to_string());
            (
                "修改日志",
                format!("/api/owner/diary/{}", id),
                "PUT",
                escape_html(&full_md),
                imgs_json,
            )
        } else {
            let default_tpl = "---\ntitle: 示例文档\ntags: [markdown, 工具, 效率]\n---\n\n# 欢迎使用 Sanctuary 日志编辑器\n\n支持 **YAML Front Matter**、多语言代码块高亮、实时大纲导航以及自动语法规范检查。";
            (
                "新建日志",
                "/api/owner/diary".to_string(),
                "POST",
                escape_html(default_tpl),
                "[]".to_string(),
            )
        };

    let helper_js = r####"
        <script>
        function createCircleImageStore(btnId, inputId, previewId, onAdded) {
          const btn = document.getElementById(btnId);
          const input = document.getElementById(inputId);
          const preview = document.getElementById(previewId);
          const items = [];

          function renderThumbs() {
            if (!preview) return;
            preview.innerHTML = items.map((it, idx) => `
              <span style="display:inline-flex;align-items:center;gap:4px;padding:2px 6px;border-radius:6px;background:var(--md-sys-color-surface);border:1px solid var(--md-sys-color-outline-variant);font-size:11px;">
                <span>${escHtml(it.name || ('图' + (idx + 1)))}</span>
                <button type="button" data-rm="${idx}" style="border:none;background:transparent;color:var(--md-sys-color-error);cursor:pointer;padding:0 2px;font-weight:700;">×</button>
              </span>
            `).join('');
            preview.querySelectorAll('button[data-rm]').forEach((b) => {
              b.onclick = () => {
                items.splice(Number(b.dataset.rm), 1);
                renderThumbs();
              };
            });
          }

          if (btn && input) {
            btn.onclick = () => input.click();
            input.onchange = async () => {
              const files = Array.from(input.files || []);
              for (const file of files) {
                const isVideo = file.type.startsWith('video/');
                const base64 = await new Promise((resolve, reject) => {
                  const reader = new FileReader();
                  reader.onload = () => resolve(reader.result);
                  reader.onerror = reject;
                  reader.readAsDataURL(file);
                });
                const info = {
                  index: items.length + 1,
                  name: file.name,
                  base64,
                  isVideo
                };
                items.push(info);
                if (onAdded) onAdded(info);
              }
              input.value = '';
              renderThumbs();
            };
          }

          return {
            loadExisting(arr) {
              if (!Array.isArray(arr)) return;
              arr.forEach((b64, i) => {
                items.push({ index: i + 1, name: `${i + 1}.jpg`, base64: b64, isVideo: false });
              });
              renderThumbs();
            },
            getBase64List() {
              return items.map((it) => it.base64);
            }
          };
        }
        </script>
    "####;
    let body = format!(
        r####"
        <style>
          .container {{
            width: min(96vw, 1640px);
            padding: 14px 16px 24px;
          }}
          .editor-workbench {{
            display: grid;
            grid-template-columns: 224px minmax(0, 1fr);
            gap: 14px;
            height: calc(100vh - 138px);
            min-height: 540px;
          }}
          @media (max-width: 960px) {{
            .editor-workbench {{
              grid-template-columns: 1fr;
              height: auto;
            }}
            .outline-sidebar {{
              max-height: 180px;
            }}
          }}
          .outline-sidebar {{
            background: var(--md-sys-color-surface);
            border: 1px solid var(--md-sys-color-outline-variant);
            border-radius: 18px;
            display: flex;
            flex-direction: column;
            overflow: hidden;
          }}
          .outline-header {{
            padding: 12px 16px;
            font-size: 13px;
            font-weight: 700;
            color: var(--md-sys-color-on-surface-variant);
            border-bottom: 1px solid var(--md-sys-color-outline-variant);
            display: flex;
            align-items: center;
            justify-content: space-between;
          }}
          .outline-list {{
            flex: 1;
            overflow-y: auto;
            padding: 8px;
            display: flex;
            flex-direction: column;
            gap: 2px;
          }}
          .toc-item {{
            display: flex;
            align-items: center;
            gap: 6px;
            padding: 6px 8px;
            border-radius: 8px;
            font-size: 12.5px;
            color: var(--md-sys-color-on-surface-variant);
            cursor: pointer;
            text-align: left;
          }}
          .toc-item:hover {{
            background: var(--md-sys-color-secondary-container);
            color: var(--md-sys-color-on-secondary-container);
          }}
          .toc-lvl-badge {{
            font-size: 10px;
            font-weight: 700;
            padding: 1px 4px;
            border-radius: 4px;
            background: var(--md-sys-color-surface-container);
            color: var(--md-sys-color-outline);
            flex-shrink: 0;
          }}
          .toc-text {{
            overflow: hidden;
            text-overflow: ellipsis;
            white-space: nowrap;
          }}

          .editor-main-pane {{
            background: var(--md-sys-color-surface);
            border: 1px solid var(--md-sys-color-outline-variant);
            border-radius: 18px;
            display: flex;
            flex-direction: column;
            overflow: hidden;
          }}
          .md-toolbar {{
            display: flex;
            align-items: center;
            justify-content: space-between;
            flex-wrap: wrap;
            gap: 8px;
            padding: 8px 14px;
            background: var(--md-sys-color-surface-container);
            border-bottom: 1px solid var(--md-sys-color-outline-variant);
          }}
          .tb-group {{
            display: flex;
            align-items: center;
            flex-wrap: wrap;
            gap: 3px;
          }}
          .tb-btn {{
            height: 32px;
            min-width: 32px;
            padding: 0 8px;
            border: none;
            border-radius: 8px;
            background: transparent;
            color: var(--md-sys-color-on-surface-variant);
            font-size: 12.5px;
            font-weight: 600;
            cursor: pointer;
            display: inline-flex;
            align-items: center;
            justify-content: center;
            gap: 5px;
            transition: background 0.15s, color 0.15s;
          }}
          .tb-btn:hover {{
            background: var(--md-sys-color-secondary-container);
            color: var(--md-sys-color-on-secondary-container);
          }}
          .tb-btn svg {{
            width: 17px;
            height: 17px;
            stroke-width: 2;
            flex-shrink: 0;
          }}
          .tb-sep {{
            width: 1px;
            height: 18px;
            background: var(--md-sys-color-outline-variant);
            margin: 0 5px;
          }}
          .view-mode-pills {{
            display: inline-flex;
            padding: 2px;
            border-radius: 999px;
            background: var(--md-sys-color-surface);
            border: 1px solid var(--md-sys-color-outline-variant);
          }}
          .vm-btn {{
            height: 26px;
            padding: 0 11px;
            border: none;
            border-radius: 999px;
            background: transparent;
            color: var(--md-sys-color-on-surface-variant);
            font-size: 12px;
            font-weight: 600;
            cursor: pointer;
          }}
          .vm-btn.active {{
            background: var(--md-sys-color-secondary-container);
            color: var(--md-sys-color-on-secondary-container);
          }}

          .editor-split-body {{
            --split-ratio: 50%;
            flex: 1;
            display: grid;
            grid-template-columns: minmax(180px, var(--split-ratio)) 8px minmax(180px, 1fr);
            min-height: 0;
            overflow: hidden;
          }}
          .editor-split-body.mode-edit {{
            grid-template-columns: 1fr;
          }}
          .editor-split-body.mode-edit .split-resizer,
          .editor-split-body.mode-edit .preview-col {{
            display: none;
          }}
          .editor-split-body.mode-preview {{
            grid-template-columns: 1fr;
          }}
          .editor-split-body.mode-preview .source-col,
          .editor-split-body.mode-preview .split-resizer {{
            display: none;
          }}
          @media (max-width: 960px) {{
            .editor-split-body {{
              grid-template-columns: 1fr;
            }}
            .split-resizer {{
              display: none;
            }}
            .source-col, .preview-col {{
              min-height: 360px;
            }}
          }}

          /* 中间分隔条去除底框，悬停/点击时仅高亮滑动手柄本身 */
          .split-resizer {{
            width: 8px;
            background: transparent;
            border: none;
            cursor: col-resize;
            display: flex;
            align-items: center;
            justify-content: center;
            user-select: none;
            touch-action: none;
          }}
          .split-resizer::after {{
            content: "";
            width: 3px;
            height: 32px;
            border-radius: 999px;
            background: var(--md-sys-color-outline-variant);
            opacity: 0.7;
            transition: background 0.15s, height 0.15s, opacity 0.15s;
          }}
          .split-resizer:hover,
          .split-resizer.dragging {{
            background: transparent;
          }}
          .split-resizer:hover::after,
          .split-resizer.dragging::after {{
            background: var(--md-sys-color-primary);
            height: 48px;
            opacity: 1;
          }}

          /* 去除中间编辑区与右侧预览区滚动条底框，点击/拖动时仅高亮滑块 */
          .unified-md-box,
          .preview-col {{
            scrollbar-width: thin;
            scrollbar-color: hsla(var(--brand-hue), 20%, 60%, 0.25) transparent;
          }}
          .unified-md-box:hover,
          .unified-md-box:active,
          .preview-col:hover,
          .preview-col:active {{
            scrollbar-color: var(--md-sys-color-primary) transparent;
          }}
          .unified-md-box::-webkit-scrollbar,
          .preview-col::-webkit-scrollbar {{
            width: 6px;
            height: 6px;
            background: transparent;
          }}
          .unified-md-box::-webkit-scrollbar-track,
          .preview-col::-webkit-scrollbar-track,
          .unified-md-box::-webkit-scrollbar-corner,
          .preview-col::-webkit-scrollbar-corner,
          .unified-md-box::-webkit-scrollbar-button,
          .preview-col::-webkit-scrollbar-button {{
            background: transparent !important;
            border: none !important;
          }}
          .unified-md-box::-webkit-scrollbar-thumb,
          .preview-col::-webkit-scrollbar-thumb {{
            border-radius: 999px;
            background: hsla(var(--brand-hue), 20%, 60%, 0.24);
            transition: background 0.15s ease;
          }}
          .unified-md-box::-webkit-scrollbar-thumb:hover,
          .preview-col::-webkit-scrollbar-thumb:hover {{
            background: hsla(var(--brand-hue), 35%, 62%, 0.55);
          }}
          .unified-md-box::-webkit-scrollbar-thumb:active,
          .preview-col::-webkit-scrollbar-thumb:active {{
            background: var(--md-sys-color-primary) !important;
          }}

          /* 左侧源码 + 语法高亮镜像叠层（禁止自动折行，行号 1:1 对应） */
          .source-col {{
            display: flex;
            min-height: 0;
            background: var(--md-sys-color-surface);
            overflow: hidden;
          }}
          .line-gutter {{
            width: 46px;
            padding: 18px 8px 34px 4px;
            background: var(--md-sys-color-surface-container);
            border-right: 1px solid var(--md-sys-color-outline-variant);
            color: var(--md-sys-color-outline);
            font-family: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
            font-size: 14px;
            line-height: 1.75;
            text-align: right;
            user-select: none;
            overflow: hidden;
            flex-shrink: 0;
          }}
          .line-num {{
            height: 24.5px;
            padding-right: 2px;
            border-radius: 4px;
          }}
          .line-num.active-line {{
            color: var(--md-sys-color-primary);
            font-weight: 700;
            background: var(--md-sys-color-secondary-container);
          }}

          .editor-stack {{
            position: relative;
            flex: 1;
            min-width: 0;
            height: 100%;
            overflow: hidden;
            background: var(--md-sys-color-surface);
          }}
          .editor-backdrop,
          .unified-md-box {{
            position: absolute;
            inset: 0;
            width: 100%;
            height: 100% !important;
            margin: 0;
            padding: 18px 20px;
            border: none;
            font-family: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
            font-size: 14px;
            line-height: 1.75;
            letter-spacing: 0;
            tab-size: 4;
            white-space: pre;
            word-wrap: normal;
            overflow-wrap: normal;
          }}
          .editor-backdrop {{
            z-index: 1;
            overflow: hidden;
            pointer-events: none;
            color: var(--md-sys-color-on-surface);
            background: transparent;
          }}
          .unified-md-box {{
            z-index: 2;
            overflow-x: auto !important;
            overflow-y: auto !important;
            background: transparent;
            color: transparent;
            caret-color: var(--md-sys-color-primary);
            outline: none;
          }}
          .unified-md-box::selection {{
            background: hsla(var(--brand-hue), 55%, 52%, 0.30);
          }}

          /* Markdown 源码语法高亮配色 */
          .md-syn-fm-delim {{ color: var(--md-sys-color-outline); font-weight: 700; }}
          .md-syn-fm-key   {{ color: #CF8E6D; font-weight: 600; }}
          .md-syn-h        {{ color: #56A8F5; font-weight: 700; }}
          .md-syn-bold     {{ color: #E5C07B; font-weight: 700; }}
          .md-syn-italic   {{ color: #C77DBB; font-style: italic; }}
          .md-syn-code     {{ color: #6AAB73; background: hsla(var(--brand-hue), 20%, 50%, 0.12); border-radius: 4px; }}
          .md-syn-link-txt {{ color: #6FAFBD; text-decoration: underline; }}
          .md-syn-link-url {{ color: var(--md-sys-color-outline); }}
          .md-syn-quote    {{ color: #7A7E85; font-style: italic; }}
          .md-syn-list     {{ color: #CF8E6D; font-weight: 700; }}
          .md-syn-html     {{ color: #E06C75; }}
          .md-syn-fence    {{ color: #B3AE60; font-weight: 600; }}

          /* 可自动修改的波浪下划线 */
          .md-diag-warn {{
            pointer-events: auto;
            text-decoration-line: underline;
            text-decoration-style: wavy;
            text-decoration-color: #F59E0B;
            text-decoration-thickness: 1.5px;
            text-underline-offset: 3px;
            background: rgba(245, 158, 11, 0.12);
            border-radius: 3px;
            cursor: help;
          }}

          /* 仿 IntelliJ IDEA 悬停自动修改浮层卡片 */
          .idea-quickfix-pop {{
            display: none;
            position: fixed;
            z-index: 320;
            min-width: 280px;
            max-width: 460px;
            border-radius: 12px;
            background: #2B2D30;
            color: #DFE1E5;
            border: 1px solid #43454A;
            box-shadow: 0 12px 32px rgba(0, 0, 0, 0.45);
            font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
            font-size: 13px;
            overflow: hidden;
          }}
          .idea-qf-top {{
            padding: 11px 14px;
            display: flex;
            flex-direction: column;
            gap: 8px;
          }}
          .idea-qf-msg {{
            color: #DFE1E5;
            line-height: 1.45;
            font-weight: 500;
          }}
          .idea-qf-actions {{
            display: flex;
            align-items: center;
            gap: 14px;
            flex-wrap: wrap;
          }}
          .idea-qf-fix-btn {{
            border: none;
            background: transparent;
            padding: 0;
            color: #589DF6;
            font-size: 13px;
            font-weight: 600;
            cursor: pointer;
            display: inline-flex;
            align-items: center;
            gap: 6px;
          }}
          .idea-qf-fix-btn:hover {{
            text-decoration: underline;
          }}
          .idea-qf-kbd {{
            font-size: 11.5px;
            color: #868A91;
            font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
          }}
          .idea-qf-bottom {{
            padding: 8px 14px;
            background: #1E1F22;
            border-top: 1px solid #393B40;
            font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
            font-size: 12.5px;
            color: #BCBEC4;
            white-space: nowrap;
            overflow: hidden;
            text-overflow: ellipsis;
          }}

          /* 右侧实时渲染区与输入行高亮（无左侧竖线） */
          .preview-col {{
            overflow-y: auto;
            padding: 18px 24px;
            background: var(--md-sys-color-surface);
          }}
          .preview-block {{
            border-radius: 8px;
            padding: 2px 6px;
            margin: 0 -6px;
            transition: background 0.15s ease;
          }}
          .preview-block.preview-active-block {{
            background: hsla(var(--brand-hue), 38%, 52%, 0.12);
          }}
          .fm-preview-banner {{
            padding: 12px 16px;
            margin-bottom: 14px;
            border-radius: 12px;
            background: var(--md-sys-color-surface-container);
            border: 1px solid var(--md-sys-color-outline-variant);
          }}
          .editor-statusbar {{
            padding: 6px 16px;
            border-top: 1px solid var(--md-sys-color-outline-variant);
            background: var(--md-sys-color-surface-container);
            display: flex;
            align-items: center;
            justify-content: space-between;
            font-size: 12px;
            color: var(--md-sys-color-on-surface-variant);
          }}
          .status-left-group {{
            display: flex;
            align-items: center;
            gap: 12px;
            min-width: 0;
          }}
          .cursor-pos-pill {{
            font-family: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
            font-variant-numeric: tabular-nums;
            font-weight: 600;
            color: var(--md-sys-color-on-surface);
            padding: 2px 8px;
            border-radius: 6px;
            background: var(--md-sys-color-surface);
            border: 1px solid var(--md-sys-color-outline-variant);
            flex-shrink: 0;
          }}
          .diag-count-pill {{
            font-size: 11.5px;
            color: #F59E0B;
            font-weight: 600;
            cursor: pointer;
          }}
        </style>

        <div class="subpage-header" style="margin-bottom:10px;">
          <a href="/logs" class="back-link">← 取消并返回</a>
          <h2 style="font-size:18px;font-weight:700;">{page_heading}</h2>
          <button type="button" id="publishDiaryBtn" class="m3-btn" style="height:36px;padding:0 20px;">发布文章</button>
        </div>

        <div class="editor-workbench">
          <aside class="outline-sidebar">
            <div class="outline-header">
              <span>大纲</span>
              <span id="outlineCount" style="font-size:11px;color:var(--md-sys-color-outline);">0 节</span>
            </div>
            <div id="diaryTocList" class="outline-list">
              <span style="font-size:12px;color:var(--md-sys-color-outline);padding:8px;">输入 # 标题自动生成</span>
            </div>
          </aside>

          <section class="editor-main-pane">
            <div class="md-toolbar">
              <div class="tb-group">
                <button type="button" class="tb-btn" data-prefix="# " title="一级标题">H1</button>
                <button type="button" class="tb-btn" data-prefix="## " title="二级标题">H2</button>
                <button type="button" class="tb-btn" data-prefix="### " title="三级标题">H3</button>
                <span class="tb-sep"></span>
                <button type="button" class="tb-btn" data-wrap="**" title="加粗">
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"><path d="M6 4h8a4 4 0 0 1 4 4 4 4 0 0 1-4 4H6z"/><path d="M6 12h9a4 4 0 0 1 4 4 4 4 0 0 1-4 4H6z"/></svg>
                </button>
                <button type="button" class="tb-btn" data-wrap="*" title="斜体">
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"><line x1="19" y1="4" x2="10" y2="4"/><line x1="14" y1="20" x2="5" y2="20"/><line x1="15" y1="4" x2="9" y2="20"/></svg>
                </button>
                <button type="button" class="tb-btn" data-wrap="~~" title="删除线">
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"><path d="M16 4H9a3 3 0 0 0-2.83 4"/><path d="M14 12a4 4 0 0 1 0 8H6"/><line x1="4" y1="12" x2="20" y2="12"/></svg>
                </button>
                <button type="button" class="tb-btn" data-wrap="`" title="行内代码">
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"><polyline points="16 18 22 12 16 6"/><polyline points="8 6 2 12 8 18"/></svg>
                </button>
                <span class="tb-sep"></span>
                <button type="button" class="tb-btn" data-tpl="[链接文字](https://)" title="插入链接">
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"><path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71"/><path d="M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71"/></svg>
                </button>
                <button type="button" class="tb-btn" data-prefix="- " title="无序列表">
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"><line x1="8" y1="6" x2="21" y2="6"/><line x1="8" y1="12" x2="21" y2="12"/><line x1="8" y1="18" x2="21" y2="18"/><line x1="3" y1="6" x2="3.01" y2="6"/><line x1="3" y1="12" x2="3.01" y2="12"/><line x1="3" y1="18" x2="3.01" y2="18"/></svg>
                </button>
                <button type="button" class="tb-btn" data-prefix="> " title="引用">
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"><path d="M3 21c3 0 7-1 7-8V5c0-1.25-.756-2.017-2-2H4c-1.25 0-2 .75-2 1.972V11c0 1.25.75 2 2 2 1 0 1 0 1 1v1c0 1-1 2-2 2s-1 .008-1 1.031V20c0 1 0 1 1 1z"/><path d="M15 21c3 0 7-1 7-8V5c0-1.25-.757-2.017-2-2h-4c-1.25 0-2 .75-2 1.972V11c0 1.25.75 2 2 2h.75c0 2.25.25 4-2.75 4v3c0 1 0 1 1 1z"/></svg>
                </button>
                <button type="button" class="tb-btn" data-tpl="&#10;```rust&#10;&#10;```&#10;" title="代码块">
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="16" rx="3"/><polyline points="9 9 6 12 9 15"/><polyline points="15 9 18 12 15 15"/></svg>
                  <span>代码块</span>
                </button>
                <button type="button" class="tb-btn" data-tpl="&#10;| 列1 | 列2 |&#10;| --- | --- |&#10;| 内容 | 内容 |&#10;" title="插入表格">
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="18" height="18" rx="2"/><line x1="3" y1="9" x2="21" y2="9"/><line x1="3" y1="15" x2="21" y2="15"/><line x1="12" y1="3" x2="12" y2="21"/></svg>
                  <span>表格</span>
                </button>
                <span class="tb-sep"></span>
                <button type="button" id="diaryAddBtn" class="tb-btn" title="插入图片到光标处">
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="18" height="18" rx="2"/><circle cx="8.5" cy="8.5" r="1.5"/><polyline points="21 15 16 10 5 21"/></svg>
                  <span>插图</span>
                </button>
                <input id="diaryFiles" type="file" accept="image/*,video/*,.heic,.heif,.avif,.jxl,.mkv" multiple hidden>
              </div>

              <div class="view-mode-pills">
                <button type="button" class="vm-btn active" data-mode="split">双栏对照</button>
                <button type="button" class="vm-btn" data-mode="edit">仅编辑</button>
                <button type="button" class="vm-btn" data-mode="preview">仅预览</button>
              </div>
            </div>

            <div id="editorSplitBody" class="editor-split-body">
              <div class="source-col">
                <div id="lineGutter" class="line-gutter" aria-hidden="true"></div>
                <div class="editor-stack">
                  <pre id="editorBackdrop" class="editor-backdrop" aria-hidden="true"></pre>
                  <textarea id="diaryTextarea" class="unified-md-box" spellcheck="false" placeholder="---&#10;title: 文章标题&#10;tags: [标签1, 标签2]&#10;description: 列表页展示的简介&#10;---&#10;&#10;# 正文开始...">{init_md}</textarea>
                </div>
              </div>
              <div id="splitResizer" class="split-resizer" title="左右拖动调节编辑区与预览区比例"></div>
              <div id="diaryLivePreview" class="preview-col md-rich-body"></div>
            </div>

            <div class="editor-statusbar">
              <div class="status-left-group">
                <span id="cursorPosLabel" class="cursor-pos-pill" title="当前光标位置（行:列）">1:1</span>
                <span id="diagSummaryBtn" class="diag-count-pill" style="display:none;" title="点击跳转到下一处可优化建议"></span>
                <div id="diaryPreview" style="display:flex;align-items:center;gap:6px;overflow-x:auto;"></div>
              </div>
              <span id="wordCountLabel">0 字</span>
            </div>
          </section>
        </div>

        <!-- 仿 IDEA 自动修改建议悬浮卡片 -->
        <div id="ideaQuickFixPop" class="idea-quickfix-pop">
          <div class="idea-qf-top">
            <div id="ideaQfMsg" class="idea-qf-msg"></div>
            <div class="idea-qf-actions">
              <button type="button" id="ideaQfApplyBtn" class="idea-qf-fix-btn">
                <span id="ideaQfActionLabel"></span>
                <span class="idea-qf-kbd">⌥⇧⏎</span>
              </button>
              <button type="button" id="ideaQfFixAllBtn" class="idea-qf-fix-btn" style="font-weight:500;">
                全部自动修复 <span class="idea-qf-kbd">⌥⏎</span>
              </button>
            </div>
          </div>
          <div id="ideaQfPreview" class="idea-qf-bottom"></div>
        </div>

        {helper_js}
        <script>
        (() => {{
          const ta = document.getElementById('diaryTextarea');
          const backdropEl = document.getElementById('editorBackdrop');
          const gutterEl = document.getElementById('lineGutter');
          const previewEl = document.getElementById('diaryLivePreview');
          const tocEl = document.getElementById('diaryTocList');
          const outlineCountEl = document.getElementById('outlineCount');
          const wordCountEl = document.getElementById('wordCountLabel');
          const cursorPosEl = document.getElementById('cursorPosLabel');
          const diagSummaryBtn = document.getElementById('diagSummaryBtn');
          const splitBody = document.getElementById('editorSplitBody');
          const resizerEl = document.getElementById('splitResizer');

          const qfPop = document.getElementById('ideaQuickFixPop');
          const qfMsg = document.getElementById('ideaQfMsg');
          const qfActionLabel = document.getElementById('ideaQfActionLabel');
          const qfApplyBtn = document.getElementById('ideaQfApplyBtn');
          const qfFixAllBtn = document.getElementById('ideaQfFixAllBtn');
          const qfPreview = document.getElementById('ideaQfPreview');

          const localImageMap = {{}};
          let currentDiags = [];
          let activeDiag = null;
          let hidePopTimer = null;

          // 1. 中间拖拽调节左右比例
          let isDraggingSplit = false;
          resizerEl.addEventListener('pointerdown', (e) => {{
            isDraggingSplit = true;
            resizerEl.classList.add('dragging');
            resizerEl.setPointerCapture(e.pointerId);
          }});
          resizerEl.addEventListener('pointermove', (e) => {{
            if (!isDraggingSplit) return;
            const rect = splitBody.getBoundingClientRect();
            const pct = Math.min(80, Math.max(20, ((e.clientX - rect.left) / rect.width) * 100));
            splitBody.style.setProperty('--split-ratio', pct.toFixed(1) + '%');
          }});
          const stopDragSplit = () => {{
            if (!isDraggingSplit) return;
            isDraggingSplit = false;
            resizerEl.classList.remove('dragging');
          }};
          resizerEl.addEventListener('pointerup', stopDragSplit);
          resizerEl.addEventListener('pointercancel', stopDragSplit);

          // 2. 视图模式切换
          document.querySelectorAll('.vm-btn').forEach((btn) => {{
            btn.addEventListener('click', () => {{
              document.querySelectorAll('.vm-btn').forEach((b) => b.classList.remove('active'));
              btn.classList.add('active');
              splitBody.className = 'editor-split-body' + (btn.dataset.mode === 'split' ? '' : ' mode-' + btn.dataset.mode);
            }});
          }});

          // 3. 工具栏快捷插入
          document.querySelectorAll('.tb-btn[data-wrap], .tb-btn[data-prefix], .tb-btn[data-tpl]').forEach((btn) => {{
            btn.addEventListener('click', () => {{
              const start = ta.selectionStart ?? ta.value.length;
              const end = ta.selectionEnd ?? ta.value.length;
              const selected = ta.value.slice(start, end);
              let insertText = '';
              let cursorOffset = 0;

              if (btn.dataset.wrap) {{
                const w = btn.dataset.wrap;
                insertText = w + (selected || '文本') + w;
                cursorOffset = selected ? insertText.length : w.length;
              }} else if (btn.dataset.prefix) {{
                const p = btn.dataset.prefix;
                insertText = p + selected;
                cursorOffset = insertText.length;
              }} else if (btn.dataset.tpl) {{
                insertText = btn.dataset.tpl;
                cursorOffset = insertText.length;
              }}

              ta.value = ta.value.slice(0, start) + insertText + ta.value.slice(end);
              ta.focus();
              ta.setSelectionRange(start + cursorOffset, start + cursorOffset);
              syncAll(true);
            }});
          }});

          // 4. 源码滚动同步行号槽 + 高亮镜像层 + 右侧预览区
          let scrollSyncLock = false;
          ta.addEventListener('scroll', () => {{
            gutterEl.scrollTop = ta.scrollTop;
            backdropEl.scrollTop = ta.scrollTop;
            backdropEl.scrollLeft = ta.scrollLeft;
            hideQuickFixPop();

            if (scrollSyncLock) return;
            const maxTa = ta.scrollHeight - ta.clientHeight;
            const maxPv = previewEl.scrollHeight - previewEl.clientHeight;
            if (maxTa > 0 && maxPv > 0) {{
              scrollSyncLock = true;
              previewEl.scrollTop = (ta.scrollTop / maxTa) * maxPv;
              requestAnimationFrame(() => {{ scrollSyncLock = false; }});
            }}
          }});

          previewEl.addEventListener('scroll', () => {{
            if (scrollSyncLock) return;
            const maxTa = ta.scrollHeight - ta.clientHeight;
            const maxPv = previewEl.scrollHeight - previewEl.clientHeight;
            if (maxTa > 0 && maxPv > 0) {{
              scrollSyncLock = true;
              ta.scrollTop = (previewEl.scrollTop / maxPv) * maxTa;
              gutterEl.scrollTop = ta.scrollTop;
              backdropEl.scrollTop = ta.scrollTop;
              requestAnimationFrame(() => {{ scrollSyncLock = false; }});
            }}
          }});

          // 5. 计算光标 行:列
          function updateCursorPos() {{
            const pos = ta.selectionStart ?? 0;
            const before = ta.value.slice(0, pos);
            const parts = before.split('\n');
            const line = parts.length;
            const col = parts[parts.length - 1].length + 1;
            if (cursorPosEl) {{
              cursorPosEl.textContent = `${{line}}:${{col}}`;
            }}
            return line - 1;
          }}

          // 6. 调用专用 markdownlint 检查库进行标准 Markdown 语法与格式检查
          function collectMarkdownDiagnostics(rawVal, lines, bodyStartLine) {{
            const lintFn = window.markdownlint?.sync || window.markdownlint?.default?.sync;
            if (!lintFn) return [];
            if (!window.markdownlint) return [];

            const lineOffsets = [];
            let acc = 0;
            for (const l of lines) {{
              lineOffsets.push(acc);
              acc += l.length + 1;
            }}

            let results = [];
            try {{
              const out = lintFn({{
                strings: {{ doc: rawVal }},
                config: {{
                  default: true,
                  MD013: false,
                  MD033: false,
                  MD041: false
                }}
              }});
              results = out.doc || [];
            }} catch (_) {{
              return [];
            }}

            const diags = [];
            for (const err of results) {{
              const lineIdx = err.lineNumber - 1;
              if (lineIdx < bodyStartLine || lineIdx >= lines.length) continue;

              const lineText = lines[lineIdx];
              const lineStart = lineOffsets[lineIdx];
              const ruleCode = err.ruleNames ? err.ruleNames[0] : 'MD';
              const desc = err.ruleDescription || 'Markdown 语法规范建议';
              const detail = err.errorDetail ? `（${{err.errorDetail}}）` : '';

              if (err.fixInfo) {{
                const fixLineIdx = (err.fixInfo.lineNumber || err.lineNumber) - 1;
                if (fixLineIdx < 0 || fixLineIdx >= lines.length) continue;
                const targetLine = lines[fixLineIdx];
                const targetLineStart = lineOffsets[fixLineIdx];

                const col0 = Math.max(0, (err.fixInfo.editColumn || 1) - 1);
                const delCount = err.fixInfo.deleteCount || 0;
                const insText = err.fixInfo.insertText || '';

                let start, end, replacement, previewText;
                if (delCount === -1) {{
                  start = targetLineStart;
                  end = Math.min(rawVal.length, targetLineStart + targetLine.length + 1);
                  replacement = '';
                  previewText = '(移除冗余空行)';
                }} else {{
                  start = targetLineStart + col0;
                  end = delCount > 0
                    ? Math.min(targetLineStart + targetLine.length, start + delCount)
                    : Math.min(targetLineStart + targetLine.length, start + 1);
                  const originalSlice = rawVal.slice(start, end);
                  replacement = delCount > 0 ? insText : (insText + originalSlice);
                  previewText = targetLine.slice(0, col0) + replacement + targetLine.slice(col0 + (end - start));
                }}

                diags.push({{
                  start,
                  end: Math.max(start + 1, end),
                  message: `[${{ruleCode}}] ${{desc}}${{detail}}`,
                  actionLabel: `应用 ${{ruleCode}} 自动修复`,
                  replacement,
                  previewText: previewText.trim() || '(应用修复)'
                }});
              }} else if (err.errorRange) {{
                const [col1, len] = err.errorRange;
                const start = lineStart + Math.max(0, col1 - 1);
                const end = Math.min(lineStart + lineText.length, start + Math.max(1, len));
                diags.push({{
                  start,
                  end,
                  message: `[${{ruleCode}}] ${{desc}}${{detail}}`,
                  actionLabel: `定位到 ${{ruleCode}} 问题处`,
                  replacement: rawVal.slice(start, end),
                  previewText: lineText
                }});
              }}
            }}

            diags.sort((a, b) => a.start - b.start);
            return diags;
          }}

          // 7. 源码单行词法着色
          function highlightMarkdownLine(line, lineIdx, bodyStartLine, inFence) {{
            if (bodyStartLine > 0 && lineIdx < bodyStartLine) {{
              if (line.trim() === '---') {{
                return `<span class="md-syn-fm-delim">${{escHtml(line)}}</span>`;
              }}
              const colon = line.indexOf(':');
              if (colon !== -1) {{
                const k = line.slice(0, colon);
                const rest = line.slice(colon);
                return `<span class="md-syn-fm-key">${{escHtml(k)}}</span><span class="md-syn-str">${{escHtml(rest)}}</span>`;
              }}
              return `<span class="md-syn-fm-key">${{escHtml(line)}}</span>`;
            }}

            if (line.trim().startsWith('```')) {{
              return `<span class="md-syn-fence">${{escHtml(line)}}</span>`;
            }}
            if (inFence) {{
              return escHtml(line);
            }}

            if (/^#{{1,6}}\s+/.test(line)) {{
              return `<span class="md-syn-h">${{escHtml(line)}}</span>`;
            }}
            if (/^>\s*/.test(line)) {{
              return `<span class="md-syn-quote">${{escHtml(line)}}</span>`;
            }}

            let s = escHtml(line);
            s = s.replace(/^(\s*(?:[-*+]|\d+\.)\s+)/, '<span class="md-syn-list">$1</span>');
            s = s.replace(/(&lt;\/?[a-zA-Z0-9-]+(?:\s[^&]*?)?\/?&gt;)/g, '<span class="md-syn-html">$1</span>');
            s = s.replace(/(`[^`]+`)/g, '<span class="md-syn-code">$1</span>');
            s = s.replace(/(\*\*[^*]+\*\*)/g, '<span class="md-syn-bold">$1</span>');
            s = s.replace(/(\*[^*\s][^*]*\*)/g, '<span class="md-syn-italic">$1</span>');
            s = s.replace(/(!?\[[^\]]*\])(\([^)]*\))/g, '<span class="md-syn-link-txt">$1</span><span class="md-syn-link-url">$2</span>');
            return s;
          }}

          // 8. 渲染底层高亮镜像层（含多语言代码块与波浪线标记）
          function renderBackdrop(rawVal, lines, bodyStartLine, diags) {{
            const outLines = [];
            let offset = 0;
            let inFence = false;
            let fenceLang = '';
            let fenceLines = [];
            let fenceStartOffset = 0;

            function flushFence() {{
              const rawBlock = fenceLines.join('\n');
              const highlighted = highlightCodeBlock(rawBlock, fenceLang);
              const blockDiags = diags.filter((d) => d.start >= fenceStartOffset && d.end <= fenceStartOffset + rawBlock.length);
              if (!blockDiags.length) {{
                outLines.push(highlighted);
              }} else {{
                outLines.push(renderLineWithDiags(rawBlock, fenceStartOffset, blockDiags, (seg) => escHtml(seg)));
              }}
              fenceLines = [];
            }}

            lines.forEach((line, idx) => {{
              const lineStart = offset;
              offset += line.length + 1;
              const trimmed = line.trim();

              if (trimmed.startsWith('```')) {{
                if (!inFence) {{
                  inFence = true;
                  fenceLang = trimmed.slice(3).trim();
                  fenceStartOffset = offset;
                  const lineDiags = diags.filter((d) => d.start >= lineStart && d.end <= lineStart + line.length);
                  outLines.push(
                    lineDiags.length
                      ? renderLineWithDiags(line, lineStart, lineDiags, (seg) => `<span class="md-syn-fence">${{escHtml(seg)}}</span>`)
                      : highlightMarkdownLine(line, idx, bodyStartLine, false)
                  );
                }} else {{
                  flushFence();
                  inFence = false;
                  fenceLang = '';
                  outLines.push(highlightMarkdownLine(line, idx, bodyStartLine, false));
                }}
                return;
              }}

              if (inFence) {{
                fenceLines.push(line);
                return;
              }}

              const lineDiags = diags.filter((d) => d.start >= lineStart && d.end <= lineStart + line.length);
              if (!lineDiags.length) {{
                outLines.push(highlightMarkdownLine(line, idx, bodyStartLine, false));
              }} else {{
                outLines.push(
                  renderLineWithDiags(line, lineStart, lineDiags, (seg) =>
                    highlightMarkdownLine(seg, idx, bodyStartLine, false)
                  )
                );
              }}
            }});

            if (inFence && fenceLines.length) {{
              flushFence();
            }}

            backdropEl.innerHTML = outLines.join('\n') + '\n';
            backdropEl.scrollTop = ta.scrollTop;
            backdropEl.scrollLeft = ta.scrollLeft;
          }}

          function renderLineWithDiags(text, baseOffset, lineDiags, stylerFn) {{
            let cursor = 0;
            let html = '';
            for (const d of lineDiags) {{
              const relS = Math.max(0, d.start - baseOffset);
              const relE = Math.min(text.length, d.end - baseOffset);
              if (relS > cursor) {{
                html += stylerFn(text.slice(cursor, relS));
              }}
              const badChunk = text.slice(relS, relE);
              html += `<span class="md-diag-warn" data-diag-start="${{d.start}}">${{escHtml(badChunk)}}</span>`;
              cursor = relE;
            }}
            if (cursor < text.length) {{
              html += stylerFn(text.slice(cursor));
            }}
            return html;
          }}

          // 9. IDEA 风格悬浮卡片显示与一键替换
          function showQuickFixPop(diag, anchorRect) {{
            clearTimeout(hidePopTimer);
            activeDiag = diag;
            qfMsg.textContent = diag.message;
            qfActionLabel.textContent = diag.actionLabel;
            qfPreview.textContent = diag.previewText;

            qfPop.style.display = 'block';
            const popW = qfPop.offsetWidth || 320;
            const popH = qfPop.offsetHeight || 96;
            let left = Math.min(window.innerWidth - popW - 12, Math.max(12, anchorRect.left));
            let top = anchorRect.bottom + 6;
            if (top + popH > window.innerHeight - 12) {{
              top = Math.max(12, anchorRect.top - popH - 6);
            }}
            qfPop.style.left = left + 'px';
            qfPop.style.top = top + 'px';
          }}

          function hideQuickFixPop() {{
            activeDiag = null;
            qfPop.style.display = 'none';
          }}

          function applySingleDiag(diag) {{
            if (!diag) return;
            const val = ta.value;
            ta.value = val.slice(0, diag.start) + diag.replacement + val.slice(diag.end);
            const nextPos = diag.start + diag.replacement.length;
            ta.focus();
            ta.setSelectionRange(nextPos, nextPos);
            hideQuickFixPop();
            syncAll(true);
          }}

          function applyAllDiags() {{
            if (!currentDiags.length) return;
            let val = ta.value;
            const sortedDesc = [...currentDiags].sort((a, b) => b.start - a.start);
            for (const d of sortedDesc) {{
              val = val.slice(0, d.start) + d.replacement + val.slice(d.end);
            }}
            ta.value = val;
            ta.focus();
            hideQuickFixPop();
            syncAll(true);
          }}

          qfApplyBtn.addEventListener('click', () => applySingleDiag(activeDiag));
          qfFixAllBtn.addEventListener('click', applyAllDiags);
          qfPop.addEventListener('mouseenter', () => clearTimeout(hidePopTimer));
          qfPop.addEventListener('mouseleave', () => {{
            hidePopTimer = setTimeout(hideQuickFixPop, 220);
          }});

          ta.addEventListener('mousemove', (e) => {{
            const hits = document.elementsFromPoint(e.clientX, e.clientY);
            const warnEl = hits.find((el) => el.classList && el.classList.contains('md-diag-warn'));
            if (warnEl) {{
              const startPos = Number(warnEl.dataset.diagStart);
              const found = currentDiags.find((d) => d.start === startPos);
              if (found) {{
                showQuickFixPop(found, warnEl.getBoundingClientRect());
                return;
              }}
            }}
            if (qfPop.style.display === 'block') {{
              clearTimeout(hidePopTimer);
              hidePopTimer = setTimeout(hideQuickFixPop, 240);
            }}
          }});

          ta.addEventListener('mouseleave', () => {{
            clearTimeout(hidePopTimer);
            hidePopTimer = setTimeout(hideQuickFixPop, 260);
          }});

          ta.addEventListener('keydown', (e) => {{
            if (e.altKey && e.key === 'Enter') {{
              e.preventDefault();
              if (e.shiftKey) {{
                const pos = ta.selectionStart ?? 0;
                const hit = currentDiags.find((d) => pos >= d.start && pos <= d.end) || activeDiag || currentDiags[0];
                if (hit) applySingleDiag(hit);
              }} else {{
                applyAllDiags();
              }}
            }}
          }});

          if (diagSummaryBtn) {{
            diagSummaryBtn.addEventListener('click', () => {{
              if (!currentDiags.length) return;
              const pos = ta.selectionStart ?? 0;
              const next = currentDiags.find((d) => d.start > pos) || currentDiags[0];
              ta.focus();
              ta.setSelectionRange(next.start, next.end);
              const lineIdx = updateCursorPos();
              const ratio = lineIdx / Math.max(ta.value.split('\n').length, 1);
              ta.scrollTop = Math.max(0, ratio * ta.scrollHeight - 100);
              gutterEl.scrollTop = ta.scrollTop;
              backdropEl.scrollTop = ta.scrollTop;
              updateHighlightOnly(lineIdx);
            }});
          }}

          const commaSplitRe = new RegExp('[,，]');
          const quoteTrimRe = new RegExp('^["\']' + '|' + '["\']$', 'g');
          const bracketTrimRe = new RegExp('^\\[' + '|' + '\\]$', 'g');
          const tableSepRe = new RegExp('^\\|?[\\s:-]+\\|[\\s|:-]+\\|?$');

          function parseYamlRange(lines) {{
            if (lines.length < 3 || lines[0].trim() !== '---') {{
              return {{ meta: null, bodyStartLine: 0 }};
            }}
            let endIdx = -1;
            for (let i = 1; i < lines.length; i++) {{
              if (lines[i].trim() === '---') {{
                endIdx = i;
                break;
              }}
            }}
            if (endIdx === -1) return {{ meta: null, bodyStartLine: 0 }};

            const meta = {{ title: '', description: '', tags: [] }};
            for (let i = 1; i < endIdx; i++) {{
              const line = lines[i];
              const idx = line.indexOf(':');
              if (idx === -1) continue;
              const k = line.slice(0, idx).trim();
              const v = line.slice(idx + 1).trim().replace(quoteTrimRe, '');
              if (k === 'title') meta.title = v;
              if (k === 'description' || k === 'summary') meta.description = v;
              if (k === 'tags') {{
                meta.tags = v
                  .replace(bracketTrimRe, '')
                  .split(commaSplitRe)
                  .map((s) => s.trim().replace(quoteTrimRe, ''))
                  .filter(Boolean);
              }}
            }}
            return {{ meta, bodyStartLine: endIdx + 1 }};
          }}

          let lastRenderedSource = null;

          function updateHighlightOnly(activeLine) {{
            const numNodes = gutterEl.children;
            for (let i = 0; i < numNodes.length; i++) {{
              numNodes[i].classList.toggle('active-line', i === activeLine);
            }}

            let activeBlock = null;
            previewEl.querySelectorAll('.preview-block').forEach((blk) => {{
              const s = Number(blk.dataset.lineStart);
              const e = Number(blk.dataset.lineEnd);
              const hit = activeLine >= s && activeLine <= e;
              blk.classList.toggle('preview-active-block', hit);
              if (hit) activeBlock = blk;
            }});

            if (activeBlock) {{
              const pvRect = previewEl.getBoundingClientRect();
              const bkRect = activeBlock.getBoundingClientRect();
              if (bkRect.top < pvRect.top + 24 || bkRect.bottom > pvRect.bottom - 24) {{
                activeBlock.scrollIntoView({{ block: 'nearest', behavior: 'smooth' }});
              }}
            }}
          }}

          function syncAll(forceRerender) {{
            const rawVal = ta.value;
            const activeLine = updateCursorPos();

            if (!forceRerender && rawVal === lastRenderedSource) {{
              updateHighlightOnly(activeLine);
              return;
            }}
            lastRenderedSource = rawVal;

            const lines = rawVal.split('\n');
            const charCount = rawVal.replace(/\s/g, '').length;
            wordCountEl.textContent = charCount.toLocaleString() + ' 字';

            gutterEl.innerHTML = lines
              .map((_, idx) => `<div class="line-num${{idx === activeLine ? ' active-line' : ''}}">${{idx + 1}}</div>`)
              .join('');
            gutterEl.scrollTop = ta.scrollTop;

            const {{ meta, bodyStartLine }} = parseYamlRange(lines);

            currentDiags = collectMarkdownDiagnostics(rawVal, lines, bodyStartLine);
            if (diagSummaryBtn) {{
              if (currentDiags.length > 0) {{
                diagSummaryBtn.style.display = 'inline-flex';
                diagSummaryBtn.style.alignItems = 'center';
                diagSummaryBtn.style.gap = '4px';
                diagSummaryBtn.innerHTML = `<svg class="ui-inline-svg" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3Z"/><path d="M12 9v4"/><path d="M12 17h.01"/></svg>${{currentDiags.length}} 处可优化`;
              }} else {{
                diagSummaryBtn.style.display = 'none';
              }}
            }}
            renderBackdrop(rawVal, lines, bodyStartLine, currentDiags);

            tocEl.innerHTML = '';
            let headingCount = 0;
            let charOffset = 0;
            let inFence = false;

            lines.forEach((line, idx) => {{
              const lineStart = charOffset;
              charOffset += line.length + 1;
              if (idx < bodyStartLine) return;
              const t = line.trim();
              if (t.startsWith('```')) {{ inFence = !inFence; return; }}
              if (inFence) return;

              const m = line.match(/^(#{{1,3}})\s+(.+)$/);
              if (m) {{
                headingCount++;
                const level = m[1].length;
                const item = document.createElement('div');
                item.className = 'toc-item';
                item.style.paddingLeft = (6 + (level - 1) * 12) + 'px';
                item.innerHTML = `<span class="toc-lvl-badge">H${{level}}</span><span class="toc-text">${{escHtml(m[2])}}</span>`;
                item.onclick = () => {{
                  ta.focus();
                  ta.setSelectionRange(lineStart, lineStart + line.length);
                  const ratio = idx / Math.max(lines.length, 1);
                  ta.scrollTop = ratio * ta.scrollHeight - 80;
                  gutterEl.scrollTop = ta.scrollTop;
                  backdropEl.scrollTop = ta.scrollTop;
                  updateCursorPos();
                  updateHighlightOnly(idx);
                }};
                tocEl.appendChild(item);
              }}
            }});

            outlineCountEl.textContent = headingCount + ' 节';
            if (headingCount === 0) {{
              tocEl.innerHTML = '<span style="font-size:12px;color:var(--md-sys-color-outline);padding:8px;">输入 # 标题自动生成</span>';
            }}

            if (!rawVal.trim()) {{
              previewEl.innerHTML = '<span style="font-size:13px;color:var(--md-sys-color-outline);">右侧实时预览区（支持 YAML Front Matter、表格、徽章、代码块）</span>';
              return;
            }}

            const parts = [];
            if (meta && (meta.title || meta.description || meta.tags.length)) {{
              const tagsBadges = meta.tags.map((t) => `<span class="log-tag-pill">${{escHtml(t)}}</span>`).join(' ');
              parts.push(
                `<div class="preview-block fm-preview-banner" data-line-start="0" data-line-end="${{Math.max(0, bodyStartLine - 1)}}">
                  ${{meta.title ? `<div style="font-size:20px;font-weight:800;margin-bottom:4px;">${{escHtml(meta.title)}}</div>` : ''}}
                  ${{meta.description ? `<div style="font-size:13px;color:var(--md-sys-color-on-surface-variant);margin-bottom:8px;">${{escHtml(meta.description)}}</div>` : ''}}
                  ${{tagsBadges ? `<div style="display:flex;flex-wrap:wrap;gap:6px;">${{tagsBadges}}</div>` : ''}}
                </div>`
              );
            }}

            let i = bodyStartLine;
            while (i < lines.length) {{
              const t = lines[i].trim();

              if (t.startsWith('```')) {{
                let endIdx = i + 1;
                while (endIdx < lines.length && !lines[endIdx].trim().startsWith('```')) {{
                  endIdx++;
                }}
                const blockEnd = Math.min(endIdx, lines.length - 1);
                const html = renderMarkdownFull(lines.slice(i, blockEnd + 1).join('\n'), localImageMap);
                parts.push(`<div class="preview-block" data-line-start="${{i}}" data-line-end="${{blockEnd}}">${{html}}</div>`);
                i = blockEnd + 1;
                continue;
              }}

              if (t.startsWith('|') && i + 1 < lines.length && tableSepRe.test(lines[i + 1].trim())) {{
                let tblEnd = i + 2;
                while (tblEnd < lines.length && lines[tblEnd].trim().startsWith('|')) {{
                  tblEnd++;
                }}
                const blockEnd = tblEnd - 1;
                const html = renderMarkdownFull(lines.slice(i, tblEnd).join('\n'), localImageMap);
                parts.push(`<div class="preview-block" data-line-start="${{i}}" data-line-end="${{blockEnd}}">${{html}}</div>`);
                i = tblEnd;
                continue;
              }}

              const htmlOpenMatch = t.match(/^<(div|section|article|aside|header|footer|nav|main|details|summary|table|figure|figcaption|center|style|svg|blockquote|pre|ul|ol|dl|form|iframe|video|audio)\b/i);
              if (htmlOpenMatch) {{
                const tagName = htmlOpenMatch[1].toLowerCase();
                const openRe = new RegExp(`<${{tagName}}\\\\b(?![^>]*\\\\/>)`, 'gi');
                const closeRe = new RegExp(`<\\\\/${{tagName}}\\\\s*>`, 'gi');
                const countBal = (ln) => ((ln.match(openRe) || []).length - (ln.match(closeRe) || []).length);
                let depth = countBal(lines[i]);
                let closeIdx = i;
                while (depth > 0 && closeIdx + 1 < lines.length) {{
                  closeIdx++;
                  depth += countBal(lines[closeIdx]);
                }}
                const html = renderMarkdownFull(lines.slice(i, closeIdx + 1).join('\n'), localImageMap);
                parts.push(`<div class="preview-block" data-line-start="${{i}}" data-line-end="${{closeIdx}}">${{html}}</div>`);
                i = closeIdx + 1;
                continue;
              }}

              const html = renderMarkdownFull(lines[i], localImageMap);
              parts.push(`<div class="preview-block" data-line-start="${{i}}" data-line-end="${{i}}">${{html}}</div>`);
              i++;
            }}

            previewEl.innerHTML = parts.join('');
            updateHighlightOnly(activeLine);
          }}

          ['input', 'click', 'keyup', 'select'].forEach((evt) => {{
            ta.addEventListener(evt, () => syncAll(evt === 'input'));
          }});

          const diaryStore = createCircleImageStore('diaryAddBtn', 'diaryFiles', 'diaryPreview', (info) => {{
            const cleanAlt = info.name.replace(/\.[^.]+$/, '');
            let tag = '';
            if (info.isVideo) {{
              tag = `<video src="${{info.base64}}" controls style="max-width:100%;border-radius:12px;"></video>`;
            }} else {{
              const fname = `${{info.index}}.jpg`;
              localImageMap[fname] = info.base64;
              tag = `<img src="${{fname}}" alt="${{cleanAlt}}" />`;
            }}

            const start = ta.selectionStart ?? ta.value.length;
            const end = ta.selectionEnd ?? ta.value.length;
            ta.value = ta.value.slice(0, start) + tag + ta.value.slice(end);
            ta.focus();
            ta.setSelectionRange(start + tag.length, start + tag.length);
            syncAll(true);
          }});

          diaryStore.loadExisting({init_imgs_json});
          syncAll(true);

          const btn = document.getElementById('publishDiaryBtn');
          btn.onclick = async () => {{
            const markdown = ta.value;
            if (!markdown.trim()) return alert('请输入日志内容');

            const lines = markdown.split('\n');
            const {{ meta, bodyStartLine }} = parseYamlRange(lines);
            const fallbackLine = lines.slice(bodyStartLine).map((l) => l.trim()).find((l) => l.length > 0 && !l.startsWith('<')) || '无题日志';
            const title = (meta && meta.title) ? meta.title : (fallbackLine.replace(/^#+\s*/, '').slice(0, 60) || '无题日志');

            btn.disabled = true;
            try {{
              const images = diaryStore.getBase64List();
              const res = await fetch('{api_url}', {{
                method: '{api_method}',
                headers: {{ 'Content-Type': 'application/json' }},
                body: JSON.stringify({{ title, markdown, images }})
              }});
              if (res.ok) {{
                window.location.href = '/logs';
              }} else {{
                alert(await res.text());
              }}
            }} finally {{
              btn.disabled = false;
            }}
          }};
        }})();
        </script>
        "####
    );

    m3_shell(page_heading, blog_title, action_btn, &body)
}
