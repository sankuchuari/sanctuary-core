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

### 3.2 插件包目录规范与 Manifest 身份字段
```text
plugins/
└─ qzone-sync/
   ├─ plugin.toml       # 必填：id（UUIDv7）、name、version、可选 build_uuid（UUIDv7）、WIT 契约版本、权限/事务/路由/插槽声明与配置 Schema
   ├─ plugin.wasm       # Wasm Component 二进制（wasm32-wasip2）
   ├─ plugin.sig        # 可选：Ed25519 发布签名
   ├─ templates/        # 可选：插件自带默认独立页面（page.html）或插槽挂件（widget.html）
   └─ assets/           # 可选：插件页面作用域样式（@layer plugin）与静态资源
```

在 `plugin.toml` 中严格区分以下身份与版本字段：

| 字段名 | 类型 / 示例 | 变化规则 | 核心作用 |
| :--- | :--- | :--- | :--- |
| **`id`**（插件主标识，必填） | **UUIDv7**（初始化项目时生成一次，**永久不变**） | 整个插件生命周期内固定 | 唯一锁定“这是哪一个插件”，用于关联配置/数据目录（`config/plugins/<id>.json`、`plugin_kv`、`source`）、主题 `recommended_plugins` 绑定及跨版本替换依据 |
| **`author`**（作者/命名空间，必填） | 字符串，如 `"sankuchuari"` | 与 `id` 绑定，随项目固定 | 命名空间绑定与防抄袭校验；与 `id` 联合校验，防止他人直接复制工程模板未改 `id` 导致抢占覆盖 |
| **`name`**（展示名，必填） | 字符串，如 `"qzone-sync"`、`"my-logger"` | 可按需修改 | 给人看的名字、日志输出、重名告警 |
| **`version`**（语义化版本，必填） | SemVer，如 `"1.2.0"` | 每次发布递增 | 宿主机比较新旧、同 `id` 多包共存时决定“谁留下、谁淘汰”的核心依据 |
| **`api_version`**（宿主兼容范围，必填） | SemVer 范围，如 `"^2.0"` | 随目标契约演进 | 声明兼容的宿主插件 API 版本范围；不兼容时直接隔离并给出清晰版本提示 |
| **`build_uuid`**（构建标识，可选） | **UUIDv7**（每次打包/CI 构建生成） | 每次构建变化 | 当开发者忘了改 `version`（两个同 `id` 包版本相同）时，靠 `build_uuid` 内嵌时间戳兜底判断谁更新 |
| **`requires_plugins`**（前置插件依赖，可选） | 数组：`{ id: UUIDv7, version_req, name? }` | 按需声明 | 声明必须先加载的前置插件与 SemVer 范围，缺失/版本不符或循环依赖时仅禁用受影响插件并提示缺失项 |

> **强身份门禁与防模板抄袭防线**：
> 1. **UUIDv7 门禁**：`plugin.toml` 缺失 `id`、`id` 格式非法或版本位非 **UUIDv7**，或 `build_uuid` / `requires_plugins[].id` 非合法 UUIDv7 时，主程序**直接拒绝加载**该插件。
> 2. **脚手架自动生成**：工具链提供 `create-plugin` 命令，初始化插件工程时自动生成全新的 UUIDv7 写入 `id`，避免手工复制模板导致撞车。
> 3. **命名空间绑定防抢占**：扫描 `plugins/` 发现相同 `id` 的多个包时，先比对 `author`（及可选入口符号/包名）：**一旦发现同 `id` 下的 `author` 不一致，直接判定为复制模板未改 `id` 并拒绝加载冲突包**，绝不盲目覆盖；仅在 `author` 一致时，才按 `version` 更高者留存、`version` 相同时按 `build_uuid` 时间戳较新者留存的规则淘汰旧包。

### 3.3 启动扫描、内存归并筛选与四级合法性校验

