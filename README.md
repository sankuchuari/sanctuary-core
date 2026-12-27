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
  <a href="#运行环境与兼容性">运行环境与兼容性</a> ·
  <a href="#文档导航">文档导航</a> ·
  <a href="#快速开始">快速开始</a> ·
  <a href="#项目结构">项目结构</a> ·
  <a href="#star-history">Star History</a>
</p>

</div>

**Sanctuary Core** 是一个使用 Rust（`axum` + `tokio` + `sqlx`）编写的高性能个人站点与实时内容服务端，集成了原生桌面控制界面（GUI）、交互式纯命令行控制模式（`-nogui` / `--nogui`，无图形环境自动进入）与独立后台守护进程（`--daemon`），并原生支持中英文自动识别与设置内实时切换。它开箱即用，支持博客与个人空间展示、可迁移的 `.style` 网页样式组件包、OBS 低延迟直播推流（RTMP / SRT）与多协议播放、音乐媒体服务、实时日志落盘以及可选的 HTTPS/TLS 加密访问。

## 核心特性

<table>
  <tr>
    <td width="50%" valign="top">
      <h3>🖥️ GUI 与 Daemon/CLI 分离双模式（中英双语）</h3>
      默认启动原生桌面应用（日志监控、可视化配置编辑、中英文实时切换、主题色调与日夜切换）；支持 <code>-nogui</code> / <code>--nogui</code> 或无图形环境自动进入纯命令行控制面板，与后台 <code>--daemon</code> 进程分离，终端内可直接输出 QQ 空间扫码黑白块二维码并将原始 PNG 保存至 <code>/temp</code>。
    </td>
    <td width="50%" valign="top">
      <h3>📡 OBS 直播推流与低延迟播放</h3>
      原生实现 RTMP 1.0（TCP <code>1935</code>）与 SRT v5（UDP <code>9000</code>）双栈推流接入，零重编码封装分发至 WebRTC (WHEP)、LL-HLS、WS-fMP4 与 HTTP-FLV。
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>🎨 可迁移 <code>.style</code> 样式组件包</h3>
      前端样式、脚本与网页背景图统一封装为独立的 <code>.style</code> 目录包（内置 <code>Material-Design-3.style</code> 与 <code>Theme-Cola.style</code>），全页提供 <code>data-sc-route</code> / <code>data-sc-layout</code> 语义布局契约、静态校验与最小脚手架。
    </td>
    <td width="50%" valign="top">
      <h3>🧱 模块化 Rust 架构与在线热备</h3>
      工作区拆分为 <code>sanctuary-core</code>、<code>sanctuary-live</code> 与 <code>sanctuary-style</code>，核心按七大业务域模块化组织，支持 Cargo Features 按需裁剪与 SQLite <code>VACUUM INTO</code> 在线热备份（API / <code>--backup-db</code> / 定时快照）。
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

## 运行环境与兼容性

### 已实机验证环境

| 操作系统与版本 | 运行环境 | CPU 架构 | 已验证内容 |
| :--- | :--- | :--- | :--- |
| **macOS 26.7.3** (`Build 25G342`, `Darwin 25.6.0`) | 原生桌面环境（GUI / `-nogui` CLI / `--daemon`） | `arm64`（Apple Silicon） | 全量构建与单测、`.pkg` 安装包、OpenWrt `musl` 交叉编译宿主 |
| **Windows 11 Pro 25H2** (`10.0.26200.8037`) | 原生桌面环境（MSVC，GUI / `-nogui` CLI / `--daemon`） | `x86_64`（AMD64） | 全量构建、`.exe` 安装程序（GUI 与 `-nogui`）、常驻博客服务运行 |
| **Arch Linux** (`rolling`, `Linux 6.6.87.2-microsoft-standard-WSL2`, `glibc 2.44`) | WSL2 + WSLg（`gnome-shell` 图形环境 + 无头 `-nogui` CLI / `--daemon`） | `x86_64` | 全量构建、GUI 与无头模式运行、`PKGBUILD` / `.pkg.tar.zst` 打包 |

### 暂未实机验证的系统、环境与架构

