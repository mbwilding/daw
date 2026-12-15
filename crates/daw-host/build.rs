//! Ship a single executable. Its i686 worker uses the same host sources and IPC ABI.
use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let target = env::var("TARGET").unwrap();
    if target == "i686-pc-windows-msvc" {
        if env::var_os("CARGO_FEATURE_BRIDGE_WORKER").is_some() {
            println!("cargo:rustc-link-arg-bin=daw-plugin-x86=/STACK:8388608");
        }
        return;
    }
    if target != "x86_64-pc-windows-msvc" {
        return;
    }
    for file in ["src", "Cargo.toml", "../daw-core/src", "../daw-core/Cargo.toml",
        "../daw-vst2-sys/src", "../daw-vst2-sys/Cargo.toml", "../../Cargo.lock", "../../Cargo.toml"] {
        println!("cargo:rerun-if-changed={file}");
    }
    // The parent cargo holds a lock on its target tree. Never reuse it here.
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let dir = out.ancestors().nth(4).unwrap().join("plugin-worker");
    let status = Command::new(env::var_os("CARGO").unwrap())
        .args(["build", "--locked", "--profile", "release-fast", "--target", "i686-pc-windows-msvc",
               "-p", "daw-host", "--bin", "daw-plugin-x86", "--no-default-features",
               "--features", "bridge-worker", "--target-dir"])
        .arg(&dir)
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("RUSTC_WORKSPACE_WRAPPER")
        .env("CARGO_PROFILE_RELEASE_FAST_STRIP", "symbols")
        .status().expect("could not launch Cargo for the x86 plugin worker");
    assert!(status.success(), "Windows x64 requires the x86 MSVC tools and rustup target add i686-pc-windows-msvc");
    let exe = dir.join("i686-pc-windows-msvc/release-fast/daw-plugin-x86.exe");
    println!("cargo:rustc-env=DAW_X86_WORKER={}", exe.display());
}
