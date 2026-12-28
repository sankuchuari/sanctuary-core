//! # 注册表驱动数据库层（`TableRegistry` / `QueryRegistry` / `ActionRegistry`）
//!
//! 对齐 `docs/STORAGE_V2.md` 第 2 节“三权分立注册表”设计：
//! - **[`TableRegistry`]（建表 DDL）**：仅接受声明式字段 Schema（禁止原始 SQL），自动附加
//!   `theme_<id>_` 或 `plugin_<id>_` 命名空间前缀，启动时建表并支持安全增量加列迁移；
//! - **[`QueryRegistry`]（只读查询 Read）**：纯只读、白名单约束、绑定 `read_pool`，供路由
//!   ViewModel、`GET /api/query/:id` 及 MiniJinja `query()` 向上调用；
//! - **[`ActionRegistry`]（写入/删除 Write）**：绑定 `write_pool` 与显式 SQLite 事务，
//!   由 `POST /api/action/:id` 与 `runtime.js` `data-sc-action` 统一驱动，严格按 `AccessPolicy`
//!   鉴权并限制仅可操作自身声明的字段与表。
//!
//! 主题作者只需在 `.style` 目录内放置可选的 `data/tables.json`，宿主即可自动完成建表并生成
//! `<ns>.<table>.{list,get,create,update,delete}` 全套只读查询与写入动作。

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sqlx::{Column as _, Row as _, SqlitePool};
use std::collections::{BTreeMap, HashSet};
use std::io::Read as _;
use std::path::Path;
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

/// 单个 `data/tables.json` 文件最大允许字节数（64 KiB）。
pub const MAX_TABLES_MANIFEST_BYTES: u64 = 64 * 1024;
/// 单次注册表查询最大返回行数上限。
pub const MAX_QUERY_LIMIT: i64 = 200;
/// 单个表最大允许声明列数上限。
pub const MAX_COLUMNS_PER_TABLE: usize = 32;
/// 单次主题/插件最多可声明的动态表数量上限。
pub const MAX_TABLES_PER_OWNER: usize = 16;

/// 注册表所有权命名空间（决定物理表前缀与逻辑 ID 前缀）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum OwnerNamespace {
    Theme(String),
    Plugin(String),
}

impl OwnerNamespace {
    /// 返回逻辑前缀（如 `theme.my_theme` / `plugin.x_sync`）。
    pub fn logical_prefix(&self) -> Result<String, String> {
        let (kind, raw) = match self {
            Self::Theme(id) => ("theme", id.as_str()),
            Self::Plugin(id) => ("plugin", id.as_str()),
        };
        let norm = sanitize_namespace_id(raw)?;
        Ok(format!("{kind}.{norm}"))
    }

    /// 返回物理 SQLite 表前缀（如 `theme_my_theme_` / `plugin_x_sync_`）。
    pub fn physical_prefix(&self) -> Result<String, String> {
        let (kind, raw) = match self {
            Self::Theme(id) => ("theme", id.as_str()),
            Self::Plugin(id) => ("plugin", id.as_str()),
        };
        let norm = sanitize_namespace_id(raw)?;
        Ok(format!("{kind}_{norm}_"))
    }
}

/// 访问权限策略（分别配置在表的 `read` 与 `write` 上）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AccessPolicy {
    /// 任意访客可访问（常用于公开列表读取）。
    Public,
    /// 需已登录访客或博主账号。
    Authenticated,
    /// 仅博主账号可访问（写操作默认最高保护级别）。
    #[default]
    Owner,
}

/// 调用方身份上下文。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallerContext {
    Guest,
    Authenticated { user_id: String },
    Owner { user_id: Option<String> },
}

impl CallerContext {
    pub fn satisfies(&self, policy: AccessPolicy) -> bool {
        match policy {
            AccessPolicy::Public => true,
            AccessPolicy::Authenticated => {
                matches!(self, Self::Authenticated { .. } | Self::Owner { .. })
            }
            AccessPolicy::Owner => matches!(self, Self::Owner { .. }),
        }
    }
}

/// 声明式列类型（仅允许受控基础类型，禁止任意 SQL 类型注入）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColumnType {
    Text,
    Integer,
    Real,
    Boolean,
    Json,
}

impl ColumnType {
    const fn sqlite_affinity(self) -> &'static str {
        match self {
            Self::Text | Self::Json => "TEXT",
            Self::Integer | Self::Boolean => "INTEGER",
            Self::Real => "REAL",
        }
    }

    const fn default_sql_literal(self) -> &'static str {
        match self {
            Self::Text => "''",
            Self::Json => "'{}'",
            Self::Integer | Self::Boolean => "0",
            Self::Real => "0.0",
        }
    }
}

/// 单列声明。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ColumnSpec {
    pub name: String,
    #[serde(rename = "type")]
    pub col_type: ColumnType,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub default: Option<Value>,
}

/// 单张动态表声明（对应 `data/tables.json` 中的一项）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableSpec {
    pub name: String,
    #[serde(default = "default_read_policy")]
    pub read: AccessPolicy,
    #[serde(default)]
    pub write: AccessPolicy,
    pub columns: Vec<ColumnSpec>,
}

fn default_read_policy() -> AccessPolicy {
    AccessPolicy::Public
}

