<div align="center">

<a name="readme-top"></a>

<img src="./docs/assets/logo.png" width="128" height="128" alt="Sanctuary Core Logo" />

# Sanctuary Core

**Self-hosted personal space, blog & low-latency live-media server written in Rust**

**English** · [简体中文](./README.md)

<p>
  <a href="./LICENSE"><strong>BSD-3-Clause</strong></a>
  · <code>Rust 1.85+</code>
  · <code>Edition 2024</code>
  · <code>IPv4 / IPv6</code>
</p>

<p>
  <a href="#key-features">Features</a> ·
  <a href="#architecture--live-pipeline">Architecture</a> ·
  <a href="#verified--unverified-environments">Compatibility</a> ·
  <a href="#documentation">Docs</a> ·
  <a href="#quick-start">Quick Start</a> ·
  <a href="#project-structure">Structure</a> ·
  <a href="#star-history">Star History</a>
</p>

</div>

**Sanctuary Core** is a high-performance personal site and live-media server written in Rust (`axum` + `tokio` + `sqlx`), combining a native desktop control interface (GUI), an interactive CLI control mode (`-nogui` / `--nogui`, auto-enabled in headless environments), and a detached background daemon (`--daemon`), with built-in Chinese/English auto-detection and in-app language switching. It ships ready to run with personal blog and zone rendering, portable `.style` web theme component packs, built-in OBS low-latency live streaming (RTMP / SRT), music hosting, real-time log persistence, and optional HTTPS/TLS encryption.

## Key Features

<table>
  <tr>
    <td width="50%" valign="top">
      <h3>🖥️ GUI &amp; Detached Daemon/CLI Modes (Bilingual)</h3>
      Launches a native desktop app by default (real-time log viewer, visual config editor, EN/ZH language toggle, accent hue &amp; light/dark transitions), or runs in interactive CLI mode via <code>-nogui</code> (or automatically on headless hosts) connected to a detached <code>--daemon</code> process—complete with terminal QR block rendering for QZone login and raw PNG export to <code>/temp</code>.
    </td>
    <td width="50%" valign="top">
      <h3>📡 OBS Live Ingest &amp; Playback</h3>
      Native RTMP 1.0 (TCP <code>1935</code>) and SRT v5 (UDP <code>9000</code>) dual-stack ingest with zero-reencode remuxing to WebRTC (WHEP), LL-HLS, WS-fMP4, and HTTP-FLV.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>🎨 Portable <code>.style</code> Theme Packs</h3>
      Frontend stylesheets, scripts, and static background images are packaged into self-contained <code>.style</code> directories (shipping with <code>Material-Design-3.style</code> and <code>Theme-Cola.style</code>) backed by semantic <code>data-sc-route</code> / <code>data-sc-layout</code> contracts, static validation, and minimal scaffolding.
    </td>
    <td width="50%" valign="top">
      <h3>🧱 Modular Rust Workspace &amp; Hot Backups</h3>
      Split across <code>sanctuary-core</code>, <code>sanctuary-live</code>, and <code>sanctuary-style</code> with 7 modular core domains, optional Cargo Features, and lock-free SQLite <code>VACUUM INTO</code> hot backups (API, <code>--backup-db</code> CLI, and scheduled snapshots).
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>🌐 Dual-Stack &amp; Security</h3>
      Native IPv4 / IPv6 dual-stack listening, optional <code>rustls</code> HTTPS/TLS, built-in rate limiting &amp; DDoS mitigation, and automatic public reachability probing.
    </td>
    <td width="50%" valign="top">
      <h3>🔒 Safe Forking Out of the Box</h3>
      Comprehensive <code>.gitignore</code> excludes <code>setting.json</code>, TLS keys/certs, SQLite databases, runtime logs, and personal content folders so forks never leak secrets.
    </td>
  </tr>
</table>

## Architecture & Live Pipeline

