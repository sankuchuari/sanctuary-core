//! # Sanctuary Core
//!
//! 基于 Rust（`axum` + `tokio` + `sqlx`）构建的自托管个人空间与博客引擎。
//!
//! ## 模块目录结构
//!
//! 源码按业务职责划分为 7 个公开功能目录，并在根 crate 保留扁平重导出以兼容外部调用：
//! - [`core`]（[`config`]、[`auth`]、[`logger`]、[`paths`]、[`protocol`]）：配置加载、鉴权、日志落盘、跨平台目录解析与控制协议；
//! - [`storage`]（[`db`]、[`content_db`]）：双 SQLite 数据库（用户/留言板 + 说说/日志/相册/评论/提问箱）；
//! - [`net`]（[`ddos`]、[`net_probe`]）：分片限流防护与 IPv4/IPv6 公网连通性探测；
//! - [`media`]（[`live`]、[`live_ingest`]、`music`、[`link_preview`]）：OBS RTMP/SRT 直播推流、WebRTC/LL-HLS/FLV 播放、可选音乐曲库与外链预览；
//! - [`sync`]（`x_sync`、`qzone_sync`）：可选的 X 与 QQ 空间内容同步；
//! - [`web`]（[`page`]、[`style_pack`]、[`minify`]）：服务端渲染页面、可迁移 `.style` 样式组件包与轻量压缩；
//! - [`app`]（[`gui`]）：原生 Material 3 服务端管理界面；
//! - `routes`（内部路由子模块）：按认证、内容、直播、媒体代理、静态资源/SEO 与实时同步通道拆分维护。

pub mod app;
pub mod core;
pub mod media;
pub mod net;
pub mod plugin;
mod routes;
pub mod storage;
pub mod sync;
pub mod web;

#[cfg(feature = "gui")]
pub use app::gui;
pub use app::{cli, setup_wizard};
pub use core::{auth, config, logger, paths, protocol};
pub use media::live::ingest as live_ingest;
#[cfg(feature = "music")]
pub use media::music;
pub use media::{link_preview, live};
pub use net::{ddos, net_probe};
pub use storage::{backup, content_db, db};
pub use sync::qzone_sync;
#[cfg(feature = "sync")]
pub use sync::x_sync;
pub use web::{minify, page, style_pack};

pub(crate) use routes::media_assets::is_safe_public_url;
pub use routes::media_assets::{
    is_allowed_ext_img_host, is_allowed_ext_img_url, is_disallowed_ip, sniff_image_ext,
};
pub(crate) use routes::seo_static::serve_static_file_with_cache;
pub use routes::seo_static::{format_lastmod, is_safe_path_segment, parse_byte_range, xml_escape};
#[cfg(feature = "music")]
pub(crate) use routes::verify_web_owner;
pub use routes::{build_router, format_hhmmss};

use config::{OWNER_SOURCE_DIR, USER_SOURCE_DIR};
use live::LiveHub;
use sqlx::SqlitePool;
use std::time::Duration;
use tokio::{fs, net::TcpListener};

/// 整个 Web 服务共享的全局应用状态。
#[derive(Clone)]
pub struct AppState {
    /// 账号、会话与留言板数据库写连接池（`sanctuary.db`，单连接串行写）。
    pub pool: SqlitePool,
    /// 账号、会话与留言板数据库只读连接池（`sanctuary.db`，多连接并发读）。
    pub read_pool: SqlitePool,
    /// 说说、日志、相册、评论、点赞与提问箱数据库写连接池（`zone_content.db`，单连接串行写）。
    pub content_pool: SqlitePool,
    /// 说说、日志、相册、评论、点赞与提问箱数据库只读连接池（`zone_content.db`，多连接并发读）。
    pub content_read_pool: SqlitePool,
    /// 直播状态与二进制分片广播中心。
    pub live: LiveHub,
    /// 插件运行时注册表树、事务调度表、数据输入权限表与独立配置存储。
    pub plugins: plugin::PluginRuntime,
    /// 三权分立数据注册表（`TableRegistry` / `QueryRegistry` / `ActionRegistry`）。
    pub data_registry: storage::data_registry::DataRegistry,
}

