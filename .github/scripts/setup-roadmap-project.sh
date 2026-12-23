#!/usr/bin/env bash
set -euo pipefail

# 创建并公开 Sanctuary Core 的 GitHub Projects 开发路线图看板（幂等，可重复执行）
# 前置授权（首次运行前如提示缺少 project 权限，执行一次即可）：
#   gh auth refresh -s project
#
# 用法：
#   ./.github/scripts/setup-roadmap-project.sh           # 创建/同步并设为公开
#   ./.github/scripts/setup-roadmap-project.sh --dry-run # 仅预览计划操作

OWNER="${OWNER:-sankuchuari}"
REPO="${REPO:-sankuchuari/sanctuary-core}"
PROJECT_TITLE="${PROJECT_TITLE:-Sanctuary Core Roadmap}"
DRY_RUN=0

if [[ "${1:-}" == "--dry-run" ]]; then
  DRY_RUN=1
fi

if ! command -v gh >/dev/null 2>&1; then
  echo "错误：未检测到 GitHub CLI (gh)，请先安装：https://cli.github.com/" >&2
  exit 1
fi

if [[ "$DRY_RUN" -eq 0 ]]; then
  if ! gh auth status >/dev/null 2>&1; then
    echo "错误：gh 尚未登录，请先执行 gh auth login" >&2
    exit 1
  fi
  if ! gh project list --owner "$OWNER" --limit 1 >/dev/null 2>&1; then
    echo "错误：当前 gh token 缺少 project 权限，请先执行：" >&2
    echo "  gh auth refresh -s project" >&2
    exit 1
  fi
fi

PROJECT_DESC="Sanctuary Core 公开版本演进看板（对齐 docs/ROADMAP.md 与 docs/VERSIONING.md）"
PROJECT_README="$(cat <<'EOF'
# Sanctuary Core 公开开发计划

本看板同步维护 `sanctuary-core` 的版本演进与社区任务，详细规划与兼容性规则请参见仓库文档：
- `docs/ROADMAP.md`：各版本阶段目标与拆分细节
- `docs/VERSIONING.md`：语义化版本变更约定（`1.x` 保持 100% 向后兼容，破坏性演进统一进入 `2.0.0`）
- `CONTRIBUTING.md`：本地测试矩阵、PR 自检清单与协作流程

欢迎在仓库 Issues 中筛选 `good first issue` 标签参与贡献！
EOF
)"

if [[ "$DRY_RUN" -eq 1 ]]; then
  echo "[DRY-RUN] 目标仓库：$REPO（Owner：$OWNER）"
  echo "[DRY-RUN] 将创建或复用公开 Project：$PROJECT_TITLE"
  echo "[DRY-RUN] 将关联仓库并设置可见性为 PUBLIC，添加自定义单选字段 Phase（v1.1.0,v1.1.x,v1.2.0,v2.0.0）"
  echo "[DRY-RUN] 将导入仓库当前所有 Open Issues，并按 docs/ROADMAP.md 补齐路线图卡片（按标题去重）"
  exit 0
fi

# 1. 查找或创建 Project
PROJECT_NUM="$(gh project list --owner "$OWNER" --limit 50 --format json \
  --jq ".projects[] | select(.title == \"$PROJECT_TITLE\") | .number" | head -n 1 || true)"

if [[ -z "$PROJECT_NUM" ]]; then
  echo "[CREATE] 正在创建 Project：$PROJECT_TITLE"
  PROJECT_NUM="$(gh project create --owner "$OWNER" --title "$PROJECT_TITLE" --format json --jq '.number')"
else
  echo "[REUSE] 已存在 Project #$PROJECT_NUM：$PROJECT_TITLE"
fi

# 2. 关联仓库、设置公开可见性与简介
gh project link "$PROJECT_NUM" --owner "$OWNER" --repo "$REPO" >/dev/null 2>&1 || true
gh project edit "$PROJECT_NUM" \
  --owner "$OWNER" \
  --visibility PUBLIC \
  --description "$PROJECT_DESC" \
  --readme "$PROJECT_README" >/dev/null

PROJECT_ID="$(gh project view "$PROJECT_NUM" --owner "$OWNER" --format json --jq '.id')"
PROJECT_URL="$(gh project view "$PROJECT_NUM" --owner "$OWNER" --format json --jq '.url')"

# 3. 确保自定义单选字段 Phase 存在
PHASE_FIELD_ID="$(gh project field-list "$PROJECT_NUM" --owner "$OWNER" --format json \
  --jq '.fields[] | select(.name == "Phase") | .id' | head -n 1 || true)"

if [[ -z "$PHASE_FIELD_ID" ]]; then
  echo "[FIELD] 创建单选字段 Phase（v1.1.0 / v1.1.x / v1.2.0 / v2.0.0）"
  gh project field-create "$PROJECT_NUM" \
    --owner "$OWNER" \
    --name "Phase" \
    --data-type "SINGLE_SELECT" \
    --single-select-options "v1.1.0,v1.1.x,v1.2.0,v2.0.0" >/dev/null
fi

