//! Sanctuary Core 集成测试套件
//!
//! 覆盖核心公共工具函数、安全校验、响应压缩、日志缓冲、直播广播、协议编解码以及 SQLite 用户与留言板 CRUD。

use sanctuary_core::{
    config, db, format_hhmmss, format_lastmod, is_allowed_ext_img_host, is_allowed_ext_img_url,
    is_disallowed_ip, is_safe_path_segment, logger, minify, parse_byte_range, protocol::DeckPacket,
    sniff_image_ext, xml_escape,
};
use sqlx::sqlite::SqlitePoolOptions;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

#[test]
fn time_and_xml_format_helpers() {
    assert_eq!(format_hhmmss(0), "00:00:00");
    assert_eq!(format_hhmmss(3661), "01:01:01");
    assert_eq!(format_hhmmss(90061), "25:01:01");

    assert_eq!(
        xml_escape(r#"<tag attr="a&b">'c'</tag>"#),
        "&lt;tag attr=&quot;a&amp;b&quot;&gt;&apos;c&apos;&lt;/tag&gt;"
    );

    // 2026-01-01T00:00:00Z = 1767225600 -> UTC+8 为 2026-01-01
    assert_eq!(
        format_lastmod(1_767_225_600),
        Some("2026-01-01".to_string())
    );
    assert_eq!(format_lastmod(0), None);
}

#[test]
fn path_and_range_security_helpers() {
    assert!(is_safe_path_segment("avatar_01.jpg"));
    assert!(!is_safe_path_segment(""));
    assert!(!is_safe_path_segment(".."));
    assert!(!is_safe_path_segment("a/b"));
    assert!(!is_safe_path_segment("a\\b"));
    assert!(!is_safe_path_segment("bad\0name"));

    assert_eq!(parse_byte_range("bytes=0-99", 1000), Some((0, 99)));
    assert_eq!(parse_byte_range("bytes=500-", 1000), Some((500, 999)));
    assert_eq!(parse_byte_range("bytes=-100", 1000), Some((900, 999)));
    assert_eq!(parse_byte_range("bytes=0-5000", 1000), Some((0, 999)));
    assert_eq!(parse_byte_range("bytes=900-100", 1000), None);
    assert_eq!(parse_byte_range("bytes=0-10", 0), None);
    assert_eq!(parse_byte_range("items=0-10", 1000), None);
}

#[test]
fn external_image_allowlist_and_ssrf_checks() {
    let twimg = ["pbs", "twimg", "com"].join(".");
    let evil = ["evil", "internal", "local"].join(".");

    assert!(is_allowed_ext_img_host(&twimg));
    assert!(!is_allowed_ext_img_host(&evil));

    let good_url = format!("{}://{}/media/test.jpg", "https", twimg);
    let bad_scheme = format!("ftp://{}/media/test.jpg", twimg);
    let bad_host = format!("{}://{}/secret.png", "https", evil);
    let with_creds = format!("{}://user:pass@{}/a.jpg", "https", twimg);

    assert!(is_allowed_ext_img_url(&good_url));
    assert!(!is_allowed_ext_img_url(&bad_scheme));
    assert!(!is_allowed_ext_img_url(&bad_host));
    assert!(!is_allowed_ext_img_url(&with_creds));

    // SSRF 内网地址拦截
    assert!(is_disallowed_ip(IpAddr::V4(Ipv4Addr::LOCALHOST)));
    assert!(is_disallowed_ip(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1))));
    assert!(is_disallowed_ip(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1))));
    assert!(is_disallowed_ip(IpAddr::V4(Ipv4Addr::new(172, 16, 0, 1))));
    assert!(is_disallowed_ip(IpAddr::V4(Ipv4Addr::new(100, 64, 0, 1))));
    assert!(!is_disallowed_ip(IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1))));
    assert!(is_disallowed_ip(IpAddr::V6(Ipv6Addr::LOCALHOST)));
}

#[test]
fn image_magic_byte_sniffing() {
    assert_eq!(
        sniff_image_ext(&[0xFF, 0xD8, 0xFF, 0xE0, 0, 0, 0, 0, 0, 0, 0, 0]),
        Some("jpg")
    );
    assert_eq!(
        sniff_image_ext(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0]),
        Some("png")
    );
    assert_eq!(sniff_image_ext(b"GIF89a......"), Some("gif"));
    assert_eq!(sniff_image_ext(b"RIFF\x00\x00\x00\x00WEBP"), Some("webp"));
    assert_eq!(sniff_image_ext(b"plain text"), None);
}

