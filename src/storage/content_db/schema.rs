//! `zone_content.db` 初始化、读写分离连接池配置与版本化表结构迁移（`sqlx::migrate!`）。

use crate::config::ZONE_SOURCE_DIR;
use crate::storage::DbPools;
use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
};
use std::{path::Path, time::Duration};
use tokio::fs;

static CONTENT_MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations/content");

/// 在指定连接池上执行内容库版本化迁移（生产库与测试库共用同一套脚本）。
pub async fn run_content_migrations(pool: &SqlitePool) -> Result<(), String> {
    CONTENT_MIGRATOR
        .run(pool)
        .await
        .map_err(|e| format!("执行内容数据库迁移失败: {}", e))
}

/// 兼容 v1.3.0 之前更老的历史数据库（补齐 0001_init 基线所需字段与旧版 diaries 表结构）。
/// 全新空库或已是 v1.3.0+ 的数据库会直接跳过。
async fn ensure_legacy_v1_content_schema(
    pool: &SqlitePool,
    zone_source_dir: &Path,
) -> Result<(), String> {
    let table_cols = |table: &'static str| async move {
        let sql = match table {
            "moments" => "PRAGMA table_info(moments);",
            "diaries" => "PRAGMA table_info(diaries);",
            "albums" => "PRAGMA table_info(albums);",
            "comments" => "PRAGMA table_info(comments);",
            "likes" => "PRAGMA table_info(likes);",
            _ => return Vec::new(),
        };
        sqlx::query_as::<_, (i64, String, String, i64, Option<String>, i64)>(sql)
            .fetch_all(pool)
            .await
            .unwrap_or_default()
    };

    // 旧版 moments 补列
    let m_cols = table_cols("moments").await;
    if !m_cols.is_empty() {
        let has = |n: &str| m_cols.iter().any(|c| c.1 == n);
        if !has("updated_at") {
            let _ = sqlx::query("ALTER TABLE moments ADD COLUMN updated_at INTEGER;")
                .execute(pool)
                .await;
        }
        if !has("source") {
            let _ = sqlx::query("ALTER TABLE moments ADD COLUMN source TEXT NOT NULL DEFAULT ''")
                .execute(pool)
                .await;
        }
        if !has("external_id") {
            let _ =
                sqlx::query("ALTER TABLE moments ADD COLUMN external_id TEXT NOT NULL DEFAULT ''")
                    .execute(pool)
                    .await;
        }
        if !has("quoted_json") {
            let _ =
                sqlx::query("ALTER TABLE moments ADD COLUMN quoted_json TEXT NOT NULL DEFAULT ''")
                    .execute(pool)
                    .await;
        }
    }

    // 旧版 diaries 无 markdown 列时重建并从磁盘回填
    let d_cols = table_cols("diaries").await;
    if !d_cols.is_empty() {
        let has = |n: &str| d_cols.iter().any(|c| c.1 == n);
        if !has("markdown") {
            sqlx::query("ALTER TABLE diaries RENAME TO diaries_old;")
                .execute(pool)
                .await
                .map_err(|e| format!("重命名旧 diaries 表失败: {}", e))?;
            sqlx::query(
                r#"
                CREATE TABLE diaries (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    markdown TEXT NOT NULL DEFAULT '',
                    ts_dir TEXT NOT NULL,
                    md_url TEXT NOT NULL,
                    likes INTEGER NOT NULL DEFAULT 0,
                    comments_json_url TEXT NOT NULL,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL DEFAULT 0,
                    source TEXT NOT NULL DEFAULT '',
                    external_id TEXT NOT NULL DEFAULT ''
                );
                "#,
            )
            .execute(pool)
            .await
            .map_err(|e| format!("重建 diaries 表失败: {}", e))?;

            let old_rows: Vec<(i64, String, String, i64, String, i64)> = sqlx::query_as(
                "SELECT id, ts_dir, md_url, likes, comments_json_url, created_at FROM diaries_old",
            )
            .fetch_all(pool)
            .await
            .unwrap_or_default();

            for (id, ts_dir, md_url, likes, comments_json_url, created_at) in old_rows {
                let md_path = zone_source_dir
                    .join("diary")
                    .join(&ts_dir)
                    .join("content.md");
                let markdown = fs::read_to_string(&md_path).await.unwrap_or_default();
                let _ = sqlx::query(
                    "INSERT INTO diaries (id, markdown, ts_dir, md_url, likes, comments_json_url, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
                )
                .bind(id)
                .bind(&markdown)
                .bind(&ts_dir)
                .bind(&md_url)
                .bind(likes)
                .bind(&comments_json_url)
                .bind(created_at)
                .execute(pool)
                .await;
            }
            let _ = sqlx::query("DROP TABLE diaries_old;").execute(pool).await;
        } else {
            if !has("source") {
                let _ =
                    sqlx::query("ALTER TABLE diaries ADD COLUMN source TEXT NOT NULL DEFAULT ''")
                        .execute(pool)
                        .await;
            }
            if !has("external_id") {
                let _ = sqlx::query(
                    "ALTER TABLE diaries ADD COLUMN external_id TEXT NOT NULL DEFAULT ''",
                )
                .execute(pool)
                .await;
            }
        }
    }

    // 旧版 albums / comments / likes 补列
    let a_cols = table_cols("albums").await;
    if !a_cols.is_empty() {
        let has = |n: &str| a_cols.iter().any(|c| c.1 == n);
        if !has("source") {
            let _ = sqlx::query("ALTER TABLE albums ADD COLUMN source TEXT NOT NULL DEFAULT ''")
                .execute(pool)
                .await;
        }
        if !has("external_id") {
            let _ =
                sqlx::query("ALTER TABLE albums ADD COLUMN external_id TEXT NOT NULL DEFAULT ''")
                    .execute(pool)
                    .await;
        }
    }

    let c_cols = table_cols("comments").await;
    if !c_cols.is_empty() {
        let has = |n: &str| c_cols.iter().any(|c| c.1 == n);
        if !has("user_id") {
            let _ =
                sqlx::query("ALTER TABLE comments ADD COLUMN user_id TEXT NOT NULL DEFAULT '';")
                    .execute(pool)
                    .await;
        }
        if !has("avatar_url") {
            let _ =
                sqlx::query("ALTER TABLE comments ADD COLUMN avatar_url TEXT NOT NULL DEFAULT '';")
                    .execute(pool)
                    .await;
        }
        if !has("parent_id") {
            let _ = sqlx::query("ALTER TABLE comments ADD COLUMN parent_id TEXT;")
                .execute(pool)
                .await;
        }
        if !has("reply_to") {
            let _ = sqlx::query("ALTER TABLE comments ADD COLUMN reply_to TEXT;")
                .execute(pool)
                .await;
        }
    }

    let l_cols = table_cols("likes").await;
    if !l_cols.is_empty() && !l_cols.iter().any(|c| c.1 == "username") {
        let _ = sqlx::query("ALTER TABLE likes ADD COLUMN username TEXT NOT NULL DEFAULT '';")
            .execute(pool)
            .await;
    }

    Ok(())
}

