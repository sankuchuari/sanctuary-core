# Sanctuary Core 主题包规范与 DOM 契约（Theme DOM Contract）

本文档定义了 Sanctuary Core `.style` 样式组件包的目录结构、静态资源白名单、标准化 CSS 变量（Design Tokens）以及稳定的 DOM 接口契约，帮助社区主题作者在不触碰核心业务逻辑的前提下安全、持久地自定义外观与动效。

## 1. 推荐目录结构

`sanctuary-style` 会按 `manifest.json` 中 `styles` 与 `scripts` 数组声明的顺序拼装并压缩资源，支持**完整重制主题**与**轻量覆写主题**两种组织方式：

```text
My-Custom-Theme.style/
├── manifest.json             # 主题元数据、加载顺序、背景图与动效开关
├── backgrounds/              # 日/夜间静态背景图（通过 /style-assets/backgrounds/... 访问）
│   ├── light.webp
│   └── dark.webp
├── styles/                   # 模块化 CSS（可按需增减文件，在 manifest.json 中声明顺序）
│   ├── base.css              # 变量与基础排版
│   ├── background.css        # 背景图与画布层
│   ├── layout.css            # 全局容器与网格
│   ├── navigation.css        # 顶栏与导航磁贴
│   ├── cards.css             # 说说/日志/相册卡片
│   ├── buttons.css           # 按钮与交互状态
│   ├── forms.css             # 输入框与编辑器
│   ├── dialogs.css           # 弹窗与灯箱
│   ├── notifications.css     # Toast 与提示条
│   ├── player.css            # 音乐与视频播放器
│   ├── typography.css        # 日志阅读器正文排版
│   ├── responsive.css        # 手机/平板/桌面响应式断点
│   └── cursor.css            # 自定义光标（受 effects.enable_custom_cursor 控制）
├── scripts/                  # 视觉与动效脚本（受 manifest.json 控制）
│   ├── core.js               # 当前 1.x 默认运行时脚本
│   ├── background.js         # 动态画布（受 background.enable_canvas_effect 控制）
│   ├── cursor.js             # 光标交互（受 effects.enable_custom_cursor 控制）
│   └── animations.js         # 可选页面动效增强
└── assets/                   # 主题私有图标、插图与字体（通过 /style-assets/assets/... 访问）
    ├── icons/
    ├── images/
    └── fonts/
```

## 2. `/style-assets/*` 静态资源访问规则

为防止路径穿越或脚本泄露，服务端 `/style-assets/*path` 仅放行以下目录与扩展名白名单：

- **允许目录**：`backgrounds/` 与 `assets/`（拒绝 `..`、绝对路径及任何以 `.` 开头的隐藏文件或目录）。
- **允许扩展名**：
  - `backgrounds/`：`jpg`、`jpeg`、`png`、`webp`、`avif`、`gif`、`svg`
  - `assets/`：上述图片格式 + `ico` + 网页字体（`woff2`、`woff`、`ttf`、`otf`）
- **禁止访问**：`manifest.json`、`scripts/`、`styles/` 以及 `.js` / `.json` / `.html` 等非静态媒体文件。

## 3. 标准化 CSS 变量（Design Tokens）与声明式扩展

通用外观优先通过 `--sc-*` CSS 变量或 `manifest.json` 的 `tokens` / `motion` / `accessibility` 声明式字段覆盖，而无需复制整套样式表。`Material-Design-3.style/styles/base.css` 已完整覆盖以下 12 类扩展能力并保持默认视觉零回归：

