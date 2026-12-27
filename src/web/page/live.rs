//! 实时直播观看页（`/live`）。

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

/// 7. 直播间页面 `/live`
const LIVE_PLAYER_JS: &str = include_str!("assets/live_player.js");

fn render_live_player_script(session: &LiveSession, default_chat_user: &str) -> String {
    let preferred_mime = session.mse_mime();
    let stream_url = session.stream_url.as_deref().unwrap_or_default();
    let ingest_source_json =
        serde_json::to_string(&session.ingest_source).unwrap_or_else(|_| "\"obs\"".into());
    let stream_url_json = serde_json::to_string(stream_url).unwrap_or_else(|_| "\"\"".into());
    let preferred_mime_json =
        serde_json::to_string(preferred_mime).unwrap_or_else(|_| "\"\"".into());
    let default_user_json =
        serde_json::to_string(default_chat_user).unwrap_or_else(|_| "\"访客\"".into());

    LIVE_PLAYER_JS
        .replace("__LIVE_STREAM_URL__", &stream_url_json)
        .replace("__LIVE_PREFERRED_MIME__", &preferred_mime_json)
        .replace("__LIVE_INGEST_SOURCE__", &ingest_source_json)
        .replace("__LIVE_STARTED_AT__", &session.started_at.to_string())
        .replace("__LIVE_SOURCE_HEIGHT__", &session.source_height.to_string())
        .replace("__LIVE_SOURCE_FPS__", &session.source_fps.to_string())
        .replace("__LIVE_DEFAULT_USER__", &default_user_json)
}

fn render_live_owner_desc_controls(is_owner: bool, display_desc: &str) -> String {
    if !is_owner {
        return String::new();
    }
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
        desc_attr = escape_html(display_desc),
    )
}

fn render_active_live_body(
    session: &LiveSession,
    viewers: usize,
    owner_name: &str,
    is_owner: bool,
    default_chat_user: &str,
) -> String {
    let display_desc = session.description.trim();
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
    let owner_desc_controls = render_live_owner_desc_controls(is_owner, display_desc);
    let player_script = render_live_player_script(session, default_chat_user);

    format!(
        r##"
                <section class="live-room-shell">
                  <div id="liveStage" class="live-room-stage" data-sc-player="live">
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
                    <div class="live-room-controls-left" data-sc-player-controls>
                      <button type="button" id="livePlayPauseBtn" class="live-icon-btn" data-sc-player-play aria-label="暂停" title="暂停">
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

                  <aside class="live-chat-sidebar" data-sc-sidebar="expanded" data-sc-sidebar-kind="live-chat" aria-label="弹幕列表">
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
{player_script}
                </script>
                "##,
        viewers = viewers,
        owner_name_html = escape_html(owner_name),
        desc_html = escape_html(display_desc),
        desc_row_style = desc_row_style,
        desc_span_style = desc_span_style,
        owner_desc_controls = owner_desc_controls,
        player_script = player_script,
    )
}

fn render_offline_live_body(owner_name: &str) -> String {
    format!(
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
    )
}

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
            render_active_live_body(&session, viewers, owner_name, is_owner, &default_chat_user)
        }
        None => render_offline_live_body(owner_name),
    };

    Html(m3_shell_with_context(
        &format!("直播间 - {}", blog_title),
        blog_title,
        &action_btn,
        &body,
        PageShellContext::new("live", PageLayout::Wide),
        None,
    ))
}