/// 将 v1.3 遗留在 `zone_source/text/{ts_dir}/content.txt` 的说说正文回填至 `moments.content`
/// （同时触发 `moments_fts_au` 更新 FTS5 全文索引）。
pub(crate) async fn backfill_moments_content_from_disk(
    pool: &SqlitePool,
    zone_source_dir: &Path,
) -> usize {
    let rows: Vec<(i64, String)> =
        sqlx::query_as("SELECT id, ts_dir FROM moments WHERE content = '' AND ts_dir != ''")
            .fetch_all(pool)
            .await
            .unwrap_or_default();

    let mut updated = 0usize;
    for (id, ts_dir) in rows {
        let path = zone_source_dir
            .join("text")
            .join(&ts_dir)
            .join("content.txt");
        if let Ok(text) = fs::read_to_string(&path).await
            && !text.is_empty()
            && sqlx::query("UPDATE moments SET content = ?1 WHERE id = ?2 AND content = ''")
                .bind(&text)
                .bind(id)
                .execute(pool)
                .await
                .is_ok()
        {
            updated += 1;
        }
    }
    updated
}

/// 在指定目录初始化 `zone_content.db` 读写分离连接池对（`write` 串行单连接 + `read` 并发只读）。
pub async fn try_init_content_db_pools_in(db_dir: &Path) -> Result<DbPools, String> {
    try_init_content_db_pools_with_zone_dir(db_dir, Path::new(ZONE_SOURCE_DIR)).await
}

