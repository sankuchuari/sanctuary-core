# Changelog

本项目遵循 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/) 规范与仓库 [版本号变更规则](./docs/VERSIONING.md)（大版本对应重大更新与发布，小版本仅做稳定期更新不做大增量）。

## [Unreleased]

## [2.0.0-alpha.2] - 2026-12-28

### Added
- **A2-M0 契约冻结与官方插件 SDK（`sanctuary-plugin-sdk`）**：
  - 冻结 `wit/sanctuary-plugin.wit`（`sanctuary:plugin@0.1.0`）WASM Component Model 宿主与插件双向接口契约；
  - 新增工作区成员 `crates/sanctuary-plugin-sdk`，提供插件元数据/配置/批次强类型定义、JSON Schema 构建器以及带 SSRF/域名白名单与熔断模拟的离线 `MockHost` 测试套件；
  - 新增 `wasm-plugins` Cargo Feature（默认启用，`--no-default-features` 可彻底剥离 `wasmtime` / `wasmtime-wasi` 依赖），将 `sync_store` 游标与状态写入统一纳入 SQLite 事务。
- **A2-M1 WASM 插件宿主、L1–L4 加载器与任务调度器**：
  - 新增 `src/plugin/wasm_host.rs`：基于 `wasmtime 52` Component Model 与 `wasmtime-wasi` p2 构建沙箱宿主，支持 `wasmtime::component::bindgen!`、燃料（Fuel）与 Epoch 超时中断、能力白名单（`http-fetch` 域名与 SSRF 校验、`kv-store` 隔离读写、`content-ingest` 受控入库）；
  - 新增 `src/plugin/loader.rs`：落地 L1–L4 四级插件加载器（目录扫描、清单校验、安全句柄打开、`config/plugins.json` 启停与归并冲突策略）；
  - 新增 `src/plugin/scheduler.rs`：落地 `TaskRegistry` 并发任务调度器，提供单插件互斥锁、指数退避重试与超时控制，并新增博主状态接口 `GET /api/owner/plugins/status`。
- **A2-M2 沙箱 WASI p2 运行时、CLI 插件工具与外部官方插件拆仓**：
  - 完善 WASI p2 零主机权限沙箱实例执行路径与 `--plugin-dir` 命令行覆写参数；
  - 新增 CLI 子命令 `sanctuary-core plugin check <dir>`（静态校验清单、UUIDv7、能力声明与 `.wasm` 二进制）与 `sanctuary-core plugin pack <dir> [out]`（打包 `.scplugin` 归档）；
  - 拆分官方 X 同步插件至独立仓库 `sanctuary-plugin-Xsync`（BSD-3-Clause）。
- **A2-M3 三层 MiniJinja 模板引擎与核心页面 ViewModel 化**：
  - 新增 `src/web/template_engine.rs`（`minijinja 2`）：支持 `StylePack -> LocalOverride -> Builtin` 三级模板查找、相对路径与符号链接安全校验、512 KiB 体积上限、HTML 自动转义及异常零白屏兜底回退；
  - 自动合并主题 `manifest.json` 的 `settings_schema` 默认值与 `config/theme_settings.json` 用户覆写并注入 `theme.settings`；
  - 新增内置模板 `src/web/page/templates/{layout,home,moments,diaries}.html`，将 `shell.rs`、`home.rs`、`moments.rs`、`logs.rs` 切换至 ViewModel 渲染。
