//! 实时直播观看页（`/live`）。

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

/// 7. 直播间页面 `/live`
pub async fn live_page(State(state): State<AppState>, headers: HeaderMap) -> Html<String> {
    let zone = load_zone_setting().await;
    let blog_title = zone.display_blog_name();
    let owner_name = zone.display_owner_name();
    let action_btn = user_action_btn(&state, &headers).await;

    let session_opt: Option<LiveSession> = state.live.current.read().await.clone();
    let viewers = state.live.viewer_count();

    let body = match session_opt {
        Some(session) => {
            let stream_url = session.stream_url.unwrap_or_default();
            format!(
                r#"
                <div class="subpage-header">
                  <a href="/" class="back-link">← 返回主页</a>
                  <span style="font-size:13px;color:var(--md-sys-color-on-surface-variant);">
                    <span class="live-dot"></span>{viewers} 人正在观看
                  </span>
                </div>

                <section class="m3-card" style="padding:16px;">
                  <div style="margin-bottom:12px;">
                    <div style="font-size:12px;font-weight:700;color:var(--md-sys-color-primary);margin-bottom:4px;">
                      {owner_name} 的直播间
                    </div>
                    <h2 style="font-size:18px;font-weight:700;">{title}</h2>
                  </div>

                  <div style="position:relative;width:100%;aspect-ratio:16/9;background:#111310;border-radius:16px;overflow:hidden;">
                    <video id="liveVideo" controls autoplay muted playsinline style="width:100%;height:100%;object-fit:contain;"></video>
                    <div id="streamStatus" style="position:absolute;left:12px;bottom:12px;padding:4px 10px;border-radius:999px;background:rgba(0,0,0,0.65);color:#fff;font-size:12px;">
                      正在连接画面流...
                    </div>
                  </div>
                </section>

                <script>
                (() => {{
                  const video = document.getElementById('liveVideo');
                  const statusEl = document.getElementById('streamStatus');
                  const externalUrl = {stream_url_json};

                  if (externalUrl) {{
                    video.src = externalUrl;
                    video.play().catch(() => {{}});
                    statusEl.textContent = '已连接外部直播流';
                    return;
                  }}

                  const proto = location.protocol === 'https:' ? 'wss://' : 'ws://';
                  const ws = new WebSocket(proto + location.host + '/ws/live');
                  ws.binaryType = 'arraybuffer';

                  const mime = 'video/webm; codecs="vp8, opus"';
                  if (!window.MediaSource || !MediaSource.isTypeSupported(mime)) {{
                    statusEl.textContent = '当前浏览器不支持内置 MSE 实时流解码';
                    return;
                  }}

                  const ms = new MediaSource();
                  video.src = URL.createObjectURL(ms);
                  const queue = [];
                  let sourceBuffer = null;

                  function flushQueue() {{
                    if (sourceBuffer && !sourceBuffer.updating && queue.length > 0) {{
                      sourceBuffer.appendBuffer(queue.shift());
                    }}
                  }}

                  ms.addEventListener('sourceopen', () => {{
                    sourceBuffer = ms.addSourceBuffer(mime);
                    sourceBuffer.mode = 'sequence';
                    sourceBuffer.addEventListener('updateend', flushQueue);
                  }});

                  ws.onopen = () => {{
                    statusEl.textContent = 'LIVE · 实时传输中（点击播放器可取消静音）';
                    video.play().catch(() => {{}});
                  }};

                  ws.onmessage = (ev) => {{
                    if (ev.data instanceof ArrayBuffer) {{
                      queue.push(new Uint8Array(ev.data));
                      flushQueue();
                    }}
                  }};

                  ws.onclose = () => {{
                    statusEl.textContent = '直播信号已断开';
                  }};
                }})();
                </script>
                "#,
                viewers = viewers,
                owner_name = escape_html(owner_name),
                title = escape_html(&session.title),
                stream_url_json = serde_json::to_string(&stream_url).unwrap_or_else(|_| "\"\"".into()),
            )
        }
        None => format!(
            r#"
            <div class="subpage-header">
              <a href="/" class="back-link">← 返回主页</a>
            </div>
            <section class="m3-card empty-meteor" style="padding:64px 20px;">
              {owner_name} 当前没有在直播，去看看其他动态吧～✨
            </section>
            "#,
            owner_name = escape_html(owner_name)
        ),
    };

    Html(m3_shell(
        &format!("直播间 - {}", blog_title),
        blog_title,
        &action_btn,
        &body,
    ))
}
