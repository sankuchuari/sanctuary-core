//! 首页混合动态流（Activities）写入、级联删除与分页查询。

use super::{
    diaries::delete_diary_by_id,
    interactions::{list_comments_for, list_comments_with_activity},
    models::{ActivityFeedItem, ActivityRecord, HomeFeedKey},
    moments::delete_moment_by_id,
};
use sqlx::SqlitePool;
use std::path::PathBuf;
use tokio::fs;

#[allow(clippy::too_many_arguments, dead_code)]
pub(super) async fn record_activity(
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

#[allow(clippy::too_many_arguments)]
pub(super) async fn record_activity_in_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    kind: &str,
    target_type: &str,
    target_id: i64,
    title: &str,
    summary: &str,
    images_json: &str,
    created_at: i64,
) -> Result<(), String> {
    sqlx::query(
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
    .execute(&mut **tx)
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}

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
        "album_create" | "album_append" if delete_media && !urls.is_empty() => {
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
                let new_json = serde_json::to_string(&album_urls).unwrap_or_else(|_| "[]".into());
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::content_db::schema::new_test_pool;

    #[tokio::test]
    async fn home_feed_pagination_interleaves_diaries_moments_and_album_activities() {
        let pool = new_test_pool().await;
        sqlx::query(
            "INSERT INTO moments (id, ts_dir, txt_url, images_json, likes, comments_json_url, created_at)
             VALUES (10, 'm1', '/m1.txt', '[]', 0, '/c1.json', 200),
                    (11, 'm2', '/m2.txt', '[]', 0, '/c2.json', 400)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO diaries (id, markdown, ts_dir, md_url, likes, comments_json_url, created_at, updated_at)
             VALUES (5, '# D1', 'd1', '/d1.md', 0, '/cd1.json', 350, 350)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO activities (id, kind, target_type, target_id, title, summary, images_json, created_at, views)
             VALUES (20, 'album_create', 'album', 1, 'A1', 'S1', '[]', 300, 0),
                    (21, 'moment', 'moment', 10, 'M1', 'dup', '[]', 200, 0)",
        )
        .execute(&pool)
        .await
        .unwrap();

        // 混合流应包含 4 条：400(Moment 11), 350(Diary 5), 300(AlbumActivity 20), 200(Moment 10)
        assert_eq!(count_home_feed(&pool).await, 4);
        let page1 = list_home_feed_keys(&pool, 2, 0).await;
        assert_eq!(page1.len(), 2);
        assert!(matches!(page1[0], HomeFeedKey::Moment(11)));
        assert!(matches!(page1[1], HomeFeedKey::Diary(5)));

        let page2 = list_home_feed_keys(&pool, 2, 2).await;
        assert_eq!(page2.len(), 2);
        assert!(matches!(page2[0], HomeFeedKey::AlbumActivity(20)));
        assert!(matches!(page2[1], HomeFeedKey::Moment(10)));
        assert!(list_home_feed_keys(&pool, 2, 10).await.is_empty());

        // 浏览量自增边界
        let a1 = get_activity_and_inc_view(&pool, 20).await.unwrap();
        let a2 = get_activity_and_inc_view(&pool, 20).await.unwrap();
        assert_eq!(a1.views, 1);
        assert_eq!(a2.views, 2);
        assert!(get_activity_and_inc_view(&pool, 9999).await.is_none());
    }
}
