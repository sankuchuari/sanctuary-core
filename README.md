# Sanctuary Core

基于 **Rust + Axum + SQLite (`sqlx`)** 构建的个人博客与数字空间引擎。内置原生 `rustls` TLS 支持、管理后台 GUI、QQ 空间 / X（Twitter）内容同步、音乐播放（含 `.ncm` 解密）、HTML/CSS/JS 自动压缩、多层安全防护与动态 SEO 元标签。

## 核心特性

- **高性能单文件后端**：Rust (`edition = 2024`) + `axum 0.7` + `tokio` + `sqlx 0.8` (SQLite)，零外部运行时依赖，可编译为独立可执行文件直接部署。
- **Material 3 风格前端**：
  - 服务端直出 HTML，支持日间 / 夜间主题与自定义色相。
  - 动态说说（多种卡片风格）、长文日志（Markdown 渲染 + 代码高亮）、相册与视频、问答互动与音乐播放器。
  - **自定义光标**：隐藏系统原生光标，白点零延迟 1:1 跟随（无 CSS `transform` 过渡延迟），搭配高帧率自适应（`dt` 指数平滑）毛玻璃外环与速度动态模糊/拉伸动效（仅在支持 `hover: hover` 和 `pointer: fine` 的桌面指针设备启用）。
- **多源内容同步**：
  - **QQ 空间同步（`src/qzone_sync.rs`）**：通过无头 Chrome / Chromium CDP 自动检测登录态、索引私密媒体相册并同步说说、日志与多媒体文件（支持 Windows `taskkill` 清理进程树防止锁文件泄漏）。
  - **X（Twitter）同步（`src/x_sync.rs`）**：支持 X API v2 / RSS 拉取新推文并入库展示。
- **媒体处理与音乐**：
  - `src/music.rs`：支持音频播放列表及网易云 `.ncm` 格式解密（`ncmdump`）。
  - 图片/视频缩略图接口 `/api/thumb`：独立并发信号量、自适应压缩与 `Cache-Control` 强缓存，适配 CDN 边缘缓存。
- **安全与抗压**：
  - **密码安全（`src/db.rs`）**：`PBKDF2-HMAC-SHA256`（120,000 次迭代 + 16 字节随机盐）存储，兼容旧哈希平滑自动升级。
  - **管理鉴权（`src/admin.rs`）**：基于随机 64 位十六进制会话 Token 的 Cookie 鉴权（含过期回收、退出吊销、常量时间比较、TLS 下自动启用 `Secure`）。
  - **防 DDoS 限流（`src/ddos.rs`）**：按 IP 的有界内存滑动窗口限流（全局 / 鉴权 / 写入分级阈值）、触发阈值自动短期封禁、并发信号量保护。
  - **HTTP 安全头与防注入（`src/main.rs`）**：内置 HSTS、CSP、`X-Content-Type-Options`、`X-Frame-Options`、`Referrer-Policy`、`Permissions-Policy`，以及 SSRF 与路径穿越防护。
- **前端压缩与 SEO**：
  - `src/minify.rs`：自动剥离 HTML/CSS/JS 注释与冗余空白。
  - 动态输出 `<title>`、`meta[name="description"]`、`meta[name="robots"]`、Open Graph（`og:*`）、Twitter Card（`twitter:*`），并提供动态 `/sitemap.xml` 与 `/robots.txt`。
- **原生 TLS 支持**：通过 `axum-server` + `rustls` 直接加载证书文件，支持 IPv4 / IPv6 双栈监听（默认端口 `30087`）。

## 目录结构

