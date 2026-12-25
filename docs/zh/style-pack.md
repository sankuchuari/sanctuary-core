# `.style` 网页样式组件包编写规范

[English](../en/style-pack.md) | **简体中文** · [返回首页](../../README.md) · [使用说明](./usage.md) · [OBS 直播配置](./obs-streaming.md)

Sanctuary Core 将网页前端的样式、交互脚本与静态背景图统一封装为可迁移的 **`.style` 样式组件包**，集中存放在项目根目录的 `styles/` 下。内置默认主题包为 **`styles/Material-Design-3.style/`**。

其他开发者 Fork 项目或分享主题时，只需复制、修改或新增一个 `<主题名>.style` 文件夹，并在 `setting.json` 中切换 `style_pack` 即可完成整套网页外观迁移，无需修改任何 Rust 源码。

---

## 1. 组件包目录结构

每个 `.style` 组件包都是一个独立目录，命名为 `<pack-name>.style`：

```text
styles/
└── Material-Design-3.style/
    ├── manifest.json           # 组件包清单、背景图、动效、无障碍与声明式令牌配置（核心入口）
    ├── backgrounds/            # 网页静态背景图摆放目录（通过 /style-assets/backgrounds/* 访问）
    │   ├── README.md           # 背景图摆放快捷说明
    │   ├── light.webp          # （示例）日间模式背景图
    │   └── dark.webp           # （示例）夜间模式背景图
    ├── assets/                 # 主题私有静态资源（通过 /style-assets/assets/* 访问）
    │   ├── icons/              # 图标（.svg / .png / .ico 等）
    │   ├── images/             # 插图与装饰图片
    │   └── fonts/              # 网页字体（.woff2 / .woff / .ttf / .otf）
    ├── styles/                 # 模块化 CSS 文件（按 manifest.json 顺序合并压缩）
    │   ├── base.css            # 主题色变量、全局基础排版与布局框架
    │   ├── background.css      # 静态背景层 (#sanctuaryBgImage) 与 Canvas 动效层样式
    │   ├── cards.css           # 内容卡片、文章与动态皮肤
    │   └── cursor.css          # 自定义跟随光标样式
    └── scripts/                # 前端交互与动效脚本（按 manifest.json 顺序合并压缩）
        ├── core.js             # 页面核心交互、主题切换、媒体播放与内容渲染
        ├── background.js       # Canvas 动态几何背景脚本
        └── cursor.js           # 自定义光标交互脚本
```

> **加载、缓存与生效机制**：服务端通过 `OnceLock<LoadedStylePack>` 在**进程启动后首次请求时**从磁盘读取 `styles/<style_pack>.style/`，一次性完成 `manifest.json` 解析、CSS/JS 拼装压缩与内容哈希缓存（不逐请求重复读盘，便于配合 `immutable` ETag 强缓存）。因此**修改 `manifest.json`、`styles/*.css`、`scripts/*.js` 或切换 `setting.json` 中的 `style_pack` 后，需要重启 Sanctuary Core 进程才会重新加载**；`backgrounds/` 与 `assets/` 下的静态文件则通过 `/style-assets/*` 按需从磁盘提供。若磁盘主题包缺失或清单损坏，服务端会自动回退到编译期内置的 `Material-Design-3.style`，保证站点永不白屏。

---

## 2. `manifest.json` 规范说明

`manifest.json` 定义了组件包的元信息、资源加载顺序、背景图策略、交互动效、全局动效参数、无障碍偏好以及声明式 CSS 令牌（所有新增字段均带默认值，完全向后兼容旧版清单）：

