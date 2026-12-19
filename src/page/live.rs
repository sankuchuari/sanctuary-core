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
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    let current_user = db::get_user_by_cookie(&state.pool, cookie).await;
    let default_chat_user = current_user
        .as_ref()
        .map(|u| u.username.clone())
        .unwrap_or_else(|| "访客".to_string());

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
                    <span class="live-dot"></span><span id="liveRoomViewers">{viewers}</span> 人正在观看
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
                    <div id="streamStatus" style="position:absolute;left:12px;bottom:12px;padding:4px 10px;border-radius:999px;background:rgba(0,0,0,0.65);color:#fff;font-size:12px;pointer-events:none;">
                      正在连接画面流...
                    </div>
                  </div>

                  <div class="live-chat-panel">
                    <div style="font-size:13px;font-weight:600;color:var(--md-sys-color-on-surface-variant);">实时互动评论</div>
                    <div id="liveChatList" class="live-chat-list">
                      <div id="liveChatEmpty" style="font-size:13px;color:var(--md-sys-color-on-surface-variant);text-align:center;padding:14px 0;">暂无评论，发一条弹幕和 {owner_name} 互动吧～</div>
                    </div>
                    <form id="liveChatForm" class="live-chat-form">
                      <input id="liveChatInput" class="live-chat-input" type="text" maxlength="300" placeholder="说点什么，实时推送到博主直播小窗…" autocomplete="off">
                      <button type="submit" class="m3-btn" style="height:40px;padding:0 18px;flex-shrink:0;">发送</button>
                    </form>
                  </div>
                </section>

                <script>
                (() => {{
                  const video = document.getElementById('liveVideo');
                  const statusEl = document.getElementById('streamStatus');
                  const chatList = document.getElementById('liveChatList');
                  const chatForm = document.getElementById('liveChatForm');
                  const chatInput = document.getElementById('liveChatInput');
                  const viewersEl = document.getElementById('liveRoomViewers');
                  const externalUrl = {stream_url_json};
                  const defaultUsername = {default_user_json};

                  let ws = null;
                  let objectUrl = null;
                  let statusTimer = null;
                  let disposed = false;

                  function appendChat(msg) {{
                    if (!chatList || !msg || !msg.content) return;
                    const empty = document.getElementById('liveChatEmpty');
                    if (empty) empty.remove();
                    const row = document.createElement('div');
                    row.className = 'live-chat-row';
                    const u = document.createElement('span');
                    u.className = 'live-chat-user';
                    u.textContent = (msg.username || '匿名观众') + '：';
                    const c = document.createElement('span');
                    c.textContent = msg.content;
                    row.appendChild(u);
                    row.appendChild(c);
                    chatList.appendChild(row);
                    while (chatList.children.length > 120) {{
                      chatList.removeChild(chatList.firstChild);
                    }}
                    chatList.scrollTop = chatList.scrollHeight;
                  }}

                  const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
                  ws = new WebSocket(proto + '//' + location.host + '/ws/live');
                  ws.binaryType = 'arraybuffer';

                  let sourceBuffer = null;
                  const queue = [];

                  function flushQueue() {{
                    if (!sourceBuffer || sourceBuffer.updating || queue.length === 0) return;
                    try {{
                      sourceBuffer.appendBuffer(queue.shift());
                    }} catch (_) {{
                      queue.length = 0;
                    }}
                  }}

                  if (externalUrl) {{
                    video.src = externalUrl;
                    video.play().catch(() => {{}});
                    statusEl.textContent = '已连接外部直播流';
                  }} else {{
                    const mimes = [
                      'video/webm; codecs="vp8, opus"',
                      'video/webm; codecs="vp8"',
                      'video/webm'
                    ];
                    const chosenMime = window.MediaSource
                      ? mimes.find((m) => MediaSource.isTypeSupported(m))
                      : null;
                    if (!chosenMime) {{
                      statusEl.textContent = '当前浏览器不支持内置 MSE 实时流解码';
                    }} else {{
                      const ms = new MediaSource();
                      objectUrl = URL.createObjectURL(ms);
                      video.src = objectUrl;
                      ms.addEventListener('sourceopen', () => {{
                        if (disposed) return;
                        try {{
                          sourceBuffer = ms.addSourceBuffer(chosenMime);
                          sourceBuffer.mode = 'sequence';
                          sourceBuffer.addEventListener('updateend', () => {{
                            try {{
                              if (video.buffered && video.buffered.length > 0) {{
                                const end = video.buffered.end(video.buffered.length - 1);
                                if (end - video.currentTime > 3.5) {{
                                  video.currentTime = Math.max(0, end - 0.6);
                                }}
                              }}
                            }} catch (_) {{}}
                            flushQueue();
                          }});
                          flushQueue();
                        }} catch (_) {{
                          statusEl.textContent = '初始化实时流解码器失败';
                        }}
                      }});
                    }}
                  }}

                  ws.onopen = () => {{
                    if (!externalUrl) {{
                      statusEl.textContent = 'LIVE · 实时传输中（点击播放器可取消静音）';
                    }}
                    video.play().catch(() => {{}});
                  }};

                  ws.onmessage = (ev) => {{
                    if (ev.data instanceof ArrayBuffer) {{
                      if (!externalUrl) {{
                        queue.push(new Uint8Array(ev.data));
                        if (queue.length > 24) queue.splice(0, queue.length - 12);
                        flushQueue();
                      }}
                    }} else if (typeof ev.data === 'string') {{
                      try {{
                        appendChat(JSON.parse(ev.data));
                      }} catch (_) {{}}
                    }}
                  }};

                  ws.onclose = () => {{
                    if (!disposed) statusEl.textContent = '直播信号已断开';
                  }};

                  if (chatForm && chatInput) {{
                    chatForm.addEventListener('submit', async (e) => {{
                      e.preventDefault();
                      const content = chatInput.value.trim();
                      if (!content) return;
                      chatInput.value = '';
                      if (ws && ws.readyState === WebSocket.OPEN) {{
                        ws.send(JSON.stringify({{ username: defaultUsername, content }}));
                      }} else {{
                        try {{
                          await fetch('/api/live/chat', {{
                            method: 'POST',
                            headers: {{ 'Content-Type': 'application/json' }},
                            body: JSON.stringify({{ username: defaultUsername, content }})
                          }});
                        }} catch (_) {{}}
                      }}
                    }});
                  }}

                  statusTimer = setInterval(async () => {{
                    if (disposed) return;
                    try {{
                      const r = await fetch('/api/live/status', {{ cache: 'no-store' }});
                      if (!r.ok) return;
                      const d = await r.json();
                      if (viewersEl && typeof d.viewers === 'number') {{
                        viewersEl.textContent = String(d.viewers);
                      }}
                      if (!d.active) {{
                        statusEl.textContent = '主播已结束本次直播';
                      }}
                    }} catch (_) {{}}
                  }}, 6000);

                  const cleanup = () => {{
                    disposed = true;
                    if (statusTimer) {{ clearInterval(statusTimer); statusTimer = null; }}
                    if (ws) {{ try {{ ws.close(); }} catch (_) {{}} ws = null; }}
                    if (objectUrl) {{ try {{ URL.revokeObjectURL(objectUrl); }} catch (_) {{}} objectUrl = null; }}
                  }};
                  window.__pjaxCleanup = cleanup;
                  window.addEventListener('pagehide', cleanup, {{ once: true }});
                }})();
                </script>
                "#,
                viewers = viewers,
                owner_name = escape_html(owner_name),
                title = escape_html(&session.title),
                stream_url_json = serde_json::to_string(&stream_url).unwrap_or_else(|_| "\"\"".into()),
                default_user_json = serde_json::to_string(&default_chat_user).unwrap_or_else(|_| "\"访客\"".into()),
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
