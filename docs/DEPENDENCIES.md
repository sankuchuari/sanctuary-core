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

`sanctuary-core` 通过 Cargo features 将非核心扩展能力解耦，核心博客与 OBS 直播链路在所有组合下均保持可用：

| Feature 组合 | 命令示例 | 包含能力 |
| :--- | :--- | :--- |
| 默认全量（`music` + `sync`） | `cargo build --release` | 博客/相册/说说/留言板 + OBS RTMP/SRT 直播 + 音乐曲库（含 `.ncm`）+ X/QQ 空间同步 |
| 极简核心（仅博客 + 直播） | `cargo build --release --no-default-features` | 移除 `ncmdump` 依赖、音乐接口及外部社交同步逻辑 |
| 仅启用音乐库 | `cargo build --release --no-default-features --features music` | 核心 + 本地音乐曲库与 `.ncm` 解密 |
| 仅启用外部同步 | `cargo build --release --no-default-features --features sync` | 核心 + X / QQ 空间同步与全局补漏重扫 |

## 4. 工具链兼容性（Rust Edition 2024）

本项目采用 `edition = "2024"`，**最低支持 Rust 版本（MSRV）为 1.85.0**。根目录已提供 `rust-toolchain.toml`（默认跟踪 `stable` 通道并包含 `rustfmt` / `clippy`）。若在旧版 IDE 或 CI 中遇到语法解析报错，请先执行 `rustup update stable` 升级工具链。

## 5. 已知依赖扫描误报说明

### `rsa < 0.10.0`（CVE-2023-49092 / RUSTSEC-2023-0071）

- **现象**：GitHub Dependabot 对 `Cargo.lock` 中的 `rsa 0.9.10` 报告 Moderate 级时序侧信道告警（Marvin Attack），并提示无法自动升级至 `0.10.0`。
- **原因与影响评估**：`Cargo.lock` 中唯一引用 `rsa` 的包为 `sqlx-mysql`（作为 `sqlx 0.8` 的可选依赖被 Cargo 写入锁文件）。本项目仅启用了 `sqlx` 的 `runtime-tokio` 与 `sqlite` 特性，未启用 `mysql`，`rsa` 不会进入任何目标平台的实际编译产物与运行时。
- **验证方式**：执行 `cargo tree -i rsa --workspace --all-features`，输出应为空。
- **处理策略**：在 Dependabot 安全告警页可按 *Vulnerable code is not actually used* 忽略该条目，待上游 `sqlx` 大版本升级移除或切换 `rsa 0.9` 后自然消除。
