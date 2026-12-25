//! # 公网 IPv4 / IPv6 自动探测与外界 Ping 可达性校验模块
//!
//! 无需任何外部 HTTP crate、绕过 Clash/Mihomo Fake-IP DNS 劫持：
//! 1. **环境变量覆盖**（可选 `SANCTUARY_PUBLIC_IPV4` / `SANCTUARY_PUBLIC_IPV6`）；
//! 2. **本机路由表 + 物理网卡扫描 + RFC 5389 STUN**：收集候选公网 IPv4 / IPv6，
//!    自动排除内网、回环、链路本地、CGNAT（`100.64.0.0/10`）、ULA（`fc00::/7`）
//!    及代理 Fake-IP（`198.18.0.0/15`、`2001:2::/48`）；
//! 3. **严格外界 Ping 可达性校验（Fail-Closed）**：并发调用 Globalping 与 Check-Host
//!    公网探针从互联网实际 Ping 候选地址；**只有确认外界能 Ping 通的 IP 才会被采纳**，
//!    从而自动过滤移动网络运营商分配但入站不可达的公网 IPv6 与防火墙拦截地址。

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
const DEFAULT_STUN_V6: &[&str] = &["[2001:4860:4864:5::81]:19302", "[2606:4700:f1::1]:3478"];

/// 外界 Ping 探针的阶段性判定结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExternalPingVerdict {
    /// 至少一个公网探针收到了目标 IP 的 ICMP Echo Reply。
    Reachable,
    /// 探针全部执行完毕但无任何回包（100% 丢包 / 超时 / 防火墙拦截）。
    Unreachable,
    /// 探针仍在执行中，需继续轮询。
    Pending,
}

/// 探测到的本机公网地址快照（仅包含已通过外界 Ping 可达性校验的地址）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicNetInfo {
    /// 探测到且外界可 Ping 通的公网 IPv4 地址。
    pub ipv4: Option<String>,
    /// 探测到且外界可 Ping 通的公网 IPv6 地址（全球单播 `2000::/3`）。
    pub ipv6: Option<String>,
    /// 最近一次探测完成的 Unix 时间戳（秒）。
    pub detected_at: i64,
}

impl PublicNetInfo {
    /// 以 `Vec<IpAddr>` 形式返回已通过校验的公网 IPv6/IPv4 列表。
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

    /// 返回简洁的可读摘要（如 `IPv4: 1.2.3.4 / IPv6: 2409:...`）。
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
    if o[0] == 0 {
        return false;
    }
    if o[0] == 100 && (64..=127).contains(&o[1]) {
        return false;
    }
    if o[0] == 198 && (o[1] == 18 || o[1] == 19) {
        return false;
    }
    if (o[0] == 192 && o[1] == 0 && o[2] == 2)
        || (o[0] == 198 && o[1] == 51 && o[2] == 100)
        || (o[0] == 203 && o[1] == 0 && o[2] == 113)
    {
        return false;
    }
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
    if (s[0] & 0xe000) != 0x2000 {
        return false;
    }
    if s[0] == 0x2001 && s[1] == 0x0002 && s[2] == 0x0000 {
        return false;
    }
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
        } else if attr_type == STUN_ATTR_MAPPED_ADDRESS
            && val.len() >= 8
            && fallback_mapped.is_none()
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

/// 解析 Globalping `GET /v1/measurements/<id>` 响应，判断目标 IP 是否可被外界 Ping 通。
pub fn parse_globalping_ping_result(raw_json: &str) -> ExternalPingVerdict {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw_json) else {
        return ExternalPingVerdict::Unreachable;
    };
    if let Some(results) = val.get("results").and_then(|r| r.as_array()) {
        for item in results {
            let rcv = item
                .get("result")
                .and_then(|r| r.get("stats"))
                .and_then(|s| s.get("rcv"))
                .and_then(|n| n.as_u64())
                .unwrap_or(0);
            if rcv > 0 {
                return ExternalPingVerdict::Reachable;
            }
        }
    }
    let status = val.get("status").and_then(|s| s.as_str()).unwrap_or("");
    if status == "in-progress" {
        ExternalPingVerdict::Pending
    } else {
        ExternalPingVerdict::Unreachable
    }
}

/// 解析 Check-Host `GET /check-result/<request_id>` 响应，判断目标 IP 是否可被外界 Ping 通。
pub fn parse_check_host_ping_result(raw_json: &str) -> ExternalPingVerdict {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw_json) else {
        return ExternalPingVerdict::Unreachable;
    };
    let Some(map) = val.as_object() else {
        return ExternalPingVerdict::Unreachable;
    };
    if map.is_empty() {
        return ExternalPingVerdict::Unreachable;
    }
    let mut any_pending = false;
    for node_val in map.values() {
        if node_val.is_null() {
            any_pending = true;
            continue;
        }
        if let Some(outer_arr) = node_val.as_array() {
            for group in outer_arr {
                if let Some(pings) = group.as_array() {
                    for ping in pings {
                        if ping
                            .as_array()
                            .and_then(|a| a.first())
                            .and_then(|s| s.as_str())
                            == Some("OK")
                        {
                            return ExternalPingVerdict::Reachable;
                        }
                    }
                }
            }
        }
    }
    if any_pending {
        ExternalPingVerdict::Pending
    } else {
        ExternalPingVerdict::Unreachable
    }
}