- **A2-M4 三权分立数据注册表、声明式 `data-sc-action` 与模板 `query()`**：
  - 新增 `src/storage/data_registry.rs`：落地 `TableRegistry`（声明式建表、`data/tables.json` 启动加载、`theme_<id>_`/`plugin_<id>_` 前缀隔离、增量 `ALTER TABLE ADD COLUMN`）、`QueryRegistry`（`read_pool` 纯只读、`AccessPolicy` 鉴权）与 `ActionRegistry`（`write_pool` 显式事务与类型强绑定）；
  - 新增 `src/routes/data_registry.rs` 并挂载 `GET /api/query/{id}`、`POST /api/action/{id}`（含 `Sec-Fetch-Site` / `Origin` 同源 CSRF 防护与禁言拦截）及 `GET /api/owner/data_registry`；
  - 升级 `src/web/runtime.rs`：支持 `<button>` / `<form>` 的声明式 `data-sc-action` 委托（`FormData` / `data-sc-payload` / `data-sc-param-*` / `data-sc-confirm` / `data-sc-busy` / `sanctuary:action:*` 事件）与 `SanctuaryTheme.invokeAction` / `SanctuaryTheme.query`；
  - 为 `TemplateEngine` 补充只读 `query(name, params)` MiniJinja 全局函数。
- **A2-M5 安全与回归测试收口**：
  - 在 `tests/routes_e2e_tests.rs` 补齐数据注册表 CRUD、同源 CSRF 拦截、权限矩阵、禁言阻断与 `runtime.js` 契约端到端回归测试，并同步更新迁移与主题契约文档。

## [2.0.0-alpha.1] - 2026-12-28

### Added
- **M1 存储层演进（`STORAGE_V2`）**：
  - 引入基于 `sqlx::migrate!` 的版本化数据库迁移体系（`migrations/user/`、`migrations/content/`），启动时在检测到待执行迁移且存量数据库非空时自动执行 `VACUUM INTO` 迁移前热备份；生产环境与测试套件共用同一套迁移脚本；
  - 新增 `DbPools` SQLite 读写分离连接池（单连接串行写池 + 多连接 `read_only` 只读池），接入 `AppState` 及搜索、站点地图、说说列表等只读路径，并统一启用 `PRAGMA foreign_keys = ON`；
  - 新增插件命名空间隔离键值存储表 `plugin_kv(plugin_id, key, value, updated_at)` 与 CRUD 接口（`get_plugin_kv` / `set_plugin_kv` / `delete_plugin_kv` / `list_plugin_kv`）；
  - 新增基于 SQLite FTS5 `trigram` 分词器的全文检索虚拟表（`moments_fts`、`diaries_fts`）与增删改自动同步触发器，提供 `content_db::search_content` 及公开接口 `GET /api/search?q=...&limit=...`。
- **M2 插件化运行时底座（`PLUGIN_ARCHITECTURE` Phase 1 & Phase 2）**：
  - 新增 `src/plugin/ingest.rs`：将 `QuotedTweet` 泛化为平台无关的 `QuoteCard`，定义标准 `MomentInput` / `MomentOp` / `MomentBatch` 契约与宿主 `ContentSink` 入库服务（强制锁定 `source = plugin_id`、校验 `IngestRegistry` 权限、基于 `UNIQUE(source, external_id)` 事务幂等 `upsert`、删除对账半数熔断保护）；
  - 新增 `src/plugin/manifest.rs`：定义 `PluginManifest` 清单结构、严格 UUIDv7 身份校验（`id` / `build_uuid` / `requires_plugins[].id`）、SemVer 兼容匹配，以及四步归并筛选器（同 ID `author` 防抄袭绑定、版本与 `build_uuid` 择优、严格/宽松跨 ID 同名冲突策略、依赖拓扑排序与环检测）；
  - 新增 `src/plugin/registry.rs` 与 `src/routes/plugin.rs`：落地 `RegistryTree`（`设置 -> 插件配置` 动态节点挂载）、`TaskRegistry`、`IngestRegistry`、独立配置存储 `PluginConfigStore`（`config/plugins/<plugin_id>.json` 防路径穿越）及博主鉴权 API（`GET /api/owner/registry/tree`、`GET /api/owner/plugins/tasks`、`GET/PUT /api/owner/plugins/{plugin_id}/config`）。
