# Sanctuary Core 版本演进路线图（Roadmap）

本路线图严格遵循 [版本号变更规则](./VERSIONING.md)：
- **`1.x` 小版本与修订号**：专注稳定期打磨、安全加固、内部结构整理与向后兼容的开发者体验优化，不做大增量；
- **`2.0.0` 大版本**：承接重大架构升级、插件与主题运行时彻底解耦及破坏性契约演进，发布前须经过预发布候选（`-rc.N`）与全平台实测验证。

## 版本总览

| 版本阶段 | 定位 | 核心目标 | 兼容性策略 |
| :--- | :--- | :--- | :--- |
| **`v1.1.0`** | 稳定期模块化发布 | `sanctuary-live` 独立 Crate + 可选特性、`SyncProvider` 标准接口、`.style` 资源扩展与契约文档 | 100% 兼容 `1.0.x` |
| **`v1.1.1` ~ `v1.1.2`** | 稳定期质量与主题工具链 | `src/lib.rs` 内部路由拆分、补齐 HTTP 集成测试、`.style` 校验工具与模板 | 100% 兼容 `1.x` |
| **`v1.2.0`（可选）** | 依赖治理与扩展过渡 | 依赖与安全更新、收敛 `webrtc-ice` 补丁、为 `music` 提炼统一内部接口 | 100% 兼容 `1.x` |
| **`v2.0.0`** | 重大架构里程碑 | `.style` v2 运行时剥离、Wasm 同步插件体系（`sync` 剥离与统一输入接口）、运行时注册表与直播彻底解耦 | 允许破坏性变更（附迁移指南） |

## 1. `v1.1.0`（当前版本收尾与发布）

- [x] 抽取 `crates/sanctuary-live` 与可选 Cargo feature `live`，无 `live` 构建彻底移除 `webrtc` 依赖。
- [x] 定义 `SyncProvider` / `SyncRegistry` 标准同步插件接口，新增 `/api/owner/sync/providers` 与 `/api/owner/sync/trigger/:id`。
- [x] 扩展 `.style` `/style-assets/*` 静态资源白名单支持 `assets/`（图片、图标与 Web 字体），新增 `--sc-*` 标准化 CSS 令牌与 `prefers-reduced-motion` 无障碍支持，落地 [docs/THEME_CONTRACT.md](./THEME_CONTRACT.md)。
- [x] 落地 [docs/VERSIONING.md](./VERSIONING.md)，精简合并 `src/media/live_ingest.rs` 至 `live::ingest`。
- [x] 优化 GitHub Actions CI：增加源码实质性变更检测门禁、`concurrency` 自动取消旧队列及 `macos-15` 降频策略。
- [ ] 完成 `origin/main` 推送、四平台 CI 绿灯验证、`v1.1.0` 标签发布及双语 Release（按 `[RE]` / `[PRE]` 标注产物）。

## 2. `v1.1.1` ~ `v1.1.2`（稳定期演进，不做大增量）

- **核心路由内部拆分（无破坏性）**：将 `src/lib.rs` 按业务域拆分为内部路由子模块（认证、内容、相册/媒体、静态资源、同步管理），保持对外公开 API 与 HTTP 路由完全不变。
- **HTTP 级集成测试补齐**：补充 `/style-assets/*` 安全白名单与 MIME 映射测试，以及 `SyncRegistry` 管理端点的鉴权、单源触发与错误聚合测试。
- **`.style` 生态易用性打磨**：
  - 提升默认主题 `Material-Design-3.style` 对 `--sc-*` 变量的消费覆盖率（阅读器宽度、弹窗/Toast、滚动条、动效时长），保持默认视觉零回归；
  - 提供轻量 `.style` 主题包校验工具或子命令（校验 `manifest.json`、路径白名单与缺失资源提醒）及最小自定义主题包骨架。

## 3. `v1.2.0`（稳定期过渡与解耦铺路）

- [x] **依赖治理与安全基线收敛**：落地 `deny.toml`（`cargo-deny` 审计、许可证白名单与 `rsa` 活跃图禁用）、`.github/workflows/security.yml` 定期安全审计、`.github/dependabot.yml` 分组依赖更新与 `ci.yml` 无头全特性编译矩阵校验，并完成 `webrtc 0.12.0` / `RUSTSEC-2026-0387` 上游评估记录与常规依赖升级。
- [ ] **上游 `webrtc` 0.17+ 专项回归验证（顺延至后续 `1.x` / `v2.0.0`）**：评估 `patches/webrtc-ice` 是否可回归上游并完成真实 IPv4/IPv6 双栈 OBS → WHEP 实测验证；常规依赖（`base64`、`toml`、`tower-http` 等）已完成首轮升级，`sqlx 0.9` 延后专项适配。
- [x] **扩展边界平滑统一与大文件瘦身**：参考 `SyncProvider` 为 `src/media/music/` 提炼 `MusicProvider` / `MusicRegistry` 统一内部接口（保持配置与 `/api/music/*` 100% 兼容）；按职责拆分 `src/media/music/`、`src/media/link_preview/` 与 `src/sync/qzone_sync/`。
- [x] **`.style` 主题工具链与扩展能力落地**：落地 `sanctuary-style` 静态校验器（`--validate-style`）与最小增量覆写骨架（`--init-style` + `styles/Minimal-Template.style/`），补齐 12 类 `--sc-*` 令牌、`manifest.json` 的 `motion` / `accessibility` / `tokens` 声明式扩展，以及全链路无竞争文件句柄读取与规模上限防护。
- [x] **HTTP 级集成测试补齐**：补充 Axum 路由级集成测试（`/style-assets/*` 白名单、Sync/Music 端点边界）与 `link_preview` SSRF 边界测试。

