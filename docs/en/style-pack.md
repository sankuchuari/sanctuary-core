# `.style` Web Style Component Pack Specification

**English** | [简体中文](../zh/style-pack.md) · [Back to README](../../README.en.md) · [Usage Guide](./usage.md) · [OBS Streaming Guide](./obs-streaming.md)

Sanctuary Core packages all frontend stylesheets, scripts, and static background images into portable **`.style` component packs** stored under `styles/`. The default built-in pack is **`styles/Material-Design-3.style/`**.

Developers who fork the project or create custom themes can duplicate or add a `<pack-name>.style` directory and switch `style_pack` in `setting.json` without touching any Rust source code.

---

## 1. Directory Layout

Each `.style` pack is a self-contained directory named `<pack-name>.style`:

```text
styles/
└── Material-Design-3.style/
    ├── manifest.json           # Pack metadata, asset order, background, motion, accessibility & tokens
    ├── backgrounds/            # Static web background images (served at /style-assets/backgrounds/*)
    │   ├── README.md           # Quick guide for placing background images
    │   ├── light.webp          # (Example) Light-mode background image
    │   └── dark.webp           # (Example) Dark-mode background image
    ├── assets/                 # Theme-private static assets (served at /style-assets/assets/*)
    │   ├── icons/              # Icons (.svg / .png / .ico, etc.)
    │   ├── images/             # Decorative illustrations & textures
    │   └── fonts/              # Web fonts (.woff2 / .woff / .ttf / .otf)
    ├── styles/                 # Modular CSS files (concatenated & minified in manifest order)
    │   ├── base.css            # Theme tokens, base typography & layout framework
    │   ├── background.css      # Static background (#sanctuaryBgImage) & Canvas layer
    │   ├── cards.css           # Content cards & post skins
    │   └── cursor.css          # Custom cursor styles
    └── scripts/                # Frontend scripts (concatenated & minified in manifest order)
        ├── core.js             # Core UI interactions, theme toggle, media & rendering
        ├── background.js       # Canvas geometric background animation
        └── cursor.js           # Custom cursor interaction script
```

> **Loading, Caching & Reload Semantics**: Sanctuary Core loads `styles/<style_pack>.style/` **once per process** via `OnceLock<LoadedStylePack>`, parsing `manifest.json` and caching the assembled, minified CSS/JS bundles in memory with content-hashed `immutable` ETags (avoiding per-request disk reads). Consequently, **editing `manifest.json`, `styles/*.css`, `scripts/*.js`, or changing `style_pack` in `setting.json` requires restarting the Sanctuary Core process to take effect**. Static files under `backgrounds/` and `assets/` are resolved from disk on demand via `/style-assets/*`. If disk files are missing or invalid, the server transparently falls back to the compile-time embedded `Material-Design-3.style` bundle.

---

## 2. `manifest.json` Schema

All newer fields (`motion`, `accessibility`, `tokens`) default cleanly for full backward compatibility:

```json
{
  "name": "Material-Design-3",
  "display_name": "Material Design 3",
  "version": "1.0.0",
  "author": "Sanctuary Project",
  "description": "Default Material Design 3 web style pack with static background support and toggleable Canvas effects.",
  "styles": [
    "styles/base.css",
    "styles/background.css",
    "styles/cards.css",
    "styles/cursor.css"
  ],
  "scripts": [
    "scripts/core.js",
    "scripts/background.js",
    "scripts/cursor.js"
  ],
  "background": {
    "image_light": "",
    "image_dark": "",
    "size": "cover",
    "position": "center center",
    "opacity": 1.0,
    "blur_px": 0,
    "overlay_scrim_light": "rgba(255, 255, 255, 0.25)",
    "overlay_scrim_dark": "rgba(12, 13, 18, 0.45)",
    "enable_canvas_effect": true
  },
  "effects": {
    "enable_custom_cursor": true
  },
  "motion": {
    "enabled": true,
    "duration_scale": 1.0,
    "easing": "cubic-bezier(0.22, 1, 0.36, 1)"
  },
  "accessibility": {
    "high_contrast": false,
    "respect_reduced_motion": true
  },
  "tokens": {
    "--brand-hue": "210",
    "--sc-nav-height": "56px",
    "--sc-reader-max-width": "760px"
  }
}
```

