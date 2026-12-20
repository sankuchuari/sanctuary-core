//! # 公网 IPv4 / IPv6 自动探测模块
//!
//! 无需任何外部 HTTP 依赖、绕过系统 HTTP 代理与 Clash/Mihomo Fake-IP DNS 劫持：
//! 1. **环境变量覆盖**（可选 `SANCTUARY_PUBLIC_IPV4` / `SANCTUARY_PUBLIC_IPV6`）；
//! 2. **本机路由表 UDP 探测**：连接公网数值 IPv4 / IPv6 地址读取操作系统选定的出站网卡 IP，
//!    可直接零发包识别公网 IPv6 与直连公网 IPv4；
//! 3. **RFC 5389 STUN Binding Request**：通过原生 UDP 向数值 IP STUN 服务器发包并解析
//!    `XOR-MAPPED-ADDRESS` / `MAPPED-ADDRESS`，穿透 NAT 获取公网映射 IPv4 / IPv6；
//! 4. **严格公网地址过滤**：剔除内网、回环、链路本地、CGNAT（`100.64.0.0/10`）、
//!    ULA（`fc00::/7`）以及代理软件 Fake-IP（`198.18.0.0/15`、`2001:2::/48`）。

use serde::{Deserialize, Serialize};
use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::net::UdpSocket;

const STUN_MAGIC_COOKIE: u32 = 0x2112_A442;
const STUN_BINDING_REQUEST: u16 = 0x0001;
const STUN_BINDING_SUCCESS: u16 = 0x0101;
const STUN_ATTR_MAPPED_ADDRESS: u16 = 0x0001;
const STUN_ATTR_XOR_MAPPED_ADDRESS: u16 = 0x0020;

/// 默认 IPv4 STUN 数值端点（不走 DNS，避免 Clash Fake-IP 污染）。
const DEFAULT_STUN_V4: &[&str] = &[
    "74.125.250.129:19302",
    "142.250.21.127:19302",
    "162.159.207.0:3478",
];

/// 默认 IPv6 STUN 数值端点（不走 DNS，避免 Clash Fake-IP 污染）。
const DEFAULT_STUN_V6: &[&str] = &[
    "[2001:4860:4864:5::81]:19302",
    "[2606:4700:f1::1]:3478",
];

/// 探测到的本机公网地址快照。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicNetInfo {
    /// 探测到的公网 IPv4 地址（若处于纯内网/无公网映射则为 `None`）。
    pub ipv4: Option<String>,
    /// 探测到的公网 IPv6 地址（全球单播 `2000::/3`）。
    pub ipv6: Option<String>,
    /// 最近一次探测完成的 Unix 时间戳（秒）。
    pub detected_at: i64,
}

impl PublicNetInfo {
    /// 以 `Vec<IpAddr>` 形式返回已探测到的合法公网 IPv4/IPv6 列表（IPv6 与 IPv4 均保留）。
    pub fn public_ips(&self) -> Vec<IpAddr> {
        let mut out = Vec::with_capacity(2);
        if let Some(ref s) = self.ipv6 {
            if let Ok(v6) = s.parse::<Ipv6Addr>() {
                if is_public_ipv6(v6) {
                    out.push(IpAddr::V6(v6));
                }
            }
        }
        if let Some(ref s) = self.ipv4 {
            if let Ok(v4) = s.parse::<Ipv4Addr>() {
                if is_public_ipv4(v4) {
                    out.push(IpAddr::V4(v4));
                }
            }
        }
        out
    }

    /// 返回简洁的可读摘要（如 `IPv4: 1.2.3.4 | IPv6: 2409:...`）。
    pub fn summary(&self) -> String {
        let v4 = self.ipv4.as_deref().unwrap_or("无");
        let v6 = self.ipv6.as_deref().unwrap_or("无");
        format!("IPv4: {} / IPv6: {}", v4, v6)
    }
}

