#!/usr/bin/env bash
# Sanctuary Core macOS .pkg 打包脚本（支持 universal [x86_64 + aarch64]、x86_64、aarch64）
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
APP_NAME="Sanctuary Core"
BUNDLE_ID="org.sanctuary.core"
VERSION="${VERSION:-$(sed -n 's/^version = "\([^"]*\)"/\1/p' "${REPO_ROOT}/Cargo.toml" | head -n1)}"
ARCH_MODE="universal"
SIGN_APP_ID="${SIGN_APP_ID:-}"
SIGN_PKG_ID="${SIGN_PKG_ID:-}"

usage() {
  cat <<EOF
用法: $0 [--arch universal|x86_64|aarch64] [--version X.Y.Z]
环境变量（可选）:
  SIGN_APP_ID   Developer ID Application 证书名称
  SIGN_PKG_ID   Developer ID Installer 证书名称
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --arch)
      ARCH_MODE="${2:-universal}"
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
  universal)
    TARGETS=("x86_64-apple-darwin" "aarch64-apple-darwin")
    HOST_ARCHS="x86_64,arm64"
    ;;
  x86_64)
    TARGETS=("x86_64-apple-darwin")
    HOST_ARCHS="x86_64"
    ;;
  aarch64|arm64)
    ARCH_MODE="aarch64"
    TARGETS=("aarch64-apple-darwin")
    HOST_ARCHS="arm64"
    ;;
  *)
    echo "不支持的架构参数: ${ARCH_MODE}（仅支持 universal / x86_64 / aarch64）" >&2
    exit 2
    ;;
esac

WORK_DIR="$(mktemp -d "${TMPDIR:-/tmp}/sanctuary-macos-pkg.XXXXXX")"
cleanup() {
  rm -rf "${WORK_DIR}"
}
trap cleanup EXIT

echo "[1/5] 编译 macOS Release 二进制 (${ARCH_MODE})..."
cd "${REPO_ROOT}"
for target in "${TARGETS[@]}"; do
  echo "  -> cargo build --release --target ${target}"
  cargo build --release --target "${target}"
done

PAYLOAD_ROOT="${WORK_DIR}/payload"
APP_BUNDLE="${PAYLOAD_ROOT}/Applications/${APP_NAME}.app"
mkdir -p "${APP_BUNDLE}/Contents/MacOS" \
         "${APP_BUNDLE}/Contents/Resources/docs/zh" \
         "${APP_BUNDLE}/Contents/Resources/styles"

BIN_OUT="${APP_BUNDLE}/Contents/MacOS/sanctuary-core"
if [[ "${ARCH_MODE}" == "universal" ]]; then
  echo "[2/5] 使用 lipo 合并 x86_64 + aarch64 Universal Binary..."
  lipo -create \
    "${REPO_ROOT}/target/x86_64-apple-darwin/release/sanctuary-core" \
    "${REPO_ROOT}/target/aarch64-apple-darwin/release/sanctuary-core" \
    -output "${BIN_OUT}"
  lipo -info "${BIN_OUT}"
else
  echo "[2/5] 复制单架构二进制 (${TARGETS[0]})..."
  cp "${REPO_ROOT}/target/${TARGETS[0]}/release/sanctuary-core" "${BIN_OUT}"
fi
chmod 0755 "${BIN_OUT}"

echo "[3/5] 组装 ${APP_NAME}.app 资源与文档..."
if [[ -f "${REPO_ROOT}/assets/icon.icns" ]]; then
  cp "${REPO_ROOT}/assets/icon.icns" "${APP_BUNDLE}/Contents/Resources/icon.icns"
fi
cp "${REPO_ROOT}/docs/zh/LICENSE_AGREEMENT.md" "${APP_BUNDLE}/Contents/Resources/docs/zh/"
cp "${REPO_ROOT}/docs/zh/usage.md" "${APP_BUNDLE}/Contents/Resources/docs/zh/USAGE.md"
if [[ -d "${REPO_ROOT}/styles" ]]; then
  cp -R "${REPO_ROOT}/styles/"* "${APP_BUNDLE}/Contents/Resources/styles/"
fi
cp "${SCRIPT_DIR}/uninstall.command" "${APP_BUNDLE}/Contents/Resources/uninstall.command"
chmod 0755 "${APP_BUNDLE}/Contents/Resources/uninstall.command"

