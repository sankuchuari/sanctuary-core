//! 路由级端到端 HTTP 集成测试套件
//!
//! 通过 `tower::ServiceExt::oneshot` 直接驱动真实 `build_router` 与完整中间件栈
//!（安全响应头、HTML 压缩、反 DDoS、Cookie 会话鉴权、SQLite 持久化），
//! 无需绑定系统端口，端到端验证 SSR 页面、用户注册/登录/登出、留言/点赞/评论/AMA、
//! 站长鉴权边界、禁言拦截、SEO 与静态资源 ETag/安全拒绝路径。

use axum::{
    Router,
    body::Body,
    extract::ConnectInfo,
    http::{Method, Request},
};
use sanctuary_core::{AppState, build_router, config, page};
use sqlx::{SqlitePool, sqlite::SqlitePoolOptions};
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::atomic::{AtomicU8, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use tower::ServiceExt;

static NEXT_CLIENT_OCTET: AtomicU8 = AtomicU8::new(10);

struct TestServer {
    app: Router,
    state: AppState,
    client_addr: SocketAddr,
}

struct HttpResp {
    status: u16,
    headers: HashMap<String, Vec<String>>,
    body: Vec<u8>,
}

impl HttpResp {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .and_then(|v| v.first())
            .map(String::as_str)
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|e| {
            panic!("响应非合法 JSON ({e}): {}", self.text());
        })
    }

    fn session_cookie(&self) -> Option<String> {
        let set_cookies = self.headers.get("set-cookie")?;
        for sc in set_cookies {
            if let Some(pair) = sc.split(';').next()
                && pair.trim().starts_with("sanctuary_session=")
            {
                return Some(pair.trim().to_string());
            }
        }
        None
    }
}

async fn init_test_user_pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("connect in-memory users db failed");

    sanctuary_core::db::run_user_migrations(&pool)
        .await
        .expect("run user migrations failed");

    pool
}

async fn init_test_content_pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("connect in-memory content db failed");

    sanctuary_core::content_db::run_content_migrations(&pool)
        .await
        .expect("run content migrations failed");

    pool
}

async fn spawn_test_server() -> TestServer {
    let pool = init_test_user_pool().await;
    let content_pool = init_test_content_pool().await;
    let plugins = sanctuary_core::plugin::PluginRuntime::default();
    plugins.register_builtin_defaults();
    let state = AppState {
        read_pool: pool.clone(),
        pool,
        content_read_pool: content_pool.clone(),
        content_pool,
        live: sanctuary_core::live::new_live_hub(),
        plugins,
        data_registry: sanctuary_core::storage::data_registry::DataRegistry::new(),
    };
    let app = build_router(state.clone());
    let oct = NEXT_CLIENT_OCTET.fetch_add(1, Ordering::Relaxed);
    let client_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(198, 51, 100, oct)), 40000);
    TestServer {
        app,
        state,
        client_addr,
    }
}

