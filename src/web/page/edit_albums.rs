//! 博主相册创建与管理页（`/edit/albums`）。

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

/// 10. 全屏相册创建与加图页面（含相册简介 + 圆形 + 号选图）`/edit/albums`
pub async fn edit_albums_page(State(state): State<AppState>, headers: HeaderMap) -> Html<String> {
    let zone = load_zone_setting().await;
    let blog_title = zone.display_blog_name();
    if !is_owner_logged_in(&state, &headers).await {
        return forbidden_edit_page(blog_title);
    }
    let action_btn = user_action_btn(&state, &headers).await;
    let helper_js = shared_image_picker_script();

    let albums = content_db::list_all_albums(&state.content_pool).await;
    let album_options: String = if albums.is_empty() {
        r####"<option value="">暂无已有相册，请先创建新相册</option>"####.to_string()
    } else {
        albums
            .iter()
            .map(|a| {
                format!(
                    r####"<option value="{}">{}（当前 {} 张）</option>"####,
                    a.id,
                    escape_html(&a.album_name),
                    a.image_count
                )
            })
            .collect()
    };

    let body = format!(
        r####"
        <div class="subpage-header">
          <a href="/albums" class="back-link">← 取消并返回</a>
          <h2 style="font-size:18px;font-weight:700;">相册管理</h2>
          <span style="width:72px;"></span>
        </div>

        <section class="m3-card" style="padding:24px;">
          <div class="m3-segmented-track">
            <button type="button" id="tabNewAlbum" class="m3-seg-btn active">新建相册</button>
            <button type="button" id="tabAppendAlbum" class="m3-seg-btn">给已有相册加图</button>
          </div>

          <!-- 模式一：新建相册 -->
          <div id="paneNewAlbum">
            <div class="m3-field">
              <label>新相册名称</label>
              <input id="newAlbumName" class="m3-input" style="padding-right:16px;" type="text" placeholder="例如：2026 冬日胶片">
            </div>
            <div class="m3-field">
              <label>相册简介</label>
              <textarea id="newAlbumDesc" rows="3" placeholder="写几句关于这组照片的故事或拍摄地点..." style="width:100%;padding:12px;border-radius:14px;border:1px solid var(--md-sys-color-outline);background:var(--md-sys-color-surface);color:var(--md-sys-color-on-surface);font-size:14px;outline:none;"></textarea>
            </div>
            <div class="m3-field">
              <label>添加照片（支持多选）</label>
              <input id="newAlbumFiles" type="file" accept="image/*,video/*,.heic,.heif,.avif,.jxl,.mkv" multiple hidden>
              <div style="display:flex;flex-wrap:wrap;align-items:center;gap:12px;margin-top:4px;">
                <div id="newAlbumPreview" style="display:flex;flex-wrap:wrap;gap:10px;"></div>
                <button type="button" id="newAlbumAddBtn" class="circle-add-btn" title="添加照片">+</button>
              </div>
            </div>
            <button type="button" id="createAlbumBtn" class="m3-btn" style="width:100%;justify-content:center;margin-top:8px;">创建相册并上传</button>
          </div>

          <!-- 模式二：给已有相册追加照片 -->
          <div id="paneAppendAlbum" style="display:none;">
            <div class="m3-field">
              <label>选择目标相册</label>
              <select id="targetAlbumSelect" class="m3-input" style="padding-right:16px;">
                {album_options}
              </select>
            </div>
            <div class="m3-field">
              <label>追加照片（支持多选）</label>
              <input id="appendAlbumFiles" type="file" accept="image/*,video/*,.heic,.heif,.avif,.jxl,.mkv" multiple hidden>
              <div style="display:flex;flex-wrap:wrap;align-items:center;gap:12px;margin-top:4px;">
                <div id="appendAlbumPreview" style="display:flex;flex-wrap:wrap;gap:10px;"></div>
                <button type="button" id="appendAlbumAddBtn" class="circle-add-btn" title="追加照片">+</button>
              </div>
            </div>
            <button type="button" id="appendAlbumBtn" class="m3-btn" style="width:100%;justify-content:center;margin-top:8px;">上传并加入该相册</button>
          </div>
        </section>

        {helper_js}
        <script>
        (() => {{
          const newStore = createCircleImageStore('newAlbumAddBtn', 'newAlbumFiles', 'newAlbumPreview');
          const appendStore = createCircleImageStore('appendAlbumAddBtn', 'appendAlbumFiles', 'appendAlbumPreview');

          const tabNew = document.getElementById('tabNewAlbum');
          const tabApp = document.getElementById('tabAppendAlbum');
          const paneNew = document.getElementById('paneNewAlbum');
          const paneApp = document.getElementById('paneAppendAlbum');

          tabNew.onclick = () => {{
            tabNew.classList.add('active');
            tabApp.classList.remove('active');
            paneNew.style.display = 'block';
            paneApp.style.display = 'none';
          }};
          tabApp.onclick = () => {{
            tabApp.classList.add('active');
            tabNew.classList.remove('active');
            paneApp.style.display = 'block';
            paneNew.style.display = 'none';
          }};

          document.getElementById('createAlbumBtn').onclick = async function() {{
            const album_name = document.getElementById('newAlbumName').value.trim();
            const description = document.getElementById('newAlbumDesc').value.trim();
            if (!album_name) return alert('请输入相册名称');
            this.disabled = true;
            try {{
              const images = newStore.getBase64List();
              const res = await fetch('/api/owner/album', {{
                method: 'POST',
                headers: {{ 'Content-Type': 'application/json' }},
                body: JSON.stringify({{ album_name, description, images }})
              }});
              if (res.ok) {{
                window.location.href = '/albums';
              }} else {{
                alert(await res.text());
              }}
            }} finally {{
              this.disabled = false;
            }}
          }};

          document.getElementById('appendAlbumBtn').onclick = async function() {{
            const album_id = parseInt(document.getElementById('targetAlbumSelect').value, 10);
            if (!album_id) return alert('请选择目标相册');
            const images = appendStore.getBase64List();
            if (!images.length) return alert('请至少选择一张照片');
            this.disabled = true;
            try {{
              const res = await fetch('/api/owner/album/append', {{
                method: 'POST',
                headers: {{ 'Content-Type': 'application/json' }},
                body: JSON.stringify({{ album_id, images }})
              }});
              if (res.ok) {{
                window.location.href = '/albums';
              }} else {{
                alert(await res.text());
              }}
            }} finally {{
              this.disabled = false;
            }}
          }};
        }})();
        </script>
        "####
    );

    Html(m3_shell_with_context(
        &format!("相册管理 - {}", blog_title),
        blog_title,
        &action_btn,
        &body,
        PageShellContext::new("edit-albums", PageLayout::Editor),
        None,
    ))
}
