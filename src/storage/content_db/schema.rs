//! `zone_content.db` 初始化、连接池配置与表结构迁移。

use crate::config::ZONE_SOURCE_DIR;
use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
};
use std::{path::PathBuf, time::Duration};
use tokio::fs;

/// 在指定目录初始化 `zone_content.db`（返回可恢复错误）。
pub async fn try_init_content_db_in(db_dir: &std::path::Path) -> Result<SqlitePool, String> {
    for sub in ["image", "text", "diary", "comment"] {
        fs::create_dir_all(PathBuf::from(ZONE_SOURCE_DIR).join(sub))
            .await
            .ok();
    }
    fs::create_dir_all(db_dir)
        .await
        .map_err(|e| format!("创建内容数据库目录 {:?} 失败: {}", db_dir, e))?;

    let db_path = db_dir.join("zone_content.db");
    let opts = SqliteConnectOptions::new()
        .filename(&db_path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .busy_timeout(Duration::from_secs(5));

    let pool = SqlitePoolOptions::new()
        .max_connections(crate::db::sqlite_pool_max_connections())
        .connect_with(opts)
        .await
        .map_err(|e| format!("连接 {:?} 失败: {}", db_path, e))?;

    // 1. 说说表
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS moments (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            ts_dir TEXT NOT NULL,
            txt_url TEXT NOT NULL,
            images_json TEXT NOT NULL DEFAULT '[]',
            likes INTEGER NOT NULL DEFAULT 0,
            comments_json_url TEXT NOT NULL,
            created_at INTEGER NOT NULL
        );
        "#,
    )
    .execute(&pool)
    .await
    .map_err(|e| format!("创建 moments 表失败: {}", e))?;
    let _ = sqlx::query("ALTER TABLE moments ADD COLUMN source TEXT NOT NULL DEFAULT ''")
        .execute(&pool)
        .await;
    let _ = sqlx::query("ALTER TABLE moments ADD COLUMN external_id TEXT NOT NULL DEFAULT ''")
        .execute(&pool)
        .await;
    let _ = sqlx::query("ALTER TABLE moments ADD COLUMN quoted_json TEXT NOT NULL DEFAULT ''")
        .execute(&pool)
        .await;
    let _ = sqlx::query(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_moments_external_id ON moments(external_id) WHERE external_id != ''",
    )
    .execute(&pool)
    .await;

    // 2. 日志表（对齐 DiaryRecord：使用 markdown 与 updated_at，移除废弃的 title / images_json）
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS diaries (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            markdown TEXT NOT NULL DEFAULT '',
            ts_dir TEXT NOT NULL,
            md_url TEXT NOT NULL,
            likes INTEGER NOT NULL DEFAULT 0,
            comments_json_url TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL DEFAULT 0
        );
        "#,
    )
    .execute(&pool)
    .await
    .map_err(|e| format!("创建 diaries 表失败: {}", e))?;

    // 自动迁移旧版 diaries 表（兼容旧表 title NOT NULL 且缺少 markdown / updated_at）
    let cols: Vec<(i64, String, String, i64, Option<String>, i64)> =
        sqlx::query_as("PRAGMA table_info(diaries);")
            .fetch_all(&pool)
            .await
            .unwrap_or_default();
    let has_markdown = cols.iter().any(|c| c.1 == "markdown");
    if !cols.is_empty() && !has_markdown {
        sqlx::query("ALTER TABLE diaries RENAME TO diaries_old;")
            .execute(&pool)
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
                updated_at INTEGER NOT NULL DEFAULT 0
            );
            "#,
        )
        .execute(&pool)
        .await
        .map_err(|e| format!("重建 diaries 表失败: {}", e))?;

        let old_rows: Vec<(i64, String, String, i64, String, i64)> = sqlx::query_as(
            "SELECT id, ts_dir, md_url, likes, comments_json_url, created_at FROM diaries_old",
        )
        .fetch_all(&pool)
        .await
        .unwrap_or_default();

        for (id, ts_dir, md_url, likes, comments_json_url, created_at) in old_rows {
            let md_path = PathBuf::from(ZONE_SOURCE_DIR)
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
                .execute(&pool)
                .await;
        }

        sqlx::query("DROP TABLE diaries_old;")
            .execute(&pool)
            .await
            .ok();
    }

    // 3. 相册表（合并 photo_meta_json、last_upload_at、deleted_at）
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS albums (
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
            deleted_at INTEGER
        );
        "#,
    )
    .execute(&pool)
    .await
    .map_err(|e| format!("创建 albums 表失败: {}", e))?;

    // 4. 评论总表
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS comments (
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
        "#,
    )
    .execute(&pool)
    .await
    .map_err(|e| format!("创建 comments 表失败: {}", e))?;

    // 5. 主页动态流总表（合并 updated_at 与 views）
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS activities (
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
        "#,
    )
    .execute(&pool)
    .await
    .map_err(|e| format!("创建 activities 表失败: {}", e))?;

    // 6. 点赞记录表
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS likes (
            user_id TEXT NOT NULL,
            username TEXT NOT NULL DEFAULT '',
            target_type TEXT NOT NULL,
            target_id INTEGER NOT NULL,
            PRIMARY KEY (user_id, target_type, target_id)
        );
        "#,
    )
    .execute(&pool)
    .await
    .map_err(|e| format!("创建 likes 表失败: {}", e))?;

    // 7. 同步状态表（记录 X 最新已同步推文 ID 等）
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS sync_state (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL DEFAULT ''
        );
        "#,
    )
    .execute(&pool)
    .await
    .map_err(|e| format!("创建 sync_state 表失败: {}", e))?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS ama_questions (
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
    .execute(&pool)
    .await
    .map_err(|e| format!("创建 ama_questions 表失败: {}", e))?;

    // 常用查询索引
    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_comments_target ON comments(target_type, target_id);",
    )
    .execute(&pool)
    .await
    .ok();
    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_activities_target ON activities(target_type, target_id);",
    )
    .execute(&pool)
    .await
    .ok();
    // 兼容旧版 moments / comments / likes 表缺少列
    let _ = sqlx::query("ALTER TABLE moments ADD COLUMN updated_at INTEGER;")
        .execute(&pool)
        .await;
    let _ = sqlx::query("ALTER TABLE comments ADD COLUMN user_id TEXT NOT NULL DEFAULT '';")
        .execute(&pool)
        .await;
    let _ = sqlx::query("ALTER TABLE comments ADD COLUMN avatar_url TEXT NOT NULL DEFAULT '';")
        .execute(&pool)
        .await;
    let _ = sqlx::query("ALTER TABLE comments ADD COLUMN parent_id TEXT;")
        .execute(&pool)
        .await;
    let _ = sqlx::query("ALTER TABLE comments ADD COLUMN reply_to TEXT;")
        .execute(&pool)
        .await;
    let _ = sqlx::query("ALTER TABLE likes ADD COLUMN username TEXT NOT NULL DEFAULT '';")
        .execute(&pool)
        .await;
    // 确保 diaries 与 albums 在建表/迁移之后均包含 source、external_id 及唯一索引
    let _ = sqlx::query("ALTER TABLE diaries ADD COLUMN source TEXT NOT NULL DEFAULT ''")
        .execute(&pool)
        .await;
    let _ = sqlx::query("ALTER TABLE diaries ADD COLUMN external_id TEXT NOT NULL DEFAULT ''")
        .execute(&pool)
        .await;
    let _ = sqlx::query(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_diaries_external_id ON diaries(external_id) WHERE external_id != ''",
    )
    .execute(&pool)
    .await;
    let _ = sqlx::query("ALTER TABLE albums ADD COLUMN source TEXT NOT NULL DEFAULT ''")
        .execute(&pool)
        .await;
    let _ = sqlx::query("ALTER TABLE albums ADD COLUMN external_id TEXT NOT NULL DEFAULT ''")
        .execute(&pool)
        .await;
    let _ = sqlx::query(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_albums_external_id ON albums(external_id) WHERE external_id != ''",
    )
    .execute(&pool)
    .await;
    sqlx::query("CREATE INDEX IF NOT EXISTS idx_comments_user_id ON comments(user_id);")
        .execute(&pool)
        .await
        .ok();

    Ok(pool)
}

/// 初始化 `zone_source` 目录及 `zone_content.db`（返回 `Result`，推荐启动路径使用）。
pub async fn try_init_content_db() -> Result<SqlitePool, String> {
    let db_dir = crate::paths::db_dir();
    try_init_content_db_in(&db_dir).await
}

/// 初始化 `zone_source` 目录及 `zone_content.db`（1.x 兼容封装；新调用请优先使用 [`try_init_content_db`]）。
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
    .execute(&pool)
    .await
    .expect("init in-memory content_db schema failed");

    pool
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let pool = try_init_content_db_in(&valid_dir)
            .await
            .expect("valid db_dir should initialize zone_content.db");
        assert!(valid_dir.join("zone_content.db").is_file());
        pool.close().await;
        let _ = std::fs::remove_dir_all(&root);
    }
}
