// ==========================================================================
// Sanctuary Core - 自定义光标脚本 (scripts/cursor.js)
// 驱动 #sanctuaryCursorDot (0 延迟白点) 与 #sanctuaryCursorRing (惯性外环)。
// 配套样式见 src/assets/styles/cursor.css。
// ==========================================================================
    // =========================================================================
    // 自定义光标（隐藏原生指针；白点 0 延迟跟随 + 高帧率自适应模糊动效外环）
    // =========================================================================
    (() => {
      if (!window.matchMedia || !window.matchMedia('(hover: hover) and (pointer: fine)').matches) return;
      const dot = document.getElementById('sanctuaryCursorDot');
      const ring = document.getElementById('sanctuaryCursorRing');
      if (!dot || !ring) return;

      const isMotionReduced = () => {
        if (typeof window.__isSanctuaryMotionReduced === 'function') {
          return !!window.__isSanctuaryMotionReduced();
        }
        return !!(window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches);
      };

      let mx = -100, my = -100;
      let rx = -100, ry = -100;
      let lastTs = 0;
      let visible = false;
      let cursorActive = false;
      let cursorRafId = 0;
      const HOVER_SEL = 'a, button, [role="button"], input, textarea, select, label, .m3-media-tile, .qz-media-tile, .mp-track-row, .m3-lb-dot, .album-card, .photo-tile';

      const disableCustomCursor = () => {
        cursorActive = false;
        if (cursorRafId) {
          cancelAnimationFrame(cursorRafId);
          cursorRafId = 0;
        }
        lastTs = 0;
        visible = false;
        document.documentElement.classList.remove('has-custom-cursor');
        dot.style.opacity = '0';
        ring.style.opacity = '0';
      };

      const enableCustomCursor = () => {
        if (cursorActive) return;
        cursorActive = true;
        document.documentElement.classList.add('has-custom-cursor');
        if (!document.hidden && !cursorRafId) {
          lastTs = 0;
          cursorRafId = requestAnimationFrame(tickCursor);
        }
      };

      const syncCursorMotion = () => {
        if (isMotionReduced()) {
          disableCustomCursor();
        } else {
          enableCustomCursor();
        }
      };

      document.addEventListener('mousemove', (e) => {
        if (!cursorActive) return;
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
        if (!cursorActive) return;
        ring.classList.add('pressing');
        dot.style.transform = `translate3d(${mx}px, ${my}px, 0) translate(-50%, -50%) scale(0.8)`;
      });
      document.addEventListener('mouseup', () => {
        if (!cursorActive) return;
        ring.classList.remove('pressing');
        dot.style.transform = `translate3d(${mx}px, ${my}px, 0) translate(-50%, -50%)`;
      });

      function tickCursor(ts) {
        if (!cursorActive || isMotionReduced()) {
          disableCustomCursor();
          return;
        }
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
        if (!document.hidden && cursorActive) {
          cursorRafId = requestAnimationFrame(tickCursor);
        } else {
          cursorRafId = 0;
        }
      }

      document.addEventListener('visibilitychange', () => {
        if (document.hidden || !cursorActive || isMotionReduced()) {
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

      if (window.MutationObserver) {
        const mo = new MutationObserver(() => {
          syncCursorMotion();
        });
        mo.observe(document.documentElement, { attributes: true, attributeFilter: ['data-motion'] });
      }

      syncCursorMotion();
    })();