- **M3 页面与主题架构 v2 底座（`PAGE_CUSTOMIZATION_V2`）**：
  - 扩展 `sanctuary-style`（`StylePackManifest` 与 `validate_style_pack`）以 100% 向后兼容 v1 的方式支持 `.style` v2 清单字段（`manifest_version`、`id` UUIDv7、`api_version`、`recommended_plugins` UUIDv7 强制校验、`settings_schema`），新增 `.style` 安全红线校验（禁止主题包携带任何 `.wasm` 二进制文件，错误码 `DISALLOWED_WASM_IN_STYLE`）；
  - 在 `build_theme_override_css` 顶部统一声明 CSS Cascade Layers 层级顺序（`@layer reset, base, components, plugin, theme, utilities;`）；
  - 新增宿主内置运行时 `src/web/runtime.rs` 及强缓存路由 `GET /static/runtime/{file}`（支持 ETag 304），提供 `window.SanctuaryTheme.register({ mount, unmount, onRouteChange, onThemeModeChange })` 生命周期注册、`AbortController` 路由级资源清理、`data-sc-action` 事件委托与主题模式变更观察，并在 `src/web/page/shell.rs` 注入 `runtime.js` 与语义区域属性 `data-sc-region="header"` / `data-sc-region="main"`。
- **M4 发版准备与迁移文档**：
  - 新增 [docs/MIGRATION_V1_TO_V2.md](./docs/MIGRATION_V1_TO_V2.md)（`v1.3.x` → `v2.0.0-alpha.1` 迁移指南）并同步更新 [docs/THEME_CONTRACT.md](./docs/THEME_CONTRACT.md)；
  - 同步 macOS / Linux (Arch / RPM) / Windows 打包清单与安装器版本号至 `2.0.0-alpha.1`。

### Changed
- **进入 `v2.0.0-alpha.1` 开发周期（M0 依赖基线升级）**：
  - 将工作区各 Crate 与 Windows 安装器版本号统一切换为 `2.0.0-alpha.1`；
  - 将 `sqlx` 升级至 `0.9`（启用 `migrate` 特性，清理点赞同步中的动态 SQL 拼接，改为静态语句）；
  - 将 `axum` 升级至 `0.8`、`axum-server` 升级至 `0.8`（路由路径参数全面迁移为 `/{param}` 与 `/{*path}`、移除自定义 extractor 的 `#[axum::async_trait]`、适配 WebSocket `Utf8Bytes`/`Bytes` 消息类型与 `from_tcp_rustls` 的 `Result` 返回值）。
- **内容存储单一事实源与一致性加固（M1）**：
  - 停止向磁盘冗余双写 `content.txt`、`content.md` 与 `comments.json`，说说正文直接存入 `moments.content`（启动时自动回填 v1.3 存量 `content.txt` 并保留读回退兼容），`zone_source/` 仅保留二进制媒体文件；
  - 将 `moments`、`diaries`、`albums` 的同步去重唯一索引收紧为复合键 `UNIQUE(source, external_id)`，并将内容表与 `activities` 联动写入统一纳入 SQLite 事务。

## [1.3.0] - 2026-12-27

### Added
- **页面语义路由与布局契约（`data-sc-route` / `data-sc-layout`）**：
  - 在 `src/web/page/shell.rs` 及全部 12 个核心 SSR 页面（首页、说说、日志、相册、留言板、匿问我答、直播、登录及各类编辑页）统一输出语义化路由与布局属性，并在 `docs/THEME_CONTRACT.md` 同步契约说明；
  - `Material-Design-3.style` 与 `Theme-Cola.style` 同步切换至基于语义属性的布局判断，补齐 `tests/routes_e2e_tests.rs` 全页契约端到端回归测试。
