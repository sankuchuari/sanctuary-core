# Sanctuary Core `v1.3.x` → `v2.0.0-alpha.2` 迁移指南

本文档面向从 `v1.3.x`（`1.x` 维护线）升级或体验 `v2.0.0-alpha.1` / `v2.0.0-alpha.2` 的站长、主题作者与 Rust 集成开发者，涵盖存储迁移、WASM 插件运行时、MiniJinja 模板引擎、三权分立数据注册表、`.style` 主题兼容性及依赖升级注意事项。

> **双线维护提示**：`v2.0.0-alpha.2` 属于早期架构预发布版；生产站点若追求稳定请继续留在 `1.x` 分支（`v1.3.0`）。升级前请务必保留一份完整数据备份。

---

## 1. 数据库自动迁移与三权分立数据注册表

`v2.0.0-alpha.1` 将 SQLite Schema 管理切换为 `sqlx::migrate!` 版本化迁移（`migrations/user/` 与 `migrations/content/`），并启用 `DbPools` 读写分离连接池与 `PRAGMA foreign_keys = ON`。`v2.0.0-alpha.2` 在此基础上进一步引入注册表驱动数据库层：

- **自动迁移前热备份**：首次启动检测到待执行迁移且存量 `sanctuary.db` / `zone_content.db` 非空时，主程序会自动执行 `VACUUM INTO` 生成迁移前快照，避免升级失败造成数据丢失。
- **说说正文单一事实源**：
  - 新发布的说说正文直接写入 `moments.content`，不再向 `zone_source/` 冗余双写 `content.txt`、`content.md` 与 `comments.json`；
  - 首次启动会自动将存量 `zone_source/text/.../content.txt` 回填至 `moments.content` 并同步建入 FTS5 全文索引；若单条记录尚未回填，读路径仍保留磁盘 `content.txt` 回退兼容。
- **复合去重键**：`moments`、`diaries`、`albums` 的同步去重索引统一为 `UNIQUE(source, external_id)`，迁移脚本会自动清理并重建索引。
- **三权分立数据注册表（`alpha.2` 新增）**：
  - `TableRegistry`：支持主题包在 `data/tables.json` 中声明自定义表（自动加 `theme_<id>_` / `plugin_<id>_` 前缀并支持增量加列迁移），自动派生 `<ns>.<table>.{list,get,create,update,delete}`；
  - `QueryRegistry`：公开/鉴权只读查询接口 `GET /api/query/{id}`（仅走 `content_read_pool`），并支持在 MiniJinja 模板中通过 `query(name, params)` 只读调用；
  - `ActionRegistry`：受控写入接口 `POST /api/action/{id}`（仅走 `content_pool` 显式事务，内置同源 CSRF 校验、身份策略与禁言拦截），配合 `runtime.js` 的 `data-sc-action` 声明式触发；
  - 博主内省端点：`GET /api/owner/data_registry`。
- **其他存储能力**：
  - 全文检索：`moments_fts` / `diaries_fts`（FTS5 `trigram`），公开接口 `GET /api/search?q=<关键词>&limit=<数量>`；
  - 插件键值隔离表：`plugin_kv(plugin_id, key, value, updated_at)`。

---

## 2. WASM 插件运行时与 CLI 工具

`v2.0.0-alpha.2` 完成了 `wasmtime 52` + WASI p2 Component Model 沙箱运行时、`sanctuary-plugin-sdk` 与 L1–L4 加载调度链（内置 X / QQ 空间同步仍保持开箱即用）：

- **新增博主鉴权接口**（需登录博主 Cookie 或携带 `X-Owner-Secret`）：
  - `GET /api/owner/registry/tree`：查看 `设置 -> 插件配置` 动态注册树；
  - `GET /api/owner/plugins/tasks`：查看已注册插件定时任务表；
  - `GET /api/owner/plugins/status`：查看插件运行状态、最近调度结果与健康度；
  - `GET / PUT /api/owner/plugins/{plugin_id}/config`：读写独立插件配置（落盘至 `config/plugins/<plugin_id>.json`）。
- **插件开发与校验 CLI**：
  - `sanctuary-core plugin check <dir>`：校验插件清单、UUIDv7、能力白名单与 `.wasm` 二进制；
  - `sanctuary-core plugin pack <dir> [out]`：打包可分发 `.scplugin` 归档；
  - `--plugin-dir <dir>`：启动时指定自定义插件目录。
- **可选精简编译**：`wasm-plugins` 为默认启用的 Cargo Feature；在极简/嵌入式构建中可通过 `--no-default-features` 移除 `wasmtime` 与 `wasmtime-wasi`。
- **统一内容入库契约**：宿主提供 `ContentSink`、`MomentInput` / `MomentBatch`、`QuoteCard` 与删除对账 50% 半数熔断保护；插件清单 `id`、`build_uuid` 与 `requires_plugins[].id` 统一强制使用 RFC 9562 UUIDv7。

---

## 3. `.style` 主题包、MiniJinja 模板与 `theme.settings`

- **100% 向后兼容 v1**：现有 `v1.3.x` 的 `.style` 主题包（`Material-Design-3.style`、`Theme-Cola.style`、`Minimal-Template.style` 等）无需修改即可继续加载运行。
- **`.wasm` 安全红线**：`.style` 目录内禁止放置任何 `.wasm` 文件，否则校验器会报 `DISALLOWED_WASM_IN_STYLE` 并回退至内置默认主题。
- **三层 MiniJinja 模板覆写（`alpha.2` 新增）**：
  - 查找优先级为 `styles/<active>.style/templates/<name>` → `<base_dir>/templates/<name>` → 编译期内嵌默认模板（`layout.html`、`home.html`、`moments.html`、`diaries.html`）；
  - 禁止路径穿越与符号链接逃逸，单模板上限 512 KiB，开启 HTML 自动转义，且覆写模板解析/渲染失败时自动回退至内置模板保证零白屏；
  - `theme.settings` 会自动合并 `manifest.json` 中 `settings_schema` 的默认值与 `config/theme_settings.json` 的用户覆写项；
  - 样式覆盖层顶部统一声明 `@layer reset, base, components, plugin, theme, utilities;`，页面自动加载 `/static/runtime/{hash}.js`，支持 `SanctuaryTheme.register(...)`、`SanctuaryTheme.invokeAction(...)`、`SanctuaryTheme.query(...)` 及 `<button>` / `<form>` 上的 `data-sc-action` 声明式动作。

---

## 4. Rust 库调用与依赖升级（开发者）

若作为 Rust crate 依赖或二开 `sanctuary-core`：

- **依赖基线**：升级至 `sqlx 0.9`、`axum 0.8`、`axum-server 0.8`、`minijinja 2` 与可选 `wasmtime 52`；
- **路由参数语法**：所有 Axum 路径参数由 `:param` / `*path` 迁移为 `{param}` / `{*path}`；
- **`AppState` 结构变化**：新增只读连接池 `read_pool`、`content_read_pool`、插件运行时 `plugins: plugin::PluginRuntime` 以及三权分立数据注册表 `data_registry: storage::data_registry::DataRegistry`。
