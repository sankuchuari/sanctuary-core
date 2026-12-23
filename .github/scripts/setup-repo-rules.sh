#!/usr/bin/env bash
set -euo pipefail

REPO="${1:-sankuchuari/sanctuary-core}"

if ! command -v gh >/dev/null 2>&1; then
  echo "Error: gh CLI is not installed." >&2
  exit 1
fi

if ! gh auth status >/dev/null 2>&1; then
  echo "Error: gh is not authenticated. Run 'gh auth login' first." >&2
  exit 1
fi

upsert_ruleset() {
  local name="$1"
  local payload="$2"
  local existing_id

  existing_id="$(gh api "repos/${REPO}/rulesets" --jq ".[] | select(.name == \"${name}\") | .id" | head -n 1 || true)"

  if [[ -n "${existing_id}" ]]; then
    echo "Updating existing ruleset '${name}' (id=${existing_id})..."
    printf '%s\n' "${payload}" | gh api --method PUT "repos/${REPO}/rulesets/${existing_id}" --input - >/dev/null
  else
    echo "Creating ruleset '${name}'..."
    printf '%s\n' "${payload}" | gh api --method POST "repos/${REPO}/rulesets" --input - >/dev/null
  fi
}

MAIN_RULESET_PAYLOAD="$(cat <<'EOF'
{
  "name": "Protect main branch",
  "target": "branch",
  "enforcement": "active",
  "bypass_actors": [
    {
      "actor_id": 5,
      "actor_type": "RepositoryRole",
      "bypass_mode": "always"
    }
  ],
  "conditions": {
    "ref_name": {
      "include": ["~DEFAULT_BRANCH"],
      "exclude": []
    }
  },
  "rules": [
    { "type": "deletion" },
    { "type": "non_fast_forward" },
    {
      "type": "pull_request",
      "parameters": {
        "required_approving_review_count": 1,
        "dismiss_stale_reviews_on_push": true,
        "require_code_owner_review": true,
        "require_last_push_approval": false,
        "required_review_thread_resolution": true
      }
    },
    {
      "type": "required_status_checks",
      "parameters": {
        "strict_required_status_checks_policy": true,
        "required_status_checks": [
          { "context": "linux" },
          { "context": "macos" },
          { "context": "windows" },
          { "context": "openwrt-musl" }
        ]
      }
    }
  ]
}
EOF
)"

TAG_RULESET_PAYLOAD="$(cat <<'EOF'
{
  "name": "Protect release tags",
  "target": "tag",
  "enforcement": "active",
  "bypass_actors": [
    {
      "actor_id": 5,
      "actor_type": "RepositoryRole",
      "bypass_mode": "always"
    }
  ],
  "conditions": {
    "ref_name": {
      "include": ["refs/tags/v*"],
      "exclude": []
    }
  },
  "rules": [
    { "type": "deletion" },
    { "type": "non_fast_forward" }
  ]
}
EOF
)"

upsert_ruleset "Protect main branch" "${MAIN_RULESET_PAYLOAD}"
upsert_ruleset "Protect release tags" "${TAG_RULESET_PAYLOAD}"

echo "Updating repository merge and branch cleanup settings..."
gh api --method PATCH "repos/${REPO}" \
  -F delete_branch_on_merge=true \
  -F allow_update_branch=true \
  -F allow_squash_merge=true \
  -F allow_rebase_merge=true >/dev/null

echo "Active rulesets on ${REPO}:"
gh api "repos/${REPO}/rulesets" --jq '.[] | {id, name, target, enforcement}'