- **SQLite `VACUUM INTO` 在线热备份与定期快照**：
  - 新增 `src/storage/backup.rs`，支持对用户库与内容库执行无锁 `VACUUM INTO` 热备份、保留份数自动轮转与完整性校验；
  - 新增博主端 API `POST /api/owner/backup` 与 `GET /api/owner/backups`、命令行参数 `--backup-db [OUT_DIR]`，以及按 `setting.json` 配置运行的后台定时快照任务，并补齐单测与端到端测试。
- **`webrtc-ice` 补丁离线 `vnet` 回归测试套件**：新增 `crates/sanctuary-live/tests/webrtc_ice_regression.rs`（3 项虚拟网络测试），无需真实 OS 套接字即可覆盖 IPv6 `prflx` 继承、Controlled 端重提名切换与 WHEP DTLS/SRTP 端到端媒体包投递。

### Changed
- **高频行内 `style="..."` 语义化收敛**：清理 9 个核心 SSR 页面与卡片组件中的高频行内样式，统一抽离至 `styles/Material-Design-3.style/styles/base.css` 与 `cards.css` 的语义化 CSS 类，增强自定义主题包可覆盖性。
- **超大单文件模块化拆分**：将工作区内 5 个超过 2,000 行的核心单文件（合计 17,265 行）按职责拆分为内聚子模块，并通过父模块重导出保持 `1.x` 公共 API 100% 向后兼容：
  - `src/app/gui.rs` → `src/app/gui/`（7 个子模块）
  - `crates/sanctuary-live/src/hub.rs` → `crates/sanctuary-live/src/hub/`（6 个子模块）
  - `src/sync/qzone_sync/scraper.rs` → `src/sync/qzone_sync/scraper/`（4 个子模块）
  - `src/app/setup_wizard.rs` → `src/app/setup_wizard/`（4 个子模块）
  - `crates/sanctuary-style/src/lib.rs` → `crates/sanctuary-style/src/{manifest,css,fs_safe,loader,tests}.rs`
- **全工作区 Clippy 零警告治理**：修复 292 处自动告警与 31 处手动告警，默认特性与 `--no-default-features` 均通过 `cargo clippy --all-targets -- -D warnings`。
- **版本号与文档同步升级至 `1.3.0`**：统一更新 4 个 `Cargo.toml`（含 `[package.metadata.bundle]`）与 `Cargo.lock`、`styles/Material-Design-3.style` 与 `Minimal-Template.style` 清单、脚手架默认模板、Windows / macOS / Linux 跨平台打包清单，以及中英文 `README`。

### Fixed
- **SQLite 启动错误传播与全链路优雅停机**：`db` 与 `content_db` 初始化入口改为返回 `Result` 而非直接 `panic!`，并将服务端主循环、监听套接字与后台任务接入统一优雅停机信号处理。
- **直播引擎、WebSocket 与认证健壮性加固**：
  - 加固 `sanctuary-live` 的 RTMP 分块流数量与总缓冲上限、弹幕防刷屏跟踪键与禁言 IP 表容量上限、WebRTC 并发 Peer 上限及会话代际保护（避免过期断连误停新场次、关闭 Peer 时无重入死锁）；
  - 收紧控制 WebSocket（`control_ws`）连接与消息边界，完善 `auth` 头像上传魔数与尺寸校验及会话防护。

## [1.2.1] - 2026-12-26

### Added
- **社区与内置主题包扩展**：
  - 新增 `Theme-Cola.style` 经典三栏主题包（含右侧栏停靠音乐播放器、顶栏搜索与致谢说明），并在 `styles/README.md` 同步主题目录索引；
  - 新增 `Neon-Nocturne` 主题包与社区主题 PR 贡献指南；
  - 同步 `Material-Design-3.style` v1.2.1 桌面端个人资料布局与分栏 Markdown 编辑器。
- **`v2.0.0` 架构演进蓝图归档**：完善 `docs/PLUGIN_ARCHITECTURE.md`、`docs/PAGE_CUSTOMIZATION_V2.md`、`docs/STORAGE_V2.md` 与 `docs/ROADMAP.md`（不改变 `1.x` 运行时与兼容性）。

