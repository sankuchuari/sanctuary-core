# Sanctuary Core

[English](./README.en.md) | **简体中文**

**Sanctuary Core** 是一个使用 Rust 编写的高性能个人站点与实时内容服务端，集成了原生桌面控制界面（GUI）与无头服务端模式（`--nogui`）。它开箱即用，支持博客与个人空间展示、可迁移的 `.style` 网页样式组件包、OBS 低延迟直播推流（RTMP / SRT）与多协议播放、音乐媒体服务、实时日志落盘以及可选的 HTTPS/TLS 加密访问。

---

## 核心特性

- **双模式运行**：默认启动原生桌面应用（日志监控、可视化配置编辑、主题色调与日夜切换、实时落盘日志与反馈入口）；同时支持 `--nogui` 无头模式，适合部署在 Linux / Windows 服务器。
- **模块化 Rust 架构**：代码按功能域清晰划分为 `core`、`storage`、`net`、`media`、`sync`、`web`、`app` 七大模块，附带规范化 rustdoc 文档注释。
- **可迁移 `.style` 网页样式组件包**：前端样式、脚本与网页背景图统一封装为独立的 `.style` 目录包（内置 `Material-Design-3.style`），支持自由替换静态背景图、关闭或叠加 Canvas 动效，方便二次开发与主题分享。
- **内置 OBS 直播推流与低延迟播放**：原生实现 RTMP 1.0（TCP `1935`）与 SRT v5（UDP `9000`）推流接入，零重编码封装分发至 WebRTC (WHEP)、LL-HLS、WS-fMP4 与 HTTP-FLV。
- **双栈网络与安全防护**：原生支持 IPv4 / IPv6 双栈监听、可选 `rustls` HTTPS/TLS、内置频率限流与 DDoS 防护、自动公网连通性探测。
- **零侵入式敏感数据隔离**：完善 `.gitignore` 规则，默认忽略 `setting.json`、证书私钥、SQLite 数据库、运行日志与个人内容目录，Fork 后可安全开发。

---

## 文档导航

| 文档 | 中文版 | English |
| :--- | :--- | :--- |
| **使用说明与操作逻辑**（GUI / 无头模式、配置项、目录结构、日志与 HTTPS） | [docs/zh/usage.md](./docs/zh/usage.md) | [docs/en/usage.md](./docs/en/usage.md) |
| **OBS 直播推流与播放配置**（RTMP / SRT 接入、OBS 推荐参数、排障） | [docs/zh/obs-streaming.md](./docs/zh/obs-streaming.md) | [docs/en/obs-streaming.md](./docs/en/obs-streaming.md) |
| **`.style` 样式组件包编写规范**（`Material-Design-3.style` 结构、背景图与动效叠加） | [docs/zh/style-pack.md](./docs/zh/style-pack.md) | [docs/en/style-pack.md](./docs/en/style-pack.md) |
| **依赖版本锁定、补丁与 Cargo Features 说明** | [docs/DEPENDENCIES.md](./docs/DEPENDENCIES.md) | [docs/DEPENDENCIES.md](./docs/DEPENDENCIES.md) |
| **贡献指南与版本变更记录** | [CONTRIBUTING.md](./CONTRIBUTING.md) / [CHANGELOG.md](./CHANGELOG.md) | [CONTRIBUTING.md](./CONTRIBUTING.md) / [CHANGELOG.md](./CHANGELOG.md) |

---

## 快速开始

### 环境要求

- **Rust 工具链**：1.85+（项目采用 Rust Edition 2024，仓库已内置 `rust-toolchain.toml`，推荐使用 `rustup` 安装）
- **FFmpeg**（可选，仅在使用 OBS 直播的 LL-HLS / WS-fMP4 封装时需要，确保 `ffmpeg` 在系统 `PATH` 中）

### 安全默认项与最小配置样例

生产或公网部署前，请复制仓库根目录的最小安全配置模板 [`setting.json.example`](./setting.json.example) 为 `setting.json`，并**务必替换**其中的占位密钥：

```bash
cp setting.json.example setting.json
```

