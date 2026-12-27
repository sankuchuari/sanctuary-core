//! SQLite `VACUUM INTO` 在线热备份模块。
//!
//! 面向双 SQLite 数据库（`sanctuary.db` 与 `zone_content.db`）提供无需停机、
//! WAL 模式安全的一致性快照能力：
//! - 通过 SQLite 原生 `VACUUM INTO` 生成紧缩且事务一致的单文件副本（无需拷贝 `-wal`/`-shm`）；
//! - 先写入同目录 `.tmp.<uuid>` 临时文件并执行 `PRAGMA quick_check` 完整性校验，通过后再原子重命名；
//! - 支持按时间戳生成独立快照目录与 `manifest.json`，并可选按最新保留份数自动清理旧快照。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Connection, SqliteConnection, SqlitePool, sqlite::SqliteConnectOptions};
use std::{
    path::{Component, Path, PathBuf},
    sync::OnceLock,
    time::Instant,
};
use tokio::{fs, sync::Mutex};
use uuid::Uuid;

/// 默认用户/会话/留言板数据库快照文件名。
pub const USER_DB_FILENAME: &str = "sanctuary.db";
/// 默认内容库快照文件名。
pub const CONTENT_DB_FILENAME: &str = "zone_content.db";
/// 快照元数据清单文件名。
pub const MANIFEST_FILENAME: &str = "manifest.json";
/// 快照目录命名前缀。
const SNAPSHOT_DIR_PREFIX: &str = "backup-";

static BACKUP_MUTEX: OnceLock<Mutex<()>> = OnceLock::new();

fn backup_lock() -> &'static Mutex<()> {
    BACKUP_MUTEX.get_or_init(|| Mutex::new(()))
}

/// 单个 SQLite 数据库的备份结果元数据。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DbBackupFile {
    /// 逻辑数据库文件名（如 `sanctuary.db`、`zone_content.db`）。
    pub name: String,
    /// 生成的快照文件绝对或规范路径。
    pub path: String,
    /// 备份文件字节数。
    pub size_bytes: u64,
    /// 是否通过 `PRAGMA quick_check` 完整性校验。
    pub integrity_ok: bool,
    /// 本文件备份及校验耗时（毫秒）。
    pub elapsed_ms: u64,
}

/// 一次完整双库快照的执行报告（同时落盘为 `manifest.json`）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BackupSnapshotReport {
    /// 快照唯一目录名（如 `backup-20261226-234510`）。
    pub snapshot_id: String,
    /// 快照目录路径。
    pub snapshot_dir: String,
    /// 快照创建时间（RFC 3339 UTC）。
    pub created_at_utc: String,
    /// 快照创建时间（Unix 秒）。
    pub created_at_unix: i64,
    /// 本次包含的各数据库备份文件明细。
    pub files: Vec<DbBackupFile>,
    /// 本次快照所有数据库文件总字节数。
    pub total_bytes: u64,
    /// 本次快照总耗时（毫秒）。
    pub elapsed_ms: u64,
    /// 本次备份后依据保留策略自动清理掉的旧快照目录名列表。
    #[serde(default)]
    pub pruned_snapshots: Vec<String>,
}

/// 已有快照的轻量摘要信息（供列表查询接口使用）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BackupSnapshotSummary {
    /// 快照目录名。
    pub snapshot_id: String,
    /// 快照目录路径。
    pub snapshot_dir: String,
    /// 创建时间（RFC 3339 UTC，若存在 `manifest.json`）。
    pub created_at_utc: Option<String>,
    /// 创建时间（Unix 秒，若存在 `manifest.json`）。
    pub created_at_unix: Option<i64>,
    /// 数据库文件总字节数。
    pub total_bytes: u64,
    /// 目录内存在的 `.db` 文件名列表。
    pub files: Vec<String>,
}

/// 返回默认数据库热备份根目录（`<db_dir>/backups`）。
pub fn default_backup_dir() -> PathBuf {
    crate::paths::db_dir().join("backups")
}

/// 校验目标路径不包含空字符或非法父级穿越片段（用于安全限制备份输出位置）。
pub fn validate_backup_path(path: &Path) -> Result<(), String> {
    let raw = path
        .to_str()
        .ok_or_else(|| "备份路径包含非 UTF-8 字符，SQLite VACUUM INTO 不支持".to_string())?;
    if raw.trim().is_empty() {
        return Err("备份路径不能为空".to_string());
    }
    if raw.contains('\0') {
        return Err("备份路径包含非法空字符".to_string());
    }
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err("备份路径禁止包含父级目录穿越 (`..`)".to_string());
    }
    Ok(())
}