| 扩展方向 | 核心 CSS 变量 / 清单字段 | 默认值 | 说明 |
| :--- | :--- | :--- | :--- |
| **导航栏** | `--sc-nav-height` / `--sc-nav-tile-height` / `--sc-nav-position` / `--sc-nav-bg` / `--sc-nav-opacity` / `--sc-nav-blur` / `--sc-nav-hover-border` / `--sc-nav-hover-transform` | `54px` / `76px` / `relative` / `transparent` / `1` | 独立控制顶栏高度、定位（如 `sticky`）、透明度、毛玻璃与悬停反馈 |
| **侧边栏** | `--sc-sidebar-width` / `--sc-sidebar-collapsed-width` / `--sc-sidebar-transition` | `280px` / `64px` / `var(--sc-motion-normal) var(--sc-motion-ease)` | 配合 `[data-sc-sidebar]` 与 `[data-sc-sidebar="collapsed"]` 控制宽度与折叠过渡 |
| **按钮** | `--sc-btn-radius` / `--sc-btn-bg` / `--sc-btn-fg` / `--sc-btn-hover-opacity` / `--sc-btn-active-scale` | `999px` / M3 主色 / `0.92` / `0.98` | 统一控制形状、配色、悬停透明度与点击缩放反馈 |
| **输入框** | `--sc-input-radius` / `--sc-input-bg` / `--sc-input-border` / `--sc-input-focus-border` / `--sc-input-focus-ring` | `12px` / M3 表面与描边 / `none` | 控制表单输入框圆角、背景、边框与聚焦光环 |
| **弹窗与灯箱** | `--sc-dialog-backdrop` / `--sc-dialog-blur` / `--sc-dialog-max-width` / `--sc-dialog-radius` / `--sc-dialog-align` / `--sc-dialog-duration` | `rgba(8,9,12,0.84)` / `14px` / `min(88vw, 820px)` / `20px` | 控制灯箱与弹窗遮罩、模糊、尺寸、对齐与淡入时长 |
| **通知提示** | `--sc-toast-bg` / `--sc-toast-fg` / `--sc-toast-radius` / `--sc-toast-bottom` / `--sc-toast-duration` | 反转表面色 / `999px` / `24px` | 配合 `.sc-toast` 统一控制 Toast 样式、底边距与过渡动画 |
| **滚动条** | `--sc-scrollbar-width` / `--sc-scrollbar-thumb` / `--sc-scrollbar-track` / `--sc-scrollbar-radius` | `8px` / `outline-variant` / `transparent` / `999px` | 同时兼容标准 `scrollbar-color` 与 WebKit `::-webkit-scrollbar` |
| **文章阅读器** | `--sc-reader-max-width` / `--sc-reader-font-family` / `--sc-reader-font-size` / `--sc-reader-line-height` / `--sc-reader-toc-width` | `760px` / `--sc-font-sans` / `15px` / `1.75` / `220px` | 控制日志正文排版、宽度、字体、行距与目录栏宽 |
| **媒体播放器** | `--sc-player-controls-bg` / `--sc-player-accent` / `--sc-player-bar-height` / `--sc-player-btn-size` / `--sc-music-pill-bg` / `--sc-music-pill-radius` | `rgba(16,18,22,0.72)` / 主色 / `4px` / `28px` | 覆盖视频播放控制条、进度条、按钮与顶栏音乐胶囊 |
| **响应式布局** | `--sc-container-width-desktop` / `--sc-container-width-tablet` / `--sc-container-width-mobile` | `min(68vw, 1080px)` / `94vw` / `94vw` | 桌面（`>900px`）、平板（`<=900px`）、手机（`<=600px`）独立容器宽度 |
| **无障碍** | `accessibility.high_contrast` / `accessibility.respect_reduced_motion` / `html[data-contrast="high"]` / `html[data-motion="reduced"]` | `false` / `true` | 同时响应系统 `prefers-contrast: more` 与 `prefers-reduced-motion: reduce` |
| **动效配置** | `motion.enabled` / `motion.duration_scale` / `motion.easing` / `--sc-motion-fast` / `--sc-motion-normal` / `--sc-motion-slow` / `--sc-motion-ease` | `true` / `1.0` / `cubic-bezier(0.22, 1, 0.36, 1)` | 全局动效总开关、速度倍率（`0.25..=3.0`）与缓动曲线 |

### CLI 校验与最小骨架脚手架

仓库内置最小增量覆写骨架 `styles/Minimal-Template.style/`，同时主程序提供开箱即用的 CLI 工具：

```bash
# 1. 生成最小自定义 .style 主题包骨架（自动复用内置 Material-Design-3 基础层）
sanctuary-core --init-style My-Theme

# 2. 静态校验 manifest.json、路径穿越、/style-assets/* 白名单与 CSS 令牌安全
sanctuary-core --validate-style styles/My-Theme.style
```

### 无障碍支持约定

- 主题应尊重系统 `@media (prefers-reduced-motion: reduce)` 与 `@media (prefers-contrast: more)` 偏好；
- 主题应同时在默认日间模式与 `html[data-theme="dark"]` 夜间模式下保持文字与背景对比度达标。

## 4. Theme DOM Contract（稳定 DOM 接口契约）

为确保主程序升级时不破坏第三方主题，Sanctuary Core 承诺以下核心 DOM 节点与属性保持稳定：