### Changed
- 统一将 Workspace 各 Crate、主题脚手架模板及 Windows / macOS / Linux 跨平台打包清单版本号升级至 `1.2.1`。

### Fixed
- **QQ 空间同步（`qzone_sync`）引用解析误判修复**：不再将说说明细中的设备机型尾巴（如 `来自 iQOO Neo5S (4G)`）、`z.qzone.com` 客户端推广链接及原创媒体误判为引用卡片，补齐回归单测覆盖。
- **`Theme-Cola.style` 布局与交互修复**：修复 `/live` 直播页隐藏双侧栏与全高布局、移动端顶栏最小高度防内容遮挡、顶栏搜索范围收敛至动态/说说/日志正文，以及右侧栏按钮波纹触发回流卡顿问题。
- **`Material-Design-3.style` 与 `sanctuary-style` 修复**：抬高 `.top-bar` 的 `z-index` 防止弹窗被页面卡片遮挡，并补齐 `sanctuary-style` 内嵌 M3 个人资料页静态资源与默认清单测试计数。

## [1.2.0] - 2026-12-25

### Added
- **`.style` 主题包完整校验器、最小骨架生成与全量 DOM 契约清单**：
  - 在 `crates/sanctuary-style` 中落地 `validate_style_pack()`、CLI `--validate-style` 校验与最小骨架生成（`styles/Minimal-Template.style`），并在 `docs/zh/style-pack.md`、`docs/en/style-pack.md` 及 `docs/THEME_CONTRACT.md` 同步全部网页 DOM 组件钩子清单。
  - 补齐路由级端到端集成测试（`tests/routes_e2e_tests.rs`）与 6 项 `.style` 安全/动效/运行时专项测试：`motion_disabled_stops_canvas_raf`、`motion_disabled_stops_cursor_raf`、`motion_policy_overrides_saved_normal`、`runtime_asset_handler_uses_open_file`、`invalid_runtime_pack_reports_errors` 与 `theme_switch_preserves_motion_policy`，并补充 `link_preview` SSRF 边界与 Sync/Music 路由安全集成测试。

### Changed
- **全局动效策略统一与优先级固化**：`motion.enabled = false` 作为主题级强制总开关，优先级高于用户本地 `localStorage` 中保存的 `sanctuary_motion = normal`；`core.js`、`background.js` 与 `cursor.js` 全部统一通过 `window.__isSanctuaryMotionReduced()` 与 `window.__syncSanctuaryMotionPolicy()` 响应动效策略，关闭动效时停止 Canvas 与自定义光标的 `requestAnimationFrame` 循环并保留静态背景与原生鼠标指针，主题切换与 PJAX 局部刷新后不丢失动效策略。
- **运行时加载器与完整校验器对齐**：`load_style_pack()` 与 `validate_style_pack()` 复用同一份安全读取的 `manifest.json` 解析结果，存在阻断性校验 `Error` 或拼装总量超限时拒绝加载整个磁盘主题包并回退内置默认主题，同时通过 `LoadedStylePack::validation_errors()` 暴露全部诊断错误。
- **依赖与工程基线更新**：完成 `base64 0.23`、`toml 1.2`、`tower-http 0.7`、次版本依赖组及 GitHub Actions 工作流升级，并统一执行全工作区 `cargo fmt`。
- 统一将 Workspace 各 Crate、跨平台安装包脚本及清单版本号升级至 `1.2.0`。