/// 等待共享停机信号变为 `true`（或发送端关闭）。
async fn wait_for_shutdown_flag(mut rx: tokio::sync::watch::Receiver<bool>) {
    while !*rx.borrow_and_update() {
        if rx.changed().await.is_err() {
            break;
        }
    }
}

/// 使用统一优雅停机信号运行单个 HTTP `axum::serve` 监听器，停机后最多等待 10 秒排空在途连接。
async fn serve_http_graceful(
    listener: TcpListener,
    app: axum::Router,
    shutdown_rx: tokio::sync::watch::Receiver<bool>,
    label: &str,
) -> std::io::Result<()> {
    let drain_rx = shutdown_rx.clone();
    let server = std::future::IntoFuture::into_future(
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .with_graceful_shutdown(wait_for_shutdown_flag(shutdown_rx)),
    );
    tokio::pin!(server);
    tokio::select! {
        res = &mut server => res,
        _ = wait_for_shutdown_flag(drain_rx) => {
            match tokio::time::timeout(Duration::from_secs(10), &mut server).await {
                Ok(res) => res,
                Err(_) => {
                    logger::warn(format!("[main] {} 优雅停机排空超时（10s），强制结束剩余连接", label));
                    Ok(())
                }
            }
        }
    }
}

/// 使用统一优雅停机信号运行单个 HTTPS `axum_server` 监听器（排空上限 10 秒）。
async fn serve_https_graceful(
    std_listener: std::net::TcpListener,
    tls_cfg: axum_server::tls_rustls::RustlsConfig,
    app: axum::Router,
    shutdown_rx: tokio::sync::watch::Receiver<bool>,
) -> std::io::Result<()> {
    let server = axum_server::from_tcp_rustls(std_listener, tls_cfg)?;
    let handle = axum_server::Handle::new();
    let watcher_handle = handle.clone();
    let watcher = tokio::spawn(async move {
        wait_for_shutdown_flag(shutdown_rx).await;
        watcher_handle.graceful_shutdown(Some(Duration::from_secs(10)));
    });
    let res = server
        .handle(handle)
        .serve(app.into_make_service_with_connect_info::<std::net::SocketAddr>())
        .await;
    watcher.abort();
    res
}

