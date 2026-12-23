//! `zone_content.db` 初始化、连接池配置与表结构迁移。

use crate::config::ZONE_SOURCE_DIR;
use sqlx::{
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
    SqlitePool,
};
use std::{path::PathBuf, time::Duration};
use tokio::fs;

/// 初始化 zone_source 目录及 zone_content.db
pub async fn init_content_db() -> SqlitePool {
    for sub in ["image", "text", "diary", "comment"] {
        fs::create_dir_all(PathBuf::from(ZONE_SOURCE_DIR).join(sub))
            .await
            .ok();
    }
    let db_dir = crate::paths::db_dir();
    fs::create_dir_all(&db_dir).await.ok();

    let opts = SqliteConnectOptions::new()
        .filename(db_dir.join("zone_content.db"))
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .busy_timeout(Duration::from_secs(5));

    let pool = SqlitePoolOptions::new()
        .max_connections(crate::db::sqlite_pool_max_connections())
        .connect_with(opts)
        .await
        .expect("连接 zone_source/database/zone_content.db 失败");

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
        .expect("创建 moments 表失败");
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
        .expect("创建 diaries 表失败");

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
            .expect("重命名旧 diaries 表失败");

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
            .expect("重建 diaries 表失败");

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
        .expect("创建 albums 表失败");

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
        .expect("创建 comments 表失败");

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
        .expect("创建 activities 表失败");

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
        .expect("创建 likes 表失败");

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
        .expect("创建 sync_state 表失败");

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
        .expect("创建 ama_questions 表失败");

    // 常用查询索引
    sqlx::query("CREATE INDEX IF NOT EXISTS idx_comments_target ON comments(target_type, target_id);")
        .execute(&pool)
        .await
        .ok();
    sqlx::query("CREATE INDEX IF NOT EXISTS idx_activities_target ON activities(target_type, target_id);")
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



    pool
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