### Fixed
- **`.style` 全链路无竞争句柄读取与规模上限防护**：
  - 静态资源（`/style-assets/*`）、主题 CSS/JS（`read_pack_text`）与清单（`manifest.json`）全部统一通过平台原生无竞争句柄（Linux `openat2(RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS)`、Unix `openat(O_DIRECTORY | O_NOFOLLOW)`、Windows `FILE_FLAG_OPEN_REPARSE_POINT` + `GetFinalPathNameByHandleW`）打开并读取，同时拒绝符号链接形式的 `pack_dir` 根目录。
  - 新增 `MAX_MANIFEST_BYTES`（1 MiB）、`MAX_PACK_TEXT_BYTES`（4 MiB）、`MAX_MANIFEST_ENTRIES`（64 条）与 `MAX_PACK_CSS_BYTES` / `MAX_PACK_JS_BYTES`（各 8 MiB）上限，防范超大主题包耗尽内存。
- **CSS 背景配置注入校验与严格颜色白名单**：在 `build_background_override_css()` 与 `validate_style_pack()` 中对 `background.size`、`background.position`、`overlay_scrim_light`、`overlay_scrim_dark` 执行专门校验；`is_safe_css_color()` 改用 148 个标准 CSS Color Module Level 4 命名颜色二分白名单，不再放行任意 24 字符以内纯字母串。
- **极简模式（`--no-default-features`）端到端测试编译修复**：为依赖 `live` 特性的方法补齐条件编译门控，确保禁用默认特性时 `cargo check --no-default-features --all-targets` 顺利通过。

## [1.1.0] - 2026-12-23

### Added
- **直播子系统拆分为可选 Cargo Feature (`live`) 与独立 Workspace Crate (`crates/sanctuary-live`)**：
  - 将 OBS RTMP 1.0 / SRT v5 推流接入、WebRTC WHEP、LL-HLS、HTTP-FLV 与直播状态中心抽取为独立子包 `sanctuary-live`，通过 `LiveRuntimeHooks` trait 解耦主程序配置、日志、公网探测与 FFmpeg 路径查找。
  - `Cargo.toml` 默认启用 `live` 特性（`default = ["gui", "live", "music", "sync"]`）；在 `--no-default-features` 或禁用 `live` 特性构建时，彻底从依赖树中移除 `webrtc` 及关联音视频传输依赖，同时提供轻量无操作桩保证核心页面与路由零报错编译。
- **外部平台同步标准化插件接口（`SyncProvider` + `SyncRegistry`）**：
  - 在 `src/sync/provider.rs` 定义 `SyncProvider` trait 与 `SyncRegistry` 注册中心，统一抽象后台循环启动、单源增量同步与全局补扫，并将内置 X (`x`) 与 QQ 空间 (`qzone`) 实现适配为标准提供者。
  - 新增 `GET /api/owner/sync/providers`（查询已注册同步源及启用状态）与 `POST /api/owner/sync/trigger/:id`（按 ID 触发单源增量同步），并保留原有 `/api/owner/x/sync`、`/api/owner/qzone/sync` 及 `/api/owner/sync/rescan` 响应字段向后兼容。
- **`.style` 主题包静态资源分发扩展、标准化 CSS 令牌与 Theme DOM Contract**：
  - 扩展 `crates/sanctuary-style`（`resolve_style_asset`）与主站 `/style-assets/*` 路由，支持安全分发 `.style` 包内 `backgrounds/`（图片）及 `assets/`（图片、`.ico` 与 `.woff2`/`.woff`/`.ttf`/`.otf` Web 字体），同时严格拦截路径遍历、`.` 开头隐藏路径段及 `.js`/`.json` 等非白名单文件。
  - 在内置主题 `styles/Material-Design-3.style/styles/base.css` 中新增标准化 `--sc-*` CSS 自定义属性与 `@media (prefers-reduced-motion: reduce)` 无障碍降动效规则（保持默认视觉表现不变）。
  - 新增 [docs/THEME_CONTRACT.md](./docs/THEME_CONTRACT.md) 主题契约文档、[docs/VERSIONING.md](./docs/VERSIONING.md) 版本号变更规则与 [docs/ROADMAP.md](./docs/ROADMAP.md) 版本演进路线图。

