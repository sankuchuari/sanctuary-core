//! # 原生桌面服务端应用模块（`app`）
//!
//! 提供跨平台原生 Material 3 服务端管理界面（基于 `eframe` / `egui`）：
//! - [`gui`]：实时日志查看与筛选、外观色调与日夜间切换、可视化配置编辑、关于与问题反馈；
//! - [`setup_wizard`]：8 步首次安装与配置引导向导（协议必读滑底、目录与快捷方式、核心参数与样式包、可选功能、同步凭据、社区防刷屏、使用说明与启动）。

pub mod cli;
#[cfg(feature = "gui")]
pub mod gui;
pub mod setup_wizard;
