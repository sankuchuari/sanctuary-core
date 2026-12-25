//! 外部平台内容同步标准插件接口（`SyncProvider` Trait + `SyncRegistry` 注册中心）。
//!
//! 将核心编排（定时后台同步、全局补扫、单源手动触发与提供者列表查询）与具体平台实现（X、QQ 空间等）
//! 解耦，便于后续以标准接口接入 Mastodon、Bluesky、RSS、微博等新同步源，而无需改动主服务路由和编排逻辑。

use serde::Serialize;
use sqlx::SqlitePool;
use std::{future::Future, pin::Pin, sync::Arc};

/// 异步同步接口返回类型别名（无额外外部 crate 依赖）。
pub type SyncFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// 单次增量同步写入统计。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct ProviderSyncCount {
    pub moments: usize,
    pub diaries: usize,
    pub albums: usize,
}

impl ProviderSyncCount {
    /// 仅包含说说条数的快捷构造方法。
    pub fn moments_only(moments: usize) -> Self {
        Self {
            moments,
            diaries: 0,
            albums: 0,
        }
    }

    /// 各类新增内容总条数。
    pub fn total(&self) -> usize {
        self.moments + self.diaries + self.albums
    }
}

/// 同步提供者元信息快照（用于管理端展示与状态查询）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProviderInfo {
    pub id: &'static str,
    pub display_name: &'static str,
    pub enabled: bool,
}

/// 单个同步提供者在全局补扫中的执行结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProviderSyncResult {
    pub id: &'static str,
    pub display_name: &'static str,
    pub enabled: bool,
    pub ok: bool,
    pub inserted: usize,
    pub error: Option<String>,
}

/// 外部平台同步提供者标准接口。
///
/// 新增同步源时只需实现该 Trait 并在 [`SyncRegistry`] 中注册即可自动接入：
/// - 服务端启动时的后台定时同步循环（`spawn_background_loop`）；
/// - 统一查询与单源手动触发接口（`GET /api/owner/sync/providers`、`POST /api/owner/sync/trigger/:id`）；
/// - 全局补扫编排（`POST /api/owner/sync/rescan`）。
pub trait SyncProvider: Send + Sync {
    /// 稳定唯一的提供者标识（如 `"x"`、`"qzone"`），用于路由参数与配置索引。
    fn id(&self) -> &'static str;

    /// 面向用户与日志的展示名称（如 `"X (Twitter)"`、`"QQ 空间"`）。
    fn display_name(&self) -> &'static str;

    /// 当前配置下该提供者是否启用。
    fn is_enabled(&self) -> bool;

    /// 启动该提供者的后台定时同步循环。
    fn spawn_background_loop(&self, pool: SqlitePool);

    /// 执行一次增量同步。
    fn sync_incremental<'a>(
        &'a self,
        pool: &'a SqlitePool,
    ) -> SyncFuture<'a, Result<ProviderSyncCount, String>>;

    /// 执行一次从起始时间开始的全量补扫，返回补录条数。
    fn rescan_all<'a>(&'a self, pool: &'a SqlitePool) -> SyncFuture<'a, Result<usize, String>>;
}

/// 外部同步提供者注册中心。
#[derive(Default)]
pub struct SyncRegistry {
    providers: Vec<Arc<dyn SyncProvider>>,
}

impl SyncRegistry {
    /// 创建空的同步提供者注册表。
    pub fn new() -> Self {
        Self {
            providers: Vec::new(),
        }
    }

