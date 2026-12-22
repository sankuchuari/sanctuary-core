//! # 媒体与直播模块（`media`）
//!
//! 负责直播推流接入、分发播放、音频解码与外链卡片预览：
//! - [`live`]：直播间状态中心、WebRTC WHEP、LL-HLS、HTTP-FLV 与聊天广播；
//! - [`live_ingest`]：纯 Rust OBS RTMP 1.0（TCP）与 SRT v5（UDP）推流接入；
//! - `music`（可选 feature `music`）：本地音乐曲库扫描、播放列表与 `.ncm` 音频解密；
//! - [`link_preview`]：外部链接元数据抓取、SSRF 防护与卡片预览缓存。

pub mod link_preview;
pub mod live;
pub mod live_ingest;
#[cfg(feature = "music")]
pub mod music;
