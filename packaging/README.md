# Sanctuary Core 跨平台安装包构建与卸载指南

本目录包含 **macOS**、**Windows**、**Linux（Arch `.pkg.tar.zst`、Debian/Ubuntu `.deb`、Fedora/RHEL `.rpm`）** 的全平台打包脚本与标准化卸载方案，全平台覆盖 **`x86_64`** 与 **`aarch64`** 双架构，支持**中英文自动检测与手动切换**、**`-nogui` 纯命令行安装模式（无图形环境自动进入）**、内置应用图标、已安装版本检测与失败自动回滚。

## 平台与架构覆盖矩阵

| 平台 | 安装包格式 | 架构覆盖 | 默认安装目录 | 配置 / 数据 / 日志 / 文档目录 |
| :--- | :--- | :--- | :--- | :--- |
| **macOS** | `.pkg`（单架构 / Universal） | `x86_64` + `aarch64`（`lipo` 通用二进制） | `/Applications/Sanctuary Core.app` | 配置 `~/Library/Preferences/Sanctuary/`；数据 `~/Library/Application Support/Sanctuary/`；日志 `~/Library/Logs/Sanctuary/`；文档 `~/Documents/Sanctuary/` |
| **Windows** | 独立图形安装器（`.exe`） | `x86_64-pc-windows-msvc` + `aarch64-pc-windows-msvc` | `C:\Program Files\Sanctuary`（可选） | 配置 `%APPDATA%\Sanctuary\`；数据 `%LOCALAPPDATA%\Sanctuary\Data\`；数据库 `...\Database\`；日志 `...\Logs\`；文档 `<安装目录>\doc\` |
| **Linux (Arch)** | `.pkg.tar.zst` | `x86_64` + `aarch64` | `/opt/Sanctuary` | 配置 `~/.config/Sanctuary/`；数据 `~/.local/share/Sanctuary/`；日志 `~/.local/state/Sanctuary/`；文档 `/opt/Sanctuary/doc/` |
| **Linux (Deb)** | `.deb` | `amd64` (`x86_64`) + `arm64` (`aarch64`) | `/opt/Sanctuary`（可自定义 `--prefix`） | 同上（遵循 XDG 标准目录） |
| **Linux (RPM)** | `.rpm` | `x86_64` + `aarch64` | `/opt/Sanctuary` | 同上（遵循 XDG 标准目录） |
| **OpenWrt (musl)** | `.ipk` + `.tar.gz` | `x86_64` / `aarch64` / `armv7` / `riscv64`（纯静态 musl） | `/usr/bin/sanctuary-core` | 配置 `/etc/sanctuary-core/`（UCI `/etc/config/sanctuary-core`）；数据 `/opt/sanctuary-core/data/`；数据库 `/opt/sanctuary-core/database/`；日志 `/tmp/sanctuary-core/log/`（内存盘防 Flash 损耗） |

## 0. 一键跨平台构建（`cargo make deploy`）

仓库根目录已提供 [`Makefile.toml`](../Makefile.toml)，自动识别当前操作系统、主机架构与 Linux 发行版打包工具：

```bash
# 首次使用安装 cargo-make
cargo install cargo-make

# 自动识别当前系统与架构并构建对应安装包
cargo make deploy
```

可通过环境变量或定向子任务覆盖默认行为：

```bash
# macOS 构建 Universal 通用包
DEPLOY_ARCH=universal cargo make deploy

# Windows (PowerShell) 同时构建 x86_64 与 aarch64
$env:DEPLOY_ARCH="all"; cargo make deploy

