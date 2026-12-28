//! # 用户、会话与留言板数据库模块（`sanctuary.db`）
//!
//! 负责访客与博主账号注册/登录、PBKDF2-HMAC-SHA256 密码哈希校验、Cookie 会话管理、
//! X（Twitter）账号绑定与登录、用户禁言状态以及留言板持久化读写。

macro_rules! println {
    ($($arg:tt)*) => { $crate::logger::info(format!($($arg)*)) };
}

use sqlx::{
    FromRow, SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
};
use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

static COUNTER: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, FromRow)]
pub struct User {
    pub id: String,
    pub username: String,
    pub avatar_url: String,
    #[sqlx(default)]
    pub muted_until: i64,
    #[sqlx(default)]
    pub x_uid: String,
    #[sqlx(default)]
    pub x_handle: String,
}

#[allow(dead_code)]
#[derive(Debug, Clone, FromRow)]
pub struct GuestbookEntry {
    pub id: i64,
    pub username: String,
    pub avatar_url: String,
    pub content: String,
    pub is_pinned: i64,
    pub created_at: i64,
}

/// 根据宿主机 CPU 核心数计算 SQLite 连接池上限（兼顾并发读与 WAL 写锁）。
pub(crate) fn sqlite_pool_max_connections() -> u32 {
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    (cpus * 2).clamp(8, 32) as u32
}

static USER_MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations/user");

/// 在指定连接池上执行用户库版本化迁移（供测试与生产共用同一套脚本）。
pub async fn run_user_migrations(pool: &SqlitePool) -> Result<(), String> {
    USER_MIGRATOR
        .run(pool)
        .await
        .map_err(|e| format!("执行用户数据库迁移失败: {}", e))
}

async fn ensure_legacy_v1_user_columns(pool: &SqlitePool) {
    let cols: Vec<(i64, String, String, i64, Option<String>, i64)> =
        sqlx::query_as("PRAGMA table_info(users);")
            .fetch_all(pool)
            .await
            .unwrap_or_default();
    if cols.is_empty() {
        return;
    }
    let has = |name: &str| cols.iter().any(|c| c.1 == name);
    if !has("muted_until") {
        let _ = sqlx::query("ALTER TABLE users ADD COLUMN muted_until INTEGER NOT NULL DEFAULT 0")
            .execute(pool)
            .await;
    }
    if !has("x_uid") {
        let _ = sqlx::query("ALTER TABLE users ADD COLUMN x_uid TEXT NOT NULL DEFAULT ''")
            .execute(pool)
            .await;
    }
    if !has("x_handle") {
        let _ = sqlx::query("ALTER TABLE users ADD COLUMN x_handle TEXT NOT NULL DEFAULT ''")
            .execute(pool)
            .await;
    }
}

