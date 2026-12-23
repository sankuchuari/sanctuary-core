#!/usr/bin/env bash
set -euo pipefail

# 在 GitHub Discussions 分区发布社区反馈与路线图意见征集帖（幂等，按标题去重）
# 用法：
#   ./.github/scripts/post-feedback-discussion.sh                    # 自动匹配 Ideas/General 分区发布
#   ./.github/scripts/post-feedback-discussion.sh --dry-run          # 仅预览标题与正文
#   CATEGORY_SLUG=general ./.github/scripts/post-feedback-discussion.sh  # 指定分区 slug

OWNER="${OWNER:-sankuchuari}"
REPO_NAME="${REPO_NAME:-sanctuary-core}"
CATEGORY_SLUG="${CATEGORY_SLUG:-ideas}"
DRY_RUN=0

if [[ "${1:-}" == "--dry-run" ]]; then
  DRY_RUN=1
fi

TITLE="欢迎聊聊你对 Sanctuary Core 的想法与建议 / Community Feedback & Roadmap Ideas"

BODY="$(cat <<'EOF'
大家好！👋

随着 `sanctuary-core` 进入 `v1.1.x` 稳定期打磨，我们也正在逐步整理下一阶段（`v1.2.0` 与 `v2.0.0`）的演进方向（详见仓库内的 `docs/ROADMAP.md` 与 `docs/VERSIONING.md`）。

在继续推进新特性之前，很想听听大家的真实使用体验和想法——无论你是正在自托管部署的用户、想写自定义 `.style` 主题的创作者，还是刚路过关注这个项目的开发者，都欢迎在这里畅所欲言：

### 1. 你最看重或最常使用的场景是什么？
- 博客写作与阅读体验、相册/媒体管理、音乐播放，还是直播推流等可选模块？
- 部署环境主要是 Linux、macOS 还是 Windows？有没有遇到过配置或运行上的卡点？

### 2. `.style` 主题生态与自定义体验
- 你是否有意愿制作或魔改自己的 `.style` 主题包？
- 在 `v1.1.x` 计划补齐的 **`.style` 主题包校验工具与最小骨架**，以及 `v2.0.0` 的 **主题运行时剥离与 DOM Contract v2** 中，你最希望先看到哪一块？

### 3. 扩展能力与功能优先级
- 目前我们已抽象了 `SyncProvider` 同步接口，后续计划参考类似方式梳理 `music` 等模块的内部边界。你还有哪些想接入的外部数据源、存储后端或扩展点？
- 现阶段你最希望优先解决的痛点或新增功能是什么？

### 4. 开源协作与参与门槛
- 我们在仓库中补充了 `CONTRIBUTING.md`、PR 自检清单以及带有 `good first issue` 标签的入门任务。如果你有兴趣参与贡献，觉得还有哪些文档或本地调试体验可以做得更友好？

直接在本帖下方回复即可，任何简短的想法、吐槽或愿望清单都非常有价值！感谢大家的支持与参与。
EOF
)"

if [[ "$DRY_RUN" -eq 1 ]]; then
  echo "[DRY-RUN] 目标仓库：$OWNER/$REPO_NAME"
  echo "[DRY-RUN] 优先分区 slug：$CATEGORY_SLUG（若不存在则回退到 general 或首个可用分区）"
  echo "[DRY-RUN] 标题：$TITLE"
  echo "--- 正文预览 ---"
  printf '%s\n' "$BODY"
  exit 0
fi

if ! command -v gh >/dev/null 2>&1; then
  echo "错误：未检测到 GitHub CLI (gh)，请先安装。" >&2
  exit 1
fi

if ! gh auth status >/dev/null 2>&1; then
  echo "错误：gh 尚未登录，请先执行 gh auth login" >&2
  exit 1
fi

META_JSON="$(gh api graphql \
  -f owner="$OWNER" \
  -f name="$REPO_NAME" \
  -f query='
query($owner: String!, $name: String!) {
  repository(owner: $owner, name: $name) {
    id
    hasDiscussionsEnabled
    discussionCategories(first: 20) {
      nodes {
        id
        name
        slug
      }
    }
    discussions(first: 50, orderBy: {field: CREATED_AT, direction: DESC}) {
      nodes {
        title
        url
      }
    }
  }
}')"

PARSED="$(python3 - "$META_JSON" "$CATEGORY_SLUG" "$TITLE" <<'PY'
import json, sys

data = json.loads(sys.argv[1])["data"]["repository"]
preferred_slug = sys.argv[2].strip().lower()
target_title = sys.argv[3].strip()

if not data.get("hasDiscussionsEnabled"):
    print("DISABLED")
    sys.exit(0)

for d in data.get("discussions", {}).get("nodes", []):
    if d.get("title", "").strip() == target_title:
        print(f"EXISTS\t{d.get('url', '')}")
        sys.exit(0)

cats = data.get("discussionCategories", {}).get("nodes", [])
if not cats:
    print("NO_CATEGORIES")
    sys.exit(0)

chosen = None
for slug in (preferred_slug, "general", "ideas"):
    for c in cats:
        if c.get("slug", "").lower() == slug:
            chosen = c
            break
    if chosen:
        break
if chosen is None:
    chosen = cats[0]

print(f"READY\t{data['id']}\t{chosen['id']}\t{chosen['name']}\t{chosen['slug']}")
PY
)"

STATUS="${PARSED%%$'\t'*}"

case "$STATUS" in
  DISABLED)
    echo "错误：仓库 $OWNER/$REPO_NAME 尚未开启 GitHub Discussions。" >&2
    echo "请先在仓库 Settings -> General -> Features 中勾选 Discussions 后再重新运行本脚本。" >&2
    exit 1
    ;;
  EXISTS)
    EXISTING_URL="${PARSED#*$'\t'}"
    echo "[SKIP] 已存在同名 Discussion：$EXISTING_URL"
    exit 0
    ;;
  NO_CATEGORIES)
    echo "错误：未找到可用的 Discussions 分区分类。" >&2
    exit 1
    ;;
  READY)
    IFS=$'\t' read -r _ REPO_ID CAT_ID CAT_NAME CAT_SLUG <<< "$PARSED"
    echo "[POST] 正在向分区 [$CAT_NAME ($CAT_SLUG)] 发布 Discussion：$TITLE"
    CREATED_URL="$(gh api graphql \
      -f repositoryId="$REPO_ID" \
      -f categoryId="$CAT_ID" \
      -f title="$TITLE" \
      -f body="$BODY" \
      -f query='
mutation($repositoryId: ID!, $categoryId: ID!, $title: String!, $body: String!) {
  createDiscussion(input: {
    repositoryId: $repositoryId,
    categoryId: $categoryId,
    title: $title,
    body: $body
  }) {
    discussion {
      url
    }
  }
}' --jq '.data.createDiscussion.discussion.url')"
    echo "[DONE] 已发布：$CREATED_URL"
    ;;
  *)
    echo "错误：解析仓库 Discussions 元数据失败：$PARSED" >&2
    exit 1
    ;;
esac