# Linux 显式指定发行版格式（默认自动识别 makepkg / dpkg-deb / rpmbuild）
cargo make deploy-linux-arch
cargo make deploy-linux-deb
cargo make deploy-linux-rpm
```

## 1. macOS（`.pkg`）

先确保安装所需 Rust 目标：

```bash
rustup target add x86_64-apple-darwin aarch64-apple-darwin
```

构建安装包（支持 `universal`、`aarch64`、`x86_64`）：

```bash
./packaging/macos/build-pkg.sh --arch universal
# 也可单独构建单架构：
# ./packaging/macos/build-pkg.sh --arch aarch64
# ./packaging/macos/build-pkg.sh --arch x86_64
```

- 产物输出至 `dist/macos/Sanctuary-Core-<version>-macos-<arch>.pkg`。
- **原生安装器体验**：
  - 内置 `SanctuaryInstallCheckPlugin`：启动时自动检测已安装版本（相同版本提示「覆盖安装 / 卸载」，旧版本提示「更新 / 卸载」），并根据 macOS 系统语言自动选择中文/英文，窗口右上角提供实时语言切换按钮。
  - 内置 `SanctuaryLicensePlugin`：将《基础协议》渲染为富文本 HTML，未滑动至底部前保持「继续」按钮不可点击，同样支持中英文实时切换。
  - `.pkg` 文件自动写入 `assets/icon.icns` 自定义 Finder 图标（已移除安装器窗口背景插图，保持简洁界面）。
  - 默认执行 Ad-hoc 签名并刷新 LaunchServices，确保安装后可在聚焦搜索（Spotlight）与启动台中检索到 `Sanctuary Core`。
  - 无图形环境或命令行安装时可使用 `sudo installer -pkg Sanctuary-Core-<version>-macos-<arch>.pkg -target /`，安装后运行 `sanctuary-core --setup-wizard -nogui` 完成纯命令行初始化。
- `preinstall` 会备份旧版 `.app`，`postinstall` 若发生异常会自动恢复旧版。
- 标准化卸载：在安装器检测到已安装版本时直接点击「卸载」，或运行 `~/Documents/Sanctuary/卸载 Sanctuary Core.command` / `./packaging/macos/uninstall.command`（彻底移除 `/Applications/Sanctuary Core.app` 并执行 `pkgutil --forget org.sanctuary.core`，支持隔离区失败回滚）。

## 2. Windows（独立图形安装器 `.exe`）

在 Windows 主机上添加目标架构并运行 PowerShell 构建脚本（或直接执行 `cargo make deploy`）：

```powershell
rustup target add x86_64-pc-windows-msvc aarch64-pc-windows-msvc
.\packaging\windows\build-windows.ps1 -Arch all
# 单架构构建：
# .\packaging\windows\build-windows.ps1 -Arch x86_64
```

- 产物输出至：
  - `dist\windows\Sanctuary-Core-<version>-windows-x86_64-setup.exe`
  - `dist\windows\Sanctuary-Core-<version>-windows-aarch64-setup.exe`
- **安装器特性**：
  - 内嵌 `requireAdministrator` 应用清单，双击运行前即由系统弹出 UAC 提权确认；同时嵌入 `assets/icon.ico` 文件图标与 `docs/assets/logo.png` 窗口图标。
  - **中英文双语 & `-nogui` 纯命令行安装**：根据 Windows 系统语言自动切换中文/英文，GUI 右上角提供实时切换按钮；在终端中传入 `-nogui`（如 `.\Sanctuary-Core-1.0.0-windows-x86_64-setup.exe -nogui`）或在无桌面会话（SSH / 服务会话）中运行时，自动进入交互式命令行安装/卸载向导。
  - 启动时检测已安装版本（同版本提示「覆盖安装 / 卸载」，旧版本提示「更新 / 卸载」）；协议页与使用说明页支持完整 Markdown 渲染（标题、粗体、行内代码、代码块、引用与定宽对齐表格）。
  - 安装时自动在 Windows 启动目录（`%APPDATA%\Microsoft\Windows\Start Menu\Programs\Startup\Sanctuary Core.lnk`）与开始菜单程序目录创建带图标的快捷入口，并支持可选桌面快捷方式。
  - 安装过程记录 `install_journal.json` 并备份覆盖文件，任一步失败自动回滚。
- 标准化卸载：通过 Windows「设置 → 应用 → 卸载」或运行 `<安装目录>\uninstaller.exe --uninstall`，自动清理程序目录、注册表项与桌面/开始菜单/启动目录快捷方式（可选同时清除用户配置与数据）。

## 3. Linux（`.pkg.tar.zst` / `.deb` / `.rpm`）

全系 Linux 安装包均会将应用图标安装至 `/usr/share/icons/hicolor/256x256/apps/sanctuary-core.png` 与 `/usr/share/pixmaps/sanctuary-core.png`，并在桌面入口中绑定 `Icon=sanctuary-core`。

### Arch Linux (`.pkg.tar.zst`)

推荐使用独立临时 `BUILDDIR` 避免 `pkg/` 权限影响仓库目录（`cargo make deploy` 已默认如此配置）：

```bash
mkdir -p dist/linux/arch
cd packaging/linux/arch
BUILDDIR=/tmp/sanctuary-arch-makepkg \
PKGDEST="$(cd ../../.. && pwd)/dist/linux/arch" \
makepkg -df --noconfirm
```

- `PKGBUILD` 已声明 `arch=('x86_64' 'aarch64')`，产物输出至 `dist/linux/arch/`。
- **卸载清理**：执行 `sudo pacman -R sanctuary-core` 时，`post_remove` 钩子会自动清理用户的 `~/.config/Sanctuary`、`~/.local/share/Sanctuary`、`~/.local/state/Sanctuary`、桌面快捷方式及残留 `/opt/Sanctuary`。如需保留用户数据与配置，请执行：
  ```bash
  SANCTUARY_KEEP_DATA=1 sudo pacman -R sanctuary-core
  ```

### Debian / Ubuntu (`.deb`)

```bash
rustup target add x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu
./packaging/linux/deb/build-deb.sh --arch all
```

若使用 `cross` 或 CI 预先构建好二进制，可通过环境变量直接打包：

```bash
PREBUILT_BIN_X86_64=./target/x86_64-unknown-linux-gnu/release/sanctuary-core \
PREBUILT_BIN_AARCH64=./target/aarch64-unknown-linux-gnu/release/sanctuary-core \
./packaging/linux/deb/build-deb.sh --arch all
```

### Fedora / RHEL / openSUSE (`.rpm`)

```bash
./packaging/linux/rpm/build-rpm.sh --arch all
```

同样支持通过 `PREBUILT_BIN_X86_64` 与 `PREBUILT_BIN_AARCH64` 传入预编译二进制。

### Linux 通用脚本卸载（Debian / RPM）

```bash
/opt/Sanctuary/uninstall.sh
# 若同时清理当前用户配置、数据、数据库与日志（带隔离区失败回滚）：
/opt/Sanctuary/uninstall.sh --purge-user-data
```

## 4. OpenWrt 轻量 musl 软路由（`.ipk` / `.tar.gz`）

OpenWrt 版本专为内存与 Flash 受限的 musl 软路由设计：

- **零桌面图形依赖**：关闭默认 `gui` 与 `sync` feature（`--no-default-features --features music`，或最精简 `--no-default-features`），彻底剥离 `eframe`/`egui`、X11/Wayland/OpenGL 与浏览器同步依赖。
- **Rust 原生替代 C 依赖**：TLS 加密已将 `rustls` / `axum-server` 切换至 `ring`（移除 `aws-lc-sys`）；压缩（`miniz_oxide` / `brotli`）、图片编解码与 WebRTC 均为纯 Rust 实现。
- **禁止 `-C target-cpu=native`**：打包脚本自动清洗环境变量 `RUSTFLAGS` / `CARGO_ENCODED_RUSTFLAGS` 中残留的 `-C target-cpu=native`，并强制 `+crt-static` 静态链接，避免在异构软路由 CPU 上触发 `SIGILL`。
- **极致体积压缩**：`Cargo.toml` 的 `[profile.release]` 已启用 `opt-level = "z"`、`lto = true`、`codegen-units = 1`、`strip = true`，打包脚本会自动调用 `upx --best --lzma` 进一步加壳压缩（不支持的架构或未安装 `upx` 时自动安全回退）。
- **低内存与防 Flash 损耗**：检测到 `/etc/openwrt_release` 或 `SANCTUARY_LOW_MEM=1` 时自动收紧 Tokio 工作线程与阻塞线程池上限；日志默认写入 `/tmp/sanctuary-core/log`（tmpfs 内存盘），避免持续写入损耗路由器 Flash。

### 交叉编译与打包（`cargo-zigbuild` 或 `cross`）

```bash
# 推荐方案 A（无需 Docker）：安装 cargo-zigbuild 与 zig
cargo install cargo-zigbuild
brew install zig   # Linux 请通过发行版包管理器安装 zig