FIELDS_JSON="$(gh project field-list "$PROJECT_NUM" --owner "$OWNER" --format json)"
# 使用 python3 解析字段与选项 ID（避免本机缺少 jq 二进制）
lookup_field_ids() {
  python3 - "$1" "$2" "$3" <<'PY'
import json, sys
data = json.loads(sys.argv[1])
field_name, opt_name = sys.argv[2], sys.argv[3]
for f in data.get("fields", []):
    if f.get("name") == field_name:
        fid = f.get("id", "")
        oid = ""
        for o in f.get("options", []) or []:
            if o.get("name") == opt_name:
                oid = o.get("id", "")
                break
        print(f"{fid}\t{oid}")
        sys.exit(0)
print("\t")
PY
}

# 4. 将仓库内当前所有 Open Issues 自动加入看板
echo "[SYNC] 同步 $REPO 当前 Open Issues 到看板..."
while IFS= read -r issue_url; do
  [[ -z "$issue_url" ]] && continue
  gh project item-add "$PROJECT_NUM" --owner "$OWNER" --url "$issue_url" >/dev/null 2>&1 || true
done < <(gh issue list --repo "$REPO" --state open --limit 100 --json url --jq '.[].url')

# 5. 缓存现有卡片标题，确保路线图卡片幂等去重
EXISTING_TITLES="$(gh project item-list "$PROJECT_NUM" --owner "$OWNER" --limit 200 --format json \
  --jq '.items[].title' || true)"

add_roadmap_draft() {
  local title="$1"
  local phase="$2"
  local status_name="$3"
  local body="$4"

  if printf '%s\n' "$EXISTING_TITLES" | grep -Fxq "$title"; then
    echo "[SKIP] 看板已存在：$title"
    return 0
  fi

  echo "[ADD] [$phase][$status_name] $title"
  local item_id
  item_id="$(gh project item-create "$PROJECT_NUM" \
    --owner "$OWNER" \
    --title "$title" \
    --body "$body" \
    --format json \
    --jq '.id')"

  local phase_pair status_pair fid oid
  phase_pair="$(lookup_field_ids "$FIELDS_JSON" "Phase" "$phase")"
  fid="${phase_pair%%$'\t'*}"
  oid="${phase_pair#*$'\t'}"
  if [[ -n "$fid" && -n "$oid" ]]; then
    gh project item-edit --id "$item_id" --project-id "$PROJECT_ID" --field-id "$fid" --single-select-option-id "$oid" >/dev/null
  fi

  status_pair="$(lookup_field_ids "$FIELDS_JSON" "Status" "$status_name")"
  fid="${status_pair%%$'\t'*}"
  oid="${status_pair#*$'\t'}"
  if [[ -n "$fid" && -n "$oid" ]]; then
    gh project item-edit --id "$item_id" --project-id "$PROJECT_ID" --field-id "$fid" --single-select-option-id "$oid" >/dev/null
  fi
}

add_roadmap_draft \
  "v1.1.0 稳定期模块化发布与四平台 Release" \
  "v1.1.0" \
  "In Progress" \
  "完成 origin/main 推送、四平台 CI 绿灯验证、v1.1.0 标签发布及双语 Release（详见 docs/ROADMAP.md 第 1 节）。"

add_roadmap_draft \
  "核心路由、内容库与页面渲染模块拆分及边界单元测试" \
  "v1.1.x" \
  "Done" \
  "已完成 src/routes/、src/storage/content_db/ 与 src/web/page/assets/ 拆分，并补充核心边界单元测试与 SSRF/路径安全加固。"

add_roadmap_draft \
  ".style 主题包校验工具与最小自定义主题骨架" \
  "v1.1.x" \
  "Todo" \
  "在 crates/sanctuary-style 中补充主题包完整性与白名单校验能力，并提供最小自定义主题包骨架文档。"

add_roadmap_draft \
  "依赖与安全常规升级及 patches/webrtc-ice 上游回归评估" \
  "v1.2.0" \
  "Todo" \
  "跟进 Rust 工具链及 axum / sqlx / rustls / egui 常规安全升级，评估 patches/webrtc-ice 是否可回归上游版本。"

add_roadmap_draft \
  "参考 SyncProvider 为 music 模块提炼统一内部接口" \
  "v1.2.0" \
  "Todo" \
  "提前验证扩展边界形态，同时保持 1.x 现有配置与 /api/music/* 路由 100% 兼容。"

add_roadmap_draft \
  ".style v2 运行时剥离与主题生命周期隔离" \
  "v2.0.0" \
  "Todo" \
  "将核心业务逻辑从主题包 scripts/core.js 抽回主程序内置运行时，主题 JS 仅保留视觉动效与独立 mount/unmount 生命周期。"

add_roadmap_draft \
  "强约束 Theme DOM Contract v2 与直播/可选组件彻底解耦" \
  "v2.0.0" \
  "Todo" \
  "固化导航、阅读器、播放器与评论区稳定 id / data-* 契约；将 AppState.live 与 /api/live/* 改为彻底可选装配并附 1.x -> 2.0.0 迁移指南。"

echo ""
echo "公开开发计划看板已就绪：$PROJECT_URL"
echo "提示：打开上方链接后，可新增一个按 Phase 分组的 Board 视图或 Roadmap 视图，并设为默认展示视图。"
