# Sanctuary Core

一个使用 **Rust + Axum + SQLite** 构建的单体个人博客与动态空间服务端：集成了说说 / 日志 / 相册发布、访客账号与留言板、背景音乐播放器、实时直播流广播、反 DDoS 限流、WebP 缩略图与外链图片本地缓存代理、以及可选的 X（Twitter）与 QQ 空间同步能力。

> 项目采用 **Library (`sanctuary_core`) + Binary (`src/main.rs`)** 分层架构，所有站点域名、博主身份与外观均通过配置文件驱动，可直接 Fork 并快速部署为自己的个人主页。

## 架构概览

```text
                       ┌───────────────────────────────────────┐
                       │         Client / Browser / Deck       │
                       └───────────────────┬───────────────────┘
                                           │ HTTPS (8443) / HTTP (8080) / WS
                                           ▼
                       ┌───────────────────────────────────────┐
                       │    anti_ddos_middleware (ddos.rs)     │
                       │  IP 滑窗限流 · 短期封禁 · 并发信号量   │
                       └───────────────────┬───────────────────┘
                                           ▼
                       ┌───────────────────────────────────────┐
                       │      Axum Router (src/lib.rs)         │
                       ├───────────────┬───────────┬───────────┤
                       │ SSR & 响应压缩 │ 认证与权限 │ 管理与同步 │
                       │ page / minify │ auth      │ admin     │
                       │ music / live  │ protocol  │ x / qzone │
                       └───────┬───────┴─────┬─────┴─────┬─────┘
                               │             │           │
                               ▼             ▼           ▼
                      ┌──────────────┐ ┌───────────┐ ┌───────────────┐
                      │ sanctuary.db │ │content.db │ │ owner_source/ │
                      │ 用户/会话/留言 │ │说说/日志/相册│ │ setting.json  │
                      └──────────────┘ └───────────┘ └───────────────┘
```

## 目录与模块说明

```text
sanctuary-core/
├── .github/workflows/
│   ├── ci.yml               # PR/Push 自动检查、单元测试与 rustdoc 严格校验
│   └── rustdoc.yml          # 自动生成 rustdoc 并部署至 GitHub Pages
├── Cargo.toml               # 包元数据与依赖定义
├── src/
│   ├── main.rs              # 二进制入口（仅调用 sanctuary_core::run()）
│   ├── lib.rs               # 路由装配、HTTPS/HTTP 启动、媒体缓存与安全辅助函数
│   ├── config.rs            # 运行配置（setting.json）与空间样式（zone_setting.toml）
│   ├── db.rs                # 用户、PBKDF2 密码哈希、Cookie 会话与留言板（sanctuary.db）
│   ├── content_db.rs        # 说说、日志、相册、评论、点赞与访问统计（content.db）
│   ├── page.rs              # SSR HTML 页面模板与动态渲染
│   ├── minify.rs            # HTML / 内联 CSS / 内联 JS 安全压缩器
│   ├── auth.rs              # 访客登录注册、博主鉴权、X OAuth 回调与头像上传
│   ├── admin.rs             # 管理后台、文件管理、系统监控与实时日志流
│   ├── ddos.rs              # 应用层按 IP 分桶限流、自动封禁与并发控制中间件
│   ├── music.rs             # 背景音乐列表扫描、上传与持久化管理
│   ├── live.rs              # WebSocket 实时直播状态管理与二进制分片广播
│   ├── protocol.rs          # 控制端与服务端的 WebSocket 同步协议定义
│   ├── logger.rs            # 结构化日志环形缓冲区与实时广播通道
│   ├── x_sync.rs            # 可选：X（Twitter）推文与引用卡片增量同步
│   └── qzone_sync.rs        # 可选：QQ 空间说说与图片同步
└── tests/
    └── core_tests.rs        # 集成测试套件
```

## 快速开始（Fork 部署指南）

### 1. 环境要求

- Rust `1.80+`（推荐使用 `rustup` 安装 stable 工具链）
- 可选：`curl`（启用 X 推文同步或外链图标拉取时需要）

### 2. 克隆与首次运行

```bash
git clone https://github.com/sankuchuari/sanctuary-core
cd sanctuary-core
cargo run --release
```

首次启动时程序会自动在运行目录生成：
- `setting.json`：服务监听端口、域名、博主账号与密钥配置
- `owner_source/zone_setting.toml`：站点名称、简介、配色与社交链接配置
- `database/sanctuary.db` 与 `database/content.db`：SQLite 数据文件（WAL 模式）

同时终端会打印一次自动生成的博主账号初始随机密码，登录后可在个人资料页修改。

### 3. 核心配置说明（`setting.json`）

```json
{
  "site_url": "",
  "http_port": 8080,
  "https_port": 8443,
  "owner_username": "admin",
  "owner_secret": "change-me-to-a-strong-random-secret",
  "x_bearer_token": "",
  "x_rss_url": "",
  "x_max_results": 20,
  "x_since_date": "19800101",
  "x_client_id": "",
  "x_client_secret": ""
}
```

| 字段 | 说明 |
| --- | --- |
| `site_url` | 站点规范访问地址（含协议与域名），用于 SEO `canonical`、`sitemap.xml` 与裸域跳转；留空则自动按请求 `Host` 推断 |
| `http_port` / `https_port` | HTTP 与 HTTPS 监听端口；当根目录存在 `fullchain.pem` 与 `privkey.pem` 时自动启用 HTTPS，并将 HTTP 跳转至 HTTPS |
| `owner_username` | 博主账号用户名（首次启动时自动创建） |
| `owner_secret` | 管理后台与 WebSocket 控制端鉴权密钥（请务必替换为高强度随机字符串） |
| `x_*` | 可选的 X 推文同步与 OAuth 登录配置，留空即可关闭 |

> `setting.json`、`owner_source/zone_setting.toml`、`*.pem` 与 `database/` 均已加入 `.gitignore`，不会误提交至公开仓库。

## 核心路由概览

| 路由 | 说明 |
| --- | --- |
| `GET /` | 站点首页（精选日志 + 说说时间线 + 音乐播放器） |
| `GET /diaries`、`/albums`、`/guestbook`、`/about` | 日志列表、相册画廊、访客留言板、关于页 |
| `GET /login`、`POST /login`、`POST /register` | 访客登录与注册 |
| `GET /admin` | 博主管理后台（内容、文件、日志与系统状态） |
| `GET /api/thumb`、`/api/ext_img` | 缩略图（WebP）生成与受限白名单外链图片代理缓存 |
| `GET /ws/live`、`/ws/deck` | 直播观众 WebSocket 与控制端同步 WebSocket |
| `GET /robots.txt`、`/sitemap.xml` | 搜索引擎索引与站点地图 |

## 本地测试与文档生成

运行全部单元测试与集成测试：

```bash
cargo test
```

本地生成并预览 Rustdoc 规范文档（开启警告即错误校验）：

```bash
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --document-private-items --open
```

## GitHub Pages 自动文档

仓库已内置 `.github/workflows/rustdoc.yml`，推送至 `main` 分支后会自动构建完整的 Rustdoc 并发布至 GitHub Pages。首次 Fork 后只需在仓库的 **Settings → Pages → Build and deployment → Source** 中选择 **GitHub Actions** 即可启用。