### Field Reference

- **`name` / `display_name` / `version` / `author` / `description`**: Pack identity and metadata.
- **`styles`**: Ordered list of relative CSS paths loaded, concatenated, and minified by the server. Lightweight packs can reference built-in base files (e.g., `styles/base.css`) and automatically inherit the embedded fallback when omitted on disk.
- **`scripts`**: Ordered list of relative JS paths loaded, concatenated, and minified by the server.
- **`background`**: Controls static background images, readability scrims, and Canvas effect visibility.
- **`effects.enable_custom_cursor`**: Enables or disables the custom cursor effect (`true` / `false`; skips `cursor.css` and `cursor.js` when `false`).
- **`motion`**: Global motion configuration:
  - `enabled`: Theme-level master motion kill-switch (`false` takes highest precedence, overriding a saved `sanctuary_motion=normal` preference; it clamps CSS transitions/animations to `0.01ms`, disables smooth scrolling, stops Canvas background and custom cursor `requestAnimationFrame` loops, and skips JS splash/lightbox/theme-toggle animations).
  - `duration_scale`: Speed multiplier (`0.25..=3.0`, default `1.0`) scaling `--sc-motion-fast/normal/slow`.
  - `easing`: Default easing curve mapped to `--sc-motion-ease`.
- **`accessibility`**: Accessibility enhancements:
  - `high_contrast`: Enables stronger outlines and focus rings by default.
  - `respect_reduced_motion`: Honors OS `prefers-reduced-motion: reduce` when `motion.enabled` is `true` and no manual user override is stored (default `true`).
- **`tokens`**: Declarative CSS custom property overrides (`--brand-hue`, `--sc-*`, etc.; see [`docs/THEME_CONTRACT.md`](../THEME_CONTRACT.md) for all 12 token categories).
  - **CSS Token Security Validation**: Names must start with `--` and contain only ASCII alphanumeric characters, `-`, or `_`. Values must be non-empty, `<= 256` bytes, and free of `;`, `{`, `}`, `/*`, `*/`, newlines, `</style`, `expression(`, and `javascript:`. Unsafe entries are filtered at build time and reported as `INVALID_TOKEN_NAME` / `UNSAFE_TOKEN_VALUE` by `--validate-style`.

---

## 3. Background Images, `assets/` Allowlist & Canvas Layering

The HTML shell (`src/web/page/shell.rs`) renders two stacked background layers:

```html
<!-- Bottom layer: static background image + readability scrim -->
<div id="sanctuaryBgImage" aria-hidden="true"></div>
<!-- Top layer: optional animated Canvas effect -->
<canvas id="bgTrianglesCanvas" aria-hidden="true"></canvas>
```

### 3.1 Adding Backgrounds & Static Assets

1. **Backgrounds (`backgrounds/`)**: Drop images into `styles/<your-pack>.style/backgrounds/` and reference them in `manifest.json` (`image_light` / `image_dark`). Served at `/style-assets/backgrounds/<filename>` for `.jpg`, `.jpeg`, `.png`, `.webp`, `.avif`, `.gif`, `.svg`.
2. **Theme Assets (`assets/`)**: Place icons, illustrations, or web fonts under `assets/` (e.g., `assets/fonts/inter.woff2`, `assets/icons/logo.svg`) and reference them in CSS via `url('/style-assets/assets/...')`. Allowed extensions: all image extensions above plus `.ico`, `.woff2`, `.woff`, `.ttf`, `.otf`.
3. **Strict Path Allowlist**: `/style-assets/*` blocks `..`, absolute paths, dot-prefixed hidden segments, and non-media files (`manifest.json`, `scripts/`, `styles/`, `.js`, `.json`, etc.).