/// 在指定目录初始化 `sanctuary.db` 读写分离连接池对（`write` 串行单连接 + `read` 并发只读）。
pub async fn try_init_db_pools_in(
    db_dir: &std::path::Path,
) -> Result<crate::storage::DbPools, String> {
    tokio::fs::create_dir_all(db_dir)
        .await
        .map_err(|e| format!("创建数据库目录 {:?} 失败: {}", db_dir, e))?;
    let db_path = db_dir.join("sanctuary.db");
    let write_opts = SqliteConnectOptions::new()
        .filename(&db_path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .busy_timeout(Duration::from_secs(5))
        .foreign_keys(true);

    let write_pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(write_opts)
        .await
        .map_err(|e| format!("连接 SQLite 数据库 {:?} 失败: {}", db_path, e))?;

    ensure_legacy_v1_user_columns(&write_pool).await;
    crate::storage::backup_before_migration_if_needed(
        &write_pool,
        db_dir,
        "sanctuary.db",
        &USER_MIGRATOR,
    )
    .await?;
    run_user_migrations(&write_pool).await?;

    let read_opts = SqliteConnectOptions::new()
        .filename(&db_path)
        .read_only(true)
        .create_if_missing(false)
        .busy_timeout(Duration::from_secs(5))
        .foreign_keys(true);

    let read_pool = SqlitePoolOptions::new()
        .max_connections(sqlite_pool_max_connections())
        .connect_with(read_opts)
        .await
        .map_err(|e| format!("连接 SQLite 只读数据库 {:?} 失败: {}", db_path, e))?;

    Ok(crate::storage::DbPools {
        write: write_pool,
        read: read_pool,
    })
}

/// 初始化 `sanctuary.db` 读写分离连接池对（推荐主服务启动路径使用）。
pub async fn try_init_db_pools() -> Result<crate::storage::DbPools, String> {
    let db_dir = crate::paths::db_dir();
    try_init_db_pools_in(&db_dir).await
}

/// 在指定目录初始化 `sanctuary.db` SQLite 连接池与数据表（返回串行写连接池）。
pub async fn try_init_db_in(db_dir: &std::path::Path) -> Result<SqlitePool, String> {
    let pools = try_init_db_pools_in(db_dir).await?;
    pools.read.close().await;
    Ok(pools.write)
}

/// 初始化 `sanctuary.db` SQLite 连接池与数据表（返回 `Result`，推荐 CLI / 单池路径使用）。
pub async fn try_init_db() -> Result<SqlitePool, String> {
    let db_dir = crate::paths::db_dir();
    try_init_db_in(&db_dir).await
}

/// 初始化 SQLite 连接池与数据表（1.x 兼容封装；新调用请优先使用 [`try_init_db_pools`]）。
pub async fn init_db() -> SqlitePool {
    try_init_db().await.unwrap_or_else(|e| panic!("{}", e))
}

/// 生成 10 位数字 + 字母混合 UID
fn generate_uid() -> String {
    const CHARSET: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let mut seed = now_nanos()
        ^ COUNTER
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_mul(0x9E3779B97F4A7C15);
    let mut uid = String::with_capacity(10);
    for _ in 0..10 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let idx = (seed as usize) % CHARSET.len();
        uid.push(CHARSET[idx] as char);
    }
    uid
}

/// 生成会话 Token
fn generate_token(uid: &str) -> String {
    let mut hasher = DefaultHasher::new();
    uid.hash(&mut hasher);
    now_nanos().hash(&mut hasher);
    COUNTER.fetch_add(1, Ordering::Relaxed).hash(&mut hasher);
    format!("{:016x}{:016x}", hasher.finish(), now_nanos())
}

/// 旧版密码哈希（仅用于兼容老账号首次登录双验证，验证通过后自动升级为 PBKDF2）
fn legacy_hash_password(raw: &str) -> String {
    let mut hasher = DefaultHasher::new();
    "sanctuary_salt_v1".hash(&mut hasher);
    raw.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

fn hex_encode(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(&mut s, "{:02x}", b);
    }
    s
}

fn hex_decode(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let pair = std::str::from_utf8(&bytes[i..i + 2]).ok()?;
        let val = u8::from_str_radix(pair, 16).ok()?;
        out.push(val);
        i += 2;
    }
    Some(out)
}

/// 密码加盐哈希（标准 PBKDF2-HMAC-SHA256，120,000 次迭代，16 字节随机盐）
fn hash_password(raw: &str) -> String {
    use ring::rand::{SecureRandom, SystemRandom};
    use std::num::NonZeroU32;
    let rng = SystemRandom::new();
    let mut salt = [0u8; 16];
    rng.fill(&mut salt).expect("系统随机源不可用");
    let mut out = [0u8; 32];
    let iters = NonZeroU32::new(120_000).unwrap();
    ring::pbkdf2::derive(
        ring::pbkdf2::PBKDF2_HMAC_SHA256,
        iters,
        &salt,
        raw.as_bytes(),
        &mut out,
    );
    format!("pbkdf2${}${}", hex_encode(&salt), hex_encode(&out))
}

