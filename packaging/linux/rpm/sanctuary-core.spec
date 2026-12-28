%define _prefix_dir /opt/Sanctuary
%define debug_package %{nil}

Name:           sanctuary-core
Version:        %{?_sanctuary_version}%{!?_sanctuary_version:2.0.0~alpha.1}
Release:        1%{?dist}
Summary:        自托管个人空间与博客引擎（Rust + 原生 Material 3 GUI）
License:        BSD-3-Clause
URL:            https://github.com/sankuchuari/sanctuary-core
ExclusiveArch:  x86_64 aarch64

Requires:       glibc, openssl-libs, sqlite-libs, libxkbcommon
Recommends:     ffmpeg

%description
Sanctuary Core 是基于 Rust 构建的自托管个人空间与博客引擎。
默认安装运行文件至 %{_prefix_dir}/bin/sanctuary-core，基础协议与使用说明至 %{_prefix_dir}/doc/，
并在首次启动时进入 8 步初始化配置向导。

%install
rm -rf %{buildroot}
install -dm755 \
  %{buildroot}%{_prefix_dir}/bin \
  %{buildroot}%{_prefix_dir}/doc \
  %{buildroot}%{_prefix_dir}/styles \
  %{buildroot}/usr/bin \
  %{buildroot}/usr/share/applications \
  %{buildroot}/usr/share/licenses/%{name}

install -Dm755 "%{_sanctuary_bin}" %{buildroot}%{_prefix_dir}/bin/sanctuary-core
install -Dm644 "%{_sanctuary_repo}/docs/zh/LICENSE_AGREEMENT.md" %{buildroot}%{_prefix_dir}/doc/LICENSE_AGREEMENT.md
install -Dm644 "%{_sanctuary_repo}/docs/zh/usage.md" %{buildroot}%{_prefix_dir}/doc/USAGE.md
install -Dm644 "%{_sanctuary_repo}/LICENSE" %{buildroot}/usr/share/licenses/%{name}/LICENSE
install -Dm755 "%{_sanctuary_repo}/packaging/linux/uninstall.sh" %{buildroot}%{_prefix_dir}/uninstall.sh
install -Dm644 "%{_sanctuary_repo}/packaging/linux/sanctuary-core.desktop" %{buildroot}/usr/share/applications/sanctuary-core.desktop
if [ -f "%{_sanctuary_repo}/docs/assets/logo.png" ]; then
  install -Dm644 "%{_sanctuary_repo}/docs/assets/logo.png" %{buildroot}/usr/share/icons/hicolor/256x256/apps/sanctuary-core.png
  install -Dm644 "%{_sanctuary_repo}/docs/assets/logo.png" %{buildroot}/usr/share/pixmaps/sanctuary-core.png
fi

if [ -d "%{_sanctuary_repo}/styles" ]; then
  cp -a "%{_sanctuary_repo}/styles/." %{buildroot}%{_prefix_dir}/styles/
fi

ln -s %{_prefix_dir}/bin/sanctuary-core %{buildroot}/usr/bin/sanctuary-core

%pre
if pgrep -x "sanctuary-core" >/dev/null 2>&1; then
  pkill -TERM -x "sanctuary-core" || true
  sleep 1
fi

%post
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database -q /usr/share/applications || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || true
fi
case "${LC_ALL:-${LC_MESSAGES:-${LANGUAGE:-${LANG:-}}}}" in
  zh*|ZH*|Zh*)
    echo "Sanctuary Core 已安装至 %{_prefix_dir}，首次启动将自动进入 8 步初始化配置向导。"
    ;;
  *)
    echo "Sanctuary Core installed to %{_prefix_dir}. Launch it to start the 8-step setup wizard."
    ;;
esac

%preun
if pgrep -x "sanctuary-core" >/dev/null 2>&1; then
  pkill -TERM -x "sanctuary-core" || true
  sleep 1
fi

%postun
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database -q /usr/share/applications || true
fi

%files
%license /usr/share/licenses/%{name}/LICENSE
%{_prefix_dir}/bin/sanctuary-core
%{_prefix_dir}/doc/LICENSE_AGREEMENT.md
%{_prefix_dir}/doc/USAGE.md
%{_prefix_dir}/uninstall.sh
%{_prefix_dir}/styles
/usr/bin/sanctuary-core
/usr/share/applications/sanctuary-core.desktop
/usr/share/icons/hicolor/256x256/apps/sanctuary-core.png
/usr/share/pixmaps/sanctuary-core.png

%changelog
* Mon Dec 22 2026 Sanctuary Project <https://github.com/sankuchuari/sanctuary-core> - 1.0.0-1
- 首个标准化 RPM 安装包发布（覆盖 x86_64 与 aarch64）
