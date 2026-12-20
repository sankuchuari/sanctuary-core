//! 轻量级应用层反 DDoS 与速率限制中间件
//! - 按客户端真实 socket IP 做分桶滑窗限流（不盲信可伪造的 X-Forwarded-For）
//! - 区分认证接口（严格）、写入/上传接口（中等）、普通/静态资源（宽松突发）
//! - 连续超限自动触发短期封禁（429 + Retry-After）
//! - 限制内存表上限与全局并发数，避免自身被耗尽

use axum::{
    extract::{ConnectInfo, Request},
    http::{HeaderValue, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use std::{
    collections::{HashMap, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    net::{IpAddr, SocketAddr},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use crate::config;
use tokio::sync::Semaphore;

const MAX_TRACKED_IPS: usize = 20_000;
const SHARD_COUNT: usize = 64;
const MAX_TRACKED_IPS_PER_SHARD: usize = if MAX_TRACKED_IPS / SHARD_COUNT > 64 {
    MAX_TRACKED_IPS / SHARD_COUNT
} else {
    64
};

#[derive(Clone, Copy)]
enum BucketKind {
    Global,
    Auth,
    Write,
}

impl BucketKind {
    fn rule(self) -> (u32, Duration) {
        let (max_req, secs) = match self {
            BucketKind::Global => config::ddos_global_rule(),
            BucketKind::Auth => config::ddos_auth_rule(),
            BucketKind::Write => config::ddos_write_rule(),
        };
        (max_req, Duration::from_secs(secs))
    }
}

struct WindowEntry {
    count: u32,
    window_start: Instant,
    strikes: u8,
    banned_until: Option<Instant>,
    last_seen: Instant,
}

struct LimiterState {
    entries: HashMap<(IpAddr, u8), WindowEntry>,
    last_gc: Instant,
    max_entries: usize,
}

impl LimiterState {
    #[cfg(test)]
    fn new() -> Self {
        Self::with_capacity_limit(MAX_TRACKED_IPS)
    }

    fn with_capacity_limit(max_entries: usize) -> Self {
        Self {
            entries: HashMap::new(),
            last_gc: Instant::now(),
            max_entries: max_entries.max(1),
        }
    }

    fn gc(&mut self, now: Instant) {
        self.last_gc = now;
        self.entries.retain(|_, e| {
            if let Some(until) = e.banned_until {
                if now < until {
                    return true;
                }
            }
            now.duration_since(e.last_seen) < Duration::from_secs(120)
        });
        if self.entries.len() > self.max_entries {
            // 极端洪水下丢弃最旧一批，保证内存有界
            let mut keys: Vec<((IpAddr, u8), Instant)> = self
                .entries
                .iter()
                .map(|(k, v)| (*k, v.last_seen))
                .collect();
            keys.sort_by_key(|(_, ts)| *ts);
            let drop_n = self.entries.len().saturating_sub(self.max_entries / 2);
            for (k, _) in keys.into_iter().take(drop_n) {
                self.entries.remove(&k);
            }
        }
    }

    fn check(&mut self, ip: IpAddr, kind: BucketKind) -> Result<(), u64> {
        let (max_req, window) = kind.rule();
        self.check_with_rule(
            ip,
            kind,
            max_req,
            window,
            config::ddos_ban_strikes(),
            Duration::from_secs(config::ddos_ban_secs()),
        )
    }

    fn check_with_rule(
        &mut self,
        ip: IpAddr,
        kind: BucketKind,
        max_req: u32,
        window: Duration,
        ban_strikes: u8,
        ban_duration: Duration,
    ) -> Result<(), u64> {
        let now = Instant::now();
        if self.entries.len() >= self.max_entries
            || now.duration_since(self.last_gc) > Duration::from_secs(30)
        {
            self.gc(now);
        }

        let bucket_id = match kind {
            BucketKind::Global => 0,
            BucketKind::Auth => 1,
            BucketKind::Write => 2,
        };

        let entry = self
            .entries
            .entry((ip, bucket_id))
            .or_insert_with(|| WindowEntry {
                count: 0,
                window_start: now,
                strikes: 0,
                banned_until: None,
                last_seen: now,
            });
        entry.last_seen = now;

        if let Some(until) = entry.banned_until {
            if now < until {
                return Err(until.duration_since(now).as_secs().max(1));
            }
            entry.banned_until = None;
            entry.strikes = 0;
            entry.count = 0;
            entry.window_start = now;
        }

        if now.duration_since(entry.window_start) >= window {
            entry.window_start = now;
            entry.count = 0;
        }

        entry.count += 1;
        if entry.count > max_req {
            entry.strikes = entry.strikes.saturating_add(1);
            if entry.strikes >= ban_strikes {
                entry.banned_until = Some(now + ban_duration);
                return Err(ban_duration.as_secs());
            }
            let wait = window
                .saturating_sub(now.duration_since(entry.window_start))
                .as_secs()
                .max(1);
            return Err(wait);
        }
        Ok(())
    }
}

/// 按客户端 IP 哈希分片的并发限流器，避免高并发请求争抢同一把全局互斥锁。
struct ShardedLimiter {
    shards: Vec<Mutex<LimiterState>>,
}

impl ShardedLimiter {
    fn new() -> Self {
        let shards = (0..SHARD_COUNT)
            .map(|_| Mutex::new(LimiterState::with_capacity_limit(MAX_TRACKED_IPS_PER_SHARD)))
            .collect();
        Self { shards }
    }

    fn shard_index(&self, ip: IpAddr) -> usize {
        let mut hasher = DefaultHasher::new();
        ip.hash(&mut hasher);
        (hasher.finish() as usize) % self.shards.len()
    }

    fn check_request(&self, ip: IpAddr, strict_kind: Option<BucketKind>) -> Result<(), u64> {
        let idx = self.shard_index(ip);
        let mut guard = self.shards[idx]
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Err(wait) = guard.check(ip, BucketKind::Global) {
            Err(wait)
        } else if let Some(kind) = strict_kind {
            guard.check(ip, kind)
        } else {
            Ok(())
        }
    }

    #[cfg(test)]
    fn check_with_rule(
        &self,
        ip: IpAddr,
        kind: BucketKind,
        max_req: u32,
        window: Duration,
        ban_strikes: u8,
        ban_duration: Duration,
    ) -> Result<(), u64> {
        let idx = self.shard_index(ip);
        let mut guard = self.shards[idx]
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard.check_with_rule(ip, kind, max_req, window, ban_strikes, ban_duration)
    }
}

fn limiter() -> &'static ShardedLimiter {
    static LIMITER: OnceLock<ShardedLimiter> = OnceLock::new();
    LIMITER.get_or_init(ShardedLimiter::new)
}

fn concurrency_semaphore() -> &'static Semaphore {
    static SEM: OnceLock<Semaphore> = OnceLock::new();
    SEM.get_or_init(|| Semaphore::new(config::ddos_max_concurrent()))
}

fn classify_request(path: &str, method: &axum::http::Method) -> Option<BucketKind> {
    let p = path;
    if p == "/login" && method == axum::http::Method::POST {
        return Some(BucketKind::Auth);
    }
    if p == "/api/admin/auth"
        || p == "/api/auth/x"
        || p == "/api/check_username"
    {
        return Some(BucketKind::Auth);
    }
    if p == "/api/social_icon"
        || p == "/api/owner/upload_media"
        || p == "/api/owner/music/upload"
        || p == "/api/admin/files/upload"
        || (p == "/guestbook" && method == axum::http::Method::POST)
        || p.starts_with("/api/comments") && method == axum::http::Method::POST
    {
        return Some(BucketKind::Write);
    }
    None
}

fn too_many_requests(retry_after: u64) -> Response {
    let mut res = (
        StatusCode::TOO_MANY_REQUESTS,
        "请求过于频繁，请稍后再试",
    )
        .into_response();
    if let Ok(v) = HeaderValue::from_str(&retry_after.to_string()) {
        res.headers_mut().insert(header::RETRY_AFTER, v);
    }
    res
}

pub async fn anti_ddos_middleware(req: Request, next: Next) -> Response {
    if !config::ddos_enabled() {
        return next.run(req).await;
    }
    let path = req.uri().path().to_string();
    let method = req.method().clone();

    // 跳过 WebSocket 升级连接对并发信号量的长期占用（仍做 IP 限流）
    let is_ws = req
        .headers()
        .get(header::UPGRADE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.eq_ignore_ascii_case("websocket"))
        .unwrap_or(false);

    let client_ip = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ci| ci.0.ip());

    if let Some(ip) = client_ip {
        let check_res = limiter().check_request(ip, classify_request(&path, &method));
        if let Err(retry_after) = check_res {
            return too_many_requests(retry_after);
        }
    }

    if is_ws {
        return next.run(req).await;
    }

    let Ok(_permit) = concurrency_semaphore().try_acquire() else {
        let mut res = (
            StatusCode::SERVICE_UNAVAILABLE,
            "服务繁忙，请稍后重试",
        )
            .into_response();
        res.headers_mut()
            .insert(header::RETRY_AFTER, HeaderValue::from_static("2"));
        return res;
    };

    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Method;
    use std::net::{IpAddr, Ipv4Addr};

    #[test]
    fn classify_request_routes_to_expected_buckets() {
        assert!(matches!(
            classify_request("/login", &Method::POST),
            Some(BucketKind::Auth)
        ));
        assert!(classify_request("/login", &Method::GET).is_none());
        assert!(matches!(
            classify_request("/api/admin/auth", &Method::POST),
            Some(BucketKind::Auth)
        ));
        assert!(matches!(
            classify_request("/guestbook", &Method::POST),
            Some(BucketKind::Write)
        ));
        assert!(matches!(
            classify_request("/api/comments/add", &Method::POST),
            Some(BucketKind::Write)
        ));
        assert!(classify_request("/api/comments/list", &Method::GET).is_none());
        assert!(classify_request("/", &Method::GET).is_none());
    }

    #[test]
    fn limiter_enforces_quota_and_bans_after_strikes() {
        let mut state = LimiterState::new();
        let ip = IpAddr::V4(Ipv4Addr::new(198, 51, 100, 7));
        let other_ip = IpAddr::V4(Ipv4Addr::new(198, 51, 100, 8));
        let window = Duration::from_secs(60);
        let ban_strikes = 5u8;
        let ban_duration = Duration::from_secs(300);

        // Auth 桶允许 15 次/分钟
        for _ in 0..15 {
            assert!(
                state
                    .check_with_rule(ip, BucketKind::Auth, 15, window, ban_strikes, ban_duration)
                    .is_ok()
            );
        }
        // 前 4 次超限返回窗口等待时间（<= 60s）
        for _ in 0..(ban_strikes - 1) {
            let wait = state
                .check_with_rule(ip, BucketKind::Auth, 15, window, ban_strikes, ban_duration)
                .unwrap_err();
            assert!(wait >= 1 && wait <= 60);
        }
        // 第 5 次超限触发 300s 封禁
        let ban_secs = state
            .check_with_rule(ip, BucketKind::Auth, 15, window, ban_strikes, ban_duration)
            .unwrap_err();
        assert_eq!(ban_secs, ban_duration.as_secs());

        // 封禁期间继续请求仍返回错误，不影响其他 IP
        assert!(
            state
                .check_with_rule(ip, BucketKind::Auth, 15, window, ban_strikes, ban_duration)
                .is_err()
        );
        assert!(
            state
                .check_with_rule(other_ip, BucketKind::Auth, 15, window, ban_strikes, ban_duration)
                .is_ok()
        );
    }

    #[test]
    fn sharded_limiter_isolates_ips_across_concurrent_threads() {
        let limiter = std::sync::Arc::new(ShardedLimiter::new());
        let window = Duration::from_secs(60);
        let ban_duration = Duration::from_secs(300);

        let handles: Vec<_> = (1..=8u8)
            .map(|oct| {
                let lim = std::sync::Arc::clone(&limiter);
                std::thread::spawn(move || {
                    let ip = IpAddr::V4(Ipv4Addr::new(198, 51, 100, oct));
                    for _ in 0..5 {
                        assert!(lim
                            .check_with_rule(ip, BucketKind::Write, 5, window, 2, ban_duration)
                            .is_ok());
                    }
                    // 第 6 次触发窗口限流，第 7 次触发封禁
                    let first_err = lim
                        .check_with_rule(ip, BucketKind::Write, 5, window, 2, ban_duration)
                        .unwrap_err();
                    assert!(first_err >= 1 && first_err <= 60);
                    let ban_secs = lim
                        .check_with_rule(ip, BucketKind::Write, 5, window, 2, ban_duration)
                        .unwrap_err();
                    assert_eq!(ban_secs, ban_duration.as_secs());
                })
            })
            .collect();

        for h in handles {
            h.join().expect("并发限流测试线程异常退出");
        }
    }
}

