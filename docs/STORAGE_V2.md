# Sanctuary Core v2.0.0 存储层演进与注册表数据库规范

> **版本约束**：本设计作为 **`v2.0.0`** 大版本里程碑的存储层架构蓝图归档。在 `v1.x` 稳定期内保持现有 `zone_content.db` / `user.db` 表结构与读写逻辑 100% 向后兼容，**不在 `v2.0.0` 之前重构当前架构**。

---

## 1. 核心存储原则

延续 SQLite 单文件极简底座，在 `v2.0.0` 中重点解决「访问边界、版本迁移、多插件隔离、全文检索与并发写锁」五个问题：

1. **访问边界收口（宿主独占 `SqlitePool`）**：
   - 仅主程序 Repository / Storage 层直接持有 SQLite 连接池；
   - Wasm 插件与 `.style` 主题模板**永远不直接执行原始 SQL**，全部通过宿主注册表与受控接口间接操作；
   - 插件私有状态统一写入 `plugin_kv(plugin_id, key, value)`（按 `plugin_id` 强制隔离命名空间，替代全局混用的 `sync_state`）。
2. **版本化迁移（告别 `let _ = ALTER TABLE`）**：
   - 采用 `sqlx::migrate!`（嵌入式 `migrations/0001_xxx.sql`）替代 `schema.rs` 中忽略错误的零散 `ALTER TABLE`；
   - 启动迁移前自动对旧 `.db` 生成带时间戳的备份文件，测试库 `new_test_pool()` 与生产库共用同一套迁移脚本。
3. **多插件联合唯一键与事务原子性**：
   - 将 `moments` / `diaries` / `albums` 的外部 ID 唯一索引升级为复合唯一索引，防止多同步插件 ID 撞车：
     ```sql
     UNIQUE(source, external_id) WHERE source != '' AND external_id != ''
     ```
   - 开启 `PRAGMA foreign_keys = ON`，将「写内容表 + 写 `activities` + 更新同步状态」封装进同一事务。
4. **消除「数据库 + 零散文本/JSON 文件」双写**：
   - **结构化文本全部进 SQLite**：`moments.content`、`diaries.markdown`、`comments.content`、`quoted_json` 统一入库，不再维护易产生孤儿文件的 `txt_url` / `comments_json_url` 冗余文本文件；
   - **二进制大文件全部留磁盘**：图片、视频、音频仍存放于 `zone_source/`，库内仅保存规范化路径与元信息。
5. **内置全站检索（FTS5）、读写分离与热备份**：
   - 为 `moments` 与 `diaries` 正文建立 SQLite **FTS5 虚拟表**（触发器自动增量同步），提供毫秒级全站跨页搜索；
   - 拆分为 **`write_pool`（`max_connections = 1` 串行写）+ `read_pool`（多连接并发只读）**，配合 WAL 模式从根源消除多插件并发写时的 `SQLITE_BUSY`；
   - 提供基于 `VACUUM INTO '<backup_path>'` 的在线热备份，无需停服复制数据库文件。

---

## 2. 注册表驱动的数据库操作（减负版）

为兼顾「统一注册表体验」、「安全边界」与「低开发门槛」，数据库操作按生命周期拆分为三张宿主注册表，并对主题/插件作者隐藏样板代码：

| 操作 | 发起时机与入口 | 宿主注册表 | 安全边界与机制 |
| :--- | :--- | :--- | :--- |
| **建表（DDL）** | 插件启动注册 / 主题可选 `data/tables.json` | **`TableRegistry`** | 仅接受声明式字段 Schema（禁止原始 SQL），宿主自动加 `plugin_<id>_` / `theme_<id>_` 前缀并管理版本迁移 |
| **查表（Read）** | 路由 ViewModel 或 **MiniJinja 模板向上调用 `query()`** | **`QueryRegistry`** | 纯只读、白名单约束、无副作用；MiniJinja 仅允许发只读查表请求，禁止在 `GET` 渲染期做写/删/建表 |
| **写 / 删（Write）** | 模板声明 `data-sc-action`，用户提交时由 `runtime.js` 发 `POST /api/action/:id` | **`ActionRegistry`** | 走标准登录态/博主鉴权 + CSRF + `write_pool` 异步事务，严格限制只能操作自身注册的表 |

### 降低开发者门槛的两项关键简化

1. **主题配置项优先（覆盖 90% 场景，零建表）**：
   - 公告栏文案、友链列表、侧边栏标签、社交图标等低频配置型数据，直接在主题 `manifest.json` 声明配置项，由宿主自动挂载到「设置 → 主题配置」渲染表单并存入 `config/themes/<name>.json`，模板中通过 `{{ theme.settings.* }}` 直接读取，无需建表。
2. **单文件 `data/tables.json` 自动生成 CRUD（覆盖剩余 10% 动态表场景）**：
   - 不要求作者手写 `queries.json` 与 `actions.json`；只需在可选的 `data/tables.json` 中声明表名、字段类型及读写权限（如 `read: "public", write: "owner"`）；
   - 宿主建表完成后，自动向 `QueryRegistry` 注册 `list` / `get` 只读查询，并向 `ActionRegistry` 注册 `create` / `update` / `delete` 写入动作，实现「声明即用」。