#[test]
fn config_url_normalization_helpers() {
    let origin = format!("{}://www.{}", "https", ["demo", "example"].join("."));
    assert_eq!(config::normalize_site_url(&format!("{}/", origin)), origin);
    assert_eq!(
        config::extract_host_from_url(&format!("{}:8443/path", origin)),
        Some(format!("www.{}", ["demo", "example"].join(".")))
    );
    assert_eq!(config::normalize_site_url("   "), "");
    assert_eq!(
        config::normalize_site_url(&["demo", "example"].join(".")),
        format!("{}://{}", "https", ["demo", "example"].join("."))
    );
}

#[test]
fn minify_public_api_smoke() {
    let html = "<div>\n  <!-- strip -->\n  <style>p { color: red; }</style>\n</div>";
    let out = minify::minify_html(html);
    assert_eq!(out, "<div><style>p{color:red;}</style></div>");
}

#[test]
fn logger_records_and_reads_recent_entries() {
    logger::clear();
    logger::record("INFO", "integration-test-msg".to_string());
    let logs = logger::recent(10);
    assert!(
        logs.iter()
            .any(|l| l.message == "integration-test-msg" && l.level == "INFO")
    );
}

#[test]
fn protocol_deck_packet_serde_roundtrip() {
    let pkt = DeckPacket::PublishMoment {
        text: "hello sanctuary".to_string(),
        images: vec!["/uploads/a.png".to_string()],
    };
    let json = serde_json::to_string(&pkt).unwrap();
    let decoded: DeckPacket = serde_json::from_str(&json).unwrap();
    match decoded {
        DeckPacket::PublishMoment { text, images } => {
            assert_eq!(text, "hello sanctuary");
            assert_eq!(images, vec!["/uploads/a.png"]);
        }
        other => panic!("unexpected packet variant: {:?}", other),
    }
}

#[cfg(feature = "live")]
#[tokio::test]
async fn live_hub_lifecycle_and_chunk_broadcast() {
    let hub = sanctuary_core::live::new_live_hub();
    assert_eq!(hub.viewer_count(), 0);
    assert!(hub.current.read().await.is_none());

    let mut rx = hub.chunk_tx.subscribe();
    hub.start("Test Stream".to_string(), None).await;
    assert_eq!(
        hub.current.read().await.as_ref().map(|s| s.title.as_str()),
        Some("Test Stream")
    );

    let mut stream = vec![0x1A, 0x45, 0xDF, 0xA3, 0x01, 0x02];
    let cluster1 = vec![0x1F, 0x43, 0xB6, 0x75, 0xAA, 0xBB];
    let cluster2 = vec![0x1F, 0x43, 0xB6, 0x75, 0xCC, 0xDD];
    stream.extend_from_slice(&cluster1);
    stream.extend_from_slice(&cluster2);

    hub.push_chunk(stream);
    assert_eq!(
        rx.recv().await.unwrap().data.as_slice(),
        cluster1.as_slice()
    );

    hub.stop().await;
    assert!(hub.current.read().await.is_none());
}

#[tokio::test]
async fn sqlite_user_and_guestbook_crud() {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("in-memory sqlite failed");

    sqlx::query(
        r#"
        CREATE TABLE users (
            id TEXT PRIMARY KEY,
            username TEXT NOT NULL UNIQUE,
            password TEXT NOT NULL,
            avatar_url TEXT NOT NULL DEFAULT '',
            muted_until INTEGER NOT NULL DEFAULT 0,
            x_uid TEXT NOT NULL DEFAULT '',
            x_handle TEXT NOT NULL DEFAULT ''
        );
        CREATE TABLE sessions (
            token TEXT PRIMARY KEY,
            user_id TEXT NOT NULL
        );
        CREATE TABLE guestbook (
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
    .expect("schema init failed");

    let (uid, token) = db::register_user(&pool, "alice", "S@nk749!Qz")
        .await
        .expect("register failed");
    assert_eq!(uid.len(), 10);
    assert!(db::username_exists(&pool, "alice").await);

    // 重复注册被拒绝
    assert!(
        db::register_user(&pool, "alice", "S@nk749!Qz")
            .await
            .is_err()
    );

    // Cookie 解析当前登录用户
    let cookie = format!("sanctuary_session={}", token);
    let user = db::get_user_by_cookie(&pool, Some(&cookie))
        .await
        .expect("cookie lookup failed");
    assert_eq!(user.id, uid);
    assert_eq!(user.username, "alice");

    // 正确密码登录成功，错误密码失败
    assert!(db::login_user(&pool, "alice", "WrongPass9!").await.is_err());
    assert!(db::login_user(&pool, "alice", "S@nk749!Qz").await.is_ok());

    // 留言板写入与查询
    assert!(
        db::add_guestbook_entry(&pool, &uid, "alice", "", "   ")
            .await
            .is_err()
    );
    db::add_guestbook_entry(&pool, &uid, "alice", "", "你好，Sanctuary！")
        .await
        .expect("add guestbook failed");
    let entries = db::list_guestbook_entries(&pool).await;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].content, "你好，Sanctuary！");
}

