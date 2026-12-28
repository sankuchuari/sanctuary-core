//! 宿主能力层（Host Capabilities）：`http-client`、`kv-state`、`content-sink`、`logger`。
//!
//! 所有外部 I/O 均在此层按插件权限、域名白名单、DNS 预解析 SSRF 防护与命名空间隔离统一收敛，
//! 供 `wasm_host`（Wasm Component）与本地测试/内置执行器复用。

use super::{
    ingest::ContentSink,
    registry::{IngestRegistry, PluginRuntime},
};
use sanctuary_plugin_sdk::{
    ContentSinkClient, HttpClient, HttpError, HttpHeader, HttpMethod, HttpRequest, HttpResponse,
    IngestReport, KvState, LogLevel, MomentBatch, PluginLogger,
    testing::{extract_http_host, is_domain_allowed, is_ssrf_host},
};
use sqlx::SqlitePool;
use std::collections::BTreeSet;
use std::net::IpAddr;

/// 单次插件 HTTP 响应体默认上限（4 MiB）。
pub const DEFAULT_HTTP_MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
/// 单次插件 HTTP 响应头解析缓冲上限（64 KiB），防止分块/流式响应耗尽内存。
const MAX_HTTP_HEADER_BYTES: usize = 64 * 1024;
/// 单次插件 HTTP stderr 日志捕获上限（16 KiB）。
const MAX_HTTP_STDERR_BYTES: u64 = 16 * 1024;
/// 单次插件 HTTP 请求默认超时（15 秒）与最大超时（30 秒）。
pub const DEFAULT_HTTP_TIMEOUT_MS: u32 = 15_000;
pub const MAX_HTTP_TIMEOUT_MS: u32 = 30_000;

