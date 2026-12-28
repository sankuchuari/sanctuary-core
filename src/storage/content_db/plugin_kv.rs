//! 插件私有键值存储（`plugin_kv`），按 `plugin_id` 强制隔离命名空间。

use super::now_secs;
use sqlx::SqlitePool;

/// 读取指定插件命名空间下的键值。
pub async fn get_plugin_kv(pool: &SqlitePool, plugin_id: &str, key: &str) -> Option<String> {
    let pid = plugin_id.trim();
    let k = key.trim();
    if pid.is_empty() || k.is_empty() {
        return None;
    }
    sqlx::query_as::<_, (String,)>(
        "SELECT value FROM plugin_kv WHERE plugin_id = ?1 AND key = ?2 LIMIT 1",
    )
    .bind(pid)
    .bind(k)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten()
    .map(|(v,)| v)
}

/// 写入或更新指定插件命名空间下的键值。
pub async fn set_plugin_kv(
    pool: &SqlitePool,
    plugin_id: &str,
    key: &str,
    value: &str,
) -> Result<(), String> {
    let pid = plugin_id.trim();
    let k = key.trim();
    if pid.is_empty() {
        return Err("plugin_id 不能为空".into());
    }
    if k.is_empty() {
        return Err("key 不能为空".into());
    }
    sqlx::query(
        "INSERT INTO plugin_kv (plugin_id, key, value, updated_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(plugin_id, key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
    )
    .bind(pid)
    .bind(k)
    .bind(value)
    .bind(now_secs())
    .execute(pool)
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// 删除指定插件命名空间下的键值。
pub async fn delete_plugin_kv(pool: &SqlitePool, plugin_id: &str, key: &str) -> Result<(), String> {
    let pid = plugin_id.trim();
    let k = key.trim();
    if pid.is_empty() || k.is_empty() {
        return Ok(());
    }
    sqlx::query("DELETE FROM plugin_kv WHERE plugin_id = ?1 AND key = ?2")
        .bind(pid)
        .bind(k)
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// 列出指定插件命名空间下的全部键值对（按键名升序）。
pub async fn list_plugin_kv(pool: &SqlitePool, plugin_id: &str) -> Vec<(String, String)> {
    let pid = plugin_id.trim();
    if pid.is_empty() {
        return Vec::new();
    }
    sqlx::query_as::<_, (String, String)>(
        "SELECT key, value FROM plugin_kv WHERE plugin_id = ?1 ORDER BY key ASC",
    )
    .bind(pid)
    .fetch_all(pool)
    .await
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::content_db::schema::new_test_pool;

    #[tokio::test]
    async fn plugin_kv_enforces_namespace_isolation_and_crud() {
        let pool = new_test_pool().await;

        assert!(set_plugin_kv(&pool, "", "cursor", "1").await.is_err());
        assert!(set_plugin_kv(&pool, "x", "", "1").await.is_err());

        set_plugin_kv(&pool, "x", "cursor", "100").await.unwrap();
        set_plugin_kv(&pool, "qzone", "cursor", "200")
            .await
            .unwrap();
        set_plugin_kv(&pool, "x", "etag", "abc").await.unwrap();

        assert_eq!(
            get_plugin_kv(&pool, "x", "cursor").await.as_deref(),
            Some("100")
        );
        assert_eq!(
            get_plugin_kv(&pool, "qzone", "cursor").await.as_deref(),
            Some("200")
        );
        assert_eq!(
            list_plugin_kv(&pool, "x").await,
            vec![
                ("cursor".to_string(), "100".to_string()),
                ("etag".to_string(), "abc".to_string()),
            ]
        );

        // 覆盖更新不影响其他插件
        set_plugin_kv(&pool, "x", "cursor", "101").await.unwrap();
        assert_eq!(
            get_plugin_kv(&pool, "x", "cursor").await.as_deref(),
            Some("101")
        );
        assert_eq!(
            get_plugin_kv(&pool, "qzone", "cursor").await.as_deref(),
            Some("200")
        );

        delete_plugin_kv(&pool, "x", "cursor").await.unwrap();
        assert_eq!(get_plugin_kv(&pool, "x", "cursor").await, None);
        assert_eq!(
            get_plugin_kv(&pool, "qzone", "cursor").await.as_deref(),
            Some("200")
        );
    }
}
