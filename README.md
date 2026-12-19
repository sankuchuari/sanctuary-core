# Sanctuary Core

一个使用 **Rust + Axum + SQLite** 构建的单体个人博客与动态空间服务端：集成了说说 / 日志 / 相册发布、访客账号与留言板、匿名问答箱、背景音乐播放器、实时直播流广播、反 DDoS 限流、WebP 缩略图与外链图片本地缓存代理、以及可选的 X（Twitter）与 QQ 空间同步能力。

> 项目采用 **Library (`sanctuary_core`) + Binary (`src/main.rs`)** 分层架构，所有站点参数由 `setting.json` / `zone_setting.toml` 驱动，页面按实际网页独立拆分，样式按「整体渲染 / 背景 / 卡片 / 光标」独立拆分，可直接 Fork 并按需增减页面或定制视觉风格。

## 架构概览

```text
                       ┌───────────────────────────────────────┐
                       │         Client / Browser / Deck       │
                       └───────────────────┬───────────────────┘
                                           │ HTTPS / HTTP (默认 30087, 可配置) / WS
                                           ▼
                       ┌───────────────────────────────────────┐
                       │    anti_ddos_middleware (ddos.rs)     │
                       │  IP 滑窗限流 · 短期封禁 · 并发信号量   │
                       └───────────────────┬───────────────────┘
                                           ▼
                       ┌───────────────────────────────────────┐
                       │      Axum Router (src/lib.rs)         │
                       ├───────────────┬───────────┬───────────┤
                       │ SSR & 静态资产 │ 认证与权限 │ 管理与同步 │
                       │ page/ + assets│ auth      │ admin     │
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
│   ├── ci.yml                 # PR/Push 自动检查、单元测试与 rustdoc 严格校验
│   └── rustdoc.yml            # 自动生成 rustdoc 并部署至 GitHub Pages
├── Cargo.toml                 # 包元数据与依赖定义
├── src/
│   ├── main.rs                # 二进制入口（仅调用 sanctuary_core::run()）
│   ├── lib.rs                 # 路由装配、HTTPS/HTTP 启动、媒体缓存与安全辅助函数
│   ├── config.rs              # 运行配置（setting.json）与空间样式（zone_setting.toml）
│   ├── db.rs                  # 用户、PBKDF2 密码哈希、Cookie 会话与留言板（sanctuary.db）
│   ├── content_db.rs          # 说说、日志、相册、评论、点赞与访问统计（content.db）
│   ├── page/                  # 按网页实际页面拆分的 SSR 渲染模块
│   │   ├── mod.rs             # 模块入口、页面路由重导出、CSS/JS 静态资产拼装
│   │   ├── shell.rs           # 全站 HTML 外壳（顶栏、导航栏、SEO、博主 FAB、全局弹窗）
│   │   ├── cards.rs           # 共享卡片组件（说说/动态/日志预览卡片、评论区、弹幕墙）
│   │   ├── markdown.rs        # 服务端 Markdown / Front-Matter / 目录大纲渲染器
│   │   ├── common.rs          # 时间格式化、HTML 转义、媒体代理 URL 与鉴权工具
│   │   ├── home.rs            # 首页（/）、信息流分页（/api/home_feed）、动态详情
│   │   ├── moments.rs         # 说说时间线（/moments）与分页（/api/moments）
│   │   ├── logs.rs            # 日志列表（/logs）与日志详情（/log/:id）
│   │   ├── albums.rs          # 相册画廊（/albums）与相册详情（/album/:id）
│   │   ├── ama.rs             # 匿名问答箱（/ama）
│   │   ├── guestbook.rs       # 访客留言板（/guestbook）
│   │   ├── login.rs           # 登录 / 注册 / 个人资料与头像裁剪（/login）
│   │   ├── live.rs            # 实时直播间（/live）
│   │   ├── edit_moments.rs    # 博主说说发布与编辑页（/edit/moments）
│   │   ├── edit_diaries.rs    # 博主日志 Markdown 编辑器（/edit/diaries）
│   │   └── edit_albums.rs     # 博主相册创建与管理页（/edit/albums）
│   ├── assets/                # 独立拆分的前端样式与交互脚本（编译期打包并按内容哈希缓存）
│   │   ├── styles/
│   │   │   ├── base.css       # 整体渲染样式（M3 色相变量、全局布局、顶栏、表单、灯箱、播放器、开屏）
│   │   │   ├── background.css # 背景样式（#bgTrianglesCanvas 动态画布、主题切换过渡层）
│   │   │   ├── cards.css      # 卡片样式（.m3-card、.qz-moment-card 及 7 套主题皮肤、AMA/日志卡片）
│   │   │   └── cursor.css     # 光标样式（桌面端自定义白点 + 半透明模糊外环与交互态）
│   │   └── scripts/
│   │       ├── core.js        # 核心交互脚本（点赞评论、PJAX 导航、灯箱、色相切换、音乐播放器、开屏）
│   │       ├── background.js  # 动态背景画布脚本（低多边形几何网格动画与主题色联动）
│   │       └── cursor.js      # 自定义光标脚本（0 延迟白点跟随 + 惯性外环动效）
│   ├── minify.rs              # HTML / CSS / JS 安全压缩器
│   ├── auth.rs                # 访客登录注册、博主鉴权、X OAuth 回调与头像上传
│   ├── admin.rs               # 管理后台、文件管理、系统监控与实时日志流
│   ├── ddos.rs                # 应用层按 IP 分桶限流、自动封禁与并发控制中间件
│   ├── music.rs               # 背景音乐列表扫描、上传与持久化管理
│   ├── live.rs                # WebSocket 实时直播状态管理与二进制分片广播
│   ├── protocol.rs            # 控制端与服务端的 WebSocket 同步协议定义
│   ├── logger.rs              # 结构化日志环形缓冲区与实时广播通道
│   ├── x_sync.rs              # 可选：X（Twitter）推文与引用卡片增量同步
│   └── qzone_sync.rs          # 可选：QQ 空间说说与图片同步
└── tests/
    └── core_tests.rs          # 集成测试套件
```