async fn send_http(
    server: &TestServer,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> HttpResp {
    let mut builder = Request::builder()
        .method(Method::from_bytes(method.as_bytes()).expect("valid method"))
        .uri(path)
        .header("host", "127.0.0.1:8080")
        .header("accept-encoding", "identity");

    for (k, v) in headers {
        builder = builder.header(*k, *v);
    }

    let mut req = builder
        .body(Body::from(body.to_vec()))
        .expect("build request failed");
    req.extensions_mut().insert(ConnectInfo(server.client_addr));

    let resp = server
        .app
        .clone()
        .oneshot(req)
        .await
        .expect("router oneshot failed");

    let status = resp.status().as_u16();
    let mut resp_headers: HashMap<String, Vec<String>> = HashMap::new();
    for (k, v) in resp.headers() {
        if let Ok(val) = v.to_str() {
            resp_headers
                .entry(k.as_str().to_ascii_lowercase())
                .or_default()
                .push(val.to_string());
        }
    }
    let body_bytes = axum::body::to_bytes(resp.into_body(), 8 * 1024 * 1024)
        .await
        .expect("read response body failed");

    HttpResp {
        status,
        headers: resp_headers,
        body: body_bytes.to_vec(),
    }
}

fn build_multipart_form(boundary: &str, fields: &[(&str, &str)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, value) in fields {
        out.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        out.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
        );
        out.extend_from_slice(value.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    out
}

async fn seed_sample_content(content_pool: &SqlitePool) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;

    sqlx::query(
        "INSERT INTO diaries (id, markdown, ts_dir, md_url, likes, comments_json_url, created_at, updated_at)
         VALUES (1, '# E2E 测试日志\n\n## 第一节\n\n这是路由端到端测试正文。', '20260101', '/zone_source/diary/20260101/content.md', 0, '/zone_source/diary/20260101/comments.json', ?1, ?1)",
    )
    .bind(now)
    .execute(content_pool)
    .await
    .expect("seed diary failed");

    sqlx::query(
        "INSERT INTO albums (id, album_name, description, ts_dir, album_url, image_count, images_json, photo_meta_json, likes, comments_json_url, created_at, last_upload_at, deleted_at)
         VALUES (1, '公开相册', 'E2E 相册', '20260101', '/zone_source/image/20260101', 0, '[]', '{}', 0, '/zone_source/image/20260101/comments.json', ?1, ?1, NULL),
                (2, '回收站相册', '已软删除', '20260102', '/zone_source/image/20260102', 0, '[]', '{}', 0, '/zone_source/image/20260102/comments.json', ?1, ?1, ?1)",
    )
    .bind(now)
    .execute(content_pool)
    .await
    .expect("seed albums failed");

    sqlx::query(
        "INSERT INTO activities (id, kind, target_type, target_id, title, summary, images_json, created_at, updated_at, views)
         VALUES (1, 'diary', 'diary', 1, 'E2E 测试日志', '这是路由端到端测试正文。', '[]', ?1, ?1, 3)",
    )
    .bind(now)
    .execute(content_pool)
    .await
    .expect("seed activity failed");
}

#[tokio::test]
async fn ssr_pages_security_headers_and_dom_contract_e2e() {
    let server = spawn_test_server().await;
    seed_sample_content(&server.state.content_pool).await;

    for path in [
        "/",
        "/moments",
        "/logs",
        "/albums",
        "/ama",
        "/guestbook",
        "/live",
        "/login",
        "/log/1",
    ] {
        let resp = send_http(&server, "GET", path, &[], &[]).await;
        assert_eq!(resp.status, 200, "GET {path} 应返回 200");
        assert_eq!(
            resp.header("x-content-type-options"),
            Some("nosniff"),
            "GET {path} 缺少 nosniff 安全头"
        );
        assert_eq!(
            resp.header("x-frame-options"),
            Some("SAMEORIGIN"),
            "GET {path} 缺少 X-Frame-Options"
        );
        assert!(
            resp.header("content-security-policy").is_some(),
            "GET {path} 缺少 CSP 响应头"
        );

        let html = resp.text();
        assert!(
            html.contains("data-sc-container"),
            "GET {path} 缺少 data-sc-container"
        );
        assert!(
            html.contains("data-sc-nav=\"topbar\""),
            "GET {path} 缺少 data-sc-nav=\"topbar\""
        );
        assert!(
            html.contains("data-sc-region=\"header\""),
            "GET {path} 缺少 data-sc-region=\"header\""
        );
        assert!(
            html.contains("data-sc-region=\"main\""),
            "GET {path} 缺少 data-sc-region=\"main\""
        );
        assert!(
            html.contains("data-sc-toast-host"),
            "GET {path} 缺少 data-sc-toast-host"
        );
    }

    // 日志详情页应渲染阅读器语义钩子与正文
    let log_html = send_http(&server, "GET", "/log/1", &[], &[]).await.text();
    assert!(log_html.contains("data-sc-reader-layout"));
    assert!(log_html.contains("data-sc-reader=\"article\""));
    assert!(log_html.contains("data-sc-reader-body"));
    assert!(log_html.contains("E2E 测试日志"));

    // 公共 JSON API 冒烟验证
    let time_resp = send_http(&server, "GET", "/api/time", &[], &[]).await;
    assert_eq!(time_resp.status, 200);
    assert!(time_resp.json()["server_utc_ms"].as_i64().unwrap_or(0) > 0);

    let live_resp = send_http(&server, "GET", "/api/live/status", &[], &[]).await;
    assert_eq!(live_resp.status, 200);
    assert_eq!(live_resp.json()["active"], serde_json::json!(false));

    let feed_resp = send_http(&server, "GET", "/api/home_feed", &[], &[]).await;
    assert_eq!(feed_resp.status, 200);
    assert!(feed_resp.json().get("html").is_some());

    let moments_resp = send_http(&server, "GET", "/api/moments", &[], &[]).await;
    assert_eq!(moments_resp.status, 200);
    assert!(moments_resp.json().get("html").is_some());

    let search_resp = send_http(&server, "GET", "/api/search?q=E2E", &[], &[]).await;
    assert_eq!(search_resp.status, 200);
    let search_json = search_resp.json();
    assert_eq!(search_json["ok"], serde_json::json!(true));
    assert!(
        search_json["hits"]
            .as_array()
            .map(|arr| !arr.is_empty())
            .unwrap_or(false),
        "GET /api/search?q=E2E 应命中种子日志"
    );
}

#[tokio::test]
async fn auth_lifecycle_guestbook_comments_likes_and_ama_e2e() {
    let server = spawn_test_server().await;
    seed_sample_content(&server.state.content_pool).await;

    // 1. 用户名查重与注册校验
    let check_before = send_http(
        &server,
        "GET",
        "/api/check_username?username=e2e_alice",
        &[],
        &[],
    )
    .await;
    assert_eq!(check_before.status, 200);
    assert_eq!(check_before.json()["exists"], serde_json::json!(false));

    // 弱密码注册应返回 400
    let boundary = "SanctuaryE2EBoundary01";
    let weak_body = build_multipart_form(
        boundary,
        &[
            ("mode", "register"),
            ("username", "e2e_alice"),
            ("password", "weak123"),
        ],
    );
    let ct = format!("multipart/form-data; boundary={boundary}");
    let weak_resp = send_http(
        &server,
        "POST",
        "/login",
        &[("Content-Type", &ct)],
        &weak_body,
    )
    .await;
    assert_eq!(weak_resp.status, 400);

    // 强密码注册成功并签发 HttpOnly Cookie
    let reg_body = build_multipart_form(
        boundary,
        &[
            ("mode", "register"),
            ("username", "e2e_alice"),
            ("password", "S@nk749!Qz"),
        ],
    );
    let reg_resp = send_http(
        &server,
        "POST",
        "/login",
        &[("Content-Type", &ct)],
        &reg_body,
    )
    .await;
    assert_eq!(reg_resp.status, 200);
    let alice_cookie = reg_resp
        .session_cookie()
        .expect("注册成功应返回 sanctuary_session Cookie");

    let check_after = send_http(
        &server,
        "GET",
        "/api/check_username?username=e2e_alice",
        &[],
        &[],
    )
    .await;
    assert_eq!(check_after.json()["exists"], serde_json::json!(true));

    // 2. 留言板：未登录 401，登录后 200 并持久化展示
    let anon_gb = send_http(
        &server,
        "POST",
        "/guestbook",
        &[
            ("Content-Type", "application/x-www-form-urlencoded"),
            ("Accept", "application/json"),
        ],
        b"content=hello+guestbook",
    )
    .await;
    assert_eq!(anon_gb.status, 401);

    let ok_gb = send_http(
        &server,
        "POST",
        "/guestbook",
        &[
            ("Content-Type", "application/x-www-form-urlencoded"),
            ("Accept", "application/json"),
            ("Cookie", &alice_cookie),
        ],
        b"content=hello+e2e+guestbook",
    )
    .await;
    assert_eq!(ok_gb.status, 200);
    assert_eq!(ok_gb.json()["ok"], serde_json::json!(true));

    let gb_page = send_http(&server, "GET", "/guestbook", &[], &[]).await;
    assert!(gb_page.text().contains("hello e2e guestbook"));

    // 3. 点赞切换：未登录 401，登录后点赞/取消点赞往返
    let like_payload = br#"{"target_type":"diary","target_id":1}"#;
    let anon_like = send_http(
        &server,
        "POST",
        "/api/like",
        &[("Content-Type", "application/json")],
        like_payload,
    )
    .await;
    assert_eq!(anon_like.status, 401);

    let like_on = send_http(
        &server,
        "POST",
        "/api/like",
        &[
            ("Content-Type", "application/json"),
            ("Cookie", &alice_cookie),
        ],
        like_payload,
    )
    .await;
    assert_eq!(like_on.status, 200);
    assert_eq!(like_on.json()["likes"], serde_json::json!(1));
    assert_eq!(like_on.json()["liked"], serde_json::json!(true));

    let like_off = send_http(
        &server,
        "POST",
        "/api/like",
        &[
            ("Content-Type", "application/json"),
            ("Cookie", &alice_cookie),
        ],
        like_payload,
    )
    .await;
    assert_eq!(like_off.status, 200);
    assert_eq!(like_off.json()["likes"], serde_json::json!(0));
    assert_eq!(like_off.json()["liked"], serde_json::json!(false));

    // 4. 评论创建与跨用户删除权限隔离
    let comment_payload =
        r#"{"target_type":"diary","target_id":1,"content":"E2E 评论内容"}"#.as_bytes();
    let anon_comment = send_http(
        &server,
        "POST",
        "/api/comment",
        &[("Content-Type", "application/json")],
        comment_payload,
    )
    .await;
    assert_eq!(anon_comment.status, 401);

    let created_comment = send_http(
        &server,
        "POST",
        "/api/comment",
        &[
            ("Content-Type", "application/json"),
            ("Cookie", &alice_cookie),
        ],
        comment_payload,
    )
    .await;
    assert_eq!(created_comment.status, 200);
    let comment_uid = created_comment.json()["comment_uid"]
        .as_str()
        .expect("应返回 comment_uid")
        .to_string();

    // 注册第二个普通访客 e2e_bob，不能删除 e2e_alice 的评论
    let bob_body = build_multipart_form(
        boundary,
        &[
            ("mode", "register"),
            ("username", "e2e_bob"),
            ("password", "B@b852!Mk"),
        ],
    );
    let bob_cookie = send_http(
        &server,
        "POST",
        "/login",
        &[("Content-Type", &ct)],
        &bob_body,
    )
    .await
    .session_cookie()
    .expect("bob 注册应返回 Cookie");

    let bob_del = send_http(
        &server,
        "DELETE",
        &format!("/api/comment/{comment_uid}"),
        &[("Cookie", &bob_cookie)],
        &[],
    )
    .await;
    assert_eq!(bob_del.status, 403);

    // 原作者 e2e_alice 可正常删除自己的评论
    let alice_del = send_http(
        &server,
        "DELETE",
        &format!("/api/comment/{comment_uid}"),
        &[("Cookie", &alice_cookie)],
        &[],
    )
    .await;
    assert_eq!(alice_del.status, 200);
    assert_eq!(alice_del.json()["ok"], serde_json::json!(true));

    // 5. AMA 提问：未登录 401，登录后 200，访客不可调用博主回答/删除接口
    let ama_payload = r#"{"question":"E2E 匿问测试？","card_style":"default"}"#.as_bytes();
    let anon_ama = send_http(
        &server,
        "POST",
        "/api/ama",
        &[("Content-Type", "application/json")],
        ama_payload,
    )
    .await;
    assert_eq!(anon_ama.status, 401);

    let created_ama = send_http(
        &server,
        "POST",
        "/api/ama",
        &[
            ("Content-Type", "application/json"),
            ("Cookie", &alice_cookie),
        ],
        ama_payload,
    )
    .await;
    assert_eq!(created_ama.status, 200);
    let ama_id = created_ama.json()["id"].as_i64().expect("应返回 ama id");

    let guest_answer = send_http(
        &server,
        "POST",
        &format!("/api/owner/ama/{ama_id}/answer"),
        &[
            ("Content-Type", "application/json"),
            ("Cookie", &alice_cookie),
        ],
        r#"{"answer":"越权回答"}"#.as_bytes(),
    )
    .await;
    assert_eq!(guest_answer.status, 403);

    // 6. 登出返回重定向并清除 Cookie
    let logout = send_http(&server, "GET", "/logout", &[("Cookie", &alice_cookie)], &[]).await;
    assert_eq!(logout.status, 303);
    assert!(
        logout
            .header("set-cookie")
            .unwrap_or("")
            .contains("Max-Age=0")
    );
}

#[tokio::test]
async fn owner_auth_boundaries_and_ama_moderation_e2e() {
    let server = spawn_test_server().await;

    // 未认证访问博主写接口均返回 403
    for (method, path, body) in [
        ("POST", "/api/owner/moment", r#"{"text":"unauth"}"#),
        (
            "POST",
            "/api/owner/diary",
            r#"{"title":"t","markdown":"m"}"#,
        ),
        ("POST", "/api/owner/album", r#"{"album_name":"a"}"#),
        (
            "DELETE",
            "/api/owner/activity/1",
            r#"{"delete_media":false}"#,
        ),
        ("GET", "/api/owner/registry/tree", ""),
        ("GET", "/api/owner/plugins/tasks", ""),
        ("GET", "/api/owner/plugins/x/config", ""),
        ("PUT", "/api/owner/plugins/x/config", r#"{"enabled":false}"#),
    ] {
        let resp = send_http(
            &server,
            method,
            path,
            &[("Content-Type", "application/json")],
            body.as_bytes(),
        )
        .await;
        assert_eq!(resp.status, 403, "{method} {path} 未认证应返回 403");
    }

    // 博主编辑页对未登录访问应拦截（重定向到 /login 或返回无权限页面）
    let edit_moments = send_http(&server, "GET", "/edit/moments", &[], &[]).await;
    assert_eq!(edit_moments.status, 303);
    assert_eq!(edit_moments.header("location"), Some("/login"));
    for edit_path in ["/edit/diaries", "/edit/albums"] {
        let resp = send_http(&server, "GET", edit_path, &[], &[]).await;
        assert!(
            (resp.status == 303 && resp.header("location") == Some("/login"))
                || (resp.status == 200 && resp.text().contains("仅博主账号可访问编辑页面")),
            "GET {edit_path} 未登录未被正确拦截: status={}",
            resp.status
        );
    }

    // 先以访客身份创建一条 AMA，再由携带正确 X-Owner-Secret 的博主完成回答与删除
    let boundary = "SanctuaryOwnerE2E";
    let ct = format!("multipart/form-data; boundary={boundary}");
    let reg_body = build_multipart_form(
        boundary,
        &[
            ("mode", "register"),
            ("username", "e2e_asker"),
            ("password", "A@sk749!Qz"),
        ],
    );
    let asker_cookie = send_http(
        &server,
        "POST",
        "/login",
        &[("Content-Type", &ct)],
        &reg_body,
    )
    .await
    .session_cookie()
    .expect("asker cookie");

    let ama_id = send_http(
        &server,
        "POST",
        "/api/ama",
        &[
            ("Content-Type", "application/json"),
            ("Cookie", &asker_cookie),
        ],
        r#"{"question":"站长在吗？"}"#.as_bytes(),
    )
    .await
    .json()["id"]
        .as_i64()
        .expect("ama id");

    // 错误的 X-Owner-Secret 始终应被拒绝
    let wrong_secret_resp = send_http(
        &server,
        "POST",
        &format!("/api/owner/ama/{ama_id}/answer"),
        &[
            ("Content-Type", "application/json"),
            (config::OWNER_HEADER, "definitely-wrong-secret"),
        ],
        r#"{"answer":"错误密钥尝试"}"#.as_bytes(),
    )
    .await;
    assert_eq!(wrong_secret_resp.status, 403);

    let secret = config::owner_secret();
    let answer_resp = send_http(
        &server,
        "POST",
        &format!("/api/owner/ama/{ama_id}/answer"),
        &[
            ("Content-Type", "application/json"),
            (config::OWNER_HEADER, secret),
        ],
        r#"{"answer":"在的，欢迎测试！"}"#.as_bytes(),
    )
    .await;

    if secret.is_empty() {
        // 未配置 setting.json（例如离线/CI 环境）时，verify_owner_headers 必须 fail-closed 拒绝空密钥
        assert_eq!(answer_resp.status, 403);
        let del_resp = send_http(
            &server,
            "DELETE",
            &format!("/api/owner/ama/{ama_id}"),
            &[(config::OWNER_HEADER, secret)],
            &[],
        )
        .await;
        assert_eq!(del_resp.status, 403);
    } else {
        assert_eq!(answer_resp.status, 200);
        assert_eq!(answer_resp.json()["ok"], serde_json::json!(true));

        let ama_html = send_http(&server, "GET", "/ama", &[], &[]).await.text();
        assert!(ama_html.contains("在的，欢迎测试！"));

        let del_resp = send_http(
            &server,
            "DELETE",
            &format!("/api/owner/ama/{ama_id}"),
            &[(config::OWNER_HEADER, secret)],
            &[],
        )
        .await;
        assert_eq!(del_resp.status, 200);
        assert_eq!(del_resp.json()["ok"], serde_json::json!(true));
    }
}

#[tokio::test]
async fn static_assets_etag_seo_and_security_rejection_e2e() {
    let server = spawn_test_server().await;
    seed_sample_content(&server.state.content_pool).await;

    // 1. robots.txt 与 sitemap.xml
    let robots = send_http(&server, "GET", "/robots.txt", &[], &[]).await;
    assert_eq!(robots.status, 200);
    let robots_txt = robots.text();
    assert!(robots_txt.contains("Disallow: /api/"));
    assert!(robots_txt.contains("Sitemap:"));

    let sitemap = send_http(&server, "GET", "/sitemap.xml", &[], &[]).await;
    assert_eq!(sitemap.status, 200);
    let xml = sitemap.text();
    assert!(xml.contains("/log/1</loc>"));
    assert!(xml.contains("/album/1</loc>"));
    assert!(
        !xml.contains("/album/2</loc>"),
        "软删除的回收站相册不应出现在 sitemap.xml"
    );

    // 2. Shell CSS / JS 强缓存与 ETag 304 协商
    let (css_hash, _) = page::shell_css_asset();
    let css_path = format!("/static/shell-css/{css_hash}.css");
    let css_resp = send_http(&server, "GET", &css_path, &[], &[]).await;
    assert_eq!(css_resp.status, 200);
    let css_etag = css_resp
        .header("etag")
        .expect("shell css 应返回 ETag")
        .to_string();
    assert!(
        css_resp
            .header("cache-control")
            .unwrap_or("")
            .contains("immutable")
    );
    let css_304 = send_http(
        &server,
        "GET",
        &css_path,
        &[("If-None-Match", &css_etag)],
        &[],
    )
    .await;
    assert_eq!(css_304.status, 304);

    let (js_hash, _) = page::shell_js_asset();
    let js_path = format!("/static/shell-js/{js_hash}.js");
    let js_resp = send_http(&server, "GET", &js_path, &[], &[]).await;
    assert_eq!(js_resp.status, 200);
    let js_etag = js_resp
        .header("etag")
        .expect("shell js 应返回 ETag")
        .to_string();
    let js_304 = send_http(
        &server,
        "GET",
        &js_path,
        &[("If-None-Match", &js_etag)],
        &[],
    )
    .await;
    assert_eq!(js_304.status, 304);

    // 宿主内置 runtime.js 强缓存、内容校验与 ETag 304 协商
    let (runtime_hash, _) = sanctuary_core::web::runtime::runtime_js_asset();
    let runtime_path = format!("/static/runtime/{runtime_hash}.js");
    let runtime_resp = send_http(&server, "GET", &runtime_path, &[], &[]).await;
    assert_eq!(runtime_resp.status, 200);
    assert!(runtime_resp.text().contains("SanctuaryTheme"));
    assert!(
        runtime_resp
            .header("cache-control")
            .unwrap_or("")
            .contains("immutable")
    );
    let runtime_etag = runtime_resp
        .header("etag")
        .expect("runtime js 应返回 ETag")
        .to_string();
    let runtime_304 = send_http(
        &server,
        "GET",
        &runtime_path,
        &[("If-None-Match", &runtime_etag)],
        &[],
    )
    .await;
    assert_eq!(runtime_304.status, 304);

    // 3. 安全拒绝边界：style-assets 白名单、owner_source 拒绝 .toml、zone_source 类型白名单、ext_img SSRF 防护
    assert_eq!(
        send_http(&server, "GET", "/style-assets/manifest.json", &[], &[])
            .await
            .status,
        404
    );
    assert_eq!(
        send_http(&server, "GET", "/style-assets/scripts/core.js", &[], &[])
            .await
            .status,
        404
    );
    assert_eq!(
        send_http(&server, "GET", "/owner_source/zone_setting.toml", &[], &[])
            .await
            .status,
        400
    );
    assert_eq!(
        send_http(
            &server,
            "GET",
            "/zone_source/invalid_kind/123/a.jpg",
            &[],
            &[]
        )
        .await
        .status,
        400
    );
    let ssrf_target = format!("{}://{}/secret.png", "http", "127.0.0.1");
    let ssrf_path = format!("/api/ext_img?url={ssrf_target}");
    let ssrf_status = send_http(&server, "GET", &ssrf_path, &[], &[]).await.status;
    assert!(
        ssrf_status == 400 || ssrf_status == 403,
        "内网 SSRF URL 应被拒绝，实际状态码: {ssrf_status}"
    );
}

#[tokio::test]
async fn muted_user_blocked_on_write_routes_e2e() {
    let server = spawn_test_server().await;
    seed_sample_content(&server.state.content_pool).await;

    let boundary = "SanctuaryMuteE2E";
    let ct = format!("multipart/form-data; boundary={boundary}");
    let reg_body = build_multipart_form(
        boundary,
        &[
            ("mode", "register"),
            ("username", "e2e_muted"),
            ("password", "M@te749!Qz"),
        ],
    );
    let cookie = send_http(
        &server,
        "POST",
        "/login",
        &[("Content-Type", &ct)],
        &reg_body,
    )
    .await
    .session_cookie()
    .expect("muted user cookie");

    let future_ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
        + 600;
    sqlx::query("UPDATE users SET muted_until = ?1 WHERE username = 'e2e_muted'")
        .bind(future_ts)
        .execute(&server.state.pool)
        .await
        .expect("set muted_until failed");

    let comment_resp = send_http(
        &server,
        "POST",
        "/api/comment",
        &[("Content-Type", "application/json"), ("Cookie", &cookie)],
        r#"{"target_type":"diary","target_id":1,"content":"禁言期间评论"}"#.as_bytes(),
    )
    .await;
    assert_eq!(comment_resp.status, 403);
    assert_eq!(
        comment_resp.json()["muted_until"],
        serde_json::json!(future_ts)
    );

    let gb_resp = send_http(
        &server,
        "POST",
        "/guestbook",
        &[
            ("Content-Type", "application/x-www-form-urlencoded"),
            ("Accept", "application/json"),
            ("Cookie", &cookie),
        ],
        b"content=muted+guestbook",
    )
    .await;
    assert_eq!(gb_resp.status, 403);
    assert_eq!(gb_resp.json()["muted_until"], serde_json::json!(future_ts));

    let ama_resp = send_http(
        &server,
        "POST",
        "/api/ama",
        &[("Content-Type", "application/json"), ("Cookie", &cookie)],
        r#"{"question":"禁言期间提问"}"#.as_bytes(),
    )
    .await;
    assert_eq!(ama_resp.status, 403);
    assert_eq!(ama_resp.json()["muted_until"], serde_json::json!(future_ts));
}

#[tokio::test]
async fn dom_contract_all_pages() {
    let server = spawn_test_server().await;
    seed_sample_content(&server.state.content_pool).await;

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    sqlx::query(
        "INSERT INTO moments (id, ts_dir, txt_url, images_json, likes, comments_json_url, created_at)
         VALUES (1, '20260101', '/zone_source/text/20260101/content.txt', '[]', 0, '/zone_source/text/20260101/comments.json', ?1)",
    )
    .bind(now)
    .execute(&server.state.content_pool)
    .await
    .expect("seed moment failed");

    // 仅在启用 live 特性时启动内存直播会话，以验证直播播放器与弹幕侧栏 DOM 契约钩子
    #[cfg(feature = "live")]
    server
        .state
        .live
        .start("E2E Live Contract".to_string(), None)
        .await;

    #[cfg(feature = "live")]
    let live_hooks: &[&str] = &[
        "data-sc-route=\"live\"",
        "data-sc-layout=\"wide\"",
        "data-sc-container",
        "data-sc-player=\"live\"",
        "data-sc-player-controls",
        "data-sc-player-play",
        "data-sc-sidebar=\"expanded\"",
        "data-sc-sidebar-kind=\"live-chat\"",
        "id=\"liveStage\"",
    ];
    #[cfg(not(feature = "live"))]
    let live_hooks: &[&str] = &[
        "data-sc-route=\"live\"",
        "data-sc-layout=\"wide\"",
        "data-sc-container",
        "subpage-header",
        "empty-meteor",
    ];

    let page_contracts: &[(&str, &[&str])] = &[
        (
            "/",
            &[
                "data-sc-route=\"home\"",
                "data-sc-layout=\"default\"",
                "data-sc-container",
                "data-sc-nav=\"topbar\"",
                "data-sc-nav=\"tabs\"",
                "data-sc-player=\"music\"",
                "data-sc-popover=\"theme\"",
                "data-sc-toast-host",
                "window.__SANCTUARY_THEME_POLICY__",
                "id=\"home-feed-container\"",
            ],
        ),
        (
            "/activity/1",
            &[
                "data-sc-route=\"activity-detail\"",
                "data-sc-layout=\"default\"",
                "data-sc-container",
            ],
        ),
        (
            "/moments",
            &[
                "data-sc-route=\"moments\"",
                "data-sc-layout=\"default\"",
                "data-sc-container",
                "data-sc-nav=\"tabs\"",
                "data-sc-sidebar=\"expanded\"",
                "data-sc-sidebar-kind=\"moments-timeline\"",
                "id=\"moments-cards-list\"",
            ],
        ),
        (
            "/logs",
            &[
                "data-sc-route=\"logs\"",
                "data-sc-layout=\"default\"",
                "data-sc-container",
                "data-sc-nav=\"tabs\"",
                "data-sc-sidebar=\"expanded\"",
                "data-sc-sidebar-kind=\"timeline\"",
                "id=\"logsTimelineNav\"",
            ],
        ),
        (
            "/log/1",
            &[
                "data-sc-route=\"log-detail\"",
                "data-sc-layout=\"article\"",
                "data-sc-reader-layout",
                "data-sc-reader=\"article\"",
                "data-sc-reader-body",
                "data-sc-reader-toc",
                "data-sc-sidebar=\"expanded\"",
                "data-sc-sidebar-kind=\"toc\"",
                "id=\"logArticleBody\"",
            ],
        ),
        (
            "/albums",
            &[
                "data-sc-route=\"albums\"",
                "data-sc-layout=\"default\"",
                "data-sc-container",
                "data-sc-nav=\"tabs\"",
                "albums-showcase-grid",
            ],
        ),
        (
            "/album/1",
            &[
                "data-sc-route=\"album-detail\"",
                "data-sc-layout=\"default\"",
                "data-sc-container",
                "data-sc-dialog=\"lightbox\"",
                "data-sc-dialog-panel",
                "id=\"photoLightbox\"",
            ],
        ),
        (
            "/album/99999",
            &[
                "data-sc-route=\"album-not-found\"",
                "data-sc-layout=\"default\"",
                "data-sc-container",
            ],
        ),
        (
            "/ama",
            &[
                "data-sc-route=\"ama\"",
                "data-sc-layout=\"default\"",
                "data-sc-container",
                "data-sc-nav=\"tabs\"",
                "id=\"amaCountBadge\"",
                "id=\"amaListContainer\"",
            ],
        ),
        (
            "/guestbook",
            &[
                "data-sc-route=\"guestbook\"",
                "data-sc-layout=\"default\"",
                "data-sc-container",
                "id=\"guestbookList\"",
                "id=\"gbCountLabel\"",
            ],
        ),
        ("/live", live_hooks),
        (
            "/login",
            &[
                "data-sc-route=\"login\"",
                "data-sc-layout=\"default\"",
                "data-sc-container",
                "id=\"authForm\"",
                "id=\"usernameInput\"",
                "id=\"passwordInput\"",
            ],
        ),
    ];

    for (path, hooks) in page_contracts {
        let resp = send_http(&server, "GET", path, &[], &[]).await;
        assert_eq!(resp.status, 200, "GET {path} 应返回 200");
        let html = resp.text();
        for hook in *hooks {
            assert!(
                html.contains(hook),
                "页面 {path} 缺少预期 DOM 契约钩子: {hook}"
            );
        }
    }

    // 404 日志页也应输出语义化路由与布局属性
    let log_404 = send_http(&server, "GET", "/log/99999", &[], &[]).await;
    assert_eq!(log_404.status, 404);
    let log_404_html = log_404.text();
    assert!(log_404_html.contains("data-sc-route=\"log-not-found\""));
    assert!(log_404_html.contains("data-sc-layout=\"default\""));

    // 登录后验证 /ama 与 /guestbook 的底部输入栏契约钩子
    let boundary = "SanctuaryDomContractAuth";
    let ct = format!("multipart/form-data; boundary={boundary}");
    let reg_body = build_multipart_form(
        boundary,
        &[
            ("mode", "register"),
            ("username", "e2e_dom_user"),
            ("password", "D@m749!Qz"),
        ],
    );
    let user_cookie = send_http(
        &server,
        "POST",
        "/login",
        &[("Content-Type", &ct)],
        &reg_body,
    )
    .await
    .session_cookie()
    .expect("dom contract test user cookie");

    let ama_auth = send_http(&server, "GET", "/ama", &[("Cookie", &user_cookie)], &[])
        .await
        .text();
    assert!(ama_auth.contains("id=\"amaBottomBar\""));

    let gb_auth = send_http(
        &server,
        "GET",
        "/guestbook",
        &[("Cookie", &user_cookie)],
        &[],
    )
    .await
    .text();
    assert!(gb_auth.contains("id=\"gbBottomBar\""));
}

#[tokio::test]
async fn link_preview_ssrf_and_sync_music_boundaries_e2e() {
    let server = spawn_test_server().await;

    // 1. /api/link_preview SSRF 边界：回环、私网、云元数据、IPv6 映射、非 HTTP(S) 协议与凭证 URL 均应返回 400
    let mut blocked_targets = vec![
        format!("{}:///etc/passwd", "file"),
        format!("{}://{}/", "https", "user:pass@1.1.1.1"),
    ];
    for (host, path) in [
        ("127.0.0.1:8080", "/"),
        ("localhost", "/admin"),
        ("10.0.0.1", "/internal"),
        ("169.254.169.254", "/latest/meta-data/"),
        ("[::1]", "/"),
        ("[::ffff:127.0.0.1]", "/"),
    ] {
        blocked_targets.push(format!("{}://{}{}", "http", host, path));
    }

    for target in &blocked_targets {
        let resp = send_http(
            &server,
            "GET",
            &format!("/api/link_preview?url={target}"),
            &[],
            &[],
        )
        .await;
        assert_eq!(
            resp.status, 400,
            "link_preview 必须拒绝非公网或非法 URL: {target}"
        );
        assert_eq!(resp.json()["ok"], serde_json::json!(false));
    }

    // 2. /api/link_preview/img/:name 路径穿越拦截
    let bad_preview_img = send_http(
        &server,
        "GET",
        "/api/link_preview/img/..%2Fsecret.png",
        &[],
        &[],
    )
    .await;
    assert!(
        bad_preview_img.status == 400 || bad_preview_img.status == 404,
        "link_preview 图片路径穿越应被拒绝，实际状态码: {}",
        bad_preview_img.status
    );

    // 3. Sync 管理端点未认证拦截（仅 sync 特性启用时）
    #[cfg(feature = "sync")]
    {
        for (method, path) in [
            ("GET", "/api/owner/sync/providers"),
            ("POST", "/api/owner/sync/trigger/x"),
            ("POST", "/api/owner/sync/rescan"),
        ] {
            let resp = send_http(&server, method, path, &[], &[]).await;
            assert!(
                resp.status == 401 || resp.status == 403,
                "{method} {path} 未认证应返回 401/403，实际状态码: {}",
                resp.status
            );
        }
    }

    // 4. Music 端点健康检查与路径穿越拦截（仅 music 特性启用时）
    #[cfg(feature = "music")]
    {
        let list_resp = send_http(&server, "GET", "/api/music/list", &[], &[]).await;
        assert_eq!(list_resp.status, 200);
        let bad_stream = send_http(
            &server,
            "GET",
            "/api/music/stream/..%2Fsetting.json",
            &[],
            &[],
        )
        .await;
        assert!(
            bad_stream.status == 400 || bad_stream.status == 404,
            "音乐流路径穿越应被拒绝，实际状态码: {}",
            bad_stream.status
        );
    }
}

#[tokio::test]
async fn owner_backup_endpoints_auth_and_snapshot_e2e() {
    // SQLite 对 SQLITE_OPEN_MEMORY 连接执行 VACUUM INTO 不会落盘到文件系统，
    // 因此热备份端到端测试需使用临时文件型 WAL 读写分离连接池以匹配真实生产环境。
    let ts_ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temp_dir = std::env::temp_dir().join(format!(
        "sanctuary_e2e_backup_{}_{}",
        std::process::id(),
        ts_ns
    ));
    std::fs::create_dir_all(&temp_dir).expect("create e2e backup temp dir");

    let user_pools = sanctuary_core::db::try_init_db_pools_in(&temp_dir)
        .await
        .expect("init file-backed user pools failed");
    let content_pools = sanctuary_core::content_db::try_init_content_db_pools_in(&temp_dir)
        .await
        .expect("init file-backed content pools failed");

    let plugins = sanctuary_core::plugin::PluginRuntime::default();
    plugins.register_builtin_defaults();
    let state = AppState {
        pool: user_pools.write.clone(),
        read_pool: user_pools.read.clone(),
        content_pool: content_pools.write.clone(),
        content_read_pool: content_pools.read.clone(),
        live: sanctuary_core::live::new_live_hub(),
        plugins,
        data_registry: sanctuary_core::storage::data_registry::DataRegistry::new(),
    };
    let app = build_router(state.clone());
    let oct = NEXT_CLIENT_OCTET.fetch_add(1, Ordering::Relaxed);
    let client_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(198, 51, 100, oct)), 40000);
    let server = TestServer {
        app,
        state,
        client_addr,
    };
    seed_sample_content(&server.state.content_pool).await;

    // 1. 未认证与错误密钥均返回 403
    for (method, path) in [("POST", "/api/owner/backup"), ("GET", "/api/owner/backups")] {
        let anon = send_http(&server, method, path, &[], &[]).await;
        assert_eq!(anon.status, 403, "{method} {path} 未认证应返回 403");

        let bad_secret = send_http(
            &server,
            method,
            path,
            &[(config::OWNER_HEADER, "definitely-wrong-secret")],
            &[],
        )
        .await;
        assert_eq!(bad_secret.status, 403, "{method} {path} 错误密钥应返回 403");
    }

    // 2. 若配置了 owner_secret，验证端到端热备份触发、清单查询与测试目录清理
    let secret = config::owner_secret();
    if !secret.is_empty() {
        let create_resp = send_http(
            &server,
            "POST",
            "/api/owner/backup",
            &[
                ("Content-Type", "application/json"),
                (config::OWNER_HEADER, secret),
            ],
            br#"{"keep_latest":0}"#,
        )
        .await;
        assert_eq!(
            create_resp.status,
            200,
            "POST /api/owner/backup failed: {}",
            create_resp.text()
        );
        let body = create_resp.json();
        assert_eq!(body["ok"], serde_json::json!(true));
        let snap_id = body["snapshot"]["snapshot_id"]
            .as_str()
            .expect("snapshot_id")
            .to_string();
        let snap_dir = body["snapshot"]["snapshot_dir"]
            .as_str()
            .expect("snapshot_dir")
            .to_string();
        let files = body["snapshot"]["files"].as_array().expect("files array");
        assert_eq!(files.len(), 2);
        assert!(
            files
                .iter()
                .all(|f| f["integrity_ok"] == serde_json::json!(true)
                    && f["size_bytes"].as_u64().unwrap_or(0) > 0)
        );

        let list_resp = send_http(
            &server,
            "GET",
            "/api/owner/backups",
            &[(config::OWNER_HEADER, secret)],
            &[],
        )
        .await;
        assert_eq!(list_resp.status, 200);
        let list_json = list_resp.json();
        assert_eq!(list_json["ok"], serde_json::json!(true));
        assert!(
            list_json["snapshots"]
                .as_array()
                .expect("snapshots array")
                .iter()
                .any(|s| s["snapshot_id"].as_str() == Some(snap_id.as_str()))
        );

        let _ = std::fs::remove_dir_all(&snap_dir);
    }

    user_pools.close().await;
    content_pools.close().await;
    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[tokio::test]
async fn data_registry_query_action_and_csrf_e2e() {
    use sanctuary_core::storage::data_registry::{
        AccessPolicy, ColumnSpec, ColumnType, OwnerNamespace, TableSpec,
    };

    let server = spawn_test_server().await;

    // 1. 注册一张声明式主题自定义表（公开读、登录写/删）
    let spec = TableSpec {
        name: "wishes".to_string(),
        read: AccessPolicy::Public,
        write: AccessPolicy::Authenticated,
        columns: vec![
            ColumnSpec {
                name: "author".to_string(),
                col_type: ColumnType::Text,
                required: true,
                default: None,
            },
            ColumnSpec {
                name: "message".to_string(),
                col_type: ColumnType::Text,
                required: true,
                default: None,
            },
        ],
    };
    server
        .state
        .data_registry
        .register_table(
            &server.state.content_pool,
            OwnerNamespace::Theme("demo".to_string()),
            spec,
        )
        .await
        .expect("register_table failed");

    // 2. 公开只读查询：初始为空列表
    let list_empty = send_http(
        &server,
        "GET",
        "/api/query/theme.demo.wishes.list",
        &[],
        &[],
    )
    .await;
    assert_eq!(list_empty.status, 200);
    assert_eq!(list_empty.json()["ok"], serde_json::json!(true));
    assert_eq!(
        list_empty.json()["data"]["items"].as_array().unwrap().len(),
        0
    );

    // 3. 未登录写入应被拒绝（401）
    let unauth_create = send_http(
        &server,
        "POST",
        "/api/action/theme.demo.wishes.create",
        &[("Content-Type", "application/json")],
        br#"{"author":"anon","message":"hi"}"#.as_slice(),
    )
    .await;
    assert_eq!(unauth_create.status, 401);

    // 注册一个普通访客获取 Cookie
    let boundary = "SanctuaryDataRegE2E";
    let ct = format!("multipart/form-data; boundary={boundary}");
    let reg_body = build_multipart_form(
        boundary,
        &[
            ("mode", "register"),
            ("username", "e2e_reg_user"),
            ("password", "R@eg749!Qz"),
        ],
    );
    let user_cookie = send_http(
        &server,
        "POST",
        "/login",
        &[("Content-Type", &ct)],
        &reg_body,
    )
    .await
    .session_cookie()
    .expect("user cookie");

    // 4. CSRF 拦截：Sec-Fetch-Site: cross-site 与不匹配 Origin 均返回 403
    let csrf_sfs = send_http(
        &server,
        "POST",
        "/api/action/theme.demo.wishes.create",
        &[
            ("Content-Type", "application/json"),
            ("Cookie", &user_cookie),
            ("Sec-Fetch-Site", "cross-site"),
        ],
        br#"{"author":"u","message":"x"}"#.as_slice(),
    )
    .await;
    assert_eq!(csrf_sfs.status, 403);

    let bad_origin = format!("{}://{}", "https", "evil.invalid");
    let csrf_origin = send_http(
        &server,
        "POST",
        "/api/action/theme.demo.wishes.create",
        &[
            ("Content-Type", "application/json"),
            ("Cookie", &user_cookie),
            ("Origin", &bad_origin),
        ],
        br#"{"author":"u","message":"x"}"#.as_slice(),
    )
    .await;
    assert_eq!(csrf_origin.status, 403);

    // 5. 同源登录写入 -> 单条查询 -> 更新 -> 删除
    let same_origin = format!("{}://{}", "http", "127.0.0.1:8080");
    let created = send_http(
        &server,
        "POST",
        "/api/action/theme.demo.wishes.create",
        &[
            ("Content-Type", "application/json"),
            ("Cookie", &user_cookie),
            ("Origin", &same_origin),
        ],
        br#"{"author":"e2e_reg_user","message":"hello v2"}"#.as_slice(),
    )
    .await;
    assert_eq!(created.status, 200, "create failed: {}", created.text());
    let created_id = created.json()["data"]["id"].as_i64().expect("created id");

    let fetched = send_http(
        &server,
        "GET",
        &format!("/api/query/theme.demo.wishes.get?id={created_id}"),
        &[],
        &[],
    )
    .await;
    assert_eq!(fetched.status, 200);
    assert_eq!(
        fetched.json()["data"]["item"]["message"],
        serde_json::json!("hello v2")
    );

    let updated = send_http(
        &server,
        "POST",
        "/api/action/theme.demo.wishes.update",
        &[
            ("Content-Type", "application/json"),
            ("Cookie", &user_cookie),
            ("Origin", &same_origin),
        ],
        format!(r#"{{"id":{created_id},"message":"updated v2"}}"#).as_bytes(),
    )
    .await;
    assert_eq!(updated.status, 200);
    assert_eq!(
        updated.json()["data"]["item"]["message"],
        serde_json::json!("updated v2")
    );

    let deleted = send_http(
        &server,
        "POST",
        "/api/action/theme.demo.wishes.delete",
        &[
            ("Content-Type", "application/json"),
            ("Cookie", &user_cookie),
            ("Origin", &same_origin),
        ],
        format!(r#"{{"id":{created_id}}}"#).as_bytes(),
    )
    .await;
    assert_eq!(deleted.status, 200);
    assert_eq!(deleted.json()["data"]["deleted"], serde_json::json!(true));

    // 6. 博主注册表内省端点对普通用户返回 403
    let owner_introspect_guest = send_http(
        &server,
        "GET",
        "/api/owner/data_registry",
        &[("Cookie", &user_cookie)],
        &[],
    )
    .await;
    assert_eq!(owner_introspect_guest.status, 403);
}

#[tokio::test]
async fn data_registry_policy_mute_and_runtime_contract_e2e() {
    use sanctuary_core::storage::data_registry::{
        AccessPolicy, ColumnSpec, ColumnType, OwnerNamespace, TableSpec,
    };

    let server = spawn_test_server().await;

    // 1. 注册仅已登录可读、仅博主可写的私有表
    server
        .state
        .data_registry
        .register_table(
            &server.state.content_pool,
            OwnerNamespace::Plugin("audit_demo".to_string()),
            TableSpec {
                name: "notes".to_string(),
                read: AccessPolicy::Authenticated,
                write: AccessPolicy::Owner,
                columns: vec![ColumnSpec {
                    name: "body".to_string(),
                    col_type: ColumnType::Text,
                    required: true,
                    default: None,
                }],
            },
        )
        .await
        .expect("register private table");

    // 注册登录可写表用于测试禁言拦截
    server
        .state
        .data_registry
        .register_table(
            &server.state.content_pool,
            OwnerNamespace::Theme("mute_demo".to_string()),
            TableSpec {
                name: "signs".to_string(),
                read: AccessPolicy::Public,
                write: AccessPolicy::Authenticated,
                columns: vec![ColumnSpec {
                    name: "nick".to_string(),
                    col_type: ColumnType::Text,
                    required: true,
                    default: None,
                }],
            },
        )
        .await
        .expect("register signs table");

    // 2. 访客读取 Authenticated 表返回 401，未注册 ID 返回 404
    let guest_read = send_http(
        &server,
        "GET",
        "/api/query/plugin.audit_demo.notes.list",
        &[],
        &[],
    )
    .await;
    assert_eq!(guest_read.status, 401);

    let missing_query = send_http(
        &server,
        "GET",
        "/api/query/theme.missing.tbl.list",
        &[],
        &[],
    )
    .await;
    assert_eq!(missing_query.status, 404);

    let missing_action = send_http(
        &server,
        "POST",
        "/api/action/theme.missing.tbl.create",
        &[("Content-Type", "application/json")],
        br#"{}"#.as_slice(),
    )
    .await;
    assert_eq!(missing_action.status, 404);

    // 3. 注册普通用户：可读 Authenticated 表（200），但写 Owner 表被拒（403）
    let boundary = "SanctuaryA2M5Boundary";
    let ct = format!("multipart/form-data; boundary={boundary}");
    let reg_body = build_multipart_form(
        boundary,
        &[
            ("mode", "register"),
            ("username", "e2e_a2m5_user"),
            ("password", "M5@Pass749!"),
        ],
    );
    let user_cookie = send_http(
        &server,
        "POST",
        "/login",
        &[("Content-Type", &ct)],
        &reg_body,
    )
    .await
    .session_cookie()
    .expect("user cookie");

    let auth_read = send_http(
        &server,
        "GET",
        "/api/query/plugin.audit_demo.notes.list",
        &[("Cookie", &user_cookie)],
        &[],
    )
    .await;
    assert_eq!(auth_read.status, 200);

    let non_owner_write = send_http(
        &server,
        "POST",
        "/api/action/plugin.audit_demo.notes.create",
        &[
            ("Content-Type", "application/json"),
            ("Cookie", &user_cookie),
        ],
        br#"{"body":"unauthorized"}"#.as_slice(),
    )
    .await;
    assert_eq!(non_owner_write.status, 403);

    // 4. 非 JSON 对象请求体返回 400
    let bad_body = send_http(
        &server,
        "POST",
        "/api/action/theme.mute_demo.signs.create",
        &[
            ("Content-Type", "application/json"),
            ("Cookie", &user_cookie),
        ],
        br#"["not-an-object"]"#.as_slice(),
    )
    .await;
    assert_eq!(bad_body.status, 400);

    // 5. 禁言状态下调用可写 Action 应返回 403
    let future_ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
        + 600;
    sqlx::query("UPDATE users SET muted_until = ?1 WHERE username = 'e2e_a2m5_user'")
        .bind(future_ts)
        .execute(&server.state.pool)
        .await
        .expect("mute user");

    let muted_action = send_http(
        &server,
        "POST",
        "/api/action/theme.mute_demo.signs.create",
        &[
            ("Content-Type", "application/json"),
            ("Cookie", &user_cookie),
        ],
        br#"{"nick":"muted"}"#.as_slice(),
    )
    .await;
    assert_eq!(muted_action.status, 403);

    // 5b. 无 Origin 时跨站 Referer 应被 CSRF 校验拦截（403）
    let bad_referer = format!("{}://{}/attack.html", "https", "evil.invalid");
    let csrf_referer = send_http(
        &server,
        "POST",
        "/api/action/theme.mute_demo.signs.create",
        &[
            ("Content-Type", "application/json"),
            ("Cookie", &user_cookie),
            ("Referer", &bad_referer),
        ],
        br#"{"nick":"csrf"}"#.as_slice(),
    )
    .await;
    assert_eq!(csrf_referer.status, 403);

    // 5c. 启用 live 特性时，IP 级禁言应同时拦截 Guest 与未禁言账号调用 Action
    #[cfg(feature = "live")]
    {
        server
            .state
            .data_registry
            .register_table(
                &server.state.content_pool,
                OwnerNamespace::Theme("pub_mute".to_string()),
                TableSpec {
                    name: "pings".to_string(),
                    read: AccessPolicy::Public,
                    write: AccessPolicy::Public,
                    columns: vec![ColumnSpec {
                        name: "msg".to_string(),
                        col_type: ColumnType::Text,
                        required: true,
                        default: None,
                    }],
                },
            )
            .await
            .expect("register public write table");

        // 解除账号级禁言，仅设置客户端 IP 级禁言
        sqlx::query("UPDATE users SET muted_until = 0 WHERE username = 'e2e_a2m5_user'")
            .execute(&server.state.pool)
            .await
            .expect("unmute user");
        server
            .state
            .live
            .set_ip_mute(&server.client_addr.ip().to_string(), future_ts);

        let guest_ip_muted = send_http(
            &server,
            "POST",
            "/api/action/theme.pub_mute.pings.create",
            &[("Content-Type", "application/json")],
            br#"{"msg":"guest-blocked"}"#.as_slice(),
        )
        .await;
        assert_eq!(guest_ip_muted.status, 403);

        let auth_ip_muted = send_http(
            &server,
            "POST",
            "/api/action/theme.mute_demo.signs.create",
            &[
                ("Content-Type", "application/json"),
                ("Cookie", &user_cookie),
            ],
            br#"{"nick":"auth-ip-blocked"}"#.as_slice(),
        )
        .await;
        assert_eq!(auth_ip_muted.status, 403);
    }

    // 6. 验证 runtime.js 暴露 A2-M4 声明式 Action 与 Query 运行时契约
    let (runtime_hash, _) = sanctuary_core::web::runtime::runtime_js_asset();
    let runtime_resp = send_http(
        &server,
        "GET",
        &format!("/static/runtime/{runtime_hash}.js"),
        &[],
        &[],
    )
    .await;
    assert_eq!(runtime_resp.status, 200);
    let runtime_js = runtime_resp.text();
    assert!(runtime_js.contains("invokeAction"));
    assert!(runtime_js.contains("sanctuary:action:success"));
    assert!(runtime_js.contains("/api/action/"));
    assert!(runtime_js.contains("/api/query/"));
}