cat > "${APP_BUNDLE}/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>
  <string>${APP_NAME}</string>
  <key>CFBundleDisplayName</key>
  <string>${APP_NAME}</string>
  <key>CFBundleIdentifier</key>
  <string>${BUNDLE_ID}</string>
  <key>CFBundleVersion</key>
  <string>${VERSION}</string>
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleExecutable</key>
  <string>sanctuary-core</string>
  <key>CFBundleIconFile</key>
  <string>icon.icns</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>LSApplicationCategoryType</key>
  <string>public.app-category.utilities</string>
  <key>LSMinimumSystemVersion</key>
  <string>12.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
EOF

if [[ -n "${SIGN_APP_ID}" ]]; then
  echo "  -> 使用证书签名 .app: ${SIGN_APP_ID}"
  codesign --force --deep --options runtime --sign "${SIGN_APP_ID}" "${APP_BUNDLE}"
else
  echo "  -> 执行本地 Ad-hoc 签名以绑定 Info.plist 并启用 Spotlight/启动台索引..."
  codesign --force --deep --sign - "${APP_BUNDLE}"
fi

SCRIPTS_STAGE="${WORK_DIR}/scripts"
mkdir -p "${SCRIPTS_STAGE}"
cp "${SCRIPT_DIR}/scripts/preinstall" "${SCRIPTS_STAGE}/preinstall"
cp "${SCRIPT_DIR}/scripts/postinstall" "${SCRIPTS_STAGE}/postinstall"
chmod 0755 "${SCRIPTS_STAGE}/preinstall" "${SCRIPTS_STAGE}/postinstall"

COMPONENT_PKG="${WORK_DIR}/sanctuary-core-component.pkg"
echo "[4/5] 构建组件包 (pkgbuild)..."
pkgbuild \
  --root "${PAYLOAD_ROOT}" \
  --scripts "${SCRIPTS_STAGE}" \
  --identifier "${BUNDLE_ID}" \
  --version "${VERSION}" \
  --install-location "/" \
  "${COMPONENT_PKG}"

DIST_XML="${WORK_DIR}/Distribution.xml"
sed \
  -e "s/__VERSION__/${VERSION}/g" \
  -e "s/__HOST_ARCHS__/${HOST_ARCHS}/g" \
  "${SCRIPT_DIR}/Distribution.xml" > "${DIST_XML}"

OUT_DIR="${REPO_ROOT}/dist/macos"
mkdir -p "${OUT_DIR}"
FINAL_PKG="${OUT_DIR}/Sanctuary-Core-${VERSION}-macos-${ARCH_MODE}.pkg"

