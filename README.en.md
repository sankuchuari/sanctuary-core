# Sanctuary Core

**English** | [简体中文](./README.md)

**Sanctuary Core** is a high-performance personal site and live-media server written in Rust, combining a native desktop control interface (GUI) with a headless server mode (`--nogui`). It ships ready to run with personal blog and zone rendering, portable `.style` web theme component packs, built-in OBS low-latency live streaming (RTMP / SRT), music hosting, real-time log persistence, and optional HTTPS/TLS encryption.

---

## Key Features

- **Dual Execution Modes**: Launches a native desktop app by default (real-time log viewer, visual config editor, accent hue & light/dark transitions, and one-click feedback), or runs headless via `--nogui` for Linux / Windows server deployments.
- **Modular Rust Architecture**: Cleanly organized into 7 functional domains (`core`, `storage`, `net`, `media`, `sync`, `web`, `app`) with standardized rustdoc documentation.
- **Portable `.style` Theme Component Packs**: Frontend stylesheets, scripts, and static background images are packaged into self-contained `.style` directories (shipping with `Material-Design-3.style`). Developers can easily drop in static background images and either disable or overlay the Canvas effects.
- **Built-in OBS Live Ingest & Low-Latency Playback**: Native RTMP 1.0 (TCP `1935`) and SRT v5 (UDP `9000`) ingest with zero-reencode remuxing to WebRTC (WHEP), LL-HLS, WS-fMP4, and HTTP-FLV.
- **Dual-Stack Networking & Security**: Native IPv4 / IPv6 dual-stack listening, optional `rustls` HTTPS/TLS, built-in rate limiting & DDoS mitigation, and automatic public reachability probing.
- **Safe Forking Out of the Box**: Comprehensive `.gitignore` excludes `setting.json`, TLS private keys/certs, SQLite databases, runtime logs, and personal content folders so forks never leak secrets.

---

## Documentation

| Guide | English | 简体中文 |
| :--- | :--- | :--- |
| **Usage & Operation Logic** (GUI / headless mode, configuration, directory layout, logs & HTTPS) | [docs/en/usage.md](./docs/en/usage.md) | [docs/zh/usage.md](./docs/zh/usage.md) |
| **OBS Live Streaming Guide** (RTMP / SRT ingest, recommended OBS settings, troubleshooting) | [docs/en/obs-streaming.md](./docs/en/obs-streaming.md) | [docs/zh/obs-streaming.md](./docs/zh/obs-streaming.md) |
| **`.style` Component Pack Specification** (`Material-Design-3.style`, backgrounds & canvas overlay) | [docs/en/style-pack.md](./docs/en/style-pack.md) | [docs/zh/style-pack.md](./docs/zh/style-pack.md) |
| **Dependency Pinning, Patches & Cargo Features** | [docs/DEPENDENCIES.md](./docs/DEPENDENCIES.md) | [docs/DEPENDENCIES.md](./docs/DEPENDENCIES.md) |
| **Contributing & Changelog** | [CONTRIBUTING.md](./CONTRIBUTING.md) / [CHANGELOG.md](./CHANGELOG.md) | [CONTRIBUTING.md](./CONTRIBUTING.md) / [CHANGELOG.md](./CHANGELOG.md) |

---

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

# 3. Run in headless server mode
cargo run -- --nogui

# 4. Minimal core build (disable optional music & external sync modules)
cargo build --release --no-default-features
```

If `setting.json` is not present on first launch, Sanctuary Core automatically initializes default configuration, SQLite databases, and a timestamped log file under `log/YYYY-MM-DD-HH-MM-SS.log`.

### Optional Cargo Features

| Feature | Default | Description |
| :--- | :---: | :--- |
| `music` | Yes | Local music library scanning, playlists, and `.ncm` decoding (`ncmdump`) |
| `sync` | Yes | External feed background sync (X / Qzone polling and rescan endpoints) |
| `--no-default-features` | — | Core blog, live streaming ingest/delivery, and admin UI only |

See [docs/DEPENDENCIES.md](./docs/DEPENDENCIES.md) for pinned dependency rationale and the `patches/webrtc-ice` maintenance checklist.

### macOS App Bundle

`Cargo.toml` includes `cargo-bundle` metadata to package `Sanctuary Core.app` with its custom icon and proper Dock display name:

```bash
cargo install cargo-bundle
cargo bundle --release
# Output: target/release/bundle/osx/Sanctuary Core.app
```

---

## Project Structure

```text
sanctuary-core/
├── Cargo.toml                  # Dependencies & cargo-bundle metadata
├── build.rs                    # Build script (macOS Info.plist embedding)
├── assets/                     # Bundled fonts & app icons
├── styles/                     # Portable web theme component packs (.style)
│   └── Material-Design-3.style/
│       ├── manifest.json       # Pack manifest, background & effect toggles
│       ├── backgrounds/        # Static web background image folder
│       ├── styles/             # Modular CSS stylesheets
│       └── scripts/            # Frontend interaction & effect scripts
├── src/
│   ├── main.rs                 # Entry point (GUI / --nogui routing & working dir setup)
│   ├── lib.rs                  # Library root, HTTP routes & module re-exports
│   ├── core/                   # Core infrastructure (config, auth, logger, protocol)
│   ├── storage/                # Persistence layer (SQLite main & content databases)
│   ├── net/                    # Network layer (DDoS protection & public net probe)
│   ├── media/                  # Media services (OBS RTMP/SRT ingest, live, music, link preview)
│   ├── sync/                   # External feed sync (X / Qzone)
│   ├── web/                    # Web rendering (HTML shell, minifier, .style pack loader)
│   └── app/                    # Native desktop GUI (egui / eframe)
├── docs/
│   ├── en/                     # English documentation
│   └── zh/                     # Chinese documentation
└── tests/                      # Integration tests
```

---

## Feedback & Bug Reports

If you encounter a crash or unexpected behavior, open **About → Submit Feedback** in the desktop GUI to locate the latest log file and jump directly to [GitHub Issues](https://github.com/sankuchuari/sanctuary-core/issues/new). Please attach the most recent `.log` file from `log/`.