/// 校验密码（兼容旧版 SipHash），返回 (是否匹配, 是否需要升级为 PBKDF2)
fn verify_password(raw: &str, stored: &str) -> (bool, bool) {
    if let Some(rest) = stored.strip_prefix("pbkdf2$") {
        let Some((salt_hex, hash_hex)) = rest.split_once('$') else {
            return (false, false);
        };
        let (Some(salt), Some(expected)) = (hex_decode(salt_hex), hex_decode(hash_hex)) else {
            return (false, false);
        };
        let iters = std::num::NonZeroU32::new(120_000).unwrap();
        let ok = ring::pbkdf2::verify(
            ring::pbkdf2::PBKDF2_HMAC_SHA256,
            iters,
            &salt,
            raw.as_bytes(),
            &expected,
        )
        .is_ok();
        (ok, false)
    } else {
        let legacy = legacy_hash_password(raw);
        let ab = stored.as_bytes();
        let bb = legacy.as_bytes();
        if ab.len() != bb.len() {
            return (false, false);
        }
        let mut diff = 0u8;
        for (&x, &y) in ab.iter().zip(bb.iter()) {
            diff |= x ^ y;
        }
        let ok = diff == 0;
        (ok, ok)
    }
}

/// 将高耗时 PBKDF2 密码哈希卸载到 Tokio 阻塞线程池，避免阻塞异步工作线程。
async fn hash_password_async(raw: &str) -> String {
    let owned = raw.to_string();
    tokio::task::spawn_blocking(move || hash_password(&owned))
        .await
        .unwrap_or_else(|_| hash_password(raw))
}

/// 将高耗时 PBKDF2 密码校验卸载到 Tokio 阻塞线程池。
async fn verify_password_async(raw: &str, stored: &str) -> (bool, bool) {
    let raw_owned = raw.to_string();
    let stored_owned = stored.to_string();
    tokio::task::spawn_blocking(move || verify_password(&raw_owned, &stored_owned))
        .await
        .unwrap_or_else(|_| verify_password(raw, stored))
}

/// 后端强密码复杂度校验（与前端 checkPwdStrength 保持一致）
fn validate_password_strength(pwd: &str) -> Result<(), &'static str> {
    let chars: Vec<char> = pwd.chars().collect();
    if chars.len() < 8 {
        return Err("密码长度至少为 8 位");
    }
    let has_upper = chars.iter().any(|c| c.is_ascii_uppercase());
    let has_lower = chars.iter().any(|c| c.is_ascii_lowercase());
    let has_digit = chars.iter().any(|c| c.is_ascii_digit());
    let has_symbol = chars
        .iter()
        .any(|c| !c.is_ascii_alphanumeric() && !c.is_whitespace());
    if !(has_upper && has_lower && has_digit && has_symbol) {
        return Err("密码需同时包含大小写字母、数字和标点符号");
    }
    for w in chars.windows(3) {
        let (a, b, c) = (w[0], w[1], w[2]);
        if a.is_ascii_digit() && b.is_ascii_digit() && c.is_ascii_digit() {
            let (x, y, z) = (a as i32, b as i32, c as i32);
            if (y - x == 1 && z - y == 1) || (x - y == 1 && y - z == 1) {
                return Err("密码不能包含连续 3 位数字");
            }
        }
        if a.is_ascii_alphabetic() && b.is_ascii_alphabetic() && c.is_ascii_alphabetic() {
            let (x, y, z) = (
                a.to_ascii_lowercase() as i32,
                b.to_ascii_lowercase() as i32,
                c.to_ascii_lowercase() as i32,
            );
            if (y - x == 1 && z - y == 1) || (x - y == 1 && y - z == 1) {
                return Err("密码不能包含连续 3 个字母");
            }
        }
    }
    Ok(())
}

/// 校验博主登录密码复杂度（供安装向导与初始化命令复用）。
pub fn validate_owner_password(pwd: &str) -> Result<(), &'static str> {
    validate_password_strength(pwd)
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn now_nanos() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64
}

/// 检查用户名是否已存在
pub async fn username_exists(pool: &SqlitePool, username: &str) -> bool {
    let row: Option<(i64,)> = sqlx::query_as("SELECT 1 FROM users WHERE username = ?1 LIMIT 1")
        .bind(username.trim())
        .fetch_optional(pool)
        .await
        .unwrap_or(None);
    row.is_some()
}

