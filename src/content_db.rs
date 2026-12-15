use crate::config::ZONE_SOURCE_DIR;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use serde::{Deserialize, Serialize};
use sqlx::{sqlite::SqliteConnectOptions, FromRow, SqlitePool};
use std::{
    path::{Path, PathBuf},
    str::FromStr,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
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
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct CommentRecord {
    pub comment_uid: String,
    pub target_type: String, // "moment" | "diary" | "album"
    pub target_id: i64,
    pub username: String,
    pub content: String,
    pub created_at: i64,
    pub avatar_url: String,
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

    let opts = SqliteConnectOptions::from_str("sqlite://zone_content.db")
        .expect("无效的内容数据库路径")
        .create_if_missing(true);

    let pool = SqlitePool::connect_with(opts)
        .await
        .expect("连接 zone_content.db 失败");

    sqlx::query("PRAGMA journal_mode=WAL;")
        .execute(&pool)
        .await
        .ok();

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
            username TEXT NOT NULL,
            avatar_url TEXT NOT NULL DEFAULT '',
            content TEXT NOT NULL,
            created_at INTEGER NOT NULL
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
            target_type TEXT NOT NULL,
            target_id INTEGER NOT NULL,
            PRIMARY KEY (user_id, target_type, target_id)
        );
        "#,
    )
        .execute(&pool)
        .await
        .expect("创建 likes 表失败");

    // 常用查询索引
    sqlx::query("CREATE INDEX IF NOT EXISTS idx_comments_target ON comments(target_type, target_id);")
        .execute(&pool)
        .await
        .ok();
    sqlx::query("CREATE INDEX IF NOT EXISTS idx_activities_target ON activities(target_type, target_id);")
        .execute(&pool)
        .await
        .ok();
    // 兼容旧版 moments 表缺少 updated_at 列
    let _ = sqlx::query("ALTER TABLE moments ADD COLUMN updated_at INTEGER;")
        .execute(&pool)
        .await;
    let _ = sqlx::query("ALTER TABLE comments ADD COLUMN avatar_url TEXT NOT NULL DEFAULT '';")
        .execute(&pool)
        .await;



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
        let filename = format!("{}.jpg", idx);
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
    let ts_dir = ts.to_string();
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