扫描完 `plugins/` 下所有候选包后，在真正实例化/挂载前，先在内存中执行一轮**四步归并筛选**：
1. **按 `id`（固定 UUIDv7）分组**：相同 `id` 归入同一组（代表同一插件的不同版本或重复文件）；先校验组内 `author` 一致性，若 `author` 不一致则判定为模板抄袭未改 `id` 并拒绝加载冲突包。
2. **同组内比对版本（留新弃旧）**：
   - 优先按 SemVer 规则比较 `version`（如 `1.2.0 > 1.1.9`）；
   - 若 `version` 相同，再比较 `build_uuid`（UUIDv7 自带毫秒时间戳，数值大者为后构建）；若连 `build_uuid` 也完全一致，判定为重复文件，直接去重保留一份并输出 Debug/Warn 日志。
3. **跨组检查 `name` 冲突（防误用）**：两个不同 `id` 的插件若 `name` 完全相同（独立开发者撞名），按宿主配置策略处理：
   - **严格模式**：拒绝后加载的插件并报错，提示名称冲突；
   - **宽松模式**：均允许加载，但在内部注册表与 CLI 调用时自动以 `name#<id前8位>` 区分。
4. **依赖拓扑与版本校验**：校验 `api_version` 与当前宿主的兼容性，并按 `requires_plugins`（UUIDv7 + `version_req`）构建加载拓扑；存在缺失前置、版本不满足或循环依赖时，隔离禁用受影响插件并在后台给出清晰缺失指引。
5. **执行加载**：按拓扑顺序对筛选出的“胜出版本”执行后续 Wasm 实例化与注册表挂载。

对每个候选包及胜出版本，依次执行以下四级校验，任一环节失败即隔离禁用该插件，不阻断主程序启动：
1. **结构与清单校验**：校验 `plugin.toml` 完整性、`id` 必须为合法 **UUIDv7**、`author` / `name`、SemVer `version` 与 `api_version` 范围合法性（若含 `build_uuid` 或 `requires_plugins[].id` 亦须为合法 UUIDv7），以及目标 WIT API 版本兼容性。
2. **完整性与信任校验**：校验 `plugin.wasm` 的 SHA-256 哈希（开启签名策略时验证 Ed25519 公钥签名）。
3. **静态导入/导出校验**：检查 Wasm `imports` 是否严格落入 `plugin.toml` 声明的权限集合，检查 `exports` 是否满足目标 WIT world。
4. **沙箱实例化校验**：在 CPU Fuel 与内存上限约束下实例化并调用 `describe()`，将配置 Schema、事务条目、数据类型及可选页面/插槽写入注册表。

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

## 6. 插件留存、功能形态边界与页面/插槽挂载

### 6.1 四分离留存模型（卸载不丢历史数据）
- **插件代码包**：`plugins/<plugin_id>/`（升级/替换仅动该目录）。
- **持久化配置**：`config/plugins/<plugin_id>.json`（由宿主按 Schema 托管）。
- **私有同步状态**：宿主 SQLite `plugin_kv(plugin_id, key, value)` 按命名空间隔离。
- **业务产出数据**：通过 `ContentSink` 写入主表（强制标记 `source = plugin_id`，联合唯一键 `UNIQUE(source, external_id)`），媒体统一落盘 `zone_source/`；私有结构化表走 `TableRegistry` 自动加 `plugin_<id>_` 前缀。移除插件包后默认保留已入库历史内容与媒体，仅在用户显式清理时删除。

### 6.2 同步、音乐与直播的实现边界
| 功能域 | 架构形态 | 职责边界 |
| :--- | :--- | :--- |
| **同步（Sync）** | **纯 Wasm 插件**（`wasm32-wasip2`） | `x_sync`、`qzone_sync` 等拆为独立仓库，通过 `TaskRegistry` + `IngestRegistry` 与宿主能力工作 |
| **音乐（Music）** | **宿主播放核 + 可选 Wasm `MusicProvider` 插件** | 宿主负责常驻播放器状态机与音频流；音源插件仅提供歌单/搜索/播放地址解析，**不自带完整播放器 UI** |
| **直播（Live）** | **原生可选 Crate（`sanctuary-live`）或原生 Sidecar 子进程** | WebRTC（ICE/DTLS/UDP）与音视频管线留在原生层，不强塞进 Wasm 沙箱；`v2.0.0` 彻底可选装配 |

