// build.rs —— 把 assets/app.rc（含 manifest 与图标）编译成资源对象并链接进 exe，
// 让 comctl32 走 v6（ListView 复选框、按钮跟随系统主题）并带上应用图标。
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/app.manifest");
    println!("cargo:rerun-if-changed=assets/icon.ico");

    let target = std::env::var("TARGET").unwrap_or_default();
    if !target.contains("windows") || std::env::var("CARGO_CFG_WINDOWS").is_err() {
        return;
    }
    let out = std::env::var("OUT_DIR").unwrap();
    let obj = format!("{out}/app.res.o");

    // 交叉编译用带前缀的 windres，本机 Windows(mingw) 用 windres。找不到就静默跳过。
    for rc in ["x86_64-w64-mingw32-windres", "windres"] {
        if Command::new(rc).arg("--version").output().is_err() {
            continue;
        }
        match Command::new(rc)
            .args([
                "assets/app.rc",
                "--include-dir=assets",
                "-O",
                "coff",
                "-o",
                &obj,
            ])
            .status()
        {
            Ok(s) if s.success() => {
                println!("cargo:rustc-link-arg={obj}");
            }
            _ => {
                println!("cargo:warning=windres 编译 assets/app.rc 失败，将不嵌入资源");
            }
        }
        break;
    }
}
