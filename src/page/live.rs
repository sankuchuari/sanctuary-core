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
            let preferred_mime = session.mse_mime();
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
                    <div id="liveNetInfo" style="font-size:12px;color:var(--md-sys-color-on-surface-variant);margin-top:4px;">正在检测公网线路（优先直连输出端 → 服务端 → 穿透）…</div>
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
                  const netInfoEl = document.getElementById('liveNetInfo');
                  const externalUrl = {stream_url_json};
                  const preferredMime = {preferred_mime_json};
                  const defaultUsername = {default_user_json};

                  let ws = null;
                  let pc = null;
                  let usingWebRtc = false;
                  let activeRoute = '';
                  let mediaSource = null;
                  let objectUrl = null;
                  let statusTimer = null;
                  let waitTimer = null;
                  let webrtcFallbackTimer = null;
                  let reconnectTimer = null;
                  let disposed = false;
                  let liveEnded = false;
                  let fetchAbortCtrl = null;
                  let gotMediaChunk = false;

                  function getFetchSignal() {{
                    if (!fetchAbortCtrl) fetchAbortCtrl = new AbortController();
                    return fetchAbortCtrl.signal;
                  }}
                  let gotPlayableMedia = false;
                  let sourceBuffer = null;
                  let queue = [];
                  let streamGen = 0;
                  let reconnecting = false;
                  let streamHasAudio = true;
                  let originRelayPort = 30087;
                  let lastNet = null;
                  const seenChatIds = new Set();

                  function routeLabel(r) {{
                    if (r === 'deck_direct') return '直连输出端';
                    if (r === 'server_direct') return '直连服务端';
                    if (r === 'server_frp') return '内网穿透';
                    if (r === 'origin_relay') return '源站穿透兜底';
                    return '';
                  }}

                  function fmtIpPair(v4, v6) {{
                    const parts = [];
                    if (v4) parts.push('v4 ' + v4);
                    if (v6) parts.push('v6 ' + v6);
                    return parts.length ? parts.join(' / ') : '未检测到公网';
                  }}

                  function renderNetInfo(net) {{
                    if (!netInfoEl || !net) return;
                    lastNet = net;
                    if (net.origin_relay_port) originRelayPort = net.origin_relay_port;
                    const cur = routeLabel(activeRoute) || (usingWebRtc ? '协商中' : '源站穿透兜底');
                    const deckStr = fmtIpPair(net.deck_ipv4, net.deck_ipv6) + (net.deck_direct_ready ? (' :' + (net.deck_direct_port || 8190)) : ' (未启用直连)');
                    const srvStr = fmtIpPair(net.server_ipv4, net.server_ipv6) + ' :' + (net.server_direct_port || 8189);
                    const frpStr = net.server_frp_configured ? (net.server_frp_addr || '已配置') : ('源站兜底 :' + originRelayPort);
                    netInfoEl.textContent = '线路：' + cur + ' ｜ 输出端：' + deckStr + ' ｜ 服务端：' + srvStr + ' ｜ 穿透：' + frpStr;
                  }}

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
                    if (!streamHasAudio) {{
                      muteBtn.textContent = '🔇 当前推流无音轨';
                      return;
                    }}
                    muteBtn.textContent = video.muted ? '🔇 开启声音' : '🔊 静音';
                  }}

                  function toggleMute() {{
                    if (!video) return;
                    video.muted = !video.muted;
                    if (!video.muted) video.volume = 1.0;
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
                    video.addEventListener('loadeddata', () => {{
                      gotPlayableMedia = true;
                      if (webrtcFallbackTimer) {{ clearTimeout(webrtcFallbackTimer); webrtcFallbackTimer = null; }}
                    }});
                    video.addEventListener('playing', () => {{
                      gotPlayableMedia = true;
                      if (webrtcFallbackTimer) {{ clearTimeout(webrtcFallbackTimer); webrtcFallbackTimer = null; }}
                      if (!disposed) {{
                        const rl = routeLabel(activeRoute);
                        if (usingWebRtc) {{
                          setStatus('LIVE · WebRTC ' + (rl || '超低延迟'), true);
                        }} else if (activeRoute === 'origin_relay') {{
                          setStatus('LIVE · 源站穿透兜底 (:' + originRelayPort + ')', true);
                        }} else {{
                          setStatus('LIVE · 正在播放', true);
                        }}
                      }}
                    }});
                    video.addEventListener('error', () => {{
                      if (disposed || liveEnded || externalUrl || reconnecting) return;
                      const code = video.error ? video.error.code : '?';
                      const msg = video.error && video.error.message ? (' ' + video.error.message.slice(0, 48)) : '';
                      setStatus('解码异常(' + code + ')' + msg, false);
                      scheduleReconnect();
                    }});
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
                    const key = msg.id
                      ? ('id:' + msg.id)
                      : ('ts:' + (msg.ts || 0) + '|' + (msg.username || '') + '|' + msg.content);
                    if (seenChatIds.has(key)) return;
                    seenChatIds.add(key);
                    if (seenChatIds.size > 300) {{
                      const first = seenChatIds.values().next().value;
                      seenChatIds.delete(first);
                    }}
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

                  function isInitHeader(bytes) {{
                    if (!bytes || bytes.length < 8) return false;
                    // fMP4: [size(4)][ftyp(4)]
                    if (bytes[4] === 0x66 && bytes[5] === 0x74 && bytes[6] === 0x79 && bytes[7] === 0x70) return true;
                    // WebM: [0x1A 0x45 0xDF 0xA3]
                    return bytes[0] === 0x1A && bytes[1] === 0x45 && bytes[2] === 0xDF && bytes[3] === 0xA3;
                  }}

                  function indexOfAscii(bytes, text) {{
                    if (!bytes || bytes.length < text.length) return -1;
                    for (let i = 0; i <= bytes.length - text.length; i++) {{
                      let ok = true;
                      for (let j = 0; j < text.length; j++) {{
                        if (bytes[i + j] !== text.charCodeAt(j)) {{ ok = false; break; }}
                      }}
                      if (ok) return i;
                    }}
                    return -1;
                  }}

                  function detectMimeFromInit(initBytes) {{
                    if (!window.MediaSource) return null;
                    const candidates = [];
                    const isMp4 = initBytes && initBytes.length >= 8
                      && initBytes[4] === 0x66 && initBytes[5] === 0x74
                      && initBytes[6] === 0x79 && initBytes[7] === 0x70;
                    if (isMp4) {{
                      const avccIdx = indexOfAscii(initBytes, 'avcC');
                      let avcCodec = null;
                      if (avccIdx !== -1 && avccIdx + 8 <= initBytes.length) {{
                        const p = initBytes[avccIdx + 5].toString(16).padStart(2, '0').toUpperCase();
                        const c = initBytes[avccIdx + 6].toString(16).padStart(2, '0').toUpperCase();
                        const l = initBytes[avccIdx + 7].toString(16).padStart(2, '0').toUpperCase();
                        avcCodec = 'avc1.' + p + c + l;
                      }} else if (indexOfAscii(initBytes, 'avc1') !== -1) {{
                        avcCodec = 'avc1.42C01F';
                      }}
                      const hasAac = indexOfAscii(initBytes, 'mp4a') !== -1;
                      if (avcCodec && hasAac) candidates.push('video/mp4; codecs="' + avcCodec + ', mp4a.40.2"');
                      else if (avcCodec) candidates.push('video/mp4; codecs="' + avcCodec + '"');
                      else if (hasAac) candidates.push('audio/mp4; codecs="mp4a.40.2"');
                      candidates.push(
                        'video/mp4; codecs="avc1.42C01F, mp4a.40.2"',
                        'video/mp4; codecs="avc1.42E01E, mp4a.40.2"',
                        'video/mp4; codecs="avc1.42C01F"',
                        'audio/mp4; codecs="mp4a.40.2"'
                      );
                    }} else {{
                      const hasVp8 = indexOfAscii(initBytes, 'V_VP8') !== -1;
                      const hasVp9 = indexOfAscii(initBytes, 'V_VP9') !== -1;
                      const hasOpus = indexOfAscii(initBytes, 'A_OPUS') !== -1;
                      if (hasVp8 && hasOpus) candidates.push('video/webm; codecs="vp8, opus"');
                      else if (hasVp9 && hasOpus) candidates.push('video/webm; codecs="vp9, opus"');
                      else if (hasVp8) candidates.push('video/webm; codecs="vp8"');
                      else if (hasVp9) candidates.push('video/webm; codecs="vp9"');
                      else if (hasOpus) candidates.push('audio/webm; codecs="opus"');
                      candidates.push(
                        'video/webm; codecs="vp8, opus"',
                        'video/webm; codecs="vp8"',
                        'audio/webm; codecs="opus"',
                        'video/webm'
                      );
                    }}
                    if (preferredMime) candidates.push(preferredMime);
                    return candidates.find((m) => MediaSource.isTypeSupported(m)) || null;
                  }}

                  function tearDownStream() {{
                    streamGen++;
                    usingWebRtc = false;
                    gotMediaChunk = false;
                    gotPlayableMedia = false;
                    if (fetchAbortCtrl) {{
                      try {{ fetchAbortCtrl.abort(); }} catch (_) {{}}
                      fetchAbortCtrl = null;
                    }}
                    if (waitTimer) {{ clearTimeout(waitTimer); waitTimer = null; }}
                    if (webrtcFallbackTimer) {{ clearTimeout(webrtcFallbackTimer); webrtcFallbackTimer = null; }}
                    if (pc) {{
                      try {{
                        pc.ontrack = null;
                        pc.oniceconnectionstatechange = null;
                        pc.close();
                      }} catch (_) {{}}
                      pc = null;
                    }}
                    if (ws) {{
                      try {{ ws.onopen = null; ws.onmessage = null; ws.onclose = null; ws.close(); }} catch (_) {{}}
                      ws = null;
                    }}
                    sourceBuffer = null;
                    mediaSource = null;
                    queue = [];
                    if (video) {{
                      try {{
                        video.pause();
                        video.srcObject = null;
                        video.removeAttribute('src');
                        video.load();
                      }} catch (_) {{}}
                    }}
                    if (objectUrl) {{
                      try {{ URL.revokeObjectURL(objectUrl); }} catch (_) {{}}
                      objectUrl = null;
                    }}
                  }}

                  function markLiveEnded() {{
                    if (liveEnded) return;
                    liveEnded = true;
                    if (statusTimer) {{ clearInterval(statusTimer); statusTimer = null; }}
                    if (reconnectTimer) {{ clearTimeout(reconnectTimer); reconnectTimer = null; }}
                    reconnecting = false;
                    tearDownStream();
                    setStatus('主播已结束本次直播', false);
                  }}

                  function scheduleReconnect() {{
                    if (disposed || liveEnded || reconnectTimer) return;
                    reconnecting = true;
                    reconnectTimer = setTimeout(() => {{
                      reconnectTimer = null;
                      reconnecting = false;
                      if (!disposed && !liveEnded) connectStream();
                    }}, 2500);
                  }}

                  function flushQueue(gen) {{
                    if (disposed || reconnecting || gen !== streamGen) return;
                    if (!mediaSource || mediaSource.readyState !== 'open') return;
                    if (!sourceBuffer || sourceBuffer.updating || queue.length === 0) return;
                    const chunk = queue.shift();
                    try {{
                      sourceBuffer.appendBuffer(chunk);
                    }} catch (err) {{
                      if (err && err.name === 'QuotaExceededError') {{
                        queue.unshift(chunk);
                        try {{
                          if (video.buffered && video.buffered.length > 0) {{
                            const end = video.buffered.end(video.buffered.length - 1);
                            sourceBuffer.remove(0, Math.max(0, end - 6));
                            return;
                          }}
                        }} catch (_) {{}}
                      }}
                      const reason = err && err.name ? err.name : 'Error';
                      setStatus('缓冲异常(' + reason + ')，重连中…', false);
                      scheduleReconnect();
                    }}
                  }}

                  function initMseWithHeader(gen, initBytes) {{
                    const chosenMime = detectMimeFromInit(initBytes);
                    if (!chosenMime) {{
                      setStatus('当前浏览器不支持内置 MSE 实时解码', false);
                      return;
                    }}
                    streamHasAudio = chosenMime.includes('mp4a') || chosenMime.includes('opus');
                    syncMuteUi();
                    const ms = new MediaSource();
                    mediaSource = ms;
                    objectUrl = URL.createObjectURL(ms);
                    video.src = objectUrl;
                    video.preservesPitch = true;
                    video.webkitPreservesPitch = true;
                    let jumpedInitial = false;
                    ms.addEventListener('sourceopen', () => {{
                      if (disposed || reconnecting || gen !== streamGen || ms.readyState !== 'open') return;
                      try {{
                        sourceBuffer = ms.addSourceBuffer(chosenMime);
                        sourceBuffer.addEventListener('error', () => {{
                          setTimeout(() => {{
                            if (!disposed && gen === streamGen && !reconnecting) {{
                              const detail = video && video.error
                                ? ('code ' + video.error.code + (video.error.message ? ' ' + video.error.message.slice(0, 42) : ''))
                                : 'SourceBuffer';
                              setStatus('解码错误(' + detail + ')，重连中…', false);
                              scheduleReconnect();
                            }}
                          }}, 80);
                        }});
                        sourceBuffer.addEventListener('updateend', () => {{
                          if (disposed || reconnecting || gen !== streamGen || !sourceBuffer) return;
                          if (!mediaSource || mediaSource.readyState !== 'open') return;
                          try {{
                            if (video.buffered && video.buffered.length > 0) {{
                              const last = video.buffered.length - 1;
                              const start = video.buffered.start(last);
                              const end = video.buffered.end(last);
                              const lag = end - video.currentTime;
                              if (!jumpedInitial) {{
                                if (end - start >= 0.08 || lag >= 0.08) {{
                                  jumpedInitial = true;
                                  video.currentTime = Math.max(start, end - 0.10);
                                  if (video.playbackRate !== 1.0) video.playbackRate = 1.0;
                                }}
                              }} else if (video.currentTime < start || lag > 0.90) {{
                                video.currentTime = Math.max(start, end - 0.12);
                                if (video.playbackRate !== 1.0) video.playbackRate = 1.0;
                              }} else if (lag > 0.32) {{
                                if (video.playbackRate !== 1.12) video.playbackRate = 1.12;
                              }} else if (lag > 0.18) {{
                                if (video.playbackRate !== 1.04) video.playbackRate = 1.04;
                              }} else if (lag <= 0.13 && video.playbackRate !== 1.0) {{
                                video.playbackRate = 1.0;
                              }}
                              if (video.paused && jumpedInitial) video.play().catch(() => {{}});
                              if (!sourceBuffer.updating && end - start > 15) {{
                                sourceBuffer.remove(0, end - 8);
                                return;
                              }}
                            }}
                          }} catch (_) {{}}
                          flushQueue(gen);
                        }});
                        flushQueue(gen);
                      }} catch (e) {{
                        setStatus('初始化解码器失败(' + (e && e.name ? e.name : '?') + ')', false);
                      }}
                    }});
                  }}

                  function openChatWs(gen) {{
                    const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
                    ws = new WebSocket(proto + '//' + location.host + '/ws/live?mode=chat');
                    ws.onmessage = (ev) => {{
                      if (disposed || liveEnded || gen !== streamGen) return;
                      if (typeof ev.data === 'string') {{
                        try {{
                          const parsed = JSON.parse(ev.data);
                          if (parsed && parsed.type === 'live_ended') {{
                            markLiveEnded();
                            return;
                          }}
                          appendChat(parsed);
                        }} catch (_) {{}}
                      }}
                    }};
                    ws.onclose = () => {{
                      if (!disposed && !liveEnded && gen === streamGen && !reconnecting) {{
                        setTimeout(() => {{
                          if (!disposed && !liveEnded && gen === streamGen && (!ws || ws.readyState === WebSocket.CLOSED)) {{
                            openChatWs(gen);
                          }}
                        }}, 2000);
                      }}
                    }};
                  }}

                  function connectMseStream(routeId) {{
                    tearDownStream();
                    const gen = streamGen;
                    activeRoute = routeId || 'origin_relay';
                    if (lastNet) renderNetInfo(lastNet);
                    gotMediaChunk = false;
                    let mseStarted = false;

                    const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
                    ws = new WebSocket(proto + '//' + location.host + '/ws/live');
                    ws.binaryType = 'arraybuffer';

                    ws.onopen = () => {{
                      if (disposed || liveEnded || gen !== streamGen) return;
                      setStatus(activeRoute === 'origin_relay' ? ('正在连接源站穿透兜底 (:' + originRelayPort + ')…') : '等待主播推流画面…', true);
                      waitTimer = setTimeout(async () => {{
                        if (!disposed && !liveEnded && gen === streamGen && !gotMediaChunk) {{
                          let detail = lastNet && lastNet.origin_relay_status ? lastNet.origin_relay_status : '';
                          try {{
                            const r = await fetch('/api/live/status', {{ cache: 'no-store', signal: getFetchSignal() }});
                            if (r.ok) {{
                              const d = await r.json();
                              if (d && d.active === false) {{
                                markLiveEnded();
                                return;
                              }}
                              if (d && d.network) {{
                                renderNetInfo(d.network);
                                if (d.network.origin_relay_status) detail = d.network.origin_relay_status;
                              }}
                            }}
                          }} catch (_) {{}}
                          if (!disposed && !liveEnded && gen === streamGen && !gotMediaChunk) {{
                            setStatus(detail ? ('暂未收到音视频流（源站兜底：' + detail + '）') : '暂未收到音视频流（请检查推流端权限或服务端 ffmpeg）', false);
                          }}
                        }}
                      }}, 8000);
                    }};

                    ws.onmessage = (ev) => {{
                      if (disposed || liveEnded || gen !== streamGen) return;
                      if (ev.data instanceof ArrayBuffer) {{
                        const bytes = new Uint8Array(ev.data);
                        if (!mseStarted) {{
                          if (!isInitHeader(bytes)) return;
                          mseStarted = true;
                          gotMediaChunk = true;
                          setStatus('LIVE · 正在缓冲首帧…', true);
                          queue.push(bytes);
                          initMseWithHeader(gen, bytes);
                          return;
                        }}
                        queue.push(bytes);
                        if (queue.length > 24) queue.splice(0, queue.length - 12);
                        flushQueue(gen);
                      }} else if (typeof ev.data === 'string') {{
                        try {{
                          const parsed = JSON.parse(ev.data);
                          if (parsed && parsed.type === 'live_ended') {{
                            markLiveEnded();
                            return;
                          }}
                          appendChat(parsed);
                        }} catch (_) {{}}
                      }}
                    }};

                    ws.onclose = () => {{
                      if (!disposed && !liveEnded && gen === streamGen && !reconnecting) {{
                        setStatus('直播信号已断开，尝试重连…', false);
                        scheduleReconnect();
                      }}
                    }};
                  }}

                  async function tryWebRtcRoute(gen, route) {{
                    setStatus('正在尝试 ' + route.label + '…', true);
                    const peer = new RTCPeerConnection({{ iceServers: [] }});
                    let settled = false;
                    let timer = null;
                    const closePeer = () => {{
                      if (timer) {{ clearTimeout(timer); timer = null; }}
                      try {{ peer.ontrack = null; peer.oniceconnectionstatechange = null; peer.close(); }} catch (_) {{}}
                    }};

                    try {{
                      peer.addTransceiver('video', {{ direction: 'recvonly' }});
                      peer.addTransceiver('audio', {{ direction: 'recvonly' }});

                      const remoteStream = new MediaStream();
                      let gotTrack = false;
                      peer.ontrack = (ev) => {{
                        if (disposed || gen !== streamGen) return;
                        gotTrack = true;
                        if (ev.receiver) {{
                          try {{
                            if ('playoutDelayHint' in ev.receiver) ev.receiver.playoutDelayHint = 0;
                            if ('jitterBufferTarget' in ev.receiver) ev.receiver.jitterBufferTarget = 0;
                          }} catch (_) {{}}
                        }}
                        if (!remoteStream.getTracks().includes(ev.track)) {{
                          remoteStream.addTrack(ev.track);
                        }}
                        ev.track.onunmute = () => {{
                          if (!disposed && gen === streamGen) video.play().catch(() => {{}});
                        }};
                        if (video.srcObject !== remoteStream) video.srcObject = remoteStream;
                        video.play().catch(() => {{}});
                      }};

                      const offer = await peer.createOffer();
                      await peer.setLocalDescription(offer);
                      await new Promise((resolve) => {{
                        if (peer.iceGatheringState === 'complete') return resolve();
                        const done = () => {{
                          peer.removeEventListener('icegatheringstatechange', onState);
                          clearTimeout(t);
                          resolve();
                        }};
                        const onState = () => {{ if (peer.iceGatheringState === 'complete') done(); }};
                        const t = setTimeout(done, 450);
                        peer.addEventListener('icegatheringstatechange', onState);
                      }});

                      if (disposed || liveEnded || gen !== streamGen) {{ closePeer(); return {{ ok: false, aborted: true }}; }}

                      const resp = await fetch('/api/live/whep', {{
                        method: 'POST',
                        headers: {{ 'Content-Type': 'application/json' }},
                        body: JSON.stringify({{ sdp: peer.localDescription.sdp, route: route.id }}),
                        signal: getFetchSignal()
                      }});
                      if (resp.status === 404) {{
                        closePeer();
                        markLiveEnded();
                        return {{ ok: false, aborted: true }};
                      }}
                      if (!resp.ok) {{
                        let detail = '';
                        try {{ const j = await resp.json(); if (j && j.error) detail = ':' + String(j.error).slice(0, 32); }} catch (_) {{}}
                        closePeer();
                        return {{ ok: false, reason: 'HTTP ' + resp.status + detail }};
                      }}
                      const ans = await resp.json();
                      if (!ans || !ans.sdp) {{
                        closePeer();
                        return {{ ok: false, reason: 'Empty SDP' }};
                      }}
                      if (disposed || gen !== streamGen) {{ closePeer(); return {{ ok: false, aborted: true }}; }}

                      await peer.setRemoteDescription({{ type: 'answer', sdp: ans.sdp }});

                      const ok = await new Promise((resolve) => {{
                        const finish = (val) => {{
                          if (settled) return;
                          settled = true;
                          if (timer) {{ clearTimeout(timer); timer = null; }}
                          resolve(val);
                        }};
                        const onState = () => {{
                          if (disposed || gen !== streamGen) return finish(false);
                          const st = peer.iceConnectionState;
                          if (st === 'connected' || st === 'completed') {{
                            finish(true);
                          }} else if (st === 'failed' || st === 'closed') {{
                            finish(false);
                          }}
                        }};
                        peer.oniceconnectionstatechange = onState;
                        onState();
                        timer = setTimeout(() => finish(false), route.timeoutMs);
                      }});

                      if (!ok || disposed || gen !== streamGen) {{
                        const lastIce = peer.iceConnectionState;
                        closePeer();
                        return {{ ok: false, reason: 'ICE ' + lastIce }};
                      }}

                      pc = peer;
                      activeRoute = route.id;
                      if (!gotTrack) {{ video.srcObject = remoteStream; }}
                      peer.oniceconnectionstatechange = () => {{
                        if (disposed || liveEnded || gen !== streamGen || reconnecting) return;
                        const st = peer.iceConnectionState;
                        if (st === 'connected' || st === 'completed') {{
                          if (!gotPlayableMedia) {{
                            setStatus('LIVE · WebRTC ' + route.label + ' 已连通，等待首帧…', true);
                          }}
                        }} else if (st === 'failed' || st === 'disconnected' || st === 'closed') {{
                          setStatus(route.label + ' 断开，正在重选线路…', false);
                          scheduleReconnect();
                        }}
                      }};
                      setStatus('LIVE · WebRTC ' + route.label + (gotPlayableMedia ? '' : ' 已连通，等待首帧…'), true);
                      return {{ ok: true }};
                    }} catch (err) {{
                      closePeer();
                      return {{ ok: false, reason: err && err.message ? err.message : String(err || 'err') }};
                    }}
                  }}

                  async function connectWebRtcStream() {{
                    tearDownStream();
                    const gen = streamGen;
                    usingWebRtc = true;
                    activeRoute = '';
                    streamHasAudio = true;
                    syncMuteUi();
                    openChatWs(gen);

                    let statusData = null;
                    try {{
                      const r = await fetch('/api/live/status', {{ cache: 'no-store', signal: getFetchSignal() }});
                      if (r.ok) statusData = await r.json();
                    }} catch (_) {{}}
                    if (disposed || liveEnded || gen !== streamGen) return;
                    if (statusData && statusData.active === false) {{
                      markLiveEnded();
                      return;
                    }}

                    const net = (statusData && statusData.network) || {{}};
                    renderNetInfo(net);

                    const h = (location.hostname || '').toLowerCase();
                    const isLan = h === 'localhost' || h === '127.0.0.1' || h === '[::1]' || h === '::1'
                      || h.startsWith('192.168.') || h.startsWith('10.') || h.endsWith('.local')
                      || /^172\.(1[6-9]|2\d|3[01])\./.test(h);
                    const hasDeckPublic = !!(net.deck_ipv4 || net.deck_ipv6);
                    const hasServerPublic = !!(net.server_ipv4 || net.server_ipv6);

                    const routes = [];
                    if (net.deck_direct_ready && (isLan || hasDeckPublic)) {{
                      routes.push({{ id: 'deck_direct', label: '直连输出端', timeoutMs: 3000 }});
                    }}
                    if (isLan || hasServerPublic) {{
                      routes.push({{ id: 'server_direct', label: '直连服务端', timeoutMs: 3000 }});
                    }}
                    if (net.server_frp_configured) {{
                      routes.push({{ id: 'server_frp', label: '内网穿透', timeoutMs: 6500 }});
                    }}

                    const tried = [];
                    for (const route of routes) {{
                      if (disposed || liveEnded || gen !== streamGen) return;
                      const res = await tryWebRtcRoute(gen, route);
                      if (res.aborted || liveEnded) return;
                      if (res.ok) {{
                        renderNetInfo(net);
                        return;
                      }}
                      tried.push(route.label + ':' + (res.reason || '超时'));
                    }}

                    if (disposed || liveEnded || gen !== streamGen) return;
                    if (window.MediaSource) {{
                      connectMseStream('origin_relay');
                      return;
                    }}
                    setStatus('线路未连通(' + (tried.length ? tried.join(' → ') : '无可用公网/穿透路由') + ')，重试中…', false);
                    scheduleReconnect();
                  }}

                  function connectStream() {{
                    if (externalUrl) {{
                      tearDownStream();
                      const gen = streamGen;
                      video.src = externalUrl;
                      video.play().catch(() => {{}});
                      setStatus('LIVE · 外部直播流', true);
                      openChatWs(gen);
                      return;
                    }}
                    if (window.RTCPeerConnection) {{
                      connectWebRtcStream();
                    }} else {{
                      connectMseStream();
                    }}
                  }}

                  connectStream();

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
                    if (disposed || liveEnded) return;
                    try {{
                      const r = await fetch('/api/live/status', {{ cache: 'no-store', signal: getFetchSignal() }});
                      if (!r.ok) return;
                      const d = await r.json();
                      if (viewersEl && typeof d.viewers === 'number') {{
                        viewersEl.textContent = String(d.viewers);
                      }}
                      if (d.network) {{
                        renderNetInfo(d.network);
                        if (activeRoute === 'origin_relay' && !gotMediaChunk && d.network.origin_relay_status && d.active) {{
                          setStatus('源站穿透兜底 (:' + originRelayPort + ')：' + d.network.origin_relay_status, true);
                        }}
                      }}
                      if (!d.active) {{
                        markLiveEnded();
                      }}
                    }} catch (_) {{}}
                  }}, 6000);

                  const cleanup = () => {{
                    disposed = true;
                    if (statusTimer) {{ clearInterval(statusTimer); statusTimer = null; }}
                    if (reconnectTimer) {{ clearTimeout(reconnectTimer); reconnectTimer = null; }}
                    tearDownStream();
                  }};
                  window.__pjaxBeforeNavigate = cleanup;
                  window.__pjaxCleanup = cleanup;
                  window.addEventListener('pagehide', cleanup, {{ once: true }});
                }})();
                </script>
                "#,
                viewers = viewers,
                owner_name = escape_html(owner_name),
                title = escape_html(&session.title),
                stream_url_json = serde_json::to_string(&stream_url).unwrap_or_else(|_| "\"\"".into()),
                preferred_mime_json = serde_json::to_string(preferred_mime).unwrap_or_else(|_| "\"\"".into()),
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
