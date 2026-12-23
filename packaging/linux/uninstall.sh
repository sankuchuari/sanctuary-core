#!/usr/bin/env bash
# Sanctuary Core Linux 标准化卸载脚本（支持包管理器自动识别 + 隔离区失败回滚 + 中英文自动切换）
set -euo pipefail

_is_zh() {
  local loc="${LC_ALL:-${LC_MESSAGES:-${LANGUAGE:-${LANG:-}}}}"
  case "${loc}" in
    zh*|ZH*|Zh*) return 0 ;;
    *) return 1 ;;
  esac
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

INSTALL_DIR="${INSTALL_DIR:-/opt/Sanctuary}"
PURGE_USER_DATA="0"

usage() {
  if [[ "${IS_ZH}" == "1" ]]; then
    cat <<EOF
用法: $0 [--install-dir /opt/Sanctuary] [--purge-user-data]
说明:
  - 若由 pacman / dpkg / rpm 安装，优先调用对应包管理器执行标准化卸载；
  - 若为自定义目录安装，则将安装目录与桌面入口移入临时隔离区，任一步失败自动回滚；
  - 传入 --purge-user-data 时额外调用 sanctuary-core --purge-user-data 清理当前用户配置/数据/日志。
EOF
  else
    cat <<EOF
Usage: $0 [--install-dir /opt/Sanctuary] [--purge-user-data]
Notes:
  - Uses pacman / dpkg / rpm automatically if installed via a system package manager;
  - For custom install directories, moves files into a temporary quarantine with automatic rollback on failure;
  - Pass --purge-user-data to also remove user config, data, database, and logs.
EOF
  fi
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --install-dir)
      INSTALL_DIR="${2:-/opt/Sanctuary}"
      shift 2
      ;;
    --purge-user-data)
      PURGE_USER_DATA="1"
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      err_msg "未知参数: $1" "Unknown argument: $1"
      usage
      exit 2
      ;;
  esac
done

if pgrep -x "sanctuary-core" >/dev/null 2>&1; then
  msg "正在停止运行中的 Sanctuary Core..." "Stopping running Sanctuary Core..."
  pkill -TERM -x "sanctuary-core" || true
  sleep 1
fi

# 1. 如用户请求清理个人数据，先在二进制尚存在时执行内置带回滚清理
if [[ "${PURGE_USER_DATA}" == "1" ]]; then
  if [[ -x "${INSTALL_DIR}/bin/sanctuary-core" ]]; then
    SANCTUARY_PORTABLE=0 "${INSTALL_DIR}/bin/sanctuary-core" --purge-user-data
  elif command -v sanctuary-core >/dev/null 2>&1; then
    SANCTUARY_PORTABLE=0 sanctuary-core --purge-user-data
  else
    msg "警告: 未找到 sanctuary-core 二进制，改为直接清理 XDG 标准目录..." \
        "Warning: sanctuary-core binary not found; cleaning XDG directories directly..."
    rm -rf "${XDG_CONFIG_HOME:-$HOME/.config}/Sanctuary" \
           "${XDG_DATA_HOME:-$HOME/.local/share}/Sanctuary" \
           "${XDG_STATE_HOME:-$HOME/.local/state}/Sanctuary"
  fi
fi

# 2. 优先检测系统包管理器，走标准化包卸载
if command -v pacman >/dev/null 2>&1 && pacman -Qi sanctuary-core >/dev/null 2>&1; then
  msg "检测到 Arch Linux 安装记录，执行 pacman -Rns sanctuary-core..." \
      "Detected Arch Linux package, running pacman -Rns sanctuary-core..."
  sudo pacman -Rns --noconfirm sanctuary-core
  rm -f "${HOME}/Desktop/sanctuary-core.desktop" "${HOME}/桌面/sanctuary-core.desktop"
  msg "Sanctuary Core 已通过 pacman 完成卸载。" \
      "Sanctuary Core has been uninstalled via pacman."
  exit 0
fi

if command -v dpkg >/dev/null 2>&1 && dpkg -s sanctuary-core >/dev/null 2>&1; then
  msg "检测到 Debian/Ubuntu 安装记录，执行 dpkg/apt 卸载..." \
      "Detected Debian/Ubuntu package, uninstalling via dpkg/apt..."
  if command -v apt-get >/dev/null 2>&1; then
    sudo apt-get remove --purge -y sanctuary-core
  else
    sudo dpkg --purge sanctuary-core
  fi
  rm -f "${HOME}/Desktop/sanctuary-core.desktop" "${HOME}/桌面/sanctuary-core.desktop"
  msg "Sanctuary Core 已通过 deb 包管理器完成卸载。" \
      "Sanctuary Core has been uninstalled via deb package manager."
  exit 0
fi

if command -v rpm >/dev/null 2>&1 && rpm -q sanctuary-core >/dev/null 2>&1; then
  msg "检测到 RPM 安装记录，执行 dnf/rpm 卸载..." \
      "Detected RPM package, uninstalling via dnf/rpm..."
  if command -v dnf >/dev/null 2>&1; then
    sudo dnf remove -y sanctuary-core
  else
    sudo rpm -e sanctuary-core
  fi
  rm -f "${HOME}/Desktop/sanctuary-core.desktop" "${HOME}/桌面/sanctuary-core.desktop"
  msg "Sanctuary Core 已通过 rpm 包管理器完成卸载。" \
      "Sanctuary Core has been uninstalled via rpm package manager."
  exit 0
fi

# 3. 自定义安装目录回退：隔离区移动 + 失败全量回滚
QUARANTINE="$(mktemp -d "${TMPDIR:-/tmp}/sanctuary-linux-uninstall.XXXXXX")"
MOVED_SRC=()
MOVED_DST=()

rollback() {
  err_msg "[错误] 卸载过程发生异常，正在回滚已移动的文件..." \
          "[Error] An error occurred during uninstall; rolling back moved files..."
  local idx
  for (( idx=${#MOVED_SRC[@]}-1; idx>=0; idx-- )); do
    local src="${MOVED_SRC[$idx]}"
    local dst="${MOVED_DST[$idx]}"
    if [[ -e "${dst}" || -L "${dst}" ]]; then
      if [[ "${src}" == /opt/* || "${src}" == /usr/* ]]; then
        sudo mv "${dst}" "${src}" || true
      else
        mv "${dst}" "${src}" || true
      fi
    fi
  done
  rm -rf "${QUARANTINE}" || true
  exit 1
}
trap rollback ERR

move_item() {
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
}

move_item "${INSTALL_DIR}" "1"
move_item "/usr/local/bin/sanctuary-core" "1"
move_item "/usr/share/applications/sanctuary-core.desktop" "1"
move_item "${HOME}/Desktop/sanctuary-core.desktop" "0"
move_item "${HOME}/桌面/sanctuary-core.desktop" "0"

trap - ERR
sudo rm -rf "${QUARANTINE}" || rm -rf "${QUARANTINE}"
msg "Sanctuary Core 已完成标准化卸载。" \
    "Sanctuary Core has been uninstalled."
