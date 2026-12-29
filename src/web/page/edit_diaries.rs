//! 博主日志 Markdown 创作与编辑页（`/edit/diaries`）。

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

const EDIT_DIARIES_CSS: &str = include_str!("assets/edit_diaries.css");
const EDIT_DIARIES_JS: &str = include_str!("assets/edit_diaries.js");

fn render_diary_editor_script(init_imgs_json: &str, api_url: &str, api_method: &str) -> String {
    EDIT_DIARIES_JS
        .replace("__DIARY_INIT_IMGS__", init_imgs_json)
        .replace("__DIARY_API_URL__", api_url)
        .replace("__DIARY_API_METHOD__", api_method)
}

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

    Html(render_edit_diaries_page(
        blog_title,
        &action_btn,
        existing_tuple,
    ))
}

/// 9. 全屏写日志页面（M3 矢量图标栏 + 行号槽 + 可拖拽双栏 + 当前行高亮 + 同步滚动）`/edit/diaries`
pub fn render_edit_diaries_page(
    blog_title: &str,
    action_btn: &str,
    existing: Option<(i64, &str, &str, &[String])>,
) -> String {
    let (page_heading, api_url, api_method, init_md, init_imgs_json) = if let Some((
        id,
        title,
        markdown,
        images,
    )) = existing
    {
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

    let editor_css = EDIT_DIARIES_CSS;
    let editor_script = render_diary_editor_script(&init_imgs_json, &api_url, api_method);
    let body = format!(
        r#####"
        <style>
{editor_css}
        </style>

        <div class="subpage-header" style="margin-bottom:10px;">
          <a href="/logs" class="back-link">← 取消并返回</a>
          <h2 style="font-size:18px;font-weight:700;">{page_heading}</h2>
          <button type="button" id="publishDiaryBtn" class="m3-btn" style="height:36px;padding:0 20px;">发布文章</button>
        </div>

        <div class="editor-workbench">
          <aside class="outline-sidebar" data-sc-sidebar="expanded" data-sc-sidebar-kind="editor-outline">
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
                <button type="button" class="tb-btn" data-prefix="#### " title="四级标题">H4</button>
                <span class="tb-sep"></span>
                <button type="button" class="tb-btn" data-wrap="**" title="加粗高亮 (**文本**)">
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"><path d="M6 4h8a4 4 0 0 1 4 4 4 4 0 0 1-4 4H6z"/><path d="M6 12h9a4 4 0 0 1 4 4 4 4 0 0 1-4 4H6z"/></svg>
                </button>
                <button type="button" class="tb-btn" data-wrap="==" title="荧光高亮 (==文本==)">
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"><path d="m9 11-6 6v3h9l3-3"/><path d="m22 12-4.6 4.6a2 2 0 0 1-2.8 0l-5.2-5.2a2 2 0 0 1 0-2.8L14 4"/></svg>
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
                <span id="draftStatusLabel" class="draft-status-pill" title="本地草稿自动保存状态">草稿就绪</span>
                <button type="button" id="discardDraftBtn" class="draft-discard-btn" style="display:none;" title="放弃本地草稿并恢复原内容">还原原稿</button>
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
{editor_script}
        </script>
        "#####
    );

    m3_shell_with_context(
        page_heading,
        blog_title,
        action_btn,
        &body,
        PageShellContext::new("edit-diaries", PageLayout::Editor),
        None,
    )
}