## 网页结构与页面索引

所有页面均采用**统一外壳 + 独立页面正文**的服务端渲染管线：

```text
HTTP 请求
  └─▶ src/lib.rs（路由分发）
        └─▶ src/page/<page>.rs（查询数据并组装页面主体 HTML）
              ├─ 复用 src/page/cards.rs（卡片/评论/媒体网格）与 markdown.rs（正文渲染）
              └─ 调用 src/page/shell.rs::m3_shell() 包裹全站外壳
                   ├─ 顶部导航栏：shell::nav_grid_html(active_tab)
                   ├─ 全站样式：/static/shell-css/<hash>.css（由 styles/*.css 合并压缩）
                   └─ 全站脚本：/static/shell-js/<hash>.js（由 scripts/*.js 合并压缩）
```

### 公开页面索引

| 页面 | 路由 | 源文件 | 入口函数 | 说明 |
| --- | --- | --- | --- | --- |
| 首页 | `GET /`、`GET /api/home_feed` | `src/page/home.rs` | `index_page`、`api_home_feed` | 博主名片、简介、留言弹幕墙与混合时间流（支持分页加载） |
| 动态详情 | `GET /activity/:id` | `src/page/home.rs` | `activity_detail_page` | 单条动态的独立详情与评论视图 |
| 说说时间线 | `GET /moments`、`GET /api/moments` | `src/page/moments.rs` | `moments_page`、`api_moments_page` | 说说按月归档筛选、主题皮肤渲染与无限加载 |
| 日志列表与详情 | `GET /logs`、`GET /log/:id` | `src/page/logs.rs` | `logs_page`、`log_detail_page` | 日志归档列表、Markdown 正文、自动目录大纲与 SEO 结构化数据 |
| 相册画廊与详情 | `GET /albums`、`GET /album/:id` | `src/page/albums.rs` | `albums_page`、`album_detail_page` | 相册封面瀑布流、照片详情、内联描述编辑与灯箱浏览 |
| 匿名问答箱 | `GET /ama` | `src/page/ama.rs` | `ama_page` | 访客匿名提问、双列瀑布流展示与博主回复 |
| 访客留言板 | `GET /guestbook` | `src/page/guestbook.rs` | `guestbook_page` | 访客留言提交、表情选择与列表展示 |
| 登录与个人设置 | `GET /login` | `src/page/login.rs` | `login_page` | 登录注册、头像裁剪上传、X 账号绑定与资料修改 |
| 实时直播间 | `GET /live` | `src/page/live.rs` | `live_page` | 基于 WebSocket (`/ws/live`) 的低延迟实时画面播放页 |

