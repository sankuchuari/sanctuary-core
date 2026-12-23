//! # OBS RTMP / SRT 推流接入适配层
//!
//! 启用 `live` Cargo feature 时直接复用独立 crate [`sanctuary_live::ingest`]；
//! 未启用 `live` 特性时提供空实现，保证 `--no-default-features` 零报错编译。

#[cfg(feature = "live")]
pub use sanctuary_live::ingest::*;

/// 未启用 `live` 特性时的空推流服务启动函数。
#[cfg(not(feature = "live"))]
pub fn spawn_ingest_servers(_live: crate::live::LiveHub) {}