> **安全必改项**：
> - `owner_secret`：博主鉴权主密钥，请务必替换为 32 位以上高熵随机字符串，切勿在公网环境使用默认值。
> - `live_stream_key`：OBS RTMP/SRT 独立推流密钥；若留空则回退复用 `owner_secret`，强烈建议单独设置高熵随机密钥以便随时轮换。
> - `setting.json`、TLS 私钥（`*.pem` / `*.key`）、SQLite 数据库与 `log/` 均已加入 `.gitignore`，请勿提交到版本库。

### 编译与运行

```bash
# 1. 进入项目目录
cd sanctuary-core

# 2. 启动原生桌面 GUI + 后台服务（默认监听 0.0.0.0:30087）
cargo run

# 3. 仅运行无头服务端（适合服务器部署）
cargo run -- --nogui

# 4. 精简核心编译（关闭 music 与外部 sync 模块，仅保留博客与直播核心）
cargo build --release --no-default-features
```

首次启动时，若未提前准备 `setting.json`，程序会在运行目录自动生成默认配置文件、SQLite 数据库以及 `log/YYYY-MM-DD-HH-MM-SS.log` 运行日志文件。

### Cargo Features 可选模块

| Feature | 默认启用 | 说明 |
| :--- | :---: | :--- |
| `music` | 是 | 本地音乐库扫描、播放列表与 `.ncm` 音频解密支持（引入 `ncmdump`） |
| `sync` | 是 | 外部动态自动同步（X / QQ 空间后台轮询与全局重扫接口） |
| `--no-default-features` | — | 仅编译核心博客、直播推流/分发与管理后台，缩小编译体积与攻击面 |

详细依赖锁定策略与本地 `patches/webrtc-ice` 补丁说明请参阅 [docs/DEPENDENCIES.md](./docs/DEPENDENCIES.md)。

### macOS 桌面应用打包

仓库已配置 `cargo-bundle` 元数据，可直接打包为带图标与正确 Dock 名称的 `Sanctuary Core.app`：

```bash
cargo install cargo-bundle
cargo bundle --release
# 生成路径：target/release/bundle/osx/Sanctuary Core.app
```

---

## 项目结构

```text
sanctuary-core/
├── Cargo.toml                  # 依赖与 cargo-bundle 打包配置
├── build.rs                    # 编译期构建脚本（macOS Info.plist 嵌入）
├── assets/                     # 应用字体与系统图标资源
├── styles/                     # 网页样式组件包目录（.style 规范）
│   └── Material-Design-3.style/
│       ├── manifest.json       # 组件包清单、背景图与动效开关
│       ├── backgrounds/        # 静态网页背景图摆放目录
│       ├── styles/             # CSS 样式模块
│       └── scripts/            # 前端交互与动效脚本
├── src/
│   ├── main.rs                 # 程序入口（GUI / --nogui 路由与工作目录初始化）
│   ├── lib.rs                  # 库入口、HTTP 路由注册与模块重导出
│   ├── core/                   # 核心基础设施（配置、鉴权、日志、协议）
│   ├── storage/                # 数据持久化（SQLite 主库与内容索引库）
│   ├── net/                    # 网络层（DDoS 防护与公网连通性探测）
│   ├── media/                  # 媒体服务（OBS RTMP/SRT 推流、直播分发、音乐、链接预览）
│   ├── sync/                   # 外部动态同步（X / QQ 空间）
│   ├── web/                    # Web 渲染层（HTML 壳层、压缩、.style 组件包加载器）
│   └── app/                    # 原生桌面控制界面（egui / eframe）
├── docs/
│   ├── zh/                     # 中文详细文档
│   └── en/                     # English documentation
└── tests/                      # 集成测试
```

---

## 问题反馈

如遇到崩溃或功能异常，可在桌面端 **关于 → 提交反馈** 中直接打开日志目录并跳转至 [GitHub Issues](https://github.com/sankuchuari/sanctuary-core/issues/new)，提交时请附带 `log/` 目录下最近的 `.log` 文件以便定位问题。
