# Sanctuary Core 版本号变更规则（Versioning Policy）

本项目采用三段式版本号 `MAJOR.MINOR.PATCH`（如 `1.1.0`），结合自托管长期运行与跨平台分发的实际需求，明确以下核心原则：

- **大版本号（`MAJOR`）**：对应重大更新与正式里程碑发布。
- **小版本号（`MINOR`）**：仅做稳定期演进更新，不做大增量，严格向后兼容。
- **修订号（`PATCH`）**：仅做紧急缺陷与安全修复，保持最小变更面。

## 1. 版本段定义与变更边界

| 版本段 | 格式示例 | 定位 | 允许包含的变更 | 禁止包含的变更 | 兼容性要求 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **大版本号 (`MAJOR`)** | `1.0.0` → `2.0.0` | 重大更新与里程碑发布 | 大型新功能模块、核心架构重塑、新插件体系或协议升级、破坏性变更 | 未经预发布验证的实验性半成品 | 允许破坏性变更，须附迁移说明或自动迁移逻辑 |
| **小版本号 (`MINOR`)** | `1.0.0` → `1.1.0` | 稳定期更新（不做大增量） | 稳定性与安全加固、性能优化、内部模块化整理、向后兼容的小幅接口与体验打磨、依赖维护 | 全新大型业务子系统、破坏性配置/数据库改动、大幅交互重构 | **严格向后兼容**同大版本的配置、SQLite 数据库、公开 API 与 `.style` 样式包 |
| **修订号 (`PATCH`)** | `1.1.0` → `1.1.1` | 紧急修复 / 热补丁 | Bug 修复、安全漏洞补丁、回归修复、打包/安装脚本纠错 | 任何新功能、新配置项、非必要重构 | **完全向后兼容**，支持原位无痛覆盖升级 |

## 2. 各版本段判定细则

### 2.1 大版本号（`MAJOR`）

当变更满足以下任一条件时，应归入下一个大版本规划并提升 `MAJOR`（同时将 `MINOR` 与 `PATCH` 归零）：

1. 引入全新大型业务模块或显著扩展产品核心能力边界的重大增量；
2. 核心架构、存储模型、通信协议或插件/主题运行时契约发生重大演进或破坏性变更；
3. `setting.json`、`zone_setting.toml`、SQLite 表结构或公开 HTTP/WebSocket API 发生不兼容变更；
4. 发布前需完成预发布候选（`-rc.N`）验证、全平台安装包回归与正式 GitHub Release。

### 2.2 小版本号（`MINOR`）

小版本仅服务于当前大版本的稳定期维护与渐进式打磨，严格控制增量范围：

- **稳定性与可靠性加固**：进程/资源回收、并发边界、网络断连恢复、异常兜底与回归测试补充；
- **安全与依赖治理**：安全策略加固、依赖版本维护、补丁更新、CI 矩阵与跨平台构建完善；
- **轻量化优化与解耦**：性能调优、日志与错误提示改善、向后兼容的内部 Crate/Feature 拆分或标准接口适配；
- **增量红线**：需要引入全新大型业务流程、显著扩张核心依赖或改变用户既有使用方式的功能，一律进入下一个大版本规划。

### 2.3 修订号（`PATCH`）

- 仅修复已发布版本中的明确故障、安全漏洞或特定平台的安装/运行错误；
- 改动范围保持最小化，不夹带重构与新配置项。

## 3. 预发布与产物验证标记

- **预发布版本号**：大版本或高风险改动在定版前可使用 `X.Y.Z-alpha.N`、`X.Y.Z-beta.N`、`X.Y.Z-rc.N`（如 `2.0.0-rc.1`）；正式发布时移除后缀并打上受保护的 `vX.Y.Z` Git Tag。
- **GitHub Release 安装包验证标记**：
  - `[RE]`：已在对应真实操作系统与架构上完成安装与运行验证的产物；
  - `[PRE]`：通过交叉编译生成、暂未在真实目标环境完成验证的产物。

## 4. 版本号同步清单

每次变更版本号时，需同步更新仓库内所有 Crate 与跨平台打包清单，保持版本号完全一致：

- **Workspace Crates**：
  - `Cargo.toml`（含 `[package.metadata.bundle]`）
  - `crates/sanctuary-style/Cargo.toml`
  - `crates/sanctuary-live/Cargo.toml`
  - `Cargo.lock`
- **Windows**：
  - `packaging/windows/sanctuary-installer/Cargo.toml`
  - `packaging/windows/sanctuary-installer/build.rs`（`X.Y.Z.0`）
  - `packaging/windows/build-windows.ps1`
- **macOS**：
  - `packaging/macos/plugin/Info.plist`
  - `packaging/macos/plugin/SanctuaryInstallCheckPlugin.m`
- **Linux**：
  - `packaging/linux/arch/PKGBUILD`
  - `packaging/linux/rpm/sanctuary-core.spec`
- **变更记录**：
  - `CHANGELOG.md`（补充 `## [X.Y.Z] - YYYY-MM-DD` 章节）