/// 判断已解析的 IP 地址是否命中内网/环回/链路本地/CGNAT SSRF 防护。
pub fn is_ssrf_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_unspecified()
                || v4.is_documentation()
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0b1100_0000) == 64)
        }
        IpAddr::V6(v6) => {
            if let Some(mapped_v4) = v6.to_ipv4_mapped() {
                return is_ssrf_ip(IpAddr::V4(mapped_v4));
            }
            v6.is_loopback()
                || v6.is_unspecified()
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

/// 从 `http://` 或 `https://` URL 中解析 `(host, port)`。
pub fn extract_host_and_port(url: &str) -> Result<(String, u16), HttpError> {
    let default_port = if url.starts_with("https://") {
        443
    } else if url.starts_with("http://") {
        80
    } else {
        return Err(HttpError::InvalidUrl(url.to_string()));
    };
    let host = extract_http_host(url)?;
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or("");
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(authority);
    let port = if let Some(after_bracket) = host_port.strip_prefix('[') {
        let after = after_bracket
            .split_once(']')
            .map(|(_, tail)| tail)
            .unwrap_or("");
        if let Some(p_str) = after.strip_prefix(':') {
            p_str
                .parse::<u16>()
                .map_err(|_| HttpError::InvalidUrl(url.to_string()))?
        } else {
            default_port
        }
    } else if let Some((_, p_str)) = host_port.rsplit_once(':') {
        p_str
            .parse::<u16>()
            .map_err(|_| HttpError::InvalidUrl(url.to_string()))?
    } else {
        default_port
    };
    Ok((host, port))
}

/// 宿主受控 HTTP 客户端：强制域名白名单 + DNS 预解析全量 IP SSRF 防护 + 钉死解析 IP 防重绑定。
#[derive(Debug, Clone)]
pub struct HostHttpClient {
    allowed_domains: Vec<String>,
    max_response_bytes: usize,
}

impl HostHttpClient {
    pub fn new<I, S>(allowed_domains: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let normalized = allowed_domains
            .into_iter()
            .map(|d| d.into().trim().to_ascii_lowercase())
            .filter(|d| !d.is_empty())
            .collect();
        Self {
            allowed_domains: normalized,
            max_response_bytes: DEFAULT_HTTP_MAX_RESPONSE_BYTES,
        }
    }

    pub fn with_max_response_bytes(mut self, bytes: usize) -> Self {
        self.max_response_bytes = bytes;
        self
    }

    /// 静态校验 URL 协议、SSRF 主机名、域名白名单及请求头注入。
    pub fn validate_request_static(&self, req: &HttpRequest) -> Result<(String, u16), HttpError> {
        if req.url.contains('\r') || req.url.contains('\n') || req.url.contains('\0') {
            return Err(HttpError::InvalidUrl(req.url.clone()));
        }
        for h in &req.headers {
            if h.name.trim().is_empty()
                || h.name.contains('\r')
                || h.name.contains('\n')
                || h.name.contains(':')
                || h.value.contains('\r')
                || h.value.contains('\n')
            {
                return Err(HttpError::InvalidUrl(format!("非法请求头: {}", h.name)));
            }
        }
        let (host, port) = extract_host_and_port(&req.url)?;
        if is_ssrf_host(&host) {
            return Err(HttpError::SsrfBlocked(host));
        }
        if !is_domain_allowed(&host, &self.allowed_domains) {
            return Err(HttpError::DomainNotAllowed(host));
        }
        Ok((host, port))
    }

    /// 执行受控异步 HTTP 请求（预解析 DNS、全量检验 IP、通过 `--resolve` 钉死公网 IP 禁止重定向）。
    pub async fn send_async(&self, req: &HttpRequest) -> Result<HttpResponse, HttpError> {
        let (host, port) = self.validate_request_static(req)?;

        let addrs: Vec<IpAddr> = tokio::net::lookup_host((host.as_str(), port))
            .await
            .map_err(|e| HttpError::Network(format!("DNS 解析 {host} 失败: {e}")))?
            .map(|sa| sa.ip())
            .collect();
        if addrs.is_empty() {
            return Err(HttpError::Network(format!("DNS 未返回 {host} 的任何地址")));
        }
        for ip in &addrs {
            if is_ssrf_ip(*ip) {
                return Err(HttpError::SsrfBlocked(format!("{host} -> {ip}")));
            }
        }
        let pinned_ip = addrs[0];
        let resolve_arg = match pinned_ip {
            IpAddr::V4(v4) => format!("{host}:{port}:{v4}"),
            IpAddr::V6(v6) => format!("{host}:{port}:[{v6}]"),
        };

        let timeout_ms = req
            .timeout_ms
            .unwrap_or(DEFAULT_HTTP_TIMEOUT_MS)
            .clamp(500, MAX_HTTP_TIMEOUT_MS);
        let timeout_secs = timeout_ms.div_ceil(1000).to_string();
        let method_str = match req.method {
            HttpMethod::Get => "GET",
            HttpMethod::Post => "POST",
            HttpMethod::Put => "PUT",
            HttpMethod::Delete => "DELETE",
            HttpMethod::Head => "HEAD",
        };
        let max_bytes = self.max_response_bytes;
        let req_clone = req.clone();

        tokio::task::spawn_blocking(move || {
            use std::io::{Read, Write};
            let mut cmd = crate::core::new_background_command("curl");
            cmd.args([
                "-sS",
                "--proto",
                "=http,https",
                "--max-redirs",
                "0",
                "--max-time",
                &timeout_secs,
                "--max-filesize",
                &max_bytes.to_string(),
                "--resolve",
                &resolve_arg,
                "-X",
                method_str,
                "-i",
            ]);
            for h in &req_clone.headers {
                cmd.arg("-H").arg(format!("{}: {}", h.name.trim(), h.value));
            }
            if req_clone.body.is_some() {
                cmd.args(["--data-binary", "@-"]);
                cmd.stdin(std::process::Stdio::piped());
            } else {
                cmd.stdin(std::process::Stdio::null());
            }
            cmd.arg(&req_clone.url)
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped());

            let mut child = cmd
                .spawn()
                .map_err(|e| HttpError::Network(format!("启动 curl 失败: {e}")))?;

            if let Some(body) = &req_clone.body
                && let Some(mut stdin) = child.stdin.take()
            {
                stdin
                    .write_all(body)
                    .map_err(|e| HttpError::Network(format!("写入请求体失败: {e}")))?;
            }

            // 并发有界读取 stderr（防止管道写满死锁）
            let stderr_handle = child.stderr.take().map(|err_pipe| {
                std::thread::spawn(move || {
                    let mut buf = Vec::new();
                    let _ = err_pipe.take(MAX_HTTP_STDERR_BYTES).read_to_end(&mut buf);
                    buf
                })
            });

            // 有界读取 stdout，防止 chunked / 流式响应绕过 --max-filesize 引发 OOM
            let total_cap = max_bytes.saturating_add(MAX_HTTP_HEADER_BYTES);
            let stdout_buf = if let Some(out_pipe) = child.stdout.take() {
                read_bounded_stream(out_pipe, total_cap)
                    .map_err(|e| HttpError::Network(format!("读取 curl 响应流失败: {e}")))?
            } else {
                Vec::new()
            };
            if stdout_buf.len() > total_cap {
                let _ = child.kill();
                let _ = child.wait();
                if let Some(h) = stderr_handle {
                    let _ = h.join();
                }
                return Err(HttpError::ResponseTooLarge(max_bytes as u64));
            }

            let status = child
                .wait()
                .map_err(|e| HttpError::Network(format!("等待 curl 响应失败: {e}")))?;
            let stderr_buf = stderr_handle
                .and_then(|h| h.join().ok())
                .unwrap_or_default();
            parse_curl_output(status, stdout_buf, stderr_buf, max_bytes)
        })
        .await
        .map_err(|e| HttpError::Network(format!("HTTP 执行线程异常: {e}")))?
    }
}