async fn try_init_content_db_pools_with_zone_dir(
    db_dir: &Path,
    zone_source_dir: &Path,
) -> Result<DbPools, String> {
    for sub in ["image", "text", "diary", "comment"] {
        fs::create_dir_all(zone_source_dir.join(sub)).await.ok();
    }
    fs::create_dir_all(db_dir)
        .await
        .map_err(|e| format!("创建内容数据库目录 {:?} 失败: {}", db_dir, e))?;

    let db_path = db_dir.join("zone_content.db");
    let write_opts = SqliteConnectOptions::new()
        .filename(&db_path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .busy_timeout(Duration::from_secs(5))
        .foreign_keys(true);

    let write_pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(write_opts)
        .await
        .map_err(|e| format!("连接 {:?} 失败: {}", db_path, e))?;

    ensure_legacy_v1_content_schema(&write_pool, zone_source_dir).await?;
    crate::storage::backup_before_migration_if_needed(
        &write_pool,
        db_dir,
        "zone_content.db",
        &CONTENT_MIGRATOR,
    )
    .await?;
    run_content_migrations(&write_pool).await?;

    let backfilled = backfill_moments_content_from_disk(&write_pool, zone_source_dir).await;
    if backfilled > 0 {
        crate::logger::info(format!(
            "[DB] 已从磁盘 content.txt 自动回填 {} 条历史说说正文至 SQLite 与 FTS5 索引",
            backfilled
        ));
    }

    let read_opts = SqliteConnectOptions::new()
        .filename(&db_path)
        .read_only(true)
        .create_if_missing(false)
        .busy_timeout(Duration::from_secs(5))
        .foreign_keys(true);

    let read_pool = SqlitePoolOptions::new()
        .max_connections(crate::db::sqlite_pool_max_connections())
        .connect_with(read_opts)
        .await
        .map_err(|e| format!("连接只读内容库 {:?} 失败: {}", db_path, e))?;

    Ok(DbPools {
        write: write_pool,
        read: read_pool,
    })
}

/// 初始化 `zone_source` 目录及 `zone_content.db` 读写分离连接池对（推荐主服务启动路径使用）。
pub async fn try_init_content_db_pools() -> Result<DbPools, String> {
    let db_dir = crate::paths::db_dir();
    try_init_content_db_pools_in(&db_dir).await
}

/// 在指定目录初始化 `zone_content.db`（返回串行写连接池）。
pub async fn try_init_content_db_in(db_dir: &Path) -> Result<SqlitePool, String> {
    let pools = try_init_content_db_pools_in(db_dir).await?;
    pools.read.close().await;
    Ok(pools.write)
}

/// 初始化 `zone_source` 目录及 `zone_content.db`（返回 `Result`，单池路径使用）。
pub async fn try_init_content_db() -> Result<SqlitePool, String> {
    let db_dir = crate::paths::db_dir();
    try_init_content_db_in(&db_dir).await
}

/// 初始化 `zone_source` 目录及 `zone_content.db`（1.x 兼容封装；新调用请优先使用 [`try_init_content_db_pools`]）。
pub async fn init_content_db() -> SqlitePool {
    try_init_content_db()
        .await
        .unwrap_or_else(|e| panic!("{}", e))
}

#[cfg(test)]
pub(super) async fn new_test_pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("connect in-memory content_db failed");
    run_content_migrations(&pool)
        .await
        .expect("run content migrations on in-memory test pool failed");
    pool
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[tokio::test]
    async fn try_init_content_db_in_returns_err_on_invalid_dir_and_ok_on_valid_dir() {
        let root = std::env::temp_dir().join(format!(
            "sanctuary-content-db-init-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let file_as_dir = root.join("not_a_dir");
        std::fs::write(&file_as_dir, b"occupied").unwrap();
        assert!(try_init_content_db_in(&file_as_dir).await.is_err());

        let valid_dir = root.join("db");
        let pools = try_init_content_db_pools_with_zone_dir(&valid_dir, &root.join("zone"))
            .await
            .expect("valid db_dir should initialize zone_content.db");
        assert!(valid_dir.join("zone_content.db").is_file());
        // 读连接池应拒绝写入，写连接池正常写入
        assert!(
            sqlx::query("INSERT INTO plugin_kv (plugin_id, key, value, updated_at) VALUES ('t', 'k', 'v', 1)")
                .execute(pools.reader())
                .await
                .is_err()
        );
        sqlx::query(
            "INSERT INTO plugin_kv (plugin_id, key, value, updated_at) VALUES ('t', 'k', 'v', 1)",
        )
        .execute(pools.writer())
        .await
        .expect("write pool should accept writes");
        let val: (String,) =
            sqlx::query_as("SELECT value FROM plugin_kv WHERE plugin_id = 't' AND key = 'k'")
                .fetch_one(pools.reader())
                .await
                .expect("read pool should observe committed writes");
        assert_eq!(val.0, "v");

        pools.close().await;
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn v1_3_database_migrates_with_backup_content_backfill_fts5_and_composite_unique() {
        let root = std::env::temp_dir().join(format!(
            "sanctuary-v13-migrate-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let db_dir = root.join("db");
        let zone_dir = root.join("zone");
        std::fs::create_dir_all(&db_dir).unwrap();
        std::fs::create_dir_all(zone_dir.join("text").join("m_legacy")).unwrap();
        std::fs::write(
            zone_dir.join("text").join("m_legacy").join("content.txt"),
            "v1.3 历史说说正文：樱花季散步记录",
        )
        .unwrap();

        // 构造一个真实 v1.3.0 格式的 zone_content.db（无 _sqlx_migrations、无 moments.content、单列 external_id 索引）
        let db_path = db_dir.join("zone_content.db");
        let opts = SqliteConnectOptions::new()
            .filename(&db_path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal);
        let legacy_pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(opts)
            .await
            .unwrap();
        sqlx::query(
            r#"
            CREATE TABLE moments (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                ts_dir TEXT NOT NULL,
                txt_url TEXT NOT NULL,
                images_json TEXT NOT NULL DEFAULT '[]',
                likes INTEGER NOT NULL DEFAULT 0,
                comments_json_url TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                updated_at INTEGER,
                source TEXT NOT NULL DEFAULT '',
                external_id TEXT NOT NULL DEFAULT '',
                quoted_json TEXT NOT NULL DEFAULT ''
            );
            CREATE UNIQUE INDEX idx_moments_external_id ON moments(external_id) WHERE external_id != '';
            CREATE TABLE diaries (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                markdown TEXT NOT NULL DEFAULT '',
                ts_dir TEXT NOT NULL,
                md_url TEXT NOT NULL,
                likes INTEGER NOT NULL DEFAULT 0,
                comments_json_url TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL DEFAULT 0,
                source TEXT NOT NULL DEFAULT '',
                external_id TEXT NOT NULL DEFAULT ''
            );
            CREATE TABLE albums (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                album_name TEXT NOT NULL,
                description TEXT NOT NULL DEFAULT '',
                ts_dir TEXT NOT NULL,
                album_url TEXT NOT NULL,
                image_count INTEGER NOT NULL DEFAULT 0,
                images_json TEXT NOT NULL DEFAULT '[]',
                photo_meta_json TEXT NOT NULL DEFAULT '{}',
                likes INTEGER NOT NULL DEFAULT 0,
                comments_json_url TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                last_upload_at INTEGER NOT NULL DEFAULT 0,
                deleted_at INTEGER,
                source TEXT NOT NULL DEFAULT '',
                external_id TEXT NOT NULL DEFAULT ''
            );
            CREATE TABLE comments (
                comment_uid TEXT PRIMARY KEY,
                target_type TEXT NOT NULL,
                target_id INTEGER NOT NULL,
                user_id TEXT NOT NULL DEFAULT '',
                username TEXT NOT NULL,
                avatar_url TEXT NOT NULL DEFAULT '',
                content TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                parent_id TEXT,
                reply_to TEXT
            );
            CREATE TABLE activities (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                kind TEXT NOT NULL,
                target_type TEXT NOT NULL,
                target_id INTEGER NOT NULL,
                title TEXT NOT NULL DEFAULT '',
                summary TEXT NOT NULL DEFAULT '',
                images_json TEXT NOT NULL DEFAULT '[]',
                created_at INTEGER NOT NULL,
                updated_at INTEGER,
                views INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE likes (
                user_id TEXT NOT NULL,
                username TEXT NOT NULL DEFAULT '',
                target_type TEXT NOT NULL,
                target_id INTEGER NOT NULL,
                PRIMARY KEY (user_id, target_type, target_id)
            );
            CREATE TABLE sync_state (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL DEFAULT ''
            );
            CREATE TABLE ama_questions (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                user_id TEXT NOT NULL DEFAULT '',
                question TEXT NOT NULL,
                answer TEXT NOT NULL DEFAULT '',
                card_style TEXT NOT NULL DEFAULT 'default',
                avatar_bg TEXT NOT NULL DEFAULT '#7C6FE6',
                views INTEGER NOT NULL DEFAULT 0,
                likes INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL,
                answered_at INTEGER NOT NULL DEFAULT 0
            );
            "#,
        )
        .execute(&legacy_pool)
        .await
        .unwrap();

        sqlx::query(
            "INSERT INTO moments (ts_dir, txt_url, images_json, likes, comments_json_url, created_at, source, external_id)
             VALUES ('m_legacy', '/zone_source/text/m_legacy/content.txt', '[]', 3, '', 1700000000, 'x', 'ext-100')",
        )
        .execute(&legacy_pool)
        .await
        .unwrap();
        legacy_pool.close().await;

        // 执行 v2 初始化与自动迁移
        let pools = try_init_content_db_pools_with_zone_dir(&db_dir, &zone_dir)
            .await
            .expect("v1.3 -> v2 migration should succeed");

        // 1. 应已自动生成迁移前快照备份
        let backups: Vec<PathBuf> = std::fs::read_dir(db_dir.join("backups"))
            .unwrap()
            .filter_map(|e| e.ok().map(|x| x.path()))
            .filter(|p| {
                p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                    n.starts_with("pre-migrate-zone_content-") && n.ends_with(".db")
                })
            })
            .collect();
        assert_eq!(backups.len(), 1, "应生成一份迁移前快照备份");

        // 2. 历史说说正文应已从 content.txt 回填到 SQLite 且可被 FTS5 检出
        let (content,): (String,) =
            sqlx::query_as("SELECT content FROM moments WHERE ts_dir = 'm_legacy'")
                .fetch_one(pools.reader())
                .await
                .unwrap();
        assert_eq!(content, "v1.3 历史说说正文：樱花季散步记录");

        let hits = crate::content_db::search_content(pools.reader(), "樱花季", 10).await;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].kind, "moment");

        // 3. 联合唯一键 UNIQUE(source, external_id) 允许不同插件使用相同 external_id，但禁止同源重复
        sqlx::query(
            "INSERT INTO moments (content, ts_dir, txt_url, images_json, likes, comments_json_url, created_at, source, external_id)
             VALUES ('不同插件同ID', '', '', '[]', 0, '', 1700000001, 'qzone', 'ext-100')",
        )
        .execute(pools.writer())
        .await
        .expect("不同 source 允许相同 external_id");

        assert!(
            sqlx::query(
                "INSERT INTO moments (content, ts_dir, txt_url, images_json, likes, comments_json_url, created_at, source, external_id)
                 VALUES ('同源冲突', '', '', '[]', 0, '', 1700000002, 'x', 'ext-100')",
            )
            .execute(pools.writer())
            .await
            .is_err(),
            "同 source 同 external_id 必须触发唯一约束"
        );

        pools.close().await;
        let _ = std::fs::remove_dir_all(&root);
    }
}
