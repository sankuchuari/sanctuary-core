use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=SANCTUARY_CORE_BIN");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../../assets/icon.ico");

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
    let payload_path = out_dir.join("sanctuary_core_payload.bin");

    if let Ok(bin_env) = env::var("SANCTUARY_CORE_BIN") {
        let src = PathBuf::from(&bin_env);
        if src.is_file() {
            println!("cargo:rerun-if-changed={}", src.display());
            fs::copy(&src, &payload_path)
                .unwrap_or_else(|e| panic!("复制内嵌二进制 {:?} 失败: {}", src, e));
            println!("cargo:rustc-cfg=has_embedded_payload");
        } else {
            panic!("SANCTUARY_CORE_BIN 指向的文件不存在: {:?}", src);
        }
    } else {
        // 未指定 SANCTUARY_CORE_BIN 时生成空占位，运行期回退读取同目录 payload/sanctuary-core.exe
        fs::write(&payload_path, &[]).expect("写入占位载荷失败");
    }

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "windows" {
        embed_windows_resources(&out_dir);
    }
}

fn embed_windows_resources(out_dir: &PathBuf) {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let ico_path = manifest_dir
        .join("..")
        .join("..")
        .join("..")
        .join("assets")
        .join("icon.ico");

    let manifest_path = out_dir.join("sanctuary_installer.manifest");
    let manifest_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity version="1.2.1.0" processorArchitecture="*" name="Sanctuary.Core.Installer" type="win32"/>
  <description>Sanctuary Core Windows Installer</description>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="requireAdministrator" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
      <supportedOS Id="{1f676c76-80e1-4239-95bb-83d0f6d0da78}"/>
      <supportedOS Id="{4a2f28e3-53b9-4441-ba9c-d69d4a4a6e38}"/>
      <supportedOS Id="{35138b9a-5d96-4fbd-8e2d-a2440225f93a}"/>
      <supportedOS Id="{e2011457-1546-43c5-a5fe-008deee3d3f0}"/>
    </application>
  </compatibility>
</assembly>
"#;
    if fs::write(&manifest_path, manifest_xml).is_err() {
        return;
    }

    let rc_path = out_dir.join("installer_resources.rc");
    let res_path = out_dir.join("installer_resources.res");
    let mut rc_content = String::new();
    if ico_path.exists() {
        let escaped_ico = ico_path.to_string_lossy().replace('\\', "\\\\");
        rc_content.push_str(&format!("1 ICON \"{}\"\n", escaped_ico));
    }
    let escaped_manifest = manifest_path.to_string_lossy().replace('\\', "\\\\");
    rc_content.push_str(&format!("1 24 \"{}\"\n", escaped_manifest));

    if fs::write(&rc_path, rc_content).is_err() {
        return;
    }

    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_env == "msvc" {
        for rc_bin in find_windows_rc_candidates() {
            let ok = Command::new(&rc_bin)
                .arg("/nologo")
                .arg("/fo")
                .arg(&res_path)
                .arg(&rc_path)
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if ok && res_path.exists() {
                // 禁用链接器默认清单，避免与资源中的 1 24 (RT_MANIFEST) 冲突
                println!("cargo:rustc-link-arg-bin=sanctuary-installer=/MANIFEST:NO");
                println!(
                    "cargo:rustc-link-arg-bin=sanctuary-installer={}",
                    res_path.display()
                );
                return;
            }
        }
    } else {
        let obj_path = out_dir.join("installer_resources.o");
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
                "cargo:rustc-link-arg-bin=sanctuary-installer={}",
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
