# Sanctuary Core v2.0.0 页面定制与 SSR 模板化架构设计（路线 A）

> **版本约束**：本设计作为 **`v2.0.0`** 大版本里程碑的目标架构蓝图归档。在 `v1.x` 稳定期内保持现有 `src/web/page/` 与 `.style` v1 主题包 100% 向后兼容，**不在 `v2.0.0` 之前重构当前架构**（仅可在 `1.x` 阶段做无破坏性的小步铺垫，如补充 `data-sc-layout` 属性或清理局部行内样式）。

---

## 1. 核心定位：为什么选择路线 A（SSR 模板化）

当前 `src/web/page/` 约 410 KB 的 Rust 代码将「数据查询 / 鉴权」与「HTML / CSS / JS 字符串拼装」混在一起，导致 `.style` 主题包只能改 CSS/JS、无法改页面骨架。

路线 A 的核心原则是 **“数据与业务运行时收归主程序，模板结构与视觉表现彻底交给 `.style` v2”**：
- **删掉 90% 的 Rust HTML 拼接代码**：不再在 `cards.rs` / `shell.rs` / `home.rs` 等文件中用 `format!()` 手拼 HTML；
- **保留极薄的服务端 ViewModel 层**：保留鉴权、SQLite 查询、Markdown 安全清洗（防 XSS）、媒体代理 URL 规范化与 SEO / OpenGraph 元信息生成；
- **兼顾单二进制与生态体验**：编译期内嵌默认模板兜底（开箱即用），同时保留 SSR 首屏直出、SEO 友好与低门槛主题开发体验。

---

## 2. 六大痛点与对应方案

### 2.1 运行时模板引擎 + 两级覆写（解决 HTML 硬编码）
- **引擎选型**：采用 **`MiniJinja`**（Rust 原生、Jinja2 语法、无编译期绑定、体积极小、支持自定义 Filter 与沙箱）。
- **两级查找链**：
  1. 优先查找当前激活 `.style` v2 主题包内的 `templates/<name>.html`；
  2. 未命中时自动回退至主程序编译期内嵌的默认模板。
- **标准插槽（Slots）**：默认 `templates/layout.html` 提供 `header`、`sidebar_left`、`main`、`sidebar_right`、`footer`、`music_player` 等标准块。
  - 例如三栏主题（如 `Theme-Cola.style`）只需覆写一个 `templates/layout.html`，即可原生把音乐播放器放进右侧栏、在顶栏放时钟与搜索框，**彻底告别前端 JS 硬搬 DOM**。
- **安全边界**：模板文件读取复用 `sanctuary-style` 现有的无竞争文件句柄、路径白名单与体积上限防护，禁止路径穿越与符号链接逃逸。

### 2.2 CSS `@layer` + `data-sc-action` 事件委托（解决行内样式与内联 `onclick`）
- **样式层级化**：全站统一声明 Cascade Layers：
  ```css
  @layer reset, base, components, theme, utilities;
  ```
  主程序最小基础样式仅位于 `base` / `components` 层，主题包样式自动落在 `theme` 层，**主题无需堆砌 `!important` 即可自然覆盖默认样式**。
- **零行内 `style="..."`**：全面清理 `cards.rs`、`edit_moments.rs` 等处的行内样式，改为语义类名或 CSS 变量（动态数据值如图片宽高比或色相通过 `--sc-item-*` 变量注入）。
- **事件委托替代内联 `onclick`**：所有交互动作统一改为声明式属性：
  ```html
  <button type="button" data-sc-action="like" data-sc-target-type="moment" data-sc-target-id="123">
  ```
  由主程序在 `document` 层做统一事件委托；主题可自由调整按钮标签、图标与嵌套层级，只要保留 `data-sc-*` 属性即可保持功能完整。

### 2.3 Headless 语义 DOM 契约 + `--sc-*` 令牌映射（解除 M3 耦合）
- **视觉中立的默认骨架**：默认模板输出语义化契约属性（`data-sc-region="header|main|sidebar-left|sidebar-right|footer"`、`data-sc-component="moment-card|comment-box|music-player"`），不再将 `.m3-card`、`.m3-btn-tonal`、`--md-sys-color-*` 和 M3 水波纹作为全站强制前提。
- **Token 映射隔离**：主程序仅约定 `--sc-*` 语义令牌；`Material-Design-3.style` 内部自行映射 `--md-sys-*` 到 `--sc-*`，非 M3 主题无需再“先对抗 M3 默认样式，再叠加自定义样式”。

### 2.4 内置业务运行时 + `AbortSignal` 主题生命周期（抽离 `core.js`）
- **运行时下沉**：将 PJAX 导航、点赞/评论提交、灯箱、登录态与音乐播放器状态机从 `scripts/core.js` 抽回主程序固定资源 `/static/runtime.<hash>.js`，所有主题共享同一份核心业务运行时。
- **生命周期注册接口**：
  ```js
  window.SanctuaryTheme.register({
    mount(ctx) { /* ctx: { route, layout, root, signal } */ },
    unmount(ctx) {},
    onRouteChange(ctx) {},
    onThemeModeChange(mode) {}
  });
  ```
  - 每次 PJAX 切页前由运行时自动触发 `ctx.signal.abort()`，自动释放主题绑定的事件监听与定时器，杜绝重复绑定与切页残留；
  - 所有主题钩子均在 `try/catch` 隔离下执行，主题脚本异常不影响核心功能。

