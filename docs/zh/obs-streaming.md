# OBS 直播推流与播放配置指南

[English](../en/obs-streaming.md) | **简体中文** · [返回首页](../../README.md) · [使用说明](./usage.md) · [`.style` 样式规范](./style-pack.md)

Sanctuary Core 内置原生低延迟直播推流与分发服务，无需额外部署 SRS / Nginx-RTMP 等外部流媒体服务器，直接用 **OBS Studio** 即可推流并在网页端低延迟观看。

---

## 1. 架构与支持协议一览

| 环节 | 协议 / 端口 | 说明 |
| :--- | :--- | :--- |
| **推流接入（推荐）** | **RTMP 1.0**（TCP `1935`） | 默认开启，零重编码直接拆包分发至 WebRTC、HTTP-FLV、LL-HLS、WS-fMP4 |
| **推流接入（弱网抗丢包）** | **SRT v5**（UDP `9000`） | 默认开启，适合跨网/移动网络推流，解封装 MPEG-TS 后转封装分发 |
| **网页播放（超低延迟）** | **WebRTC (WHEP)** | 约 0.2s–0.8s 延迟（RTMP 推流 H.264 时直接零重编码透传 RTP） |
| **网页播放（低延迟回退）** | **WS-fMP4 / HTTP-FLV / LL-HLS** | 当网络环境限制 UDP/WebRTC 时自动降级使用 |

> **依赖说明**：WebRTC (WHEP) 与 HTTP-FLV 在 RTMP 推流下由 Rust 原生解包分发；**LL-HLS** 与 **WS-fMP4** 封装（以及 SRT 流的转封装）需要系统 `PATH` 中存在 `ffmpeg`（仅执行 `-c:v copy` 零重编码封装，CPU 占用极低）。

---

## 2. 服务端推流参数配置

在 `setting.json` 或桌面端 **设置 → 配置设置** 中确认以下三项（修改后需重启生效）：

```json
{
  "live_rtmp_port": 1935,
  "live_srt_port": 9000,
  "live_stream_key": "请替换为你的高熵随机推流密钥"
}
```

- 若 `live_stream_key` 留空，服务端会自动回退使用 `owner_secret` 作为推流密钥；**生产环境强烈建议配置独立的 `live_stream_key`**。
- 若服务器开启了防火墙或云安全组，请放行对应端口：
  - RTMP：`TCP 1935`
  - SRT：`UDP 9000`
  - Web 页面与信令：`TCP 30087`（或你自定义的 `server_port`）

---

## 3. OBS Studio 推流配置步骤

### 方案 A：RTMP 推流（推荐，支持 WebRTC 超低延迟）

1. 打开 OBS Studio，进入 **设置 → 直播（Stream）**。
2. **服务（Service）** 选择 **自定义（Custom...）**。
3. 填写服务器与推流码：
   - **服务器（Server）**：`rtmp://<你的服务器IP或域名>:1935/live`
   - **推流码（Stream Key）**：填写你在 `setting.json` 中配置的 `live_stream_key`（也兼容 `stream?key=<密钥>` 或 `stream?token=<密钥>` 格式）。
4. 点击 **确定** 保存。

### 方案 B：SRT 推流（适合公网抖动、跨运营商或无线网络）

1. 打开 OBS Studio，进入 **设置 → 直播（Stream）**。
2. **服务（Service）** 选择 **自定义（Custom...）**。
3. 填写服务器与推流码：
   - **服务器（Server）**：`srt://<你的服务器IP或域名>:9000?streamid=#!::r=<你的推流密钥>,m=publish`
   - **推流码（Stream Key）**：留空。
4. 点击 **确定** 保存。

---

## 4. OBS 推荐编码参数（确保 WebRTC 正常播放）

由于 Sanctuary Core 采用**零重编码透传**架构，为了保证浏览器 WebRTC 与全平台播放器都能秒开且不花屏，请在 OBS 的 **设置 → 输出（Output）→ 串流（Streaming）** 中使用以下推荐参数：

| 参数项 | 推荐值 | 原因 |
| :--- | :--- | :--- |
| **视频编码器** | `x264` / `NVENC H.264` / `Apple VT H264` | WebRTC 与浏览器兼容性最佳（暂不建议 HEVC/AV1） |
| **码率控制** | `CBR` | 恒定码率，避免直播卡顿 |
| **视频码率** | `2500 – 6000 Kbps` | 根据上行带宽选择（1080p60 建议 4500–6000 Kbps） |
| **关键帧间隔（Keyframe Interval）** | `1 s` 或 `2 s` | **非常关键**：决定观众首帧起播速度与 HLS 切片延迟 |
| **微调（Tune）** | `zerolatency`（x264）或低延迟预设（NVENC） | 降低编码端缓冲延迟 |
| **B 帧（Max B-frames）** | **`0`** | **WebRTC 必须关闭 B 帧**，否则会出现画面倒退或抖动 |
| **Profile** | `baseline` 或 `main` | 保证全端解码器兼容 |
| **音频编码器** | `AAC`，`48 kHz`，`128–160 Kbps` | 兼容 FLV / HLS / fMP4 容器 |

---

## 5. 开始推流与日志确认

1. 在 OBS 中点击 **开始直播（Start Streaming）**。
2. 观察 Sanctuary Core 桌面端 **日志** 面板（或无头终端输出）：
   - RTMP 成功接入时会打印 `[RTMP]` 鉴权通过与流发布日志。
   - SRT 成功接入时会打印 `[SRT]` 会话建立与转封装日志。
3. 打开你的站点页面进入直播视图，即可看到实时画面。

---

## 6. 常见问题排查

- **OBS 提示“无法连接到服务器”**
  - 检查 Sanctuary Core 是否已启动，日志中是否显示 `RTMP`（`1935`）和 `SRT`（`9000`）监听成功。
  - 检查服务器防火墙、云厂商安全组或路由器端口映射是否已放行对应 TCP/UDP 端口。
- **OBS 连接后立即断开 / 鉴权失败**
  - 核对推流码是否与 `setting.json` 中的 `live_stream_key`（或未设置时的 `owner_secret`）完全一致，注意首尾不要有多余空格。
  - 若使用 SRT，检查 `streamid` 格式是否为 `#!::r=<密钥>,m=publish`。
- **画面卡顿、画面来回跳动或 WebRTC 黑屏**
  - 检查 OBS 编码器是否将 **B 帧（Max B-frames）设为 `0`**，并将 **关键帧间隔** 设为 `1` 或 `2` 秒。
  - 确认编码格式为 **H.264** 而非 H.265 / AV1。
- **LL-HLS / WS-fMP4 无法起播**
  - 在终端运行 `ffmpeg -version` 确认 FFmpeg 已正确安装并加入系统 `PATH`。
