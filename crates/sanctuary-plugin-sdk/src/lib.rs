//! Sanctuary Core Wasm 插件契约 SDK 与本地测试桩（`sanctuary-plugin-sdk`）。
//!
//! 本 crate 与 `wit/sanctuary-plugin.wit`（`sanctuary:plugin@0.1.0`）保持 1:1 类型对齐，
//! 既被 `sanctuary-core` 宿主复用为单一事实源，也可独立拆仓供外部 Wasm 插件（如
//! `sanctuary-plugin-x`）依赖与本地 `cargo test` 模拟测试。

pub mod testing;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// 当前冻结的 WIT 契约版本号（对应 `package sanctuary:plugin@0.1.0;`）。
pub const WIT_CONTRACT_VERSION: &str = "0.1.0";

/// 当前冻结的 WIT 契约源码文本。
pub const WIT_SOURCE: &str = include_str!("../wit/sanctuary-plugin.wit");

/// 媒体类型枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKind {
    Image,
    Video,
    Audio,
}

/// 标准媒体输入描述。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaInput {
    pub kind: MediaKind,
    pub remote_url: String,
    #[serde(default)]
    pub referer: Option<String>,
    #[serde(default)]
    pub use_browser_cookies: bool,
    #[serde(default)]
    pub alt: Option<String>,
}

/// 平台无关的引用/转发卡片（泛化替代旧版 `QuotedTweet`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuoteCard {
    #[serde(default)]
    pub external_id: Option<String>,
    #[serde(default)]
    pub author_name: String,
    #[serde(default)]
    pub author_handle: Option<String>,
    #[serde(default)]
    pub author_avatar_url: Option<String>,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub media: Vec<MediaInput>,
    #[serde(default)]
    pub created_at: Option<i64>,
    #[serde(default)]
    pub source_url: Option<String>,
    #[serde(default)]
    pub nested_quote_json: Option<String>,
}

/// 文本正文格式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContentFormat {
    #[default]
    PlainText,
    Markdown,
}

/// 统一的说说标准输入结构（`source` 由宿主 `ContentSink` 强制覆写为 `plugin_id`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MomentInput {
    pub external_id: String,
    pub text: String,
    #[serde(default)]
    pub format: ContentFormat,
    #[serde(default)]
    pub media: Vec<MediaInput>,
    #[serde(default)]
    pub quote: Option<QuoteCard>,
    #[serde(default)]
    pub tags: Vec<String>,
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: Option<i64>,
    #[serde(default)]
    pub external_url: Option<String>,
    #[serde(default)]
    pub remote_signature: Option<String>,
}

/// 单条说说增量操作。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", content = "data", rename_all = "snake_case")]
pub enum MomentOp {
    Upsert(Box<MomentInput>),
    DeleteByExternalId(String),
}

/// 一次同步产出的说说批次（含可选完整扫描删除对账参数）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MomentBatch {
    #[serde(default)]
    pub ops: Vec<MomentOp>,
    #[serde(default)]
    pub complete_scan: bool,
    #[serde(default)]
    pub window_min_ts: Option<i64>,
    #[serde(default)]
    pub alive_external_ids: Vec<String>,
}

/// `ContentSink` 批次入库结果统计。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IngestReport {
    pub inserted: usize,
    pub updated: usize,
    pub deleted: usize,
    pub circuit_breaker_triggered: bool,
    pub message: Option<String>,
}

/// 事务调度触发类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    Interval,
    Manual,
    Rescan,
}

/// 插件向宿主 `TaskRegistry` 声明的事务条目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskSpec {
    pub task_id: String,
    pub kind: TaskKind,
    #[serde(default)]
    pub interval_secs: Option<u64>,
    pub timeout_secs: u64,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

/// 插件 `describe()` 返回的自描述元数据。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginDescriptor {
    pub config_schema_json: String,
    #[serde(default)]
    pub ingest_types: Vec<String>,
    #[serde(default)]
    pub tasks: Vec<TaskSpec>,
}

/// 宿主调用 `run_task` 时注入的执行上下文。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskContext {
    pub task_id: String,
    pub kind: TaskKind,
    pub config_json: String,
    #[serde(default)]
    pub dry_run: bool,
    pub triggered_at: i64,
}

/// 单次事务执行结果摘要。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskOutcome {
    pub summary: String,
    #[serde(default)]
    pub ingest: Option<IngestReport>,
}

