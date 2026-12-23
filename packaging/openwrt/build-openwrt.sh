#!/usr/bin/env bash
set -euo pipefail

# OpenWrt 轻量 musl 软路由多架构静态编译与打包脚本
# - 禁止盲目开启 -C target-cpu=native（自动清洗继承的 RUSTFLAGS）
# - 优先使用 cargo-zigbuild，回退至 cross
# - 自动关闭 GUI 与浏览器同步依赖，产出纯静态 musl 二进制
# - 使用 UPX 进一步加壳压缩（不支持的架构自动回退）
# - 产出标准 OpenWrt .ipk 安装包及免 opkg 的 .tar.gz 压缩包

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"

ARCH_ARG="all"
BUILDER="auto"
FEATURE_PROFILE="music"
USE_UPX=1
OUT_DIR="${REPO_ROOT}/dist/openwrt"

usage() {
	cat <<'EOF'
Usage: build-openwrt.sh [options]

Options:
  --arch <arch>         目标架构: x86_64 | aarch64 | armv7 | riscv64 | all (默认: all)
  --builder <tool>      交叉编译工具: auto | zigbuild | cross (默认: auto)
  --features <profile>  特性集: music (默认，含音乐曲库) | minimal (最精简，仅核心博客)
  --no-upx              跳过 UPX 加壳压缩
  --output-dir <dir>    产物输出目录 (默认: dist/openwrt)
  -h, --help            显示帮助信息
EOF
}

while [[ $# -gt 0 ]]; do
	case "$1" in
		--arch)
			ARCH_ARG="${2:?missing --arch value}"
			shift 2
			;;
		--builder)
			BUILDER="${2:?missing --builder value}"
			shift 2
			;;
		--features)
			FEATURE_PROFILE="${2:?missing --features value}"
			shift 2
			;;
		--no-upx)
			USE_UPX=0
			shift
			;;
		--output-dir)
			OUT_DIR="${2:?missing --output-dir value}"
			shift 2
			;;
		-h|--help)
			usage
			exit 0
			;;
		*)
			echo "Error: unknown option '$1'" >&2
			usage >&2
			exit 1
			;;
	esac
done

# 读取 Cargo.toml 中的版本号
PKG_VERSION="$(awk -F'"' '/^version[[:space:]]*=/ { print $2; exit }' "${REPO_ROOT}/Cargo.toml")"
PKG_NAME="sanctuary-core"

if [[ -z "${PKG_VERSION}" ]]; then
	echo "Error: failed to read package version from Cargo.toml" >&2
	exit 1
fi

# 严格清洗 -C target-cpu=native，避免编译出在异构软路由 CPU 上 SIGILL 的产物
sanitize_rustflags() {
	if [[ -n "${RUSTFLAGS:-}" ]]; then
		local cleaned
		cleaned="$(printf '%s' "${RUSTFLAGS}" | sed -E 's/-C[[:space:]]*target-cpu=native//g' | tr -s ' ')"
		if [[ "${cleaned}" != "${RUSTFLAGS}" ]]; then
			echo "[warn] 检测到环境变量 RUSTFLAGS 包含 -C target-cpu=native，已自动移除以确保软路由通用兼容性"
		fi
		RUSTFLAGS="${cleaned}"
	fi

	if [[ -n "${CARGO_ENCODED_RUSTFLAGS:-}" ]]; then
		if printf '%s' "${CARGO_ENCODED_RUSTFLAGS}" | grep -q 'target-cpu=native'; then
			echo "[warn] 检测到 CARGO_ENCODED_RUSTFLAGS 包含 target-cpu=native，已清空以确保软路由通用兼容性"
			unset CARGO_ENCODED_RUSTFLAGS
		fi
	fi

	# 强制静态链接 musl CRT
	if [[ "${RUSTFLAGS:-}" != *"target-feature=+crt-static"* ]]; then
		RUSTFLAGS="${RUSTFLAGS:+${RUSTFLAGS} }-C target-feature=+crt-static"
	fi
	export RUSTFLAGS
}

