//! `TaskRegistry` 真实后台事务调度器：支持定时/手动/重扫触发、单插件互斥锁、超时中止与指数退避。

use super::registry::{PluginRuntime, TaskEntry, TaskKind};
use sanctuary_plugin_sdk::{TaskContext, TaskOutcome};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    future::Future,
    pin::Pin,
    sync::{Arc, RwLock},
    time::{Duration, Instant},
};
use tokio::sync::Mutex;

/// 单条任务的最新运行状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskRunStatus {
    Idle,
    Running,
    Succeeded,
    Failed,
    TimedOut,
}

/// 任务执行记录快照（暴露给后台 `/api/owner/plugins/tasks` 展示）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskExecutionRecord {
    pub task_id: String,
    pub plugin_id: String,
    pub status: TaskRunStatus,
    pub last_started_at: Option<i64>,
    pub last_finished_at: Option<i64>,
    pub last_duration_ms: Option<u64>,
    pub last_summary: Option<String>,
    pub last_error: Option<String>,
    pub consecutive_failures: u32,
    pub next_retry_at: Option<i64>,
}

impl TaskExecutionRecord {
    fn idle(entry: &TaskEntry) -> Self {
        Self {
            task_id: entry.task_id.clone(),
            plugin_id: entry.plugin_id.clone(),
            status: TaskRunStatus::Idle,
            last_started_at: None,
            last_finished_at: None,
            last_duration_ms: None,
            last_summary: None,
            last_error: None,
            consecutive_failures: 0,
            next_retry_at: None,
        }
    }
}

/// 插件任务执行抽象（生产环境对接 `WasmPluginEngine`，单测可注入 Mock 执行器）。
pub trait PluginTaskExecutor: Send + Sync {
    fn execute_task(
        &self,
        entry: TaskEntry,
        ctx: TaskContext,
    ) -> Pin<Box<dyn Future<Output = Result<TaskOutcome, String>> + Send + '_>>;
}

/// 计算失败退避秒数：`min(30 * 2^(failures-1), 3600)`。
pub fn compute_backoff_secs(consecutive_failures: u32) -> i64 {
    if consecutive_failures == 0 {
        return 0;
    }
    let shift = (consecutive_failures - 1).min(10);
    (30i64.saturating_mul(1i64 << shift)).min(3600)
}

fn now_unix_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn to_sdk_task_kind(kind: TaskKind) -> sanctuary_plugin_sdk::TaskKind {
    match kind {
        TaskKind::Interval => sanctuary_plugin_sdk::TaskKind::Interval,
        TaskKind::Manual => sanctuary_plugin_sdk::TaskKind::Manual,
        TaskKind::Rescan => sanctuary_plugin_sdk::TaskKind::Rescan,
    }
}

/// 统一后台任务调度器。
pub struct PluginScheduler {
    runtime: PluginRuntime,
    executor: Arc<dyn PluginTaskExecutor>,
    plugin_locks: RwLock<BTreeMap<String, Arc<Mutex<()>>>>,
    records: RwLock<BTreeMap<String, TaskExecutionRecord>>,
}

impl PluginScheduler {
    pub fn new(runtime: PluginRuntime, executor: Arc<dyn PluginTaskExecutor>) -> Self {
        Self {
            runtime,
            executor,
            plugin_locks: RwLock::new(BTreeMap::new()),
            records: RwLock::new(BTreeMap::new()),
        }
    }

    fn lock_for_plugin(&self, plugin_id: &str) -> Arc<Mutex<()>> {
        if let Some(lock) = self
            .plugin_locks
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(plugin_id)
        {
            return lock.clone();
        }
        let mut guard = self.plugin_locks.write().unwrap_or_else(|e| e.into_inner());
        guard
            .entry(plugin_id.to_string())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }

    /// 手动或调度触发单条任务（带单插件互斥锁、超时中止与退避记录）。
    pub async fn trigger_task(
        &self,
        task_id: &str,
        dry_run: bool,
    ) -> Result<TaskExecutionRecord, String> {
        let entry = self
            .runtime
            .snapshot_tasks()
            .into_iter()
            .find(|t| t.task_id == task_id)
            .ok_or_else(|| format!("未找到已注册任务: {task_id}"))?;

        let plugin_lock = self.lock_for_plugin(&entry.plugin_id);
        let _plugin_guard = plugin_lock.lock().await;

        let started_at = now_unix_secs();
        let start_inst = Instant::now();

        let prev_failures = self
            .records
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&entry.task_id)
            .map(|r| r.consecutive_failures)
            .unwrap_or(0);