/// 创建日志：自动在 zone_source/diary/{ts} 创建目录、article.md、配图及 comments.json
pub async fn create_diary(pool: &SqlitePool, markdown: &str) -> Result<i64, String> {
    let ts = now_secs();
    let ts_dir = ts.to_string();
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
    let ts_dir = ts.to_string();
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



/// 2. 向相册上传图片并同步在主页生成一条新动态
pub async fn add_album_photos(
    pool: &SqlitePool,
    album_id: i64,
    urls: &[String],
) -> Result<(), sqlx::Error> {
    if urls.is_empty() {
        return Ok(());
    }

    let now = chrono::Utc::now().timestamp();
    let mut tx = pool.begin().await?;

    let album_title: String = sqlx::query_scalar("SELECT title FROM albums WHERE id = ?")
        .bind(album_id)
        .fetch_optional(&mut *tx)
        .await?
        .unwrap_or_else(|| format!("相册 #{}", album_id));

    for url in urls {
        sqlx::query(
            "INSERT INTO album_photos (album_id, url, caption, created_at)
             VALUES (?, ?, '', ?)"
        )
            .bind(album_id)
            .bind(url)
            .bind(now)
            .execute(&mut *tx)
            .await?;
    }

    if let Some(first_url) = urls.first() {
        sqlx::query(
            "UPDATE albums
             SET cover_url = CASE WHEN cover_url = '' THEN ? ELSE cover_url END,
                 updated_at = ?
             WHERE id = ?"
        )
            .bind(first_url)
            .bind(now)
            .bind(album_id)
            .execute(&mut *tx)
            .await?;
    }

    let preview_json = serde_json::to_string(urls).unwrap_or_else(|_| "[]".to_string());
    let summary = format!("向相册《{}》上传了 {} 张新照片", album_title, urls.len());

    sqlx::query(
        "INSERT INTO activities (kind, target_id, title, summary, preview_images, tags, created_at)
         VALUES ('album', ?, ?, ?, ?, '[]', ?)"
    )
        .bind(album_id)
        .bind(&album_title)
        .bind(&summary)
        .bind(&preview_json)
        .bind(now)
        .execute(&mut *tx)
        .await?;

    tx.commit().await?;
    Ok(())
}

/// 3. 删除主页单条动态（支持相册动态按勾选状态决定是否同步删除该动态对应的照片）
pub async fn delete_activity_with_options(
    pool: &SqlitePool,
    activity_id: i64,
    delete_album_photos: bool,
) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin().await?;

    let row: Option<(String, i64, String)> = sqlx::query_as(
        "SELECT kind, target_id, preview_images FROM activities WHERE id = ?"
    )
        .bind(activity_id)
        .fetch_optional(&mut *tx)
        .await?;

    let Some((kind, target_id, preview_json)) = row else {
        return Ok(false);
    };

    if kind == "album" && delete_album_photos {
        let urls: Vec<String> = serde_json::from_str(&preview_json).unwrap_or_default();
        for url in &urls {
            sqlx::query("DELETE FROM album_photos WHERE album_id = ? AND url = ?")
                .bind(target_id)
                .bind(url)
                .execute(&mut *tx)
                .await?;
        }

        let next_cover: Option<String> = sqlx::query_scalar(
            "SELECT url FROM album_photos WHERE album_id = ? ORDER BY id ASC LIMIT 1"
        )
            .bind(target_id)
            .fetch_optional(&mut *tx)
            .await?;

        sqlx::query("UPDATE albums SET cover_url = ? WHERE id = ?")
            .bind(next_cover.unwrap_or_default())
            .bind(target_id)
            .execute(&mut *tx)
            .await?;
    }

    sqlx::query("DELETE FROM activities WHERE id = ?")
        .bind(activity_id)
        .execute(&mut *tx)
        .await?;

    tx.commit().await?;
    Ok(true)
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
            "INSERT OR IGNORE INTO likes (user_id, target_type, target_id) VALUES (?1, ?2, ?3)",
        )
            .bind(user_id)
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
        sqlx::query("INSERT INTO likes (user_id, target_type, target_id) VALUES (?1, ?2, ?3)")
            .bind(user_id)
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
                let _ = sync_like_to_target(pool, user_id, "activity", act_id, liked).await;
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
                        let _ = sync_like_to_target(pool, user_id, &real_type, real_id, liked).await;
                    }
                    // 相册动态 -> 单向同步到 album
                    "album" => {
                        let _ = sync_like_to_target(pool, user_id, "album", real_id, liked).await;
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
    username: &str,
    avatar_url: &str,
    content: &str,
) -> Result<String, String> {
    let text = content.trim();
    if text.is_empty() {
        return Err("评论内容不能为空".into());
    }
    if text.chars().count() > 500 {
        return Err("评论字数不能超过 500 字".into());
    }

    let uid = generate_comment_uid();
    let ts = now_secs();

    sqlx::query(
        "INSERT INTO comments (comment_uid, target_type, target_id, username, avatar_url, content, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )
        .bind(&uid)
        .bind(target_type)
        .bind(target_id)
        .bind(username)
        .bind(avatar_url)
        .bind(text)
        .bind(ts)
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;

    append_comment_json_index(pool, target_type, target_id, &uid).await;

    // 双向 / 单向同步
    match target_type {
        "moment" | "diary" => {
            // 说说 / 日志 -> 同步到关联的 activity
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
                    "INSERT OR IGNORE INTO comments (comment_uid, target_type, target_id, username, avatar_url, content, created_at)
                     VALUES (?1, 'activity', ?2, ?3, ?4, ?5, ?6)",
                )
                    .bind(&uid)
                    .bind(act_id)
                    .bind(username)
                    .bind(avatar_url)
                    .bind(text)
                    .bind(ts)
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
                    // 说说 / 日志动态 -> 双向同步回 moment / diary
                    "moment" | "diary" => {
                        let res = sqlx::query(
                            "INSERT OR IGNORE INTO comments (comment_uid, target_type, target_id, username, avatar_url, content, created_at)
                             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                        )
                            .bind(&uid)
                            .bind(&real_type)
                            .bind(real_id)
                            .bind(username)
                            .bind(avatar_url)
                            .bind(text)
                            .bind(ts)
                            .execute(pool)
                            .await;
                        if res.is_ok() {
                            append_comment_json_index(pool, &real_type, real_id, &uid).await;
                        }
                    }
                    // 相册动态 -> 单向同步到 album（不反推）
                    "album" => {
                        let res = sqlx::query(
                            "INSERT OR IGNORE INTO comments (comment_uid, target_type, target_id, username, avatar_url, content, created_at)
                             VALUES (?1, 'album', ?2, ?3, ?4, ?5, ?6)",
                        )
                            .bind(&uid)
                            .bind(real_id)
                            .bind(username)
                            .bind(avatar_url)
                            .bind(text)
                            .bind(ts)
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
        "album" => {
            // 相册页直接评论：仅写入 album，不反推到 activity
        }
        _ => {}
    }

    Ok(uid)
}



/// 导出全量说说（供客户端与网页展示）
pub async fn list_all_moments(pool: &SqlitePool) -> Vec<MomentSyncItem> {
    let rows = sqlx::query_as::<_, MomentRecord>(
        "SELECT id, ts_dir, txt_url, images_json, likes, comments_json_url, created_at, updated_at
         FROM moments ORDER BY id DESC",
    )
        .fetch_all(pool)
        .await
        .unwrap_or_default();

    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let disk_txt = PathBuf::from(ZONE_SOURCE_DIR)
            .join("text")
            .join(&r.ts_dir)
            .join("content.txt");
        let text = fs::read_to_string(disk_txt).await.unwrap_or_default();
        let images: Vec<String> = serde_json::from_str(&r.images_json).unwrap_or_default();
        let liked_users = list_like_users(pool, "moment", r.id).await;
        out.push(MomentSyncItem {
            id: r.id,
            text,
            txt_url: r.txt_url,
            images,
            likes: r.likes,
            liked_users,
            comments_json_url: r.comments_json_url,
            created_at: r.created_at,
            updated_at: r.updated_at,
        });
    }
    out
}


/// 导出全量日志
pub async fn list_all_diaries(pool: &SqlitePool) -> Vec<DiaryRecord> {
    sqlx::query_as::<_, DiaryRecord>(
        "SELECT id, markdown, ts_dir, md_url, likes, comments_json_url, created_at, updated_at
         FROM diaries ORDER BY id DESC",
    )
        .fetch_all(pool)
        .await
        .unwrap_or_default()
}

/// 导出全量正常相册（排除回收站）
pub async fn list_all_albums(pool: &SqlitePool) -> Vec<AlbumSyncItem> {
    let rows = sqlx::query_as::<_, AlbumRecord>(
        "SELECT id, album_name, description, ts_dir, album_url, image_count, images_json, photo_meta_json, likes, comments_json_url, created_at, last_upload_at, deleted_at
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
        "SELECT id, album_name, description, ts_dir, album_url, image_count, images_json, photo_meta_json, likes, comments_json_url, created_at, last_upload_at, deleted_at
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
    let start_idx = existing_urls.len();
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
            let filename = format!("{}.jpg", start_idx + offset);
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
        "SELECT comment_uid, target_type, target_id, username, avatar_url, content, created_at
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
        "SELECT comment_uid, target_type, target_id, username, avatar_url, content, created_at
         FROM comments
         WHERE target_type = 'album' AND target_id = ?1
         ORDER BY created_at ASC",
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
        SELECT comment_uid, target_type, target_id, username, avatar_url, content, created_at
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
        "SELECT id, ts_dir, txt_url, images_json, likes, comments_json_url, created_at, updated_at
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
    })
}

