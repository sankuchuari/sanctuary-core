//! 日志（Diaries）标题摘要提取、创建、更新与删除操作。

use super::{
    activities::record_activity, models::DiaryRecord, new_uid, now_secs, write_empty_comments_json,
};
use crate::config::ZONE_SOURCE_DIR;
use sqlx::SqlitePool;
use std::path::PathBuf;
use tokio::fs;

pub(super) fn extract_diary_title_and_summary(markdown: &str) -> (String, String) {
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
            if line.is_empty()
                || line.starts_with('<')
                || line.starts_with("![")
                || line.starts_with("```")
            {
                continue;
            }
            let clean = line
                .trim_start_matches('#')
                .trim_start_matches(['-', '*', '>'])
                .trim();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_diary_title_and_summary_handles_frontmatter_crlf_fallback_and_cjk_truncation() {
        let fm = "---\r\ntitle: \"春日笔记\"\r\ndescription: '记录一次长途骑行'\r\n---\r\n正文内容";
        assert_eq!(
            extract_diary_title_and_summary(fm),
            ("春日笔记".to_string(), "记录一次长途骑行".to_string())
        );

        let no_fm =
            "\n<div>skip html</div>\n![img](/a.png)\n```rust\n# 标题行\n> 第一段摘要\n第二段摘要";
        assert_eq!(
            extract_diary_title_and_summary(no_fm),
            ("标题行".to_string(), "第一段摘要 第二段摘要".to_string())
        );

        assert_eq!(
            extract_diary_title_and_summary("   \n<div>only html</div>\n![x](/a.jpg)"),
            ("无题日志".to_string(), String::new())
        );

        let long_title = "字".repeat(80);
        let long_summary = "文".repeat(150);
        let long_md = format!("# {}\n{}", long_title, long_summary);
        let (t, s) = extract_diary_title_and_summary(&long_md);
        assert_eq!(t.chars().count(), 60);
        assert_eq!(s.chars().count(), 120);
    }
}
