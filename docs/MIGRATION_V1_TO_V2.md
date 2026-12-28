# Sanctuary Core `v1.3.x` → `v2.0.0-alpha.1` 迁移指南

本文档面向从 `v1.3.x`（`1.x` 维护线）升级或体验 `v2.0.0-alpha.1` 的站长、主题作者与 Rust 集成开发者，涵盖存储迁移、API 变化、`.style` 主题兼容性及依赖升级注意事项。

> **双线维护提示**：`v2.0.0-alpha.1` 属于早期架构预发布版；生产站点若追求稳定请继续留在 `1.x` 分支（`v1.3.0`）。升级前请务必保留一份完整数据备份。

---

## 1. 数据库自动迁移与安全回退

`v2.0.0-alpha.1` 将 SQLite Schema 管理切换为 `sqlx::migrate!` 版本化迁移（`migrations/user/` 与 `migrations/content/`），并启用 `DbPools` 读写分离连接池与 `PRAGMA foreign_keys = ON`。

- **自动迁移前热备份**：首次启动检测到待执行迁移且存量 `sanctuary.db` / `zone_content.db` 非空时，主程序会自动执行 `VACUUM INTO` 生成迁移前快照，避免升级失败造成数据丢失。
- **说说正文单一事实源**：
  - 新发布的说说正文直接写入 `moments.content`，不再向 `zone_source/` 冗余双写 `content.txt`、`content.md` 与 `comments.json`；
  - 首次启动会自动将存量 `zone_source/text/.../content.txt` 回填至 `moments.content` 并同步建入 FTS5 全文索引；若单条记录尚未回填，读路径仍保留磁盘 `content.txt` 回退兼容。
- **复合去重键**：`moments`、`diaries`、`albums` 的同步去重索引统一为 `UNIQUE(source, external_id)`，迁移脚本会自动清理并重建索引。
- **新增能力**：
  - 全文检索：`moments_fts` / `diaries_fts`（FTS5 `trigram`），公开接口 `GET /api/search?q=<关键词>&limit=<数量>`；
  - 插件键值隔离表：`plugin_kv(plugin_id, key, value, updated_at)`。

---

## 2. 插件运行时底座与新增博主接口

`v2.0.0-alpha.1` 落地了 `PLUGIN_ARCHITECTURE` Phase 1 & Phase 2 宿主运行时底座（内置 X / QQ 空间同步仍保持开箱即用）：

- **新增博主鉴权接口**（需登录博主 Cookie 或携带 `X-Owner-Secret`）：
  - `GET /api/owner/registry/tree`：查看 `设置 -> 插件配置` 动态注册树；
  - `GET /api/owner/plugins/tasks`：查看已注册插件定时任务表；
  - `GET / PUT /api/owner/plugins/{plugin_id}/config`：读写独立插件配置（落盘至 `config/plugins/<plugin_id>.json`）。
- **统一内容入库契约**：宿主提供 `ContentSink`、`MomentInput` / `MomentBatch`、`QuoteCard` 与删除对账 50% 半数熔断保护。
- **身份强校验**：插件清单 `id`、`build_uuid` 与 `requires_plugins[].id` 统一强制使用 RFC 9562 UUIDv7。

---

## 3. `.style` 主题包兼容性与 v2 新特性

- **100% 向后兼容 v1**：现有 `v1.3.x` 的 `.style` 主题包（`Material-Design-3.style`、`Theme-Cola.style`、`Minimal-Template.style` 等）无需修改即可继续加载运行。
- **`.wasm` 安全红线**：`.style` 目录内禁止放置任何 `.wasm` 文件，否则校验器会报 `DISALLOWED_WASM_IN_STYLE` 并回退至内置默认主题。
- **可选升级至 v2 清单**：
  - 在 `manifest.json` 中声明 `"manifest_version": 2`，按需填写 UUIDv7 `id`、`api_version`、`recommended_plugins` 与 `settings_schema`；
  - 样式覆盖层顶部现统一声明 `@layer reset, base, components, plugin, theme, utilities;`，建议主题样式使用 `@layer theme { ... }` 减少 `!important`；
  - 页面自动加载宿主 `/static/runtime/{hash}.js`，主题脚本可通过 `window.SanctuaryTheme.register({ mount, unmount, onRouteChange, onThemeModeChange })` 接入路由级生命周期与 `AbortSignal` 自动清理。

---

## 4. Rust 库调用与依赖升级（开发者）

若作为 Rust crate 依赖或二开 `sanctuary-core`：

- **依赖基线**：升级至 `sqlx 0.9`、`axum 0.8` 与 `axum-server 0.8`；
- **路由参数语法**：所有 Axum 路径参数由 `:param` / `*path` 迁移为 `{param}` / `{*path}`；
- **`AppState` 结构变化**：新增只读连接池 `read_pool`、`content_read_pool` 及插件运行时 `plugins: plugin::PluginRuntime`。