/// 注册新访客账号，返回 (uid, session_token)
pub async fn register_user(
    pool: &SqlitePool,
    username: &str,
    password: &str,
) -> Result<(String, String), &'static str> {
    let name = username.trim();
    if name.len() < 2 || name.len() > 24 {
        return Err("用户名长度需在 2 到 24 个字符之间");
    }
    validate_password_strength(password)?;
    if username_exists(pool, name).await {
        return Err("该用户名已被占用");
    }

    let uid = generate_uid();
    let pwd_hash = hash_password_async(password).await;

    sqlx::query("INSERT INTO users (id, username, password, avatar_url) VALUES (?1, ?2, ?3, '')")
        .bind(&uid)
        .bind(name)
        .bind(&pwd_hash)
        .execute(pool)
        .await
        .map_err(|_| "注册失败，请稍后重试")?;

    let token = generate_token(&uid);
    sqlx::query("INSERT INTO sessions (token, user_id) VALUES (?1, ?2)")
        .bind(&token)
        .bind(&uid)
        .execute(pool)
        .await
        .map_err(|_| "创建登录会话失败")?;

    Ok((uid, token))
}

/// 访客登录验证，返回 (uid, session_token)
pub async fn login_user(
    pool: &SqlitePool,
    username: &str,
    password: &str,
) -> Result<(String, String), &'static str> {
    let name = username.trim();

    let row: Option<(String, String)> =
        sqlx::query_as("SELECT id, password FROM users WHERE username = ?1 LIMIT 1")
            .bind(name)
            .fetch_optional(pool)
            .await
            .unwrap_or(None);

    let Some((uid, stored_pwd)) = row else {
        return Err("用户不存在");
    };

    let (ok, needs_upgrade) = verify_password_async(password, &stored_pwd).await;
    if !ok {
        return Err("密码错误");
    }

    if needs_upgrade {
        let upgraded = hash_password_async(password).await;
        let _ = sqlx::query("UPDATE users SET password = ?1 WHERE id = ?2")
            .bind(&upgraded)
            .bind(&uid)
            .execute(pool)
            .await;
    }

    let token = generate_token(&uid);
    sqlx::query("INSERT INTO sessions (token, user_id) VALUES (?1, ?2)")
        .bind(&token)
        .bind(&uid)
        .execute(pool)
        .await
        .map_err(|_| "创建登录会话失败")?;

    Ok((uid, token))
}

/// 从请求 Cookie 中解析当前登录访客
pub async fn get_user_by_cookie(pool: &SqlitePool, cookie_header: Option<&str>) -> Option<User> {
    let raw = cookie_header?;
    let token = raw
        .split(';')
        .map(str::trim)
        .find_map(|pair| pair.strip_prefix("sanctuary_session="))?
        .trim();

    if token.is_empty() {
        return None;
    }

    sqlx::query_as::<_, User>(
        r#"
        SELECT u.id, u.username, u.avatar_url, COALESCE(u.muted_until, 0) AS muted_until, COALESCE(u.x_uid, '') AS x_uid, COALESCE(u.x_handle, '') AS x_handle
        FROM sessions s
        JOIN users u ON s.user_id = u.id
        WHERE s.token = ?1
        LIMIT 1
        "#,
    )
        .bind(token)
        .fetch_optional(pool)
        .await
        .unwrap_or(None)
}

/// 更新访客用户名（同步更新其历史留言展示名）
pub async fn update_username(
    pool: &SqlitePool,
    uid: &str,
    new_username: &str,
) -> Result<(), &'static str> {
    let name = new_username.trim();
    if name.len() < 2 || name.len() > 24 {
        return Err("用户名长度需在 2 到 24 个字符之间");
    }

    let current_name: Option<(String,)> =
        sqlx::query_as("SELECT username FROM users WHERE id = ?1")
            .bind(uid)
            .fetch_optional(pool)
            .await
            .map_err(|_| "查询用户失败")?;

    let old_name = match current_name {
        Some((u,)) => u,
        None => return Err("用户不存在"),
    };

    // 只有当用户输入了“不同于自己当前昵称”的新昵称时，才检查是否被其他人占用
    if name != old_name && username_exists(pool, name).await {
        return Err("该用户名已被占用");
    }

    sqlx::query("UPDATE users SET username = ?1 WHERE id = ?2")
        .bind(name)
        .bind(uid)
        .execute(pool)
        .await
        .map_err(|_| "修改用户名失败")?;

    sqlx::query("UPDATE guestbook SET username = ?1 WHERE user_id = ?2")
        .bind(name)
        .bind(uid)
        .execute(pool)
        .await
        .ok();

    Ok(())
}

