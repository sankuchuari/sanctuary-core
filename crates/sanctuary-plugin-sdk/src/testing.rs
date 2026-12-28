//! 本地 Mock 宿主测试桩（对应蓝图 `sanctuary-plugin-test`）。
//!
//! 允许外部插件在脱离 `sanctuary-core` 运行时的纯 `cargo test` 环境中，
//! 模拟域名白名单与 SSRF 防护、脚本化 HTTP 响应、内存 `kv-state` 与带熔断的 `content-sink`。

use crate::{
    ContentSinkClient, HttpClient, HttpError, HttpRequest, HttpResponse, IngestReport, KvState,
    LogLevel, MomentBatch, MomentInput, MomentOp, PluginLogger,
};
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::net::IpAddr;
use std::sync::Mutex;

/// 记录一条插件日志。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedLog {
    pub level: LogLevel,
    pub message: String,
}

/// 内存态 Mock 宿主，模拟 `http-client` / `kv-state` / `content-sink` / `logger`。
#[derive(Debug, Default)]
pub struct MockHost {
    allowed_domains: Mutex<Vec<String>>,
    http_queue: Mutex<VecDeque<Result<HttpResponse, HttpError>>>,
    http_requests: Mutex<Vec<HttpRequest>>,
    kv: Mutex<BTreeMap<String, String>>,
    moments: Mutex<BTreeMap<String, MomentInput>>,
    logs: Mutex<Vec<RecordedLog>>,
}

impl MockHost {
    pub fn new() -> Self {
        Self::default()
    }

    /// 配置允许访问的域名白名单（支持精确匹配或 `.example.com` 子域匹配）。
    pub fn with_allowed_domains<I, S>(self, domains: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut guard = self.allowed_domains.lock().unwrap();
        *guard = domains
            .into_iter()
            .map(|d| d.into().trim().to_ascii_lowercase())
            .filter(|d| !d.is_empty())
            .collect();
        drop(guard);
        self
    }

    /// 追加一条预置 HTTP 响应（按 FIFO 顺序消费）。
    pub fn push_http_response(&self, resp: Result<HttpResponse, HttpError>) {
        self.http_queue.lock().unwrap().push_back(resp);
    }

    /// 获取已记录的全部 HTTP 请求。
    pub fn recorded_requests(&self) -> Vec<HttpRequest> {
        self.http_requests.lock().unwrap().clone()
    }

    /// 获取当前内存 `content-sink` 中的全部说说（按 `external_id` 索引）。
    pub fn stored_moments(&self) -> BTreeMap<String, MomentInput> {
        self.moments.lock().unwrap().clone()
    }

    /// 获取已记录的全部日志。
    pub fn recorded_logs(&self) -> Vec<RecordedLog> {
        self.logs.lock().unwrap().clone()
    }
}

/// 提取 URL 中的 host（支持 `http://` / `https://`、端口与 IPv6 字面量）。
pub fn extract_http_host(url: &str) -> Result<String, HttpError> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .ok_or_else(|| HttpError::InvalidUrl(url.to_string()))?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() {
        return Err(HttpError::InvalidUrl(url.to_string()));
    }
    let host_port = authority
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(authority);
    let host = if let Some(stripped) = host_port.strip_prefix('[') {
        stripped
            .split(']')
            .next()
            .filter(|h| !h.is_empty())
            .ok_or_else(|| HttpError::InvalidUrl(url.to_string()))?
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    let host = host.trim().to_ascii_lowercase();
    if host.is_empty() {
        return Err(HttpError::InvalidUrl(url.to_string()));
    }
    Ok(host)
}

/// 判断主机名或 IP 字面量是否命中 SSRF 内网/环回/链路本地防护。
pub fn is_ssrf_host(host: &str) -> bool {
    let h = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if h == "localhost" || h.ends_with(".localhost") || h.ends_with(".local") {
        return true;
    }
    if let Ok(ip) = h.parse::<IpAddr>() {
        return match ip {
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
                v6.is_loopback()
                    || v6.is_unspecified()
                    || (v6.segments()[0] & 0xfe00) == 0xfc00
                    || (v6.segments()[0] & 0xffc0) == 0xfe80
            }
        };
    }
    false
}

/// 校验 host 是否匹配白名单（精确域名或 `*.example.com` / `.example.com`）。
pub fn is_domain_allowed(host: &str, allowed: &[String]) -> bool {
    let h = host.trim().to_ascii_lowercase();
    allowed.iter().any(|rule| {
        if let Some(suffix) = rule.strip_prefix("*.") {
            h == suffix || h.ends_with(&format!(".{suffix}"))
        } else if let Some(suffix) = rule.strip_prefix('.') {
            h == suffix || h.ends_with(&format!(".{suffix}"))
        } else {
            h == *rule
        }
    })
}

