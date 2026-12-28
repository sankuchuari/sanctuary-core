# 依赖锁定与补丁说明

本文档说明 `sanctuary-core` 中关键外部依赖的版本策略、本地补丁原因以及升级验证清单，便于长期维护与协作。

## 1. 关键依赖与版本策略

| 依赖 | 当前约束 | 用途 | 维护说明 |
| :--- | :--- | :--- | :--- |
| `webrtc` | `=0.12.0` | WebRTC WHEP 服务端低延迟直播分发 | 0.12 系列仍在演进且与 `patches/webrtc-ice` 版本强绑定，严禁无测试跨版本升级 |
| `webrtc-ice` | 本地补丁（`patches/webrtc-ice`，`0.12.0`） | ICE 候选收集、IPv4/IPv6 双栈与候选对提名 | 通过 `[patch.crates-io]` 覆盖上游 crate，详见下文 |
| `ncmdump` | `=0.8.0`（可选，由 `music` feature 控制） | 网易云 `.ncm` 音频文件解密 | 小众依赖，严格锁定补丁版本；不需要音乐库时可通过 `--no-default-features` 完全移除 |
| `eframe` / `egui` | `0.29` | 原生跨平台桌面端控制界面（Windows / macOS / Linux） | 升级主版本常伴随渲染与事件 API 变更，建议随大版本集中升级 |

## 2. 为什么需要本地补丁 `patches/webrtc-ice`

在 `[patch.crates-io]` 中通过 `webrtc-ice = { path = "patches/webrtc-ice" }` 覆盖上游 `webrtc-ice 0.12.0`，主要解决生产环境中 WebRTC 直播推拉流的以下问题：

1. **IPv4 / IPv6 双栈 ICE 兼容**：修复部分双栈网络下候选地址收集与绑定行为异常，确保同时支持公网 IPv6 与 IPv4 观众直连。
2. **Peer-Reflexive（`prflx`）候选与 Nomination 缺陷**：修复部分 NAT / 路由器环境下对端反射候选（`prflx`）处理与候选对提名（nomination）状态机卡死，导致浏览器 WHEP 停留在 `Checking` / `Connecting` 无法出画的问题。

### 升级上游 `webrtc` / `webrtc-ice` 的检查清单

在考虑移除本地补丁或升级 `webrtc` 版本前，请按顺序完成验证：

1. 在上游 `webrtc-rs/webrtc` 与 `webrtc-rs/ice` 的 Release Notes 中确认上述双栈与 `prflx`/nomination 问题已合入目标版本。
2. 同步更新 `Cargo.toml` 中的 `webrtc = "=0.x.y"` 版本号，并移除或重基（rebase）`patches/webrtc-ice`。
3. 运行全套自动化测试与文档检查：
   ```bash
   cargo check --all-targets
   cargo test
   cargo check --no-default-features
   RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --document-private-items
   ```
4. 在真实双栈网络（至少覆盖 IPv6 直连 + IPv4 NAT 观众端）验证 OBS RTMP 推流 → 浏览器 WHEP 首帧出画与音画同步。

## 3. Cargo Features 裁剪矩阵

`sanctuary-core` 通过 Cargo features 将桌面 GUI、直播引擎、音乐曲库与外部同步解耦，核心博客/相册/说说/留言板与 SSR 页面引擎在所有组合下均保持可用：

| Feature 组合 | 命令示例 | 包含能力 |
| :--- | :--- | :--- |
| 默认全量（`gui` + `live` + `music` + `sync`） | `cargo build --release` | 桌面 GUI + 核心站点 + 低延迟直播 + 音乐曲库（含 `.ncm`）+ X/QQ 空间同步 |
| 极简无头核心（仅站点核心） | `cargo build --release --no-default-features` | 移除 `eframe/egui`、`sanctuary-live`（`webrtc`）、`ncmdump` 与外部社交同步逻辑 |
| 无头站点 + 音乐库（OpenWrt / 服务器常用） | `cargo build --release --no-default-features --features music` | 极简无头核心 + 本地音乐曲库与 `.ncm` 解密 |
| 无头站点 + 外部同步 | `cargo build --release --no-default-features --features sync` | 极简无头核心 + X / QQ 空间同步与全局补漏重扫 |
| 无头站点 + 直播引擎 | `cargo build --release --no-default-features --features live` | 极简无头核心 + WebRTC WHEP / RTMP / SRT 直播推拉流 |
| 全功能无头服务器 | `cargo build --release --no-default-features --features live,music,sync` | 除原生桌面 GUI 外的全部服务端能力 |

