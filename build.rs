use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon.ico");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "macos" {
        embed_macos_info_plist();
    } else if target_os == "windows" {
        embed_windows_icon();
    }
}

fn embed_macos_info_plist() {
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
    let version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "1.0.0".to_string());
    let plist_path = out_dir.join("Info.plist");
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>Sanctuary Core</string>
    <key>CFBundleDisplayName</key>
    <string>Sanctuary Core</string>
    <key>CFBundleIdentifier</key>
    <string>io.sanctuary.core</string>
    <key>CFBundleExecutable</key>
    <string>sanctuary-core</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>{version}</string>
    <key>CFBundleVersion</key>
    <string>{version}</string>
    <key>NSHighResolutionCapable</key>
    <true/>
</dict>
</plist>
"#
    );
    fs::write(&plist_path, plist).expect("failed to write Info.plist");
    println!(
        "cargo:rustc-link-arg-bin=sanctuary-core=-Wl,-sectcreate,__TEXT,__info_plist,{}",
        plist_path.display()
    );
}

fn embed_windows_icon() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let ico_path = manifest_dir.join("assets").join("icon.ico");
    if !ico_path.exists() {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
    let rc_path = out_dir.join("sanctuary_icon.rc");
    let res_path = out_dir.join("sanctuary_icon.res");
    let escaped_ico = ico_path.to_string_lossy().replace('\\', "\\\\");
    let rc_content = format!("1 ICON \"{}\"\n", escaped_ico);
    if fs::write(&rc_path, rc_content).is_err() {
        return;
    }

    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_env == "msvc" {
        // 优先尝试 PATH 中的 rc.exe / llvm-rc，其次探测标准 Windows Kits 目录
        let rc_candidates = find_windows_rc_candidates();
        for rc_bin in rc_candidates {
            let ok = Command::new(&rc_bin)
                .arg("/nologo")
                .arg("/fo")
                .arg(&res_path)
                .arg(&rc_path)
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if ok && res_path.exists() {
                println!(
                    "cargo:rustc-link-arg-bin=sanctuary-core={}",
                    res_path.display()
                );
                return;
            }
        }
    } else {
        // GNU 工具链尝试 windres
        let obj_path = out_dir.join("sanctuary_icon.o");
        let ok = Command::new("windres")
            .arg(&rc_path)
            .arg("-O")
            .arg("coff")
            .arg("-o")
            .arg(&obj_path)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok && obj_path.exists() {
            println!(
                "cargo:rustc-link-arg-bin=sanctuary-core={}",
                obj_path.display()
            );
        }
    }
}

fn find_windows_rc_candidates() -> Vec<PathBuf> {
    let mut out = vec![PathBuf::from("rc.exe"), PathBuf::from("llvm-rc.exe")];
    let kits_root = PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if let Ok(entries) = fs::read_dir(&kits_root) {
        let mut versions: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        versions.sort();
        versions.reverse();
        for ver in versions {
            let x64 = ver.join("x64").join("rc.exe");
            if x64.exists() {
                out.push(x64);
            }
            let arm64 = ver.join("arm64").join("rc.exe");
            if arm64.exists() {
                out.push(arm64);
            }
        }
    }
    out
}
