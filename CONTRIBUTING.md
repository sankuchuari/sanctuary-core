# 贡献指南（Contributing）

感谢你关注并参与 **Sanctuary Core** 的开发！以下是本地开发、测试验证、分支协作规则与提交 PR 的标准流程。

## 1. 开发环境准备

- **Rust 工具链**：Rust `1.85+`（仓库已提供 `rust-toolchain.toml`，`rustup` 会自动匹配 `stable` 通道）。
- **Node.js**（可选）：用于校验 `.style` 样式包中的前端脚本语法（`node --check`）。
- **FFmpeg**（可选）：仅在本地调试 OBS 直播的 LL-HLS / WS-fMP4 封装或视频封面提取时需要。
- **Linux 桌面构建依赖**（仅 Linux 构建 GUI 时需要）：
  ```bash
  sudo apt-get install -y pkg-config libxcb-render0-dev libxcb-shape0-dev \
    libxcb-xfixes0-dev libxkbcommon-dev libssl-dev libgtk-3-dev libgl1-mesa-dev
  ```
- **OpenWrt / musl 交叉编译工具链**（可选，仅构建软路由静态包时需要）：`zig`、`cargo-zigbuild`、`upx`，详见 [packaging/README.md](./packaging/README.md)。

## 2. 构建与测试矩阵

提交 PR 前，请确保以下命令全部通过且无告警（与 `.github/workflows/ci.yml` 中的 `linux` / `macos` / `windows` / `openwrt-musl` 四路矩阵保持一致）：

```bash
# 1. 独立样式包 crate 快速校验（秒级反馈）
cargo test -p sanctuary-style

# 2. 全 Workspace 默认构建与测试
cargo check --workspace --all-targets
cargo test --workspace

# 3. 极简无界面核心（关闭可选 gui / music / sync 特性）编译与测试
cargo check --no-default-features --all-targets
cargo test --no-default-features

# 4. 严格 rustdoc 文档检查（零告警）
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --document-private-items

# 5. 若改动了样式包 JS，请检查前端语法
node --check styles/Material-Design-3.style/scripts/core.js

# 6. 如改动了安装包或打包脚本，可使用 cargo-make 验证构建
cargo make deploy
# 如改动了 OpenWrt / musl 软路由适配，可验证静态包构建：
# cargo make openwrt
```

## 3. 代码规范与目录约定

- **模块边界**：
  - `src/core/`：配置、跨平台运行路径映射、鉴权、日志、公共进程工具；
  - `src/storage/`：SQLite 数据库读写与迁移；
  - `src/net/`：限流防护与公网探测；
  - `src/media/`：OBS RTMP/SRT 推流接入、WebRTC/LL-HLS/HTTP-FLV 分发、音乐曲库（`feature = "music"`）与外链预览；
  - `src/sync/`：X / QQ 空间同步（`feature = "sync"`）；
  - `src/web/`：SSR 页面与 `.style` 样式包加载；
  - `src/app/`：原生 Material 3 桌面控制界面（`feature = "gui"`）、`-nogui` 命令行模式与安装向导；
  - `packaging/`：macOS、Windows、Linux 与 OpenWrt 打包脚本及系统服务配置。
- **提交信息格式**：遵循 Conventional Commits，例如：
  - `feat(live): ...`
  - `fix(web): ...`
  - `feat(openwrt): ...`
  - `test(live): ...`
  - `docs: ...`
- **敏感信息隔离**：切勿提交 `setting.json`、证书私钥、SQLite 数据库文件、个人媒体目录或运行日志。

## 4. 分支保护与 PR 协作流程

为保障仓库稳定协作，仓库已启用分支/标签规则集与代码所有者审核机制（配置见 `.github/CODEOWNERS` 与 `.github/scripts/setup-repo-rules.sh`）：

1. **从 `main` 拉取特性分支**：`main` 分支禁止直接删除与强制推送，请基于最新 `main` 创建 `feat/...`、`fix/...` 或 `docs/...` 分支后发起 Pull Request。
2. **CI 门禁与分支同步**：PR 合并前必须通过 `linux`、`macos`、`windows`、`openwrt-musl` 四路 CI 检查，并保持分支与 `main` 最新提交同步。
3. **代码评审与 CODEOWNERS**：
   - 合并前至少需要 **1 个 Approve**，且所有 Review 讨论均需标记为 Resolved；
   - PR 推送新提交后旧的 Approve 会自动失效，需重新确认；
   - 涉及 `.github/`、`Cargo.toml` / `Cargo.lock` / `Makefile.toml`、`packaging/`、`src/core/`、`src/storage/`、`src/net/`、`src/main.rs`、`src/lib.rs` 等核心路径的改动需经过对应 Code Owner 审核。
4. **分支自动清理与标签保护**：PR 合并后会自动删除源分支；已发布的 `v*` 版本标签受保护，禁止删除或覆盖。版本号变更请遵循 [docs/VERSIONING.md](./docs/VERSIONING.md)，近期与大版本演进规划详见 [docs/ROADMAP.md](./docs/ROADMAP.md)。

## 5. 依赖与补丁修改

- 如 PR 涉及 `Cargo.toml` 依赖升级或 `patches/webrtc-ice` 修改，请先阅读 [docs/DEPENDENCIES.md](./docs/DEPENDENCIES.md) 并在 PR 描述中说明兼容性验证结果。
- 新增依赖请优先选择纯 Rust 实现，避免引入会破坏 `musl` 静态交叉编译或显著增大二进制体积的 C/C++ 原生依赖。

- **样式组件包（`.style`）开发**：开发或修改主题包前，请参考 [docs/THEME_CONTRACT.md](./docs/THEME_CONTRACT.md) 中的目录约定、CSS 变量表与稳定 DOM 契约。

## 6. 安全问题反馈与联系维护者

- **安全漏洞私密反馈**：如发现鉴权绕过、SSRF、路径穿越、凭据泄露等安全隐患，请**勿**在公开 Issue 中披露利用细节，请先查阅 [SECURITY.md](./SECURITY.md)，通过 GitHub Security Advisory 或直接发送邮件至 **[Sankuawa@proton.me](mailto:Sankuawa@proton.me)** 联系维护者处理。
- **协作与维护联系**：大型功能设计讨论、长期协作者申请或维护相关事宜，欢迎在 GitHub Issue / Discussion 中发起，或发送邮件至 **[Sankuawa@proton.me](mailto:Sankuawa@proton.me)**。