    /// 注册一个同步提供者（若同 `id` 已存在则覆盖旧实现）。
    pub fn register<P: SyncProvider + 'static>(&mut self, provider: P) {
        self.register_arc(Arc::new(provider));
    }

    /// 以 `Arc` 形式注册一个同步提供者。
    pub fn register_arc(&mut self, provider: Arc<dyn SyncProvider>) {
        if let Some(existing) = self.providers.iter_mut().find(|p| p.id() == provider.id()) {
            *existing = provider;
        } else {
            self.providers.push(provider);
        }
    }

    /// 返回当前已注册的所有同步提供者元信息。
    pub fn list_info(&self) -> Vec<ProviderInfo> {
        self.providers
            .iter()
            .map(|p| ProviderInfo {
                id: p.id(),
                display_name: p.display_name(),
                enabled: p.is_enabled(),
            })
            .collect()
    }

    /// 按 `id` 查找已注册的同步提供者。
    pub fn get(&self, id: &str) -> Option<Arc<dyn SyncProvider>> {
        self.providers.iter().find(|p| p.id() == id).cloned()
    }

    /// 启动所有已注册提供者的后台同步循环。
    pub fn spawn_all(&self, pool: SqlitePool) {
        for provider in &self.providers {
            provider.spawn_background_loop(pool.clone());
        }
    }

    /// 手动触发指定 `id` 提供者的一次增量同步。
    ///
    /// - 未找到提供者时返回 `None`；
    /// - 提供者未启用时返回 `Some(Err(...))`；
    /// - 其余情况返回提供者自身的增量同步结果。
    pub async fn sync_one(
        &self,
        id: &str,
        pool: &SqlitePool,
    ) -> Option<Result<ProviderSyncCount, String>> {
        let provider = self.get(id)?;
        if !provider.is_enabled() {
            return Some(Err(format!(
                "同步源 {} 当前未启用",
                provider.display_name()
            )));
        }
        Some(provider.sync_incremental(pool).await)
    }

    /// 依次对所有已启用提供者执行全量补扫，未启用提供者会被跳过并标记为 `enabled: false, ok: true`。
    pub async fn rescan_all(&self, pool: &SqlitePool) -> Vec<ProviderSyncResult> {
        let mut results = Vec::with_capacity(self.providers.len());
        for provider in &self.providers {
            if !provider.is_enabled() {
                results.push(ProviderSyncResult {
                    id: provider.id(),
                    display_name: provider.display_name(),
                    enabled: false,
                    ok: true,
                    inserted: 0,
                    error: None,
                });
                continue;
            }
            match provider.rescan_all(pool).await {
                Ok(inserted) => results.push(ProviderSyncResult {
                    id: provider.id(),
                    display_name: provider.display_name(),
                    enabled: true,
                    ok: true,
                    inserted,
                    error: None,
                }),
                Err(e) => {
                    crate::logger::error(format!(
                        "[Global Rescan] {} 重扫失败: {}",
                        provider.display_name(),
                        e
                    ));
                    results.push(ProviderSyncResult {
                        id: provider.id(),
                        display_name: provider.display_name(),
                        enabled: true,
                        ok: false,
                        inserted: 0,
                        error: Some(e),
                    });
                }
            }
        }
        results
    }
}

/// 内置 X（Twitter）同步提供者适配器。
#[cfg(feature = "sync")]
pub struct XSyncProvider;

#[cfg(feature = "sync")]
impl SyncProvider for XSyncProvider {
    fn id(&self) -> &'static str {
        "x"
    }

    fn display_name(&self) -> &'static str {
        "X (Twitter)"
    }

    fn is_enabled(&self) -> bool {
        crate::config::x_max_results() >= 0
    }

    fn spawn_background_loop(&self, pool: SqlitePool) {
        super::x_sync::spawn_x_sync_loop(pool);
    }

    fn sync_incremental<'a>(
        &'a self,
        pool: &'a SqlitePool,
    ) -> SyncFuture<'a, Result<ProviderSyncCount, String>> {
        Box::pin(async move {
            let n = super::x_sync::sync_owner_x_tweets(pool).await?;
            Ok(ProviderSyncCount::moments_only(n))
        })
    }

    fn rescan_all<'a>(&'a self, pool: &'a SqlitePool) -> SyncFuture<'a, Result<usize, String>> {
        Box::pin(async move { super::x_sync::rescan_owner_x_tweets(pool).await })
    }
}

/// 内置 QQ 空间同步提供者适配器。
#[cfg(feature = "sync")]
pub struct QzoneSyncProvider;

