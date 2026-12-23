#!/usr/bin/env bash
# Sanctuary Core Debian/Ubuntu .deb 打包脚本（支持 x86_64 [amd64] 与 aarch64 [arm64]）
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd)"
VERSION="${VERSION:-$(sed -n 's/^version = "\([^"]*\)"/\1/p' "${REPO_ROOT}/Cargo.toml" | head -n1)}"
ARCH_MODE="all"
INSTALL_PREFIX="${INSTALL_PREFIX:-/opt/Sanctuary}"

usage() {
  cat <<EOF
用法: $0 [--arch all|x86_64|aarch64] [--version X.Y.Z] [--prefix /opt/Sanctuary]
说明:
  支持交叉编译生成 amd64 (x86_64) 与 arm64 (aarch64) 两种 .deb 安装包。
  若已在外部通过 cross / cargo 编好二进制，可通过 PREBUILT_BIN_X86_64 / PREBUILT_BIN_AARCH64 传入跳过编译。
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
    --prefix)
      INSTALL_PREFIX="${2:-/opt/Sanctuary}"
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
  all)     ARCHES=("x86_64" "aarch64") ;;
  x86_64|amd64) ARCHES=("x86_64") ;;
  aarch64|arm64) ARCHES=("aarch64") ;;
  *)
    echo "不支持的架构: ${ARCH_MODE}" >&2
    exit 2
    ;;
esac

OUT_DIR="${REPO_ROOT}/dist/linux/deb"
mkdir -p "${OUT_DIR}"

build_one() {
  local arch="$1"
  local deb_arch rust_target prebuilt_bin
  if [[ "${arch}" == "x86_64" ]]; then
    deb_arch="amd64"
    rust_target="x86_64-unknown-linux-gnu"
    prebuilt_bin="${PREBUILT_BIN_X86_64:-}"
  else
    deb_arch="arm64"
    rust_target="aarch64-unknown-linux-gnu"
    prebuilt_bin="${PREBUILT_BIN_AARCH64:-}"
  fi

  local bin_path="${prebuilt_bin}"
  if [[ -z "${bin_path}" ]]; then
    echo "[deb:${deb_arch}] 编译 ${rust_target}..."
    (cd "${REPO_ROOT}" && cargo build --release --target "${rust_target}")
    bin_path="${REPO_ROOT}/target/${rust_target}/release/sanctuary-core"
  fi
  if [[ ! -f "${bin_path}" ]]; then
    echo "错误: 未找到目标二进制 ${bin_path}" >&2
    exit 1
  fi

  local stage
  stage="$(mktemp -d "${TMPDIR:-/tmp}/sanctuary-deb-${deb_arch}.XXXXXX")"
  trap 'rm -rf "${stage}"' RETURN

  local prefix_rel="${INSTALL_PREFIX#/}"
  mkdir -p \
    "${stage}/DEBIAN" \
    "${stage}/${prefix_rel}/bin" \
    "${stage}/${prefix_rel}/doc" \
    "${stage}/${prefix_rel}/styles" \
    "${stage}/usr/bin" \
    "${stage}/usr/share/applications"

  install -m 0755 "${bin_path}" "${stage}/${prefix_rel}/bin/sanctuary-core"
  install -m 0644 "${REPO_ROOT}/docs/zh/LICENSE_AGREEMENT.md" "${stage}/${prefix_rel}/doc/LICENSE_AGREEMENT.md"
  install -m 0644 "${REPO_ROOT}/docs/zh/usage.md" "${stage}/${prefix_rel}/doc/USAGE.md"
  install -m 0755 "${REPO_ROOT}/packaging/linux/uninstall.sh" "${stage}/${prefix_rel}/uninstall.sh"
  if [[ -d "${REPO_ROOT}/styles" ]]; then
    cp -a "${REPO_ROOT}/styles/." "${stage}/${prefix_rel}/styles/"
  fi

  sed "s|/opt/Sanctuary|${INSTALL_PREFIX}|g" \
    "${REPO_ROOT}/packaging/linux/sanctuary-core.desktop" \
    > "${stage}/usr/share/applications/sanctuary-core.desktop"
  chmod 0644 "${stage}/usr/share/applications/sanctuary-core.desktop"
  if [[ -f "${REPO_ROOT}/docs/assets/logo.png" ]]; then
    install -Dm644 "${REPO_ROOT}/docs/assets/logo.png" "${stage}/usr/share/icons/hicolor/256x256/apps/sanctuary-core.png"
    install -Dm644 "${REPO_ROOT}/docs/assets/logo.png" "${stage}/usr/share/pixmaps/sanctuary-core.png"
  fi
  ln -s "${INSTALL_PREFIX}/bin/sanctuary-core" "${stage}/usr/bin/sanctuary-core"

  local installed_kb
  installed_kb="$(du -sk "${stage}" | awk '{print $1}')"

  cat > "${stage}/DEBIAN/control" <<EOF
Package: sanctuary-core
Version: ${VERSION}
Section: net
Priority: optional
Architecture: ${deb_arch}
Installed-Size: ${installed_kb}
Depends: libc6, libgcc-s1, libssl3 | libssl1.1, libsqlite3-0, libxkbcommon0
Recommends: ffmpeg
Maintainer: Sanctuary Project <https://github.com/sankuchuari/sanctuary-core>
Homepage: https://github.com/sankuchuari/sanctuary-core
Description: 自托管个人空间与博客引擎（Rust + 原生 Material 3 GUI）
 安装主程序至 ${INSTALL_PREFIX}/bin/sanctuary-core，基础协议与使用说明至 ${INSTALL_PREFIX}/doc/，
 并在首次启动时进入 8 步初始化配置向导。
EOF

  cat > "${stage}/DEBIAN/preinst" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if pgrep -x "sanctuary-core" >/dev/null 2>&1; then
  pkill -TERM -x "sanctuary-core" || true
  sleep 1
fi
EOF

  cat > "${stage}/DEBIAN/postinst" <<EOF
#!/usr/bin/env bash
set -euo pipefail
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database -q /usr/share/applications || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || true
fi
case "\${LC_ALL:-\${LC_MESSAGES:-\${LANGUAGE:-\${LANG:-}}}}" in
  zh*|ZH*|Zh*)
    echo "Sanctuary Core 已安装至 ${INSTALL_PREFIX}，首次启动将自动进入 8 步初始化配置向导。"
    ;;
  *)
    echo "Sanctuary Core installed to ${INSTALL_PREFIX}. Launch it to start the 8-step setup wizard."
    ;;
esac
EOF

  cat > "${stage}/DEBIAN/prerm" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if pgrep -x "sanctuary-core" >/dev/null 2>&1; then
  pkill -TERM -x "sanctuary-core" || true
  sleep 1
fi
EOF

  cat > "${stage}/DEBIAN/postrm" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database -q /usr/share/applications || true
fi
EOF

  chmod 0755 \
    "${stage}/DEBIAN/preinst" \
    "${stage}/DEBIAN/postinst" \
    "${stage}/DEBIAN/prerm" \
    "${stage}/DEBIAN/postrm"

  local out_deb="${OUT_DIR}/sanctuary-core_${VERSION}_${deb_arch}.deb"
  dpkg-deb --root-owner-group --build "${stage}" "${out_deb}"
  echo "[deb:${deb_arch}] 构建完成: ${out_deb}"
}

for a in "${ARCHES[@]}"; do
  build_one "${a}"
done