## 4. 工具链兼容性（Rust Edition 2024）

本项目采用 `edition = "2024"`，**最低支持 Rust 版本（MSRV）为 1.85.0**。根目录已提供 `rust-toolchain.toml`（默认跟踪 `stable` 通道并包含 `rustfmt` / `clippy`）。若在旧版 IDE 或 CI 中遇到语法解析报错，请先执行 `rustup update stable` 升级工具链。

## 5. 已知依赖安全通告与评估说明

### `rsa < 0.10.0`（CVE-2023-49092 / RUSTSEC-2023-0071）

- **现象**：GitHub Dependabot 对 `Cargo.lock` 中的 `rsa 0.9.10` 报告 Moderate 级时序侧信道告警（Marvin Attack），并提示无法自动升级至 `0.10.0`。
- **原因与影响评估**：`Cargo.lock` 中唯一引用 `rsa` 的包为 `sqlx-mysql`（作为 `sqlx 0.8` 的可选依赖被 Cargo 写入锁文件）。本项目仅启用了 `sqlx` 的 `runtime-tokio` 与 `sqlite` 特性，未启用 `mysql`，`rsa` 不会进入任何目标平台的实际编译产物与运行时。
- **验证与防回归**：仓库已在 `deny.toml` 中将 `rsa` 加入 `[bans].deny`，并在 `.github/workflows/security.yml` 中自动断言 `cargo tree -i rsa --workspace --all-features` 输出为空。
- **处理策略**：在 Dependabot 安全告警页按 *Vulnerable code is not actually used* 忽略该条目，待上游 `sqlx` 大版本升级移除或切换 `rsa 0.9` 后自然消除。

### `crypto-bigint 0.5.5`（RUSTSEC-2026-0387，仅 `live` 特性）

- **现象**：启用 `live` 特性时，锁定的 `webrtc 0.12.0` → `webrtc-dtls 0.11.0` → `p256 0.13.2` / `p384 0.13.1` 间接引入 `crypto-bigint 0.5.5`，触发常时间实现时序差异通告（`RUSTSEC-2026-0387`）。关闭 `live` 特性（`--no-default-features` 或 OpenWrt 构建）不受影响。
- **上游状态与处理策略**：上游 `webrtc-rs/webrtc` 已在 `v0.17.3` 中通过将 `p256`/`p384` 升级至 `0.14` 修复该问题。由于从 `webrtc 0.12.0` 跨越至 `0.17.x` 涉及 API 变更且需重估 `patches/webrtc-ice` 的双栈与 `prflx`/nomination 补丁，当前已在 `deny.toml` 中显式登记并追踪，待专项升级并在真实 IPv4/IPv6 双栈环境完成 OBS → WHEP 实测验证后一并移除豁免。

### `quick-xml 0.30.0`（RUSTSEC-2026-0194 / RUSTSEC-2026-0195，仅 Linux `gui` 特性）

- **现象**：启用 `gui` 特性在 Linux 目标上构建时，`eframe 0.29.1` → `egui-winit 0.29.1` → `accesskit_winit` → `accesskit_unix` → `atspi-common` → `zbus_xml 4.0.0` 间接锁定 `quick-xml 0.30.0`，触发属性查重二次复杂度（`RUSTSEC-2026-0194`）与命名空间声明无界分配（`RUSTSEC-2026-0195`）两项 DoS 通告。
- **影响评估与处理策略**：`zbus_xml` 仅用于 Linux 桌面端本地 AT-SPI 辅助功能的 D-Bus 自省 XML，不接触任何来自公网的不受信任 XML 输入；所有无头服务器与 OpenWrt 构建均不包含该依赖。已在 `deny.toml` 豁免，待后续随 `eframe` 大版本升级一并消解。

### `zbus 4.4.0`（RUSTSEC-2026-0724，仅 Linux `gui` 特性）