/// HTTP 请求方法。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum HttpMethod {
    Get,
    Post,
    Put,
    Delete,
    Head,
}

/// HTTP 请求/响应头键值对。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpHeader {
    pub name: String,
    pub value: String,
}

/// 经宿主受控代理发出的 HTTP 请求。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpRequest {
    pub method: HttpMethod,
    pub url: String,
    #[serde(default)]
    pub headers: Vec<HttpHeader>,
    #[serde(default)]
    pub body: Option<Vec<u8>>,
    #[serde(default)]
    pub timeout_ms: Option<u32>,
}

impl HttpRequest {
    pub fn get(url: impl Into<String>) -> Self {
        Self {
            method: HttpMethod::Get,
            url: url.into(),
            headers: Vec::new(),
            body: None,
            timeout_ms: None,
        }
    }

    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push(HttpHeader {
            name: name.into(),
            value: value.into(),
        });
        self
    }

    pub fn with_timeout_ms(mut self, timeout_ms: u32) -> Self {
        self.timeout_ms = Some(timeout_ms);
        self
    }
}

/// 宿主返回的 HTTP 响应。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpResponse {
    pub status: u16,
    #[serde(default)]
    pub headers: Vec<HttpHeader>,
    #[serde(default)]
    pub body: Vec<u8>,
}

impl HttpResponse {
    pub fn text(&self) -> Result<&str, std::str::Utf8Error> {
        std::str::from_utf8(&self.body)
    }

    pub fn json<T: serde::de::DeserializeOwned>(&self) -> Result<T, serde_json::Error> {
        serde_json::from_slice(&self.body)
    }
}

/// 宿主 HTTP 能力错误分类。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum HttpError {
    DomainNotAllowed(String),
    SsrfBlocked(String),
    InvalidUrl(String),
    Timeout(String),
    ResponseTooLarge(u64),
    Network(String),
}

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DomainNotAllowed(d) => write!(f, "域名未在白名单中: {d}"),
            Self::SsrfBlocked(h) => write!(f, "目标地址触发 SSRF 防护: {h}"),
            Self::InvalidUrl(u) => write!(f, "非法 URL: {u}"),
            Self::Timeout(msg) => write!(f, "请求超时: {msg}"),
            Self::ResponseTooLarge(n) => write!(f, "响应体超出上限 ({n} bytes)"),
            Self::Network(msg) => write!(f, "网络错误: {msg}"),
        }
    }
}

impl std::error::Error for HttpError {}

/// 插件日志级别。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

/// 宿主 HTTP 能力抽象（对齐 WIT `http-client`）。
pub trait HttpClient {
    fn send(&self, req: &HttpRequest) -> Result<HttpResponse, HttpError>;
}

/// 宿主键值状态能力抽象（对齐 WIT `kv-state`）。
pub trait KvState {
    fn get(&self, key: &str) -> Result<Option<String>, String>;
    fn set(&self, key: &str, value: &str) -> Result<(), String>;
    fn delete(&self, key: &str) -> Result<bool, String>;
    fn list_keys(&self, prefix: Option<&str>) -> Result<Vec<String>, String>;
}

/// 宿主内容入库能力抽象（对齐 WIT `content-sink`）。
pub trait ContentSinkClient {
    fn apply_moment_batch(&self, batch: MomentBatch) -> Result<IngestReport, String>;
}

/// 宿主日志能力抽象（对齐 WIT `logger`）。
pub trait PluginLogger {
    fn log(&self, level: LogLevel, message: &str);
}

/// 同步插件可访问的宿主能力聚合接口。
pub trait PluginHost: HttpClient + KvState + ContentSinkClient + PluginLogger {}

impl<T: HttpClient + KvState + ContentSinkClient + PluginLogger> PluginHost for T {}

/// 同步类插件统一接口（对齐 WIT `world sync-plugin`）。
pub trait SyncPlugin {
    fn describe(&self) -> PluginDescriptor;
    fn run_task(&self, host: &dyn PluginHost, ctx: &TaskContext) -> Result<TaskOutcome, String>;
}

/// 插件配置字段类型（用于构建 JSON Schema Draft-07）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigFieldType {
    String,
    Integer,
    Boolean,
    StringArray,
}

