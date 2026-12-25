/* Neon Nocturne — Desktop Left-Sidebar Navigation, Profile Split Editor & Diary Editor Fix
 *
 * 1. Appends a desktop-only "留言" (/guestbook) item to .nav-grid.
 * 2. Keeps the left-sidebar navigation mounted on /guestbook and /login
 *    (which do not emit .nav-grid in server HTML).
 * 3. Mobile/tablet (< 1024px) hides .nn-rail-only and .nn-injected-nav via CSS,
 *    leaving the original mobile layout completely untouched.
 * 4. Upgrades /login's #zsIntroMd + #zsIntroPreview into a simplified split-pane
 *    Markdown editor (toolbar, view mode pills, line numbers, draggable resizer,
 *    synced scroll, status bar) and hydrates preview + save handler after deferred
 *    shell-js loads.
 * 5. Hydrates /edit/diaries (#diaryTextarea / #editorBackdrop / #diaryLivePreview)
 *    after deferred shell-js loads, fixing blank editor & publish handler on direct load.
 */
(function () {
  'use strict';

  var INJECT_ROUTES = ['/guestbook', '/login'];

  var NAV_ITEMS = [
    {
      key: 'moments',
      href: '/moments',
      label: '说说',
      railOnly: false,
      svg: '<svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/></svg>'
    },
    {
      key: 'logs',
      href: '/logs',
      label: '日志',
      railOnly: false,
      svg: '<svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 19.5v-15A2.5 2.5 0 0 1 6.5 2H20v20H6.5a2.5 2.5 0 0 1 0-5H20"/></svg>'
    },
    {
      key: 'albums',
      href: '/albums',
      label: '相册',
      railOnly: false,
      svg: '<svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2" ry="2"/><circle cx="9" cy="9" r="2"/><path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/></svg>'
    },
    {
      key: 'ama',
      href: '/ama',
      label: '匿问我答',
      railOnly: false,
      svg: '<svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><path d="M9.09 9a3 3 0 0 1 5.83 1c0 2-3 3-3 3"/><line x1="12" x2="12.01" y1="17" y2="17"/></svg>'
    },
    {
      key: 'guestbook',
      href: '/guestbook',
      label: '留言',
      railOnly: true,
      svg: '<svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7"/><path d="M18.375 2.625a1 1 0 0 1 3 3l-9.013 9.014a2 2 0 0 1-.853.505l-2.873.84a.5.5 0 0 1-.62-.62l.84-2.873a2 2 0 0 1 .506-.852z"/></svg>'
    }
  ];

  var GUESTBOOK_ITEM = NAV_ITEMS[NAV_ITEMS.length - 1];
  var syncing = false;

  function normalizePath(raw) {
    var p = (raw || '/').replace(/\/+$/, '');
    return p || '/';
  }

  function matchesRoute(path, base) {
    return path === base || path.indexOf(base + '/') === 0;
  }

  function shouldInjectNav(path) {
    for (var i = 0; i < INJECT_ROUTES.length; i++) {
      if (matchesRoute(path, INJECT_ROUTES[i])) return true;
    }
    return false;
  }

  function createNavTile(item, isActive) {
    var a = document.createElement('a');
    a.href = item.href;
    a.className = 'nav-tile' + (item.railOnly ? ' nn-rail-only' : '') + (isActive ? ' active' : '');
    a.setAttribute('data-sc-nav-item', item.key);
    if (isActive) {
      a.setAttribute('aria-current', 'page');
    }
    a.innerHTML = item.svg + '<span>' + item.label + '</span>';
    return a;
  }

  /* -------------------------------------------------------------------------
   * Diary Editor (/edit/diaries) direct-load hydration
   * ------------------------------------------------------------------------- */
  function extractDiaryTitle(md) {
    var raw = md || '';
    var fm = raw.match(/^---\s*\r?\n([\s\S]*?)\r?\n---/);
    if (fm) {
      var tm = fm[1].match(/^\s*title\s*:\s*(.+?)\s*$/m);
      if (tm && tm[1]) {
        return tm[1].replace(/^['"]|['"]$/g, '').trim();
      }
    }
    var h1 = raw.match(/^\s*#\s+(.+?)\s*$/m);
    if (h1 && h1[1]) return h1[1].trim();
    return '无标题日志';
  }

  function hydrateDiaryEditor() {
    var ta = document.getElementById('diaryTextarea');
    if (!ta) return;

    var backdrop = document.getElementById('editorBackdrop');
    var preview = document.getElementById('diaryLivePreview');
    var needsSync =
      (ta.value || '').trim().length > 0 &&
      ((backdrop && !backdrop.innerHTML.trim()) || (preview && !preview.innerHTML.trim()));

    if (needsSync && typeof escHtml === 'function') {
      ta.dispatchEvent(new Event('input', { bubbles: true }));
    }

    var pubBtn = document.getElementById('publishDiaryBtn');
    if (pubBtn && typeof pubBtn.onclick !== 'function' && !pubBtn.dataset.nnPublishBound) {
      pubBtn.dataset.nnPublishBound = '1';
      pubBtn.onclick = async function () {
        var md = ta.value || '';
        if (!md.trim()) {
          alert('日志内容不能为空');
          return;
        }
        pubBtn.disabled = true;
        var oldText = pubBtn.textContent;
        pubBtn.textContent = '保存中...';
        try {
          var params = new URLSearchParams(window.location.search || '');
          var editId = params.get('id');
          var url = editId
            ? '/api/owner/diary/' + encodeURIComponent(editId)
            : '/api/owner/diary';
          var method = editId ? 'PUT' : 'POST';
          var res = await fetch(url, {
            method: method,
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({
              title: extractDiaryTitle(md),
              markdown: md,
              images: []
            })
          });
          if (res.ok) {
            window.location.href = '/logs';
          } else {
            alert(await res.text());
          }
        } catch (err) {
          alert('保存失败：' + (err && err.message ? err.message : String(err)));
        } finally {
          pubBtn.disabled = false;
          pubBtn.textContent = oldText;
        }
      };
    }
  }

  /* -------------------------------------------------------------------------
   * Simplified Split-Pane Markdown Editor for /login (#zsIntroMd + #zsIntroPreview)
   * ------------------------------------------------------------------------- */
  function insertAtSelection(ta, before, after, placeholder) {
    var start = ta.selectionStart || 0;
    var end = ta.selectionEnd || 0;
    var val = ta.value || '';
    var selected = val.slice(start, end) || placeholder || '';
    var next = val.slice(0, start) + before + selected + after + val.slice(end);
    ta.value = next;
    ta.focus();
    var selStart = start + before.length;
    var selEnd = selStart + selected.length;
    ta.setSelectionRange(selStart, selEnd);
    ta.dispatchEvent(new Event('input', { bubbles: true }));
  }

  function prefixLine(ta, prefix) {
    var start = ta.selectionStart || 0;
    var val = ta.value || '';
    var lineStart = val.lastIndexOf('\n', start - 1) + 1;
    var next = val.slice(0, lineStart) + prefix + val.slice(lineStart);
    ta.value = next;
    ta.focus();
    var pos = start + prefix.length;
    ta.setSelectionRange(pos, pos);
    ta.dispatchEvent(new Event('input', { bubbles: true }));
  }

  function mountZoneMiniEditor(introTa, introPreview) {
    if (introTa.dataset.nnMiniEditorMounted) return;
    var field = introTa.closest('.m3-field');
    if (!field) return;

    var oldPreviewBox = introPreview.parentElement;
    if (!oldPreviewBox) return;

    introTa.dataset.nnMiniEditorMounted = '1';

    var shell = document.createElement('div');
    shell.className = 'nn-mini-editor mode-split';
    shell.style.setProperty('--nn-split', '50%');

    /* Top toolbar */
    var toolbar = document.createElement('div');
    toolbar.className = 'nn-mini-toolbar';

    var tools = document.createElement('div');
    tools.className = 'nn-mini-tools';
    tools.innerHTML =
      '<button type="button" class="nn-mt-btn" data-act="h1" title="一级标题">H1</button>' +
      '<button type="button" class="nn-mt-btn" data-act="h2" title="二级标题">H2</button>' +
      '<button type="button" class="nn-mt-btn" data-act="h3" title="三级标题">H3</button>' +
      '<span class="nn-mt-sep"></span>' +
      '<button type="button" class="nn-mt-btn" data-act="bold" title="加粗"><b>B</b></button>' +
      '<button type="button" class="nn-mt-btn" data-act="italic" title="斜体"><i>I</i></button>' +
      '<button type="button" class="nn-mt-btn" data-act="strike" title="删除线"><s>S</s></button>' +
      '<button type="button" class="nn-mt-btn" data-act="code" title="行内代码">&lt;&gt;</button>' +
      '<span class="nn-mt-sep"></span>' +
      '<button type="button" class="nn-mt-btn" data-act="link" title="插入链接">' +
        '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71"/><path d="M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71"/></svg>' +
      '</button>' +
      '<button type="button" class="nn-mt-btn" data-act="list" title="无序列表">' +
        '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><line x1="8" x2="21" y1="6" y2="6"/><line x1="8" x2="21" y1="12" y2="12"/><line x1="8" x2="21" y1="18" y2="18"/><line x1="3" x2="3.01" y1="6" y2="6"/><line x1="3" x2="3.01" y1="12" y2="12"/><line x1="3" x2="3.01" y1="18" y2="18"/></svg>' +
      '</button>' +
      '<button type="button" class="nn-mt-btn" data-act="quote" title="引用">' +
        '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 21c3 0 7-1 7-8V5c0-1.25-.756-2.017-2-2H4c-1.25 0-2 .75-2 1.972V11c0 1.25.75 2 2 2 1 0 1 0 1 1v1c0 1-1 2-2 2s-1 .008-1 1.031V20c0 1 0 1 1 1z"/><path d="M15 21c3 0 7-1 7-8V5c0-1.25-.757-2.017-2-2h-4c-1.25 0-2 .75-2 1.972V11c0 1.25.75 2 2 2h.75c0 2.25.25 4-2.75 4v3c0 1 0 1 1 1z"/></svg>' +
      '</button>' +
      '<button type="button" class="nn-mt-btn nn-mt-wide" data-act="codeblock" title="代码块">代码块</button>' +
      '<button type="button" class="nn-mt-btn nn-mt-wide" data-act="table" title="表格">表格</button>';

    var modes = document.createElement('div');
    modes.className = 'nn-mini-modes';
    modes.innerHTML =
      '<button type="button" class="nn-mode-pill active" data-mode="split">双栏对照</button>' +
      '<button type="button" class="nn-mode-pill" data-mode="edit">仅编辑</button>' +
      '<button type="button" class="nn-mode-pill" data-mode="preview">仅预览</button>';

    toolbar.appendChild(tools);
    toolbar.appendChild(modes);

    /* Split body */
    var split = document.createElement('div');
    split.className = 'nn-mini-split';

    var sourcePane = document.createElement('div');
    sourcePane.className = 'nn-mini-source';

    var gutter = document.createElement('div');
    gutter.className = 'nn-mini-gutter';
    gutter.setAttribute('aria-hidden', 'true');

    var resizer = document.createElement('div');
    resizer.className = 'nn-mini-resizer';
    resizer.title = '拖动调整左右比例，双击恢复 50%';

    var previewPane = document.createElement('div');
    previewPane.className = 'nn-mini-preview-pane';

    /* Bottom status bar */
    var statusbar = document.createElement('div');
    statusbar.className = 'nn-mini-status';
    statusbar.innerHTML =
      '<span class="nn-mini-cursor">1 : 1</span>' +
      '<span class="nn-mini-count">0 字</span>';

    var cursorEl = statusbar.querySelector('.nn-mini-cursor');
    var countEl = statusbar.querySelector('.nn-mini-count');

    /* Reparent original #zsIntroMd and #zsIntroPreview without recreating them */
    field.insertBefore(shell, introTa);
    introTa.classList.add('nn-mini-ta');
    sourcePane.appendChild(gutter);
    sourcePane.appendChild(introTa);
    previewPane.appendChild(introPreview);
    if (oldPreviewBox && oldPreviewBox !== field && oldPreviewBox.parentNode === field) {
      field.removeChild(oldPreviewBox);
    }

    split.appendChild(sourcePane);
    split.appendChild(resizer);
    split.appendChild(previewPane);

    shell.appendChild(toolbar);
    shell.appendChild(split);
    shell.appendChild(statusbar);

    /* Sync helpers: preview, gutter, cursor, word count */
    function renderPreview() {
      var val = introTa.value || '';
      if (!val.trim()) {
        introPreview.innerHTML =
          '<span style="font-size:12px;color:var(--md-sys-color-outline);">留空时主页不显示此区块</span>';
      } else if (typeof renderMarkdownFull === 'function') {
        introPreview.innerHTML = renderMarkdownFull(val);
      }
    }

    function updateMeta() {
      var val = introTa.value || '';
      var pos = introTa.selectionStart || 0;
      var before = val.slice(0, pos);
      var beforeLines = before.split('\n');
      var curLine = beforeLines.length;
      var curCol = beforeLines[beforeLines.length - 1].length + 1;
      cursorEl.textContent = curLine + ' : ' + curCol;

      var charCount = val.replace(/\s+/g, '').length;
      countEl.textContent = charCount + ' 字';

      var totalLines = Math.max(1, val.split('\n').length);
      var html = '';
      for (var i = 1; i <= totalLines; i++) {
        html += '<div class="nn-gutter-ln' + (i === curLine ? ' active' : '') + '">' + i + '</div>';
      }
      gutter.innerHTML = html;
      gutter.scrollTop = introTa.scrollTop;
    }

    /* Toolbar actions */
    tools.addEventListener('click', function (e) {
      var btn = e.target.closest('[data-act]');
      if (!btn) return;
      var act = btn.getAttribute('data-act');
      if (act === 'h1') prefixLine(introTa, '# ');
      else if (act === 'h2') prefixLine(introTa, '## ');
      else if (act === 'h3') prefixLine(introTa, '### ');
      else if (act === 'bold') insertAtSelection(introTa, '**', '**', '加粗文字');
      else if (act === 'italic') insertAtSelection(introTa, '*', '*', '斜体文字');
      else if (act === 'strike') insertAtSelection(introTa, '~~', '~~', '删除线');
      else if (act === 'code') insertAtSelection(introTa, '`', '`', 'code');
      else if (act === 'link') insertAtSelection(introTa, '[', '](https://)', '链接文字');
      else if (act === 'list') prefixLine(introTa, '- ');
      else if (act === 'quote') prefixLine(introTa, '> ');
      else if (act === 'codeblock') insertAtSelection(introTa, '\n```\n', '\n```\n', '// 代码');
      else if (act === 'table') {
        insertAtSelection(introTa, '\n| 列1 | 列2 |\n| --- | --- |\n| ', ' | 内容 |\n', '内容');
      }
    });

    /* View mode toggle */
    modes.addEventListener('click', function (e) {
      var pill = e.target.closest('[data-mode]');
      if (!pill) return;
      var mode = pill.getAttribute('data-mode');
      shell.classList.remove('mode-split', 'mode-edit', 'mode-preview');
      shell.classList.add('mode-' + mode);
      var allPills = modes.querySelectorAll('.nn-mode-pill');
      for (var i = 0; i < allPills.length; i++) {
        allPills[i].classList.toggle('active', allPills[i] === pill);
      }
    });

    /* Draggable split divider */
    var dragging = false;
    resizer.addEventListener('pointerdown', function (e) {
      dragging = true;
      resizer.setPointerCapture(e.pointerId);
      resizer.classList.add('dragging');
      e.preventDefault();
    });
    resizer.addEventListener('pointermove', function (e) {
      if (!dragging) return;
      var rect = split.getBoundingClientRect();
      if (rect.width <= 0) return;
      var pct = ((e.clientX - rect.left) / rect.width) * 100;
      pct = Math.max(25, Math.min(75, pct));
      shell.style.setProperty('--nn-split', pct.toFixed(2) + '%');
    });
    var endDrag = function () {
      if (!dragging) return;
      dragging = false;
      resizer.classList.remove('dragging');
    };
    resizer.addEventListener('pointerup', endDrag);
    resizer.addEventListener('pointercancel', endDrag);
    resizer.addEventListener('dblclick', function () {
      shell.style.setProperty('--nn-split', '50%');
    });

    /* Bidirectional scroll sync + gutter sync */
    var scrollLock = null;
    introTa.addEventListener('scroll', function () {
      gutter.scrollTop = introTa.scrollTop;
      if (scrollLock === 'preview') return;
      var maxTa = introTa.scrollHeight - introTa.clientHeight;
      var maxPv = previewPane.scrollHeight - previewPane.clientHeight;
      if (maxTa > 0 && maxPv > 0) {
        scrollLock = 'editor';
        previewPane.scrollTop = (introTa.scrollTop / maxTa) * maxPv;
        requestAnimationFrame(function () { scrollLock = null; });
      }
    });

    previewPane.addEventListener('scroll', function () {
      if (scrollLock === 'editor') return;
      var maxTa = introTa.scrollHeight - introTa.clientHeight;
      var maxPv = previewPane.scrollHeight - previewPane.clientHeight;
      if (maxTa > 0 && maxPv > 0) {
        scrollLock = 'preview';
        introTa.scrollTop = (previewPane.scrollTop / maxPv) * maxTa;
        gutter.scrollTop = introTa.scrollTop;
        requestAnimationFrame(function () { scrollLock = null; });
      }
    });

    /* Tab indent inside textarea */
    introTa.addEventListener('keydown', function (e) {
      if (e.key === 'Tab') {
        e.preventDefault();
        insertAtSelection(introTa, '  ', '', '');
      }
    });

    introTa.addEventListener('input', function () {
      renderPreview();
      updateMeta();
    });
    ['click', 'keyup', 'select'].forEach(function (evt) {
      introTa.addEventListener(evt, updateMeta);
    });

    renderPreview();
    updateMeta();
  }

  function hydrateZoneIntroPreview() {
    var introTa = document.getElementById('zsIntroMd');
    var introPreview = document.getElementById('zsIntroPreview');
    if (introTa && introPreview) {
      mountZoneMiniEditor(introTa, introPreview);
      if (typeof renderMarkdownFull === 'function' && !introPreview.innerHTML.trim()) {
        introTa.dispatchEvent(new Event('input', { bubbles: true }));
      }
    }

    var saveBtn = document.getElementById('saveZoneSettingBtn');
    if (saveBtn && typeof saveBtn.onclick !== 'function' && !saveBtn.dataset.nnSaveBound) {
      saveBtn.dataset.nnSaveBound = '1';
      saveBtn.onclick = async function () {
        saveBtn.disabled = true;
        try {
          var socialsEl = document.getElementById('zsSocials');
          var socialsRaw = (socialsEl ? socialsEl.value : '').split('\n');
          var socials = socialsRaw
            .map(function (line) { return line.trim(); })
            .filter(Boolean)
            .map(function (line) {
              var idx = line.indexOf('|');
              var url = idx === -1 ? line : line.slice(idx + 1).trim();
              return { name: '', url: url };
            });
          var styleEl = document.getElementById('zsMomentCardStyle');
          var res = await fetch('/api/owner/zone_setting', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({
              blog_name: document.getElementById('zsBlogName').value,
              nickname: document.getElementById('zsNickname').value,
              badge: document.getElementById('zsBadge').value,
              moment_card_style: styleEl ? styleEl.value : 'default',
              bio: document.getElementById('zsBio').value,
              intro_md: document.getElementById('zsIntroMd').value,
              socials: socials,
              avatar_base64: null
            })
          });
          if (res.ok) {
            var bName = document.getElementById('zsBlogName').value.trim();
            var titleEl = document.querySelector('.blog-title');
            if (titleEl && bName) titleEl.textContent = bName;
            var oldText = saveBtn.textContent;
            saveBtn.textContent = '已保存 ✓';
            setTimeout(function () { saveBtn.textContent = oldText; }, 2000);
          } else {
            alert(await res.text());
          }
        } finally {
          saveBtn.disabled = false;
        }
      };
    }
  }

  function syncSidebarNav() {
    if (syncing) return;
    syncing = true;
    try {
      var main = document.getElementById('pjaxMain');
      if (!main) return;

      hydrateZoneIntroPreview();
      hydrateDiaryEditor();

      var path = normalizePath(window.location.pathname);
      document.documentElement.classList.toggle('nn-hide-rail', matchesRoute(path, '/edit/diaries'));
      var nav = main.querySelector('.nav-grid');

      if (!nav) {
        if (!shouldInjectNav(path)) return;
        nav = document.createElement('nav');
        nav.className = 'nav-grid nn-injected-nav';
        nav.setAttribute('data-sc-nav', 'tabs');
        nav.setAttribute('aria-label', '空间分区');
        for (var i = 0; i < NAV_ITEMS.length; i++) {
          var item = NAV_ITEMS[i];
          nav.appendChild(createNavTile(item, matchesRoute(path, item.href)));
        }
        main.insertBefore(nav, main.firstChild);
        return;
      }

      var gbTile = nav.querySelector('[data-sc-nav-item="guestbook"]');
      var isGuestbook = matchesRoute(path, '/guestbook');
      if (!gbTile) {
        gbTile = createNavTile(GUESTBOOK_ITEM, isGuestbook);
        nav.appendChild(gbTile);
      } else {
        gbTile.classList.toggle('active', isGuestbook);
        if (isGuestbook) {
          gbTile.setAttribute('aria-current', 'page');
        } else {
          gbTile.removeAttribute('aria-current');
        }
      }
    } finally {
      syncing = false;
    }
  }

  function init() {
    syncSidebarNav();
    var main = document.getElementById('pjaxMain');
    if (main && typeof MutationObserver !== 'undefined') {
      var observer = new MutationObserver(function () {
        syncSidebarNav();
      });
      observer.observe(main, { childList: true });
    }
    window.addEventListener('popstate', syncSidebarNav);
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', init);
  } else {
    init();
  }
})();