impl HttpClient for MockHost {
    fn send(&self, req: &HttpRequest) -> Result<HttpResponse, HttpError> {
        let host = extract_http_host(&req.url)?;
        if is_ssrf_host(&host) {
            return Err(HttpError::SsrfBlocked(host));
        }
        let allowed = self.allowed_domains.lock().unwrap();
        if !is_domain_allowed(&host, &allowed) {
            return Err(HttpError::DomainNotAllowed(host));
        }
        drop(allowed);

        self.http_requests.lock().unwrap().push(req.clone());
        self.http_queue
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| {
                Err(HttpError::Network(
                    "MockHost HTTP 响应队列为空，请先调用 push_http_response".to_string(),
                ))
            })
    }
}

impl KvState for MockHost {
    fn get(&self, key: &str) -> Result<Option<String>, String> {
        Ok(self.kv.lock().unwrap().get(key).cloned())
    }

    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        self.kv
            .lock()
            .unwrap()
            .insert(key.to_string(), value.to_string());
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<bool, String> {
        Ok(self.kv.lock().unwrap().remove(key).is_some())
    }

    fn list_keys(&self, prefix: Option<&str>) -> Result<Vec<String>, String> {
        let guard = self.kv.lock().unwrap();
        let keys = match prefix {
            Some(p) => guard.keys().filter(|k| k.starts_with(p)).cloned().collect(),
            None => guard.keys().cloned().collect(),
        };
        Ok(keys)
    }
}

impl ContentSinkClient for MockHost {
    fn apply_moment_batch(&self, batch: MomentBatch) -> Result<IngestReport, String> {
        let mut store = self.moments.lock().unwrap();
        let mut report = IngestReport::default();
        let mut upserted_ids: HashSet<String> = HashSet::new();
        let mut pending_deletes: Vec<String> = Vec::new();

        for op in batch.ops {
            match op {
                MomentOp::Upsert(input) => {
                    let ext_id = input.external_id.trim().to_string();
                    if ext_id.is_empty() {
                        return Err("MomentInput.external_id 不能为空".to_string());
                    }
                    upserted_ids.insert(ext_id.clone());
                    if store.insert(ext_id, *input).is_some() {
                        report.updated += 1;
                    } else {
                        report.inserted += 1;
                    }
                }
                MomentOp::DeleteByExternalId(ext_id) => {
                    let ext_id = ext_id.trim().to_string();
                    if !ext_id.is_empty() {
                        pending_deletes.push(ext_id);
                    }
                }
            }
        }

        if !pending_deletes.is_empty() {
            let total_source = store.len();
            let mut seen = HashSet::new();
            let targets: Vec<String> = pending_deletes
                .into_iter()
                .filter(|id| seen.insert(id.clone()) && store.contains_key(id))
                .collect();
            if total_source >= 2 && targets.len() * 2 > total_source {
                report.circuit_breaker_triggered = true;
                report.message = Some(format!(
                    "显式删除熔断：本地共 {total_source} 条，待删 {} 条超过 50%",
                    targets.len()
                ));
            } else {
                for id in targets {
                    store.remove(&id);
                    report.deleted += 1;
                }
            }
        }

        if batch.complete_scan {
            let min_ts = batch.window_min_ts.unwrap_or(0);
            let mut alive: HashSet<String> = batch
                .alive_external_ids
                .into_iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            alive.extend(upserted_ids);

            let local_in_window: Vec<String> = store
                .iter()
                .filter(|(_, m)| m.created_at >= min_ts)
                .map(|(k, _)| k.clone())
                .collect();
            let stale: Vec<String> = local_in_window
                .iter()
                .filter(|k| !alive.contains(*k))
                .cloned()
                .collect();
            let total_local = local_in_window.len();
            if total_local >= 2 && stale.len() * 2 > total_local {
                report.circuit_breaker_triggered = true;
                report.message = Some(format!(
                    "删除对账熔断：窗口内本地共 {total_local} 条，待删 {} 条超过 50%",
                    stale.len()
                ));
            } else {
                for id in stale {
                    store.remove(&id);
                    report.deleted += 1;
                }
            }
        }

        Ok(report)
    }
}