resolve_builder() {
	if [[ "${BUILDER}" == "auto" ]]; then
		if command -v cargo-zigbuild >/dev/null 2>&1 && command -v zig >/dev/null 2>&1; then
			BUILDER="zigbuild"
		elif command -v cross >/dev/null 2>&1; then
			BUILDER="cross"
		else
			cat >&2 <<'EOF'
Error: 未找到 cargo-zigbuild (+ zig) 或 cross。
请任选其一安装后再运行：
  方案 A (推荐，无需 Docker):
    cargo install cargo-zigbuild
    # macOS: brew install zig   |   Linux: 通过包管理器安装 zig
  方案 B (Docker 容器交叉编译):
    cargo install cross --git https://github.com/cross-rs/cross
EOF
			exit 1
		fi
	elif [[ "${BUILDER}" == "zigbuild" ]]; then
		if ! command -v cargo-zigbuild >/dev/null 2>&1 || ! command -v zig >/dev/null 2>&1; then
			echo "Error: --builder zigbuild 需要同时安装 cargo-zigbuild 与 zig" >&2
			exit 1
		fi
	elif [[ "${BUILDER}" == "cross" ]]; then
		if ! command -v cross >/dev/null 2>&1; then
			echo "Error: --builder cross 需要安装 cross" >&2
			exit 1
		fi
	else
		echo "Error: unsupported --builder '${BUILDER}' (use auto|zigbuild|cross)" >&2
		exit 1
	fi
}

# 创建可移植的 tar.gz（兼容 GNU tar 与 macOS BSD tar）
make_targz() {
	local out_file="$1"
	local src_dir="$2"
	shift 2
	if tar --version 2>/dev/null | grep -qi 'gnu tar'; then
		tar --numeric-owner --owner=0 --group=0 -C "${src_dir}" -czf "${out_file}" "$@"
	else
		COPYFILE_DISABLE=1 tar -C "${src_dir}" -czf "${out_file}" "$@"
	fi
}

file_size_bytes() {
	local f="$1"
	if stat -c%s "$f" >/dev/null 2>&1; then
		stat -c%s "$f"
	else
		stat -f%z "$f"
	fi
}

compress_with_upx() {
	local bin_path="$1"
	if [[ "${USE_UPX}" -ne 1 ]]; then
		echo "[upx] 已通过 --no-upx 跳过加壳压缩"
		return 0
	fi
	if ! command -v upx >/dev/null 2>&1; then
		echo "[upx] 未检测到 upx 命令，跳过加壳压缩（可安装 upx 以进一步减小软路由 Flash 占用）"
		return 0
	fi

	local before_bytes after_bytes backup_path
	before_bytes="$(file_size_bytes "${bin_path}")"
	backup_path="${bin_path}.pre-upx"
	cp "${bin_path}" "${backup_path}"

	if upx --best --lzma -q "${bin_path}" >/dev/null 2>&1; then
		after_bytes="$(file_size_bytes "${bin_path}")"
		rm -f "${backup_path}"
		echo "[upx] LZMA 压缩完成: ${before_bytes} -> ${after_bytes} bytes"
	elif cp "${backup_path}" "${bin_path}" && upx --best -q "${bin_path}" >/dev/null 2>&1; then
		after_bytes="$(file_size_bytes "${bin_path}")"
		rm -f "${backup_path}"
		echo "[upx] 标准 --best 压缩完成: ${before_bytes} -> ${after_bytes} bytes"
	else
		mv "${backup_path}" "${bin_path}"
		echo "[upx] 当前架构不受本机 UPX 支持，已保留未加壳的静态二进制 (${before_bytes} bytes)"
	fi
}

