#!/usr/bin/env bash
set -euo pipefail

# 批量创建首批 good first issue（带重复标题检测与 --dry-run 预览）
# 用法：
#   ./.github/scripts/create-good-first-issues.sh           # 直接创建
#   ./.github/scripts/create-good-first-issues.sh --dry-run # 仅预览不创建

DRY_RUN=0
if [[ "${1:-}" == "--dry-run" ]]; then
  DRY_RUN=1
fi

if ! command -v gh >/dev/null 2>&1; then
  echo "错误：未检测到 GitHub CLI (gh)，请先安装：https://cli.github.com/" >&2
  exit 1
fi

if [[ "$DRY_RUN" -eq 0 ]] && ! gh auth status >/dev/null 2>&1; then
  echo "错误：gh 尚未登录，请先执行 gh auth login" >&2
  exit 1
fi

create_issue_if_absent() {
  local title="$1"
  local labels="$2"
  local body="$3"

  if [[ "$DRY_RUN" -eq 1 ]]; then
    echo "[DRY-RUN] 计划创建 Issue：$title"
    echo "          标签：$labels"
    return 0
  fi

  local existing
  existing="$(gh issue list --state all --limit 200 --json title --jq ".[] | select(.title == \"$title\") | .title" || true)"
  if [[ -n "$existing" ]]; then
    echo "[SKIP] 已存在同名 Issue：$title"
    return 0
  fi

  gh issue create --title "$title" --label "$labels" --body "$body"
}

BODY_1="$(cat <<'EOF'
## 目标与背景

目前 `crates/sanctuary-style` 已支持加载与解析 `.style` 样式组件包，但社区开发者在自建主题包时缺少一键校验能力。希望新增一个轻量校验函数，在加载或打包前检查 `manifest.json` 必填项、引用的资源文件是否存在以及路径是否安全。

## 代码入口

- `crates/sanctuary-style/src/lib.rs`（样式包结构、路径安全校验与单元测试）
- `docs/THEME_CONTRACT.md`（主题包目录结构与白名单约定）
- `styles/Material-Design-3.style/manifest.json`（默认主题包参考）

## 验收标准

- [ ] 在 `crates/sanctuary-style` 中提供公开校验函数（如 `validate_style_pack_dir(dir: &Path) -> Result<Vec<String>, Vec<String>>` 或等价签名），检查：
  - `manifest.json` 可正常反序列化且 `name` / `version` 非空；
  - `manifest.json` 中引用的样式、脚本或资源路径不包含路径穿越（`..`、绝对路径、非法分隔符）；
  - 引用的本地文件在目录中实际存在（缺失时返回清晰提示）。
- [ ] 在 `crates/sanctuary-style/src/lib.rs` 中补充对应单元测试（覆盖合法主题包、缺字段、路径穿越、缺文件场景）。
- [ ] **不需要改动**主程序的 HTTP 路由或现有默认主题渲染行为。

## 本地验证命令

```bash
cargo test -p sanctuary-style
RUSTDOCFLAGS="-D warnings" cargo doc -p sanctuary-style --no-deps --document-private-items
```
EOF
)"

BODY_2="$(cat <<'EOF'
## 目标与背景

按照 `docs/ROADMAP.md` 中 `v1.1.x` 稳定期质量规划，希望在 `tests/core_tests.rs` 中补齐样式静态资源白名单解析与 `SyncRegistry` 插件注册表的公开 API 边界测试，提升重构回归保障。

## 代码入口

- `tests/core_tests.rs`（现有核心集成测试）
- `src/routes/seo_static.rs`（`serve_style_asset` 路由与 MIME 映射）
- `src/sync/provider.rs`（`SyncRegistry` 与 `SyncProvider` 公开接口）

## 验收标准

- [ ] 覆盖 `.style` 静态资源解析边界：允许 `backgrounds/`、`assets/` 下合法图片与字体文件，拒绝 `..` 穿越、隐藏文件及非白名单后缀（如 `.toml` / `.json` / `.rs`）。
- [ ] 覆盖 `SyncRegistry` 公开行为：单源触发未知 ID 返回错误、禁用的 Provider 在全局补漏重扫中被跳过、多源部分失败时能正确聚合成功与失败结果。
- [ ] 新增测试不依赖外网、不污染工作目录磁盘文件。
- [ ] **不需要修改**生产业务逻辑。

## 本地验证命令

```bash
cargo test --test core_tests
cargo test --no-default-features --test core_tests
```
EOF
)"

BODY_3="$(cat <<'EOF'
## 目标与背景

`docs/THEME_CONTRACT.md` 已定义一批标准 `--sc-*` CSS 变量，以便第三方主题包仅覆盖变量即可定制外观。目前默认主题 `styles/Material-Design-3.style` 中仍有部分阅读器宽度、弹窗/Toast 圆角、滚动条与动效时长使用硬编码值，希望逐步替换为 `--sc-*` 变量（带原值作为 fallback）。

## 代码入口

- `docs/THEME_CONTRACT.md`（标准 `--sc-*` 令牌清单）
- `styles/Material-Design-3.style/styles/`（默认主题样式文件）
- `styles/Material-Design-3.style/scripts/core.js`（如涉及前端脚本引用）

## 验收标准

- [ ] 将默认主题 CSS 中与阅读器最大宽度、弹窗/Toast 圆角、滚动条样式、动效时长相关的硬编码数值替换为 `var(--sc-..., 原默认值)`。
- [ ] 默认浅色与深色模式下的页面视觉效果保持**零回归**（未覆写变量时与当前完全一致）。
- [ ] 如补充了新的 `--sc-*` 变量，同步更新 `docs/THEME_CONTRACT.md` 中的变量表。
- [ ] **不需要改动**任何 Rust 后端代码。

## 本地验证命令

```bash
cargo test -p sanctuary-style
node --check styles/Material-Design-3.style/scripts/core.js
```
EOF
)"

create_issue_if_absent \
  "[Feature]: 为 sanctuary-style 补充 .style 主题包完整性与白名单校验函数" \
  "good first issue,enhancement,help wanted" \
  "$BODY_1"

create_issue_if_absent \
  "[Test]: 补充 /style-assets/* 安全白名单与 SyncRegistry 边界集成测试" \
  "good first issue,help wanted" \
  "$BODY_2"

create_issue_if_absent \
  "[Theme]: 提升 Material-Design-3.style 对 --sc-* 标准 CSS 变量的覆盖率" \
  "good first issue,enhancement,help wanted" \
  "$BODY_3"

echo "完成。"