/// 更新访客密码
pub async fn update_password(
    pool: &SqlitePool,
    uid: &str,
    old_password: &str,
    new_password: &str,
) -> Result<(), &'static str> {
    validate_password_strength(new_password)?;

    let row: Option<(String,)> = sqlx::query_as("SELECT password FROM users WHERE id = ?1")
        .bind(uid)
        .fetch_optional(pool)
        .await
        .unwrap_or(None);

    let Some((stored_pwd,)) = row else {
        return Err("用户不存在");
    };

    let (ok, _) = verify_password_async(old_password, &stored_pwd).await;
    if !ok {
        return Err("原密码不正确");
    }

    sqlx::query("UPDATE users SET password = ?1 WHERE id = ?2")
        .bind(hash_password_async(new_password).await)
        .bind(uid)
        .execute(pool)
        .await
        .map_err(|_| "修改密码失败")?;

    Ok(())
}

/// 更新访客头像路径（同步更新其历史留言头像）
pub async fn update_avatar(pool: &SqlitePool, uid: &str, avatar_url: &str) {
    sqlx::query("UPDATE users SET avatar_url = ?1 WHERE id = ?2")
        .bind(avatar_url)
        .bind(uid)
        .execute(pool)
        .await
        .ok();

    sqlx::query("UPDATE guestbook SET avatar_url = ?1 WHERE user_id = ?2")
        .bind(avatar_url)
        .bind(uid)
        .execute(pool)
        .await
        .ok();
}

/// 新增一条访客留言（默认允许上墙展示）
pub async fn add_guestbook_entry(
    pool: &SqlitePool,
    user_id: &str,
    username: &str,
    avatar_url: &str,
    content: &str,
) -> Result<(), &'static str> {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return Err("留言内容不能为空");
    }
    if trimmed.chars().count() > 300 {
        return Err("留言最多 300 字哦");
    }

    sqlx::query(
        "INSERT INTO guestbook (user_id, username, avatar_url, content, is_pinned, created_at)
         VALUES (?1, ?2, ?3, ?4, 1, ?5)",
    )
    .bind(user_id)
    .bind(username)
    .bind(avatar_url)
    .bind(trimmed)
    .bind(now_secs())
    .execute(pool)
    .await
    .map_err(|_| "保存留言失败")?;

    Ok(())
}

/// 按时间倒序读取全部留言（最多 100 条）
pub async fn list_guestbook_entries(pool: &SqlitePool) -> Vec<GuestbookEntry> {
    sqlx::query_as::<_, GuestbookEntry>(
        "SELECT id, username, avatar_url, content, is_pinned, created_at
         FROM guestbook
         ORDER BY id DESC
         LIMIT 100",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_default()
}

/// 创建或更新博主账号密码（供安装向导及 `--init-owner-password` 使用）。
pub async fn upsert_owner_password(
    pool: &SqlitePool,
    username: &str,
    raw_password: &str,
) -> Result<(), &'static str> {
    let name = username.trim();
    if name.chars().count() < 2 || name.chars().count() > 24 {
        return Err("博主用户名长度需在 2 到 24 个字符之间");
    }
    validate_password_strength(raw_password)?;
    let pwd_hash = hash_password_async(raw_password).await;

    let existing: Option<(String,)> =
        sqlx::query_as("SELECT id FROM users WHERE username = ?1 LIMIT 1")
            .bind(name)
            .fetch_optional(pool)
            .await
            .map_err(|_| "查询博主账号失败")?;

    if let Some((uid,)) = existing {
        sqlx::query("UPDATE users SET password = ?1 WHERE id = ?2")
            .bind(&pwd_hash)
            .bind(&uid)
            .execute(pool)
            .await
            .map_err(|_| "更新博主密码失败")?;
    } else {
        let uid = generate_uid();
        let default_avatar = "/owner_source/avatar.jpg";
        sqlx::query(
            "INSERT INTO users (id, username, password, avatar_url) VALUES (?1, ?2, ?3, ?4)",
        )
        .bind(&uid)
        .bind(name)
        .bind(&pwd_hash)
        .bind(default_avatar)
        .execute(pool)
        .await
        .map_err(|_| "创建博主账号失败")?;
    }
    Ok(())
}