### 6.3 插件自带 UI、布局模式与跨页防重复
- **独立页面（`PageRegistry`）**：带强后台逻辑的插件可在 `templates/` 中自带默认页面，继承当前 `.style` 的 `base.html` 并在 `plugin.toml` 声明三档语义布局 `layout = "default" | "wide" | "blank"`（宿主同步至 `<body data-sc-layout>`，`wide` 收起侧边栏并保留最小导航入口，`blank` 提供纯画布）。
- **跨路由挂件（`SlotRegistry`）**：
  - 全局常驻组件（如音乐播放器）挂载在 `[data-sc-region="main"]` 之外的 `global.overlay` 等持久槽位，PJAX 切页不销毁不断流；
  - 随路由挂载的挂件（如留言板、评论区、侧边栏卡片）按 `slot` 与 `routes` 声明注入。
- **防重复三道防线**：
  1. 常见单实例核心组件统一使用宿主标准角色枚举（`core.music-player`、`core.comments`、`core.search` 等），禁止自由命名，同角色强制单实例互斥（`.style` 自建优先，插件兜底）；
  2. 数据源型插件（如 `MusicProvider`）不自带冗余播放器 UI；
  3. 后台「设置 → 布局与插槽」提供全站槽位可视化开关与排序，兜底解决任意自定义挂件冲突。
- **安全红线**：`.style` 主题包**禁止**包含 `.wasm` 或申请后台联网/定时任务/浏览器权限；主题如需联动强后台能力，必须在 `manifest.json` 的 `recommended_plugins` 中声明对应插件并**强制附带该插件的 UUIDv7**（详见 [docs/PAGE_CUSTOMIZATION_V2.md](./PAGE_CUSTOMIZATION_V2.md)）。

---

## 7. 开发者工具链、打包格式与免克隆开发闭环（DX）

插件开发**无需克隆或编译 `sanctuary-core` 主项目**：开发者只需下载单个预编译的 `sanctuary` 主程序二进制与所选语言的轻工具链（Rust `wasm32-wasip2` 或 TypeScript `jco`），所有脚手架、校验与打包能力均作为 **`sanctuary` 内置子命令**提供：

1. **创建阶段（`sanctuary create-plugin <name>`）**：
   - 交互式选择工程模板：`sync`（定时同步）、`music`（音源）、`page`（独立页面/插槽 UI）、`minimal`（空壳），提供 Rust 与 TypeScript 两套官方模板；
   - **自动生成全新 UUIDv7** 写入 `plugin.toml` 的 `id`（附不可修改与二次开发重生成提示），预填 `author`、`version = "0.1.0"` 与匹配的 WIT 契约版本，并关联 `plugin.toml` JSON Schema 实现 IDE 自动补全；
   - **自动生成 `DEV_GUIDE.md`（开发者须知，打包时自动排除）与用户向 `README.md` 骨架**，开箱即有命令、权限声明与 `PageRegistry`/`SlotRegistry` 速查。
2. **编写阶段（SDK 与本地 Mock 单测）**：
   - `sanctuary-plugin-sdk` 通过宏/包装函数（如 `#[sanctuary_plugin]`、`definePlugin(...)`）隐藏 `wit-bindgen` 样板代码，并支持从配置结构体自动推导 JSON Schema（单一事实源）；
   - 提供 `sanctuary-plugin-test` 本地 Mock 宿主库，允许在 `cargo test` / `vitest` 中直接 Mock `http-client`、`kv-state`、`content-sink` 与 `cdp-browser` 完成单元测试。
3. **调试阶段（热重载、`--dry-run` 与透明报错）**：
   - **外挂开发目录热重载**：支持 `sanctuary --dev --plugin-dir ./my-plugin` 监听源码产物变更；修改 `templates/` / CSS 走 SSE 秒级刷新，重新编译 `plugin.wasm` 后自动卸载旧实例并热加载新实例（保留配置与 `plugin_kv`，无需重启主程序）；
   - **单步触发与 `--dry-run` 干跑**：支持手动单步触发同步任务，开启 `--dry-run` 后真实完成抓取解析并打印 `MomentBatch` 预览，但不落库、不下载媒体；
   - **可观测性与清晰报错**：插件日志统一带 `[plugin:<name>]` 标签流式输出至终端与宿主日志页；`--dev` 模式保留 DWARF 源码行号映射并汇报单次执行的 Fuel 与内存峰值；权限拦截直接给出可复制的 `plugin.toml` 修复建议。