### 3.2 Three Common Background Modes

| Mode | `image_light` / `image_dark` | `enable_canvas_effect` | Result |
| :--- | :--- | :--- | :--- |
| **Canvas Only (Default)** | `""` | `true` | Theme base color with animated Canvas geometry |
| **Static Image Only (No Animation)** | Image filename(s) | **`false`** | Hides the Canvas layer and displays only your static wallpaper + scrim |
| **Static Image + Canvas Overlay** | Image filename(s) | **`true`** | Renders your static wallpaper underneath with translucent Canvas effects layered on top |

### 3.3 Visual Tuning Options

- **`image_light` / `image_dark`**: Separate images for light and dark themes. If only `image_light` is set, dark mode reuses it with `overlay_scrim_dark`.
- **`size` / `position`**: Maps to CSS `background-size` (`cover`, `contain`) and `background-position` (`center center`, `center top`).
- **`opacity`**: Background image opacity (`0.0`–`1.0`).
- **`blur_px`**: Gaussian blur radius in pixels (e.g., `4.0` for a soft frosted wallpaper look).
- **`overlay_scrim_light` / `overlay_scrim_dark`**: Readability scrim color painted over the wallpaper; set to `"transparent"` to disable.

---

## 4. Creating, Validating & Activating a Custom `.style` Pack

1. **Scaffold a minimal pack** (recommended — overrides only the tokens/CSS you care about while inheriting the built-in base layer):
   ```bash
   sanctuary-core --init-style My-Custom-Theme
   ```
   You can also copy `styles/Minimal-Template.style/` for lightweight overrides, or duplicate `styles/Material-Design-3.style/` for a full redesign.
2. **Customize `manifest.json` & CSS**: Edit `styles/My-Custom-Theme.style/manifest.json` (`tokens`, `motion`, `accessibility`, `background`, and `effects`) and `styles/My-Custom-Theme.style/styles/overrides.css` (see [`docs/THEME_CONTRACT.md`](../THEME_CONTRACT.md) for all 12 `--sc-*` token categories).
3. **Validate via CLI before activating** (checks JSON schema, path traversal, missing files, `/style-assets/*` allowlist, and CSS token safety):
   ```bash
   sanctuary-core --validate-style styles/My-Custom-Theme.style
   ```
4. **Activate & restart to reload**:
   - Set `"style_pack": "My-Custom-Theme"` in `setting.json` (or via **Settings → Configuration** in the GUI; omit the `.style` suffix).
   - After editing theme files or `manifest.json`, **restart the Sanctuary Core service** to reload the style pack configuration and assets, then refresh your browser.

---

## 5. Security Boundaries & Best Practices

### 5.1 Custom JavaScript Security Model

Scripts declared in `.style` are concatenated and executed as **same-origin site JavaScript**. While `/style-assets/*` path allowlisting and CSS token validation protect static asset serving and CSS injection surfaces, **they do not sandbox theme JavaScript**:

- **`.style` is a trusted code bundle, not an untrusted plugin sandbox**: Theme scripts run with full same-origin DOM and fetch privileges.
- **Never allow untrusted visitors to upload and activate `.style` packs**: Installation and activation must remain strictly owner-only (local disk or desktop app).
- **Audit third-party themes before publishing or installing**: Review `scripts/*.js` for unauthorized network requests, credential access, or form hijacking.
- **Do not override core business APIs**: Authentication, likes, comments, media uploads, and live streaming belong to Sanctuary Core; theme scripts should remain limited to visuals and motion.

### 5.2 Authoring Guidelines

