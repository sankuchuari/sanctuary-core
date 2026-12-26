# Sanctuary Core v2.0.0 插件化与统一内容输入架构设计

> **版本约束**：本设计作为 **`v2.0.0`** 大版本里程碑的目标架构蓝图归档。在 `v1.x` 稳定期内保持现有编译期 `SyncProvider` / `SyncRegistry` 与配置结构 100% 向后兼容，**不在 `v2.0.0` 之前重构当前架构**。

---

## 1. 架构目标

1. **核心与同步彻底剥离**：将 `sync` 模块（`x_sync`、`qzone_sync` 等）从 `sanctuary-core` 主仓库拆分至独立项目，主程序仅保留核心服务、宿主能力层与统一内容入库接口。
2. **WebAssembly 运行时发现与加载**：主程序启动时扫描 `plugins/` 目录，动态发现、校验并加载 Wasm 插件，移除编译期 `#[cfg(feature = "sync")]` 硬编码耦合。
3. **注册表驱动运行**：主程序维护统一的界面/配置注册树、运行时事务表与数据输入表；插件通过合法性校验后，声明式注册自身配置项、运行时事务与标准数据输入类型（如 `moment`、`diary`、`album`）。
4. **安全沙箱与能力隔离**：插件运行于 Wasm Component 沙箱内，不直接接触 SQLite、`zone_source/` 文件系统、本地进程或主配置文件；所有外部 I/O 均通过宿主受控能力（Host Capabilities）完成。

---

## 2. 运行时注册表设计（一棵界面树 + 两张核心表）

### 2.1 UI / 配置注册树（`RegistryTree`）

插件配置节点（`core.settings.plugins`）直接挂载于 **`设置 [core.settings]`** 之下，与 `界面设置`、`配置设置` 并列，避免污染主程序 `setting.json` 与 `zone_setting.json`：

```text
主程序根节点（UI / 配置注册树）
├─ 日志                      [core.logs]
├─ 设置                      [core.settings]
│  ├─ 界面设置               [core.settings.ui]
│  │  ├─ 语言
│  │  ├─ 外观与色调
│  │  └─ 日志
│  ├─ 配置设置               [core.settings.config]
│  │  ├─ setting.json           (主程序核心配置)
│  │  └─ zone_setting.json      (空间展示配置)
│  └─ 插件配置（动态挂载）    [core.settings.plugins]
│     ├─ x-sync.json            ← 由 x-sync 插件动态注册
│     └─ qzone-sync.json        ← 由 qzone-sync 插件动态注册
├─ 浏览器                    [core.browser]     ← 同时作为 cdp-browser 宿主能力源
└─ 关于                      [core.about]
```

- 每个插件的持久化配置由宿主独立存放于 `config/plugins/<plugin_id>.json`。
- 插件在注册阶段提供 **JSON Schema**，宿主据此在「设置 → 插件配置」中自动渲染配置表单与字段校验。

### 2.2 事务调度表（`TaskRegistry`）

插件不再自行 `tokio::spawn` 后台循环，而是向宿主声明事务条目：

| 字段 | 说明 |
| :--- | :--- |
| `task_id` | 事务唯一标识（如 `qzone-sync:incremental`） |
| `plugin_id` | 所属插件 ID |
| `kind` | `interval`（定时）/ `manual`（手动触发）/ `rescan`（全量补扫） |
| `interval_secs` | 定时周期（仅 `interval` 生效） |
| `timeout_secs` | 单次执行超时上限 |
| `enabled` | 是否启用 |

由宿主调度器统一负责定时触发、单插件并发互斥锁、失败退避、超时中止与运行日志归档。

### 2.3 数据输入表（`IngestRegistry`）

插件在 `manifest` 与 `describe()` 中显式声明可产出的标准数据类型（`moment`、`diary`、`album` 等），宿主仅对已声明类型开放对应的 `content-sink` 写入权限，并在入库时强制将 `source` 锁定为当前 `plugin_id`，防止跨插件篡改数据。

---

## 3. Wasm 运行时、包形态与四级合法性门禁

### 3.1 运行时选型
- 采用 **`wasmtime` + WebAssembly Component Model（WIT）** 作为插件运行时与跨语言 ABI 规范。
- 强类型 `record` / `variant` / `list` 直接在 WIT 契约层约束，避免裸指针与手工内存管理，并支持 Rust / Go / TypeScript / Python 等多语言编写插件。

### 3.2 插件包目录规范
```text
plugins/
└─ qzone-sync/
   ├─ plugin.toml       # 元信息、WIT 契约版本、权限声明、事务声明、配置 Schema
   ├─ plugin.wasm       # Wasm Component 二进制（wasm32-wasip2）
   └─ plugin.sig        # 可选：Ed25519 发布签名
```