/// 从流中最多读取 `max_bytes + 1` 字节；若返回长度大于 `max_bytes` 表示已超限。
fn read_bounded_stream<R: std::io::Read>(reader: R, max_bytes: usize) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut buf = Vec::new();
    let limit = (max_bytes as u64).saturating_add(1);
    reader.take(limit).read_to_end(&mut buf)?;
    Ok(buf)
}

fn parse_curl_output(
    status: std::process::ExitStatus,
    stdout: Vec<u8>,
    stderr_bytes: Vec<u8>,
    max_bytes: usize,
) -> Result<HttpResponse, HttpError> {
    if !status.success() {
        let code = status.code().unwrap_or(-1);
        let stderr = String::from_utf8_lossy(&stderr_bytes).trim().to_string();
        if code == 28 {
            return Err(HttpError::Timeout(stderr));
        }
        if code == 63 {
            return Err(HttpError::ResponseTooLarge(max_bytes as u64));
        }
        return Err(HttpError::Network(if stderr.is_empty() {
            format!("curl 退出码 {code}")
        } else {
            stderr
        }));
    }

    let raw = stdout;
    let sep = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|p| (p, 4usize))
        .or_else(|| {
            raw.windows(2)
                .position(|w| w == b"\n\n")
                .map(|p| (p, 2usize))
        });

    let (head_bytes, body) = match sep {
        Some((pos, len)) => (&raw[..pos], raw[pos + len..].to_vec()),
        None => (&[][..], raw),
    };
    if body.len() > max_bytes {
        return Err(HttpError::ResponseTooLarge(body.len() as u64));
    }

    let head_str = String::from_utf8_lossy(head_bytes);
    let mut lines = head_str.lines();
    let status = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(200);
    let mut headers = Vec::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.push(HttpHeader {
                name: k.trim().to_string(),
                value: v.trim().to_string(),
            });
        }
    }
    Ok(HttpResponse {
        status,
        headers,
        body,
    })
}

/// 宿主命名空间隔离键值存储（底层映射至 SQLite `plugin_kv`）。
#[derive(Clone)]
pub struct HostKvState {
    pool: SqlitePool,
    plugin_id: String,
}

impl HostKvState {
    pub fn new(pool: SqlitePool, plugin_id: impl Into<String>) -> Self {
        Self {
            pool,
            plugin_id: plugin_id.into(),
        }
    }

    pub async fn get_async(&self, key: &str) -> Result<Option<String>, String> {
        Ok(crate::content_db::get_plugin_kv(&self.pool, &self.plugin_id, key).await)
    }

    pub async fn set_async(&self, key: &str, value: &str) -> Result<(), String> {
        crate::content_db::set_plugin_kv(&self.pool, &self.plugin_id, key, value).await
    }

    pub async fn delete_async(&self, key: &str) -> Result<bool, String> {
        let existed = crate::content_db::get_plugin_kv(&self.pool, &self.plugin_id, key)
            .await
            .is_some();
        if existed {
            crate::content_db::delete_plugin_kv(&self.pool, &self.plugin_id, key).await?;
        }
        Ok(existed)
    }

    pub async fn list_keys_async(&self, prefix: Option<&str>) -> Result<Vec<String>, String> {
        let entries = crate::content_db::list_plugin_kv(&self.pool, &self.plugin_id).await;
        let keys = match prefix {
            Some(p) => entries
                .into_iter()
                .map(|(k, _)| k)
                .filter(|k| k.starts_with(p))
                .collect(),
            None => entries.into_iter().map(|(k, _)| k).collect(),
        };
        Ok(keys)
    }
}

