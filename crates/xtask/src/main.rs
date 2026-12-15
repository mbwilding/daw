//! Developer tasks, each behind a cargo alias in `.cargo/config.toml`. Not part of what ships.
//!
//! `cargo remote` builds the web remote (`crates/daw-remote`) for `wasm32-unknown-unknown`,
//! runs wasm-bindgen on it as a library and leaves the page's files gzipped in
//! `target/remote`, beside rune's full Inter faces, where `daw-ui`'s build script embeds them.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

mod screenshots;

const WASM_TARGET: &str = "wasm32-unknown-unknown";

fn main() -> ExitCode {
    let result = match std::env::args().nth(1).as_deref() {
        Some("remote") => remote(),
        Some("screenshots") => screenshots::run(std::env::args().skip(2).collect()),
        _ => Err("usage: cargo remote | cargo screenshots [--check | --list | IDs...]".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn cargo() -> Command {
    Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
}

fn remote() -> Result<(), String> {
    let out = cargo().args(["metadata", "--format-version", "1", "--filter-platform", WASM_TARGET]).output().map_err(|e| format!("couldn't run cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err(format!("cargo metadata failed: {}", String::from_utf8_lossy(&out.stderr)));
    }
    let meta: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    let target = PathBuf::from(meta["target_directory"].as_str().ok_or("no target directory")?);
    let rune = meta["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|p| p["name"] == "rune")
        .and_then(|p| p["manifest_path"].as_str())
        .map(|m| Path::new(m).with_file_name("assets").join("web"))
        .ok_or("rune isn't among the remote's dependencies")?;

    let mut flags = Vec::new();
    for (var, to) in [("USERPROFILE", "/home"), ("HOME", "/home"), ("CARGO_HOME", "/cargo")] {
        if let Some(from) = std::env::var_os(var) {
            flags.push(format!("--remap-path-prefix={}={to}", from.to_string_lossy()));
        }
    }
    let status = cargo()
        .args(["build", "-p", "daw-remote", "--lib", "--target", WASM_TARGET, "--profile", "remote"])
        .env("CARGO_ENCODED_RUSTFLAGS", flags.join("\u{1f}"))
        .status()
        .map_err(|e| format!("couldn't run cargo build: {e}"))?;
    if !status.success() {
        return Err(format!("building the remote failed. It needs the wasm target once per machine: rustup target add {WASM_TARGET}"));
    }
    let wasm = target.join(WASM_TARGET).join("remote").join("daw_remote.wasm");

    let staged = target.join("remote-bindgen");
    let _ = std::fs::remove_dir_all(&staged);
    let mut bindgen = wasm_bindgen_cli_support::Bindgen::new();
    bindgen.input_path(&wasm).web(true).map_err(|e| format!("{e:#}"))?.out_name("app").typescript(false).remove_name_section(true).remove_producers_section(true);
    bindgen.generate(&staged).map_err(|e| format!("wasm-bindgen: {e:#}"))?;

    let dest = target.join("remote");
    let _ = std::fs::remove_dir_all(&dest);
    let mut files = Vec::new();
    walk(&staged, &mut files);
    let mut total = (0, 0);
    let mut put = |from: &Path, name: &Path| -> Result<(), String> {
        let bytes = std::fs::read(from).map_err(|e| format!("{}: {e}", from.display()))?;
        let packed = gzip(&bytes);
        let to = dest.join(format!("{}.gz", name.display()));
        std::fs::create_dir_all(to.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::write(&to, &packed).map_err(|e| format!("{}: {e}", to.display()))?;
        if name.extension().is_some_and(|e| e == "wasm") {
            println!("{}: {} bytes raw, {} gzipped", name.display(), bytes.len(), packed.len());
        }
        total = (total.0 + bytes.len(), total.1 + packed.len());
        Ok(())
    };
    for f in &files {
        put(f, f.strip_prefix(&staged).unwrap())?;
    }
    for face in ["Inter-Regular.ttf", "Inter-Medium.ttf", "Inter-SemiBold.ttf"] {
        put(&rune.join(face), Path::new(face))?;
    }
    let _ = std::fs::remove_dir_all(&staged);
    println!("All files: {} bytes raw, {} gzipped, in {}", total.0, total.1, dest.display());
    println!("Rebuild daw to embed them; the remote is at /?rune on the web interface.");
    Ok(())
}

fn walk(dir: &Path, files: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() { walk(&p, files) } else { files.push(p) }
    }
}

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    z.write_all(bytes).expect("writing to memory");
    z.finish().expect("writing to memory")
}