/// 判断 IPv4 地址是否为可公网路由的单播地址（排除 RFC1918、CGNAT、Fake-IP 等）。
pub fn is_public_ipv4(v4: Ipv4Addr) -> bool {
    let o = v4.octets();
    if v4.is_private()
        || v4.is_loopback()
        || v4.is_link_local()
        || v4.is_broadcast()
        || v4.is_multicast()
        || v4.is_unspecified()
    {
        return false;
    }
    // 0.0.0.0/8
    if o[0] == 0 {
        return false;
    }
    // 100.64.0.0/10 (CGNAT)
    if o[0] == 100 && (64..=127).contains(&o[1]) {
        return false;
    }
    // 198.18.0.0/15 (RFC 2544 / Clash Fake-IP)
    if o[0] == 198 && (o[1] == 18 || o[1] == 19) {
        return false;
    }
    // RFC 5737 TEST-NET-1 / 2 / 3
    if (o[0] == 192 && o[1] == 0 && o[2] == 2)
        || (o[0] == 198 && o[1] == 51 && o[2] == 100)
        || (o[0] == 203 && o[1] == 0 && o[2] == 113)
    {
        return false;
    }
    // 240.0.0.0/4 (Reserved)
    if o[0] >= 240 {
        return false;
    }
    true
}

/// 判断 IPv6 地址是否为可公网路由的全球单播地址（排除回环、链路本地、ULA、Fake-IP、文档段）。
pub fn is_public_ipv6(v6: Ipv6Addr) -> bool {
    if v6.is_loopback() || v6.is_unspecified() || v6.is_multicast() || v6.to_ipv4_mapped().is_some()
    {
        return false;
    }
    let s = v6.segments();
    // 仅放行 Global Unicast 2000::/3（自动排除 fe80::/10、fc00::/7 等）
    if (s[0] & 0xe000) != 0x2000 {
        return false;
    }
    // 2001:2::/48 (RFC 5180 / Clash IPv6 Fake-IP)
    if s[0] == 0x2001 && s[1] == 0x0002 && s[2] == 0x0000 {
        return false;
    }
    // 2001:db8::/32 (Documentation)
    if s[0] == 0x2001 && s[1] == 0x0db8 {
        return false;
    }
    true
}

/// 构造 20 字节 RFC 5389 STUN Binding Request 报文。
pub fn build_stun_binding_request(tx_id: [u8; 12]) -> [u8; 20] {
    let mut buf = [0u8; 20];
    buf[0..2].copy_from_slice(&STUN_BINDING_REQUEST.to_be_bytes());
    buf[2..4].copy_from_slice(&0u16.to_be_bytes());
    buf[4..8].copy_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
    buf[8..20].copy_from_slice(&tx_id);
    buf
}

/// 解析 RFC 5389 STUN Binding Success Response，优先读取 `XOR-MAPPED-ADDRESS`，其次 `MAPPED-ADDRESS`。
pub fn parse_stun_binding_response(packet: &[u8], expected_tx_id: &[u8; 12]) -> Option<IpAddr> {
    if packet.len() < 20 {
        return None;
    }
    let msg_type = u16::from_be_bytes([packet[0], packet[1]]);
    let msg_len = u16::from_be_bytes([packet[2], packet[3]]) as usize;
    let cookie = u32::from_be_bytes([packet[4], packet[5], packet[6], packet[7]]);
    if msg_type != STUN_BINDING_SUCCESS
        || cookie != STUN_MAGIC_COOKIE
        || &packet[8..20] != expected_tx_id
    {
        return None;
    }
    let end = (20 + msg_len).min(packet.len());
    let mut pos = 20usize;
    let mut fallback_mapped: Option<IpAddr> = None;

    while pos + 4 <= end {
        let attr_type = u16::from_be_bytes([packet[pos], packet[pos + 1]]);
        let attr_len = u16::from_be_bytes([packet[pos + 2], packet[pos + 3]]) as usize;
        pos += 4;
        if pos + attr_len > end {
            break;
        }
        let val = &packet[pos..pos + attr_len];
        if attr_type == STUN_ATTR_XOR_MAPPED_ADDRESS && val.len() >= 8 {
            let family = val[1];
            if family == 0x01 && val.len() >= 8 {
                let raw = u32::from_be_bytes([val[4], val[5], val[6], val[7]]);
                let ip = Ipv4Addr::from(raw ^ STUN_MAGIC_COOKIE);
                return Some(IpAddr::V4(ip));
            } else if family == 0x02 && val.len() >= 20 {
                let mut mask = [0u8; 16];
                mask[0..4].copy_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
                mask[4..16].copy_from_slice(expected_tx_id);
                let mut octets = [0u8; 16];
                for i in 0..16 {
                    octets[i] = val[4 + i] ^ mask[i];
                }
                return Some(IpAddr::V6(Ipv6Addr::from(octets)));
            }
        } else if attr_type == STUN_ATTR_MAPPED_ADDRESS && val.len() >= 8 && fallback_mapped.is_none()
        {
            let family = val[1];
            if family == 0x01 && val.len() >= 8 {
                fallback_mapped = Some(IpAddr::V4(Ipv4Addr::new(val[4], val[5], val[6], val[7])));
            } else if family == 0x02 && val.len() >= 20 {
                let mut octets = [0u8; 16];
                octets.copy_from_slice(&val[4..20]);
                fallback_mapped = Some(IpAddr::V6(Ipv6Addr::from(octets)));
            }
        }
        let padded = (attr_len + 3) & !3;
        pos = pos.saturating_add(padded);
    }

    fallback_mapped
}