1. **稳定核心节点 ID**：
   - 壳层与过渡：`#sanctuarySplash`、`#sanctuarySplashCanvas`、`#pjaxProgressBar`、`#pjaxMain`、`#sanctuaryToastHost`
   - 背景与光标层：`#sanctuaryBgImage`、`#bgTrianglesCanvas`、`#sanctuaryCursorDot`、`#sanctuaryCursorRing`
   - 顶栏与工具区：`#stdClock`、`#paletteToggleBtn`、`#themeModeBtn`、`#themePopover`、`#hueRangeInput`
   - 音乐播放器：`#musicPlayerWrap`、`#mpCoverBtn`、`#mpPlayPauseBtn`、`#mpPrevBtn`、`#mpNextBtn`、`#mpSeekBar`、`#mpPlaylistPop`
   - 内容卡片锚点：`#moment-{id}`、`#log-card-{id}`、`#comment-{uid}`
2. **稳定语义化 `data-sc-*` 契约钩子**（已全站预埋，推荐第三方主题优先以属性选择器挂载，避免耦合局部实现类名）：

| 区域 | 属性钩子 | 所在节点 / 说明 |
| :--- | :--- | :--- |
| **页面语义布局契约** | `body[data-sc-route="<route>"]` + `body[data-sc-layout="default\|wide\|blank\|article\|editor"]` | 全站 `<body>` 节点自动输出当前页面路由与语义布局类型；PJAX 导航与浏览器前进/后退时由核心运行时自动同步 `document.body` 属性（内置路由：`home`、`activity-detail`、`moments`、`logs`、`log-detail`、`log-not-found`、`albums`、`album-detail`、`album-not-found`、`ama`、`guestbook`、`live`、`login`、`edit-moments`、`edit-diaries`、`edit-albums`、`forbidden`） |
| **全局容器** | `[data-sc-container]` | 主壳层 `.container` |
| **语义区域（v2）** | `[data-sc-region="header"]` / `[data-sc-region="main"]` | 顶栏 `<header>` 与主内容区 `<main id="pjaxMain">`，用于主题布局与插件挂载定位 |
| **导航栏** | `[data-sc-nav="topbar"]` / `[data-sc-nav="tabs"]` / `[data-sc-nav-item="moments\|logs\|albums\|ama"]` | 顶栏 `<header>`、分区导航 `<nav>` 及 4 个分区链接 |
| **侧边栏** | `[data-sc-sidebar="expanded\|collapsed"]` + `[data-sc-sidebar-kind="timeline\|moments-timeline\|toc\|editor-outline\|live-chat"]` | 日志/说说时间轴、文章目录、编辑器大纲、直播聊天侧栏 |
| **文章阅读器** | `[data-sc-reader-layout]` / `[data-sc-reader="article"]` / `[data-sc-reader-body]` / `[data-sc-reader-toc]` | 日志详情页双栏布局、正文卡片、Markdown 正文容器与目录侧栏 |
| **弹窗与灯箱** | `[data-sc-dialog="confirm\|delete-activity\|album-trash\|lightbox"]` + `[data-sc-dialog-panel]` | 全站确认弹窗、删除动态弹窗、相册回收站弹窗、相册与通用灯箱（均带 `role="dialog" aria-modal="true"`） |
| **通知提示** | `[data-sc-toast-host]` / `[data-sc-toast]` / `[data-sc-toast-type]` | `#sanctuaryToastHost` 宿主与运行时 `window.showSanctuaryToast(message, { type, duration })` |
| **媒体播放器** | `[data-sc-player="music\|video\|live"]` / `[data-sc-player-controls]` / `[data-sc-player-play]` / `[data-sc-player-progress]` | 顶栏音乐胶囊、自定义视频播放器、直播间播放器控件 |
| **浮层面板** | `[data-sc-popover="theme"]` | 顶栏色调自定义浮层 `#themePopover` |
| **声明式事件委托（v2）** | `[data-sc-action="<action>"]` | 由宿主内置 `/static/runtime/{hash}.js` 统一捕获点击事件（内置 `like`、`theme-toggle`，支持主题通过 `SanctuaryTheme.registerAction` 扩展） |
| **无障碍与主题状态** | `html[data-theme="dark"]` / `html[data-motion="reduced"]` / `html[data-contrast="high"]` | 首屏脚本与 `matchMedia` 实时同步（支持 `localStorage` 键 `sanctuary_theme` / `sanctuary_motion` / `sanctuary_contrast` 覆盖） |

