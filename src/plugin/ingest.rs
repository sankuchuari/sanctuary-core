//! 统一内容输入契约（`MomentInput` / `QuoteCard` / `MomentBatch`）与宿主 `ContentSink` 入库层。
//!
//! 对齐 `docs/PLUGIN_ARCHITECTURE.md` 第 5 节：
//! - 将平台强绑定的 `QuotedTweet` 泛化为平台无关的 `QuoteCard`；
//! - `ContentSink` 强制将 `source` 锁定为调用方 `plugin_id`，校验 `IngestRegistry` 写入权限；
//! - 通过 M1 的 `UNIQUE(source, external_id)` 复合唯一索引实现幂等 `upsert`；
//! - 删除对账内置熔断保护：待删数量超过当前时间窗口本地记录数的 50% 时自动中止，防止上游异常导致全量误删。

use super::registry::IngestRegistry;
use crate::content_db::QuotedTweet;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::collections::HashSet;

/// 媒体类型枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKind {
    Image,
    Video,
    Audio,
}

/// 标准媒体输入描述。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaInput {
    pub kind: MediaKind,
    pub remote_url: String,
    #[serde(default)]
    pub referer: Option<String>,
    #[serde(default)]
    pub use_browser_cookies: bool,
    #[serde(default)]
    pub alt: Option<String>,
}

/// 平台无关的引用/转发卡片（泛化替代旧版 `QuotedTweet`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuoteCard {
    #[serde(default)]
    pub external_id: Option<String>,
    #[serde(default)]
    pub author_name: String,
    #[serde(default)]
    pub author_handle: Option<String>,
    #[serde(default)]
    pub author_avatar_url: Option<String>,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub media: Vec<MediaInput>,
    #[serde(default)]
    pub created_at: Option<i64>,
    #[serde(default)]
    pub source_url: Option<String>,
    #[serde(default)]
    pub nested_quote_json: Option<String>,
}

impl From<QuotedTweet> for QuoteCard {
    fn from(q: QuotedTweet) -> Self {
        let nested_quote_json = q
            .quoted
            .map(|inner| QuoteCard::from(*inner))
            .and_then(|card| serde_json::to_string(&card).ok());
        let media = q
            .media_urls
            .into_iter()
            .map(|url| {
                let lower = url.to_ascii_lowercase();
                let kind = if lower.ends_with(".mp4")
                    || lower.ends_with(".webm")
                    || lower.ends_with(".mov")
                    || lower.ends_with(".m3u8")
                {
                    MediaKind::Video
                } else if lower.ends_with(".mp3")
                    || lower.ends_with(".flac")
                    || lower.ends_with(".wav")
                {
                    MediaKind::Audio
                } else {
                    MediaKind::Image
                };
                MediaInput {
                    kind,
                    remote_url: url,
                    referer: None,
                    use_browser_cookies: false,
                    alt: None,
                }
            })
            .collect();

        Self {
            external_id: (!q.id.is_empty()).then_some(q.id),
            author_name: q.author_name,
            author_handle: (!q.author_username.is_empty()).then_some(q.author_username),
            author_avatar_url: (!q.author_avatar.is_empty()).then_some(q.author_avatar),
            text: q.text,
            media,
            created_at: (q.created_at > 0).then_some(q.created_at),
            source_url: (!q.url.is_empty()).then_some(q.url),
            nested_quote_json,
        }
    }
}

/// 文本正文格式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContentFormat {
    #[default]
    PlainText,
    Markdown,
}

/// 统一的说说标准输入结构（`source` 由宿主 `ContentSink` 强制覆写为 `plugin_id`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MomentInput {
    pub external_id: String,
    pub text: String,
    #[serde(default)]
    pub format: ContentFormat,
    #[serde(default)]
    pub media: Vec<MediaInput>,
    #[serde(default)]
    pub quote: Option<QuoteCard>,
    #[serde(default)]
    pub tags: Vec<String>,
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: Option<i64>,
    #[serde(default)]
    pub external_url: Option<String>,
    #[serde(default)]
    pub remote_signature: Option<String>,
}

