//! # 数据持久化模块（`storage`）
//!
//! 采用双 SQLite 数据库分离用户认证与公开内容存储，并在 v2.0.0 中引入：
//! - [`DbPools`]：WAL 模式下 `write`（`max_connections = 1` 串行写）+ `read`（并发只读）读写分离连接池；
//! - `sqlx::migrate!` 版本化迁移与迁移前自动 `VACUUM INTO` 快照备份；
//! - [`db`]：用户账号、PBKDF2 密码哈希、会话与访客留言板数据库；
//! - [`content_db`]：说说、日志文章、相册、评论、点赞、匿名问答箱、`plugin_kv` 与 FTS5 全文检索；
//! - [`backup`]：基于 SQLite `VACUUM INTO` 的双库在线热备份与快照清理。

pub mod backup;
pub mod content_db;
pub mod data_registry;
pub mod db;

use chrono::Utc;
use sqlx::{SqlitePool, migrate::Migrator};
use std::path::Path;

/// SQLite 读写分离连接池对（WAL 模式）。
///
/// - `write`：`max_connections = 1` 串行写连接池，避免多插件并发写引发 `SQLITE_BUSY`；
/// - `read`：多连接并发只读连接池（`read_only(true)`；内存测试库可共享同一池）。
#[derive(Clone, Debug)]
pub struct DbPools {
    pub write: SqlitePool,
    pub read: SqlitePool,
}

impl DbPools {
    /// 以单个连接池构建（供内存测试库使用）。
    pub fn from_single(pool: SqlitePool) -> Self {
        Self {
            write: pool.clone(),
            read: pool,
        }
    }

    /// 获取串行写连接池。
    pub fn writer(&self) -> &SqlitePool {
        &self.write
    }

    /// 获取并发只读连接池。
    pub fn reader(&self) -> &SqlitePool {
        &self.read
    }

    /// 优雅关闭读写连接池。
    pub async fn close(&self) {
        self.read.close().await;
        self.write.close().await;
    }
}

/// 在执行 `sqlx::migrate!` 之前，若目标库已包含历史业务表且存在待执行的迁移版本，
/// 自动使用 `VACUUM INTO` 在 `<db_dir>/backups/` 下生成带时间戳的迁移前快照备份。
pub(crate) async fn backup_before_migration_if_needed(
    write_pool: &SqlitePool,
    db_dir: &Path,
    db_filename: &str,
    migrator: &Migrator,
) -> Result<Option<std::path::PathBuf>, String> {
    let user_tables: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name != '_sqlx_migrations'",
    )
    .fetch_one(write_pool)
    .await
    .unwrap_or((0,));

    // 全新空库无需迁移前备份
    if user_tables.0 == 0 {
        return Ok(None);
    }

    let has_mig_table: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = '_sqlx_migrations'",
    )
    .fetch_one(write_pool)
    .await
    .unwrap_or((0,));

    let applied_versions: std::collections::HashSet<i64> = if has_mig_table.0 > 0 {
        sqlx::query_as::<_, (i64,)>("SELECT version FROM _sqlx_migrations WHERE success = 1")
            .fetch_all(write_pool)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|r| r.0)
            .collect()
    } else {
        std::collections::HashSet::new()
    };

    let has_pending = migrator
        .iter()
        .any(|m| !applied_versions.contains(&m.version));
    if !has_pending {
        return Ok(None);
    }

    let stem = db_filename.strip_suffix(".db").unwrap_or(db_filename);
    let ts = Utc::now().format("%Y%m%d-%H%M%S-%3f");
    let backup_dir = db_dir.join("backups");
    let mut backup_path = backup_dir.join(format!("pre-migrate-{}-{}.db", stem, ts));
    if backup_path.exists() {
        let nonce = uuid::Uuid::new_v4().simple().to_string();
        backup_path = backup_dir.join(format!("pre-migrate-{}-{}-{}.db", stem, ts, &nonce[..8]));
    }
    backup::backup_pool_vacuum_into(write_pool, db_filename, &backup_path).await?;
    Ok(Some(backup_path))
}
