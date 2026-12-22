<div align="center">

<a name="readme-top"></a>

<img src="./docs/assets/logo.png" width="128" height="128" alt="Sanctuary Core Logo" />

# Sanctuary Core

**高性能自托管个人空间、博客与低延迟直播引擎（Rust）**

[English](./README.en.md) · **简体中文**

<p>
  <a href="./LICENSE"><strong>BSD-3-Clause</strong></a>
  · <code>Rust 1.85+</code>
  · <code>Edition 2024</code>
  · <code>IPv4 / IPv6</code>
</p>

<p>
  <a href="#核心特性">核心特性</a> ·
  <a href="#架构与直播链路">架构与直播链路</a> ·
  <a href="#文档导航">文档导航</a> ·
  <a href="#快速开始">快速开始</a> ·
  <a href="#项目结构">项目结构</a> ·
  <a href="#star-history">Star History</a>
</p>

</div>

**Sanctuary Core** 是一个使用 Rust（`axum` + `tokio` + `sqlx`）编写的高性能个人站点与实时内容服务端，集成了原生桌面控制界面（GUI）与无头服务端模式（`--nogui`）。它开箱即用，支持博客与个人空间展示、可迁移的 `.style` 网页样式组件包、OBS 低延迟直播推流（RTMP / SRT）与多协议播放、音乐媒体服务、实时日志落盘以及可选的 HTTPS/TLS 加密访问。

## 核心特性

<table>
  <tr>
    <td width="50%" valign="top">
      <h3>🖥️ 双模式运行</h3>
      默认启动原生桌面应用（日志监控、可视化配置编辑、主题色调与日夜切换、实时落盘日志与反馈入口）；同时支持 <code>--nogui</code> 无头模式，适合部署在 Linux / Windows 服务器。
    </td>
    <td width="50%" valign="top">
      <h3>📡 OBS 直播推流与低延迟播放</h3>
      原生实现 RTMP 1.0（TCP <code>1935</code>）与 SRT v5（UDP <code>9000</code>）双栈推流接入，零重编码封装分发至 WebRTC (WHEP)、LL-HLS、WS-fMP4 与 HTTP-FLV。
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>🎨 可迁移 <code>.style</code> 样式组件包</h3>
      前端样式、脚本与网页背景图统一封装为独立的 <code>.style</code> 目录包（内置 <code>Material-Design-3.style</code>），支持自由替换静态背景图、关闭或叠加 Canvas 动效。
    </td>
    <td width="50%" valign="top">
      <h3>🧱 模块化 Rust 架构</h3>
      代码按功能域清晰划分为 <code>core</code>、<code>storage</code>、<code>net</code>、<code>media</code>、<code>sync</code>、<code>web</code>、<code>app</code> 七大模块，支持通过 Cargo Features 按需裁剪可选依赖。
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>🌐 双栈网络与安全防护</h3>
      原生支持 IPv4 / IPv6 双栈监听、可选 <code>rustls</code> HTTPS/TLS、内置频率限流与 DDoS 防护，以及自动公网连通性探测。
    </td>
    <td width="50%" valign="top">
      <h3>🔒 零侵入式敏感数据隔离</h3>
      完善 <code>.gitignore</code> 规则，默认忽略 <code>setting.json</code>、证书私钥、SQLite 数据库、运行日志与个人内容目录，Fork 后可安全开发。
    </td>
  </tr>
</table>

## 架构与直播链路

```mermaid
flowchart LR
    subgraph Client["访问与推流端"]
        Browser["浏览器访客"]
        OBS["OBS Studio<br/>RTMP 1935 / SRT 9000"]
    end

    subgraph Core["Sanctuary Core (Rust / Tokio)"]
        Net["网络与安全层<br/>IPv4/IPv6 · rustls · DDoS 限流"]
        Web["Axum Web & SSR<br/>.style 主题组件包"]
        DB["双 SQLite 存储<br/>sanctuary.db / zone_content.db"]
        Ingest["原生直播接入<br/>RTMP 1.0 / SRT v5"]
        Hub["LiveHub<br/>GOP 缓存与零重编码分发"]
        Opt["可选 Features<br/>music (.ncm) · sync (X/QZone)"]
    end

    subgraph Play["低延迟播放输出"]
        WHEP["WebRTC (WHEP)"]
        LLHLS["LL-HLS"]
        WS["WS-fMP4 / HTTP-FLV"]
    end

    Browser --> Net --> Web
    Web --> DB
    Web -.-> Opt
    OBS --> Ingest --> Hub
    Hub --> WHEP
    Hub --> LLHLS
    Hub --> WS
```