        {
            let mut map = self.records.write().unwrap_or_else(|e| e.into_inner());
            let rec = map
                .entry(entry.task_id.clone())
                .or_insert_with(|| TaskExecutionRecord::idle(&entry));
            rec.status = TaskRunStatus::Running;
            rec.last_started_at = Some(started_at);
        }

        let config_json = self
            .runtime
            .config_store
            .read(&entry.plugin_id)
            .await
            .map(|v| v.to_string())
            .unwrap_or_else(|_| "{}".to_string());

        let ctx = TaskContext {
            task_id: entry.task_id.clone(),
            kind: to_sdk_task_kind(entry.kind),
            config_json,
            dry_run,
            triggered_at: started_at,
        };

        let timeout_dur = Duration::from_secs(entry.timeout_secs.max(1));
        let exec_res =
            tokio::time::timeout(timeout_dur, self.executor.execute_task(entry.clone(), ctx)).await;

        let finished_at = now_unix_secs();
        let duration_ms = start_inst.elapsed().as_millis() as u64;

        let updated = match exec_res {
            Ok(Ok(outcome)) => TaskExecutionRecord {
                task_id: entry.task_id.clone(),
                plugin_id: entry.plugin_id.clone(),
                status: TaskRunStatus::Succeeded,
                last_started_at: Some(started_at),
                last_finished_at: Some(finished_at),
                last_duration_ms: Some(duration_ms),
                last_summary: Some(outcome.summary),
                last_error: None,
                consecutive_failures: 0,
                next_retry_at: None,
            },
            Ok(Err(err)) => {
                let failures = prev_failures.saturating_add(1);
                let backoff = compute_backoff_secs(failures);
                TaskExecutionRecord {
                    task_id: entry.task_id.clone(),
                    plugin_id: entry.plugin_id.clone(),
                    status: TaskRunStatus::Failed,
                    last_started_at: Some(started_at),
                    last_finished_at: Some(finished_at),
                    last_duration_ms: Some(duration_ms),
                    last_summary: None,
                    last_error: Some(err),
                    consecutive_failures: failures,
                    next_retry_at: Some(finished_at + backoff),
                }
            }
            Err(_) => {
                let failures = prev_failures.saturating_add(1);
                let backoff = compute_backoff_secs(failures);
                TaskExecutionRecord {
                    task_id: entry.task_id.clone(),
                    plugin_id: entry.plugin_id.clone(),
                    status: TaskRunStatus::TimedOut,
                    last_started_at: Some(started_at),
                    last_finished_at: Some(finished_at),
                    last_duration_ms: Some(duration_ms),
                    last_summary: None,
                    last_error: Some(format!("任务执行超过上限 {}s 已被中止", entry.timeout_secs)),
                    consecutive_failures: failures,
                    next_retry_at: Some(finished_at + backoff),
                }
            }
        };

