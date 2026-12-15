use sqlx::{sqlite::SqliteConnectOptions, FromRow, SqlitePool};
use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    str::FromStr,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

static COUNTER: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, FromRow)]
pub struct User {
    pub id: String,
    pub username: String,
    pub avatar_url: String,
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

/// 初始化 SQLite 连接池与数据表
pub async fn init_db() -> SqlitePool {
    let opts = SqliteConnectOptions::from_str("sqlite://sanctuary.db")
        .expect("无效的数据库路径")
        .create_if_missing(true);

    let pool = SqlitePool::connect_with(opts)
        .await
        .expect("连接 SQLite 数据库失败");

    sqlx::query("PRAGMA journal_mode=WAL;")
        .execute(&pool)
        .await
        .ok();
    sqlx::query("PRAGMA foreign_keys=ON;")
        .execute(&pool)
        .await
        .ok();

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS users (
            id TEXT PRIMARY KEY,
            username TEXT NOT NULL UNIQUE,
            password TEXT NOT NULL,
            avatar_url TEXT NOT NULL DEFAULT ''
        );
        "#,
    )
        .execute(&pool)
        .await
        .expect("创建 users 表失败");

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS sessions (
            token TEXT PRIMARY KEY,
            user_id TEXT NOT NULL,
            FOREIGN KEY(user_id) REFERENCES users(id)
        );
        "#,
    )
        .execute(&pool)
        .await
        .expect("创建 sessions 表失败");

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS guestbook (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            user_id TEXT NOT NULL,
            username TEXT NOT NULL,
            avatar_url TEXT NOT NULL DEFAULT '',
            content TEXT NOT NULL,
            is_pinned INTEGER NOT NULL DEFAULT 1,
            created_at INTEGER NOT NULL
        );
        "#,
    )
        .execute(&pool)
        .await
        .expect("创建 guestbook 表失败");

    pool
}

/// 生成 10 位数字 + 字母混合 UID
fn generate_uid() -> String {
    const CHARSET: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let mut seed = now_nanos() ^ COUNTER.fetch_add(1, Ordering::Relaxed).wrapping_mul(0x9E3779B97F4A7C15);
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

/// 密码加盐哈希（轻量零外部依赖实现）
fn hash_password(raw: &str) -> String {
    let mut hasher = DefaultHasher::new();
    "sanctuary_salt_v1".hash(&mut hasher);
    raw.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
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
    if password.len() < 6 {
        return Err("密码长度至少为 6 位");
    }
    if username_exists(pool, name).await {
        return Err("该用户名已被占用");
    }

    let uid = generate_uid();
    let pwd_hash = hash_password(password);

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
    let pwd_hash = hash_password(password);

    let row: Option<(String, String)> =
        sqlx::query_as("SELECT id, password FROM users WHERE username = ?1 LIMIT 1")
            .bind(name)
            .fetch_optional(pool)
            .await
            .unwrap_or(None);

    let Some((uid, stored_pwd)) = row else {
        return Err("用户不存在");
    };

    if stored_pwd != pwd_hash {
        return Err("密码错误");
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
        SELECT u.id, u.username, u.avatar_url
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
    if new_password.len() < 6 {
        return Err("新密码长度至少为 6 位");
    }

    let row: Option<(String,)> = sqlx::query_as("SELECT password FROM users WHERE id = ?1")
        .bind(uid)
        .fetch_optional(pool)
        .await
        .unwrap_or(None);

    let Some((stored_pwd,)) = row else {
        return Err("用户不存在");
    };

    if stored_pwd != hash_password(old_password) {
        return Err("原密码不正确");
    }

    sqlx::query("UPDATE users SET password = ?1 WHERE id = ?2")
        .bind(hash_password(new_password))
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

/// 启动时确保博主账号 `Sankuchuari` 存在；若不存在则自动创建并打印一次初始随机密码
pub async fn ensure_owner_account(pool: &SqlitePool) {
    const OWNER_USER: &str = "Sankuchuari";
    if username_exists(pool, OWNER_USER).await {
        return;
    }

    const CHARSET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789!@#$%";
    let mut seed = now_nanos() ^ COUNTER.fetch_add(1, Ordering::Relaxed).wrapping_mul(0x9E3779B97F4A7C15);
    let mut raw_pwd = String::with_capacity(12);
    for _ in 0..12 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        raw_pwd.push(CHARSET[(seed as usize) % CHARSET.len()] as char);
    }

    let uid = generate_uid();
    let pwd_hash = hash_password(&raw_pwd);
    let default_avatar = "/owner_source/avatar.jpg";

    if sqlx::query(
        "INSERT INTO users (id, username, password, avatar_url) VALUES (?1, ?2, ?3, ?4)",
    )
        .bind(&uid)
        .bind(OWNER_USER)
        .bind(&pwd_hash)
        .bind(default_avatar)
        .execute(pool)
        .await
        .is_ok()
    {
        println!("====================================================");
        println!("已自动创建博主账号: {}", OWNER_USER);
        println!("初始随机登录密码  : {}", raw_pwd);
        println!("请妥善保存，登录后可在个人资料页修改密码！");
        println!("====================================================");
    }
}