```mermaid
flowchart LR
    subgraph Client["Clients & Ingest"]
        Browser["Web Visitors"]
        OBS["OBS Studio<br/>RTMP 1935 / SRT 9000"]
    end

    subgraph Core["Sanctuary Core (Rust / Tokio)"]
        Net["Network & Security<br/>IPv4/IPv6 · rustls · DDoS Guard"]
        Web["Axum Web & SSR<br/>.style Theme Packs"]
        DB["Dual SQLite Storage<br/>sanctuary.db / zone_content.db"]
        Ingest["Native Live Ingest<br/>RTMP 1.0 / SRT v5"]
        Hub["LiveHub<br/>GOP Cache & Zero-Reencode Mux"]
        Opt["Optional Features<br/>music (.ncm) · sync (X/QZone)"]
    end

    subgraph Play["Low-Latency Delivery"]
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

## Verified & Unverified Environments

### Verified Environments

| OS & Version | Runtime Environment | Architecture | Verified Scope |
| :--- | :--- | :--- | :--- |
| **macOS 26.7.3** (`Build 25G342`, `Darwin 25.6.0`) | Native macOS desktop (GUI / `-nogui` CLI / `--daemon`) | `arm64` (Apple Silicon) | Full build & test suite, `.pkg` installer, OpenWrt `musl` cross-compilation host |
| **Windows 11 Pro 25H2** (`10.0.26200.8037`) | Native Windows desktop (MSVC, GUI / `-nogui` CLI / `--daemon`) | `x86_64` (AMD64) | Full build, `.exe` installer (GUI & `-nogui`), production daemon hosting |
| **Arch Linux** (`rolling`, `Linux 6.6.87.2-microsoft-standard-WSL2`, `glibc 2.44`) | WSL2 + WSLg (`gnome-shell` desktop + headless `-nogui` CLI / `--daemon`) | `x86_64` | Full build, GUI & headless operation, `PKGBUILD` / `.pkg.tar.zst` packaging |

### Unverified Systems, Environments & Architectures

The following platforms have not yet been verified on real hardware (some already have cross-compiled packages). Community test reports via [GitHub Issues](https://github.com/sankuchuari/sanctuary-core/issues) are welcome:

| Category | Unverified OS / Environment | Unverified Architectures | Current Status |
| :--- | :--- | :--- | :--- |
| **OpenWrt / Soft Routers (`musl`)** | Physical OpenWrt devices (`procd` + UCI) | `x86_64`, `aarch64`, `armv7`, `riscv64` | `x86_64` & `aarch64` static `.ipk` / `.tar.gz` packages are built & verified via `cargo-zigbuild` + UPX LZMA, pending on-device runtime testing; `armv7` / `riscv64` not yet built or tested |
| **macOS** | Older macOS releases (14 / 15, etc.) | `x86_64` (Intel Mac) | Not yet verified on hardware |
| **Windows** | Windows 10, Windows Server | `aarch64` (Windows on ARM) | Not yet verified on hardware |
| **Bare-Metal Linux & Distros** | Bare-metal Wayland (GNOME / KDE Plasma / Hyprland / Sway), pure X11, headless Linux servers (systemd); Debian / Ubuntu (`.deb`), Fedora / RHEL / openSUSE (`.rpm`), Alpine Linux (`musl`) | `aarch64` (Raspberry Pi / ARM servers), `armv7`, `riscv64` | `.deb` / `.rpm` packaging scripts and headless mode are provided, pending real-machine verification |
| **Other Unix-like Systems** | FreeBSD / OpenBSD / NetBSD | All architectures | Not yet adapted or verified |

## Documentation

| Guide | English | 简体中文 |
| :--- | :---: | :---: |
| **Usage & Operation Logic** (GUI / headless mode, configuration, directory layout, logs & HTTPS) | [docs/en/usage.md](./docs/en/usage.md) | [docs/zh/usage.md](./docs/zh/usage.md) |
| **OBS Live Streaming Guide** (RTMP / SRT ingest, recommended OBS settings, troubleshooting) | [docs/en/obs-streaming.md](./docs/en/obs-streaming.md) | [docs/zh/obs-streaming.md](./docs/zh/obs-streaming.md) |
| **`.style` Component Pack Specification** (`Material-Design-3.style`, backgrounds & canvas overlay) | [docs/en/style-pack.md](./docs/en/style-pack.md) | [docs/zh/style-pack.md](./docs/zh/style-pack.md) |
| **Cross-Platform Packaging & Uninstall Guide** (`cargo make deploy`, macOS / Windows / Linux) | [packaging/README.md](./packaging/README.md) | [packaging/README.md](./packaging/README.md) |
| **Dependency Pinning, Patches & Cargo Features** | [docs/DEPENDENCIES.md](./docs/DEPENDENCIES.md) | [docs/DEPENDENCIES.md](./docs/DEPENDENCIES.md) |
| **Contributing & Changelog** | [CONTRIBUTING.md](./CONTRIBUTING.md) · [CHANGELOG.md](./CHANGELOG.md) | [CONTRIBUTING.md](./CONTRIBUTING.md) · [CHANGELOG.md](./CHANGELOG.md) |

## Quick Start

### Prerequisites

- **Rust toolchain**: 1.85+ (uses Rust Edition 2024; `rust-toolchain.toml` is bundled, recommended via `rustup`)
- **FFmpeg** *(optional)*: Only required if using OBS live streaming with LL-HLS / WS-fMP4 packaging (ensure `ffmpeg` is on your system `PATH`).

### Security Defaults & Minimal Configuration

Before exposing Sanctuary Core to any network, copy [`setting.json.example`](./setting.json.example) to `setting.json` and **replace all placeholder secrets**:

```bash
cp setting.json.example setting.json
```

> **Mandatory Secret Replacement**:
> - `owner_secret`: Primary owner authentication secret — replace with a high-entropy 32+ character random string.
> - `live_stream_key`: Dedicated OBS RTMP/SRT ingest key. When left empty, it falls back to `owner_secret`; setting an independent random key is strongly recommended for safe rotation.
> - `setting.json`, TLS private keys (`*.pem` / `*.key`), SQLite databases, and `log/` are excluded by `.gitignore` and must never be committed.

### Build & Run

```bash
# 1. Enter the project directory
cd sanctuary-core