/// 宿主统一内容入库能力（强制锁定 `source = plugin_id` 并校验 `IngestRegistry`）。
#[derive(Clone)]
pub struct HostContentSink {
    write_pool: SqlitePool,
    plugin_id: String,
    runtime: PluginRuntime,
    dry_run: bool,
}

impl HostContentSink {
    pub fn new(
        write_pool: SqlitePool,
        plugin_id: impl Into<String>,
        runtime: PluginRuntime,
        dry_run: bool,
    ) -> Self {
        Self {
            write_pool,
            plugin_id: plugin_id.into(),
            runtime,
            dry_run,
        }
    }

    pub async fn apply_moment_batch_async(
        &self,
        batch: MomentBatch,
    ) -> Result<IngestReport, String> {
        if self.dry_run {
            let upserts = batch
                .ops
                .iter()
                .filter(|op| matches!(op, sanctuary_plugin_sdk::MomentOp::Upsert(_)))
                .count();
            let deletes = batch.ops.len().saturating_sub(upserts);
            return Ok(IngestReport {
                inserted: upserts,
                updated: 0,
                deleted: deletes,
                circuit_breaker_triggered: false,
                message: Some(format!(
                    "[dry-run] 预览批次：{} 条写入，{} 条显式删除（未实际落库）",
                    upserts, deletes
                )),
            });
        }
        let mut ingest = IngestRegistry::new();
        let mut allowed = Vec::new();
        for kind in ["moment", "diary", "album"] {
            if self.runtime.can_ingest(&self.plugin_id, kind) {
                allowed.push(kind);
            }
        }
        ingest.register_types(&self.plugin_id, allowed);
        let sink = ContentSink::new(self.write_pool.clone());
        sink.apply_moment_batch(&self.plugin_id, &ingest, batch)
            .await
    }
}

/// 聚合后的单个插件宿主能力上下文（带运行时权限集合纵深防御）。
#[derive(Clone)]
pub struct PluginCapabilities {
    pub plugin_id: String,
    pub plugin_name: String,
    permissions: BTreeSet<String>,
    http: HostHttpClient,
    kv: HostKvState,
    sink: HostContentSink,
    handle: tokio::runtime::Handle,
}

impl PluginCapabilities {
    pub fn new(
        plugin_id: impl Into<String>,
        plugin_name: impl Into<String>,
        permissions: impl IntoIterator<Item = String>,
        allowed_domains: impl IntoIterator<Item = String>,
        write_pool: SqlitePool,
        runtime: PluginRuntime,
        dry_run: bool,
    ) -> Self {
        let plugin_id = plugin_id.into();
        let plugin_name = plugin_name.into();
        let perms = permissions
            .into_iter()
            .map(|p| p.trim().to_ascii_lowercase())
            .filter(|p| !p.is_empty())
            .collect();
        Self {
            http: HostHttpClient::new(allowed_domains),
            kv: HostKvState::new(write_pool.clone(), plugin_id.clone()),
            sink: HostContentSink::new(write_pool, plugin_id.clone(), runtime, dry_run),
            plugin_id,
            plugin_name,
            permissions: perms,
            handle: tokio::runtime::Handle::current(),
        }
    }

    pub fn has_permission(&self, cap: &str) -> bool {
        self.permissions.contains(&cap.trim().to_ascii_lowercase())
    }

    /// 安全地同步阻塞等待异步能力调用：无论当前线程位于 `spawn_blocking`、
    /// 多线程 Tokio worker 还是单线程测试运行时，均不会触发 `block_on` 嵌套 panic 或死锁。
    fn block_on_safe<F>(&self, fut: F) -> F::Output
    where
        F: std::future::Future + Send,
        F::Output: Send,
    {
        if let Ok(cur) = tokio::runtime::Handle::try_current() {
            match cur.runtime_flavor() {
                tokio::runtime::RuntimeFlavor::MultiThread => {
                    tokio::task::block_in_place(|| self.handle.block_on(fut))
                }
                _ => std::thread::scope(|s| {
                    s.spawn(move || {
                        tokio::runtime::Builder::new_current_thread()
                            .enable_all()
                            .build()
                            .expect("build isolated current-thread runtime for capability bridge")
                            .block_on(fut)
                    })
                    .join()
                    .expect("capability bridge thread panicked")
                }),
            }
        } else {
            self.handle.block_on(fut)
        }
    }
}

impl HttpClient for PluginCapabilities {
    fn send(&self, req: &HttpRequest) -> Result<HttpResponse, HttpError> {
        if !self.has_permission("http-client") {
            return Err(HttpError::DomainNotAllowed(format!(
                "插件 {} 未声明 http-client 权限",
                self.plugin_name
            )));
        }
        self.block_on_safe(self.http.send_async(req))
    }
}

