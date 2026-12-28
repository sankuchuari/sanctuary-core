//! 相册（Albums）创建、照片增删、单图描述与回收站管理。

use super::{
    activities::record_activity_in_tx,
    cleanup_local_media_urls,
    models::{AlbumRecord, AlbumSyncItem, PhotoMeta},
    new_uid, now_secs, save_base64_images,
};
use crate::config::ZONE_SOURCE_DIR;
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use sqlx::SqlitePool;
use std::{collections::HashMap, path::PathBuf};
use tokio::fs;

/// 创建相册：仅在包含照片时在 `zone_source/image/{ts_dir}` 保存媒体文件，不再写入 `comments.json`。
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
    let url_prefix = format!("/{}/image/{}", ZONE_SOURCE_DIR, ts_dir);
    let image_urls = if images_b64.is_empty() {
        Vec::new()
    } else {
        let dir = PathBuf::from(ZONE_SOURCE_DIR).join("image").join(&ts_dir);
        fs::create_dir_all(&dir).await.map_err(|e| e.to_string())?;
        save_base64_images(&dir, &url_prefix, images_b64).await?
    };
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

    let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
    let res = sqlx::query(
        "INSERT INTO albums (album_name, description, ts_dir, album_url, image_count, images_json, photo_meta_json, likes, comments_json_url, created_at, last_upload_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, '', ?8, ?8)",
    )
    .bind(name)
    .bind(description.trim())
    .bind(&ts_dir)
    .bind(&url_prefix)
    .bind(image_count)
    .bind(&images_json)
    .bind(&photo_meta_json)
    .bind(ts)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    let id = res.last_insert_rowid();
    let summary = if description.trim().is_empty() {
        format!("新建了相册《{}》", name)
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
        ts,
    )
    .await?;
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(id)
}

/// 从指定相册及关联动态中移除单张照片（供相册动态右上角圆形 `-` 按钮调用，操作真实的 albums.images_json 与 activities.images_json）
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

    if let Some(aid) = activity_id
        && let Ok((act_json, title)) = sqlx::query_as::<_, (String, String)>(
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

    let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
    sqlx::query("UPDATE albums SET album_name = ?1, description = ?2 WHERE id = ?3")
        .bind(name)
        .bind(desc)
        .bind(album_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

    sqlx::query(
        "UPDATE activities SET title = ?1, summary = ?2
         WHERE kind = 'album_create' AND target_type = 'album' AND target_id = ?3",
    )
    .bind(name)
    .bind(desc)
    .bind(album_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;
    tx.commit().await.map_err(|e| e.to_string())?;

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

    let dir = PathBuf::from(ZONE_SOURCE_DIR)
        .join("image")
        .join(&row.ts_dir);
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
            let clean = item.split(',').next_back().unwrap_or(item).trim();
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

    let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
    sqlx::query(
        "UPDATE albums SET image_count = ?1, images_json = ?2, photo_meta_json = ?3, last_upload_at = ?4 WHERE id = ?5",
    )
    .bind(new_count)
    .bind(&new_json)
    .bind(&new_meta_json)
    .bind(now)
    .bind(album_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    let added_json = serde_json::to_string(&added_urls).unwrap_or_else(|_| "[]".into());
    record_activity_in_tx(
        &mut tx,
        "album_append",
        "album",
        album_id,
        &row.album_name,
        &format!(
            "向相册《{}》更新了 {} 张照片",
            row.album_name,
            added_urls.len()
        ),
        &added_json,
        now,
    )
    .await?;
    tx.commit().await.map_err(|e| e.to_string())?;

    Ok(new_count)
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

/// 彻底删除相册（先提交数据库事务，再清理磁盘目录与媒体文件）
pub async fn permanently_delete_album(pool: &SqlitePool, album_id: i64) -> Result<(), String> {
    let row: Option<(String, String)> =
        sqlx::query_as("SELECT ts_dir, images_json FROM albums WHERE id = ?1")
            .bind(album_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| e.to_string())?;

    let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
    sqlx::query(
        "DELETE FROM comments WHERE (target_type = 'album' AND target_id = ?1)
         OR (target_type = 'activity' AND target_id IN (
             SELECT id FROM activities WHERE target_type = 'album' AND target_id = ?1
         ))",
    )
    .bind(album_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    sqlx::query(
        "DELETE FROM likes WHERE (target_type = 'album' AND target_id = ?1)
         OR (target_type = 'activity' AND target_id IN (
             SELECT id FROM activities WHERE target_type = 'album' AND target_id = ?1
         ))",
    )
    .bind(album_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    sqlx::query("DELETE FROM activities WHERE target_type = 'album' AND target_id = ?1")
        .bind(album_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

    sqlx::query("DELETE FROM albums WHERE id = ?1")
        .bind(album_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

    tx.commit().await.map_err(|e| e.to_string())?;

    if let Some((ts_dir, images_json)) = row {
        let dir = PathBuf::from(ZONE_SOURCE_DIR).join("image").join(ts_dir);
        let _ = fs::remove_dir_all(dir).await;
        if let Ok(imgs) = serde_json::from_str::<Vec<String>>(&images_json) {
            cleanup_local_media_urls(&imgs, "image").await;
        }
    }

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::content_db::schema::new_test_pool;

    #[tokio::test]
    async fn album_soft_delete_restore_meta_and_photo_desc_boundaries() {
        let pool = new_test_pool().await;
        sqlx::query(
            "INSERT INTO albums (id, album_name, description, ts_dir, album_url, image_count, images_json, photo_meta_json, likes, comments_json_url, created_at, last_upload_at)
             VALUES (1, '旅行', '初始描述', 'a1', '/a1', 1, '[\"/zone_source/image/a1/1.jpg\"]', '{}', 0, '/c.json', 1000, 1000)",
        )
        .execute(&pool)
        .await
        .unwrap();

        update_album_meta(&pool, 1, "秋日旅行", "更新后的描述")
            .await
            .unwrap();
        update_album_photo_desc(&pool, 1, "/zone_source/image/a1/1.jpg", "银杏大道")
            .await
            .unwrap();

        let album = get_album_by_id(&pool, 1).await.unwrap();
        assert_eq!(album.album_name, "秋日旅行");
        assert_eq!(album.description, "更新后的描述");
        let meta: HashMap<String, PhotoMeta> =
            serde_json::from_str(&album.photo_meta_json).unwrap();
        assert_eq!(meta["/zone_source/image/a1/1.jpg"].description, "银杏大道");

        // 软删除后从正常列表消失并进入回收站
        soft_delete_album(&pool, 1).await.unwrap();
        assert!(get_album_by_id(&pool, 1).await.is_none());
        assert!(list_albums(&pool).await.is_empty());
        assert_eq!(list_deleted_albums(&pool).await.len(), 1);

        // 恢复后回到正常列表
        restore_album(&pool, 1).await.unwrap();
        assert!(get_album_by_id(&pool, 1).await.is_some());
        assert!(list_deleted_albums(&pool).await.is_empty());
    }
}