## 文档导航

| 文档 | 中文版 | English |
| :--- | :---: | :---: |
| **使用说明与操作逻辑**（GUI / 无头模式、配置项、目录结构、日志与 HTTPS） | [docs/zh/usage.md](./docs/zh/usage.md) | [docs/en/usage.md](./docs/en/usage.md) |
| **OBS 直播推流与播放配置**（RTMP / SRT 接入、OBS 推荐参数、排障） | [docs/zh/obs-streaming.md](./docs/zh/obs-streaming.md) | [docs/en/obs-streaming.md](./docs/en/obs-streaming.md) |
| **`.style` 样式组件包编写规范**（`Material-Design-3.style` 结构、背景图与动效叠加） | [docs/zh/style-pack.md](./docs/zh/style-pack.md) | [docs/en/style-pack.md](./docs/en/style-pack.md) |
| **依赖版本锁定、补丁与 Cargo Features 说明** | [docs/DEPENDENCIES.md](./docs/DEPENDENCIES.md) | [docs/DEPENDENCIES.md](./docs/DEPENDENCIES.md) |
| **贡献指南与版本变更记录** | [CONTRIBUTING.md](./CONTRIBUTING.md) · [CHANGELOG.md](./CHANGELOG.md) | [CONTRIBUTING.md](./CONTRIBUTING.md) · [CHANGELOG.md](./CHANGELOG.md) |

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
| `music` | ✅ | 本地音乐库扫描、播放列表与 `.ncm` 音频解密支持（引入 `ncmdump`） |
| `sync` | ✅ | 外部动态自动同步（X / QQ 空间后台轮询与全局重扫接口） |
| `--no-default-features` | — | 仅编译核心博客、直播推流/分发与管理后台，缩小编译体积与攻击面 |

详细依赖锁定策略与本地 `patches/webrtc-ice` 补丁说明请参阅 [docs/DEPENDENCIES.md](./docs/DEPENDENCIES.md)。

### macOS 桌面应用打包

仓库已配置 `cargo-bundle` 元数据，可直接打包为带图标与正确 Dock 名称的 `Sanctuary Core.app`：

```bash
cargo install cargo-bundle
cargo bundle --release
# 生成路径：target/release/bundle/osx/Sanctuary Core.app
```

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
│   ├── assets/                 # README 图标等文档静态资源
│   ├── zh/                     # 中文详细文档
│   └── en/                     # English documentation
└── tests/                      # 单元与直播链路集成测试
```

## Star History

<a name="star-history"></a>

<!-- star-history:start -->
> 提示：由于 GitHub 自 2026 年 6 月 30 日起限制了第三方对 stargazers 时间线接口的匿名访问，可将仓库内自托管生成的 `docs/assets/star-history-light.svg` / `star-history-dark.svg` 或下方对话提供的 Star History 图表标签粘贴到此处。
<!-- star-history:end -->

## 问题反馈与开源协议

如遇到崩溃或功能异常，可在桌面端 **关于 → 提交反馈** 中直接打开日志目录并跳转至 [GitHub Issues](https://github.com/sankuchuari/sanctuary-core/issues/new)，提交时请附带 `log/` 目录下最近的 `.log` 文件以便定位问题。

本项目基于 [BSD-3-Clause](./LICENSE) 协议开源。

<div align="center">
  <sub>如果 Sanctuary Core 对你有帮助，欢迎点一个 ⭐ Star！ · <a href="#readme-top">返回顶部 ↑</a></sub>
</div>
