//! 说说（Moments）写入、分页查询、更新与删除操作。

use super::{
    activities::record_activity,
    cleanup_local_media_urls, collect_quoted_media_urls,
    interactions::list_like_users,
    models::{MomentRecord, MomentSyncItem},
    new_uid, now_secs, save_base64_images, write_empty_comments_json,
};
use crate::config::ZONE_SOURCE_DIR;
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::path::PathBuf;
use tokio::fs;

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

pub async fn list_moment_views_map(pool: &SqlitePool) -> HashMap<i64, i64> {
    let rows: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT target_id, COALESCE(MAX(views), 0) FROM activities WHERE target_type = 'moment' GROUP BY target_id",
    )
        .fetch_all(pool)
        .await
        .unwrap_or_default();
    rows.into_iter().collect()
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