impl KvState for PluginCapabilities {
    fn get(&self, key: &str) -> Result<Option<String>, String> {
        if !self.has_permission("kv-state") {
            return Err(format!("插件 {} 未声明 kv-state 权限", self.plugin_name));
        }
        self.block_on_safe(self.kv.get_async(key))
    }

    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        if !self.has_permission("kv-state") {
            return Err(format!("插件 {} 未声明 kv-state 权限", self.plugin_name));
        }
        self.block_on_safe(self.kv.set_async(key, value))
    }

    fn delete(&self, key: &str) -> Result<bool, String> {
        if !self.has_permission("kv-state") {
            return Err(format!("插件 {} 未声明 kv-state 权限", self.plugin_name));
        }
        self.block_on_safe(self.kv.delete_async(key))
    }

    fn list_keys(&self, prefix: Option<&str>) -> Result<Vec<String>, String> {
        if !self.has_permission("kv-state") {
            return Err(format!("插件 {} 未声明 kv-state 权限", self.plugin_name));
        }
        self.block_on_safe(self.kv.list_keys_async(prefix))
    }
}

impl ContentSinkClient for PluginCapabilities {
    fn apply_moment_batch(&self, batch: MomentBatch) -> Result<IngestReport, String> {
        if !self.has_permission("content-sink") {
            return Err(format!(
                "插件 {} 未声明 content-sink 权限",
                self.plugin_name
            ));
        }
        self.block_on_safe(self.sink.apply_moment_batch_async(batch))
    }
}

