
    async function deleteDiaryCard(id, btn) {
    const ok = await window.openM3ConfirmModal({
      title: '删除日志',
      desc: '确定删除这篇日志吗？删除后无法恢复。',
      confirmText: '确认删除'
    });
    if (!ok) return;
    if (btn) btn.disabled = true;
    try {
      const res = await fetch('/api/owner/diary/' + id, { method: 'DELETE' });
      if (res.ok) {
        const card = document.getElementById('log-card-' + id);
        if (card) card.remove();
        const navItem = document.querySelector(`.tl-nav-item[data-target="log-card-${id}"]`);
        if (navItem) navItem.remove();
      } else {
        alert(await res.text());
      }
    } finally {
      if (btn) btn.disabled = false;
    }
  }

  async function deleteMomentCard(id, btn) {
    const ok = await window.openM3ConfirmModal({
      title: '删除说说',
      desc: '确定彻底删除这条说说及关联动态和评论？',
      confirmText: '确认删除'
    });
    if (!ok) return;
    if (btn) btn.disabled = true;
    try {
      const res = await fetch('/api/owner/moment/' + id, { method: 'DELETE' });
      if (res.ok) {
        const m1 = document.getElementById('moment-' + id);
        if (m1) m1.remove();
        const m2 = document.getElementById('home-moment-' + id);
        if (m2) m2.remove();
      } else {
        alert(await res.text());
      }
    } finally {
      if (btn) btn.disabled = false;
    }
  }

  async function sendLike(targetType, targetId, btnEl) {
    try {
      const res = await fetch('/api/like', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ target_type: targetType, target_id: targetId })
      });
      if (res.status === 401) {
        alert('请先登录后再点赞');
        return;
      }
      if (res.ok) {
        const data = await res.json();
        const span = btnEl.querySelector('.like-count');
        if (span) span.textContent = data.likes;
        btnEl.classList.toggle('liked', !!data.liked);
        if (data.liked) {
          btnEl.style.background = 'var(--md-sys-color-secondary-container)';
          btnEl.style.color = 'var(--md-sys-color-on-secondary-container)';
          btnEl.style.borderColor = 'var(--md-sys-color-primary)';
        } else {
          btnEl.style.background = '';
          btnEl.style.color = '';
          btnEl.style.borderColor = '';
        }
      }
    } catch (_) {}
  }

  window.setCommentReply = (targetType, targetId, commentUid, username) => {
    const inp = targetType === 'moment' && document.getElementById(`qz-comment-input-${targetId}`)
      ? document.getElementById(`qz-comment-input-${targetId}`)
      : document.getElementById(`card-comment-input-${targetType}-${targetId}`);
    const bar = targetType === 'moment' && document.getElementById(`qz-reply-bar-${targetId}`)
      ? document.getElementById(`qz-reply-bar-${targetId}`)
      : document.getElementById(`card-reply-bar-${targetType}-${targetId}`);
    if (!inp) return;
    inp.dataset.parentId = commentUid || '';
    inp.dataset.replyTo = username || '';
    if (bar) {
      bar.style.display = 'flex';
      const label = bar.querySelector('.reply-target-name');
      if (label) label.textContent = `@${username}`;
    }
    inp.focus();
  };

  window.clearCommentReply = (targetType, targetId) => {
    const inp = targetType === 'moment' && document.getElementById(`qz-comment-input-${targetId}`)
      ? document.getElementById(`qz-comment-input-${targetId}`)
      : document.getElementById(`card-comment-input-${targetType}-${targetId}`);
    const bar = targetType === 'moment' && document.getElementById(`qz-reply-bar-${targetId}`)
      ? document.getElementById(`qz-reply-bar-${targetId}`)
      : document.getElementById(`card-reply-bar-${targetType}-${targetId}`);
    if (inp) {
      delete inp.dataset.parentId;
      delete inp.dataset.replyTo;
    }
    if (bar) bar.style.display = 'none';
  };

  window.deleteComment = async (commentUid, btnEl) => {
    if (!commentUid) return;
    const ok = await window.openM3ConfirmModal({
      title: '删除评论',
      desc: '确定删除这条评论吗？',
      confirmText: '确认删除'
    });
    if (!ok) return;
    if (btnEl) btnEl.disabled = true;
    try {
      const res = await fetch('/api/comment/' + encodeURIComponent(commentUid), { method: 'DELETE' });
      if (!res.ok) {
        alert(await res.text());
        return;
      }
      const row = btnEl ? btnEl.closest('.qz-comment-line, .card-comment-item') : document.getElementById('comment-' + commentUid);
      const qzList = row ? row.closest('.qz-comments-list') : null;
      const cardList = row ? row.closest('.card-comments-list') : null;
      if (row) row.remove();
      if (qzList && qzList.id && qzList.id.startsWith('qz-comments-list-')) {
        const tid = qzList.id.replace('qz-comments-list-', '');
        const heatEl = document.getElementById(`qz-heat-${tid}`);
        if (heatEl) {
          const oldC = parseInt(heatEl.dataset.comments || '1', 10);
          window.updateQzoneHeat(tid, Math.max(0, oldC - 1), null, null);
        }
        if (qzList.children.length === 0) qzList.style.display = 'none';
      }
      if (cardList && cardList.children.length === 0) cardList.style.display = 'none';
    } finally {
      if (btnEl) btnEl.disabled = false;
    }
  };

  async function submitCardComment(targetType, targetId, btnEl) {
    const inp = document.getElementById(`card-comment-input-${targetType}-${targetId}`) || btnEl.previousElementSibling;
    const content = (inp && inp.value || '').trim();
    if (!content) return;
    const parent_id = (inp && inp.dataset.parentId) || null;
    const reply_to = (inp && inp.dataset.replyTo) || null;
    btnEl.disabled = true;
    try {
      const res = await fetch('/api/comment', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ target_type: targetType, target_id: targetId, content, parent_id, reply_to })
      });
      if (res.ok) {
        const data = await res.json();
        let listEl = document.getElementById(`card-comments-list-${targetType}-${targetId}`);
        if (!listEl) {
          const replyBar = document.getElementById(`card-reply-bar-${targetType}-${targetId}`);
          listEl = document.createElement('div');
          listEl.id = `card-comments-list-${targetType}-${targetId}`;
          listEl.className = 'card-comments-list';
          listEl.style.cssText = 'margin-top:10px;padding:8px 12px;border-radius:14px;background:var(--md-sys-color-surface-container);';
          if (replyBar && replyBar.parentNode) replyBar.parentNode.insertBefore(listEl, replyBar);
        }
        listEl.style.display = 'block';
        const row = document.createElement('div');
        row.className = 'card-comment-item';
        if (data.comment_uid) row.id = 'comment-' + data.comment_uid;
        row.style.cssText = 'font-size:13px;line-height:1.5;padding:4px 0;';
        const authorEl = document.createElement('strong');
        authorEl.style.color = 'var(--md-sys-color-primary)';
        authorEl.textContent = data.username || '';
        row.appendChild(authorEl);
        if (data.reply_to) {
          const repSpan = document.createElement('span');
          repSpan.style.cssText = 'color:var(--md-sys-color-outline);font-size:12px;';
          repSpan.textContent = ` 回复 @${data.reply_to}`;
          row.appendChild(repSpan);
        }
        row.appendChild(document.createTextNode('：'));
        const contentEl = document.createElement('span');
        contentEl.textContent = data.content || content;
        row.appendChild(contentEl);
        if (data.comment_uid) {
          const repBtn = document.createElement('button');
          repBtn.type = 'button';
          repBtn.style.cssText = 'border:none;background:transparent;color:var(--md-sys-color-primary);font-size:11px;cursor:pointer;margin-left:8px;padding:0;';
          repBtn.textContent = '回复';
          repBtn.onclick = () => window.setCommentReply(targetType, targetId, data.comment_uid, data.username || '');
          row.appendChild(repBtn);
          const delBtn = document.createElement('button');
          delBtn.type = 'button';
          delBtn.style.cssText = 'border:none;background:transparent;color:var(--md-sys-color-error);font-size:11px;cursor:pointer;margin-left:6px;padding:0;';
          delBtn.textContent = '删除';
          delBtn.onclick = () => window.deleteComment(data.comment_uid, delBtn);
          row.appendChild(delBtn);
        }
        listEl.appendChild(row);
        if (inp) inp.value = '';
        window.clearCommentReply(targetType, targetId);
      } else {
        let errMsg = '';
        try {
          const rawErr = await res.text();
          try {
            const parsed = JSON.parse(rawErr);
            if (parsed && parsed.muted_until) {
              window.__USER_MUTED_UNTIL__ = Number(parsed.muted_until) || 0;
              if (typeof window.__syncMuteState === 'function') window.__syncMuteState();
            }
            errMsg = (parsed && parsed.error) || rawErr;
          } catch (_) {
            errMsg = rawErr;
          }
        } catch (_) {}
        alert(errMsg || '发送失败');
      }
    } finally {
      btnEl.disabled = false;
    }
  }

  function escHtml(s) {
    return String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
  }

  function sanitizeEmbedHtml(htmlStr, localImageMap) {
    const map = localImageMap || {};
    let s = String(htmlStr || '');
    s = s.replace(/<div\b[^>]*(?:sx-ct-s|sx-ct-e|sx-pr-s|sx-pr-e)[^>]*>\s*<\/div>/gi, '');
    s = s.replace(/([^>\s])(?:[ \t]*(?:&nbsp;|&#160;)[ \t]*)+(?=<\/(?:div|p|span|li|h[1-6])>|<br\b|\n|$)/gi, '$1');
    s = s.replace(/<(script|object|embed|applet|base|meta|link|form)\b[^>]*>[\s\S]*?<\/\1>/gi, '');
    s = s.replace(/<\/?(script|object|embed|applet|base|meta|link|form)\b[^>]*>/gi, '');
    s = s.replace(/\s(on[a-z]+|formaction)\s*=\s*("[^"]*"|'[^']*'|[^\s>]+)/gi, '');
    s = s.replace(/\s(href|src|xlink:href)\s*=\s*(["'])\s*(?:javascript|vbscript|data\s*:\s*text\/html):[^"']*\2/gi, '');
    s = s.replace(/\bsrc=(["'])([^"']+)\1/gi, (m, q, fname) => `src=${q}${map[fname] || fname}${q}`);
    return s;
  }

  const SAFE_HTML_TAG_RE = /<\/?(?:a|abbr|article|aside|audio|b|bdi|bdo|big|blockquote|br|caption|center|cite|code|col|colgroup|data|dd|del|details|dfn|div|dl|dt|em|figcaption|figure|font|footer|h[1-6]|header|hr|i|iframe|img|ins|kbd|li|main|mark|nav|ol|p|pre|q|rp|rt|ruby|s|samp|section|small|source|span|strong|style|sub|summary|sup|svg|path|circle|rect|line|polygon|polyline|g|table|tbody|td|tfoot|th|thead|time|tr|u|ul|var|video|wbr)\b[^>]*>/gi;

  function renderInlineRich(raw, localImageMap) {
    const map = localImageMap || {};
    const tokens = [];
    const pushTok = (html) => {
      tokens.push(html);
      return `@@TOK_${tokens.length - 1}@@`;
    };

    // 1. 保护内嵌 HTML 标签及 <style>/<svg> 块
    let s = raw.replace(/<(style|svg)\b[^>]*>[\s\S]*?<\/\1>/gi, (blk) => pushTok(sanitizeEmbedHtml(blk, map)));
    s = s.replace(SAFE_HTML_TAG_RE, (tag) => pushTok(sanitizeEmbedHtml(tag, map)));

    // 2. 保护嵌套徽章链接 [![alt](imgUrl)](linkUrl)
    s = s.replace(/\[!\[([^\]]*)\]\(([^)]+)\)\]\(([^)]+)\)/g, (_, alt, imgUrl, linkUrl) => {
      const cleanImg = imgUrl.replace(/\\&/g, '&');
      const cleanLink = linkUrl.replace(/\\&/g, '&');
      return pushTok(
        `<a href="${escHtml(cleanLink)}" target="_blank" rel="noopener" style="display:inline-block;vertical-align:middle;margin:2px 4px 2px 0;"><img src="${escHtml(cleanImg)}" alt="${escHtml(alt)}" style="height:24px;width:auto;border-radius:4px;margin:0;"></a>`
      );
    });

    // 3. 保护独立 Markdown 图片 / Shields.io 徽章 ![alt](imgUrl)
    s = s.replace(/!\[([^\]]*)\]\(([^)]+)\)/g, (_, alt, imgUrl) => {
      const cleanImg = imgUrl.replace(/\\&/g, '&');
      const isBadge = cleanImg.includes('shields.io') || cleanImg.includes('badge');
      const style = isBadge
        ? 'height:24px;width:auto;border-radius:4px;display:inline-block;vertical-align:middle;margin:2px 4px 2px 0;'
        : 'max-width:100%;border-radius:12px;margin:6px 0;';
      return pushTok(`<img src="${escHtml(map[cleanImg] || cleanImg)}" alt="${escHtml(alt)}" style="${style}">`);
    });

    // 4. 行内代码、粗体、斜体、普通链接
    s = escHtml(s)
      .replace(/`([^`]+)`/g, '<code>$1</code>')
      .replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>')
      .replace(/\*([^*]+)\*/g, '<em>$1</em>')
      .replace(/\[([^\]]+)\]\(([^)]+)\)/g, '<a href="$2" target="_blank" rel="noopener">$1</a>');

    tokens.forEach((t, i) => {
      s = s.replace(`@@TOK_${i}@@`, t);
    });
    return s;
  }

  function highlightCodeBlock(code, lang) {
    const l = (lang || '').toLowerCase().trim();
    if (window.hljs) {
      try {
        if (l && window.hljs.getLanguage(l)) {
          return window.hljs.highlight(code, { language: l, ignoreIllegals: true }).value;
        }
        return window.hljs.highlightAuto(code).value;
      } catch (_) {}
    }
    return escHtml(code);
  }

  function renderMarkdownFull(md, localImageMap) {
    const QZONE_PLACEHOLDER_RE = /<div\b[^>]*(?:sx-ct-s|sx-ct-e|sx-pr-s|sx-pr-e)[^>]*>\s*<\/div>/gi;
    const lines = String(md || '').split('\n').reduce((acc, ln) => {
      if (!ln.trim()) {
        acc.push(ln);
        return acc;
      }
      const cleaned = ln
        .replace(QZONE_PLACEHOLDER_RE, '')
        .replace(/([^>\s])(?:[ \t]*(?:&nbsp;|&#160;)[ \t]*)+(?=<\/(?:div|p|span|li|h[1-6])>|<br\b|$)/gi, '$1');
      if (cleaned.trim()) acc.push(cleaned);
      return acc;
    }, []);
    const out = [];
    let i = 0;
    const BLOCK_HTML_RE = /^<(div|section|article|aside|header|footer|nav|main|details|summary|table|figure|figcaption|center|style|svg|blockquote|pre|ul|ol|dl|form|iframe|video|audio|h[1-6]|p)\b/i;
    const VOID_HTML_RE = /^<(img|br|hr|source|input|meta|link)\b/i;

    while (i < lines.length) {
      const raw = lines[i];
      const t = raw.trim();

      // A. 多行代码块 ```
      if (t.startsWith('```')) {
        const lang = t.slice(3).trim();
        const buf = [];
        i++;
        while (i < lines.length && !lines[i].trim().startsWith('```')) {
          buf.push(lines[i]);
          i++;
        }
        if (i < lines.length) i++;
        const badge = lang
          ? `<div style="font-size:11px;color:var(--md-sys-color-primary);margin-bottom:4px;font-weight:600;">${escHtml(lang)}</div>`
          : '';
        out.push(`<pre>${badge}<code>${highlightCodeBlock(buf.join('\n'), lang)}</code></pre>`);
        continue;
      }

      // B. Markdown 表格 (| col1 | col2 | + | --- | --- |)
      if (
        t.startsWith('|') &&
        i + 1 < lines.length &&
        /^\|?[\s:-]+\|[\s|:-]+\|?$/.test(lines[i + 1].trim())
      ) {
        const parseRow = (rowStr) =>
          rowStr
            .trim()
            .replace(/^\|/, '')
            .replace(/\|$/, '')
            .split('|')
            .map((c) => c.trim());

        const headers = parseRow(raw);
        i += 2;
        const bodyRows = [];
        while (i < lines.length && lines[i].trim().startsWith('|')) {
          bodyRows.push(parseRow(lines[i]));
          i++;
        }

        const ths = headers.map((h) => `<th>${renderInlineRich(h, localImageMap)}</th>`).join('');
        const trs = bodyRows
          .map(
            (r) =>
              `<tr>${r.map((c) => `<td>${renderInlineRich(c, localImageMap)}</td>`).join('')}</tr>`
          )
          .join('');
        out.push(`<div class="md-table-wrap"><table class="md-table"><thead><tr>${ths}</tr></thead><tbody>${trs}</tbody></table></div>`);
        continue;
      }

      // C. 内嵌 HTML 块（支持单行或多行嵌套标签：div/details/table/style/svg/section/center 等）
      const htmlMatch = t.match(BLOCK_HTML_RE);
      if (htmlMatch) {
        const tagName = htmlMatch[1].toLowerCase();
        const openRe = new RegExp(`<${tagName}\\b(?![^>]*\\/>)`, 'gi');
        const closeRe = new RegExp(`<\\/${tagName}\\s*>`, 'gi');
        let depth = 0;
        const countBalance = (line) => {
          const opens = (line.match(openRe) || []).length;
          const closes = (line.match(closeRe) || []).length;
          return opens - closes;
        };
        depth += countBalance(raw);
        if (depth <= 0) {
          out.push(sanitizeEmbedHtml(raw, localImageMap));
          i++;
          continue;
        }
        const buf = [raw];
        let j = i + 1;
        while (j < lines.length && depth > 0) {
          buf.push(lines[j]);
          depth += countBalance(lines[j]);
          j++;
        }
        const blockText = buf.join('\n');
        const simpleWrap = blockText.match(/^<(div|center)\b([^>]*)>\n([\s\S]*)\n<\/\1>$/i);
        if (simpleWrap && !/<[a-z][\s\S]*>/i.test(simpleWrap[3])) {
          const inner = simpleWrap[3]
            .split('\n')
            .map((l) => renderInlineRich(l, localImageMap))
            .join('<br>');
          out.push(sanitizeEmbedHtml(`<${simpleWrap[1]}${simpleWrap[2]}>${inner}</${simpleWrap[1]}>`, localImageMap));
        } else {
          out.push(sanitizeEmbedHtml(blockText, localImageMap));
        }
        i = j;
        continue;
      }
      if (VOID_HTML_RE.test(t) || t.startsWith('<!--')) {
        out.push(sanitizeEmbedHtml(raw, localImageMap));
        i++;
        continue;
      }

      if (!t) {
        out.push('<div style="height:8px;"></div>');
      } else if (t === '---' || t === '***') {
        out.push('<hr>');
      } else if (raw.startsWith('### ')) {
        out.push(`<h3>${renderInlineRich(raw.slice(4), localImageMap)}</h3>`);
      } else if (raw.startsWith('## ')) {
        out.push(`<h2>${renderInlineRich(raw.slice(3), localImageMap)}</h2>`);
      } else if (raw.startsWith('# ')) {
        out.push(`<h1>${renderInlineRich(raw.slice(2), localImageMap)}</h1>`);
      } else if (raw.startsWith('> ')) {
        out.push(`<blockquote>${renderInlineRich(raw.slice(2), localImageMap)}</blockquote>`);
      } else if (raw.startsWith('- ') || raw.startsWith('* ')) {
        out.push(`<div>• ${renderInlineRich(raw.slice(2), localImageMap)}</div>`);
      } else {
        out.push(`<div>${renderInlineRich(raw, localImageMap)}</div>`);
      }
      i++;
    }
    return out.join('');
  }
    window.updateQzoneHeat = (targetId, commentCnt, likesCnt, viewsCnt) => {
      const el = document.getElementById(`qz-heat-${targetId}`);
      if (!el) return;
      const c = typeof commentCnt === 'number' ? commentCnt : parseInt(el.dataset.comments || '0', 10);
      el.dataset.comments = String(c);
      const l = typeof likesCnt === 'number' ? likesCnt : parseInt(el.dataset.likes || '0', 10);
      el.dataset.likes = String(l);
      const v = typeof viewsCnt === 'number' ? viewsCnt : parseInt(el.dataset.views || '0', 10);
      el.dataset.views = String(v);
      const heat = Math.pow(2, Math.min(c, 30)) + 3 * l + v;
      el.textContent = `🔥 热度 ${heat}°C`;
    };

    window.toggleQzoneLike = async (targetType, targetId, btn) => {
      try {
        const res = await fetch('/api/like', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ target_type: targetType, target_id: targetId })
        });
        if (res.status === 401) {
          alert('请先登录后再点赞');
          return;
        }
        if (!res.ok) {
          alert(await res.text());
          return;
        }
        const data = await res.json();
        btn.classList.toggle('liked', !!data.liked);
        const svg = btn.querySelector('svg');
        if (svg) svg.setAttribute('fill', data.liked ? 'currentColor' : 'none');

        window.updateQzoneHeat(targetId, null, data.likes || 0, null);

        const row = document.getElementById(`qz-likes-row-${targetId}`);
        if (!row) return;
        const users = data.liked_users || [];
        if (users.length === 0 && (!data.likes || data.likes <= 0)) {
          row.style.display = 'none';
          return;
        }
        row.style.display = 'flex';
        const text = users.length > 1
          ? `${users.slice(0, 12).join('、')} 等${Math.max(data.likes, users.length)}人赞了`
          : users.length === 1
            ? `${users[0]} 赞了`
            : `${data.likes} 人赞了`;
        row.innerHTML = `
          <svg class="qz-likes-icon" width="16" height="16" viewBox="0 0 24 24" fill="currentColor">
            <path d="M2 20h2c.55 0 1-.45 1-1v-9c0-.55-.45-1-1-1H2v11zm19.83-7.12c.11-.25.17-.52.17-.8V11c0-1.1-.9-2-2-2h-5.5l.92-4.65c.05-.22.02-.46-.08-.66-.23-.45-.52-.86-.88-1.22L14 2 7.59 8.41C7.21 8.79 7 9.3 7 9.83v7.84C7 18.95 8.05 20 9.34 20h8.11c.7 0 1.36-.37 1.72-.97l2.66-6.15z"/>
          </svg>
          <span>${text}</span>
        `;
      } catch (e) {
        console.error(e);
      }
    };

    window.submitQzoneComment = async (targetType, targetId) => {
      const input = document.getElementById(`qz-comment-input-${targetId}`);
      if (!input) return;
      const content = input.value.trim();
      if (!content) return;
      const parent_id = input.dataset.parentId || null;
      const reply_to = input.dataset.replyTo || null;

      input.disabled = true;
      try {
        const res = await fetch('/api/comment', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ target_type: targetType, target_id: targetId, content, parent_id, reply_to })
        });
        if (res.status === 401) {
          alert('请先登录后再评论');
          return;
        }
        if (!res.ok) {
          alert(await res.text());
          return;
        }
        const data = await res.json();
        const list = document.getElementById(`qz-comments-list-${targetId}`);
        if (list) {
          list.style.display = 'flex';
          const line = document.createElement('div');
          line.className = 'qz-comment-line';
          if (data.comment_uid) line.id = `comment-${data.comment_uid}`;

          const uname = data.username || window.__CURRENT_USERNAME__ || '我';
          const av = (data.avatar_url || '').trim();
          if (av) {
            const img = document.createElement('img');
            img.className = 'qz-comment-avatar';
            img.src = av;
            img.alt = uname;
            line.appendChild(img);
          } else {
            const badge = document.createElement('span');
            badge.className = 'qz-comment-avatar qz-comment-avatar-fallback';
            badge.textContent = uname.slice(0, 1);
            line.appendChild(badge);
          }

          const authorSpan = document.createElement('span');
          authorSpan.className = 'qz-comment-author';
          authorSpan.textContent = uname;
          line.appendChild(authorSpan);

          if (data.reply_to) {
            const rep = document.createElement('span');
            rep.style.cssText = 'color:var(--md-sys-color-outline);margin:0 4px;font-size:12px;';
            rep.textContent = `回复 @${data.reply_to}`;
            line.appendChild(rep);
          }

          line.appendChild(document.createTextNode(': '));
          const textSpan = document.createElement('span');
          textSpan.className = 'qz-comment-text';
          textSpan.textContent = data.content || content;
          line.appendChild(textSpan);

          if (data.comment_uid) {
            const replyBtn = document.createElement('button');
            replyBtn.type = 'button';
            replyBtn.textContent = '回复';
            replyBtn.style.cssText = 'border:none;background:transparent;color:var(--md-sys-color-primary);font-size:11px;cursor:pointer;margin-left:8px;padding:0;';
            replyBtn.onclick = () => window.setCommentReply(targetType, targetId, data.comment_uid, uname);
            line.appendChild(replyBtn);

            const delBtn = document.createElement('button');
            delBtn.type = 'button';
            delBtn.textContent = '删除';
            delBtn.style.cssText = 'border:none;background:transparent;color:var(--md-sys-color-error);font-size:11px;cursor:pointer;margin-left:6px;padding:0;';
            delBtn.onclick = () => window.deleteComment(data.comment_uid, delBtn);
            line.appendChild(delBtn);
          }

          list.appendChild(line);

          const heatEl = document.getElementById(`qz-heat-${targetId}`);
          const oldComments = parseInt(heatEl?.dataset.comments || '0', 10);
          window.updateQzoneHeat(targetId, oldComments + 1, null, null);
        }
        input.value = '';
        window.clearCommentReply(targetType, targetId);
      } finally {
        input.disabled = false;
        input.focus();
      }
    };

    (() => {
      let lbItems = [];
      let lbIdx = 0;
      let lbAnimating = false;

      function ensureLightboxDom() {
        let lb = document.getElementById('m3GalleryLightbox');
        if (lb) return lb;
        lb = document.createElement('div');
        lb.id = 'm3GalleryLightbox';
        lb.className = 'm3-lb-backdrop';
        lb.innerHTML = `
          <button type="button" class="m3-lb-close" id="m3LbClose" aria-label="关闭">×</button>
          <button type="button" class="m3-lb-nav m3-lb-prev" id="m3LbPrev" aria-label="上一张">‹</button>
          <button type="button" class="m3-lb-nav m3-lb-next" id="m3LbNext" aria-label="下一张">›</button>
          <div class="m3-lb-stage" id="m3LbStage"></div>
          <div class="m3-lb-dots" id="m3LbDots"></div>
        `;
        document.body.appendChild(lb);
        lb.addEventListener('click', (e) => { if (e.target === lb) closeGalleryLightbox(); });
        document.getElementById('m3LbClose').onclick = closeGalleryLightbox;
        document.getElementById('m3LbPrev').onclick = (e) => { e.stopPropagation(); stepGalleryLightbox(-1); };
        document.getElementById('m3LbNext').onclick = (e) => { e.stopPropagation(); stepGalleryLightbox(1); };
        document.addEventListener('keydown', (e) => {
          const box = document.getElementById('m3GalleryLightbox');
          if (!box || !box.classList.contains('open')) return;
          if (e.key === 'Escape') closeGalleryLightbox();
          else if (e.key === 'ArrowLeft') stepGalleryLightbox(-1);
          else if (e.key === 'ArrowRight') stepGalleryLightbox(1);
        });
        return lb;
      }

      function closeGalleryLightbox() {
        const lb = document.getElementById('m3GalleryLightbox');
        if (!lb) return;
        lb.querySelectorAll('video').forEach((v) => { try { v.pause(); } catch (_) {} });
        lb.classList.remove('open');
        setTimeout(() => { if (!lb.classList.contains('open')) lb.style.display = 'none'; }, 220);
      }

      function renderGalleryLightboxItem() {
        const stage = document.getElementById('m3LbStage');
        const prevBtn = document.getElementById('m3LbPrev');
        const nextBtn = document.getElementById('m3LbNext');
        const dotsRow = document.getElementById('m3LbDots');
        if (!stage || !lbItems.length) return;
        const item = lbItems[lbIdx];
        stage.querySelectorAll('video').forEach((v) => { try { v.pause(); } catch (_) {} });
        stage.innerHTML = '';
        const loadingEl = document.createElement('div');
        loadingEl.className = 'm3-lb-loading';
        loadingEl.style.cssText = 'position:absolute;inset:0;z-index:5;background:rgba(17,17,17,0.72);pointer-events:none;';
        loadingEl.innerHTML = `<span class="m3-lb-spinner"></span><span>${item.isVideo ? '正在缓冲视频预览…' : '正在加载图片…'}</span>`;
        stage.appendChild(loadingEl);
        const showLbError = (msg) => {
          loadingEl.remove();
          const errEl = document.createElement('div');
          errEl.className = 'm3-lb-error';
          errEl.innerHTML = `<span>${msg}</span>`;
          const retryBtn = document.createElement('button');
          retryBtn.type = 'button';
          retryBtn.className = 'm3-media-retry-btn';
          retryBtn.textContent = '重新加载';
          retryBtn.onclick = (ev) => { ev.stopPropagation(); renderGalleryLightboxItem(); };
          errEl.appendChild(retryBtn);
          stage.appendChild(errEl);
        };
        if (item.isVideo) {
          const v = document.createElement('video');
          v.src = item.url;
          v.controls = true;
          v.autoplay = true;
          v.playsInline = true;
          v.preload = 'metadata';
          const markReady = () => { loadingEl.remove(); };
          v.addEventListener('loadedmetadata', markReady, { once: true });
          v.addEventListener('loadeddata', markReady, { once: true });
          v.addEventListener('canplay', markReady, { once: true });
          v.addEventListener('error', () => showLbError('视频加载失败，可能是网络较慢或连接中断'), { once: true });
          stage.appendChild(v);
          if (window.initSanctuaryVideoPlayers) window.initSanctuaryVideoPlayers(stage);
        } else {
          const img = document.createElement('img');
          img.alt = '';
          img.decoding = 'async';
          img.style.opacity = '0';
          img.style.transition = 'opacity 0.22s ease';
          img.onload = () => { loadingEl.remove(); img.style.opacity = '1'; };
          img.onerror = () => { img.remove(); showLbError('图片加载失败，请检查网络后重试'); };
          img.src = item.url;
          stage.appendChild(img);
          if (img.complete && img.naturalWidth > 0) { loadingEl.remove(); img.style.opacity = '1'; }
        }
        const multi = lbItems.length > 1;
        if (prevBtn) prevBtn.style.display = multi ? 'flex' : 'none';
        if (nextBtn) nextBtn.style.display = multi ? 'flex' : 'none';
        if (dotsRow) {
          dotsRow.style.display = multi ? 'flex' : 'none';
          dotsRow.innerHTML = multi
            ? lbItems.map((_, idx) => `<span class="m3-lb-dot${idx === lbIdx ? ' active' : ''}" data-idx="${idx}"></span>`).join('')
            : '';
          dotsRow.querySelectorAll('.m3-lb-dot').forEach((d) => {
            d.onclick = (e) => {
              e.stopPropagation();
              const nextIdx = parseInt(d.dataset.idx, 10) || 0;
              if (nextIdx === lbIdx || lbAnimating) return;
              const dir = nextIdx > lbIdx ? 1 : -1;
              animateGalleryTransition(nextIdx, dir);
            };
          });
        }
      }

      function animateGalleryTransition(nextIdx, dir) {
        const stage = document.getElementById('m3LbStage');
        if (!stage) { lbIdx = nextIdx; renderGalleryLightboxItem(); return; }
        lbAnimating = true;
        const outX = dir > 0 ? '-13%' : '13%';
        const inX = dir > 0 ? '13%' : '-13%';
        stage.style.transition = 'transform 0.16s cubic-bezier(0.4, 0, 1, 1), opacity 0.16s ease';
        stage.style.transform = `translateX(${outX})`;
        stage.style.opacity = '0';
        setTimeout(() => {
          lbIdx = nextIdx;
          renderGalleryLightboxItem();
          stage.style.transition = 'none';
          stage.style.transform = `translateX(${inX})`;
          stage.style.opacity = '0';
          void stage.offsetWidth;
          stage.style.transition = 'transform 0.24s cubic-bezier(0.22, 1, 0.36, 1), opacity 0.24s ease';
          stage.style.transform = 'translateX(0)';
          stage.style.opacity = '1';
          setTimeout(() => { lbAnimating = false; }, 245);
        }, 160);
      }

      function stepGalleryLightbox(delta) {
        if (lbItems.length <= 1 || lbAnimating) return;
        const nextIdx = (lbIdx + delta + lbItems.length) % lbItems.length;
        animateGalleryTransition(nextIdx, delta);
      }

      window.openLightboxGroup = (items, startIdx) => {
        if (!items || !items.length) return;
        lbItems = items;
        lbIdx = Math.max(0, Math.min(startIdx || 0, items.length - 1));
        const lb = ensureLightboxDom();
        renderGalleryLightboxItem();
        lb.style.display = 'flex';
        void lb.offsetWidth;
        lb.classList.add('open');
      };

      window.openFeedLightbox = (el) => {
        if (!el) return;
        const scope = el.closest('.m3-card, .qz-moment-card, .img-grid, .qz-media-grid') || el.parentElement;
        const nodes = scope ? Array.from(scope.querySelectorAll('[data-lb-src]')) : [el];
        const items = nodes.map((n) => ({
          url: n.dataset.lbSrc || n.getAttribute('src') || '',
          isVideo: n.dataset.lbVideo === '1'
        })).filter((x) => x.url);
        const idx = Math.max(0, nodes.indexOf(el));
        window.openLightboxGroup(items, idx);
      };

      window.openLightbox = (url) => {
        if (!url) return;
        const lower = url.toLowerCase();
        const isV = lower.endsWith('.mp4') || lower.endsWith('.webm') || lower.endsWith('.mov') || lower.endsWith('.m4v') || lower.endsWith('.mkv');
        window.openLightboxGroup([{ url, isVideo: isV }], 0);
      };
    })();

  (() => {
    function syncThemeIcons() {
      const iconSun = document.getElementById('iconSun');
      const iconMoon = document.getElementById('iconMoon');
      if (!iconSun || !iconMoon) return;
      const isDark = document.documentElement.getAttribute('data-theme') === 'dark';
      iconSun.style.display = isDark ? 'block' : 'none';
      iconMoon.style.display = isDark ? 'none' : 'block';
    }

    let hueSaveTimer = null;
    function applyHue(h, debounceSave = false) {
      document.documentElement.style.setProperty('--brand-hue', h);
      const hueSlider = document.getElementById('hueRangeInput');
      const hueLabel = document.getElementById('hueValueLabel');
      if (hueSlider) hueSlider.value = h;
      if (hueLabel) hueLabel.textContent = h + '°';
      if (debounceSave) {
        if (hueSaveTimer) clearTimeout(hueSaveTimer);
        hueSaveTimer = setTimeout(() => {
          hueSaveTimer = null;
          localStorage.setItem('sanctuary_hue', h);
        }, 200);
      } else {
        if (hueSaveTimer) {
          clearTimeout(hueSaveTimer);
          hueSaveTimer = null;
        }
        localStorage.setItem('sanctuary_hue', h);
      }
    }

    function autoGrowTextarea(ta) {
      ta.style.height = 'auto';
      ta.style.height = Math.max(ta.scrollHeight, 48) + 'px';
    }

    function fmtVideoTime(sec) {
      if (!isFinite(sec) || sec < 0) return '0:00';
      const s = Math.floor(sec);
      const m = Math.floor(s / 60);
      const r = s % 60;
      return m + ':' + String(r).padStart(2, '0');
    }

    window.initSanctuaryVideoPlayers = (root = document) => {
      const scope = root || document;
      scope.querySelectorAll('video[controls]').forEach((video) => {
        if (video.dataset.m3PlayerReady === '1') return;
        if (video.classList.contains('album-hero-bg-media')) return;
        video.dataset.m3PlayerReady = '1';
        video.removeAttribute('controls');

        const wrap = document.createElement('div');
        wrap.className = 'm3-video-wrap is-paused';
        wrap.tabIndex = 0;
        const inlineStyle = video.getAttribute('style') || '';
        if (inlineStyle) {
          wrap.setAttribute('style', inlineStyle);
          wrap.style.opacity = '';
          wrap.style.transition = '';
        }
        video.style.width = '100%';
        video.style.height = '100%';
        video.style.maxWidth = '100%';
        video.style.maxHeight = 'inherit';
        video.style.border = 'none';
        video.style.margin = '0';
        if (video.parentNode) {
          video.parentNode.insertBefore(wrap, video);
          wrap.appendChild(video);
        }

        const osd = document.createElement('div');
        osd.className = 'm3-video-osd';
        wrap.appendChild(osd);
        let osdTimer = null;
        const showOsd = (txt) => {
          osd.textContent = txt;
          osd.classList.add('show');
          clearTimeout(osdTimer);
          osdTimer = setTimeout(() => osd.classList.remove('show'), 750);
        };

        const bar = document.createElement('div');
        bar.className = 'm3-video-controls';
        bar.addEventListener('click', (e) => e.stopPropagation());

        const playSvg = '<svg width="15" height="15" viewBox="0 0 24 24" fill="currentColor"><polygon points="6 4 20 12 6 20 6 4"/></svg>';
        const pauseSvg = '<svg width="15" height="15" viewBox="0 0 24 24" fill="currentColor"><rect x="6" y="4" width="4" height="16" rx="1"/><rect x="14" y="4" width="4" height="16" rx="1"/></svg>';
        const volOnSvg = '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5" fill="currentColor" stroke="none"/><path d="M15.54 8.46a5 5 0 0 1 0 7.07"/></svg>';
        const volMuteSvg = '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5" fill="currentColor" stroke="none"/><line x1="23" y1="9" x2="17" y2="15"/><line x1="17" y1="9" x2="23" y2="15"/></svg>';
        const pipSvg = '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><rect x="2" y="4" width="20" height="16" rx="2"/><rect x="11" y="11" width="8" height="6" rx="1" fill="currentColor" stroke="none"/></svg>';
        const fsSvg = '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><polyline points="15 3 21 3 21 9"/><polyline points="9 21 3 21 3 15"/><line x1="21" y1="3" x2="14" y2="10"/><line x1="3" y1="21" x2="10" y2="14"/></svg>';

        const playBtn = document.createElement('button');
        playBtn.type = 'button';
        playBtn.className = 'm3-vbtn';
        playBtn.title = '播放 / 暂停';
        playBtn.innerHTML = playSvg;

        const timeEl = document.createElement('span');
        timeEl.className = 'm3-vtime';
        timeEl.textContent = '0:00 / 0:00';

        const seek = document.createElement('input');
        seek.type = 'range';
        seek.className = 'm3-vseek';
        seek.min = '0';
        seek.max = '1000';
        seek.value = '0';

        const volWrap = document.createElement('div');
        volWrap.className = 'm3-vvol-wrap';
        const muteBtn = document.createElement('button');
        muteBtn.type = 'button';
        muteBtn.className = 'm3-vbtn';
        muteBtn.title = '静音 / 取消静音';
        muteBtn.innerHTML = video.muted ? volMuteSvg : volOnSvg;
        const volSlider = document.createElement('input');
        volSlider.type = 'range';
        volSlider.className = 'm3-vvol';
        volSlider.min = '0';
        volSlider.max = '1';
        volSlider.step = '0.02';
        volSlider.value = String(video.muted ? 0 : video.volume);
        volWrap.appendChild(muteBtn);
        volWrap.appendChild(volSlider);

        const pipBtn = document.createElement('button');
        pipBtn.type = 'button';
        pipBtn.className = 'm3-vbtn';
        pipBtn.title = '小窗播放';
        pipBtn.innerHTML = pipSvg;
        if (!document.pictureInPictureEnabled || video.disablePictureInPicture) {
          pipBtn.style.display = 'none';
        }

        const fsBtn = document.createElement('button');
        fsBtn.type = 'button';
        fsBtn.className = 'm3-vbtn';
        fsBtn.title = '全屏';
        fsBtn.innerHTML = fsSvg;

        bar.appendChild(playBtn);
        bar.appendChild(timeEl);
        bar.appendChild(seek);
        bar.appendChild(volWrap);
        bar.appendChild(pipBtn);
        bar.appendChild(fsBtn);
        wrap.appendChild(bar);

        const syncPlay = () => {
          const paused = video.paused;
          wrap.classList.toggle('is-paused', paused);
          playBtn.innerHTML = paused ? playSvg : pauseSvg;
        };
        const syncTime = () => {
          const d = video.duration || 0;
          const c = video.currentTime || 0;
          timeEl.textContent = `${fmtVideoTime(c)} / ${fmtVideoTime(d)}`;
          if (d > 0) seek.value = String(Math.round((c / d) * 1000));
        };
        const togglePlay = () => {
          if (video.paused) video.play().catch(() => {}); else video.pause();
        };

        playBtn.onclick = togglePlay;
        video.addEventListener('click', (e) => { e.stopPropagation(); wrap.focus(); togglePlay(); });
        video.addEventListener('dblclick', (e) => { e.stopPropagation(); fsBtn.click(); });
        video.addEventListener('play', syncPlay);
        video.addEventListener('pause', syncPlay);
        video.addEventListener('loadedmetadata', syncTime);
        video.addEventListener('timeupdate', syncTime);
        seek.addEventListener('input', () => {
          if (video.duration > 0) video.currentTime = (Number(seek.value) / 1000) * video.duration;
        });
        muteBtn.onclick = () => {
          video.muted = !video.muted;
          muteBtn.innerHTML = (video.muted || video.volume === 0) ? volMuteSvg : volOnSvg;
          volSlider.value = video.muted ? '0' : String(video.volume);
        };
        volSlider.addEventListener('input', () => {
          const v = Number(volSlider.value);
          video.volume = v;
          video.muted = v === 0;
          muteBtn.innerHTML = video.muted ? volMuteSvg : volOnSvg;
        });
        pipBtn.onclick = async () => {
          try {
            if (document.pictureInPictureElement === video) await document.exitPictureInPicture();
            else if (video.requestPictureInPicture) await video.requestPictureInPicture();
          } catch (_) {}
        };
        fsBtn.onclick = () => {
          if (document.fullscreenElement) document.exitFullscreen().catch(() => {});
          else if (wrap.requestFullscreen) wrap.requestFullscreen().catch(() => {});
          else if (video.webkitEnterFullscreen) video.webkitEnterFullscreen();
        };
        wrap.addEventListener('keydown', (e) => {
          if (e.key === 'ArrowLeft') {
            e.preventDefault(); e.stopPropagation();
            video.currentTime = Math.max(0, (video.currentTime || 0) - 15);
            showOsd('-15s');
          } else if (e.key === 'ArrowRight') {
            e.preventDefault(); e.stopPropagation();
            const maxT = isFinite(video.duration) ? video.duration : (video.currentTime || 0) + 15;
            video.currentTime = Math.min(maxT, (video.currentTime || 0) + 15);
            showOsd('+15s');
          } else if (e.key === ' ') {
            e.preventDefault(); e.stopPropagation();
            togglePlay();
          }
        });
        wrap.addEventListener('mouseenter', () => { window.__HOVERED_M3_VIDEO__ = { video, showOsd }; });
        wrap.addEventListener('mouseleave', () => { if (window.__HOVERED_M3_VIDEO__?.video === video) window.__HOVERED_M3_VIDEO__ = null; });
        syncPlay();
        syncTime();
      });
    };

    if (!window.__M3_VIDEO_KEY_BOUND__) {
      window.__M3_VIDEO_KEY_BOUND__ = true;
      document.addEventListener('keydown', (e) => {
        if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return;
        const tag = (e.target && e.target.tagName) || '';
        if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT' || e.target?.isContentEditable) return;
        const active = window.__HOVERED_M3_VIDEO__;
        if (active && active.video && document.contains(active.video)) {
          e.preventDefault();
          e.stopPropagation();
          const delta = e.key === 'ArrowLeft' ? -15 : 15;
          const maxT = isFinite(active.video.duration) ? active.video.duration : (active.video.currentTime || 0) + 15;
          active.video.currentTime = Math.min(maxT, Math.max(0, (active.video.currentTime || 0) + delta));
          active.showOsd(delta < 0 ? '-15s' : '+15s');
        }
      }, true);
    }

    if (!window.__BG_TRIANGLES_READY__) {
      window.__BG_TRIANGLES_READY__ = true;
      const canvas = document.getElementById('bgTrianglesCanvas');
      const _isTouchMobile = window.matchMedia && window.matchMedia('(hover: none) and (pointer: coarse)').matches;
      const _isSmallViewport = window.matchMedia && window.matchMedia('(max-width: 720px)').matches;
      if (canvas && (_isTouchMobile || _isSmallViewport)) {
        canvas.style.display = 'none';
      } else if (canvas) {
        const ctx = canvas.getContext('2d');
        let w = 0, h = 0, cols = 0, rows = 0, pts = [];
        const mouse = { x: -9999, y: -9999, active: false };
        const cell = 128;
        const isTouchMobile = false;
        const reduced = window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
        const useStaticBg = reduced;
        let cachedHue = parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--brand-hue')) || 32;
        let cachedDark = document.documentElement.getAttribute('data-theme') === 'dark';

        const syncBgThemeCache = () => {
          cachedHue = parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--brand-hue')) || 32;
          cachedDark = document.documentElement.getAttribute('data-theme') === 'dark';
        };

        const buildMesh = (force) => {
          const newW = window.innerWidth;
          const newH = isTouchMobile ? Math.max(window.innerHeight, window.screen ? window.screen.height : 0) : window.innerHeight;
          // 移动端上下滑动时地址栏伸缩只会触发高度微变 resize；忽略此类变化避免清空画布导致整屏闪烁
          if (!force && isTouchMobile && w > 0 && Math.abs(newW - w) < 2) {
            return;
          }
          w = newW;
          h = newH;
          const dpr = Math.min(window.devicePixelRatio || 1, isTouchMobile ? 1.5 : 2);
          canvas.width = w * dpr;
          canvas.height = h * dpr;
          ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
          cols = Math.ceil(w / cell) + 3;
          rows = Math.ceil(h / cell) + 3;
          pts = [];
          for (let r = 0; r < rows; r++) {
            for (let c = 0; c < cols; c++) {
              const bx = (c - 1) * cell + (Math.random() - 0.5) * cell * 0.58;
              const by = (r - 1) * cell + (Math.random() - 0.5) * cell * 0.58;
              pts.push({
                bx, by, x: bx, y: by,
                px: Math.random() * Math.PI * 2,
                py: Math.random() * Math.PI * 2,
                sx: 0.35 + Math.random() * 0.45,
                sy: 0.35 + Math.random() * 0.45,
                amp: 10 + Math.random() * 14
              });
            }
          }
        };

        const renderFrame = (t) => {
          const sec = (t || 0) * 0.001;
          ctx.clearRect(0, 0, w, h);
          const hue = cachedHue;
          const isDark = cachedDark;
          const radius = 260;

          for (let i = 0; i < pts.length; i++) {
            const p = pts[i];
            let nx = p.bx + Math.sin(sec * p.sx + p.px) * p.amp;
            let ny = p.by + Math.cos(sec * p.sy + p.py) * p.amp;
            if (!useStaticBg && mouse.active) {
              const dx = mouse.x - nx;
              const dy = mouse.y - ny;
              const dist = Math.hypot(dx, dy);
              if (dist > 1 && dist < radius) {
                const f = Math.pow(1 - dist / radius, 1.8) * 16;
                nx += (dx / dist) * f;
                ny += (dy / dist) * f;
              }
            }
            p.x = nx;
            p.y = ny;
          }

          for (let r = 0; r < rows - 1; r++) {
            for (let c = 0; c < cols - 1; c++) {
              const p0 = pts[r * cols + c];
              const p1 = pts[r * cols + c + 1];
              const p2 = pts[(r + 1) * cols + c];
              const p3 = pts[(r + 1) * cols + c + 1];
              const tris = (r + c) % 2 === 0 ? [[p0, p1, p3], [p0, p3, p2]] : [[p0, p1, p2], [p1, p3, p2]];
              for (let k = 0; k < 2; k++) {
                const [a, b, d] = tris[k];
                let glow = 0;
                if (!useStaticBg && mouse.active) {
                  const cx = (a.x + b.x + d.x) / 3;
                  const cy = (a.y + b.y + d.y) / 3;
                  const dist = Math.hypot(mouse.x - cx, mouse.y - cy);
                  if (dist < radius) glow = Math.pow(1 - dist / radius, 1.6);
                }
                const shade = ((r * 7 + c * 13 + k * 5) % 11) / 10;
                const fillAlpha = (isDark ? 0.025 + shade * 0.032 : 0.035 + shade * 0.04) + glow * (isDark ? 0.11 : 0.12);
                const strokeAlpha = (isDark ? 0.055 : 0.065) + glow * 0.16;
                const lightPct = isDark ? (26 + shade * 18 + glow * 26) : (62 - shade * 12 + glow * 16);
                ctx.beginPath();
                ctx.moveTo(a.x, a.y);
                ctx.lineTo(b.x, b.y);
                ctx.lineTo(d.x, d.y);
                ctx.closePath();
                ctx.fillStyle = `hsla(${hue}, 38%, ${lightPct}%, ${fillAlpha.toFixed(3)})`;
                ctx.fill();
                ctx.strokeStyle = `hsla(${hue}, 42%, ${isDark ? 68 : 48}%, ${strokeAlpha.toFixed(3)})`;
                ctx.lineWidth = 0.7;
                ctx.stroke();
              }
            }
          }
          if (!useStaticBg && !document.hidden) {
            bgRafId = requestAnimationFrame(renderFrame);
          } else {
            bgRafId = 0;
          }
        };

        let bgRafId = 0;
        buildMesh(true);
        window.addEventListener('resize', () => {
          buildMesh(false);
          if (useStaticBg) renderFrame(0);
        }, { passive: true });
        if (!useStaticBg) {
          window.addEventListener('pointermove', (e) => { mouse.x = e.clientX; mouse.y = e.clientY; mouse.active = true; }, { passive: true });
          window.addEventListener('pointerleave', () => { mouse.active = false; });
          document.addEventListener('visibilitychange', () => {
            if (document.hidden) {
              if (bgRafId) {
                cancelAnimationFrame(bgRafId);
                bgRafId = 0;
              }
            } else if (!bgRafId) {
              bgRafId = requestAnimationFrame(renderFrame);
            }
          });
        }
        if (window.MutationObserver) {
          const mo = new MutationObserver(() => {
            syncBgThemeCache();
            if (useStaticBg) renderFrame(0);
          });
          mo.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme', 'style'] });
        }
        if (!document.hidden || useStaticBg) {
          bgRafId = requestAnimationFrame(renderFrame);
        }
      }
    }

    function initShellDynamicParts() {
      document.querySelectorAll('.md-rich-target').forEach((box) => {
        if (box.dataset.ssrRendered === '1' && box.innerHTML.trim()) return;
        const srcEl = box.previousElementSibling;
        if (!srcEl || !srcEl.classList.contains('md-json-source')) return;
        try {
          const raw = JSON.parse(srcEl.textContent || '""');
          box.innerHTML = renderMarkdownFull(raw);
        } catch (_) {}
      });

      if (window.hljs) {
        document.querySelectorAll('.md-rich-body pre code').forEach((el) => {
          if (el.classList.contains('hljs') || el.querySelector('[class^="hljs-"]')) return;
          try { window.hljs.highlightElement(el); } catch (_) {}
        });
      }

      document.querySelectorAll('textarea').forEach((ta) => {
        autoGrowTextarea(ta);
        if (!ta.dataset.autogrowReady) {
          ta.dataset.autogrowReady = '1';
          ta.addEventListener('input', () => autoGrowTextarea(ta));
        }
      });

      window.initSanctuaryMediaPreviews = (root = document) => {
        const scope = root || document;
        scope.querySelectorAll('.m3-media-tile, .qz-media-tile').forEach((tile) => {
          if (tile.dataset.m3PreviewReady === '1') return;
          tile.dataset.m3PreviewReady = '1';
          const v = tile.querySelector('video');
          if (!v) {
            const posterImg = tile.querySelector('img.m3-video-poster-img');
            if (!posterImg) return;
            if (posterImg.complete && posterImg.naturalWidth > 0) {
              tile.classList.add('is-loaded');
              return;
            }
            posterImg.addEventListener('load', () => {
              tile.classList.remove('is-error');
              tile.classList.add('is-loaded');
            }, { once: true });
            posterImg.addEventListener('error', () => {
              tile.classList.remove('is-loaded');
              tile.classList.add('is-error');
            }, { once: true });
            return;
          }
          let slowTimer = null;
          const clearHints = () => {
            if (slowTimer) { clearTimeout(slowTimer); slowTimer = null; }
            const hint = tile.querySelector('.m3-media-slow-hint');
            if (hint) hint.remove();
            const err = tile.querySelector('.m3-media-error');
            if (err) err.remove();
          };
          const markLoaded = () => {
            clearHints();
            tile.classList.remove('is-error');
            tile.classList.add('is-loaded');
          };
          const markError = () => {
            clearHints();
            tile.classList.remove('is-loaded');
            tile.classList.add('is-error');
            const err = document.createElement('div');
            err.className = 'm3-media-error';
            err.innerHTML = '<span>视频预览加载失败</span>';
            const btn = document.createElement('button');
            btn.type = 'button';
            btn.className = 'm3-media-retry-btn';
            btn.textContent = '重试';
            btn.onclick = (ev) => {
              ev.stopPropagation();
              tile.classList.remove('is-error');
              clearHints();
              startSlowTimer();
              try { v.load(); } catch (_) {}
            };
            err.appendChild(btn);
            tile.appendChild(err);
          };
          const startSlowTimer = () => {
            if (slowTimer) clearTimeout(slowTimer);
            slowTimer = setTimeout(() => {
              if (tile.classList.contains('is-loaded') || tile.classList.contains('is-error')) return;
              if (!tile.querySelector('.m3-media-slow-hint')) {
                const hint = document.createElement('span');
                hint.className = 'm3-media-slow-hint';
                hint.textContent = '网络较慢，正在加载预览…';
                tile.appendChild(hint);
              }
            }, 3200);
          };
          const attachVideoListeners = () => {
            startSlowTimer();
            v.addEventListener('loadeddata', markLoaded);
            v.addEventListener('canplay', markLoaded);
            v.addEventListener('loadedmetadata', () => {
              if (v.videoWidth > 0) markLoaded();
            });
            v.addEventListener('error', markError);
          };
          if (v.readyState >= 2 || (v.videoWidth > 0 && v.readyState >= 1)) {
            markLoaded();
          } else if (v.poster) {
            startSlowTimer();
            const probe = new Image();
            probe.decoding = 'async';
            probe.onload = () => { markLoaded(); };
            probe.onerror = () => {
              if (v.dataset.posterFallbackDone === '1') return;
              v.dataset.posterFallbackDone = '1';
              v.removeAttribute('poster');
              if (v.preload === 'none') {
                v.preload = 'metadata';
              }
              attachVideoListeners();
              if (v.readyState === 0) {
                try { v.load(); } catch (_) {}
              }
            };
            probe.src = v.poster;
          } else {
            attachVideoListeners();
          }
        });
        scope.querySelectorAll('img.qz-media-item, .img-grid img').forEach((img) => {
          if (img.dataset.m3ImgReady === '1') return;
          img.dataset.m3ImgReady = '1';
          if (!img.getAttribute('decoding')) img.decoding = 'async';
          if (img.complete && img.naturalWidth > 0) {
            img.classList.add('is-loaded');
          } else {
            img.addEventListener('load', () => {
              img.classList.remove('is-error');
              img.classList.add('is-loaded');
            });
            img.addEventListener('error', () => {
              img.classList.remove('is-loaded');
              img.classList.add('is-error');
            });
          }
        });
      };
      window.initSanctuaryVideoPlayers(document);
      window.initSanctuaryMediaPreviews(document);
      syncThemeIcons();
      const initialHue = localStorage.getItem('sanctuary_hue') || '32';
      applyHue(initialHue);

      const sysDarkMq = window.matchMedia && window.matchMedia('(prefers-color-scheme: dark)');
      if (sysDarkMq && !window.__SYS_THEME_MQ_BOUND__) {
        window.__SYS_THEME_MQ_BOUND__ = true;
        sysDarkMq.addEventListener('change', (ev) => {
          if (localStorage.getItem('sanctuary_theme')) return;
          if (ev.matches) document.documentElement.setAttribute('data-theme', 'dark');
          else document.documentElement.removeAttribute('data-theme');
          syncThemeIcons();
        });
      }

      const themeBtn = document.getElementById('themeModeBtn');
      if (themeBtn && !themeBtn.dataset.bound) {
        themeBtn.dataset.bound = '1';
        themeBtn.addEventListener('click', () => {
          const applyToggle = () => {
            const isDark = document.documentElement.getAttribute('data-theme') === 'dark';
            if (isDark) {
              document.documentElement.removeAttribute('data-theme');
              localStorage.setItem('sanctuary_theme', 'light');
            } else {
              document.documentElement.setAttribute('data-theme', 'dark');
              localStorage.setItem('sanctuary_theme', 'dark');
            }
            syncThemeIcons();
          };
          const rect = themeBtn.getBoundingClientRect();
          const x = rect.left + rect.width / 2;
          const y = rect.top + rect.height / 2;
          const endRadius = Math.hypot(Math.max(x, window.innerWidth - x), Math.max(y, window.innerHeight - y));
          const reduced = window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
          if (!document.startViewTransition || reduced) {
            applyToggle();
            return;
          }
          const transition = document.startViewTransition(() => applyToggle());
          transition.ready.then(() => {
            document.documentElement.animate(
              {
                clipPath: [
                  `circle(0px at ${x}px ${y}px)`,
                  `circle(${endRadius}px at ${x}px ${y}px)`
                ]
              },
              {
                duration: 520,
                easing: 'cubic-bezier(0.22, 1, 0.36, 1)',
                pseudoElement: '::view-transition-new(root)'
              }
            );
          }).catch(() => {});
        });
      }

      const paletteBtn = document.getElementById('paletteToggleBtn');
      const popover = document.getElementById('themePopover');
      if (paletteBtn && popover && !paletteBtn.dataset.bound) {
        paletteBtn.dataset.bound = '1';
        paletteBtn.addEventListener('click', (e) => {
          e.stopPropagation();
          popover.classList.toggle('open');
        });
      }

      document.querySelectorAll('.swatch-btn').forEach((btn) => {
        if (btn.dataset.bound) return;
        btn.dataset.bound = '1';
        btn.addEventListener('click', () => applyHue(btn.dataset.hue));
      });

      const hueSlider = document.getElementById('hueRangeInput');
      if (hueSlider && !hueSlider.dataset.bound) {
        hueSlider.dataset.bound = '1';
        let hueRaf = 0;
        let pendingHue = null;
        hueSlider.addEventListener('input', () => {
          pendingHue = hueSlider.value;
          if (!hueRaf) {
            hueRaf = requestAnimationFrame(() => {
              hueRaf = 0;
              if (pendingHue !== null) applyHue(pendingHue, true);
            });
          }
        }, { passive: true });
        hueSlider.addEventListener('change', () => {
          applyHue(hueSlider.value, false);
        });
      }
    }

    initShellDynamicParts();

    document.addEventListener('click', (e) => {
      const popover = document.getElementById('themePopover');
      const paletteBtn = document.getElementById('paletteToggleBtn');
      if (popover && !popover.contains(e.target) && e.target !== paletteBtn) {
        popover.classList.remove('open');
      }
    });

    const PJAX_CACHE_TTL = 60000;
    const PJAX_CACHE_MAX = 24;
    const pjaxCache = new Map();
    const pjaxInflight = new Map();
    let navAbortCtrl = null;
    let pjaxBarTimer = null;

    function pjaxSetBar(pct, active) {
      const bar = document.getElementById('pjaxProgressBar');
      if (!bar) return;
      if (active) {
        bar.classList.add('active');
        bar.style.width = pct + '%';
      } else {
        bar.style.width = '100%';
        clearTimeout(pjaxBarTimer);
        pjaxBarTimer = setTimeout(() => {
          bar.classList.remove('active');
          bar.style.width = '0';
        }, 180);
      }
    }

    function pjaxCacheKey(u) {
      return u.pathname + u.search;
    }

    function pjaxCanCache(u) {
      return u.origin === location.origin
        && u.pathname !== '/logout'
        && u.pathname !== '/login'
        && !u.pathname.startsWith('/admin');
    }

    function pjaxCacheSet(key, entry) {
      if (pjaxCache.has(key)) pjaxCache.delete(key);
      pjaxCache.set(key, entry);
      if (pjaxCache.size > PJAX_CACHE_MAX) {
        const oldest = pjaxCache.keys().next().value;
        if (oldest !== undefined) pjaxCache.delete(oldest);
      }
    }

    function pjaxCacheGet(key) {
      const item = pjaxCache.get(key);
      if (!item) return null;
      if (Date.now() - item.ts > PJAX_CACHE_TTL) {
        pjaxCache.delete(key);
        return null;
      }
      return item;
    }

    function pjaxPrefetch(rawUrl) {
      let u;
      try { u = new URL(rawUrl, location.href); } catch (_) { return; }
      if (!pjaxCanCache(u)) return;
      const key = pjaxCacheKey(u);
      if (key === pjaxCacheKey(location) || pjaxCacheGet(key) || pjaxInflight.has(key)) return;
      const p = fetch(u.href, { credentials: 'same-origin' })
        .then((res) => (res.ok ? res.text().then((html) => ({ html, url: res.url || u.href, ts: Date.now() })) : null))
        .then((entry) => {
          if (entry) pjaxCacheSet(key, entry);
          return entry;
        })
        .catch(() => null)
        .finally(() => { pjaxInflight.delete(key); });
      pjaxInflight.set(key, p);
    }

    document.addEventListener('submit', () => { pjaxCache.clear(); }, true);

    ['pointerenter', 'pointerdown'].forEach((evt) => {
      document.addEventListener(evt, (e) => {
        const a = e.target && e.target.closest ? e.target.closest('a[href]') : null;
        if (!a || a.target === '_blank' || a.hasAttribute('download') || a.dataset.noPjax !== undefined) return;
        const rawHref = a.getAttribute('href');
        if (!rawHref || rawHref.startsWith('#') || rawHref.startsWith('mailto:') || rawHref.startsWith('tel:') || rawHref.startsWith('javascript:')) return;
        pjaxPrefetch(a.href);
      }, { capture: true, passive: true });
    });

    window.addEventListener('load', () => {
      const tabs = ['/', '/moments', '/logs', '/albums', '/ama'];
      const run = () => {
        tabs.forEach((p, idx) => {
          setTimeout(() => pjaxPrefetch(p), idx * 350);
        });
      };
      if (window.requestIdleCallback) window.requestIdleCallback(run, { timeout: 1500 });
      else setTimeout(run, 800);
    });

    window.pjaxNavigate = async (rawUrl, push = true) => {
      let url;
      try {
        url = new URL(rawUrl, location.href);
      } catch (_) {
        location.href = rawUrl;
        return;
      }
      if (url.origin !== location.origin || url.pathname === '/logout') {
        location.href = url.href;
        return;
      }

      const curMain = document.getElementById('pjaxMain');
      if (!curMain) {
        location.href = url.href;
        return;
      }

      if (navAbortCtrl) navAbortCtrl.abort();
      navAbortCtrl = new AbortController();
      const signal = navAbortCtrl.signal;
      const key = pjaxCacheKey(url);

      try {
        let entry = pjaxCanCache(url) ? pjaxCacheGet(key) : null;
        if (!entry) {
          pjaxSetBar(32, true);
          if (pjaxInflight.has(key)) {
            entry = await pjaxInflight.get(key);
          } else {
            const res = await fetch(url.href, { credentials: 'same-origin', signal });
            if (!res.ok) {
              pjaxSetBar(100, false);
              location.href = url.href;
              return;
            }
            const html = await res.text();
            entry = { html, url: res.url || url.href, ts: Date.now() };
            if (pjaxCanCache(url)) pjaxCacheSet(key, entry);
          }
        }
        if (!entry || signal.aborted) {
          pjaxSetBar(100, false);
          return;
        }

        const doc = new DOMParser().parseFromString(entry.html, 'text/html');
        const nextMain = doc.getElementById('pjaxMain');
        if (!nextMain) {
          pjaxSetBar(100, false);
          location.href = url.href;
          return;
        }

        if (typeof window.__pjaxCleanup === 'function') {
          try { window.__pjaxCleanup(); } catch (_) {}
          window.__pjaxCleanup = null;
        }

        curMain.innerHTML = nextMain.innerHTML;
        document.title = doc.title || document.title;
        const nextDesc = doc.querySelector('meta[name="description"]');
        const curDesc = document.querySelector('meta[name="description"]');
        if (nextDesc && curDesc) curDesc.setAttribute('content', nextDesc.getAttribute('content') || '');
        const nextCanon = doc.querySelector('link[rel="canonical"]');
        const curCanon = document.querySelector('link[rel="canonical"]');
        if (nextCanon && curCanon) curCanon.setAttribute('href', nextCanon.getAttribute('href') || '');

        const finalUrl = entry.url || url.href;
        if (push && finalUrl !== location.href) {
          history.pushState({ pjax: true }, '', finalUrl);
        }

        let floatIdx = 0;
        Array.from(curMain.children).forEach((child) => {
          const tag = child.tagName;
          if (tag === 'SCRIPT' || tag === 'STYLE' || child.classList.contains('nav-grid') || child.id === 'ownerFabBtn' || child.id === 'ownerFabMenu') {
            return;
          }
          child.style.animationDelay = Math.min(floatIdx * 28, 140) + 'ms';
          floatIdx += 1;
        });

        curMain.classList.remove('pjax-leaving');
        void curMain.offsetWidth;
        curMain.classList.add('pjax-entering');

        initShellDynamicParts();

        curMain.querySelectorAll('script').forEach((oldScript) => {
          if (oldScript.type && oldScript.type !== 'text/javascript' && oldScript.type !== 'module') return;
          const s = document.createElement('script');
          if (oldScript.type) s.type = oldScript.type;
          if (oldScript.src) { s.src = oldScript.src; } else { s.textContent = oldScript.textContent; }
          oldScript.replaceWith(s);
        });

        if (url.hash) {
          const target = document.getElementById(url.hash.slice(1));
          if (target) target.scrollIntoView();
          else window.scrollTo(0, 0);
        } else {
          window.scrollTo(0, 0);
        }
        pjaxSetBar(100, false);
      } catch (err) {
        pjaxSetBar(100, false);
        if (err && err.name === 'AbortError') return;
        location.href = url.href;
      }
    };

    document.addEventListener('click', (e) => {
      if (e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
      const a = e.target.closest('a[href]');
      if (!a || a.target === '_blank' || a.hasAttribute('download') || a.dataset.noPjax !== undefined) return;
      const rawHref = a.getAttribute('href');
      if (!rawHref || rawHref.startsWith('#') || rawHref.startsWith('mailto:') || rawHref.startsWith('tel:') || rawHref.startsWith('javascript:')) return;
      let url;
      try { url = new URL(a.href, location.href); } catch (_) { return; }
      if (url.origin !== location.origin || url.pathname === '/logout') return;
      if (url.pathname === location.pathname && url.search === location.search && url.hash) return;
      e.preventDefault();
      window.pjaxNavigate(url.href, true);
    });

    window.addEventListener('popstate', () => {
      window.pjaxNavigate(location.href, false);
    });

    // =========================================================================
    // 自定义光标（隐藏原生指针；白点 0 延迟跟随 + 高帧率自适应模糊动效外环）
    // =========================================================================
    (() => {
      if (!window.matchMedia || !window.matchMedia('(hover: hover) and (pointer: fine)').matches) return;
      const dot = document.getElementById('sanctuaryCursorDot');
      const ring = document.getElementById('sanctuaryCursorRing');
      if (!dot || !ring) return;
      document.documentElement.classList.add('has-custom-cursor');

      let mx = -100, my = -100;
      let rx = -100, ry = -100;
      let lastTs = 0;
      let visible = false;
      const HOVER_SEL = 'a, button, [role="button"], input, textarea, select, label, .m3-media-tile, .qz-media-tile, .mp-track-row, .m3-lb-dot, .album-card, .photo-tile';

      document.addEventListener('mousemove', (e) => {
        mx = e.clientX;
        my = e.clientY;
        dot.style.transform = `translate3d(${mx}px, ${my}px, 0) translate(-50%, -50%)`;
        if (!visible) {
          rx = mx;
          ry = my;
          visible = true;
          dot.style.opacity = '1';
          ring.style.opacity = '1';
        }
        const hit = e.target && e.target.closest ? e.target.closest(HOVER_SEL) : null;
        ring.classList.toggle('hovering', !!hit);
      }, { passive: true });

      document.addEventListener('mouseleave', () => {
        visible = false;
        dot.style.opacity = '0';
        ring.style.opacity = '0';
      });

      document.addEventListener('mousedown', () => {
        ring.classList.add('pressing');
        dot.style.transform = `translate3d(${mx}px, ${my}px, 0) translate(-50%, -50%) scale(0.8)`;
      });
      document.addEventListener('mouseup', () => {
        ring.classList.remove('pressing');
        dot.style.transform = `translate3d(${mx}px, ${my}px, 0) translate(-50%, -50%)`;
      });

      function tickCursor(ts) {
        const dt = lastTs ? Math.min(0.05, Math.max(0.001, (ts - lastTs) / 1000)) : 1 / 120;
        lastTs = ts;
        if (visible) {
          const ease = 1 - Math.exp(-26 * dt);
          rx += (mx - rx) * ease;
          ry += (my - ry) * ease;
          const dx = mx - rx;
          const dy = my - ry;
          const dist = Math.hypot(dx, dy);
          if (dist > 0.6) {
            const angle = Math.atan2(dy, dx);
            const stretch = Math.min(0.28, dist * 0.008);
            const blurPx = Math.min(3.2, dist * 0.09);
            ring.style.transform = `translate3d(${rx.toFixed(2)}px, ${ry.toFixed(2)}px, 0) translate(-50%, -50%) rotate(${angle.toFixed(3)}rad) scale(${(1 + stretch).toFixed(3)}, ${(1 - stretch * 0.55).toFixed(3)})`;
            ring.style.filter = blurPx > 0.25 ? `blur(${blurPx.toFixed(2)}px)` : 'none';
          } else {
            rx = mx;
            ry = my;
            ring.style.transform = `translate3d(${rx.toFixed(2)}px, ${ry.toFixed(2)}px, 0) translate(-50%, -50%)`;
            ring.style.filter = 'none';
          }
        }
        if (!document.hidden) {
          cursorRafId = requestAnimationFrame(tickCursor);
        } else {
          cursorRafId = 0;
        }
      }
      let cursorRafId = 0;
      document.addEventListener('visibilitychange', () => {
        if (document.hidden) {
          if (cursorRafId) {
            cancelAnimationFrame(cursorRafId);
            cursorRafId = 0;
          }
          lastTs = 0;
        } else if (!cursorRafId) {
          lastTs = 0;
          cursorRafId = requestAnimationFrame(tickCursor);
        }
      });
      if (!document.hidden) {
        cursorRafId = requestAnimationFrame(tickCursor);
      }
    })();

    // =========================================================================
    // 顶端左侧：访问者本地时区 + 标准授时中心时间校准 (HH:MM:SS)
    // =========================================================================
    (() => {
      const clockEl = document.getElementById('stdClock');
      if (!clockEl) return;
      let offsetMs = 0;

      async function syncClock() {
        try {
          const t0 = Date.now();
          const res = await fetch('/api/time', { cache: 'no-store' });
          const t1 = Date.now();
          if (!res.ok) return;
          const data = await res.json();
          if (typeof data.server_utc_ms === 'number') {
            const serverNow = data.server_utc_ms + (t1 - t0) / 2;
            offsetMs = serverNow - t1;
            clockEl.title = data.synced
              ? '已与国家授时中心标准时间同步 · 当前为您的本地时区'
              : '服务端时间同步中 · 当前为您的本地时区';
          }
        } catch (_) {}
      }

      function renderClock() {
        const d = new Date(Date.now() + offsetMs);
        const hh = String(d.getHours()).padStart(2, '0');
        const mm = String(d.getMinutes()).padStart(2, '0');
        const ss = String(d.getSeconds()).padStart(2, '0');
        const txt = `${hh}:${mm}:${ss}`;
        if (clockEl.textContent !== txt) clockEl.textContent = txt;
      }

      syncClock();
      setInterval(syncClock, 300000);
      renderClock();
      setInterval(renderClock, 250);
    })();

    // =========================================================================
    // 顶端右侧：音乐播放器控件（支持默认折叠、展开控制、列表循环、博主上传与长按拖拽排序）
    // =========================================================================
    (() => {
      const wrap = document.getElementById('musicPlayerWrap');
      const coverBtn = document.getElementById('mpCoverBtn');
      const coverSlot = document.getElementById('mpCoverSlot');
      const prevBtn = document.getElementById('mpPrevBtn');
      const playPauseBtn = document.getElementById('mpPlayPauseBtn');
      const nextBtn = document.getElementById('mpNextBtn');
      const timeText = document.getElementById('mpTimeText');
      const seekBar = document.getElementById('mpSeekBar');
      const listBtn = document.getElementById('mpListBtn');
      const playlistPop = document.getElementById('mpPlaylistPop');
      if (!wrap || !coverBtn || !playlistPop) return;

      const audio = new Audio();
      audio.preload = 'metadata';

      let tracks = [];
      let curIdx = 0;
      let isOwner = false;
      let isSeeking = false;

      const NOTE_SVG = '<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 18V5l12-2v13"/><circle cx="6" cy="18" r="3"/><circle cx="18" cy="16" r="3"/></svg>';
      const PLAY_SVG = '<svg width="15" height="15" viewBox="0 0 24 24" fill="currentColor"><polygon points="7 4 20 12 7 20 7 4"/></svg>';
      const PAUSE_SVG = '<svg width="15" height="15" viewBox="0 0 24 24" fill="currentColor"><rect x="6" y="4" width="4" height="16" rx="1"/><rect x="14" y="4" width="4" height="16" rx="1"/></svg>';

      function fmtSec(sec) {
        if (!Number.isFinite(sec) || sec < 0) sec = 0;
        const s = Math.floor(sec);
        const m = Math.floor(s / 60);
        const r = s % 60;
        return m + ':' + String(r).padStart(2, '0');
      }

      function coverUrl(track) {
        return '/api/music/cover/' + encodeURIComponent(track.filename) + '?v=2';
      }

      function streamUrl(track) {
        return '/api/music/stream/' + encodeURIComponent(track.filename);
      }

      function updateCoverView() {
        const t = tracks[curIdx];
        if (!t || !t.has_cover) {
          coverSlot.innerHTML = NOTE_SVG;
          return;
        }
        const url = coverUrl(t);
        const img = document.createElement('img');
        img.className = 'mp-cover-img';
        img.alt = t.title || '';
        img.src = url;
        img.onerror = () => { coverSlot.innerHTML = NOTE_SVG; };
        coverSlot.innerHTML = '';
        coverSlot.appendChild(img);
      }

      function updatePlayStateUi() {
        const playing = !audio.paused && !audio.ended;
        wrap.classList.toggle('is-playing', playing);
        if (playing) wrap.classList.add('expanded');
        playPauseBtn.innerHTML = playing ? PAUSE_SVG : PLAY_SVG;
      }

      function updateTimeUi() {
        const cur = audio.currentTime || 0;
        const t = tracks[curIdx];
        const dur = Number.isFinite(audio.duration) && audio.duration > 0 ? audio.duration : (t ? (t.duration_sec || 0) : 0);
        timeText.textContent = `${fmtSec(cur)}/${fmtSec(dur)}`;
        if (!isSeeking && dur > 0) {
          seekBar.value = String(Math.round((cur / dur) * 1000));
        }
      }

      function loadTrack(idx, autoPlay) {
        if (!tracks.length) return;
        curIdx = ((idx % tracks.length) + tracks.length) % tracks.length;
        const t = tracks[curIdx];
        const nextSrc = streamUrl(t);
        const sameSrc = !!audio.src && audio.src.endsWith(nextSrc);
        audio.preload = autoPlay ? 'auto' : 'metadata';
        if (!sameSrc) {
          audio.src = nextSrc;
        }
        updateCoverView();
        updateTimeUi();
        renderPlaylist();
        if (autoPlay) {
          wrap.classList.add('expanded');
          audio.play().then(updatePlayStateUi).catch(() => updatePlayStateUi());
        } else {
          updatePlayStateUi();
        }
      }

      function togglePlayPause() {
        if (!tracks.length) return;
        if (!audio.src) loadTrack(curIdx, true);
        else if (audio.paused) {
          audio.preload = 'auto';
          wrap.classList.add('expanded');
          audio.play().then(updatePlayStateUi).catch(() => updatePlayStateUi());
        } else {
          audio.pause();
          updatePlayStateUi();
        }
      }

      function renderPlaylist() {
        if (!tracks.length) {
          playlistPop.innerHTML = '';
          return;
        }
        let html = tracks.map((t, i) => {
          const thumbHtml = t.has_cover
            ? `<img class="mp-cover-img" src="${escHtml(coverUrl(t))}" alt="" draggable="false" style="width:100%;height:100%;object-fit:cover;display:block;pointer-events:none;">`
            : NOTE_SVG;
          const durStr = fmtSec(t.duration_sec || 0);
          const ownerCls = isOwner ? ' is-owner-drag' : '';
          return `
            <div class="mp-track-row${i === curIdx ? ' active' : ''}${ownerCls}" data-idx="${i}" data-filename="${escHtml(t.filename)}">
              <div class="mp-track-thumb">${thumbHtml}</div>
              <div class="mp-track-info">
                <div class="mp-track-title">${escHtml(t.title || t.filename)}</div>
                <div class="mp-track-dur">${t.artist ? escHtml(t.artist) + ' · ' : ''}${durStr}</div>
              </div>
            </div>
          `;
        }).join('');

        if (isOwner) {
          html += `
            <label class="mp-upload-btn" title="上传音乐文件">
              +
              <input type="file" id="mpUploadInput" accept=".mp3,.flac,.ncm,.wav,.ogg,.m4a,.aac,.opus" multiple style="display:none;">
            </label>
          `;
        }
        playlistPop.innerHTML = html;
        playlistPop.querySelectorAll('.mp-cover-img').forEach((img) => {
          img.addEventListener('error', () => {
            if (img.parentElement) img.parentElement.innerHTML = NOTE_SVG;
          }, { once: true });
        });

        // 绑定点击播放 & 博主悬浮卡片拖拽排序（桌面端按住拖动即触发，移动端短按180ms触发）
        const rows = Array.from(playlistPop.querySelectorAll('.mp-track-row'));
        rows.forEach((row) => {
          const dragIdx = parseInt(row.dataset.idx, 10) || 0;
          const track = tracks[dragIdx];
          row.addEventListener('dragstart', (e) => e.preventDefault());

          row.addEventListener('pointerdown', (e) => {
            if (e.button !== 0 && e.pointerType === 'mouse') return;
            const startX = e.clientX;
            const startY = e.clientY;
            let dragging = false;
            let movedEnough = false;
            let ghost = null;
            let indicator = null;
            let dropBeforeRow = null;
            let insertIndex = dragIdx;
            let pressTimer = null;

            function moveGhost(cx, cy) {
              if (!ghost) return;
              const gw = ghost.offsetWidth || 220;
              const gh = ghost.offsetHeight || 54;
              const x = Math.min(Math.max(8, cx + 14), window.innerWidth - gw - 8);
              const y = Math.min(Math.max(8, cy - gh / 2), window.innerHeight - gh - 8);
              ghost.style.transform = `translate3d(${x}px, ${y}px, 0)`;
            }

            function updateIndicator(cy) {
              const allRows = Array.from(playlistPop.querySelectorAll('.mp-track-row'));
              let targetRow = null;
              let placeAfter = false;
              let bestIdx = allRows.length;

              for (let i = 0; i < allRows.length; i++) {
                const r = allRows[i];
                const rect = r.getBoundingClientRect();
                const mid = rect.top + rect.height / 2;
                if (cy < mid) {
                  targetRow = r;
                  placeAfter = false;
                  bestIdx = i;
                  break;
                }
              }
              if (!targetRow && allRows.length > 0) {
                targetRow = allRows[allRows.length - 1];
                placeAfter = true;
                bestIdx = allRows.length;
              }

              insertIndex = bestIdx;
              if (!indicator) {
                indicator = document.createElement('div');
                indicator.className = 'mp-drop-indicator';
              }
              if (targetRow) {
                if (placeAfter) {
                  targetRow.after(indicator);
                } else {
                  targetRow.before(indicator);
                }
                dropBeforeRow = targetRow;
              }

              // 列表自动边缘滚动
              const popRect = playlistPop.getBoundingClientRect();
              if (cy < popRect.top + 36) {
                playlistPop.scrollTop -= 6;
              } else if (cy > popRect.bottom - 36) {
                playlistPop.scrollTop += 6;
              }
            }

            function beginDrag(cx, cy) {
              if (dragging || !isOwner || !track) return;
              dragging = true;
              row.classList.add('is-drag-source');
              document.body.style.cursor = 'grabbing';
              document.body.style.userSelect = 'none';

              ghost = document.createElement('div');
              ghost.className = 'mp-drag-ghost';
              const gThumb = track.has_cover
                ? `<img src="${coverUrl(track)}" alt="" style="width:100%;height:100%;object-fit:cover;display:block;">`
                : NOTE_SVG;
              const gSub = track.artist ? escHtml(track.artist) : fmtSec(track.duration_sec || 0);
              ghost.innerHTML = `
                <div class="mp-drag-ghost-thumb">${gThumb}</div>
                <div class="mp-drag-ghost-meta">
                  <div class="mp-drag-ghost-title">${escHtml(track.title || track.filename)}</div>
                  <div class="mp-drag-ghost-sub">${gSub}</div>
                </div>
              `;
              document.body.appendChild(ghost);
              moveGhost(cx, cy);
              updateIndicator(cy);
            }

            function onMove(ev) {
              const dx = ev.clientX - startX;
              const dy = ev.clientY - startY;
              const dist = Math.hypot(dx, dy);
              if (dist >= 6) movedEnough = true;

              if (!dragging) {
                if (isOwner && e.pointerType === 'mouse' && movedEnough) {
                  if (pressTimer) { clearTimeout(pressTimer); pressTimer = null; }
                  beginDrag(ev.clientX, ev.clientY);
                } else if (e.pointerType !== 'mouse' && dist > 12 && pressTimer) {
                  clearTimeout(pressTimer);
                  pressTimer = null;
                }
              }
              if (!dragging) return;
              ev.preventDefault();
              moveGhost(ev.clientX, ev.clientY);
              updateIndicator(ev.clientY);
            }

            async function onUp(ev) {
              window.removeEventListener('pointermove', onMove);
              window.removeEventListener('pointerup', onUp);
              window.removeEventListener('pointercancel', onCancel);
              if (pressTimer) {
                clearTimeout(pressTimer);
                pressTimer = null;
              }
              if (dragging) {
                dragging = false;
                row.classList.remove('is-drag-source');
                document.body.style.cursor = '';
                document.body.style.userSelect = '';
                if (ghost) { ghost.remove(); ghost = null; }
                if (indicator) { indicator.remove(); indicator = null; }

                let targetIdx = insertIndex;
                if (targetIdx > dragIdx) targetIdx -= 1;
                targetIdx = Math.max(0, Math.min(tracks.length - 1, targetIdx));

                if (targetIdx !== dragIdx) {
                  const curName = tracks[curIdx] ? tracks[curIdx].filename : null;
                  const moved = tracks.splice(dragIdx, 1)[0];
                  tracks.splice(targetIdx, 0, moved);
                  if (curName) {
                    const ni = tracks.findIndex((t) => t.filename === curName);
                    if (ni >= 0) curIdx = ni;
                  }
                  const newOrder = tracks.map((t) => t.filename);
                  renderPlaylist();
                  try {
                    await fetch('/api/owner/music/reorder', {
                      method: 'PUT',
                      headers: { 'Content-Type': 'application/json' },
                      body: JSON.stringify({ filenames: newOrder })
                    });
                  } catch (_) {}
                }
                return;
              }
              if (!movedEnough && ev.type === 'pointerup') {
                loadTrack(dragIdx, true);
              }
            }

            function onCancel() {
              window.removeEventListener('pointermove', onMove);
              window.removeEventListener('pointerup', onUp);
              window.removeEventListener('pointercancel', onCancel);
              if (pressTimer) { clearTimeout(pressTimer); pressTimer = null; }
              if (dragging) {
                dragging = false;
                row.classList.remove('is-drag-source');
                document.body.style.cursor = '';
                document.body.style.userSelect = '';
                if (ghost) { ghost.remove(); ghost = null; }
                if (indicator) { indicator.remove(); indicator = null; }
              }
            }

            if (isOwner && e.pointerType !== 'mouse') {
              pressTimer = setTimeout(() => {
                beginDrag(startX, startY);
              }, 180);
            }

            window.addEventListener('pointermove', onMove, { passive: false });
            window.addEventListener('pointerup', onUp);
            window.addEventListener('pointercancel', onCancel);
          });
        });

        const uploadInput = document.getElementById('mpUploadInput');
        if (uploadInput) {
          uploadInput.addEventListener('change', async () => {
            const files = Array.from(uploadInput.files || []);
            if (!files.length) return;
            const fd = new FormData();
            files.forEach((f) => fd.append('file', f));
            try {
              const res = await fetch('/api/owner/music/upload', { method: 'POST', body: fd });
              if (res.ok) {
                const data = await res.json();
                if (Array.isArray(data.tracks)) {
                  const playing = !audio.paused;
                  const curName = tracks[curIdx] ? tracks[curIdx].filename : null;
                  tracks = data.tracks;
                  wrap.classList.toggle('ready', tracks.length > 0);
                  if (curName) {
                    const ni = tracks.findIndex((t) => t.filename === curName);
                    curIdx = ni >= 0 ? ni : 0;
                  } else {
                    curIdx = 0;
                  }
                  if (!playing) updateCoverView();
                  renderPlaylist();
                }
              } else {
                alert(await res.text());
              }
            } finally {
              uploadInput.value = '';
            }
          });
        }
      }

      let autoCollapseTimer = null;
      let pauseCollapseTimer = null;
      let isPointerInside = false;
      function clearAutoCollapse() {
        if (autoCollapseTimer) {
          clearTimeout(autoCollapseTimer);
          autoCollapseTimer = null;
        }
      }
      function clearPauseCollapse() {
        if (pauseCollapseTimer) {
          clearTimeout(pauseCollapseTimer);
          pauseCollapseTimer = null;
        }
      }
      function schedulePauseCollapse() {
        clearPauseCollapse();
        if (audio.paused && !isPointerInside && !playlistPop.classList.contains('open') && wrap.classList.contains('expanded')) {
          pauseCollapseTimer = setTimeout(() => {
            if (audio.paused && !isPointerInside && !playlistPop.classList.contains('open')) {
              wrap.classList.remove('expanded');
            }
          }, 5000);
        }
      }
      function scheduleAutoCollapse() {
        clearAutoCollapse();
        if (!audio.paused && !audio.ended && !isPointerInside && !playlistPop.classList.contains('open') && wrap.classList.contains('expanded')) {
          autoCollapseTimer = setTimeout(() => {
            if (!audio.paused && !audio.ended && !isPointerInside && !playlistPop.classList.contains('open')) {
              wrap.classList.remove('expanded');
            }
          }, 15000);
        }
      }

      wrap.addEventListener('mouseenter', () => {
        isPointerInside = true;
        clearAutoCollapse();
        clearPauseCollapse();
        if (!audio.paused && !audio.ended) wrap.classList.add('expanded');
      });
      wrap.addEventListener('mouseleave', () => {
        isPointerInside = false;
        if (audio.paused) schedulePauseCollapse();
        else scheduleAutoCollapse();
      });

      coverBtn.addEventListener('click', (e) => {
        e.stopPropagation();
        if (!audio.paused && !audio.ended && !wrap.classList.contains('expanded')) {
          wrap.classList.add('expanded');
          clearAutoCollapse();
          return;
        }
        togglePlayPause();
      });
      playPauseBtn.addEventListener('click', (e) => {
        e.stopPropagation();
        togglePlayPause();
      });
      prevBtn.addEventListener('click', (e) => {
        e.stopPropagation();
        loadTrack(curIdx - 1, true);
      });
      nextBtn.addEventListener('click', (e) => {
        e.stopPropagation();
        loadTrack(curIdx + 1, true);
      });
      listBtn.addEventListener('click', (e) => {
        e.stopPropagation();
        playlistPop.classList.toggle('open');
        if (playlistPop.classList.contains('open')) { clearAutoCollapse(); clearPauseCollapse(); }
        else if (audio.paused) schedulePauseCollapse();
        else scheduleAutoCollapse();
      });
      document.addEventListener('click', (e) => {
        if (!wrap.contains(e.target) && playlistPop.classList.contains('open')) {
          playlistPop.classList.remove('open');
          if (audio.paused) schedulePauseCollapse();
          else scheduleAutoCollapse();
        }
      });

      seekBar.addEventListener('input', () => {
        isSeeking = true;
        const dur = Number.isFinite(audio.duration) && audio.duration > 0 ? audio.duration : 0;
        if (dur > 0) {
          const target = (Number(seekBar.value) / 1000) * dur;
          timeText.textContent = `${fmtSec(target)}/${fmtSec(dur)}`;
        }
      });
      seekBar.addEventListener('change', () => {
        const dur = Number.isFinite(audio.duration) && audio.duration > 0 ? audio.duration : 0;
        if (dur > 0) audio.currentTime = (Number(seekBar.value) / 1000) * dur;
        isSeeking = false;
      });

      audio.addEventListener('timeupdate', updateTimeUi);
      audio.addEventListener('loadedmetadata', updateTimeUi);
      audio.addEventListener('play', () => { updatePlayStateUi(); clearPauseCollapse(); scheduleAutoCollapse(); });
      audio.addEventListener('pause', () => { updatePlayStateUi(); clearAutoCollapse(); schedulePauseCollapse(); });
      audio.addEventListener('ended', () => {
        if (tracks.length) loadTrack(curIdx + 1, true);
      });

      async function initMusicPlayer() {
        try {
          const res = await fetch('/api/music/list', { cache: 'no-store' });
          if (!res.ok) return;
          const data = await res.json();
          tracks = Array.isArray(data.tracks) ? data.tracks : [];
          isOwner = !!data.is_owner;
          if (!tracks.length) {
            wrap.classList.remove('ready');
            return;
          }
          wrap.classList.add('ready');
          curIdx = 0;
          // 预先挂载首曲并仅拉取 metadata/首片(512KB)，点击播放时无需重新握手等待
          audio.preload = 'metadata';
          audio.src = streamUrl(tracks[0]);
          updateCoverView();
          updateTimeUi();
          renderPlaylist();
        } catch (_) {}
      }
      initMusicPlayer();
    })();

    // 全站可交互元素：移入点扩散变亮 / 点击点涟漪 / 移出点回缩变暗
    const INTERACTIVE_SELECTOR = [
      'button:not(:disabled)',
      'a[href]',
      '.m3-card',
      '.nav-tile',
      '.social-chip',
      '.like-pill-btn',
      '.icon-pill-btn',
      '.back-link',
      '.swatch-btn',
      '.m3-seg-btn',
      '.fab-menu-item',
      '.toc-item',
      '#uploadTriggerCard'
    ].join(',');

    function initDirectionalRipple(el) {
      if (!el || el.dataset.rippleReady) return;
      el.dataset.rippleReady = '1';

      const compPos = getComputedStyle(el).position;
      if (compPos === 'static') {
        el.style.position = 'relative';
      }
      el.classList.add('m3-ripple-host');

      const glow = document.createElement('span');
      glow.className = 'm3-ripple-glow';
      el.insertBefore(glow, el.firstChild);

      function calcMetrics(clientX, clientY) {
        const rect = el.getBoundingClientRect();
        const x = clientX - rect.left;
        const y = clientY - rect.top;
        const dx = Math.max(x, rect.width - x);
        const dy = Math.max(y, rect.height - y);
        const radius = Math.hypot(dx, dy);
        return { x, y, size: Math.ceil(radius * 2.1) };
      }

      el.addEventListener('pointerenter', (e) => {
        const { x, y, size } = calcMetrics(e.clientX, e.clientY);
        glow.style.transition = 'none';
        glow.style.setProperty('--rx', x + 'px');
        glow.style.setProperty('--ry', y + 'px');
        glow.style.setProperty('--rsize', size + 'px');
        glow.style.setProperty('--rscale', '0');
        glow.style.setProperty('--ropacity', '0.85');
        void glow.offsetWidth;
        glow.style.transition = 'transform 0.42s cubic-bezier(0.2, 0.8, 0.2, 1), opacity 0.32s ease';
        glow.style.setProperty('--rscale', '1');
      });

      el.addEventListener('pointerdown', (e) => {
        const { x, y, size } = calcMetrics(e.clientX, e.clientY);
        glow.style.transition = 'none';
        glow.style.setProperty('--rx', x + 'px');
        glow.style.setProperty('--ry', y + 'px');
        glow.style.setProperty('--rsize', size + 'px');
        glow.style.setProperty('--rscale', '0.15');
        glow.style.setProperty('--ropacity', '1');
        void glow.offsetWidth;
        glow.style.transition = 'transform 0.36s cubic-bezier(0.2, 0.8, 0.2, 1), opacity 0.3s ease';
        glow.style.setProperty('--rscale', '1.08');
      });

      el.addEventListener('pointerup', () => {
        glow.style.setProperty('--ropacity', '0.82');
        glow.style.setProperty('--rscale', '1');
      });

      el.addEventListener('pointerleave', (e) => {
        const { x, y } = calcMetrics(e.clientX, e.clientY);
        glow.style.setProperty('--rx', x + 'px');
        glow.style.setProperty('--ry', y + 'px');
        glow.style.transition = 'transform 0.38s cubic-bezier(0.4, 0, 0.2, 1), opacity 0.36s ease';
        glow.style.setProperty('--rscale', '0');
        glow.style.setProperty('--ropacity', '0');
      });
    }

    // 移动端可交互按钮短震动（Android: navigator.vibrate(15) / iOS 17.4+: 隐藏 <input type="checkbox" switch>）
    (() => {
      if (!document.getElementById('iosHapticSwitch')) {
        const lbl = document.createElement('label');
        lbl.id = 'iosHapticLabel';
        lbl.setAttribute('aria-hidden', 'true');
        lbl.style.cssText = 'position:fixed;left:-9999px;top:-9999px;width:1px;height:1px;opacity:0.001;pointer-events:none;overflow:hidden;';
        const sw = document.createElement('input');
        sw.id = 'iosHapticSwitch';
        sw.type = 'checkbox';
        sw.setAttribute('switch', '');
        sw.tabIndex = -1;
        sw.style.margin = '0';
        lbl.appendChild(sw);
        document.body.appendChild(lbl);
      }

      function triggerMobileHaptic() {
        try {
          const isTouch = window.matchMedia('(pointer: coarse)').matches || ('ontouchstart' in window) || (navigator.maxTouchPoints > 0);
          if (!isTouch) return;
          const ua = navigator.userAgent || '';
          const isIOS = /iP(hone|ad|od)/i.test(ua) || (navigator.platform === 'MacIntel' && navigator.maxTouchPoints > 1);
          if (isIOS) {
            const lbl = document.getElementById('iosHapticLabel');
            if (lbl) lbl.click();
          } else if (typeof navigator.vibrate === 'function') {
            navigator.vibrate(15);
          }
        } catch (_) {}
      }

      document.addEventListener('click', (e) => {
        if (!e.isTrusted) return;
        const t = e.target;
        if (!t || !t.closest) return;
        if (t.id === 'iosHapticSwitch' || t.id === 'iosHapticLabel') return;
        if (t.closest(INTERACTIVE_SELECTOR)) {
          triggerMobileHaptic();
        }
      }, true);
    })();

    window.__syncMuteState = function() {
      const until = Number(window.__USER_MUTED_UNTIL__ || 0);
      const nowSec = Math.floor(Date.now() / 1000);
      const inputs = document.querySelectorAll('.comment-input-box, #gbInput, #amaQuestionInput');
      if (until > nowSec) {
        let rem = until - nowSec;
        const h = String(Math.floor(rem / 3600)).padStart(2, '0');
        rem %= 3600;
        const m = String(Math.floor(rem / 60)).padStart(2, '0');
        const s = String(rem % 60).padStart(2, '0');
        const msg = `您已被禁言 ${h}:${m}:${s}`;
        inputs.forEach((inp) => {
          if (!inp.dataset.origPlaceholder) {
            inp.dataset.origPlaceholder = inp.getAttribute('placeholder') || '';
          }
          inp.value = '';
          inp.disabled = true;
          inp.placeholder = msg;
          const formOrRow = inp.closest('form') || inp.parentElement;
          if (formOrRow) {
            formOrRow.querySelectorAll('button[type="submit"], .comment-send-btn, #amaSendBtn').forEach((b) => { b.disabled = true; });
          }
        });
      } else {
        inputs.forEach((inp) => {
          if (inp.disabled && inp.dataset.origPlaceholder !== undefined) {
            inp.disabled = false;
            inp.placeholder = inp.dataset.origPlaceholder;
            const formOrRow = inp.closest('form') || inp.parentElement;
            if (formOrRow) {
              formOrRow.querySelectorAll('button[type="submit"], .comment-send-btn, #amaSendBtn').forEach((b) => { b.disabled = false; });
            }
          }
        });
      }
    };
    window.__syncMuteState();
    setInterval(window.__syncMuteState, 1000);

    window.__bindKeyboardLift = function(barId, inputId) {
      const bar = document.getElementById(barId);
      const inp = document.getElementById(inputId);
      if (!bar || !inp) return;
      let lockedScrollY = null;
      const updateLift = () => {
        if (!window.visualViewport) return;
        const vv = window.visualViewport;
        const kb = Math.max(0, window.innerHeight - vv.height - vv.offsetTop);
        bar.style.transform = kb > 8 ? `translateY(-${kb}px)` : '';
        if (kb > 8 && lockedScrollY !== null) {
          window.scrollTo(0, lockedScrollY);
        }
      };
      inp.addEventListener('focus', () => {
        lockedScrollY = window.scrollY;
        [50, 150, 300].forEach((ms) => setTimeout(() => {
          if (lockedScrollY !== null) window.scrollTo(0, lockedScrollY);
          updateLift();
        }, ms));
      });
      inp.addEventListener('blur', () => {
        lockedScrollY = null;
        setTimeout(() => { bar.style.transform = ''; }, 100);
      });
      if (window.visualViewport) {
        window.visualViewport.addEventListener('resize', updateLift);
        window.visualViewport.addEventListener('scroll', updateLift);
      }
    };

    window.__bindAutoGrowTextarea = function(inputId, formId) {
      const el = document.getElementById(inputId);
      const form = formId ? document.getElementById(formId) : null;
      if (!el) return;
      const resize = () => {
        el.style.height = 'auto';
        el.style.height = Math.min(el.scrollHeight, 120) + 'px';
      };
      el.addEventListener('input', resize);
      el.addEventListener('keydown', (e) => {
        if (e.key === 'Enter' && !e.shiftKey) {
          e.preventDefault();
          if (form) {
            if (typeof form.requestSubmit === 'function') form.requestSubmit();
            else form.dispatchEvent(new Event('submit', { cancelable: true, bubbles: true }));
          }
        }
      });
      resize();
    };

    window.openM3ConfirmModal = function(opts) {
      return new Promise((resolve) => {
        const { title = '确认操作', desc = '', confirmText = '确认', cancelText = '取消' } = opts || {};
        let modal = document.getElementById('m3GlobalConfirmModal');
        if (!modal) {
          modal = document.createElement('div');
          modal.id = 'm3GlobalConfirmModal';
          modal.style.cssText = 'position:fixed;inset:0;z-index:9999;display:none;align-items:center;justify-content:center;background:rgba(0,0,0,0.48);backdrop-filter:blur(4px);padding:20px;';
          modal.innerHTML = `
            <div class="m3-card" style="width:100%;max-width:340px;padding:22px 24px;border-radius:24px;box-shadow:0 16px 40px rgba(0,0,0,0.28);">
              <div id="m3ConfirmTitle" style="font-size:17px;font-weight:700;margin-bottom:8px;color:var(--md-sys-color-on-surface);"></div>
              <div id="m3ConfirmDesc" style="font-size:14px;line-height:1.6;color:var(--md-sys-color-on-surface-variant);margin-bottom:20px;"></div>
              <div style="display:flex;justify-content:flex-end;gap:10px;">
                <button type="button" id="m3ConfirmCancelBtn" class="m3-btn m3-btn-tonal" style="height:36px;padding:0 16px;font-size:13px;"></button>
                <button type="button" id="m3ConfirmOkBtn" class="m3-btn" style="height:36px;padding:0 16px;font-size:13px;background:var(--md-sys-color-error);color:var(--md-sys-color-on-error);"></button>
              </div>
            </div>
          `;
          document.body.appendChild(modal);
        }
        const titleEl = modal.querySelector('#m3ConfirmTitle');
        const descEl = modal.querySelector('#m3ConfirmDesc');
        const cancelBtn = modal.querySelector('#m3ConfirmCancelBtn');
        const okBtn = modal.querySelector('#m3ConfirmOkBtn');
        titleEl.textContent = title;
        descEl.textContent = desc;
        cancelBtn.textContent = cancelText;
        okBtn.textContent = confirmText;

        const cleanup = (val) => {
          modal.style.display = 'none';
          cancelBtn.onclick = null;
          okBtn.onclick = null;
          modal.onclick = null;
          resolve(val);
        };
        cancelBtn.onclick = () => cleanup(false);
        okBtn.onclick = () => cleanup(true);
        modal.onclick = (e) => { if (e.target === modal) cleanup(false); };
        modal.style.display = 'flex';
      });
    };

    const isCoarseTouch = !!(window.matchMedia && window.matchMedia('(hover: none), (pointer: coarse)').matches);
    if (!isCoarseTouch) {
      document.querySelectorAll(INTERACTIVE_SELECTOR).forEach(initDirectionalRipple);
      new MutationObserver((mutations) => {
        mutations.forEach((m) => {
          m.addedNodes.forEach((node) => {
            if (node.nodeType !== 1) return;
            if (node.matches && node.matches(INTERACTIVE_SELECTOR)) initDirectionalRipple(node);
            if (node.querySelectorAll) node.querySelectorAll(INTERACTIVE_SELECTOR).forEach(initDirectionalRipple);
          });
        });
      }).observe(document.body, { childList: true, subtree: true });
    }

    (() => {
      const splash = document.getElementById('sanctuarySplash');
      const splashCanvas = document.getElementById('sanctuarySplashCanvas');
      if (!splash || !splashCanvas) return;
      if (!document.documentElement.classList.contains('sanctuary-splash-active')) {
        splash.remove();
        splashCanvas.remove();
        return;
      }

      let started = false;
      function triggerDisintegrate() {
        if (started) return;
        started = true;
        const elapsed = typeof window.__SPLASH_T0__ === 'number' ? Math.max(0, performance.now() - window.__SPLASH_T0__) : 0;
        const remain = Math.max(0, Math.round(450 - elapsed));
        setTimeout(() => {
          const ctx = splashCanvas.getContext('2d');
          const dpr = Math.min(window.devicePixelRatio || 1, 2);
          const w = window.innerWidth;
          const h = window.innerHeight;
          splashCanvas.width = Math.floor(w * dpr);
          splashCanvas.height = Math.floor(h * dpr);
          if (ctx) ctx.setTransform(dpr, 0, 0, dpr, 0, 0);

          const hueStr = getComputedStyle(document.documentElement).getPropertyValue('--brand-hue').trim() || '32';
          const hue = parseFloat(hueStr) || 32;
          const particles = [];
          const duration = 500;
          const startTime = performance.now();

          function spawnEdgeParticles(edgeY, count) {
            for (let i = 0; i < count; i++) {
              particles.push({
                x: Math.random() * w,
                y: edgeY + (Math.random() - 0.5) * 14,
                vx: (Math.random() - 0.5) * 2.4,
                vy: -(1.6 + Math.random() * 4.2),
                size: 2.5 + Math.random() * 5.5,
                alpha: 0.75 + Math.random() * 0.25,
                decay: 0.028 + Math.random() * 0.03,
                rot: Math.random() * Math.PI * 2,
                vrot: (Math.random() - 0.5) * 0.18,
                light: 55 + Math.random() * 25
              });
            }
          }

          function frame(now) {
            const elapsed = now - startTime;
            const p = Math.min(1, elapsed / duration);
            const eased = p < 0.5 ? 2 * p * p : 1 - Math.pow(-2 * p + 2, 2) / 2;
            splash.style.clipPath = `inset(0 0 ${(eased * 100).toFixed(2)}% 0)`;

            if (p < 1) {
              spawnEdgeParticles(h * (1 - eased), 22);
            }
            if (ctx) {
              ctx.clearRect(0, 0, w, h);
              for (let i = particles.length - 1; i >= 0; i--) {
                const pt = particles[i];
                pt.x += pt.vx;
                pt.y += pt.vy;
                pt.rot += pt.vrot;
                pt.alpha -= pt.decay;
                if (pt.alpha <= 0) {
                  particles.splice(i, 1);
                  continue;
                }
                ctx.save();
                ctx.translate(pt.x, pt.y);
                ctx.rotate(pt.rot);
                ctx.fillStyle = `hsla(${hue}, 85%, ${pt.light}%, ${pt.alpha.toFixed(3)})`;
                ctx.beginPath();
                ctx.moveTo(0, -pt.size);
                ctx.lineTo(pt.size * 0.86, pt.size * 0.65);
                ctx.lineTo(-pt.size * 0.86, pt.size * 0.65);
                ctx.closePath();
                ctx.fill();
                ctx.restore();
              }
            }
            if (p < 1 || particles.length > 0) {
              requestAnimationFrame(frame);
            } else {
              document.documentElement.classList.remove('sanctuary-splash-active');
              splash.remove();
              splashCanvas.remove();
            }
          }
          requestAnimationFrame(frame);
        }, remain);
      }

      if (document.readyState !== 'loading') {
        triggerDisintegrate();
      } else {
        document.addEventListener('DOMContentLoaded', triggerDisintegrate, { once: true });
        setTimeout(triggerDisintegrate, 1500);
      }
    })();
  })();


function ensureHighlightAssetsAndRun() {
  const blocks = document.querySelectorAll('.md-rich-body pre code');
  if (!blocks.length) return;
  const runHighlight = () => {
    if (!window.hljs) return;
    document.querySelectorAll('.md-rich-body pre code').forEach((el) => {
      if (el.classList.contains('hljs') || el.querySelector('[class^="hljs-"]')) return;
      try { window.hljs.highlightElement(el); } catch (_) {}
    });
  };
  if (window.hljs) {
    runHighlight();
    return;
  }
  if (!document.getElementById('sanctuaryHljsCss')) {
    const link = document.createElement('link');
    link.id = 'sanctuaryHljsCss';
    link.rel = 'stylesheet';
    link.href = 'https://cdn.jsdelivr.net/npm/highlight.js@11.10.0/styles/atom-one-dark.min.css';
    document.head.appendChild(link);
  }
  if (!document.getElementById('sanctuaryHljsScript')) {
    const s = document.createElement('script');
    s.id = 'sanctuaryHljsScript';
    s.defer = true;
    s.src = 'https://cdn.jsdelivr.net/npm/@highlightjs/cdn-assets@11.11.1/highlight.min.js';
    s.onload = runHighlight;
    document.head.appendChild(s);
  }
}
window.addEventListener('load', ensureHighlightAssetsAndRun);

// Ensure guestbook / AMA bindings and mute state initialize on direct load when shell.js is deferred
(() => {
  const initPageHelpers = () => {
    if (document.getElementById('gbBottomBar') && document.getElementById('gbInput')) {
      if (typeof window.__bindKeyboardLift === 'function') window.__bindKeyboardLift('gbBottomBar', 'gbInput');
      if (typeof window.__bindAutoGrowTextarea === 'function') window.__bindAutoGrowTextarea('gbInput', 'guestbookForm');
    }
    if (document.getElementById('amaBottomBar') && document.getElementById('amaQuestionInput')) {
      if (typeof window.__bindKeyboardLift === 'function') window.__bindKeyboardLift('amaBottomBar', 'amaQuestionInput');
      if (typeof window.__bindAutoGrowTextarea === 'function') window.__bindAutoGrowTextarea('amaQuestionInput', 'amaForm');
    }
    if (typeof window.__syncMuteState === 'function') window.__syncMuteState();
  };
  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', initPageHelpers, { once: true });
  } else {
    initPageHelpers();
  }
})();
