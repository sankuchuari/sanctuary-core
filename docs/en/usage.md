# Usage & Operation Logic

**English** | [简体中文](../zh/usage.md) · [Back to README](../../README.en.md) · [OBS Streaming Guide](./obs-streaming.md) · [`.style` Pack Spec](./style-pack.md)

This guide covers Sanctuary Core's execution modes, desktop GUI operation logic, configuration options, HTTPS setup, and real-time log persistence.

---

## 1. Execution Modes & CLI Arguments

Sanctuary Core supports desktop GUI, interactive CLI, and detached daemon execution:

| Mode | Command | Best For |
| :--- | :--- | :--- |
| **Desktop GUI + Server (Default)** | `./sanctuary-core` or open `Sanctuary Core.app` | Local desktop usage, live log monitoring, visual config editing |
| **Interactive CLI + Detached Daemon** | `./sanctuary-core -nogui` (or `--nogui`) | Headless servers, SSH sessions, terminal-only control (auto-enabled when no display server is present) |
| **Standalone Background Daemon** | `./sanctuary-core --daemon` | `systemd`, `launchd`, or scheduled background hosting |
| **Setup Wizard** | `./sanctuary-core --setup-wizard` (append `-nogui` for CLI) | Initial 8-step installation and owner account setup |
| **Help** | `./sanctuary-core --help` (also `-h`) | Display CLI usage information |

### Daemon & CLI Separation (`-nogui`)

- In `-nogui` mode (or automatically in headless/SSH environments without `DISPLAY`/`WAYLAND_DISPLAY`), Sanctuary Core separates the background **Daemon** from the interactive **CLI** controller via a loopback TCP control channel with a per-run random token stored in `daemon_state.json`.
- Exiting the CLI menu leaves the background web and live-streaming daemon running; re-running `sanctuary-core -nogui` re-attaches cleanly to inspect status/logs, edit settings, switch language (`[7] -> [1]`), or start/stop/restart the daemon.
- **QZone QR Code Login in CLI (`[5]`)**: Captures the exact QZone login QR code via headless browser, renders it directly in the terminal using high-contrast black/white blocks, and saves the original PNG to `/temp/sanctuary-qzone-qr.png` (printing both directory and full file path).

### Working Directory Resolution

- When launched as a macOS **`.app` bundle**, Sanctuary Core automatically sets its working directory to the parent folder of the `.app` bundle (or the repository root in dev builds) so `setting.json`, SQLite databases, `log/`, and `styles/` resolve reliably instead of failing in `/`.

---

## 2. Desktop GUI Operation Logic

The native desktop interface features a left sidebar with macOS-friendly window controls at the top, a smooth light/dark theme toggle at the bottom, and three main views:

### 2.1 Logs View (Default)

- **Live Log Stream**: Dark terminal-style viewer displaying real-time HTTP server, OBS ingest (RTMP/SRT), network probe, and security events.
- **Filtering**: Instant keyword/tag search plus level filters (All / Normal / Error / Exception).
- **Quick Actions**:
  - **Auto-scroll**: Keeps the view pinned to incoming log entries.
  - **Copy icon button**: Copies all currently filtered log lines to the clipboard.
  - **Clear icon button**: Clears the on-screen log buffer without deleting the persisted `.log` file on disk.

### 2.2 Settings View

Two sub-tabs are provided at the top:

1. **Interface Settings**:
   - **Language**: Switch immediately between Auto (follows OS language: Chinese for any Simplified/Traditional Chinese locale, English otherwise), Chinese (`zh`), and English (`en`); persisted in `setting.json`.
   - **Accent Hue**: Preset color swatches and a continuous hue slider with one-click reset.
   - **Log Display**: Configurable log font size (pt) and line wrapping.
   - Visual preferences are saved automatically to `gui_setting.json` (git-ignored).
2. **Configuration Settings**:
   - Visual editor for every key in `setting.json` with live search filtering.
   - **Save** writes changes to disk; **Reload** discards unsaved edits.
   - Network ports, secrets, TLS paths, and ingest ports take effect after restarting the app.

### 2.3 About & Feedback

- Displays application version and project info.
- Clicking **Submit Feedback** opens a dialog reminding you to attach the latest log file for crash or bug reports, with two action buttons:
  - **View Logs**: Opens the `log/` directory in your system file manager.
  - **Submit Feedback**: Opens [GitHub Issues](https://github.com/sankuchuari/sanctuary-core/issues/new) in your browser.

---

## 3. Core Configuration (`setting.json`)

If `setting.json` is missing on first launch, Sanctuary Core generates a default file automatically:

| Key | Default | Description |
| :--- | :--- | :--- |
| `site_url` | `""` | Public site base URL for absolute links and callbacks |
| `server_host` | `"0.0.0.0"` | IPv4 bind address (restart required) |
| `server_port` | `30087` | HTTP / HTTPS listening port (restart required) |
| `enable_ipv6` | `true` | Enable IPv4 + IPv6 dual-stack listening (restart required) |
| `owner_username` | `"owner_name"` | Owner login username |
| `owner_secret` | `"owner-local-dev-secret"` | Owner/admin secret & fallback stream key (**replace with a high-entropy secret**) |
| `style_pack` | `"Material-Design-3"` | Active web `.style` pack name (maps to `styles/<name>.style/`) |
| `language` | `"auto"` | App GUI & CLI language: `"auto"` (OS language), `"zh"`, or `"en"` (hot-reload) |
| `tls_cert_path` | `""` | Path to TLS certificate PEM file (enables HTTPS together with `tls_key_path`) |
| `tls_key_path` | `""` | Path to TLS private key PEM file |
| `live_rtmp_port` | `1935` | OBS RTMP ingest port (TCP) |
| `live_srt_port` | `9000` | OBS SRT v5 ingest port (UDP) |
| `live_stream_key` | `""` | Dedicated OBS stream key; falls back to `owner_secret` when empty |

> **Security Note**: `setting.json` is excluded by `.gitignore` so secrets are never accidentally committed.

---

## 4. Enabling HTTPS / TLS

Sanctuary Core includes built-in `rustls` TLS support:

1. Place your certificate chain (`fullchain.pem`) and private key (`privkey.pem`) in a secure path.
2. Set `tls_cert_path` and `tls_key_path` in `setting.json` (or via **Settings → Configuration**).
3. Restart Sanctuary Core to serve HTTPS directly.

> If you terminate TLS at a reverse proxy (Nginx, Caddy, etc.), leave both TLS fields empty and proxy traffic to `server_port` (default `30087`).

---

## 5. Real-Time Log Persistence

- Every launch creates `log/YYYY-MM-DD-HH-MM-SS.log` inside the working directory.
- Each log entry is flushed to disk immediately as it is emitted, preserving full diagnostic context even in the event of an unexpected crash or panic.
- The `log/` directory is ignored by `.gitignore`.

---

## Next Steps

- Setting up OBS live streaming? Read the [OBS Streaming Guide](./obs-streaming.md).
- Customizing web backgrounds, Canvas effects, or creating a new theme? Read the [`.style` Component Pack Specification](./style-pack.md).