#[test]
fn app_setting_backward_compatibility_and_custom_json() {
    // 1. 旧版精简 JSON 缺失所有新增字段时仍能无损反序列化并应用默认值
    let legacy = r#"{
        "owner_username": "alice",
        "owner_secret": "s3cr3t"
    }"#;
    let parsed: config::AppSetting = serde_json::from_str(legacy).expect("legacy json parse");
    assert_eq!(parsed.owner_username, "alice");
    assert_eq!(parsed.server_host, config::SERVER_HOST);
    assert_eq!(parsed.server_port, config::SERVER_PORT);
    assert!(parsed.enable_ipv6);
    assert_eq!(parsed.max_body_mb, 10);
    assert_eq!(parsed.max_upload_mb, 512);
    assert!(parsed.enable_html_minify);
    assert!(parsed.enable_compression);
    assert!(parsed.ddos_enabled);
    assert_eq!(parsed.ddos_max_concurrent, 512);
    assert_eq!(parsed.ddos_global_max_req, 180);
    assert_eq!(parsed.ddos_ban_strikes, 5);
    assert_eq!(parsed.spam_max_per_min, 10);
    assert_eq!(parsed.spam_mute_secs, 7200);
    assert_eq!(parsed.x_sync_interval_secs, 180);
    assert_eq!(parsed.qzone_sync_interval_secs, 1800);
    assert_eq!(parsed.ntp_sync_interval_secs, 900);
    assert!(!parsed.ntp_servers.is_empty());

    // 2. 自定义字段完整往返序列化
    let custom = r#"{
        "server_host": "127.0.0.1",
        "server_port": 8080,
        "enable_ipv6": false,
        "max_body_mb": 20,
        "max_upload_mb": 1024,
        "enable_html_minify": false,
        "enable_compression": false,
        "ddos_enabled": false,
        "ddos_max_concurrent": 128,
        "ddos_global_max_req": 60,
        "ddos_global_window_secs": 5,
        "ddos_auth_max_req": 5,
        "ddos_auth_window_secs": 30,
        "ddos_write_max_req": 10,
        "ddos_write_window_secs": 30,
        "ddos_ban_strikes": 3,
        "ddos_ban_secs": 120,
        "spam_max_per_min": 0,
        "spam_max_per_5min": 0,
        "spam_mute_secs": 600,
        "x_sync_interval_secs": 60,
        "qzone_sync_interval_secs": 600,
        "ntp_servers": ["pool.ntp.org"],
        "ntp_sync_interval_secs": 300,
        "ext_img_allowed_hosts": [".example.com", "img.custom.org"]
    }"#;
    let c: config::AppSetting = serde_json::from_str(custom).expect("custom json parse");
    let dumped = serde_json::to_string(&c).expect("serialize");
    let c2: config::AppSetting = serde_json::from_str(&dumped).expect("roundtrip parse");
    assert_eq!(c2.server_host, "127.0.0.1");
    assert_eq!(c2.server_port, 8080);
    assert!(!c2.enable_ipv6);
    assert_eq!(c2.max_upload_mb, 1024);
    assert!(!c2.ddos_enabled);
    assert_eq!(c2.ddos_ban_secs, 120);
    assert_eq!(
        c2.ext_img_allowed_hosts,
        vec![".example.com", "img.custom.org"]
    );
}