- **Keep paths relative**: Only relative paths inside the `.style` pack are allowed; absolute paths or `..` segments are rejected for security.
- **Prefer semantic `data-sc-*` DOM contract hooks**: Server templates and the default runtime pre-embed `[data-sc-container]`, `[data-sc-nav]`, `[data-sc-sidebar]`, `[data-sc-reader]`, `[data-sc-dialog]`, `[data-sc-toast-host]`, `[data-sc-player]`, `[data-sc-popover]`, and `html[data-motion="reduced"]` / `html[data-contrast="high"]` (plus `window.showSanctuaryToast`). Target these stable attributes and `--sc-*` tokens first while preserving core IDs like `#sanctuaryBgImage`, `#bgTrianglesCanvas`, and `#sanctuaryToastHost` (see [`docs/THEME_CONTRACT.md`](../THEME_CONTRACT.md)).
- **Optimize wallpaper size**: Prefer `.webp` or `.avif` images between `300 KB` and `1.5 MB` for fast first paint.

---

## 6. Complete Web DOM Component Inventory

Recommended selector priority for `.style` themes: **`--sc-*` CSS tokens > `[data-sc-*]` contract attributes > stable `#id` > default classes**.

### 6.1 Document Root & Global Shell (All Pages, `src/web/page/shell.rs`)

| Component | Stable Contract Attributes / State | Core IDs | Default Classes & Notes |
| :--- | :--- | :--- | :--- |
| **Document Root** | `html[data-theme="dark"]`, `html[data-motion="reduced"]`, `html[data-contrast="high"]` | — | Also sets `html.sanctuary-splash-active` and `html.is-color-dragging` |
| **Background & Cursor** | — | `#sanctuaryBgImage`, `#bgTrianglesCanvas`, `#sanctuaryCursorDot`, `#sanctuaryCursorRing` | Static wallpaper layer, Canvas effect layer, custom cursor dot & ring |
| **Splash & PJAX** | — | `#sanctuarySplash`, `#sanctuarySplashCanvas`, `#pjaxProgressBar`, `#pjaxMain` | `.splash-center`, `.splash-ring`; `#pjaxMain` toggles `.pjax-leaving` / `.pjax-entering` |
| **Main Container** | `[data-sc-container]` | — | `.container` (controlled by `--sc-container-width-*`) |
| **Top Bar** | `[data-sc-nav="topbar"]` | `#stdClock` | `.top-bar`, `.top-left-group`, `.top-clock`, `.blog-title`, `.top-actions` |
| **Music Pill Player** | `[data-sc-player="music"]`, `[data-sc-player-controls]`, `[data-sc-player-play]`, `[data-sc-player-progress]` | `#musicPlayerWrap`, `#mpCoverBtn`, `#mpCoverSlot`, `#mpPrevBtn`, `#mpPlayPauseBtn`, `#mpNextBtn`, `#mpSeekBar`, `#mpTimeText`, `#mpListBtn`, `#mpPlaylistPop`, `#mpUploadInput` | `.mp-wrap` (`.ready` / `.expanded` / `.is-playing`), `.mp-pill`, `.mp-seek`, `.mp-playlist-pop` |
| **Theme & Hue Popover** | `[data-sc-popover="theme"]` | `#paletteToggleBtn`, `#themeModeBtn`, `#iconSun`, `#iconMoon`, `#themePopover`, `#hueRangeInput`, `#hueValueLabel` | `.theme-popover` (`.open`), `.swatch-row`, `.swatch-btn`, `.hue-slider` |
| **Section Navigation** | `[data-sc-nav="tabs"]`, `[data-sc-nav-item="moments\|logs\|albums\|ama"]` | — | `.nav-grid` (Moments, Logs, Albums, AMA navigation tiles) |
| **Owner Quick FAB** | — | `#ownerFabBtn`, `#ownerFabMenu` | `.fab-menu-item` (rendered only for signed-in owner) |
| **Toast Notifications** | `[data-sc-toast-host]`, `[data-sc-toast]`, `[data-sc-toast-type]` | `#sanctuaryToastHost` | `.sc-toast-host`, `.sc-toast` (`.is-visible` / `.is-leaving`, mounted via `window.showSanctuaryToast`) |
| **Global Confirm Dialogs** | `[data-sc-dialog="confirm"]`, `[data-sc-dialog="delete-activity"]`, `[data-sc-dialog-panel]` | `#sanctuaryConfirmModal`, `#scModalTitle`, `#scModalDesc`, `#scModalConfirmBtn`, `#delActivityModal`, `#confirmDelActivityBtn`, `#m3GlobalConfirmModal` | Server-rendered and runtime confirmation dialogs (`role="dialog" aria-modal="true"`) |
| **Global Media Lightbox** | `[data-sc-dialog="lightbox"]`, `[data-sc-dialog-panel]` | `#m3GalleryLightbox`, `#m3LbStage`, `#m3LbClose`, `#m3LbPrev`, `#m3LbNext`, `#m3LbDots` | Created on demand by `core.js`: `.m3-lb-backdrop` (`.open`), `.m3-lb-stage`, `.m3-lb-nav`, `.m3-lb-dots` |

