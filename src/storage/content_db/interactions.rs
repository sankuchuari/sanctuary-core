//! 点赞、评论、提问箱（AMA）以及用户资料绑定与反刷屏查询。

use super::{
    models::{AmaRecord, CommentIndexFile, CommentRecord},
    now_secs,
};
use crate::config::ZONE_SOURCE_DIR;
use sqlx::SqlitePool;
use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::fs;

static COMMENT_COUNTER: AtomicU64 = AtomicU64::new(1);

fn generate_comment_uid() -> String {
    const CHARSET: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    let mut seed = nanos
        ^ COMMENT_COUNTER
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_mul(0x9E3779B97F4A7C15);
    let mut uid = String::with_capacity(12);
    for _ in 0..12 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        uid.push(CHARSET[(seed as usize) % CHARSET.len()] as char);
    }
    uid
}

async fn sync_like_to_target(
    pool: &SqlitePool,
    user_id: &str,
    username: &str,
    target_type: &str,
    target_id: i64,
    liked: bool,
) -> Result<(), String> {
    let update_sql = match target_type {
        "moment" => "UPDATE moments SET likes = ?1 WHERE id = ?2",
        "diary" => "UPDATE diaries SET likes = ?1 WHERE id = ?2",
        "album" => "UPDATE albums SET likes = ?1 WHERE id = ?2",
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

    let count: (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM likes WHERE target_type = ?1 AND target_id = ?2")
            .bind(target_type)
            .bind(target_id)
            .fetch_one(pool)
            .await
            .map_err(|e| e.to_string())?;

    sqlx::query(update_sql)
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
    let del_res =
        sqlx::query("DELETE FROM likes WHERE user_id = ?1 AND target_type = ?2 AND target_id = ?3")
            .bind(user_id)
            .bind(target_type)
            .bind(target_id)
            .execute(pool)
            .await
            .map_err(|e| e.to_string())?;

    let liked = if del_res.rows_affected() > 0 {
        false
    } else {
        sqlx::query(
            "INSERT INTO likes (user_id, username, target_type, target_id) VALUES (?1, ?2, ?3, ?4)",
        )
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

            let update_sql = if target_type == "moment" {
                "UPDATE moments SET likes = ?1 WHERE id = ?2"
            } else {
                "UPDATE diaries SET likes = ?1 WHERE id = ?2"
            };
            sqlx::query(update_sql)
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
                let _ =
                    sync_like_to_target(pool, user_id, username, "activity", act_id, liked).await;
            }
        }
        "activity" => {
            let act_row: Option<(String, i64)> =
                sqlx::query_as("SELECT target_type, target_id FROM activities WHERE id = ?1")
                    .bind(target_id)
                    .fetch_optional(pool)
                    .await
                    .map_err(|e| e.to_string())?;

            if let Some((real_type, real_id)) = act_row {
                match real_type.as_str() {
                    // 说说 / 日志动态 -> 双向同步回 moment / diary
                    "moment" | "diary" => {
                        let _ = sync_like_to_target(
                            pool, user_id, username, &real_type, real_id, liked,
                        )
                        .await;
                    }
                    // 相册动态 -> 单向同步到 album
                    "album" => {
                        let _ =
                            sync_like_to_target(pool, user_id, username, "album", real_id, liked)
                                .await;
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

#[allow(clippy::too_many_arguments)]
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
            let act_row: Option<(String, i64)> =
                sqlx::query_as("SELECT target_type, target_id FROM activities WHERE id = ?1")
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
    let row: Option<(String, String)> =
        sqlx::query_as("SELECT user_id, username FROM comments WHERE comment_uid = ?1 LIMIT 1")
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::content_db::schema::new_test_pool;

    #[tokio::test]
    async fn toggle_like_roundtrip_and_multi_user_listing() {
        let pool = new_test_pool().await;
        sqlx::query(
            "INSERT INTO moments (id, ts_dir, txt_url, images_json, likes, comments_json_url, created_at) VALUES (1, 't1', '/t1.txt', '[]', 0, '/c1.json', 1000)",
        )
        .execute(&pool)
        .await
        .unwrap();

        let (count, liked, _) = toggle_like(&pool, "u1", "Alice", "moment", 1)
            .await
            .unwrap();
        assert!(liked);
        assert_eq!(count, 1);
        assert!(has_user_liked(&pool, "u1", "moment", 1).await);

        let (count2, liked2, _) = toggle_like(&pool, "u2", "Bob", "moment", 1).await.unwrap();
        assert!(liked2);
        assert_eq!(count2, 2);
        let users = list_like_users(&pool, "moment", 1).await;
        assert_eq!(users.len(), 2);
        assert!(users.contains(&"Alice".to_string()) && users.contains(&"Bob".to_string()));

        // 取消点赞后计数回落且不低于 0
        let (count3, unliked, _) = toggle_like(&pool, "u1", "Alice", "moment", 1)
            .await
            .unwrap();
        assert!(!unliked);
        assert_eq!(count3, 1);
        assert!(!has_user_liked(&pool, "u1", "moment", 1).await);
    }

    #[tokio::test]
    async fn ama_lifecycle_validation_answer_views_and_delete() {
        let pool = new_test_pool().await;
        assert!(
            create_ama_question(&pool, "u1", "   ", "default", "#7C6FE6")
                .await
                .is_err()
        );

        let id = create_ama_question(&pool, "u1", "最喜欢的编辑器？", "sakura", "#7C6FE6")
            .await
            .unwrap();
        inc_all_ama_views(&pool).await;
        answer_ama_question(&pool, id, "Neovim + Rust Analyzer")
            .await
            .unwrap();

        let list = list_ama_questions(&pool).await;
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].question, "最喜欢的编辑器？");
        assert_eq!(list[0].answer, "Neovim + Rust Analyzer");
        assert_eq!(list[0].views, 1);
        assert!(list[0].answered_at > 0);

        delete_ama_question(&pool, id).await.unwrap();
        assert!(list_ama_questions(&pool).await.is_empty());
    }

    #[tokio::test]
    async fn recent_user_content_count_and_targeted_cleanup() {
        let pool = new_test_pool().await;
        sqlx::query(
            "INSERT INTO comments (comment_uid, target_type, target_id, user_id, username, content, created_at)
             VALUES ('c1', 'moment', 1, 'u1', 'A', 'old', 100),
                    ('c2', 'moment', 1, 'u1', 'A', 'recent', 250),
                    ('c3', 'moment', 1, 'u2', 'B', 'other', 260)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO ama_questions (user_id, question, created_at) VALUES ('u1', 'recent ama', 270)",
        )
        .execute(&pool)
        .await
        .unwrap();

        assert_eq!(count_recent_user_content(&pool, "u1", 200).await, 2);
        delete_recent_user_content(&pool, "u1", 200).await;
        assert_eq!(count_recent_user_content(&pool, "u1", 200).await, 0);
        // 历史记录与其他用户记录不受影响
        assert_eq!(count_recent_user_content(&pool, "u1", 50).await, 1);
        assert_eq!(count_recent_user_content(&pool, "u2", 200).await, 1);
    }

    #[tokio::test]
    async fn sync_user_profile_propagates_to_comments_and_likes() {
        let pool = new_test_pool().await;
        sqlx::query(
            "INSERT INTO comments (comment_uid, target_type, target_id, user_id, username, avatar_url, content, created_at)
             VALUES ('c1', 'moment', 1, 'u9', 'OldName', '/old.png', 'hello', 100)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO likes (user_id, username, target_type, target_id) VALUES ('u9', 'OldName', 'moment', 1)",
        )
        .execute(&pool)
        .await
        .unwrap();

        sync_user_profile(&pool, "u9", "OldName", "NewName", "/new.png").await;

        let comments = list_comments_for(&pool, "moment", 1).await;
        assert_eq!(comments[0].username, "NewName");
        assert_eq!(comments[0].avatar_url, "/new.png");
        assert_eq!(
            list_like_users(&pool, "moment", 1).await,
            vec!["NewName".to_string()]
        );
    }
}
