(() => {
  let isManaging = false;
  let currentAlbumName = __ALBUM_NAME_JSON__;
  let currentAlbumDesc = __ALBUM_DESC_JSON__;

  window.toggleAlbumManageMode = () => {
    isManaging = !isManaging;
    document.body.classList.toggle('album-managing', isManaging);
    const toggleBtn = document.getElementById('toggleAlbumManageBtn');
    const delHeroBtn = document.getElementById('deleteAlbumHeroBtn');
    if (toggleBtn) toggleBtn.textContent = isManaging ? '退出管理' : '管理';
    if (delHeroBtn) delHeroBtn.style.display = isManaging ? 'inline-flex' : 'none';
    const titleEl = document.querySelector('.album-hero-title');
    const introEl = document.querySelector('.album-hero-intro');
    if (titleEl) titleEl.title = isManaging ? '双击编辑相册名称' : '';
    if (introEl) introEl.title = isManaging ? '双击编辑相册简介' : '';
  };

  window.confirmDeleteAlbum = () => {
    openSanctuaryDeleteModal({
      title: '确认删除相册？',
      desc: '删除后该相册及其包含的照片动态将无法在空间中显示。',
      showCheckbox: false,
      onConfirm: async () => {
        const res = await fetch('/api/owner/album/__ALBUM_ID__', { method: 'DELETE' });
        if (res.ok) {
          if (window.pjaxNavigate) window.pjaxNavigate('/albums');
          else window.location.href = '/albums';
        } else {
          alert(await res.text());
        }
      }
    });
  };

  window.confirmDeleteAlbumPhoto = (tileEl) => {
    if (!tileEl) return;
    const url = tileEl.dataset.url;
    if (!url) return;
    openSanctuaryDeleteModal({
      title: '确认删除这张相片？',
      desc: '将从当前相册中移除该媒体文件。',
      showCheckbox: false,
      onConfirm: async () => {
        const res = await fetch('/api/owner/album/__ALBUM_ID__/photo/remove', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ url })
        });
        if (res.ok) {
          tileEl.remove();
          const tiles = Array.from(document.querySelectorAll('.album-media-tile'));
          tiles.forEach((t, i) => { t.dataset.idx = String(i); });
          if (window.removeAlbumLightboxItem) window.removeAlbumLightboxItem(url);
          const introEl = document.querySelector('.album-hero-intro');
          if (introEl && !currentAlbumDesc) {
            introEl.textContent = `共 ${tiles.length} 张照片`;
          }
        } else {
          alert(await res.text());
        }
      }
    });
  };

  async function saveAlbumMetaInline(newName, newDesc) {
    const res = await fetch('/api/owner/album/__ALBUM_ID__', {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ album_name: newName, description: newDesc })
    });
    if (!res.ok) throw new Error(await res.text());
    currentAlbumName = newName;
    currentAlbumDesc = newDesc;
    const parts = document.title.split(' - ');
    if (parts.length > 1) document.title = `${newName} - ${parts.slice(1).join(' - ')}`;
  }

  const titleEl = document.querySelector('.album-hero-title');
  if (titleEl) {
    titleEl.addEventListener('dblclick', () => {
      if (!isManaging || titleEl.querySelector('input')) return;
      const inp = document.createElement('input');
      inp.type = 'text';
      inp.value = currentAlbumName;
      inp.className = 'album-inline-edit-input';
      inp.style.cssText = 'font-size:inherit;font-weight:inherit;color:#fff;background:rgba(0,0,0,0.45);border:1px solid rgba(255,255,255,0.65);border-radius:10px;padding:2px 10px;outline:none;width:min(360px, 80vw);';
      titleEl.textContent = '';
      titleEl.appendChild(inp);
      inp.focus();
      inp.select();
      let committed = false;
      const commit = async () => {
        if (committed) return;
        committed = true;
        const val = inp.value.trim();
        if (!val) { titleEl.textContent = currentAlbumName; return; }
        if (val !== currentAlbumName) {
          try { await saveAlbumMetaInline(val, currentAlbumDesc); } catch (e) { alert(e.message || '保存失败'); }
        }
        titleEl.textContent = currentAlbumName;
      };
      inp.addEventListener('blur', commit);
      inp.addEventListener('keydown', (e) => {
        if (e.key === 'Enter') { e.preventDefault(); inp.blur(); }
        else if (e.key === 'Escape') { committed = true; titleEl.textContent = currentAlbumName; }
      });
    });
  }

  const introEl = document.querySelector('.album-hero-intro');
  if (introEl) {
    introEl.addEventListener('dblclick', () => {
      if (!isManaging || introEl.querySelector('input')) return;
      const inp = document.createElement('input');
      inp.type = 'text';
      inp.value = currentAlbumDesc;
      inp.placeholder = '输入相册简介...';
      inp.style.cssText = 'font-size:inherit;color:#fff;background:rgba(0,0,0,0.45);border:1px solid rgba(255,255,255,0.65);border-radius:8px;padding:2px 10px;outline:none;width:min(420px, 82vw);';
      introEl.textContent = '';
      introEl.appendChild(inp);
      inp.focus();
      inp.select();
      let committed = false;
      const commit = async () => {
        if (committed) return;
        committed = true;
        const val = inp.value.trim();
        if (val !== currentAlbumDesc) {
          try { await saveAlbumMetaInline(currentAlbumName, val); } catch (e) { alert(e.message || '保存失败'); }
        }
        const cnt = document.querySelectorAll('.album-media-tile').length;
        introEl.textContent = currentAlbumDesc || `共 ${cnt} 张照片`;
      };
      inp.addEventListener('blur', commit);
      inp.addEventListener('keydown', (e) => {
        if (e.key === 'Enter') { e.preventDefault(); inp.blur(); }
        else if (e.key === 'Escape') {
          committed = true;
          const cnt = document.querySelectorAll('.album-media-tile').length;
          introEl.textContent = currentAlbumDesc || `共 ${cnt} 张照片`;
        }
      });
    });
  }

  const quickBtn = document.getElementById('albumQuickAddBtn');
  const quickInp = document.getElementById('albumQuickAddFiles');
  if (quickBtn && quickInp) {
    quickBtn.onclick = () => quickInp.click();
    quickInp.addEventListener('change', async () => {
      const files = Array.from(quickInp.files || []);
      if (!files.length) return;
      quickBtn.disabled = true;
      const labelEl = quickBtn.querySelector('.album-add-label');
      if (labelEl) labelEl.textContent = '上传中...';
      try {
        const fd = new FormData();
        files.forEach((f) => fd.append('files', f, f.name));
        const upRes = await fetch('/api/owner/upload_media', { method: 'POST', body: fd });
        if (!upRes.ok) {
          alert(await upRes.text());
          return;
        }
        const upData = await upRes.json();
        const urls = upData.urls || [];
        if (!urls.length) return;

        const appRes = await fetch('/api/owner/album/append', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ album_id: __ALBUM_ID__, images: urls })
        });
        if (appRes.ok) {
          const startIdx = document.querySelectorAll('.album-media-tile').length;
          const grid = quickBtn.parentElement;
          urls.forEach((u, offset) => {
            const idx = startIdx + offset;
            const lower = u.toLowerCase();
            const isVideo = lower.endsWith('.mp4') || lower.endsWith('.webm') || lower.endsWith('.mov') || lower.endsWith('.m4v') || lower.endsWith('.mkv');
            const tile = document.createElement('div');
            tile.className = 'album-square-tile album-media-tile';
            tile.dataset.idx = String(idx);
            tile.dataset.url = u;
            tile.onclick = () => window.openPhotoLightbox && window.openPhotoLightbox(Number(tile.dataset.idx), tile);
            if (isVideo) {
              const v = document.createElement('video');
              v.src = u + '#t=0.1';
              v.muted = true;
              v.playsInline = true;
              v.preload = 'metadata';
              v.style.cssText = 'width:100%;height:100%;object-fit:cover;background:#000;';
              tile.appendChild(v);
            } else {
              const img = document.createElement('img');
              img.src = u;
              img.alt = '';
              img.loading = 'lazy';
              tile.appendChild(img);
            }
            const delBtnEl = document.createElement('button');
            delBtnEl.type = 'button';
            delBtnEl.className = 'album-tile-del-btn';
            delBtnEl.title = '删除相片';
            delBtnEl.innerHTML = '×';
            delBtnEl.onclick = (ev) => { ev.stopPropagation(); window.confirmDeleteAlbumPhoto(tile); };
            tile.appendChild(delBtnEl);
            if (grid) grid.insertBefore(tile, quickBtn);
          });
          if (window.appendAlbumLightboxItems) window.appendAlbumLightboxItems(urls);
          const heroEl = document.querySelector('.album-detail-hero');
          if (heroEl && !heroEl.querySelector('.album-hero-bg-media') && urls.length) {
            const firstUrl = urls[0];
            const fl = firstUrl.toLowerCase();
            const isV = fl.endsWith('.mp4') || fl.endsWith('.webm') || fl.endsWith('.mov') || fl.endsWith('.m4v') || fl.endsWith('.mkv');
            const mediaEl = document.createElement(isV ? 'video' : 'img');
            mediaEl.className = 'album-hero-bg-media';
            if (isV) {
              mediaEl.src = firstUrl + '#t=0.1';
              mediaEl.muted = true;
              mediaEl.autoplay = true;
              mediaEl.loop = true;
              mediaEl.playsInline = true;
              mediaEl.preload = 'metadata';
            } else {
              mediaEl.src = firstUrl;
              mediaEl.alt = '';
            }
            heroEl.insertBefore(mediaEl, heroEl.firstChild);
          }
        } else {
          alert(await appRes.text());
        }
      } finally {
        quickBtn.disabled = false;
        if (labelEl) labelEl.textContent = '添加照片';
        quickInp.value = '';
      }
    });
  }
})();
