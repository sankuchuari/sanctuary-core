//! # 核心基础设施模块（`core`）
//!
//! 承载 Sanctuary Core 的全局配置、鉴权、日志与控制协议：
//! - [`config`]：`setting.json` 与 `owner_source/zone_setting.toml` 配置加载、保存与默认模板生成；
//! - [`auth`]：博主密钥鉴权与 Session 校验中间件；
//! - [`logger`]：分级日志收集、实时广播通道与 `log/YYYY-MM-DD-HH-MM-SS.log` 实时落盘；
//! - [`protocol`]：实时状态同步与指令封包编解码定义。

pub mod auth;
pub mod config;
pub mod logger;
pub mod protocol;