/// 启动时确保博主账号存在；若不存在则优先使用 `SANCTUARY_INIT_OWNER_PASSWORD`，否则自动生成并打印一次初始随机密码。
pub async fn ensure_owner_account(pool: &SqlitePool) {
    let owner_user = crate::config::owner_username();
    if owner_user.is_empty() || username_exists(pool, owner_user).await {
        return;
    }

    if let Ok(init_pwd) = std::env::var("SANCTUARY_INIT_OWNER_PASSWORD") {
        let trimmed = init_pwd.trim();
        if !trimmed.is_empty() && validate_password_strength(trimmed).is_ok() {
            let uid = generate_uid();
            let pwd_hash = hash_password_async(trimmed).await;
            let default_avatar = "/owner_source/avatar.jpg";
            if sqlx::query(
                "INSERT INTO users (id, username, password, avatar_url) VALUES (?1, ?2, ?3, ?4)",
            )
            .bind(&uid)
            .bind(owner_user)
            .bind(&pwd_hash)
            .bind(default_avatar)
            .execute(pool)
            .await
            .is_ok()
            {
                println!("[DB] 已使用初始化密码创建博主账号: {}", owner_user);
                return;
            }
        }
    }

    const CHARSET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789!@#$%";
    let mut seed = now_nanos()
        ^ COUNTER
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_mul(0x9E3779B97F4A7C15);
    let mut raw_pwd = String::with_capacity(12);
    for _ in 0..12 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        raw_pwd.push(CHARSET[(seed as usize) % CHARSET.len()] as char);
    }

    let uid = generate_uid();
    let pwd_hash = hash_password_async(&raw_pwd).await;
    let default_avatar = "/owner_source/avatar.jpg";

    if sqlx::query("INSERT INTO users (id, username, password, avatar_url) VALUES (?1, ?2, ?3, ?4)")
        .bind(&uid)
        .bind(owner_user)
        .bind(&pwd_hash)
        .bind(default_avatar)
        .execute(pool)
        .await
        .is_ok()
    {
        println!("[DB] ====================================================");
        println!("[DB] 已自动创建博主账号: {}", owner_user);
        println!("[DB] 初始随机登录密码  : {}", raw_pwd);
        println!("[DB] 请妥善保存，登录后可在个人资料页修改密码！");
        println!("[DB] ====================================================");
    }
}

