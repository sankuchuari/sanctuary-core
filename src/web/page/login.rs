//! 登录 / 注册 / 个人资料与头像裁剪设置页（`/login`）。

#[allow(unused_imports)]
use super::{cards::*, common::*, markdown::*, shell::*, shell_css_asset, shell_js_asset};
#[allow(unused_imports)]
use crate::{AppState, config::load_zone_setting, content_db, db, live::LiveSession};
#[allow(unused_imports)]
use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, header},
    response::{Html, IntoResponse, Redirect, Response},
};

fn avatar_section_html(current_avatar: &str, hidden_by_default: bool) -> String {
    let display_style = if hidden_by_default {
        "display:none;"
    } else {
        ""
    };
    let preview_inner = if current_avatar.is_empty() {
        r#"<div style="width:48px;height:48px;border-radius:50%;background:var(--md-sys-color-secondary-container);color:var(--md-sys-color-on-secondary-container);display:flex;align-items:center;justify-content:center;flex-shrink:0;">
             <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
               <path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="17 8 12 3 7 8"/><line x1="12" y1="3" x2="12" y2="15"/>
             </svg>
           </div>"#
            .to_string()
    } else {
        format!(
            r#"<img src="{}" alt="头像" width="48" height="48" loading="lazy" decoding="async" style="width:48px;height:48px;border-radius:50%;object-fit:cover;border:1px solid var(--md-sys-color-outline-variant);flex-shrink:0;">"#,
            current_avatar
        )
    };

    format!(
        r#"
        <div id="avatarFieldBlock" class="m3-field" style="{display_style}">
          <label>头像（可选）</label>
          <input id="avatarFileInput" type="file" accept="image/*" hidden>
          <div id="uploadTriggerCard" style="display:flex;align-items:center;justify-content:space-between;gap:12px;padding:12px 16px;border-radius:16px;background:var(--md-sys-color-surface-container);border:1px dashed var(--md-sys-color-outline);cursor:pointer;">
            <div style="display:flex;align-items:center;gap:12px;min-width:0;">
              {preview_inner}
              <div style="min-width:0;">
                <div id="uploadFileName" style="font-size:14px;font-weight:500;color:var(--md-sys-color-on-surface);white-space:nowrap;overflow:hidden;text-overflow:ellipsis;">
                  选择头像图片
                </div>
                <div style="font-size:12px;color:var(--md-sys-color-on-surface-variant);margin-top:2px;">
                  支持 1:1 裁切，自动压缩至 300×300
                </div>
              </div>
            </div>
            <span class="m3-btn m3-btn-tonal" style="height:34px;padding:0 14px;font-size:13px;flex-shrink:0;">浏览</span>
          </div>
          <div id="cropperPanel" class="cropper-panel">
            <div id="cropStage" class="crop-stage">
              <canvas id="cropCanvas" width="220" height="220"></canvas>
              <div class="crop-guide"></div>
            </div>
            <div class="zoom-row">
              <span>缩放</span>
              <input id="zoomSlider" type="range" min="1" max="3" step="0.02" value="1">
            </div>
            <span style="font-size:12px;color:var(--md-sys-color-on-surface-variant);">拖动画面调整 1:1 取景范围（虚线圆为展示区）</span>
          </div>
        </div>
        "#
    )
}

