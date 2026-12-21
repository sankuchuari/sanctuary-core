# OBS Live Streaming Guide

**English** | [简体中文](../zh/obs-streaming.md) · [Back to README](../../README.en.md) · [Usage Guide](./usage.md) · [`.style` Pack Spec](./style-pack.md)

Sanctuary Core ships with a built-in, low-latency live ingest and distribution engine. You can stream directly from **OBS Studio** with zero external media servers (no SRS or Nginx-RTMP required).

---

## 1. Supported Protocols

| Stage | Protocol / Port | Notes |
| :--- | :--- | :--- |
| **Ingest (Recommended)** | **RTMP 1.0** (TCP `1935`) | Enabled by default; zero-reencode packetization to WebRTC, HTTP-FLV, LL-HLS, and WS-fMP4 |
| **Ingest (Lossy Networks)** | **SRT v5** (UDP `9000`) | Enabled by default; resilient over cellular/WAN links via MPEG-TS remuxing |
| **Web Playback (Ultra-Low Latency)** | **WebRTC (WHEP)** | ~0.2s–0.8s latency (direct H.264 NAL → RFC 6184 RTP passthrough on RTMP) |
| **Web Playback (Fallback)** | **WS-fMP4 / HTTP-FLV / LL-HLS** | Automatic fallback when UDP/WebRTC is restricted |

> **FFmpeg Note**: WebRTC (WHEP) and HTTP-FLV over RTMP are handled natively in Rust. **LL-HLS**, **WS-fMP4**, and **SRT** remuxing require `ffmpeg` on your system `PATH` (runs with `-c:v copy`, keeping CPU overhead minimal).

---

## 2. Server Configuration

Verify these fields in `setting.json` or **Settings → Configuration** (restart required after changes):

```json
{
  "live_rtmp_port": 1935,
  "live_srt_port": 9000,
  "live_stream_key": "replace-with-a-high-entropy-stream-key"
}
```

- If `live_stream_key` is empty, Sanctuary Core falls back to `owner_secret`. **Always configure a dedicated `live_stream_key` for public deployments.**
- Ensure your firewall / security group allows:
  - RTMP: `TCP 1935`
  - SRT: `UDP 9000`
  - Web UI & signaling: `TCP 30087` (or your configured `server_port`)

---

## 3. OBS Studio Setup

### Option A: RTMP Ingest (Recommended for WebRTC)

1. Open OBS Studio → **Settings → Stream**.
2. Set **Service** to **Custom...**.
3. Enter:
   - **Server**: `rtmp://<your-server-host>:1935/live`
   - **Stream Key**: Your `live_stream_key` (also accepts `stream?key=<key>` or `stream?token=<key>`).
4. Click **OK**.

### Option B: SRT Ingest (Recommended for Unstable Networks)

1. Open OBS Studio → **Settings → Stream**.
2. Set **Service** to **Custom...**.
3. Enter:
   - **Server**: `srt://<your-server-host>:9000?streamid=#!::r=<your-stream-key>,m=publish`
   - **Stream Key**: *(leave blank)*
4. Click **OK**.

---

## 4. Recommended OBS Encoder Settings

Because Sanctuary Core forwards H.264 streams without transcoding, configure **Settings → Output → Streaming** as follows for reliable WebRTC playback:

| Setting | Recommended Value | Why |
| :--- | :--- | :--- |
| **Video Encoder** | `x264` / `NVENC H.264` / `Apple VT H264` | Best browser & WebRTC compatibility (avoid HEVC/AV1 for now) |
| **Rate Control** | `CBR` | Prevents bitrate spikes and rebuffering |
| **Bitrate** | `2500 – 6000 Kbps` | Match your upload bandwidth (4500–6000 Kbps for 1080p60) |
| **Keyframe Interval** | `1 s` or `2 s` | **Critical** for fast viewer startup and low HLS latency |
| **Tune / Preset** | `zerolatency` (x264) or Low-Latency preset (NVENC) | Minimizes encoder buffering |
| **Max B-frames** | **`0`** | **Required for WebRTC** to prevent frame jitter or backward jumps |
| **Profile** | `baseline` or `main` | Maximum cross-device decoder compatibility |
| **Audio** | `AAC`, `48 kHz`, `128–160 Kbps` | Compatible with FLV / HLS / fMP4 |

---

## 5. Starting the Stream

1. Click **Start Streaming** in OBS.
2. Watch the Sanctuary Core **Logs** view (or terminal stdout) for `[RTMP]` or `[SRT]` publish confirmation.
3. Open your site's live view in a browser to verify playback.

---

## 6. Troubleshooting

- **OBS cannot connect to server**
  - Confirm Sanctuary Core is running and logs show RTMP (`1935`) and SRT (`9000`) listeners started.
  - Verify firewall rules and router/cloud port forwarding for TCP `1935` / UDP `9000`.
- **OBS connects and immediately disconnects**
  - Double-check `live_stream_key` (or `owner_secret` if unset) for typos or trailing spaces.
  - For SRT, verify the `streamid` syntax: `#!::r=<key>,m=publish`.
- **Jittery video or black WebRTC screen**
  - Ensure **Max B-frames = `0`**, **Keyframe Interval = `1`–`2` s**, and codec is **H.264**.
- **LL-HLS / WS-fMP4 fails to start**
  - Run `ffmpeg -version` to confirm FFmpeg is installed and available in `PATH`.
