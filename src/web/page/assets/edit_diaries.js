(() => {
  const ta = document.getElementById('diaryTextarea');
  const backdropEl = document.getElementById('editorBackdrop');
  const gutterEl = document.getElementById('lineGutter');
  const previewEl = document.getElementById('diaryLivePreview');
  const tocEl = document.getElementById('diaryTocList');
  const outlineCountEl = document.getElementById('outlineCount');
  const wordCountEl = document.getElementById('wordCountLabel');
  const cursorPosEl = document.getElementById('cursorPosLabel');
  const draftStatusEl = document.getElementById('draftStatusLabel');
  const discardDraftBtn = document.getElementById('discardDraftBtn');
  const diagSummaryBtn = document.getElementById('diagSummaryBtn');
  const splitBody = document.getElementById('editorSplitBody');
  const resizerEl = document.getElementById('splitResizer');

  const qfPop = document.getElementById('ideaQuickFixPop');
  const qfMsg = document.getElementById('ideaQfMsg');
  const qfActionLabel = document.getElementById('ideaQfActionLabel');
  const qfApplyBtn = document.getElementById('ideaQfApplyBtn');
  const qfFixAllBtn = document.getElementById('ideaQfFixAllBtn');
  const qfPreview = document.getElementById('ideaQfPreview');

  const localImageMap = {};
  let currentDiags = [];
  let activeDiag = null;
  let hidePopTimer = null;

  // 0. 本地草稿自动保存与防意外退出丢失
  const DRAFT_KEY = 'sanctuary_diary_draft_v1:' + '__DIARY_API_URL__';
  const initialServerContent = ta.value;
  let isPublished = false;
  let draftSaveTimer = null;

  function fmtDraftClock(ts) {
    const d = new Date(ts || Date.now());
    const pad = (n) => String(n).padStart(2, '0');
    return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`;
  }

  function setDraftStatus(text, stateClass, showDiscard) {
    if (draftStatusEl) {
      draftStatusEl.textContent = text;
      draftStatusEl.classList.remove('is-saved', 'is-restored');
      if (stateClass) draftStatusEl.classList.add(stateClass);
    }
    if (discardDraftBtn) {
      discardDraftBtn.style.display = showDiscard ? 'inline-flex' : 'none';
    }
  }

  function hasUnsavedChanges() {
    return ta.value !== initialServerContent;
  }

  function clearLocalDraft() {
    if (draftSaveTimer) {
      clearTimeout(draftSaveTimer);
      draftSaveTimer = null;
    }
    try {
      localStorage.removeItem(DRAFT_KEY);
    } catch (_) {}
  }

  function saveLocalDraftNow() {
    if (isPublished) return;
    if (draftSaveTimer) {
      clearTimeout(draftSaveTimer);
      draftSaveTimer = null;
    }
    if (!hasUnsavedChanges()) {
      clearLocalDraft();
      setDraftStatus('未修改', '', false);
      return;
    }
    const now = Date.now();
    try {
      localStorage.setItem(DRAFT_KEY, JSON.stringify({ content: ta.value, updatedAt: now }));
      setDraftStatus(`已自动保存 ${fmtDraftClock(now)}`, 'is-saved', true);
    } catch (_) {
      setDraftStatus('本地草稿空间不足', '', true);
    }
  }

  function scheduleDraftSave() {
    if (isPublished) return;
    if (!hasUnsavedChanges()) {
      clearLocalDraft();
      setDraftStatus('未修改', '', false);
      return;
    }
    setDraftStatus('正在保存草稿…', '', true);
    if (draftSaveTimer) clearTimeout(draftSaveTimer);
    draftSaveTimer = setTimeout(saveLocalDraftNow, 600);
  }

  function tryRestoreLocalDraft() {
    try {
      const raw = localStorage.getItem(DRAFT_KEY);
      if (!raw) {
        setDraftStatus('自动保存已开启', '', false);
        return;
      }
      const parsed = JSON.parse(raw);
      if (parsed && typeof parsed.content === 'string' && parsed.content !== initialServerContent && parsed.content.trim().length > 0) {
        ta.value = parsed.content;
        setDraftStatus(`已恢复草稿 (${fmtDraftClock(parsed.updatedAt)})`, 'is-restored', true);
        return;
      }
      localStorage.removeItem(DRAFT_KEY);
    } catch (_) {}
    setDraftStatus('自动保存已开启', '', false);
  }

  if (discardDraftBtn) {
    discardDraftBtn.addEventListener('click', () => {
      clearLocalDraft();
      ta.value = initialServerContent;
      setDraftStatus('已还原原稿', '', false);
      syncAll(true);
    });
  }

  // 1. 中间拖拽调节左右比例
  let isDraggingSplit = false;
  resizerEl.addEventListener('pointerdown', (e) => {
    isDraggingSplit = true;
    resizerEl.classList.add('dragging');
    resizerEl.setPointerCapture(e.pointerId);
  });
  resizerEl.addEventListener('pointermove', (e) => {
    if (!isDraggingSplit) return;
    const rect = splitBody.getBoundingClientRect();
    const pct = Math.min(80, Math.max(20, ((e.clientX - rect.left) / rect.width) * 100));
    splitBody.style.setProperty('--split-ratio', pct.toFixed(1) + '%');
  });
  const stopDragSplit = () => {
    if (!isDraggingSplit) return;
    isDraggingSplit = false;
    resizerEl.classList.remove('dragging');
  };
  resizerEl.addEventListener('pointerup', stopDragSplit);
  resizerEl.addEventListener('pointercancel', stopDragSplit);

  // 2. 视图模式切换
  document.querySelectorAll('.vm-btn').forEach((btn) => {
    btn.addEventListener('click', () => {
      document.querySelectorAll('.vm-btn').forEach((b) => b.classList.remove('active'));
      btn.classList.add('active');
      splitBody.className = 'editor-split-body' + (btn.dataset.mode === 'split' ? '' : ' mode-' + btn.dataset.mode);
    });
  });

  // 3. 工具栏快捷插入
  document.querySelectorAll('.tb-btn[data-wrap], .tb-btn[data-prefix], .tb-btn[data-tpl]').forEach((btn) => {
    btn.addEventListener('click', () => {
      const start = ta.selectionStart ?? ta.value.length;
      const end = ta.selectionEnd ?? ta.value.length;
      const selected = ta.value.slice(start, end);
      let insertText = '';
      let cursorOffset = 0;

      if (btn.dataset.wrap) {
        const w = btn.dataset.wrap;
        insertText = w + (selected || '文本') + w;
        cursorOffset = selected ? insertText.length : w.length;
      } else if (btn.dataset.prefix) {
        const p = btn.dataset.prefix;
        insertText = p + selected;
        cursorOffset = insertText.length;
      } else if (btn.dataset.tpl) {
        insertText = btn.dataset.tpl;
        cursorOffset = insertText.length;
      }

      ta.value = ta.value.slice(0, start) + insertText + ta.value.slice(end);
      ta.focus();
      ta.setSelectionRange(start + cursorOffset, start + cursorOffset);
      syncAll(true);
    });
  });

  // 4. 源码滚动同步行号槽 + 高亮镜像层 + 右侧预览区
  let scrollSyncLock = false;
  ta.addEventListener('scroll', () => {
    gutterEl.scrollTop = ta.scrollTop;
    backdropEl.scrollTop = ta.scrollTop;
    backdropEl.scrollLeft = ta.scrollLeft;
    hideQuickFixPop();

    if (scrollSyncLock) return;
    const maxTa = ta.scrollHeight - ta.clientHeight;
    const maxPv = previewEl.scrollHeight - previewEl.clientHeight;
    if (maxTa > 0 && maxPv > 0) {
      scrollSyncLock = true;
      previewEl.scrollTop = (ta.scrollTop / maxTa) * maxPv;
      requestAnimationFrame(() => { scrollSyncLock = false; });
    }
  });

  previewEl.addEventListener('scroll', () => {
    if (scrollSyncLock) return;
    const maxTa = ta.scrollHeight - ta.clientHeight;
    const maxPv = previewEl.scrollHeight - previewEl.clientHeight;
    if (maxTa > 0 && maxPv > 0) {
      scrollSyncLock = true;
      ta.scrollTop = (previewEl.scrollTop / maxPv) * maxTa;
      gutterEl.scrollTop = ta.scrollTop;
      backdropEl.scrollTop = ta.scrollTop;
      requestAnimationFrame(() => { scrollSyncLock = false; });
    }
  });

  // 5. 计算光标 行:列
  function updateCursorPos() {
    const pos = ta.selectionStart ?? 0;
    const before = ta.value.slice(0, pos);
    const parts = before.split('\n');
    const line = parts.length;
    const col = parts[parts.length - 1].length + 1;
    if (cursorPosEl) {
      cursorPosEl.textContent = `${line}:${col}`;
    }
    return line - 1;
  }

  // 6. 调用专用 markdownlint 检查库进行标准 Markdown 语法与格式检查
  function collectMarkdownDiagnostics(rawVal, lines, bodyStartLine) {
    const lintFn = window.markdownlint?.sync || window.markdownlint?.default?.sync;
    if (!lintFn) return [];
    if (!window.markdownlint) return [];

    const lineOffsets = [];
    let acc = 0;
    for (const l of lines) {
      lineOffsets.push(acc);
      acc += l.length + 1;
    }

    let results = [];
    try {
      const out = lintFn({
        strings: { doc: rawVal },
        config: {
          default: true,
          MD009: false,
          MD010: false,
          MD013: false,
          MD033: false,
          MD037: false,
          MD041: false
        }
      });
      results = out.doc || [];
    } catch (_) {
      return [];
    }

    const diags = [];
    for (const err of results) {
      const lineIdx = err.lineNumber - 1;
      if (lineIdx < bodyStartLine || lineIdx >= lines.length) continue;

      const lineText = lines[lineIdx];
      const lineStart = lineOffsets[lineIdx];
      const ruleCode = err.ruleNames ? err.ruleNames[0] : 'MD';
      const desc = err.ruleDescription || 'Markdown 语法规范建议';
      const detail = err.errorDetail ? `（${err.errorDetail}）` : '';

      if (err.fixInfo) {
        const fixLineIdx = (err.fixInfo.lineNumber || err.lineNumber) - 1;
        if (fixLineIdx < 0 || fixLineIdx >= lines.length) continue;
        const targetLine = lines[fixLineIdx];
        const targetLineStart = lineOffsets[fixLineIdx];

        const col0 = Math.max(0, (err.fixInfo.editColumn || 1) - 1);
        const delCount = err.fixInfo.deleteCount || 0;
        const insText = err.fixInfo.insertText || '';

        let start, end, replacement, previewText;
        if (delCount === -1) {
          start = targetLineStart;
          end = Math.min(rawVal.length, targetLineStart + targetLine.length + 1);
          replacement = '';
          previewText = '(移除冗余空行)';
        } else {
          start = targetLineStart + col0;
          end = delCount > 0
            ? Math.min(targetLineStart + targetLine.length, start + delCount)
            : Math.min(targetLineStart + targetLine.length, start + 1);
          const originalSlice = rawVal.slice(start, end);
          replacement = delCount > 0 ? insText : (insText + originalSlice);
          previewText = targetLine.slice(0, col0) + replacement + targetLine.slice(col0 + (end - start));
        }

        diags.push({
          start,
          end: Math.max(start + 1, end),
          message: `[${ruleCode}] ${desc}${detail}`,
          actionLabel: `应用 ${ruleCode} 自动修复`,
          replacement,
          previewText: previewText.trim() || '(应用修复)'
        });
      } else if (err.errorRange) {
        const [col1, len] = err.errorRange;
        const start = lineStart + Math.max(0, col1 - 1);
        const end = Math.min(lineStart + lineText.length, start + Math.max(1, len));
        diags.push({
          start,
          end,
          message: `[${ruleCode}] ${desc}${detail}`,
          actionLabel: `定位到 ${ruleCode} 问题处`,
          replacement: rawVal.slice(start, end),
          previewText: lineText
        });
      }
    }

    diags.sort((a, b) => a.start - b.start);
    return diags;
  }

  // 7. 源码单行词法着色
  function highlightMarkdownLine(line, lineIdx, bodyStartLine, inFence) {
    if (bodyStartLine > 0 && lineIdx < bodyStartLine) {
      if (line.trim() === '---') {
        return `<span class="md-syn-fm-delim">${escHtml(line)}</span>`;
      }
      const colon = line.indexOf(':');
      if (colon !== -1) {
        const k = line.slice(0, colon);
        const rest = line.slice(colon);
        return `<span class="md-syn-fm-key">${escHtml(k)}</span><span class="md-syn-str">${escHtml(rest)}</span>`;
      }
      return `<span class="md-syn-fm-key">${escHtml(line)}</span>`;
    }

    if (line.trim().startsWith('```')) {
      return `<span class="md-syn-fence">${escHtml(line)}</span>`;
    }
    if (inFence) {
      return escHtml(line);
    }

    if (/^#{1,6}\s+/.test(line)) {
      return `<span class="md-syn-h">${escHtml(line)}</span>`;
    }
    if (/^>\s*/.test(line)) {
      return `<span class="md-syn-quote">${escHtml(line)}</span>`;
    }

    let s = escHtml(line);
    s = s.replace(/^(\s*(?:[-*+]|\d+\.)\s+)/, '<span class="md-syn-list">$1</span>');
    s = s.replace(/(&lt;\/?[a-zA-Z0-9-]+(?:\s[^&]*?)?\/?&gt;)/g, '<span class="md-syn-html">$1</span>');
    s = s.replace(/(`[^`]+`)/g, '<span class="md-syn-code">$1</span>');
    s = s.replace(/(\*\*(?:\*(?!\*)|[^*])+?\*\*)/g, '<span class="md-syn-bold">$1</span>');
    s = s.replace(/(==(?:=(?!=)|[^=])+?==)/g, '<span class="md-syn-mark">$1</span>');
    s = s.replace(/(~~(?:~(?!~)|[^~])+?~~)/g, '<span class="md-syn-strike">$1</span>');
    s = s.replace(/(^|[^*])(\*[^*\s](?:[^*]*?[^*\s])?\*)(?!\*)/g, '$1<span class="md-syn-italic">$2</span>');
    s = s.replace(/(!?\[[^\]]*\])(\([^)]*\))/g, '<span class="md-syn-link-txt">$1</span><span class="md-syn-link-url">$2</span>');
    return s;
  }

  // 8. 渲染底层高亮镜像层（含多语言代码块与波浪线标记）
  function renderBackdrop(rawVal, lines, bodyStartLine, diags) {
    const outLines = [];
    let offset = 0;
    let inFence = false;
    let fenceLang = '';
    let fenceLines = [];
    let fenceStartOffset = 0;

    function flushFence() {
      const rawBlock = fenceLines.join('\n');
      const highlighted = highlightCodeBlock(rawBlock, fenceLang);
      const blockDiags = diags.filter((d) => d.start >= fenceStartOffset && d.end <= fenceStartOffset + rawBlock.length);
      if (!blockDiags.length) {
        outLines.push(highlighted);
      } else {
        outLines.push(renderLineWithDiags(rawBlock, fenceStartOffset, blockDiags, (seg) => escHtml(seg)));
      }
      fenceLines = [];
    }

    lines.forEach((line, idx) => {
      const lineStart = offset;
      offset += line.length + 1;
      const trimmed = line.trim();

      if (trimmed.startsWith('```')) {
        if (!inFence) {
          inFence = true;
          fenceLang = trimmed.slice(3).trim();
          fenceStartOffset = offset;
          const lineDiags = diags.filter((d) => d.start >= lineStart && d.end <= lineStart + line.length);
          outLines.push(
            lineDiags.length
              ? renderLineWithDiags(line, lineStart, lineDiags, (seg) => `<span class="md-syn-fence">${escHtml(seg)}</span>`)
              : highlightMarkdownLine(line, idx, bodyStartLine, false)
          );
        } else {
          flushFence();
          inFence = false;
          fenceLang = '';
          outLines.push(highlightMarkdownLine(line, idx, bodyStartLine, false));
        }
        return;
      }

      if (inFence) {
        fenceLines.push(line);
        return;
      }

      const lineDiags = diags.filter((d) => d.start >= lineStart && d.end <= lineStart + line.length);
      if (!lineDiags.length) {
        outLines.push(highlightMarkdownLine(line, idx, bodyStartLine, false));
      } else {
        outLines.push(
          renderLineWithDiags(line, lineStart, lineDiags, (seg) =>
            highlightMarkdownLine(seg, idx, bodyStartLine, false)
          )
        );
      }
    });

    if (inFence && fenceLines.length) {
      flushFence();
    }

    backdropEl.innerHTML = outLines.join('\n') + '\n';
    backdropEl.scrollTop = ta.scrollTop;
    backdropEl.scrollLeft = ta.scrollLeft;
  }

  function renderLineWithDiags(text, baseOffset, lineDiags, stylerFn) {
    let cursor = 0;
    let html = '';
    for (const d of lineDiags) {
      const relS = Math.max(0, d.start - baseOffset);
      const relE = Math.min(text.length, d.end - baseOffset);
      if (relS > cursor) {
        html += stylerFn(text.slice(cursor, relS));
      }
      const badChunk = text.slice(relS, relE);
      html += `<span class="md-diag-warn" data-diag-start="${d.start}">${escHtml(badChunk)}</span>`;
      cursor = relE;
    }
    if (cursor < text.length) {
      html += stylerFn(text.slice(cursor));
    }
    return html;
  }

  // 9. IDEA 风格悬浮卡片显示与一键替换
  function showQuickFixPop(diag, anchorRect) {
    clearTimeout(hidePopTimer);
    activeDiag = diag;
    qfMsg.textContent = diag.message;
    qfActionLabel.textContent = diag.actionLabel;
    qfPreview.textContent = diag.previewText;

    qfPop.style.display = 'block';
    const popW = qfPop.offsetWidth || 320;
    const popH = qfPop.offsetHeight || 96;
    let left = Math.min(window.innerWidth - popW - 12, Math.max(12, anchorRect.left));
    let top = anchorRect.bottom + 6;
    if (top + popH > window.innerHeight - 12) {
      top = Math.max(12, anchorRect.top - popH - 6);
    }
    qfPop.style.left = left + 'px';
    qfPop.style.top = top + 'px';
  }

  function hideQuickFixPop() {
    activeDiag = null;
    qfPop.style.display = 'none';
  }

  function applySingleDiag(diag) {
    if (!diag) return;
    const val = ta.value;
    ta.value = val.slice(0, diag.start) + diag.replacement + val.slice(diag.end);
    const nextPos = diag.start + diag.replacement.length;
    ta.focus();
    ta.setSelectionRange(nextPos, nextPos);
    hideQuickFixPop();
    syncAll(true);
  }

  function applyAllDiags() {
    if (!currentDiags.length) return;
    let val = ta.value;
    const sortedDesc = [...currentDiags].sort((a, b) => b.start - a.start);
    for (const d of sortedDesc) {
      val = val.slice(0, d.start) + d.replacement + val.slice(d.end);
    }
    ta.value = val;
    ta.focus();
    hideQuickFixPop();
    syncAll(true);
  }

  qfApplyBtn.addEventListener('click', () => applySingleDiag(activeDiag));
  qfFixAllBtn.addEventListener('click', applyAllDiags);
  qfPop.addEventListener('mouseenter', () => clearTimeout(hidePopTimer));
  qfPop.addEventListener('mouseleave', () => {
    hidePopTimer = setTimeout(hideQuickFixPop, 220);
  });

  ta.addEventListener('mousemove', (e) => {
    const hits = document.elementsFromPoint(e.clientX, e.clientY);
    const warnEl = hits.find((el) => el.classList && el.classList.contains('md-diag-warn'));
    if (warnEl) {
      const startPos = Number(warnEl.dataset.diagStart);
      const found = currentDiags.find((d) => d.start === startPos);
      if (found) {
        showQuickFixPop(found, warnEl.getBoundingClientRect());
        return;
      }
    }
    if (qfPop.style.display === 'block') {
      clearTimeout(hidePopTimer);
      hidePopTimer = setTimeout(hideQuickFixPop, 240);
    }
  });

  ta.addEventListener('mouseleave', () => {
    clearTimeout(hidePopTimer);
    hidePopTimer = setTimeout(hideQuickFixPop, 260);
  });

  ta.addEventListener('keydown', (e) => {
    if (e.key === 'Tab') {
      e.preventDefault();
      const start = ta.selectionStart ?? 0;
      const end = ta.selectionEnd ?? 0;
      const val = ta.value;
      const indent = '  ';
      if (start === end && !e.shiftKey) {
        ta.value = val.slice(0, start) + indent + val.slice(end);
        ta.setSelectionRange(start + indent.length, start + indent.length);
      } else {
        const lineStart = val.lastIndexOf('\n', start - 1) + 1;
        const selectedBlock = val.slice(lineStart, end);
        const blockLines = selectedBlock.split('\n');
        let nextBlock;
        if (e.shiftKey) {
          nextBlock = blockLines.map((ln) => ln.replace(/^(?:  |\t| )/, '')).join('\n');
        } else {
          nextBlock = blockLines.map((ln) => indent + ln).join('\n');
        }
        ta.value = val.slice(0, lineStart) + nextBlock + val.slice(end);
        ta.setSelectionRange(lineStart, lineStart + nextBlock.length);
      }
      syncAll(true);
      return;
    }
    if (e.altKey && e.key === 'Enter') {
      e.preventDefault();
      if (e.shiftKey) {
        const pos = ta.selectionStart ?? 0;
        const hit = currentDiags.find((d) => pos >= d.start && pos <= d.end) || activeDiag || currentDiags[0];
        if (hit) applySingleDiag(hit);
      } else {
        applyAllDiags();
      }
    }
  });

  if (diagSummaryBtn) {
    diagSummaryBtn.addEventListener('click', () => {
      if (!currentDiags.length) return;
      const pos = ta.selectionStart ?? 0;
      const next = currentDiags.find((d) => d.start > pos) || currentDiags[0];
      ta.focus();
      ta.setSelectionRange(next.start, next.end);
      const lineIdx = updateCursorPos();
      const ratio = lineIdx / Math.max(ta.value.split('\n').length, 1);
      ta.scrollTop = Math.max(0, ratio * ta.scrollHeight - 100);
      gutterEl.scrollTop = ta.scrollTop;
      backdropEl.scrollTop = ta.scrollTop;
      updateHighlightOnly(lineIdx);
    });
  }

  const commaSplitRe = new RegExp('[,，]');
  const quoteTrimRe = new RegExp('^["\']' + '|' + '["\']$', 'g');
  const bracketTrimRe = new RegExp('^\\[' + '|' + '\\]$', 'g');
  const tableSepRe = new RegExp('^\\|?[\\s:-]+\\|[\\s|:-]+\\|?$');

  function parseYamlRange(lines) {
    if (lines.length < 3 || lines[0].trim() !== '---') {
      return { meta: null, bodyStartLine: 0 };
    }
    let endIdx = -1;
    for (let i = 1; i < lines.length; i++) {
      if (lines[i].trim() === '---') {
        endIdx = i;
        break;
      }
    }
    if (endIdx === -1) return { meta: null, bodyStartLine: 0 };

    const meta = { title: '', description: '', tags: [] };
    for (let i = 1; i < endIdx; i++) {
      const line = lines[i];
      const idx = line.indexOf(':');
      if (idx === -1) continue;
      const k = line.slice(0, idx).trim();
      const v = line.slice(idx + 1).trim().replace(quoteTrimRe, '');
      if (k === 'title') meta.title = v;
      if (k === 'description' || k === 'summary') meta.description = v;
      if (k === 'tags') {
        meta.tags = v
          .replace(bracketTrimRe, '')
          .split(commaSplitRe)
          .map((s) => s.trim().replace(quoteTrimRe, ''))
          .filter(Boolean);
      }
    }
    return { meta, bodyStartLine: endIdx + 1 };
  }

  let lastRenderedSource = null;

  function updateHighlightOnly(activeLine) {
    const numNodes = gutterEl.children;
    for (let i = 0; i < numNodes.length; i++) {
      numNodes[i].classList.toggle('active-line', i === activeLine);
    }

    let activeBlock = null;
    previewEl.querySelectorAll('.preview-block').forEach((blk) => {
      const s = Number(blk.dataset.lineStart);
      const e = Number(blk.dataset.lineEnd);
      const hit = activeLine >= s && activeLine <= e;
      blk.classList.toggle('preview-active-block', hit);
      if (hit) activeBlock = blk;
    });

    if (activeBlock) {
      const pvRect = previewEl.getBoundingClientRect();
      const bkRect = activeBlock.getBoundingClientRect();
      if (bkRect.top < pvRect.top + 24 || bkRect.bottom > pvRect.bottom - 24) {
        activeBlock.scrollIntoView({ block: 'nearest', behavior: 'smooth' });
      }
    }
  }

  function syncAll(forceRerender) {
    const rawVal = ta.value;
    const activeLine = updateCursorPos();

    if (!forceRerender && rawVal === lastRenderedSource) {
      updateHighlightOnly(activeLine);
      return;
    }
    if (lastRenderedSource !== null && rawVal !== lastRenderedSource) {
      scheduleDraftSave();
    }
    lastRenderedSource = rawVal;

    const lines = rawVal.split('\n');
    const charCount = rawVal.replace(/\s/g, '').length;
    wordCountEl.textContent = charCount.toLocaleString() + ' 字';

    gutterEl.innerHTML = lines
      .map((_, idx) => `<div class="line-num${idx === activeLine ? ' active-line' : ''}">${idx + 1}</div>`)
      .join('');
    gutterEl.scrollTop = ta.scrollTop;

    const { meta, bodyStartLine } = parseYamlRange(lines);

    currentDiags = collectMarkdownDiagnostics(rawVal, lines, bodyStartLine);
    if (diagSummaryBtn) {
      if (currentDiags.length > 0) {
        diagSummaryBtn.style.display = 'inline-flex';
        diagSummaryBtn.style.alignItems = 'center';
        diagSummaryBtn.style.gap = '4px';
        diagSummaryBtn.innerHTML = `<svg class="ui-inline-svg" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3Z"/><path d="M12 9v4"/><path d="M12 17h.01"/></svg>${currentDiags.length} 处可优化`;
      } else {
        diagSummaryBtn.style.display = 'none';
      }
    }
    renderBackdrop(rawVal, lines, bodyStartLine, currentDiags);

    tocEl.innerHTML = '';
    let headingCount = 0;
    let charOffset = 0;
    let inFence = false;

    lines.forEach((line, idx) => {
      const lineStart = charOffset;
      charOffset += line.length + 1;
      if (idx < bodyStartLine) return;
      const t = line.trim();
      if (t.startsWith('```')) { inFence = !inFence; return; }
      if (inFence) return;

      const m = line.match(/^(#{1,6})\s+(.+)$/);
      if (m) {
        headingCount++;
        const level = m[1].length;
        const item = document.createElement('div');
        item.className = 'toc-item';
        item.style.paddingLeft = (6 + Math.min(level - 1, 4) * 10) + 'px';
        item.innerHTML = `<span class="toc-lvl-badge">H${level}</span><span class="toc-text">${escHtml(m[2])}</span>`;
        item.onclick = () => {
          ta.focus();
          ta.setSelectionRange(lineStart, lineStart + line.length);
          const ratio = idx / Math.max(lines.length, 1);
          ta.scrollTop = ratio * ta.scrollHeight - 80;
          gutterEl.scrollTop = ta.scrollTop;
          backdropEl.scrollTop = ta.scrollTop;
          updateCursorPos();
          updateHighlightOnly(idx);
        };
        tocEl.appendChild(item);
      }
    });

    outlineCountEl.textContent = headingCount + ' 节';
    if (headingCount === 0) {
      tocEl.innerHTML = '<span style="font-size:12px;color:var(--md-sys-color-outline);padding:8px;">输入 # 标题自动生成</span>';
    }

    if (!rawVal.trim()) {
      previewEl.innerHTML = '<span style="font-size:13px;color:var(--md-sys-color-outline);">右侧实时预览区（支持 YAML Front Matter、表格、徽章、代码块）</span>';
      return;
    }

    const parts = [];
    if (meta && (meta.title || meta.description || meta.tags.length)) {
      const tagsBadges = meta.tags.map((t) => `<span class="log-tag-pill">${escHtml(t)}</span>`).join(' ');
      parts.push(
        `<div class="preview-block fm-preview-banner" data-line-start="0" data-line-end="${Math.max(0, bodyStartLine - 1)}">
          ${meta.title ? `<div style="font-size:20px;font-weight:800;margin-bottom:4px;">${escHtml(meta.title)}</div>` : ''}
          ${meta.description ? `<div style="font-size:13px;color:var(--md-sys-color-on-surface-variant);margin-bottom:8px;">${escHtml(meta.description)}</div>` : ''}
          ${tagsBadges ? `<div style="display:flex;flex-wrap:wrap;gap:6px;">${tagsBadges}</div>` : ''}
        </div>`
      );
    }

    let i = bodyStartLine;
    while (i < lines.length) {
      const t = lines[i].trim();

      if (t.startsWith('```')) {
        let endIdx = i + 1;
        while (endIdx < lines.length && !lines[endIdx].trim().startsWith('```')) {
          endIdx++;
        }
        const blockEnd = Math.min(endIdx, lines.length - 1);
        const html = renderMarkdownFull(lines.slice(i, blockEnd + 1).join('\n'), localImageMap);
        parts.push(`<div class="preview-block" data-line-start="${i}" data-line-end="${blockEnd}">${html}</div>`);
        i = blockEnd + 1;
        continue;
      }

      if (t.startsWith('|') && i + 1 < lines.length && tableSepRe.test(lines[i + 1].trim())) {
        let tblEnd = i + 2;
        while (tblEnd < lines.length && lines[tblEnd].trim().startsWith('|')) {
          tblEnd++;
        }
        const blockEnd = tblEnd - 1;
        const html = renderMarkdownFull(lines.slice(i, tblEnd).join('\n'), localImageMap);
        parts.push(`<div class="preview-block" data-line-start="${i}" data-line-end="${blockEnd}">${html}</div>`);
        i = tblEnd;
        continue;
      }

      const htmlOpenMatch = t.match(/^<(div|section|article|aside|header|footer|nav|main|details|summary|table|figure|figcaption|center|style|svg|blockquote|pre|ul|ol|dl|form|iframe|video|audio)\b/i);
      if (htmlOpenMatch) {
        const tagName = htmlOpenMatch[1].toLowerCase();
        const openRe = new RegExp(`<${tagName}\\\\b(?![^>]*\\\\/>)`, 'gi');
        const closeRe = new RegExp(`<\\\\/${tagName}\\\\s*>`, 'gi');
        const countBal = (ln) => ((ln.match(openRe) || []).length - (ln.match(closeRe) || []).length);
        let depth = countBal(lines[i]);
        let closeIdx = i;
        while (depth > 0 && closeIdx + 1 < lines.length) {
          closeIdx++;
          depth += countBal(lines[closeIdx]);
        }
        const html = renderMarkdownFull(lines.slice(i, closeIdx + 1).join('\n'), localImageMap);
        parts.push(`<div class="preview-block" data-line-start="${i}" data-line-end="${closeIdx}">${html}</div>`);
        i = closeIdx + 1;
        continue;
      }

      const html = renderMarkdownFull(lines[i], localImageMap);
      parts.push(`<div class="preview-block" data-line-start="${i}" data-line-end="${i}">${html}</div>`);
      i++;
    }

    previewEl.innerHTML = parts.join('');
    updateHighlightOnly(activeLine);
  }

  ['input', 'click', 'keyup', 'select'].forEach((evt) => {
    ta.addEventListener(evt, () => syncAll(evt === 'input'));
  });

  const diaryStore = createCircleImageStore('diaryAddBtn', 'diaryFiles', 'diaryPreview', (info) => {
    const cleanAlt = info.name.replace(/\.[^.]+$/, '');
    let tag = '';
    if (info.isVideo) {
      tag = `<video src="${info.base64}" controls style="max-width:100%;border-radius:12px;"></video>`;
    } else {
      const fname = `${info.index}.jpg`;
      localImageMap[fname] = info.base64;
      tag = `<img src="${fname}" alt="${cleanAlt}" />`;
    }

    const start = ta.selectionStart ?? ta.value.length;
    const end = ta.selectionEnd ?? ta.value.length;
    ta.value = ta.value.slice(0, start) + tag + ta.value.slice(end);
    ta.focus();
    ta.setSelectionRange(start + tag.length, start + tag.length);
    syncAll(true);
  });

  diaryStore.loadExisting(__DIARY_INIT_IMGS__);
  tryRestoreLocalDraft();
  syncAll(true);

  const onBeforeUnload = (e) => {
    if (isPublished || !hasUnsavedChanges()) return;
    saveLocalDraftNow();
    e.preventDefault();
    e.returnValue = '';
  };
  const onPageHide = () => {
    if (!isPublished && hasUnsavedChanges()) saveLocalDraftNow();
  };
  const onVisibilityChange = () => {
    if (document.visibilityState === 'hidden' && !isPublished && hasUnsavedChanges()) {
      saveLocalDraftNow();
    }
  };

  window.addEventListener('beforeunload', onBeforeUnload);
  window.addEventListener('pagehide', onPageHide);
  document.addEventListener('visibilitychange', onVisibilityChange);
  window.__pjaxBeforeNavigate = () => {
    if (!isPublished && hasUnsavedChanges()) saveLocalDraftNow();
  };
  window.__pjaxCleanup = () => {
    window.removeEventListener('beforeunload', onBeforeUnload);
    window.removeEventListener('pagehide', onPageHide);
    document.removeEventListener('visibilitychange', onVisibilityChange);
    if (draftSaveTimer) {
      clearTimeout(draftSaveTimer);
      draftSaveTimer = null;
    }
  };

  const btn = document.getElementById('publishDiaryBtn');
  btn.onclick = async () => {
    const markdown = ta.value;
    if (!markdown.trim()) return alert('请输入日志内容');

    const lines = markdown.split('\n');
    const { meta, bodyStartLine } = parseYamlRange(lines);
    const fallbackLine = lines.slice(bodyStartLine).map((l) => l.trim()).find((l) => l.length > 0 && !l.startsWith('<')) || '无题日志';
    const title = (meta && meta.title) ? meta.title : (fallbackLine.replace(/^#+\s*/, '').slice(0, 60) || '无题日志');

    btn.disabled = true;
    try {
      const images = diaryStore.getBase64List();
      const res = await fetch('__DIARY_API_URL__', {
        method: '__DIARY_API_METHOD__',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ title, markdown, images })
      });
      if (res.ok) {
        isPublished = true;
        clearLocalDraft();
        window.location.href = '/logs';
      } else {
        alert(await res.text());
      }
    } finally {
      btn.disabled = false;
    }
  };
})();