RESOURCES_STAGE="${WORK_DIR}/resources"
mkdir -p "${RESOURCES_STAGE}"
render_license_html() {
  local src_md="$1"
  local dst_html="$2"
  local html_lang="$3"
  python3 - "${src_md}" "${dst_html}" "${html_lang}" <<'PYEOF'
import html
import re
import sys
from pathlib import Path

src = Path(sys.argv[1]).read_text(encoding="utf-8")
dst = Path(sys.argv[2])

def render_inline(text: str) -> str:
    tokens = []
    def stash_code(m):
        tokens.append(f"<code>{html.escape(m.group(1))}</code>")
        return f"\x00CODE{len(tokens) - 1}\x00"
    s = re.sub(r"`([^`]+)`", stash_code, text)
    s = html.escape(s)
    s = re.sub(r"\*\*([^*]+)\*\*", r"<strong>\1</strong>", s)
    for i, tok in enumerate(tokens):
        s = s.replace(f"\x00CODE{i}\x00", tok)
    return s

lines = src.splitlines()
out = []
list_stack = []

def close_lists_to(target_indent: int, inclusive: bool = False):
    while list_stack:
        top_indent, top_tag = list_stack[-1]
        if top_indent > target_indent or (inclusive and top_indent == target_indent):
            out.append(f"</li></{top_tag}>")
            list_stack.pop()
        else:
            break

i = 0
while i < len(lines):
    raw = lines[i]
    stripped = raw.strip()
    if not stripped:
        close_lists_to(-1)
        i += 1
        continue

    if stripped.startswith("# "):
        close_lists_to(-1)
        out.append(f"<h1>{render_inline(stripped[2:].strip())}</h1>")
        i += 1
        continue
    if stripped.startswith("## "):
        close_lists_to(-1)
        out.append(f"<h2>{render_inline(stripped[3:].strip())}</h2>")
        i += 1
        continue
    if stripped.startswith("### "):
        close_lists_to(-1)
        out.append(f"<h3>{render_inline(stripped[4:].strip())}</h3>")
        i += 1
        continue
    if stripped.startswith("> "):
        close_lists_to(-1)
        quote_lines = []
        while i < len(lines) and lines[i].strip().startswith("> "):
            quote_lines.append(render_inline(lines[i].strip()[2:].strip()))
            i += 1
        out.append(f"<blockquote>{'<br/>'.join(quote_lines)}</blockquote>")
        continue

    m_ol = re.match(r"^(\s*)\d+\.\s+(.*)$", raw)
    m_ul = re.match(r"^(\s*)-\s+(.*)$", raw)
    if m_ol or m_ul:
        m = m_ol or m_ul
        indent = len(m.group(1))
        tag = "ol" if m_ol else "ul"
        body = render_inline(m.group(2).strip())

        if not list_stack:
            out.append(f"<{tag}><li>{body}")
            list_stack.append((indent, tag))
        else:
            top_indent, top_tag = list_stack[-1]
            if indent > top_indent:
                out.append(f"<{tag}><li>{body}")
                list_stack.append((indent, tag))
            elif indent == top_indent and tag == top_tag:
                out.append(f"</li><li>{body}")
            else:
                close_lists_to(indent, inclusive=False)
                if list_stack and list_stack[-1][0] == indent and list_stack[-1][1] == tag:
                    out.append(f"</li><li>{body}")
                else:
                    close_lists_to(indent, inclusive=True)
                    out.append(f"<{tag}><li>{body}")
                    list_stack.append((indent, tag))
        i += 1
        continue

    close_lists_to(-1)
    out.append(f"<p>{render_inline(stripped)}</p>")
    i += 1

close_lists_to(-1)

html_lang = sys.argv[3] if len(sys.argv) > 3 else "zh-CN"
doc = f"""<!DOCTYPE html>
<html lang="{html_lang}">
<head>
<meta charset="utf-8"/>
<style>
  body {{
    font-family: -apple-system, "PingFang SC", "Hiragino Sans GB", "Helvetica Neue", sans-serif;
    font-size: 13px;
    line-height: 1.65;
    margin: 10px 14px;
  }}
  h1 {{
    font-size: 18px;
    font-weight: 700;
    margin: 0 0 10px 0;
  }}
  h2 {{
    font-size: 15px;
    font-weight: 700;
    margin: 16px 0 8px 0;
  }}
  h3 {{
    font-size: 13.5px;
    font-weight: 700;
    margin: 12px 0 6px 0;
  }}
  p {{
    margin: 6px 0 10px 0;
  }}
  blockquote {{
    margin: 8px 0 12px 0;
    padding: 6px 10px;
    border-left: 3px solid #888888;
  }}
  ol, ul {{
    margin: 6px 0 10px 0;
    padding-left: 22px;
  }}
  li {{
    margin: 4px 0;
  }}
  code {{
    font-family: Menlo, Monaco, "SF Mono", monospace;
    font-size: 12px;
  }}
</style>
</head>
<body>
{"".join(out)}
</body>
</html>
"""
dst.write_text(doc, encoding="utf-8")
PYEOF
}

render_license_html "${REPO_ROOT}/docs/zh/LICENSE_AGREEMENT.md" "${RESOURCES_STAGE}/LICENSE_AGREEMENT_zh.html" "zh-CN"
render_license_html "${REPO_ROOT}/docs/en/LICENSE_AGREEMENT.md" "${RESOURCES_STAGE}/LICENSE_AGREEMENT_en.html" "en"
cp "${RESOURCES_STAGE}/LICENSE_AGREEMENT_zh.html" "${RESOURCES_STAGE}/LICENSE_AGREEMENT.html"

