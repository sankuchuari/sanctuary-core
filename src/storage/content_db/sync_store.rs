//! 外部平台（X / QQ 空间）内容同步入库、状态键值与对账查询。

use super::{
    activities::record_activity_in_tx,
    collect_quoted_media_urls,
    diaries::extract_diary_title_and_summary,
    models::{PhotoMeta, QuotedTweet},
    new_uid,
};
use crate::config::ZONE_SOURCE_DIR;
use sqlx::SqlitePool;
use std::{collections::HashMap, path::PathBuf};
use tokio::fs;

/// 从 X（Twitter）同步推文创建说说（按 `(source, external_id)` 自动去重）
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
        sqlx::query_as("SELECT id FROM moments WHERE source = 'x' AND external_id = ?1 LIMIT 1")
            .bind(ext_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| e.to_string())?;
    if exists.is_some() {
        return Ok(None);
    }

    let ts_dir = new_uid();
    let images_json = serde_json::to_string(image_urls).unwrap_or_else(|_| "[]".into());

    let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
    let res = sqlx::query(
        "INSERT OR IGNORE INTO moments (ts_dir, txt_url, images_json, likes, comments_json_url, created_at, source, external_id, quoted_json, content)
         VALUES (?1, '', ?2, 0, '', ?3, 'x', ?4, ?5, ?6)",
    )
    .bind(&ts_dir)
    .bind(&images_json)
    .bind(created_at)
    .bind(ext_id)
    .bind(quoted_json)
    .bind(text)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    if res.rows_affected() == 0 {
        tx.rollback().await.ok();
        return Ok(None);
    }
    let id = res.last_insert_rowid();
    record_activity_in_tx(
        &mut tx,
        "moment",
        "moment",
        id,
        "",
        text,
        &images_json,
        created_at,
    )
    .await?;
    tx.commit().await.map_err(|e| e.to_string())?;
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
    if let Some(existing) = get_x_last_tweet_id(pool).await
        && let (Ok(new_num), Ok(old_num)) = (tid.parse::<u128>(), existing.parse::<u128>())
        && new_num <= old_num
    {
        return Ok(());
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

/// 从 QQ 空间同步说说创建记录（按 `(source, external_id)` 去重；若旧记录仍为外链防盗链 URL 则自动更新为本地 URL）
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
    let exists: Option<(i64, String, String, i64, String, String)> = sqlx::query_as(
        "SELECT id, images_json, ts_dir, created_at, quoted_json, content FROM moments WHERE source = 'qzone' AND external_id = ?1 LIMIT 1",
    )
    .bind(ext_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| e.to_string())?;
    if let Some((
        existing_id,
        old_images_json,
        ts_dir,
        old_created_at,
        old_quoted_json,
        old_content,
    )) = exists
    {
        let has_hotlink =
            old_images_json.contains("http://") || old_images_json.contains("https://");
        let new_is_local =
            !new_images_json.contains("http://") && !new_images_json.contains("https://");
        let old_urls: Vec<String> = serde_json::from_str(&old_images_json).unwrap_or_default();
        let old_len = old_urls.len();
        let is_vid_url = |u: &str| {
            let l = u.to_lowercase();
            l.ends_with(".mp4")
                || l.ends_with(".mov")
                || l.ends_with(".webm")
                || l.ends_with(".m4v")
        };
        let old_vid_cnt = old_urls.iter().filter(|u| is_vid_url(u)).count();
        let new_vid_cnt = image_urls.iter().filter(|u| is_vid_url(u)).count();
        let quoted_updated = !quoted_json.trim().is_empty() && old_quoted_json != quoted_json;
        let media_updated = !image_urls.is_empty()
            && new_is_local
            && (has_hotlink
                || image_urls.len() > old_len
                || new_vid_cnt > old_vid_cnt
                || image_urls != old_urls.as_slice());
        // 若旧正文因“展开查看全文”被截断而新正文更完整，则自动补全到 SQLite
        let old_text = if !old_content.is_empty() {
            old_content
        } else {
            let content_path = PathBuf::from(ZONE_SOURCE_DIR)
                .join("text")
                .join(&ts_dir)
                .join("content.txt");
            fs::read_to_string(&content_path).await.unwrap_or_default()
        };
        let text_updated = text.trim().chars().count() > old_text.trim().chars().count();
        let time_updated = created_at > 0
            && is_cst_midnight(old_created_at)
            && !is_cst_midnight(created_at)
            && cst_day_key(old_created_at) == cst_day_key(created_at);

        if quoted_updated || media_updated || text_updated || time_updated {
            let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
            if quoted_updated {
                sqlx::query("UPDATE moments SET quoted_json = ?1 WHERE id = ?2")
                    .bind(quoted_json)
                    .bind(existing_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| e.to_string())?;
                // 转发说说的媒体已移入引用卡片内，外层 images_json 同步更新
                if image_urls.is_empty() && !old_urls.is_empty() {
                    sqlx::query("UPDATE moments SET images_json = '[]' WHERE id = ?1")
                        .bind(existing_id)
                        .execute(&mut *tx)
                        .await
                        .map_err(|e| e.to_string())?;
                    sqlx::query(
                        "UPDATE activities SET images_json = '[]' WHERE target_type = 'moment' AND target_id = ?1",
                    )
                    .bind(existing_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| e.to_string())?;
                }
            }
            if media_updated {
                sqlx::query("UPDATE moments SET images_json = ?1 WHERE id = ?2")
                    .bind(&new_images_json)
                    .bind(existing_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| e.to_string())?;
                sqlx::query(
                    "UPDATE activities SET images_json = ?1 WHERE target_type = 'moment' AND target_id = ?2",
                )
                .bind(&new_images_json)
                .bind(existing_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| e.to_string())?;
            }
            if text_updated {
                sqlx::query("UPDATE moments SET content = ?1 WHERE id = ?2")
                    .bind(text)
                    .bind(existing_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| e.to_string())?;
                sqlx::query(
                    "UPDATE activities SET summary = ?1 WHERE target_type = 'moment' AND target_id = ?2",
                )
                .bind(text)
                .bind(existing_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| e.to_string())?;
            }
            if time_updated {
                sqlx::query("UPDATE moments SET created_at = ?1 WHERE id = ?2")
                    .bind(created_at)
                    .bind(existing_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| e.to_string())?;
                sqlx::query(
                    "UPDATE activities SET created_at = ?1 WHERE target_type = 'moment' AND target_id = ?2",
                )
                .bind(created_at)
                .bind(existing_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| e.to_string())?;
            }
            tx.commit().await.map_err(|e| e.to_string())?;
        }
        return Ok(None);
    }

    let ts_dir = new_uid();
    let images_json = serde_json::to_string(image_urls).unwrap_or_else(|_| "[]".into());

    let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
    let res = sqlx::query(
        "INSERT OR IGNORE INTO moments (ts_dir, txt_url, images_json, likes, comments_json_url, created_at, source, external_id, quoted_json, content)
         VALUES (?1, '', ?2, 0, '', ?3, 'qzone', ?4, ?5, ?6)",
    )
    .bind(&ts_dir)
    .bind(&images_json)
    .bind(created_at)
    .bind(ext_id)
    .bind(quoted_json)
    .bind(text)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    if res.rows_affected() == 0 {
        tx.rollback().await.ok();
        return Ok(None);
    }
    let id = res.last_insert_rowid();
    record_activity_in_tx(
        &mut tx,
        "moment",
        "moment",
        id,
        "",
        text,
        &images_json,
        created_at,
    )
    .await?;
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(Some(id))
}