        self.records
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(entry.task_id.clone(), updated.clone());
        Ok(updated)
    }

    /// 扫描并执行所有已到期的 `Interval` 任务（尊重启用开关与失败退避时间）。
    pub async fn run_due_interval_tasks(&self, now_secs: i64) -> Vec<TaskExecutionRecord> {
        let due_ids: Vec<String> = {
            let tasks = self.runtime.snapshot_tasks();
            let records = self.records.read().unwrap_or_else(|e| e.into_inner());
            tasks
                .into_iter()
                .filter(|t| t.enabled && t.kind == TaskKind::Interval && t.interval_secs > 0)
                .filter(|t| match records.get(&t.task_id) {
                    None => true,
                    Some(rec) => {
                        if rec.status == TaskRunStatus::Running {
                            return false;
                        }
                        if let Some(retry_at) = rec.next_retry_at {
                            return now_secs >= retry_at;
                        }
                        match rec.last_finished_at {
                            None => true,
                            Some(last) => now_secs >= last + (t.interval_secs as i64),
                        }
                    }
                })
                .map(|t| t.task_id)
                .collect()
        };

        let mut results = Vec::new();
        for task_id in due_ids {
            if let Ok(rec) = self.trigger_task(&task_id, false).await {
                results.push(rec);
            }
        }
        results
    }

    /// 启动后台常驻定时轮询循环（每 15 秒检查一次到期任务）。
    pub fn spawn_background_loop(self: Arc<Self>) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(15));
            loop {
                ticker.tick().await;
                let now = now_unix_secs();
                let _ = self.run_due_interval_tasks(now).await;
            }
        })
    }

    /// 获取全部任务的最新执行状态快照。
    pub fn snapshot_records(&self) -> Vec<TaskExecutionRecord> {
        let tasks = self.runtime.snapshot_tasks();
        let records = self.records.read().unwrap_or_else(|e| e.into_inner());
        tasks
            .into_iter()
            .map(|t| {
                records
                    .get(&t.task_id)
                    .cloned()
                    .unwrap_or_else(|| TaskExecutionRecord::idle(&t))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::manifest::{PluginManifest, PluginTaskSpec};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct MockExecutor {
        delay_ms: u64,
        fail: bool,
        in_flight: Arc<AtomicUsize>,
        max_concurrent: Arc<AtomicUsize>,
    }

    impl PluginTaskExecutor for MockExecutor {
        fn execute_task(
            &self,
            _entry: TaskEntry,
            _ctx: TaskContext,
        ) -> Pin<Box<dyn Future<Output = Result<TaskOutcome, String>> + Send + '_>> {
            Box::pin(async move {
                let cur = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                self.max_concurrent.fetch_max(cur, Ordering::SeqCst);
                if self.delay_ms > 0 {
                    tokio::time::sleep(Duration::from_millis(self.delay_ms)).await;
                }
                self.in_flight.fetch_sub(1, Ordering::SeqCst);
                if self.fail {
                    Err("upstream 503".to_string())
                } else {
                    Ok(TaskOutcome {
                        summary: "synced 2 items".to_string(),
                        ingest: None,
                    })
                }
            })
        }
    }

    fn register_sample_task(rt: &PluginRuntime, task_id: &str, timeout_secs: u64) {
        let m = PluginManifest {
            id: "0194f2a8-7c3e-7b12-8a4f-9c2d1e5b6a01".to_string(),
            author: "sankuchuari".to_string(),
            name: "demo".to_string(),
            version: "1.0.0".to_string(),
            api_version: "^2.0".to_string(),
            build_uuid: None,
            requires_plugins: vec![],
            ingest_types: vec!["moment".to_string()],
            permissions: vec![],
            allowed_domains: vec![],
            sha256: None,
            tasks: vec![PluginTaskSpec {
                task_id: task_id.to_string(),
                kind: "interval".to_string(),
                interval_secs: 60,
                timeout_secs,
                enabled: true,
            }],
            config_schema: None,
        };
        rt.register_manifest(&m, "demo");
    }

    #[tokio::test]
    async fn scheduler_enforces_per_plugin_mutex_and_backoff_and_timeout() {
        let rt = PluginRuntime::default();
        register_sample_task(&rt, "demo:sync", 5);

        let in_flight = Arc::new(AtomicUsize::new(0));
        let max_conc = Arc::new(AtomicUsize::new(0));
        let exec = Arc::new(MockExecutor {
            delay_ms: 80,
            fail: false,
            in_flight: in_flight.clone(),
            max_concurrent: max_conc.clone(),
        });
        let sched = Arc::new(PluginScheduler::new(rt.clone(), exec));

        let s1 = sched.clone();
        let s2 = sched.clone();
        let (r1, r2) = tokio::join!(
            s1.trigger_task("demo:sync", false),
            s2.trigger_task("demo:sync", false)
        );
        assert_eq!(r1.unwrap().status, TaskRunStatus::Succeeded);
        assert_eq!(r2.unwrap().status, TaskRunStatus::Succeeded);
        assert_eq!(max_conc.load(Ordering::SeqCst), 1);

        // 验证失败指数退避
        let fail_sched = PluginScheduler::new(
            rt.clone(),
            Arc::new(MockExecutor {
                delay_ms: 0,
                fail: true,
                in_flight: Arc::new(AtomicUsize::new(0)),
                max_concurrent: Arc::new(AtomicUsize::new(0)),
            }),
        );
        let f1 = fail_sched.trigger_task("demo:sync", false).await.unwrap();
        assert_eq!(f1.status, TaskRunStatus::Failed);
        assert_eq!(f1.consecutive_failures, 1);
        assert!(f1.next_retry_at.is_some());
        assert_eq!(compute_backoff_secs(1), 30);
        assert_eq!(compute_backoff_secs(2), 60);
        assert_eq!(compute_backoff_secs(10), 3600);

        // 验证超时中止
        let rt_timeout = PluginRuntime::default();
        register_sample_task(&rt_timeout, "demo:slow", 1);
        let slow_sched = PluginScheduler::new(
            rt_timeout,
            Arc::new(MockExecutor {
                delay_ms: 1500,
                fail: false,
                in_flight: Arc::new(AtomicUsize::new(0)),
                max_concurrent: Arc::new(AtomicUsize::new(0)),
            }),
        );
        let t_res = slow_sched.trigger_task("demo:slow", false).await.unwrap();
        assert_eq!(t_res.status, TaskRunStatus::TimedOut);
    }
}