### 博主编辑与后台页面索引

| 页面 | 路由 | 源文件 | 入口函数 | 说明 |
| --- | --- | --- | --- | --- |
| 说说编辑器 | `GET /edit/moments` | `src/page/edit_moments.rs` | `edit_moments_page` | 博主发布/编辑说说、多图/视频上传与卡片皮肤选择 |
| 日志编辑器 | `GET /edit/diaries` | `src/page/edit_diaries.rs` | `edit_diaries_page` | 博主双栏 Markdown 编辑器、实时预览与工具栏 |
| 相册编辑器 | `GET /edit/albums` | `src/page/edit_albums.rs` | `edit_albums_page` | 博主创建相册与批量上传照片 |
| 系统管理后台 | `GET /admin` | `src/admin.rs` | `admin_page` | 配置管理（`setting.json` / `zone_setting.toml`）、文件浏览、系统监控与实时日志 |

### 共享渲染组件索引

| 文件 | 核心内容 |
| --- | --- |
| `src/page/mod.rs` | 统一导出所有页面函数，通过 `shell_css_asset()` 与 `shell_js_asset()` 拼装并按内容哈希缓存静态资源 |
| `src/page/shell.rs` | `m3_shell` / `m3_shell_with_seo`（全站框架与 SEO）、`nav_grid_html`（主导航栏）、`owner_fab_html`（博主快捷操作按钮）、全局确认/删除弹窗 |
| `src/page/cards.rs` | `render_moment_card`、`render_activity_card`、`render_diary_preview_card`、`render_media_grid`、`render_comments_section`、`render_marquee_wall` |
| `src/page/markdown.rs` | `parse_diary_front_matter`、`build_log_toc_aside`、`render_markdown_ssr`、`strip_markdown_plain` |
| `src/page/common.rs` | `escape_html`、UTC+8 时间格式化、缩略图与外链图片代理 URL、登录/博主态鉴权、社交平台图标 |

## 样式与视觉效果索引

全站样式与交互脚本已按职责独立拆分至 `src/assets/`，编译时由 `src/page/mod.rs` 自动合并压缩并生成带内容哈希的强缓存路径（修改后重新编译即自动刷新浏览器缓存）：

| 样式分类 | 样式文件（CSS） | 配套脚本（JS） | 负责范围与关键选择器 |
| --- | --- | --- | --- |
| **整体渲染样式** | `src/assets/styles/base.css` | `src/assets/scripts/core.js` | Material 3 全局色相 `--brand-hue`、明暗模式色阶（`html[data-theme="dark"]`）、容器 `.container`、顶栏与导航、色调调节浮层、富文本与代码高亮、表单、灯箱、视频控件、音乐播放器、开屏动画 `#sanctuarySplash` |
| **背景样式** | `src/assets/styles/background.css` | `src/assets/scripts/background.js` | 全屏动态几何三角形画布 `#bgTrianglesCanvas`（移动端自动隐藏）与主题切换 `::view-transition` 过渡层 |
| **卡片样式** | `src/assets/styles/cards.css` | `src/page/cards.rs`（SSR 类名输出） | 通用卡片 `.m3-card`、说说卡片 `.qz-moment-card` 及 7 套主题皮肤、AMA 瀑布流 `.ama-masonry`、媒体九宫格 `.qz-media-grid`、评论区、日志预览卡片 `.log-preview-card`、长列表 `content-visibility: auto` 优化 |
| **光标样式** | `src/assets/styles/cursor.css` | `src/assets/scripts/cursor.js` | 桌面端精细指针下的自定义光标：`html.has-custom-cursor`、`#sanctuaryCursorDot`（中心白点）、`#sanctuaryCursorRing`（半透明模糊外环）及 `.hovering` / `.pressing` 交互态 |

### 内置说说卡片主题皮肤（`styles/cards.css`）

在 `owner_source/zone_setting.toml` 中设置 `moment_card_style`（或发布说说/提问时单条指定）即可切换以下内置皮肤：