async fn serve_http_or_https(
    app: axum::Router,
    shutdown_tx: tokio::sync::watch::Sender<bool>,
    shutdown_rx: tokio::sync::watch::Receiver<bool>,
) {
    let port = config::server_port();
    let use_v6 = config::enable_ipv6();
    let v6_addr = format!("[::]:{}", port);
    let v4_addr = config::bind_addr();

    let tls_config: Option<axum_server::tls_rustls::RustlsConfig> = match config::tls_paths() {
        Some((cert_path, key_path)) => {
            if !cert_path.exists() || !key_path.exists() {
                logger::error(format!(
                    "[TLS] 证书或私钥文件不存在: cert={:?}, key={:?}，回退为 HTTP 模式",
                    cert_path, key_path
                ));
                None
            } else {
                match axum_server::tls_rustls::RustlsConfig::from_pem_file(&cert_path, &key_path)
                    .await
                {
                    Ok(c) => {
                        logger::info(format!("[TLS] 已加载 rustls 证书: cert={:?}", cert_path));
                        Some(c)
                    }
                    Err(e) => {
                        logger::error(format!(
                            "[TLS] 加载 rustls 证书失败: {}，回退为 HTTP 模式",
                            e
                        ));
                        None
                    }
                }
            }
        }
        None => None,
    };

    if let Some(tls_cfg) = tls_config {
        if !use_v6 {
            let v4_std = match std::net::TcpListener::bind(&v4_addr) {
                Ok(l) => l,
                Err(e) => {
                    logger::tagged_exception("main", format!("HTTPS 绑定 {} 失败: {}", v4_addr, e));
                    return;
                }
            };
            logger::tagged_info(
                "main",
                format!(
                    "Sanctuary Core HTTPS listening on https://{} (IPv4 only)",
                    v4_addr
                ),
            );
            if let Err(e) = serve_https_graceful(v4_std, tls_cfg, app, shutdown_rx).await {
                logger::tagged_exception("main", format!("HTTPS 服务异常退出: {}", e));
            }
            return;
        }
        match std::net::TcpListener::bind(&v6_addr) {
            Ok(v6_std) => {
                logger::tagged_info(
                    "main",
                    format!(
                        "Sanctuary Core HTTPS listening on https://[::1]:{} (IPv6)",
                        port
                    ),
                );
                match std::net::TcpListener::bind(&v4_addr) {
                    Ok(v4_std) => {
                        logger::tagged_info(
                            "main",
                            format!(
                                "Sanctuary Core HTTPS listening on https://{} (IPv4)",
                                v4_addr
                            ),
                        );
                        let tx_v6 = shutdown_tx.clone();
                        let tx_v4 = shutdown_tx.clone();
                        let rx_v6 = shutdown_rx.clone();
                        let rx_v4 = shutdown_rx.clone();
                        let app_v4 = app.clone();
                        let tls_cfg_v6 = tls_cfg.clone();
                        let v6_fut = async move {
                            if let Err(e) =
                                serve_https_graceful(v6_std, tls_cfg_v6, app, rx_v6).await
                            {
                                logger::tagged_exception(
                                    "main",
                                    format!("IPv6 HTTPS 服务异常退出: {}", e),
                                );
                                let _ = tx_v6.send(true);
                            }
                        };
                        let v4_fut = async move {
                            if let Err(e) =
                                serve_https_graceful(v4_std, tls_cfg, app_v4, rx_v4).await
                            {
                                logger::tagged_exception(
                                    "main",
                                    format!("IPv4 HTTPS 服务异常退出: {}", e),
                                );
                                let _ = tx_v4.send(true);
                            }
                        };
                        tokio::join!(v6_fut, v4_fut);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                        logger::tagged_info(
                            "main",
                            format!(
                                "Sanctuary Core HTTPS dual-stack listening on https://{} (IPv4 + IPv6)",
                                v6_addr
                            ),
                        );
                        if let Err(e) =
                            serve_https_graceful(v6_std, tls_cfg, app, shutdown_rx).await
                        {
                            logger::tagged_exception(
                                "main",
                                format!("HTTPS 双栈服务异常退出: {}", e),
                            );
                        }
                    }
                    Err(e) => {
                        logger::warn(format!(
                            "[main] IPv4 HTTPS 绑定失败 ({}), 仅使用 IPv6: {}",
                            e, v6_addr
                        ));
                        if let Err(e) =
                            serve_https_graceful(v6_std, tls_cfg, app, shutdown_rx).await
                        {
                            logger::tagged_exception(
                                "main",
                                format!("IPv6 HTTPS 服务异常退出: {}", e),
                            );
                        }
                    }
                }
            }
            Err(e) => {
                logger::warn(format!(
                    "[main] IPv6 HTTPS 绑定不可用 ({}), 回退到 IPv4: {}",
                    e, v4_addr
                ));
                let v4_std = match std::net::TcpListener::bind(&v4_addr) {
                    Ok(l) => l,
                    Err(bind_err) => {
                        logger::tagged_exception(
                            "main",
                            format!("HTTPS 绑定 {} 失败: {}", v4_addr, bind_err),
                        );
                        return;
                    }
                };
                logger::tagged_info(
                    "main",
                    format!("Sanctuary Core HTTPS listening on https://{}", v4_addr),
                );
                if let Err(e) = serve_https_graceful(v4_std, tls_cfg, app, shutdown_rx).await {
                    logger::tagged_exception("main", format!("HTTPS 服务异常退出: {}", e));
                }
            }
        }
        return;
    }

    if !use_v6 {
        let listener = match TcpListener::bind(&v4_addr).await {
            Ok(l) => l,
            Err(e) => {
                logger::tagged_exception("main", format!("HTTP 绑定 {} 失败: {}", v4_addr, e));
                return;
            }
        };
        logger::tagged_info(
            "main",
            format!("Sanctuary Core listening on http://{} (IPv4 only)", v4_addr),
        );
        if let Err(e) = serve_http_graceful(listener, app, shutdown_rx, "HTTP").await {
            logger::tagged_exception("main", format!("HTTP 服务异常退出: {}", e));
        }
        return;
    }

    match TcpListener::bind(&v6_addr).await {
        Ok(v6_listener) => {
            logger::tagged_info(
                "main",
                format!("Sanctuary Core listening on http://[::1]:{} (IPv6)", port),
            );
            match TcpListener::bind(&v4_addr).await {
                Ok(v4_listener) => {
                    logger::tagged_info(
                        "main",
                        format!("Sanctuary Core listening on http://{} (IPv4)", v4_addr),
                    );
                    let app_v4 = app.clone();
                    let tx_v6 = shutdown_tx.clone();
                    let tx_v4 = shutdown_tx.clone();
                    let rx_v6 = shutdown_rx.clone();
                    let rx_v4 = shutdown_rx.clone();
                    let v6_fut = async move {
                        if let Err(e) =
                            serve_http_graceful(v6_listener, app, rx_v6, "IPv6 HTTP").await
                        {
                            logger::tagged_exception(
                                "main",
                                format!("IPv6 HTTP 服务异常退出: {}", e),
                            );
                            let _ = tx_v6.send(true);
                        }
                    };
                    let v4_fut = async move {
                        if let Err(e) =
                            serve_http_graceful(v4_listener, app_v4, rx_v4, "IPv4 HTTP").await
                        {
                            logger::tagged_exception(
                                "main",
                                format!("IPv4 HTTP 服务异常退出: {}", e),
                            );
                            let _ = tx_v4.send(true);
                        }
                    };
                    tokio::join!(v6_fut, v4_fut);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                    logger::tagged_info(
                        "main",
                        format!(
                            "Sanctuary Core dual-stack listening on http://{} (IPv4 + IPv6)",
                            v6_addr
                        ),
                    );
                    if let Err(e) =
                        serve_http_graceful(v6_listener, app, shutdown_rx, "HTTP 双栈").await
                    {
                        logger::tagged_exception("main", format!("HTTP 双栈服务异常退出: {}", e));
                    }
                }
                Err(e) => {
                    logger::warn(format!(
                        "[main] IPv4 绑定失败 ({}), 仅使用 IPv6: {}",
                        e, v6_addr
                    ));
                    if let Err(e) =
                        serve_http_graceful(v6_listener, app, shutdown_rx, "IPv6 HTTP").await
                    {
                        logger::tagged_exception("main", format!("IPv6 HTTP 服务异常退出: {}", e));
                    }
                }
            }
        }
        Err(e) => {
            logger::warn(format!(
                "[main] IPv6 绑定不可用 ({}), 回退到 IPv4: {}",
                e, v4_addr
            ));
            let listener = match TcpListener::bind(&v4_addr).await {
                Ok(l) => l,
                Err(bind_err) => {
                    logger::tagged_exception(
                        "main",
                        format!("HTTP 绑定 {} 失败: {}", v4_addr, bind_err),
                    );
                    return;
                }
            };
            logger::tagged_info(
                "main",
                format!("Sanctuary Core listening on http://{}", v4_addr),
            );
            if let Err(e) = serve_http_graceful(listener, app, shutdown_rx, "HTTP").await {
                logger::tagged_exception("main", format!("HTTP 服务异常退出: {}", e));
            }
        }
    }
}