4. **校验、单包导出与整合包（`.scplugin` / `.scbundle`）**：
   - `sanctuary plugin check` 复用宿主同一套四级校验与模板语法检查；
   - `sanctuary plugin pack` 自动生成本次构建的 **`build_uuid`（UUIDv7）**、计算 `checksums.json`（SHA-256，可选 Ed25519 签名），自动排除 `DEV_GUIDE.md` / `.git` 等开发文件，导出标准单文件 **`.scplugin`**；
   - 需与主题联合分发时，通过 `sanctuary bundle pack --style <*.scstyle> --plugin <*.scplugin> [--preset <preset.json>]` 导出整合包 **`.scbundle`**（含 `bundle.json` 清单与全包 SHA-256，详见 [docs/PAGE_CUSTOMIZATION_V2.md](./PAGE_CUSTOMIZATION_V2.md) 第 4 节）。
5. **静态源索引（`registry.json`，在线发现与一键更新）**：
   - 支持在宿主配置中订阅一个或多个静态 JSON 索引源（例如 GitHub 托管的官方/社区 `registry.json`，未配置时完全离线可用）；
   - `registry.json` 按 **UUIDv7 `id`** 统一索引 `plugins`、`styles`、`bundles` 三类条目，每项包含 `id`、`author`、`name`、`latest_version`、`api_version`、`download_url`、`sha256`、可选 `sig_url` 及 `requires_plugins` / `recommended_plugins`；
   - 宿主可按 `id` 自动检测本地已装包的更新，支持后台「浏览/安装/一键更新」及 CLI `sanctuary install <uuid|name>` / `sanctuary update`；下载后强制校验 `sha256`（可选验签）并走同一套权限审批弹窗与四级校验门禁，绝不静默授权。

---

## 8. 仓库拆分与 `v2.0.0` 分阶段实施路线

### 目标仓库划分
- **`sanctuary-plugin-sdk`**：独立契约仓库，存放 `.wit` 定义、标准输入结构（`MomentInput` / `DiaryInput` / `AlbumInput`）、`sanctuary-plugin-test` Mock 库与配置 Schema 辅助库。
- **`sanctuary-core`**：主程序，提供 `PluginManager`、`RegistryTree`、`TaskRegistry`、`IngestRegistry`、`PageRegistry`、`SlotRegistry`、宿主能力实现与 `sanctuary-cli` 工具链。
- **`sanctuary-plugin-x`**：独立 X（Twitter）同步插件（编译目标 `wasm32-wasip2`）。
- **`sanctuary-plugin-qzone`**：独立 QQ 空间同步插件（编译目标 `wasm32-wasip2`，使用宿主 `cdp-browser` + `media-ingest` 能力）。

### 分阶段实施（均在 `v2.0.0` 开发周期启动）
1. **Phase 1（统一输入契约与入库层）**：在主程序内部落地 `MomentInput` / `QuoteCard` / `ContentSink` 与删除对账熔断逻辑。
2. **Phase 2（注册表树与插件配置独立）**：落地 `RegistryTree`（含 `设置 -> 插件配置`）、`TaskRegistry` 与 `config/plugins/<id>.json` Schema 表单渲染。
3. **Phase 3（引入 `wasmtime` + WIT 并迁出 `x_sync`）**：跑通 `plugins/` 扫描、四步归并筛选与四级合法性校验（含强制 UUIDv7 与 `author` 防抄袭门禁）、`sanctuary-cli` 脚手架与 `--plugin-dir` 热重载，以及 `sanctuary-plugin-x` 独立加载与定时事务调度。
4. **Phase 4（抽离 `core.browser` 宿主能力并迁出 `qzone_sync`）**：暴露 `cdp-browser` 与 `media-ingest` WIT 能力，完成 `sanctuary-plugin-qzone` 独立剥离。
