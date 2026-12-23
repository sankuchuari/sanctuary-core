#!/usr/bin/env bash
# Sanctuary Core macOS 标准化卸载脚本（支持全局/当前用户目录、隔离区失败回滚与中英文自动切换）
set -euo pipefail

_is_zh() {
  local loc="${LC_ALL:-${LC_MESSAGES:-${LANGUAGE:-${LANG:-}}}}"
  case "${loc}" in
    zh*|ZH*|Zh*) return 0 ;;
  esac
  if command -v defaults >/dev/null 2>&1; then
    local first_lang
    first_lang="$(defaults read -g AppleLanguages 2>/dev/null | awk -F'"' '/"/{print $2; exit}' || true)"
    case "${first_lang}" in
      zh*|ZH*|Zh*) return 0 ;;
    esac
  fi
  return 1
}

IS_ZH=0
if _is_zh; then
  IS_ZH=1
fi

msg() {
  if [[ "${IS_ZH}" == "1" ]]; then
    echo "$1"
  else
    echo "$2"
  fi
}

err_msg() {
  if [[ "${IS_ZH}" == "1" ]]; then
    echo "$1" >&2
  else
    echo "$2" >&2
  fi
}

APP_CANDIDATES=(
  "/Applications/Sanctuary Core.app"
  "${HOME}/Applications/Sanctuary Core.app"
)
DESKTOP_LINK="${HOME}/Desktop/Sanctuary Core"
PREF_DIR="${HOME}/Library/Preferences/Sanctuary"
DATA_DIR="${HOME}/Library/Application Support/Sanctuary"
LOG_DIR="${HOME}/Library/Logs/Sanctuary"
DOC_DIR="${HOME}/Documents/Sanctuary"
BUNDLE_ID="org.sanctuary.core"

echo "=========================================="
msg "  Sanctuary Core macOS 标准化卸载程序" "  Sanctuary Core macOS Uninstaller"
echo "=========================================="

if [[ "${IS_ZH}" == "1" ]]; then
  read -r -p "确认卸载 Sanctuary Core 应用程序？[y/N]: " CONFIRM
else
  read -r -p "Are you sure you want to uninstall Sanctuary Core? [y/N]: " CONFIRM
fi
if [[ ! "${CONFIRM}" =~ ^[Yy]$ ]]; then
  msg "已取消卸载。" "Uninstallation canceled."
  exit 0
fi

PURGE_DATA="n"
if [[ "${IS_ZH}" == "1" ]]; then
  read -r -p "是否同时删除本地配置文件、数据库、日志与文档？[y/N]: " PURGE_DATA
else
  read -r -p "Also delete local configuration, database, logs, and docs? [y/N]: " PURGE_DATA
fi

QUARANTINE="$(mktemp -d "${TMPDIR:-/tmp}/sanctuary-uninstall.XXXXXX")"
MOVED_SRC=()
MOVED_DST=()
MOVED_SUDO=()

rollback() {
  err_msg "[错误] 卸载过程中发生异常，正在自动回滚已移动的文件..." \
          "[Error] An error occurred during uninstall; rolling back moved files..."
  local idx
  for (( idx=${#MOVED_SRC[@]}-1; idx>=0; idx-- )); do
    local src="${MOVED_SRC[$idx]}"
    local dst="${MOVED_DST[$idx]}"
    local need_sudo="${MOVED_SUDO[$idx]}"
    if [[ -e "${dst}" || -L "${dst}" ]]; then
      if [[ "${need_sudo}" == "1" ]]; then
        sudo mv "${dst}" "${src}" || true
      else
        mv "${dst}" "${src}" || true
      fi
    fi
  done
  rm -rf "${QUARANTINE}" || true
  err_msg "已回滚至卸载前状态。" "Rolled back to pre-uninstall state."
  exit 1
}
trap rollback ERR

move_to_quarantine() {
  local target="$1"
  local use_sudo="$2"
  if [[ ! -e "${target}" && ! -L "${target}" ]]; then
    return 0
  fi
  local slot="${QUARANTINE}/item_${#MOVED_SRC[@]}"
  if [[ "${use_sudo}" == "1" ]]; then
    sudo mv "${target}" "${slot}"
  else
    mv "${target}" "${slot}"
  fi
  MOVED_SRC+=("${target}")
  MOVED_DST+=("${slot}")
  MOVED_SUDO+=("${use_sudo}")
}

if pgrep -x "sanctuary-core" >/dev/null 2>&1; then
  msg "正在停止运行中的 Sanctuary Core..." "Stopping running Sanctuary Core..."
  pkill -TERM -x "sanctuary-core" || true
  sleep 1
fi

msg "正在移除应用程序与桌面快捷方式..." "Removing application and desktop shortcut..."
for app in "${APP_CANDIDATES[@]}"; do
  if [[ -d "${app}" ]]; then
    parent_dir="$(dirname "${app}")"
    if [[ -w "${parent_dir}" && -w "${app}" ]]; then
      move_to_quarantine "${app}" "0"
    else
      move_to_quarantine "${app}" "1"
    fi
  fi
done
move_to_quarantine "${DESKTOP_LINK}" "0"

if [[ "${PURGE_DATA}" =~ ^[Yy]$ ]]; then
  msg "正在清理配置、数据、日志与文档目录..." "Removing configuration, data, logs, and docs..."
  move_to_quarantine "${PREF_DIR}" "0"
  move_to_quarantine "${DATA_DIR}" "0"
  move_to_quarantine "${LOG_DIR}" "0"
  move_to_quarantine "${DOC_DIR}" "0"
fi

if pkgutil --pkg-info "${BUNDLE_ID}" >/dev/null 2>&1; then
  msg "正在注销 macOS pkg 安装收据 (${BUNDLE_ID})..." "Forgetting macOS pkg receipt (${BUNDLE_ID})..."
  sudo pkgutil --forget "${BUNDLE_ID}" || true
fi
if pkgutil --volume "${HOME}" --pkg-info "${BUNDLE_ID}" >/dev/null 2>&1; then
  pkgutil --volume "${HOME}" --forget "${BUNDLE_ID}" || true
fi

trap - ERR
rm -rf "${QUARANTINE}" 2>/dev/null || sudo rm -rf "${QUARANTINE}"
msg "Sanctuary Core 已完成标准化卸载。" "Sanctuary Core has been uninstalled."
