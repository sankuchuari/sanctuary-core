(() => {
  const isOwner = __ALBUM_IS_OWNER__;
  const albumId = __ALBUM_ID__;
  let items = [];
  try {
    items = JSON.parse(document.getElementById('albumLightboxData').textContent || '[]');
  } catch (_) {}
  window.appendAlbumLightboxItems = (urls) => {
    (urls || []).forEach((u) => {
      const lower = u.toLowerCase();
      const isVideo = lower.endsWith('.mp4') || lower.endsWith('.webm') || lower.endsWith('.mov') || lower.endsWith('.m4v') || lower.endsWith('.mkv');
      items.push({ url: u, isVideo, desc: '', time: '刚刚' });
    });
  };
  window.removeAlbumLightboxItem = (url) => {
    const idx = items.findIndex((it) => it.url === url);
    if (idx !== -1) items.splice(idx, 1);
  };

  const backdrop = document.getElementById('photoLightbox');
  const stageCard = document.getElementById('lbStageCard');
  const mediaSlot = document.getElementById('lbMediaSlot');
  const descZone = document.getElementById('lbDescZone');
  const descText = document.getElementById('lbDescText');
  const descInput = document.getElementById('lbDescInput');
  const timeLabel = document.getElementById('lbTimeLabel');
  const dotsRow = document.getElementById('lbDotsRow');
  const prevBtn = document.getElementById('lbPrevBtn');
  const nextBtn = document.getElementById('lbNextBtn');

  let curIdx = 0;
  let isEditingDesc = false;

  if (isOwner && descZone) {
    descZone.style.cursor = 'text';
  }

  function renderDots() {
    if (!dotsRow) return;
    if (items.length <= 1) {
      dotsRow.innerHTML = '';
      if (prevBtn) prevBtn.style.display = 'none';
      if (nextBtn) nextBtn.style.display = 'none';
      return;
    }
    if (prevBtn) prevBtn.style.display = 'flex';
    if (nextBtn) nextBtn.style.display = 'flex';
    dotsRow.innerHTML = items
      .map((_, i) => `<span class="lb-dot ${i === curIdx ? 'active' : ''}"></span>`)
      .join('');
  }

  function renderSlide(idx) {
    if (!items.length) return;
    curIdx = (idx + items.length) % items.length;
    const it = items[curIdx];
    isEditingDesc = false;

    if (stageCard) stageCard.classList.toggle('is-video', !!it.isVideo);
    if (it.isVideo) {
      mediaSlot.innerHTML = `<video src="${escHtml(it.url)}" controls autoplay playsinline preload="metadata"></video>`;
      if (window.initSanctuaryVideoPlayers) window.initSanctuaryVideoPlayers(mediaSlot);
    } else {
      mediaSlot.innerHTML = `<img src="${escHtml(it.url)}" alt="">`;
    }

    // 无描述时不显示任何文字，但保留左下角点击区域
    descInput.style.display = 'none';
    descText.style.display = 'inline-block';
    descText.textContent = it.desc || '';
    timeLabel.textContent = it.time || '';
    renderDots();
  }

  function startInlineEditDesc() {
    if (!isOwner || isEditingDesc || !items.length) return;
    isEditingDesc = true;
    const it = items[curIdx];
    descText.style.display = 'none';
    descInput.style.display = 'block';
    descInput.value = it.desc || '';
    descInput.focus();
    descInput.select();
  }

  async function commitInlineEditDesc() {
    if (!isEditingDesc) return;
    isEditingDesc = false;
    const it = items[curIdx];
    const newDesc = descInput.value.trim();
    descInput.style.display = 'none';
    descText.style.display = 'inline-block';
    descText.textContent = newDesc;

    if (newDesc === (it.desc || '')) return;
    it.desc = newDesc;
    try {
      await fetch(`/api/owner/album/${albumId}/photo_desc`, {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ photo_url: it.url, description: newDesc })
      });
    } catch (_) {}
  }

  if (descZone) {
    descZone.addEventListener('click', (e) => {
      e.stopPropagation();
      startInlineEditDesc();
    });
  }
  if (descInput) {
    descInput.addEventListener('click', (e) => e.stopPropagation());
    descInput.addEventListener('keydown', (e) => {
      e.stopPropagation();
      if (e.key === 'Enter') {
        e.preventDefault();
        commitInlineEditDesc();
      } else if (e.key === 'Escape') {
        isEditingDesc = false;
        descInput.style.display = 'none';
        descText.style.display = 'inline-block';
      }
    });
    descInput.addEventListener('blur', commitInlineEditDesc);
  }

  window.openPhotoLightbox = (idx, originEl) => {
    if (!items.length) return;
    renderSlide(idx);

    const originRect = originEl ? originEl.getBoundingClientRect() : null;
    backdrop.style.display = 'flex';
    stageCard.style.transition = 'none';
    stageCard.style.transform = 'none';
    void backdrop.offsetWidth;
    backdrop.classList.add('open');

    if (originRect) {
      const targetRect = stageCard.getBoundingClientRect();
      if (targetRect.width > 0 && targetRect.height > 0) {
        const dx = (originRect.left + originRect.width / 2) - (targetRect.left + targetRect.width / 2);
        const dy = (originRect.top + originRect.height / 2) - (targetRect.top + targetRect.height / 2);
        const sx = Math.max(0.15, originRect.width / targetRect.width);
        const sy = Math.max(0.15, originRect.height / targetRect.height);

        stageCard.style.transform = `translate(${dx}px, ${dy}px) scale(${sx}, ${sy})`;
        stageCard.style.opacity = '0.6';
        void stageCard.offsetWidth;

        stageCard.style.transition = 'transform 0.34s cubic-bezier(0.2, 0.85, 0.25, 1), opacity 0.26s ease';
        stageCard.style.transform = 'translate(0px, 0px) scale(1, 1)';
        stageCard.style.opacity = '1';
      }
    }
  };

  window.closePhotoLightbox = () => {
    if (isEditingDesc) commitInlineEditDesc();
    const originTile = document.querySelector(`.album-media-tile[data-idx="${curIdx}"]`);
    const originRect = originTile ? originTile.getBoundingClientRect() : null;
    const targetRect = stageCard.getBoundingClientRect();

    backdrop.classList.remove('open');
    if (originRect && targetRect.width > 0) {
      const dx = (originRect.left + originRect.width / 2) - (targetRect.left + targetRect.width / 2);
      const dy = (originRect.top + originRect.height / 2) - (targetRect.top + targetRect.height / 2);
      const sx = Math.max(0.15, originRect.width / targetRect.width);
      const sy = Math.max(0.15, originRect.height / targetRect.height);
      stageCard.style.transition = 'transform 0.26s cubic-bezier(0.4, 0, 0.2, 1), opacity 0.22s ease';
      stageCard.style.transform = `translate(${dx}px, ${dy}px) scale(${sx}, ${sy})`;
      stageCard.style.opacity = '0';
    }

    setTimeout(() => {
      backdrop.style.display = 'none';
      stageCard.style.transition = 'none';
      stageCard.style.transform = 'none';
      stageCard.style.opacity = '1';
      mediaSlot.innerHTML = '';
    }, 260);
  };

  let isStepAnimating = false;
  window.stepPhotoLightbox = (delta) => {
    if (items.length <= 1 || isStepAnimating) return;
    if (isEditingDesc) commitInlineEditDesc();
    isStepAnimating = true;
    mediaSlot.querySelectorAll('video').forEach((v) => { try { v.pause(); } catch (_) {} });
    const outX = delta > 0 ? '-13%' : '13%';
    const inX = delta > 0 ? '13%' : '-13%';
    stageCard.style.transition = 'transform 0.16s cubic-bezier(0.4, 0, 1, 1), opacity 0.16s ease';
    stageCard.style.transform = `translateX(${outX})`;
    stageCard.style.opacity = '0';
    setTimeout(() => {
      renderSlide(curIdx + delta);
      stageCard.style.transition = 'none';
      stageCard.style.transform = `translateX(${inX})`;
      stageCard.style.opacity = '0';
      void stageCard.offsetWidth;
      stageCard.style.transition = 'transform 0.24s cubic-bezier(0.22, 1, 0.36, 1), opacity 0.24s ease';
      stageCard.style.transform = 'translateX(0)';
      stageCard.style.opacity = '1';
      setTimeout(() => { isStepAnimating = false; }, 245);
    }, 160);
  };

  document.addEventListener('keydown', (e) => {
    if (backdrop.style.display !== 'flex' || isEditingDesc) return;
    if (e.key === 'Escape') closePhotoLightbox();
    if (e.key === 'ArrowLeft') stepPhotoLightbox(-1);
    if (e.key === 'ArrowRight') stepPhotoLightbox(1);
  });
})();
