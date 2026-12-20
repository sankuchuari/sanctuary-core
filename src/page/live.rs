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
                  <a href="/" class="live-back-icon-btn" aria-label="返回主页" title="返回主页">
                    <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M19 12H5m7 7-7-7 7-7"/></svg>
                  </a>
                  <span class="live-viewers-chip" aria-label="正在观看" title="正在观看">
                    <svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7-10-7-10-7Z"/><circle cx="12" cy="12" r="3"/></svg>
                    <span id="liveRoomViewers">{viewers}</span>
                  </span>
                </div>

                <section class="m3-card" style="padding:16px;">
                  <div style="margin-bottom:12px;">
                    <h2 style="font-size:18px;font-weight:700;margin:0;">{title}</h2>
                  </div>

                  <div id="liveStage" class="live-room-stage">
                    <video id="liveVideo" autoplay muted playsinline></video>
                    <div class="live-preview-topbar">
                      <span class="live-status-badge" id="streamStatus" aria-label="连接中" title="连接中"><svg class="live-spin-svg" viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" aria-hidden="true"><path d="M21 12a9 9 0 1 1-6.22-8.56"/></svg></span>
                      <button type="button" id="liveMuteBtn" class="live-icon-btn" aria-label="开启声音" title="开启声音"><svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M11 5 6 9H2v6h4l5 4V5Z"/><line x1="22" y1="9" x2="16" y2="15"/><line x1="16" y1="9" x2="22" y2="15"/></svg></button>
                    </div>
                    <div class="live-room-controls-bottom">
                      <button type="button" id="livePipBtn" class="live-icon-btn" aria-label="画中画" title="画中画" style="display:none;"><svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="2" y="4" width="20" height="16" rx="2"/><rect x="12" y="11" width="7" height="6" rx="1" fill="currentColor" stroke="none"/></svg></button>
                      <button type="button" id="liveFullscreenBtn" class="live-icon-btn" aria-label="全屏" title="全屏"><svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M8 3H5a2 2 0 0 0-2 2v3m18 0V5a2 2 0 0 0-2-2h-3m0 18h3a2 2 0 0 0 2-2v-3M3 16v3a2 2 0 0 0 2 2h3"/></svg></button>
                    </div>
                  </div>

                  <div class="live-chat-panel">
                    <div id="liveChatList" class="live-chat-list">
                      <div id="liveChatEmpty" class="live-chat-empty-icon" aria-hidden="true"><svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/></svg></div>
                    </div>
                    <form id="liveChatForm" class="live-chat-form">
                      <input id="liveChatInput" class="live-chat-input" type="text" maxlength="300" placeholder="弹幕…" autocomplete="off">
                      <button type="submit" class="m3-btn live-send-btn" aria-label="发送" title="发送"><svg viewBox="0 0 24 24" width="17" height="17" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M22 2 11 13"/><path d="M22 2 15 22l-4-9-9-4 20-7Z"/></svg></button>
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

                  const SVG_LIVE_DOT = '<svg class="live-dot-svg" viewBox="0 0 12 12" width="10" height="10" aria-hidden="true"><circle cx="6" cy="6" r="5" fill="currentColor"/></svg>';
                  const SVG_SPIN = '<svg class="live-spin-svg" viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" aria-hidden="true"><path d="M21 12a9 9 0 1 1-6.22-8.56"/></svg>';
                  const SVG_OFFLINE = '<svg class="live-dot-svg is-offline" viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="9"/><line x1="5" y1="5" x2="19" y2="19"/></svg>';
                  const SVG_VOL_OFF = '<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M11 5 6 9H2v6h4l5 4V5Z"/><line x1="22" y1="9" x2="16" y2="15"/><line x1="16" y1="9" x2="22" y2="15"/></svg>';
                  const SVG_VOL_ON = '<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M11 5 6 9H2v6h4l5 4V5Z"/><path d="M15.54 8.46a5 5 0 0 1 0 7.07"/><path d="M19.07 4.93a10 10 0 0 1 0 14.14"/></svg>';
                  const SVG_FS_ENTER = '<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M8 3H5a2 2 0 0 0-2 2v3m18 0V5a2 2 0 0 0-2-2h-3m0 18h3a2 2 0 0 0 2-2v-3M3 16v3a2 2 0 0 0 2 2h3"/></svg>';
                  const SVG_FS_EXIT = '<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M8 3v3a2 2 0 0 1-2 2H3m18 0h-3a2 2 0 0 1-2-2V3m0 18v-3a2 2 0 0 1 2-2h3M3 16h3a2 2 0 0 1 2 2v3"/></svg>';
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
                  let cancelPendingIce = null;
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

                  function renderNetInfo(net) {{
                    if (!net) return;
                    lastNet = net;
                    if (net.origin_relay_port) originRelayPort = net.origin_relay_port;
                    console.debug('[live:net]', activeRoute || 'init', net);
                  }}

                  function setStatus(state, debugDetail) {{
                    if (debugDetail) console.debug('[live:status]', state, debugDetail);
                    if (!statusEl) return;
                    if (state === 'live') {{
                      statusEl.innerHTML = SVG_LIVE_DOT;
                      statusEl.setAttribute('aria-label', '直播中');
                      statusEl.title = '直播中';
                    }} else if (state === 'ended') {{
                      statusEl.innerHTML = SVG_OFFLINE;
                      statusEl.setAttribute('aria-label', '已结束');
                      statusEl.title = '已结束';
                    }} else {{
                      statusEl.innerHTML = SVG_SPIN;
                      statusEl.setAttribute('aria-label', '连接中');
                      statusEl.title = '连接中';
                    }}
                  }}

                  function syncMuteUi() {{
                    if (!muteBtn || !video) return;
                    if (!streamHasAudio) {{
                      muteBtn.innerHTML = SVG_VOL_OFF;
                      muteBtn.disabled = true;
                      muteBtn.setAttribute('aria-label', '无音轨');
                      muteBtn.title = '无音轨';
                      return;
                    }}
                    muteBtn.disabled = false;
                    muteBtn.innerHTML = video.muted ? SVG_VOL_OFF : SVG_VOL_ON;
                    muteBtn.setAttribute('aria-label', video.muted ? '开启声音' : '静音');
                    muteBtn.title = video.muted ? '开启声音' : '静音';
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
                        setStatus('live', activeRoute || (usingWebRtc ? 'webrtc' : 'mse'));
                      }}
                    }});
                    video.addEventListener('error', () => {{
                      if (disposed || liveEnded || externalUrl || reconnecting) return;
                      const code = video.error ? video.error.code : '?';
                      const msg = video.error && video.error.message ? (' ' + video.error.message.slice(0, 48)) : '';
                      setStatus('loading', 'video error ' + code + msg);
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
                  function syncFullscreenUi() {{
                    if (!fullscreenBtn) return;
                    const isFs = !!document.fullscreenElement;
                    fullscreenBtn.innerHTML = isFs ? SVG_FS_EXIT : SVG_FS_ENTER;
                    fullscreenBtn.setAttribute('aria-label', isFs ? '退出全屏' : '全屏');
                    fullscreenBtn.title = isFs ? '退出全屏' : '全屏';
                  }}
                  if (fullscreenBtn && stage) {{
                    document.addEventListener('fullscreenchange', syncFullscreenUi);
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
                    if (cancelPendingIce) {{
                      const fn = cancelPendingIce;
                      cancelPendingIce = null;
                      try {{ fn(); }} catch (_) {{}}
                    }}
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
                    if (mediaSource && mediaSource.readyState === 'open') {{
                      try {{ mediaSource.endOfStream(); }} catch (_) {{}}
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
                    setStatus('ended', 'live_ended');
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
                      setStatus('loading', 'buffer error ' + reason);
                      scheduleReconnect();
                    }}
                  }}

                  function initMseWithHeader(gen, initBytes) {{
                    const chosenMime = detectMimeFromInit(initBytes);
                    if (!chosenMime) {{
                      setStatus('ended', 'unsupported mse mime');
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
                              setStatus('loading', 'decode error ' + detail);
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
                        setStatus('loading', 'init decoder failed ' + (e && e.name ? e.name : '?'));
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
                      setStatus('loading', activeRoute);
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
                            setStatus('loading', 'waiting media ' + detail);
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
                          setStatus('loading', 'buffering');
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
                        setStatus('loading', 'ws closed');
                        scheduleReconnect();
                      }}
                    }};
                  }}

                  async function tryWebRtcRoute(gen, route) {{
                    setStatus('loading', 'try ' + route.id);
                    const peer = new RTCPeerConnection({{ iceServers: [] }});
                    pc = peer;
                    let settled = false;
                    let timer = null;
                    const closePeer = () => {{
                      if (timer) {{ clearTimeout(timer); timer = null; }}
                      if (cancelPendingIce) {{ cancelPendingIce = null; }}
                      try {{ peer.ontrack = null; peer.oniceconnectionstatechange = null; peer.close(); }} catch (_) {{}}
                      if (pc === peer) pc = null;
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
                          if (cancelPendingIce === abortWait) cancelPendingIce = null;
                          resolve(val);
                        }};
                        const abortWait = () => finish(false);
                        cancelPendingIce = abortWait;
                        const onState = () => {{
                          if (disposed || liveEnded || gen !== streamGen) return finish(false);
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
                            setStatus('loading', 'webrtc connected ' + route.id);
                          }}
                        }} else if (st === 'failed' || st === 'disconnected' || st === 'closed') {{
                          setStatus('loading', 'webrtc disconnected ' + route.id);
                          scheduleReconnect();
                        }}
                      }};
                      setStatus(gotPlayableMedia ? 'live' : 'loading', 'webrtc ' + route.id);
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
                    setStatus('loading', tried.join(' -> '));
                    scheduleReconnect();
                  }}

                  function connectStream() {{
                    if (externalUrl) {{
                      tearDownStream();
                      const gen = streamGen;
                      video.src = externalUrl;
                      video.play().catch(() => {{}});
                      setStatus('live', 'external');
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
                      }}
                      if (!d.active) {{
                        markLiveEnded();
                      }}
                    }} catch (_) {{}}
                  }}, 6000);

                  const cleanup = () => {{
                    disposed = true;
                    document.removeEventListener('fullscreenchange', syncFullscreenUi);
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
                title = escape_html(&session.title),
                stream_url_json = serde_json::to_string(&stream_url).unwrap_or_else(|_| "\"\"".into()),
                preferred_mime_json = serde_json::to_string(preferred_mime).unwrap_or_else(|_| "\"\"".into()),
                default_user_json = serde_json::to_string(&default_chat_user).unwrap_or_else(|_| "\"访客\"".into()),
            )
        }
        None => format!(
            r#"
            <div class="subpage-header">
              <a href="/" class="live-back-icon-btn" aria-label="返回主页" title="返回主页">
                <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M19 12H5m7 7-7-7 7-7"/></svg>
              </a>
            </div>
            <section class="m3-card empty-meteor" style="padding:64px 20px;display:flex;flex-direction:column;align-items:center;gap:10px;">
              <svg viewBox="0 0 24 24" width="34" height="34" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" style="opacity:0.55;"><path d="M4.9 19.1C1 15.2 1 8.8 4.9 4.9"/><path d="M7.8 16.2c-2.3-2.3-2.3-6.1 0-8.5"/><circle cx="12" cy="12" r="2"/><path d="M16.2 7.8c2.3 2.3 2.3 6.1 0 8.5"/><path d="M19.1 4.9C23 8.8 23 15.1 19.1 19"/><line x1="2" y1="2" x2="22" y2="22"/></svg>
              <span style="font-size:13px;opacity:0.7;">{owner_name}</span>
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