```json
{
  "name": "Material-Design-3",
  "display_name": "Material Design 3",
  "version": "1.0.0",
  "author": "Sanctuary Project",
  "description": "Sanctuary Core 默认 Material Design 3 动态色相主题包，支持自定义静态背景图以及动态几何画布的关闭或叠加。",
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

### 字段详解

- **`name` / `display_name` / `version` / `author` / `description`**：组件包标识与展示元数据。
- **`styles`**：CSS 相对路径数组，服务端按顺序拼接、压缩输出；最小覆写主题可直接引用内置基础层文件（如 `styles/base.css`），磁盘缺失时自动复用内嵌兜底资源。
- **`scripts`**：JS 相对路径数组，服务端按顺序拼接、压缩输出。
- **`background`**：静态背景图与 Canvas 动效组合控制区（详见第 3 节）。
- **`effects.enable_custom_cursor`**：是否启用自定义跟随光标（`true` / `false`；设为 `false` 时自动跳过 `cursor.css` 与 `cursor.js`）。
- **`motion`**：全局动效配置：
  - `enabled`：主题级强制动效总开关（`false` 时拥有最高优先级，覆盖浏览器本地 `sanctuary_motion=normal`；不仅将全站 CSS 动画与过渡时长压至 `0.01ms` 并关闭平滑滚动，还会停止 Canvas 背景与自定义光标的 `requestAnimationFrame` 循环并跳过开屏/灯箱/主题切换 JS 动画）。
  - `duration_scale`：时长倍率（有效区间 `0.25..=3.0`，默认 `1.0`；按比例缩放 `--sc-motion-fast/normal/slow`）。
  - `easing`：全局默认缓动曲线（映射至 `--sc-motion-ease`）。
- **`accessibility`**：无障碍增强配置：
  - `high_contrast`：默认是否启用高对比度边框与焦点环增强。
  - `respect_reduced_motion`：当 `motion.enabled` 为 `true` 且用户未手动覆盖时，是否尊重系统 `prefers-reduced-motion: reduce` 偏好（默认 `true`）。
- **`tokens`**：声明式 CSS 自定义属性覆写映射（无需写整套 CSS 即可覆写 `--brand-hue`、`--sc-*` 等令牌；完整 12 类令牌清单见 [`docs/THEME_CONTRACT.md`](../THEME_CONTRACT.md)）。
  - **CSS 令牌安全校验规则**：键名必须以 `--` 开头且仅含 ASCII 字母、数字、`-` 与 `_`；值长度不超过 `256` 字节，禁止空值、`;`、`{`、`}`、`/*`、`*/`、换行符，以及 `</style`、`expression(`、`javascript:` 等注入载荷。不合规条目会在构建期被过滤，并由 `--validate-style` 报出 `INVALID_TOKEN_NAME` / `UNSAFE_TOKEN_VALUE` 错误。

---

## 3. 网页背景图、静态资源白名单与动效叠加规则

网页底层 DOM 结构固定为两层叠加（由 `src/web/page/shell.rs` 渲染）：

```html
<!-- 底层：静态背景图与可读性遮罩 -->
<div id="sanctuaryBgImage" aria-hidden="true"></div>
<!-- 顶层：可选的 Canvas 几何动效 -->
<canvas id="bgTrianglesCanvas" aria-hidden="true"></canvas>
```

### 3.1 摆放背景图与 `assets/` 静态资源

1. **背景图（`backgrounds/`）**：将图片放入当前组件包的 `backgrounds/` 目录，通过 `/style-assets/backgrounds/<文件名>` 提供访问。允许扩展名：`.jpg`、`.jpeg`、`.png`、`.webp`、`.avif`、`.gif`、`.svg`。
2. **主题私有资源（`assets/`）**：将图标、装饰图或自定义字体放入 `assets/`（如 `assets/fonts/inter.woff2`、`assets/icons/logo.svg`），在 CSS 中通过 `url('/style-assets/assets/...')` 引用。允许扩展名：上述图片格式 + `.ico` + `.woff2` / `.woff` / `.ttf` / `.otf`。
3. **路径安全白名单**：`/style-assets/*` 严格拒绝 `..`、绝对路径、以 `.` 开头的隐藏文件/目录，以及 `manifest.json`、`scripts/`、`styles/`、`.js` / `.json` 等非静态媒体文件。
4. 在 `manifest.json` 的 `background` 字段中填入背景图文件名即可（仅填文件名或 `backgrounds/<文件名>` 均可）。

### 3.2 三种常见背景组合方案

| 场景 | `image_light` / `image_dark` | `enable_canvas_effect` | 效果 |
| :--- | :--- | :--- | :--- |
| **纯动效（默认）** | 均留空 `""` | `true` | 仅显示默认主题底色与动态 Canvas 几何背景 |
| **纯静态背景图（关闭动效）** | 填入图片文件名 | **`false`** | 隐藏 Canvas 动效层，仅显示静态背景图 + 可读性遮罩 |
| **静态背景图 + 叠加动效** | 填入图片文件名 | **`true`** | 静态背景图在底层，半透明 Canvas 动效叠加在背景图上方 |

### 3.3 背景视觉微调参数

- **`image_light` / `image_dark`**：分别指定日间与夜间模式的背景图；如果只填了 `image_light`，夜间模式会自动复用该图片并叠加 `overlay_scrim_dark` 暗色遮罩。
- **`size` / `position`**：对应 CSS `background-size`（如 `cover`、`contain`）与 `background-position`（如 `center center`、`center top`）。
- **`opacity`**：背景图透明度（`0.0` – `1.0`）。
- **`blur_px`**：背景图高斯模糊半径（像素，如 `4.0` 可做出柔和磨砂壁纸效果）。
- **`overlay_scrim_light` / `overlay_scrim_dark`**：日/夜间可读性遮罩层颜色，保证前景卡片与文字在复杂背景图上依然清晰可读；不需要遮罩时可设为 `"transparent"`。

---

## 4. 如何制作、校验并切换自定义 `.style` 组件包

1. **生成最小骨架**（推荐，仅覆写你关心的令牌与 CSS，自动复用内置基础层）：
   ```bash
   sanctuary-core --init-style My-Custom-Theme
   ```
   也可以直接复制仓库内置的最小骨架 `styles/Minimal-Template.style/`，或完整复制 `styles/Material-Design-3.style/` 做全量重制。
2. **修改清单与覆写样式**：编辑 `styles/My-Custom-Theme.style/manifest.json`（配置 `tokens`、`motion`、`accessibility`、`background` 与 `effects`）和 `styles/My-Custom-Theme.style/styles/overrides.css`（完整 12 类 `--sc-*` 令牌说明见 [`docs/THEME_CONTRACT.md`](../THEME_CONTRACT.md)）。
3. **CLI 静态校验**：在启用前校验清单语法、路径穿越防护、缺失文件、`/style-assets/*` 白名单及 CSS 令牌防注入规则：
   ```bash
   sanctuary-core --validate-style styles/My-Custom-Theme.style
   ```
4. **启用并重启生效**：
   - 在 `setting.json`（或桌面端 **设置 → 配置设置**）中将 `style_pack` 修改为 `"My-Custom-Theme"`（无需写 `.style` 后缀）。
   - 修改主题包文件或 `manifest.json` 后，需要**重启 Sanctuary Core 服务**，才能重新加载主题配置和资源（重启后再刷新浏览器查看新样式）。

---

## 5. 安全边界与开发注意事项

### 5.1 自定义 JS 的安全边界（信任模型）

当前 `.style` 中的 `scripts` 会在启动时拼接并作为**站点同源脚本**在浏览器中运行。`/style-assets/*` 路径白名单与 CSS 令牌校验只能保护静态资源路由与样式注入面，**并不能限制主题 JavaScript 的执行权限**。因此必须遵循以下信任边界：

- **`.style` 是可信代码包，而非不可信插件沙箱**：主题脚本拥有与主站脚本相同的 DOM 与同源请求权限。
- **禁止普通访客上传并直接激活主题包**：主题包安装、导入与切换仅限站长在本地磁盘或桌面端完成。
- **第三方主题发布与安装前必须经过代码审核**：重点审计 `scripts/*.js` 是否存在外发 Cookie/会话、劫持表单或加载未受信任外链脚本的行为。
- **核心业务 API 不应被主题脚本覆写**：登录鉴权、点赞、评论、媒体上传、直播推拉流等核心交互由主程序负责，主题脚本仅应聚焦视觉与动效增强。

### 5.2 开发与迁移建议

- **禁止跨目录路径引用**：`manifest.json` 中的 `styles`、`scripts` 和 `background` 路径仅允许引用当前 `.style` 包内的相对路径，任何包含 `..` 或绝对路径的引用都会被安全校验拦截。
- **优先使用语义化 `data-sc-*` DOM 契约钩子**：服务端模板与默认运行时已全站预埋 `[data-sc-container]`、`[data-sc-nav]`、`[data-sc-sidebar]`、`[data-sc-reader]`、`[data-sc-dialog]`、`[data-sc-toast-host]`、`[data-sc-player]`、`[data-sc-popover]` 以及 `html[data-motion="reduced"]` / `html[data-contrast="high"]` 钩子（并暴露 `window.showSanctuaryToast`）。编写自定义主题时优先针对这些稳定属性选择器与 `--sc-*` 令牌覆写，同时保留 `#sanctuaryBgImage`、`#bgTrianglesCanvas`、`#sanctuaryToastHost` 等核心节点 ID（完整契约见 [`docs/THEME_CONTRACT.md`](../THEME_CONTRACT.md)）。
- **图片体积建议**：网页背景图推荐使用 `.webp` 或 `.avif` 格式，单张大小控制在 `300 KB – 1.5 MB` 以内，以获得最佳首屏加载体验。

---

## 6. Sanctuary Core 全站网页 DOM 组件清单

本清单覆盖 Sanctuary Core 全部网页模板与运行时动态注入的 DOM 组件，方便 `.style` 主题作者快速定位目标节点。编写样式时推荐优先级：**`--sc-*` CSS 变量 > `[data-sc-*]` 语义契约属性 > 稳定 `#id` > 默认类名**。

### 6.1 文档根状态与全局壳层（所有页面共有，`src/web/page/shell.rs`）

| 组件模块 | 稳定契约属性 / 状态 | 核心节点 ID | 默认类名 / 说明 |
| :--- | :--- | :--- | :--- |
| **文档根状态** | `html[data-theme="dark"]`、`html[data-motion="reduced"]`、`html[data-contrast="high"]` | — | 另含状态类 `html.sanctuary-splash-active`（开屏中）、`html.is-color-dragging`（拖拽色相滑块中） |
| **背景与光标层** | — | `#sanctuaryBgImage`、`#bgTrianglesCanvas`、`#sanctuaryCursorDot`、`#sanctuaryCursorRing` | 静态壁纸层、Canvas 几何动效层、自定义跟随光标圆点与外环 |
| **开屏与 PJAX 容器** | — | `#sanctuarySplash`、`#sanctuarySplashCanvas`、`#pjaxProgressBar`、`#pjaxMain` | `.splash-center` / `.splash-ring`；`#pjaxMain` 在切换页面时挂载 `.pjax-leaving` / `.pjax-entering` |
| **全局主容器** | `[data-sc-container]` | — | `.container`（受 `--sc-container-width-*` 响应式变量控制） |
| **顶部导航栏** | `[data-sc-nav="topbar"]` | `#stdClock` | `.top-bar`、`.top-left-group`、`.top-clock`、`.blog-title`、`.top-actions` |
| **顶栏音乐胶囊** | `[data-sc-player="music"]`、`[data-sc-player-controls]`、`[data-sc-player-play]`、`[data-sc-player-progress]` | `#musicPlayerWrap`、`#mpCoverBtn`、`#mpCoverSlot`、`#mpPrevBtn`、`#mpPlayPauseBtn`、`#mpNextBtn`、`#mpSeekBar`、`#mpTimeText`、`#mpListBtn`、`#mpPlaylistPop`、`#mpUploadInput` | `.mp-wrap`（展开态 `.expanded`、播放态 `.is-playing`、就绪态 `.ready`）、`.mp-pill`、`.mp-seek`、`.mp-playlist-pop` |
| **主题与色相浮层** | `[data-sc-popover="theme"]` | `#paletteToggleBtn`、`#themeModeBtn`、`#iconSun`、`#iconMoon`、`#themePopover`、`#hueRangeInput`、`#hueValueLabel` | `.theme-popover`（展开态 `.open`）、`.swatch-row`、`.swatch-btn`、`.hue-slider` |
| **空间分区导航** | `[data-sc-nav="tabs"]`、`[data-sc-nav-item="moments\|logs\|albums\|ama"]` | — | `.nav-grid`（包含说说、日志、相册、匿问箱 4 个分区磁贴） |
| **博主快捷悬浮按钮** | — | `#ownerFabBtn`、`#ownerFabMenu` | `.fab-menu-item`（仅博主登录时渲染） |
| **全局 Toast 通知** | `[data-sc-toast-host]`、`[data-sc-toast]`、`[data-sc-toast-type]` | `#sanctuaryToastHost` | `.sc-toast-host`、`.sc-toast`（由 `window.showSanctuaryToast` 挂载，状态类 `.is-visible` / `.is-leaving`） |
| **全局确认与删除弹窗** | `[data-sc-dialog="confirm"]`、`[data-sc-dialog="delete-activity"]`、`[data-sc-dialog-panel]` | `#sanctuaryConfirmModal`、`#scModalTitle`、`#scModalDesc`、`#scModalConfirmBtn`、`#delActivityModal`、`#confirmDelActivityBtn`、`#m3GlobalConfirmModal` | 服务端预置确认/删动态弹窗及运行时通用确认框，均包含 `role="dialog" aria-modal="true"` |
| **全站通用媒体灯箱** | `[data-sc-dialog="lightbox"]`、`[data-sc-dialog-panel]` | `#m3GalleryLightbox`、`#m3LbStage`、`#m3LbClose`、`#m3LbPrev`、`#m3LbNext`、`#m3LbDots` | 由 `core.js` 运行时按需创建，类 `.m3-lb-backdrop`（展开态 `.open`）、`.m3-lb-stage`、`.m3-lb-nav`、`.m3-lb-dots` |

### 6.2 跨页面通用业务与富媒体组件（`cards.rs` & `core.js`）

| 组件类别 | 稳定契约属性 / ID | 核心类名 | 用途说明 |
| :--- | :--- | :--- | :--- |
| **基础 M3 控件** | — | `.m3-card`、`.m3-btn`、`.m3-btn-tonal`、`.icon-pill-btn`、`.like-pill-btn`、`.back-link`、`.m3-field`、`.m3-input`、`.m3-segmented-track`、`.m3-seg-btn`、`.subpage-header`、`.empty-meteor` | 全站卡片、按钮、表单输入、分段切换、子页头与空状态占位 |
| **评论与点赞区** | `#comment-{uid}`、`data-likes`、`data-comments`、`data-views` | `.card-comments-list`、`.card-comment-item`、`.comment-input-box`、`.qz-action-bar`、`.qz-likes-row`、`.qz-comments-list`、`.qz-comment-line`、`.qz-comment-box`、`.qz-input-pill`、`.reply-target-name` | 说说、日志、首页动态共用的点赞栏、评论列表、回复条与输入框 |
| **Markdown 正文** | — | `.md-rich-body`、`.md-rich-target`、`.md-table-wrap`、`.md-table` | 日志与简介富文本渲染容器、横向滚动表格与 Highlight.js 代码块 |
| **自定义视频播放器** | `[data-sc-player="video"]`、`[data-sc-player-controls]`、`[data-sc-player-play]`、`[data-sc-player-progress]` | `.m3-video-wrap`（`.is-paused` / `.is-buffering`）、`.m3-video-controls`、`.m3-vbtn`、`.m3-vtime`、`.m3-vseek-wrap`、`.m3-vseek`、`.m3-vbuffered`、`.m3-vrate-wrap`、`.m3-vvol-wrap`、`.m3-video-spinner`、`.m3-video-osd` | `initSanctuaryVideoPlayers()` 自动接管页面内 `<video controls>` 生成的统一控件 |
| **外链富媒体卡片** | — | `.lp-cards-stack`、`.lp-card-link`、`.lp-card-skeleton`、`.lp-card-hero`、`.lp-card-compact`、`.lp-card-x`、`.lp-card-github`、`.lp-card-web` | `SanctuaryLinkPreview` 自动识别正文外链后懒加载生成的 5 类卡片（视频大图、紧凑卡片、X 推文、GitHub、网页快照） |
| **M3 表情选择器** | `#emojiPickerPopover`、`#liveEmojiPopover` | `.m3-emoji-popover`、`.m3-emoji-header`、`.m3-emoji-tabs`、`.m3-emoji-tab-indicator`、`.m3-emoji-pager`、`.m3-emoji-grid`、`.m3-emoji-btn`、`.m3-emoji-dots` | 留言板与直播间共用的分组可滑动表情浮层 |
| **底部悬浮输入栏** | `#gbBottomBar`、`#amaBottomBar` | `.bottom-composer-bar`、`.bottom-composer-inner` | 留言板与匿问箱底部固定输入栏（移动端自动随软键盘抬升） |

### 6.3 各页面专属 DOM 组件清单（按路由分组）

| 页面与路由 | 源码模块 | 侧栏 / 阅读器 / 弹窗契约属性 | 核心节点 ID 与主要结构类名 |
| :--- | :--- | :--- | :--- |
| **首页** `/` | `home.rs` | 继承壳层与卡片钩子 | 博主资料卡：`.owner-profile`、`.owner-avatar`、`.owner-name`、`.owner-badge`、`.owner-bio`、`.socials-row`、`.social-chip`；直播预览卡：`#homeLiveEntrySlot`、`.live-entry-card`、`#homeLivePreviewVideo`、`#homeLiveStatus`、`#homeLiveTitle`、`#homeLiveViewers`、`#homeLiveMuteBtn`、`#homeLivePreviewLink`；动态流：`#home-feed-container`、`.home-moment-body`、`.activity-tag`、`#home-load-more-wrap`、`#home-load-more-btn` |
| **说说** `/moments` | `moments.rs` | `[data-sc-sidebar="expanded"]`、`[data-sc-sidebar-kind="moments-timeline"]` | 布局：`.moments-layout`、`.moments-cards-col`、`.moments-timeline-aside`、`#momentsTimelineNav`；快捷发布与扫描：`#moment-publisher-card`、`#new-moment-text`、`#new-moment-files`、`#globalRescanMomentsBtn`；卡片列表：`#moments-cards-list`、`#moment-{id}`、`.qz-header`、`.qz-body-text`、`.qz-media-tile`、`#moments-ym-jump-banner`、`#moments-load-more-wrap` |
| **日志列表** `/logs` | `logs.rs` | `[data-sc-sidebar="expanded"]`、`[data-sc-sidebar-kind="timeline"]` | 布局：`.logs-layout`、`.logs-cards-col`、`.logs-timeline-aside`、`#logsTimelineNav`、`#tlActivePill`；卡片：`.log-timeline-card`、`#log-card-{id}`、`.log-card-title`、`.log-card-summary`、`.log-tags-wrap`、`.log-tag-pill` |
| **日志详情** `/log/{id}` | `logs.rs`、`markdown.rs` | `[data-sc-reader-layout]`、`[data-sc-reader="article"]`、`[data-sc-reader-body]`、`[data-sc-reader-toc]`、`[data-sc-sidebar="expanded"]`、`[data-sc-sidebar-kind="toc"]` | 双栏布局：`.log-detail-layout`；正文：`#logArticleBody.md-rich-body`、`#sec-h-{n}`；目录侧栏：`.logs-timeline-aside`、`#logTocNav`、`#tocActivePill`、`#tocProgressBar`、`.tl-progress-track` |
| **相册列表** `/albums` | `albums.rs` | `[data-sc-dialog="album-trash"]`、`[data-sc-dialog-panel]` | 页头与网格：`.albums-header`、`.albums-showcase-grid`、`.album-showcase-item`、`.album-stack-stage`、`.album-stack-front`、`.album-stack-back`；回收站弹窗：`#albumTrashModal`、`#albumTrashCountBadge` |
| **相册详情** `/album/{id}` | `albums.rs` | `[data-sc-dialog="lightbox"]`、`[data-sc-dialog-panel]` | 顶部 Hero：`.album-detail-hero`、`.album-hero-bg-media`、`.album-hero-topbar`、`#toggleAlbumManageBtn`、`#deleteAlbumHeroBtn`；媒体网格：`.album-square-grid`、`.album-square-tile`、`.album-add-tile`、`#albumQuickAddBtn`、`.album-tile-del-btn`；相册灯箱：`#photoLightbox`、`#lbStageCard`、`#lbMediaSlot`、`#lbDescZone`、`#lbDescText`、`#lbDescInput`、`#lbPrevBtn`、`#lbNextBtn`、`#lbDotsRow` |
| **匿名提问箱** `/ama` | `ama.rs` | — | 列表与瀑布流：`#amaCountBadge`、`#amaListContainer`、`.ama-masonry`、`.ama-card-wrap`、`#amaCard-{id}`、`.ama-q-row`、`.ama-a-row`、`.ama-footer-bar`、`#amaEmptyState`；底部提问栏：`#amaBottomBar`、`#amaForm`、`#amaQuestionInput`、`#amaStyleSelect`、`#amaSendBtn` |
| **留言板** `/guestbook` | `guestbook.rs` | — | 留言墙：`.wall-header`、`.wall-title`、`#gbCountLabel`、`#guestbookList`、`.gb-wall-stage`；底部发言栏：`#gbBottomBar`、`#guestbookForm`、`#gbInput`、`#emojiToggleBtn`、`#emojiPickerPopover` |
| **直播间** `/live` | `live.rs` | `[data-sc-player="live"]`、`[data-sc-player-controls]`、`[data-sc-player-play]`、`[data-sc-sidebar="expanded"]`、`[data-sc-sidebar-kind="live-chat"]` | 播放舞台：`#liveStage`、`#liveVideo`、`#liveDanmakuLayer`；控制栏：`#livePlayPauseBtn`、`#liveDuration`、`#liveQualityWrap`、`#liveQualityBtn`、`#liveQualityMenu`、`#livePipBtn`、`#liveFullscreenBtn`；弹幕配置：`#liveDmToggleBtn`、`#liveDmSettingsBtn`、`#liveDmSettingsPopover`、`#liveDmColorBtn`、`#liveDmColorPopover`；简介：`#liveRoomDescRow`、`#liveRoomDesc`、`#liveDescEditBtn`、`#liveDescEditForm`；聊天侧栏：`.live-chat-sidebar`、`#liveChatList`、`#liveChatMessages`、`#liveChatForm`、`#liveChatInput`、`#liveEmojiBtn`、`#liveEmojiPopover` |
| **登录与个人中心** `/login`、`/profile` | `login.rs` | — | 认证表单：`#authForm`、`#tabLogin`、`#tabRegister`、`#usernameInput`、`#passwordInput`、`#pwdRuleBox`、`#xAuthBtn`、`#submitBtn`；头像裁剪：`#avatarFieldBlock`、`#uploadTriggerCard`、`#cropperPanel`、`#cropStage`、`#cropCanvas`、`#zoomSlider`；博主空间设置：`#zsBlogName`、`#zsNickname`、`#zsBio`、`#zsSocials`、`#zsMomentCardStyle`、`#zsIntroMd`、`#zsIntroPreview`、`#saveZoneSettingBtn` |
| **编辑说说** `/edit/moments` | `edit_moments.rs` | — | `.compose-card`、`.compose-topbar`、`#composeText`、`#composeMediaGrid`、`#composeMediaInput`、`#composePublishBtn` |
| **编辑日志** `/edit/diaries` | `edit_diaries.rs` | `[data-sc-sidebar="expanded"]`、`[data-sc-sidebar-kind="editor-outline"]` | `.editor-workbench`、大纲侧栏 `.outline-sidebar` / `#diaryTocList` / `#outlineCount`、主编辑区 `.editor-main-pane` / `.md-toolbar` / `.view-mode-pills` / `#editorSplitBody` / `#lineGutter` / `#diaryTextarea` / `#splitResizer` / `#diaryLivePreview` / `.editor-statusbar` / `#wordCountLabel` / `#cursorPosLabel` / `#ideaQuickFixPop` / `#publishDiaryBtn` |
| **编辑相册** `/edit/albums` | `edit_albums.rs` | — | `#tabNewAlbum`、`#tabAppendAlbum`、`#paneNewAlbum`、`#paneAppendAlbum`、`#newAlbumName`、`#newAlbumDesc`、`#newAlbumFiles`、`#createAlbumBtn`、`#targetAlbumSelect`、`#appendAlbumFiles`、`#appendAlbumBtn` |