fn make_tx_id(salt: u32) -> [u8; 12] {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let mut tx = [0u8; 12];
    tx[0..8].copy_from_slice(&(nanos as u64).to_be_bytes());
    tx[8..12].copy_from_slice(&salt.to_be_bytes());
    tx
}

async fn probe_local_route_ipv4() -> Option<Ipv4Addr> {
    for target in ["223.5.5.5:53", "1.1.1.1:53"] {
        let Ok(sock) = UdpSocket::bind("0.0.0.0:0").await else {
            continue;
        };
        if sock.connect(target).await.is_ok() {
            if let Ok(SocketAddr::V4(addr)) = sock.local_addr() {
                if is_public_ipv4(*addr.ip()) {
                    return Some(*addr.ip());
                }
            }
        }
    }
    None
}

async fn probe_local_route_ipv6() -> Option<Ipv6Addr> {
    for target in ["[2400:3200::1]:53", "[2606:4700:4700::1111]:53"] {
        let Ok(sock) = UdpSocket::bind("[::]:0").await else {
            continue;
        };
        if sock.connect(target).await.is_ok() {
            if let Ok(SocketAddr::V6(addr)) = sock.local_addr() {
                if is_public_ipv6(*addr.ip()) {
                    return Some(*addr.ip());
                }
            }
        }
    }
    None
}

async fn stun_probe_once(bind_addr: &str, target: SocketAddr, salt: u32) -> Option<IpAddr> {
    let sock = UdpSocket::bind(bind_addr).await.ok()?;
    let tx_id = make_tx_id(salt);
    let req = build_stun_binding_request(tx_id);
    sock.send_to(&req, target).await.ok()?;
    let mut buf = [0u8; 512];
    let (n, _) = tokio::time::timeout(Duration::from_millis(900), sock.recv_from(&mut buf))
        .await
        .ok()?
        .ok()?;
    parse_stun_binding_response(&buf[..n], &tx_id)
}

fn collect_stun_targets(want_v6: bool) -> Vec<SocketAddr> {
    let mut out = Vec::new();
    if let Ok(env_val) = std::env::var("SANCTUARY_STUN_SERVERS") {
        for raw in env_val.split(',') {
            let item = raw.trim();
            if item.is_empty() {
                continue;
            }
            if let Ok(addr) = item.parse::<SocketAddr>() {
                if addr.is_ipv6() == want_v6 {
                    out.push(addr);
                }
            }
        }
    }
    let defaults = if want_v6 {
        DEFAULT_STUN_V6
    } else {
        DEFAULT_STUN_V4
    };
    for raw in defaults {
        if let Ok(addr) = raw.parse::<SocketAddr>() {
            if !out.contains(&addr) {
                out.push(addr);
            }
        }
    }
    out
}

