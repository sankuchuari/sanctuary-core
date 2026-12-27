/* ==========================================================================
 * Theme-Cola Layout & Widget Controller (scripts/cola.js)
 *
 * 1. Rebuilds .top-bar into Theme-Cola's fixed 100px banner header with
 *    search box, horizontal navigation menu, and utility buttons.
 * 2. Mounts Theme-Cola's 3-column desktop shell (Left: profile/menu/site-info,
 *    Center: #pjaxMain, Right: announcement/music-player/operate-items/footer).
 * 3. Docks the live #musicPlayerWrap inside the right sidebar on desktop
 *    (>= 1024px) and restores it to .top-actions on mobile (< 1024px),
 *    preserving audio playback across PJAX navigation.
 * 4. Drives the top green scroll progress bar + rotating left-sidebar avatar.
 * ========================================================================== */
(function () {
  'use strict';

  var NAV_LINKS = [
    {
      key: 'home',
      href: '/',
      topLabel: '首页',
      sideLabel: '小站首页',
      svg: '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m3 9 9-7 9 7v11a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/><polyline points="9 22 9 12 15 12 15 22"/></svg>'
    },
    {
      key: 'moments',
      href: '/moments',
      topLabel: '说说',
      sideLabel: '动态说说',
      svg: '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/></svg>'
    },
    {
      key: 'logs',
      href: '/logs',
      topLabel: '日志',
      sideLabel: '个人日志',
      svg: '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 19.5v-15A2.5 2.5 0 0 1 6.5 2H20v20H6.5a2.5 2.5 0 0 1 0-5H20"/></svg>'
    },
    {
      key: 'albums',
      href: '/albums',
      topLabel: '相册',
      sideLabel: '时光相册',
      svg: '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2" ry="2"/><circle cx="9" cy="9" r="2"/><path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/></svg>'
    },
    {
      key: 'ama',
      href: '/ama',
      topLabel: '匿问我答',
      sideLabel: '匿问我答',
      svg: '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><path d="M9.09 9a3 3 0 0 1 5.83 1c0 2-3 3-3 3"/><line x1="12" x2="12.01" y1="17" y2="17"/></svg>'
    },
    {
      key: 'guestbook',
      href: '/guestbook',
      topLabel: '留言',
      sideLabel: '留言打卡',
      svg: '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7"/><path d="M18.375 2.625a1 1 0 0 1 3 3l-9.013 9.014a2 2 0 0 1-.853.505l-2.873.84a.5.5 0 0 1-.62-.62l.84-2.873a2 2 0 0 1 .506-.852z"/></svg>'
    }
  ];

  var desktopMQ = window.matchMedia('(min-width: 1024px)');
  var SHELL_MOUNTED = false;

  function normalizePath(raw) {
    var p = (raw || '/').replace(/\/+$/, '');
    return p || '/';
  }

  function isActiveRoute(path, href) {
    if (href === '/') return path === '/';
    if (href === '/logs' && (path === '/logs' || path.indexOf('/log/') === 0)) return true;
    if (href === '/albums' && (path === '/albums' || path.indexOf('/album/') === 0)) return true;
    return path === href || path.indexOf(href + '/') === 0;
  }

  function loadOwnerMeta() {
    var cached = {};
    try {
      cached = JSON.parse(sessionStorage.getItem('cola_owner_meta') || '{}') || {};
    } catch (e) {}

    var titleEl = document.querySelector('.blog-title');
    var ownerNameEl = document.querySelector('.owner-name > span');
    var ownerBadgeEl = document.querySelector('.owner-badge');
    var ownerBioEl = document.querySelector('.owner-bio');
    var ownerAvatarEl = document.querySelector('.owner-avatar');
    var githubEl = document.querySelector('.socials-row a[href*="github.com"]');

    var meta = {
      blogName: (titleEl && titleEl.textContent.trim()) || cached.blogName || 'Sanctuary',
      ownerName: (ownerNameEl && ownerNameEl.textContent.trim()) || cached.ownerName || (titleEl && titleEl.textContent.trim()) || 'Sanctuary',
      badge: (ownerBadgeEl && ownerBadgeEl.textContent.trim()) || cached.badge || '',
      bio: (ownerBioEl && ownerBioEl.textContent.trim()) || cached.bio || '记录生活与思考的个人小站，欢迎常来逛逛～',
      avatar: (ownerAvatarEl && ownerAvatarEl.getAttribute('src')) || cached.avatar || '/api/thumb?src=%2Fowner_source%2Favatar.jpg&w=168',
      github: (githubEl && githubEl.getAttribute('href')) || cached.github || '/'
    };

    try {
      sessionStorage.setItem('cola_owner_meta', JSON.stringify(meta));
    } catch (e) {}
    return meta;
  }

  function mountProgressBar() {
    if (document.getElementById('colaProgress')) return;
    var bar = document.createElement('div');
    bar.id = 'colaProgress';
    bar.setAttribute('aria-hidden', 'true');
    document.body.appendChild(bar);

    var ticking = false;
    window.addEventListener('scroll', function () {
      if (ticking) return;
      ticking = true;
      requestAnimationFrame(function () {
        var doc = document.documentElement;
        var denom = Math.max(1, doc.scrollHeight - doc.clientHeight);
        var ratio = Math.max(0, Math.min(1, (window.scrollY || doc.scrollTop || 0) / denom));
        bar.style.width = (ratio * 100).toFixed(2) + '%';
        var av = document.querySelector('.cola-avatar');
        if (av) {
          av.style.transform = 'rotate(' + (ratio * 360).toFixed(1) + 'deg)';
        }
        ticking = false;
      });
    }, { passive: true });
  }

  function mountHeader() {
    var topBar = document.querySelector('.top-bar');
    if (!topBar || topBar.querySelector('.cola-header-inner')) return;

    var leftGroup = topBar.querySelector('.top-left-group');
    var actions = topBar.querySelector('.top-actions');
    var popover = topBar.querySelector('#themePopover');

    var inner = document.createElement('div');
    inner.className = 'cola-header-inner';

    var leftWrap = document.createElement('div');
    leftWrap.style.cssText = 'display:flex;align-items:center;gap:14px;min-width:0;';
    if (leftGroup) leftWrap.appendChild(leftGroup);

    /* Theme-Cola Search Box */
    var searchWrap = document.createElement('div');
    searchWrap.className = 'cola-search-wrap';
    searchWrap.innerHTML =
      '<div class="cola-search">' +
        '<input id="colaSearchInput" class="cola-search-input" type="text" placeholder="检索动态、日志或说说..." autocomplete="off">' +
        '<button type="button" id="colaSearchBtn" class="cola-search-btn" title="检索" aria-label="检索">' +
          '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><circle cx="11" cy="11" r="8"/><path d="m21 21-4.3-4.3"/></svg>' +
        '</button>' +
      '</div>' +
      '<div id="colaSearchLayer" class="cola-search-layer hidden">' +
        '<div class="cola-search-layer-head"><span>检索结果</span><button type="button" id="colaSearchClose" class="cola-search-close">关闭</button></div>' +
        '<ul id="colaSearchList" class="cola-search-list"></ul>' +
      '</div>';
    leftWrap.appendChild(searchWrap);

    var rightWrap = document.createElement('div');
    rightWrap.className = 'cola-header-right';

    /* Theme-Cola Horizontal Header Menu */
    var menu = document.createElement('ul');
    menu.className = 'cola-header-menu';
    menu.setAttribute('aria-label', '主导航');
    for (var i = 0; i < NAV_LINKS.length; i++) {
      var item = NAV_LINKS[i];
      var li = document.createElement('li');
      li.setAttribute('data-cola-nav', item.key);
      li.innerHTML = '<a href="' + item.href + '">' + item.svg + '<span>' + item.topLabel + '</span></a>';
      menu.appendChild(li);
    }
    rightWrap.appendChild(menu);
    if (actions) rightWrap.appendChild(actions);

    inner.appendChild(leftWrap);
    inner.appendChild(rightWrap);
    if (popover) inner.appendChild(popover);
    topBar.appendChild(inner);

    /* Search handler: only searches text content of feed/moments/logs */
    var ipt = document.getElementById('colaSearchInput');
    var btn = document.getElementById('colaSearchBtn');
    var layer = document.getElementById('colaSearchLayer');
    var listEl = document.getElementById('colaSearchList');
    var closeBtn = document.getElementById('colaSearchClose');

    function joinNodeTexts(root, selector) {
      var nodes = root.querySelectorAll(selector);
      var parts = [];
      for (var n = 0; n < nodes.length; n++) {
        var t = (nodes[n].textContent || '').replace(/\s+/g, ' ').trim();
        if (t) parts.push(t);
      }
      return parts.join(' ');
    }

    function collectSearchableEntries(main) {
      if (!main) return [];
      var entries = [];

      /* 1. Home feed items (#home-feed-container > article) */
      var homeFeed = main.querySelector('#home-feed-container');
      if (homeFeed) {
        var feedCards = homeFeed.querySelectorAll(':scope > article');
        for (var i = 0; i < feedCards.length; i++) {
          var card = feedCards[i];
          var txt = '';
          var kind = '动态';
          if (card.classList.contains('log-timeline-card')) {
            kind = '日志';
            txt = joinNodeTexts(card, '.log-card-title, .log-card-summary');
          } else if (card.id && card.id.indexOf('home-moment-') === 0) {
            kind = '说说';
            txt = joinNodeTexts(card, '.home-moment-body, .x-quote-text');
          } else if (card.id && card.id.indexOf('activity-') === 0) {
            kind = '动态';
            var divs = card.querySelectorAll(':scope > div');
            if (divs.length >= 2) {
              txt = (divs[1].textContent || '').replace(/\s+/g, ' ').trim();
            }
          }
          if (txt) entries.push({ el: card, kind: kind, text: txt });
        }
        return entries;
      }

      /* 2. Moments page (.qz-moment-card) */
      var momentCards = main.querySelectorAll('.qz-moment-card');
      if (momentCards.length) {
        for (var m = 0; m < momentCards.length; m++) {
          var mTxt = joinNodeTexts(momentCards[m], '.qz-body-text, .x-quote-text');
          if (mTxt) entries.push({ el: momentCards[m], kind: '说说', text: mTxt });
        }
        return entries;
      }

      /* 3. Logs list page (.log-timeline-card) */
      var logCards = main.querySelectorAll('.log-timeline-card');
      if (logCards.length) {
        for (var l = 0; l < logCards.length; l++) {
          var lTxt = joinNodeTexts(logCards[l], '.log-card-title, .log-card-summary');
          if (lTxt) entries.push({ el: logCards[l], kind: '日志', text: lTxt });
        }
        return entries;
      }

      /* 4. Log detail page (#logArticleBody) */
      var logBody = main.querySelector('#logArticleBody');
      if (logBody) {
        var blocks = logBody.querySelectorAll('h1, h2, h3, h4, p, li, blockquote, pre');
        for (var b = 0; b < blocks.length; b++) {
          var bTxt = (blocks[b].textContent || '').replace(/\s+/g, ' ').trim();
          if (bTxt) entries.push({ el: blocks[b], kind: '日志', text: bTxt });
        }
        return entries;
      }

      /* 5. Activity detail page (/activity/:id) */
      var actCards = main.querySelectorAll('section.m3-card');
      for (var a = 0; a < actCards.length; a++) {
        var ac = actCards[a];
        if (!ac.querySelector('.activity-tag')) continue;
        var aTxt = joinNodeTexts(ac, '.md-rich-body, h3, p');
        if (!aTxt) {
          var directDivs = ac.querySelectorAll(':scope > div');
          if (directDivs.length >= 2) {
            aTxt = (directDivs[1].textContent || '').replace(/\s+/g, ' ').trim();
          }
        }
        if (aTxt) entries.push({ el: ac, kind: '动态', text: aTxt });
      }
      return entries;
    }

    function runSearch() {
      var q = (ipt.value || '').trim();
      if (!q) {
        layer.classList.add('hidden');
        return;
      }
      var main = document.getElementById('pjaxMain');
      var entries = collectSearchableEntries(main);
      var lower = q.toLowerCase();
      listEl.innerHTML = '';
      var matched = 0;
      for (var c = 0; c < entries.length; c++) {
        var entry = entries[c];
        var txt = entry.text;
        var idx = txt.toLowerCase().indexOf(lower);
        if (idx !== -1) {
          matched++;
          var start = Math.max(0, idx - 14);
          var end = Math.min(txt.length, idx + q.length + 28);
          var snippet = txt.slice(start, end);
          var li = document.createElement('li');
          var badge = document.createElement('span');
          badge.className = 'cola-search-badge';
          badge.textContent = entry.kind;
          li.appendChild(badge);
          var before = snippet.slice(0, idx - start);
          var hit = snippet.slice(idx - start, idx - start + q.length);
          var after = snippet.slice(idx - start + q.length);
          li.appendChild(document.createTextNode((start > 0 ? '…' : '') + before));
          var mk = document.createElement('mark');
          mk.textContent = hit;
          li.appendChild(mk);
          li.appendChild(document.createTextNode(after + (end < txt.length ? '…' : '')));
          (function (targetEl) {
            li.addEventListener('click', function () {
              layer.classList.add('hidden');
              targetEl.scrollIntoView({ behavior: 'smooth', block: 'center' });
            });
          })(entry.el);
          listEl.appendChild(li);
          if (matched >= 12) break;
        }
      }
      if (!entries.length) {
        listEl.innerHTML = '<div class="cola-search-empty">当前页面没有可检索的动态、日志或说说</div>';
      } else if (!matched) {
        listEl.innerHTML = '<div class="cola-search-empty">未在动态、日志或说说中匹配到内容</div>';
      }
      layer.classList.remove('hidden');
    }

    if (ipt && btn && closeBtn) {
      ipt.addEventListener('keydown', function (e) {
        if (e.key === 'Enter') runSearch();
      });
      btn.addEventListener('click', runSearch);
      closeBtn.addEventListener('click', function () {
        layer.classList.add('hidden');
      });
      document.addEventListener('click', function (e) {
        if (!searchWrap.contains(e.target)) {
          layer.classList.add('hidden');
        }
      });
    }
  }

  function buildLeftSidebar(meta) {
    var left = document.createElement('aside');
    left.className = 'cola-left';
    left.setAttribute('aria-label', '个人资料与导航');

    var tag1 = meta.badge ? meta.badge : 'Sanctuary';
    var tag2 = 'Cola';

    var menuHtml = '';
    for (var i = 0; i < NAV_LINKS.length; i++) {
      var item = NAV_LINKS[i];
      menuHtml +=
        '<li data-cola-nav="' + item.key + '">' +
          '<a href="' + item.href + '"><span>' + item.sideLabel + '</span>' + item.svg + '</a>' +
        '</li>';
    }

    left.innerHTML =
      '<div class="cola-block cola-profile">' +
        '<div class="cola-profile-info">' +
          '<img class="cola-avatar" src="' + meta.avatar + '" alt="' + meta.ownerName + '" onerror="this.style.visibility=\'hidden\'">' +
          '<div class="cola-intro">' +
            '<p class="cola-name" id="colaOwnerName"></p>' +
            '<div class="cola-tags">' +
              '<span class="cola-tag" id="colaTag1"></span>' +
              '<span class="cola-tag">' + tag2 + '</span>' +
            '</div>' +
          '</div>' +
        '</div>' +
        '<div class="cola-motto"><p id="colaMottoText"></p></div>' +
        '<div class="cola-github-bar">' +
          '<span class="line"></span>' +
          '<a id="colaGithubLink" href="' + meta.github + '" target="_blank" rel="noopener" title="主页 / GitHub">' +
            '<svg width="18" height="18" viewBox="0 0 24 24" fill="currentColor"><path d="M12 .5C5.65.5.5 5.65.5 12c0 5.08 3.29 9.39 7.86 10.91.57.1.78-.25.78-.55 0-.27-.01-1.16-.02-2.1-3.2.69-3.88-1.36-3.88-1.36-.52-1.33-1.28-1.69-1.28-1.69-1.05-.72.08-.7.08-.7 1.16.08 1.77 1.19 1.77 1.19 1.03 1.76 2.7 1.25 3.36.96.1-.75.4-1.25.73-1.54-2.55-.29-5.23-1.28-5.23-5.68 0-1.26.45-2.28 1.19-3.09-.12-.29-.52-1.46.11-3.05 0 0 .97-.31 3.18 1.18a11.08 11.08 0 0 1 5.79 0c2.21-1.49 3.18-1.18 3.18-1.18.63 1.59.23 2.76.11 3.05.74.81 1.19 1.83 1.19 3.09 0 4.41-2.69 5.39-5.25 5.67.41.36.78 1.06.78 2.14 0 1.55-.01 2.79-.01 3.17 0 .31.21.66.79.55A11.51 11.51 0 0 0 23.5 12C23.5 5.65 18.35.5 12 .5z"/></svg>' +
          '</a>' +
          '<span class="line"></span>' +
        '</div>' +
        '<div class="cola-statics">' +
          '<a href="/moments"><span class="cola-stat-icon"><svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/></svg></span><span>说说</span></a>' +
          '<a href="/logs"><span class="cola-stat-icon"><svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M4 19.5v-15A2.5 2.5 0 0 1 6.5 2H20v20H6.5a2.5 2.5 0 0 1 0-5H20"/></svg></span><span>日志</span></a>' +
          '<a href="/albums"><span class="cola-stat-icon"><svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect width="18" height="18" x="3" y="3" rx="2"/><circle cx="9" cy="9" r="2"/><path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/></svg></span><span>相册</span></a>' +
        '</div>' +
      '</div>' +
      '<div class="cola-block">' +
        '<ul class="cola-left-menu">' + menuHtml + '</ul>' +
      '</div>' +
      '<div class="cola-block cola-site">' +
        '<h5 class="cola-site-title"><span>站点信息</span><svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="12" cy="12" r="10"/><path d="M12 16v-4"/><path d="M12 8h.01"/></svg></h5>' +
        '<p class="cola-site-row"><span>站点名称</span><span id="colaSiteName"></span></p>' +
        '<p class="cola-site-row"><span>当前主题</span><span>Theme-Cola</span></p>' +
        '<p class="cola-site-row"><span>显示模式</span><span id="colaModeLabel">日间</span></p>' +
        '<p class="cola-site-row"><span>样式版本</span><span>v1.0.0</span></p>' +
      '</div>';

    left.querySelector('#colaOwnerName').textContent = meta.ownerName;
    left.querySelector('#colaTag1').textContent = tag1;
    left.querySelector('#colaMottoText').textContent = '“' + meta.bio + '”';
    left.querySelector('#colaSiteName').textContent = meta.blogName;

    return left;
  }

  function buildRightSidebar(meta) {
    var right = document.createElement('aside');
    right.className = 'cola-right';
    right.setAttribute('aria-label', '公告与小组件');

    right.innerHTML =
      '<div class="cola-block">' +
        '<div class="cola-board-title">' +
          '<span>公告栏</span>' +
          '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m3 11 18-5v12L3 14v-3z"/><path d="M11.6 16.8a3 3 0 1 1-5.8-1.6"/></svg>' +
        '</div>' +
        '<div class="cola-board-content" id="colaBoardContent"></div>' +
      '</div>' +
      '<div id="colaMusicSlot" class="cola-block cola-music-slot"></div>' +
      '<div class="cola-operate-items">' +
        '<button type="button" id="colaBackTopBtn" class="cola-operate-item backtop">' +
          '<svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="m18 15-6-6-6 6"/></svg>' +
          '<span>回到顶部</span>' +
        '</button>' +
        '<a href="/guestbook" id="colaGuestbookBtn" class="cola-operate-item turn-comment">' +
          '<svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/></svg>' +
          '<span>去留言板</span>' +
        '</a>' +
      '</div>' +
      '<div class="cola-block cola-right-site">' +
        '<div class="cola-right-power">' +
          '<span>Power By <a href="https://github.com/sankuchuari/sanctuary-core/" target="_blank" rel="noopener noreferrer">Sanctuary</a></span>' +
          '<span>Theme：<a href="https://github.com/sankuchuari/sanctuary-core/tree/main/styles/Theme-Cola.style" target="_blank" rel="noopener noreferrer">Cola</a></span>' +
        '</div>' +
        '<p class="cola-right-refer">Inspired by hexo-theme-cola</p>' +
      '</div>';

    right.querySelector('#colaBoardContent').textContent =
      'Hello~ 欢迎来到 ' + meta.blogName + '！' + (meta.bio ? ' ' + meta.bio : '');

    right.querySelector('#colaBackTopBtn').addEventListener('click', function () {
      window.scrollTo({ top: 0, behavior: 'smooth' });
    });

    return right;
  }

  function syncMusicPlayerDock() {
    var mp = document.getElementById('musicPlayerWrap');
    var slot = document.getElementById('colaMusicSlot');
    var topActions = document.querySelector('.top-actions');
    if (!mp || !slot || !topActions) return;

    var rightHidden =
      document.documentElement.classList.contains('cola-hide-sidebars') ||
      document.documentElement.classList.contains('cola-is-article');

    if (desktopMQ.matches && !rightHidden) {
      if (mp.parentNode !== slot) {
        slot.appendChild(mp);
      }
      slot.style.display = 'block';
    } else {
      if (mp.parentNode !== topActions) {
        topActions.insertBefore(mp, topActions.firstChild);
      }
      slot.style.display = 'none';
    }
  }

  function syncRouteState() {
    var path = normalizePath(window.location.pathname);
    var route = (document.body && document.body.getAttribute('data-sc-route')) || '';
    var layout = (document.body && document.body.getAttribute('data-sc-layout')) || '';
    var isLive = route === 'live' || path === '/live' || path.indexOf('/live/') === 0 || !!document.querySelector('.live-room-shell');
    var hideSidebars = layout === 'wide' || layout === 'blank' || route === 'edit-diaries' || path.indexOf('/edit/diaries') === 0 || isLive;
    var isArticle = layout === 'article' || route === 'log-detail' || path.indexOf('/log/') === 0;
    document.documentElement.classList.toggle('cola-hide-sidebars', hideSidebars);
    document.documentElement.classList.toggle('cola-is-live', isLive);
    document.documentElement.classList.toggle('cola-is-article', isArticle);

    var navItems = document.querySelectorAll('[data-cola-nav]');
    for (var i = 0; i < navItems.length; i++) {
      var el = navItems[i];
      var a = el.querySelector('a');
      if (!a) continue;
      el.classList.toggle('active', isActiveRoute(path, a.getAttribute('href')));
    }

    var modeLabel = document.getElementById('colaModeLabel');
    if (modeLabel) {
      modeLabel.textContent = document.documentElement.getAttribute('data-theme') === 'dark' ? '夜间' : '日间';
    }

    /* Refresh cached owner info when visiting home page */
    if (path === '/') {
      var meta = loadOwnerMeta();
      var nameEl = document.getElementById('colaOwnerName');
      var mottoEl = document.getElementById('colaMottoText');
      var siteEl = document.getElementById('colaSiteName');
      var avEl = document.querySelector('.cola-avatar');
      if (nameEl) nameEl.textContent = meta.ownerName;
      if (mottoEl) mottoEl.textContent = '“' + meta.bio + '”';
      if (siteEl) siteEl.textContent = meta.blogName;
      if (avEl && meta.avatar) avEl.src = meta.avatar;
    }

    syncMusicPlayerDock();
  }

  function mountShell() {
    if (SHELL_MOUNTED) {
      syncRouteState();
      return;
    }
    var container = document.querySelector('.container');
    var main = document.getElementById('pjaxMain');
    if (!container || !main) return;

    SHELL_MOUNTED = true;
    var meta = loadOwnerMeta();

    mountProgressBar();
    mountHeader();

    var grid = document.createElement('div');
    grid.className = 'cola-main-grid';

    var left = buildLeftSidebar(meta);
    var right = buildRightSidebar(meta);

    container.insertBefore(grid, main);
    grid.appendChild(left);
    grid.appendChild(main);
    grid.appendChild(right);

    syncRouteState();

    if (typeof desktopMQ.addEventListener === 'function') {
      desktopMQ.addEventListener('change', syncMusicPlayerDock);
    }

    /* Observe PJAX main content replacements & theme changes */
    if (typeof MutationObserver !== 'undefined') {
      new MutationObserver(function () {
        syncRouteState();
      }).observe(main, { childList: true });

      new MutationObserver(function () {
        var modeLabel = document.getElementById('colaModeLabel');
        if (modeLabel) {
          modeLabel.textContent = document.documentElement.getAttribute('data-theme') === 'dark' ? '夜间' : '日间';
        }
      }).observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme'] });
    }

    window.addEventListener('popstate', syncRouteState);
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', mountShell);
  } else {
    mountShell();
  }
})();
