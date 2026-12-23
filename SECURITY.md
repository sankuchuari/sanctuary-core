# 安全策略（Security Policy）

感谢你帮助保障 **Sanctuary Core** 的安全性。我们非常重视任何可能影响自托管站点、用户凭据或宿主机安全的漏洞反馈。

## 受支持的版本

| 版本 | 是否提供安全更新 |
| :--- | :--- |
| `1.1.x` | 是（当前维护分支） |
| `< 1.1.0` | 否（请升级至最新 `1.1.x` 版本） |

## 漏洞私密上报方式

**请勿通过公开的 GitHub Issue、Pull Request 或 Discussion 披露安全漏洞或利用细节。**

请通过以下任一私密渠道联系维护者：

1. **GitHub Security Advisory（推荐）**：在仓库顶部导航栏进入 **Security → Advisories → Report a vulnerability** 提交私密安全报告。
2. **电子邮件**：发送脱敏后的漏洞说明至 **[Sankuawa@proton.me](mailto:Sankuawa@proton.me)**，邮件主题建议注明 `[Security] sanctuary-core: <简要描述>`。

为便于快速定位与复现，报告中请尽量包含：

- 受影响的 Sanctuary Core 版本号（或 commit hash）、操作系统、编译特性（默认构建或 `--no-default-features`）及部署方式（是否经由反向代理）；
- 最小可复现步骤、请求样本或概念验证（PoC）；
- 预期影响范围（如未授权访问、内网探测、任意文件读取等）及可能的修复建议（可选）。

## 响应与披露流程

- **确认收到**：维护者通常会在 **48 小时内** 回复确认已收到报告。
- **评估与修复**：确认漏洞有效后，我们会优先在私密分支编写修复补丁与回归单元测试，并在修复前与你同步验证结果。
- **协调披露**：在发布包含安全修复的正式版本后，我们会在 Release Notes / Security Advisory 中公开漏洞概要并（经你同意后）致谢报告者。

## 安全范围说明

### 属于安全漏洞范围

- **鉴权与会话安全**：站长鉴权绕过（`X-Owner-Secret` / Cookie 会话）、PBKDF2 密码校验缺陷、权限提升或越权写删操作。
- **SSRF 与外链抓取绕过**：`/api/ext_img`、`/api/social_icon`、`/api/link_preview` 等接口绕过白名单或私网/回环/IPv4 映射 IPv6 地址拦截。
- **路径穿越与任意文件读写**：`/user_source`、`/owner_source`、`/zone_source`、`.style` 样式包或上传接口越界访问宿主机文件。
- **Web 安全防护缺陷**：存储型/反射型 XSS、CSP 或安全响应头缺失导致的注入与点击劫持问题。
- **直播与接口防护**：RTMP / SRT / WHEP 推流鉴权绕过，或可稳定触发进程崩溃/内存耗尽的远程拒绝服务（DoS）。

### 不属于安全漏洞范围

- 因用户自行公开 `setting.json`、TLS 私钥、推流密钥或使用弱口令导致的凭据泄露；
- 未配置 HTTPS / 反向代理 TLS 时的明文网络监听；
- 第三方外部服务（如 X、QQ 空间、Supabase）自身的安全缺陷。