/// 启动 Sanctuary Core HTTP/HTTPS 服务与后台同步任务（持续运行直至外部终止）。
///
/// 初始化运行期目录、默认配置模板、SQLite 数据库、音乐目录及可选的 X / QQ 空间同步循环，
/// 并在配置了有效 TLS 证书时自动以 `rustls` 启用 HTTPS。
pub async fn run() {
    run_with_shutdown(std::future::pending()).await;
}

/// 启动 Sanctuary Core HTTP/HTTPS 服务并在 `shutdown` 触发后优雅排空在途请求、停止直播并关闭数据库连接池。
pub async fn run_with_shutdown<F>(shutdown: F)
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    run_with_shutdown_and_plugin_dirs(shutdown, Vec::new()).await;
}

/// 启动 Sanctuary Core HTTP/HTTPS 服务，并附加额外插件调试目录（来自 CLI `--plugin-dir`）。
pub async fn run_with_shutdown_and_plugin_dirs<F>(
    shutdown: F,
    extra_plugin_dirs: Vec<std::path::PathBuf>,
) where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let _ = tokio::join!(
        fs::create_dir_all(USER_SOURCE_DIR),
        fs::create_dir_all(OWNER_SOURCE_DIR),
    );
    config::ensure_default_config_files();
    let ntp_task = tokio::spawn(async {
        loop {
            routes::sync_standard_time_once().await;
            tokio::time::sleep(Duration::from_secs(config::ntp_sync_interval_secs())).await;
        }
    });

    let (_, _, user_pools_res, content_pools_res) = tokio::join!(
        routes::seo_static::generate_circular_favicon(),
        async {
            #[cfg(feature = "music")]
            if config::enable_music() {
                music::sync_music_list().await;
            }
        },
        db::try_init_db_pools(),
        content_db::try_init_content_db_pools(),
    );
    let user_pools = match user_pools_res {
        Ok(p) => p,
        Err(e) => {
            ntp_task.abort();
            logger::tagged_exception("DB", format!("初始化用户数据库失败，服务终止启动: {}", e));
            return;
        }
    };
    let content_pools = match content_pools_res {
        Ok(p) => p,
        Err(e) => {
            ntp_task.abort();
            user_pools.close().await;
            logger::tagged_exception("DB", format!("初始化内容数据库失败，服务终止启动: {}", e));
            return;
        }
    };
    let pool = user_pools.write.clone();
    let read_pool = user_pools.read.clone();
    let content_pool = content_pools.write.clone();
    let content_read_pool = content_pools.read.clone();

    db::ensure_owner_account(&pool).await;
    let all_users = db::list_all_users_basic(&read_pool).await;
    content_db::backfill_user_bindings(&content_pool, &all_users).await;

    if config::enable_sync() {
        sync::register_global_sync_pool(tokio::runtime::Handle::current(), content_pool.clone());
        sync::default_registry().spawn_all(content_pool.clone());
    }

    let backup_interval_hours = config::db_backup_interval_hours();
    let backup_task = if backup_interval_hours > 0 {
        let backup_user_pool = pool.clone();
        let backup_content_pool = content_pool.clone();
        Some(tokio::spawn(async move {
            let interval = Duration::from_secs(backup_interval_hours.saturating_mul(3600));
            let mut tick = tokio::time::interval(interval);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            tick.tick().await;
            loop {
                tick.tick().await;
                let keep = config::db_backup_keep_latest();
                let keep_opt = if keep == 0 { None } else { Some(keep) };
                let dest = backup::default_backup_dir();
                match backup::backup_all_databases(
                    &backup_user_pool,
                    &backup_content_pool,
                    &dest,
                    keep_opt,
                )
                .await
                {
                    Ok(rep) => logger::info(format!(
                        "[Backup] 定时热备份完成: {} ({} bytes, {} ms, 清理旧快照 {} 份)",
                        rep.snapshot_dir,
                        rep.total_bytes,
                        rep.elapsed_ms,
                        rep.pruned_snapshots.len()
                    )),
                    Err(e) => logger::error(format!("[Backup] 定时热备份失败: {}", e)),
                }
            }
        }))
    } else {
        None
    };

    let plugins = plugin::PluginRuntime::default();
    plugins.register_builtin_defaults();
    let mut plugin_roots = vec![std::path::PathBuf::from("plugins")];
    plugin_roots.extend(extra_plugin_dirs);
    let plugin_report = plugin::scan_and_load_plugin_dirs(
        &plugin_roots,
        env!("CARGO_PKG_VERSION"),
        plugin::NameConflictPolicy::Strict,
        &plugins,
    );
    if !plugin_report.loaded.is_empty() || !plugin_report.rejected.is_empty() {
        logger::info(format!(
            "[Plugin] 启动扫描完成：已加载 {} 个插件，隔离 {} 个异常插件",
            plugin_report.loaded.len(),
            plugin_report.rejected.len()
        ));
    }
    plugins.set_load_report(plugin_report);
    let data_registry = storage::data_registry::DataRegistry::new();
    if let Some(pack_dir) = web::style_pack::active_pack_dir() {
        let theme_key = web::style_pack::active_manifest().name.clone();
        match data_registry
            .load_theme_tables_json(&content_pool, pack_dir, &theme_key)
            .await
        {
            Ok(tables) if !tables.is_empty() => {
                logger::info(format!(
                    "[DataRegistry] 已为激活主题 '{}' 自动建表并注册 {} 张动态表",
                    theme_key,
                    tables.len()
                ));
            }
            Ok(_) => {}
            Err(e) => {
                logger::warn(format!(
                    "[DataRegistry] 加载激活主题 '{}' 的 data/tables.json 失败: {}",
                    theme_key, e
                ));
            }
        }
    }
    let state = AppState {
        pool: pool.clone(),
        read_pool: read_pool.clone(),
        content_pool: content_pool.clone(),
        content_read_pool: content_read_pool.clone(),
        live: live::new_live_hub(),
        plugins,
        data_registry,
    };
    let live_for_shutdown = state.live.clone();
    live_ingest::spawn_ingest_servers(state.live.clone());
    let net_probe_task = {
        let live_probe = state.live.clone();
        tokio::spawn(async move {
            let info = live_probe.refresh_server_public_net().await;
            logger::info(format!("[NetProbe] 服务端公网探测完成: {}", info.summary()));
            let mut tick = tokio::time::interval(Duration::from_secs(600));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            tick.tick().await;
            loop {
                tick.tick().await;
                let updated = live_probe.refresh_server_public_net().await;
                logger::info(format!(
                    "[NetProbe] 服务端公网定时刷新: {}",
                    updated.summary()
                ));
            }
        })
    };

    let app = routes::build_router(state);

    if config::owner_secret() == "owner-local-dev-secret" {
        logger::warn(
            "[Security] 检测到 owner_secret 仍为默认占位密钥，请尽快在 setting.json 中更换为高熵随机密钥",
        );
    }

    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let tx_bridge = shutdown_tx.clone();
    let live_bridge = live_for_shutdown.clone();
    let shutdown_bridge = tokio::spawn(async move {
        shutdown.await;
        let _ = tx_bridge.send(true);
        // 触发停机时立即停播，唤醒 /ws/live 与 /api/live/flv 长连接主动退出以便 HTTP 排空
        live_bridge.stop().await;
    });

    serve_http_or_https(app, shutdown_tx, shutdown_rx).await;

    shutdown_bridge.abort();
    ntp_task.abort();
    net_probe_task.abort();
    if let Some(t) = backup_task {
        t.abort();
    }
    live_for_shutdown.stop().await;
    tokio::join!(user_pools.close(), content_pools.close());
    logger::tagged_info("main", "Sanctuary Core 服务与数据库连接池已优雅关闭");
}

#[cfg(test)]
mod graceful_shutdown_tests {
    use super::*;

    #[tokio::test]
    async fn serve_http_graceful_exits_promptly_when_shutdown_signaled() {
        let Ok(listener) = TcpListener::bind("127.0.0.1:0").await else {
            return;
        };
        let app = axum::Router::new().route("/ping", axum::routing::get(|| async { "pong" }));
        let (tx, rx) = tokio::sync::watch::channel(false);
        let server_task =
            tokio::spawn(async move { serve_http_graceful(listener, app, rx, "test-http").await });
        let _ = tx.send(true);
        let res = tokio::time::timeout(Duration::from_secs(2), server_task)
            .await
            .expect("graceful shutdown should complete promptly")
            .expect("server task should not panic");
        assert!(res.is_ok());
    }
}