package_target() {
	local arch_key="$1"
	local rust_target="$2"
	local opkg_arch="$3"

	echo ""
	echo "============================================================"
	echo " 构建 OpenWrt 目标: ${arch_key} (${rust_target} / opkg: ${opkg_arch})"
	echo "============================================================"

	local -a feature_args=("--no-default-features")
	if [[ "${FEATURE_PROFILE}" == "music" ]]; then
		feature_args+=("--features" "music")
	elif [[ "${FEATURE_PROFILE}" != "minimal" ]]; then
		echo "Error: unsupported --features '${FEATURE_PROFILE}' (use music|minimal)" >&2
		exit 1
	fi

	if [[ "${BUILDER}" == "zigbuild" ]]; then
		if command -v rustup >/dev/null 2>&1; then
			rustup target add "${rust_target}" >/dev/null 2>&1 || true
		fi
		(cd "${REPO_ROOT}" && cargo zigbuild --release --target "${rust_target}" "${feature_args[@]}")
	else
		(cd "${REPO_ROOT}" && cross build --release --target "${rust_target}" "${feature_args[@]}")
	fi

	local built_bin="${REPO_ROOT}/target/${rust_target}/release/${PKG_NAME}"
	if [[ ! -f "${built_bin}" ]]; then
		echo "Error: expected binary not found at ${built_bin}" >&2
		exit 1
	fi

	mkdir -p "${OUT_DIR}"
	local work_dir
	work_dir="$(mktemp -d)"
	trap 'rm -rf "${work_dir}"' RETURN

	local stage_bin="${work_dir}/${PKG_NAME}"
	cp "${built_bin}" "${stage_bin}"
	chmod 0755 "${stage_bin}"

	compress_with_upx "${stage_bin}"

	local bin_size_kb
	bin_size_kb=$(( ($(file_size_bytes "${stage_bin}") + 1023) / 1024 ))

	# 1. 组装标准 OpenWrt .ipk
	local ipk_root="${work_dir}/ipk"
	local data_root="${ipk_root}/data"
	local ctrl_root="${ipk_root}/control"
	mkdir -p \
		"${data_root}/usr/bin" \
		"${data_root}/etc/init.d" \
		"${data_root}/etc/config" \
		"${data_root}/etc/sanctuary-core" \
		"${ctrl_root}"

	cp "${stage_bin}" "${data_root}/usr/bin/${PKG_NAME}"
	cp "${SCRIPT_DIR}/sanctuary-core.init" "${data_root}/etc/init.d/${PKG_NAME}"
	cp "${SCRIPT_DIR}/sanctuary-core.uci" "${data_root}/etc/config/${PKG_NAME}"
	chmod 0755 "${data_root}/usr/bin/${PKG_NAME}" "${data_root}/etc/init.d/${PKG_NAME}"
	chmod 0644 "${data_root}/etc/config/${PKG_NAME}"

	cat > "${ctrl_root}/control" <<EOF
Package: ${PKG_NAME}
Version: ${PKG_VERSION}-1
Architecture: ${opkg_arch}
Maintainer: Sanctuary Core
Section: net
Priority: optional
Installed-Size: ${bin_size_kb}
Description: Sanctuary Core lightweight personal blog server (static musl build for OpenWrt)
EOF

	cat > "${ctrl_root}/conffiles" <<EOF
/etc/config/${PKG_NAME}
EOF

	cat > "${ctrl_root}/postinst" <<'EOF'
#!/bin/sh
[ -n "${IPKG_INSTROOT}" ] && exit 0
/etc/init.d/sanctuary-core enable
/etc/init.d/sanctuary-core restart || true
exit 0
EOF

	cat > "${ctrl_root}/prerm" <<'EOF'
#!/bin/sh
[ -n "${IPKG_INSTROOT}" ] && exit 0
/etc/init.d/sanctuary-core stop || true
/etc/init.d/sanctuary-core disable || true
exit 0
EOF
	chmod 0755 "${ctrl_root}/postinst" "${ctrl_root}/prerm"

	printf '2.0\n' > "${ipk_root}/debian-binary"
	make_targz "${ipk_root}/data.tar.gz" "${data_root}" .
	make_targz "${ipk_root}/control.tar.gz" "${ctrl_root}" ./control ./conffiles ./postinst ./prerm

	local ipk_name="${PKG_NAME}_${PKG_VERSION}-1_${opkg_arch}.ipk"
	local ipk_path="${OUT_DIR}/${ipk_name}"
	make_targz "${ipk_path}" "${ipk_root}" ./debian-binary ./data.tar.gz ./control.tar.gz

	# 2. 组装独立 .tar.gz（适合无 opkg 或直接解压部署的软路由）
	local tar_stage="${work_dir}/${PKG_NAME}-${PKG_VERSION}-openwrt-${arch_key}"
	mkdir -p "${tar_stage}"
	cp "${stage_bin}" "${tar_stage}/${PKG_NAME}"
	cp "${SCRIPT_DIR}/sanctuary-core.init" "${tar_stage}/sanctuary-core.init"
	cp "${SCRIPT_DIR}/sanctuary-core.uci" "${tar_stage}/sanctuary-core.uci"

	cat > "${tar_stage}/install.sh" <<'EOF'
#!/bin/sh
set -eu
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
install -d /usr/bin /etc/init.d /etc/config /etc/sanctuary-core /opt/sanctuary-core/data /opt/sanctuary-core/database /tmp/sanctuary-core/log
install -m 0755 "${SCRIPT_DIR}/sanctuary-core" /usr/bin/sanctuary-core
install -m 0755 "${SCRIPT_DIR}/sanctuary-core.init" /etc/init.d/sanctuary-core
if [ ! -f /etc/config/sanctuary-core ]; then
	install -m 0644 "${SCRIPT_DIR}/sanctuary-core.uci" /etc/config/sanctuary-core
fi
/etc/init.d/sanctuary-core enable
/etc/init.d/sanctuary-core restart
echo "Sanctuary Core 已安装并启动。配置文件: /etc/config/sanctuary-core"
EOF
	chmod 0755 "${tar_stage}/install.sh"

	local tar_name="${PKG_NAME}-${PKG_VERSION}-openwrt-${arch_key}-musl.tar.gz"
	local tar_path="${OUT_DIR}/${tar_name}"
	make_targz "${tar_path}" "${work_dir}" "$(basename "${tar_stage}")"

	echo "[done] IPK: ${ipk_path}"
	echo "[done] TAR: ${tar_path}"
}

