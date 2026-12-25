// ==========================================================================
// Sanctuary Core - 背景动态画布脚本 (scripts/background.js)
// 渲染 #bgTrianglesCanvas 低多边形动态几何网格，自动响应主题色相、明暗与动效策略切换。
// 配套样式见 src/assets/styles/background.css。
// ==========================================================================
(() => {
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
        const isMotionReduced = () => {
          if (typeof window.__isSanctuaryMotionReduced === 'function') {
            return !!window.__isSanctuaryMotionReduced();
          }
          if (document.documentElement.getAttribute('data-motion') === 'reduced') return true;
          return !!(window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches);
        };
        let useStaticBg = isMotionReduced();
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

        let bgRafId = 0;

        const stopBgLoop = () => {
          if (bgRafId) {
            cancelAnimationFrame(bgRafId);
            bgRafId = 0;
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

        const syncBgMotionState = () => {
          const nextStatic = isMotionReduced();
          useStaticBg = nextStatic;
          if (useStaticBg) {
            stopBgLoop();
            mouse.active = false;
            renderFrame(0);
          } else if (!document.hidden && !bgRafId) {
            bgRafId = requestAnimationFrame(renderFrame);
          }
        };

        buildMesh(true);
        window.addEventListener('resize', () => {
          buildMesh(false);
          if (useStaticBg) renderFrame(0);
        }, { passive: true });
        window.addEventListener('pointermove', (e) => {
          if (useStaticBg) return;
          mouse.x = e.clientX;
          mouse.y = e.clientY;
          mouse.active = true;
        }, { passive: true });
        window.addEventListener('pointerleave', () => { mouse.active = false; });
        document.addEventListener('visibilitychange', () => {
          if (document.hidden || useStaticBg) {
            stopBgLoop();
          } else if (!bgRafId) {
            bgRafId = requestAnimationFrame(renderFrame);
          }
        });
        if (window.MutationObserver) {
          const mo = new MutationObserver(() => {
            syncBgThemeCache();
            syncBgMotionState();
          });
          mo.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme', 'style', 'data-motion'] });
        }
        if (useStaticBg) {
          renderFrame(0);
        } else if (!document.hidden) {
          bgRafId = requestAnimationFrame(renderFrame);
        }
      }
    }
})();
