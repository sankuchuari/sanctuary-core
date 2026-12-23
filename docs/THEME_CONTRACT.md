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

## 3. 标准化 CSS 变量（Design Tokens）

通用外观优先通过 CSS 变量覆盖，而无需向 `manifest.json` 堆砌过多细粒度字段。`Material-Design-3.style/styles/base.css` 已提供以下语义化默认变量：

| 类别 | CSS 变量 | 默认值 | 说明 |
| :--- | :--- | :--- | :--- |
| **色相与主题色** | `--brand-hue` / `--md-sys-color-*` | `32` / M3 色阶 | 全站动态色相与明暗色阶（夜间由 `html[data-theme="dark"]` 切换） |
| **容器与阅读宽度** | `--sc-container-width` / `--sc-reader-max-width` | `min(68vw, 1080px)` / `760px` | 主内容容器宽度与日志正文阅读宽度 |
| **导航与顶栏** | `--sc-nav-height` / `--sc-nav-tile-height` | `54px` / `76px` | 顶栏高度与四宫格导航磁贴高度 |
| **圆角层级** | `--sc-radius-sm` / `--sc-radius-md` / `--sc-radius-lg` / `--sc-radius-pill` | `12px` / `16px` / `20px` / `999px` | 输入框、媒体、卡片与胶囊按钮圆角 |
| **动效与缓动** | `--sc-motion-fast` / `--sc-motion-normal` / `--sc-motion-slow` / `--sc-motion-ease` | `0.15s` / `0.24s` / `0.42s` / `cubic-bezier(0.22, 1, 0.36, 1)` | 全局过渡速度与缓动曲线 |
| **滚动条** | `--sc-scrollbar-width` / `--sc-scrollbar-thumb` | `8px` / `var(--md-sys-color-outline-variant)` | 自定义滚动条尺寸与颜色 |
| **字体栈** | `--sc-font-sans` / `--sc-font-mono` | 系统无衬线 / 等宽字体 | 可配合 `assets/fonts/*.woff2` 覆盖 |

### 无障碍支持约定

- 主题应尊重系统 `@media (prefers-reduced-motion: reduce)` 偏好，在减少动态效果模式下禁用非必要位移动画与循环动效；
- 主题应同时在默认日间模式与 `html[data-theme="dark"]` 夜间模式下保持文字与背景对比度达标。

## 4. Theme DOM Contract（稳定 DOM 接口契约）

为确保主程序升级时不破坏第三方主题，Sanctuary Core 承诺以下核心 DOM 节点与属性保持稳定：

1. **稳定核心节点 ID**：
   - 壳层与过渡：`#sanctuarySplash`、`#sanctuarySplashCanvas`、`#pjaxProgressBar`、`#pjaxMain`
   - 背景与光标层：`#sanctuaryBgImage`、`#bgTrianglesCanvas`、`#sanctuaryCursorDot`、`#sanctuaryCursorRing`
   - 顶栏与工具区：`#stdClock`、`#paletteToggleBtn`、`#themeModeBtn`、`#themePopover`、`#hueRangeInput`
   - 音乐播放器：`#musicPlayerWrap`、`#mpCoverBtn`、`#mpPlayPauseBtn`、`#mpPrevBtn`、`#mpNextBtn`、`#mpSeekBar`、`#mpPlaylistPop`
   - 内容卡片锚点：`#moment-{id}`、`#log-card-{id}`、`#comment-{uid}`
2. **稳定状态与交互属性**：
   - `html[data-theme="light" | "dark"]`：明暗模式状态；
   - `html.sanctuary-splash-active`：开屏过渡状态；
   - `#pjaxMain.pjax-leaving` / `#pjaxMain.pjax-entering`：PJAX 页面切换钩子；
   - `data-ym`、`data-images`、`data-likes`、`data-comments`、`data-views`：动态卡片与统计数据属性。
3. **职责边界原则**：
   - **CSS 只负责展示**，不通过 CSS 隐藏或阻断关键业务表单与鉴权交互；
   - **主题 JS 不应覆写核心业务请求**（登录、点赞、评论、媒体上传、直播播放）；
   - **容错兜底**：主题磁盘目录缺失或 `manifest.json` 解析失败时，`sanctuary-style` 自动回退至编译期内嵌的 `Material-Design-3.style`。

## 5. 演进路线（规划至 `2.0.0` 大版本）

按照 [docs/VERSIONING.md](./VERSIONING.md)，以下涉及运行时契约升级的大改动将在 `2.0.0` 中统一推出（`1.x` 保持完全向后兼容）：

- 将核心业务交互脚本从 `.style/scripts/core.js` 剥离至主程序内置运行时，使主题脚本彻底只关注视觉与动效；
- 引入 `manifest_version: 2`，支持 `"extends"` 主题继承（轻量主题无需复制完整 CSS）与独立的 `mount()` / `unmount()` 主题生命周期隔离。
