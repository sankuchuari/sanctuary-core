// ==========================================================================
// Sanctuary Core - 全局核心交互脚本 (scripts/core.js)
// 包含点赞/评论、Markdown 渲染、灯箱、M3 视频控件、明暗主题与色相切换、
// PJAX 无刷新导航、顶栏时钟、音乐播放器、方向性涟漪及开屏粒子消散。
// 背景画布见 scripts/background.js；自定义光标见 scripts/cursor.js。
// ==========================================================================

  function resolveSanctuaryMotionReduced() {
    const policy = window.__SANCTUARY_THEME_POLICY__ || {};
    if (policy.motionEnabled === false) return true;
    const savedMotion = localStorage.getItem('sanctuary_motion');
    if (savedMotion === 'reduced') return true;
    if (savedMotion === 'normal') return false;
    if (policy.respectReducedMotion === false) return false;
    return !!(window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches);
  }

  window.__syncSanctuaryMotionPolicy = () => {
    const reduced = resolveSanctuaryMotionReduced();
    if (reduced) document.documentElement.setAttribute('data-motion', 'reduced');
    else document.documentElement.removeAttribute('data-motion');
    return reduced;
  };

  window.__isSanctuaryMotionReduced = () => {
    const policy = window.__SANCTUARY_THEME_POLICY__ || {};
    if (policy.motionEnabled === false) return true;
    if (document.documentElement.getAttribute('data-motion') === 'reduced') return true;
    return resolveSanctuaryMotionReduced();
  };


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

  window.triggerGlobalRescan = async (btn) => {
    if (!btn || btn.disabled) return;
    const labelEl = btn.querySelector('span');
    const origText = labelEl ? labelEl.textContent : btn.textContent;
    btn.disabled = true;
    if (labelEl) labelEl.textContent = '正在全局扫描...';
    try {
      const res = await fetch('/api/owner/sync/rescan', { method: 'POST' });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) {
        alert(data.error || '全局重新扫描失败');
        return;
      }
      const xCnt = Number(data.x_inserted || 0);
      const qzCnt = Number(data.qzone_inserted || 0);
      const errs = [];
      if (data.x_error) errs.push('X: ' + data.x_error);
      if (data.qzone_error) errs.push('QQ空间: ' + data.qzone_error);
      let msg = `全局扫描完成：补录 QQ 空间说说 ${qzCnt} 条、X 推文 ${xCnt} 条`;
      if (errs.length) msg += `\n部分错误：${errs.join('；')}`;
      alert(msg);
      if (xCnt > 0 || qzCnt > 0) {
        window.location.reload();
      }
    } catch (e) {
      alert('全局重新扫描请求失败：' + (e && e.message ? e.message : e));
    } finally {
      btn.disabled = false;
      if (labelEl) labelEl.textContent = origText;
    }
  };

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

  function preserveInlineSpaces(text) {
    // 保留行首缩进（空格 / Tab）与连续多个空格，避免浏览器折叠
    let out = text.replace(/^[ \t]+/, (lead) =>
      lead.replace(/\t/g, '    ').replace(/ /g, '&nbsp;')
    );
    out = out.replace(/\t/g, '&nbsp;&nbsp;&nbsp;&nbsp;');
    out = out.replace(/ {2,}/g, (spaces) => '&nbsp;'.repeat(spaces.length - 1) + ' ');
    return out;
  }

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

    // 2. 保护行内代码 `...`（避免内部 ** / 空格 / 符号被二次解析）
    s = s.replace(/`([^`]+)`/g, (_, code) => pushTok(`<code>${escHtml(code)}</code>`));

    // 3. 保护嵌套徽章链接 [![alt](imgUrl)](linkUrl)
    s = s.replace(/\[!\[([^\]]*)\]\(([^)]+)\)\]\(([^)]+)\)/g, (_, alt, imgUrl, linkUrl) => {
      const cleanImg = imgUrl.replace(/\\&/g, '&');
      const cleanLink = linkUrl.replace(/\\&/g, '&');
      return pushTok(
        `<a href="${escHtml(cleanLink)}" target="_blank" rel="noopener" style="display:inline-block;vertical-align:middle;margin:2px 4px 2px 0;"><img src="${escHtml(cleanImg)}" alt="${escHtml(alt)}" style="height:24px;width:auto;border-radius:4px;margin:0;"></a>`
      );
    });

    // 4. 保护独立 Markdown 图片 / Shields.io 徽章 ![alt](imgUrl)
    s = s.replace(/!\[([^\]]*)\]\(([^)]+)\)/g, (_, alt, imgUrl) => {
      const cleanImg = imgUrl.replace(/\\&/g, '&');
      const isBadge = cleanImg.includes('shields.io') || cleanImg.includes('badge');
      const style = isBadge
        ? 'height:24px;width:auto;border-radius:4px;display:inline-block;vertical-align:middle;margin:2px 4px 2px 0;'
        : 'max-width:100%;border-radius:12px;margin:6px 0;';
      return pushTok(`<img src="${escHtml(map[cleanImg] || cleanImg)}" alt="${escHtml(alt)}" style="${style}">`);
    });

    // 5. 转义文本并保留空格，随后解析普通链接、加粗高亮、标记高亮、删除线、斜体
    s = preserveInlineSpaces(escHtml(s))
      .replace(/\[([^\]]+)\]\(([^)]+)\)/g, (_, txt, href) =>
        pushTok(`<a href="${href}" target="_blank" rel="noopener">${txt}</a>`)
      )
      .replace(/\*\*((?:\*(?!\*)|[^*])+?)\*\*/g, '<strong>$1</strong>')
      .replace(/==((?:=(?!=)|[^=])+?)==/g, '<mark>$1</mark>')
      .replace(/~~((?:~(?!~)|[^~])+?)~~/g, '<del>$1</del>')
      .replace(/\*([^\s*](?:[^*]*?[^\s*])?)\*/g, '<em>$1</em>');

    // 6. 还原占位符（按逆序支持嵌套）
    for (let i = tokens.length - 1; i >= 0; i--) {
      s = s.replace(`@@TOK_${i}@@`, tokens[i]);
    }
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

      const headingMatch = t.match(/^(#{1,6})\s+(.+)$/);
      if (!t) {
        out.push('<div style="height:8px;"></div>');
      } else if (t === '---' || t === '***') {
        out.push('<hr>');
      } else if (headingMatch) {
        const lvl = headingMatch[1].length;
        out.push(`<h${lvl}>${renderInlineRich(headingMatch[2], localImageMap)}</h${lvl}>`);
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
      el.innerHTML = `<svg class="ui-inline-svg heat-flame-svg" width="14" height="14" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M13.5 2.2c.4 2.5-.9 4.5-2.3 5.9-.5.5-1.1 1-1.6 1.6-.4-.7-.6-1.5-.5-2.4-1.8 1.5-3.1 3.9-3.1 6.4 0 3.7 2.8 6.5 6.4 6.5 3.6 0 6.6-2.8 6.6-6.7 0-3.9-2.2-8.4-5.5-11.3zm-1.1 15.5c-1.5 0-2.6-1.1-2.6-2.7 0-1.1.6-2.1 1.6-2.9.2 1.1.9 1.7 1.7 2.1.7.4 1.3 1 1.3 1.9 0 1-.8 1.6-2 1.6z"/></svg>热度 ${heat}°C`;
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
        lb.setAttribute('data-sc-dialog', 'lightbox');
        lb.setAttribute('role', 'dialog');
        lb.setAttribute('aria-modal', 'true');
        lb.innerHTML = `
          <button type="button" class="m3-lb-close" id="m3LbClose" aria-label="关闭">×</button>
          <button type="button" class="m3-lb-nav m3-lb-prev" id="m3LbPrev" aria-label="上一张"><svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m15 18-6-6 6-6"/></svg></button>
          <button type="button" class="m3-lb-nav m3-lb-next" id="m3LbNext" aria-label="下一张"><svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m9 18 6-6-6-6"/></svg></button>
          <div class="m3-lb-stage" id="m3LbStage" data-sc-dialog-panel></div>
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
        lb.querySelectorAll('video').forEach((v) => {
          try { if (typeof v._sanctuaryDestroy === 'function') v._sanctuaryDestroy(); else v.pause(); } catch (_) {}
        });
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
        stage.querySelectorAll('video').forEach((v) => {
          try { if (typeof v._sanctuaryDestroy === 'function') v._sanctuaryDestroy(); else v.pause(); } catch (_) {}
        });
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
        if (!stage || (window.__isSanctuaryMotionReduced && window.__isSanctuaryMotionReduced())) {
          lbIdx = nextIdx;
          renderGalleryLightboxItem();
          return;
        }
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

    // ==================== mpegts.js 架构启发：零外部依赖 HTTP-FLV 播放器 & LL-HLS 助手 ====================
    (function initSanctuaryStreamingCore() {
      if (window.SanctuaryFlvPlayer && window.SanctuaryLiveHelper) return;

      const isIosDevice = () => {
        const ua = navigator.userAgent || '';
        const isIpadOs = navigator.platform === 'MacIntel' && (navigator.maxTouchPoints || 0) > 1;
        return /iPhone|iPad|iPod/i.test(ua) || isIpadOs;
      };

      const canPlayNativeHls = () => {
        try {
          const v = document.createElement('video');
          return !!(v.canPlayType('application/vnd.apple.mpegurl') || v.canPlayType('application/x-mpegURL'));
        } catch (_) {
          return false;
        }
      };

      // ---- 轻量 ISO BMFF (fMP4) 构造器（供 FLV -> fMP4 实时转封装） ----
      const u32be = (v) => [(v >>> 24) & 0xFF, (v >>> 16) & 0xFF, (v >>> 8) & 0xFF, v & 0xFF];
      const u16be = (v) => [(v >>> 8) & 0xFF, v & 0xFF];
      const concatU8 = (parts) => {
        let len = 0;
        for (let i = 0; i < parts.length; i++) len += parts[i].length;
        const out = new Uint8Array(len);
        let off = 0;
        for (let i = 0; i < parts.length; i++) {
          out.set(parts[i], off);
          off += parts[i].length;
        }
        return out;
      };
      const mp4Box = (type, ...parts) => {
        let size = 8;
        for (let i = 0; i < parts.length; i++) size += parts[i].length;
        const out = new Uint8Array(size);
        out[0] = (size >>> 24) & 0xFF;
        out[1] = (size >>> 16) & 0xFF;
        out[2] = (size >>> 8) & 0xFF;
        out[3] = size & 0xFF;
        out[4] = type.charCodeAt(0);
        out[5] = type.charCodeAt(1);
        out[6] = type.charCodeAt(2);
        out[7] = type.charCodeAt(3);
        let off = 8;
        for (let i = 0; i < parts.length; i++) {
          out.set(parts[i], off);
          off += parts[i].length;
        }
        return out;
      };

      const buildFtyp = () => mp4Box('ftyp', new Uint8Array([
        0x69, 0x73, 0x6F, 0x6D, // isom
        0x00, 0x00, 0x00, 0x01,
        0x69, 0x73, 0x6F, 0x6D, // isom
        0x61, 0x76, 0x63, 0x31, // avc1
      ]));

      const buildEsds = (asc) => {
        const cfg = asc && asc.length ? asc : new Uint8Array([0x12, 0x10]);
        const decSpec = new Uint8Array(2 + cfg.length);
        decSpec[0] = 0x05;
        decSpec[1] = cfg.length;
        decSpec.set(cfg, 2);
        const decCfg = concatU8([
          new Uint8Array([0x04, 13 + decSpec.length, 0x40, 0x15, 0, 0, 0, 0, 0x01, 0xF4, 0x00, 0, 0x01, 0xF4, 0x00]),
          decSpec,
        ]);
        const slCfg = new Uint8Array([0x06, 0x01, 0x02]);
        const esDesc = concatU8([
          new Uint8Array([0x03, 3 + decCfg.length + slCfg.length, 0x00, 0x00, 0x00]),
          decCfg,
          slCfg,
        ]);
        return mp4Box('esds', new Uint8Array([0, 0, 0, 0]), esDesc);
      };

      const buildVideoTrak = (avcC, width, height) => {
        const w = width || 1280;
        const h = height || 720;
        const tkhd = mp4Box('tkhd', new Uint8Array([
          0, 0, 0, 7, 0, 0, 0, 0, 0, 0, 0, 0,
          0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
          0, 0, 0, 0, 0, 0, 0, 0,
          0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
          0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0,
          0, 0, 0, 0, 0, 0, 0, 0, 64, 0, 0, 0,
          ...u16be(w), 0, 0, ...u16be(h), 0, 0,
        ]));
        const mdhd = mp4Box('mdhd', new Uint8Array([
          0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
          ...u32be(1000), 0, 0, 0, 0, 0x55, 0xC4, 0, 0,
        ]));
        const hdlr = mp4Box('hdlr', new Uint8Array([
          0, 0, 0, 0, 0, 0, 0, 0,
          0x76, 0x69, 0x64, 0x65, // vide
          0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
          0x56, 0x69, 0x64, 0x65, 0x6F, 0,
        ]));
        const vmhd = mp4Box('vmhd', new Uint8Array([0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]));
        const dref = mp4Box('dref', new Uint8Array([0, 0, 0, 0, 0, 0, 0, 1]), mp4Box('url ', new Uint8Array([0, 0, 0, 1])));
        const dinf = mp4Box('dinf', dref);
        const avc1Header = new Uint8Array(78);
        avc1Header[7] = 1;
        avc1Header[24] = (w >>> 8) & 0xFF; avc1Header[25] = w & 0xFF;
        avc1Header[26] = (h >>> 8) & 0xFF; avc1Header[27] = h & 0xFF;
        avc1Header[29] = 0x48; avc1Header[33] = 0x48;
        avc1Header[41] = 1;
        avc1Header[75] = 0x18; avc1Header[76] = 0xFF; avc1Header[77] = 0xFF;
        const avc1 = mp4Box('avc1', avc1Header, mp4Box('avcC', avcC));
        const stsd = mp4Box('stsd', new Uint8Array([0, 0, 0, 0, 0, 0, 0, 1]), avc1);
        const emptyFull = new Uint8Array([0, 0, 0, 0, 0, 0, 0, 0]);
        const stbl = mp4Box(
          'stbl',
          stsd,
          mp4Box('stts', emptyFull),
          mp4Box('stsc', emptyFull),
          mp4Box('stsz', new Uint8Array([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])),
          mp4Box('stco', emptyFull)
        );
        const minf = mp4Box('minf', vmhd, dinf, stbl);
        const mdia = mp4Box('mdia', mdhd, hdlr, minf);
        return mp4Box('trak', tkhd, mdia);
      };

      const buildAudioTrak = (asc, sampleRate, channels) => {
        const sr = sampleRate || 48000;
        const ch = channels || 2;
        const tkhd = mp4Box('tkhd', new Uint8Array([
          0, 0, 0, 7, 0, 0, 0, 0, 0, 0, 0, 0,
          0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
          0, 0, 0, 0, 1, 0, 0, 0,
          0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
          0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0,
          0, 0, 0, 0, 0, 0, 0, 0, 64, 0, 0, 0,
          0, 0, 0, 0, 0, 0, 0, 0,
        ]));
        const mdhd = mp4Box('mdhd', new Uint8Array([
          0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
          ...u32be(1000), 0, 0, 0, 0, 0x55, 0xC4, 0, 0,
        ]));
        const hdlr = mp4Box('hdlr', new Uint8Array([
          0, 0, 0, 0, 0, 0, 0, 0,
          0x73, 0x6F, 0x75, 0x6E, // soun
          0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
          0x53, 0x6F, 0x75, 0x6E, 0x64, 0,
        ]));
        const smhd = mp4Box('smhd', new Uint8Array([0, 0, 0, 0, 0, 0, 0, 0]));
        const dref = mp4Box('dref', new Uint8Array([0, 0, 0, 0, 0, 0, 0, 1]), mp4Box('url ', new Uint8Array([0, 0, 0, 1])));
        const dinf = mp4Box('dinf', dref);
        const mp4aHdr = new Uint8Array(28);
        mp4aHdr[7] = 1;
        mp4aHdr[17] = ch;
        mp4aHdr[19] = 16;
        mp4aHdr[24] = (sr >>> 8) & 0xFF;
        mp4aHdr[25] = sr & 0xFF;
        const mp4a = mp4Box('mp4a', mp4aHdr, buildEsds(asc));
        const stsd = mp4Box('stsd', new Uint8Array([0, 0, 0, 0, 0, 0, 0, 1]), mp4a);
        const emptyFull = new Uint8Array([0, 0, 0, 0, 0, 0, 0, 0]);
        const stbl = mp4Box(
          'stbl',
          stsd,
          mp4Box('stts', emptyFull),
          mp4Box('stsc', emptyFull),
          mp4Box('stsz', new Uint8Array([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])),
          mp4Box('stco', emptyFull)
        );
        const minf = mp4Box('minf', smhd, dinf, stbl);
        const mdia = mp4Box('mdia', mdhd, hdlr, minf);
        return mp4Box('trak', tkhd, mdia);
      };

      const buildInitSegment = (avcC, asc, sampleRate, channels) => {
        const mvhd = mp4Box('mvhd', new Uint8Array([
          0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
          ...u32be(1000), 0, 0, 0, 0,
          0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
          0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
          0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0,
          0, 0, 0, 0, 0, 0, 0, 0, 64, 0, 0, 0,
          0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
          0, 0, 0, 3,
        ]));
        const traks = [];
        const trexList = [];
        if (avcC) {
          traks.push(buildVideoTrak(avcC, 1280, 720));
          trexList.push(mp4Box('trex', new Uint8Array([0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])));
        }
        if (asc) {
          traks.push(buildAudioTrak(asc, sampleRate, channels));
          trexList.push(mp4Box('trex', new Uint8Array([0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])));
        }
        const mvex = mp4Box('mvex', ...trexList);
        const moov = mp4Box('moov', mvhd, ...traks, mvex);
        return concatU8([buildFtyp(), moov]);
      };

      const buildMediaSegment = (seqNum, trackId, baseDecodeTime, samples) => {
        const mfhd = mp4Box('mfhd', new Uint8Array([0, 0, 0, 0, ...u32be(seqNum)]));
        const tfhd = mp4Box('tfhd', new Uint8Array([0, 0x02, 0, 0, ...u32be(trackId)]));
        const tfdt = mp4Box('tfdt', new Uint8Array([
          1, 0, 0, 0,
          ...u32be(Math.floor(baseDecodeTime / 4294967296)),
          ...u32be(baseDecodeTime >>> 0),
        ]));
        // trun v1 (支持有符号 CTS 兼容 B 帧) flags: data_offset(0x001) | duration(0x100) | size(0x200) | flags(0x400) | cts(0x800)
        const trunBody = new Uint8Array(12 + samples.length * 16);
        trunBody[0] = 1; trunBody[1] = 0; trunBody[2] = 0x0F; trunBody[3] = 0x01;
        trunBody.set(u32be(samples.length), 4);
        let dataOffsetPos = 8;
        let off = 12;
        let totalPayload = 0;
        for (let i = 0; i < samples.length; i++) {
          const s = samples[i];
          const flags = s.isKeyframe ? 0x02000000 : 0x01010000;
          trunBody.set(u32be(Math.max(1, s.duration || 33)), off);
          trunBody.set(u32be(s.data.length), off + 4);
          trunBody.set(u32be(flags), off + 8);
          trunBody.set(u32be((s.cts || 0) >>> 0), off + 12);
          off += 16;
          totalPayload += s.data.length;
        }
        const trun = mp4Box('trun', trunBody);
        const traf = mp4Box('traf', tfhd, tfdt, trun);
        const moof = mp4Box('moof', mfhd, traf);
        // 回填 data_offset = moof.length + 8 (mdat header)
        const dataOffset = moof.length + 8;
        const trunOffInMoof = moof.length - trun.length + 8 + dataOffsetPos;
        moof[trunOffInMoof] = (dataOffset >>> 24) & 0xFF;
        moof[trunOffInMoof + 1] = (dataOffset >>> 16) & 0xFF;
        moof[trunOffInMoof + 2] = (dataOffset >>> 8) & 0xFF;
        moof[trunOffInMoof + 3] = dataOffset & 0xFF;

        const mdatPayload = new Uint8Array(totalPayload);
        let pOff = 0;
        for (let i = 0; i < samples.length; i++) {
          mdatPayload.set(samples[i].data, pOff);
          pOff += samples[i].data.length;
        }
        const mdat = mp4Box('mdat', mdatPayload);
        return concatU8([moof, mdat]);
      };

      const AAC_SAMPLE_RATES = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350];

      class SanctuaryFlvPlayer {
        constructor(video, url, opts) {
          this.video = video;
          this.url = url;
          this.opts = Object.assign({
            isLive: true,
            autoCleanupMaxBackwardDuration: 15,
            autoCleanupMinBackwardDuration: 8,
            liveMaxLatency: 1.4,
            liveTargetLatency: 0.45,
            stutterSmoothBufferSec: 0.25,
          }, opts || {});
          this.destroyed = false;
          this.abortCtrl = null;
          this.ms = null;
          this.objectUrl = null;
          // mpegts.js 风格独立音视频 SourceBuffer，彻底规避 Chrome 单 Buffer 混轨校验失败
          this.videoSb = null;
          this.audioSb = null;
          this.videoQueue = [];
          this.audioQueue = [];
          this.avcC = null;
          this.asc = null;
          this.audioSampleRate = 48000;
          this.audioChannels = 2;
          this.gotVideoKeyframe = false;
          this.baseDts = null;
          this.videoSeqNum = 1;
          this.audioSeqNum = 1;
          this.videoSamples = [];
          this.audioSamples = [];
          this.flvBuf = new Uint8Array(0);
          this.flvHeaderParsed = false;
          this.chasingTimer = null;
          this.smoothUntil = 0;
          this.lastVideoTime = -1;
          this.deadTicks = 0;
          this.bytesThisSec = 0;
          this.kbps = 0;
          this.alignedStart = false;
          this._onWaiting = () => {
            if (this.destroyed || !this.opts.isLive) return;
            // 轻微卡顿时留出 250ms 人为缓冲窗口，优先平滑播放
            this.smoothUntil = performance.now() + 6500;
            try { this.video.playbackRate = 1.0; } catch (_) {}
          };
          this._onPlaying = () => {
            if (this.opts.onPlaying) this.opts.onPlaying();
          };
        }

        static isSupported() {
          return !!(window.MediaSource && window.fetch && window.ReadableStream);
        }

        start() {
          if (this.destroyed || !SanctuaryFlvPlayer.isSupported()) {
            if (this.opts.onError) this.opts.onError('浏览器不支持 MSE HTTP-FLV');
            return;
          }
          this.video.addEventListener('waiting', this._onWaiting);
          this.video.addEventListener('stalled', this._onWaiting);
          this.video.addEventListener('playing', this._onPlaying);

          this.ms = new MediaSource();
          this.objectUrl = URL.createObjectURL(this.ms);
          this.video.src = this.objectUrl;

          this.ms.addEventListener('sourceopen', () => {
            if (this.destroyed) return;
            this._startFetch();
            this._startLatencyChasing();
          }, { once: true });
        }

        _startFetch() {
          this.abortCtrl = new AbortController();
          fetch(this.url, {
            cache: 'no-store',
            signal: this.abortCtrl.signal,
          }).then(async (resp) => {
            if (this.destroyed) return;
            if (!resp.ok || !resp.body) {
              if (this.opts.onError) this.opts.onError('HTTP-FLV 状态码 ' + resp.status);
              return;
            }
            const reader = resp.body.getReader();
            while (!this.destroyed) {
              const { value, done } = await reader.read();
              if (done) break;
              if (value && value.byteLength > 0) {
                this.bytesThisSec += value.byteLength;
                this._consumeFlvBytes(value);
              }
            }
            if (!this.destroyed && this.opts.onError) {
              this.opts.onError('HTTP-FLV 连接已关闭');
            }
          }).catch((err) => {
            if (!this.destroyed && err && err.name !== 'AbortError' && this.opts.onError) {
              this.opts.onError(err.message || 'HTTP-FLV 拉流失败');
            }
          });
        }

        _consumeFlvBytes(chunk) {
          this.flvBuf = concatU8([this.flvBuf, chunk]);
          if (!this.flvHeaderParsed) {
            if (this.flvBuf.length < 13) return;
            if (this.flvBuf[0] === 0x46 && this.flvBuf[1] === 0x4C && this.flvBuf[2] === 0x56) {
              const offset = ((this.flvBuf[5] << 24) | (this.flvBuf[6] << 16) | (this.flvBuf[7] << 8) | this.flvBuf[8]) >>> 0;
              if (this.flvBuf.length < offset + 4) return;
              this.flvBuf = this.flvBuf.slice(offset + 4);
              this.flvHeaderParsed = true;
            } else {
              if (this.opts.onError) this.opts.onError('无效的 FLV 文件头');
              this.destroy();
              return;
            }
          }
          while (this.flvBuf.length >= 11) {
            const tagType = this.flvBuf[0];
            const dataSize = (this.flvBuf[1] << 16) | (this.flvBuf[2] << 8) | this.flvBuf[3];
            const total = 11 + dataSize + 4;
            if (this.flvBuf.length < total) break;
            const ts = (((this.flvBuf[7] << 24) | (this.flvBuf[4] << 16) | (this.flvBuf[5] << 8) | this.flvBuf[6]) >>> 0);
            const payload = this.flvBuf.slice(11, 11 + dataSize);
            this.flvBuf = this.flvBuf.slice(total);
            this._handleFlvTag(tagType, ts, payload);
          }
          this._flushRemuxSamples();
        }

        _initVideoSb() {
          if (this.videoSb || !this.avcC || !this.ms || this.ms.readyState !== 'open') return;
          let avcCodec = 'avc1.42C01F';
          if (this.avcC.length >= 4) {
            const p = this.avcC[1].toString(16).padStart(2, '0').toUpperCase();
            const c = this.avcC[2].toString(16).padStart(2, '0').toUpperCase();
            const l = this.avcC[3].toString(16).padStart(2, '0').toUpperCase();
            avcCodec = 'avc1.' + p + c + l;
          }
          const mime = `video/mp4; codecs="${avcCodec}"`;
          const chosen = MediaSource.isTypeSupported(mime) ? mime : 'video/mp4; codecs="avc1.42C01F"';
          try {
            this.videoSb = this.ms.addSourceBuffer(chosen);
            this.videoSb.mode = 'segments';
            this.videoSb.addEventListener('updateend', () => {
              this._alignStartIfNeeded();
              this._flushSb(this.videoSb, this.videoQueue);
            });
            this.videoQueue.push(buildInitSegment(this.avcC, null, 48000, 2));
            this._flushSb(this.videoSb, this.videoQueue);
            this.video.play().catch(() => {});
          } catch (e) {
            if (this.opts.onError) this.opts.onError('初始化视频 SourceBuffer 失败: ' + e.message);
          }
        }

        _initAudioSb() {
          if (this.audioSb || !this.asc || !this.ms || this.ms.readyState !== 'open') return;
          const mime = 'audio/mp4; codecs="mp4a.40.2"';
          if (!MediaSource.isTypeSupported(mime)) return;
          try {
            this.audioSb = this.ms.addSourceBuffer(mime);
            this.audioSb.mode = 'segments';
            this.audioSb.addEventListener('updateend', () => {
              this._alignStartIfNeeded();
              this._flushSb(this.audioSb, this.audioQueue);
            });
            this.audioQueue.push(buildInitSegment(null, this.asc, this.audioSampleRate, this.audioChannels));
            this._flushSb(this.audioSb, this.audioQueue);
          } catch (_) {}
        }

        _alignStartIfNeeded() {
          if (this.destroyed || !this.video) return;
          try {
            const buf = this.video.buffered;
            if (buf && buf.length > 0) {
              const start = buf.start(0);
              const cur = this.video.currentTime || 0;
              if (!this.alignedStart || cur < start - 0.05) {
                if (cur < start) {
                  this.video.currentTime = start + 0.02;
                }
                this.alignedStart = true;
                if (this.video.paused) this.video.play().catch(() => {});
              }
            }
          } catch (_) {}
        }

        _handleFlvTag(tagType, ts, payload) {
          if (tagType === 9 && payload.length >= 5) {
            const frameType = (payload[0] >>> 4) & 0x0F;
            const codecId = payload[0] & 0x0F;
            const pktType = payload[1];
            if (codecId !== 7) return;
            if (pktType === 0) {
              this.avcC = payload.slice(5);
              this._initVideoSb();
              return;
            }
            if (pktType === 1) {
              const isKf = frameType === 1;
              if (!this.gotVideoKeyframe) {
                if (!isKf) return;
                this.gotVideoKeyframe = true;
              }
              let cts = (payload[2] << 16) | (payload[3] << 8) | payload[4];
              if (cts & 0x800000) cts |= ~0xFFFFFF;
              if (this.baseDts === null) this.baseDts = ts;
              const relDts = Math.max(0, ts - this.baseDts);
              this.videoSamples.push({
                dts: relDts,
                cts,
                duration: 33,
                isKeyframe: isKf,
                data: payload.slice(5),
              });
            }
          } else if (tagType === 8 && payload.length >= 2) {
            const fmt = (payload[0] >>> 4) & 0x0F;
            const pktType = payload[1];
            if (fmt !== 10) return;
            if (pktType === 0 && payload.length >= 4) {
              this.asc = payload.slice(2);
              const srIdx = ((this.asc[0] & 0x07) << 1) | ((this.asc[1] >>> 7) & 0x01);
              this.audioSampleRate = AAC_SAMPLE_RATES[srIdx] || 48000;
              this.audioChannels = ((this.asc[1] >>> 3) & 0x0F) || 2;
              this._initAudioSb();
              return;
            }
            if (pktType === 1 && payload.length > 2) {
              if (this.baseDts === null) {
                if (this.avcC && !this.gotVideoKeyframe) return;
                this.baseDts = ts;
              }
              const relDts = Math.max(0, ts - this.baseDts);
              this.audioSamples.push({
                dts: relDts,
                cts: 0,
                duration: Math.round((1024 * 1000) / (this.audioSampleRate || 48000)),
                isKeyframe: true,
                data: payload.slice(2),
              });
            }
          }
        }

        _flushRemuxSamples() {
          if (this.videoSb && this.videoSamples.length >= 2) {
            const samples = this.videoSamples.splice(0, this.videoSamples.length - 1);
            const nextDts = this.videoSamples[0].dts;
            for (let i = 0; i < samples.length; i++) {
              const nd = (i + 1 < samples.length) ? samples[i + 1].dts : nextDts;
              samples[i].duration = Math.max(1, Math.min(200, nd - samples[i].dts || 33));
            }
            const seg = buildMediaSegment(this.videoSeqNum++, 1, samples[0].dts, samples);
            this.videoQueue.push(seg);
            if (this.videoQueue.length > 36) this.videoQueue.splice(0, this.videoQueue.length - 18);
            this._flushSb(this.videoSb, this.videoQueue);
          }
          if (this.audioSb && this.audioSamples.length >= 4) {
            const samples = this.audioSamples.splice(0, this.audioSamples.length - 1);
            const nextDts = this.audioSamples[0].dts;
            for (let i = 0; i < samples.length; i++) {
              const nd = (i + 1 < samples.length) ? samples[i + 1].dts : nextDts;
              samples[i].duration = Math.max(1, Math.min(120, nd - samples[i].dts || 21));
            }
            const seg = buildMediaSegment(this.audioSeqNum++, 2, samples[0].dts, samples);
            this.audioQueue.push(seg);
            if (this.audioQueue.length > 48) this.audioQueue.splice(0, this.audioQueue.length - 24);
            this._flushSb(this.audioSb, this.audioQueue);
          }
        }

        _flushSb(sb, queue) {
          if (this.destroyed || !sb || sb.updating || !this.ms || this.ms.readyState !== 'open') return;
          // mpegts.js 风格 autoCleanupSourceBuffer：自动回收旧后向缓冲
          try {
            if (sb.buffered && sb.buffered.length > 0) {
              const start = sb.buffered.start(0);
              const cur = this.video.currentTime || 0;
              if (cur - start > this.opts.autoCleanupMaxBackwardDuration) {
                const removeEnd = Math.max(start, cur - this.opts.autoCleanupMinBackwardDuration);
                if (removeEnd > start + 0.5) {
                  sb.remove(start, removeEnd);
                  return;
                }
              }
            }
          } catch (_) {}

          if (queue.length === 0) return;
          const next = queue.shift();
          try {
            sb.appendBuffer(next);
          } catch (err) {
            if (err && err.name === 'QuotaExceededError') {
              queue.unshift(next);
              try {
                const end = sb.buffered.end(sb.buffered.length - 1);
                sb.remove(0, Math.max(0, end - 4));
              } catch (_) {}
            }
          }
        }

        _startLatencyChasing() {
          if (!this.opts.isLive) return;
          this.chasingTimer = setInterval(() => {
            if (this.destroyed || !this.video) return;
            this.kbps = Math.round((this.bytesThisSec * 8) / 1000);
            this.bytesThisSec = 0;

            const buf = this.video.buffered;
            if (!buf || buf.length === 0) return;
            const start = buf.start(0);
            const end = buf.end(buf.length - 1);
            const cur = this.video.currentTime || 0;

            // 首帧缓冲起点对齐（防止 currentTime=0 卡在 buffered.start(0) 之前）
            if (cur < start) {
              try { this.video.currentTime = start + 0.02; } catch (_) {}
              if (this.video.paused) this.video.play().catch(() => {});
              return;
            }

            // 缓冲空洞跳过（gap skipping）
            if (buf.length > 1) {
              for (let i = 0; i < buf.length - 1; i++) {
                if (cur >= buf.end(i) - 0.05 && cur < buf.start(i + 1)) {
                  try { this.video.currentTime = buf.start(i + 1) + 0.02; } catch (_) {}
                  return;
                }
              }
            }

            // 死帧看门狗
            if (!this.video.paused) {
              if (Math.abs(cur - this.lastVideoTime) < 0.005) {
                this.deadTicks++;
                if (this.deadTicks >= 5 && end > cur + 0.25) {
                  try { this.video.currentTime = Math.max(0, end - 0.30); } catch (_) {}
                  this.deadTicks = 0;
                  return;
                }
              } else {
                this.deadTicks = 0;
                this.lastVideoTime = cur;
              }
            }

            const latency = end - cur;
            const inSmooth = performance.now() < this.smoothUntil;
            const target = inSmooth
              ? (this.opts.liveTargetLatency + this.opts.stutterSmoothBufferSec)
              : this.opts.liveTargetLatency;

            if (latency > this.opts.liveMaxLatency + 1.2) {
              try { this.video.currentTime = Math.max(0, end - target); } catch (_) {}
              try { this.video.playbackRate = 1.0; } catch (_) {}
            } else if (latency > this.opts.liveMaxLatency) {
              try { this.video.playbackRate = 1.15; } catch (_) {}
            } else if (latency > target + 0.35) {
              try { this.video.playbackRate = 1.06; } catch (_) {}
            } else {
              try { this.video.playbackRate = 1.0; } catch (_) {}
            }
          }, 1000);
        }

        destroy() {
          this.destroyed = true;
          if (this.chasingTimer) { clearInterval(this.chasingTimer); this.chasingTimer = null; }
          if (this.abortCtrl) { try { this.abortCtrl.abort(); } catch (_) {} this.abortCtrl = null; }
          if (this.video) {
            this.video.removeEventListener('waiting', this._onWaiting);
            this.video.removeEventListener('stalled', this._onWaiting);
            this.video.removeEventListener('playing', this._onPlaying);
            try { this.video.playbackRate = 1.0; } catch (_) {}
          }
          if (this.ms && this.ms.readyState === 'open') {
            try { this.ms.endOfStream(); } catch (_) {}
          }
          if (this.objectUrl) {
            try { URL.revokeObjectURL(this.objectUrl); } catch (_) {}
            this.objectUrl = null;
          }
          this.videoSb = null;
          this.audioSb = null;
          this.videoQueue = [];
          this.audioQueue = [];
        }
      }

      const attachLlHls = (video, url, opts) => {
        const o = opts || {};
        let destroyed = false;
        let retryCount = 0;
        let retryTimer = null;
        const onPlaying = () => {
          retryCount = 0;
          if (o.onPlaying) o.onPlaying();
        };
        const onError = () => {
          if (destroyed) return;
          if (retryCount < 3) {
            retryCount++;
            clearTimeout(retryTimer);
            retryTimer = setTimeout(() => {
              if (destroyed) return;
              const sep = url.includes('?') ? '&' : '?';
              video.src = url + sep + '_t=' + Date.now();
              video.play().catch(() => {});
            }, 900 * retryCount);
          } else if (o.onError) {
            o.onError('LL-HLS 播放失败');
          }
        };
        video.addEventListener('playing', onPlaying);
        video.addEventListener('error', onError);
        video.src = url;
        video.play().catch(() => {});
        return {
          destroy() {
            destroyed = true;
            clearTimeout(retryTimer);
            video.removeEventListener('playing', onPlaying);
            video.removeEventListener('error', onError);
            try {
              video.pause();
              video.removeAttribute('src');
              video.load();
            } catch (_) {}
          },
        };
      };

      window.SanctuaryFlvPlayer = SanctuaryFlvPlayer;
      window.SanctuaryLiveHelper = { isIosDevice, canPlayNativeHls, attachLlHls };
    })();

    window.initSanctuaryVideoPlayers = (root = document) => {
      const scope = root || document;
      scope.querySelectorAll('video[controls]').forEach((video) => {
        if (video.dataset.m3PlayerReady === '1') return;
        if (video.classList.contains('album-hero-bg-media')) return;
        video.dataset.m3PlayerReady = '1';
        video.removeAttribute('controls');
        try { video.preservesPitch = true; } catch (_) {}

        const wrap = document.createElement('div');
        wrap.className = 'm3-video-wrap is-paused';
        wrap.setAttribute('data-sc-player', 'video');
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

        // 若为 .flv 或 .m3u8 流地址，自动挂载 SanctuaryFlvPlayer / LL-HLS
        let streamAdapter = null;
        const rawSrc = video.getAttribute('src') || (video.querySelector('source') && video.querySelector('source').getAttribute('src')) || '';
        if (/\.flv(\?|$)/i.test(rawSrc) && window.SanctuaryFlvPlayer && window.SanctuaryFlvPlayer.isSupported()) {
          streamAdapter = new window.SanctuaryFlvPlayer(video, rawSrc, { isLive: false });
          streamAdapter.start();
        } else if (/\.m3u8(\?|$)/i.test(rawSrc) && window.SanctuaryLiveHelper && window.SanctuaryLiveHelper.canPlayNativeHls()) {
          streamAdapter = window.SanctuaryLiveHelper.attachLlHls(video, rawSrc, {});
        }
        video._sanctuaryDestroy = () => {
          if (streamAdapter) {
            try { streamAdapter.destroy(); } catch (_) {}
            streamAdapter = null;
          }
          try {
            video.pause();
            video.removeAttribute('src');
            video.load();
          } catch (_) {}
        };

        const spinner = document.createElement('div');
        spinner.className = 'm3-video-spinner';
        wrap.appendChild(spinner);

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
        bar.setAttribute('data-sc-player-controls', '');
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
        playBtn.setAttribute('data-sc-player-play', '');
        playBtn.title = '播放 / 暂停';
        playBtn.innerHTML = playSvg;

        const timeEl = document.createElement('span');
        timeEl.className = 'm3-vtime';
        timeEl.textContent = '0:00 / 0:00';

        const seekWrap = document.createElement('div');
        seekWrap.className = 'm3-vseek-wrap';
        const bufferedTrack = document.createElement('div');
        bufferedTrack.className = 'm3-vbuffered';
        const bufferedFill = document.createElement('div');
        bufferedFill.className = 'm3-vbuffered-fill';
        bufferedTrack.appendChild(bufferedFill);
        const seek = document.createElement('input');
        seek.type = 'range';
        seek.className = 'm3-vseek';
        seek.setAttribute('data-sc-player-progress', '');
        seek.min = '0';
        seek.max = '1000';
        seek.value = '0';
        seekWrap.appendChild(bufferedTrack);
        seekWrap.appendChild(seek);

        // 倍速选择控件（保持音调不变）
        const rateWrap = document.createElement('div');
        rateWrap.className = 'm3-vrate-wrap';
        const rateBtn = document.createElement('button');
        rateBtn.type = 'button';
        rateBtn.className = 'm3-vrate-btn';
        rateBtn.title = '播放倍速';
        rateBtn.textContent = '1x';
        const rateMenu = document.createElement('div');
        rateMenu.className = 'm3-vrate-menu';
        [0.5, 1.0, 1.25, 1.5, 2.0].forEach((r) => {
          const opt = document.createElement('button');
          opt.type = 'button';
          opt.className = 'm3-vrate-opt' + (r === 1.0 ? ' active' : '');
          opt.textContent = r + 'x';
          opt.onclick = (ev) => {
            ev.stopPropagation();
            video.playbackRate = r;
            try { video.preservesPitch = true; } catch (_) {}
            rateBtn.textContent = r + 'x';
            rateMenu.querySelectorAll('.m3-vrate-opt').forEach((el) => el.classList.toggle('active', el === opt));
            rateWrap.classList.remove('open');
            showOsd(r + 'x');
          };
          rateMenu.appendChild(opt);
        });
        rateBtn.onclick = (ev) => {
          ev.stopPropagation();
          rateWrap.classList.toggle('open');
        };
        rateWrap.appendChild(rateBtn);
        rateWrap.appendChild(rateMenu);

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
        bar.appendChild(seekWrap);
        bar.appendChild(rateWrap);
        bar.appendChild(volWrap);
        bar.appendChild(pipBtn);
        bar.appendChild(fsBtn);
        wrap.appendChild(bar);

        const syncPlay = () => {
          const paused = video.paused;
          wrap.classList.toggle('is-paused', paused);
          playBtn.innerHTML = paused ? playSvg : pauseSvg;
        };
        const syncBuffered = () => {
          const d = video.duration || 0;
          if (d > 0 && video.buffered && video.buffered.length > 0) {
            const end = video.buffered.end(video.buffered.length - 1);
            bufferedFill.style.width = Math.min(100, Math.max(0, (end / d) * 100)).toFixed(1) + '%';
          }
        };
        const syncTime = () => {
          const d = video.duration || 0;
          const c = video.currentTime || 0;
          timeEl.textContent = `${fmtVideoTime(c)} / ${fmtVideoTime(d)}`;
          if (d > 0 && isFinite(d)) seek.value = String(Math.round((c / d) * 1000));
          syncBuffered();
        };
        const togglePlay = () => {
          if (video.paused) video.play().catch(() => {}); else video.pause();
        };

        // mpegts.js 风格卡顿恢复与空洞跳过（最多自动重试 2 次并保留播放进度）
        let retryCount = 0;
        let stallTimer = null;
        const tryGapSkip = () => {
          if (!video.buffered || video.buffered.length < 2) return false;
          const cur = video.currentTime || 0;
          for (let i = 0; i < video.buffered.length - 1; i++) {
            if (cur >= video.buffered.end(i) - 0.15 && cur < video.buffered.start(i + 1)) {
              video.currentTime = video.buffered.start(i + 1) + 0.05;
              return true;
            }
          }
          return false;
        };
        const handleStall = () => {
          if (video.paused || video.ended) return;
          wrap.classList.add('is-buffering');
          clearTimeout(stallTimer);
          stallTimer = setTimeout(() => {
            if (video.paused || video.ended || video.readyState >= 3) {
              wrap.classList.remove('is-buffering');
              return;
            }
            if (tryGapSkip()) return;
            if (!streamAdapter && retryCount < 2 && video.currentSrc) {
              retryCount++;
              const resumeAt = video.currentTime || 0;
              try {
                video.load();
                video.currentTime = resumeAt;
                video.play().catch(() => {});
              } catch (_) {}
            }
          }, 3500);
        };

        playBtn.onclick = togglePlay;
        video.addEventListener('click', (e) => { e.stopPropagation(); rateWrap.classList.remove('open'); wrap.focus(); togglePlay(); });
        video.addEventListener('dblclick', (e) => { e.stopPropagation(); fsBtn.click(); });
        video.addEventListener('play', syncPlay);
        video.addEventListener('pause', () => { syncPlay(); wrap.classList.remove('is-buffering'); });
        video.addEventListener('playing', () => { retryCount = 0; clearTimeout(stallTimer); wrap.classList.remove('is-buffering'); });
        video.addEventListener('canplay', () => { wrap.classList.remove('is-buffering'); });
        video.addEventListener('waiting', handleStall);
        video.addEventListener('stalled', handleStall);
        video.addEventListener('progress', syncBuffered);
        video.addEventListener('loadedmetadata', syncTime);
        video.addEventListener('timeupdate', syncTime);
        seek.addEventListener('input', () => {
          if (video.duration > 0 && isFinite(video.duration)) video.currentTime = (Number(seek.value) / 1000) * video.duration;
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
          const fsEl = document.fullscreenElement || document.webkitFullscreenElement;
          if (fsEl) {
            if (document.exitFullscreen) document.exitFullscreen().catch(() => {});
            else if (document.webkitExitFullscreen) document.webkitExitFullscreen();
          } else if (wrap.requestFullscreen) {
            wrap.requestFullscreen().catch(() => {});
          } else if (wrap.webkitRequestFullscreen) {
            wrap.webkitRequestFullscreen();
          } else if (video.webkitEnterFullscreen) {
            video.webkitEnterFullscreen();
          }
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
          } else if (e.key === 'ArrowUp') {
            e.preventDefault(); e.stopPropagation();
            video.muted = false;
            video.volume = Math.min(1, +(video.volume + 0.1).toFixed(2));
            volSlider.value = String(video.volume);
            muteBtn.innerHTML = volOnSvg;
            showOsd('音量 ' + Math.round(video.volume * 100) + '%');
          } else if (e.key === 'ArrowDown') {
            e.preventDefault(); e.stopPropagation();
            video.volume = Math.max(0, +(video.volume - 0.1).toFixed(2));
            video.muted = video.volume === 0;
            volSlider.value = String(video.volume);
            muteBtn.innerHTML = video.muted ? volMuteSvg : volOnSvg;
            showOsd('音量 ' + Math.round(video.volume * 100) + '%');
          } else if (e.key === 'm' || e.key === 'M') {
            e.preventDefault(); e.stopPropagation();
            muteBtn.click();
            showOsd(video.muted ? '已静音' : '取消静音');
          } else if (e.key === 'f' || e.key === 'F') {
            e.preventDefault(); e.stopPropagation();
            fsBtn.click();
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

    // (动态背景画布逻辑已独立拆分至 src/assets/scripts/background.js)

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

      if (window.SanctuaryEmoji) {
        window.SanctuaryEmoji.parse(document.body);
        window.SanctuaryEmoji.observe();
      }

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
      if (window.SanctuaryLinkPreview) {
        window.SanctuaryLinkPreview.enhance(document.getElementById('pjaxMain') || document.body);
        window.SanctuaryLinkPreview.observe();
      }
      syncThemeIcons();
      window.__syncSanctuaryMotionPolicy();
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
          window.__syncSanctuaryMotionPolicy();
        });
      }
      const sysMotionMq = window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)');
      if (sysMotionMq && !window.__SYS_MOTION_MQ_BOUND__) {
        window.__SYS_MOTION_MQ_BOUND__ = true;
        sysMotionMq.addEventListener('change', () => {
          window.__syncSanctuaryMotionPolicy();
        });
      }
      const sysContrastMq = window.matchMedia && window.matchMedia('(prefers-contrast: more)');
      if (sysContrastMq && !window.__SYS_CONTRAST_MQ_BOUND__) {
        window.__SYS_CONTRAST_MQ_BOUND__ = true;
        sysContrastMq.addEventListener('change', (ev) => {
          if (localStorage.getItem('sanctuary_contrast')) return;
          const policy = window.__SANCTUARY_THEME_POLICY__ || {};
          if (policy.highContrast || ev.matches) document.documentElement.setAttribute('data-contrast', 'high');
          else document.documentElement.removeAttribute('data-contrast');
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
            window.__syncSanctuaryMotionPolicy();
          };
          const rect = themeBtn.getBoundingClientRect();
          const x = rect.left + rect.width / 2;
          const y = rect.top + rect.height / 2;
          const endRadius = Math.hypot(Math.max(x, window.innerWidth - x), Math.max(y, window.innerHeight - y));
          const reduced = !!(window.__isSanctuaryMotionReduced && window.__isSanctuaryMotionReduced());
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
        const stopHueDrag = () => {
          document.documentElement.classList.remove('is-color-dragging');
        };
        hueSlider.addEventListener('pointerdown', () => {
          document.documentElement.classList.add('is-color-dragging');
          window.addEventListener('pointerup', stopHueDrag, { once: true });
          window.addEventListener('pointercancel', stopHueDrag, { once: true });
          window.addEventListener('blur', stopHueDrag, { once: true });
        });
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
        && u.pathname !== '/live';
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

    const pjaxPrefetchCtrls = new Map();

    function abortAllPrefetches() {
      pjaxPrefetchCtrls.forEach((ctrl) => {
        try { ctrl.abort(); } catch (_) {}
      });
      pjaxPrefetchCtrls.clear();
      pjaxInflight.clear();
    }

    function pjaxPrefetch(rawUrl) {
      let u;
      try { u = new URL(rawUrl, location.href); } catch (_) { return; }
      if (!pjaxCanCache(u)) return;
      const key = pjaxCacheKey(u);
      if (key === pjaxCacheKey(location) || pjaxCacheGet(key) || pjaxInflight.has(key)) return;
      const ctrl = new AbortController();
      const timer = setTimeout(() => { try { ctrl.abort(); } catch (_) {} }, 5000);
      pjaxPrefetchCtrls.set(key, ctrl);
      const p = fetch(u.href, { credentials: 'same-origin', signal: ctrl.signal })
        .then((res) => (res.ok ? res.text().then((html) => ({ html, url: res.url || u.href, ts: Date.now() })) : null))
        .then((entry) => {
          if (entry) pjaxCacheSet(key, entry);
          return entry;
        })
        .catch(() => null)
        .finally(() => {
          clearTimeout(timer);
          if (pjaxPrefetchCtrls.get(key) === ctrl) pjaxPrefetchCtrls.delete(key);
          if (pjaxInflight.get(key) === p) pjaxInflight.delete(key);
        });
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

      if (typeof window.__pjaxBeforeNavigate === 'function') {
        try { window.__pjaxBeforeNavigate(); } catch (_) {}
        window.__pjaxBeforeNavigate = null;
      }

      abortAllPrefetches();
      if (navAbortCtrl) navAbortCtrl.abort();
      navAbortCtrl = new AbortController();
      const signal = navAbortCtrl.signal;
      const key = pjaxCacheKey(url);
      let navTimedOut = false;
      const navTimer = setTimeout(() => {
        navTimedOut = true;
        try { navAbortCtrl.abort(); } catch (_) {}
      }, 8000);

      try {
        let entry = pjaxCanCache(url) ? pjaxCacheGet(key) : null;
        if (!entry) {
          pjaxSetBar(32, true);
          const res = await fetch(url.href, { credentials: 'same-origin', signal });
          if (!res.ok) {
            clearTimeout(navTimer);
            pjaxSetBar(100, false);
            location.href = url.href;
            return;
          }
          const html = await res.text();
          entry = { html, url: res.url || url.href, ts: Date.now() };
          if (pjaxCanCache(url)) pjaxCacheSet(key, entry);
        }
        clearTimeout(navTimer);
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
        window.__pjaxBeforeNavigate = null;

        if (doc.body && document.body) {
          ['data-sc-route', 'data-sc-layout'].forEach((attr) => {
            const val = doc.body.getAttribute(attr);
            if (val !== null) document.body.setAttribute(attr, val);
            else document.body.removeAttribute(attr);
          });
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
        clearTimeout(navTimer);
        pjaxSetBar(100, false);
        if (err && err.name === 'AbortError' && !navTimedOut) return;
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

    // (自定义光标逻辑已独立拆分至 src/assets/scripts/cursor.js)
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
      const inputs = document.querySelectorAll('.comment-input-box, #gbInput, #amaQuestionInput, #liveChatInput');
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
            formOrRow.querySelectorAll('button[type="submit"], .comment-send-btn, #amaSendBtn, #liveChatSendBtn').forEach((b) => { b.disabled = true; });
          }
        });
      } else {
        inputs.forEach((inp) => {
          if (inp.disabled && inp.dataset.origPlaceholder !== undefined) {
            inp.disabled = false;
            inp.placeholder = inp.dataset.origPlaceholder;
            const formOrRow = inp.closest('form') || inp.parentElement;
            if (formOrRow) {
              formOrRow.querySelectorAll('button[type="submit"], .comment-send-btn, #amaSendBtn, #liveChatSendBtn').forEach((b) => { b.disabled = false; });
            }
          }
        });
      }
    };
    window.__syncMuteState();
    setInterval(window.__syncMuteState, 1000);

    // =========================================================
    // 全站 Twitter Emoji (Twemoji) 渲染与共享 M3 表情选择器
    // =========================================================
    window.SanctuaryEmoji = (() => {
      const TWEMOJI_OPTS = {
        base: 'https://cdn.jsdelivr.net/gh/jdecked/twemoji@15.1.0/assets/',
        folder: 'svg',
        ext: '.svg'
      };
      const SKIP_TAGS = new Set(['INPUT', 'TEXTAREA', 'SCRIPT', 'STYLE', 'CODE', 'PRE', 'NOSCRIPT', 'OPTION', 'TITLE']);
      const CATEGORIES = [
        {
          id: 'hot',
          label: '常用',
          items: ['😂','🤣','😊','😄','😍','🥰','😎','🤗','🤔','😭','😡','🤯','🥳','😴','👍','👏','🙏','🙌','🫶','❤️','🔥','✨','🎉','💯','👀','⭐','🎵','👋']
        },
        {
          id: 'face',
          label: '表情',
          items: ['😀','😁','😅','😉','😌','😋','😛','😜','🤪','🤨','🧐','🤓','🤩','😏','😒','🙄','😬','😔','😢','😱','😳','🥺','😇','🤠','🤡','👻','💀','🤖']
        },
        {
          id: 'vibe',
          label: '氛围',
          items: ['💖','🧡','💛','💚','💙','💜','🖤','🤍','💔','❣️','💕','💞','💓','💗','💘','💝','💥','💫','💦','💨','🌈','☀️','🌙','⚡','❄️','🎈','🎁','🏆']
        },
        {
          id: 'nature',
          label: '自然',
          items: ['🐱','🐶','🦊','🐼','🐨','🐯','🐰','🐻','🐸','🐧','🐦','🦋','🐝','🐳','🐙','🌸','🌺','🌻','🌹','🌷','🍀','🌿','🌱','🍁','🌊','⛰️','🌌','🌠']
        },
        {
          id: 'life',
          label: '生活',
          items: ['☕','🍵','🧋','🥤','🍰','🧁','🍩','🍪','🍕','🍔','🍜','🍣','🍓','🍑','🍒','🍋','📷','🎧','🎮','🎬','💻','📱','🚀','💡','📚','✏️','🎨','🎧']
        }
      ];
      let observer = null;
      let parseQueued = false;
      let loadHooked = false;
      const pendingRoots = new Set();

      function parseNode(root) {
        const target = root || document.body;
        if (!target) return;
        if (!window.twemoji || typeof window.twemoji.parse !== 'function') {
          if (!loadHooked) {
            loadHooked = true;
            window.addEventListener('load', () => {
              if (window.twemoji && typeof window.twemoji.parse === 'function') {
                parseNode(document.body);
              }
            }, { once: true });
          }
          return;
        }
        try {
          if (target.nodeType === 1 && SKIP_TAGS.has(target.tagName)) return;
          if (target.nodeType === 1 && target.tagName === 'IMG' && target.classList.contains('emoji')) return;
          const walker = document.createTreeWalker(target, NodeFilter.SHOW_TEXT, {
            acceptNode(node) {
              const p = node.parentElement;
              if (!p || SKIP_TAGS.has(p.tagName) || p.closest('code, pre, script, style, textarea')) {
                return NodeFilter.FILTER_REJECT;
              }
              return node.nodeValue && /\p{Extended_Pictographic}/u.test(node.nodeValue)
                ? NodeFilter.FILTER_ACCEPT
                : NodeFilter.FILTER_SKIP;
            }
          });
          const parents = new Set();
          let cur;
          while ((cur = walker.nextNode())) {
            if (cur.parentElement) parents.add(cur.parentElement);
          }
          parents.forEach((el) => {
            try { window.twemoji.parse(el, TWEMOJI_OPTS); } catch (_) {}
          });
        } catch (_) {}
      }

      function flushPending() {
        parseQueued = false;
        const roots = Array.from(pendingRoots);
        pendingRoots.clear();
        roots.forEach((r) => {
          if (r && r.isConnected) parseNode(r);
        });
      }

      function observe() {
        if (observer || !document.body || typeof MutationObserver !== 'function') return;
        observer = new MutationObserver((mutations) => {
          for (const m of mutations) {
            if (m.type === 'childList') {
              m.addedNodes.forEach((n) => {
                if (n.nodeType === 1) {
                  if (n.tagName === 'IMG' && n.classList.contains('emoji')) return;
                  if (SKIP_TAGS.has(n.tagName)) return;
                  pendingRoots.add(n);
                } else if (n.nodeType === 3 && n.parentElement && !SKIP_TAGS.has(n.parentElement.tagName)) {
                  pendingRoots.add(n.parentElement);
                }
              });
            }
          }
          if (pendingRoots.size > 0 && !parseQueued) {
            parseQueued = true;
            requestAnimationFrame(flushPending);
          }
        });
        observer.observe(document.body, { childList: true, subtree: true });
      }

      function mountPicker(container, onSelect) {
        if (!container) return;
        container.__m3EmojiOnSelect = onSelect;
        if (container.dataset.m3EmojiMounted === '1') {
          parseNode(container);
          if (typeof container.__m3EmojiSync === 'function') container.__m3EmojiSync();
          return;
        }
        container.dataset.m3EmojiMounted = '1';
        container.classList.add('m3-emoji-popover');
        container.innerHTML = '';

        const header = document.createElement('div');
        header.className = 'm3-emoji-header';
        const title = document.createElement('span');
        title.className = 'm3-emoji-title';
        title.textContent = '选择表情';
        header.appendChild(title);

        const tabs = document.createElement('div');
        tabs.className = 'm3-emoji-tabs';
        const indicator = document.createElement('div');
        indicator.className = 'm3-emoji-tab-indicator';
        indicator.style.width = `calc((100% - 6px) / ${CATEGORIES.length})`;
        tabs.appendChild(indicator);

        const pager = document.createElement('div');
        pager.className = 'm3-emoji-pager';

        const dotsWrap = document.createElement('div');
        dotsWrap.className = 'm3-emoji-dots';

        let activeIndex = 0;
        let suppressClickUntil = 0;
        const tabEls = [];
        const dotEls = [];

        const applyVisualProgress = (progress) => {
          const clamped = Math.max(0, Math.min(CATEGORIES.length - 1, progress));
          indicator.style.transform = `translate3d(${(clamped * 100).toFixed(3)}%, 0, 0)`;
          const nearest = Math.round(clamped);
          if (nearest !== activeIndex) {
            activeIndex = nearest;
          }
          tabEls.forEach((t, idx) => t.classList.toggle('is-active', idx === activeIndex));
          dotEls.forEach((d, idx) => d.classList.toggle('is-active', idx === activeIndex));
        };

        const scrollToPage = (idx, smooth = true) => {
          const targetIdx = Math.max(0, Math.min(CATEGORIES.length - 1, idx));
          const pageW = pager.clientWidth;
          activeIndex = targetIdx;
          if (pageW > 0) {
            pager.scrollTo({ left: targetIdx * pageW, behavior: smooth ? 'smooth' : 'auto' });
          } else {
            applyVisualProgress(targetIdx);
          }
        };

        CATEGORIES.forEach((cat, idx) => {
          const tab = document.createElement('button');
          tab.type = 'button';
          tab.className = 'm3-emoji-tab' + (idx === 0 ? ' is-active' : '');
          tab.textContent = cat.label;
          tab.addEventListener('click', (ev) => {
            ev.preventDefault();
            ev.stopPropagation();
            scrollToPage(idx, true);
          });
          tabs.appendChild(tab);
          tabEls.push(tab);

          const page = document.createElement('div');
          page.className = 'm3-emoji-page';
          const grid = document.createElement('div');
          grid.className = 'm3-emoji-grid';
          cat.items.forEach((em) => {
            const btn = document.createElement('button');
            btn.type = 'button';
            btn.className = 'm3-emoji-btn';
            btn.dataset.emoji = em;
            btn.setAttribute('aria-label', em);
            btn.textContent = em;
            btn.addEventListener('click', (ev) => {
              ev.preventDefault();
              ev.stopPropagation();
              if (performance.now() < suppressClickUntil) return;
              if (typeof container.__m3EmojiOnSelect === 'function') {
                container.__m3EmojiOnSelect(em);
              }
            });
            grid.appendChild(btn);
          });
          page.appendChild(grid);
          pager.appendChild(page);

          const dot = document.createElement('button');
          dot.type = 'button';
          dot.className = 'm3-emoji-dot' + (idx === 0 ? ' is-active' : '');
          dot.setAttribute('aria-label', cat.label);
          dot.addEventListener('click', (ev) => {
            ev.preventDefault();
            ev.stopPropagation();
            scrollToPage(idx, true);
          });
          dotsWrap.appendChild(dot);
          dotEls.push(dot);
        });

        let scrollRaf = 0;
        pager.addEventListener('scroll', () => {
          if (scrollRaf) return;
          scrollRaf = requestAnimationFrame(() => {
            scrollRaf = 0;
            const pageW = pager.clientWidth;
            if (pageW > 0) {
              applyVisualProgress(pager.scrollLeft / pageW);
            }
          });
        }, { passive: true });

        // 桌面端鼠标左右拖拽连贯滑动（触屏/触控板原生支持 scroll-snap + 惯性滑动）
        let dragState = null;
        pager.addEventListener('pointerdown', (ev) => {
          if (ev.pointerType !== 'mouse' || ev.button !== 0) return;
          dragState = {
            pointerId: ev.pointerId,
            startX: ev.clientX,
            startScrollLeft: pager.scrollLeft,
            lastX: ev.clientX,
            lastTime: performance.now(),
            velocity: 0,
            moved: false
          };
        });

        const onMouseMove = (ev) => {
          if (!dragState || ev.pointerId !== dragState.pointerId) return;
          const dx = ev.clientX - dragState.startX;
          if (!dragState.moved && Math.abs(dx) > 6) {
            dragState.moved = true;
            pager.classList.add('is-dragging');
            try { pager.setPointerCapture(ev.pointerId); } catch (_) {}
          }
          if (!dragState.moved) return;
          const now = performance.now();
          const dt = Math.max(1, now - dragState.lastTime);
          dragState.velocity = (ev.clientX - dragState.lastX) / dt;
          dragState.lastX = ev.clientX;
          dragState.lastTime = now;
          pager.scrollLeft = dragState.startScrollLeft - dx;
          const pageW = pager.clientWidth;
          if (pageW > 0) applyVisualProgress(pager.scrollLeft / pageW);
        };

        const endMouseDrag = (ev) => {
          if (!dragState || ev.pointerId !== dragState.pointerId) return;
          const st = dragState;
          dragState = null;
          try { if (pager.hasPointerCapture(ev.pointerId)) pager.releasePointerCapture(ev.pointerId); } catch (_) {}
          if (st.moved) {
            suppressClickUntil = performance.now() + 260;
            const pageW = pager.clientWidth || 1;
            // 结合释放瞬时速度预测落点，实现类似手机桌面的连贯惯性翻页
            const projected = pager.scrollLeft - st.velocity * 180;
            const targetIdx = Math.max(0, Math.min(CATEGORIES.length - 1, Math.round(projected / pageW)));
            pager.classList.remove('is-dragging');
            pager.scrollTo({ left: targetIdx * pageW, behavior: 'smooth' });
          }
        };

        pager.addEventListener('pointermove', onMouseMove);
        pager.addEventListener('pointerup', endMouseDrag);
        pager.addEventListener('pointercancel', endMouseDrag);

        // 桌面端鼠标滚轮在表情面板上支持 Shift+滚轮 或横向触控板平滑滑动，无需额外拦截原生横向滚动
        container.__m3EmojiSync = () => {
          requestAnimationFrame(() => {
            const pageW = pager.clientWidth;
            if (pageW > 0) {
              pager.scrollLeft = activeIndex * pageW;
              applyVisualProgress(activeIndex);
            }
          });
        };

        container.appendChild(header);
        container.appendChild(tabs);
        container.appendChild(pager);
        container.appendChild(dotsWrap);
        parseNode(pager);
        applyVisualProgress(0);
      }

      return { parse: parseNode, observe, mountPicker };
    })();
    window.SanctuaryEmoji.parse(document.body);
    window.SanctuaryEmoji.observe();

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
          modal.setAttribute('data-sc-dialog', 'confirm');
          modal.setAttribute('role', 'dialog');
          modal.setAttribute('aria-modal', 'true');
          modal.style.cssText = 'position:fixed;inset:0;z-index:9999;display:none;align-items:center;justify-content:center;background:rgba(0,0,0,0.48);backdrop-filter:blur(4px);padding:20px;';
          modal.innerHTML = `
            <div class="m3-card" data-sc-dialog-panel style="width:100%;max-width:340px;padding:22px 24px;border-radius:24px;box-shadow:0 16px 40px rgba(0,0,0,0.28);">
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

    window.showSanctuaryToast = function(message, opts) {
      const { type = 'info', duration = 2600 } = opts || {};
      let host = document.getElementById('sanctuaryToastHost');
      if (!host) {
        host = document.createElement('div');
        host.id = 'sanctuaryToastHost';
        host.className = 'sc-toast-host';
        host.setAttribute('data-sc-toast-host', '');
        host.setAttribute('aria-live', 'polite');
        host.setAttribute('aria-atomic', 'true');
        document.body.appendChild(host);
      }
      const toast = document.createElement('div');
      toast.className = 'sc-toast';
      toast.setAttribute('data-sc-toast', '');
      toast.setAttribute('data-sc-toast-type', String(type));
      toast.setAttribute('role', 'status');
      toast.textContent = String(message || '');
      host.appendChild(toast);
      requestAnimationFrame(() => toast.classList.add('is-visible'));
      const hideAfter = Math.max(600, Number(duration) || 2600);
      setTimeout(() => {
        toast.classList.remove('is-visible');
        toast.classList.add('is-leaving');
        setTimeout(() => toast.remove(), 280);
      }, hideAfter);
      return toast;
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
      if (
        !document.documentElement.classList.contains('sanctuary-splash-active')
        || (window.__isSanctuaryMotionReduced && window.__isSanctuaryMotionReduced())
      ) {
        document.documentElement.classList.remove('sanctuary-splash-active');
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

// =========================================================================
// 全站播放器移动端全屏重力横屏自适应
// =========================================================================
(() => {
  if (window.__sanctuaryFsOrientBound) return;
  window.__sanctuaryFsOrientBound = true;

  const isMobileDevice = () => {
    try {
      if (window.matchMedia && window.matchMedia('(pointer: coarse)').matches) return true;
    } catch (_) {}
    return /Android|iPhone|iPad|iPod|Mobile|HarmonyOS/i.test(navigator.userAgent || '');
  };

  let lastLockedSide = '';
  let gravityHandler = null;

  const lockOrientationSafe = (mode) => {
    try {
      if (screen.orientation && typeof screen.orientation.lock === 'function') {
        const p = screen.orientation.lock(mode);
        if (p && typeof p.catch === 'function') p.catch(() => {});
      }
    } catch (_) {}
  };

  const unlockOrientationSafe = () => {
    try {
      if (screen.orientation && typeof screen.orientation.unlock === 'function') {
        screen.orientation.unlock();
      }
    } catch (_) {}
    lastLockedSide = '';
  };

  const detachGravity = () => {
    if (gravityHandler) {
      window.removeEventListener('deviceorientation', gravityHandler);
      gravityHandler = null;
    }
  };

  const attachGravity = () => {
    if (gravityHandler || !isMobileDevice()) return;
    gravityHandler = (ev) => {
      if (!document.fullscreenElement && !document.webkitFullscreenElement) return;
      const gamma = typeof ev.gamma === 'number' ? ev.gamma : null;
      const beta = typeof ev.beta === 'number' ? ev.beta : null;
      if (gamma === null || (beta !== null && Math.abs(beta) > 65)) return;
      if (gamma > 38 && lastLockedSide !== 'landscape-secondary') {
        lastLockedSide = 'landscape-secondary';
        lockOrientationSafe('landscape-secondary');
      } else if (gamma < -38 && lastLockedSide !== 'landscape-primary') {
        lastLockedSide = 'landscape-primary';
        lockOrientationSafe('landscape-primary');
      }
    };
    window.addEventListener('deviceorientation', gravityHandler, { passive: true });
  };

  const getFullscreenEl = () => document.fullscreenElement || document.webkitFullscreenElement || null;

  const hasVideoInFullscreen = (el) => {
    if (!el) return false;
    return el.tagName === 'VIDEO' || !!el.querySelector('video');
  };

  const onFullscreenChange = () => {
    if (!isMobileDevice()) return;
    const fsEl = getFullscreenEl();
    if (fsEl && hasVideoInFullscreen(fsEl)) {
      const curType = screen.orientation && screen.orientation.type ? String(screen.orientation.type) : '';
      if (curType.startsWith('landscape')) {
        lastLockedSide = curType;
        lockOrientationSafe(curType);
      } else {
        lastLockedSide = 'landscape';
        lockOrientationSafe('landscape');
      }
      attachGravity();
    } else {
      detachGravity();
      unlockOrientationSafe();
    }
  };

  document.addEventListener('fullscreenchange', onFullscreenChange);
  document.addEventListener('webkitfullscreenchange', onFullscreenChange);

  const findActivePlayingVideo = () => {
    const videos = Array.from(document.querySelectorAll('video'));
    for (const v of videos) {
      if (v.paused || v.ended || v.readyState < 2) continue;
      const rect = v.getBoundingClientRect();
      if (rect.width < 80 || rect.height < 60) continue;
      if (rect.bottom > 0 && rect.top < window.innerHeight) return v;
    }
    return null;
  };

  const onDeviceRotate = () => {
    if (!isMobileDevice()) return;
    const isLandscape = window.innerWidth > window.innerHeight
      || (screen.orientation && String(screen.orientation.type || '').startsWith('landscape'));
    const fsEl = getFullscreenEl();
    if (isLandscape && !fsEl) {
      const v = findActivePlayingVideo();
      if (!v) return;
      const target = v.id === 'liveVideo' ? (document.getElementById('liveStage') || v) : v;
      try {
        if (typeof target.requestFullscreen === 'function') {
          const p = target.requestFullscreen();
          if (p && typeof p.catch === 'function') p.catch(() => {});
        } else if (typeof v.webkitEnterFullscreen === 'function') {
          v.webkitEnterFullscreen();
        }
      } catch (_) {}
    } else if (isLandscape && fsEl && hasVideoInFullscreen(fsEl)) {
      const curType = screen.orientation && screen.orientation.type ? String(screen.orientation.type) : '';
      if (curType === 'landscape-primary' || curType === 'landscape-secondary') {
        lastLockedSide = curType;
        lockOrientationSafe(curType);
      }
    }
  };

  window.addEventListener('orientationchange', onDeviceRotate);
  if (screen.orientation && typeof screen.orientation.addEventListener === 'function') {
    screen.orientation.addEventListener('change', onDeviceRotate);
  }
})();

// =========================================================================
// 动态（说说 / 日志）外链富媒体卡片自动识别与懒加载渲染
// =========================================================================
window.SanctuaryLinkPreview = (() => {
  const URL_RE = /https?:\/\/[^\s<>"'\u3000\u3002\uff0c\uff01\uff1f\uff1b\uff1a\u3001\u201c\u201d\u2018\u2019\uff08\uff09\u3010\u3011]+/gi;
  const MEDIA_EXT_RE = /\.(?:png|jpe?g|gif|webp|avif|svg|bmp|ico|mp4|webm|mov|m4v|mkv|mp3|wav|flac|ogg|m4a|pdf|zip|rar|7z|tar|gz)(?:\?|$)/i;
  const CLIENT_CACHE = new Map();
  const INFLIGHT = new Map();
  let io = null;
  let mo = null;

  const BILI_TV_SVG = '<svg width="54" height="46" viewBox="0 0 54 46" fill="none"><path d="M17 4L23 10M37 4L31 10" stroke="rgba(255,255,255,0.86)" stroke-width="3.2" stroke-linecap="round"/><rect x="4" y="10" width="46" height="32" rx="10" fill="rgba(255,255,255,0.82)"/><polygon points="23,19 35,26 23,33" fill="rgba(20,22,26,0.86)"/></svg>';
  const YT_PLAY_SVG = '<svg width="56" height="40" viewBox="0 0 56 40" fill="none"><rect width="56" height="40" rx="11" fill="rgba(255,0,0,0.88)"/><polygon points="22,12 38,20 22,28" fill="#fff"/></svg>';
  const GEN_PLAY_SVG = '<svg width="50" height="50" viewBox="0 0 50 50" fill="none"><circle cx="25" cy="25" r="24" fill="rgba(15,17,22,0.62)" stroke="rgba(255,255,255,0.8)" stroke-width="1.8"/><polygon points="20,16 35,25 20,34" fill="#fff"/></svg>';
  const X_LOGO_SVG = '<svg class="lp-x-logo" width="17" height="17" viewBox="0 0 24 24" fill="currentColor"><path d="M18.244 2.25h3.308l-7.227 8.26 8.502 11.24H16.17l-5.214-6.817L4.99 21.75H1.68l7.73-8.835L1.254 2.25H8.08l4.713 6.231zm-1.161 17.52h1.833L7.084 4.126H5.117z"/></svg>';
  const GH_LOGO_SVG = '<svg width="18" height="18" viewBox="0 0 24 24" fill="currentColor" style="flex-shrink:0;opacity:0.85;"><path d="M12 .5C5.65.5.5 5.65.5 12c0 5.08 3.29 9.39 7.86 10.91.58.11.79-.25.79-.56 0-.28-.01-1.02-.02-2-3.2.7-3.88-1.54-3.88-1.54-.52-1.33-1.28-1.69-1.28-1.69-1.05-.72.08-.7.08-.7 1.16.08 1.77 1.19 1.77 1.19 1.03 1.76 2.7 1.25 3.36.96.1-.75.4-1.25.73-1.54-2.55-.29-5.24-1.28-5.24-5.68 0-1.25.45-2.28 1.19-3.08-.12-.29-.52-1.46.11-3.04 0 0 .97-.31 3.17 1.18a11.02 11.02 0 0 1 5.77 0c2.2-1.49 3.17-1.18 3.17-1.18.63 1.58.23 2.75.11 3.04.74.8 1.19 1.83 1.19 3.08 0 4.41-2.69 5.38-5.26 5.67.41.36.78 1.06.78 2.14 0 1.55-.01 2.8-.01 3.18 0 .31.21.68.8.56A11.51 11.51 0 0 0 23.5 12C23.5 5.65 18.35.5 12 .5z"/></svg>';
  const LINK_MINI_SVG = '<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round"><path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71"/><path d="M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71"/></svg>';
  const GLOBE_MINI_SVG = '<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><line x1="2" y1="12" x2="22" y2="12"/><path d="M12 2a15.3 15.3 0 0 1 4 10 15.3 15.3 0 0 1-4 10 15.3 15.3 0 0 1-4-10 15.3 15.3 0 0 1 4-10z"/></svg>';
  const MUSIC_NOTE_SVG = '<svg width="28" height="28" viewBox="0 0 24 24" fill="none" stroke="#fff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 18V5l12-2v13"/><circle cx="6" cy="18" r="3"/><circle cx="18" cy="16" r="3"/></svg>';

  function cleanExtractedUrl(raw) {
    return String(raw || '').replace(/[.,;:!?\])}>]+$/, '').trim();
  }

  function isPreviewableExternalUrl(raw) {
    try {
      const u = new URL(raw);
      if (u.protocol !== 'http:' && u.protocol !== 'https:') return false;
      if (u.origin === location.origin) return false;
      if (MEDIA_EXT_RE.test(u.pathname)) return false;
      return true;
    } catch (_) {
      return false;
    }
  }

  function linkifyContainerText(el) {
    const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT, {
      acceptNode(node) {
        const p = node.parentElement;
        if (!p || p.closest('a, code, pre, script, style, .lp-cards-stack')) {
          return NodeFilter.FILTER_REJECT;
        }
        return node.nodeValue && /https?:\/\//i.test(node.nodeValue)
          ? NodeFilter.FILTER_ACCEPT
          : NodeFilter.FILTER_SKIP;
      }
    });
    const nodes = [];
    let n;
    while ((n = walker.nextNode())) nodes.push(n);
    nodes.forEach((textNode) => {
      const txt = textNode.nodeValue || '';
      URL_RE.lastIndex = 0;
      let lastIdx = 0;
      let match;
      const frag = document.createDocumentFragment();
      let changed = false;
      while ((match = URL_RE.exec(txt)) !== null) {
        const raw = cleanExtractedUrl(match[0]);
        if (!isPreviewableExternalUrl(raw)) continue;
        if (match.index > lastIdx) {
          frag.appendChild(document.createTextNode(txt.slice(lastIdx, match.index)));
        }
        const a = document.createElement('a');
        a.href = raw;
        a.target = '_blank';
        a.rel = 'noopener noreferrer';
        a.className = 'lp-inline-url';
        a.textContent = raw;
        frag.appendChild(a);
        lastIdx = match.index + raw.length;
        changed = true;
      }
      if (changed) {
        if (lastIdx < txt.length) {
          frag.appendChild(document.createTextNode(txt.slice(lastIdx)));
        }
        textNode.parentNode && textNode.parentNode.replaceChild(frag, textNode);
      }
    });
  }

  function collectPreviewUrls(el, maxCount) {
    const seen = new Set();
    const urls = [];
    el.querySelectorAll('a[href]').forEach((a) => {
      if (urls.length >= maxCount) return;
      if (a.closest('.lp-cards-stack, pre, code')) return;
      if (a.querySelector('img')) return;
      const href = cleanExtractedUrl(a.getAttribute('href') || '');
      if (!isPreviewableExternalUrl(href) || seen.has(href)) return;
      seen.add(href);
      urls.push(href);
    });
    return urls;
  }

  function fetchPreview(url) {
    if (CLIENT_CACHE.has(url)) return Promise.resolve(CLIENT_CACHE.get(url));
    if (INFLIGHT.has(url)) return INFLIGHT.get(url);
    const p = fetch('/api/link_preview?url=' + encodeURIComponent(url))
      .then((r) => (r.ok ? r.json() : null))
      .then((res) => {
        const data = res && res.ok && res.data ? res.data : null;
        CLIENT_CACHE.set(url, data);
        return data;
      })
      .catch(() => {
        CLIENT_CACHE.set(url, null);
        return null;
      })
      .finally(() => {
        INFLIGHT.delete(url);
      });
    INFLIGHT.set(url, p);
    return p;
  }

  function renderHeroVideoCard(d) {
    const p = d.platform || '';
    const badgeCls = p === 'youtube' ? ' is-youtube' : p === 'twitch' ? ' is-twitch' : p === 'acfun' ? ' is-acfun' : '';
    const playSvg = p === 'bilibili_video' ? BILI_TV_SVG : p === 'youtube' ? YT_PLAY_SVG : GEN_PLAY_SVG;
    const avatarHtml = d.author_avatar
      ? `<img class="lp-hero-avatar" src="${escHtml(d.author_avatar)}" alt="" loading="lazy">`
      : (d.author_name ? `<span class="lp-hero-avatar">${escHtml(d.author_name.slice(0, 1).toUpperCase())}</span>` : '');
    const badgeHtml = d.author_badge ? `<span class="lp-hero-badge${badgeCls}">${escHtml(d.author_badge)}</span>` : '';
    const followersHtml = d.followers_text ? `<div class="lp-hero-followers">${escHtml(d.followers_text)}</div>` : '';
    const bgHtml = d.cover_image
      ? `<img class="lp-hero-bg" src="${escHtml(d.cover_image)}" alt="" loading="lazy">`
      : '';
    return `
      <div class="lp-card-hero">
        ${bgHtml}
        <div class="lp-hero-scrim-top"></div>
        <div class="lp-hero-scrim-bottom"></div>
        <div class="lp-hero-top">
          ${avatarHtml}
          <div class="lp-hero-author-meta">
            <div class="lp-hero-author-row">
              ${d.author_name ? `<span class="lp-hero-author-name">${escHtml(d.author_name)}</span>` : ''}
              ${badgeHtml}
            </div>
            ${followersHtml}
          </div>
        </div>
        <div class="lp-hero-play">${playSvg}</div>
        ${d.title ? `<div class="lp-hero-bottom"><div class="lp-hero-title">${escHtml(d.title)}</div></div>` : ''}
      </div>
    `;
  }

  function renderCompactCard(d) {
    const p = d.platform || '';
    let thumbHtml = '';
    if (d.cover_image) {
      thumbHtml = `<img src="${escHtml(d.cover_image)}" alt="" loading="lazy">`;
    } else if (p === 'zhihu') {
      thumbHtml = '<div class="lp-compact-fallback is-zhihu">知乎</div>';
    } else if (p === 'bilibili_profile') {
      thumbHtml = '<div class="lp-compact-fallback is-bilibili">B站</div>';
    } else if (p === 'xiaohongshu') {
      thumbHtml = '<div class="lp-compact-fallback is-xiaohongshu">小红书</div>';
    } else if (p === 'music') {
      thumbHtml = `<div class="lp-compact-fallback is-music">${MUSIC_NOTE_SVG}</div>`;
    } else if (p === 'facebook') {
      thumbHtml = '<div class="lp-compact-fallback is-facebook">f</div>';
    } else {
      thumbHtml = `<div class="lp-compact-fallback is-bilibili">${escHtml((d.site_name || '链').slice(0, 1))}</div>`;
    }
    const descHtml = d.description ? `<div class="lp-compact-desc">${escHtml(d.description)}</div>` : '';
    const showSource = d.site_name && d.site_name !== d.description && p !== 'bilibili_profile';
    const sourceHtml = showSource
      ? `<div class="lp-compact-source">${LINK_MINI_SVG}<span>${escHtml(d.site_name)}</span></div>`
      : '';
    return `
      <div class="lp-card-compact">
        <div class="lp-compact-thumb">${thumbHtml}</div>
        <div class="lp-compact-body">
          <div class="lp-compact-title">${escHtml(d.title || d.domain || d.final_url)}</div>
          ${descHtml}
          ${sourceHtml}
        </div>
      </div>
    `;
  }

  function renderXCard(d) {
    const avatarHtml = d.author_avatar
      ? `<img class="lp-x-avatar" src="${escHtml(d.author_avatar)}" alt="" loading="lazy">`
      : `<span class="lp-x-avatar">${escHtml((d.author_name || 'X').slice(0, 1).toUpperCase())}</span>`;
    const mediaHtml = d.cover_image
      ? `<img class="lp-x-media" src="${escHtml(d.cover_image)}" alt="" loading="lazy">`
      : '';
    return `
      <div class="lp-card-x">
        <div class="lp-x-head">
          <div class="lp-x-author">
            ${avatarHtml}
            <div class="lp-x-names">
              <div class="lp-x-name">${escHtml(d.author_name || 'X')}</div>
              ${d.author_handle ? `<div class="lp-x-handle">${escHtml(d.author_handle)}</div>` : ''}
            </div>
          </div>
          ${X_LOGO_SVG}
        </div>
        ${d.description ? `<div class="lp-x-body">${escHtml(d.description)}</div>` : ''}
        ${mediaHtml}
        <div class="lp-x-foot"><span>${escHtml(d.domain || 'X')}</span><span style="display:inline-flex;align-items:center;gap:3px;">查看原帖 <svg class="origin-ext-svg" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M7 17 17 7"/><path d="M8 7h9v9"/></svg></span></div>
      </div>
    `;
  }

  function renderGithubCard(d) {
    const meta = d.extra_meta || {};
    const avHtml = d.author_avatar
      ? `<img class="lp-gh-avatar" src="${escHtml(d.author_avatar)}" alt="" loading="lazy">`
      : '';
    const stats = [];
    if (meta.language) {
      stats.push(`<span class="lp-gh-stat"><span class="lp-gh-lang-dot"></span>${escHtml(meta.language)}</span>`);
    }
    if (meta.stars) {
      stats.push(`<span class="lp-gh-stat"><svg class="ui-inline-svg" width="13" height="13" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M12 2.5l2.9 5.88 6.49.94-4.7 4.58 1.11 6.46L12 17.3l-5.8 3.06 1.11-6.46-4.7-4.58 6.49-.94L12 2.5z"/></svg> ${escHtml(meta.stars)}</span>`);
    }
    if (meta.forks) {
      stats.push(`<span class="lp-gh-stat"><svg class="ui-inline-svg" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="18" r="3"/><circle cx="6" cy="6" r="3"/><circle cx="18" cy="6" r="3"/><path d="M18 9v2c0 .6-.4 1-1 1H7c-.6 0-1-.4-1-1V9"/><path d="M12 12v3"/></svg> ${escHtml(meta.forks)}</span>`);
    }
    if (!stats.length && d.followers_text) {
      stats.push(`<span class="lp-gh-stat">${escHtml(d.followers_text)}</span>`);
    }
    return `
      <div class="lp-card-github">
        <div class="lp-gh-head">
          <div class="lp-gh-title-wrap">
            ${avHtml}
            <div class="lp-gh-title">${escHtml(d.title || 'GitHub')}</div>
          </div>
          ${GH_LOGO_SVG}
        </div>
        ${d.description ? `<div class="lp-gh-desc">${escHtml(d.description)}</div>` : ''}
        ${stats.length ? `<div class="lp-gh-stats">${stats.join('')}</div>` : ''}
      </div>
    `;
  }

  function renderWebSnapshotCard(d) {
    const isSnap = d.extra_meta && d.extra_meta.snapshot === '1';
    const snapHtml = d.cover_image
      ? `<div class="lp-web-snap-wrap"><img src="${escHtml(d.cover_image)}" alt="" loading="lazy">${isSnap ? '<span class="lp-web-snap-badge">页面快照</span>' : ''}</div>`
      : '';
    return `
      <div class="lp-card-web">
        ${snapHtml}
        <div class="lp-web-info">
          <div class="lp-web-domain">${GLOBE_MINI_SVG}<span>${escHtml(d.domain || d.site_name || '')}</span></div>
          <div class="lp-web-title">${escHtml(d.title || d.domain || d.final_url)}</div>
          ${d.description ? `<div class="lp-web-desc">${escHtml(d.description)}</div>` : ''}
        </div>
      </div>
    `;
  }

  function renderCardHtml(d) {
    if (d.card_type === 'hero_video') return renderHeroVideoCard(d);
    if (d.card_type === 'x_post') return renderXCard(d);
    if (d.card_type === 'github') return renderGithubCard(d);
    if (d.card_type === 'web_snapshot') return renderWebSnapshotCard(d);
    return renderCompactCard(d);
  }

  function hydrateSlot(slot) {
    if (!slot || slot.dataset.lpHydrated === '1') return;
    slot.dataset.lpHydrated = '1';
    const url = slot.dataset.lpUrl || '';
    if (!url) { slot.remove(); return; }
    fetchPreview(url).then((data) => {
      if (!slot.isConnected) return;
      if (!data) {
        const stack = slot.parentElement;
        slot.remove();
        if (stack && stack.children.length === 0) stack.remove();
        return;
      }
      const a = document.createElement('a');
      a.className = 'lp-card-link';
      a.href = data.final_url || data.url || url;
      a.target = '_blank';
      a.rel = 'noopener noreferrer';
      a.dataset.noPjax = '1';
      a.innerHTML = renderCardHtml(data);
      slot.replaceWith(a);
    });
  }

  function ensureObserver() {
    if (io || typeof IntersectionObserver !== 'function') return io;
    io = new IntersectionObserver((entries) => {
      entries.forEach((entry) => {
        if (entry.isIntersecting) {
          io.unobserve(entry.target);
          hydrateSlot(entry.target);
        }
      });
    }, { rootMargin: '240px 0px' });
    return io;
  }

  function processBlock(el, maxCount) {
    if (!el || el.dataset.lpDone === '1') return;
    el.dataset.lpDone = '1';
    linkifyContainerText(el);
    const urls = collectPreviewUrls(el, maxCount);
    if (!urls.length) return;

    const stack = document.createElement('div');
    stack.className = 'lp-cards-stack';
    const obs = ensureObserver();
    urls.forEach((url) => {
      const slot = document.createElement('div');
      slot.className = 'lp-card-skeleton';
      slot.dataset.lpUrl = url;
      stack.appendChild(slot);
      if (obs) obs.observe(slot);
      else hydrateSlot(slot);
    });

    if ((el.classList.contains('qz-body-text') || el.classList.contains('home-moment-body')) && el.parentNode) {
      el.insertAdjacentElement('afterend', stack);
    } else {
      el.appendChild(stack);
    }
  }

  function enhance(root) {
    const scope = root || document;
    if (!scope || !scope.querySelectorAll) return;
    scope.querySelectorAll('.qz-body-text, .home-moment-body, .x-quote-text').forEach((el) => processBlock(el, 4));
    scope.querySelectorAll('.md-rich-body').forEach((el) => processBlock(el, 6));
  }

  function observe() {
    if (mo || !document.body || typeof MutationObserver !== 'function') return;
    mo = new MutationObserver((mutations) => {
      for (const m of mutations) {
        m.addedNodes.forEach((node) => {
          if (node.nodeType !== 1) return;
          if (node.matches && node.matches('.qz-body-text, .home-moment-body, .x-quote-text')) processBlock(node, 4);
          else if (node.matches && node.matches('.md-rich-body')) processBlock(node, 6);
          else if (node.querySelectorAll) enhance(node);
        });
      }
    });
    mo.observe(document.body, { childList: true, subtree: true });
  }

  return { enhance, observe };
})();

if (document.readyState === 'loading') {
  document.addEventListener('DOMContentLoaded', () => {
    window.SanctuaryLinkPreview.enhance(document.getElementById('pjaxMain') || document.body);
    window.SanctuaryLinkPreview.observe();
  }, { once: true });
} else {
  window.SanctuaryLinkPreview.enhance(document.getElementById('pjaxMain') || document.body);
  window.SanctuaryLinkPreview.observe();
}