/// 从 QQ 空间同步日志创建记录（按 `(source, external_id)` 去重；若旧记录为空正文或含外链防盗链图片则自动更新）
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
    let exists: Option<(i64, String, i64)> = sqlx::query_as(
        "SELECT id, markdown, created_at FROM diaries WHERE source = 'qzone' AND external_id = ?1 LIMIT 1",
    )
    .bind(ext_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| e.to_string())?;
    if let Some((existing_id, old_md, old_created_at)) = exists {
        let old_empty = old_md.trim().len() < 40;
        let has_hotlink = old_md.contains("qpic.cn") || old_md.contains("photo.store.qq.com");
        let new_has_more = markdown.trim().len() > old_md.trim().len();
        let (old_title, _) = extract_diary_title_and_summary(&old_md);
        let (new_title, new_summary) = extract_diary_title_and_summary(markdown);
        let old_title_dirty = old_title.contains("发表于") || old_title.contains("编辑于");
        let new_title_clean = !new_title.contains("发表于") && !new_title.contains("编辑于");
        let new_has_video = markdown.contains("<video") && !old_md.contains("<video");
        let body_updated = (old_empty && new_has_more)
            || (has_hotlink && !markdown.contains("qpic.cn"))
            || (old_title_dirty && new_title_clean)
            || new_has_video;
        let time_updated = created_at > 0
            && old_created_at != created_at
            && (old_title_dirty || created_at < old_created_at - 3600);
        if body_updated || time_updated {
            let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
            if body_updated {
                sqlx::query("UPDATE diaries SET markdown = ?1 WHERE id = ?2")
                    .bind(markdown)
                    .bind(existing_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| e.to_string())?;
                sqlx::query(
                    "UPDATE activities SET title = ?1, summary = ?2 WHERE target_type = 'diary' AND target_id = ?3",
                )
                .bind(&new_title)
                .bind(&new_summary)
                .bind(existing_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| e.to_string())?;
            }
            if time_updated {
                sqlx::query("UPDATE diaries SET created_at = ?1, updated_at = ?1 WHERE id = ?2")
                    .bind(created_at)
                    .bind(existing_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| e.to_string())?;
                sqlx::query(
                    "UPDATE activities SET created_at = ?1 WHERE target_type = 'diary' AND target_id = ?2",
                )
                .bind(created_at)
                .bind(existing_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| e.to_string())?;
            }
            tx.commit().await.map_err(|e| e.to_string())?;
        }
        return Ok(None);
    }

    let ts_dir = new_uid();

    let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
    let res = sqlx::query(
        "INSERT OR IGNORE INTO diaries (markdown, ts_dir, md_url, likes, comments_json_url, created_at, updated_at, source, external_id)
         VALUES (?1, ?2, '', 0, '', ?3, ?3, 'qzone', ?4)",
    )
    .bind(markdown)
    .bind(&ts_dir)
    .bind(created_at)
    .bind(ext_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    if res.rows_affected() == 0 {
        tx.rollback().await.ok();
        return Ok(None);
    }
    let id = res.last_insert_rowid();
    let (title, summary) = extract_diary_title_and_summary(markdown);
    record_activity_in_tx(
        &mut tx, "diary", "diary", id, &title, &summary, "[]", created_at,
    )
    .await?;
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(Some(id))
}