# 可选：安装 upx 以进一步减小二进制体积
brew install upx   # Linux: apt/pacman/dnf install upx

# 方案 B（Docker 容器）：安装 cross
# cargo install cross --git https://github.com/cross-rs/cross

# 一键编译全部 4 个软路由架构（x86_64 / aarch64 / armv7 / riscv64）
cargo make deploy-openwrt

# 或单独编译指定架构 / 最精简模式
./packaging/openwrt/build-openwrt.sh --arch aarch64
./packaging/openwrt/build-openwrt.sh --arch x86_64 --features minimal
./packaging/openwrt/build-openwrt.sh --arch armv7 --builder cross
```

产物输出至 `dist/openwrt/`，每个架构同时生成标准 `opkg` 安装包（`.ipk`）与免 `opkg` 独立压缩包（`.tar.gz`）。

### 在 OpenWrt 上安装与管理

```sh
# 方式 A：通过 opkg 安装 .ipk
opkg install sanctuary-core_<version>-1_<arch>.ipk

# 方式 B：无 opkg 环境直接解压 .tar.gz
tar -xzf sanctuary-core-<version>-openwrt-<arch>-musl.tar.gz
cd sanctuary-core-<version>-openwrt-<arch> && ./install.sh

# 修改 UCI 配置（建议将 data_dir / db_dir 指向外接 U 盘或大容量挂载分区）
uci set sanctuary-core.main.data_dir='/mnt/sda1/sanctuary-core/data'
uci set sanctuary-core.main.db_dir='/mnt/sda1/sanctuary-core/database'
uci commit sanctuary-core

# 启停服务与查看状态（基于 procd 守护进程）
/etc/init.d/sanctuary-core restart
/etc/init.d/sanctuary-core status

# 首次初始化向导（纯命令行）
sanctuary-core --setup-wizard -nogui
```