| 配置值 | 视觉主题 | CSS 类名（位于 `src/assets/styles/cards.css`） |
| --- | --- | --- |
| `default` | 默认 Material 3 质感 | `.qz-moment-card` |
| `stars` | 星辰（深蓝星芒闪烁） | `.qz-moment-card.qz-style-stars` |
| `ocean` | 海洋（流动波光渐变） | `.qz-moment-card.qz-style-ocean` |
| `sunshine` | 阳光（暖金光晕脉动） | `.qz-moment-card.qz-style-sunshine` |
| `snow` | 飘雪（冰蓝微雪飘落） | `.qz-moment-card.qz-style-snow` |
| `rain` | 垂雨（青灰细雨丝） | `.qz-moment-card.qz-style-rain` |
| `sakura` | 樱落（粉樱花瓣飘散） | `.qz-moment-card.qz-style-sakura` |
| `meadow` | 草甸（清风嫩绿光晕） | `.qz-moment-card.qz-style-meadow` |

## Fork 开发者自定义指南

### 1. 新增一个自定义页面

1. **创建页面文件**：在 `src/page/` 下新建 `my_page.rs`，编写 `pub async fn my_page(...) -> Html<String>`，并用 `m3_shell("页面标题", &zone.display_blog_name(), &right_btn, &body)` 包裹内容。
2. **导出模块**：在 `src/page/mod.rs` 中添加 `mod my_page;` 与 `pub use my_page::my_page;`。
3. **注册路由**：在 `src/lib.rs` 的 Axum `Router` 中添加 `.route("/my-page", get(page::my_page))`。
4. **添加导航入口**（可选）：在 `src/page/shell.rs` 的 `nav_grid_html()` 中加入对应导航链接即可自动接入 PJAX 无刷新切换。

### 2. 删除或隐藏不需要的页面

- **仅隐藏入口**：在 `src/page/shell.rs` 的 `nav_grid_html()` 中移除对应导航项。
- **彻底移除页面**：在 `src/lib.rs` 移除对应 `.route(...)`，在 `src/page/mod.rs` 移除模块声明与导出，并删除对应的 `src/page/<page>.rs` 文件。

### 3. 修改全局主题、背景、卡片与光标

- **修改默认主色调**：编辑 `src/assets/styles/base.css` 顶部的 `--brand-hue: 32;`（0–360 色相角）及 `html[data-theme="dark"]` 色阶；同时可在 `src/assets/scripts/core.js` 中搜索 `sanctuary_hue` 同步调整默认色相值。
- **更换或关闭动态背景**：
  - 改为静态纯色/壁纸背景：编辑 `src/assets/styles/background.css`（隐藏 `#bgTrianglesCanvas` 或为 `body` 设置背景图），并可清空或修改 `src/assets/scripts/background.js`。
  - 调整几何网格密度或颜色：直接修改 `src/assets/scripts/background.js` 中的 `cell` 与绘制逻辑。
- **新增或修改卡片样式**：在 `src/assets/styles/cards.css` 中新增 `.qz-moment-card.qz-style-<name>` 规则，并在 `src/config.rs` 的 `ZoneSetting::normalize_card_style` 中注册名称即可。
- **修改或关闭自定义光标**：修改 `src/assets/styles/cursor.css` 中的 `#sanctuaryCursorDot` / `#sanctuaryCursorRing` 尺寸与颜色，或直接注释 `src/page/mod.rs` 中对 `cursor.css` / `cursor.js` 的拼接以恢复系统原生光标。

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
- `setting.json`：服务监听端口、域名、博主账号与密钥、安全/压缩/同步参数配置
- `owner_source/zone_setting.toml`：站点名称、简介、配色与社交链接配置
- `zone_source/database/sanctuary.db` 与 `zone_source/database/content.db`：SQLite 数据文件（WAL 模式）

同时终端会打印一次自动生成的博主账号初始随机密码，登录后可在个人资料页修改。

### 3. 核心配置说明（`setting.json`）

所有运行期与部署适配参数均统一由根目录 `setting.json` 管理（且全部具备默认值，旧版配置文件可无缝升级）：