async fn curl_http_request(
    method: &str,
    url: &str,
    body: Option<&str>,
    accept_json: bool,
) -> Option<String> {
    let mut cmd = crate::core::new_background_tokio_command("curl");
    cmd.args(["-sS", "--connect-timeout", "3", "--max-time", "5"]);
    if accept_json {
        cmd.args(["-H", "Accept: application/json"]);
    }
    if method == "POST" {
        cmd.args(["-X", "POST", "-H", "Content-Type: application/json"]);
        if let Some(b) = body {
            cmd.args(["-d", b]);
        }
    }
    cmd.arg(url);
    let out = tokio::time::timeout(Duration::from_secs(6), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() || out.stdout.is_empty() {
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

async fn external_ping_via_globalping(ip: IpAddr) -> Option<bool> {
    let ip_ver = if ip.is_ipv6() { 6 } else { 4 };
    let payload = serde_json::json!({
        "type": "ping",
        "target": ip.to_string(),
        "limit": 2,
        "measurementOptions": {
            "packets": 2,
            "ipVersion": ip_ver
        }
    })
    .to_string();

    let create_resp = curl_http_request(
        "POST",
        "https://api.globalping.io/v1/measurements",
        Some(&payload),
        true,
    )
    .await?;
    let id = serde_json::from_str::<serde_json::Value>(&create_resp)
        .ok()?
        .get("id")?
        .as_str()?
        .trim()
        .to_string();
    if id.is_empty() {
        return None;
    }

    let poll_url = format!("https://api.globalping.io/v1/measurements/{}", id);
    for _ in 0..10 {
        tokio::time::sleep(Duration::from_millis(550)).await;
        let Some(resp) = curl_http_request("GET", &poll_url, None, true).await else {
            continue;
        };
        match parse_globalping_ping_result(&resp) {
            ExternalPingVerdict::Reachable => return Some(true),
            ExternalPingVerdict::Unreachable => return Some(false),
            ExternalPingVerdict::Pending => continue,
        }
    }
    Some(false)
}

async fn external_ping_via_check_host(ip: IpAddr) -> Option<bool> {
    let url = format!("https://check-host.net/check-ping?host={}&max_nodes=3", ip);
    let init_resp = curl_http_request("GET", &url, None, true).await?;
    let req_id = serde_json::from_str::<serde_json::Value>(&init_resp)
        .ok()?
        .get("request_id")?
        .as_str()?
        .trim()
        .to_string();
    if req_id.is_empty() {
        return None;
    }

    let poll_url = format!("https://check-host.net/check-result/{}", req_id);
    for _ in 0..9 {
        tokio::time::sleep(Duration::from_millis(650)).await;
        let Some(resp) = curl_http_request("GET", &poll_url, None, true).await else {
            continue;
        };
        match parse_check_host_ping_result(&resp) {
            ExternalPingVerdict::Reachable => return Some(true),
            ExternalPingVerdict::Unreachable => return Some(false),
            ExternalPingVerdict::Pending => continue,
        }
    }
    Some(false)
}

/// 通过公网第三方 Ping 探针（Globalping + Check-Host 并发校验）验证候选 IP 是否可被外界 Ping 通。
///
/// 采用 **Fail-Closed** 策略：
/// - 只要任一公网探针确认收到 ICMP 回包，立即返回 `true`；
/// - 若所有探针均超时/100% 丢包或无法确认可达，返回 `false`（丢弃该 IP，避免把不可达的运营商 IPv6 暴露为直连地址）。
pub async fn verify_external_ping_reachable(ip: IpAddr) -> bool {
    if std::env::var("SANCTUARY_SKIP_EXTERNAL_PING")
        .ok()
        .is_some_and(|v| matches!(v.trim(), "1" | "true" | "TRUE"))
    {
        return true;
    }

    let mut set = tokio::task::JoinSet::new();
    set.spawn(async move { external_ping_via_globalping(ip).await });
    set.spawn(async move { external_ping_via_check_host(ip).await });

    while let Some(res) = set.join_next().await {
        if let Ok(Some(true)) = res {
            set.abort_all();
            return true;
        }
    }
    false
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

/// 扫描本机物理网卡（跳过 utun/tun/awdl/llw/lo 等虚拟或代理网卡）中的候选公网 IPv4 / IPv6。
fn probe_interface_public_ips() -> (Option<Ipv4Addr>, Option<Ipv6Addr>) {
    let mut found_v4: Option<Ipv4Addr> = None;
    let mut found_v6: Option<Ipv6Addr> = None;

    #[cfg(not(windows))]
    let output = crate::core::new_background_command("ifconfig")
        .output()
        .ok();
    #[cfg(windows)]
    let output = crate::core::new_background_command("ipconfig")
        .output()
        .ok();

    let Some(out) = output else {
        return (None, None);
    };
    let text = String::from_utf8_lossy(&out.stdout);

    #[cfg(not(windows))]
    {
        let mut cur_iface = String::new();
        for line in text.lines() {
            if !line.starts_with(char::is_whitespace) && !line.trim().is_empty() {
                cur_iface = line
                    .split(':')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase();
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

async fn stun_probe_concurrent(
    bind_addr: &str,
    targets: Vec<SocketAddr>,
    salt_base: u32,
) -> Option<IpAddr> {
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
    let candidate = if let Some(v4) = probe_local_route_ipv4().await.or(iface_v4) {
        Some(v4)
    } else if let Some(IpAddr::V4(v4)) =
        stun_probe_concurrent("0.0.0.0:0", collect_stun_targets(false), 0xA400).await
    {
        Some(v4)
    } else {
        None
    };

    let v4 = candidate?;
    if verify_external_ping_reachable(IpAddr::V4(v4)).await {
        crate::logger::info(format!(
            "[NetProbe] 公网 IPv4 {} 外界 Ping 可达，已启用",
            v4
        ));
        Some(v4.to_string())
    } else {
        crate::logger::warn(format!(
            "[NetProbe] 候选公网 IPv4 {} 外界 Ping 不可达，已丢弃（不用于直连）",
            v4
        ));
        None
    }
}

async fn detect_ipv6(override_env: &str, iface_v6: Option<Ipv6Addr>) -> Option<String> {
    if let Ok(raw) = std::env::var(override_env) {
        if let Ok(v6) = raw.trim().parse::<Ipv6Addr>() {
            if is_public_ipv6(v6) {
                return Some(v6.to_string());
            }
        }
    }
    let candidate = if let Some(v6) = probe_local_route_ipv6().await.or(iface_v6) {
        Some(v6)
    } else if let Some(IpAddr::V6(v6)) =
        stun_probe_concurrent("[::]:0", collect_stun_targets(true), 0xB600).await
    {
        Some(v6)
    } else {
        None
    };

    let v6 = candidate?;
    if verify_external_ping_reachable(IpAddr::V6(v6)).await {
        crate::logger::info(format!(
            "[NetProbe] 公网 IPv6 {} 外界 Ping 可达，已启用",
            v6
        ));
        Some(v6.to_string())
    } else {
        crate::logger::warn(format!(
            "[NetProbe] 候选公网 IPv6 {} 外界 Ping 不可达（运营商/防火墙拦截入站），已丢弃",
            v6
        ));
        None
    }
}

/// 并发自动探测本机的公网 IPv4 与公网 IPv6 地址，并严格通过外界 Ping 可达性校验。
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

    #[test]
    fn parses_globalping_reachable_unreachable_and_pending_states() {
        let ok_json = r#"{"status":"finished","results":[{"result":{"stats":{"total":2,"rcv":2,"loss":0}}}]}"#;
        assert_eq!(
            parse_globalping_ping_result(ok_json),
            ExternalPingVerdict::Reachable
        );

        let fail_json = r#"{"status":"finished","results":[{"result":{"stats":{"total":2,"rcv":0,"loss":100}}}]}"#;
        assert_eq!(
            parse_globalping_ping_result(fail_json),
            ExternalPingVerdict::Unreachable
        );

        let pending_json = r#"{"status":"in-progress","results":[]}"#;
        assert_eq!(
            parse_globalping_ping_result(pending_json),
            ExternalPingVerdict::Pending
        );

        assert_eq!(
            parse_globalping_ping_result("not-json"),
            ExternalPingVerdict::Unreachable
        );
    }

    #[test]
    fn parses_check_host_reachable_unreachable_and_pending_states() {
        let ok_json = r#"{"us1.node.check-host.net":[[["TIMEOUT",3.0],["OK",0.044,"1.2.3.4"]]],"ch1.node.check-host.net":null}"#;
        assert_eq!(
            parse_check_host_ping_result(ok_json),
            ExternalPingVerdict::Reachable
        );

        let fail_json = r#"{"us1.node.check-host.net":[[["TIMEOUT",3.0],["TIMEOUT",3.0]]],"ch1.node.check-host.net":[[["TIMEOUT",3.0]]]}"#;
        assert_eq!(
            parse_check_host_ping_result(fail_json),
            ExternalPingVerdict::Unreachable
        );

        let pending_json =
            r#"{"us1.node.check-host.net":[[["TIMEOUT",3.0]]],"pt1.node.check-host.net":null}"#;
        assert_eq!(
            parse_check_host_ping_result(pending_json),
            ExternalPingVerdict::Pending
        );

        assert_eq!(
            parse_check_host_ping_result("{}"),
            ExternalPingVerdict::Unreachable
        );
    }
}