/// 读取全部用户的核心资料（id, username, avatar_url），用于启动时同步内容库绑定关系
pub async fn list_all_users_basic(pool: &SqlitePool) -> Vec<User> {
    sqlx::query_as::<_, User>(
        "SELECT id, username, avatar_url, COALESCE(muted_until, 0) AS muted_until FROM users",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_default()
}

pub async fn get_user_mute_until(pool: &SqlitePool, uid: &str) -> i64 {
    sqlx::query_as::<_, (i64,)>("SELECT COALESCE(muted_until, 0) FROM users WHERE id = ?1")
        .bind(uid)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
        .map(|r| r.0)
        .unwrap_or(0)
}

pub async fn set_user_mute_until(pool: &SqlitePool, uid: &str, until_ts: i64) {
    sqlx::query("UPDATE users SET muted_until = ?1 WHERE id = ?2")
        .bind(until_ts)
        .bind(uid)
        .execute(pool)
        .await
        .ok();
}

pub async fn count_recent_guestbook(pool: &SqlitePool, uid: &str, since_ts: i64) -> i64 {
    sqlx::query_as::<_, (i64,)>(
        "SELECT COUNT(*) FROM guestbook WHERE user_id = ?1 AND created_at >= ?2",
    )
    .bind(uid)
    .bind(since_ts)
    .fetch_one(pool)
    .await
    .map(|r| r.0)
    .unwrap_or(0)
}

pub async fn delete_recent_guestbook(pool: &SqlitePool, uid: &str, since_ts: i64) {
    sqlx::query("DELETE FROM guestbook WHERE user_id = ?1 AND created_at >= ?2")
        .bind(uid)
        .bind(since_ts)
        .execute(pool)
        .await
        .ok();
}
/// 通过 X 账号登录或自动注册，返回 (uid, session_token, is_new_user)
pub async fn login_or_register_with_x(
    pool: &SqlitePool,
    x_uid: &str,
    x_handle: &str,
    display_name: &str,
    avatar_url: &str,
) -> Result<(String, String, bool), &'static str> {
    let x_uid = x_uid.trim();
    let x_handle = x_handle.trim().trim_start_matches('@');
    if x_uid.is_empty() {
        return Err("无效的 X 账号标识");
    }

    let existing: Option<(String,)> =
        sqlx::query_as("SELECT id FROM users WHERE x_uid = ?1 LIMIT 1")
            .bind(x_uid)
            .fetch_optional(pool)
            .await
            .unwrap_or(None);

    if let Some((uid,)) = existing {
        if !x_handle.is_empty() {
            let _ = sqlx::query("UPDATE users SET x_handle = ?1 WHERE id = ?2")
                .bind(x_handle)
                .bind(&uid)
                .execute(pool)
                .await;
        }
        let token = generate_token(&uid);
        sqlx::query("INSERT INTO sessions (token, user_id) VALUES (?1, ?2)")
            .bind(&token)
            .bind(&uid)
            .execute(pool)
            .await
            .map_err(|_| "创建登录会话失败")?;
        return Ok((uid, token, false));
    }

    // 首次通过 X 登录，自动创建用户
    let base_raw = if !display_name.trim().is_empty() {
        display_name.trim()
    } else if !x_handle.is_empty() {
        x_handle
    } else {
        "X_User"
    };
    let mut base_name: String = base_raw.chars().take(20).collect();
    if base_name.chars().count() < 2 {
        base_name = format!("X_{}", base_name);
    }

    let mut final_name = base_name.clone();
    let mut suffix = 1u32;
    while username_exists(pool, &final_name).await {
        final_name = format!(
            "{}_{}",
            base_name.chars().take(16).collect::<String>(),
            suffix
        );
        suffix += 1;
    }

    let uid = generate_uid();
    let dummy_pwd = hash_password_async(&format!("x_oauth_{}_{}", x_uid, now_nanos())).await;
    sqlx::query(
        "INSERT INTO users (id, username, password, avatar_url, x_uid, x_handle) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )
    .bind(&uid)
    .bind(&final_name)
    .bind(&dummy_pwd)
    .bind(avatar_url.trim())
    .bind(x_uid)
    .bind(x_handle)
    .execute(pool)
    .await
    .map_err(|_| "创建 X 关联账户失败")?;

    let token = generate_token(&uid);
    sqlx::query("INSERT INTO sessions (token, user_id) VALUES (?1, ?2)")
        .bind(&token)
        .bind(&uid)
        .execute(pool)
        .await
        .map_err(|_| "创建登录会话失败")?;

    Ok((uid, token, true))
}

/// 为已登录用户绑定 X 账号
pub async fn bind_x_to_user(
    pool: &SqlitePool,
    uid: &str,
    x_uid: &str,
    x_handle: &str,
) -> Result<(), &'static str> {
    let x_uid = x_uid.trim();
    let x_handle = x_handle.trim().trim_start_matches('@');
    if x_uid.is_empty() {
        return Err("无效的 X 账号标识");
    }

    let occupied: Option<(String,)> =
        sqlx::query_as("SELECT id FROM users WHERE x_uid = ?1 AND id != ?2 LIMIT 1")
            .bind(x_uid)
            .bind(uid)
            .fetch_optional(pool)
            .await
            .unwrap_or(None);

    if occupied.is_some() {
        return Err("该 X 账号已绑定其他用户");
    }

    sqlx::query("UPDATE users SET x_uid = ?1, x_handle = ?2 WHERE id = ?3")
        .bind(x_uid)
        .bind(x_handle)
        .bind(uid)
        .execute(pool)
        .await
        .map_err(|_| "绑定失败，请稍后重试")?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_strength_validation_rules() {
        assert!(validate_password_strength("Ab1!").is_err());
        assert!(validate_password_strength("alllowercase1!").is_err());
        assert!(validate_password_strength("ALLUPPERCASE1!").is_err());
        assert!(validate_password_strength("NoDigitsHere!").is_err());
        assert!(validate_password_strength("NoSymbol1248").is_err());
        assert!(validate_password_strength("Abc9!xYz").is_err()); // 连续字母 abc
        assert!(validate_password_strength("S@nk123!Q").is_err()); // 连续数字 123
        assert!(validate_password_strength("S@nk987!Q").is_err()); // 连续递减数字 987
        assert!(validate_password_strength("S@nk749!Qz").is_ok());
    }

    #[test]
    fn pbkdf2_hash_and_verify_roundtrip() {
        let h1 = hash_password("S@nk749!Qz");
        let h2 = hash_password("S@nk749!Qz");
        assert!(h1.starts_with("pbkdf2$"));
        assert_ne!(h1, h2); // 随机盐不同

        assert_eq!(verify_password("S@nk749!Qz", &h1), (true, false));
        assert_eq!(verify_password("WrongPass9!", &h1), (false, false));
    }

    #[test]
    fn legacy_hash_flags_upgrade_on_success() {
        let legacy = legacy_hash_password("OldPass!9");
        assert_eq!(verify_password("OldPass!9", &legacy), (true, true));
        assert_eq!(verify_password("Wrong!9", &legacy), (false, false));
    }

    #[tokio::test]
    async fn pbkdf2_async_offload_roundtrip() {
        let hashed = hash_password_async("S@nk749!Qz").await;
        assert!(hashed.starts_with("pbkdf2$"));
        assert_eq!(
            verify_password_async("S@nk749!Qz", &hashed).await,
            (true, false)
        );
        assert_eq!(
            verify_password_async("WrongPass9!", &hashed).await,
            (false, false)
        );
    }

    #[tokio::test]
    async fn upsert_owner_password_creates_and_updates_owner() {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("in-memory sqlite");
        sqlx::query(
            "CREATE TABLE users (id TEXT PRIMARY KEY, username TEXT NOT NULL UNIQUE, password TEXT NOT NULL, avatar_url TEXT NOT NULL DEFAULT '')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("CREATE TABLE sessions (token TEXT PRIMARY KEY, user_id TEXT NOT NULL)")
            .execute(&pool)
            .await
            .unwrap();

        upsert_owner_password(&pool, "owner_test", "S@nk749!Qz")
            .await
            .expect("create owner");
        assert!(login_user(&pool, "owner_test", "S@nk749!Qz").await.is_ok());

        upsert_owner_password(&pool, "owner_test", "N@wPass82!K")
            .await
            .expect("update owner");
        assert!(login_user(&pool, "owner_test", "S@nk749!Qz").await.is_err());
        assert!(login_user(&pool, "owner_test", "N@wPass82!K").await.is_ok());
    }

    #[tokio::test]
    async fn try_init_db_in_returns_err_on_invalid_dir_and_ok_on_valid_dir() {
        let root = std::env::temp_dir().join(format!(
            "sanctuary-db-init-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let file_as_dir = root.join("not_a_dir");
        std::fs::write(&file_as_dir, b"occupied").unwrap();
        assert!(try_init_db_in(&file_as_dir).await.is_err());

        let valid_dir = root.join("db");
        let pool = try_init_db_in(&valid_dir)
            .await
            .expect("valid db_dir should initialize sanctuary.db");
        assert!(valid_dir.join("sanctuary.db").is_file());
        pool.close().await;
        let _ = std::fs::remove_dir_all(&root);
    }
}