```text
sanctuary-core/
├── Cargo.toml            # 项目元数据与 Rust 依赖配置
├── LICENSE               # BSD 3-Clause 开源协议
├── src/
│   ├── main.rs           # 服务入口、路由注册、安全中间件、TLS、/sitemap.xml 与 /robots.txt
│   ├── config.rs         # 配置读写（setting.json 与 owner_source/zone_setting.toml）
│   ├── db.rs             # 用户数据库与 PBKDF2 密码哈希逻辑
│   ├── content_db.rs     # 博客内容 SQLite 存储与查询
│   ├── admin.rs          # 管理后台 API 与会话 Cookie 鉴权
│   ├── auth.rs           # 鉴权辅助定义
│   ├── ddos.rs           # 有界内存滑动窗口限流与并发保护中间件
│   ├── minify.rs         # HTML / 内联 CSS / 内联 JS 压缩器
│   ├── page.rs           # 前端 HTML 模板、样式表、脚本与动态 SEO 元标签
│   ├── music.rs          # 音乐播放与 .ncm 解密模块
│   ├── qzone_sync.rs     # QQ 空间 CDP 同步模块
│   ├── x_sync.rs         # X（Twitter）同步模块
│   ├── live.rs           # 实时状态 / WebSocket 相关逻辑
│   ├── logger.rs         # 统一日志输出
│   └── protocol.rs       # 协议与数据结构定义
├── admin-gui/            # 管理后台界面资源
├── owner_source/         # 博主公开配置（zone_setting.toml）、头像等
├── user_source/          # 访客上传 / 公共静态资源
└── zone_source/          # 运行期数据库与同步媒体文件（不纳入 Git）
```

## 快速开始

### 环境要求

- Rust 工具链（支持 `edition = 2024`）
- 可选：`ffmpeg`（用于视频缩略图生成）
- 可选：Chrome / Chromium（仅在启用 QQ 空间同步时需要）

### 编译与运行

```bash
cd sanctuary-core
cargo build --profile release
./target/release/sanctuary-core
```

首次启动时，若运行目录缺少配置文件，程序会自动生成默认模板：

- `setting.json`：服务密钥、同步参数与 TLS 证书路径等敏感配置
- `owner_source/zone_setting.toml`：博客名称、昵称、简介、社交链接、卡片风格等公开配置

启动后默认监听 `30087` 端口，管理后台地址为 `/admin`。

## 配置说明

### `setting.json`（运行期敏感配置，请勿提交到仓库）

| 字段 | 说明 |
| --- | --- |
| `owner_username` | 博主管理员用户名 |
| `owner_secret` | 管理员密钥（**生产环境请务必替换为高强度随机值**） |
| `tls_cert_path` / `tls_key_path` | 可选，`rustls` TLS 证书链与私钥路径（留空则使用 HTTP） |
| `x_username` / `x_bearer_token` / `x_rss_url` | X（Twitter）同步相关配置 |
| `x_max_results` / `x_since_date` | X 同步条数上限（`0` 无上限，`-1` 关闭）与起始日期（`yyyymmdd`） |
| `qq_number` / `qq_password` / `qzone_base_url` | QQ 空间同步账号与入口地址 |
| `qzone_chromium_path` | 可选，自定义 Chrome / Chromium 可执行文件路径 |
| `qzone_moments_max` / `qzone_diaries_max` / `qzone_albums_max` | 说说 / 日志 / 相册抓取上限 |
| `qzone_since_date` / `qzone_media_album_name` | QQ 空间同步起始日期与私密媒体相册名称 |
| `supabase_url` / `supabase_publishable_key` | 可选，外部 Supabase 服务配置 |

### `owner_source/zone_setting.toml`（公开资料配置）

```toml
blog_name = "Sanctuary"
nickname = "owner_name"
avatar = "avatar.jpg"
badge = ""
bio = "偶尔写代码，经常记录生活。"
intro_md = """
# hi
你好
"""
moment_card_style = "rain"

[[socials]]
name = "GitHub"
url = ""
```

## 部署建议

1. **独立目录运行**：将编译产物 `sanctuary-core`（或 Windows 下的 `sanctuary-core.exe`）与 `setting.json`、`owner_source/`、`user_source/`、`zone_source/` 放在同一运行目录下。程序会自动以可执行文件所在目录作为数据根目录。
2. **后台保活**：
   - **Windows**：可通过 Windows 服务、计划任务或 WMI（`Win32_Process.Create`）后台常驻运行，避免 SSH 会话断开时被终止。
   - **Linux**：建议使用 `systemd` 托管服务并配置 `Restart=always`。
3. **CDN 与缓存**：若前置 Cloudflare 等 CDN，建议对 `/api/thumb*` 配置基于源站 `Cache-Control` 头的边缘缓存规则，以显著降低回源缩略图耗时。
4. **安全提示**：
   - 切勿将 `setting.json`、`privkey.pem`、`fullchain.pem`、`zone_source/` 或任何含凭据的文件提交到版本库。
   - 首次部署务必修改默认 `owner_secret`。

## 许可证

本项目基于 **BSD 3-Clause License**（`BSD-3-Clause`）开源，详见仓库根目录的 `LICENSE` 文件。