/// 从 QQ 空间同步相册创建记录（按 `(source, external_id)` 去重；若旧记录仍为外链防盗链 URL 或数量少于新抓取则自动更新）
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
    let exists: Option<(i64, String, String)> = sqlx::query_as(
        "SELECT id, images_json, description FROM albums WHERE source = 'qzone' AND external_id = ?1 LIMIT 1",
    )
    .bind(ext_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| e.to_string())?;
    if let Some((existing_id, old_images_json, old_desc)) = exists {
        let old_urls: Vec<String> = serde_json::from_str(&old_images_json).unwrap_or_default();
        let old_len = old_urls.len();
        let old_vid_cnt = old_urls
            .iter()
            .filter(|u| {
                u.to_lowercase().ends_with(".mp4")
                    || u.to_lowercase().ends_with(".mov")
                    || u.to_lowercase().ends_with(".webm")
            })
            .count();
        let new_vid_cnt = image_urls
            .iter()
            .filter(|u| {
                u.to_lowercase().ends_with(".mp4")
                    || u.to_lowercase().ends_with(".mov")
                    || u.to_lowercase().ends_with(".webm")
            })
            .count();
        let has_hotlink =
            old_images_json.contains("http://") || old_images_json.contains("https://");
        let new_is_local =
            !new_images_json.contains("http://") && !new_images_json.contains("https://");
        let media_updated = !image_urls.is_empty()
            && new_is_local
            && (has_hotlink
                || image_urls.len() > old_len
                || new_vid_cnt > old_vid_cnt
                || image_urls != old_urls.as_slice());
        let desc_trimmed = description.trim();
        let desc_updated = old_desc.trim().is_empty() && !desc_trimmed.is_empty();
        if media_updated || desc_updated {
            let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
            if media_updated {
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
                let photo_meta_json =
                    serde_json::to_string(&meta_map).unwrap_or_else(|_| "{}".into());
                sqlx::query(
                    "UPDATE albums SET image_count = ?1, images_json = ?2, photo_meta_json = ?3 WHERE id = ?4",
                )
                .bind(image_urls.len() as i64)
                .bind(&new_images_json)
                .bind(&photo_meta_json)
                .bind(existing_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| e.to_string())?;
                sqlx::query(
                    "UPDATE activities SET images_json = ?1 WHERE target_type = 'album' AND target_id = ?2",
                )
                .bind(&new_images_json)
                .bind(existing_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| e.to_string())?;
            }
            if desc_updated {
                sqlx::query("UPDATE albums SET description = ?1 WHERE id = ?2")
                    .bind(desc_trimmed)
                    .bind(existing_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| e.to_string())?;
                sqlx::query(
                    "UPDATE activities SET summary = ?1 WHERE target_type = 'album' AND target_id = ?2",
                )
                .bind(desc_trimmed)
                .bind(existing_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| e.to_string())?;
            }
            tx.commit().await.map_err(|e| e.to_string())?;
        }
        return Ok(None);
    }

    let name = if album_name.trim().is_empty() {
        "QQ空间相册"
    } else {
        album_name.trim()
    };
    let ts_dir = new_uid();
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

    let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
    let res = sqlx::query(
        "INSERT OR IGNORE INTO albums (album_name, description, ts_dir, album_url, image_count, images_json, photo_meta_json, likes, comments_json_url, created_at, last_upload_at, source, external_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, '', ?8, ?8, 'qzone', ?9)",
    )
    .bind(name)
    .bind(description.trim())
    .bind(&ts_dir)
    .bind(&url_prefix)
    .bind(image_count)
    .bind(&images_json)
    .bind(&photo_meta_json)
    .bind(created_at)
    .bind(ext_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    if res.rows_affected() == 0 {
        tx.rollback().await.ok();
        return Ok(None);
    }
    let id = res.last_insert_rowid();
    let summary = if description.trim().is_empty() {
        format!("同步了QQ空间相册《{}》", name)
    } else {
        description.trim().to_string()
    };
    record_activity_in_tx(
        &mut tx,
        "album_create",
        "album",
        id,
        name,
        &summary,
        &images_json,
        created_at,
    )
    .await?;
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(Some(id))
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
    let file_path = PathBuf::from(ZONE_SOURCE_DIR)
        .join(allowed_subdir)
        .join(rel);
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
    if !quoted_json.trim().is_empty()
        && let Ok(qval) = serde_json::from_str::<serde_json::Value>(&quoted_json)
    {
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
    let updated =
        serde_json::to_string(&qt).map_err(|e| format!("序列化 quoted_json 失败: {}", e))?;
    sqlx::query("UPDATE moments SET quoted_json = ?1 WHERE source = 'qzone' AND external_id = ?2")
        .bind(&updated)
        .bind(ext_id)
        .execute(pool)
        .await
        .map_err(|e| format!("回填 quoted_json.url 失败: {}", e))?;
    Ok(true)
}

/// 检查已有 QQ 空间相册是否已完备（无外链且全部本地文件存在），若完备则返回本地媒体数量
pub async fn get_qzone_album_localized_count(
    pool: &SqlitePool,
    external_id: &str,
) -> Option<usize> {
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
        "SELECT id, images_json, description FROM albums WHERE source = 'qzone' AND external_id = ?1 AND deleted_at IS NULL LIMIT 1",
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
    let summary = if desc_trimmed.is_empty() {
        format!("同步了QQ空间相册《{}》", name_trimmed)
    } else {
        desc_trimmed.to_string()
    };

    let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
    sqlx::query(
        "UPDATE albums SET album_name = ?1, description = ?2, image_count = ?3, images_json = ?4, photo_meta_json = ?5 WHERE id = ?6",
    )
    .bind(name_trimmed)
    .bind(desc_trimmed)
    .bind(new_len as i64)
    .bind(&new_images_json)
    .bind(&photo_meta_json)
    .bind(existing_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    sqlx::query(
        "UPDATE activities SET title = ?1, summary = ?2, images_json = ?3 WHERE target_type = 'album' AND target_id = ?4",
    )
    .bind(name_trimmed)
    .bind(&summary)
    .bind(&new_images_json)
    .bind(existing_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    tx.commit().await.map_err(|e| e.to_string())?;

    // DB 事务提交成功后再删除孤立磁盘旧文件
    let new_set: std::collections::HashSet<&str> =
        new_image_urls.iter().map(|s| s.as_str()).collect();
    for old_u in &old_urls {
        if !new_set.contains(old_u.as_str())
            && let Some(rel) = old_u.strip_prefix('/')
        {
            let _ = fs::remove_file(PathBuf::from(rel)).await;
        }
    }
    Ok((old_len, new_len))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::content_db::schema::new_test_pool;

    #[tokio::test]
    async fn sync_state_and_x_cursor_upsert_and_delete() {
        let pool = new_test_pool().await;
        assert_eq!(get_sync_state(&pool, "k1").await, None);
        set_sync_state(&pool, "k1", "v1").await.unwrap();
        assert_eq!(get_sync_state(&pool, "k1").await, Some("v1".to_string()));
        set_sync_state(&pool, "k1", "v2").await.unwrap();
        assert_eq!(get_sync_state(&pool, "k1").await, Some("v2".to_string()));
        delete_sync_state(&pool, "k1").await;
        assert_eq!(get_sync_state(&pool, "k1").await, None);

        assert_eq!(get_x_last_tweet_id(&pool).await, None);
        set_x_last_tweet_id(&pool, "1890000000000000001")
            .await
            .unwrap();
        assert_eq!(
            get_x_last_tweet_id(&pool).await,
            Some("1890000000000000001".to_string())
        );
    }

    #[test]
    fn cst_midnight_and_day_key_boundaries() {
        // 2026-01-01 16:00:00 UTC == 2026-01-02 00:00:00 UTC+8
        let midnight = 1_767_283_200;
        assert!(is_cst_midnight(midnight));
        assert!(!is_cst_midnight(midnight + 1));
        assert!(!is_cst_midnight(midnight - 1));
        assert_eq!(cst_day_key(midnight), cst_day_key(midnight + 86_399));
        assert_eq!(cst_day_key(midnight) - 1, cst_day_key(midnight - 1));
    }
}
