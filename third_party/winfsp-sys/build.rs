use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os != "windows" {
        panic!("WinFsp is only supported on Windows");
    }
    let lib = match (target_arch.as_str(), target_env.as_str()) {
        ("x86_64", "msvc") => "winfsp-x64",
        ("x86", "msvc") => "winfsp-x86",
        ("aarch64", "msvc") => "winfsp-a64",
        _ => panic!("unsupported target {target_arch}-{target_env}"),
    };

    println!("cargo:rustc-link-search={}", manifest.join("lib").display());
    println!("cargo:rustc-link-lib=dylib={lib}");

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    fs::copy(
        manifest.join("src/bindings.rs"),
        out_dir.join("bindings.rs"),
    )
    .expect("copy pregenerated WinFsp bindings");
    println!("cargo:rerun-if-changed=src/bindings.rs");
    println!("cargo:rerun-if-changed=build.rs");
}
