# Sanctuary Core 样式主题包（`.style`）目录与社区投稿指南

本目录存放 Sanctuary Core 的内置主题与社区贡献的 `.style` 样式组件包。

## 现有主题包

| 主题包 | 说明 |
| :--- | :--- |
| `Material-Design-3.style/` | 官方默认 Material Design 3 动态色相主题（支持日/夜模式、色相滑块与动态几何画布） |
| `Minimal-Template.style/` | 最小增量覆写脚手架模板，适合作为新主题开发起点 |
| `Neon-Nocturne.style/` | 赛博朋克霓虹主题（桌面端左侧边栏布局、移动端自动回退顶栏、日/夜双模、无外部图片依赖） |
| `Theme-Cola.style/` | 经典三栏博客主题，致敬 [Aizener/hexo-theme-cola](https://github.com/Aizener/hexo-theme-cola)（固定横幅顶栏、左右功能侧边栏、右侧停靠音乐播放器、阅读进度条与日/夜双模） |

---

## 欢迎提交你的 `.style` 主题包（Pull Request）

非常欢迎各位 GitHub 开发者与设计师为 Sanctuary Core 创作并提交自己的 `.style` 样式主题包！无论是极简阅读风、二次元氛围、复古终端还是全新的页面布局重构，只要符合主题契约规范，都可以通过 PR 收录到本目录中。

### 开发与校验

在提交前，建议先阅读 [主题包规范与 DOM 契约](../docs/THEME_CONTRACT.md) 与 [样式包开发文档](../docs/zh/style-pack.md)，并使用内置 CLI 完成脚手架初始化与静态校验：

```bash
# 1. 生成最小主题骨架（也可直接复制 styles/Minimal-Template.style）
sanctuary-core --init-style My-Theme

# 2. 本地校验 manifest.json、路径安全、/style-assets/* 白名单与 CSS 令牌
sanctuary-core --validate-style styles/My-Theme.style
```

### PR 提交要求（必读）

1. **目录规范**
   - 将主题包放置于 `styles/<Your-Theme-Name>.style/` 下，确保 `manifest.json` 中的 `name`、`display_name`、`version`、`author`、`description` 信息完整且与目录名一致。
   - 主题目录内附带一份简明的 `README.md`，说明设计风格、适配特性及安装方式。
2. **必须附带各路由网页实运行截图**
   - 为便于审核与展示，**所有提交新主题或大幅修改样式的 PR 均必须在 PR 描述中附带真实运行环境下的网页截图**（请勿仅提供设计稿或局部裁剪图）。
   - 需覆盖以下主要路由（若主题同时支持日/夜模式或桌面/移动端差异布局，建议补充对应截图）：
     - `/` — 主页
     - `/moments` — 说说列表
     - `/logs` — 日志列表
     - `/logs/:id` — 日志正文阅读页（含目录与代码块效果）
     - `/albums` — 相册页（含图片网格或灯箱效果）
     - `/ama` — 匿问我答
     - `/guestbook` — 留言板
     - `/login` — 登录页与已登录后的「个人资料设置 / 空间配置」页
     - `/edit/diaries` — 日志编辑器页
     - `/live` — 直播间页（可选，如做过专项适配建议附上）
3. **质量与安全要求**
   - `sanctuary-core --validate-style styles/<Your-Theme-Name>.style` 必须通过（**0 error**）。
   - 兼顾桌面端与移动端响应式布局，不破坏核心交互（登录、发帖、评论、点赞、媒体上传与播放器控制）。
   - 主题脚本不得加载未经授权的第三方远程脚本或统计追踪代码；如包含图片、图标或字体资源，请确保拥有合法开源/商用授权并在主题 `README.md` 中注明来源。

### PR 描述模板（可直接复制）

```markdown
## 主题简介
- 主题名称：`<Your-Theme-Name>`
- 版本：`1.0.0`
- 风格说明：简要描述视觉风格、布局特色及日/夜模式支持情况。

## 校验结果
- [ ] 已通过 `sanctuary-core --validate-style styles/<Your-Theme-Name>.style`（0 error）
- [ ] 已检查桌面端与移动端页面显示正常
- [ ] 已确认所有图片/字体资源均具备合法授权

## 各路由网页实运行截图

| 路由 | 桌面端截图 | 移动端 / 暗色模式截图（可选） |
| :--- | :---: | :---: |
| `/` 主页 | | |
| `/moments` 说说 | | |
| `/logs` 日志列表 | | |
| `/logs/:id` 日志详情 | | |
| `/albums` 相册 | | |
| `/ama` 匿问我答 | | |
| `/guestbook` 留言板 | | |
| `/login` 登录与资料设置 | | |
| `/edit/diaries` 日志编辑器 | | |
| `/live` 直播间（可选） | | |
```