/// 轻量级配置 JSON Schema 构建器（单一事实源，供宿主渲染「设置 → 插件配置」表单）。
#[derive(Debug, Clone)]
pub struct ConfigSchemaBuilder {
    title: String,
    properties: Map<String, Value>,
    required: Vec<String>,
}

impl ConfigSchemaBuilder {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            properties: Map::new(),
            required: Vec::new(),
        }
    }

    pub fn field(
        mut self,
        name: impl Into<String>,
        field_type: ConfigFieldType,
        description: impl Into<String>,
        default: Option<Value>,
        required: bool,
    ) -> Self {
        let name = name.into();
        let mut obj = Map::new();
        match field_type {
            ConfigFieldType::String => {
                obj.insert("type".to_string(), json!("string"));
            }
            ConfigFieldType::Integer => {
                obj.insert("type".to_string(), json!("integer"));
            }
            ConfigFieldType::Boolean => {
                obj.insert("type".to_string(), json!("boolean"));
            }
            ConfigFieldType::StringArray => {
                obj.insert("type".to_string(), json!("array"));
                obj.insert("items".to_string(), json!({ "type": "string" }));
            }
        }
        obj.insert("description".to_string(), json!(description.into()));
        if let Some(def) = default {
            obj.insert("default".to_string(), def);
        }
        self.properties.insert(name.clone(), Value::Object(obj));
        if required {
            self.required.push(name);
        }
        self
    }

    pub fn build(self) -> Value {
        let mut root = Map::new();
        root.insert(
            "$schema".to_string(),
            json!("http://json-schema.org/draft-07/schema#"),
        );
        root.insert("title".to_string(), json!(self.title));
        root.insert("type".to_string(), json!("object"));
        root.insert("properties".to_string(), Value::Object(self.properties));
        if !self.required.is_empty() {
            root.insert("required".to_string(), json!(self.required));
        }
        Value::Object(root)
    }

    pub fn build_json_string(self) -> String {
        self.build().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wit_contract_is_embedded_and_matches_version() {
        assert_eq!(WIT_CONTRACT_VERSION, "0.1.0");
        assert!(WIT_SOURCE.contains("package sanctuary:plugin@0.1.0;"));
        assert!(WIT_SOURCE.contains("interface http-client"));
        assert!(WIT_SOURCE.contains("interface kv-state"));
        assert!(WIT_SOURCE.contains("interface content-sink"));
        assert!(WIT_SOURCE.contains("world sync-plugin"));
    }

    #[test]
    fn config_schema_builder_produces_valid_draft07() {
        let schema = ConfigSchemaBuilder::new("X Sync Config")
            .field(
                "username",
                ConfigFieldType::String,
                "X 用户名（不含 @）",
                None,
                true,
            )
            .field(
                "interval_secs",
                ConfigFieldType::Integer,
                "轮询间隔（秒）",
                Some(json!(900)),
                false,
            )
            .build();
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["title"], "X Sync Config");
        assert_eq!(schema["properties"]["username"]["type"], "string");
        assert_eq!(schema["properties"]["interval_secs"]["default"], 900);
        assert_eq!(schema["required"], json!(["username"]));
    }

    #[test]
    fn moment_batch_serde_roundtrip() {
        let batch = MomentBatch {
            ops: vec![
                MomentOp::Upsert(Box::new(MomentInput {
                    external_id: "123".to_string(),
                    text: "hello".to_string(),
                    format: ContentFormat::Markdown,
                    media: vec![MediaInput {
                        kind: MediaKind::Image,
                        remote_url: "https://example.com/1.png".to_string(),
                        referer: None,
                        use_browser_cookies: false,
                        alt: Some("pic".to_string()),
                    }],
                    quote: Some(QuoteCard {
                        author_name: "Alice".to_string(),
                        text: "quoted".to_string(),
                        ..Default::default()
                    }),
                    tags: vec!["x".to_string()],
                    created_at: 1_700_000_000,
                    updated_at: None,
                    external_url: Some("https://x.com/u/status/123".to_string()),
                    remote_signature: None,
                })),
                MomentOp::DeleteByExternalId("456".to_string()),
            ],
            complete_scan: true,
            window_min_ts: Some(1_699_000_000),
            alive_external_ids: vec!["123".to_string()],
        };
        let encoded = serde_json::to_string(&batch).unwrap();
        let decoded: MomentBatch = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, batch);
    }
}