### 3.3 启动扫描与四级合法性校验
主程序扫描 `plugins/` 时依次执行以下校验，任一环节失败即隔离禁用该插件，不阻断主程序启动：
1. **结构与清单校验**：校验 `plugin.toml` 完整性、`plugin_id` 命名唯一性与目标 WIT API 版本兼容性。
2. **完整性与信任校验**：校验 `plugin.wasm` 的 SHA-256 哈希（开启签名策略时验证 Ed25519 公钥签名）。
3. **静态导入/导出校验**：检查 Wasm `imports` 是否严格落入 `plugin.toml` 声明的权限集合，检查 `exports` 是否满足目标 WIT world。
4. **沙箱实例化校验**：在 CPU Fuel 与内存上限约束下实例化并调用 `describe()`，将配置 Schema、事务条目与数据类型写入三张注册表。

---

## 4. 宿主能力授予（Host Capabilities）

Wasm 沙箱本身不直接操作本地浏览器、`ffmpeg`、磁盘或数据库，宿主按插件声明的权限按需授予受控能力：

| 宿主能力接口 | 职责与安全边界 |
| :--- | :--- |
| `http-client` | 仅允许访问 `plugin.toml` 声明的域名白名单，阻止内网 SSRF |
| `cdp-browser` | 复用主程序 `core.browser` 的 Chromium CDP 实例，插件仅发送导航/JS 求值请求 |
| `media-ingest` | 接收远端媒体 URL 与可选请求头/Cookie 标记，由宿主统一完成下载、`ffmpeg` HLS→MP4 封装、视频首帧去重与落盘至 `zone_source/` |
| `kv-state` | 按 `plugin_id` 自动隔离命名空间的同步状态存储（替代直连 `sync_state` 表） |
| `content-sink` | 统一内容入库、增量去重与删除对账（内置熔断保护：待删超过本地半数自动中止） |

---

## 5. 统一说说输入结构接口（WIT 草案）

将现有 `QuotedTweet` 泛化为平台无关的 `quote-card`，统一表达原创说说、转发引用、媒体输入与删除对账：

```wit
package sanctuary:plugin@0.1.0;

interface types {
    enum media-kind {
        image,
        video,
        audio,
    }

    record media-input {
        kind: media-kind,
        remote-url: string,
        referer: option<string>,
        use-browser-cookies: bool,
        alt: option<string>,
    }

    /// 平台无关的引用/转发卡片（替代原 QuotedTweet）
    record quote-card {
        external-id: option<string>,
        author-name: string,
        author-handle: option<string>,
        author-avatar-url: option<string>,
        text: string,
        media: list<media-input>,
        created-at: option<s64>,
        source-url: option<string>,
        nested-quote-json: option<string>,
    }

    enum content-format {
        plain-text,
        markdown,
    }

    /// 统一的说说标准输入结构（source 由宿主强制覆写为 plugin_id）
    record moment-input {
        external-id: string,
        text: string,
        format: content-format,
        media: list<media-input>,
        quote: option<quote-card>,
        tags: list<string>,
        created-at: s64,
        updated-at: option<s64>,
        external-url: option<string>,
        remote-signature: option<string>,
    }

    variant moment-op {
        upsert(moment-input),
        delete-by-external-id(string),
    }

    record moment-batch {
        ops: list<moment-op>,
        complete-scan: bool,
        window-min-ts: option<s64>,
        alive-external-ids: list<string>,
    }
}
```

---

## 6. 仓库拆分与 `v2.0.0` 分阶段实施路线

### 目标仓库划分
- **`sanctuary-plugin-sdk`**：独立契约仓库，存放 `.wit` 定义、标准输入结构（`MomentInput` / `DiaryInput` / `AlbumInput`）与配置 Schema 辅助库。
- **`sanctuary-core`**：主程序，提供 `PluginManager`、`RegistryTree`、`TaskRegistry`、`IngestRegistry` 与宿主能力实现。
- **`sanctuary-plugin-x`**：独立 X（Twitter）同步插件（编译目标 `wasm32-wasip2`）。
- **`sanctuary-plugin-qzone`**：独立 QQ 空间同步插件（编译目标 `wasm32-wasip2`，使用宿主 `cdp-browser` + `media-ingest` 能力）。

### 分阶段实施（均在 `v2.0.0` 开发周期启动）
1. **Phase 1（统一输入契约与入库层）**：在主程序内部落地 `MomentInput` / `QuoteCard` / `ContentSink` 与删除对账熔断逻辑。
2. **Phase 2（注册表树与插件配置独立）**：落地 `RegistryTree`（含 `设置 -> 插件配置`）、`TaskRegistry` 与 `config/plugins/<id>.json` Schema 表单渲染。
3. **Phase 3（引入 `wasmtime` + WIT 并迁出 `x_sync`）**：跑通 `plugins/` 扫描、四级合法性校验、`sanctuary-plugin-x` 独立加载与定时事务调度。
4. **Phase 4（抽离 `core.browser` 宿主能力并迁出 `qzone_sync`）**：暴露 `cdp-browser` 与 `media-ingest` WIT 能力，完成 `sanctuary-plugin-qzone` 独立剥离。
