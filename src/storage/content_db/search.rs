//! 基于 SQLite FTS5 的全站内容检索（覆盖 `moments` 说说与 `diaries` 日志）。

use super::diaries::extract_diary_title_and_summary;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

/// 单条全站检索命中结果。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SearchHit {
    /// 内容类型：`"moment"` 或 `"diary"`。
    pub kind: String,
    /// 对应内容主键 ID。
    pub id: i64,
    /// 标题（说说为空串，日志为提取的标题）。
    pub title: String,
    /// 命中的正文摘要片段。
    pub snippet: String,
    /// 发布时间戳（Unix 秒）。
    pub created_at: i64,
}

fn escape_like_pattern(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 2);
    out.push('%');
    for ch in raw.chars() {
        match ch {
            '%' | '_' | '\\' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out.push('%');
    out
}

fn build_fts5_phrase_query(raw: &str) -> String {
    let escaped = raw.replace('"', "\"\"");
    format!("\"{}\"", escaped)
}

fn make_snippet(text: &str, max_chars: usize) -> String {
    let compact: String = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max_chars)
        .collect();
    compact
}

/// 跨说说与日志执行全文检索（>= 3 字符走 FTS5 trigram 索引，1-2 字符回退安全 LIKE 查询）。
pub async fn search_content(pool: &SqlitePool, query: &str, limit: i64) -> Vec<SearchHit> {
    let q = query.trim();
    if q.is_empty() {
        return Vec::new();
    }
    let lim = limit.clamp(1, 50);
    let char_len = q.chars().count();

    type RawSearchRow = (i64, String, i64);
    let (moment_rows, diary_rows): (Vec<RawSearchRow>, Vec<RawSearchRow>) = if char_len >= 3 {
        let fts_query = build_fts5_phrase_query(q);
        let moments = sqlx::query_as(
            "SELECT m.id, m.content, m.created_at
                 FROM moments_fts f
                 JOIN moments m ON m.id = f.rowid
                 WHERE moments_fts MATCH ?1
                 ORDER BY m.created_at DESC, m.id DESC
                 LIMIT ?2",
        )
        .bind(&fts_query)
        .bind(lim)
        .fetch_all(pool)
        .await
        .unwrap_or_default();

        let diaries = sqlx::query_as(
            "SELECT d.id, d.markdown, d.created_at
                 FROM diaries_fts f
                 JOIN diaries d ON d.id = f.rowid
                 WHERE diaries_fts MATCH ?1
                 ORDER BY d.created_at DESC, d.id DESC
                 LIMIT ?2",
        )
        .bind(&fts_query)
        .bind(lim)
        .fetch_all(pool)
        .await
        .unwrap_or_default();

        (moments, diaries)
    } else {
        let pattern = escape_like_pattern(q);
        let moments = sqlx::query_as(
            "SELECT id, content, created_at
                 FROM moments
                 WHERE content LIKE ?1 ESCAPE '\\'
                 ORDER BY created_at DESC, id DESC
                 LIMIT ?2",
        )
        .bind(&pattern)
        .bind(lim)
        .fetch_all(pool)
        .await
        .unwrap_or_default();

        let diaries = sqlx::query_as(
            "SELECT id, markdown, created_at
                 FROM diaries
                 WHERE markdown LIKE ?1 ESCAPE '\\'
                 ORDER BY created_at DESC, id DESC
                 LIMIT ?2",
        )
        .bind(&pattern)
        .bind(lim)
        .fetch_all(pool)
        .await
        .unwrap_or_default();

        (moments, diaries)
    };

    let mut hits = Vec::with_capacity(moment_rows.len() + diary_rows.len());
    for (id, content, created_at) in moment_rows {
        hits.push(SearchHit {
            kind: "moment".to_string(),
            id,
            title: String::new(),
            snippet: make_snippet(&content, 140),
            created_at,
        });
    }
    for (id, markdown, created_at) in diary_rows {
        let (title, summary) = extract_diary_title_and_summary(&markdown);
        let snippet = if summary.is_empty() {
            make_snippet(&markdown, 140)
        } else {
            summary
        };
        hits.push(SearchHit {
            kind: "diary".to_string(),
            id,
            title,
            snippet,
            created_at,
        });
    }

    hits.sort_by(|a, b| {
        b.created_at
            .cmp(&a.created_at)
            .then_with(|| b.id.cmp(&a.id))
    });
    hits.truncate(lim as usize);
    hits
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::content_db::schema::new_test_pool;

    #[tokio::test]
    async fn fts5_search_indexes_moments_and_diaries_across_insert_update_delete() {
        let pool = new_test_pool().await;

        sqlx::query(
            "INSERT INTO moments (id, content, ts_dir, txt_url, images_json, likes, comments_json_url, created_at)
             VALUES (1, '今天在京都鸭川边喝抹茶拿铁，顺便调试 Rust SQLite FTS5', '', '', '[]', 0, '', 2000)",
        )
        .execute(&pool)
        .await
        .unwrap();

        sqlx::query(
            "INSERT INTO diaries (id, markdown, ts_dir, md_url, likes, comments_json_url, created_at, updated_at)
             VALUES (1, '# 抹茶与编译原理\n\n深入研究 SQLite FTS5 全文检索触发器', '', '', 0, '', 1500, 1500)",
        )
        .execute(&pool)
        .await
        .unwrap();

        // 1. >=3 字符走 FTS5 trigram（中英文混合）
        let fts_hits = search_content(&pool, "SQLite", 10).await;
        assert_eq!(fts_hits.len(), 2);
        assert_eq!(fts_hits[0].kind, "moment");
        assert_eq!(fts_hits[1].kind, "diary");
        assert_eq!(fts_hits[1].title, "抹茶与编译原理");

        let cn_hits = search_content(&pool, "鸭川边", 10).await;
        assert_eq!(cn_hits.len(), 1);
        assert_eq!(cn_hits[0].kind, "moment");

        // 2. 1-2 字符短词回退安全 LIKE
        let short_hits = search_content(&pool, "抹茶", 10).await;
        assert_eq!(short_hits.len(), 2);

        // 3. 特殊 FTS5 符号不会导致语法错误
        let _ = search_content(&pool, "foo\"bar*:()", 10).await;

        // 4. UPDATE 触发器自动更新索引
        sqlx::query("UPDATE moments SET content = '改成了手冲耶加雪菲' WHERE id = 1")
            .execute(&pool)
            .await
            .unwrap();
        assert!(search_content(&pool, "鸭川边", 10).await.is_empty());
        assert_eq!(search_content(&pool, "耶加雪菲", 10).await.len(), 1);

        // 5. DELETE 触发器自动移除索引
        sqlx::query("DELETE FROM moments WHERE id = 1")
            .execute(&pool)
            .await
            .unwrap();
        assert!(search_content(&pool, "耶加雪菲", 10).await.is_empty());
    }
}
