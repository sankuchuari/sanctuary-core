# 贡献指南（Contributing）

感谢你关注并参与 **Sanctuary Core** 的开发！以下是本地开发、测试验证与提交 PR 的标准流程。

## 1. 开发环境准备

- **Rust 工具链**：Rust `1.85+`（仓库已提供 `rust-toolchain.toml`，`rustup` 会自动匹配 `stable` 通道）。
- **Node.js**（可选）：用于校验 `.style` 样式包中的前端脚本语法（`node --check`）。
- **FFmpeg**（可选）：仅在本地调试 OBS 直播的 LL-HLS / WS-fMP4 封装或视频封面提取时需要。
- **Linux 桌面构建依赖**（仅 Linux 构建 GUI 时需要）：
  ```bash
  sudo apt-get install -y pkg-config libxcb-render0-dev libxcb-shape0-dev \
    libxcb-xfixes0-dev libxkbcommon-dev libssl-dev libgtk-3-dev libgl1-mesa-dev
  ```

## 2. 构建与测试矩阵

提交 PR 前，请确保以下命令全部通过且无告警：

```bash
# 1. 默认全量构建与测试
cargo check --all-targets
cargo test

# 2. 极简核心（关闭可选 music / sync 特性）编译校验
cargo check --no-default-features

# 3. 严格 rustdoc 文档检查（零告警）
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --document-private-items

# 4. 若改动了样式包 JS，请检查前端语法
node --check styles/Material-Design-3.style/scripts/core.js

# 5. 如改动了安装包或打包脚本，可使用 cargo-make 验证当前平台构建
cargo make deploy
```

## 3. 代码规范与目录约定

- **模块边界**：
  - `src/core/`：配置、鉴权、日志、公共进程工具；
  - `src/storage/`：SQLite 数据库读写与迁移；
  - `src/net/`：限流防护与公网探测；
  - `src/media/`：OBS RTMP/SRT 推流接入、WebRTC/LL-HLS/HTTP-FLV 分发、音乐曲库（`feature = "music"`）与外链预览；
  - `src/sync/`：X / QQ 空间同步（`feature = "sync"`）；
  - `src/web/`：SSR 页面与 `.style` 样式包加载；
  - `src/app/`：原生 Material 3 桌面控制界面。
- **提交信息格式**：遵循 Conventional Commits，例如：
  - `feat(live): ...`
  - `fix(web): ...`
  - `test(live): ...`
  - `docs: ...`
- **敏感信息隔离**：切勿提交 `setting.json`、证书私钥、SQLite 数据库文件、个人媒体目录或运行日志。

## 4. 依赖与补丁修改

如 PR 涉及 `Cargo.toml` 依赖升级或 `patches/webrtc-ice` 修改，请先阅读 [docs/DEPENDENCIES.md](./docs/DEPENDENCIES.md) 并在 PR 描述中说明兼容性验证结果。

## 5. 安全问题反馈

如发现鉴权绕过、SSRF、路径穿越等安全隐患，请勿在公开 Issue 中直接披露利用细节，请通过仓库安全通道或私下联系维护者处理。
