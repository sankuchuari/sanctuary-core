//! 实时直播观看页（`/live`）。

#[allow(unused_imports)]
use crate::{
    AppState,
    config::load_zone_setting,
    content_db, db,
    live::LiveSession,
};
#[allow(unused_imports)]
use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, header},
    response::{Html, IntoResponse, Redirect, Response},
};
#[allow(unused_imports)]
use super::{
    cards::*,
    common::*,
    markdown::*,
    shell::*,
    shell_css_asset, shell_js_asset,
};

/// 7. 直播间页面 `/live`
pub async fn live_page(State(state): State<AppState>, headers: HeaderMap) -> Html<String> {
    let zone = load_zone_setting().await;
    let blog_title = zone.display_blog_name();
    let owner_name = zone.display_owner_name();
    let action_btn = user_action_btn(&state, &headers).await;
    let is_owner = is_owner_logged_in(&state, &headers).await;
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());
    let current_user = db::get_user_by_cookie(&state.pool, cookie).await;
    let default_chat_user = current_user
        .as_ref()
        .map(|u| u.username.clone())
        .unwrap_or_else(|| "访客".to_string());

    let session_opt: Option<LiveSession> = state.live.current.read().await.clone();
    let viewers = state.live.viewer_count();

    let body = match session_opt {
        Some(session) => {
            let preferred_mime = session.mse_mime();
            let stream_url = session.stream_url.unwrap_or_default();
            let display_desc = session.description.trim().to_string();
            let desc_row_style = if display_desc.is_empty() && !is_owner {
                " style=\"display:none;\""
            } else {
                ""
            };
            let desc_span_style = if display_desc.is_empty() {
                " style=\"display:none;\""
            } else {
                ""
            };
            let owner_desc_controls = if is_owner {
                format!(
                    r#"
                    <button type="button" id="liveDescEditBtn" class="live-desc-edit-btn" aria-label="编辑直播简介" title="编辑直播简介">
                      <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 20h9"/><path d="M16.5 3.5a2.12 2.12 0 1 1 3 3L7 19l-4 1 1-4Z"/></svg>
                    </button>
                    <form id="liveDescEditForm" class="live-desc-edit-form">
                      <input id="liveDescEditInput" class="live-desc-edit-input" type="text" maxlength="160" value="{desc_attr}" placeholder="直播简介…" autocomplete="off">
                      <button type="submit" class="live-desc-edit-btn" aria-label="保存简介" title="保存简介">
                        <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="20 6 9 17 4 12"/></svg>
                      </button>
                      <button type="button" id="liveDescCancelBtn" class="live-desc-edit-btn" aria-label="取消" title="取消">
                        <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><line x1="18" y1="6" x2="6" y2="18"/><line x1="6" y1="6" x2="18" y2="18"/></svg>
                      </button>
                    </form>
                    "#,
                    desc_attr = escape_html(&display_desc),
                )
            } else {
                String::new()
            };

            format!(
                r##"
                <section class="live-room-shell">
                  <div id="liveStage" class="live-room-stage">
                    <video id="liveVideo" autoplay muted playsinline></video>
                    <div id="liveDanmakuLayer" class="live-danmaku-layer" aria-hidden="true"></div>
                    <div class="live-room-header">
                      <div class="live-room-header-left">
                        <a href="/" class="live-back-icon-btn" aria-label="返回主页" title="返回主页">
                          <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M19 12H5m7 7-7-7 7-7"/></svg>
                        </a>
                        <div class="live-room-title-stack">
                          <span class="live-owner-banner">{owner_name_html}正在直播！</span>
                          <div id="liveRoomDescRow" class="live-room-desc-row"{desc_row_style}>
                            <span id="liveRoomDesc" class="live-room-desc" title="{desc_html}"{desc_span_style}>{desc_html}</span>
                            {owner_desc_controls}
                          </div>
                        </div>
                      </div>
                      <span class="live-viewers-chip" aria-label="正在观看" title="正在观看">
                        <svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7-10-7-10-7Z"/><circle cx="12" cy="12" r="3"/></svg>
                        <span id="liveRoomViewers">{viewers}</span>
                      </span>
                    </div>
                    <div class="live-status-center">
                      <span class="live-status-badge" id="streamStatus" aria-label="连接中" title="连接中"><svg class="live-spin-svg" viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" aria-hidden="true"><path d="M21 12a9 9 0 1 1-6.22-8.56"/></svg></span>
                    </div>
                    <div class="live-room-controls-left">
                      <button type="button" id="livePlayPauseBtn" class="live-icon-btn" aria-label="暂停" title="暂停">
                        <svg viewBox="0 0 24 24" width="16" height="16" fill="currentColor" aria-hidden="true"><rect x="6" y="4" width="4" height="16" rx="1"/><rect x="14" y="4" width="4" height="16" rx="1"/></svg>
                      </button>
                      <button type="button" id="liveSyncBtn" class="live-icon-btn" aria-label="同步直播" title="同步直播">
                        <svg viewBox="0 0 24 24" width="17" height="17" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M21 12a9 9 0 1 1-2.64-6.36"/><polyline points="21 3 21 9 15 9"/></svg>
                      </button>
                      <span id="liveDuration" class="live-duration-chip" aria-label="直播时长" title="直播时长">00:00</span>
                    </div>
                    <div class="live-room-controls-bottom">
                      <div id="liveVolControl" class="live-vol-control">
                        <button type="button" id="liveVolBtn" class="live-icon-btn" aria-label="开启声音" title="开启声音"><svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M11 5 6 9H2v6h4l5 4V5Z"/><line x1="22" y1="9" x2="16" y2="15"/><line x1="16" y1="9" x2="22" y2="15"/></svg></button>
                        <input id="liveVolSlider" class="live-vol-slider" type="range" min="0" max="100" value="0" aria-label="音量">
                      </div>
                      <div id="liveQualityWrap" class="live-quality-wrap">
                        <button type="button" id="liveQualityBtn" class="live-quality-btn" aria-label="清晰度" title="清晰度">原画</button>
                        <div id="liveQualityMenu" class="live-quality-menu" role="menu" aria-label="清晰度选择"></div>
                      </div>
                      <button type="button" id="livePipBtn" class="live-icon-btn" aria-label="画中画" title="画中画" style="display:none;"><svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="2" y="4" width="20" height="16" rx="2"/><rect x="12" y="11" width="7" height="6" rx="1" fill="currentColor" stroke="none"/></svg></button>
                      <button type="button" id="liveFullscreenBtn" class="live-icon-btn" aria-label="全屏" title="全屏"><svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M8 3H5a2 2 0 0 0-2 2v3m18 0V5a2 2 0 0 0-2-2h-3m0 18h3a2 2 0 0 0 2-2v-3M3 16v3a2 2 0 0 0 2 2h3"/></svg></button>
                    </div>
                  </div>

                  <aside class="live-chat-sidebar" aria-label="弹幕列表">
                    <div id="liveChatList" class="live-chat-list">
                      <div id="liveChatEmpty" class="live-chat-empty-icon" aria-hidden="true"><svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/></svg></div>
                      <div id="liveChatMessages" class="live-chat-messages"></div>
                    </div>

                  <form id="liveChatForm" class="live-chat-bar" action="javascript:void(0)">
                    <div class="live-chat-pill">
                      <div class="live-tool-wrap">
                        <button type="button" id="liveDmColorBtn" class="live-pill-icon-btn" aria-label="弹幕颜色" title="弹幕颜色">
                          <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="5" width="18" height="14" rx="4"/><path d="M7.4 15.5 9.2 10.6 11 15.5"/><line x1="8" y1="14" x2="10.4" y2="14"/></svg>
                          <span id="liveDmColorDot" class="live-color-dot"></span>
                        </button>
                        <div id="liveDmColorPopover" class="live-popover live-m3-color-popover" role="dialog" aria-label="弹幕颜色">
                          <div class="live-m3-color-head">
                            <div>
                              <div class="live-m3-color-title">弹幕配色</div>
                              <div class="live-m3-color-sub">仅保存在当前浏览器中</div>
                            </div>
                            <span class="live-m3-color-preview">
                              <span id="liveDmColorPreviewDot" class="live-m3-color-preview-dot" style="background:#ffffff;"></span>
                              <span id="liveDmColorHex">#FFFFFF</span>
                            </span>
                          </div>
                          <div class="live-m3-swatch-grid" id="liveDmColorGrid">
                            <button type="button" class="live-m3-swatch is-active" data-color="#ffffff" style="background:#ffffff;" aria-label="白色"></button>
                            <button type="button" class="live-m3-swatch" data-color="#ff6b6b" style="background:#ff6b6b;" aria-label="珊瑚红"></button>
                            <button type="button" class="live-m3-swatch" data-color="#ffa94d" style="background:#ffa94d;" aria-label="橙色"></button>
                            <button type="button" class="live-m3-swatch" data-color="#ffd43b" style="background:#ffd43b;" aria-label="金黄"></button>
                            <button type="button" class="live-m3-swatch" data-color="#69db7c" style="background:#69db7c;" aria-label="翠绿"></button>
                            <button type="button" class="live-m3-swatch" data-color="#38d9a9" style="background:#38d9a9;" aria-label="薄荷青"></button>
                            <button type="button" class="live-m3-swatch" data-color="#4dabf7" style="background:#4dabf7;" aria-label="天蓝"></button>
                            <button type="button" class="live-m3-swatch" data-color="#748ffc" style="background:#748ffc;" aria-label="靛蓝"></button>
                            <button type="button" class="live-m3-swatch" data-color="#b197fc" style="background:#b197fc;" aria-label="淡紫"></button>
                            <button type="button" class="live-m3-swatch" data-color="#f783ac" style="background:#f783ac;" aria-label="樱花粉"></button>
                            <button type="button" class="live-m3-swatch" data-color="#ff8787" style="background:#ff8787;" aria-label="浅红"></button>
                            <button type="button" class="live-m3-swatch" data-color="#ffe066" style="background:#ffe066;" aria-label="柠檬黄"></button>
                          </div>
                          <div class="live-m3-slider-group">
                            <div class="live-m3-slider-row">
                              <div class="live-m3-slider-label">
                                <span>自由色相调节</span>
                                <span id="liveDmHueVal">0°</span>
                              </div>
                              <input id="liveDmHueSlider" class="hue-slider" type="range" min="0" max="360" value="0" aria-label="自由色相调节">
                            </div>
                            <div class="live-m3-slider-row">
                              <div class="live-m3-slider-label">
                                <span>明度调节</span>
                                <span id="liveDmLightVal">100%</span>
                              </div>
                              <input id="liveDmLightSlider" class="live-m3-light-slider" type="range" min="40" max="100" value="100" aria-label="明度调节">
                            </div>
                          </div>
                          <button type="button" id="liveDmCustomToggle" class="live-m3-custom-row" aria-expanded="false" aria-controls="liveDmM3PickerPanel">
                            <span style="display:inline-flex;align-items:center;gap:6px;">
                              <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m2 22 1-1h3l9-9"/><path d="M3 21v-3l9-9"/><path d="m15 6 3.4-3.4a2.1 2.1 0 1 1 3 3L18 9l.4.4a2.1 2.1 0 1 1-3 3l-3.8-3.8a2.1 2.1 0 1 1 3-3l.4.4Z"/></svg>
                              <span>取色器自定义</span>
                            </span>
                            <span class="live-m3-custom-right">
                              <span id="liveDmCustomChip" class="live-m3-custom-chip"></span>
                              <svg class="live-m3-custom-chevron" viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="6 9 12 15 18 9"/></svg>
                            </span>
                          </button>
                          <div id="liveDmM3PickerPanel" class="m3-cp-panel" aria-label="M3 自定义取色器">
                            <div id="m3CpSvBoard" class="m3-cp-sv-board">
                              <div id="m3CpSvThumb" class="m3-cp-sv-thumb"></div>
                            </div>
                            <div class="m3-cp-tool-row">
                              <button type="button" id="m3CpEyeDropper" class="m3-cp-eyedropper" title="屏幕吸管取色" aria-label="屏幕吸管取色" style="display:none;">
                                <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m2 22 1-1h3l9-9"/><path d="M3 21v-3l9-9"/><path d="m15 6 3.4-3.4a2.1 2.1 0 1 1 3 3L18 9l.4.4a2.1 2.1 0 1 1-3 3l-3.8-3.8a2.1 2.1 0 1 1 3-3l.4.4Z"/></svg>
                              </button>
                              <span id="m3CpSwatchRing" class="m3-cp-swatch-ring"></span>
                              <div id="m3CpHueTrack" class="m3-cp-hue-track" role="slider" aria-label="色相" aria-valuemin="0" aria-valuemax="360">
                                <div id="m3CpHueThumb" class="m3-cp-hue-thumb"></div>
                              </div>
                            </div>
                            <div class="m3-cp-inputs-row">
                              <div id="m3CpFields" class="m3-cp-fields">
                                <label class="m3-cp-field"><input id="m3CpIn0" class="m3-cp-input" type="text" inputmode="numeric" maxlength="4" aria-label="通道 1"><span id="m3CpLbl0" class="m3-cp-field-label">R</span></label>
                                <label class="m3-cp-field" id="m3CpWrap1"><input id="m3CpIn1" class="m3-cp-input" type="text" inputmode="numeric" maxlength="4" aria-label="通道 2"><span id="m3CpLbl1" class="m3-cp-field-label">G</span></label>
                                <label class="m3-cp-field" id="m3CpWrap2"><input id="m3CpIn2" class="m3-cp-input" type="text" inputmode="numeric" maxlength="4" aria-label="通道 3"><span id="m3CpLbl2" class="m3-cp-field-label">B</span></label>
                              </div>
                              <button type="button" id="m3CpModeBtn" class="m3-cp-mode-btn" title="切换 RGB / HEX / HSL" aria-label="切换颜色格式">
                                <svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="7 15 12 20 17 15"/><polyline points="7 9 12 4 17 9"/></svg>
                              </button>
                            </div>
                          </div>
                        </div>
                      </div>

                      <span class="live-pill-divider" aria-hidden="true"></span>

                      <input id="liveChatInput" class="live-chat-input" type="text" enterkeyhint="send" maxlength="300" placeholder="发个弹幕呗~" autocomplete="off">

                      <div class="live-tool-wrap">
                        <button type="button" id="liveEmojiBtn" class="live-pill-icon-btn" aria-label="表情" title="表情">
                          <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="9"/><path d="M7.8 9.2 10 10.6 7.8 12"/><path d="M16.2 9.2 14 10.6 16.2 12"/><path d="M9.5 14.8c.7.9 1.8.9 2.5 0 .7.9 1.8.9 2.5 0"/></svg>
                        </button>
                        <div id="liveEmojiPopover" class="live-popover live-popover-right m3-emoji-popover" role="dialog" aria-label="选择表情"></div>
                      </div>
                    </div>

                    <div class="live-tool-wrap">
                      <button type="button" id="liveDmSettingsBtn" class="live-bar-icon-btn" aria-label="弹幕设置" title="弹幕设置">
                        <svg viewBox="0 0 24 24" width="21" height="21" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M11.5 19H6a3.5 3.5 0 0 1-3.5-3.5v-7A3.5 3.5 0 0 1 6 5h12a3.5 3.5 0 0 1 3.5 3.5v3"/><circle cx="7.5" cy="9.5" r=".7" fill="currentColor" stroke="none"/><line x1="10" y1="9.5" x2="16.5" y2="9.5"/><line x1="7" y1="13.5" x2="12.5" y2="13.5"/><path d="M18 14.2 21 15.9v3.4L18 21l-3-1.7v-3.4L18 14.2Z"/><circle cx="18" cy="17.6" r="1.1" fill="currentColor" stroke="none"/></svg>
                      </button>
                      <div id="liveDmSettingsPopover" class="live-popover live-popover-right" role="dialog" aria-label="弹幕设置">
                        <div class="live-popover-row">
                          <div class="live-popover-head">
                            <span style="display:inline-flex;align-items:center;gap:6px;"><svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="2" y="4" width="20" height="16" rx="3"/><line x1="6" y1="9" x2="14" y2="9"/><line x1="10" y1="15" x2="18" y2="15"/></svg><span>显示弹幕</span></span>
                            <button type="button" id="liveDmToggleBtn" class="live-dm-switch is-on" role="switch" aria-checked="true" aria-label="显示弹幕"></button>
                          </div>
                        </div>
                        <div class="live-popover-row">
                          <div class="live-popover-head">
                            <span style="display:inline-flex;align-items:center;gap:6px;"><svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="9"/><path d="M12 3v18"/></svg><span>透明度</span></span>
                            <span id="liveDmOpacityVal">90%</span>
                          </div>
                          <input id="liveDmOpacityRange" class="live-popover-range" type="range" min="20" max="100" value="90" aria-label="弹幕透明度">
                        </div>
                        <div class="live-popover-row">
                          <div class="live-popover-head">
                            <span style="display:inline-flex;align-items:center;gap:6px;"><svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="4" width="18" height="16" rx="2"/><line x1="3" y1="12" x2="21" y2="12"/></svg><span>显示区域</span></span>
                          </div>
                          <div class="live-area-grid" id="liveDmAreaGrid">
                            <button type="button" class="live-area-btn" data-area="25">1/4</button>
                            <button type="button" class="live-area-btn is-active" data-area="50">1/2</button>
                            <button type="button" class="live-area-btn" data-area="75">3/4</button>
                            <button type="button" class="live-area-btn" data-area="100">全屏</button>
                          </div>
                        </div>
                      </div>
                    </div>

                    <button type="submit" class="live-hidden-submit" tabindex="-1" aria-hidden="true"></button>
                  </form>
                  </aside>
                </section>

                <script>
                (() => {{
                  const stage = document.getElementById('liveStage');
                  const video = document.getElementById('liveVideo');
                  const statusEl = document.getElementById('streamStatus');
                  const playPauseBtn = document.getElementById('livePlayPauseBtn');
                  const syncBtn = document.getElementById('liveSyncBtn');
                  const durationEl = document.getElementById('liveDuration');
                  const volControl = document.getElementById('liveVolControl');
                  const volBtn = document.getElementById('liveVolBtn');
                  const volSlider = document.getElementById('liveVolSlider');
                  const qualityWrap = document.getElementById('liveQualityWrap');
                  const qualityBtn = document.getElementById('liveQualityBtn');
                  const qualityMenu = document.getElementById('liveQualityMenu');
                  const pipBtn = document.getElementById('livePipBtn');
                  const fullscreenBtn = document.getElementById('liveFullscreenBtn');
                  const danmakuLayer = document.getElementById('liveDanmakuLayer');
                  const chatList = document.getElementById('liveChatList');
                  const chatMessages = document.getElementById('liveChatMessages');
                  const chatForm = document.getElementById('liveChatForm');
                  const chatInput = document.getElementById('liveChatInput');
                  const viewersEl = document.getElementById('liveRoomViewers');
                  const descRowEl = document.getElementById('liveRoomDescRow');
                  const descEl = document.getElementById('liveRoomDesc');
                  const descEditBtn = document.getElementById('liveDescEditBtn');
                  const descEditForm = document.getElementById('liveDescEditForm');
                  const descEditInput = document.getElementById('liveDescEditInput');
                  const descCancelBtn = document.getElementById('liveDescCancelBtn');
                  const dmSettingsBtn = document.getElementById('liveDmSettingsBtn');
                  const dmSettingsPopover = document.getElementById('liveDmSettingsPopover');
                  const dmOpacityRange = document.getElementById('liveDmOpacityRange');
                  const dmOpacityVal = document.getElementById('liveDmOpacityVal');
                  const dmAreaGrid = document.getElementById('liveDmAreaGrid');
                  const dmColorBtn = document.getElementById('liveDmColorBtn');
                  const dmColorPopover = document.getElementById('liveDmColorPopover');
                  const dmColorDot = document.getElementById('liveDmColorDot');
                  const dmColorPreviewDot = document.getElementById('liveDmColorPreviewDot');
                  const dmColorGrid = document.getElementById('liveDmColorGrid');
                  const dmCustomToggle = document.getElementById('liveDmCustomToggle');
                  const dmCustomChip = document.getElementById('liveDmCustomChip');
                  const dmM3PickerPanel = document.getElementById('liveDmM3PickerPanel');
                  const m3CpSvBoard = document.getElementById('m3CpSvBoard');
                  const m3CpSvThumb = document.getElementById('m3CpSvThumb');
                  const m3CpEyeDropper = document.getElementById('m3CpEyeDropper');
                  const m3CpSwatchRing = document.getElementById('m3CpSwatchRing');
                  const m3CpHueTrack = document.getElementById('m3CpHueTrack');
                  const m3CpHueThumb = document.getElementById('m3CpHueThumb');
                  const m3CpFields = document.getElementById('m3CpFields');
                  const m3CpIn0 = document.getElementById('m3CpIn0');
                  const m3CpIn1 = document.getElementById('m3CpIn1');
                  const m3CpIn2 = document.getElementById('m3CpIn2');
                  const m3CpWrap1 = document.getElementById('m3CpWrap1');
                  const m3CpWrap2 = document.getElementById('m3CpWrap2');
                  const m3CpLbl0 = document.getElementById('m3CpLbl0');
                  const m3CpLbl1 = document.getElementById('m3CpLbl1');
                  const m3CpLbl2 = document.getElementById('m3CpLbl2');
                  const m3CpModeBtn = document.getElementById('m3CpModeBtn');
                  const dmColorHex = document.getElementById('liveDmColorHex');
                  const dmHueSlider = document.getElementById('liveDmHueSlider');
                  const dmHueVal = document.getElementById('liveDmHueVal');
                  const dmLightSlider = document.getElementById('liveDmLightSlider');
                  const dmLightVal = document.getElementById('liveDmLightVal');
                  const dmToggleBtn = document.getElementById('liveDmToggleBtn');
                  const emojiBtn = document.getElementById('liveEmojiBtn');
                  const emojiPopover = document.getElementById('liveEmojiPopover');

                  const SVG_PLAY = '<svg viewBox="0 0 24 24" width="16" height="16" fill="currentColor" aria-hidden="true"><polygon points="7 4 20 12 7 20 7 4"/></svg>';
                  const SVG_PAUSE = '<svg viewBox="0 0 24 24" width="16" height="16" fill="currentColor" aria-hidden="true"><rect x="6" y="4" width="4" height="16" rx="1"/><rect x="14" y="4" width="4" height="16" rx="1"/></svg>';
                  const SVG_SPIN = '<svg class="live-spin-svg" viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" aria-hidden="true"><path d="M21 12a9 9 0 1 1-6.22-8.56"/></svg>';
                  const SVG_OFFLINE = '<svg class="live-dot-svg is-offline" viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="9"/><line x1="5" y1="5" x2="19" y2="19"/></svg>';
                  const SVG_VOL_OFF = '<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M11 5 6 9H2v6h4l5 4V5Z"/><line x1="22" y1="9" x2="16" y2="15"/><line x1="16" y1="9" x2="22" y2="15"/></svg>';
                  const SVG_VOL_LOW = '<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M11 5 6 9H2v6h4l5 4V5Z"/><path d="M15.54 8.46a5 5 0 0 1 0 7.07"/></svg>';
                  const SVG_VOL_HIGH = '<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M11 5 6 9H2v6h4l5 4V5Z"/><path d="M15.54 8.46a5 5 0 0 1 0 7.07"/><path d="M19.07 4.93a10 10 0 0 1 0 14.14"/></svg>';
                  const SVG_FS_ENTER = '<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M8 3H5a2 2 0 0 0-2 2v3m18 0V5a2 2 0 0 0-2-2h-3m0 18h3a2 2 0 0 0 2-2v-3M3 16v3a2 2 0 0 0 2 2h3"/></svg>';
                  const SVG_FS_EXIT = '<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M8 3v3a2 2 0 0 1-2 2H3m18 0h-3a2 2 0 0 1-2-2V3m0 18v-3a2 2 0 0 1 2-2h3M3 16h3a2 2 0 0 1 2 2v3"/></svg>';

                  const externalUrl = {stream_url_json};
                  const preferredMime = {preferred_mime_json};
                  const defaultUsername = {default_user_json};
                  const liveStartedAt = {live_started_at};
                  let sourceHeight = {source_height};
                  let sourceFps = {source_fps} || 30;
                  let ingestSource = {ingest_source_json};
                  let durationTimer = null;

                  const pageOpenedAtSec = Math.floor(Date.now() / 1000);
                  let ws = null;
                  let pc = null;
                  let flvPlayer = null;
                  let hlsHandle = null;
                  let usingWebRtc = false;
                  let activeRoute = '';
                  let mediaSource = null;
                  let objectUrl = null;
                  let statusTimer = null;
                  let waitTimer = null;
                  let webrtcFallbackTimer = null;
                  let reconnectTimer = null;
                  let disposed = false;
                  let liveEnded = false;
                  let fetchAbortCtrl = null;
                  let cancelPendingIce = null;
                  let gotMediaChunk = false;

                  function getFetchSignal() {{
                    if (!fetchAbortCtrl) fetchAbortCtrl = new AbortController();
                    return fetchAbortCtrl.signal;
                  }}
                  let gotPlayableMedia = false;
                  let sourceBuffer = null;
                  let queue = [];
                  let streamGen = 0;
                  let reconnecting = false;
                  let streamHasAudio = true;
                  let originRelayPort = 30087;
                  let lastNet = null;
                  const seenChatIds = new Set();

                  // ---------- 弹幕偏好与滚动引擎 ----------
                  function readPref(key, fallback) {{
                    try {{
                      const v = localStorage.getItem(key);
                      return v === null ? fallback : v;
                    }} catch (_) {{
                      return fallback;
                    }}
                  }}
                  function writePref(key, val) {{
                    try {{ localStorage.setItem(key, String(val)); }} catch (_) {{}}
                  }}

                  let dmEnabled = readPref('sanctuary_dm_enabled', '1') !== '0';
                  let dmOpacity = Math.min(1, Math.max(0.2, (parseInt(readPref('sanctuary_dm_opacity', '90'), 10) || 90) / 100));
                  let dmArea = [25, 50, 75, 100].includes(parseInt(readPref('sanctuary_dm_area', '50'), 10))
                    ? parseInt(readPref('sanctuary_dm_area', '50'), 10)
                    : 50;
                  let dmColor = /^#[0-9a-fA-F]{{6}}$/.test(readPref('sanctuary_dm_color', '#ffffff'))
                    ? readPref('sanctuary_dm_color', '#ffffff').toLowerCase()
                    : '#ffffff';
                  const laneBusyUntil = [];

                  function clearDanmaku() {{
                    if (danmakuLayer) danmakuLayer.innerHTML = '';
                    laneBusyUntil.length = 0;
                  }}

                  function syncDanmakuUi() {{
                    if (danmakuLayer) {{
                      danmakuLayer.classList.toggle('is-hidden', !dmEnabled);
                      danmakuLayer.style.opacity = String(dmOpacity);
                    }}
                    if (dmToggleBtn) {{
                      dmToggleBtn.classList.toggle('is-on', dmEnabled);
                      dmToggleBtn.setAttribute('aria-checked', dmEnabled ? 'true' : 'false');
                      dmToggleBtn.title = dmEnabled ? '隐藏弹幕' : '开启弹幕';
                    }}
                    if (dmSettingsBtn) {{
                      dmSettingsBtn.classList.toggle('is-dm-off', !dmEnabled);
                    }}
                    const pct = Math.round(dmOpacity * 100);
                    if (dmOpacityRange) dmOpacityRange.value = String(pct);
                    if (dmOpacityVal) dmOpacityVal.textContent = pct + '%';
                    if (dmAreaGrid) {{
                      dmAreaGrid.querySelectorAll('.live-area-btn').forEach((btn) => {{
                        btn.classList.toggle('is-active', parseInt(btn.dataset.area || '50', 10) === dmArea);
                      }});
                    }}
                    if (dmColorDot) dmColorDot.style.background = dmColor;
                    if (dmColorPreviewDot) dmColorPreviewDot.style.background = dmColor;
                    if (dmCustomChip) dmCustomChip.style.background = dmColor;
                    if (dmColorHex) dmColorHex.textContent = dmColor.toUpperCase();
                    if (dmColorGrid) {{
                      dmColorGrid.querySelectorAll('.live-m3-swatch').forEach((btn) => {{
                        btn.classList.toggle('is-active', (btn.dataset.color || '').toLowerCase() === dmColor);
                      }});
                    }}
                    const hsl = hexToHsl(dmColor);
                    if (dmHueSlider && dmHueVal) {{
                      dmHueSlider.value = String(hsl.h);
                      dmHueVal.textContent = hsl.h + '°';
                    }}
                    if (dmLightSlider && dmLightVal) {{
                      const clampedL = Math.max(40, Math.min(100, hsl.l));
                      dmLightSlider.value = String(clampedL);
                      dmLightVal.textContent = clampedL + '%';
                      dmLightSlider.style.background = 'linear-gradient(90deg, hsl(' + hsl.h + ', 88%, 40%), hsl(' + hsl.h + ', 88%, 70%), #ffffff)';
                    }}
                    syncM3ColorPickerUi();
                  }}

                  let m3CpMode = 'rgb';
                  let m3CpHsv = hexToHsv(dmColor);

                  function hexToRgb(hex) {{
                    const clean = (hex || '#ffffff').replace('#', '');
                    return {{
                      r: parseInt(clean.slice(0, 2), 16) || 0,
                      g: parseInt(clean.slice(2, 4), 16) || 0,
                      b: parseInt(clean.slice(4, 6), 16) || 0
                    }};
                  }}

                  function rgbToHex(r, g, b) {{
                    const clamp = (v) => Math.max(0, Math.min(255, Math.round(v) || 0));
                    return '#' + [clamp(r), clamp(g), clamp(b)].map((v) => v.toString(16).padStart(2, '0')).join('');
                  }}

                  function hexToHsv(hex, prevH) {{
                    const {{ r, g, b }} = hexToRgb(hex);
                    const rn = r / 255, gn = g / 255, bn = b / 255;
                    const max = Math.max(rn, gn, bn), min = Math.min(rn, gn, bn);
                    const d = max - min;
                    let h = typeof prevH === 'number' ? prevH : 0;
                    if (d !== 0) {{
                      if (max === rn) h = ((gn - bn) / d + (gn < bn ? 6 : 0)) * 60;
                      else if (max === gn) h = ((bn - rn) / d + 2) * 60;
                      else h = ((rn - gn) / d + 4) * 60;
                    }}
                    const s = max === 0 ? 0 : (d / max) * 100;
                    const v = max * 100;
                    return {{ h: Math.round(h) % 360, s: Math.round(s), v: Math.round(v) }};
                  }}

                  function hsvToHex(h, s, v) {{
                    const hn = ((h % 360) + 360) % 360;
                    const sn = Math.max(0, Math.min(100, s)) / 100;
                    const vn = Math.max(0, Math.min(100, v)) / 100;
                    const c = vn * sn;
                    const x = c * (1 - Math.abs(((hn / 60) % 2) - 1));
                    const m = vn - c;
                    let r = 0, g = 0, b = 0;
                    if (hn < 60) {{ r = c; g = x; }}
                    else if (hn < 120) {{ r = x; g = c; }}
                    else if (hn < 180) {{ g = c; b = x; }}
                    else if (hn < 240) {{ g = x; b = c; }}
                    else if (hn < 300) {{ r = x; b = c; }}
                    else {{ r = c; b = x; }}
                    return rgbToHex((r + m) * 255, (g + m) * 255, (b + m) * 255);
                  }}

                  function syncM3ColorPickerUi(preserveHsv) {{
                    if (!preserveHsv) {{ m3CpHsv = hexToHsv(dmColor, m3CpHsv ? m3CpHsv.h : 0); }}
                    const h = m3CpHsv.h, s = m3CpHsv.s, v = m3CpHsv.v;
                    if (m3CpSvBoard) m3CpSvBoard.style.backgroundColor = 'hsl(' + h + ', 100%, 50%)';
                    if (m3CpSvThumb) {{
                      m3CpSvThumb.style.left = s + '%';
                      m3CpSvThumb.style.top = (100 - v) + '%';
                    }}
                    if (m3CpSwatchRing) m3CpSwatchRing.style.background = dmColor;
                    if (m3CpHueThumb) {{
                      m3CpHueThumb.style.left = (h / 360 * 100) + '%';
                    }}
                    if (m3CpHueTrack) m3CpHueTrack.setAttribute('aria-valuenow', String(h));
                    if (!m3CpFields || !m3CpIn0) return;
                    const activeEl = document.activeElement;
                    if (m3CpMode === 'hex') {{
                      m3CpFields.classList.add('is-hex');
                      if (m3CpWrap1) m3CpWrap1.style.display = 'none';
                      if (m3CpWrap2) m3CpWrap2.style.display = 'none';
                      m3CpIn0.maxLength = 7;
                      m3CpIn0.inputMode = 'text';
                      if (activeEl !== m3CpIn0) m3CpIn0.value = dmColor.toUpperCase();
                      if (m3CpLbl0) m3CpLbl0.textContent = 'HEX';
                    }} else if (m3CpMode === 'hsl') {{
                      m3CpFields.classList.remove('is-hex');
                      if (m3CpWrap1) m3CpWrap1.style.display = '';
                      if (m3CpWrap2) m3CpWrap2.style.display = '';
                      const hsl = hexToHsl(dmColor);
                      m3CpIn0.maxLength = 3;
                      m3CpIn0.inputMode = 'numeric';
                      if (activeEl !== m3CpIn0) m3CpIn0.value = String(hsl.h);
                      if (activeEl !== m3CpIn1) m3CpIn1.value = String(hsl.s);
                      if (activeEl !== m3CpIn2) m3CpIn2.value = String(hsl.l);
                      if (m3CpLbl0) m3CpLbl0.textContent = 'H';
                      if (m3CpLbl1) m3CpLbl1.textContent = 'S';
                      if (m3CpLbl2) m3CpLbl2.textContent = 'L';
                    }} else {{
                      m3CpFields.classList.remove('is-hex');
                      if (m3CpWrap1) m3CpWrap1.style.display = '';
                      if (m3CpWrap2) m3CpWrap2.style.display = '';
                      const rgb = hexToRgb(dmColor);
                      m3CpIn0.maxLength = 3;
                      m3CpIn0.inputMode = 'numeric';
                      if (activeEl !== m3CpIn0) m3CpIn0.value = String(rgb.r);
                      if (activeEl !== m3CpIn1) m3CpIn1.value = String(rgb.g);
                      if (activeEl !== m3CpIn2) m3CpIn2.value = String(rgb.b);
                      if (m3CpLbl0) m3CpLbl0.textContent = 'R';
                      if (m3CpLbl1) m3CpLbl1.textContent = 'G';
                      if (m3CpLbl2) m3CpLbl2.textContent = 'B';
                    }}
                  }}

                  function hexToHsl(hex) {{
                    const clean = (hex || '#ffffff').replace('#', '');
                    const r = parseInt(clean.slice(0, 2), 16) / 255;
                    const g = parseInt(clean.slice(2, 4), 16) / 255;
                    const b = parseInt(clean.slice(4, 6), 16) / 255;
                    const max = Math.max(r, g, b), min = Math.min(r, g, b);
                    let h = 0, s = 0, l = (max + min) / 2;
                    if (max !== min) {{
                      const d = max - min;
                      s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
                      switch (max) {{
                        case r: h = ((g - b) / d + (g < b ? 6 : 0)) * 60; break;
                        case g: h = ((b - r) / d + 2) * 60; break;
                        case b: h = ((r - g) / d + 4) * 60; break;
                      }}
                    }}
                    return {{ h: Math.round(h), s: Math.round(s * 100), l: Math.round(l * 100) }};
                  }}

                  function hslToHex(h, s, l) {{
                    const sn = s / 100, ln = l / 100;
                    const c = (1 - Math.abs(2 * ln - 1)) * sn;
                    const x = c * (1 - Math.abs(((h / 60) % 2) - 1));
                    const m = ln - c / 2;
                    let r = 0, g = 0, b = 0;
                    if (h < 60) {{ r = c; g = x; }}
                    else if (h < 120) {{ r = x; g = c; }}
                    else if (h < 180) {{ g = c; b = x; }}
                    else if (h < 240) {{ g = x; b = c; }}
                    else if (h < 300) {{ r = x; b = c; }}
                    else {{ r = c; b = x; }}
                    const toHex = (v) => Math.round((v + m) * 255).toString(16).padStart(2, '0');
                    return '#' + toHex(r) + toHex(g) + toHex(b);
                  }}

                  function emitDanmaku(text, color) {{
                    if (!dmEnabled || !danmakuLayer || !stage || !text) return;
                    const stageW = stage.clientWidth || 640;
                    const stageH = stage.clientHeight || 360;
                    const laneH = Math.max(26, Math.round(stageH * 0.08));
                    const maxHeight = Math.max(laneH, Math.floor((stageH * dmArea) / 100));
                    const laneCount = Math.max(1, Math.floor(maxHeight / laneH));
                    const now = performance.now();

                    let chosenLane = 0;
                    let bestFreeAt = Infinity;
                    for (let i = 0; i < laneCount; i++) {{
                      const freeAt = laneBusyUntil[i] || 0;
                      if (freeAt <= now) {{
                        chosenLane = i;
                        bestFreeAt = freeAt;
                        break;
                      }}
                      if (freeAt < bestFreeAt) {{
                        bestFreeAt = freeAt;
                        chosenLane = i;
                      }}
                    }}

                    const item = document.createElement('span');
                    item.className = 'live-danmaku-item';
                    item.textContent = text;
                    const validColor = color && /^#([0-9a-fA-F]{{3}}|[0-9a-fA-F]{{6}})$/.test(color) ? color : '#ffffff';
                    item.style.color = validColor;
                    item.style.top = (62 + chosenLane * laneH) + 'px';
                    danmakuLayer.appendChild(item);

                    const itemW = item.offsetWidth || 120;
                    const totalDist = stageW + itemW + 32;
                    const durationSec = Math.max(5.8, Math.min(10.5, totalDist / 135));
                    const enterClearMs = ((itemW + 48) / totalDist) * durationSec * 1000;
                    laneBusyUntil[chosenLane] = now + enterClearMs;

                    item.style.transform = 'translate3d(0, 0, 0)';
                    item.style.transition = 'transform ' + durationSec.toFixed(2) + 's linear';
                    requestAnimationFrame(() => {{
                      if (disposed || !item.isConnected) return;
                      item.style.transform = 'translate3d(-' + totalDist + 'px, 0, 0)';
                    }});

                    const removeTimer = setTimeout(() => {{
                      if (item.isConnected) item.remove();
                    }}, Math.ceil(durationSec * 1000) + 250);
                    item.addEventListener('transitionend', () => {{
                      clearTimeout(removeTimer);
                      if (item.isConnected) item.remove();
                    }}, {{ once: true }});
                  }}

                  function closePopovers(except) {{
                    if (dmSettingsPopover && except !== dmSettingsPopover) {{
                      dmSettingsPopover.classList.remove('is-open');
                      if (dmSettingsBtn) dmSettingsBtn.classList.remove('is-active');
                    }}
                    if (dmColorPopover && except !== dmColorPopover) {{
                      dmColorPopover.classList.remove('is-open');
                      if (dmColorBtn) dmColorBtn.classList.remove('is-active');
                    }}
                    if (emojiPopover && except !== emojiPopover) {{
                      emojiPopover.classList.remove('is-open');
                      if (emojiBtn) emojiBtn.classList.remove('is-active');
                    }}
                  }}

                  if (dmSettingsBtn && dmSettingsPopover) {{
                    dmSettingsBtn.addEventListener('click', (e) => {{
                      e.stopPropagation();
                      const open = !dmSettingsPopover.classList.contains('is-open');
                      closePopovers(open ? dmSettingsPopover : null);
                      dmSettingsPopover.classList.toggle('is-open', open);
                      dmSettingsBtn.classList.toggle('is-active', open);
                    }});
                    dmSettingsPopover.addEventListener('click', (e) => e.stopPropagation());
                  }}

                  if (dmColorBtn && dmColorPopover) {{
                    dmColorBtn.addEventListener('click', (e) => {{
                      e.stopPropagation();
                      const open = !dmColorPopover.classList.contains('is-open');
                      closePopovers(open ? dmColorPopover : null);
                      dmColorPopover.classList.toggle('is-open', open);
                      dmColorBtn.classList.toggle('is-active', open);
                    }});
                    dmColorPopover.addEventListener('click', (e) => e.stopPropagation());
                  }}

                  const insertLiveEmoji = (emo) => {{
                    if (!chatInput || chatInput.disabled) return;
                    const start = typeof chatInput.selectionStart === 'number' ? chatInput.selectionStart : chatInput.value.length;
                    const end = typeof chatInput.selectionEnd === 'number' ? chatInput.selectionEnd : chatInput.value.length;
                    const nextVal = chatInput.value.slice(0, start) + emo + chatInput.value.slice(end);
                    chatInput.value = nextVal.slice(0, 300);
                    const pos = Math.min(chatInput.value.length, start + emo.length);
                    chatInput.focus();
                    try {{ chatInput.setSelectionRange(pos, pos); }} catch (_) {{}}
                  }};
                  const mountLiveEmojiPicker = () => {{
                    if (emojiPopover && window.SanctuaryEmoji && typeof window.SanctuaryEmoji.mountPicker === 'function') {{
                      window.SanctuaryEmoji.mountPicker(emojiPopover, insertLiveEmoji);
                    }}
                  }};
                  if (window.SanctuaryEmoji) mountLiveEmojiPicker();
                  else window.addEventListener('DOMContentLoaded', mountLiveEmojiPicker, {{ once: true }});

                  if (emojiBtn && emojiPopover) {{
                    emojiBtn.addEventListener('click', (e) => {{
                      e.stopPropagation();
                      mountLiveEmojiPicker();
                      const open = !emojiPopover.classList.contains('is-open');
                      closePopovers(open ? emojiPopover : null);
                      emojiPopover.classList.toggle('is-open', open);
                      emojiBtn.classList.toggle('is-active', open);
                    }});
                    emojiPopover.addEventListener('click', (e) => e.stopPropagation());
                  }}

                  if (dmOpacityRange) {{
                    dmOpacityRange.addEventListener('input', () => {{
                      const pct = Math.min(100, Math.max(20, parseInt(dmOpacityRange.value, 10) || 90));
                      dmOpacity = pct / 100;
                      writePref('sanctuary_dm_opacity', pct);
                      syncDanmakuUi();
                    }});
                  }}

                  if (dmAreaGrid) {{
                    dmAreaGrid.addEventListener('click', (e) => {{
                      const btn = e.target.closest('.live-area-btn');
                      if (!btn) return;
                      const area = parseInt(btn.dataset.area || '50', 10);
                      if ([25, 50, 75, 100].includes(area)) {{
                        dmArea = area;
                        writePref('sanctuary_dm_area', area);
                        syncDanmakuUi();
                      }}
                    }});
                  }}

                  if (dmColorGrid) {{
                    dmColorGrid.addEventListener('click', (e) => {{
                      const btn = e.target.closest('.live-m3-swatch');
                      if (!btn || !btn.dataset.color) return;
                      dmColor = btn.dataset.color.toLowerCase();
                      writePref('sanctuary_dm_color', dmColor);
                      syncDanmakuUi();
                    }});
                  }}

                  const applySliderColor = () => {{
                    const h = parseInt((dmHueSlider && dmHueSlider.value) || '0', 10) || 0;
                    const l = parseInt((dmLightSlider && dmLightSlider.value) || '68', 10) || 68;
                    dmColor = l >= 99 ? '#ffffff' : hslToHex(h, 88, l);
                    writePref('sanctuary_dm_color', dmColor);
                    syncDanmakuUi();
                  }};
                  const setColorDragging = (active) => {{
                    document.documentElement.classList.toggle('is-color-dragging', !!active);
                  }};
                  const stopColorDragging = () => setColorDragging(false);
                  window.addEventListener('pointerup', stopColorDragging);
                  window.addEventListener('pointercancel', stopColorDragging);
                  window.addEventListener('blur', stopColorDragging);

                  if (dmHueSlider) {{
                    dmHueSlider.addEventListener('pointerdown', () => setColorDragging(true));
                    dmHueSlider.addEventListener('input', () => {{
                      if (dmLightSlider && parseInt(dmLightSlider.value, 10) >= 98) {{
                        dmLightSlider.value = '68';
                      }}
                      applySliderColor();
                    }});
                  }}
                  if (dmLightSlider) {{
                    dmLightSlider.addEventListener('pointerdown', () => setColorDragging(true));
                    dmLightSlider.addEventListener('input', applySliderColor);
                  }}

                  if (dmCustomToggle && dmM3PickerPanel) {{
                    dmCustomToggle.addEventListener('click', (e) => {{
                      e.stopPropagation();
                      const willOpen = !dmM3PickerPanel.classList.contains('is-open');
                      dmM3PickerPanel.classList.toggle('is-open', willOpen);
                      dmCustomToggle.classList.toggle('is-expanded', willOpen);
                      dmCustomToggle.setAttribute('aria-expanded', willOpen ? 'true' : 'false');
                      if (willOpen) syncM3ColorPickerUi();
                    }});
                  }}

                  const commitM3PickerHsv = () => {{
                    dmColor = hsvToHex(m3CpHsv.h, m3CpHsv.s, m3CpHsv.v);
                    writePref('sanctuary_dm_color', dmColor);
                    if (dmColorDot) dmColorDot.style.background = dmColor;
                    if (dmColorPreviewDot) dmColorPreviewDot.style.background = dmColor;
                    if (dmCustomChip) dmCustomChip.style.background = dmColor;
                    if (dmColorHex) dmColorHex.textContent = dmColor.toUpperCase();
                    if (dmColorGrid) {{
                      dmColorGrid.querySelectorAll('.live-m3-swatch').forEach((btn) => {{
                        btn.classList.toggle('is-active', (btn.dataset.color || '').toLowerCase() === dmColor);
                      }});
                    }}
                    const hsl = hexToHsl(dmColor);
                    if (dmHueSlider && dmHueVal) {{
                      dmHueSlider.value = String(m3CpHsv.h);
                      dmHueVal.textContent = m3CpHsv.h + '°';
                    }}
                    if (dmLightSlider && dmLightVal) {{
                      const clampedL = Math.max(40, Math.min(100, hsl.l));
                      dmLightSlider.value = String(clampedL);
                      dmLightVal.textContent = clampedL + '%';
                      dmLightSlider.style.background = 'linear-gradient(90deg, hsl(' + m3CpHsv.h + ', 88%, 40%), hsl(' + m3CpHsv.h + ', 88%, 70%), #ffffff)';
                    }}
                    syncM3ColorPickerUi(true);
                  }};

                  if (m3CpSvBoard) {{
                    const pickSvAt = (ev) => {{
                      const rect = m3CpSvBoard.getBoundingClientRect();
                      if (!rect.width || !rect.height) return;
                      const x = Math.max(0, Math.min(1, (ev.clientX - rect.left) / rect.width));
                      const y = Math.max(0, Math.min(1, (ev.clientY - rect.top) / rect.height));
                      m3CpHsv.s = Math.round(x * 100);
                      m3CpHsv.v = Math.round((1 - y) * 100);
                      commitM3PickerHsv();
                    }};
                    m3CpSvBoard.addEventListener('pointerdown', (ev) => {{
                      ev.preventDefault();
                      ev.stopPropagation();
                      setColorDragging(true);
                      try {{ m3CpSvBoard.setPointerCapture(ev.pointerId); }} catch (_) {{}}
                      pickSvAt(ev);
                    }});
                    m3CpSvBoard.addEventListener('pointermove', (ev) => {{
                      if (ev.buttons === 0 && !m3CpSvBoard.hasPointerCapture(ev.pointerId)) return;
                      ev.preventDefault();
                      pickSvAt(ev);
                    }});
                    m3CpSvBoard.addEventListener('pointerup', (ev) => {{
                      setColorDragging(false);
                      try {{ if (m3CpSvBoard.hasPointerCapture(ev.pointerId)) m3CpSvBoard.releasePointerCapture(ev.pointerId); }} catch (_) {{}}
                    }});
                    m3CpSvBoard.addEventListener('pointercancel', stopColorDragging);
                  }}

                  if (m3CpHueTrack) {{
                    const pickHueAt = (ev) => {{
                      const rect = m3CpHueTrack.getBoundingClientRect();
                      if (!rect.width) return;
                      const x = Math.max(0, Math.min(1, (ev.clientX - rect.left) / rect.width));
                      m3CpHsv.h = Math.round(x * 360) % 360;
                      commitM3PickerHsv();
                    }};
                    m3CpHueTrack.addEventListener('pointerdown', (ev) => {{
                      ev.preventDefault();
                      ev.stopPropagation();
                      setColorDragging(true);
                      try {{ m3CpHueTrack.setPointerCapture(ev.pointerId); }} catch (_) {{}}
                      pickHueAt(ev);
                    }});
                    m3CpHueTrack.addEventListener('pointermove', (ev) => {{
                      if (ev.buttons === 0 && !m3CpHueTrack.hasPointerCapture(ev.pointerId)) return;
                      ev.preventDefault();
                      pickHueAt(ev);
                    }});
                    m3CpHueTrack.addEventListener('pointerup', (ev) => {{
                      setColorDragging(false);
                      try {{ if (m3CpHueTrack.hasPointerCapture(ev.pointerId)) m3CpHueTrack.releasePointerCapture(ev.pointerId); }} catch (_) {{}}
                    }});
                    m3CpHueTrack.addEventListener('pointercancel', stopColorDragging);
                  }}

                  if (m3CpEyeDropper && typeof window.EyeDropper === 'function') {{
                    m3CpEyeDropper.style.display = 'inline-flex';
                    m3CpEyeDropper.addEventListener('click', async (ev) => {{
                      ev.stopPropagation();
                      try {{
                        const picker = new window.EyeDropper();
                        const res = await picker.open();
                        if (res && /^#[0-9a-fA-F]{{6}}$/.test(res.sRGBHex)) {{
                          dmColor = res.sRGBHex.toLowerCase();
                          writePref('sanctuary_dm_color', dmColor);
                          syncDanmakuUi();
                        }}
                      }} catch (_) {{}}
                    }});
                  }}

                  if (m3CpModeBtn) {{
                    m3CpModeBtn.addEventListener('click', (ev) => {{
                      ev.stopPropagation();
                      m3CpMode = m3CpMode === 'rgb' ? 'hex' : (m3CpMode === 'hex' ? 'hsl' : 'rgb');
                      syncM3ColorPickerUi(true);
                    }});
                  }}

                  const onM3CpInput = () => {{
                    if (m3CpMode === 'hex') {{
                      let raw = (m3CpIn0.value || '').trim();
                      if (!raw.startsWith('#')) raw = '#' + raw;
                      if (/^#[0-9a-fA-F]{{6}}$/.test(raw)) {{
                        dmColor = raw.toLowerCase();
                        writePref('sanctuary_dm_color', dmColor);
                        syncDanmakuUi();
                      }}
                    }} else if (m3CpMode === 'hsl') {{
                      const h = Math.max(0, Math.min(360, parseInt(m3CpIn0.value, 10) || 0));
                      const s = Math.max(0, Math.min(100, parseInt(m3CpIn1.value, 10) || 0));
                      const l = Math.max(0, Math.min(100, parseInt(m3CpIn2.value, 10) || 0));
                      dmColor = hslToHex(h, s, l);
                      writePref('sanctuary_dm_color', dmColor);
                      syncDanmakuUi();
                    }} else {{
                      const r = Math.max(0, Math.min(255, parseInt(m3CpIn0.value, 10) || 0));
                      const g = Math.max(0, Math.min(255, parseInt(m3CpIn1.value, 10) || 0));
                      const b = Math.max(0, Math.min(255, parseInt(m3CpIn2.value, 10) || 0));
                      dmColor = rgbToHex(r, g, b);
                      writePref('sanctuary_dm_color', dmColor);
                      syncDanmakuUi();
                    }}
                  }};
                  [m3CpIn0, m3CpIn1, m3CpIn2].forEach((inp) => {{
                    if (!inp) return;
                    inp.addEventListener('input', onM3CpInput);
                    inp.addEventListener('blur', () => syncM3ColorPickerUi(true));
                  }});

                  if (dmToggleBtn) {{
                    dmToggleBtn.addEventListener('click', (e) => {{
                      e.preventDefault();
                      e.stopPropagation();
                      dmEnabled = !dmEnabled;
                      writePref('sanctuary_dm_enabled', dmEnabled ? '1' : '0');
                      if (!dmEnabled) clearDanmaku();
                      syncDanmakuUi();
                    }});
                  }}

                  const onDocClick = () => {{
                    closePopovers(null);
                    if (volControl) volControl.classList.remove('is-open');
                  }};
                  document.addEventListener('click', onDocClick);
                  syncDanmakuUi();

                  // ---------- 简介编辑（仅博主） ----------
                  if (descEditBtn && descEditForm && descEditInput && descEl) {{
                    const closeDescEdit = () => {{
                      descEditForm.classList.remove('is-open');
                      descEl.style.display = '';
                      descEditBtn.style.display = '';
                    }};
                    descEditBtn.addEventListener('click', () => {{
                      descEditInput.value = descEl.textContent || '';
                      descEl.style.display = 'none';
                      descEditBtn.style.display = 'none';
                      descEditForm.classList.add('is-open');
                      descEditInput.focus();
                      descEditInput.select();
                    }});
                    if (descCancelBtn) {{
                      descCancelBtn.addEventListener('click', closeDescEdit);
                    }}
                    descEditForm.addEventListener('submit', async (e) => {{
                      e.preventDefault();
                      const nextDesc = descEditInput.value.trim();
                      try {{
                        const r = await fetch('/api/live/description', {{
                          method: 'POST',
                          headers: {{ 'Content-Type': 'application/json' }},
                          body: JSON.stringify({{ description: nextDesc }}),
                          signal: getFetchSignal()
                        }});
                        if (r.ok) {{
                          const j = await r.json();
                          const shown = (j && typeof j.description === 'string' ? j.description.trim() : nextDesc);
                          descEl.textContent = shown;
                          descEl.title = shown;
                          descEl.style.display = shown ? '' : 'none';
                        }}
                      }} catch (_) {{}}
                      closeDescEdit();
                    }});
                  }}

                  // ---------- 左下角：播放/暂停、同步、直播时长 (mm:ss) ----------
                  function syncPlayPauseUi() {{
                    if (!playPauseBtn || !video) return;
                    const paused = !!video.paused;
                    playPauseBtn.innerHTML = paused ? SVG_PLAY : SVG_PAUSE;
                    playPauseBtn.setAttribute('aria-label', paused ? '播放' : '暂停');
                    playPauseBtn.title = paused ? '播放' : '暂停';
                  }}

                  if (playPauseBtn && video) {{
                    playPauseBtn.addEventListener('click', (e) => {{
                      e.stopPropagation();
                      if (video.paused) {{ video.play().catch(() => {{}}); }}
                      else {{ video.pause(); }}
                      syncPlayPauseUi();
                    }});
                    video.addEventListener('play', syncPlayPauseUi);
                    video.addEventListener('pause', syncPlayPauseUi);
                    syncPlayPauseUi();
                  }}

                  if (syncBtn && video) {{
                    syncBtn.addEventListener('click', (e) => {{
                      e.stopPropagation();
                      if (liveEnded) return;
                      const icon = syncBtn.querySelector('svg');
                      if (icon) {{
                        icon.classList.add('live-spin-svg');
                        setTimeout(() => icon.classList.remove('live-spin-svg'), 650);
                      }}
                      video.playbackRate = 1.0;
                      connectStream();
                    }});
                  }}

                  function updateLiveDuration() {{
                    if (!durationEl) return;
                    const nowSec = Math.floor(Date.now() / 1000);
                    const elapsed = Math.max(0, liveStartedAt > 0 ? (nowSec - liveStartedAt) : 0);
                    const mm = String(Math.floor(elapsed / 60)).padStart(2, '0');
                    const ss = String(elapsed % 60).padStart(2, '0');
                    durationEl.textContent = mm + ':' + ss;
                  }}
                  updateLiveDuration();
                  durationTimer = setInterval(() => {{
                    if (!disposed && !liveEnded) updateLiveDuration();
                  }}, 1000);

                  // ---------- 音量控制（位于画中画按钮左侧） ----------
                  let lastNonZeroVol = Math.min(1, Math.max(0.1, (parseInt(readPref('sanctuary_live_vol', '80'), 10) || 80) / 100));

                  function syncVolumeUi() {{
                    if (!volBtn || !video) return;
                    if (!streamHasAudio) {{
                      volBtn.innerHTML = SVG_VOL_OFF;
                      volBtn.disabled = true;
                      volBtn.setAttribute('aria-label', '无音轨');
                      volBtn.title = '无音轨';
                      if (volSlider) {{ volSlider.value = '0'; volSlider.disabled = true; }}
                      return;
                    }}
                    volBtn.disabled = false;
                    if (volSlider) volSlider.disabled = false;
                    const effective = video.muted ? 0 : Math.round((video.volume || 0) * 100);
                    if (volSlider) volSlider.value = String(effective);
                    if (effective === 0) {{
                      volBtn.innerHTML = SVG_VOL_OFF;
                      volBtn.setAttribute('aria-label', '开启声音');
                      volBtn.title = '开启声音';
                    }} else if (effective <= 50) {{
                      volBtn.innerHTML = SVG_VOL_LOW;
                      volBtn.setAttribute('aria-label', '静音');
                      volBtn.title = '静音';
                    }} else {{
                      volBtn.innerHTML = SVG_VOL_HIGH;
                      volBtn.setAttribute('aria-label', '静音');
                      volBtn.title = '静音';
                    }}
                  }}

                  function toggleMute() {{
                    if (!video || !streamHasAudio) return;
                    if (video.muted || video.volume === 0) {{
                      video.muted = false;
                      video.volume = lastNonZeroVol || 0.8;
                    }} else {{
                      lastNonZeroVol = video.volume || lastNonZeroVol;
                      video.muted = true;
                    }}
                    video.play().catch(() => {{}});
                    syncVolumeUi();
                  }}

                  if (volBtn) {{
                    volBtn.addEventListener('click', (e) => {{
                      e.stopPropagation();
                      toggleMute();
                    }});
                  }}
                  if (volSlider && video) {{
                    volSlider.addEventListener('click', (e) => e.stopPropagation());
                    volSlider.addEventListener('input', (e) => {{
                      e.stopPropagation();
                      const val = Math.min(100, Math.max(0, parseInt(volSlider.value, 10) || 0));
                      if (val === 0) {{
                        video.muted = true;
                        video.volume = 0;
                      }} else {{
                        const v = val / 100;
                        lastNonZeroVol = v;
                        writePref('sanctuary_live_vol', val);
                        video.muted = false;
                        video.volume = v;
                        video.play().catch(() => {{}});
                      }}
                      syncVolumeUi();
                    }});
                  }}
                  if (volControl) {{
                    volControl.addEventListener('click', (e) => e.stopPropagation());
                  }}

                  function renderNetInfo(net) {{
                    if (!net) return;
                    lastNet = net;
                    if (net.origin_relay_port) originRelayPort = net.origin_relay_port;
                    console.debug('[live:net]', activeRoute || 'init', net);
                  }}

                  function setStatus(state, debugDetail) {{
                    if (debugDetail) console.debug('[live:status]', state, debugDetail);
                    if (!statusEl) return;
                    if (state === 'live') {{
                      statusEl.style.display = 'none';
                      statusEl.innerHTML = '';
                    }} else if (state === 'ended') {{
                      statusEl.style.display = 'inline-flex';
                      statusEl.innerHTML = SVG_OFFLINE;
                      statusEl.setAttribute('aria-label', '已结束');
                      statusEl.title = '已结束';
                    }} else {{
                      statusEl.style.display = 'inline-flex';
                      statusEl.innerHTML = SVG_SPIN;
                      statusEl.setAttribute('aria-label', '连接中');
                      statusEl.title = '连接中';
                    }}
                  }}

                  if (video) {{
                    video.addEventListener('click', () => toggleMute());
                    video.addEventListener('volumechange', () => syncVolumeUi());
                    video.addEventListener('loadeddata', () => {{
                      gotPlayableMedia = true;
                      if (webrtcFallbackTimer) {{ clearTimeout(webrtcFallbackTimer); webrtcFallbackTimer = null; }}
                    }});
                    video.addEventListener('playing', () => {{
                      gotPlayableMedia = true;
                      if (webrtcFallbackTimer) {{ clearTimeout(webrtcFallbackTimer); webrtcFallbackTimer = null; }}
                      if (!disposed) {{
                        setStatus('live', activeRoute || (usingWebRtc ? 'webrtc' : 'mse'));
                      }}
                    }});
                    video.addEventListener('error', () => {{
                      if (disposed || liveEnded || externalUrl || reconnecting) return;
                      const code = video.error ? video.error.code : '?';
                      const msg = video.error && video.error.message ? (' ' + video.error.message.slice(0, 48)) : '';
                      setStatus('loading', 'video error ' + code + msg);
                      scheduleReconnect();
                    }});
                  }}
                  syncVolumeUi();

                  if (pipBtn && video && document.pictureInPictureEnabled) {{
                    pipBtn.style.display = 'inline-flex';
                    pipBtn.addEventListener('click', async (e) => {{
                      e.stopPropagation();
                      try {{
                        if (document.pictureInPictureElement) {{
                          await document.exitPictureInPicture();
                        }} else {{
                          await video.requestPictureInPicture();
                        }}
                      }} catch (_) {{}}
                    }});
                  }}
                  function syncFullscreenUi() {{
                    if (!fullscreenBtn) return;
                    const isFs = !!(document.fullscreenElement || document.webkitFullscreenElement);
                    fullscreenBtn.innerHTML = isFs ? SVG_FS_EXIT : SVG_FS_ENTER;
                    fullscreenBtn.setAttribute('aria-label', isFs ? '退出全屏' : '全屏');
                    fullscreenBtn.title = isFs ? '退出全屏' : '全屏';
                  }}
                  if (fullscreenBtn && stage) {{
                    document.addEventListener('fullscreenchange', syncFullscreenUi);
                    document.addEventListener('webkitfullscreenchange', syncFullscreenUi);
                    fullscreenBtn.addEventListener('click', async (e) => {{
                      e.stopPropagation();
                      try {{
                        if (document.fullscreenElement || document.webkitFullscreenElement) {{
                          if (document.exitFullscreen) await document.exitFullscreen();
                          else if (document.webkitExitFullscreen) document.webkitExitFullscreen();
                        }} else if (stage.requestFullscreen) {{
                          await stage.requestFullscreen();
                        }} else if (stage.webkitRequestFullscreen) {{
                          stage.webkitRequestFullscreen();
                        }} else if (video && video.webkitEnterFullscreen) {{
                          video.webkitEnterFullscreen();
                        }}
                      }} catch (_) {{}}
                    }});
                  }}

                  function appendSystemNotice(text) {{
                    if (!chatList || !chatMessages || !text) return;
                    const empty = document.getElementById('liveChatEmpty');
                    if (empty) empty.remove();
                    const row = document.createElement('div');
                    row.className = 'live-chat-row live-chat-system';
                    row.textContent = text;
                    chatMessages.appendChild(row);
                    while (chatMessages.children.length > 150) {{
                      chatMessages.removeChild(chatMessages.firstChild);
                    }}
                    chatList.scrollTop = chatList.scrollHeight;
                  }}

                  function handleMutedFeedback(data) {{
                    if (!data) return;
                    if (typeof data.muted_until === 'number' && data.muted_until > 0) {{
                      window.__USER_MUTED_UNTIL__ = data.muted_until;
                      if (typeof window.__syncMuteState === 'function') window.__syncMuteState();
                    }}
                    appendSystemNotice('系统：' + (data.error || '触发刷屏规则，您已被全站禁言 2 小时'));
                  }}

                  function appendChat(msg, allowOverlay) {{
                    if (!chatList || !chatMessages || !msg || !msg.content) return;
                    const key = msg.id
                      ? ('id:' + msg.id)
                      : ('ts:' + (msg.ts || 0) + '|' + (msg.username || '') + '|' + msg.content);
                    if (seenChatIds.has(key)) return;
                    seenChatIds.add(key);
                    if (seenChatIds.size > 300) {{
                      const first = seenChatIds.values().next().value;
                      seenChatIds.delete(first);
                    }}
                    const empty = document.getElementById('liveChatEmpty');
                    if (empty) empty.remove();
                    const row = document.createElement('div');
                    row.className = 'live-chat-row';
                    const u = document.createElement('span');
                    u.className = 'live-chat-user';
                    u.textContent = (msg.username || '匿名观众') + '：';
                    const c = document.createElement('span');
                    c.textContent = msg.content;
                    if (msg.color && /^#([0-9a-fA-F]{{3}}|[0-9a-fA-F]{{6}})$/.test(msg.color) && msg.color.toLowerCase() !== '#ffffff') {{
                      c.style.color = msg.color;
                    }}
                    row.appendChild(u);
                    row.appendChild(c);
                    chatMessages.appendChild(row);
                    while (chatMessages.children.length > 150) {{
                      chatMessages.removeChild(chatMessages.firstChild);
                    }}
                    chatList.scrollTop = chatList.scrollHeight;

                    const isFresh = !msg.ts || msg.ts >= pageOpenedAtSec - 2;
                    if (allowOverlay !== false && isFresh) {{
                      emitDanmaku(msg.content, msg.color);
                    }}
                  }}

                  function isInitHeader(bytes) {{
                    if (!bytes || bytes.length < 8) return false;
                    // fMP4: [size(4)][ftyp(4)]
                    if (bytes[4] === 0x66 && bytes[5] === 0x74 && bytes[6] === 0x79 && bytes[7] === 0x70) return true;
                    // WebM: [0x1A 0x45 0xDF 0xA3]
                    return bytes[0] === 0x1A && bytes[1] === 0x45 && bytes[2] === 0xDF && bytes[3] === 0xA3;
                  }}

                  function indexOfAscii(bytes, text) {{
                    if (!bytes || bytes.length < text.length) return -1;
                    for (let i = 0; i <= bytes.length - text.length; i++) {{
                      let ok = true;
                      for (let j = 0; j < text.length; j++) {{
                        if (bytes[i + j] !== text.charCodeAt(j)) {{ ok = false; break; }}
                      }}
                      if (ok) return i;
                    }}
                    return -1;
                  }}

                  function detectMimeFromInit(initBytes) {{
                    if (!window.MediaSource) return null;
                    const candidates = [];
                    const isMp4 = initBytes && initBytes.length >= 8
                      && initBytes[4] === 0x66 && initBytes[5] === 0x74
                      && initBytes[6] === 0x79 && initBytes[7] === 0x70;
                    if (isMp4) {{
                      const avccIdx = indexOfAscii(initBytes, 'avcC');
                      let avcCodec = null;
                      if (avccIdx !== -1 && avccIdx + 8 <= initBytes.length) {{
                        const p = initBytes[avccIdx + 5].toString(16).padStart(2, '0').toUpperCase();
                        const c = initBytes[avccIdx + 6].toString(16).padStart(2, '0').toUpperCase();
                        const l = initBytes[avccIdx + 7].toString(16).padStart(2, '0').toUpperCase();
                        avcCodec = 'avc1.' + p + c + l;
                      }} else if (indexOfAscii(initBytes, 'avc1') !== -1) {{
                        avcCodec = 'avc1.42C01F';
                      }}
                      const hasAac = indexOfAscii(initBytes, 'mp4a') !== -1;
                      if (avcCodec && hasAac) candidates.push('video/mp4; codecs="' + avcCodec + ', mp4a.40.2"');
                      else if (avcCodec) candidates.push('video/mp4; codecs="' + avcCodec + '"');
                      else if (hasAac) candidates.push('audio/mp4; codecs="mp4a.40.2"');
                      candidates.push(
                        'video/mp4; codecs="avc1.42C01F, mp4a.40.2"',
                        'video/mp4; codecs="avc1.42E01E, mp4a.40.2"',
                        'video/mp4; codecs="avc1.42C01F"',
                        'audio/mp4; codecs="mp4a.40.2"'
                      );
                    }} else {{
                      const hasVp8 = indexOfAscii(initBytes, 'V_VP8') !== -1;
                      const hasVp9 = indexOfAscii(initBytes, 'V_VP9') !== -1;
                      const hasOpus = indexOfAscii(initBytes, 'A_OPUS') !== -1;
                      if (hasVp8 && hasOpus) candidates.push('video/webm; codecs="vp8, opus"');
                      else if (hasVp9 && hasOpus) candidates.push('video/webm; codecs="vp9, opus"');
                      else if (hasVp8) candidates.push('video/webm; codecs="vp8"');
                      else if (hasVp9) candidates.push('video/webm; codecs="vp9"');
                      else if (hasOpus) candidates.push('audio/webm; codecs="opus"');
                      candidates.push(
                        'video/webm; codecs="vp8, opus"',
                        'video/webm; codecs="vp8"',
                        'audio/webm; codecs="opus"',
                        'video/webm'
                      );
                    }}
                    if (preferredMime) candidates.push(preferredMime);
                    return candidates.find((m) => MediaSource.isTypeSupported(m)) || null;
                  }}

                  function tearDownStream() {{
                    streamGen++;
                    usingWebRtc = false;
                    gotMediaChunk = false;
                    gotPlayableMedia = false;
                    if (fetchAbortCtrl) {{
                      try {{ fetchAbortCtrl.abort(); }} catch (_) {{}}
                      fetchAbortCtrl = null;
                    }}
                    if (waitTimer) {{ clearTimeout(waitTimer); waitTimer = null; }}
                    if (webrtcFallbackTimer) {{ clearTimeout(webrtcFallbackTimer); webrtcFallbackTimer = null; }}
                    if (cancelPendingIce) {{
                      const fn = cancelPendingIce;
                      cancelPendingIce = null;
                      try {{ fn(); }} catch (_) {{}}
                    }}
                    if (pc) {{
                      try {{
                        pc.ontrack = null;
                        pc.oniceconnectionstatechange = null;
                        pc.close();
                      }} catch (_) {{}}
                      pc = null;
                    }}
                    if (flvPlayer) {{
                      try {{ flvPlayer.destroy(); }} catch (_) {{}}
                      flvPlayer = null;
                    }}
                    if (hlsHandle) {{
                      try {{ hlsHandle.destroy(); }} catch (_) {{}}
                      hlsHandle = null;
                    }}
                    if (ws) {{
                      try {{ ws.onopen = null; ws.onmessage = null; ws.onclose = null; ws.close(); }} catch (_) {{}}
                      ws = null;
                    }}
                    if (mediaSource && mediaSource.readyState === 'open') {{
                      try {{ mediaSource.endOfStream(); }} catch (_) {{}}
                    }}
                    sourceBuffer = null;
                    mediaSource = null;
                    queue = [];
                    if (video) {{
                      try {{
                        video.pause();
                        video.srcObject = null;
                        video.removeAttribute('src');
                        video.load();
                      }} catch (_) {{}}
                    }}
                    if (objectUrl) {{
                      try {{ URL.revokeObjectURL(objectUrl); }} catch (_) {{}}
                      objectUrl = null;
                    }}
                  }}

                  function markLiveEnded() {{
                    if (liveEnded) return;
                    liveEnded = true;
                    if (statusTimer) {{ clearInterval(statusTimer); statusTimer = null; }}
                    if (durationTimer) {{ clearInterval(durationTimer); durationTimer = null; }}
                    if (reconnectTimer) {{ clearTimeout(reconnectTimer); reconnectTimer = null; }}
                    reconnecting = false;
                    clearDanmaku();
                    tearDownStream();
                    setStatus('ended', 'live_ended');
                  }}

                  function scheduleReconnect() {{
                    if (disposed || liveEnded || reconnectTimer) return;
                    reconnecting = true;
                    reconnectTimer = setTimeout(() => {{
                      reconnectTimer = null;
                      reconnecting = false;
                      if (!disposed && !liveEnded) connectStream();
                    }}, 2500);
                  }}

                  function flushQueue(gen) {{
                    if (disposed || reconnecting || gen !== streamGen) return;
                    if (!mediaSource || mediaSource.readyState !== 'open') return;
                    if (!sourceBuffer || sourceBuffer.updating || queue.length === 0) return;
                    const chunk = queue.shift();
                    try {{
                      sourceBuffer.appendBuffer(chunk);
                    }} catch (err) {{
                      if (err && err.name === 'QuotaExceededError') {{
                        queue.unshift(chunk);
                        try {{
                          if (video.buffered && video.buffered.length > 0) {{
                            const end = video.buffered.end(video.buffered.length - 1);
                            sourceBuffer.remove(0, Math.max(0, end - 6));
                            return;
                          }}
                        }} catch (_) {{}}
                      }}
                      const reason = err && err.name ? err.name : 'Error';
                      setStatus('loading', 'buffer error ' + reason);
                      scheduleReconnect();
                    }}
                  }}

                  function initMseWithHeader(gen, initBytes) {{
                    const chosenMime = detectMimeFromInit(initBytes);
                    if (!chosenMime) {{
                      setStatus('ended', 'unsupported mse mime');
                      return;
                    }}
                    streamHasAudio = chosenMime.includes('mp4a') || chosenMime.includes('opus');
                    syncVolumeUi();
                    const ms = new MediaSource();
                    mediaSource = ms;
                    objectUrl = URL.createObjectURL(ms);
                    video.src = objectUrl;
                    video.preservesPitch = true;
                    video.webkitPreservesPitch = true;
                    let jumpedInitial = false;
                    ms.addEventListener('sourceopen', () => {{
                      if (disposed || reconnecting || gen !== streamGen || ms.readyState !== 'open') return;
                      try {{
                        sourceBuffer = ms.addSourceBuffer(chosenMime);
                        sourceBuffer.addEventListener('error', () => {{
                          setTimeout(() => {{
                            if (!disposed && gen === streamGen && !reconnecting) {{
                              const detail = video && video.error
                                ? ('code ' + video.error.code + (video.error.message ? ' ' + video.error.message.slice(0, 42) : ''))
                                : 'SourceBuffer';
                              setStatus('loading', 'decode error ' + detail);
                              scheduleReconnect();
                            }}
                          }}, 80);
                        }});
                        sourceBuffer.addEventListener('updateend', () => {{
                          if (disposed || reconnecting || gen !== streamGen || !sourceBuffer) return;
                          if (!mediaSource || mediaSource.readyState !== 'open') return;
                          try {{
                            if (video.buffered && video.buffered.length > 0) {{
                              const last = video.buffered.length - 1;
                              const start = video.buffered.start(last);
                              const end = video.buffered.end(last);
                              const lag = end - video.currentTime;
                              if (!jumpedInitial) {{
                                if (end - start >= 0.08 || lag >= 0.08) {{
                                  jumpedInitial = true;
                                  video.currentTime = Math.max(start, end - 0.10);
                                  if (video.playbackRate !== 1.0) video.playbackRate = 1.0;
                                }}
                              }} else if (video.currentTime < start || lag > 0.90) {{
                                video.currentTime = Math.max(start, end - 0.12);
                                if (video.playbackRate !== 1.0) video.playbackRate = 1.0;
                              }} else if (lag > 0.32) {{
                                if (video.playbackRate !== 1.12) video.playbackRate = 1.12;
                              }} else if (lag > 0.18) {{
                                if (video.playbackRate !== 1.04) video.playbackRate = 1.04;
                              }} else if (lag <= 0.13 && video.playbackRate !== 1.0) {{
                                video.playbackRate = 1.0;
                              }}
                              if (video.paused && jumpedInitial) video.play().catch(() => {{}});
                              if (!sourceBuffer.updating && end - start > 15) {{
                                sourceBuffer.remove(0, end - 8);
                                return;
                              }}
                            }}
                          }} catch (_) {{}}
                          flushQueue(gen);
                        }});
                        flushQueue(gen);
                      }} catch (e) {{
                        setStatus('loading', 'init decoder failed ' + (e && e.name ? e.name : '?'));
                      }}
                    }});
                  }}

                  function openChatWs(gen) {{
                    const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
                    ws = new WebSocket(proto + '//' + location.host + '/ws/live?mode=chat');
                    ws.onmessage = (ev) => {{
                      if (disposed || liveEnded || gen !== streamGen) return;
                      if (typeof ev.data === 'string') {{
                        try {{
                          const parsed = JSON.parse(ev.data);
                          if (parsed && parsed.type === 'live_ended') {{
                            markLiveEnded();
                            return;
                          }}
                          if (parsed && parsed.type === 'muted') {{
                            handleMutedFeedback(parsed);
                            return;
                          }}
                          appendChat(parsed, true);
                        }} catch (_) {{}}
                      }}
                    }};
                    ws.onclose = () => {{
                      if (!disposed && !liveEnded && gen === streamGen && !reconnecting) {{
                        setTimeout(() => {{
                          if (!disposed && !liveEnded && gen === streamGen && (!ws || ws.readyState === WebSocket.CLOSED)) {{
                            openChatWs(gen);
                          }}
                        }}, 2000);
                      }}
                    }};
                  }}

                  function connectFlvOrHlsFallback() {{
                    tearDownStream();
                    const gen = streamGen;
                    const helper = window.SanctuaryLiveHelper;
                    const isIos = !!(helper && helper.isIosDevice());
                    const canNativeHls = !!(helper && helper.canPlayNativeHls());
                    const canFlv = !!(window.SanctuaryFlvPlayer && window.SanctuaryFlvPlayer.isSupported());

                    // iOS 端（或不支持 MSE 的 Safari）自动降级为 LL-HLS
                    if ((isIos || !canFlv) && canNativeHls) {{
                      activeRoute = 'll_hls';
                      setStatus('loading', 'll-hls');
                      openChatWs(gen);
                      hlsHandle = helper.attachLlHls(video, '/api/live/hls/index.m3u8', {{
                        onPlaying: () => {{
                          if (disposed || liveEnded || gen !== streamGen) return;
                          gotMediaChunk = true;
                          gotPlayableMedia = true;
                          setStatus('live', 'll-hls');
                        }},
                        onError: () => {{
                          if (disposed || liveEnded || gen !== streamGen) return;
                          if (window.MediaSource) connectMseStream('origin_relay');
                          else scheduleReconnect();
                        }},
                      }});
                      return;
                    }}

                    // 桌面端与 Android 端优先使用 HTTP-FLV 兜底，失败再回退 WS fMP4
                    if (canFlv) {{
                      activeRoute = 'http_flv';
                      setStatus('loading', 'http-flv');
                      openChatWs(gen);
                      let flvStarted = false;
                      waitTimer = setTimeout(() => {{
                        if (!disposed && !liveEnded && gen === streamGen && !flvStarted) {{
                          connectMseStream('origin_relay');
                        }}
                      }}, 6000);
                      flvPlayer = new window.SanctuaryFlvPlayer(video, '/api/live/flv', {{
                        isLive: true,
                        stutterSmoothBufferSec: 0.25,
                        onPlaying: () => {{
                          if (disposed || liveEnded || gen !== streamGen) return;
                          flvStarted = true;
                          gotMediaChunk = true;
                          gotPlayableMedia = true;
                          if (waitTimer) {{ clearTimeout(waitTimer); waitTimer = null; }}
                          setStatus('live', 'http-flv');
                        }},
                        onError: () => {{
                          if (disposed || liveEnded || gen !== streamGen) return;
                          if (!flvStarted && window.MediaSource) {{
                            connectMseStream('origin_relay');
                          }} else {{
                            scheduleReconnect();
                          }}
                        }},
                      }});
                      flvPlayer.start();
                      return;
                    }}

                    if (window.MediaSource) {{
                      connectMseStream('origin_relay');
                    }} else {{
                      scheduleReconnect();
                    }}
                  }}

                  function connectMseStream(routeId) {{
                    tearDownStream();
                    const gen = streamGen;
                    activeRoute = routeId || 'origin_relay';
                    if (lastNet) renderNetInfo(lastNet);
                    gotMediaChunk = false;
                    let mseStarted = false;

                    const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
                    ws = new WebSocket(proto + '//' + location.host + '/ws/live');
                    ws.binaryType = 'arraybuffer';

                    ws.onopen = () => {{
                      if (disposed || liveEnded || gen !== streamGen) return;
                      setStatus('loading', activeRoute);
                      waitTimer = setTimeout(async () => {{
                        if (!disposed && !liveEnded && gen === streamGen && !gotMediaChunk) {{
                          let detail = lastNet && lastNet.origin_relay_status ? lastNet.origin_relay_status : '';
                          try {{
                            const r = await fetch('/api/live/status', {{ cache: 'no-store', signal: getFetchSignal() }});
                            if (r.ok) {{
                              const d = await r.json();
                              if (d && d.active === false) {{
                                markLiveEnded();
                                return;
                              }}
                              if (d && d.network) {{
                                renderNetInfo(d.network);
                                if (d.network.origin_relay_status) detail = d.network.origin_relay_status;
                              }}
                            }}
                          }} catch (_) {{}}
                          if (!disposed && !liveEnded && gen === streamGen && !gotMediaChunk) {{
                            setStatus('loading', 'waiting media ' + detail);
                          }}
                        }}
                      }}, 8000);
                    }};

                    ws.onmessage = (ev) => {{
                      if (disposed || liveEnded || gen !== streamGen) return;
                      if (ev.data instanceof ArrayBuffer) {{
                        const bytes = new Uint8Array(ev.data);
                        if (!mseStarted) {{
                          if (!isInitHeader(bytes)) return;
                          mseStarted = true;
                          gotMediaChunk = true;
                          setStatus('loading', 'buffering');
                          queue.push(bytes);
                          initMseWithHeader(gen, bytes);
                          return;
                        }}
                        queue.push(bytes);
                        if (queue.length > 24) queue.splice(0, queue.length - 12);
                        flushQueue(gen);
                      }} else if (typeof ev.data === 'string') {{
                        try {{
                          const parsed = JSON.parse(ev.data);
                          if (parsed && parsed.type === 'live_ended') {{
                            markLiveEnded();
                            return;
                          }}
                          if (parsed && parsed.type === 'muted') {{
                            handleMutedFeedback(parsed);
                            return;
                          }}
                          appendChat(parsed, true);
                        }} catch (_) {{}}
                      }}
                    }};

                    ws.onclose = () => {{
                      if (!disposed && !liveEnded && gen === streamGen && !reconnecting) {{
                        setStatus('loading', 'ws closed');
                        scheduleReconnect();
                      }}
                    }};
                  }}

                  async function tryWebRtcRoute(gen, route) {{
                    setStatus('loading', 'try ' + route.id);
                    const peer = new RTCPeerConnection({{ iceServers: [] }});
                    pc = peer;
                    let settled = false;
                    let timer = null;
                    const closePeer = () => {{
                      if (timer) {{ clearTimeout(timer); timer = null; }}
                      if (cancelPendingIce) {{ cancelPendingIce = null; }}
                      try {{ peer.ontrack = null; peer.oniceconnectionstatechange = null; peer.close(); }} catch (_) {{}}
                      if (pc === peer) pc = null;
                    }};

                    try {{
                      peer.addTransceiver('video', {{ direction: 'recvonly' }});
                      peer.addTransceiver('audio', {{ direction: 'recvonly' }});

                      const remoteStream = new MediaStream();
                      let gotTrack = false;
                      peer.ontrack = (ev) => {{
                        if (disposed || gen !== streamGen) return;
                        gotTrack = true;
                        if (ev.receiver) {{
                          try {{
                            const initMs = Date.now() < smoothBufferUntil ? 250 : 90;
                            if ('playoutDelayHint' in ev.receiver) ev.receiver.playoutDelayHint = initMs / 1000;
                            if ('jitterBufferTarget' in ev.receiver) ev.receiver.jitterBufferTarget = initMs;
                          }} catch (_) {{}}
                        }}
                        if (ev.track && ev.track.kind === 'video' && 'contentHint' in ev.track) {{
                          try {{ ev.track.contentHint = 'detail'; }} catch (_) {{}}
                        }}
                        if (!remoteStream.getTracks().includes(ev.track)) {{
                          remoteStream.addTrack(ev.track);
                        }}
                        ev.track.onunmute = () => {{
                          if (!disposed && gen === streamGen) video.play().catch(() => {{}});
                        }};
                        if (video.srcObject !== remoteStream) video.srcObject = remoteStream;
                        video.play().catch(() => {{}});
                      }};

                      const offer = await peer.createOffer();
                      await peer.setLocalDescription(offer);
                      await new Promise((resolve) => {{
                        if (peer.iceGatheringState === 'complete') return resolve();
                        const done = () => {{
                          peer.removeEventListener('icegatheringstatechange', onState);
                          clearTimeout(t);
                          resolve();
                        }};
                        const onState = () => {{ if (peer.iceGatheringState === 'complete') done(); }};
                        const t = setTimeout(done, 450);
                        peer.addEventListener('icegatheringstatechange', onState);
                      }});

                      if (disposed || liveEnded || gen !== streamGen) {{ closePeer(); return {{ ok: false, aborted: true }}; }}

                      const resp = await fetch('/api/live/whep', {{
                        method: 'POST',
                        headers: {{ 'Content-Type': 'application/json' }},
                        body: JSON.stringify({{ sdp: peer.localDescription.sdp, route: route.id }}),
                        signal: getFetchSignal()
                      }});
                      if (resp.status === 404) {{
                        closePeer();
                        markLiveEnded();
                        return {{ ok: false, aborted: true }};
                      }}
                      if (!resp.ok) {{
                        let detail = '';
                        try {{ const j = await resp.json(); if (j && j.error) detail = ':' + String(j.error).slice(0, 32); }} catch (_) {{}}
                        closePeer();
                        return {{ ok: false, reason: 'HTTP ' + resp.status + detail }};
                      }}
                      const ans = await resp.json();
                      if (!ans || !ans.sdp) {{
                        closePeer();
                        return {{ ok: false, reason: 'Empty SDP' }};
                      }}
                      if (disposed || gen !== streamGen) {{ closePeer(); return {{ ok: false, aborted: true }}; }}

                      await peer.setRemoteDescription({{ type: 'answer', sdp: ans.sdp }});

                      const ok = await new Promise((resolve) => {{
                        const finish = (val) => {{
                          if (settled) return;
                          settled = true;
                          if (timer) {{ clearTimeout(timer); timer = null; }}
                          if (cancelPendingIce === abortWait) cancelPendingIce = null;
                          resolve(val);
                        }};
                        const abortWait = () => finish(false);
                        cancelPendingIce = abortWait;
                        const onState = () => {{
                          if (disposed || liveEnded || gen !== streamGen) return finish(false);
                          const st = peer.iceConnectionState;
                          if (st === 'connected' || st === 'completed') {{
                            finish(true);
                          }} else if (st === 'failed' || st === 'closed') {{
                            finish(false);
                          }}
                        }};
                        peer.oniceconnectionstatechange = onState;
                        onState();
                        timer = setTimeout(() => finish(false), route.timeoutMs);
                      }});

                      if (!ok || disposed || gen !== streamGen) {{
                        const lastIce = peer.iceConnectionState;
                        closePeer();
                        return {{ ok: false, reason: 'ICE ' + lastIce }};
                      }}

                      pc = peer;
                      activeRoute = route.id;
                      if (!gotTrack) {{ video.srcObject = remoteStream; }}
                      peer.oniceconnectionstatechange = () => {{
                        if (disposed || liveEnded || gen !== streamGen || reconnecting) return;
                        const st = peer.iceConnectionState;
                        if (st === 'connected' || st === 'completed') {{
                          if (!gotPlayableMedia) {{
                            setStatus('loading', 'webrtc connected ' + route.id);
                          }}
                        }} else if (st === 'failed' || st === 'disconnected' || st === 'closed') {{
                          setStatus('loading', 'webrtc disconnected ' + route.id);
                          scheduleReconnect();
                        }}
                      }};
                      startAbrMonitor(peer, gen);
                      setStatus(gotPlayableMedia ? 'live' : 'loading', 'webrtc ' + route.id);
                      return {{ ok: true }};
                    }} catch (err) {{
                      closePeer();
                      return {{ ok: false, reason: err && err.message ? err.message : String(err || 'err') }};
                    }}
                  }}

                  async function connectWebRtcStream() {{
                    tearDownStream();
                    const gen = streamGen;
                    usingWebRtc = true;
                    activeRoute = '';
                    streamHasAudio = true;
                    syncVolumeUi();
                    openChatWs(gen);

                    let statusData = null;
                    try {{
                      const r = await fetch('/api/live/status', {{ cache: 'no-store', signal: getFetchSignal() }});
                      if (r.ok) statusData = await r.json();
                    }} catch (_) {{}}
                    if (disposed || liveEnded || gen !== streamGen) return;
                    if (statusData && statusData.active === false) {{
                      markLiveEnded();
                      return;
                    }}

                    const net = (statusData && statusData.network) || {{}};
                    if (statusData) {{
                      if (typeof statusData.ingest_source === 'string' && statusData.ingest_source) {{
                        ingestSource = statusData.ingest_source;
                      }}
                      if (typeof statusData.source_height === 'number' && statusData.source_height > 0) {{
                        sourceHeight = statusData.source_height;
                      }}
                      if (typeof statusData.source_fps === 'number' && statusData.source_fps > 0) {{
                        sourceFps = statusData.source_fps;
                      }}
                      renderQualityMenu();
                    }}
                    renderNetInfo(net);

                    const h = (location.hostname || '').toLowerCase();
                    const isLan = h === 'localhost' || h === '127.0.0.1' || h === '[::1]' || h === '::1'
                      || h.startsWith('192.168.') || h.startsWith('10.') || h.endsWith('.local')
                      || /^172\.(1[6-9]|2\d|3[01])\./.test(h);
                    initAutoQualityOnJoin(isLan);
                    const hasServerPublic = !!(net.server_ipv4 || net.server_ipv6);

                    const routes = [];
                    if (isLan || hasServerPublic) {{
                      routes.push({{ id: 'server_direct', label: '直连服务端', timeoutMs: 3000 }});
                    }}

                    const tried = [];
                    for (const route of routes) {{
                      if (disposed || liveEnded || gen !== streamGen) return;
                      const res = await tryWebRtcRoute(gen, route);
                      if (res.aborted || liveEnded) return;
                      if (res.ok) {{
                        renderNetInfo(net);
                        return;
                      }}
                      tried.push(route.label + ':' + (res.reason || '超时'));
                    }}

                    if (disposed || liveEnded || gen !== streamGen) return;
                    connectFlvOrHlsFallback();
                  }}

                  function connectStream() {{
                    if (externalUrl) {{
                      tearDownStream();
                      const gen = streamGen;
                      video.src = externalUrl;
                      video.play().catch(() => {{}});
                      setStatus('live', 'external');
                      openChatWs(gen);
                      return;
                    }}
                    if (window.RTCPeerConnection) {{
                      connectWebRtcStream();
                    }} else {{
                      connectFlvOrHlsFallback();
                    }}
                  }}

                  // ---------- 分辨率选择 & 自适应画质/帧率 ABR（先降清晰度评估，再降帧率） ----------
                  const QUALITY_CANDIDATES = [480, 720, 1080, 2160, 4320];
                  let qualityOptions = [{{ h: null, label: '原画' }}];
                  let qualitySelectable = true;
                  let abrManual = false;
                  let abrSelectedHeight = null;
                  let abrCurrentFps = 30;
                  let abrInitSent = false;
                  let abrTimer = null;
                  let abrPrevStats = null;
                  let abrDegradedStreak = 0;
                  let abrHealthyStreak = 0;
                  let abrEvalTicks = 0;
                  let abrDroppedResOnce = false;
                  let abrLastSwitchAt = 0;
                  let smoothBufferUntil = 0;
                  let switchRecoverTimer = null;

                  function applyReceiverBuffer(peer, ms) {{
                    if (!peer || typeof peer.getReceivers !== 'function') return;
                    peer.getReceivers().forEach((r) => {{
                      try {{
                        if ('jitterBufferTarget' in r) r.jitterBufferTarget = ms;
                        if ('playoutDelayHint' in r) r.playoutDelayHint = ms / 1000;
                      }} catch (_) {{}}
                    }});
                  }}

                  function engageSmoothBuffer(peer) {{
                    // 轻微卡顿时留出 250ms 人为平滑缓冲，优先保证画面流畅播放不卡顿
                    smoothBufferUntil = Date.now() + 20000;
                    applyReceiverBuffer(peer || pc, 250);
                  }}

                  function qualityLabel(h) {{
                    return h === null || h === undefined ? '原画' : (String(h) + 'p');
                  }}

                  function computeQualityOptions(srcH) {{
                    if ((ingestSource && ingestSource !== 'deck') || (srcH > 0 && srcH < 480)) {{
                      return {{ selectable: false, options: [{{ h: null, label: '原画' }}] }};
                    }}
                    const numeric = srcH > 0
                      ? QUALITY_CANDIDATES.filter((h) => h < srcH)
                      : QUALITY_CANDIDATES.filter((h) => h <= 1080);
                    const opts = numeric.map((h) => ({{ h, label: h + 'p' }}));
                    opts.push({{ h: null, label: '原画' }});
                    return {{ selectable: true, options: opts.slice(0, 6) }};
                  }}

                  function renderQualityMenu() {{
                    if (!qualityBtn || !qualityMenu) return;
                    const effectiveSrcH = sourceHeight > 0 ? sourceHeight : (video && video.videoHeight ? video.videoHeight : 0);
                    const res = computeQualityOptions(effectiveSrcH);
                    qualityOptions = res.options;
                    qualitySelectable = res.selectable;
                    if (!qualitySelectable) {{
                      abrSelectedHeight = null;
                      qualityBtn.textContent = '原画';
                      qualityBtn.classList.add('is-static');
                      qualityBtn.classList.remove('is-open');
                      qualityBtn.disabled = true;
                      qualityMenu.classList.remove('is-open');
                      qualityMenu.innerHTML = '';
                      return;
                    }}
                    qualityBtn.classList.remove('is-static');
                    qualityBtn.disabled = false;
                    if (abrSelectedHeight !== null && !qualityOptions.some((o) => o.h === abrSelectedHeight)) {{
                      abrSelectedHeight = null;
                    }}
                    qualityBtn.textContent = qualityLabel(abrSelectedHeight);
                    qualityMenu.innerHTML = '';
                    qualityOptions.slice().reverse().forEach((opt) => {{
                      const btn = document.createElement('button');
                      btn.type = 'button';
                      btn.className = 'live-quality-option' + (opt.h === abrSelectedHeight ? ' is-active' : '');
                      btn.textContent = opt.label;
                      btn.addEventListener('click', (e) => {{
                        e.stopPropagation();
                        abrManual = true;
                        abrSelectedHeight = opt.h;
                        abrEvalTicks = 0;
                        abrDroppedResOnce = false;
                        qualityMenu.classList.remove('is-open');
                        qualityBtn.classList.remove('is-open');
                        renderQualityMenu();
                        sendQualityRequest(abrSelectedHeight, abrCurrentFps);
                      }});
                      qualityMenu.appendChild(btn);
                    }});
                  }}

                  async function sendQualityRequest(maxHeight, fps) {{
                    if (disposed || liveEnded || externalUrl) return;
                    if (ingestSource && ingestSource !== 'deck') return;
                    const normFps = fps >= 45 ? 60 : 30;
                    abrCurrentFps = normFps;
                    abrLastSwitchAt = Date.now();
                    const preFrames = abrPrevStats ? abrPrevStats.framesDec : -1;
                    try {{
                      await fetch('/api/live/quality', {{
                        method: 'POST',
                        headers: {{ 'Content-Type': 'application/json' }},
                        body: JSON.stringify({{ max_height: maxHeight, fps: normFps }}),
                        signal: getFetchSignal()
                      }});
                    }} catch (_) {{}}
                    // 仅在 WebRTC 活跃时检测切档后 2.8 秒是否恢复解码，避免误打断 HTTP-FLV / LL-HLS 兜底播放
                    if (switchRecoverTimer) clearTimeout(switchRecoverTimer);
                    switchRecoverTimer = setTimeout(async () => {{
                      switchRecoverTimer = null;
                      if (disposed || liveEnded || externalUrl || !usingWebRtc || !pc) return;
                      try {{
                        const st = await pc.getStats();
                        let nowFrames = -1;
                        st.forEach((s) => {{
                          if (s.type === 'inbound-rtp' && s.kind === 'video') {{
                            nowFrames = s.framesDecoded || 0;
                          }}
                        }});
                        if (preFrames >= 0 && nowFrames <= preFrames) {{
                          connectStream();
                        }} else if (video && video.paused === false) {{
                          video.play().catch(() => {{}});
                        }}
                      }} catch (_) {{
                        connectStream();
                      }}
                    }}, 2800);
                  }}

                  function pickInitialQuality(isLan) {{
                    const conn = navigator.connection || navigator.mozConnection || navigator.webkitConnection;
                    const downlink = conn && typeof conn.downlink === 'number' ? conn.downlink : (isLan ? 20 : 8);
                    const eff = conn && conn.effectiveType ? String(conn.effectiveType) : '';
                    const rtt = conn && typeof conn.rtt === 'number' ? conn.rtt : (isLan ? 15 : 60);
                    let desiredH = null;
                    let desiredFps = 30;
                    if (eff === 'slow-2g' || eff === '2g' || eff === '3g' || downlink < 2.5 || rtt > 250) {{
                      desiredH = 480;
                      desiredFps = 30;
                    }} else if (downlink < 5 || rtt > 140) {{
                      desiredH = 720;
                      desiredFps = 30;
                    }} else if (downlink < 10 || rtt > 70) {{
                      desiredH = 1080;
                      desiredFps = downlink >= 8 && rtt <= 60 ? 60 : 30;
                    }} else {{
                      desiredH = null;
                      desiredFps = 60;
                    }}
                    if (!qualitySelectable) {{
                      return {{ h: null, fps: desiredFps }};
                    }}
                    if (desiredH !== null) {{
                      const exact = qualityOptions.find((o) => o.h === desiredH);
                      if (exact) return {{ h: exact.h, fps: desiredFps }};
                      const lower = qualityOptions.filter((o) => o.h !== null && o.h <= desiredH);
                      if (lower.length > 0) return {{ h: lower[lower.length - 1].h, fps: desiredFps }};
                    }}
                    return {{ h: null, fps: desiredFps }};
                  }}

                  function initAutoQualityOnJoin(isLan) {{
                    if (abrInitSent || abrManual || externalUrl) return;
                    if (ingestSource && ingestSource !== 'deck') {{
                      abrInitSent = true;
                      renderQualityMenu();
                      return;
                    }}
                    abrInitSent = true;
                    renderQualityMenu();
                    const picked = pickInitialQuality(isLan);
                    abrSelectedHeight = picked.h;
                    abrCurrentFps = picked.fps;
                    renderQualityMenu();
                    sendQualityRequest(abrSelectedHeight, abrCurrentFps);
                  }}

                  function stepDownResolution() {{
                    if (!qualitySelectable || qualityOptions.length <= 1) return false;
                    const idx = qualityOptions.findIndex((o) => o.h === abrSelectedHeight);
                    const curIdx = idx === -1 ? qualityOptions.length - 1 : idx;
                    if (curIdx <= 0) return false;
                    abrSelectedHeight = qualityOptions[curIdx - 1].h;
                    renderQualityMenu();
                    sendQualityRequest(abrSelectedHeight, abrCurrentFps);
                    return true;
                  }}

                  function stepUpResolution() {{
                    if (abrManual || !qualitySelectable || qualityOptions.length <= 1) return false;
                    const idx = qualityOptions.findIndex((o) => o.h === abrSelectedHeight);
                    if (idx === -1 || idx >= qualityOptions.length - 1) return false;
                    abrSelectedHeight = qualityOptions[idx + 1].h;
                    renderQualityMenu();
                    sendQualityRequest(abrSelectedHeight, abrCurrentFps);
                    return true;
                  }}

                  function stopAbrMonitor() {{
                    if (abrTimer) {{ clearInterval(abrTimer); abrTimer = null; }}
                    abrPrevStats = null;
                  }}

                  function startAbrMonitor(peer, gen) {{
                    stopAbrMonitor();
                    abrDegradedStreak = 0;
                    abrHealthyStreak = 0;
                    abrEvalTicks = 0;
                    abrTimer = setInterval(async () => {{
                      if (disposed || liveEnded || gen !== streamGen || pc !== peer) {{ stopAbrMonitor(); return; }}
                      if (peer.iceConnectionState !== 'connected' && peer.iceConnectionState !== 'completed') return;
                      try {{
                        const stats = await peer.getStats();
                        let pktsRecv = 0, pktsLost = 0, framesDec = 0, framesDrop = 0, jitterMs = 0, rttMs = 0;
                        stats.forEach((s) => {{
                          if (s.type === 'inbound-rtp' && s.kind === 'video') {{
                            pktsRecv = s.packetsReceived || 0;
                            pktsLost = s.packetsLost || 0;
                            framesDec = s.framesDecoded || 0;
                            framesDrop = s.framesDropped || 0;
                            jitterMs = (s.jitter || 0) * 1000;
                          }} else if (s.type === 'candidate-pair' && s.state === 'succeeded' && typeof s.currentRoundTripTime === 'number') {{
                            rttMs = s.currentRoundTripTime * 1000;
                          }}
                        }});
                        if (!abrPrevStats) {{
                          abrPrevStats = {{ pktsRecv, pktsLost, framesDec, framesDrop }};
                          const initJb = Date.now() < smoothBufferUntil ? 250 : 90;
                          applyReceiverBuffer(peer, initJb);
                          return;
                        }}
                        const dRecv = Math.max(0, pktsRecv - abrPrevStats.pktsRecv);
                        const dLost = Math.max(0, pktsLost - abrPrevStats.pktsLost);
                        const dDec = Math.max(0, framesDec - abrPrevStats.framesDec);
                        const dDrop = Math.max(0, framesDrop - abrPrevStats.framesDrop);
                        abrPrevStats = {{ pktsRecv, pktsLost, framesDec, framesDrop }};
                        const lossRate = (dRecv + dLost) > 10 ? (dLost / (dRecv + dLost)) : 0;
                        const dropRatio = (dDec + dDrop) > 10 ? (dDrop / (dDec + dDrop)) : 0;
                        const mildStutter = lossRate > 0.008 || jitterMs > 22 || dropRatio > 0.02 || rttMs > 160;
                        if (mildStutter) {{
                          engageSmoothBuffer(peer);
                        }} else if (Date.now() < smoothBufferUntil) {{
                          applyReceiverBuffer(peer, 250);
                        }} else {{
                          const targetJbMs = Math.min(130, Math.max(80, Math.round(85 + jitterMs * 1.2 + (rttMs > 100 ? 15 : 0))));
                          applyReceiverBuffer(peer, targetJbMs);
                        }}
                        const degraded = lossRate > 0.035 || rttMs > 280 || jitterMs > 55 || dropRatio > 0.12;
                        const healthy = lossRate < 0.01 && rttMs < 120 && jitterMs < 25 && dropRatio < 0.03;
                        if (abrEvalTicks > 0) {{
                          abrEvalTicks -= 1;
                          if (healthy) {{ abrDegradedStreak = 0; }}
                          return;
                        }}
                        if (Date.now() - abrLastSwitchAt < 6000) return;
                        if (degraded) {{
                          abrDegradedStreak += 1;
                          abrHealthyStreak = 0;
                          if (abrDegradedStreak >= 2 || lossRate > 0.08) {{
                            abrDegradedStreak = 0;
                            // 降级策略：优先先降低画质并评估 3 个周期（9秒），仅当画质已最低或评估后仍劣化才降帧率
                            if (!abrDroppedResOnce && stepDownResolution()) {{
                              abrDroppedResOnce = true;
                              abrEvalTicks = 3;
                            }} else if (abrCurrentFps > 30) {{
                              abrCurrentFps = 30;
                              sendQualityRequest(abrSelectedHeight, 30);
                              abrEvalTicks = 3;
                            }} else if (stepDownResolution()) {{
                              abrEvalTicks = 3;
                            }}
                          }}
                        }} else if (healthy) {{
                          abrHealthyStreak += 1;
                          abrDegradedStreak = 0;
                          if (abrHealthyStreak >= 5) {{
                            abrHealthyStreak = 0;
                            abrDroppedResOnce = false;
                            if (abrCurrentFps < 60 && rttMs < 70 && lossRate < 0.005) {{
                              abrCurrentFps = 60;
                              sendQualityRequest(abrSelectedHeight, 60);
                            }} else {{
                              stepUpResolution();
                            }}
                          }}
                        }} else {{
                          abrDegradedStreak = 0;
                          abrHealthyStreak = 0;
                        }}
                      }} catch (_) {{}}
                    }}, 3000);
                  }}

                  if (qualityBtn && qualityMenu) {{
                    qualityBtn.addEventListener('click', (e) => {{
                      e.stopPropagation();
                      if (!qualitySelectable) return;
                      const willOpen = !qualityMenu.classList.contains('is-open');
                      qualityMenu.classList.toggle('is-open', willOpen);
                      qualityBtn.classList.toggle('is-open', willOpen);
                    }});
                  }}
                  if (video) {{
                    video.addEventListener('loadedmetadata', () => {{ renderQualityMenu(); }});
                    video.addEventListener('resize', () => {{ renderQualityMenu(); }});
                    const onVideoStutter = () => {{
                      if (!disposed && !liveEnded && !video.paused && gotPlayableMedia) {{
                        engageSmoothBuffer(pc);
                      }}
                    }};
                    video.addEventListener('waiting', onVideoStutter);
                    video.addEventListener('stalled', onVideoStutter);
                  }}
                  renderQualityMenu();

                  // 弱网 / Wi-Fi 与蜂窝切网自动触发 WebRTC 重连恢复
                  let netRecoverTimer = null;
                  const onNetChange = () => {{
                    if (disposed || liveEnded || externalUrl) return;
                    if (netRecoverTimer) clearTimeout(netRecoverTimer);
                    netRecoverTimer = setTimeout(() => {{
                      if (disposed || liveEnded) return;
                      if (usingWebRtc && (!pc || pc.iceConnectionState !== 'connected')) {{
                        connectStream();
                      }}
                    }}, 900);
                  }};
                  window.addEventListener('online', onNetChange);
                  const navConn = navigator.connection || navigator.mozConnection || navigator.webkitConnection;
                  if (navConn && typeof navConn.addEventListener === 'function') {{
                    navConn.addEventListener('change', onNetChange);
                  }}

                  appendSystemNotice('系统：禁止刷屏或发送煽动暴力血腥的言论。违者将被全站范围内禁言2小时！');
                  if (typeof window.__syncMuteState === 'function') window.__syncMuteState();
                  connectStream();

                  if (chatForm && chatInput) {{
                    let sendingChat = false;
                    const submitDanmaku = async () => {{
                      if (sendingChat || chatInput.disabled) return;
                      const content = chatInput.value.trim();
                      if (!content) return;
                      sendingChat = true;
                      chatInput.value = '';
                      closePopovers(null);
                      const payload = {{ username: defaultUsername, content, color: dmColor }};
                      try {{
                        if (ws && ws.readyState === WebSocket.OPEN) {{
                          ws.send(JSON.stringify(payload));
                        }} else {{
                          const r = await fetch('/api/live/chat', {{
                            method: 'POST',
                            headers: {{ 'Content-Type': 'application/json' }},
                            body: JSON.stringify(payload)
                          }});
                          const j = await r.json().catch(() => null);
                          if (r.ok) {{
                            if (j && (j.msg || j.message)) appendChat(j.msg || j.message, true);
                          }} else if (r.status === 403 && j) {{
                            handleMutedFeedback(j);
                          }}
                        }}
                      }} catch (_) {{}} finally {{
                        sendingChat = false;
                      }}
                    }};
                    chatForm.addEventListener('submit', (e) => {{
                      e.preventDefault();
                      submitDanmaku();
                    }});
                    chatInput.addEventListener('keydown', (e) => {{
                      if (e.key === 'Enter' && !e.shiftKey && !e.isComposing && e.keyCode !== 229) {{
                        e.preventDefault();
                        submitDanmaku();
                      }}
                    }});
                  }}

                  statusTimer = setInterval(async () => {{
                    if (disposed || liveEnded) return;
                    try {{
                      const r = await fetch('/api/live/status', {{ cache: 'no-store', signal: getFetchSignal() }});
                      if (!r.ok) return;
                      const d = await r.json();
                      if (viewersEl && typeof d.viewers === 'number') {{
                        viewersEl.textContent = String(d.viewers);
                      }}
                      if (descEl && (!descEditForm || !descEditForm.classList.contains('is-open'))) {{
                        const liveDesc = (typeof d.description === 'string') ? d.description.trim() : '';
                        if (descEl.textContent !== liveDesc) {{
                          descEl.textContent = liveDesc;
                          descEl.title = liveDesc;
                        }}
                        descEl.style.display = liveDesc ? '' : 'none';
                        if (descRowEl && !descEditBtn) {{
                          descRowEl.style.display = liveDesc ? '' : 'none';
                        }}
                      }}
                      if (typeof d.ingest_source === 'string' && d.ingest_source && d.ingest_source !== ingestSource) {{
                        ingestSource = d.ingest_source;
                        renderQualityMenu();
                      }}
                      if (typeof d.source_height === 'number' && d.source_height > 0 && d.source_height !== sourceHeight) {{
                        sourceHeight = d.source_height;
                        renderQualityMenu();
                      }}
                      if (d.network) {{
                        renderNetInfo(d.network);
                      }}
                      if (!d.active) {{
                        markLiveEnded();
                      }}
                    }} catch (_) {{}}
                  }}, 6000);

                  const closeQualityMenuOnDocClick = (ev) => {{
                    if (qualityWrap && qualityMenu && !qualityWrap.contains(ev.target)) {{
                      qualityMenu.classList.remove('is-open');
                      if (qualityBtn) qualityBtn.classList.remove('is-open');
                    }}
                  }};
                  document.addEventListener('click', closeQualityMenuOnDocClick);

                  const cleanup = () => {{
                    disposed = true;
                    stopColorDragging();
                    window.removeEventListener('pointerup', stopColorDragging);
                    window.removeEventListener('pointercancel', stopColorDragging);
                    window.removeEventListener('blur', stopColorDragging);
                    document.removeEventListener('fullscreenchange', syncFullscreenUi);
                    document.removeEventListener('webkitfullscreenchange', syncFullscreenUi);
                    document.removeEventListener('click', onDocClick);
                    document.removeEventListener('click', closeQualityMenuOnDocClick);
                    window.removeEventListener('online', onNetChange);
                    if (navConn && typeof navConn.removeEventListener === 'function') {{
                      navConn.removeEventListener('change', onNetChange);
                    }}
                    if (netRecoverTimer) {{ clearTimeout(netRecoverTimer); netRecoverTimer = null; }}
                    if (switchRecoverTimer) {{ clearTimeout(switchRecoverTimer); switchRecoverTimer = null; }}
                    stopAbrMonitor();
                    if (statusTimer) {{ clearInterval(statusTimer); statusTimer = null; }}
                    if (durationTimer) {{ clearInterval(durationTimer); durationTimer = null; }}
                    if (reconnectTimer) {{ clearTimeout(reconnectTimer); reconnectTimer = null; }}
                    clearDanmaku();
                    tearDownStream();
                  }};
                  window.__pjaxBeforeNavigate = cleanup;
                  window.__pjaxCleanup = cleanup;
                  window.addEventListener('pagehide', cleanup, {{ once: true }});
                }})();
                </script>
                "##,
                viewers = viewers,
                owner_name_html = escape_html(owner_name),
                desc_html = escape_html(&display_desc),
                desc_row_style = desc_row_style,
                desc_span_style = desc_span_style,
                owner_desc_controls = owner_desc_controls,
                live_started_at = session.started_at,
                source_height = session.source_height,
                source_fps = session.source_fps,
                ingest_source_json = serde_json::to_string(&session.ingest_source).unwrap_or_else(|_| "\"deck\"".into()),
                stream_url_json = serde_json::to_string(&stream_url).unwrap_or_else(|_| "\"\"".into()),
                preferred_mime_json = serde_json::to_string(preferred_mime).unwrap_or_else(|_| "\"\"".into()),
                default_user_json = serde_json::to_string(&default_chat_user).unwrap_or_else(|_| "\"访客\"".into()),
            )
        }
        None => format!(
            r#"
            <div class="subpage-header">
              <a href="/" class="live-back-icon-btn" aria-label="返回主页" title="返回主页">
                <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M19 12H5m7 7-7-7 7-7"/></svg>
              </a>
            </div>
            <section class="m3-card empty-meteor" style="padding:64px 20px;display:flex;flex-direction:column;align-items:center;gap:10px;">
              <svg viewBox="0 0 24 24" width="34" height="34" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" style="opacity:0.55;"><path d="M4.9 19.1C1 15.2 1 8.8 4.9 4.9"/><path d="M7.8 16.2c-2.3-2.3-2.3-6.1 0-8.5"/><circle cx="12" cy="12" r="2"/><path d="M16.2 7.8c2.3 2.3 2.3 6.1 0 8.5"/><path d="M19.1 4.9C23 8.8 23 15.1 19.1 19"/><line x1="2" y1="2" x2="22" y2="22"/></svg>
              <span style="font-size:13px;opacity:0.7;">{owner_name}</span>
            </section>
            "#,
            owner_name = escape_html(owner_name)
        ),
    };

    Html(m3_shell(
        &format!("直播间 - {}", blog_title),
        blog_title,
        &action_btn,
        &body,
    ))
}
