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
    /// 账号、会话与留言板数据库（`sanctuary.db`）。
    pub pool: SqlitePool,
    /// 说说、日志、相册、评论、点赞与提问箱数据库（`zone_content.db`）。
    pub content_pool: SqlitePool,
    /// 直播状态与二进制分片广播中心。
    pub live: LiveHub,
}

/// 启动 Sanctuary Core HTTP/HTTPS 服务与后台同步任务。
///
/// 初始化运行期目录、默认配置模板、SQLite 数据库、音乐目录及可选的 X / QQ 空间同步循环，
/// 并在配置了有效 TLS 证书时自动以 `rustls` 启用 HTTPS。
pub async fn run() {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let _ = tokio::join!(
        fs::create_dir_all(USER_SOURCE_DIR),
        fs::create_dir_all(OWNER_SOURCE_DIR),
    );
    config::ensure_default_config_files();
    tokio::spawn(async {
        loop {
            routes::sync_standard_time_once().await;
            tokio::time::sleep(Duration::from_secs(config::ntp_sync_interval_secs())).await;
        }
    });

    let (_, _, pool, content_pool) = tokio::join!(
        routes::seo_static::generate_circular_favicon(),
        async {
            #[cfg(feature = "music")]
            if config::enable_music() {
                music::sync_music_list().await;
            }
        },
        db::init_db(),
        content_db::init_content_db(),
    );
    db::ensure_owner_account(&pool).await;
    let all_users = db::list_all_users_basic(&pool).await;
    content_db::backfill_user_bindings(&content_pool, &all_users).await;

    if config::enable_sync() {
        sync::register_global_sync_pool(tokio::runtime::Handle::current(), content_pool.clone());
        sync::default_registry().spawn_all(content_pool.clone());
    }

    let backup_interval_hours = config::db_backup_interval_hours();
    if backup_interval_hours > 0 {
        let backup_user_pool = pool.clone();
        let backup_content_pool = content_pool.clone();
        tokio::spawn(async move {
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
        });
    }

    let state = AppState {
        pool,
        content_pool,
        live: live::new_live_hub(),
    };
    live_ingest::spawn_ingest_servers(state.live.clone());
    {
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
        });
    }

    let app = routes::build_router(state);

    if config::owner_secret() == "owner-local-dev-secret" {
        logger::warn(
            "[Security] 检测到 owner_secret 仍为默认占位密钥，请尽快在 setting.json 中更换为高熵随机密钥",
        );
    }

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
            if let Err(e) = axum_server::from_tcp_rustls(v4_std, tls_cfg)
                .serve(app.into_make_service_with_connect_info::<std::net::SocketAddr>())
                .await
            {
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
                        let v6_fut = axum_server::from_tcp_rustls(v6_std, tls_cfg.clone()).serve(
                            app.clone()
                                .into_make_service_with_connect_info::<std::net::SocketAddr>(),
                        );
                        let v4_fut = axum_server::from_tcp_rustls(v4_std, tls_cfg).serve(
                            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
                        );
                        tokio::select! {
                            r = v6_fut => {
                                if let Err(e) = r {
                                    logger::tagged_exception("main", format!("IPv6 HTTPS 服务异常退出: {}", e));
                                }
                            }
                            r = v4_fut => {
                                if let Err(e) = r {
                                    logger::tagged_exception("main", format!("IPv4 HTTPS 服务异常退出: {}", e));
                                }
                            }
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                        logger::tagged_info(
                            "main",
                            format!(
                                "Sanctuary Core HTTPS dual-stack listening on https://{} (IPv4 + IPv6)",
                                v6_addr
                            ),
                        );
                        if let Err(e) = axum_server::from_tcp_rustls(v6_std, tls_cfg)
                            .serve(
                                app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
                            )
                            .await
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
                        if let Err(e) = axum_server::from_tcp_rustls(v6_std, tls_cfg)
                            .serve(
                                app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
                            )
                            .await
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
                if let Err(e) = axum_server::from_tcp_rustls(v4_std, tls_cfg)
                    .serve(app.into_make_service_with_connect_info::<std::net::SocketAddr>())
                    .await
                {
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
        if let Err(e) = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        {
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
                    tokio::select! {
                        r = axum::serve(v6_listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>()) => {
                            if let Err(e) = r {
                                logger::tagged_exception("main", format!("IPv6 HTTP 服务异常退出: {}", e));
                            }
                        }
                        r = axum::serve(v4_listener, app_v4.into_make_service_with_connect_info::<std::net::SocketAddr>()) => {
                            if let Err(e) = r {
                                logger::tagged_exception("main", format!("IPv4 HTTP 服务异常退出: {}", e));
                            }
                        }
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                    logger::tagged_info(
                        "main",
                        format!(
                            "Sanctuary Core dual-stack listening on http://{} (IPv4 + IPv6)",
                            v6_addr
                        ),
                    );
                    if let Err(e) = axum::serve(
                        v6_listener,
                        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
                    )
                    .await
                    {
                        logger::tagged_exception("main", format!("HTTP 双栈服务异常退出: {}", e));
                    }
                }
                Err(e) => {
                    logger::warn(format!(
                        "[main] IPv4 绑定失败 ({}), 仅使用 IPv6: {}",
                        e, v6_addr
                    ));
                    if let Err(e) = axum::serve(
                        v6_listener,
                        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
                    )
                    .await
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
            if let Err(e) = axum::serve(
                listener,
                app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
            .await
            {
                logger::tagged_exception("main", format!("HTTP 服务异常退出: {}", e));
            }
        }
    }
}