### Changed
- 统一将 Workspace 各 Crate、跨平台安装包脚本及清单版本号升级至 `1.1.0`。
- 将 `src/media/live_ingest.rs` 兼容层合并入 `src/media/live.rs` 的 `live::ingest` 子模块，并保留 `sanctuary_core::live_ingest` 顶层重导出以维持 `1.1.x` 完全向后兼容。
- 优化 `.github/workflows/ci.yml`：新增 `sanctuary-live` 独立测试、源码实质性变更检测门禁（非源码与纯空白变动跳过重型编译）、`concurrency` 自动取消旧队列，并将 `macos` 固定为 `macos-15` 且降频至 PR / 发布标签 / 手动触发；在 `.github/CODEOWNERS` 中登记 `/crates/sanctuary-live/`。

### Fixed
- 为 `packaging/windows/sanctuary-installer/Cargo.toml` 补充独立空 `[workspace]` 表，修复根目录启用 Cargo Workspace 后 Windows CI 检查安装包 crate 报错的问题。

### Added
- **OBS 推流 IPv6 双栈监听**：RTMP（TCP `1935`）与 SRT（UDP `9000`）接入服务支持 IPv4 / IPv6 双栈监听，遵循 `enable_ipv6` 配置并支持平滑回退。
- **QQ 空间外链与小程序源站解析**：自动解包 QQ 跳转中转页、QQ 小程序（哔哩哔哩、网易云音乐、知乎、微博、小红书等）与手机版 QQ 空间链接，统一转为桌面网页版源站链接。
- **全局重新扫描未同步动态**：新增 `POST /api/owner/sync/rescan` 接口，并在 Web 端说说页、管理页及桌面端日志工具栏提供一键补扫按钮。
- **桌面端内嵌 Chromium 面板与安全退出**：支持在桌面 GUI 中直接查看并交互操作后台登录页面，并在进程退出、信号中断或异常崩溃时安全回收挂起的 Chromium 进程。
- **Cargo Features 可选模块化**：新增 `music` 与 `sync` 特性（默认启用），支持 `--no-default-features` 精简编译核心博客与直播能力。
- **直播链路端到端集成测试**：新增 `tests/live_pipeline_tests.rs`，覆盖 RTMP 鉴权与推流、HTTP-FLV 分发、WebRTC H.264 RTP 零重编码打包、SRT v5 握手与会话生命周期以及 LL-HLS 播放列表与分片输出。
- **全平台中英文双语自适应与实时切换**：
  - 所有平台安装程序（macOS 原生插件、Windows 安装/卸载程序、Linux 命令行安装与卸载脚本）均支持根据系统首选语言自动切换（系统为简/繁体中文时显示中文，其余显示英文），GUI 安装界面提供实时语言切换按钮，命令行安装模式提供交互式语言切换。
  - 软件内部 GUI 与纯命令行控制面板的「设置」中均支持切换显示语言（`setting.json` 新增 `language` 字段，支持 `auto` / `zh` / `en`）并实时生效。
- **纯命令行模式（`-nogui`）与 Daemon/CLI 分离架构**：
  - 有图形环境时使用 `-nogui` / `--nogui`、或在无图形环境（无 `DISPLAY`/`WAYLAND_DISPLAY`、纯 SSH 或 Windows 服务会话）中直接运行时，安装程序与主程序均自动进入纯命令行交互模式。
  - 主程序实现后台 `--daemon` 守护进程与交互式 CLI 分离（本地回环 TCP + 随机 Token 控制通道，`daemon_state.json` 持久化状态），支持查看状态、启停/重启 Daemon、查看日志、触发全局重扫、修改设置及运行 8 步命令行初始化向导。
  - **QQ 空间终端扫码登录**：CLI 菜单 `[5]` 启动无头 Chromium 并通过 CDP `Page.getFrameTree` + `Page.createIsolatedWorld` 穿透跨域 `#login_frame` 精确裁剪二维码，在终端直接渲染黑白块二维码，并将原始正方形 PNG 保存至 `/temp/sanctuary-qzone-qr.png` 同时打印保存目录与文件路径。
