# 使用说明与操作逻辑

[English](../en/usage.md) | **简体中文** · [返回首页](../../README.md) · [OBS 直播配置](./obs-streaming.md) · [`.style` 样式规范](./style-pack.md)

本文档介绍 Sanctuary Core 的启动模式、桌面端操作逻辑、核心配置文件说明、HTTPS 启用方法以及日志排障流程。

---

## 1. 运行模式与命令行参数

Sanctuary Core 支持两种运行方式：

| 模式 | 命令 | 适用场景 |
| :--- | :--- | :--- |
| **桌面 GUI + 后台服务（默认）** | `./sanctuary-core` 或双击 `Sanctuary Core.app` | 个人电脑本地运行、可视化监控日志与修改配置 |
| **无头服务端模式** | `./sanctuary-core --nogui`（兼容 `-nogui`） | Linux / Windows 服务器常驻运行、systemd 或后台进程 |
| **帮助信息** | `./sanctuary-core --help`（兼容 `-h`） | 查看命令行参数说明 |

### 工作目录自动定位

- 以 **`.app` 捆绑包**方式在 macOS 上启动时，程序会自动将工作目录定位到 `.app` 所在目录（或在开发环境下定位到项目根目录），避免因 Finder 启动默认工作目录为 `/` 而导致 SQLite 或配置读取失败。
- `setting.json`、`gui_setting.json`、`log/`、数据库及 `styles/` 均基于该工作目录进行查找与读写。

---

## 2. 桌面端（GUI）操作逻辑

桌面控制端采用左侧边栏导航设计，顶部保留窗口控制按钮，底部提供日间/夜间平滑切换按钮，共包含三个核心视图：

### 2.1 日志视图（默认首页）

- **实时日志流**：深色终端风格面板，自动展示 HTTP 服务、OBS 推流（RTMP/SRT）、公网探测与安全告警的实时日志。
- **筛选与检索**：支持按关键字/标签即时搜索，以及按日志级别（全部 / 正常 / 错误 / 异常）过滤。
- **快捷操作**：
  - **自动滚动**：开启后新日志到达自动滚到底部。
  - **复制图标按钮**：一键复制当前筛选后的全部日志。
  - **清空图标按钮**：清空当前界面显示（不影响已落盘的 `.log` 文件）。

### 2.2 设置视图

设置页顶部提供两个子标签页：

1. **界面设置**：
   - **界面色调**：预设色盘 + 色相滑块，实时调整桌面端主题色，并支持一键恢复默认。
   - **日志显示**：调节日志字号（pt）与自动换行开关。
   - 界面偏好会自动保存到 `gui_setting.json`（已被 `.gitignore` 忽略）。
2. **配置设置**：
   - 可视化编辑 `setting.json` 中的全部配置项，支持关键字搜索筛选。
   - 点击 **保存配置** 写入磁盘，点击 **重新加载** 从磁盘恢复。
   - 标注“修改后需重启生效”的网络监听、密钥、TLS 与推流端口配置，需重启应用后生效。

### 2.3 关于与问题反馈

- 展示应用版本与项目信息。
- 点击 **提交反馈** 会弹出提示框：“如遇崩溃或功能异常，请附带最近的 log 文件”，并提供两个快捷按钮：
  - **查看日志**：自动调用系统默认文件管理器打开 `log/` 目录。
  - **提交反馈**：在浏览器中打开 [GitHub Issues](https://github.com/sankuchuari/sanctuary-core/issues/new)。

---

## 3. 核心配置说明（`setting.json`）

首次运行若不存在 `setting.json`，程序会自动生成默认配置。常用核心字段如下：

| 字段 | 默认值 | 说明 |
| :--- | :--- | :--- |
| `site_url` | `""` | 站点公网访问地址（用于生成绝对链接与外部回调） |
| `server_host` | `"0.0.0.0"` | IPv4 监听地址（修改后需重启） |
| `server_port` | `30087` | HTTP / HTTPS 服务监听端口（修改后需重启） |
| `enable_ipv6` | `true` | 是否启用 IPv4 + IPv6 双栈监听（修改后需重启） |
| `owner_username` | `"owner_name"` | 博主管理登录用户名 |
| `owner_secret` | `"owner-local-dev-secret"` | 管理与推流默认鉴权密钥（**部署前务必替换为高熵随机值**） |
| `style_pack` | `"Material-Design-3"` | 当前启用的网页 `.style` 样式组件包名称（对应 `styles/<名称>.style/`） |
| `tls_cert_path` | `""` | TLS 证书 PEM 文件路径（与私钥同时填写时启用 HTTPS） |
| `tls_key_path` | `""` | TLS 私钥 PEM 文件路径 |
| `live_rtmp_port` | `1935` | OBS RTMP 推流监听端口（TCP） |
| `live_srt_port` | `9000` | OBS SRT v5 推流监听端口（UDP） |
| `live_stream_key` | `""` | OBS 独立推流密钥；留空时自动回退使用 `owner_secret` |

> **安全提醒**：`setting.json` 包含鉴权密钥与敏感凭据，已被列入 `.gitignore`，切勿手动强制提交到公开仓库。

---

## 4. 启用 HTTPS / TLS

Sanctuary Core 内置 `rustls` TLS 支持，无需额外反向代理即可直接开启 HTTPS：

1. 将有效的证书链文件（如 `fullchain.pem`）与私钥文件（如 `privkey.pem`）放置到服务器安全目录。
2. 在 `setting.json`（或 GUI **设置 → 配置设置**）中填写 `tls_cert_path` 和 `tls_key_path`。
3. 重启 Sanctuary Core，日志中出现 HTTPS 监听提示即生效。

> 若同时配置了反向代理（如 Nginx / Caddy），可将 `tls_cert_path` 与 `tls_key_path` 留空，由反代负责 TLS 终结并转发至本地 `server_port`（默认 `30087`）。

---

## 5. 日志实时落盘机制

- 每次启动 Sanctuary Core 时，程序会自动在工作目录下创建 `log/` 文件夹，并新建以启动时间命名的日志文件：`log/YYYY-MM-DD-HH-MM-SS.log`。
- 每条运行日志在输出到控制台/GUI 的同时会**实时刷新落盘**，即使发生意外崩溃，崩溃前的上下文与 Panic 堆栈仍会完整保留在日志文件中。
- `log/` 目录默认在 `.gitignore` 中忽略，不会污染 Git 仓库。

---

## 下一步阅读

- 需要通过 OBS 推流并在网页低延迟观看？请参阅 [OBS 直播推流与播放配置](./obs-streaming.md)。
- 想要更换网页背景图、关闭背景动效或制作自己的主题？请参阅 [`.style` 样式组件包编写规范](./style-pack.md)。
