# Sanctuary Core 使用说明

## 目录

1. [说说、日志的发表与相册创建/删除逻辑](#1-说说日志的发表与相册创建删除逻辑)
2. [个人资料的设置](#2-个人资料的设置)
3. [使用 OBS 通过 RTMP / SRT 推流](#3-使用-obs-通过-rtmp--srt-推流)
4. [配置文件参数与配置规则](#4-配置文件参数与配置规则)
5. [纯命令行模式（`-nogui`）与 Daemon / CLI 分离](#5-纯命令行模式-nogui与-daemon--cli-分离)

## 1. 说说、日志的发表与相册创建/删除逻辑

### 1.1 登录博主账号
- 通过安装向导设置好 `owner_username` 与 `owner_password` 后，访问站点的 `/login` 页面使用博主账号登录（若以开发/便携方式首次直接运行，启动日志中会打印一次自动生成的初始随机密码，登录后请及时修改）。
- 仅登录**博主账号**后才具备发布、编辑与删除说说、日志、相册的权限。

### 1.2 发表与管理说说（Moments）
- **入口**：登录博主账号后进入 `/edit/moments`。
- **支持内容**：支持纯文本以及多张图片、视频附件（支持 `jpg/jpeg/png/gif/webp/avif/heic/heif/jxl` 与 `mp4/webm/mov/m4v/mkv`，视频会自动通过本机 `ffmpeg` 生成缩略图封面）。
- **存储与联动**：发布后会在持久化数据目录的 `zone_source/text/<uid>/` 下保存 `content.txt`、配图与 `comments.json`，并同步写入 `zone_content.db` 的 `moments` 表与首页混合动态流 `activities` 表。
- **编辑与删除**：支持在线编辑正文与配图（保持原有发布时间排序并记录更新时间）；删除说说时会**级联清理**对应磁盘目录、配图文件、首页动态及所有关联评论。

### 1.3 发表与管理日志（Diaries）
- **入口**：登录博主账号后进入 `/edit/diaries`。
- **支持内容**：采用 **Markdown** 编写，支持在顶部使用 YAML Frontmatter 指定 `title` 与 `description`/`summary`；若未填写 Frontmatter，系统会自动提取正文首行非空文本作为标题，并截取后续正文作为摘要（最多 120 字）。
- **编辑与删除**：支持随时在线修订并实时同步到 `content.md` 与数据库；删除日志会级联移除磁盘目录、关联动态及评论。

### 1.4 相册的创建与删除逻辑（Albums）
- **创建相册**：进入 `/edit/albums`，填写**相册名称**（必填）、相册简介（可选）并上传照片或视频。系统会在 `zone_source/image/<uid>/` 创建独立目录，写入 `albums` 表，并在首页生成一条「新建相册」动态。
- **追加照片与编辑描述**：可向已有相册持续追加新照片（自动更新照片总数并在首页生成一条「向相册更新了 N 张照片」的独立动态），也可为相册内任意单张照片添加或修改文字描述。
- **两阶段删除逻辑（回收站机制）**：
  1. **普通删除（软删除 → 移入回收站）**：在相册列表删除相册时，系统仅在数据库中标记 `deleted_at` 时间戳，将其从公开列表隐藏并移入**相册回收站**，**不会立即删除磁盘上的照片文件**。
  2. **从回收站恢复**：在回收站中点击「恢复」即可清除删除标记，相册及全部照片立即恢复正常展示。
  3. **彻底删除（永久不可恢复）**：在回收站中执行**彻底删除**后，系统将永久移除磁盘上的 `zone_source/image/<uid>/` 目录及媒体文件，并清理数据库中的相册记录、关联动态与评论。
- **单张照片与相册动态的删除区别**：
  - 在相册动态中点击单张照片的移除按钮，会从相册列表与该动态中移除对应照片。
  - 删除首页的一条相册动态时，可选择是否勾选「同时删除关联媒体」：不勾选仅移除该条动态，相册与照片不受影响；勾选则会同步删除该动态对应的磁盘照片并更新相册计数。

## 2. 个人资料的设置

个人资料分为**站点公开资料**与**账号安全资料**两类：

1. **站点公开资料（`owner_source/zone_setting.toml`）**
   - 可在网页端空间设置中修改，也可在客户端原生 GUI 的 **「设置」** 页面编辑保存，**修改后即时生效**。
   - 包含：博客标题（`blog_name`）、博主昵称（`nickname`）、身份徽章（`badge`）、短简介（`bio`）、Markdown 自我介绍（`intro_md`）、说说卡片风格（`moment_card_style`，支持 `default` / `rain` / `snow` / `sakura` / `stars` / `ocean` / `sunshine` / `meadow`）以及社交链接列表（`[[socials]]`，填入 `url` 后自动识别平台名并抓取缓存图标）。
   - **头像设置**：上传新头像会保存至 `owner_source/avatar.jpg`，系统自动居中裁剪并更新圆形 `favicon.ico` 与 `favicon-96.png`，同时同步更新历史评论和点赞记录中的头像显示。
2. **账号安全资料（`sanctuary.db`）**
   - 登录状态下访问 `/login` 进入个人资料页，可修改用户名（2–24 字符，自动同步历史留言与评论名称）、修改密码（需验证原密码，新密码至少 8 位且同时包含大小写字母、数字与标点符号，不能包含连续 3 位数字或字母）、更换访客头像或绑定 X 账号。

## 3. 使用 OBS 通过 RTMP / SRT 推流

Sanctuary Core 内置 **RTMP（TCP）** 与 **SRT v5（UDP）** 推流接入服务，观众端自动适配 WebRTC（WHEP）、LL-HLS 与 HTTP-FLV 播放。推流前请确保防火墙与路由器放行对应端口（默认 RTMP 为 TCP `1935`，SRT 为 UDP `9000`）。

### 3.1 获取推流密钥
查看 `setting.json` 中的 `live_stream_key`；若该项留空，则自动回退使用 `owner_secret`。以下示例假设服务器地址为 `<你的服务器IP或域名>`，推流密钥为 `<你的推流密钥>`。

### 3.2 RTMP 推流示例（兼容性最佳）
打开 OBS Studio → **设置 → 直播**：
- **服务**：`自定义...`（Custom...）
- **服务器（Server）**：`rtmp://<你的服务器IP或域名>:1935/live`
- **推流码（Stream Key）**：`<你的推流密钥>`（亦支持 `stream?key=<你的推流密钥>` 或 `stream?token=<你的推流密钥>`）

### 3.3 SRT 推流示例（低延迟、弱网抗丢包）
打开 OBS Studio → **设置 → 直播**：
- **服务**：`自定义...`（Custom...）
- **服务器（Server）**：`srt://<你的服务器IP或域名>:9000?streamid=#!::r=<你的推流密钥>,m=publish`
- **推流码（Stream Key）**：**留空**

### 3.4 推荐编码参数（OBS 设置 → 输出 → 直播）

| 参数 | 推荐值 | 说明 |
| :--- | :--- | :--- |
| **视频编码器** | `x264` / `NVENC H.264` / `Apple VT H264` | 必须使用 H.264 |
| **码率控制** | `CBR`（推荐 `2500–6000 Kbps`） | 恒定码率，画面与延迟更稳定 |
| **关键帧间隔** | `1 秒` 或 `2 秒` | 加快观众首帧加载速度 |
| **最大 B 帧** | **`0`** | **关键设置**：WebRTC 不支持 B 帧重排，设为 `0` 可避免画面抖动 |
| **配置（Profile）** | `baseline` 或 `main` | 兼顾多端浏览器解码兼容 |
| **微调（Tune）** | `zerolatency`（仅 x264） | 降低编码器内部缓冲 |
| **音频** | `AAC`，`48 kHz`，`128–160 Kbps` | 服务端自动封装并兼容多协议播放 |

开始推流后，访问 `http(s)://<服务器地址>:<server_port>/live` 即可观看直播与互动弹幕。

## 4. 配置文件参数与配置规则

### 4.1 `setting.json` 参数说明

| 分组 | 参数名 | 默认值 | 生效方式 | 作用与规则 |
| :--- | :--- | :--- | :--- | :--- |
| **站点与网络** | `site_url` | `""` | 热重载 | 站点规范网址（不含末尾 `/`），用于 `sitemap.xml` 与规范链接。 |
| | `style_pack` | `"Material-Design-3"` | 热重载 | 当前启用的样式包名称（对应 `styles/` 下目录名或 `.style` 包名）。 |
| | `language` | `"auto"` | 热重载 | 软件界面与命令行语言：`"auto"`（跟随系统语言，中文含繁简均显示中文，其余显示英文）、`"zh"` 或 `"en"`。 |
| | `server_host` | `"0.0.0.0"` | 需重启 | IPv4 绑定地址；仅限本机访问可设为 `127.0.0.1`。 |
| | `server_port` | `30087` | 需重启 | HTTP/HTTPS 服务端口（范围 `1–65535`，推荐 `1024+`）。 |
| | `enable_ipv6` | `true` | 需重启 | 是否启用 `[::]` IPv6/双栈监听。 |
| | `tls_cert_path` / `tls_key_path` | `""` | 需重启 | PEM 格式证书与私钥路径；两项均填写且文件有效时自动启用 HTTPS。 |
| **博主鉴权** | `owner_username` | `"owner_name"` | 热重载 | 博主登录用户名（2–24 字符）。 |
| | `owner_secret` | `"owner-local-dev-secret"` | 热重载 | 管理通信密钥及默认推流密钥，**生产环境请替换为高熵随机密钥**。 |
| **性能与上传** | `max_body_mb` | `10` | 需重启 | 普通接口请求体大小上限（MB）。 |
| | `max_upload_mb` | `512` | 需重启 | 单次媒体/音乐上传大小上限（MB）。 |
| | `enable_html_minify` | `true` | 热重载 | 是否启用响应 HTML 轻量压缩。 |
| | `enable_compression` | `true` | 热重载 | 是否启用 Brotli / Gzip 文本压缩。 |
| **抗 DDoS 防护** | `ddos_enabled` | `true` | 热重载 | 是否启用内置分片限流中间件。 |
| | `ddos_max_concurrent` | `512` | 热重载 | 全局最大并发请求数。 |
| | `ddos_global_max_req` / `ddos_global_window_secs` | `180` / `10` | 热重载 | 单 IP 全局窗口最大请求数与时间窗口（秒）。 |
| | `ddos_auth_max_req` / `ddos_auth_window_secs` | `15` / `60` | 热重载 | 单 IP 登录/注册等鉴权接口限流阈值与窗口（秒）。 |
| | `ddos_write_max_req` / `ddos_write_window_secs` | `30` / `60` | 热重载 | 单 IP 写操作接口限流阈值与窗口（秒）。 |
| | `ddos_ban_strikes` / `ddos_ban_secs` | `5` / `300` | 热重载 | 累计违规次数阈值与临时封禁时长（秒）。 |
| **社区发言规范** | `spam_max_per_min` | `10` | 热重载 | 访客 1 分钟内发言上限；**`<= 0` 关闭检测**。 |
| | `spam_max_per_5min` | `25` | 热重载 | 访客 5 分钟内发言上限；**`<= 0` 关闭检测**。 |
| | `spam_mute_secs` | `7200` | 热重载 | 触发反刷屏后的禁言时长（秒，**最低 `60`**）。 |
| **校时与外链图** | `ntp_servers` | `["ntp.ntsc.ac.cn", ...]` | 热重载 | NTP 校时服务器主机名数组。 |
| | `ntp_sync_interval_secs` | `900` | 热重载 | NTP 同步间隔（秒，**最低 `60`**）。 |
| | `ext_img_allowed_hosts` | `[]` | 热重载 | 允许代理缓存的额外外部图片域名白名单；`.` 开头表示后缀匹配。 |
| **直播推流** | `live_rtmp_port` | `1935` | 需重启 | OBS RTMP TCP 端口；**`0` 表示关闭**。 |
| | `live_srt_port` | `9000` | 需重启 | OBS SRT UDP 端口；**`0` 表示关闭**。 |
| | `live_stream_key` | `""` | 热重载 | 独立推流密钥；留空时回退为 `owner_secret`。 |
| **X 登录** | `supabase_url` | `""` | 热重载 | Supabase 项目地址；与下项同时配置即启用 X 登录。 |
| | `supabase_publishable_key` | `""` | 热重载 | Supabase Publishable / Anon Key。 |
| **X 同步** | `x_username` | `""` | 热重载 | 目标 X 用户名（不含 `@`）。 |
| | `x_bearer_token` | `""` | 热重载 | X API v2 Bearer Token（留空可读取环境变量 `X_BEARER_TOKEN`）。 |
| | `x_rss_url` | `""` | 热重载 | 可选 RSS 源 URL。 |
| | `x_max_results` | `-1` | 热重载 | 单次同步上限：**`< 0` 关闭，`0` 不限制，正数为上限**。 |
| | `x_since_date` | `"19800101"` | 热重载 | 同步起始日期，格式 `YYYYMMDD`。 |
| | `x_sync_interval_secs` | `180` | 热重载 | 自动同步轮询间隔（秒，**最低 `10`**）。 |
| **QQ 空间同步** | `qq_number` / `qq_password` | `""` | 热重载 | 本地无头浏览器同步所用 QQ 号与密码（**不会上传任何个人信息到在线服务器，若有顾虑请勿填写**）。 |
| | `qzone_chromium_path` | `""` | 热重载 | Chrome/Chromium 路径；留空自动探测。 |
| | `qzone_base_url` | `"https://user.qzone.qq.com"` | 热重载 | QQ 空间基准地址。 |
| | `qzone_moments_max` / `qzone_diaries_max` / `qzone_albums_max` | `-1` | 热重载 | 说说/日志/相册单次同步上限：**`< 0` 关闭，`0` 不限制，正数为上限**。 |
| | `qzone_since_date` | `"19800101"` | 热重载 | 同步起始日期，格式 `YYYYMMDD`。 |
| | `qzone_media_album_name` | `"说说和日志相册"` | 热重载 | 媒体归类相册名称。 |
| | `qzone_sync_interval_secs` | `1800` | 热重载 | 自动同步轮询间隔（秒，**最低 `60`**）。 |

### 4.2 `owner_source/zone_setting.toml` 参数说明

所有字段均支持热重载：

```toml
blog_name = "我的个人空间"
nickname = "博主昵称"
avatar = "avatar.jpg"
badge = "创作者"
bio = "一句话个人简介"
intro_md = "支持 **Markdown** 的自我介绍"
moment_card_style = "default"

[[socials]]
name = "GitHub"
url = "<你的社交主页完整链接>"
```

## 5. 纯命令行模式（`-nogui`）与 Daemon / CLI 分离

### 5.1 启动方式与无图形环境自动识别
- **交互式命令行模式**：运行 `sanctuary-core -nogui`（或 `--nogui`）；在没有图形环境（未设置 `DISPLAY` / `WAYLAND_DISPLAY`、SSH 会话或 Windows 非交互服务会话）的系统中直接运行程序时，也会自动进入纯命令行模式。
- **独立后台守护进程**：运行 `sanctuary-core --daemon` 直接在后台运行服务（适合 `systemd`、`launchd` 或计划任务托管）。
- **命令行初始化向导**：运行 `sanctuary-core --setup-wizard -nogui` 可在纯终端内完成 8 步初始化配置。

### 5.2 Daemon 与 CLI 分离机制
- 进入 `-nogui` 交互式控制台后，客户端会自动检测并连接本地运行的守护进程（通过数据目录下的 `daemon_state.json` 读取本机回环控制端口与随机会话令牌）；若守护进程尚未启动，可直接在菜单中拉起独立后台守护进程。
- 关闭命令行控制台不会中断后台 Web 与直播推流服务；再次执行 `sanctuary-core -nogui` 即可重新附着，进行状态查看、实时日志筛选、配置重载、重启或停止服务。

### 5.3 界面与命令行语言切换
- 安装程序、桌面 GUI 与命令行控制台均默认跟随操作系统首选语言（检测到中文，无论简繁体均显示中文，其余语言显示英文）。
- 在图形界面的 **「设置」** 页面，或命令行菜单 **`[7] 设置 → [1] 切换语言`** 中，可随时在 `auto` / `zh` / `en` 之间切换并立即生效，结果持久化写入 `setting.json` 的 `language` 字段。

### 5.4 命令行 QQ 空间扫码登录
- 在 `-nogui` 交互式菜单中选择 **`[5]` QQ 空间登录** 后，程序会启动无头浏览器精确提取登录二维码：
  1. 直接在终端中使用高对比度黑白方块字符拼出可扫描的二维码；
  2. 同时将原始二维码图片保存为 `/temp/sanctuary-qzone-qr.png`（Windows 下为当前盘符的 `\temp\sanctuary-qzone-qr.png`），并在终端一并打印目录与完整文件路径，方便在终端缩放不便时直接查看或传输图片扫码。