#[cfg(feature = "sync")]
impl SyncProvider for QzoneSyncProvider {
    fn id(&self) -> &'static str {
        "qzone"
    }

    fn display_name(&self) -> &'static str {
        "QQ 空间"
    }

    fn is_enabled(&self) -> bool {
        crate::config::qzone_sync_enabled()
    }

    fn spawn_background_loop(&self, pool: SqlitePool) {
        super::qzone_sync::spawn_qzone_sync_loop(pool);
    }

    fn sync_incremental<'a>(
        &'a self,
        pool: &'a SqlitePool,
    ) -> SyncFuture<'a, Result<ProviderSyncCount, String>> {
        Box::pin(async move {
            let (moments, diaries, albums) = super::qzone_sync::sync_qzone_content(pool).await?;
            Ok(ProviderSyncCount {
                moments,
                diaries,
                albums,
            })
        })
    }

    fn rescan_all<'a>(&'a self, pool: &'a SqlitePool) -> SyncFuture<'a, Result<usize, String>> {
        Box::pin(async move { super::qzone_sync::rescan_qzone_moments_since_start(pool).await })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct MockProvider {
        id: &'static str,
        name: &'static str,
        enabled: bool,
        sync_result: Result<ProviderSyncCount, &'static str>,
        rescan_result: Result<usize, &'static str>,
        spawned: Arc<AtomicUsize>,
    }

    impl SyncProvider for MockProvider {
        fn id(&self) -> &'static str {
            self.id
        }

        fn display_name(&self) -> &'static str {
            self.name
        }

        fn is_enabled(&self) -> bool {
            self.enabled
        }

        fn spawn_background_loop(&self, _pool: SqlitePool) {
            self.spawned.fetch_add(1, Ordering::SeqCst);
        }

        fn sync_incremental<'a>(
            &'a self,
            _pool: &'a SqlitePool,
        ) -> SyncFuture<'a, Result<ProviderSyncCount, String>> {
            let res = self.sync_result.map_err(|s| s.to_string());
            Box::pin(async move { res })
        }

        fn rescan_all<'a>(
            &'a self,
            _pool: &'a SqlitePool,
        ) -> SyncFuture<'a, Result<usize, String>> {
            let res = self.rescan_result.map_err(|s| s.to_string());
            Box::pin(async move { res })
        }
    }

    async fn mem_pool() -> SqlitePool {
        SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("in-memory sqlite pool")
    }

    #[tokio::test]
    async fn registry_lists_spawns_and_triggers_single_provider() {
        let pool = mem_pool().await;
        let spawned_a = Arc::new(AtomicUsize::new(0));
        let spawned_b = Arc::new(AtomicUsize::new(0));

        let mut reg = SyncRegistry::new();
        reg.register(MockProvider {
            id: "alpha",
            name: "Alpha Feed",
            enabled: true,
            sync_result: Ok(ProviderSyncCount {
                moments: 2,
                diaries: 1,
                albums: 0,
            }),
            rescan_result: Ok(5),
            spawned: spawned_a.clone(),
        });
        reg.register(MockProvider {
            id: "beta",
            name: "Beta Feed",
            enabled: false,
            sync_result: Ok(ProviderSyncCount::moments_only(1)),
            rescan_result: Ok(3),
            spawned: spawned_b.clone(),
        });

        let infos = reg.list_info();
        assert_eq!(infos.len(), 2);
        assert_eq!(infos[0].id, "alpha");
        assert!(infos[0].enabled);
        assert_eq!(infos[1].id, "beta");
        assert!(!infos[1].enabled);

        reg.spawn_all(pool.clone());
        assert_eq!(spawned_a.load(Ordering::SeqCst), 1);
        assert_eq!(spawned_b.load(Ordering::SeqCst), 1);

        let ok_count = reg
            .sync_one("alpha", &pool)
            .await
            .expect("alpha exists")
            .expect("alpha enabled");
        assert_eq!(ok_count.total(), 3);

        let disabled_err = reg
            .sync_one("beta", &pool)
            .await
            .expect("beta exists")
            .expect_err("beta disabled");
        assert!(disabled_err.contains("未启用"));

        assert!(reg.sync_one("unknown", &pool).await.is_none());
    }

    #[tokio::test]
    async fn registry_rescan_all_skips_disabled_and_aggregates_partial_failures() {
        let pool = mem_pool().await;
        let mut reg = SyncRegistry::new();
        reg.register(MockProvider {
            id: "ok_src",
            name: "OK Source",
            enabled: true,
            sync_result: Ok(ProviderSyncCount::default()),
            rescan_result: Ok(7),
            spawned: Arc::new(AtomicUsize::new(0)),
        });
        reg.register(MockProvider {
            id: "off_src",
            name: "Disabled Source",
            enabled: false,
            sync_result: Ok(ProviderSyncCount::default()),
            rescan_result: Err("should not run"),
            spawned: Arc::new(AtomicUsize::new(0)),
        });
        reg.register(MockProvider {
            id: "err_src",
            name: "Broken Source",
            enabled: true,
            sync_result: Ok(ProviderSyncCount::default()),
            rescan_result: Err("network timeout"),
            spawned: Arc::new(AtomicUsize::new(0)),
        });

        let results = reg.rescan_all(&pool).await;
        assert_eq!(results.len(), 3);

        assert!(results[0].ok && results[0].enabled && results[0].inserted == 7);
        assert!(results[1].ok && !results[1].enabled && results[1].inserted == 0);
        assert!(
            !results[2].ok
                && results[2].enabled
                && results[2].inserted == 0
                && results[2].error.as_deref() == Some("network timeout")
        );
    }
}