/// `.style` 主题包可选 `data/tables.json` 清单文件结构。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TablesManifest {
    #[serde(default)]
    pub tables: Vec<TableSpec>,
}

/// 已建表并登记的元数据记录。
#[derive(Debug, Clone, Serialize)]
pub struct RegisteredTable {
    pub logical_name: String,
    pub physical_name: String,
    pub namespace: OwnerNamespace,
    pub read_policy: AccessPolicy,
    pub write_policy: AccessPolicy,
    pub columns: Vec<ColumnSpec>,
}

/// 只读查询注册项描述。
#[derive(Debug, Clone, Serialize)]
pub struct QueryDescriptor {
    pub id: String,
    pub table_logical_name: String,
    pub operation: String,
    pub policy: AccessPolicy,
}

/// 写入动作注册项描述。
#[derive(Debug, Clone, Serialize)]
pub struct ActionDescriptor {
    pub id: String,
    pub table_logical_name: String,
    pub operation: String,
    pub policy: AccessPolicy,
}

/// 注册表执行错误（携带标准 HTTP 语义分类）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistryError {
    NotFound(String),
    Unauthorized(String),
    Forbidden(String),
    BadRequest(String),
    Internal(String),
}

impl std::fmt::Display for RegistryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound(m)
            | Self::Unauthorized(m)
            | Self::Forbidden(m)
            | Self::BadRequest(m)
            | Self::Internal(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for RegistryError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QueryOp {
    List,
    Get,
}

impl QueryOp {
    const fn as_str(self) -> &'static str {
        match self {
            Self::List => "list",
            Self::Get => "get",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActionOp {
    Create,
    Update,
    Delete,
}

impl ActionOp {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Update => "update",
            Self::Delete => "delete",
        }
    }
}

#[derive(Debug, Clone)]
struct QueryEntry {
    descriptor: QueryDescriptor,
    op: QueryOp,
}

#[derive(Debug, Clone)]
struct ActionEntry {
    descriptor: ActionDescriptor,
    op: ActionOp,
}

/// 严格校验表名/列名标识符（仅允许 `[a-z][a-z0-9_]{0,47}`，禁用保留字段与 SQL 关键字）。
pub fn is_valid_sql_ident(name: &str) -> bool {
    if name.is_empty() || name.len() > 48 {
        return false;
    }
    let bytes = name.as_bytes();
    if !bytes[0].is_ascii_lowercase() {
        return false;
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
    {
        return false;
    }
    !matches!(
        name,
        "select"
            | "insert"
            | "update"
            | "delete"
            | "drop"
            | "alter"
            | "table"
            | "where"
            | "from"
            | "join"
            | "union"
            | "sqlite_master"
            | "sqlite_sequence"
    )
}

/// 将主题/插件 ID 规范化为安全的小写下划线标识符（用于前缀隔离）。
pub fn sanitize_namespace_id(raw: &str) -> Result<String, String> {
    let mut out = String::new();
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if matches!(ch, '-' | '_' | '.') {
            if !out.ends_with('_') {
                out.push('_');
            }
        } else {
            return Err(format!("非法命名空间标识字符: `{ch}`"));
        }
    }
    let trimmed = out.trim_matches('_').to_string();
    if trimmed.is_empty() || trimmed.len() > 40 {
        return Err(format!("命名空间标识长度不合法: `{raw}`"));
    }
    if trimmed.as_bytes()[0].is_ascii_digit() {
        Ok(format!("n_{trimmed}"))
    } else {
        Ok(trimmed)
    }
}

fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn is_reserved_system_column(name: &str) -> bool {
    matches!(name, "id" | "created_at" | "updated_at")
}

fn validate_table_spec(spec: &TableSpec) -> Result<(), String> {
    if !is_valid_sql_ident(&spec.name) {
        return Err(format!(
            "非法表名 `{}`（仅允许小写字母开头、字母/数字/下划线，长度 1~48）",
            spec.name
        ));
    }
    if spec.columns.is_empty() || spec.columns.len() > MAX_COLUMNS_PER_TABLE {
        return Err(format!(
            "表 `{}` 列数量需在 1~{} 之间，当前为 {}",
            spec.name,
            MAX_COLUMNS_PER_TABLE,
            spec.columns.len()
        ));
    }
    let mut seen = HashSet::new();
    for col in &spec.columns {
        if !is_valid_sql_ident(&col.name) {
            return Err(format!("表 `{}` 包含非法列名 `{}`", spec.name, col.name));
        }
        if is_reserved_system_column(&col.name) {
            return Err(format!(
                "表 `{}` 禁止重复声明系统保留列 `{}`（id/created_at/updated_at 由宿主自动生成）",
                spec.name, col.name
            ));
        }
        if !seen.insert(col.name.as_str()) {
            return Err(format!("表 `{}` 存在重复列名 `{}`", spec.name, col.name));
        }
    }
    Ok(())
}

/// 强类型绑定值（避免在 SQL 构造中拼接任意用户输入）。
#[derive(Debug, Clone)]
enum BoundValue {
    Text(String),
    Integer(i64),
    Real(f64),
}

fn coerce_column_value(col: &ColumnSpec, raw: Option<&Value>) -> Result<BoundValue, RegistryError> {
    let val = match raw {
        Some(v) if !v.is_null() => v,
        _ => {
            if let Some(ref def) = col.default {
                def
            } else if col.required {
                return Err(RegistryError::BadRequest(format!(
                    "缺少必填字段 `{}`",
                    col.name
                )));
            } else {
                return Ok(match col.col_type {
                    ColumnType::Text => BoundValue::Text(String::new()),
                    ColumnType::Json => BoundValue::Text("{}".to_string()),
                    ColumnType::Integer | ColumnType::Boolean => BoundValue::Integer(0),
                    ColumnType::Real => BoundValue::Real(0.0),
                });
            }
        }
    };

    match col.col_type {
        ColumnType::Text => {
            let s = match val {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                Value::Bool(b) => b.to_string(),
                _ => {
                    return Err(RegistryError::BadRequest(format!(
                        "字段 `{}` 需为文本类型",
                        col.name
                    )));
                }
            };
            if s.len() > 16 * 1024 {
                return Err(RegistryError::BadRequest(format!(
                    "字段 `{}` 文本长度超过 16 KiB 上限",
                    col.name
                )));
            }
            Ok(BoundValue::Text(s))
        }
        ColumnType::Integer => {
            let n = if let Some(i) = val.as_i64() {
                i
            } else if let Some(s) = val.as_str() {
                s.trim().parse::<i64>().map_err(|_| {
                    RegistryError::BadRequest(format!("字段 `{}` 需为整数类型", col.name))
                })?
            } else {
                return Err(RegistryError::BadRequest(format!(
                    "字段 `{}` 需为整数类型",
                    col.name
                )));
            };
            Ok(BoundValue::Integer(n))
        }
        ColumnType::Real => {
            let n = if let Some(f) = val.as_f64() {
                f
            } else if let Some(s) = val.as_str() {
                s.trim().parse::<f64>().map_err(|_| {
                    RegistryError::BadRequest(format!("字段 `{}` 需为数值类型", col.name))
                })?
            } else {
                return Err(RegistryError::BadRequest(format!(
                    "字段 `{}` 需为数值类型",
                    col.name
                )));
            };
            if !n.is_finite() {
                return Err(RegistryError::BadRequest(format!(
                    "字段 `{}` 数值非法",
                    col.name
                )));
            }
            Ok(BoundValue::Real(n))
        }
        ColumnType::Boolean => {
            let b = if let Some(b) = val.as_bool() {
                b
            } else if let Some(i) = val.as_i64() {
                i != 0
            } else if let Some(s) = val.as_str() {
                matches!(
                    s.trim().to_ascii_lowercase().as_str(),
                    "1" | "true" | "yes" | "on"
                )
            } else {
                return Err(RegistryError::BadRequest(format!(
                    "字段 `{}` 需为布尔类型",
                    col.name
                )));
            };
            Ok(BoundValue::Integer(if b { 1 } else { 0 }))
        }
        ColumnType::Json => {
            let serialized = match val {
                Value::String(s) => {
                    // 校验字符串是否为合法 JSON
                    serde_json::from_str::<Value>(s).map_err(|_| {
                        RegistryError::BadRequest(format!("字段 `{}` 不是合法 JSON", col.name))
                    })?;
                    s.clone()
                }
                other => serde_json::to_string(other).map_err(|e| {
                    RegistryError::BadRequest(format!("字段 `{}` JSON 序列化失败: {e}", col.name))
                })?,
            };
            if serialized.len() > 32 * 1024 {
                return Err(RegistryError::BadRequest(format!(
                    "字段 `{}` JSON 体积超过 32 KiB 上限",
                    col.name
                )));
            }
            Ok(BoundValue::Text(serialized))
        }
    }
}

fn row_to_json(row: &sqlx::sqlite::SqliteRow, table: &RegisteredTable) -> Value {
    let mut obj = Map::new();
    let id: i64 = row.try_get("id").unwrap_or_default();
    let created_at: i64 = row.try_get("created_at").unwrap_or_default();
    let updated_at: i64 = row.try_get("updated_at").unwrap_or_default();
    obj.insert("id".to_string(), Value::from(id));
    obj.insert("created_at".to_string(), Value::from(created_at));
    obj.insert("updated_at".to_string(), Value::from(updated_at));

    let col_names: HashSet<&str> = row.columns().iter().map(|c| c.name()).collect();
    for col in &table.columns {
        if !col_names.contains(col.name.as_str()) {
            continue;
        }
        let val = match col.col_type {
            ColumnType::Text => {
                let s: String = row.try_get(col.name.as_str()).unwrap_or_default();
                Value::String(s)
            }
            ColumnType::Integer => {
                let n: i64 = row.try_get(col.name.as_str()).unwrap_or_default();
                Value::from(n)
            }
            ColumnType::Real => {
                let n: f64 = row.try_get(col.name.as_str()).unwrap_or_default();
                Value::from(n)
            }
            ColumnType::Boolean => {
                let n: i64 = row.try_get(col.name.as_str()).unwrap_or_default();
                Value::Bool(n != 0)
            }
            ColumnType::Json => {
                let raw: String = row
                    .try_get(col.name.as_str())
                    .unwrap_or_else(|_| "{}".to_string());
                serde_json::from_str(&raw).unwrap_or(Value::String(raw))
            }
        };
        obj.insert(col.name.clone(), val);
    }
    Value::Object(obj)
}

#[derive(Default)]
struct RegistryInner {
    tables: BTreeMap<String, RegisteredTable>,
    queries: BTreeMap<String, QueryEntry>,
    actions: BTreeMap<String, ActionEntry>,
}

/// 三权分立数据注册表门面（`TableRegistry` + `QueryRegistry` + `ActionRegistry`）。
#[derive(Clone, Default)]
pub struct DataRegistry {
    inner: Arc<RwLock<RegistryInner>>,
}

impl DataRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// **TableRegistry**：声明式建表并自动向 `QueryRegistry` / `ActionRegistry` 注册标准 CRUD。
    pub async fn register_table(
        &self,
        write_pool: &SqlitePool,
        namespace: OwnerNamespace,
        spec: TableSpec,
    ) -> Result<RegisteredTable, String> {
        validate_table_spec(&spec)?;
        let logical_prefix = namespace.logical_prefix()?;
        let physical_prefix = namespace.physical_prefix()?;
        let logical_name = format!("{logical_prefix}.{}", spec.name);
        let physical_name = format!("{physical_prefix}{}", spec.name);

        // 限制单个命名空间最多声明的表数量
        {
            let guard = self.inner.read().expect("data registry lock poisoned");
            let existing_for_ns = guard
                .tables
                .values()
                .filter(|t| t.namespace == namespace && t.logical_name != logical_name)
                .count();
            if existing_for_ns >= MAX_TABLES_PER_OWNER {
                return Err(format!(
                    "命名空间 `{logical_prefix}` 声明的表数量超过上限 {MAX_TABLES_PER_OWNER}"
                ));
            }
        }

        // 构造安全 DDL（所有标识符已通过 is_valid_sql_ident 校验）
        let mut col_defs = vec![
            "\"id\" INTEGER PRIMARY KEY AUTOINCREMENT".to_string(),
            "\"created_at\" INTEGER NOT NULL DEFAULT 0".to_string(),
            "\"updated_at\" INTEGER NOT NULL DEFAULT 0".to_string(),
        ];
        for col in &spec.columns {
            col_defs.push(format!(
                "\"{}\" {} NOT NULL DEFAULT {}",
                col.name,
                col.col_type.sqlite_affinity(),
                col.col_type.default_sql_literal()
            ));
        }
        let create_sql = format!(
            "CREATE TABLE IF NOT EXISTS \"{}\" ({})",
            physical_name,
            col_defs.join(", ")
        );

        let mut tx = write_pool
            .begin()
            .await
            .map_err(|e| format!("开启建表事务失败: {e}"))?;
        sqlx::query(sqlx::AssertSqlSafe(create_sql))
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("建表 `{physical_name}` 失败: {e}"))?;

        // 增量加列迁移：对比 PRAGMA table_info，对新增列执行安全的 ALTER TABLE ADD COLUMN
        let pragma_sql = format!("PRAGMA table_info(\"{physical_name}\")");
        let existing_cols: HashSet<String> = sqlx::query(sqlx::AssertSqlSafe(pragma_sql))
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| format!("读取表结构 `{physical_name}` 失败: {e}"))?
            .into_iter()
            .filter_map(|r| r.try_get::<String, _>("name").ok())
            .collect();

        for col in &spec.columns {
            if !existing_cols.contains(&col.name) {
                let alter_sql = format!(
                    "ALTER TABLE \"{}\" ADD COLUMN \"{}\" {} NOT NULL DEFAULT {}",
                    physical_name,
                    col.name,
                    col.col_type.sqlite_affinity(),
                    col.col_type.default_sql_literal()
                );
                sqlx::query(sqlx::AssertSqlSafe(alter_sql))
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| format!("表 `{physical_name}` 新增列 `{}` 失败: {e}", col.name))?;
            }
        }
        tx.commit()
            .await
            .map_err(|e| format!("提交建表事务失败: {e}"))?;

        let registered = RegisteredTable {
            logical_name: logical_name.clone(),
            physical_name,
            namespace,
            read_policy: spec.read,
            write_policy: spec.write,
            columns: spec.columns,
        };

        let mut guard = self.inner.write().expect("data registry lock poisoned");
        guard
            .tables
            .insert(logical_name.clone(), registered.clone());

        // 自动注册 QueryRegistry 只读查询（list / get）
        for op in [QueryOp::List, QueryOp::Get] {
            let id = format!("{logical_name}.{}", op.as_str());
            guard.queries.insert(
                id.clone(),
                QueryEntry {
                    descriptor: QueryDescriptor {
                        id,
                        table_logical_name: logical_name.clone(),
                        operation: op.as_str().to_string(),
                        policy: registered.read_policy,
                    },
                    op,
                },
            );
        }

        // 自动注册 ActionRegistry 写入动作（create / update / delete）
        for op in [ActionOp::Create, ActionOp::Update, ActionOp::Delete] {
            let id = format!("{logical_name}.{}", op.as_str());
            guard.actions.insert(
                id.clone(),
                ActionEntry {
                    descriptor: ActionDescriptor {
                        id,
                        table_logical_name: logical_name.clone(),
                        operation: op.as_str().to_string(),
                        policy: registered.write_policy,
                    },
                    op,
                },
            );
        }

        Ok(registered)
    }

    /// 从 `.style` 主题包目录安全读取可选的 `data/tables.json` 并注册其中声明的所有表。
    pub async fn load_theme_tables_json(
        &self,
        write_pool: &SqlitePool,
        style_dir: &Path,
        theme_key: &str,
    ) -> Result<Vec<RegisteredTable>, String> {
        let data_dir = style_dir.join("data");
        let Ok(data_meta) = std::fs::symlink_metadata(&data_dir) else {
            return Ok(Vec::new());
        };
        if !data_meta.is_dir() || data_meta.file_type().is_symlink() {
            return Ok(Vec::new());
        }
        let tables_path = data_dir.join("tables.json");
        let Ok(file_meta) = std::fs::symlink_metadata(&tables_path) else {
            return Ok(Vec::new());
        };
        if !file_meta.is_file() || file_meta.file_type().is_symlink() {
            return Err("主题 data/tables.json 不能为符号链接或非常规文件".to_string());
        }
        if file_meta.len() > MAX_TABLES_MANIFEST_BYTES {
            return Err(format!(
                "主题 data/tables.json 大小超过上限 {} 字节",
                MAX_TABLES_MANIFEST_BYTES
            ));
        }
        let file = std::fs::File::open(&tables_path)
            .map_err(|e| format!("打开 data/tables.json 失败: {e}"))?;
        let mut buf = Vec::with_capacity(file_meta.len() as usize);
        file.take(MAX_TABLES_MANIFEST_BYTES + 1)
            .read_to_end(&mut buf)
            .map_err(|e| format!("读取 data/tables.json 失败: {e}"))?;
        if buf.len() as u64 > MAX_TABLES_MANIFEST_BYTES {
            return Err(format!(
                "主题 data/tables.json 大小超过上限 {} 字节",
                MAX_TABLES_MANIFEST_BYTES
            ));
        }
        let manifest: TablesManifest =
            serde_json::from_slice(&buf).map_err(|e| format!("解析 data/tables.json 失败: {e}"))?;

        let ns = OwnerNamespace::Theme(theme_key.to_string());
        let mut registered = Vec::with_capacity(manifest.tables.len());
        for spec in manifest.tables {
            let item = self.register_table(write_pool, ns.clone(), spec).await?;
            registered.push(item);
        }
        Ok(registered)
    }

    /// 列出所有已注册的表。
    pub fn list_tables(&self) -> Vec<RegisteredTable> {
        self.inner
            .read()
            .expect("data registry lock poisoned")
            .tables
            .values()
            .cloned()
            .collect()
    }

    /// 列出所有已注册的只读查询。
    pub fn list_queries(&self) -> Vec<QueryDescriptor> {
        self.inner
            .read()
            .expect("data registry lock poisoned")
            .queries
            .values()
            .map(|e| e.descriptor.clone())
            .collect()
    }

    /// 列出所有已注册的写入动作。
    pub fn list_actions(&self) -> Vec<ActionDescriptor> {
        self.inner
            .read()
            .expect("data registry lock poisoned")
            .actions
            .values()
            .map(|e| e.descriptor.clone())
            .collect()
    }

    /// **QueryRegistry**：在只读连接池 `read_pool` 上执行白名单查询（绝不产生写副作用）。
    pub async fn execute_query(
        &self,
        read_pool: &SqlitePool,
        query_id: &str,
        params: &Map<String, Value>,
        caller: &CallerContext,
    ) -> Result<Value, RegistryError> {
        let (entry, table) = {
            let guard = self.inner.read().expect("data registry lock poisoned");
            let entry =
                guard.queries.get(query_id).cloned().ok_or_else(|| {
                    RegistryError::NotFound(format!("未注册的查询: `{query_id}`"))
                })?;
            let table = guard
                .tables
                .get(&entry.descriptor.table_logical_name)
                .cloned()
                .ok_or_else(|| RegistryError::NotFound("关联表不存在".to_string()))?;
            (entry, table)
        };

        check_caller_policy(caller, entry.descriptor.policy)?;

        match entry.op {
            QueryOp::List => {
                let limit = params
                    .get("limit")
                    .and_then(parse_i64_param)
                    .unwrap_or(50)
                    .clamp(1, MAX_QUERY_LIMIT);
                let offset = params
                    .get("offset")
                    .and_then(parse_i64_param)
                    .unwrap_or(0)
                    .max(0);
                let order_col = params
                    .get("order_by")
                    .and_then(|v| v.as_str())
                    .filter(|c| {
                        *c == "id"
                            || *c == "created_at"
                            || *c == "updated_at"
                            || table.columns.iter().any(|col| col.name == *c)
                    })
                    .unwrap_or("id");
                let order_dir = match params
                    .get("order_dir")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_ascii_lowercase())
                    .as_deref()
                {
                    Some("asc") => "ASC",
                    _ => "DESC",
                };

                let select_sql = format!(
                    "SELECT * FROM \"{}\" ORDER BY \"{}\" {} LIMIT ?1 OFFSET ?2",
                    table.physical_name, order_col, order_dir
                );
                let count_sql = format!("SELECT COUNT(*) FROM \"{}\"", table.physical_name);

                let rows = sqlx::query(sqlx::AssertSqlSafe(select_sql))
                    .bind(limit)
                    .bind(offset)
                    .fetch_all(read_pool)
                    .await
                    .map_err(|e| RegistryError::Internal(format!("查询失败: {e}")))?;
                let total: (i64,) = sqlx::query_as(sqlx::AssertSqlSafe(count_sql))
                    .fetch_one(read_pool)
                    .await
                    .map_err(|e| RegistryError::Internal(format!("统计总数失败: {e}")))?;

                let items: Vec<Value> = rows.iter().map(|r| row_to_json(r, &table)).collect();
                Ok(serde_json::json!({
                    "items": items,
                    "total": total.0,
                    "limit": limit,
                    "offset": offset,
                }))
            }
            QueryOp::Get => {
                let id = params
                    .get("id")
                    .and_then(parse_i64_param)
                    .ok_or_else(|| RegistryError::BadRequest("缺少整数参数 `id`".to_string()))?;
                let select_sql = format!(
                    "SELECT * FROM \"{}\" WHERE \"id\" = ?1 LIMIT 1",
                    table.physical_name
                );
                let row = sqlx::query(sqlx::AssertSqlSafe(select_sql))
                    .bind(id)
                    .fetch_optional(read_pool)
                    .await
                    .map_err(|e| RegistryError::Internal(format!("查询单条记录失败: {e}")))?;
                Ok(match row {
                    Some(r) => serde_json::json!({ "item": row_to_json(&r, &table) }),
                    None => serde_json::json!({ "item": Value::Null }),
                })
            }
        }
    }

    /// **ActionRegistry**：在串行写连接池 `write_pool` 上以显式事务执行受控写/删操作。
    pub async fn execute_action(
        &self,
        write_pool: &SqlitePool,
        action_id: &str,
        payload: &Map<String, Value>,
        caller: &CallerContext,
    ) -> Result<Value, RegistryError> {
        let (entry, table) = {
            let guard = self.inner.read().expect("data registry lock poisoned");
            let entry =
                guard.actions.get(action_id).cloned().ok_or_else(|| {
                    RegistryError::NotFound(format!("未注册的动作: `{action_id}`"))
                })?;
            let table = guard
                .tables
                .get(&entry.descriptor.table_logical_name)
                .cloned()
                .ok_or_else(|| RegistryError::NotFound("关联表不存在".to_string()))?;
            (entry, table)
        };

        check_caller_policy(caller, entry.descriptor.policy)?;
        let now = now_unix_secs();

        match entry.op {
            ActionOp::Create => {
                let mut col_names = Vec::with_capacity(table.columns.len() + 2);
                let mut values = Vec::with_capacity(table.columns.len() + 2);
                col_names.push("\"created_at\"".to_string());
                values.push(BoundValue::Integer(now));
                col_names.push("\"updated_at\"".to_string());
                values.push(BoundValue::Integer(now));

                for col in &table.columns {
                    let coerced = coerce_column_value(col, payload.get(&col.name))?;
                    col_names.push(format!("\"{}\"", col.name));
                    values.push(coerced);
                }

                let placeholders: Vec<String> =
                    (1..=values.len()).map(|i| format!("?{i}")).collect();
                let insert_sql = format!(
                    "INSERT INTO \"{}\" ({}) VALUES ({})",
                    table.physical_name,
                    col_names.join(", "),
                    placeholders.join(", ")
                );

                let mut tx = write_pool
                    .begin()
                    .await
                    .map_err(|e| RegistryError::Internal(format!("开启写事务失败: {e}")))?;
                let mut q = sqlx::query(sqlx::AssertSqlSafe(insert_sql));
                for v in &values {
                    q = bind_value(q, v);
                }
                let res = q
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| RegistryError::Internal(format!("写入记录失败: {e}")))?;
                let new_id = res.last_insert_rowid();

                let fetch_sql = format!(
                    "SELECT * FROM \"{}\" WHERE \"id\" = ?1",
                    table.physical_name
                );
                let row = sqlx::query(sqlx::AssertSqlSafe(fetch_sql))
                    .bind(new_id)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(|e| RegistryError::Internal(format!("回读新记录失败: {e}")))?;
                tx.commit()
                    .await
                    .map_err(|e| RegistryError::Internal(format!("提交写事务失败: {e}")))?;

                Ok(serde_json::json!({
                    "id": new_id,
                    "item": row_to_json(&row, &table),
                }))
            }
            ActionOp::Update => {
                let id = payload
                    .get("id")
                    .and_then(parse_i64_param)
                    .ok_or_else(|| RegistryError::BadRequest("缺少整数参数 `id`".to_string()))?;

                let mut set_clauses = Vec::new();
                let mut values = Vec::new();
                for col in &table.columns {
                    if let Some(raw_val) = payload.get(&col.name) {
                        let coerced = coerce_column_value(col, Some(raw_val))?;
                        let idx = values.len() + 1;
                        set_clauses.push(format!("\"{}\" = ?{idx}", col.name));
                        values.push(coerced);
                    }
                }
                if set_clauses.is_empty() {
                    return Err(RegistryError::BadRequest(
                        "至少需要提供一个有效的待更新字段".to_string(),
                    ));
                }
                let upd_idx = values.len() + 1;
                set_clauses.push(format!("\"updated_at\" = ?{upd_idx}"));
                values.push(BoundValue::Integer(now));

                let id_idx = values.len() + 1;
                let update_sql = format!(
                    "UPDATE \"{}\" SET {} WHERE \"id\" = ?{id_idx}",
                    table.physical_name,
                    set_clauses.join(", ")
                );

                let mut tx = write_pool
                    .begin()
                    .await
                    .map_err(|e| RegistryError::Internal(format!("开启更新事务失败: {e}")))?;
                let mut q = sqlx::query(sqlx::AssertSqlSafe(update_sql));
                for v in &values {
                    q = bind_value(q, v);
                }
                q = q.bind(id);
                let res = q
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| RegistryError::Internal(format!("更新记录失败: {e}")))?;
                if res.rows_affected() == 0 {
                    return Err(RegistryError::NotFound(format!("记录 id={id} 不存在")));
                }
                let fetch_sql = format!(
                    "SELECT * FROM \"{}\" WHERE \"id\" = ?1",
                    table.physical_name
                );
                let row = sqlx::query(sqlx::AssertSqlSafe(fetch_sql))
                    .bind(id)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(|e| RegistryError::Internal(format!("回读更新记录失败: {e}")))?;
                tx.commit()
                    .await
                    .map_err(|e| RegistryError::Internal(format!("提交更新事务失败: {e}")))?;

                Ok(serde_json::json!({
                    "id": id,
                    "item": row_to_json(&row, &table),
                }))
            }
            ActionOp::Delete => {
                let id = payload
                    .get("id")
                    .and_then(parse_i64_param)
                    .ok_or_else(|| RegistryError::BadRequest("缺少整数参数 `id`".to_string()))?;

                let delete_sql =
                    format!("DELETE FROM \"{}\" WHERE \"id\" = ?1", table.physical_name);
                let mut tx = write_pool
                    .begin()
                    .await
                    .map_err(|e| RegistryError::Internal(format!("开启删除事务失败: {e}")))?;
                let res = sqlx::query(sqlx::AssertSqlSafe(delete_sql))
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| RegistryError::Internal(format!("删除记录失败: {e}")))?;
                tx.commit()
                    .await
                    .map_err(|e| RegistryError::Internal(format!("提交删除事务失败: {e}")))?;

                Ok(serde_json::json!({
                    "id": id,
                    "deleted": res.rows_affected() > 0,
                }))
            }
        }
    }
}