impl PluginLogger for PluginCapabilities {
    fn log(&self, level: LogLevel, message: &str) {
        let formatted = format!("[plugin:{}] {}", self.plugin_name, message);
        match level {
            LogLevel::Debug | LogLevel::Info => crate::logger::info(formatted),
            LogLevel::Warn => crate::logger::warn(formatted),
            LogLevel::Error => crate::logger::error(formatted),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sanctuary_plugin_sdk::{ContentFormat, MomentInput, MomentOp};
    use sqlx::sqlite::SqlitePoolOptions;
    use std::net::{Ipv4Addr, Ipv6Addr};

    async fn new_test_pool() -> SqlitePool {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("create sqlite::memory: pool");
        crate::content_db::run_content_migrations(&pool)
            .await
            .expect("run content migrations");
        pool
    }

    #[test]
    fn ssrf_ip_filter_blocks_private_loopback_cgnat_and_v4_mapped() {
        assert!(is_ssrf_ip(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1))));
        assert!(is_ssrf_ip(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1))));
        assert!(is_ssrf_ip(IpAddr::V4(Ipv4Addr::new(172, 16, 0, 1))));
        assert!(is_ssrf_ip(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1))));
        assert!(is_ssrf_ip(IpAddr::V4(Ipv4Addr::new(169, 254, 1, 1))));
        assert!(is_ssrf_ip(IpAddr::V4(Ipv4Addr::new(100, 64, 0, 1))));
        assert!(is_ssrf_ip(IpAddr::V6(Ipv6Addr::LOCALHOST)));
        assert!(is_ssrf_ip(IpAddr::V6(
            Ipv4Addr::new(127, 0, 0, 1).to_ipv6_mapped()
        )));
        assert!(!is_ssrf_ip(IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1))));
        assert!(!is_ssrf_ip(IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))));
    }

    #[test]
    fn host_http_client_static_validation_blocks_ssrf_allowlist_and_header_injection() {
        let client = HostHttpClient::new(["api.example.com", "*.cdn.test"]);

        let loopback_url = format!("{}://{}/admin", "http", "127.0.0.1:8080");
        assert!(matches!(
            client.validate_request_static(&HttpRequest::get(loopback_url)),
            Err(HttpError::SsrfBlocked(_))
        ));
        assert!(matches!(
            client.validate_request_static(&HttpRequest::get("https://evil.example/data")),
            Err(HttpError::DomainNotAllowed(_))
        ));
        assert!(matches!(
            client.validate_request_static(
                &HttpRequest::get("https://api.example.com/ok")
                    .with_header("X-Bad", "v\r\nInjected: 1")
            ),
            Err(HttpError::InvalidUrl(_))
        ));
        assert_eq!(
            client
                .validate_request_static(&HttpRequest::get("https://img.cdn.test:8443/a.png"))
                .unwrap(),
            ("img.cdn.test".to_string(), 8443)
        );
    }

    #[tokio::test]
    async fn host_kv_state_and_content_sink_enforce_isolation_and_dry_run() {
        let pool = new_test_pool().await;
        let kv_a = HostKvState::new(pool.clone(), "plugin_a");
        let kv_b = HostKvState::new(pool.clone(), "plugin_b");

        kv_a.set_async("cursor:x", "100").await.unwrap();
        kv_a.set_async("etag:x", "e1").await.unwrap();
        kv_b.set_async("cursor:x", "999").await.unwrap();

        assert_eq!(
            kv_a.list_keys_async(Some("cursor:")).await.unwrap(),
            vec!["cursor:x".to_string()]
        );
        assert!(kv_a.delete_async("cursor:x").await.unwrap());
        assert!(!kv_a.delete_async("cursor:x").await.unwrap());
        assert_eq!(
            kv_b.get_async("cursor:x").await.unwrap().as_deref(),
            Some("999")
        );

        let rt = PluginRuntime::default();
        let manifest = super::super::manifest::PluginManifest {
            id: "0194f2a8-7c3e-7b12-8a4f-9c2d1e5b6a01".to_string(),
            author: "sankuchuari".to_string(),
            name: "demo".to_string(),
            version: "1.0.0".to_string(),
            api_version: "^2.0".to_string(),
            build_uuid: None,
            requires_plugins: vec![],
            ingest_types: vec!["moment".to_string()],
            permissions: vec!["content-sink".to_string()],
            allowed_domains: vec![],
            sha256: None,
            tasks: vec![],
            config_schema: None,
        };
        rt.register_manifest(&manifest, "demo");

        let dry_sink = HostContentSink::new(pool.clone(), manifest.id.clone(), rt.clone(), true);
        let batch = MomentBatch {
            ops: vec![MomentOp::Upsert(Box::new(MomentInput {
                external_id: "m-1".to_string(),
                text: "dry run preview".to_string(),
                format: ContentFormat::PlainText,
                media: vec![],
                quote: None,
                tags: vec![],
                created_at: 1_700_000_000,
                updated_at: None,
                external_url: None,
                remote_signature: None,
            }))],
            ..Default::default()
        };
        let dry_res = dry_sink
            .apply_moment_batch_async(batch.clone())
            .await
            .unwrap();
        assert_eq!(dry_res.inserted, 1);
        let (cnt_after_dry,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM moments")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(cnt_after_dry, 0);

        let real_sink = HostContentSink::new(pool.clone(), manifest.id.clone(), rt, false);
        let real_res = real_sink.apply_moment_batch_async(batch).await.unwrap();
        assert_eq!(real_res.inserted, 1);
        let (cnt_after_real,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM moments")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(cnt_after_real, 1);
    }

    #[test]
    fn read_bounded_stream_caps_oversized_input() {
        let small = std::io::Cursor::new(b"hello".to_vec());
        let ok_buf = read_bounded_stream(small, 8).unwrap();
        assert_eq!(ok_buf, b"hello");

        let huge = std::io::Cursor::new(vec![b'x'; 128]);
        let capped = read_bounded_stream(huge, 16).unwrap();
        assert_eq!(capped.len(), 17);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn plugin_capabilities_block_on_safe_works_on_worker_and_blocking_threads() {
        let pool = new_test_pool().await;
        let rt = PluginRuntime::default();
        let caps = PluginCapabilities::new(
            "0194f2a8-7c3e-7b12-8a4f-9c2d1e5b6a09",
            "bridge-test",
            vec!["kv-state".to_string()],
            Vec::<String>::new(),
            pool,
            rt,
            true,
        );
        // 1. 直接在 Tokio 多线程 worker 上同步调用（走 block_in_place 分支，不再 panic）
        caps.set("k1", "v1")
            .expect("set inside multi_thread worker");
        assert_eq!(caps.get("k1").unwrap().as_deref(), Some("v1"));

        // 2. 在 spawn_blocking 线程上同步调用（模拟 Wasm 沙箱执行线程）
        let caps_bg = caps.clone();
        let val = tokio::task::spawn_blocking(move || {
            caps_bg.set("k2", "v2").expect("set inside spawn_blocking");
            caps_bg.get("k2").expect("get inside spawn_blocking")
        })
        .await
        .expect("spawn_blocking join");
        assert_eq!(val.as_deref(), Some("v2"));
    }
}