- **跨平台标准化安装包与一键构建（`cargo make deploy`）**：
  - 新增根目录 `Makefile.toml`，支持 `cargo make deploy` 自动识别操作系统、架构及 Linux 发行版并构建对应安装包。
  - **macOS (`.pkg`)**：新增原生安装器插件（已安装版本覆盖/更新/卸载检测与协议富文本滑底解锁）、自定义 `.pkg` 图标、Ad-hoc 签名以支持聚焦搜索/启动台索引，以及彻底卸载清理（移除安装器左下角背景插图）。
  - **Windows (`.exe`)**：新增独立图形/命令行双模安装器，支持启动前 UAC 提权清单（`requireAdministrator`）、内嵌应用与窗口图标、协议与使用说明完整 Markdown 渲染（含定宽对齐表格）、已安装版本检测、自动写入启动目录与开始菜单快捷入口，以及事务回滚与标准化卸载。
  - **Linux (`.pkg.tar.zst` / `.deb` / `.rpm`)**：全系安装包集成系统图标（`hicolor` / `pixmaps`）与桌面入口；Arch Linux `sudo pacman -R sanctuary-core` 支持自动清理用户配置、数据、日志与桌面快捷方式（可通过 `SANCTUARY_KEEP_DATA=1` 保留数据）。
- **协作与工程基建**：新增 `setting.json.example`、`rust-toolchain.toml`、`CONTRIBUTING.md`、`docs/DEPENDENCIES.md` 以及 GitHub Issue / PR 模板。

### Fixed
- **Windows `-nogui` 控制台立即退出修复**：移除 Windows 二进制的 `windows_subsystem = "windows"` 静态属性，改为仅在进入 GUI 或 `--daemon` 模式时调用 `FreeConsole()`，确保 PowerShell/CMD/SSH 中运行 `-nogui` 时正常等待交互输入。
- **命令行输入 EOF 死循环防护**：为 `setup_wizard` 与 Windows 安装器 CLI 输入处理增加 `read_line() == 0`（EOF）检测，避免管道或终端提前关闭时陷入校验死循环。
- **视频灯箱真全屏修复**：解除全屏态下灯箱容器对 `<video>` 的最大高度与圆角限制，并补充 WebKit 全屏兼容。
- **引用媒体宫格与灯箱交互**：恢复引用说说与推文的四宫格/九宫格排版，点击图片或视频时仅打开灯箱而不跳转外链。
- **全站图标与相册封面**：将操作与互动图标统一为内联 SVG，移除相册封面多余播放图标并修复 Twemoji 尺寸约束。
- **Windows 后台子进程黑框消除**：所有后台 `curl` / `ffmpeg` / 系统工具调用均附加 `CREATE_NO_WINDOW`，彻底消除控制台窗口闪烁。
- **WebRTC 双栈 ICE 补丁**：修复 `webrtc-ice` 在双栈与 `prflx`/nomination 场景下的连接问题。

## [1.0.0] - 2026-12-19

### Added
- 首个稳定版本发布：基于 Rust（`axum` + `tokio` + `sqlx` + `egui`）的自托管个人空间、博客与低延迟直播引擎。
- 支持桌面端原生 Material 3 控制界面与 `--nogui` 无头服务端双模式运行。
- 支持可迁移 `.style` 样式组件包（内置 `Material-Design-3.style`）。
- 原生实现 OBS RTMP 1.0 / SRT v5 推流接入与 WebRTC WHEP / LL-HLS / WS-fMP4 / HTTP-FLV 多协议播放。
- 支持音乐曲库（含 `.ncm` 解密）、SQLite 双库持久化、`rustls` HTTPS/TLS 与内置限流防护。
