//! Embeds `assets/icon.ico` as the Windows executable's resource icon.
//! Supports both MinGW (`windres`) and native Windows MSVC (`rc.exe` from the Windows SDK).
use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

fn find_rc_exe() -> Option<PathBuf> {
    if let Ok(p) = env::var("RC") {
        let pb = PathBuf::from(p);
        if pb.is_file() {
            return Some(pb);
        }
    }
    // Check if rc.exe is already on PATH
    if Command::new("rc.exe").arg("/?").output().is_ok() {
        return Some(PathBuf::from("rc.exe"));
    }
    // Search standard Windows 10/11 SDK locations, preferring the newest version
    let kit_bin = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut versions: Vec<PathBuf> = std::fs::read_dir(kit_bin)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path().join("x64").join("rc.exe"))
        .filter(|p| p.is_file())
        .collect();
    versions.sort();
    versions.pop()
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../assets/icon.ico");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = env::var("OUT_DIR").unwrap();
    let rc = Path::new(&out).join("icon.rc");
    let icon = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../assets/icon.ico");
    std::fs::write(
        &rc,
        format!("1 ICON \"{}\"\n", icon.display().to_string().replace('\\', "/")),
    )
    .unwrap();

    // 1. Try MinGW windres (used when cross-compiling from Linux or with WINDRES set)
    let windres = env::var("WINDRES").unwrap_or_else(|_| "x86_64-w64-mingw32-windres".into());
    let object = Path::new(&out).join("icon.o");
    if let Ok(status) = Command::new(&windres)
        .arg(&rc)
        .args(["-O", "coff", "-o"])
        .arg(&object)
        .status()
    {
        if status.success() {
            println!("cargo:rustc-link-arg-bins={}", object.display());
            return;
        }
        println!("cargo:warning={windres} exited with {status}");
    }

    // 2. Fallback to Windows SDK rc.exe on native MSVC toolchains
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        if let Some(rc_exe) = find_rc_exe() {
            let res = Path::new(&out).join("icon.res");
            let status = Command::new(&rc_exe)
                .args(["/nologo", "/fo"])
                .arg(&res)
                .arg(&rc)
                .status();
            match status {
                Ok(s) if s.success() => {
                    println!("cargo:rustc-link-arg-bins={}", res.display());
                    return;
                }
                Ok(s) => println!("cargo:warning=rc.exe exited with {s}; skipping icon resource"),
                Err(e) => println!("cargo:warning=failed to run rc.exe ({e}); skipping icon resource"),
            }
            return;
        }
    }

    println!("cargo:warning=neither {windres} nor Windows SDK rc.exe found; skipping Windows exe icon resource");
}