- **现象**：启用 `gui` 特性在 Linux 目标上构建时，`eframe 0.29.1` → `egui-winit 0.29.1` → `accesskit_winit 0.22.4` → `accesskit_unix 0.12.3` 及 `atspi-* 0.6.0` 间接锁定 `zbus 4.4.0`（版本约束 `^4.2` / `^4.4`）。受影响版本的 `zbus` 在收到含未知头字段（或未知标志位）的 D-Bus 消息时会停止读取连接，导致程序与总线断开；上游修复位于 `zbus 5.19.1+`，在 `eframe 0.29` 依赖树下无法直接升级。
- **影响评估与处理策略**：该漏洞的高危场景是运行在 **system bus** 上且以高权限提供公共接口的 D-Bus 常驻服务被本地其他用户 DoS；本项目仅在 Linux 桌面 GUI 模式下作为普通本地用户进程连接**个人会话总线（session bus）**用于 AT-SPI 无障碍辅助功能，并非系统总线服务，且所有无头服务器与 OpenWrt 构建（关闭 `gui` 特性）均不包含 `zbus`。已在 `deny.toml` 登记豁免，待后续随 `eframe` 大版本升级或评估关闭 `accesskit` 特性时一并移除。

### `libsqlite3-sys 0.30.1`（CVE-2026-119375 / RUSTSEC-2026-0459）

- **现象**：`sqlx-sqlite 0.8.6` 锁定 `libsqlite3-sys 0.30.1`（内置 SQLite `< 3.54.0`），打开页大小不匹配的本地数据库与恶意构造的同名 `-wal` 文件时可能泄露未初始化页缓存内存。
- **影响评估与处理策略**：攻击前提是进程打开攻击者提供的本地数据库文件及配套 `-wal` 文件；`sanctuary-core` 仅读写自有数据目录下的单个本地 SQLite 数据库，不加载外部上传的 SQLite 文件。已在 `deny.toml` 登记豁免，待上游 `sqlx` 发布升级至新版 `libsqlite3-sys` 后跟进升级。

### `chrono 0.4.46`（RUSTSEC-2026-0543，Unmaintained）

- **现象**：直接依赖 `chrono` 被 RustSec 标记为不再维护（unmaintained），上游推荐迁移至 `jiff` 或 `time`。
- **处理策略**：当前版本无已知安全漏洞且属于非破坏性维护通告；已在 `deny.toml` 豁免，并在后续 `1.x` 迭代中择机平滑迁移至 `jiff` 或 `time`（保持对外时间字符串与 SQLite 存储格式完全兼容）。

### `curve25519-dalek 4.1.3`（RUSTSEC-2026-0620，仅 `live` 特性）

- **现象**：启用 `live` 特性时，`webrtc 0.12.0` → `webrtc-dtls 0.11.0` → `x25519-dalek 2.0.1` 引入 `curve25519-dalek 4.1.3`，其 AVX-512 后端存在标量乘法算术缺陷。
- **影响评估与处理策略**：根据通告说明，在 `4.0.0–4.1.3` 中 AVX-512 后端仅在使用 **nightly** 编译器且处于 AVX-512 CPU 时才会启用，且 `x25519-dalek` 使用的 x-only 乘法明确不受该缺陷影响。本项目固定使用 `stable` 工具链（见 `rust-toolchain.toml`）且仅通过 `x25519-dalek` 间接调用，实际不受影响；已在 `deny.toml` 豁免，待 `webrtc` 升级后同步更新。

## 6. 自动化依赖治理与安全基线

- **策略配置（`deny.toml`）**：统一约束 RustSec 安全通告（`advisories`）、SPDX 许可证白名单（`licenses`）、禁用通配符与禁止进入活跃图的 crate（`bans`）以及仅允许 `crates.io` 来源（`sources`）。
- **持续安全审计（`.github/workflows/security.yml`）**：在依赖清单变更的 PR/Push 及每周一定时自动执行 `cargo-deny` 审计与 `rsa` 非活跃依赖守护检查。
- **分组依赖更新（`.github/dependabot.yml`）**：按周分组推送 `cargo` 的 minor/patch 更新、按月分组推送 `github-actions` 更新，并对强绑定或大版本破坏性依赖（`webrtc`、`eframe`/`egui`、`axum` 等）屏蔽自动跨主版本升级。
- **无头特性编译矩阵（`.github/workflows/ci.yml`）**：在 Linux CI 中强制校验 `--no-default-features` 及 `music`、`sync`、`live`、`live,music,sync` 组合编译，防止条件编译回归。
