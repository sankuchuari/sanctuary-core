//! # 网络与安全防护模块（`net`）
//!
//! 负责服务端访问频率控制与公网连通性探测：
//! - [`ddos`]：分片限流、请求分桶与异常流量临时封禁；
//! - [`net_probe`]：IPv4 / IPv6 公网地址探测（STUN + 外界可达性校验）。

pub mod ddos;
pub mod net_probe;