pub async fn get_diary_by_id(pool: &SqlitePool, id: i64) -> Option<DiaryRecord> {
    sqlx::query_as::<_, DiaryRecord>(
        "SELECT id, markdown, ts_dir, md_url, likes, comments_json_url, created_at, updated_at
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
        "SELECT id, album_name, description, ts_dir, album_url, image_count, images_json, photo_meta_json, likes, comments_json_url, created_at, last_upload_at, deleted_at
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
        "SELECT id, album_name, description, ts_dir, album_url, image_count, images_json, photo_meta_json, likes, comments_json_url, created_at, last_upload_at, deleted_at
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

        let table = match r.target_type.as_str() {
            "moment" => "moments",
            "diary" => "diaries",
            "album" => "albums",
            _ => "moments",
        };
        let q = format!("SELECT likes FROM {} WHERE id = ?1", table);
        let likes: i64 = sqlx::query_as::<_, (i64,)>(&q)
            .bind(r.target_id)
            .fetch_one(pool)
            .await
            .map(|x| x.0)
            .unwrap_or(0);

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

    let table = match r.target_type.as_str() {
        "moment" => "moments",
        "diary" => "diaries",
        "album" => "albums",
        _ => "moments",
    };
    let q = format!("SELECT likes FROM {} WHERE id = ?1", table);
    let likes: i64 = sqlx::query_as::<_, (i64,)>(&q)
        .bind(r.target_id)
        .fetch_one(pool)
        .await
        .map(|x| x.0)
        .unwrap_or(0);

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
        "SELECT id, album_name, description, ts_dir, album_url, image_count, images_json, photo_meta_json, likes, comments_json_url, created_at, last_upload_at, deleted_at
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

/// 彻底删除相册（清理磁盘目录、关联动态与评论）
pub async fn permanently_delete_album(pool: &SqlitePool, album_id: i64) -> Result<(), String> {
    let row: Option<(String,)> = sqlx::query_as("SELECT ts_dir FROM albums WHERE id = ?1")
        .bind(album_id)
        .fetch_optional(pool)
        .await
        .map_err(|e| e.to_string())?;

    if let Some((ts_dir,)) = row {
        let dir = PathBuf::from(ZONE_SOURCE_DIR).join("image").join(ts_dir);
        let _ = fs::remove_dir_all(dir).await;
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

/// 按 moment.id 删除说说及关联动态、评论
pub async fn delete_moment_by_id(pool: &SqlitePool, moment_id: i64) -> Result<(), String> {
    let row: Option<(String,)> = sqlx::query_as("SELECT ts_dir FROM moments WHERE id = ?1")
        .bind(moment_id)
        .fetch_optional(pool)
        .await
        .map_err(|e| e.to_string())?;

    if let Some((ts_dir,)) = row {
        let dir = PathBuf::from(ZONE_SOURCE_DIR).join("text").join(ts_dir);
        let _ = fs::remove_dir_all(dir).await;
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
        "SELECT user_id FROM likes WHERE target_type = ?1 AND target_id = ?2 ORDER BY rowid ASC",
    )
        .bind(target_type)
        .bind(target_id)
        .fetch_all(pool)
        .await
        .unwrap_or_default();

    rows.into_iter().map(|(u,)| u).collect()
}