以下平台暂未完成实机运行验证（部分已支持交叉编译出包），欢迎社区测试并通过 [GitHub Issues](https://github.com/sankuchuari/sanctuary-core/issues) 反馈：

| 类别 | 暂未验证的系统 / 环境 | 暂未验证的架构 | 当前状态说明 |
| :--- | :--- | :--- | :--- |
| **OpenWrt / 软路由（musl）** | OpenWrt 实机路由器（`procd` + UCI） | `x86_64`、`aarch64`、`armv7`、`riscv64` | `x86_64` / `aarch64` 已通过 `cargo-zigbuild` + UPX LZMA 实测出 `.ipk` / `.tar.gz` 静态包，待实机运行验证；`armv7` / `riscv64` 尚未实测构建与运行 |
| **macOS** | 旧版 macOS（14 / 15 等） | `x86_64`（Intel Mac） | 暂未实机验证 |
| **Windows** | Windows 10、Windows Server | `aarch64`（Windows on ARM） | 暂未实机验证 |
| **Linux 物理机与主流发行版** | 物理机原生 Wayland（GNOME / KDE Plasma / Hyprland / Sway）、纯 X11、无桌面云服务器（systemd）；Debian / Ubuntu（`.deb`）、Fedora / RHEL / openSUSE（`.rpm`）、Alpine Linux（`musl`） | `aarch64`（树莓派 / ARM 服务器等）、`armv7`、`riscv64` | 已提供 `.deb` / `.rpm` 打包脚本与无头模式，待对应实机验证 |
| **其他类 Unix 系统** | FreeBSD / OpenBSD / NetBSD | 全部架构 | 暂未适配与验证 |

## 文档导航

| 文档 | 中文版 | English |
| :--- | :---: | :---: |
| **使用说明与操作逻辑**（GUI / 无头模式、配置项、目录结构、日志与 HTTPS） | [docs/zh/usage.md](./docs/zh/usage.md) | [docs/en/usage.md](./docs/en/usage.md) |
| **OBS 直播推流与播放配置**（RTMP / SRT 接入、OBS 推荐参数、排障） | [docs/zh/obs-streaming.md](./docs/zh/obs-streaming.md) | [docs/en/obs-streaming.md](./docs/en/obs-streaming.md) |
| **`.style` 样式组件包编写规范**（`Material-Design-3.style` 结构、背景图与动效叠加） | [docs/zh/style-pack.md](./docs/zh/style-pack.md) | [docs/en/style-pack.md](./docs/en/style-pack.md) |
| **跨平台安装包构建与卸载指南**（`cargo make deploy`、macOS / Windows / Linux） | [packaging/README.md](./packaging/README.md) | [packaging/README.md](./packaging/README.md) |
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

# 3. 纯命令行控制模式（自动连接或拉起独立后台 --daemon；无图形环境时无需参数自动进入）
cargo run -- -nogui

# 4. 直接以独立后台守护进程模式运行（适合 systemd / 容器部署）
cargo run -- --daemon

# 5. 精简核心编译（关闭 music 与外部 sync 模块，仅保留博客与直播核心）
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

### 跨平台安装包构建（`cargo make deploy`）

仓库根目录已配置 [`Makefile.toml`](./Makefile.toml)，可自动识别当前操作系统、架构与 Linux 发行版并构建对应安装包（macOS `.pkg`、Windows `.exe` 安装程序、Arch `.pkg.tar.zst`、Debian `.deb`、RPM `.rpm`）：

```bash
cargo install cargo-make
cargo make deploy
# 产物输出至 dist/<platform>/ 目录；详细参数与定向子任务见 packaging/README.md
```

## 项目结构

```text
sanctuary-core/
├── Cargo.toml                  # 依赖与项目元数据配置
├── Makefile.toml               # cargo-make 跨平台一键打包脚本映射
├── build.rs                    # 编译期构建脚本（macOS Info.plist / 图标嵌入）
├── assets/                     # 应用字体与系统图标资源（.icns / .ico）
├── crates/                     # 独立 Workspace 子包
│   ├── sanctuary-live/         # 低延迟直播核心引擎（WebRTC WHEP / RTMP / SRT / FLV / LL-HLS）
│   └── sanctuary-style/        # .style 主题包加载、安全校验、脚手架与压缩器
├── packaging/                  # macOS / Windows / Linux 跨平台安装包与卸载脚本
├── styles/                     # 网页样式组件包目录（.style 规范）
│   └── Material-Design-3.style/
│       ├── manifest.json       # 组件包清单、背景图与动效开关
│       ├── backgrounds/        # 静态网页背景图摆放目录
│       ├── styles/             # CSS 样式模块
│       └── scripts/            # 前端交互与动效脚本
├── src/
│   ├── main.rs                 # 程序入口（GUI / -nogui CLI / --daemon / --backup-db 等）
│   ├── lib.rs                  # 库入口、HTTP 路由注册、优雅停机与模块重导出
│   ├── core/                   # 核心基础设施（配置、多语言、路径、鉴权、日志、协议）
│   ├── storage/                # 数据持久化（SQLite 主库、内容索引库与 VACUUM INTO 在线热备）
│   ├── net/                    # 网络层（DDoS 防护与公网连通性探测）
│   ├── media/                  # 媒体服务（直播适配、音乐、链接预览）
│   ├── sync/                   # 外部动态同步（SyncProvider 插件注册、X / QQ 空间采集）
│   ├── web/                    # Web 渲染层（语义路由壳层、Markdown 渲染、卡片组件）
│   └── app/                    # 原生桌面 GUI（gui/）、CLI 控制台（cli.rs）与 8 步向导（setup_wizard/）
├── docs/
│   ├── assets/                 # README 图标等文档静态资源
│   ├── zh/                     # 中文详细文档
│   └── en/                     # English documentation
└── tests/                      # 路由端到端、DOM 契约与直播链路集成测试
```

## Star History

<a name="star-history"></a>

<!-- star-history:start -->
<div align="center">
  <img src="./docs/assets/star-history-light.svg?v=93f95437" alt="Star History Chart" width="90%" />
</div>
<!-- star-history:end -->

## 问题反馈与开源协议

如遇到崩溃或功能异常，可在桌面端 **关于 → 提交反馈** 中直接打开日志目录并跳转至 [GitHub Issues](https://github.com/sankuchuari/sanctuary-core/issues/new)，提交时请附带 `log/` 目录下最近的 `.log` 文件以便定位问题。

本项目基于 [BSD-3-Clause](./LICENSE) 协议开源。

<div align="center">
  <sub>如果 Sanctuary Core 对你有帮助，欢迎点一个 ⭐ Star！ · <a href="#readme-top">返回顶部 ↑</a></sub>
</div>
