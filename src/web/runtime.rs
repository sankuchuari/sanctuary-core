//! 内置宿主前端运行时（`/static/runtime/{hash}.js`）。
//!
//! 对齐 `docs/PAGE_CUSTOMIZATION_V2.md` 第 2.2 与 2.4 节：
//! - 提供 `window.SanctuaryTheme.register({ mount, unmount, onRouteChange, onThemeModeChange })`
//!   主题生命周期注册接口，并自动通过 `AbortController` 在切页前释放上一路由的监听与定时器；
//! - 提供文档级 `data-sc-action` 统一事件委托（内置 `like`、`theme-toggle` 与自定义动作注册），
//!   让 `.style` v2 主题无需复制核心业务脚本即可保持完整交互能力；
//! - 所有主题钩子均在 `try/catch` 隔离下执行，主题脚本异常不影响主站核心功能。

use crate::minify;
use ring::digest;
use std::sync::OnceLock;

const RAW_RUNTIME_JS: &str = r#"(() => {
  if (window.SanctuaryTheme && window.SanctuaryTheme.__v2Runtime) return;
  const themes = [];
  const customActions = new Map();
  let routeCtrl = null;
  let lastCtx = null;

  function currentCtx(signal) {
    const body = document.body;
    return {
      route: (body && body.getAttribute('data-sc-route')) || 'default',
      layout: (body && body.getAttribute('data-sc-layout')) || 'default',
      root: document.getElementById('pjaxMain') || document.body,
      signal,
    };
  }

  function safeCall(fn, arg) {
    if (typeof fn !== 'function') return;
    try {
      fn(arg);
    } catch (err) {
      console.error('[SanctuaryTheme] hook error:', err);
    }
  }

  function mountAll(isRouteChange) {
    if (routeCtrl) {
      try { routeCtrl.abort(); } catch (_) {}
    }
    if (lastCtx) {
      for (const t of themes) safeCall(t.unmount, lastCtx);
    }
    routeCtrl = typeof AbortController !== 'undefined' ? new AbortController() : null;
    const ctx = currentCtx(routeCtrl ? routeCtrl.signal : undefined);
    lastCtx = ctx;
    for (const t of themes) {
      if (isRouteChange && typeof t.onRouteChange === 'function') {
        safeCall(t.onRouteChange, ctx);
      }
      safeCall(t.mount, ctx);
    }
  }

  function notifyThemeMode() {
    const mode = document.documentElement.getAttribute('data-theme') === 'dark' ? 'dark' : 'light';
    for (const t of themes) safeCall(t.onThemeModeChange, mode);
  }

  if (typeof MutationObserver !== 'undefined') {
    const obs = new MutationObserver((mutations) => {
      for (const m of mutations) {
        if (m.attributeName === 'data-theme') {
          notifyThemeMode();
          break;
        }
      }
    });
    obs.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme'] });
  }

  async function handleDelegatedAction(el, event) {
    const action = (el.getAttribute('data-sc-action') || '').trim();
    if (!action) return;
    if (customActions.has(action)) {
      safeCall(customActions.get(action), { el, event, action });
      return;
    }
    if (action === 'like') {
      const targetType = el.getAttribute('data-sc-target-type') || '';
      const targetId = Number(el.getAttribute('data-sc-target-id') || '0');
      if (!targetType || !targetId) return;
      event.preventDefault();
      if (el.getAttribute('data-sc-busy') === '1') return;
      el.setAttribute('data-sc-busy', '1');
      try {
        const res = await fetch('/api/like', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ target_type: targetType, target_id: targetId }),
        });
        if (res.ok) {
          const data = await res.json();
          el.setAttribute('data-sc-liked', data.liked ? 'true' : 'false');
          const countEl = el.querySelector('[data-sc-like-count]');
          if (countEl && typeof data.likes === 'number') countEl.textContent = String(data.likes);
        }
      } catch (err) {
        console.error('[SanctuaryRuntime] like action failed:', err);
      } finally {
        el.removeAttribute('data-sc-busy');
      }
      return;
    }
    if (action === 'theme-toggle') {
      const btn = document.getElementById('themeModeBtn');
      if (btn && btn !== el) btn.click();
    }
  }

  document.addEventListener('click', (event) => {
    const target = event.target && event.target.closest ? event.target.closest('[data-sc-action]') : null;
    if (target) handleDelegatedAction(target, event);
  });

  window.SanctuaryTheme = {
    __v2Runtime: true,
    register(hooks) {
      if (!hooks || typeof hooks !== 'object') return;
      themes.push(hooks);
      if (lastCtx) {
        safeCall(hooks.mount, lastCtx);
      }
    },
    registerAction(name, handler) {
      if (typeof name === 'string' && name.trim() && typeof handler === 'function') {
        customActions.set(name.trim(), handler);
      }
    },
  };

  window.__sanctuaryRuntimeNotifyRouteChange = () => mountAll(true);

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', () => mountAll(false), { once: true });
  } else {
    mountAll(false);
  }
})();"#;

fn sha256_hex32(bytes: &[u8]) -> String {
    let d = digest::digest(&digest::SHA256, bytes);
    let mut out = String::with_capacity(32);
    for b in &d.as_ref()[..16] {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{:02x}", b);
    }
    out
}

/// 返回内置宿主运行时的 `(32位内容哈希, 压缩后的 JS 正文)`。
pub fn runtime_js_asset() -> (&'static str, &'static str) {
    static CACHE: OnceLock<(String, String)> = OnceLock::new();
    let (hash, body) = CACHE.get_or_init(|| {
        let minified = minify::minify_js_safe(RAW_RUNTIME_JS);
        let hash = sha256_hex32(minified.as_bytes());
        (hash, minified)
    });
    (hash.as_str(), body.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_js_exposes_theme_lifecycle_and_action_delegation() {
        let (hash, js) = runtime_js_asset();
        assert_eq!(hash.len(), 32);
        assert!(js.contains("SanctuaryTheme"));
        assert!(js.contains("AbortController"));
        assert!(js.contains("data-sc-action"));
        assert!(js.contains("__sanctuaryRuntimeNotifyRouteChange"));
    }
}
