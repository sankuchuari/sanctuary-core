//! # 第三方动态同步模块（`sync`）
//!
//! 提供可选的外部社交平台内容拉取与同步能力：
//! - [`x_sync`]：X（Twitter）API / RSS 动态定时拉取；
//! - [`qzone_sync`]：QQ 空间历史说说与媒体资源同步。

pub mod qzone_sync;
pub mod x_sync;