/// 6. 登录 / 注册 / 个人资料页（含博主专属 zone_setting.toml 编辑器）`/login`
pub async fn login_page(State(state): State<AppState>, headers: HeaderMap) -> Html<String> {
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    let current_user = db::get_user_by_cookie(&state.pool, cookie).await;
    let zone = load_zone_setting().await;
    let blog_title = zone.display_blog_name();

    let card_body = match current_user {
        Some(user) => {
            let owner_zone_editor_html = if crate::config::is_owner_username(&user.username) {
                let socials_text: String = zone
                    .socials
                    .iter()
                    .map(|s| s.url.trim())
                    .filter(|u| !u.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");

                format!(
                    r#"
                    <div style="margin-top:24px;padding-top:20px;border-top:2px dashed var(--md-sys-color-outline-variant);">
                      <h3 style="font-size:18px;font-weight:700;margin-bottom:4px;">空间配置（zone_setting.toml）</h3>
                      <p style="font-size:12px;color:var(--md-sys-color-on-surface-variant);margin-bottom:16px;">
                        仅博主账号可见，保存后直接写回 owner_source/zone_setting.toml。
                      </p>
                      <div class="m3-field">
                        <label>博客标题 (blog_name)</label>
                        <input id="zsBlogName" class="m3-input" style="padding-right:16px;" type="text" value="{blog_name}">
                      </div>
                      <div class="m3-field">
                        <label>主人昵称 (nickname)</label>
                        <input id="zsNickname" class="m3-input" style="padding-right:16px;" type="text" value="{nickname}">
                      </div>
                      <div class="m3-field">
                        <label>个性徽章 (badge，留空不显示)</label>
                        <input id="zsBadge" class="m3-input" style="padding-right:16px;" type="text" value="{badge}">
                      </div>
                      <div class="m3-field">
                        <label>说说卡片样式 (moment_card_style)</label>
                        <select id="zsMomentCardStyle" class="m3-input" style="padding-right:16px;">
                          <option value="default" {sel_default}>默认简约</option>
                          <option value="stars" {sel_stars}>星辰</option>
                          <option value="ocean" {sel_ocean}>海洋</option>
                          <option value="sunshine" {sel_sunshine}>阳光</option>
                          <option value="snow" {sel_snow}>飘雪</option>
                          <option value="rain" {sel_rain}>垂雨</option>
                          <option value="sakura" {sel_sakura}>樱落</option>
                          <option value="meadow" {sel_meadow}>草甸</option>
                        </select>
                      </div>
                      <div class="m3-field">
                        <label>个人简介 (bio)</label>
                        <textarea id="zsBio" rows="3" style="width:100%;padding:12px;border-radius:12px;border:1px solid var(--md-sys-color-outline);background:var(--md-sys-color-surface);color:var(--md-sys-color-on-surface);font-size:14px;">{bio}</textarea>
                      </div>
                      <div class="m3-field">
                        <label>主页详细自我介绍（支持 Markdown、表格、徽章与代码块）</label>
                        <textarea id="zsIntroMd" rows="2" placeholder="支持完整 Markdown 语法，留空则主页不显示此区块..." style="width:100%;padding:12px;border-radius:12px;border:1px solid var(--md-sys-color-outline);background:var(--md-sys-color-surface);color:var(--md-sys-color-on-surface);font-size:13px;font-family:ui-monospace,SFMono-Regular,Menlo,monospace;line-height:1.6;">{intro_md}</textarea>
                        <div style="margin-top:8px;padding:14px 16px;border-radius:16px;background:var(--md-sys-color-surface-container);border:1px solid var(--md-sys-color-outline-variant);">
                          <div style="font-size:11px;font-weight:600;color:var(--md-sys-color-primary);margin-bottom:6px;">实时效果预览</div>
                          <div id="zsIntroPreview" class="md-rich-body"></div>
                        </div>
                      </div>
                      <div class="m3-field">
                        <label>社交链接（每行一条网址，系统将自动解析平台名称与图标）</label>
                        <textarea id="zsSocials" rows="4" placeholder="每行输入一个完整链接，例如某个开源主页或社交账号地址" style="width:100%;padding:12px;border-radius:12px;border:1px solid var(--md-sys-color-outline);background:var(--md-sys-color-surface);color:var(--md-sys-color-on-surface);font-size:13px;font-family:monospace;">{socials_text}</textarea>
                      </div>

                      <button type="button" id="saveZoneSettingBtn" class="m3-btn" style="width:100%;justify-content:center;">保存空间配置</button>
                    </div>

                    <script>
                    (() => {{
                      const btn = document.getElementById('saveZoneSettingBtn');
                      const introTa = document.getElementById('zsIntroMd');
                      const introPreview = document.getElementById('zsIntroPreview');
                      function syncIntroPreview() {{
                        if (!introTa || !introPreview) return;
                        const val = introTa.value;
                        if (!val.trim()) {{
                          introPreview.innerHTML = '<span style="font-size:12px;color:var(--md-sys-color-outline);">留空时主页不显示此区块</span>';
                        }} else {{
                          introPreview.innerHTML = renderMarkdownFull(val);
                        }}
                      }}
                      if (introTa) {{
                        syncIntroPreview();
                        introTa.addEventListener('input', syncIntroPreview);
                      }}
                      if (!btn) return;
                      btn.onclick = async () => {{
                        btn.disabled = true;
                        try {{
                          const socialsRaw = document.getElementById('zsSocials').value.split('\n');
                          const socials = socialsRaw
                            .map(line => line.trim())
                            .filter(Boolean)
                            .map(line => {{
                              const idx = line.indexOf('|');
                              const url = idx === -1 ? line : line.slice(idx + 1).trim();
                              return {{ name: '', url }};
                            }});

                          const res = await fetch('/api/owner/zone_setting', {{
                            method: 'POST',
                            headers: {{ 'Content-Type': 'application/json' }},
                            body: JSON.stringify({{
                              blog_name: document.getElementById('zsBlogName').value,
                              nickname: document.getElementById('zsNickname').value,
                              badge: document.getElementById('zsBadge').value,
                              moment_card_style: document.getElementById('zsMomentCardStyle')?.value || 'default',
                              bio: document.getElementById('zsBio').value,
                              intro_md: document.getElementById('zsIntroMd').value,
                              socials,
                              avatar_base64: null
                            }})
                          }});
                          if (res.ok) {{
                            const bName = document.getElementById('zsBlogName').value.trim();
                            const titleEl = document.querySelector('.blog-title');
                            if (titleEl && bName) titleEl.textContent = bName;
                            const oldText = btn.textContent;
                            btn.textContent = '已保存 ✓';
                            setTimeout(() => {{ btn.textContent = oldText; }}, 2000);
                          }} else {{
                            alert(await res.text());
                          }}
                        }} finally {{
                          btn.disabled = false;
                        }}
                      }};
                    }})();
                    </script>
                    "#,
                    blog_name = escape_html(&zone.blog_name),
                    nickname = escape_html(&zone.nickname),
                    badge = escape_html(&zone.badge),
                    sel_default = if zone.normalized_moment_card_style() == "default" {
                        "selected"
                    } else {
                        ""
                    },
                    sel_stars = if zone.normalized_moment_card_style() == "stars" {
                        "selected"
                    } else {
                        ""
                    },
                    sel_ocean = if zone.normalized_moment_card_style() == "ocean" {
                        "selected"
                    } else {
                        ""
                    },
                    sel_sunshine = if zone.normalized_moment_card_style() == "sunshine" {
                        "selected"
                    } else {
                        ""
                    },
                    sel_snow = if zone.normalized_moment_card_style() == "snow" {
                        "selected"
                    } else {
                        ""
                    },
                    sel_rain = if zone.normalized_moment_card_style() == "rain" {
                        "selected"
                    } else {
                        ""
                    },
                    sel_sakura = if zone.normalized_moment_card_style() == "sakura" {
                        "selected"
                    } else {
                        ""
                    },
                    sel_meadow = if zone.normalized_moment_card_style() == "meadow" {
                        "selected"
                    } else {
                        ""
                    },
                    bio = escape_html(&zone.bio),
                    socials_text = escape_html(&socials_text),
                    intro_md = escape_html(&zone.intro_md)
                )
            } else {
                String::new()
            };

            format!(
                r#"
                <div class="subpage-header">
                  <h2 style="font-size:20px;">个人资料设置</h2>
                  <a href="/" class="back-link">← 返回主页</a>
                </div>
                <p style="font-size:13px;color:var(--md-sys-color-on-surface-variant);margin-bottom:20px;">
                  修改后的昵称与头像将在留言和评论中实时生效。
                </p>
                <form id="authForm">
                  <div class="m3-field">
                    <label>昵称</label>
                    <input class="m3-input" style="padding-right:16px;" type="text" name="username" value="{username}" required>
                  </div>

                  {avatar_block}

                  <div style="margin-top:8px;padding-top:16px;border-top:1px solid var(--md-sys-color-outline-variant);">
                    <div style="font-size:14px;font-weight:600;margin-bottom:12px;">修改密码（不改请留空）</div>
                    <div class="m3-field">
                      <label>原密码</label>
                      <input class="m3-input" style="padding-right:16px;" type="password" name="old_password" placeholder="输入当前使用的密码">
                    </div>
                    <div class="m3-field">
                      <label>新密码</label>
                      <div class="input-with-status">
                        <input id="profileNewPwd" class="m3-input" type="password" name="new_password" placeholder="设置新密码">
                        <span id="profilePwdBadge" class="field-badge"></span>
                      </div>
                    </div>
                    <div style="font-size:12px;color:var(--md-sys-color-on-surface-variant);background:var(--md-sys-color-surface-container);padding:10px 12px;border-radius:12px;line-height:1.6;">
                      密码要求：不少于 8 位，含<strong>大写字母、小写字母、数字、标点符号</strong>，且不含连续 3 个字母或数字（如 123、abc）。
                    </div>
                  </div>

                  <div style="margin-top:16px;padding-top:16px;border-top:1px solid var(--md-sys-color-outline-variant);">
                    <div style="font-size:14px;font-weight:600;margin-bottom:10px;">第三方账号绑定</div>
                    <div style="display:flex;align-items:center;justify-content:space-between;gap:12px;padding:10px 14px;border-radius:14px;background:var(--md-sys-color-surface-container);">
                      <div style="display:flex;align-items:center;gap:8px;font-size:13px;color:var(--md-sys-color-on-surface);">
                        <svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor" style="flex-shrink:0;"><path d="M18.244 2.25h3.308l-7.227 8.26 8.502 11.24H16.17l-5.214-6.817L4.99 21.75H1.68l7.73-8.835L1.254 2.25H8.08l4.713 6.231zm-1.161 17.52h1.833L7.084 4.126H5.117z"/></svg>
                        <span>{x_bind_label}</span>
                      </div>
                      <button type="button" id="bindXBtn" class="m3-btn m3-btn-tonal" style="height:34px;padding:0 14px;font-size:12px;">{x_bind_btn}</button>
                    </div>
                  </div>

                  <div style="display:flex;gap:12px;margin-top:24px;">
                    <button id="submitBtn" type="submit" class="m3-btn" style="flex:1;justify-content:center;">保存修改</button>
                    <a href="/logout" class="m3-btn m3-btn-tonal" style="padding:0 20px;">退出登录</a>
                  </div>
                </form>

                {owner_zone_editor_html}
                "#,
                username = escape_html(&user.username),
                avatar_block = avatar_section_html(&user.avatar_url, false),
                owner_zone_editor_html = owner_zone_editor_html,
                x_bind_label = if user.x_uid.is_empty() {
                    "未绑定 X 账号".to_string()
                } else {
                    format!("已绑定 X：@{}", escape_html(&user.x_handle))
                },
                x_bind_btn = if user.x_uid.is_empty() {
                    "绑定 X 账号"
                } else {
                    "换绑 X 账号"
                },
            )
        }

        None => format!(
            r#"
            <div class="subpage-header">
              <span style="font-size:14px;font-weight:600;color:var(--md-sys-color-on-surface-variant);">访客通行证</span>
              <a href="/" class="back-link">← 返回主页</a>
            </div>

            <div class="m3-segmented-track">
              <button type="button" id="tabLogin" class="m3-seg-btn active">登录</button>
              <button type="button" id="tabRegister" class="m3-seg-btn">注册</button>
            </div>

            <form id="authForm">
              <input type="hidden" id="modeInput" name="mode" value="login">

              <div class="m3-field">
                <label>用户名</label>
                <div class="input-with-status">
                  <input id="usernameInput" class="m3-input" type="text" name="username" placeholder="请先输入用户名" autocomplete="off" required>
                  <span id="usernameBadge" class="field-badge"></span>
                </div>
              </div>

              <div class="m3-field">
                <label>密码</label>
                <div class="input-with-status">
                  <input id="passwordInput" class="m3-input" type="password" name="password" placeholder="请先输入有效用户名" disabled required>
                  <span id="passwordBadge" class="field-badge"></span>
                </div>
                <div id="pwdRuleBox" style="display:none;font-size:12px;color:var(--md-sys-color-on-surface-variant);background:var(--md-sys-color-surface-container);padding:10px 12px;border-radius:12px;line-height:1.6;margin-top:4px;">
                  密码要求：不少于 8 位，需同时包含<strong>大写字母、小写字母、数字、标点符号</strong>，且不允许出现连续 3 个字母或数字（如 123、abc）。
                </div>
              </div>

              {avatar_block}

              <button id="submitBtn" type="submit" class="m3-btn" style="width:100%;justify-content:center;margin-top:8px;" disabled>登录</button>
            </form>

            <div style="display:flex;align-items:center;gap:10px;margin:18px 0 14px;color:var(--md-sys-color-on-surface-variant);font-size:12px;">
              <div style="flex:1;height:1px;background:var(--md-sys-color-outline-variant);"></div>
              <span>或</span>
              <div style="flex:1;height:1px;background:var(--md-sys-color-outline-variant);"></div>
            </div>

            <button type="button" id="xAuthBtn" class="m3-btn m3-btn-tonal" style="width:100%;justify-content:center;gap:8px;">
              <svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor" style="flex-shrink:0;"><path d="M18.244 2.25h3.308l-7.227 8.26 8.502 11.24H16.17l-5.214-6.817L4.99 21.75H1.68l7.73-8.835L1.254 2.25H8.08l4.713 6.231zm-1.161 17.52h1.833L7.084 4.126H5.117z"/></svg>
              <span>使用 X 账号登录 / 注册</span>
            </button>
            "#,
            avatar_block = avatar_section_html("", true)
        ),
    };

    let body = format!(
        r#"
        <div style="max-width:440px;margin:0 auto;">
          <section class="m3-card">
            {card_body}
          </section>
        </div>

        <script>
        (() => {{
          function checkPwdStrength(pwd) {{
            if (pwd.length < 8) return false;
            if (!/[A-Z]/.test(pwd)) return false;
            if (!/[a-z]/.test(pwd)) return false;
            if (!/[0-9]/.test(pwd)) return false;
            if (!/[^a-zA-Z0-9\s]/.test(pwd)) return false;

            for (let i = 0; i <= pwd.length - 3; i++) {{
              const a = pwd[i], b = pwd[i + 1], c = pwd[i + 2];
              if (/[0-9]/.test(a) && /[0-9]/.test(b) && /[0-9]/.test(c)) {{
                const x = a.charCodeAt(0), y = b.charCodeAt(0), z = c.charCodeAt(0);
                if ((y - x === 1 && z - y === 1) || (x - y === 1 && y - z === 1)) return false;
              }}
              if (/[a-zA-Z]/.test(a) && /[a-zA-Z]/.test(b) && /[a-zA-Z]/.test(c)) {{
                const x = a.toLowerCase().charCodeAt(0);
                const y = b.toLowerCase().charCodeAt(0);
                const z = c.toLowerCase().charCodeAt(0);
                if ((y - x === 1 && z - y === 1) || (x - y === 1 && y - z === 1)) return false;
              }}
            }}
            return true;
          }}

          function setBadge(el, status, text) {{
            if (!el) return;
            el.style.color = '';
            if (!text) {{
              el.textContent = '';
              el.className = 'field-badge';
              return;
            }}
            if (status === 'pending') {{
              el.className = 'field-badge';
              el.style.color = 'var(--md-sys-color-outline)';
              el.textContent = text;
              return;
            }}
            el.className = 'field-badge ' + (status === 'ok' ? 'badge-ok' : 'badge-err');
            el.textContent = (status === 'ok' ? '✓ ' : '✗ ') + text;
          }}

          const tabLogin = document.getElementById('tabLogin');
          const tabRegister = document.getElementById('tabRegister');
          const modeInput = document.getElementById('modeInput');
          const usernameInput = document.getElementById('usernameInput');
          const usernameBadge = document.getElementById('usernameBadge');
          const passwordInput = document.getElementById('passwordInput');
          const passwordBadge = document.getElementById('passwordBadge');
          const pwdRuleBox = document.getElementById('pwdRuleBox');
          const avatarFieldBlock = document.getElementById('avatarFieldBlock');
          const submitBtn = document.getElementById('submitBtn');

          let currentMode = 'login';
          let usernameValid = false;
          let passwordValid = false;
          let userCheckTimer = null;
          let pwdCheckTimer = null;

          function syncFormState() {{
            if (!usernameInput) return;
            if (!usernameValid) {{
              passwordInput.disabled = true;
              passwordInput.value = '';
              passwordInput.placeholder = '请先输入有效用户名';
              setBadge(passwordBadge, 'none', '');
              passwordValid = false;
              if (avatarFieldBlock) avatarFieldBlock.style.display = 'none';
              submitBtn.disabled = true;
            }} else {{
              passwordInput.disabled = false;
              passwordInput.placeholder = currentMode === 'register' ? '请设置强密码' : '请输入登录密码';
              if (avatarFieldBlock) {{
                avatarFieldBlock.style.display = currentMode === 'register' ? 'flex' : 'none';
              }}
              if (currentMode === 'login') {{
                submitBtn.disabled = passwordInput.value.length === 0;
              }} else {{
                submitBtn.disabled = !passwordValid;
              }}
            }}
          }}

          async function validateUsernameNow() {{
            if (!usernameInput) return;
            const name = usernameInput.value.trim();
            if (!name) {{
              usernameValid = false;
              setBadge(usernameBadge, 'none', '');
              syncFormState();
              return;
            }}
            try {{
              const res = await fetch('/api/check_username?username=' + encodeURIComponent(name));
              const data = await res.json();
              if (currentMode === 'register') {{
                if (data.exists) {{
                  usernameValid = false;
                  setBadge(usernameBadge, 'err', '用户名已存在');
                }} else {{
                  usernameValid = true;
                  setBadge(usernameBadge, 'ok', '用户名可用');
                }}
              }} else {{
                if (data.exists) {{
                  usernameValid = true;
                  setBadge(usernameBadge, 'ok', '用户名有效');
                }} else {{
                  usernameValid = false;
                  setBadge(usernameBadge, 'err', '用户不存在');
                }}
              }}
            }} catch (_) {{
              usernameValid = false;
            }}
            syncFormState();
          }}

          function validatePasswordNow() {{
            if (!passwordInput) return;
            const val = passwordInput.value;
            if (currentMode === 'register') {{
              if (!val) {{
                passwordValid = false;
                setBadge(passwordBadge, 'none', '');
              }} else if (checkPwdStrength(val)) {{
                passwordValid = true;
                setBadge(passwordBadge, 'ok', '密码可用');
              }} else {{
                passwordValid = false;
                setBadge(passwordBadge, 'err', '密码不符合要求');
              }}
            }} else {{
              setBadge(passwordBadge, 'none', '');
            }}
            syncFormState();
          }}

          if (tabLogin && tabRegister) {{
            tabLogin.addEventListener('click', () => {{
              currentMode = 'login';
              modeInput.value = 'login';
              tabLogin.classList.add('active');
              tabRegister.classList.remove('active');
              submitBtn.textContent = '登录';
              pwdRuleBox.style.display = 'none';
              clearTimeout(pwdCheckTimer);
              setBadge(passwordBadge, 'none', '');
              validateUsernameNow();
            }});

            function _showRegisterNotice() {{
              if (window.__regNoticeShown) return;
              window.__regNoticeShown = true;
              const modal = document.createElement('div');
              modal.style.cssText = 'position:fixed;inset:0;z-index:200;background:rgba(0,0,0,0.48);backdrop-filter:blur(4px);display:flex;align-items:center;justify-content:center;padding:16px;';
              modal.innerHTML = `<div class="m3-card" style="max-width:400px;width:100%;padding:24px;box-shadow:0 16px 40px rgba(0,0,0,0.28);">
                <div style="font-size:18px;font-weight:700;margin-bottom:10px;color:var(--md-sys-color-on-surface);">社区发言规范提示</div>
                <div style="font-size:14px;line-height:1.65;color:var(--md-sys-color-on-surface-variant);margin-bottom:18px;">
                  为维护良好的交流环境，请勿在短时间内刷屏：<br>
                  · 评论、留言与匿名提问总计若 <strong>1 分钟内超过 10 条</strong> 或 <strong>5 分钟内超过 25 条</strong>，系统将自动删除最近 1 分钟内发表的所有内容，并<strong>禁言 2 小时</strong>。
                </div>
                <button type="button" id="regNoticeOkBtn" class="m3-btn" style="width:100%;justify-content:center;">我已知晓</button>
              </div>`;
              document.body.appendChild(modal);
              modal.querySelector('#regNoticeOkBtn').onclick = () => modal.remove();
            }}

            tabRegister.addEventListener('click', () => {{
              currentMode = 'register';
              modeInput.value = 'register';
              tabRegister.classList.add('active');
              tabLogin.classList.remove('active');
              submitBtn.textContent = '注册并进入';
              pwdRuleBox.style.display = 'block';
              validateUsernameNow();
              _showRegisterNotice();
            }});

            function onUsernameActivity() {{
              clearTimeout(userCheckTimer);
              usernameValid = false;
              if (usernameInput.value.trim().length > 0) {{
                setBadge(usernameBadge, 'pending', '检测中...');
              }} else {{
                setBadge(usernameBadge, 'none', '');
              }}
              syncFormState();
              userCheckTimer = setTimeout(validateUsernameNow, 1500);
            }}

            function onPasswordActivity() {{
              clearTimeout(pwdCheckTimer);
              if (currentMode === 'register') {{
                passwordValid = false;
                if (passwordInput.value.length > 0) {{
                  setBadge(passwordBadge, 'pending', '输入中...');
                }} else {{
                  setBadge(passwordBadge, 'none', '');
                }}
                syncFormState();
                pwdCheckTimer = setTimeout(validatePasswordNow, 1500);
              }} else {{
                setBadge(passwordBadge, 'none', '');
                syncFormState();
              }}
            }}

            usernameInput.addEventListener('input', onUsernameActivity);
            usernameInput.addEventListener('change', onUsernameActivity);
            passwordInput.addEventListener('input', onPasswordActivity);
            passwordInput.addEventListener('keyup', onPasswordActivity);
            passwordInput.addEventListener('change', onPasswordActivity);
          }}

          const profileNewPwd = document.getElementById('profileNewPwd');
          const profilePwdBadge = document.getElementById('profilePwdBadge');
          let profilePwdTimer = null;
          if (profileNewPwd) {{
            function onProfilePwdActivity() {{
              clearTimeout(profilePwdTimer);
              const val = profileNewPwd.value;
              if (!val) {{
                setBadge(profilePwdBadge, 'none', '');
                submitBtn.disabled = false;
                return;
              }}
              setBadge(profilePwdBadge, 'pending', '输入中...');
              submitBtn.disabled = true;
              profilePwdTimer = setTimeout(() => {{
                if (checkPwdStrength(profileNewPwd.value)) {{
                  setBadge(profilePwdBadge, 'ok', '密码可用');
                  submitBtn.disabled = false;
                }} else {{
                  setBadge(profilePwdBadge, 'err', '密码不符合要求');
                  submitBtn.disabled = true;
                }}
              }}, 1500);
            }}

            profileNewPwd.addEventListener('input', onProfilePwdActivity);
            profileNewPwd.addEventListener('keyup', onProfilePwdActivity);
            profileNewPwd.addEventListener('change', onProfilePwdActivity);
          }}

          const form = document.getElementById('authForm');
          const fileInput = document.getElementById('avatarFileInput');
          const triggerCard = document.getElementById('uploadTriggerCard');
          const fileNameLabel = document.getElementById('uploadFileName');
          const panel = document.getElementById('cropperPanel');
          const stage = document.getElementById('cropStage');
          const canvas = document.getElementById('cropCanvas');
          const zoomSlider = document.getElementById('zoomSlider');

          const VIEW = 220;
          const EXPORT_SIZE = 300;
          let img = null;
          let baseScale = 1, zoom = 1, offsetX = 0, offsetY = 0;
          let dragging = false, startX = 0, startY = 0;

          if (triggerCard && fileInput) {{
            const ctx = canvas.getContext('2d');
            triggerCard.addEventListener('click', () => fileInput.click());

            function draw() {{
              if (!img) return;
              const w = img.width * baseScale * zoom;
              const h = img.height * baseScale * zoom;
              const maxX = Math.max(0, (w - VIEW) / 2);
              const maxY = Math.max(0, (h - VIEW) / 2);
              offsetX = Math.min(maxX, Math.max(-maxX, offsetX));
              offsetY = Math.min(maxY, Math.max(-maxY, offsetY));
              ctx.clearRect(0, 0, VIEW, VIEW);
              ctx.drawImage(img, (VIEW - w) / 2 + offsetX, (VIEW - h) / 2 + offsetY, w, h);
            }}

            fileInput.addEventListener('change', (e) => {{
              const file = e.target.files[0];
              if (!file) return;
              fileNameLabel.textContent = file.name;
              const reader = new FileReader();
              reader.onload = (ev) => {{
                const loaded = new Image();
                loaded.onload = () => {{
                  img = loaded;
                  baseScale = Math.max(VIEW / img.width, VIEW / img.height);
                  zoom = 1;
                  zoomSlider.value = '1';
                  offsetX = 0;
                  offsetY = 0;
                  panel.classList.add('active');
                  draw();
                }};
                loaded.src = ev.target.result;
              }};
              reader.readAsDataURL(file);
            }});

            zoomSlider.addEventListener('input', () => {{
              zoom = parseFloat(zoomSlider.value);
              draw();
            }});

            stage.addEventListener('pointerdown', (e) => {{
              dragging = true;
              startX = e.clientX - offsetX;
              startY = e.clientY - offsetY;
              stage.setPointerCapture(e.pointerId);
            }});
            stage.addEventListener('pointermove', (e) => {{
              if (!dragging) return;
              offsetX = e.clientX - startX;
              offsetY = e.clientY - startY;
              draw();
            }});
            stage.addEventListener('pointerup', () => {{ dragging = false; }});
          }}

          if (form) {{
            form.addEventListener('submit', async (e) => {{
              e.preventDefault();
              const fd = new FormData(form);

              if (img && (!avatarFieldBlock || avatarFieldBlock.style.display !== 'none')) {{
                const out = document.createElement('canvas');
                out.width = EXPORT_SIZE;
                out.height = EXPORT_SIZE;
                const octx = out.getContext('2d');
                const ratio = EXPORT_SIZE / VIEW;
                const w = img.width * baseScale * zoom * ratio;
                const h = img.height * baseScale * zoom * ratio;
                const x = (EXPORT_SIZE - w) / 2 + offsetX * ratio;
                const y = (EXPORT_SIZE - h) / 2 + offsetY * ratio;
                octx.fillStyle = '#FFFFFF';
                octx.fillRect(0, 0, EXPORT_SIZE, EXPORT_SIZE);
                octx.drawImage(img, x, y, w, h);

                const blob = await new Promise((resolve) => out.toBlob(resolve, 'image/jpeg', 0.85));
                fd.set('avatar', blob, 'avatar.jpg');
              }}

              const resp = await fetch('/login', {{ method: 'POST', body: fd }});
              if (resp.ok) {{
                window.location.href = '/';
              }} else {{
                alert(await resp.text());
              }}
            }});
          }}

          const xAuthBtn = document.getElementById('xAuthBtn');
          const bindXBtn = document.getElementById('bindXBtn');
          const urlParams = new URLSearchParams(window.location.search);
          const xAction = urlParams.get('x_action');
          if (xAuthBtn || bindXBtn || xAction === 'login' || xAction === 'bind') {{
            const SUPABASE_URL = {supabase_url_js};
            const SUPABASE_KEY = {supabase_key_js};
            let _supaClient = null;
            async function getSupabase() {{
              if (_supaClient) return _supaClient;
              const mod = await import('https://cdn.jsdelivr.net/npm/@supabase/supabase-js@2/+esm');
              _supaClient = mod.createClient(SUPABASE_URL, SUPABASE_KEY);
              return _supaClient;
            }}

            async function startSupabaseXAuth(action, btnEl) {{
              if (btnEl) btnEl.disabled = true;
              try {{
                const supabase = await getSupabase();
                const redirectTo = window.location.origin + '/login?x_action=' + encodeURIComponent(action);
                const {{ error }} = await supabase.auth.signInWithOAuth({{
                  provider: 'x',
                  options: {{ redirectTo }}
                }});
                if (error) {{
                  alert('X 授权发起失败：' + error.message);
                  if (btnEl) btnEl.disabled = false;
                }}
              }} catch (err) {{
                alert('X 授权失败：' + (err && err.message ? err.message : String(err)));
                if (btnEl) btnEl.disabled = false;
              }}
            }}

            if (xAuthBtn) xAuthBtn.addEventListener('click', () => startSupabaseXAuth('login', xAuthBtn));
            if (bindXBtn) bindXBtn.addEventListener('click', () => startSupabaseXAuth('bind', bindXBtn));

            if (xAction === 'login' || xAction === 'bind') {{
              (async () => {{
                const activeBtn = xAction === 'login' ? xAuthBtn : bindXBtn;
                if (activeBtn) {{
                  activeBtn.disabled = true;
                  activeBtn.dataset.origText = activeBtn.textContent;
                  activeBtn.textContent = '正在完成 X 授权...';
                }}
                try {{
                  const supabase = await getSupabase();
                  const errParam = urlParams.get('error_description') || urlParams.get('error');
                  if (errParam) {{
                    throw new Error(errParam);
                  }}
                  let accessToken = null;
                  const {{ data: sessData }} = await supabase.auth.getSession();
                  if (sessData && sessData.session && sessData.session.access_token) {{
                    accessToken = sessData.session.access_token;
                  }} else {{
                    accessToken = await new Promise((resolve) => {{
                      const timer = setTimeout(() => resolve(null), 6000);
                      const {{ data: sub }} = supabase.auth.onAuthStateChange((_ev, session) => {{
                        if (session && session.access_token) {{
                          clearTimeout(timer);
                          sub.subscription.unsubscribe();
                          resolve(session.access_token);
                        }}
                      }});
                    }});
                  }}
                  if (!accessToken) {{
                    throw new Error('未获取到有效的 Supabase 会话令牌，请检查回调 URL 配置');
                  }}
                  const endpoint = xAction === 'login' ? '/api/auth/x' : '/api/user/bind_x';
                  const res = await fetch(endpoint, {{
                    method: 'POST',
                    headers: {{ 'Content-Type': 'application/json' }},
                    body: JSON.stringify({{ access_token: accessToken }})
                  }});
                  await supabase.auth.signOut().catch(() => {{}});
                  if (res.ok) {{
                    window.location.replace(xAction === 'login' ? '/' : '/login');
                  }} else {{
                    alert(await res.text());
                    window.history.replaceState({{}}, '', '/login');
                  }}
                }} catch (err) {{
                  alert('X 授权失败：' + (err && err.message ? err.message : String(err)));
                  window.history.replaceState({{}}, '', '/login');
                }} finally {{
                  if (activeBtn) {{
                    activeBtn.disabled = false;
                    if (activeBtn.dataset.origText) activeBtn.textContent = activeBtn.dataset.origText;
                  }}
                }}
              }})();
            }}
          }}
        }})();
        </script>
        "#,
        supabase_url_js =
            serde_json::to_string(&crate::config::supabase_url()).unwrap_or_else(|_| "\"\"".into()),
        supabase_key_js = serde_json::to_string(&crate::config::supabase_publishable_key())
            .unwrap_or_else(|_| "\"\"".into()),
    );

    Html(m3_shell_with_context(
        &format!("登录 / 注册 - {}", blog_title),
        blog_title,
        "",
        &body,
        PageShellContext::new("login", PageLayout::Default),
        None,
    ))
}