/// 以只读连接打开生成的 SQLite 备份文件并执行 `PRAGMA quick_check`。
async fn verify_sqlite_backup_file(path: &Path) -> Result<(), String> {
    let opts = SqliteConnectOptions::new()
        .filename(path)
        .read_only(true)
        .create_if_missing(false);
    let mut conn = SqliteConnection::connect_with(&opts)
        .await
        .map_err(|e| format!("打开备份文件校验失败 ({}): {}", path.display(), e))?;
    let rows: Vec<(String,)> = sqlx::query_as("PRAGMA quick_check;")
        .fetch_all(&mut conn)
        .await
        .map_err(|e| format!("执行 PRAGMA quick_check 失败 ({}): {}", path.display(), e))?;
    let _ = conn.close().await;

    if rows.len() == 1 && rows[0].0.eq_ignore_ascii_case("ok") {
        Ok(())
    } else {
        let detail = rows.into_iter().map(|r| r.0).collect::<Vec<_>>().join("; ");
        Err(format!(
            "备份文件完整性校验未通过 ({}): {}",
            path.display(),
            detail
        ))
    }
}

/// 使用 SQLite `VACUUM INTO` 对单个连接池执行在线一致性热备份。
///
/// 流程：
/// 1. 校验目标路径并创建父目录；
/// 2. 构造同目录唯一临时文件 `<dest>.tmp.<uuid>`（规避 `VACUUM INTO` 目标已存在报错）；
/// 3. 执行 `VACUUM INTO ?1` 生成紧缩且事务一致的副本；
/// 4. 只读打开临时文件执行 `PRAGMA quick_check`；
/// 5. 原子重命名至 `dest_path`（失败时自动清理临时文件）。
pub async fn backup_pool_vacuum_into(
    pool: &SqlitePool,
    db_name: &str,
    dest_path: &Path,
) -> Result<DbBackupFile, String> {
    validate_backup_path(dest_path)?;
    let file_name = dest_path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.trim().is_empty())
        .ok_or_else(|| format!("备份目标路径缺少有效文件名: {}", dest_path.display()))?;

    let parent = dest_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)
        .await
        .map_err(|e| format!("创建备份目录 {} 失败: {}", parent.display(), e))?;

    let started = Instant::now();
    let short_id = Uuid::new_v4().simple().to_string();
    let tmp_path = parent.join(format!("{}.tmp.{}", file_name, &short_id[..12]));
    let tmp_str = tmp_path
        .to_str()
        .ok_or_else(|| "临时备份路径包含非 UTF-8 字符".to_string())?
        .to_string();

    if let Err(e) = sqlx::query("VACUUM INTO ?1")
        .bind(&tmp_str)
        .execute(pool)
        .await
    {
        let _ = fs::remove_file(&tmp_path).await;
        return Err(format!("执行 VACUUM INTO 备份 {} 失败: {}", db_name, e));
    }

    if let Err(e) = verify_sqlite_backup_file(&tmp_path).await {
        let _ = fs::remove_file(&tmp_path).await;
        return Err(e);
    }

    let size_bytes = fs::metadata(&tmp_path)
        .await
        .map(|m| m.len())
        .map_err(|e| {
            let tmp = tmp_path.clone();
            tokio::spawn(async move {
                let _ = fs::remove_file(&tmp).await;
            });
            format!("读取备份文件元数据失败 ({}): {}", tmp_path.display(), e)
        })?;

    if fs::try_exists(dest_path).await.unwrap_or(false) {
        let _ = fs::remove_file(dest_path).await;
    }
    if let Err(e) = fs::rename(&tmp_path, dest_path).await {
        let _ = fs::remove_file(&tmp_path).await;
        return Err(format!(
            "提交备份文件 {} -> {} 失败: {}",
            tmp_path.display(),
            dest_path.display(),
            e
        ));
    }

    Ok(DbBackupFile {
        name: db_name.to_string(),
        path: dest_path.display().to_string(),
        size_bytes,
        integrity_ok: true,
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

/// 在 `backup_root` 下原子创建不冲突的时间戳快照目录。
async fn allocate_snapshot_dir(
    backup_root: &Path,
    now: DateTime<Utc>,
) -> Result<(String, PathBuf), String> {
    fs::create_dir_all(backup_root)
        .await
        .map_err(|e| format!("创建备份根目录 {} 失败: {}", backup_root.display(), e))?;

    let base_id = format!("{}{}", SNAPSHOT_DIR_PREFIX, now.format("%Y%m%d-%H%M%S"));
    for suffix in 0u32..1000 {
        let id = if suffix == 0 {
            base_id.clone()
        } else {
            format!("{}-{}", base_id, suffix)
        };
        let dir = backup_root.join(&id);
        match fs::create_dir(&dir).await {
            Ok(()) => return Ok((id, dir)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(format!("创建快照目录 {} 失败: {}", dir.display(), e));
            }
        }
    }
    Err(format!(
        "无法在 {} 下分配唯一快照目录（同名冲突过多）",
        backup_root.display()
    ))
}

/// 清理超出 `keep_latest` 数量的旧快照目录（仅清理 `backup-*` 前缀目录，永不删除 `protect_id`）。
async fn prune_old_snapshots(
    backup_root: &Path,
    keep_latest: usize,
    protect_id: &str,
) -> Vec<String> {
    if keep_latest == 0 {
        return Vec::new();
    }
    let mut entries = match fs::read_dir(backup_root).await {
        Ok(rd) => rd,
        Err(_) => return Vec::new(),
    };
    let mut snapshot_ids: Vec<String> = Vec::new();
    while let Ok(Some(entry)) = entries.next_entry().await {
        let Ok(ft) = entry.file_type().await else {
            continue;
        };
        if !ft.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(SNAPSHOT_DIR_PREFIX) {
            snapshot_ids.push(name);
        }
    }
    // `backup-YYYYMMDD-HHMMSS` 字典序即时间序，降序排列保留最新 N 份
    snapshot_ids.sort_by(|a, b| b.cmp(a));
    if snapshot_ids.len() <= keep_latest {
        return Vec::new();
    }
    let mut pruned = Vec::new();
    for old_id in snapshot_ids.into_iter().skip(keep_latest) {
        if old_id == protect_id {
            continue;
        }
        if fs::remove_dir_all(backup_root.join(&old_id)).await.is_ok() {
            pruned.push(old_id);
        }
    }
    pruned
}

/// 对双 SQLite 数据库（`sanctuary.db` + `zone_content.db`）执行一次完整的在线热备份快照。
///
/// - 串行持有进程级备份互斥锁，避免并发触发多个重型 `VACUUM INTO`；
/// - 任一数据库备份失败时自动回滚清理未完成的快照目录；
/// - 成功后写入 `manifest.json` 并按 `keep_latest` 清理过期快照。
pub async fn backup_all_databases(
    user_pool: &SqlitePool,
    content_pool: &SqlitePool,
    backup_root: &Path,
    keep_latest: Option<usize>,
) -> Result<BackupSnapshotReport, String> {
    validate_backup_path(backup_root)?;
    let _guard = backup_lock().lock().await;

    let started = Instant::now();
    let now = Utc::now();
    let (snapshot_id, snapshot_dir) = allocate_snapshot_dir(backup_root, now).await?;

    let user_dest = snapshot_dir.join(USER_DB_FILENAME);
    let content_dest = snapshot_dir.join(CONTENT_DB_FILENAME);

    let user_file = match backup_pool_vacuum_into(user_pool, USER_DB_FILENAME, &user_dest).await {
        Ok(f) => f,
        Err(e) => {
            let _ = fs::remove_dir_all(&snapshot_dir).await;
            return Err(e);
        }
    };

    let content_file =
        match backup_pool_vacuum_into(content_pool, CONTENT_DB_FILENAME, &content_dest).await {
            Ok(f) => f,
            Err(e) => {
                let _ = fs::remove_dir_all(&snapshot_dir).await;
                return Err(e);
            }
        };

    let total_bytes = user_file.size_bytes.saturating_add(content_file.size_bytes);
    let pruned_snapshots = match keep_latest {
        Some(n) if n > 0 => prune_old_snapshots(backup_root, n, &snapshot_id).await,
        _ => Vec::new(),
    };

    let report = BackupSnapshotReport {
        snapshot_id: snapshot_id.clone(),
        snapshot_dir: snapshot_dir.display().to_string(),
        created_at_utc: now.to_rfc3339(),
        created_at_unix: now.timestamp(),
        files: vec![user_file, content_file],
        total_bytes,
        elapsed_ms: started.elapsed().as_millis() as u64,
        pruned_snapshots,
    };

    // 写入 manifest.json（原子写临时文件再重命名）
    if let Ok(json_text) = serde_json::to_string_pretty(&report) {
        let manifest_tmp = snapshot_dir.join(format!("{}.tmp", MANIFEST_FILENAME));
        let manifest_path = snapshot_dir.join(MANIFEST_FILENAME);
        if fs::write(&manifest_tmp, format!("{}\n", json_text))
            .await
            .is_ok()
        {
            let _ = fs::rename(&manifest_tmp, &manifest_path).await;
        }
    }

    Ok(report)
}

/// 列出指定备份目录下已有的快照列表（按最新优先排序）。
pub async fn list_backup_snapshots(
    backup_root: &Path,
) -> Result<Vec<BackupSnapshotSummary>, String> {
    validate_backup_path(backup_root)?;
    if !fs::try_exists(backup_root).await.unwrap_or(false) {
        return Ok(Vec::new());
    }
    let mut rd = fs::read_dir(backup_root)
        .await
        .map_err(|e| format!("读取备份目录 {} 失败: {}", backup_root.display(), e))?;
    let mut summaries = Vec::new();
    while let Ok(Some(entry)) = rd.next_entry().await {
        let Ok(ft) = entry.file_type().await else {
            continue;
        };
        if !ft.is_dir() {
            continue;
        }
        let snapshot_id = entry.file_name().to_string_lossy().into_owned();
        if !snapshot_id.starts_with(SNAPSHOT_DIR_PREFIX) {
            continue;
        }
        let dir = entry.path();
        let manifest_path = dir.join(MANIFEST_FILENAME);
        if let Ok(raw) = fs::read_to_string(&manifest_path).await
            && let Ok(rep) = serde_json::from_str::<BackupSnapshotReport>(&raw)
        {
            summaries.push(BackupSnapshotSummary {
                snapshot_id,
                snapshot_dir: dir.display().to_string(),
                created_at_utc: Some(rep.created_at_utc),
                created_at_unix: Some(rep.created_at_unix),
                total_bytes: rep.total_bytes,
                files: rep.files.into_iter().map(|f| f.name).collect(),
            });
            continue;
        }

        // 无 manifest.json 时回退扫描目录内 .db 文件
        let mut files = Vec::new();
        let mut total_bytes = 0u64;
        if let Ok(mut sub) = fs::read_dir(&dir).await {
            while let Ok(Some(f)) = sub.next_entry().await {
                let name = f.file_name().to_string_lossy().into_owned();
                if name.ends_with(".db") {
                    if let Ok(meta) = f.metadata().await {
                        total_bytes = total_bytes.saturating_add(meta.len());
                    }
                    files.push(name);
                }
            }
        }
        files.sort();
        summaries.push(BackupSnapshotSummary {
            snapshot_id,
            snapshot_dir: dir.display().to_string(),
            created_at_utc: None,
            created_at_unix: None,
            total_bytes,
            files,
        });
    }
    summaries.sort_by(|a, b| b.snapshot_id.cmp(&a.snapshot_id));
    Ok(summaries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::{SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
    use std::time::Duration;

    fn temp_test_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "sanctuary_backup_test_{}_{}",
            tag,
            Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    async fn open_wal_file_pool(path: &Path) -> SqlitePool {
        let opts = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .busy_timeout(Duration::from_secs(5));
        SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(opts)
            .await
            .expect("open wal sqlite pool")
    }

    #[test]
    fn validate_backup_path_rejects_empty_nul_and_traversal() {
        assert!(validate_backup_path(Path::new("")).is_err());
        assert!(validate_backup_path(Path::new("   ")).is_err());
        assert!(validate_backup_path(Path::new("../escape/a.db")).is_err());
        assert!(validate_backup_path(Path::new("/tmp/a/../b.db")).is_err());
        assert!(validate_backup_path(Path::new("bad\0path.db")).is_err());
        assert!(validate_backup_path(Path::new("/tmp/backups/sanctuary.db")).is_ok());
    }

    #[tokio::test]
    async fn vacuum_into_hot_backup_preserves_wal_writes_and_integrity() {
        let root = temp_test_dir("wal_hot");
        let user_db = root.join("sanctuary.db");
        let content_db = root.join("zone_content.db");
        let backup_root = root.join("backups");

        let user_pool = open_wal_file_pool(&user_db).await;
        let content_pool = open_wal_file_pool(&content_db).await;

        sqlx::query("CREATE TABLE users (id TEXT PRIMARY KEY, username TEXT NOT NULL);")
            .execute(&user_pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO users (id, username) VALUES ('u1', 'alice'), ('u2', 'bob');")
            .execute(&user_pool)
            .await
            .unwrap();

        sqlx::query("CREATE TABLE moments (id INTEGER PRIMARY KEY, body TEXT NOT NULL);")
            .execute(&content_pool)
            .await
            .unwrap();
        for i in 1..=25 {
            sqlx::query("INSERT INTO moments (id, body) VALUES (?1, ?2);")
                .bind(i)
                .bind(format!("wal-moment-{i}"))
                .execute(&content_pool)
                .await
                .unwrap();
        }

        // 在活跃 WAL 读/写连接不关闭的情况下直接热备份
        let report = backup_all_databases(&user_pool, &content_pool, &backup_root, Some(5))
            .await
            .expect("backup_all_databases should succeed");

        assert_eq!(report.files.len(), 2);
        assert!(
            report
                .files
                .iter()
                .all(|f| f.integrity_ok && f.size_bytes > 0)
        );
        assert!(report.total_bytes > 0);
        assert!(
            Path::new(&report.snapshot_dir)
                .join(MANIFEST_FILENAME)
                .is_file()
        );

        // 验证备份副本独立可读、通过 PRAGMA integrity_check 且包含全部 WAL 写入数据
        let backed_user_path = Path::new(&report.snapshot_dir).join(USER_DB_FILENAME);
        let backed_content_path = Path::new(&report.snapshot_dir).join(CONTENT_DB_FILENAME);

        let verify_user = open_wal_file_pool(&backed_user_path).await;
        let (check_u,): (String,) = sqlx::query_as("PRAGMA integrity_check;")
            .fetch_one(&verify_user)
            .await
            .unwrap();
        assert_eq!(check_u, "ok");
        let (user_count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM users;")
            .fetch_one(&verify_user)
            .await
            .unwrap();
        assert_eq!(user_count, 2);

        let verify_content = open_wal_file_pool(&backed_content_path).await;
        let (check_c,): (String,) = sqlx::query_as("PRAGMA integrity_check;")
            .fetch_one(&verify_content)
            .await
            .unwrap();
        assert_eq!(check_c, "ok");
        let (moment_count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM moments;")
            .fetch_one(&verify_content)
            .await
            .unwrap();
        assert_eq!(moment_count, 25);

        verify_user.close().await;
        verify_content.close().await;
        user_pool.close().await;
        content_pool.close().await;
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn retention_prunes_old_snapshots_and_lists_newest_first() {
        let root = temp_test_dir("retention");
        let user_pool = open_wal_file_pool(&root.join("u.db")).await;
        let content_pool = open_wal_file_pool(&root.join("c.db")).await;
        let backup_root = root.join("backups");

        sqlx::query("CREATE TABLE t (id INTEGER PRIMARY KEY); INSERT INTO t VALUES (1);")
            .execute(&user_pool)
            .await
            .unwrap();
        sqlx::query("CREATE TABLE t (id INTEGER PRIMARY KEY); INSERT INTO t VALUES (2);")
            .execute(&content_pool)
            .await
            .unwrap();

        // 预先放置两个较老的假快照目录与一个非快照目录（非 backup-* 目录不应被误删）
        std::fs::create_dir_all(backup_root.join("backup-20200101-000001")).unwrap();
        std::fs::create_dir_all(backup_root.join("backup-20200101-000002")).unwrap();
        std::fs::create_dir_all(backup_root.join("manual_keep")).unwrap();

        let report = backup_all_databases(&user_pool, &content_pool, &backup_root, Some(2))
            .await
            .expect("backup with retention");
        assert_eq!(report.pruned_snapshots, vec!["backup-20200101-000001"]);
        assert!(!backup_root.join("backup-20200101-000001").exists());
        assert!(backup_root.join("backup-20200101-000002").exists());
        assert!(backup_root.join("manual_keep").exists());

        let list = list_backup_snapshots(&backup_root)
            .await
            .expect("list snapshots");
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].snapshot_id, report.snapshot_id);
        assert_eq!(list[1].snapshot_id, "backup-20200101-000002");

        user_pool.close().await;
        content_pool.close().await;
        let _ = std::fs::remove_dir_all(&root);
    }
}
