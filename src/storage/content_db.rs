//! # 站点内容数据库模块（`zone_content.db`）
//!
//! 基于 SQLite（`sqlx`）持久化管理说说、日志、相册（含回收站与单图描述）、动态流、
//! 评论、点赞、提问箱（AMA）及外部平台同步去重状态，并提供首页混合时间线分页查询。

use crate::config::ZONE_SOURCE_DIR;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use serde::{Deserialize, Serialize};
use sqlx::{
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
    FromRow, SqlitePool,
};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::fs;

static COMMENT_COUNTER: AtomicU64 = AtomicU64::new(1);

use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PhotoMeta {
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub uploaded_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct ActivityRecord {
    pub id: i64,
    pub kind: String,        // "moment" | "diary" | "album_create" | "album_append"
    pub target_type: String, // "moment" | "diary" | "album"
    pub target_id: i64,
    pub title: String,
    pub summary: String,
    pub images_json: String,
    pub created_at: i64,
    pub updated_at: Option<i64>, // None 表示未修改，Some(ts) 表示修改时间戳
    pub views: i64,              // 浏览次数
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActivityFeedItem {
    pub id: i64,
    pub kind: String,
    pub target_type: String,
    pub target_id: i64,
    pub title: String,
    pub summary: String,
    pub images: Vec<String>,
    pub likes: i64,
    pub comments: Vec<CommentRecord>,
    pub created_at: i64,
    pub updated_at: Option<i64>, // None 表示未修改，Some(ts) 表示修改时间戳
    pub views: i64,              // 浏览次数
    pub tags: Vec<String>,           // 补上这一行（注意类型与你代码里的用法一致）
    pub preview_images: Vec<String>, // 补上这一行
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct MomentRecord {
    pub id: i64,
    pub ts_dir: String,
    pub txt_url: String,
    pub images_json: String,
    pub likes: i64,
    pub comments_json_url: String,
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: Option<i64>,
    #[serde(default)]
    #[sqlx(default)]
    pub source: String,
    #[serde(default)]
    #[sqlx(default)]
    pub external_id: String,
    #[serde(default)]
    #[sqlx(default)]
    pub quoted_json: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct QuotedTweet {
    pub id: String,
    #[serde(default)]
    pub author_name: String,
    #[serde(default)]
    pub author_username: String,
    #[serde(default)]
    pub author_avatar: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub media_urls: Vec<String>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub quoted: Option<Box<QuotedTweet>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct DiaryRecord {
    pub id: i64,
    pub markdown: String,
    pub ts_dir: String,
    pub md_url: String,
    pub likes: i64,
    pub comments_json_url: String,
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
    #[serde(default)]
    #[sqlx(default)]
    pub source: String,
    #[serde(default)]
    #[sqlx(default)]
    pub external_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct AlbumRecord {
    pub id: i64,
    pub album_name: String,
    #[serde(default)]
    pub description: String,
    pub ts_dir: String,
    pub album_url: String,
    pub image_count: i64,
    pub images_json: String,
    #[serde(default)]
    pub photo_meta_json: String,
    pub likes: i64,
    pub comments_json_url: String,
    pub created_at: i64,
    #[serde(default)]
    pub last_upload_at: i64,
    #[serde(default)]
    pub deleted_at: Option<i64>,
    #[serde(default)]
    #[sqlx(default)]
    pub source: String,
    #[serde(default)]
    #[sqlx(default)]
    pub external_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct CommentRecord {
    pub comment_uid: String,
    pub target_type: String, // "moment" | "diary" | "album"
    pub target_id: i64,
    #[serde(default)]
    pub user_id: String,
    pub username: String,
    pub content: String,
    pub created_at: i64,
    pub avatar_url: String,
    #[serde(default)]
    pub parent_id: Option<String>,
    #[serde(default)]
    pub reply_to: Option<String>,
}

#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct AmaRecord {
    pub id: i64,
    pub user_id: String,
    pub question: String,
    pub answer: String,
    pub card_style: String,
    pub avatar_bg: String,
    pub views: i64,
    pub likes: i64,
    pub created_at: i64,
    pub answered_at: i64,
}

/// 供客户端全量同步的富结构体（含文本/MD 实际内容，方便客户端直接展示）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MomentSyncItem {
    pub id: i64,
    pub text: String,
    pub txt_url: String,
    pub images: Vec<String>,
    pub likes: i64,
    pub liked_users: Vec<String>, // 新增：点赞用户名列表
    pub comments_json_url: String,
    pub created_at: i64,
    pub updated_at: Option<i64>, // 新增：编辑时间（None 表示未编辑过）
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub external_id: String,
    #[serde(default)]
    pub quoted_json: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiarySyncItem {
    pub id: i64,
    pub title: String,
    pub markdown: String,
    pub md_url: String,
    pub images: Vec<String>,
    pub likes: i64,
    pub comments_json_url: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlbumSyncItem {
    pub id: i64,
    pub album_name: String,
    #[serde(default)]
    pub description: String,
    pub album_url: String,
    pub image_count: i64,
    pub images: Vec<String>,
    pub likes: i64,
    pub comments_json_url: String,
    pub created_at: i64,
    #[serde(default)]
    pub last_upload_at: i64,
    #[serde(default)]
    pub deleted_at: Option<i64>,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub external_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CommentIndexFile {
    pub comment_uids: Vec<String>,
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn new_uid() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

fn generate_comment_uid() -> String {
    const CHARSET: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    let mut seed = nanos ^ COMMENT_COUNTER.fetch_add(1, Ordering::Relaxed).wrapping_mul(0x9E3779B97F4A7C15);
    let mut uid = String::with_capacity(12);
    for _ in 0..12 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        uid.push(CHARSET[(seed as usize) % CHARSET.len()] as char);
    }
    uid
}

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

async fn write_empty_comments_json(dir: &Path) -> Result<(), String> {
    let init = CommentIndexFile {
        comment_uids: Vec::new(),
    };
    let text = serde_json::to_string_pretty(&init).map_err(|e| e.to_string())?;
    fs::write(dir.join("comments.json"), text)
        .await
        .map_err(|e| e.to_string())
}

async fn save_base64_images(dir: &Path, url_prefix: &str, images_b64: &[String]) -> Result<Vec<String>, String> {
    let mut urls = Vec::with_capacity(images_b64.len());

    for (idx, b64) in images_b64.iter().enumerate() {
        if b64.starts_with('/') || b64.starts_with("http") {
            urls.push(b64.clone());
            continue;
        }
        let clean = b64.split(',').last().unwrap_or(b64).trim();
        let bytes = BASE64
            .decode(clean)
            .map_err(|e| format!("第 {} 张图片 Base64 解码失败: {}", idx + 1, e))?;
        let filename = format!("{}.jpg", new_uid());
        fs::write(dir.join(&filename), bytes)
            .await
            .map_err(|e| e.to_string())?;
        urls.push(format!("{}/{}", url_prefix, filename));
    }
    Ok(urls)
}

/// 创建说说：自动在 zone_source/text/{ts} 创建目录、content.txt、配图及 comments.json
pub async fn create_moment(
    pool: &SqlitePool,
    text: &str,
    images_b64: &[String],
) -> Result<i64, String> {
    let ts = now_secs();
    let ts_dir = new_uid();
    let dir = PathBuf::from(ZONE_SOURCE_DIR).join("text").join(&ts_dir);
    fs::create_dir_all(&dir).await.map_err(|e| e.to_string())?;

    fs::write(dir.join("content.txt"), text)
        .await
        .map_err(|e| e.to_string())?;
    write_empty_comments_json(&dir).await?;

    let url_prefix = format!("/{}/text/{}", ZONE_SOURCE_DIR, ts_dir);
    let image_urls = save_base64_images(&dir, &url_prefix, images_b64).await?;
    let images_json = serde_json::to_string(&image_urls).unwrap_or_else(|_| "[]".into());
    let txt_url = format!("{}/content.txt", url_prefix);
    let comments_json_url = format!("{}/comments.json", url_prefix);

    let res = sqlx::query(
        "INSERT INTO moments (ts_dir, txt_url, images_json, likes, comments_json_url, created_at)
         VALUES (?1, ?2, ?3, 0, ?4, ?5)",
    )
        .bind(&ts_dir)
        .bind(&txt_url)
        .bind(&images_json)
        .bind(&comments_json_url)
        .bind(ts)
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;

    let id = res.last_insert_rowid();
    record_activity(pool, "moment", "moment", id, "", text, &images_json, ts).await;
    Ok(id)
}

/// 从 X（Twitter）同步推文创建说说（按 external_id 自动去重）
pub async fn create_x_moment(
    pool: &SqlitePool,
    external_id: &str,
    text: &str,
    image_urls: &[String],
    created_at: i64,
    quoted_json: &str,
) -> Result<Option<i64>, String> {
    let ext_id = external_id.trim();
    if ext_id.is_empty() {
        return Ok(None);
    }
    let exists: Option<(i64,)> =
        sqlx::query_as("SELECT id FROM moments WHERE external_id = ?1 LIMIT 1")
            .bind(ext_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| e.to_string())?;
    if exists.is_some() {
        return Ok(None);
    }

    let ts_dir = new_uid();
    let dir = PathBuf::from(ZONE_SOURCE_DIR).join("text").join(&ts_dir);
    fs::create_dir_all(&dir).await.map_err(|e| e.to_string())?;
    fs::write(dir.join("content.txt"), text)
        .await
        .map_err(|e| e.to_string())?;
    write_empty_comments_json(&dir).await?;

    let url_prefix = format!("/{}/text/{}", ZONE_SOURCE_DIR, ts_dir);
    let images_json = serde_json::to_string(image_urls).unwrap_or_else(|_| "[]".into());
    let txt_url = format!("{}/content.txt", url_prefix);
    let comments_json_url = format!("{}/comments.json", url_prefix);

    let res = sqlx::query(
        "INSERT OR IGNORE INTO moments (ts_dir, txt_url, images_json, likes, comments_json_url, created_at, source, external_id, quoted_json)
         VALUES (?1, ?2, ?3, 0, ?4, ?5, 'x', ?6, ?7)",
    )
    .bind(&ts_dir)
    .bind(&txt_url)
    .bind(&images_json)
    .bind(&comments_json_url)
    .bind(created_at)
    .bind(ext_id)
    .bind(quoted_json)
    .execute(pool)
    .await
    .map_err(|e| e.to_string())?;

    if res.rows_affected() == 0 {
        return Ok(None);
    }
    let id = res.last_insert_rowid();
    record_activity(pool, "moment", "moment", id, "", text, &images_json, created_at).await;
    Ok(Some(id))
}

/// 查询尚未检测过引用推文的已同步 X 说说（id, external_id）
pub async fn list_x_moments_missing_quote(pool: &SqlitePool) -> Vec<(i64, String)> {
    sqlx::query_as::<_, (i64, String)>(
        "SELECT id, external_id FROM moments WHERE source = 'x' AND external_id != '' AND quoted_json = '' ORDER BY created_at DESC LIMIT 20",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_default()
}

/// 更新某条说说的 quoted_json（无引用时存入 "none" 避免重复请求）
pub async fn set_moment_quoted_json(
    pool: &SqlitePool,
    moment_id: i64,
    quoted_json: &str,
) -> Result<(), String> {
    sqlx::query("UPDATE moments SET quoted_json = ?1 WHERE id = ?2")
        .bind(quoted_json)
        .bind(moment_id)
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// 从 QQ 空间同步说说创建记录（按 external_id 去重；若旧记录仍为外链防盗链 URL 则自动更新为本地 URL）
fn is_cst_midnight(ts: i64) -> bool {
    ts > 0 && (ts + 8 * 3600).rem_euclid(86400) == 0
}

fn cst_day_key(ts: i64) -> i64 {
    (ts + 8 * 3600).div_euclid(86400)
}

pub async fn create_qzone_moment(
    pool: &SqlitePool,
    external_id: &str,
    text: &str,
    image_urls: &[String],
    created_at: i64,
    quoted_json: &str,
) -> Result<Option<i64>, String> {
    let ext_id = external_id.trim();
    if ext_id.is_empty() {
        return Ok(None);
    }
    let new_images_json = serde_json::to_string(image_urls).unwrap_or_else(|_| "[]".into());
    let exists: Option<(i64, String, String, i64, String)> =
        sqlx::query_as("SELECT id, images_json, ts_dir, created_at, quoted_json FROM moments WHERE external_id = ?1 LIMIT 1")
            .bind(ext_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| e.to_string())?;
    if let Some((existing_id, old_images_json, ts_dir, old_created_at, old_quoted_json)) = exists {
        let has_hotlink = old_images_json.contains("http://") || old_images_json.contains("https://");
        let new_is_local = !new_images_json.contains("http://") && !new_images_json.contains("https://");
        let old_urls: Vec<String> = serde_json::from_str(&old_images_json).unwrap_or_default();
        let old_len = old_urls.len();
        let is_vid_url = |u: &str| {
            let l = u.to_lowercase();
            l.ends_with(".mp4") || l.ends_with(".mov") || l.ends_with(".webm") || l.ends_with(".m4v")
        };
        let old_vid_cnt = old_urls.iter().filter(|u| is_vid_url(u)).count();
        let new_vid_cnt = image_urls.iter().filter(|u| is_vid_url(u)).count();
        let quoted_updated = !quoted_json.trim().is_empty() && old_quoted_json != quoted_json;
        if quoted_updated {
            let _ = sqlx::query("UPDATE moments SET quoted_json = ?1 WHERE id = ?2")
                .bind(quoted_json)
                .bind(existing_id)
                .execute(pool)
                .await;
            // 转发说说的媒体已移入引用卡片内，外层 images_json 同步更新
            if image_urls.is_empty() && !old_urls.is_empty() {
                let _ = sqlx::query("UPDATE moments SET images_json = '[]' WHERE id = ?1")
                    .bind(existing_id)
                    .execute(pool)
                    .await;
                let _ = sqlx::query(
                    "UPDATE activities SET images_json = '[]' WHERE target_type = 'moment' AND target_id = ?1",
                )
                .bind(existing_id)
                .execute(pool)
                .await;
            }
        }
        if !image_urls.is_empty()
            && new_is_local
            && (has_hotlink
                || image_urls.len() > old_len
                || new_vid_cnt > old_vid_cnt
                || image_urls != old_urls.as_slice())
        {
            let _ = sqlx::query("UPDATE moments SET images_json = ?1 WHERE id = ?2")
                .bind(&new_images_json)
                .bind(existing_id)
                .execute(pool)
                .await;
            let _ = sqlx::query(
                "UPDATE activities SET images_json = ?1 WHERE target_type = 'moment' AND target_id = ?2",
            )
            .bind(&new_images_json)
            .bind(existing_id)
            .execute(pool)
            .await;
        }
        // 若旧正文因“展开查看全文”被截断而新正文更完整，则自动补全
        let content_path = PathBuf::from(ZONE_SOURCE_DIR).join("text").join(&ts_dir).join("content.txt");
        if let Ok(old_text) = fs::read_to_string(&content_path).await {
            if text.trim().chars().count() > old_text.trim().chars().count() {
                let _ = fs::write(&content_path, text).await;
                let _ = sqlx::query(
                    "UPDATE activities SET summary = ?1 WHERE target_type = 'moment' AND target_id = ?2",
                )
                .bind(text)
                .bind(existing_id)
                .execute(pool)
                .await;
            }
        }
        // 若旧时间精确到日（00:00 CST）而新时间来自 /main 且包含具体时分，则升级发布时间
        if created_at > 0 && is_cst_midnight(old_created_at) && !is_cst_midnight(created_at)
            && cst_day_key(old_created_at) == cst_day_key(created_at)
        {
            let _ = sqlx::query("UPDATE moments SET created_at = ?1 WHERE id = ?2")
                .bind(created_at)
                .bind(existing_id)
                .execute(pool)
                .await;
            let _ = sqlx::query(
                "UPDATE activities SET created_at = ?1 WHERE target_type = 'moment' AND target_id = ?2",
            )
            .bind(created_at)
            .bind(existing_id)
            .execute(pool)
            .await;
        }
        return Ok(None);
    }

    let ts_dir = new_uid();
    let dir = PathBuf::from(ZONE_SOURCE_DIR).join("text").join(&ts_dir);
    fs::create_dir_all(&dir).await.map_err(|e| e.to_string())?;
    fs::write(dir.join("content.txt"), text)
        .await
        .map_err(|e| e.to_string())?;
    write_empty_comments_json(&dir).await?;

    let url_prefix = format!("/{}/text/{}", ZONE_SOURCE_DIR, ts_dir);
    let images_json = serde_json::to_string(image_urls).unwrap_or_else(|_| "[]".into());
    let txt_url = format!("{}/content.txt", url_prefix);
    let comments_json_url = format!("{}/comments.json", url_prefix);

    let res = sqlx::query(
        "INSERT OR IGNORE INTO moments (ts_dir, txt_url, images_json, likes, comments_json_url, created_at, source, external_id, quoted_json)
         VALUES (?1, ?2, ?3, 0, ?4, ?5, 'qzone', ?6, ?7)",
    )
    .bind(&ts_dir)
    .bind(&txt_url)
    .bind(&images_json)
    .bind(&comments_json_url)
    .bind(created_at)
    .bind(ext_id)
    .bind(quoted_json)
    .execute(pool)
    .await
    .map_err(|e| e.to_string())?;

    if res.rows_affected() == 0 {
        return Ok(None);
    }
    let id = res.last_insert_rowid();
    record_activity(pool, "moment", "moment", id, "", text, &images_json, created_at).await;
    Ok(Some(id))
}

/// 从 QQ 空间同步日志创建记录（按 external_id 去重；若旧记录为空正文或含外链防盗链图片则自动更新）
pub async fn create_qzone_diary(
    pool: &SqlitePool,
    external_id: &str,
    markdown: &str,
    created_at: i64,
) -> Result<Option<i64>, String> {
    let ext_id = external_id.trim();
    if ext_id.is_empty() {
        return Ok(None);
    }
    let exists: Option<(i64, String, i64, String)> =
        sqlx::query_as("SELECT id, markdown, created_at, ts_dir FROM diaries WHERE external_id = ?1 LIMIT 1")
            .bind(ext_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| e.to_string())?;
    if let Some((existing_id, old_md, old_created_at, ts_dir)) = exists {
        let old_empty = old_md.trim().len() < 40;
        let has_hotlink = old_md.contains("qpic.cn") || old_md.contains("photo.store.qq.com");
        let new_has_more = markdown.trim().len() > old_md.trim().len();
        let (old_title, _) = extract_diary_title_and_summary(&old_md);
        let (new_title, new_summary) = extract_diary_title_and_summary(markdown);
        let old_title_dirty = old_title.contains("发表于") || old_title.contains("编辑于");
        let new_title_clean = !new_title.contains("发表于") && !new_title.contains("编辑于");
        let new_has_video = markdown.contains("<video") && !old_md.contains("<video");
        if (old_empty && new_has_more)
            || (has_hotlink && !markdown.contains("qpic.cn"))
            || (old_title_dirty && new_title_clean)
            || new_has_video
        {
            let dir = PathBuf::from(ZONE_SOURCE_DIR).join("diary").join(&ts_dir);
            let _ = fs::create_dir_all(&dir).await;
            let _ = fs::write(dir.join("content.md"), markdown).await;
            let _ = sqlx::query("UPDATE diaries SET markdown = ?1 WHERE id = ?2")
                .bind(markdown)
                .bind(existing_id)
                .execute(pool)
                .await;
            let _ = sqlx::query(
                "UPDATE activities SET title = ?1, summary = ?2 WHERE target_type = 'diary' AND target_id = ?3",
            )
            .bind(&new_title)
            .bind(&new_summary)
            .bind(existing_id)
            .execute(pool)
            .await;
        }
        // 修复之前未能解析出正确发布时间（落到同步当天）或标题含时间的日志日期
        if created_at > 0 && old_created_at != created_at
            && (old_title_dirty || created_at < old_created_at - 3600)
        {
            let _ = sqlx::query("UPDATE diaries SET created_at = ?1, updated_at = ?1 WHERE id = ?2")
                .bind(created_at)
                .bind(existing_id)
                .execute(pool)
                .await;
            let _ = sqlx::query(
                "UPDATE activities SET created_at = ?1 WHERE target_type = 'diary' AND target_id = ?2",
            )
            .bind(created_at)
            .bind(existing_id)
            .execute(pool)
            .await;
        }
        return Ok(None);
    }

    let ts_dir = new_uid();
    let dir = PathBuf::from(ZONE_SOURCE_DIR).join("diary").join(&ts_dir);
    fs::create_dir_all(&dir).await.map_err(|e| e.to_string())?;
    fs::write(dir.join("content.md"), markdown)
        .await
        .map_err(|e| e.to_string())?;
    write_empty_comments_json(&dir).await?;

    let md_url = format!("/{}/diary/{}/content.md", ZONE_SOURCE_DIR, ts_dir);
    let comments_json_url = format!("/{}/diary/{}/comments.json", ZONE_SOURCE_DIR, ts_dir);

    let res = sqlx::query(
        "INSERT OR IGNORE INTO diaries (markdown, ts_dir, md_url, likes, comments_json_url, created_at, updated_at, source, external_id)
         VALUES (?1, ?2, ?3, 0, ?4, ?5, ?5, 'qzone', ?6)",
    )
    .bind(markdown)
    .bind(&ts_dir)
    .bind(&md_url)
    .bind(&comments_json_url)
    .bind(created_at)
    .bind(ext_id)
    .execute(pool)
    .await
    .map_err(|e| e.to_string())?;

    if res.rows_affected() == 0 {
        return Ok(None);
    }
    let id = res.last_insert_rowid();
    let (title, summary) = extract_diary_title_and_summary(markdown);
    record_activity(pool, "diary", "diary", id, &title, &summary, "[]", created_at).await;
    Ok(Some(id))
}

/// 从 QQ 空间同步相册创建记录（按 external_id 去重；若旧记录仍为外链防盗链 URL 或数量少于新抓取则自动更新）
pub async fn create_qzone_album(
    pool: &SqlitePool,
    external_id: &str,
    album_name: &str,
    description: &str,
    image_urls: &[String],
    created_at: i64,
) -> Result<Option<i64>, String> {
    let ext_id = external_id.trim();
    if ext_id.is_empty() {
        return Ok(None);
    }
    let new_images_json = serde_json::to_string(image_urls).unwrap_or_else(|_| "[]".into());
    let exists: Option<(i64, String, String)> =
        sqlx::query_as("SELECT id, images_json, description FROM albums WHERE external_id = ?1 LIMIT 1")
            .bind(ext_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| e.to_string())?;
    if let Some((existing_id, old_images_json, old_desc)) = exists {
        let old_urls: Vec<String> = serde_json::from_str(&old_images_json).unwrap_or_default();
        let old_len = old_urls.len();
        let old_vid_cnt = old_urls.iter().filter(|u| u.to_lowercase().ends_with(".mp4") || u.to_lowercase().ends_with(".mov") || u.to_lowercase().ends_with(".webm")).count();
        let new_vid_cnt = image_urls.iter().filter(|u| u.to_lowercase().ends_with(".mp4") || u.to_lowercase().ends_with(".mov") || u.to_lowercase().ends_with(".webm")).count();
        let has_hotlink = old_images_json.contains("http://") || old_images_json.contains("https://");
        let new_is_local = !new_images_json.contains("http://") && !new_images_json.contains("https://");
        if !image_urls.is_empty() && new_is_local && (has_hotlink || image_urls.len() > old_len || new_vid_cnt > old_vid_cnt || image_urls != old_urls.as_slice()) {
            let mut meta_map: HashMap<String, PhotoMeta> = HashMap::new();
            for u in image_urls {
                meta_map.insert(
                    u.clone(),
                    PhotoMeta {
                        description: String::new(),
                        uploaded_at: created_at,
                    },
                );
            }
            let photo_meta_json = serde_json::to_string(&meta_map).unwrap_or_else(|_| "{}".into());
            let _ = sqlx::query(
                "UPDATE albums SET image_count = ?1, images_json = ?2, photo_meta_json = ?3 WHERE id = ?4",
            )
            .bind(image_urls.len() as i64)
            .bind(&new_images_json)
            .bind(&photo_meta_json)
            .bind(existing_id)
            .execute(pool)
            .await;
            let _ = sqlx::query(
                "UPDATE activities SET images_json = ?1 WHERE target_type = 'album' AND target_id = ?2",
            )
            .bind(&new_images_json)
            .bind(existing_id)
            .execute(pool)
            .await;
        }
        let desc_trimmed = description.trim();
        if old_desc.trim().is_empty() && !desc_trimmed.is_empty() {
            let _ = sqlx::query("UPDATE albums SET description = ?1 WHERE id = ?2")
                .bind(desc_trimmed)
                .bind(existing_id)
                .execute(pool)
                .await;
            let _ = sqlx::query(
                "UPDATE activities SET summary = ?1 WHERE target_type = 'album' AND target_id = ?2",
            )
            .bind(desc_trimmed)
            .bind(existing_id)
            .execute(pool)
            .await;
        }
        return Ok(None);
    }

    let name = if album_name.trim().is_empty() {
        "QQ空间相册"
    } else {
        album_name.trim()
    };
    let ts_dir = new_uid();
    let dir = PathBuf::from(ZONE_SOURCE_DIR).join("image").join(&ts_dir);
    fs::create_dir_all(&dir).await.map_err(|e| e.to_string())?;
    write_empty_comments_json(&dir).await?;

    let url_prefix = format!("/{}/image/{}", ZONE_SOURCE_DIR, ts_dir);
    let image_count = image_urls.len() as i64;
    let images_json = serde_json::to_string(image_urls).unwrap_or_else(|_| "[]".into());
    let mut meta_map: HashMap<String, PhotoMeta> = HashMap::new();
    for u in image_urls {
        meta_map.insert(
            u.clone(),
            PhotoMeta {
                description: String::new(),
                uploaded_at: created_at,
            },
        );
    }
    let photo_meta_json = serde_json::to_string(&meta_map).unwrap_or_else(|_| "{}".into());
    let comments_json_url = format!("{}/comments.json", url_prefix);

    let res = sqlx::query(
        "INSERT OR IGNORE INTO albums (album_name, description, ts_dir, album_url, image_count, images_json, photo_meta_json, likes, comments_json_url, created_at, last_upload_at, source, external_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, ?8, ?9, ?9, 'qzone', ?10)",
    )
    .bind(name)
    .bind(description.trim())
    .bind(&ts_dir)
    .bind(&url_prefix)
    .bind(image_count)
    .bind(&images_json)
    .bind(&photo_meta_json)
    .bind(&comments_json_url)
    .bind(created_at)
    .bind(ext_id)
    .execute(pool)
    .await
    .map_err(|e| e.to_string())?;

    if res.rows_affected() == 0 {
        return Ok(None);
    }
    let id = res.last_insert_rowid();
    let summary = if description.trim().is_empty() {
        format!("同步了QQ空间相册《{}》", name)
    } else {
        description.trim().to_string()
    };
    record_activity(pool, "album_create", "album", id, name, &summary, &images_json, created_at).await;
    Ok(Some(id))
}

/// 读取已同步的最新一条 X 推文 ID（优先读 sync_state，缺失时回退到 moments 表最大值）
pub async fn get_x_last_tweet_id(pool: &SqlitePool) -> Option<String> {
    let row: Option<(String,)> =
        sqlx::query_as("SELECT value FROM sync_state WHERE key = 'x_last_tweet_id' LIMIT 1")
            .fetch_optional(pool)
            .await
            .ok()?;
    if let Some((val,)) = row {
        let trimmed = val.trim().to_string();
        if !trimmed.is_empty() {
            return Some(trimmed);
        }
    }
    let fallback: Option<(String,)> = sqlx::query_as(
        "SELECT external_id FROM moments WHERE source = 'x' AND external_id != '' ORDER BY CAST(external_id AS INTEGER) DESC LIMIT 1",
    )
    .fetch_optional(pool)
    .await
    .ok()?;
    fallback
        .map(|(s,)| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// 更新数据库中记录的 X 最新推文 ID（仅在新 ID 大于旧 ID 时更新）
pub async fn set_x_last_tweet_id(pool: &SqlitePool, tweet_id: &str) -> Result<(), String> {
    let tid = tweet_id.trim();
    if tid.is_empty() {
        return Ok(());
    }
    if let Some(existing) = get_x_last_tweet_id(pool).await {
        if let (Ok(new_num), Ok(old_num)) = (tid.parse::<u128>(), existing.parse::<u128>()) {
            if new_num <= old_num {
                return Ok(());
            }
        }
    }
    sqlx::query(
        "INSERT INTO sync_state (key, value) VALUES ('x_last_tweet_id', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
    )
    .bind(tid)
    .execute(pool)
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// 创建日志：自动在 zone_source/diary/{ts} 创建目录、article.md、配图及 comments.json
pub async fn create_diary(pool: &SqlitePool, markdown: &str) -> Result<i64, String> {
    let ts = now_secs();
    let ts_dir = new_uid();
    let dir = PathBuf::from(ZONE_SOURCE_DIR).join("diary").join(&ts_dir);
    fs::create_dir_all(&dir).await.map_err(|e| e.to_string())?;

    let md_path = dir.join("content.md");
    fs::write(&md_path, markdown)
        .await
        .map_err(|e| e.to_string())?;
    write_empty_comments_json(&dir).await?;

    let md_url = format!("/{}/diary/{}/content.md", ZONE_SOURCE_DIR, ts_dir);
    let comments_json_url = format!("/{}/diary/{}/comments.json", ZONE_SOURCE_DIR, ts_dir);

    let res = sqlx::query(
        "INSERT INTO diaries (markdown, ts_dir, md_url, likes, comments_json_url, created_at, updated_at)
         VALUES (?1, ?2, ?3, 0, ?4, ?5, ?5)",
    )
        .bind(markdown)
        .bind(&ts_dir)
        .bind(&md_url)
        .bind(&comments_json_url)
        .bind(ts)
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;

    let id = res.last_insert_rowid();
    let (title, summary) = extract_diary_title_and_summary(markdown);
    record_activity(pool, "diary", "diary", id, &title, &summary, "[]", ts).await;
    Ok(id)
}

/// 创建相册：自动在 zone_source/image/{ts} 创建目录、保存照片及 comments.json
pub async fn create_album(
    pool: &SqlitePool,
    album_name: &str,
    description: &str,
    images_b64: &[String],
) -> Result<i64, String> {
    let name = album_name.trim();
    if name.is_empty() {
        return Err("相册名称不能为空".into());
    }
    let ts = now_secs();
    let ts_dir = new_uid();
    let dir = PathBuf::from(ZONE_SOURCE_DIR).join("image").join(&ts_dir);
    fs::create_dir_all(&dir).await.map_err(|e| e.to_string())?;
    write_empty_comments_json(&dir).await?;

    let url_prefix = format!("/{}/image/{}", ZONE_SOURCE_DIR, ts_dir);
    let image_urls = save_base64_images(&dir, &url_prefix, images_b64).await?;
    let image_count = image_urls.len() as i64;
    let images_json = serde_json::to_string(&image_urls).unwrap_or_else(|_| "[]".into());
    let mut meta_map: HashMap<String, PhotoMeta> = HashMap::new();
    for u in &image_urls {
        meta_map.insert(
            u.clone(),
            PhotoMeta {
                description: String::new(),
                uploaded_at: ts,
            },
        );
    }
    let photo_meta_json = serde_json::to_string(&meta_map).unwrap_or_else(|_| "{}".into());
    let comments_json_url = format!("{}/comments.json", url_prefix);

    let res = sqlx::query(
        "INSERT INTO albums (album_name, description, ts_dir, album_url, image_count, images_json, photo_meta_json, likes, comments_json_url, created_at, last_upload_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, ?8, ?9, ?9)",
    )
        .bind(name)
        .bind(description.trim())
        .bind(&ts_dir)
        .bind(&url_prefix)
        .bind(image_count)
        .bind(&images_json)
        .bind(&photo_meta_json)
        .bind(&comments_json_url)
        .bind(ts)
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;

    let id = res.last_insert_rowid();
    let summary = if description.trim().is_empty() {
        format!("新建了相册《{}》", name)
    } else {
        description.trim().to_string()
    };
    record_activity(pool, "album_create", "album", id, name, &summary, &images_json, ts).await;
    Ok(id)
}





/// 4. 从指定相册及关联动态中移除单张照片（供相册动态右上角圆形 `-` 按钮调用）
/// 从指定相册及关联动态中移除单张照片（操作真实的 albums.images_json 与 activities.images_json）
pub async fn remove_single_photo_from_album_and_activity(
    pool: &SqlitePool,
    album_id: i64,
    activity_id: Option<i64>,
    photo_url: &str,
) -> Result<(), String> {
    if let Ok((old_json, old_meta_json)) = sqlx::query_as::<_, (String, String)>(
        "SELECT images_json, photo_meta_json FROM albums WHERE id = ?1",
    )
        .bind(album_id)
        .fetch_one(pool)
        .await
    {
        let mut urls: Vec<String> = serde_json::from_str(&old_json).unwrap_or_default();
        urls.retain(|u| u != photo_url);
        let mut meta_map: HashMap<String, PhotoMeta> =
            serde_json::from_str(&old_meta_json).unwrap_or_default();
        meta_map.remove(photo_url);

        let new_count = urls.len() as i64;
        let new_json = serde_json::to_string(&urls).unwrap_or_else(|_| "[]".into());
        let new_meta = serde_json::to_string(&meta_map).unwrap_or_else(|_| "{}".into());

        sqlx::query(
            "UPDATE albums SET image_count = ?1, images_json = ?2, photo_meta_json = ?3 WHERE id = ?4",
        )
            .bind(new_count)
            .bind(&new_json)
            .bind(&new_meta)
            .bind(album_id)
            .execute(pool)
            .await
            .map_err(|e| e.to_string())?;
    }

    if let Some(aid) = activity_id {
        if let Ok((act_json, title)) = sqlx::query_as::<_, (String, String)>(
            "SELECT images_json, title FROM activities WHERE id = ?1",
        )
            .bind(aid)
            .fetch_one(pool)
            .await
        {
            let mut urls: Vec<String> = serde_json::from_str(&act_json).unwrap_or_default();
            urls.retain(|u| u != photo_url);
            let new_json = serde_json::to_string(&urls).unwrap_or_else(|_| "[]".into());
            let new_summary = format!("向相册《{}》更新了 {} 张照片", title, urls.len());
            sqlx::query("UPDATE activities SET images_json = ?1, summary = ?2 WHERE id = ?3")
                .bind(&new_json)
                .bind(&new_summary)
                .bind(aid)
                .execute(pool)
                .await
                .map_err(|e| e.to_string())?;
        }
    }

    Ok(())
}

/// 在指定相册动态中追加新上传的照片
pub async fn append_photos_to_album_activity(
    pool: &SqlitePool,
    album_id: i64,
    activity_id: i64,
    new_urls: &[String],
) -> Result<(), String> {
    if new_urls.is_empty() {
        return Ok(());
    }
    let now = now_secs();

    if let Ok((old_json, old_meta_json)) = sqlx::query_as::<_, (String, String)>(
        "SELECT images_json, photo_meta_json FROM albums WHERE id = ?1",
    )
        .bind(album_id)
        .fetch_one(pool)
        .await
    {
        let mut urls: Vec<String> = serde_json::from_str(&old_json).unwrap_or_default();
        let mut meta_map: HashMap<String, PhotoMeta> =
            serde_json::from_str(&old_meta_json).unwrap_or_default();

        for u in new_urls {
            urls.push(u.clone());
            meta_map.insert(
                u.clone(),
                PhotoMeta {
                    description: String::new(),
                    uploaded_at: now,
                },
            );
        }

        let new_count = urls.len() as i64;
        let new_json = serde_json::to_string(&urls).unwrap_or_else(|_| "[]".into());
        let new_meta = serde_json::to_string(&meta_map).unwrap_or_else(|_| "{}".into());

        sqlx::query(
            "UPDATE albums SET image_count = ?1, images_json = ?2, photo_meta_json = ?3, last_upload_at = ?4 WHERE id = ?5",
        )
            .bind(new_count)
            .bind(&new_json)
            .bind(&new_meta)
            .bind(now)
            .bind(album_id)
            .execute(pool)
            .await
            .map_err(|e| e.to_string())?;
    }

    if let Ok((act_json, title)) = sqlx::query_as::<_, (String, String)>(
        "SELECT images_json, title FROM activities WHERE id = ?1",
    )
        .bind(activity_id)
        .fetch_one(pool)
        .await
    {
        let mut urls: Vec<String> = serde_json::from_str(&act_json).unwrap_or_default();
        urls.extend(new_urls.iter().cloned());
        let new_json = serde_json::to_string(&urls).unwrap_or_else(|_| "[]".into());
        let new_summary = format!("向相册《{}》更新了 {} 张照片", title, urls.len());

        sqlx::query("UPDATE activities SET images_json = ?1, summary = ?2 WHERE id = ?3")
            .bind(&new_json)
            .bind(&new_summary)
            .bind(activity_id)
            .execute(pool)
            .await
            .map_err(|e| e.to_string())?;
    }

    Ok(())
}



async fn sync_like_to_target(
    pool: &SqlitePool,
    user_id: &str,
    username: &str,
    target_type: &str,
    target_id: i64,
    liked: bool,
) -> Result<(), String> {
    let table = match target_type {
        "moment" => "moments",
        "diary" => "diaries",
        "album" => "albums",
        _ => return Ok(()),
    };

    if liked {
        let _ = sqlx::query(
            "INSERT INTO likes (user_id, username, target_type, target_id) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(user_id, target_type, target_id) DO UPDATE SET username = excluded.username",
        )
            .bind(user_id)
            .bind(username)
            .bind(target_type)
            .bind(target_id)
            .execute(pool)
            .await;
    } else {
        let _ = sqlx::query(
            "DELETE FROM likes WHERE user_id = ?1 AND target_type = ?2 AND target_id = ?3",
        )
            .bind(user_id)
            .bind(target_type)
            .bind(target_id)
            .execute(pool)
            .await;
    }

    let count: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM likes WHERE target_type = ?1 AND target_id = ?2",
    )
        .bind(target_type)
        .bind(target_id)
        .fetch_one(pool)
        .await
        .map_err(|e| e.to_string())?;

    let sql = format!("UPDATE {} SET likes = ?1 WHERE id = ?2", table);
    sqlx::query(&sql)
        .bind(count.0)
        .bind(target_id)
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;

    Ok(())
}

/// 点赞切换：
/// - "moment" / "diary"：与主页对应 activity 双向同步
/// - "album"：仅单向接收来自 activity 的同步，相册页直接点 "album" 不反推 activity
/// - "activity"：若关联 moment/diary 则双向同步；若关联 album 则单向同步到 album
pub async fn toggle_like(
    pool: &SqlitePool,
    user_id: &str,
    username: &str,
    target_type: &str,
    target_id: i64,
) -> Result<(i64, bool, Vec<String>), String> {
    let del_res = sqlx::query(
        "DELETE FROM likes WHERE user_id = ?1 AND target_type = ?2 AND target_id = ?3",
    )
        .bind(user_id)
        .bind(target_type)
        .bind(target_id)
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;

    let liked = if del_res.rows_affected() > 0 {
        false
    } else {
        sqlx::query("INSERT INTO likes (user_id, username, target_type, target_id) VALUES (?1, ?2, ?3, ?4)")
            .bind(user_id)
            .bind(username)
            .bind(target_type)
            .bind(target_id)
            .execute(pool)
            .await
            .map_err(|e| e.to_string())?;
        true
    };

    match target_type {
        "moment" | "diary" => {
            let count: (i64,) = sqlx::query_as(
                "SELECT COUNT(*) FROM likes WHERE target_type = ?1 AND target_id = ?2",
            )
                .bind(target_type)
                .bind(target_id)
                .fetch_one(pool)
                .await
                .map_err(|e| e.to_string())?;

            let table = if target_type == "moment" {
                "moments"
            } else {
                "diaries"
            };
            let sql = format!("UPDATE {} SET likes = ?1 WHERE id = ?2", table);
            sqlx::query(&sql)
                .bind(count.0)
                .bind(target_id)
                .execute(pool)
                .await
                .map_err(|e| e.to_string())?;

            // 双向同步到关联的 activity
            let act_ids: Vec<(i64,)> = sqlx::query_as(
                "SELECT id FROM activities WHERE target_type = ?1 AND target_id = ?2",
            )
                .bind(target_type)
                .bind(target_id)
                .fetch_all(pool)
                .await
                .unwrap_or_default();

            for (act_id,) in act_ids {
                let _ = sync_like_to_target(pool, user_id, username, "activity", act_id, liked).await;
            }
        }
        "activity" => {
            let act_row: Option<(String, i64)> = sqlx::query_as(
                "SELECT target_type, target_id FROM activities WHERE id = ?1",
            )
                .bind(target_id)
                .fetch_optional(pool)
                .await
                .map_err(|e| e.to_string())?;

            if let Some((real_type, real_id)) = act_row {
                match real_type.as_str() {
                    // 说说 / 日志动态 -> 双向同步回 moment / diary
                    "moment" | "diary" => {
                        let _ = sync_like_to_target(pool, user_id, username, &real_type, real_id, liked).await;
                    }
                    // 相册动态 -> 单向同步到 album
                    "album" => {
                        let _ = sync_like_to_target(pool, user_id, username, "album", real_id, liked).await;
                    }
                    _ => {}
                }
            }
        }
        "album" => {
            // 相册页直接点赞：仅更新 album 自身计数，不反推到 activity
            let count: (i64,) = sqlx::query_as(
                "SELECT COUNT(*) FROM likes WHERE target_type = 'album' AND target_id = ?1",
            )
                .bind(target_id)
                .fetch_one(pool)
                .await
                .map_err(|e| e.to_string())?;

            sqlx::query("UPDATE albums SET likes = ?1 WHERE id = ?2")
                .bind(count.0)
                .bind(target_id)
                .execute(pool)
                .await
                .map_err(|e| e.to_string())?;
        }
        "ama" => {
            let count: (i64,) = sqlx::query_as(
                "SELECT COUNT(*) FROM likes WHERE target_type = 'ama' AND target_id = ?1",
            )
                .bind(target_id)
                .fetch_one(pool)
                .await
                .map_err(|e| e.to_string())?;

            sqlx::query("UPDATE ama_questions SET likes = ?1 WHERE id = ?2")
                .bind(count.0)
                .bind(target_id)
                .execute(pool)
                .await
                .map_err(|e| e.to_string())?;
        }
        _ => return Err("不支持的点赞目标".into()),
    }

    let total_likes: i64 = match target_type {
        "moment" => sqlx::query_as::<_, (i64,)>("SELECT likes FROM moments WHERE id = ?1")
            .bind(target_id)
            .fetch_one(pool)
            .await
            .map(|r| r.0)
            .unwrap_or(0),
        "diary" => sqlx::query_as::<_, (i64,)>("SELECT likes FROM diaries WHERE id = ?1")
            .bind(target_id)
            .fetch_one(pool)
            .await
            .map(|r| r.0)
            .unwrap_or(0),
        "album" => sqlx::query_as::<_, (i64,)>("SELECT likes FROM albums WHERE id = ?1")
            .bind(target_id)
            .fetch_one(pool)
            .await
            .map(|r| r.0)
            .unwrap_or(0),
        "ama" => sqlx::query_as::<_, (i64,)>("SELECT likes FROM ama_questions WHERE id = ?1")
            .bind(target_id)
            .fetch_one(pool)
            .await
            .map(|r| r.0)
            .unwrap_or(0),
        "activity" => sqlx::query_as::<_, (i64,)>(
            "SELECT COUNT(*) FROM likes WHERE target_type = 'activity' AND target_id = ?1",
        )
            .bind(target_id)
            .fetch_one(pool)
            .await
            .map(|r| r.0)
            .unwrap_or(0),
        _ => 0,
    };

    let liked_users = list_like_users(pool, target_type, target_id).await;
    Ok((total_likes, liked, liked_users))
}

async fn append_comment_json_index(
    pool: &SqlitePool,
    target_type: &str,
    target_id: i64,
    uid: &str,
) {
    let json_dir: Option<PathBuf> = match target_type {
        "moment" => sqlx::query_as::<_, (String,)>("SELECT ts_dir FROM moments WHERE id = ?1")
            .bind(target_id)
            .fetch_optional(pool)
            .await
            .ok()
            .flatten()
            .map(|(d,)| PathBuf::from(ZONE_SOURCE_DIR).join("text").join(d)),
        "diary" => sqlx::query_as::<_, (String,)>("SELECT ts_dir FROM diaries WHERE id = ?1")
            .bind(target_id)
            .fetch_optional(pool)
            .await
            .ok()
            .flatten()
            .map(|(d,)| PathBuf::from(ZONE_SOURCE_DIR).join("diary").join(d)),
        "album" => sqlx::query_as::<_, (String,)>("SELECT ts_dir FROM albums WHERE id = ?1")
            .bind(target_id)
            .fetch_optional(pool)
            .await
            .ok()
            .flatten()
            .map(|(d,)| PathBuf::from(ZONE_SOURCE_DIR).join("image").join(d)),
        _ => None,
    };

    if let Some(dir) = json_dir {
        let path = dir.join("comments.json");
        let mut idx_file = if let Ok(raw) = fs::read_to_string(&path).await {
            serde_json::from_str::<CommentIndexFile>(&raw).unwrap_or(CommentIndexFile {
                comment_uids: Vec::new(),
            })
        } else {
            CommentIndexFile {
                comment_uids: Vec::new(),
            }
        };
        if !idx_file.comment_uids.iter().any(|x| x == uid) {
            idx_file.comment_uids.push(uid.to_string());
            if let Ok(serialized) = serde_json::to_string_pretty(&idx_file) {
                let _ = fs::write(path, serialized).await;
            }
        }
    }
}

pub async fn add_comment(
    pool: &SqlitePool,
    target_type: &str,
    target_id: i64,
    user_id: &str,
    username: &str,
    avatar_url: &str,
    content: &str,
    parent_id: Option<&str>,
    reply_to: Option<&str>,
) -> Result<(String, i64), String> {
    let text = content.trim();
    if text.is_empty() {
        return Err("评论内容不能为空".into());
    }
    if text.chars().count() > 500 {
        return Err("评论字数不能超过 500 字".into());
    }

    let uid = generate_comment_uid();
    let ts = now_secs();
    let clean_parent = parent_id.map(str::trim).filter(|s| !s.is_empty());
    let clean_reply = reply_to.map(str::trim).filter(|s| !s.is_empty());

    sqlx::query(
        "INSERT INTO comments (comment_uid, target_type, target_id, user_id, username, avatar_url, content, created_at, parent_id, reply_to)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
    )
        .bind(&uid)
        .bind(target_type)
        .bind(target_id)
        .bind(user_id)
        .bind(username)
        .bind(avatar_url)
        .bind(text)
        .bind(ts)
        .bind(clean_parent)
        .bind(clean_reply)
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;

    append_comment_json_index(pool, target_type, target_id, &uid).await;

    // 双向 / 单向同步
    match target_type {
        "moment" | "diary" => {
            let act_ids: Vec<(i64,)> = sqlx::query_as(
                "SELECT id FROM activities WHERE target_type = ?1 AND target_id = ?2",
            )
                .bind(target_type)
                .bind(target_id)
                .fetch_all(pool)
                .await
                .unwrap_or_default();

            for (act_id,) in act_ids {
                let _ = sqlx::query(
                    "INSERT OR IGNORE INTO comments (comment_uid, target_type, target_id, user_id, username, avatar_url, content, created_at, parent_id, reply_to)
                     VALUES (?1, 'activity', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                )
                    .bind(&uid)
                    .bind(act_id)
                    .bind(user_id)
                    .bind(username)
                    .bind(avatar_url)
                    .bind(text)
                    .bind(ts)
                    .bind(clean_parent)
                    .bind(clean_reply)
                    .execute(pool)
                    .await;
            }
        }
        "activity" => {
            let act_row: Option<(String, i64)> = sqlx::query_as(
                "SELECT target_type, target_id FROM activities WHERE id = ?1",
            )
                .bind(target_id)
                .fetch_optional(pool)
                .await
                .map_err(|e| e.to_string())?;

            if let Some((real_type, real_id)) = act_row {
                match real_type.as_str() {
                    "moment" | "diary" => {
                        let res = sqlx::query(
                            "INSERT OR IGNORE INTO comments (comment_uid, target_type, target_id, user_id, username, avatar_url, content, created_at, parent_id, reply_to)
                             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                        )
                            .bind(&uid)
                            .bind(&real_type)
                            .bind(real_id)
                            .bind(user_id)
                            .bind(username)
                            .bind(avatar_url)
                            .bind(text)
                            .bind(ts)
                            .bind(clean_parent)
                            .bind(clean_reply)
                            .execute(pool)
                            .await;
                        if res.is_ok() {
                            append_comment_json_index(pool, &real_type, real_id, &uid).await;
                        }
                    }
                    "album" => {
                        let res = sqlx::query(
                            "INSERT OR IGNORE INTO comments (comment_uid, target_type, target_id, user_id, username, avatar_url, content, created_at, parent_id, reply_to)
                             VALUES (?1, 'album', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                        )
                            .bind(&uid)
                            .bind(real_id)
                            .bind(user_id)
                            .bind(username)
                            .bind(avatar_url)
                            .bind(text)
                            .bind(ts)
                            .bind(clean_parent)
                            .bind(clean_reply)
                            .execute(pool)
                            .await;
                        if res.is_ok() {
                            append_comment_json_index(pool, "album", real_id, &uid).await;
                        }
                    }
                    _ => {}
                }
            }
        }
        "album" => {}
        _ => {}
    }

    Ok((uid, ts))
}

pub async fn delete_comment(
    pool: &SqlitePool,
    comment_uid: &str,
    user_id: &str,
    username: &str,
    is_owner: bool,
) -> Result<(), String> {
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT user_id, username FROM comments WHERE comment_uid = ?1 LIMIT 1",
    )
        .bind(comment_uid)
        .fetch_optional(pool)
        .await
        .map_err(|e| e.to_string())?;

    let Some((author_id, author)) = row else {
        return Err("评论不存在".into());
    };
    let is_author = (!author_id.is_empty() && author_id == user_id)
        || (author_id.is_empty() && author == username);
    if !is_owner && !is_author {
        return Err("无权删除他人评论".into());
    }

    sqlx::query("DELETE FROM comments WHERE comment_uid = ?1")
        .bind(comment_uid)
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;

    Ok(())
}



/// 有界并发批量水合说说正文（磁盘读取）与点赞用户列表（SQLite 查询），保持原始顺序。
async fn hydrate_moments_parallel(
    pool: &SqlitePool,
    rows: Vec<MomentRecord>,
) -> Vec<MomentSyncItem> {
    if rows.is_empty() {
        return Vec::new();
    }
    let max_in_flight = std::thread::available_parallelism()
        .map(|n| n.get() * 2)
        .unwrap_or(8)
        .clamp(8, 24);
    let mut ordered: Vec<Option<MomentSyncItem>> = vec![None; rows.len()];
    let mut set = tokio::task::JoinSet::new();

    for (idx, r) in rows.into_iter().enumerate() {
        while set.len() >= max_in_flight {
            if let Some(Ok((i, item))) = set.join_next().await {
                ordered[i] = Some(item);
            }
        }
        let pool_clone = pool.clone();
        set.spawn(async move {
            let disk_txt = PathBuf::from(ZONE_SOURCE_DIR)
                .join("text")
                .join(&r.ts_dir)
                .join("content.txt");
            let (text_res, liked_users) = tokio::join!(
                fs::read_to_string(disk_txt),
                list_like_users(&pool_clone, "moment", r.id),
            );
            let text = text_res.unwrap_or_default();
            let images: Vec<String> = serde_json::from_str(&r.images_json).unwrap_or_default();
            (
                idx,
                MomentSyncItem {
                    id: r.id,
                    text,
                    txt_url: r.txt_url,
                    images,
                    likes: r.likes,
                    liked_users,
                    comments_json_url: r.comments_json_url,
                    created_at: r.created_at,
                    updated_at: r.updated_at,
                    source: r.source,
                    external_id: r.external_id,
                    quoted_json: r.quoted_json,
                },
            )
        });
    }

    while let Some(res) = set.join_next().await {
        if let Ok((i, item)) = res {
            ordered[i] = Some(item);
        }
    }

    ordered.into_iter().flatten().collect()
}

/// 导出全量说说（供客户端与网页展示）
pub async fn list_all_moments(pool: &SqlitePool) -> Vec<MomentSyncItem> {
    let rows = sqlx::query_as::<_, MomentRecord>(
        "SELECT id, ts_dir, txt_url, images_json, likes, comments_json_url, created_at, updated_at, source, external_id, quoted_json
         FROM moments ORDER BY created_at DESC, id DESC",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_default();

    hydrate_moments_parallel(pool, rows).await
}


/// 导出全量日志
pub async fn list_all_diaries(pool: &SqlitePool) -> Vec<DiaryRecord> {
    sqlx::query_as::<_, DiaryRecord>(
        "SELECT id, markdown, ts_dir, md_url, likes, comments_json_url, created_at, updated_at, source, external_id
         FROM diaries ORDER BY created_at DESC, id DESC",
    )
        .fetch_all(pool)
        .await
        .unwrap_or_default()
}

/// 导出全量正常相册（排除回收站）
pub async fn list_all_albums(pool: &SqlitePool) -> Vec<AlbumSyncItem> {
    let rows = sqlx::query_as::<_, AlbumRecord>(
        "SELECT id, album_name, description, ts_dir, album_url, image_count, images_json, photo_meta_json, likes, comments_json_url, created_at, last_upload_at, deleted_at, source, external_id
         FROM albums WHERE deleted_at IS NULL ORDER BY id DESC",
    )
        .fetch_all(pool)
        .await
        .unwrap_or_default();

    rows.into_iter()
        .map(|r| {
            let images: Vec<String> = serde_json::from_str(&r.images_json).unwrap_or_default();
            AlbumSyncItem {
                id: r.id,
                album_name: r.album_name,
                description: r.description,
                album_url: r.album_url,
                image_count: r.image_count,
                images,
                likes: r.likes,
                comments_json_url: r.comments_json_url,
                created_at: r.created_at,
                last_upload_at: r.last_upload_at,
                deleted_at: r.deleted_at,
                source: r.source,
                external_id: r.external_id,
            }
        })
        .collect()
}


/// 更新相册名称与简介（同步更新创建相册动态的标题与摘要）
pub async fn update_album_meta(
    pool: &SqlitePool,
    album_id: i64,
    album_name: &str,
    description: &str,
) -> Result<(), String> {
    let name = album_name.trim();
    if name.is_empty() {
        return Err("相册名称不能为空".into());
    }
    let desc = description.trim();

    sqlx::query("UPDATE albums SET album_name = ?1, description = ?2 WHERE id = ?3")
        .bind(name)
        .bind(desc)
        .bind(album_id)
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;

    sqlx::query(
        "UPDATE activities SET title = ?1, summary = ?2
         WHERE kind = 'album_create' AND target_type = 'album' AND target_id = ?3",
    )
        .bind(name)
        .bind(desc)
        .bind(album_id)
        .execute(pool)
        .await
        .ok();

    Ok(())
}

/// 给已有相册追加新照片（支持已上传 URL 或 Base64，自动更新数量并发布更新相册动态）
pub async fn append_album_images(
    pool: &SqlitePool,
    album_id: i64,
    images_input: &[String],
) -> Result<i64, String> {
    if images_input.is_empty() {
        return Err("请至少选择一张要添加的图片".into());
    }

    let row = sqlx::query_as::<_, AlbumRecord>(
        "SELECT id, album_name, description, ts_dir, album_url, image_count, images_json, photo_meta_json, likes, comments_json_url, created_at, last_upload_at, deleted_at, source, external_id
         FROM albums WHERE id = ?1 AND deleted_at IS NULL",
    )
        .bind(album_id)
        .fetch_one(pool)
        .await
        .map_err(|e| format!("查询目标相册失败: {}", e))?;

    let dir = PathBuf::from(ZONE_SOURCE_DIR).join("image").join(&row.ts_dir);
    fs::create_dir_all(&dir).await.map_err(|e| e.to_string())?;

    let mut existing_urls: Vec<String> = serde_json::from_str(&row.images_json).unwrap_or_default();
    let mut meta_map: HashMap<String, PhotoMeta> =
        serde_json::from_str(&row.photo_meta_json).unwrap_or_default();
    let mut added_urls = Vec::new();
    let now = now_secs();

    for (offset, item) in images_input.iter().enumerate() {
        let url = if item.starts_with('/') || item.starts_with("http") {
            item.clone()
        } else {
            let clean = item.split(',').last().unwrap_or(item).trim();
            let bytes = BASE64
                .decode(clean)
                .map_err(|e| format!("第 {} 张图片解码失败: {}", offset + 1, e))?;
            let filename = format!("{}.jpg", new_uid());
            fs::write(dir.join(&filename), bytes)
                .await
                .map_err(|e| e.to_string())?;
            format!("{}/{}", row.album_url, filename)
        };
        existing_urls.push(url.clone());
        added_urls.push(url.clone());
        meta_map.insert(
            url,
            PhotoMeta {
                description: String::new(),
                uploaded_at: now,
            },
        );
    }

    let new_count = existing_urls.len() as i64;
    let new_json = serde_json::to_string(&existing_urls).unwrap_or_else(|_| "[]".into());
    let new_meta_json = serde_json::to_string(&meta_map).unwrap_or_else(|_| "{}".into());

    sqlx::query(
        "UPDATE albums SET image_count = ?1, images_json = ?2, photo_meta_json = ?3, last_upload_at = ?4 WHERE id = ?5",
    )
        .bind(new_count)
        .bind(&new_json)
        .bind(&new_meta_json)
        .bind(now)
        .bind(album_id)
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;

    let added_json = serde_json::to_string(&added_urls).unwrap_or_else(|_| "[]".into());
    record_activity(
        pool,
        "album_append",
        "album",
        album_id,
        &row.album_name,
        &format!("向相册《{}》更新了 {} 张照片", row.album_name, added_urls.len()),
        &added_json,
        now,
    )
        .await;

    Ok(new_count)
}

async fn record_activity(
    pool: &SqlitePool,
    kind: &str,
    target_type: &str,
    target_id: i64,
    title: &str,
    summary: &str,
    images_json: &str,
    created_at: i64,
) {
    let _ = sqlx::query(
        "INSERT INTO activities (kind, target_type, target_id, title, summary, images_json, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )
        .bind(kind)
        .bind(target_type)
        .bind(target_id)
        .bind(title)
        .bind(summary)
        .bind(images_json)
        .bind(created_at)
        .execute(pool)
        .await;
}


pub async fn list_comments_for(
    pool: &SqlitePool,
    target_type: &str,
    target_id: i64,
) -> Vec<CommentRecord> {
    sqlx::query_as::<_, CommentRecord>(
        "SELECT comment_uid, target_type, target_id, user_id, username, avatar_url, content, created_at, parent_id, reply_to
         FROM comments WHERE target_type = ?1 AND target_id = ?2 ORDER BY created_at ASC",
    )
        .bind(target_type)
        .bind(target_id)
        .fetch_all(pool)
        .await
        .unwrap_or_default()
}

pub async fn list_comments_for_album(pool: &SqlitePool, album_id: i64) -> Vec<CommentRecord> {
    sqlx::query_as::<_, CommentRecord>(
        r#"
        SELECT comment_uid, target_type, target_id, user_id, username, avatar_url, content, created_at, parent_id, reply_to
        FROM comments
        WHERE (target_type = 'album' AND target_id = ?1)
           OR (
                target_type = 'activity'
                AND target_id IN (
                    SELECT id FROM activities WHERE target_type = 'album' AND target_id = ?1
                )
              )
        ORDER BY created_at ASC
        "#,
    )
        .bind(album_id)
        .fetch_all(pool)
        .await
        .unwrap_or_default()
}

pub async fn list_comments_with_activity(
    pool: &SqlitePool,
    target_type: &str,
    target_id: i64,
) -> Vec<CommentRecord> {
    sqlx::query_as::<_, CommentRecord>(
        r#"
        SELECT comment_uid, target_type, target_id, user_id, username, avatar_url, content, created_at, parent_id, reply_to
        FROM comments
        WHERE (target_type = ?1 AND target_id = ?2)
           OR (
                target_type = 'activity'
                AND target_id IN (
                    SELECT id FROM activities WHERE target_type = ?1 AND target_id = ?2
                )
              )
        ORDER BY created_at ASC
        "#,
    )
        .bind(target_type)
        .bind(target_id)
        .fetch_all(pool)
        .await
        .unwrap_or_default()
}


/// 2. 修改说说（同步更新 moments、content.txt 及对应动态，保留原 created_at 排序）
pub async fn update_moment(
    pool: &SqlitePool,
    moment_id: i64,
    text: &str,
    images_b64: &[String],
) -> Result<(), String> {
    let row: (String,) = sqlx::query_as("SELECT ts_dir FROM moments WHERE id = ?1")
        .bind(moment_id)
        .fetch_one(pool)
        .await
        .map_err(|_| "说说不存在")?;

    let dir = PathBuf::from(ZONE_SOURCE_DIR).join("text").join(&row.0);
    fs::create_dir_all(&dir).await.map_err(|e| e.to_string())?;
    fs::write(dir.join("content.txt"), text)
        .await
        .map_err(|e| e.to_string())?;

    let url_prefix = format!("/{}/text/{}", ZONE_SOURCE_DIR, row.0);
    let image_urls = save_base64_images(&dir, &url_prefix, images_b64).await?;
    let images_json = serde_json::to_string(&image_urls).unwrap_or_else(|_| "[]".into());
    let now = now_secs();

    sqlx::query("UPDATE moments SET images_json = ?1, updated_at = ?2 WHERE id = ?3")
        .bind(&images_json)
        .bind(now)
        .bind(moment_id)
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;


    sqlx::query(
        "UPDATE activities SET summary = ?1, images_json = ?2, updated_at = ?3
         WHERE target_type = 'moment' AND target_id = ?4",
    )
        .bind(text)
        .bind(&images_json)
        .bind(now)
        .bind(moment_id)
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;

    Ok(())
}

/// 3. 修改日志（同步更新 diaries、article.md 及对应动态，保留原 created_at 排序）
pub async fn update_diary(pool: &SqlitePool, id: i64, markdown: &str) -> Result<(), String> {
    let row = get_diary_by_id(pool, id)
        .await
        .ok_or_else(|| "日志不存在".to_string())?;

    let md_path = PathBuf::from(ZONE_SOURCE_DIR)
        .join("diary")
        .join(&row.ts_dir)
        .join("content.md");
    fs::write(&md_path, markdown)
        .await
        .map_err(|e| e.to_string())?;

    let now = now_secs();
    sqlx::query("UPDATE diaries SET markdown = ?1, updated_at = ?2 WHERE id = ?3")
        .bind(markdown)
        .bind(now)
        .bind(id)
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;

    let (title, summary) = extract_diary_title_and_summary(markdown);
    sqlx::query(
        "UPDATE activities SET title = ?1, summary = ?2, updated_at = ?3
         WHERE target_type = 'diary' AND target_id = ?4",
    )
        .bind(&title)
        .bind(&summary)
        .bind(now)
        .bind(id)
        .execute(pool)
        .await
        .ok();

    Ok(())
}

/// 4. 删除动态并按需同步清理说说 / 日志 / 相册及磁盘媒体文件
/// 删除动态并按需同步清理说说 / 日志 / 相册及磁盘媒体文件
pub async fn delete_activity_cascade(
    pool: &SqlitePool,
    act_id: i64,
    delete_media: bool,
) -> Result<(), String> {
    let row: (String, String, i64, String) = sqlx::query_as(
        "SELECT kind, target_type, target_id, images_json FROM activities WHERE id = ?1",
    )
        .bind(act_id)
        .fetch_one(pool)
        .await
        .map_err(|_| "动态不存在")?;

    let (kind, _target_type, target_id, images_json) = row;
    let urls: Vec<String> = serde_json::from_str(&images_json).unwrap_or_default();

    match kind.as_str() {
        "moment" => {
            for url in &urls {
                if let Some(rel) = url.strip_prefix('/') {
                    let _ = fs::remove_file(PathBuf::from(rel)).await;
                }
            }
            delete_moment_by_id(pool, target_id).await?;
            return Ok(());
        }
        "diary" => {
            for url in &urls {
                if let Some(rel) = url.strip_prefix('/') {
                    let _ = fs::remove_file(PathBuf::from(rel)).await;
                }
            }
            delete_diary_by_id(pool, target_id).await?;
            return Ok(());
        }
        "album_create" | "album_append" => {
            if delete_media && !urls.is_empty() {
                for url in &urls {
                    if let Some(rel) = url.strip_prefix('/') {
                        let _ = fs::remove_file(PathBuf::from(rel)).await;
                    }
                }
                if let Ok((old_json,)) =
                    sqlx::query_as::<_, (String,)>("SELECT images_json FROM albums WHERE id = ?1")
                        .bind(target_id)
                        .fetch_one(pool)
                        .await
                {
                    let mut album_urls: Vec<String> =
                        serde_json::from_str(&old_json).unwrap_or_default();
                    album_urls.retain(|u| !urls.contains(u));
                    let new_count = album_urls.len() as i64;
                    let new_json =
                        serde_json::to_string(&album_urls).unwrap_or_else(|_| "[]".into());
                    let _ = sqlx::query(
                        "UPDATE albums SET image_count = ?1, images_json = ?2 WHERE id = ?3",
                    )
                        .bind(new_count)
                        .bind(&new_json)
                        .bind(target_id)
                        .execute(pool)
                        .await;
                }
            }
        }
        _ => {}
    }

    sqlx::query("DELETE FROM comments WHERE target_type = 'activity' AND target_id = ?1")
        .bind(act_id)
        .execute(pool)
        .await
        .ok();

    sqlx::query("DELETE FROM activities WHERE id = ?1")
        .bind(act_id)
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;

    Ok(())
}

pub async fn get_moment_by_id(pool: &SqlitePool, id: i64) -> Option<MomentSyncItem> {
    let r = sqlx::query_as::<_, MomentRecord>(
        "SELECT id, ts_dir, txt_url, images_json, likes, comments_json_url, created_at, updated_at, source, external_id, quoted_json
         FROM moments WHERE id = ?1",
    )
        .bind(id)
        .fetch_optional(pool)
        .await
        .ok()??;

    let disk_txt = PathBuf::from(ZONE_SOURCE_DIR)
        .join("text")
        .join(&r.ts_dir)
        .join("content.txt");
    let text = fs::read_to_string(disk_txt).await.unwrap_or_default();
    let images: Vec<String> = serde_json::from_str(&r.images_json).unwrap_or_default();
    let liked_users = list_like_users(pool, "moment", r.id).await;
    Some(MomentSyncItem {
        id: r.id,
        text,
        txt_url: r.txt_url,
        images,
        likes: r.likes,
        liked_users,
        comments_json_url: r.comments_json_url,
        created_at: r.created_at,
        updated_at: r.updated_at,
        source: r.source,
        external_id: r.external_id,
        quoted_json: r.quoted_json,
    })
}

pub async fn get_diary_by_id(pool: &SqlitePool, id: i64) -> Option<DiaryRecord> {
    sqlx::query_as::<_, DiaryRecord>(
        "SELECT id, markdown, ts_dir, md_url, likes, comments_json_url, created_at, updated_at, source, external_id
         FROM diaries WHERE id = ?1",
    )
        .bind(id)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
}

#[allow(dead_code)]
pub async fn list_albums(pool: &SqlitePool) -> Vec<AlbumRecord> {
    sqlx::query_as::<_, AlbumRecord>(
        "SELECT id, album_name, description, ts_dir, album_url, image_count, images_json, photo_meta_json, likes, comments_json_url, created_at, last_upload_at, deleted_at, source, external_id
     FROM albums
     WHERE deleted_at IS NULL
     ORDER BY created_at DESC",
    )

        .fetch_all(pool)
        .await
        .unwrap_or_default()
}

pub async fn get_album_by_id(pool: &SqlitePool, id: i64) -> Option<AlbumRecord> {
    sqlx::query_as::<_, AlbumRecord>(
        "SELECT id, album_name, description, ts_dir, album_url, image_count, images_json, photo_meta_json, likes, comments_json_url, created_at, last_upload_at, deleted_at, source, external_id
         FROM albums WHERE id = ?1 AND deleted_at IS NULL",
    )
        .bind(id)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
}

#[allow(dead_code)]
pub async fn list_all_activities(pool: &SqlitePool) -> Vec<ActivityFeedItem> {
    let rows = sqlx::query_as::<_, ActivityRecord>(
        "SELECT id, kind, target_type, target_id, title, summary, images_json, created_at, updated_at, views
         FROM activities ORDER BY id DESC LIMIT 30",
    )
        .fetch_all(pool)
        .await
        .unwrap_or_default();

    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let images: Vec<String> = serde_json::from_str(&r.images_json).unwrap_or_default();
        // 说说和日志与动态 1:1 对应，双向聚合评论；相册的每条追加动态保持独立
        let comments = match r.target_type.as_str() {
            "moment" | "diary" => {
                list_comments_with_activity(pool, &r.target_type, r.target_id).await
            }
            _ => list_comments_for(pool, "activity", r.id).await,
        };

        let likes: i64 = match r.target_type.as_str() {
            "moment" => sqlx::query_as::<_, (i64,)>("SELECT likes FROM moments WHERE id = ?1")
                .bind(r.target_id)
                .fetch_one(pool)
                .await
                .map(|x| x.0)
                .unwrap_or(0),
            "diary" => sqlx::query_as::<_, (i64,)>("SELECT likes FROM diaries WHERE id = ?1")
                .bind(r.target_id)
                .fetch_one(pool)
                .await
                .map(|x| x.0)
                .unwrap_or(0),
            _ => sqlx::query_as::<_, (i64,)>(
                "SELECT COUNT(*) FROM likes WHERE target_type = 'activity' AND target_id = ?1",
            )
                .bind(r.id)
                .fetch_one(pool)
                .await
                .map(|x| x.0)
                .unwrap_or(0),
        };

        out.push(ActivityFeedItem {
            id: r.id,
            kind: r.kind,
            target_type: r.target_type,
            target_id: r.target_id,
            title: r.title,
            summary: r.summary,
            preview_images: images.clone(), // <-- 改成 images.clone()
            images,
            likes,
            comments,
            created_at: r.created_at,
            updated_at: r.updated_at,
            views: r.views,
            tags: vec![],
        });
    }
    out
}

pub async fn get_activity_and_inc_view(pool: &SqlitePool, id: i64) -> Option<ActivityFeedItem> {
    let _ = sqlx::query("UPDATE activities SET views = views + 1 WHERE id = ?1")
        .bind(id)
        .execute(pool)
        .await;

    let r = sqlx::query_as::<_, ActivityRecord>(
        "SELECT id, kind, target_type, target_id, title, summary, images_json, created_at, updated_at, views
         FROM activities WHERE id = ?1",
    )
        .bind(id)
        .fetch_optional(pool)
        .await
        .ok()??;

    let images: Vec<String> = serde_json::from_str(&r.images_json).unwrap_or_default();
    let comments = match r.target_type.as_str() {
        "moment" | "diary" => {
            list_comments_with_activity(pool, &r.target_type, r.target_id).await
        }
        _ => list_comments_for(pool, "activity", r.id).await,
    };

    let likes: i64 = match r.target_type.as_str() {
        "moment" => sqlx::query_as::<_, (i64,)>("SELECT likes FROM moments WHERE id = ?1")
            .bind(r.target_id)
            .fetch_one(pool)
            .await
            .map(|x| x.0)
            .unwrap_or(0),
        "diary" => sqlx::query_as::<_, (i64,)>("SELECT likes FROM diaries WHERE id = ?1")
            .bind(r.target_id)
            .fetch_one(pool)
            .await
            .map(|x| x.0)
            .unwrap_or(0),
        _ => sqlx::query_as::<_, (i64,)>(
            "SELECT COUNT(*) FROM likes WHERE target_type = 'activity' AND target_id = ?1",
        )
            .bind(r.id)
            .fetch_one(pool)
            .await
            .map(|x| x.0)
            .unwrap_or(0),
    };

    Some(ActivityFeedItem {
        id: r.id,
        kind: r.kind,
        target_type: r.target_type,
        target_id: r.target_id,
        title: r.title,
        summary: r.summary,
        images: images.clone(),
        likes,
        comments,
        created_at: r.created_at,
        updated_at: r.updated_at,
        views: r.views,
        tags: vec![],
        preview_images: images.clone(),
    })
}

/// 软删除相册（移入回收站）
pub async fn soft_delete_album(pool: &SqlitePool, album_id: i64) -> Result<(), String> {
    let now = now_secs();
    let res = sqlx::query("UPDATE albums SET deleted_at = ?1 WHERE id = ?2 AND deleted_at IS NULL")
        .bind(now)
        .bind(album_id)
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;

    if res.rows_affected() == 0 {
        return Err("相册不存在或已在回收站中".into());
    }
    Ok(())
}

/// 查询回收站中的全部已删除相册
pub async fn list_deleted_albums(pool: &SqlitePool) -> Vec<AlbumSyncItem> {
    let rows = sqlx::query_as::<_, AlbumRecord>(
        "SELECT id, album_name, description, ts_dir, album_url, image_count, images_json, photo_meta_json, likes, comments_json_url, created_at, last_upload_at, deleted_at, source, external_id
         FROM albums WHERE deleted_at IS NOT NULL ORDER BY deleted_at DESC",
    )
        .fetch_all(pool)
        .await
        .unwrap_or_default();

    rows.into_iter()
        .map(|r| {
            let images: Vec<String> = serde_json::from_str(&r.images_json).unwrap_or_default();
            AlbumSyncItem {
                id: r.id,
                album_name: r.album_name,
                description: r.description,
                album_url: r.album_url,
                image_count: r.image_count,
                images,
                likes: r.likes,
                comments_json_url: r.comments_json_url,
                created_at: r.created_at,
                last_upload_at: r.last_upload_at,
                deleted_at: r.deleted_at,
                source: r.source,
                external_id: r.external_id,
            }
        })
        .collect()
}

/// 从回收站恢复相册
pub async fn restore_album(pool: &SqlitePool, album_id: i64) -> Result<(), String> {
    let res = sqlx::query("UPDATE albums SET deleted_at = NULL WHERE id = ?1")
        .bind(album_id)
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;

    if res.rows_affected() == 0 {
        return Err("回收站中未找到该相册".into());
    }
    Ok(())
}

/// 清理本地媒体 URL 对应的磁盘文件，若其所在的 UUID 媒体目录已空则一并移除
async fn cleanup_local_media_urls(urls: &[String], allowed_subdir: &str) {
    let prefix = format!("/{}/{}/", ZONE_SOURCE_DIR, allowed_subdir);
    let base_dir = PathBuf::from(ZONE_SOURCE_DIR).join(allowed_subdir);
    let mut candidate_dirs = std::collections::HashSet::new();
    for u in urls {
        let trimmed = u.trim();
        let Some(rel) = trimmed.strip_prefix(&prefix) else {
            continue;
        };
        if rel.is_empty() || rel.contains("..") {
            continue;
        }
        let file_path = base_dir.join(rel);
        let _ = fs::remove_file(&file_path).await;
        if let Some(parent) = file_path.parent() {
            if parent.parent() == Some(base_dir.as_path()) {
                candidate_dirs.insert(parent.to_path_buf());
            }
        }
    }
    for dir in candidate_dirs {
        let _ = fs::remove_dir(dir).await;
    }
}

fn collect_quoted_media_urls(val: &serde_json::Value, out: &mut Vec<String>) {
    if let Some(arr) = val.get("media_urls").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(s) = item.as_str() {
                if !s.trim().is_empty() {
                    out.push(s.trim().to_string());
                }
            }
        }
    }
    if let Some(nested) = val.get("quoted") {
        collect_quoted_media_urls(nested, out);
    }
}

/// 彻底删除相册（清理磁盘目录、媒体文件、关联动态与评论）
pub async fn permanently_delete_album(pool: &SqlitePool, album_id: i64) -> Result<(), String> {
    let row: Option<(String, String)> =
        sqlx::query_as("SELECT ts_dir, images_json FROM albums WHERE id = ?1")
            .bind(album_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| e.to_string())?;

    if let Some((ts_dir, images_json)) = row {
        let dir = PathBuf::from(ZONE_SOURCE_DIR).join("image").join(ts_dir);
        let _ = fs::remove_dir_all(dir).await;
        if let Ok(imgs) = serde_json::from_str::<Vec<String>>(&images_json) {
            cleanup_local_media_urls(&imgs, "image").await;
        }
    }

    sqlx::query("DELETE FROM comments WHERE target_type = 'album' AND target_id = ?1")
        .bind(album_id)
        .execute(pool)
        .await
        .ok();

    sqlx::query("DELETE FROM activities WHERE target_type = 'album' AND target_id = ?1")
        .bind(album_id)
        .execute(pool)
        .await
        .ok();

    sqlx::query("DELETE FROM albums WHERE id = ?1")
        .bind(album_id)
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;

    Ok(())
}

pub async fn update_album_photo_desc(
    pool: &SqlitePool,
    album_id: i64,
    photo_url: &str,
    description: &str,
) -> Result<(), String> {
    let row = get_album_by_id(pool, album_id)
        .await
        .ok_or_else(|| "相册不存在".to_string())?;

    let mut meta_map: HashMap<String, PhotoMeta> =
        serde_json::from_str(&row.photo_meta_json).unwrap_or_default();

    let entry = meta_map
        .entry(photo_url.to_string())
        .or_insert_with(|| PhotoMeta {
            description: String::new(),
            uploaded_at: row.created_at,
        });
    entry.description = description.trim().to_string();

    let updated_json = serde_json::to_string(&meta_map).unwrap_or_else(|_| "{}".into());
    sqlx::query("UPDATE albums SET photo_meta_json = ?1 WHERE id = ?2")
        .bind(&updated_json)
        .bind(album_id)
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;

    Ok(())
}

fn extract_diary_title_and_summary(markdown: &str) -> (String, String) {
    let normalized = markdown.replace("\r\n", "\n");
    let trimmed = normalized.trim_start();
    let mut title = String::new();
    let mut summary = String::new();
    let mut body = normalized.as_str();

    if let Some(rest) = trimmed.strip_prefix("---\n") {
        if let Some(end_idx) = rest.find("\n---") {
            let yaml_block = &rest[..end_idx];
            body = &rest[end_idx + 4..];
            for line in yaml_block.lines().map(str::trim) {
                if let Some((k, v)) = line.split_once(':') {
                    let val = v.trim().trim_matches('"').trim_matches('\'');
                    match k.trim() {
                        "title" if !val.is_empty() => title = val.chars().take(60).collect(),
                        "description" | "summary" if !val.is_empty() && summary.is_empty() => {
                            summary = val.chars().take(120).collect();
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    if title.is_empty() || summary.is_empty() {
        let mut summary_lines = Vec::new();
        for raw_line in body.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('<') || line.starts_with("![") || line.starts_with("```") {
                continue;
            }
            let clean = line.trim_start_matches('#').trim_start_matches(['-', '*', '>']).trim();
            if clean.is_empty() {
                continue;
            }
            if title.is_empty() {
                title = clean.chars().take(60).collect();
            } else if summary.is_empty() {
                summary_lines.push(clean);
                if summary_lines.join(" ").chars().count() >= 120 {
                    break;
                }
            }
        }
        if summary.is_empty() {
            summary = summary_lines.join(" ").chars().take(120).collect();
        }
    }

    if title.is_empty() {
        title = "无题日志".to_string();
    }
    (title, summary)
}

/// 按 diary.id 删除日志及关联动态、评论
pub async fn delete_diary_by_id(pool: &SqlitePool, diary_id: i64) -> Result<(), String> {
    if let Some(d) = get_diary_by_id(pool, diary_id).await {
        let dir = PathBuf::from(ZONE_SOURCE_DIR).join("diary").join(&d.ts_dir);
        let _ = fs::remove_dir_all(dir).await;
    }

    sqlx::query(
        "DELETE FROM comments WHERE target_type = 'diary' AND target_id = ?1
         OR (target_type = 'activity' AND target_id IN (
             SELECT id FROM activities WHERE target_type = 'diary' AND target_id = ?1
         ))",
    )
        .bind(diary_id)
        .execute(pool)
        .await
        .ok();

    sqlx::query("DELETE FROM activities WHERE target_type = 'diary' AND target_id = ?1")
        .bind(diary_id)
        .execute(pool)
        .await
        .ok();

    sqlx::query("DELETE FROM diaries WHERE id = ?1")
        .bind(diary_id)
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;

    Ok(())
}

/// 按 moment.id 删除说说及关联媒体文件、动态、评论
pub async fn delete_moment_by_id(pool: &SqlitePool, moment_id: i64) -> Result<(), String> {
    let row: Option<(String, String, String)> =
        sqlx::query_as("SELECT ts_dir, images_json, quoted_json FROM moments WHERE id = ?1")
            .bind(moment_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| e.to_string())?;

    if let Some((ts_dir, images_json, quoted_json)) = row {
        let dir = PathBuf::from(ZONE_SOURCE_DIR).join("text").join(ts_dir);
        let _ = fs::remove_dir_all(dir).await;
        let mut media_urls = serde_json::from_str::<Vec<String>>(&images_json).unwrap_or_default();
        if !quoted_json.trim().is_empty() {
            if let Ok(qval) = serde_json::from_str::<serde_json::Value>(&quoted_json) {
                collect_quoted_media_urls(&qval, &mut media_urls);
            }
        }
        cleanup_local_media_urls(&media_urls, "text").await;
    }

    sqlx::query(
        "DELETE FROM comments WHERE (target_type = 'moment' AND target_id = ?1)
         OR (target_type = 'activity' AND target_id IN (
             SELECT id FROM activities WHERE target_type = 'moment' AND target_id = ?1
         ))",
    )
        .bind(moment_id)
        .execute(pool)
        .await
        .ok();

    sqlx::query("DELETE FROM activities WHERE target_type = 'moment' AND target_id = ?1")
        .bind(moment_id)
        .execute(pool)
        .await
        .ok();

    sqlx::query("DELETE FROM moments WHERE id = ?1")
        .bind(moment_id)
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;

    Ok(())
}



/// 查询某个目标的点赞用户列表（用于展示 "A、B、C 等N人赞了"）
pub async fn list_like_users(pool: &SqlitePool, target_type: &str, target_id: i64) -> Vec<String> {
    let rows: Vec<(String,)> = sqlx::query_as(
        "SELECT CASE WHEN username != '' THEN username ELSE user_id END
         FROM likes WHERE target_type = ?1 AND target_id = ?2 ORDER BY rowid ASC",
    )
        .bind(target_type)
        .bind(target_id)
        .fetch_all(pool)
        .await
        .unwrap_or_default();

    rows.into_iter().map(|(u,)| u).collect()
}

pub async fn has_user_liked(
    pool: &SqlitePool,
    user_id: &str,
    target_type: &str,
    target_id: i64,
) -> bool {
    let row: Option<(i64,)> = sqlx::query_as(
        "SELECT 1 FROM likes WHERE user_id = ?1 AND target_type = ?2 AND target_id = ?3 LIMIT 1",
    )
        .bind(user_id)
        .bind(target_type)
        .bind(target_id)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten();
    row.is_some()
}

/// 用户修改昵称或头像后，同步更新内容库中绑定的评论与点赞记录
pub async fn sync_user_profile(
    pool: &SqlitePool,
    user_id: &str,
    old_username: &str,
    new_username: &str,
    new_avatar_url: &str,
) {
    sqlx::query("UPDATE comments SET username = ?1, avatar_url = ?2 WHERE user_id = ?3")
        .bind(new_username)
        .bind(new_avatar_url)
        .bind(user_id)
        .execute(pool)
        .await
        .ok();

    if !old_username.is_empty() {
        sqlx::query(
            "UPDATE comments SET user_id = ?1, username = ?2, avatar_url = ?3
             WHERE user_id = '' AND username = ?4",
        )
            .bind(user_id)
            .bind(new_username)
            .bind(new_avatar_url)
            .bind(old_username)
            .execute(pool)
            .await
            .ok();

        if old_username != new_username {
            sqlx::query("UPDATE comments SET reply_to = ?1 WHERE reply_to = ?2")
                .bind(new_username)
                .bind(old_username)
                .execute(pool)
                .await
                .ok();

            if old_username != user_id {
                sqlx::query(
                    "DELETE FROM likes WHERE user_id = ?1 AND EXISTS (
                         SELECT 1 FROM likes l2 WHERE l2.user_id = ?2 AND l2.target_type = likes.target_type AND l2.target_id = likes.target_id
                     )",
                )
                    .bind(old_username)
                    .bind(user_id)
                    .execute(pool)
                    .await
                    .ok();

                sqlx::query("UPDATE likes SET user_id = ?1, username = ?2 WHERE user_id = ?3")
                    .bind(user_id)
                    .bind(new_username)
                    .bind(old_username)
                    .execute(pool)
                    .await
                    .ok();
            }
        }
    }

    sqlx::query("UPDATE likes SET username = ?1 WHERE user_id = ?2")
        .bind(new_username)
        .bind(user_id)
        .execute(pool)
        .await
        .ok();
}

/// 启动时回填并对齐旧版评论/点赞与 user_id 的绑定关系
pub async fn backfill_user_bindings(pool: &SqlitePool, users: &[crate::db::User]) {
    for u in users {
        sqlx::query(
            "UPDATE comments SET user_id = ?1, avatar_url = ?2 WHERE user_id = '' AND username = ?3",
        )
            .bind(&u.id)
            .bind(&u.avatar_url)
            .bind(&u.username)
            .execute(pool)
            .await
            .ok();

        sqlx::query("UPDATE comments SET username = ?1, avatar_url = ?2 WHERE user_id = ?3")
            .bind(&u.username)
            .bind(&u.avatar_url)
            .bind(&u.id)
            .execute(pool)
            .await
            .ok();

        if u.id != u.username {
            sqlx::query(
                "DELETE FROM likes WHERE user_id = ?1 AND EXISTS (
                     SELECT 1 FROM likes l2 WHERE l2.user_id = ?2 AND l2.target_type = likes.target_type AND l2.target_id = likes.target_id
                 )",
            )
                .bind(&u.username)
                .bind(&u.id)
                .execute(pool)
                .await
                .ok();

            sqlx::query("UPDATE likes SET user_id = ?1, username = ?2 WHERE user_id = ?3")
                .bind(&u.id)
                .bind(&u.username)
                .bind(&u.username)
                .execute(pool)
                .await
                .ok();
        }

        sqlx::query("UPDATE likes SET username = ?1 WHERE user_id = ?2")
            .bind(&u.username)
            .bind(&u.id)
            .execute(pool)
            .await
            .ok();
    }

    sqlx::query("UPDATE moments SET likes = (SELECT COUNT(*) FROM likes WHERE target_type = 'moment' AND target_id = moments.id)")
        .execute(pool)
        .await
        .ok();
    sqlx::query("UPDATE diaries SET likes = (SELECT COUNT(*) FROM likes WHERE target_type = 'diary' AND target_id = diaries.id)")
        .execute(pool)
        .await
        .ok();
    sqlx::query("UPDATE albums SET likes = (SELECT COUNT(*) FROM likes WHERE target_type = 'album' AND target_id = albums.id)")
        .execute(pool)
        .await
        .ok();
}

pub async fn list_moment_views_map(pool: &SqlitePool) -> HashMap<i64, i64> {
    let rows: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT target_id, COALESCE(MAX(views), 0) FROM activities WHERE target_type = 'moment' GROUP BY target_id",
    )
        .fetch_all(pool)
        .await
        .unwrap_or_default();
    rows.into_iter().collect()
}

pub async fn create_ama_question(
    pool: &SqlitePool,
    user_id: &str,
    question: &str,
    card_style: &str,
    avatar_bg: &str,
) -> Result<i64, String> {
    let q = question.trim();
    if q.is_empty() {
        return Err("提问内容不能为空".into());
    }
    if q.chars().count() > 500 {
        return Err("提问字数不能超过 500 字".into());
    }
    let style = match card_style.trim() {
        "stars" | "ocean" | "sunshine" | "snow" | "rain" | "sakura" | "meadow" => card_style.trim(),
        _ => "default",
    };
    let res = sqlx::query(
        "INSERT INTO ama_questions (user_id, question, answer, card_style, avatar_bg, views, likes, created_at, answered_at) VALUES (?1, ?2, '', ?3, ?4, 0, 0, ?5, 0)",
    )
        .bind(user_id)
        .bind(q)
        .bind(style)
        .bind(avatar_bg)
        .bind(now_secs())
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;
    Ok(res.last_insert_rowid())
}

pub async fn list_ama_questions(pool: &SqlitePool) -> Vec<AmaRecord> {
    sqlx::query_as::<_, AmaRecord>("SELECT id, user_id, question, answer, card_style, avatar_bg, views, likes, created_at, answered_at FROM ama_questions ORDER BY id DESC LIMIT 200")
        .fetch_all(pool)
        .await
        .unwrap_or_default()
}

pub async fn inc_all_ama_views(pool: &SqlitePool) {
    sqlx::query("UPDATE ama_questions SET views = views + 1")
        .execute(pool)
        .await
        .ok();
}

pub async fn answer_ama_question(pool: &SqlitePool, id: i64, answer: &str) -> Result<(), String> {
    let ans = answer.trim();
    if ans.is_empty() {
        return Err("回答内容不能为空".into());
    }
    if ans.chars().count() > 2000 {
        return Err("回答字数不能超过 2000 字".into());
    }
    sqlx::query("UPDATE ama_questions SET answer = ?1, answered_at = ?2 WHERE id = ?3")
        .bind(ans)
        .bind(now_secs())
        .bind(id)
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub async fn delete_ama_question(pool: &SqlitePool, id: i64) -> Result<(), String> {
    sqlx::query("DELETE FROM ama_questions WHERE id = ?1")
        .bind(id)
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;
    sqlx::query("DELETE FROM comments WHERE target_type = 'ama' AND target_id = ?1")
        .bind(id)
        .execute(pool)
        .await
        .ok();
    sqlx::query("DELETE FROM likes WHERE target_type = 'ama' AND target_id = ?1")
        .bind(id)
        .execute(pool)
        .await
        .ok();
    Ok(())
}

pub async fn count_recent_user_content(pool: &SqlitePool, uid: &str, since_ts: i64) -> i64 {
    let c_cnt: i64 = sqlx::query_as::<_, (i64,)>(
        "SELECT COUNT(DISTINCT comment_uid) FROM comments WHERE user_id = ?1 AND created_at >= ?2",
    )
        .bind(uid)
        .bind(since_ts)
        .fetch_one(pool)
        .await
        .map(|r| r.0)
        .unwrap_or(0);
    let ama_cnt: i64 = sqlx::query_as::<_, (i64,)>(
        "SELECT COUNT(*) FROM ama_questions WHERE user_id = ?1 AND created_at >= ?2",
    )
        .bind(uid)
        .bind(since_ts)
        .fetch_one(pool)
        .await
        .map(|r| r.0)
        .unwrap_or(0);
    c_cnt + ama_cnt
}

pub async fn delete_recent_user_content(pool: &SqlitePool, uid: &str, since_ts: i64) {
    sqlx::query("DELETE FROM comments WHERE user_id = ?1 AND created_at >= ?2")
        .bind(uid)
        .bind(since_ts)
        .execute(pool)
        .await
        .ok();
    sqlx::query("DELETE FROM ama_questions WHERE user_id = ?1 AND created_at >= ?2")
        .bind(uid)
        .bind(since_ts)
        .execute(pool)
        .await
        .ok();
}

/// 通用同步状态读取
pub async fn get_sync_state(pool: &SqlitePool, key: &str) -> Option<String> {
    sqlx::query_as::<_, (String,)>("SELECT value FROM sync_state WHERE key = ?1 LIMIT 1")
        .bind(key)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
        .map(|(v,)| v)
}

/// 通用同步状态写入
pub async fn set_sync_state(pool: &SqlitePool, key: &str, value: &str) -> Result<(), String> {
    sqlx::query(
        "INSERT INTO sync_state (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
    )
    .bind(key)
    .bind(value)
    .execute(pool)
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// 删除指定同步状态键
pub async fn delete_sync_state(pool: &SqlitePool, key: &str) {
    let _ = sqlx::query("DELETE FROM sync_state WHERE key = ?1")
        .bind(key)
        .execute(pool)
        .await;
}

async fn local_media_url_exists_on_disk(url: &str, allowed_subdir: &str) -> bool {
    let trimmed = url.trim();
    let prefix = format!("/{}/{}/", ZONE_SOURCE_DIR, allowed_subdir);
    let Some(rel) = trimmed.strip_prefix(&prefix) else {
        return false;
    };
    if rel.is_empty() || rel.contains("..") {
        return false;
    }
    let file_path = PathBuf::from(ZONE_SOURCE_DIR).join(allowed_subdir).join(rel);
    fs::metadata(&file_path)
        .await
        .map(|m| m.is_file() && m.len() > 0)
        .unwrap_or(false)
}

/// 检查已有 QQ 空间说说是否已完备（无外链、所有本地媒体文件存在且不少于远端媒体数）
pub async fn is_qzone_moment_complete(
    pool: &SqlitePool,
    external_id: &str,
    expected_media_count: usize,
) -> bool {
    let ext_id = external_id.trim();
    if ext_id.is_empty() {
        return false;
    }
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT images_json, quoted_json FROM moments WHERE source = 'qzone' AND external_id = ?1 LIMIT 1",
    )
    .bind(ext_id)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten();
    let Some((imgs_json, quoted_json)) = row else {
        return false;
    };
    if imgs_json.contains("http://") || imgs_json.contains("https://") {
        return false;
    }
    let mut urls = serde_json::from_str::<Vec<String>>(&imgs_json).unwrap_or_default();
    if !quoted_json.trim().is_empty() {
        if let Ok(qval) = serde_json::from_str::<serde_json::Value>(&quoted_json) {
            let mut quoted_media = Vec::new();
            collect_quoted_media_urls(&qval, &mut quoted_media);
            if quoted_media
                .iter()
                .any(|u| u.starts_with("http://") || u.starts_with("https://"))
            {
                return false;
            }
            urls.extend(quoted_media);
        }
    }
    if urls.len() < expected_media_count {
        return false;
    }
    for u in &urls {
        if !local_media_url_exists_on_disk(u, "text").await {
            return false;
        }
    }
    true
}

/// 为已同步的 QQ 空间说说回填引用链接（仅当 quoted_json 中尚无 url 时写入）
pub async fn backfill_qzone_moment_quote_url(
    pool: &SqlitePool,
    external_id: &str,
    url: &str,
) -> Result<bool, String> {
    let ext_id = external_id.trim();
    let clean_url = url.trim();
    if ext_id.is_empty()
        || (!clean_url.starts_with("http://") && !clean_url.starts_with("https://"))
    {
        return Ok(false);
    }
    let row: Option<(String,)> = sqlx::query_as(
        "SELECT quoted_json FROM moments WHERE source = 'qzone' AND external_id = ?1 LIMIT 1",
    )
    .bind(ext_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| format!("查询 quoted_json 失败: {}", e))?;
    let Some((quoted_json,)) = row else {
        return Ok(false);
    };
    if quoted_json.trim().is_empty() || quoted_json.trim() == "none" {
        return Ok(false);
    }
    let Ok(mut qt) = serde_json::from_str::<QuotedTweet>(&quoted_json) else {
        return Ok(false);
    };
    if qt.url.trim() == clean_url {
        return Ok(false);
    }
    qt.url = clean_url.to_string();
    let updated = serde_json::to_string(&qt)
        .map_err(|e| format!("序列化 quoted_json 失败: {}", e))?;
    sqlx::query(
        "UPDATE moments SET quoted_json = ?1 WHERE source = 'qzone' AND external_id = ?2",
    )
    .bind(&updated)
    .bind(ext_id)
    .execute(pool)
    .await
    .map_err(|e| format!("回填 quoted_json.url 失败: {}", e))?;
    Ok(true)
}

/// 检查已有 QQ 空间相册是否已完备（无外链且全部本地文件存在），若完备则返回本地媒体数量
pub async fn get_qzone_album_localized_count(pool: &SqlitePool, external_id: &str) -> Option<usize> {
    let ext_id = external_id.trim();
    if ext_id.is_empty() {
        return None;
    }
    let row: Option<(String,)> = sqlx::query_as(
        "SELECT images_json FROM albums WHERE source = 'qzone' AND external_id = ?1 AND deleted_at IS NULL LIMIT 1",
    )
    .bind(ext_id)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten();
    let (imgs_json,) = row?;
    if imgs_json.contains("http://") || imgs_json.contains("https://") {
        return None;
    }
    let urls = serde_json::from_str::<Vec<String>>(&imgs_json).ok()?;
    for u in &urls {
        if !local_media_url_exists_on_disk(u, "image").await {
            return None;
        }
    }
    Some(urls.len())
}

/// 列出本地已同步的全部 QQ 空间说说 (id, external_id, created_at)
pub async fn list_qzone_moments_for_reconcile(pool: &SqlitePool) -> Vec<(i64, String, i64)> {
    sqlx::query_as::<_, (i64, String, i64)>(
        "SELECT id, external_id, created_at FROM moments WHERE source = 'qzone' AND external_id != ''",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_default()
}

/// 列出本地已同步的全部 QQ 空间日志 (id, external_id, created_at)
pub async fn list_qzone_diaries_for_reconcile(pool: &SqlitePool) -> Vec<(i64, String, i64)> {
    sqlx::query_as::<_, (i64, String, i64)>(
        "SELECT id, external_id, created_at FROM diaries WHERE source = 'qzone' AND external_id != ''",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_default()
}

/// 列出本地已同步的全部未删除 QQ 空间相册 (id, external_id, created_at)
pub async fn list_qzone_albums_for_reconcile(pool: &SqlitePool) -> Vec<(i64, String, i64)> {
    sqlx::query_as::<_, (i64, String, i64)>(
        "SELECT id, external_id, created_at FROM albums WHERE source = 'qzone' AND external_id != '' AND deleted_at IS NULL",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_default()
}

/// 全量替换已有 QQ 空间相册的媒体列表（用于同步相册内照片新增/删除，并清理磁盘孤立旧文件）
pub async fn replace_qzone_album_media(
    pool: &SqlitePool,
    external_id: &str,
    album_name: &str,
    description: &str,
    new_image_urls: &[String],
    created_at: i64,
) -> Result<(usize, usize), String> {
    let ext_id = external_id.trim();
    let row: Option<(i64, String, String)> = sqlx::query_as(
        "SELECT id, images_json, description FROM albums WHERE external_id = ?1 AND deleted_at IS NULL LIMIT 1",
    )
    .bind(ext_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| e.to_string())?;
    let Some((existing_id, old_images_json, _old_desc)) = row else {
        return Ok((0, 0));
    };

    let old_urls: Vec<String> = serde_json::from_str(&old_images_json).unwrap_or_default();
    let old_len = old_urls.len();
    let new_len = new_image_urls.len();
    let new_set: std::collections::HashSet<&str> = new_image_urls.iter().map(|s| s.as_str()).collect();
    for old_u in &old_urls {
        if !new_set.contains(old_u.as_str()) {
            if let Some(rel) = old_u.strip_prefix('/') {
                let _ = fs::remove_file(PathBuf::from(rel)).await;
            }
        }
    }

    let new_images_json = serde_json::to_string(new_image_urls).unwrap_or_else(|_| "[]".into());
    let mut meta_map: HashMap<String, PhotoMeta> = HashMap::new();
    for u in new_image_urls {
        meta_map.insert(
            u.clone(),
            PhotoMeta {
                description: String::new(),
                uploaded_at: created_at,
            },
        );
    }
    let photo_meta_json = serde_json::to_string(&meta_map).unwrap_or_else(|_| "{}".into());

    let name_trimmed = if album_name.trim().is_empty() {
        "QQ空间相册"
    } else {
        album_name.trim()
    };
    let desc_trimmed = description.trim();

    sqlx::query(
        "UPDATE albums SET album_name = ?1, description = ?2, image_count = ?3, images_json = ?4, photo_meta_json = ?5 WHERE id = ?6",
    )
    .bind(name_trimmed)
    .bind(desc_trimmed)
    .bind(new_len as i64)
    .bind(&new_images_json)
    .bind(&photo_meta_json)
    .bind(existing_id)
    .execute(pool)
    .await
    .map_err(|e| e.to_string())?;

    let summary = if desc_trimmed.is_empty() {
        format!("同步了QQ空间相册《{}》", name_trimmed)
    } else {
        desc_trimmed.to_string()
    };
    let _ = sqlx::query(
        "UPDATE activities SET title = ?1, summary = ?2, images_json = ?3 WHERE target_type = 'album' AND target_id = ?4",
    )
    .bind(name_trimmed)
    .bind(&summary)
    .bind(&new_images_json)
    .bind(existing_id)
    .execute(pool)
    .await;

    Ok((old_len, new_len))
}


/// 说说总数
pub async fn count_moments(pool: &SqlitePool) -> i64 {
    sqlx::query_as::<_, (i64,)>("SELECT COUNT(*) FROM moments")
        .fetch_one(pool)
        .await
        .map(|r| r.0)
        .unwrap_or(0)
}

/// 分页查询说说（按时间倒序）
pub async fn list_moments_page(pool: &SqlitePool, limit: i64, offset: i64) -> Vec<MomentSyncItem> {
    let lim = limit.clamp(1, 100);
    let off = offset.max(0);
    let rows = sqlx::query_as::<_, MomentRecord>(
        "SELECT id, ts_dir, txt_url, images_json, likes, comments_json_url, created_at, updated_at, source, external_id, quoted_json
         FROM moments ORDER BY created_at DESC, id DESC LIMIT ?1 OFFSET ?2",
    )
    .bind(lim)
    .bind(off)
    .fetch_all(pool)
    .await
    .unwrap_or_default();

    hydrate_moments_parallel(pool, rows).await
}

/// 轻量获取所有说说的创建时间（用于侧边时间轴，不读取磁盘正文）
pub async fn list_moment_timestamps(pool: &SqlitePool) -> Vec<i64> {
    sqlx::query_as::<_, (i64,)>(
        "SELECT created_at FROM moments ORDER BY created_at DESC, id DESC",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_default()
    .into_iter()
    .map(|r| r.0)
    .collect()
}

/// 计算晚于指定时间戳的说说数量（用于时间轴点击跳转到未加载月份）
pub async fn count_moments_after_ts(pool: &SqlitePool, ts: i64) -> i64 {
    sqlx::query_as::<_, (i64,)>("SELECT COUNT(*) FROM moments WHERE created_at > ?1")
        .bind(ts)
        .fetch_one(pool)
        .await
        .map(|r| r.0)
        .unwrap_or(0)
}

/// 主页混合动态流轻量索引项
#[derive(Debug, Clone)]
pub enum HomeFeedKey {
    Diary(i64),
    Moment(i64),
    AlbumActivity(i64),
}

/// 主页混合动态流总数（日志 + 说说 + 相册动态）
pub async fn count_home_feed(pool: &SqlitePool) -> i64 {
    sqlx::query_as::<_, (i64,)>(
        "SELECT
            (SELECT COUNT(*) FROM diaries) +
            (SELECT COUNT(*) FROM moments) +
            (SELECT COUNT(*) FROM activities WHERE target_type = 'album')",
    )
    .fetch_one(pool)
    .await
    .map(|r| r.0)
    .unwrap_or(0)
}

/// 分页获取主页混合动态流的轻量主键列表（按时间倒序）
pub async fn list_home_feed_keys(pool: &SqlitePool, limit: i64, offset: i64) -> Vec<HomeFeedKey> {
    let lim = limit.clamp(1, 100);
    let off = offset.max(0);
    let rows = sqlx::query_as::<_, (String, i64, i64)>(
        "SELECT 'diary' AS kind, id, created_at FROM diaries
         UNION ALL
         SELECT 'moment' AS kind, id, created_at FROM moments
         UNION ALL
         SELECT 'album_activity' AS kind, id, created_at FROM activities WHERE target_type = 'album'
         ORDER BY created_at DESC, id DESC
         LIMIT ?1 OFFSET ?2",
    )
    .bind(lim)
    .bind(off)
    .fetch_all(pool)
    .await
    .unwrap_or_default();

    rows.into_iter()
        .filter_map(|(kind, id, _)| match kind.as_str() {
            "diary" => Some(HomeFeedKey::Diary(id)),
            "moment" => Some(HomeFeedKey::Moment(id)),
            "album_activity" => Some(HomeFeedKey::AlbumActivity(id)),
            _ => None,
        })
        .collect()
}

/// 根据 ID 获取单条动态（不自增浏览量，供主页分页渲染使用）
pub async fn get_activity_by_id(pool: &SqlitePool, id: i64) -> Option<ActivityFeedItem> {
    let r = sqlx::query_as::<_, ActivityRecord>(
        "SELECT id, kind, target_type, target_id, title, summary, images_json, created_at, updated_at, views
         FROM activities WHERE id = ?1 LIMIT 1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten()?;

    let images: Vec<String> = serde_json::from_str(&r.images_json).unwrap_or_default();
    let comments = match r.target_type.as_str() {
        "moment" | "diary" => list_comments_with_activity(pool, &r.target_type, r.target_id).await,
        _ => list_comments_for(pool, "activity", r.id).await,
    };
    let likes: i64 = match r.target_type.as_str() {
        "moment" => sqlx::query_as::<_, (i64,)>("SELECT likes FROM moments WHERE id = ?1")
            .bind(r.target_id)
            .fetch_one(pool)
            .await
            .map(|x| x.0)
            .unwrap_or(0),
        "diary" => sqlx::query_as::<_, (i64,)>("SELECT likes FROM diaries WHERE id = ?1")
            .bind(r.target_id)
            .fetch_one(pool)
            .await
            .map(|x| x.0)
            .unwrap_or(0),
        _ => sqlx::query_as::<_, (i64,)>(
            "SELECT COUNT(*) FROM likes WHERE target_type = 'activity' AND target_id = ?1",
        )
        .bind(r.id)
        .fetch_one(pool)
        .await
        .map(|x| x.0)
        .unwrap_or(0),
    };

    Some(ActivityFeedItem {
        id: r.id,
        kind: r.kind,
        target_type: r.target_type,
        target_id: r.target_id,
        title: r.title,
        summary: r.summary,
        preview_images: images.clone(),
        images,
        likes,
        comments,
        created_at: r.created_at,
        updated_at: r.updated_at,
        views: r.views,
        tags: vec![],
    })
}
