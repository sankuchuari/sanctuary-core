//! # 网页渲染与样式组件包模块（`web`）
//!
//! 负责全站服务端渲染（SSR）、静态资源压缩以及可迁移 `.style` 样式组件包加载：
//! - [`page`]：公开页面、博主编辑页面与共享 HTML 组件；
//! - [`style_pack`]：`.style` 样式组件包（默认 `Material-Design-3.style`）清单解析、背景图与动效拼装（底层由独立 workspace crate `sanctuary-style` 提供）；
//! - [`minify`]：HTML / CSS / JS 轻量安全压缩器（重导出自 `sanctuary-style::minify`）。

pub use sanctuary_style::minify;

pub mod page;
pub mod runtime;
pub mod style_pack;
pub mod template_engine;
