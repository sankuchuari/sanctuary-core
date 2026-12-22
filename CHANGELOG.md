# Changelog

本项目遵循 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/) 规范与 [语义化版本（Semantic Versioning）](https://semver.org/lang/zh-CN/)。

## [Unreleased]

### Added
- **OBS 推流 IPv6 双栈监听**：RTMP（TCP `1935`）与 SRT（UDP `9000`）接入服务支持 IPv4 / IPv6 双栈监听，遵循 `enable_ipv6` 配置并支持平滑回退。
- **QQ 空间外链与小程序源站解析**：自动解包 QQ 跳转中转页、QQ 小程序（哔哩哔哩、网易云音乐、知乎、微博、小红书等）与手机版 QQ 空间链接，统一转为桌面网页版源站链接。
- **全局重新扫描未同步动态**：新增 `POST /api/owner/sync/rescan` 接口，并在 Web 端说说页、管理页及桌面端日志工具栏提供一键补扫按钮。
- **桌面端内嵌 Chromium 面板与安全退出**：支持在桌面 GUI 中直接查看并交互操作后台登录页面，并在进程退出、信号中断或异常崩溃时安全回收挂起的 Chromium 进程。
- **Cargo Features 可选模块化**：新增 `music` 与 `sync` 特性（默认启用），支持 `--no-default-features` 精简编译核心博客与直播能力。
- **直播链路端到端集成测试**：新增 `tests/live_pipeline_tests.rs`，覆盖 RTMP 鉴权与推流、HTTP-FLV 分发、WebRTC H.264 RTP 零重编码打包、SRT v5 握手与会话生命周期以及 LL-HLS 播放列表与分片输出。
- **协作与工程基建**：新增 `setting.json.example`、`rust-toolchain.toml`、`CONTRIBUTING.md`、`docs/DEPENDENCIES.md` 以及 GitHub Issue / PR 模板。

### Fixed
- **视频灯箱真全屏修复**：解除全屏态下灯箱容器对 `<video>` 的最大高度与圆角限制，并补充 WebKit 全屏兼容。
- **引用媒体宫格与灯箱交互**：恢复引用说说与推文的四宫格/九宫格排版，点击图片或视频时仅打开灯箱而不跳转外链。
- **全站图标与相册封面**：将操作与互动图标统一为内联 SVG，移除相册封面多余播放图标并修复 Twemoji 尺寸约束。
- **Windows 后台子进程黑框消除**：所有后台 `curl` / `ffmpeg` / 系统工具调用均附加 `CREATE_NO_WINDOW`，彻底消除控制台窗口闪烁。
- **WebRTC 双栈 ICE 补丁**：修复 `webrtc-ice` 在双栈与 `prflx`/nomination 场景下的连接问题。

## [1.0.0] - 2026-12-19

### Added
- 首个稳定版本发布：基于 Rust（`axum` + `tokio` + `sqlx` + `egui`）的自托管个人空间、博客与低延迟直播引擎。
- 支持桌面端原生 Material 3 控制界面与 `--nogui` 无头服务端双模式运行。
- 支持可迁移 `.style` 样式组件包（内置 `Material-Design-3.style`）。
- 原生实现 OBS RTMP 1.0 / SRT v5 推流接入与 WebRTC WHEP / LL-HLS / WS-fMP4 / HTTP-FLV 多协议播放。
- 支持音乐曲库（含 `.ncm` 解密）、SQLite 双库持久化、`rustls` HTTPS/TLS 与内置限流防护。
