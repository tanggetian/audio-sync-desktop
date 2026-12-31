//! 构建脚本：Windows 下把应用图标嵌入 exe 资源（MSVC 用 rc.exe，GNU 工具链用 windres）。
//! 不依赖第三方 crate；图标先复制到 OUT_DIR，避免中文工程路径在资源编译器中出问题。

use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/app.ico");
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "linux" {
        println!("cargo:rustc-link-lib=pulse");
        return;
    }
    if target_os != "windows" {
        return;
    }
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let icon_src = manifest_dir.join("assets").join("app.ico");
    std::fs::copy(&icon_src, out_dir.join("app.ico")).expect("复制应用图标失败");
    let rc_path = out_dir.join("app.rc");
    std::fs::write(&rc_path, "1 ICON \"app.ico\"\n").expect("写入资源脚本失败");

    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_env == "msvc" {
        let rc = find_rc().expect("找不到 rc.exe（请安装 Windows SDK）");
        let res_path = out_dir.join("app.res");
        let status = Command::new(&rc)
            .current_dir(&out_dir)
            .arg("/nologo")
            .arg("/fo")
            .arg(&res_path)
            .arg(&rc_path)
            .status()
            .expect("运行 rc.exe 失败");
        assert!(status.success(), "rc.exe 编译资源失败：{status}");
        println!("cargo:rustc-link-arg-bins={}", res_path.display());
    } else {
        // GNU 工具链：windres 需要外部预处理器（gcc/cpp）。若环境缺少预处理器则跳过图标资源，
        // 不影响构建与功能；正式发布在 Windows MSVC 环境（rc.exe）编译并嵌入图标。
        let windres = find_in_path("windres.exe").or_else(|| find_in_path("windres"));
        let Some(windres) = windres else {
            println!("cargo:warning=未找到 windres，跳过应用图标资源");
            return;
        };
        let obj_path = out_dir.join("app_res.o");
        let status = Command::new(&windres)
            .current_dir(&out_dir)
            .args(["--target=pe-x86-64", "-O", "coff", "-i", "app.rc", "-o"])
            .arg(&obj_path)
            .status();
        match status {
            Ok(s) if s.success() => {
                println!("cargo:rustc-link-arg-bins={}", obj_path.display());
            }
            _ => {
                println!("cargo:warning=windres 编译图标资源失败（缺少预处理器？），已跳过图标资源");
            }
        }
    }
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&paths) {
        let cand = dir.join(name);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

/// 查找 Windows SDK 的 rc.exe：优先 PATH，其次 Windows Kits\10\bin\<版本>\x64\rc.exe。
fn find_rc() -> Option<PathBuf> {
    if let Some(p) = find_in_path("rc.exe") {
        return Some(p);
    }
    let pf86 = std::env::var_os("ProgramFiles(x86)")?;
    let kits = PathBuf::from(pf86).join("Windows Kits").join("10").join("bin");
    let mut versions: Vec<PathBuf> = std::fs::read_dir(&kits)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.join("x64").join("rc.exe").is_file())
        .collect();
    versions.sort();
    versions.pop().map(|v| v.join("x64").join("rc.exe"))
}