3. **稳定状态与交互属性**：
   - `html.sanctuary-splash-active`：开屏过渡状态；
   - `#pjaxMain.pjax-leaving` / `#pjaxMain.pjax-entering`：PJAX 页面切换钩子；
   - `data-ym`、`data-images`、`data-likes`、`data-comments`、`data-views`：动态卡片与统计数据属性。
   - 完整按页面与组件拆分的 DOM 节点清单（含全部路由、节点 ID、默认类名及运行时注入组件）请参见 [`docs/zh/style-pack.md` 第 6 节](./zh/style-pack.md#6-sanctuary-core-全站网页-dom-组件清单)（[English](./en/style-pack.md#6-complete-web-dom-component-inventory)）。
4. **职责边界与安全信任模型**：
   - **`.style` 是可信代码包，而非不可信插件沙箱**：`scripts` 会作为站点同源脚本执行，`/style-assets/*` 路径白名单与 CSS 令牌校验不能限制主题 JS 的执行权限；严禁允许普通访客上传并直接激活主题包，第三方主题发布与安装前必须经过代码审核；
   - **`.wasm` 安全红线（v2 起强制）**：`.style` 样式包严禁携带任何 `.wasm` 文件（校验器会返回阻断性错误 `DISALLOWED_WASM_IN_STYLE`），后端扩展逻辑必须通过独立插件分发；
   - **CSS 只负责展示**，不通过 CSS 隐藏或阻断关键业务表单与鉴权交互；
   - **主题 JS 不应覆写核心业务 API**（登录、点赞、评论、媒体上传、直播播放）；
   - **进程级缓存与重启重载**：`src/web/style_pack.rs` 通过 `OnceLock<LoadedStylePack>` 在进程首次加载时拼装、压缩并缓存 CSS/JS，修改 `manifest.json`、CSS/JS 或切换 `style_pack` 后需重启进程生效；
   - **容错兜底**：主题磁盘目录缺失或 `manifest.json` 解析失败时，`sanctuary-style` 自动回退至编译期内嵌的 `Material-Design-3.style`。

## 5. `v2.0.0-alpha.2` 主题契约 v2 能力与演进

自 `v2.0.0-alpha.1` / `v2.0.0-alpha.2` 起，Sanctuary Core 在保持 `.style` v1 100% 向后兼容的前提下，已落地以下主题契约 v2 能力（详见 [docs/PAGE_CUSTOMIZATION_V2.md](./PAGE_CUSTOMIZATION_V2.md) 与 [docs/STORAGE_V2.md](./STORAGE_V2.md)）：

- **`manifest_version: 2` 清单扩展**：支持 `manifest_version`（默认 `1`，允许 `1 | 2`）、可选 RFC 9562 UUIDv7 `id`、`api_version`、`recommended_plugins`（逐项强校验 UUIDv7）与 `settings_schema`；
- **三层 MiniJinja 模板引擎与 `theme.settings`（`alpha.2`）**：支持 `styles/<active>.style/templates/` → `templates/` → 内置模板（`layout.html`、`home.html`、`moments.html`、`diaries.html`）三级覆写，自动合并 `settings_schema` 默认值与 `config/theme_settings.json` 用户覆写项，并向模板暴露只读 `query(name, params)` 全局函数；
- **主题声明式数据表（`data/tables.json`，`alpha.2`）**：主题包可在 `data/tables.json` 中声明自定义表，宿主启动时自动建表（`theme_<id>_` 前缀隔离）并生成 `/api/query/{id}` 与 `/api/action/{id}` 端点；
- **CSS Cascade Layers 声明**：`build_theme_override_css` 顶部统一声明 `@layer reset, base, components, plugin, theme, utilities;`，消除 `!important` 样式覆盖冲突；
- **宿主内置运行时 `/static/runtime/{hash}.js`**：由服务端以 `immutable` + ETag 304 托管并在 `shell-js` 之前注入，提供 `window.SanctuaryTheme.register(...)`、`invokeAction(id, payload)`、`query(id, params)`、按路由自动取消的 `AbortController`，以及 `<button>` / `<form>` 的 `data-sc-action` 声明式动作委托（支持 `data-sc-payload`、`data-sc-param-*`、`data-sc-confirm`、`data-sc-busy`、`data-sc-reload`、`data-sc-reset` 与 `sanctuary:action:success` / `sanctuary:action:error` 自定义事件）；
- **后续演进（`v2.0.0-alpha.3` 及正式版前）**：将其余 SSR 页面（`albums`、`ama`、`guestbook`、`live`、`login`、详情页与编辑页）全部迁出至 MiniJinja 模板，并补充 `--dev` 热重载与主题设置面板自动渲染。