### 2.5 Page Context 布局契约 + `PageViewModel` 分离（补齐布局声明与扩展点）
- **标准化布局元数据**：服务端在 `<body>` 统一输出路由与布局模式：
  ```html
  <body data-sc-route="live" data-sc-layout="fullscreen">
  ```
  支持 `default`、`fullscreen`、`article`、`editor` 等标准布局，主题直接用 CSS 规则响应特殊页面（如 `/live` 隐藏侧边栏），不再靠 JS 正则判断 `location.pathname`。
- **ViewModel 与模板解耦**：每个页面路由先构造可序列化的 Rust `PageViewModel`，再交由 `MiniJinja` 渲染；需要时可提供同构 JSON 供 PJAX 局部更新或开发调试。
- **声明式页面与小组件扩展**：结合 `v2.0.0` 的 `RegistryTree`（见 [docs/PLUGIN_ARCHITECTURE.md](./PLUGIN_ARCHITECTURE.md)），支持主题包或插件声明自定义页面与侧边栏/页脚小组件片段。

### 2.6 开发模式热重载（`--dev`，降低调试成本）
- **生产模式**：保持启动时预加载、压缩与 32 位 SHA-256 哈希强缓存，零运行开销。
- **开发模式（`--dev`）**：
  - 使用 `notify` 监听当前激活 `.style` 包的 `styles/`、`scripts/`、`templates/` 目录变更，实时重建资源；
  - 提供本地 SSE 端点 `/_dev/reload`：CSS 变更时无刷新热替换 `<link>`，模板或 JS 变更时自动刷新页面，无需重启服务或重新编译 Rust。

---

## 3. `.style` v2 主题包目录结构（渐进式减负版）

遵循 **“所有子目录均可选，只放需要覆写或新增的内容”** 原则，把 80% 换肤作者的门槛压到最低：

### 3.1 最小可用主题（换肤 / 配色，2~3 个文件即可）
```text
styles/My-Light.style/
├─ manifest.json          # manifest_version: 2（含元信息、令牌与可选 theme.settings 表单声明）
├─ styles/
│  └─ tokens.css          # 覆写 --sc-* 语义令牌
└─ backgrounds/
   └─ bg.webp             # 可选背景图
```

### 3.2 完整结构（按需启用布局模板、脚本增强或自定义表）
```text
styles/<Theme-Name>.style/
├─ manifest.json          # manifest_version: 2；元信息、令牌、布局、资源顺序与主题配置项声明
├─ README.md              # 主题说明、致谢与预览图
├─ preview.webp           # 可选：主题切换面板预览封面
│
├─ templates/             # [可选·视图层] MiniJinja 模板（未提供则自动回退至内置默认模板）
│  ├─ layout.html         # 全局外壳与插槽（header / sidebar_left / main / sidebar_right / footer）
│  ├─ pages/              # 按需覆写内置页面（home.html / moments.html / logs.html / live.html 等）
│  ├─ partials/           # 可复用片段（moment_card.html / sidebar_left.html / sidebar_right.html）
│  └─ custom/             # 可选：主题自带自定义页面（如 friends.html）
│
├─ data/                  # [可选·高级数据层] 仅在需要访客/动态表时使用（详见 docs/STORAGE_V2.md）
│  └─ tables.json         # 声明字段与读写权限，宿主自动建表并生成 QueryRegistry / ActionRegistry CRUD
│
├─ styles/                # [表现层] 自动落入 @layer theme，无需 !important
│  ├─ tokens.css          # --sc-* 语义令牌覆写
│  ├─ main.css            # 主题布局与组件样式
│  └─ mobile.css          # 可选：移动端适配
│
├─ scripts/               # [可选·增强层] 仅放视觉与动效增强（不再包含 core.js）
│  └─ theme.js            # 通过 SanctuaryTheme.register() 接入 mount/unmount/onRouteChange
│
├─ backgrounds/           # 日/夜间背景图（/style-assets/backgrounds/*）
├─ assets/                # 字体、图标等静态资源（/style-assets/assets/*）
└─ locales/               # 可选：主题自身文案的多语言字典（zh-CN.json / en-US.json）
```

> **开发工具链减负**：`--init-style` 支持分级骨架（`--level light` 默认仅生成 2 个换肤文件；`--level layout` 附带注释版 `layout.html`），并提供 `--eject-template <name>` 一键导出内置默认模板供直接修改。

---

## 4. `v2.0.0` 分阶段实施路线

1. **阶段 A（`v1.x` 兼容期可选铺垫）**：在 `<body>` 补充 `data-sc-route` / `data-sc-layout`，逐步清理最痛的行内 `style="..."`，保持 100% 兼容。
2. **阶段 B（核心运行时抽离与事件委托）**：将 `core.js` 下沉为主程序 `/static/runtime.<hash>.js`，实现 `SanctuaryTheme.register` 与 `data-sc-action` 统一事件委托。
3. **阶段 C（引入 `MiniJinja`、ViewModel 瘦身与注册表联动）**：将 `src/web/page/` 拆分为极薄的 `PageViewModel` 路由层 + 编译期内嵌默认模板，开放 `.style` v2 的 `templates/` 两级覆写、CSS `@layer`、主题配置项（`theme.settings`）及只读 `query()`。
4. **阶段 D（开发态热重载、脚手架升级与迁移指南）**：落地 `--dev` SSE 热重载、分级 `--init-style` 与 `--eject-template`，迁移内置 `Material-Design-3.style` 与 `Theme-Cola.style` 至 `manifest_version: 2`，附 `1.x → 2.0.0` 主题迁移指南。