/// 单条说说增量操作。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum MomentOp {
    Upsert(Box<MomentInput>),
    DeleteByExternalId(String),
}

/// 一次同步产出的说说批次（含可选完整扫描删除对账参数）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MomentBatch {
    #[serde(default)]
    pub ops: Vec<MomentOp>,
    #[serde(default)]
    pub complete_scan: bool,
    #[serde(default)]
    pub window_min_ts: Option<i64>,
    #[serde(default)]
    pub alive_external_ids: Vec<String>,
}

/// `ContentSink` 批次入库结果统计。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IngestReport {
    pub inserted: usize,
    pub updated: usize,
    pub deleted: usize,
    pub circuit_breaker_triggered: bool,
    pub message: Option<String>,
}

/// 宿主统一内容入库服务。
pub struct ContentSink {
    write_pool: SqlitePool,
}

impl ContentSink {
    pub fn new(write_pool: SqlitePool) -> Self {
        Self { write_pool }
    }

    /// 写入一批标准说说输入，强制将 `source` 锁定为 `plugin_id` 并执行删除对账熔断检查。
    pub async fn apply_moment_batch(
        &self,
        plugin_id: &str,
        ingest_registry: &IngestRegistry,
        batch: MomentBatch,
    ) -> Result<IngestReport, String> {
        let source = plugin_id.trim();
        if source.is_empty() {
            return Err("plugin_id 不能为空".to_string());
        }
        if !ingest_registry.can_ingest(source, "moment") {
            return Err(format!(
                "插件 {source} 未在 IngestRegistry 中声明 moment 写入权限"
            ));
        }

        let mut report = IngestReport::default();
        let mut tx = self
            .write_pool
            .begin()
            .await
            .map_err(|e| format!("开启 ContentSink 事务失败: {e}"))?;

        let mut upserted_ids: HashSet<String> = HashSet::new();
        let mut pending_deletes: Vec<String> = Vec::new();

        for op in batch.ops {
            match op {
                MomentOp::Upsert(input) => {
                    let ext_id = input.external_id.trim().to_string();
                    if ext_id.is_empty() {
                        return Err("MomentInput.external_id 不能为空".to_string());
                    }
                    upserted_ids.insert(ext_id.clone());
                    let images: Vec<String> =
                        input.media.iter().map(|m| m.remote_url.clone()).collect();
                    let images_json =
                        serde_json::to_string(&images).unwrap_or_else(|_| "[]".to_string());
                    let quoted_json = input
                        .quote
                        .as_ref()
                        .and_then(|q| serde_json::to_string(q).ok())
                        .unwrap_or_default();
                    let summary: String = input.text.chars().take(120).collect();

                    let existing: Option<(i64,)> = sqlx::query_as(
                        "SELECT id FROM moments WHERE source = ?1 AND external_id = ?2 LIMIT 1",
                    )
                    .bind(source)
                    .bind(&ext_id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(|e| e.to_string())?;

                    if let Some((id,)) = existing {
                        sqlx::query(
                            "UPDATE moments SET content = ?1, images_json = ?2, quoted_json = ?3, updated_at = ?4
                             WHERE id = ?5 AND source = ?6",
                        )
                        .bind(&input.text)
                        .bind(&images_json)
                        .bind(&quoted_json)
                        .bind(input.updated_at.unwrap_or(input.created_at))
                        .bind(id)
                        .bind(source)
                        .execute(&mut *tx)
                        .await
                        .map_err(|e| e.to_string())?;

                        sqlx::query(
                            "UPDATE activities SET summary = ?1, images_json = ?2, updated_at = ?3
                             WHERE target_type = 'moment' AND target_id = ?4",
                        )
                        .bind(&summary)
                        .bind(&images_json)
                        .bind(input.updated_at.unwrap_or(input.created_at))
                        .bind(id)
                        .execute(&mut *tx)
                        .await
                        .map_err(|e| e.to_string())?;

                        report.updated += 1;
                    } else {
                        let ts_dir = format!("plugin_{}_{}", source, ext_id);
                        let res = sqlx::query(
                            "INSERT INTO moments (content, ts_dir, txt_url, images_json, likes, comments_json_url, created_at, updated_at, source, external_id, quoted_json)
                             VALUES (?1, ?2, '', ?3, 0, '', ?4, ?5, ?6, ?7, ?8)",
                        )
                        .bind(&input.text)
                        .bind(&ts_dir)
                        .bind(&images_json)
                        .bind(input.created_at)
                        .bind(input.updated_at)
                        .bind(source)
                        .bind(&ext_id)
                        .bind(&quoted_json)
                        .execute(&mut *tx)
                        .await
                        .map_err(|e| e.to_string())?;
                        let moment_id = res.last_insert_rowid();

                        sqlx::query(
                            "INSERT INTO activities (kind, target_type, target_id, title, summary, images_json, created_at)
                             VALUES ('moment', 'moment', ?1, '', ?2, ?3, ?4)",
                        )
                        .bind(moment_id)
                        .bind(&summary)
                        .bind(&images_json)
                        .bind(input.created_at)
                        .execute(&mut *tx)
                        .await
                        .map_err(|e| e.to_string())?;

                        report.inserted += 1;
                    }
                }
                MomentOp::DeleteByExternalId(ext_id) => {
                    let ext_id = ext_id.trim().to_string();
                    if !ext_id.is_empty() {
                        pending_deletes.push(ext_id);
                    }
                }
            }
        }

        async fn cascade_delete_moment(
            tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
            id: i64,
            source: &str,
        ) -> Result<(), String> {
            sqlx::query(
                "DELETE FROM comments WHERE (target_type = 'moment' AND target_id = ?1)
                 OR (target_type = 'activity' AND target_id IN (
                     SELECT id FROM activities WHERE target_type = 'moment' AND target_id = ?1
                 ))",
            )
            .bind(id)
            .execute(&mut **tx)
            .await
            .map_err(|e| e.to_string())?;
            sqlx::query(
                "DELETE FROM likes WHERE (target_type = 'moment' AND target_id = ?1)
                 OR (target_type = 'activity' AND target_id IN (
                     SELECT id FROM activities WHERE target_type = 'moment' AND target_id = ?1
                 ))",
            )
            .bind(id)
            .execute(&mut **tx)
            .await
            .map_err(|e| e.to_string())?;
            sqlx::query("DELETE FROM activities WHERE target_type = 'moment' AND target_id = ?1")
                .bind(id)
                .execute(&mut **tx)
                .await
                .map_err(|e| e.to_string())?;
            sqlx::query("DELETE FROM moments WHERE id = ?1 AND source = ?2")
                .bind(id)
                .bind(source)
                .execute(&mut **tx)
                .await
                .map_err(|e| e.to_string())?;
            Ok(())
        }

        // 显式删除去重并纳入熔断保护（至少 2 条本地记录时超过 50% 触发熔断）
        if !pending_deletes.is_empty() {
            let (total_source,): (i64,) = sqlx::query_as(
                "SELECT COUNT(*) FROM moments WHERE source = ?1 AND external_id != ''",
            )
            .bind(source)
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;

            let mut delete_targets: Vec<i64> = Vec::new();
            let mut seen_del: HashSet<String> = HashSet::new();
            for ext_id in pending_deletes {
                if !seen_del.insert(ext_id.clone()) {
                    continue;
                }
                if let Some((id,)) = sqlx::query_as::<_, (i64,)>(
                    "SELECT id FROM moments WHERE source = ?1 AND external_id = ?2 LIMIT 1",
                )
                .bind(source)
                .bind(&ext_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(|e| e.to_string())?
                {
                    delete_targets.push(id);
                }
            }

            if total_source >= 2 && (delete_targets.len() as i64) * 2 > total_source {
                report.circuit_breaker_triggered = true;
                report.message = Some(format!(
                    "显式删除熔断：本地共 {total_source} 条，待删 {} 条超过 50%，已中止删除以防误删",
                    delete_targets.len()
                ));
                crate::logger::warn(format!(
                    "[ContentSink] 插件 {source} {}",
                    report.message.as_deref().unwrap_or("")
                ));
            } else {
                for id in delete_targets {
                    cascade_delete_moment(&mut tx, id, source).await?;
                    report.deleted += 1;
                }
            }
        }

        // 完整扫描删除对账 + 半数熔断保护（自动保留本批 Upsert 的记录，避免同批自删）
        if batch.complete_scan {
            let min_ts = batch.window_min_ts.unwrap_or(0);
            let local_rows: Vec<(i64, String)> = sqlx::query_as(
                "SELECT id, external_id FROM moments WHERE source = ?1 AND external_id != '' AND created_at >= ?2",
            )
            .bind(source)
            .bind(min_ts)
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;

            let mut alive: HashSet<&str> = batch
                .alive_external_ids
                .iter()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .collect();
            for uid in &upserted_ids {
                alive.insert(uid.as_str());
            }

            let stale: Vec<(i64, String)> = local_rows
                .iter()
                .filter(|(_, ext)| !alive.contains(ext.as_str()))
                .cloned()
                .collect();

            let total_local = local_rows.len();
            if total_local >= 2 && stale.len() * 2 > total_local {
                report.circuit_breaker_triggered = true;
                report.message = Some(format!(
                    "删除对账熔断：窗口内本地共 {total_local} 条，待删 {} 条超过 50%，已中止删除以防误删",
                    stale.len()
                ));
                crate::logger::warn(format!(
                    "[ContentSink] 插件 {source} {}",
                    report.message.as_deref().unwrap_or("")
                ));
            } else {
                for (id, _) in stale {
                    cascade_delete_moment(&mut tx, id, source).await?;
                    report.deleted += 1;
                }
            }
        }

        tx.commit()
            .await
            .map_err(|e| format!("提交 ContentSink 事务失败: {e}"))?;

        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    async fn new_test_pool() -> SqlitePool {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        crate::content_db::run_content_migrations(&pool)
            .await
            .unwrap();
        pool
    }

    #[tokio::test]
    async fn content_sink_enforces_source_isolation_idempotent_upsert_and_circuit_breaker() {
        let pool = new_test_pool().await;
        let mut ingest = IngestRegistry::new();
        ingest.register_types("plugin_a", ["moment"]);
        ingest.register_types("plugin_b", ["moment"]);
        ingest.register_types("diary_only", ["diary"]);

        let sink = ContentSink::new(pool.clone());

        let denied = sink
            .apply_moment_batch("diary_only", &ingest, MomentBatch::default())
            .await
            .expect_err("diary_only should be denied moment ingest");
        assert!(denied.contains("未在 IngestRegistry 中声明"));

        let mk_upsert = |ext: &str, text: &str, ts: i64| {
            MomentOp::Upsert(Box::new(MomentInput {
                external_id: ext.to_string(),
                text: text.to_string(),
                format: ContentFormat::PlainText,
                media: vec![],
                quote: None,
                tags: vec![],
                created_at: ts,
                updated_at: None,
                external_url: None,
                remote_signature: None,
            }))
        };

        let r1 = sink
            .apply_moment_batch(
                "plugin_a",
                &ingest,
                MomentBatch {
                    ops: vec![
                        mk_upsert("ext-1", "A 第一条", 100),
                        mk_upsert("ext-2", "A 第二条", 200),
                        mk_upsert("ext-3", "A 第三条", 300),
                    ],
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(r1.inserted, 3);

        let r2 = sink
            .apply_moment_batch(
                "plugin_b",
                &ingest,
                MomentBatch {
                    ops: vec![mk_upsert("ext-1", "B 同 ID", 150)],
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(r2.inserted, 1);

        let r3 = sink
            .apply_moment_batch(
                "plugin_a",
                &ingest,
                MomentBatch {
                    ops: vec![mk_upsert("ext-1", "A 第一条（已更新）", 100)],
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(r3.updated, 1);
        assert_eq!(r3.inserted, 0);

        let cb = sink
            .apply_moment_batch(
                "plugin_a",
                &ingest,
                MomentBatch {
                    ops: vec![],
                    complete_scan: true,
                    window_min_ts: Some(0),
                    alive_external_ids: vec!["ext-1".to_string()],
                },
            )
            .await
            .unwrap();
        assert!(cb.circuit_breaker_triggered);
        assert_eq!(cb.deleted, 0);

        let ok_del = sink
            .apply_moment_batch(
                "plugin_a",
                &ingest,
                MomentBatch {
                    ops: vec![],
                    complete_scan: true,
                    window_min_ts: Some(0),
                    alive_external_ids: vec!["ext-1".to_string(), "ext-2".to_string()],
                },
            )
            .await
            .unwrap();
        assert!(!ok_del.circuit_breaker_triggered);
        assert_eq!(ok_del.deleted, 1);

        let (cnt_b,): (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM moments WHERE source = 'plugin_b'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(cnt_b, 1);

        // 显式删除超过半数（2/2）同样触发熔断
        let explicit_cb = sink
            .apply_moment_batch(
                "plugin_a",
                &ingest,
                MomentBatch {
                    ops: vec![
                        MomentOp::DeleteByExternalId("ext-1".to_string()),
                        MomentOp::DeleteByExternalId("ext-2".to_string()),
                    ],
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(explicit_cb.circuit_breaker_triggered);
        assert_eq!(explicit_cb.deleted, 0);

        // 同批 Upsert 的记录不会被 complete_scan 误删，且单条记录允许正常对账删除（无小样本死锁）
        let self_protect = sink
            .apply_moment_batch(
                "plugin_b",
                &ingest,
                MomentBatch {
                    ops: vec![mk_upsert("ext-new", "同批新增", 200)],
                    complete_scan: true,
                    window_min_ts: Some(0),
                    alive_external_ids: vec![],
                },
            )
            .await
            .unwrap();
        assert!(!self_protect.circuit_breaker_triggered);
        assert_eq!(self_protect.inserted, 1);
        assert_eq!(self_protect.deleted, 1); // 删除旧的 ext-1，保留同批新增的 ext-new

        // 验证级联删除清理 activity 评论与 likes
        let (target_id,): (i64,) = sqlx::query_as(
            "SELECT id FROM moments WHERE source = 'plugin_b' AND external_id = 'ext-new'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let (act_id,): (i64,) = sqlx::query_as(
            "SELECT id FROM activities WHERE target_type = 'moment' AND target_id = ?1",
        )
        .bind(target_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO comments (comment_uid, target_type, target_id, user_id, username, content, created_at)
             VALUES ('c-act', 'activity', ?1, 'u1', 'A', 'act comment', 300)",
        )
        .bind(act_id)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO likes (user_id, username, target_type, target_id) VALUES ('u1', 'A', 'moment', ?1)",
        )
        .bind(target_id)
        .execute(&pool)
        .await
        .unwrap();

        let del_last = sink
            .apply_moment_batch(
                "plugin_b",
                &ingest,
                MomentBatch {
                    ops: vec![],
                    complete_scan: true,
                    window_min_ts: Some(0),
                    alive_external_ids: vec![],
                },
            )
            .await
            .unwrap();
        assert!(!del_last.circuit_breaker_triggered);
        assert_eq!(del_last.deleted, 1);
        let (orphan_comments,): (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM comments WHERE comment_uid = 'c-act'")
                .fetch_one(&pool)
                .await
                .unwrap();
        let (orphan_likes,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM likes WHERE target_type = 'moment' AND target_id = ?1",
        )
        .bind(target_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(orphan_comments, 0);
        assert_eq!(orphan_likes, 0);
    }

    #[test]
    fn quote_card_converts_legacy_quoted_tweet() {
        let legacy = QuotedTweet {
            id: "tw-1".to_string(),
            author_name: "Alice".to_string(),
            author_username: "alice".to_string(),
            author_avatar: "".to_string(),
            text: "Hello".to_string(),
            media_urls: vec!["https://example.com/a.mp4".to_string()],
            created_at: 1700000000,
            url: "https://x.com/alice/status/1".to_string(),
            quoted: None,
        };
        let card = QuoteCard::from(legacy);
        assert_eq!(card.external_id.as_deref(), Some("tw-1"));
        assert_eq!(card.author_handle.as_deref(), Some("alice"));
        assert_eq!(card.media.len(), 1);
        assert_eq!(card.media[0].kind, MediaKind::Video);
    }
}