### 6.2 Shared UI & Rich Media Components (`cards.rs` & `core.js`)

| Category | Contract Attributes / IDs | Core Classes | Purpose |
| :--- | :--- | :--- | :--- |
| **Core M3 Primitives** | — | `.m3-card`, `.m3-btn`, `.m3-btn-tonal`, `.icon-pill-btn`, `.like-pill-btn`, `.back-link`, `.m3-field`, `.m3-input`, `.m3-segmented-track`, `.m3-seg-btn`, `.subpage-header`, `.empty-meteor` | Shared cards, buttons, form controls, segmented switches, subpage headers, empty states |
| **Comments & Likes** | `#comment-{uid}`, `data-likes`, `data-comments`, `data-views` | `.card-comments-list`, `.card-comment-item`, `.comment-input-box`, `.qz-action-bar`, `.qz-likes-row`, `.qz-comments-list`, `.qz-comment-line`, `.qz-comment-box`, `.qz-input-pill`, `.reply-target-name` | Shared like bars, comment lists, reply banners, and comment composers |
| **Markdown Content** | — | `.md-rich-body`, `.md-rich-target`, `.md-table-wrap`, `.md-table` | Rendered Markdown prose, responsive tables, and Highlight.js code blocks |
| **Custom Video Player** | `[data-sc-player="video"]`, `[data-sc-player-controls]`, `[data-sc-player-play]`, `[data-sc-player-progress]` | `.m3-video-wrap` (`.is-paused` / `.is-buffering`), `.m3-video-controls`, `.m3-vbtn`, `.m3-vtime`, `.m3-vseek-wrap`, `.m3-vseek`, `.m3-vbuffered`, `.m3-vrate-wrap`, `.m3-vvol-wrap`, `.m3-video-spinner`, `.m3-video-osd` | Injected by `initSanctuaryVideoPlayers()` around `<video controls>` |
| **Link Preview Cards** | — | `.lp-cards-stack`, `.lp-card-link`, `.lp-card-skeleton`, `.lp-card-hero`, `.lp-card-compact`, `.lp-card-x`, `.lp-card-github`, `.lp-card-web` | Lazy-loaded external link cards (hero video, compact, X post, GitHub, web snapshot) |
| **M3 Emoji Picker** | `#emojiPickerPopover`, `#liveEmojiPopover` | `.m3-emoji-popover`, `.m3-emoji-header`, `.m3-emoji-tabs`, `.m3-emoji-tab-indicator`, `.m3-emoji-pager`, `.m3-emoji-grid`, `.m3-emoji-btn`, `.m3-emoji-dots` | Shared swipeable category emoji picker for Guestbook and Live Chat |
| **Bottom Composer Bar** | `#gbBottomBar`, `#amaBottomBar` | `.bottom-composer-bar`, `.bottom-composer-inner` | Sticky bottom composer for Guestbook and AMA (lifts with mobile keyboard) |

