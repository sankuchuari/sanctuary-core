(() => {
  const slot = document.getElementById('homeLiveEntrySlot');
  if (!slot) return;
  const video = document.getElementById('homeLivePreviewVideo');
  const statusEl = document.getElementById('homeLiveStatus');
  const titleEl = document.getElementById('homeLiveTitle');
  const viewersEl = document.getElementById('homeLiveViewers');
  const ownerEl = document.getElementById('homeLiveOwnerName');
  const muteBtn = document.getElementById('homeLiveMuteBtn');

  const SVG_LIVE_DOT = '<svg class="live-dot-svg" viewBox="0 0 12 12" width="10" height="10" aria-hidden="true"><circle cx="6" cy="6" r="5" fill="currentColor"/></svg>';
  const SVG_SPIN = '<svg class="live-spin-svg" viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" aria-hidden="true"><path d="M21 12a9 9 0 1 1-6.22-8.56"/></svg>';
  const SVG_VOL_OFF = '<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M11 5 6 9H2v6h4l5 4V5Z"/><line x1="22" y1="9" x2="16" y2="15"/><line x1="16" y1="9" x2="22" y2="15"/></svg>';
  const SVG_VOL_ON = '<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M11 5 6 9H2v6h4l5 4V5Z"/><path d="M15.54 8.46a5 5 0 0 1 0 7.07"/><path d="M19.07 4.93a10 10 0 0 1 0 14.14"/></svg>';

  function setPreviewState(state) {
    if (!statusEl) return;
    if (state === 'live') {
      statusEl.innerHTML = SVG_LIVE_DOT;
      statusEl.setAttribute('aria-label', '直播中');
      statusEl.title = '直播中';
    } else {
      statusEl.innerHTML = SVG_SPIN;
      statusEl.setAttribute('aria-label', '连接中');
      statusEl.title = '连接中';
    }
  }

  let ws = null;
  let pc = null;
  let flvPlayer = null;
  let hlsHandle = null;
  let objectUrl = null;
  let pollTimer = null;
  let pollInflight = false;
  let pollAbortCtrl = null;
  let disposed = false;
  let activeStreamKey = null;
  let fetchAbortCtrl = null;
  let cancelPendingIce = null;

  function getFetchSignal() {
    if (!fetchAbortCtrl) fetchAbortCtrl = new AbortController();
    return fetchAbortCtrl.signal;
  }

  function stopPreviewStream() {
    if (fetchAbortCtrl) {
      try { fetchAbortCtrl.abort(); } catch (_) {}
      fetchAbortCtrl = null;
    }
    if (cancelPendingIce) {
      const fn = cancelPendingIce;
      cancelPendingIce = null;
      try { fn(); } catch (_) {}
    }
    if (pc) {
      try {
        pc.ontrack = null;
        pc.oniceconnectionstatechange = null;
        pc.close();
      } catch (_) {}
      pc = null;
    }
    if (flvPlayer) {
      try { flvPlayer.destroy(); } catch (_) {}
      flvPlayer = null;
    }
    if (hlsHandle) {
      try { hlsHandle.destroy(); } catch (_) {}
      hlsHandle = null;
    }
    if (ws) {
      try { ws.onopen = null; ws.onmessage = null; ws.onclose = null; ws.close(); } catch (_) {}
      ws = null;
    }
    if (video) {
      try {
        video.pause();
        video.srcObject = null;
        video.removeAttribute('src');
        video.load();
      } catch (_) {}
    }
    if (objectUrl) {
      try { URL.revokeObjectURL(objectUrl); } catch (_) {}
      objectUrl = null;
    }
    activeStreamKey = null;
  }

  function isInitHeader(bytes) {
    if (!bytes || bytes.length < 8) return false;
    if (bytes[4] === 0x66 && bytes[5] === 0x74 && bytes[6] === 0x79 && bytes[7] === 0x70) return true;
    return bytes[0] === 0x1A && bytes[1] === 0x45 && bytes[2] === 0xDF && bytes[3] === 0xA3;
  }

  function indexOfAscii(bytes, text) {
    if (!bytes || bytes.length < text.length) return -1;
    for (let i = 0; i <= bytes.length - text.length; i++) {
      let ok = true;
      for (let j = 0; j < text.length; j++) {
        if (bytes[i + j] !== text.charCodeAt(j)) { ok = false; break; }
      }
      if (ok) return i;
    }
    return -1;
  }

  function startMsePreview(streamKey, preferredMime) {
    if (!window.MediaSource) {
      setPreviewState('loading');
      return;
    }

    let ms = null;
    let sourceBuffer = null;
    let mseStarted = false;
    const queue = [];

    const flushQueue = () => {
      if (disposed || activeStreamKey !== streamKey) return;
      if (!ms || ms.readyState !== 'open' || !sourceBuffer || sourceBuffer.updating || queue.length === 0) return;
      const chunk = queue.shift();
      try {
        sourceBuffer.appendBuffer(chunk);
      } catch (err) {
        if (err && err.name === 'QuotaExceededError') {
          queue.unshift(chunk);
          try {
            if (video.buffered && video.buffered.length > 0) {
              const end = video.buffered.end(video.buffered.length - 1);
              sourceBuffer.remove(0, Math.max(0, end - 6));
              return;
            }
          } catch (_) {}
        }
        activeStreamKey = null;
      }
    };

    const initMse = (initBytes) => {
      const mimes = [];
      const isMp4 = initBytes && initBytes.length >= 8
        && initBytes[4] === 0x66 && initBytes[5] === 0x74
        && initBytes[6] === 0x79 && initBytes[7] === 0x70;
      if (isMp4) {
        const avccIdx = indexOfAscii(initBytes, 'avcC');
        let avcCodec = null;
        if (avccIdx !== -1 && avccIdx + 8 <= initBytes.length) {
          const p = initBytes[avccIdx + 5].toString(16).padStart(2, '0').toUpperCase();
          const c = initBytes[avccIdx + 6].toString(16).padStart(2, '0').toUpperCase();
          const l = initBytes[avccIdx + 7].toString(16).padStart(2, '0').toUpperCase();
          avcCodec = 'avc1.' + p + c + l;
        } else if (indexOfAscii(initBytes, 'avc1') !== -1) {
          avcCodec = 'avc1.42C01F';
        }
        const hasAac = indexOfAscii(initBytes, 'mp4a') !== -1;
        if (avcCodec && hasAac) mimes.push('video/mp4; codecs="' + avcCodec + ', mp4a.40.2"');
        else if (avcCodec) mimes.push('video/mp4; codecs="' + avcCodec + '"');
        else if (hasAac) mimes.push('audio/mp4; codecs="mp4a.40.2"');
        mimes.push('video/mp4; codecs="avc1.42C01F, mp4a.40.2"', 'video/mp4; codecs="avc1.42C01F"');
      } else {
        const hasVp8 = indexOfAscii(initBytes, 'V_VP8') !== -1;
        const hasVp9 = indexOfAscii(initBytes, 'V_VP9') !== -1;
        const hasOpus = indexOfAscii(initBytes, 'A_OPUS') !== -1;
        if (hasVp8 && hasOpus) mimes.push('video/webm; codecs="vp8, opus"');
        else if (hasVp9 && hasOpus) mimes.push('video/webm; codecs="vp9, opus"');
        else if (hasVp8) mimes.push('video/webm; codecs="vp8"');
        else if (hasVp9) mimes.push('video/webm; codecs="vp9"');
        else if (hasOpus) mimes.push('audio/webm; codecs="opus"');
        mimes.push('video/webm; codecs="vp8, opus"', 'video/webm; codecs="vp8"', 'video/webm');
      }
      if (preferredMime) mimes.push(preferredMime);
      const chosenMime = mimes.find((m) => MediaSource.isTypeSupported(m));
      if (!chosenMime) {
        setPreviewState('loading');
        return;
      }
      ms = new MediaSource();
      objectUrl = URL.createObjectURL(ms);
      video.src = objectUrl;
      video.preservesPitch = true;
      video.webkitPreservesPitch = true;
      let jumpedInitial = false;
      ms.addEventListener('sourceopen', () => {
        if (disposed || activeStreamKey !== streamKey || ms.readyState !== 'open') return;
        try {
          sourceBuffer = ms.addSourceBuffer(chosenMime);
          sourceBuffer.addEventListener('updateend', () => {
            if (disposed || activeStreamKey !== streamKey || !sourceBuffer || !ms || ms.readyState !== 'open') return;
            try {
              if (video.buffered && video.buffered.length > 0) {
                const last = video.buffered.length - 1;
                const start = video.buffered.start(last);
                const end = video.buffered.end(last);
                const lag = end - video.currentTime;
                if (!jumpedInitial) {
                  if (end - start >= 0.08 || lag >= 0.08) {
                    jumpedInitial = true;
                    video.currentTime = Math.max(start, end - 0.10);
                    if (video.playbackRate !== 1.0) video.playbackRate = 1.0;
                  }
                } else if (video.currentTime < start || lag > 0.90) {
                  video.currentTime = Math.max(start, end - 0.12);
                  if (video.playbackRate !== 1.0) video.playbackRate = 1.0;
                } else if (lag > 0.32) {
                  if (video.playbackRate !== 1.12) video.playbackRate = 1.12;
                } else if (lag > 0.18) {
                  if (video.playbackRate !== 1.04) video.playbackRate = 1.04;
                } else if (lag <= 0.13 && video.playbackRate !== 1.0) {
                  video.playbackRate = 1.0;
                }
                if (video.paused && jumpedInitial) video.play().catch(() => {});
                if (!sourceBuffer.updating && end - start > 15) {
                  sourceBuffer.remove(0, end - 8);
                  return;
                }
              }
            } catch (_) {}
            flushQueue();
          });
          flushQueue();
        } catch (_) {
          setPreviewState('loading');
        }
      });
    };

    video.onplaying = () => {
      if (!disposed) setPreviewState('live');
    };
    video.onerror = () => {
      if (!disposed && activeStreamKey === streamKey) {
        activeStreamKey = null;
        setPreviewState('loading');
      }
    };

    const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
    ws = new WebSocket(proto + '//' + location.host + '/ws/live?mode=preview');
    ws.binaryType = 'arraybuffer';
    ws.onopen = () => {
      setPreviewState('loading');
    };
    ws.onmessage = (ev) => {
      if (ev.data instanceof ArrayBuffer) {
        const bytes = new Uint8Array(ev.data);
        if (!mseStarted) {
          if (!isInitHeader(bytes)) return;
          mseStarted = true;
          queue.push(bytes);
          initMse(bytes);
          return;
        }
        queue.push(bytes);
        if (queue.length > 18) queue.splice(0, queue.length - 8);
        flushQueue();
      } else if (typeof ev.data === 'string') {
        try {
          const parsed = JSON.parse(ev.data);
          if (parsed && parsed.type === 'live_ended') {
            slot.style.display = 'none';
            slot.dataset.active = '0';
            stopPreviewStream();
            return;
          }
        } catch (_) {}
      }
    };
    ws.onclose = () => {
      if (!disposed && slot.dataset.active === '1' && activeStreamKey === streamKey) {
        activeStreamKey = null;
        setPreviewState('loading');
      }
    };
  }

  async function tryPreviewRoute(streamKey, route, timeoutMs) {
    const peer = new RTCPeerConnection({ iceServers: [] });
    pc = peer;
    peer.addTransceiver('video', { direction: 'recvonly' });
    peer.addTransceiver('audio', { direction: 'recvonly' });
    const remoteStream = new MediaStream();
    peer.ontrack = (ev) => {
      if (disposed || activeStreamKey !== streamKey || pc !== peer) return;
      if (ev.receiver) {
        try {
          if ('playoutDelayHint' in ev.receiver) ev.receiver.playoutDelayHint = 0;
          if ('jitterBufferTarget' in ev.receiver) ev.receiver.jitterBufferTarget = 0;
        } catch (_) {}
      }
      if (!remoteStream.getTracks().includes(ev.track)) {
        remoteStream.addTrack(ev.track);
      }
      if (video.srcObject !== remoteStream) {
        video.srcObject = remoteStream;
      }
      video.play().catch(() => {});
    };
    try {
      const offer = await peer.createOffer();
      await peer.setLocalDescription(offer);
      await new Promise((resolve) => {
        if (peer.iceGatheringState === 'complete') return resolve();
        const done = () => {
          peer.removeEventListener('icegatheringstatechange', onState);
          clearTimeout(t);
          resolve();
        };
        const onState = () => { if (peer.iceGatheringState === 'complete') done(); };
        const t = setTimeout(done, 450);
        peer.addEventListener('icegatheringstatechange', onState);
      });
      if (disposed || activeStreamKey !== streamKey) { peer.close(); return false; }
      const resp = await fetch('/api/live/whep', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ sdp: peer.localDescription.sdp, route }),
        signal: getFetchSignal()
      });
      if (!resp.ok) throw new Error('WHEP HTTP ' + resp.status);
      const ans = await resp.json();
      if (!ans || !ans.sdp) throw new Error('Empty SDP answer');
      if (disposed || activeStreamKey !== streamKey) { peer.close(); return false; }
      await peer.setRemoteDescription({ type: 'answer', sdp: ans.sdp });
      const ok = await new Promise((resolve) => {
        let settled = false;
        const finish = (v) => {
          if (settled) return;
          settled = true;
          clearTimeout(t);
          peer.removeEventListener('iceconnectionstatechange', onIce);
          if (cancelPendingIce === abortWait) cancelPendingIce = null;
          resolve(v);
        };
        const abortWait = () => finish(false);
        cancelPendingIce = abortWait;
        const onIce = () => {
          if (disposed || activeStreamKey !== streamKey) return finish(false);
          const st = peer.iceConnectionState;
          if (st === 'connected' || st === 'completed') return finish(true);
          if (st === 'failed' || st === 'closed') return finish(false);
        };
        const t = setTimeout(() => finish(peer.iceConnectionState === 'connected' || peer.iceConnectionState === 'completed'), timeoutMs);
        peer.addEventListener('iceconnectionstatechange', onIce);
        onIce();
      });
      if (!ok) {
        try { peer.ontrack = null; peer.oniceconnectionstatechange = null; peer.close(); } catch (_) {}
        if (pc === peer) pc = null;
        return false;
      }
      peer.oniceconnectionstatechange = () => {
        if (disposed || activeStreamKey !== streamKey || pc !== peer) return;
        if (peer.iceConnectionState === 'failed' || peer.iceConnectionState === 'disconnected') {
          activeStreamKey = null;
          setPreviewState('loading');
        }
      };
      return true;
    } catch (_) {
      try { peer.ontrack = null; peer.oniceconnectionstatechange = null; peer.close(); } catch (_) {}
      if (pc === peer) pc = null;
      return false;
    }
  }

  async function startWebRtcPreview(streamKey, preferredMime) {
    setPreviewState('loading');
    let net = {};
    try {
      const r = await fetch('/api/live/status', { cache: 'no-store', signal: getFetchSignal() });
      if (r.ok) {
        const d = await r.json();
        if (d && d.active === false) {
          syncLiveState(d);
          return;
        }
        net = d.network || {};
      }
    } catch (_) {}
    if (disposed || activeStreamKey !== streamKey) return;

    const h = (location.hostname || '').toLowerCase();
    const isLan = h === 'localhost' || h === '127.0.0.1' || h === '[::1]' || h === '::1'
      || h.startsWith('192.168.') || h.startsWith('10.') || h.endsWith('.local')
      || /^172\.(1[6-9]|2\d|3[01])\./.test(h);
    const hasDeckPublic = !!(net.deck_ipv4 || net.deck_ipv6);
    const hasServerPublic = !!(net.server_ipv4 || net.server_ipv6);

    const plan = [];
    if (net.deck_direct_ready && (isLan || hasDeckPublic)) plan.push({ route: 'deck_direct', label: '直连输出端', timeout: 2800 });
    if (isLan || hasServerPublic) plan.push({ route: 'server_direct', label: '直连服务端', timeout: 2800 });
    if (net.server_frp_configured) plan.push({ route: 'server_frp', label: '内网穿透', timeout: 6500 });

    for (const step of plan) {
      if (disposed || activeStreamKey !== streamKey) return;
      video.onplaying = () => {
        if (!disposed) setPreviewState('live');
      };
      const ok = await tryPreviewRoute(streamKey, step.route, step.timeout);
      if (ok) {
        if (!disposed) setPreviewState('live');
        return;
      }
    }

    if (!disposed && activeStreamKey === streamKey) {
      stopPreviewStream();
      const fallbackKey = 'fallback:live:' + (preferredMime || 'default');
      activeStreamKey = fallbackKey;
      startFlvOrHlsPreview(fallbackKey, preferredMime);
    }
  }

  function startFlvOrHlsPreview(streamKey, preferredMime) {
    const helper = window.SanctuaryLiveHelper;
    const isIos = !!(helper && helper.isIosDevice());
    const canNativeHls = !!(helper && helper.canPlayNativeHls());
    const canFlv = !!(window.SanctuaryFlvPlayer && window.SanctuaryFlvPlayer.isSupported());

    if ((isIos || !canFlv) && canNativeHls) {
      hlsHandle = helper.attachLlHls(video, '/api/live/hls/index.m3u8', {
        onPlaying: () => { if (!disposed) setPreviewState('live'); },
        onError: () => {
          if (!disposed && activeStreamKey === streamKey && window.MediaSource) {
            startMsePreview(streamKey, preferredMime);
          }
        },
      });
      return;
    }
    if (canFlv) {
      let flvStarted = false;
      const guard = setTimeout(() => {
        if (!disposed && activeStreamKey === streamKey && !flvStarted && window.MediaSource) {
          if (flvPlayer) { try { flvPlayer.destroy(); } catch (_) {} flvPlayer = null; }
          startMsePreview(streamKey, preferredMime);
        }
      }, 5500);
      flvPlayer = new window.SanctuaryFlvPlayer(video, '/api/live/flv', {
        isLive: true,
        stutterSmoothBufferSec: 0.25,
        onPlaying: () => {
          flvStarted = true;
          clearTimeout(guard);
          if (!disposed) setPreviewState('live');
        },
        onError: () => {
          clearTimeout(guard);
          if (!disposed && activeStreamKey === streamKey && !flvStarted && window.MediaSource) {
            startMsePreview(streamKey, preferredMime);
          }
        },
      });
      flvPlayer.start();
      return;
    }
    startMsePreview(streamKey, preferredMime);
  }

  function startPreviewStream(externalUrl, preferredMime, useWebRtc) {
    if (!video || disposed) return;
    const streamKey = externalUrl
      ? ('ext:' + externalUrl)
      : (useWebRtc && window.RTCPeerConnection
        ? 'webrtc:live'
        : ('fallback:live:' + (preferredMime || 'default')));
    if (activeStreamKey === streamKey) return;
    stopPreviewStream();
    activeStreamKey = streamKey;

    if (externalUrl) {
      video.src = externalUrl;
      video.play().catch(() => {});
      setPreviewState('live');
      return;
    }

    if (useWebRtc && window.RTCPeerConnection) {
      startWebRtcPreview(streamKey, preferredMime);
    } else {
      startFlvOrHlsPreview(streamKey, preferredMime);
    }
  }

  function syncLiveState(data) {
    if (disposed || !data) return;
    const isActive = !!data.active;
    slot.dataset.active = isActive ? '1' : '0';
    slot.dataset.webrtc = data.webrtc ? '1' : '0';
    if (isActive) {
      if (titleEl) titleEl.textContent = data.title || '博主直播中';
      if (viewersEl && typeof data.viewers === 'number') viewersEl.textContent = String(data.viewers);
      if (ownerEl && data.owner_name) ownerEl.textContent = data.owner_name;
      slot.style.display = '';
      startPreviewStream(data.stream_url || '', data.mime || '', data.webrtc !== false);
    } else {
      slot.style.display = 'none';
      stopPreviewStream();
    }
  }

  if (muteBtn && video) {
    muteBtn.addEventListener('click', (e) => {
      e.preventDefault();
      e.stopPropagation();
      video.muted = !video.muted;
      if (!video.muted) video.play().catch(() => {});
      muteBtn.innerHTML = video.muted ? SVG_VOL_OFF : SVG_VOL_ON;
      muteBtn.setAttribute('aria-label', video.muted ? '开启声音' : '静音');
      muteBtn.title = video.muted ? '开启声音' : '静音';
    });
  }

  if (slot.dataset.active === '1') {
    startPreviewStream(slot.dataset.streamUrl || '', slot.dataset.mime || '', slot.dataset.webrtc === '1');
  }

  async function pollStatus() {
    if (disposed || pollInflight) return;
    pollInflight = true;
    pollAbortCtrl = new AbortController();
    try {
      const res = await fetch('/api/live/status', { cache: 'no-store', signal: pollAbortCtrl.signal });
      if (!res.ok) return;
      const data = await res.json();
      syncLiveState(data);
    } catch (_) {} finally {
      pollInflight = false;
      pollAbortCtrl = null;
    }
  }

  pollStatus();
  pollTimer = setInterval(pollStatus, 8000);

  const abortPoll = () => {
    if (pollAbortCtrl) {
      try { pollAbortCtrl.abort(); } catch (_) {}
      pollAbortCtrl = null;
    }
    pollInflight = false;
  };
  const cleanup = () => {
    disposed = true;
    if (pollTimer) { clearInterval(pollTimer); pollTimer = null; }
    abortPoll();
    stopPreviewStream();
  };
  window.__pjaxBeforeNavigate = () => { abortPoll(); stopPreviewStream(); };
  window.__pjaxCleanup = cleanup;
  window.addEventListener('pagehide', cleanup, { once: true });
})();