fn check_caller_policy(caller: &CallerContext, policy: AccessPolicy) -> Result<(), RegistryError> {
    if caller.satisfies(policy) {
        return Ok(());
    }
    match (caller, policy) {
        (CallerContext::Guest, AccessPolicy::Authenticated) => Err(RegistryError::Unauthorized(
            "请先登录后再执行该操作".to_string(),
        )),
        _ => Err(RegistryError::Forbidden(
            "当前账号无权限执行该操作".to_string(),
        )),
    }
}

fn parse_i64_param(v: &Value) -> Option<i64> {
    v.as_i64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
}

fn bind_value<'q>(
    query: sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments>,
    val: &'q BoundValue,
) -> sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments> {
    match val {
        BoundValue::Text(s) => query.bind(s.as_str()),
        BoundValue::Integer(i) => query.bind(*i),
        BoundValue::Real(f) => query.bind(*f),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    async fn mem_pool() -> SqlitePool {
        SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("sqlite memory pool")
    }

    #[test]
    fn sql_ident_and_namespace_validation_blocks_injection() {
        assert!(is_valid_sql_ident("friends"));
        assert!(is_valid_sql_ident("guest_note_2"));
        assert!(!is_valid_sql_ident(""));
        assert!(!is_valid_sql_ident("1bad"));
        assert!(!is_valid_sql_ident("BadCase"));
        assert!(!is_valid_sql_ident("a; DROP TABLE users;--"));
        assert!(!is_valid_sql_ident("select"));
        assert!(!is_valid_sql_ident("sqlite_master"));

        assert_eq!(
            sanitize_namespace_id("Material-Design-3").unwrap(),
            "material_design_3"
        );
        assert!(sanitize_namespace_id("bad;sql").is_err());
    }

    #[tokio::test]
    async fn table_query_and_action_registry_full_crud_and_access_control() {
        let pool = mem_pool().await;
        let reg = DataRegistry::new();

        let registered = reg
            .register_table(
                &pool,
                OwnerNamespace::Theme("Demo-Theme".to_string()),
                TableSpec {
                    name: "friends".to_string(),
                    read: AccessPolicy::Public,
                    write: AccessPolicy::Owner,
                    columns: vec![
                        ColumnSpec {
                            name: "title".to_string(),
                            col_type: ColumnType::Text,
                            required: true,
                            default: None,
                        },
                        ColumnSpec {
                            name: "pinned".to_string(),
                            col_type: ColumnType::Boolean,
                            required: false,
                            default: Some(Value::Bool(false)),
                        },
                        ColumnSpec {
                            name: "weight".to_string(),
                            col_type: ColumnType::Integer,
                            required: false,
                            default: Some(Value::from(10)),
                        },
                    ],
                },
            )
            .await
            .unwrap();

        assert_eq!(registered.logical_name, "theme.demo_theme.friends");
        assert_eq!(registered.physical_name, "theme_demo_theme_friends");
        assert_eq!(reg.list_queries().len(), 2);
        assert_eq!(reg.list_actions().len(), 3);

        // 访客无权写入 owner 策略表
        let mut create_payload = Map::new();
        create_payload.insert("title".to_string(), Value::String("Alice Blog".to_string()));
        create_payload.insert("pinned".to_string(), Value::Bool(true));

        let err = reg
            .execute_action(
                &pool,
                "theme.demo_theme.friends.create",
                &create_payload,
                &CallerContext::Guest,
            )
            .await
            .unwrap_err();
        assert!(matches!(err, RegistryError::Forbidden(_)));

        // 博主创建成功
        let owner = CallerContext::Owner {
            user_id: Some("owner-1".to_string()),
        };
        let created = reg
            .execute_action(
                &pool,
                "theme.demo_theme.friends.create",
                &create_payload,
                &owner,
            )
            .await
            .unwrap();
        let id = created["id"].as_i64().unwrap();
        assert_eq!(created["item"]["title"], "Alice Blog");
        assert_eq!(created["item"]["pinned"], true);
        assert_eq!(created["item"]["weight"], 10);

        // 访客可公开读取 list / get
        let listed = reg
            .execute_query(
                &pool,
                "theme.demo_theme.friends.list",
                &Map::new(),
                &CallerContext::Guest,
            )
            .await
            .unwrap();
        assert_eq!(listed["total"], 1);
        assert_eq!(listed["items"][0]["title"], "Alice Blog");

        let mut get_params = Map::new();
        get_params.insert("id".to_string(), Value::from(id));
        let fetched = reg
            .execute_query(
                &pool,
                "theme.demo_theme.friends.get",
                &get_params,
                &CallerContext::Guest,
            )
            .await
            .unwrap();
        assert_eq!(fetched["item"]["id"], id);

        // 博主更新
        let mut update_payload = Map::new();
        update_payload.insert("id".to_string(), Value::from(id));
        update_payload.insert(
            "title".to_string(),
            Value::String("Alice Updated".to_string()),
        );
        let updated = reg
            .execute_action(
                &pool,
                "theme.demo_theme.friends.update",
                &update_payload,
                &owner,
            )
            .await
            .unwrap();
        assert_eq!(updated["item"]["title"], "Alice Updated");

        // 博主删除
        let mut del_payload = Map::new();
        del_payload.insert("id".to_string(), Value::from(id));
        let deleted = reg
            .execute_action(
                &pool,
                "theme.demo_theme.friends.delete",
                &del_payload,
                &owner,
            )
            .await
            .unwrap();
        assert_eq!(deleted["deleted"], true);

        let listed_after = reg
            .execute_query(
                &pool,
                "theme.demo_theme.friends.list",
                &Map::new(),
                &CallerContext::Guest,
            )
            .await
            .unwrap();
        assert_eq!(listed_after["total"], 0);
    }

    #[tokio::test]
    async fn load_theme_tables_json_and_incremental_column_migration() {
        let pool = mem_pool().await;
        let reg = DataRegistry::new();

        let dir = std::env::temp_dir().join(format!(
            "sanctuary_tables_manifest_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("data")).unwrap();

        let manifest_v1 = serde_json::json!({
            "tables": [{
                "name": "bookmarks",
                "read": "public",
                "write": "authenticated",
                "columns": [
                    { "name": "label", "type": "text", "required": true }
                ]
            }]
        });
        std::fs::write(
            dir.join("data").join("tables.json"),
            manifest_v1.to_string(),
        )
        .unwrap();

        let loaded = reg
            .load_theme_tables_json(&pool, &dir, "NotePack")
            .await
            .unwrap();
        assert_eq!(loaded.len(), 1);

        // 升级 tables.json 新增列，验证增量 ALTER TABLE ADD COLUMN
        let manifest_v2 = serde_json::json!({
            "tables": [{
                "name": "bookmarks",
                "read": "public",
                "write": "authenticated",
                "columns": [
                    { "name": "label", "type": "text", "required": true },
                    { "name": "meta", "type": "json", "required": false }
                ]
            }]
        });
        std::fs::write(
            dir.join("data").join("tables.json"),
            manifest_v2.to_string(),
        )
        .unwrap();
        reg.load_theme_tables_json(&pool, &dir, "NotePack")
            .await
            .unwrap();

        // 已登录用户可写入 authenticated 策略表
        let user = CallerContext::Authenticated {
            user_id: "u1".to_string(),
        };
        let mut payload = Map::new();
        payload.insert("label".to_string(), Value::String("Rust Book".to_string()));
        payload.insert("meta".to_string(), serde_json::json!({"stars": 5}));
        let created = reg
            .execute_action(&pool, "theme.notepack.bookmarks.create", &payload, &user)
            .await
            .unwrap();
        assert_eq!(created["item"]["meta"]["stars"], 5);

        // 未登录访客被 401 Unauthorized 拦截
        let err = reg
            .execute_action(
                &pool,
                "theme.notepack.bookmarks.create",
                &payload,
                &CallerContext::Guest,
            )
            .await
            .unwrap_err();
        assert!(matches!(err, RegistryError::Unauthorized(_)));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