PLUGINS_STAGE="${WORK_DIR}/plugins"
PLUGIN_BUNDLE="${PLUGINS_STAGE}/SanctuaryLicensePlugin.bundle"
mkdir -p "${PLUGIN_BUNDLE}/Contents/MacOS" "${PLUGIN_BUNDLE}/Contents/Resources"
cp "${SCRIPT_DIR}/plugin/Info.plist" "${PLUGIN_BUNDLE}/Contents/Info.plist"
cp "${SCRIPT_DIR}/plugin/InstallerSections.plist" "${PLUGINS_STAGE}/InstallerSections.plist"
cp "${RESOURCES_STAGE}/LICENSE_AGREEMENT_zh.html" "${PLUGIN_BUNDLE}/Contents/Resources/LICENSE_AGREEMENT_zh.html"
cp "${RESOURCES_STAGE}/LICENSE_AGREEMENT_en.html" "${PLUGIN_BUNDLE}/Contents/Resources/LICENSE_AGREEMENT_en.html"
cp "${RESOURCES_STAGE}/LICENSE_AGREEMENT_zh.html" "${PLUGIN_BUNDLE}/Contents/Resources/LICENSE_AGREEMENT.html"

CLANG_ARCH_ARGS=()
if [[ "${ARCH_MODE}" == "universal" ]]; then
  CLANG_ARCH_ARGS=(-arch x86_64 -arch arm64)
elif [[ "${ARCH_MODE}" == "x86_64" ]]; then
  CLANG_ARCH_ARGS=(-arch x86_64)
else
  CLANG_ARCH_ARGS=(-arch arm64)
fi

CHECK_BUNDLE="${PLUGINS_STAGE}/SanctuaryInstallCheckPlugin.bundle"
mkdir -p "${CHECK_BUNDLE}/Contents/MacOS" "${CHECK_BUNDLE}/Contents/Resources"
sed "s/__VERSION__/${VERSION}/g" "${SCRIPT_DIR}/plugin/InstallCheck-Info.plist" > "${CHECK_BUNDLE}/Contents/Info.plist"

echo "[5/6] 编译 macOS 安装器原生插件 (SanctuaryInstallCheckPlugin & SanctuaryLicensePlugin)..."
clang -fobjc-arc -bundle -mmacosx-version-min=12.0 \
  "${CLANG_ARCH_ARGS[@]}" \
  -framework Cocoa -framework InstallerPlugins \
  -o "${CHECK_BUNDLE}/Contents/MacOS/SanctuaryInstallCheckPlugin" \
  "${SCRIPT_DIR}/plugin/SanctuaryInstallCheckPlugin.m"

clang -fobjc-arc -bundle -mmacosx-version-min=12.0 \
  "${CLANG_ARCH_ARGS[@]}" \
  -framework Cocoa -framework InstallerPlugins \
  -o "${PLUGIN_BUNDLE}/Contents/MacOS/SanctuaryLicensePlugin" \
  "${SCRIPT_DIR}/plugin/SanctuaryLicensePlugin.m"

if [[ -n "${SIGN_APP_ID}" ]]; then
  codesign --force --options runtime --sign "${SIGN_APP_ID}" "${CHECK_BUNDLE}"
  codesign --force --options runtime --sign "${SIGN_APP_ID}" "${PLUGIN_BUNDLE}"
fi

echo "[6/6] 生成最终安装包 (productbuild)..."
PB_ARGS=(
  --distribution "${DIST_XML}"
  --package-path "${WORK_DIR}"
  --resources "${RESOURCES_STAGE}"
  --plugins "${PLUGINS_STAGE}"
)
if [[ -n "${SIGN_PKG_ID}" ]]; then
  PB_ARGS+=(--sign "${SIGN_PKG_ID}")
fi
productbuild "${PB_ARGS[@]}" "${FINAL_PKG}"

if [[ -f "${REPO_ROOT}/assets/icon.icns" ]]; then
  echo "  -> 为安装包写入自定义 Finder 图标..."
  osascript -l JavaScript - "${REPO_ROOT}/assets/icon.icns" "${FINAL_PKG}" <<'JXAEOF' || true
ObjC.import('AppKit');
function run(argv) {
  var icon = $.NSImage.alloc.initWithContentsOfFile(argv[0]);
  if (icon && !icon.isNil()) {
    $.NSWorkspace.sharedWorkspace.setIconForFileOptions(icon, argv[1], 0);
  }
}
JXAEOF
fi

echo "构建完成: ${FINAL_PKG}"