/// 扫描本机物理网卡（跳过 utun/tun/awdl/llw/lo 等虚拟或代理网卡）中的公网 IPv4 / IPv6，
/// 避免 Clash/Mihomo TUN 劫持默认路由时漏检本机真实公网 IPv6。
fn probe_interface_public_ips() -> (Option<Ipv4Addr>, Option<Ipv6Addr>) {
    let mut found_v4: Option<Ipv4Addr> = None;
    let mut found_v6: Option<Ipv6Addr> = None;

    #[cfg(not(windows))]
    let output = std::process::Command::new("ifconfig").output().ok();
    #[cfg(windows)]
    let output = std::process::Command::new("ipconfig").output().ok();

    let Some(out) = output else {
        return (None, None);
    };
    let text = String::from_utf8_lossy(&out.stdout);

    #[cfg(not(windows))]
    {
        let mut cur_iface = String::new();
        for line in text.lines() {
            if !line.starts_with(char::is_whitespace) && !line.trim().is_empty() {
                cur_iface = line.split(':').next().unwrap_or("").trim().to_ascii_lowercase();
                continue;
            }
            if cur_iface.starts_with("utun")
                || cur_iface.starts_with("tun")
                || cur_iface.starts_with("tap")
                || cur_iface.starts_with("wg")
                || cur_iface.starts_with("tailscale")
                || cur_iface.starts_with("awdl")
                || cur_iface.starts_with("llw")
                || cur_iface.starts_with("gif")
                || cur_iface.starts_with("stf")
                || cur_iface.starts_with("anpi")
                || cur_iface.starts_with("bridge")
                || cur_iface == "lo"
                || cur_iface == "lo0"
            {
                continue;
            }
            let trimmed = line.trim();
            if found_v4.is_none() && trimmed.starts_with("inet ") {
                if let Some(tok) = trimmed.split_whitespace().nth(1) {
                    let ip_s = tok.split('/').next().unwrap_or(tok);
                    if let Ok(v4) = ip_s.parse::<Ipv4Addr>() {
                        if is_public_ipv4(v4) {
                            found_v4 = Some(v4);
                        }
                    }
                }
            } else if found_v6.is_none()
                && trimmed.starts_with("inet6 ")
                && !trimmed.contains("deprecated")
            {
                if let Some(tok) = trimmed.split_whitespace().nth(1) {
                    let ip_s = tok.split('%').next().unwrap_or(tok);
                    let ip_s = ip_s.split('/').next().unwrap_or(ip_s);
                    if let Ok(v6) = ip_s.parse::<Ipv6Addr>() {
                        if is_public_ipv6(v6) {
                            found_v6 = Some(v6);
                        }
                    }
                }
            }
        }
    }

    #[cfg(windows)]
    {
        for line in text.lines() {
            let Some((_, right)) = line.split_once(':') else {
                continue;
            };
            let candidate = right
                .trim()
                .split('(')
                .next()
                .unwrap_or("")
                .split('%')
                .next()
                .unwrap_or("")
                .trim();
            if found_v4.is_none() {
                if let Ok(v4) = candidate.parse::<Ipv4Addr>() {
                    if is_public_ipv4(v4) {
                        found_v4 = Some(v4);
                    }
                }
            }
            if found_v6.is_none() {
                if let Ok(v6) = candidate.parse::<Ipv6Addr>() {
                    if is_public_ipv6(v6) {
                        found_v6 = Some(v6);
                    }
                }
            }
        }
    }

    (found_v4, found_v6)
}

async fn stun_probe_concurrent(bind_addr: &str, targets: Vec<SocketAddr>, salt_base: u32) -> Option<IpAddr> {
    let mut set = tokio::task::JoinSet::new();
    for (idx, target) in targets.into_iter().enumerate() {
        let bind = bind_addr.to_string();
        set.spawn(async move { stun_probe_once(&bind, target, salt_base + idx as u32).await });
    }
    while let Some(res) = set.join_next().await {
        if let Ok(Some(ip)) = res {
            match ip {
                IpAddr::V4(v4) if is_public_ipv4(v4) => {
                    set.abort_all();
                    return Some(IpAddr::V4(v4));
                }
                IpAddr::V6(v6) if is_public_ipv6(v6) => {
                    set.abort_all();
                    return Some(IpAddr::V6(v6));
                }
                _ => {}
            }
        }
    }
    None
}

async fn detect_ipv4(override_env: &str, iface_v4: Option<Ipv4Addr>) -> Option<String> {
    if let Ok(raw) = std::env::var(override_env) {
        if let Ok(v4) = raw.trim().parse::<Ipv4Addr>() {
            if is_public_ipv4(v4) {
                return Some(v4.to_string());
            }
        }
    }
    if let Some(v4) = probe_local_route_ipv4().await.or(iface_v4) {
        return Some(v4.to_string());
    }
    if let Some(IpAddr::V4(v4)) =
        stun_probe_concurrent("0.0.0.0:0", collect_stun_targets(false), 0xA400).await
    {
        return Some(v4.to_string());
    }
    None
}

async fn detect_ipv6(override_env: &str, iface_v6: Option<Ipv6Addr>) -> Option<String> {
    if let Ok(raw) = std::env::var(override_env) {
        if let Ok(v6) = raw.trim().parse::<Ipv6Addr>() {
            if is_public_ipv6(v6) {
                return Some(v6.to_string());
            }
        }
    }
    if let Some(v6) = probe_local_route_ipv6().await.or(iface_v6) {
        return Some(v6.to_string());
    }
    if let Some(IpAddr::V6(v6)) =
        stun_probe_concurrent("[::]:0", collect_stun_targets(true), 0xB600).await
    {
        return Some(v6.to_string());
    }
    None
}

