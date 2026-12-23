#!/usr/bin/env bash
# Sanctuary Core RPM 打包脚本（支持 x86_64 与 aarch64）
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd)"
VERSION="${VERSION:-$(sed -n 's/^version = "\([^"]*\)"/\1/p' "${REPO_ROOT}/Cargo.toml" | head -n1)}"
ARCH_MODE="all"

usage() {
  cat <<EOF
用法: $0 [--arch all|x86_64|aarch64] [--version X.Y.Z]
说明:
  支持生成 x86_64 与 aarch64 两种 .rpm 安装包。
  若已在外部编好二进制，可通过 PREBUILT_BIN_X86_64 / PREBUILT_BIN_AARCH64 传入跳过编译。
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --arch)
      ARCH_MODE="${2:-all}"
      shift 2
      ;;
    --version)
      VERSION="${2:-$VERSION}"
      shift 2
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "未知参数: $1" >&2
      usage
      exit 2
      ;;
  esac
done

case "${ARCH_MODE}" in
  all) ARCHES=("x86_64" "aarch64") ;;
  x86_64) ARCHES=("x86_64") ;;
  aarch64|arm64) ARCHES=("aarch64") ;;
  *)
    echo "不支持的架构: ${ARCH_MODE}" >&2
    exit 2
    ;;
esac

OUT_DIR="${REPO_ROOT}/dist/linux/rpm"
mkdir -p "${OUT_DIR}"

build_one() {
  local arch="$1"
  local rust_target prebuilt_bin
  if [[ "${arch}" == "x86_64" ]]; then
    rust_target="x86_64-unknown-linux-gnu"
    prebuilt_bin="${PREBUILT_BIN_X86_64:-}"
  else
    rust_target="aarch64-unknown-linux-gnu"
    prebuilt_bin="${PREBUILT_BIN_AARCH64:-}"
  fi

  local bin_path="${prebuilt_bin}"
  if [[ -z "${bin_path}" ]]; then
    echo "[rpm:${arch}] 编译 ${rust_target}..."
    (cd "${REPO_ROOT}" && cargo build --release --target "${rust_target}")
    bin_path="${REPO_ROOT}/target/${rust_target}/release/sanctuary-core"
  fi
  if [[ ! -f "${bin_path}" ]]; then
    echo "错误: 未找到目标二进制 ${bin_path}" >&2
    exit 1
  fi

  local topdir
  topdir="$(mktemp -d "${TMPDIR:-/tmp}/sanctuary-rpm-${arch}.XXXXXX")"
  trap 'rm -rf "${topdir}"' RETURN
  mkdir -p "${topdir}"/{BUILD,RPMS,SOURCES,SPECS,SRPMS}

  rpmbuild -bb \
    --target "${arch}" \
    --define "_topdir ${topdir}" \
    --define "_sanctuary_version ${VERSION}" \
    --define "_sanctuary_repo ${REPO_ROOT}" \
    --define "_sanctuary_bin ${bin_path}" \
    "${SCRIPT_DIR}/sanctuary-core.spec"

  cp -f "${topdir}/RPMS/${arch}/"*.rpm "${OUT_DIR}/"
  echo "[rpm:${arch}] 构建完成，输出目录: ${OUT_DIR}"
}

for a in "${ARCHES[@]}"; do
  build_one "${a}"
done