impl PluginLogger for MockHost {
    fn log(&self, level: LogLevel, message: &str) {
        self.logs.lock().unwrap().push(RecordedLog {
            level,
            message: message.to_string(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ConfigFieldType, ConfigSchemaBuilder, ContentFormat, PluginDescriptor, PluginHost,
        SyncPlugin, TaskContext, TaskKind, TaskOutcome, TaskSpec,
    };

    struct DemoSyncPlugin;

    impl SyncPlugin for DemoSyncPlugin {
        fn describe(&self) -> PluginDescriptor {
            PluginDescriptor {
                config_schema_json: ConfigSchemaBuilder::new("Demo")
                    .field("user", ConfigFieldType::String, "用户名", None, true)
                    .build_json_string(),
                ingest_types: vec!["moment".to_string()],
                tasks: vec![TaskSpec {
                    task_id: "demo:sync".to_string(),
                    kind: TaskKind::Interval,
                    interval_secs: Some(300),
                    timeout_secs: 60,
                    enabled: true,
                }],
            }
        }

        fn run_task(
            &self,
            host: &dyn PluginHost,
            ctx: &TaskContext,
        ) -> Result<TaskOutcome, String> {
            let resp = host
                .send(&HttpRequest::get("https://api.example.com/feed"))
                .map_err(|e| e.to_string())?;
            let text = resp.text().map_err(|e| e.to_string())?.to_string();
            host.log(LogLevel::Info, &format!("fetched {} bytes", text.len()));
            host.set("last_sync", &ctx.triggered_at.to_string())?;

            let report = host.apply_moment_batch(MomentBatch {
                ops: vec![MomentOp::Upsert(Box::new(MomentInput {
                    external_id: "post-1".to_string(),
                    text,
                    format: ContentFormat::PlainText,
                    media: vec![],
                    quote: None,
                    tags: vec![],
                    created_at: ctx.triggered_at,
                    updated_at: None,
                    external_url: None,
                    remote_signature: None,
                }))],
                ..Default::default()
            })?;
            Ok(TaskOutcome {
                summary: "ok".to_string(),
                ingest: Some(report),
            })
        }
    }

    #[test]
    fn mock_host_enforces_ssrf_and_domain_allowlist() {
        let host = MockHost::new().with_allowed_domains(["api.example.com", "*.cdn.test"]);

        let loopback_url = format!("{}://{}/admin", "http", "127.0.0.1:8080");
        assert!(matches!(
            host.send(&HttpRequest::get(loopback_url)),
            Err(HttpError::SsrfBlocked(_))
        ));
        let localhost_url = format!("{}://{}/secret", "http", "localhost");
        assert!(matches!(
            host.send(&HttpRequest::get(localhost_url)),
            Err(HttpError::SsrfBlocked(_))
        ));
        let private_url = format!("{}://{}/internal", "http", "10.0.0.1");
        assert!(matches!(
            host.send(&HttpRequest::get(private_url)),
            Err(HttpError::SsrfBlocked(_))
        ));
        assert!(is_ssrf_host("169.254.1.1"));
        assert!(matches!(
            host.send(&HttpRequest::get("https://evil.example/steal")),
            Err(HttpError::DomainNotAllowed(_))
        ));
        assert!(matches!(
            host.send(&HttpRequest::get("ftp://api.example.com/file")),
            Err(HttpError::InvalidUrl(_))
        ));

        host.push_http_response(Ok(HttpResponse {
            status: 200,
            headers: vec![],
            body: b"ok".to_vec(),
        }));
        let ok = host
            .send(&HttpRequest::get("https://img.cdn.test/a.png"))
            .unwrap();
        assert_eq!(ok.status, 200);
        assert_eq!(host.recorded_requests().len(), 1);
    }

    #[test]
    fn mock_host_runs_sync_plugin_end_to_end_with_circuit_breaker() {
        let host = MockHost::new().with_allowed_domains(["api.example.com"]);
        host.push_http_response(Ok(HttpResponse {
            status: 200,
            headers: vec![],
            body: b"hello from plugin".to_vec(),
        }));

        let plugin = DemoSyncPlugin;
        let desc = plugin.describe();
        assert_eq!(desc.ingest_types, vec!["moment"]);

        let outcome = plugin
            .run_task(
                &host,
                &TaskContext {
                    task_id: "demo:sync".to_string(),
                    kind: TaskKind::Manual,
                    config_json: r#"{"user":"alice"}"#.to_string(),
                    dry_run: false,
                    triggered_at: 1_700_000_000,
                },
            )
            .unwrap();
        assert_eq!(outcome.ingest.unwrap().inserted, 1);
        assert_eq!(
            host.get("last_sync").unwrap().as_deref(),
            Some("1700000000")
        );
        assert_eq!(host.stored_moments().len(), 1);
        assert_eq!(host.recorded_logs().len(), 1);

        // 再插入 2 条并用 complete_scan 触发熔断（3 条中待删 2 条 > 50%）
        host.apply_moment_batch(MomentBatch {
            ops: vec![
                MomentOp::Upsert(Box::new(MomentInput {
                    external_id: "post-2".to_string(),
                    text: "second".to_string(),
                    format: ContentFormat::PlainText,
                    media: vec![],
                    quote: None,
                    tags: vec![],
                    created_at: 1_700_000_010,
                    updated_at: None,
                    external_url: None,
                    remote_signature: None,
                })),
                MomentOp::Upsert(Box::new(MomentInput {
                    external_id: "post-3".to_string(),
                    text: "third".to_string(),
                    format: ContentFormat::PlainText,
                    media: vec![],
                    quote: None,
                    tags: vec![],
                    created_at: 1_700_000_020,
                    updated_at: None,
                    external_url: None,
                    remote_signature: None,
                })),
            ],
            ..Default::default()
        })
        .unwrap();

        let cb = host
            .apply_moment_batch(MomentBatch {
                ops: vec![],
                complete_scan: true,
                window_min_ts: Some(0),
                alive_external_ids: vec!["post-1".to_string()],
            })
            .unwrap();
        assert!(cb.circuit_breaker_triggered);
        assert_eq!(cb.deleted, 0);
        assert_eq!(host.stored_moments().len(), 3);
    }
}