/// 并发自动探测本机的公网 IPv4 与公网 IPv6 地址（总耗时通常 < 1.2s）。
pub async fn detect_public_net(v4_override_env: &str, v6_override_env: &str) -> PublicNetInfo {
    let (iface_v4, iface_v6) = tokio::task::spawn_blocking(probe_interface_public_ips)
        .await
        .unwrap_or((None, None));
    let (ipv4, ipv6) = tokio::join!(
        detect_ipv4(v4_override_env, iface_v4),
        detect_ipv6(v6_override_env, iface_v6)
    );
    let detected_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    PublicNetInfo {
        ipv4,
        ipv6,
        detected_at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_ip_filters_reject_private_cgnat_and_clash_fake_ips() {
        assert!(is_public_ipv4("179.255.157.69".parse().unwrap()));
        assert!(is_public_ipv4("1.1.1.1".parse().unwrap()));
        assert!(!is_public_ipv4("192.168.1.10".parse().unwrap()));
        assert!(!is_public_ipv4("10.0.0.1".parse().unwrap()));
        assert!(!is_public_ipv4("172.20.10.6".parse().unwrap()));
        assert!(!is_public_ipv4("100.64.1.5".parse().unwrap()));
        assert!(!is_public_ipv4("198.18.6.3".parse().unwrap()));
        assert!(!is_public_ipv4("198.19.0.1".parse().unwrap()));
        assert!(!is_public_ipv4("127.0.0.1".parse().unwrap()));

        assert!(is_public_ipv6(
            "2409:8907:1d3c:383:149e:15b:16ce:7531".parse().unwrap()
        ));
        assert!(!is_public_ipv6("fe80::1".parse().unwrap()));
        assert!(!is_public_ipv6("fc00::1".parse().unwrap()));
        assert!(!is_public_ipv6("fd12:3456::1".parse().unwrap()));
        assert!(!is_public_ipv6("2001:2::144".parse().unwrap()));
        assert!(!is_public_ipv6("2001:db8::1".parse().unwrap()));
        assert!(!is_public_ipv6("::1".parse().unwrap()));
    }

    #[test]
    fn parses_stun_xor_mapped_ipv4_and_ipv6_responses() {
        let tx_id = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
        // IPv4: 203.0.113.5 XOR 0x2112A442
        let v4_raw = u32::from(Ipv4Addr::new(179, 255, 157, 69)) ^ STUN_MAGIC_COOKIE;
        let mut pkt_v4 = Vec::new();
        pkt_v4.extend_from_slice(&STUN_BINDING_SUCCESS.to_be_bytes());
        pkt_v4.extend_from_slice(&12u16.to_be_bytes());
        pkt_v4.extend_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
        pkt_v4.extend_from_slice(&tx_id);
        pkt_v4.extend_from_slice(&STUN_ATTR_XOR_MAPPED_ADDRESS.to_be_bytes());
        pkt_v4.extend_from_slice(&8u16.to_be_bytes());
        pkt_v4.extend_from_slice(&[0x00, 0x01, 0x12, 0x34]);
        pkt_v4.extend_from_slice(&v4_raw.to_be_bytes());
        assert_eq!(
            parse_stun_binding_response(&pkt_v4, &tx_id),
            Some(IpAddr::V4(Ipv4Addr::new(179, 255, 157, 69)))
        );

        // IPv6: 2409:8907::1
        let target_v6: Ipv6Addr = "2409:8907::1".parse().unwrap();
        let mut mask = [0u8; 16];
        mask[0..4].copy_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
        mask[4..16].copy_from_slice(&tx_id);
        let mut xored = [0u8; 16];
        for i in 0..16 {
            xored[i] = target_v6.octets()[i] ^ mask[i];
        }
        let mut pkt_v6 = Vec::new();
        pkt_v6.extend_from_slice(&STUN_BINDING_SUCCESS.to_be_bytes());
        pkt_v6.extend_from_slice(&24u16.to_be_bytes());
        pkt_v6.extend_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
        pkt_v6.extend_from_slice(&tx_id);
        pkt_v6.extend_from_slice(&STUN_ATTR_XOR_MAPPED_ADDRESS.to_be_bytes());
        pkt_v6.extend_from_slice(&20u16.to_be_bytes());
        pkt_v6.extend_from_slice(&[0x00, 0x02, 0x12, 0x34]);
        pkt_v6.extend_from_slice(&xored);
        assert_eq!(
            parse_stun_binding_response(&pkt_v6, &tx_id),
            Some(IpAddr::V6(target_v6))
        );
    }
}
