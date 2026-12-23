//! # Sanctuary Live 独立直播引擎
//!
//! 提供不依赖主站 Web 框架与数据库的低延迟直播核心能力：
//! - [`runtime`]：宿主运行时钩子（[`LiveRuntimeHooks`]、[`DefaultLiveHooks`]、[`LivePublicNet`]）；
//! - [`hub`]：[`LiveHub`] 会话管理、内置纯 Rust WebRTC WHEP 扇出、WS-fMP4、HTTP-FLV、LL-HLS 与实时弹幕防刷屏；
//! - [`ingest`]：纯 Rust RTMP 1.0（TCP）与 SRT v5（UDP）外部推流接入服务。

pub mod hub;
pub mod ingest;
pub mod runtime;

pub use hub::*;
pub use runtime::{DefaultLiveHooks, LivePublicNet, LiveRuntimeHooks};