sanitize_rustflags
resolve_builder

echo "[info] Builder: ${BUILDER} | Features: ${FEATURE_PROFILE} | RUSTFLAGS: ${RUSTFLAGS}"

case "${ARCH_ARG}" in
	x86_64)
		package_target "x86_64" "x86_64-unknown-linux-musl" "x86_64"
		;;
	aarch64)
		package_target "aarch64" "aarch64-unknown-linux-musl" "aarch64_generic"
		;;
	armv7)
		package_target "armv7" "armv7-unknown-linux-musleabihf" "arm_cortex-a7_neon-vfpv4"
		;;
	riscv64)
		package_target "riscv64" "riscv64gc-unknown-linux-musl" "riscv64_riscv64"
		;;
	all)
		package_target "x86_64" "x86_64-unknown-linux-musl" "x86_64"
		package_target "aarch64" "aarch64-unknown-linux-musl" "aarch64_generic"
		package_target "armv7" "armv7-unknown-linux-musleabihf" "arm_cortex-a7_neon-vfpv4"
		package_target "riscv64" "riscv64gc-unknown-linux-musl" "riscv64_riscv64"
		;;
	*)
		echo "Error: unsupported --arch '${ARCH_ARG}' (use x86_64|aarch64|armv7|riscv64|all)" >&2
		exit 1
		;;
esac