## 4. `v2.0.0`（重大版本里程碑）

> 注：以下架构级重构均规划在 **`v2.0.0`** 周期实施，`v1.x` 期间不重构当前架构，保持现有同步与配置完全兼容。

- **Wasm 插件化架构与 `sync` 模块剥离**（详见 [docs/PLUGIN_ARCHITECTURE.md](./PLUGIN_ARCHITECTURE.md)）：
  - **统一内容输入契约**：将 `QuotedTweet` 泛化为平台无关的 `QuoteCard`，通过 WIT 定义统一的 `MomentInput` / `MomentBatch` 标准输入接口，由宿主 `ContentSink` 统一负责落库、媒体下载/转码与删除对账熔断；
  - **独立插件项目**：将 `x_sync`、`qzone_sync` 剥离为独立 Wasm 插件项目（`sanctuary-plugin-x`、`sanctuary-plugin-qzone`）及契约库 `sanctuary-plugin-sdk`；
  - **运行时发现与四级合法性校验**：主程序基于 `wasmtime` + Component Model（WIT）扫描 `plugins/` 目录，经清单、哈希/签名、导入导出权限与沙箱实例化校验后加载；
  - **统一注册表驱动**：落地 UI/配置注册树（`设置 -> 插件配置` 独立挂载 `config/plugins/<id>.json` 与 Schema 表单）、事务调度表（`TaskRegistry`）与数据输入表（`IngestRegistry`），并将 `core.browser` 抽象为 `cdp-browser` 宿主能力供插件复用。
- **`.style` 运行时彻底剥离与 SSR 页面模板化（`manifest_version: 2`，路线 A）**（详见 [docs/PAGE_CUSTOMIZATION_V2.md](./PAGE_CUSTOMIZATION_V2.md)）：
  - 引入 **`MiniJinja`** 运行时模板引擎与「激活主题包 `templates/` → 内置默认模板」两级覆写机制，将 `src/web/page/` 瘦身为极薄的 `PageViewModel` 与路由层，移除 Rust 侧硬编码 HTML 拼装；
  - 将核心业务逻辑（PJAX 导航、登录态、评论、点赞、播放器控制、灯箱交互）从主题包 `scripts/core.js` 抽回主程序内置 `/static/runtime.<hash>.js`，主题 JS 通过 `SanctuaryTheme.register` + `AbortSignal` 生命周期隔离运行；
  - 落地 CSS `@layer` 分层、清理行内 `style="..."` 并以 `data-sc-action` 事件委托替代内联 `onclick`，新增 `--dev` 监听与 SSE 热重载以降低主题开发调试成本。
- **强约束 Theme DOM Contract v2**：为导航、阅读器、媒体播放器、评论区与弹窗固化视觉中立的 `data-sc-region` / `data-sc-component` / `data-sc-layout` 契约与 `--sc-*` 语义令牌，解除主题对 M3 内部类名的脆弱耦合。
- **存储层演进与注册表驱动数据库规范**（详见 [docs/STORAGE_V2.md](./STORAGE_V2.md)）：
  - **宿主独占 SQLite 与版本化迁移**：所有数据库连接与 Schema 演进由宿主统一接管，落地 `write_pool(1)` + `read_pool(N)` 读写分离、`sqlx::migrate!` 迁移体系、`UNIQUE(source, external_id)` 幂等键、SQLite FTS5 全文检索与 `VACUUM INTO` 热备份；
  - **三权分立注册表与减负式主题数据**：落地 `TableRegistry`（启动期建表与迁移）、`QueryRegistry`（供 MiniJinja 向上发起只读 `query()`）与 `ActionRegistry`（承接 `data-sc-action` 写/删请求并统一鉴权与 CSRF 校验）；常规主题配置走 `manifest.json` 的 `settings`（零建表），动态数据仅需单个可选 `data/tables.json` 即可由宿主自动建表并生成标准 CRUD。
- **直播与可选组件彻底解耦**：将 `AppState.live` 与 `/api/live/*` 路由改为彻底可选装配，移除 `src/media/live.rs` 兼容桩与顶层强绑定重导出。
- **发布与迁移保障**：提供 `1.x` → `2.0.0` 配置、插件与 `.style` 主题包迁移指南，经 `2.0.0-rc.N` 全平台实测验证后再正式发布。