# 2. Launch native desktop GUI + background server (default: 0.0.0.0:30087)
cargo run

# 3. Interactive CLI mode (auto-connects or spawns detached --daemon; auto-enabled without GUI)
cargo run -- -nogui

# 4. Run directly as a standalone background daemon (for systemd / containers)
cargo run -- --daemon

# 5. Minimal core build (disable optional music & external sync modules)
cargo build --release --no-default-features
```

If `setting.json` is not present on first launch, Sanctuary Core automatically initializes default configuration, SQLite databases, and a timestamped log file under `log/YYYY-MM-DD-HH-MM-SS.log`.

### Optional Cargo Features

| Feature | Default | Description |
| :--- | :---: | :--- |
| `music` | ✅ | Local music library scanning, playlists, and `.ncm` decoding (`ncmdump`) |
| `sync` | ✅ | External feed background sync (X / Qzone polling and rescan endpoints) |
| `--no-default-features` | — | Core blog, live streaming ingest/delivery, and admin UI only |

See [docs/DEPENDENCIES.md](./docs/DEPENDENCIES.md) for pinned dependency rationale and the `patches/webrtc-ice` maintenance checklist.

### Cross-Platform Packaging (`cargo make deploy`)

A root [`Makefile.toml`](./Makefile.toml) automatically detects your OS, CPU architecture, and Linux distribution to build the matching installer (macOS `.pkg`, Windows `.exe` installer, Arch `.pkg.tar.zst`, Debian `.deb`, or RPM `.rpm`):

```bash
cargo install cargo-make
cargo make deploy
# Outputs are placed under dist/<platform>/; see packaging/README.md for arch/format overrides
```

## Project Structure

```text
sanctuary-core/
├── Cargo.toml                  # Dependencies & crate metadata
├── Makefile.toml               # cargo-make cross-platform packaging tasks
├── build.rs                    # Build script (macOS Info.plist & icon embedding)
├── assets/                     # Bundled fonts & app icons (.icns / .ico)
├── crates/                     # Standalone Workspace crates
│   ├── sanctuary-live/         # Low-latency live engine (WebRTC WHEP / RTMP / SRT / FLV / LL-HLS)
│   └── sanctuary-style/        # .style pack loader, security validator, scaffolder & minifier
├── packaging/                  # macOS / Windows / Linux installer & uninstaller scripts
├── styles/                     # Portable web theme component packs (.style)
│   └── Material-Design-3.style/
│       ├── manifest.json       # Pack manifest, background & effect toggles
│       ├── backgrounds/        # Static web background image folder
│       ├── styles/             # Modular CSS stylesheets
│       └── scripts/            # Frontend interaction & effect scripts
├── src/
│   ├── main.rs                 # Entry point (GUI / -nogui CLI / --daemon / --backup-db)
│   ├── lib.rs                  # Library root, HTTP routes, graceful shutdown & module re-exports
│   ├── core/                   # Core infrastructure (config, i18n, paths, auth, logger, protocol)
│   ├── storage/                # Persistence layer (SQLite main/content DBs & VACUUM INTO hot backups)
│   ├── net/                    # Network layer (DDoS protection & public net probe)
│   ├── media/                  # Media services (live adapter, music, link preview)
│   ├── sync/                   # External feed sync (SyncProvider registry, X / Qzone scrapers)
│   ├── web/                    # Web rendering (semantic route shell, Markdown & card components)
│   └── app/                    # Native desktop GUI (gui/), CLI console (cli.rs) & 8-step wizard (setup_wizard/)
├── docs/
│   ├── assets/                 # README logo & static documentation assets
│   ├── en/                     # English documentation
│   └── zh/                     # Chinese documentation
└── tests/                      # Route E2E, DOM contract & live-pipeline integration tests
```

## Star History

<a name="star-history"></a>

<!-- star-history:start -->
<div align="center">
  <img src="./docs/assets/star-history-light.svg?v=93f95437" alt="Star History Chart" width="90%" />
</div>
<!-- star-history:end -->

## Feedback & License

If you encounter a crash or unexpected behavior, open **About → Submit Feedback** in the desktop GUI to locate the latest log file and jump directly to [GitHub Issues](https://github.com/sankuchuari/sanctuary-core/issues/new). Please attach the most recent `.log` file from `log/`.

Released under the [BSD-3-Clause](./LICENSE) license.

<div align="center">
  <sub>If you find Sanctuary Core helpful, consider giving it a ⭐ Star! · <a href="#readme-top">Back to top ↑</a></sub>
</div>