```json
{
  "site_url": "",
  "server_host": "0.0.0.0",
  "server_port": 30087,
  "enable_ipv6": true,
  "owner_username": "owner_name",
  "owner_secret": "change-me-to-a-strong-random-secret",
  "tls_cert_path": "",
  "tls_key_path": "",
  "max_body_mb": 10,
  "max_upload_mb": 512,
  "enable_html_minify": true,
  "enable_compression": true,
  "ddos_enabled": true,
  "ddos_max_concurrent": 512,
  "ddos_global_max_req": 180,
  "ddos_global_window_secs": 10,
  "ddos_auth_max_req": 15,
  "ddos_auth_window_secs": 60,
  "ddos_write_max_req": 30,
  "ddos_write_window_secs": 60,
  "ddos_ban_strikes": 5,
  "ddos_ban_secs": 300,
  "spam_max_per_min": 10,
  "spam_max_per_5min": 25,
  "spam_mute_secs": 7200,
  "ntp_servers": ["ntp.ntsc.ac.cn", "ntp.aliyun.com", "time.apple.com", "pool.ntp.org"],
  "ntp_sync_interval_secs": 900,
  "ext_img_allowed_hosts": [],
  "supabase_url": "",
  "supabase_publishable_key": "",
  "x_username": "",
  "x_bearer_token": "",
  "x_rss_url": "",
  "x_max_results": -1,
  "x_since_date": "19800101",
  "x_sync_interval_secs": 180,
  "qq_number": "",
  "qq_password": "",
  "qzone_chromium_path": "",
  "qzone_base_url": "https://user.qzone.qq.com",
  "qzone_moments_max": -1,
  "qzone_diaries_max": -1,
  "qzone_albums_max": -1,
  "qzone_since_date": "19800101",
  "qzone_media_album_name": "说说和日志相册",
  "qzone_sync_interval_secs": 1800
}
```

| 分类 | 字段 | 说明 | 生效方式 |
| --- | --- | --- | --- |
| 站点与网络 | `site_url`、`server_host`、`server_port`、`enable_ipv6` | 规范域名、IPv4 监听地址（默认 `0.0.0.0`）、监听端口（默认 `30087`）与 IPv6 双栈开关 | `site_url` 热更新，其余需重启 |
| TLS 与凭据 | `tls_cert_path`、`tls_key_path`、`owner_username`、`owner_secret` | PEM 证书/私钥路径（同时填写时自动启用 HTTPS）及博主账号与后台密钥 | 需重启 |
| 传输与体积 | `max_body_mb`、`max_upload_mb`、`enable_html_minify`、`enable_compression` | 普通请求/文件上传上限（MB）、HTML 压缩与 Brotli/Gzip 文本压缩开关 | 需重启 |
| 反 DDoS 限流 | `ddos_enabled`、`ddos_max_concurrent`、`ddos_*_max_req`、`ddos_*_window_secs`、`ddos_ban_*` | 应用层按 IP 分桶滑窗限流（全局/认证/写入）、并发信号量上限与短期封禁策略 | 需重启 |
| 反刷屏保护 | `spam_max_per_min`、`spam_max_per_5min`、`spam_mute_secs` | 访客 1 分钟/5 分钟发言阈值（`<= 0` 关闭）与自动禁言秒数（默认 7200 秒） | 热更新 |
| 校时与图床代理 | `ntp_servers`、`ntp_sync_interval_secs`、`ext_img_allowed_hosts` | NTP 标准时间服务器与轮询间隔、额外允许 `/api/ext_img` 代理缓存的域名（`.` 开头为后缀匹配） | 热更新 |
| 第三方与同步 | `supabase_*`、`x_*`、`qq_*`、`qzone_*` | 可选的 Supabase OAuth、X（Twitter）与 QQ 空间同步开关、数量上限与轮询间隔 | 热更新 |

> `setting.json`、`owner_source/zone_setting.toml`、`*.pem` 与 `zone_source/` 均已加入 `.gitignore`，不会误提交至公开仓库。

## 核心辅助接口概览

| 路由 | 说明 |
| --- | --- |
| `GET /static/shell-css/:hash.css`、`GET /static/shell-js/:hash.js` | 带内容哈希的全站合并压缩样式与脚本（长效强缓存） |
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