### 6.3 Page-Specific DOM Components (By Route)

| Page & Route | Source Module | Sidebar / Reader / Dialog Hooks | Key IDs & Structural Classes |
| :--- | :--- | :--- | :--- |
| **Home** `/` | `home.rs` | Inherits shell & card hooks | Profile: `.owner-profile`, `.owner-avatar`, `.owner-name`, `.owner-badge`, `.owner-bio`, `.socials-row`, `.social-chip`; Live preview: `#homeLiveEntrySlot`, `.live-entry-card`, `#homeLivePreviewVideo`, `#homeLiveStatus`, `#homeLiveTitle`, `#homeLiveViewers`, `#homeLiveMuteBtn`, `#homeLivePreviewLink`; Feed: `#home-feed-container`, `.home-moment-body`, `.activity-tag`, `#home-load-more-wrap`, `#home-load-more-btn` |
| **Moments** `/moments` | `moments.rs` | `[data-sc-sidebar="expanded"]`, `[data-sc-sidebar-kind="moments-timeline"]` | Layout: `.moments-layout`, `.moments-cards-col`, `.moments-timeline-aside`, `#momentsTimelineNav`; Quick composer & rescan: `#moment-publisher-card`, `#new-moment-text`, `#new-moment-files`, `#globalRescanMomentsBtn`; Feed: `#moments-cards-list`, `#moment-{id}`, `.qz-header`, `.qz-body-text`, `.qz-media-tile`, `#moments-ym-jump-banner`, `#moments-load-more-wrap` |
| **Logs List** `/logs` | `logs.rs` | `[data-sc-sidebar="expanded"]`, `[data-sc-sidebar-kind="timeline"]` | Layout: `.logs-layout`, `.logs-cards-col`, `.logs-timeline-aside`, `#logsTimelineNav`, `#tlActivePill`; Cards: `.log-timeline-card`, `#log-card-{id}`, `.log-card-title`, `.log-card-summary`, `.log-tags-wrap`, `.log-tag-pill` |
| **Log Reader** `/log/{id}` | `logs.rs`, `markdown.rs` | `[data-sc-reader-layout]`, `[data-sc-reader="article"]`, `[data-sc-reader-body]`, `[data-sc-reader-toc]`, `[data-sc-sidebar="expanded"]`, `[data-sc-sidebar-kind="toc"]` | Layout: `.log-detail-layout`; Article: `#logArticleBody.md-rich-body`, `#sec-h-{n}`; TOC sidebar: `.logs-timeline-aside`, `#logTocNav`, `#tocActivePill`, `#tocProgressBar`, `.tl-progress-track` |
| **Albums List** `/albums` | `albums.rs` | `[data-sc-dialog="album-trash"]`, `[data-sc-dialog-panel]` | Header & grid: `.albums-header`, `.albums-showcase-grid`, `.album-showcase-item`, `.album-stack-stage`, `.album-stack-front`, `.album-stack-back`; Trash dialog: `#albumTrashModal`, `#albumTrashCountBadge` |
| **Album Detail** `/album/{id}` | `albums.rs` | `[data-sc-dialog="lightbox"]`, `[data-sc-dialog-panel]` | Hero: `.album-detail-hero`, `.album-hero-bg-media`, `.album-hero-topbar`, `#toggleAlbumManageBtn`, `#deleteAlbumHeroBtn`; Grid: `.album-square-grid`, `.album-square-tile`, `.album-add-tile`, `#albumQuickAddBtn`, `.album-tile-del-btn`; Lightbox: `#photoLightbox`, `#lbStageCard`, `#lbMediaSlot`, `#lbDescZone`, `#lbDescText`, `#lbDescInput`, `#lbPrevBtn`, `#lbNextBtn`, `#lbDotsRow` |
| **AMA** `/ama` | `ama.rs` | — | Masonry & cards: `#amaCountBadge`, `#amaListContainer`, `.ama-masonry`, `.ama-card-wrap`, `#amaCard-{id}`, `.ama-q-row`, `.ama-a-row`, `.ama-footer-bar`, `#amaEmptyState`; Composer: `#amaBottomBar`, `#amaForm`, `#amaQuestionInput`, `#amaStyleSelect`, `#amaSendBtn` |
| **Guestbook** `/guestbook` | `guestbook.rs` | — | Wall: `.wall-header`, `.wall-title`, `#gbCountLabel`, `#guestbookList`, `.gb-wall-stage`; Composer: `#gbBottomBar`, `#guestbookForm`, `#gbInput`, `#emojiToggleBtn`, `#emojiPickerPopover` |
| **Live Room** `/live` | `live.rs` | `[data-sc-player="live"]`, `[data-sc-player-controls]`, `[data-sc-player-play]`, `[data-sc-sidebar="expanded"]`, `[data-sc-sidebar-kind="live-chat"]` | Stage: `#liveStage`, `#liveVideo`, `#liveDanmakuLayer`; Controls: `#livePlayPauseBtn`, `#liveDuration`, `#liveQualityWrap`, `#liveQualityBtn`, `#liveQualityMenu`, `#livePipBtn`, `#liveFullscreenBtn`; Danmaku popovers: `#liveDmToggleBtn`, `#liveDmSettingsBtn`, `#liveDmSettingsPopover`, `#liveDmColorBtn`, `#liveDmColorPopover`; Description: `#liveRoomDescRow`, `#liveRoomDesc`, `#liveDescEditBtn`, `#liveDescEditForm`; Chat sidebar: `.live-chat-sidebar`, `#liveChatList`, `#liveChatMessages`, `#liveChatForm`, `#liveChatInput`, `#liveEmojiBtn`, `#liveEmojiPopover` |
| **Login & Profile** `/login`, `/profile` | `login.rs` | — | Auth form: `#authForm`, `#tabLogin`, `#tabRegister`, `#usernameInput`, `#passwordInput`, `#pwdRuleBox`, `#xAuthBtn`, `#submitBtn`; Avatar cropper: `#avatarFieldBlock`, `#uploadTriggerCard`, `#cropperPanel`, `#cropStage`, `#cropCanvas`, `#zoomSlider`; Zone settings: `#zsBlogName`, `#zsNickname`, `#zsBio`, `#zsSocials`, `#zsMomentCardStyle`, `#zsIntroMd`, `#zsIntroPreview`, `#saveZoneSettingBtn` |
| **Edit Moments** `/edit/moments` | `edit_moments.rs` | — | `.compose-card`, `.compose-topbar`, `#composeText`, `#composeMediaGrid`, `#composeMediaInput`, `#composePublishBtn` |
| **Edit Diaries** `/edit/diaries` | `edit_diaries.rs` | `[data-sc-sidebar="expanded"]`, `[data-sc-sidebar-kind="editor-outline"]` | `.editor-workbench`; Outline sidebar: `.outline-sidebar`, `#diaryTocList`, `#outlineCount`; Editor pane: `.editor-main-pane`, `.md-toolbar`, `.view-mode-pills`, `#editorSplitBody`, `#lineGutter`, `#diaryTextarea`, `#splitResizer`, `#diaryLivePreview`, `.editor-statusbar`, `#wordCountLabel`, `#cursorPosLabel`, `#ideaQuickFixPop`, `#publishDiaryBtn` |
| **Edit Albums** `/edit/albums` | `edit_albums.rs` | — | `#tabNewAlbum`, `#tabAppendAlbum`, `#paneNewAlbum`, `#paneAppendAlbum`, `#newAlbumName`, `#newAlbumDesc`, `#newAlbumFiles`, `#createAlbumBtn`, `#targetAlbumSelect`, `#appendAlbumFiles`, `#appendAlbumBtn` |
