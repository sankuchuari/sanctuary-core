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

                  <div id="liveStage" class="live-room-stage">
                    <video id="liveVideo" autoplay muted playsinline></video>
                    <div class="live-preview-topbar">
                      <span class="live-preview-tag" id="streamStatus"><span class="live-dot" style="width:6px;height:6px;margin-right:0;"></span>正在连接画面流…</span>
                      <button type="button" id="liveMuteBtn" class="live-ctrl-btn" aria-label="切换声音">🔇 开启声音</button>
                    </div>
                    <div class="live-room-controls-bottom">
                      <button type="button" id="livePipBtn" class="live-ctrl-btn" aria-label="画中画" style="display:none;">画中画</button>
                      <button type="button" id="liveFullscreenBtn" class="live-ctrl-btn" aria-label="全屏">⛶ 全屏</button>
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
                  const stage = document.getElementById('liveStage');
                  const video = document.getElementById('liveVideo');
                  const statusEl = document.getElementById('streamStatus');
                  const muteBtn = document.getElementById('liveMuteBtn');
                  const pipBtn = document.getElementById('livePipBtn');
                  const fullscreenBtn = document.getElementById('liveFullscreenBtn');
                  const chatList = document.getElementById('liveChatList');
                  const chatForm = document.getElementById('liveChatForm');
                  const chatInput = document.getElementById('liveChatInput');
                  const viewersEl = document.getElementById('liveRoomViewers');
                  const externalUrl = {stream_url_json};
                  const defaultUsername = {default_user_json};

                  let ws = null;
                  let objectUrl = null;
                  let statusTimer = null;
                  let waitTimer = null;
                  let disposed = false;
                  let gotMediaChunk = false;

                  function setStatus(text, isLive) {{
                    if (!statusEl) return;
                    statusEl.innerHTML = '';
                    const dot = document.createElement('span');
                    dot.className = 'live-dot';
                    dot.style.width = '6px';
                    dot.style.height = '6px';
                    dot.style.marginRight = '0';
                    if (isLive === false) dot.style.background = '#9ca3af';
                    statusEl.appendChild(dot);
                    statusEl.appendChild(document.createTextNode(text));
                  }}

                  function syncMuteUi() {{
                    if (!muteBtn || !video) return;
                    muteBtn.textContent = video.muted ? '🔇 开启声音' : '🔊 静音';
                  }}

                  function toggleMute() {{
                    if (!video) return;
                    video.muted = !video.muted;
                    video.play().catch(() => {{}});
                    syncMuteUi();
                  }}

                  if (muteBtn) {{
                    muteBtn.addEventListener('click', (e) => {{
                      e.stopPropagation();
                      toggleMute();
                    }});
                  }}
                  if (video) {{
                    video.addEventListener('click', () => toggleMute());
                  }}
                  if (pipBtn && video && document.pictureInPictureEnabled) {{
                    pipBtn.style.display = 'inline-flex';
                    pipBtn.addEventListener('click', async (e) => {{
                      e.stopPropagation();
                      try {{
                        if (document.pictureInPictureElement) {{
                          await document.exitPictureInPicture();
                        }} else {{
                          await video.requestPictureInPicture();
                        }}
                      }} catch (_) {{}}
                    }});
                  }}
                  if (fullscreenBtn && stage) {{
                    fullscreenBtn.addEventListener('click', async (e) => {{
                      e.stopPropagation();
                      try {{
                        if (document.fullscreenElement) {{
                          await document.exitFullscreen();
                        }} else if (stage.requestFullscreen) {{
                          await stage.requestFullscreen();
                        }} else if (video && video.webkitEnterFullscreen) {{
                          video.webkitEnterFullscreen();
                        }}
                      }} catch (_) {{}}
                    }});
                  }}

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
                    setStatus('LIVE · 外部直播流', true);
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
                      setStatus('当前浏览器不支持内置 MSE 实时解码', false);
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
                                if (video.paused) video.play().catch(() => {{}});
                              }}
                            }} catch (_) {{}}
                            flushQueue();
                          }});
                          flushQueue();
                        }} catch (_) {{
                          setStatus('初始化实时流解码器失败', false);
                        }}
                      }});
                    }}
                  }}

                  ws.onopen = () => {{
                    if (!externalUrl) {{
                      setStatus('等待主播推流画面…', true);
                      waitTimer = setTimeout(() => {{
                        if (!disposed && !gotMediaChunk) {{
                          setStatus('暂未收到音视频流（请检查推流端权限或 ffmpeg）', false);
                        }}
                      }}, 4500);
                    }}
                    video.play().catch(() => {{}});
                  }};

                  ws.onmessage = (ev) => {{
                    if (ev.data instanceof ArrayBuffer) {{
                      if (!externalUrl) {{
                        if (!gotMediaChunk) {{
                          gotMediaChunk = true;
                          setStatus('LIVE · 实时传输中', true);
                        }}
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
                    if (!disposed) setStatus('直播信号已断开', false);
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
                        setStatus('主播已结束本次直播', false);
                      }}
                    }} catch (_) {{}}
                  }}, 6000);

                  const cleanup = () => {{
                    disposed = true;
                    if (statusTimer) {{ clearInterval(statusTimer); statusTimer = null; }}
                    if (waitTimer) {{ clearTimeout(waitTimer); waitTimer = null; }}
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
