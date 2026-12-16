//! Collects the license of every crate in Cargo.lock whose source this build downloaded or the
//! workspace vendors, and writes them to `$OUT_DIR/crates.rs` for the About page. License files shared by several crates
//! are stored once.

use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

const LICENSE_FILES: [&str; 6] = ["LICENSE", "LICENCE", "COPYING", "UNLICENSE", "NOTICE", "COPYRIGHT"];

/// Crates that compile libraries bundled in these folders of theirs, under their own licenses.
const VENDORED: [(&str, &[&str]); 4] = [
    ("signalsmith-stretch", &["signalsmith-stretch", "signalsmith-linear"]),
    ("mp3lame-sys", &["lame-4.0"]),
    ("aotuv_lancer_vorbis_sys", &["ogg_vendor", "vorbis_vendor"]),
    ("ogg_next_sys", &["ogg_vendor"]),
];

struct Entry {
    name: String,
    version: String,
    license: String,
    texts: Vec<usize>,
}

fn main() {
    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("Cargo manifest directory"));
    let previews = manifest.join("previews");
    println!("cargo:rerun-if-changed={}", previews.display());
    let mut files: Vec<_> = fs::read_dir(previews).unwrap().map(|entry| entry.unwrap().path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "png")).collect();
    files.sort();
    let mut table = String::from("&[\n");
    for file in files {
        let key = file.file_stem().unwrap().to_str().unwrap();
        table += &format!("    ({key:?}, include_bytes!({:?}) as &[u8]),\n", file.to_str().unwrap());
    }
    table += "]";
    fs::write(PathBuf::from(env::var("OUT_DIR").unwrap()).join("previews.rs"), table).unwrap();
    let lock = manifest.join("../../Cargo.lock");
    println!("cargo:rerun-if-changed={}", lock.display());
    println!("cargo:rerun-if-changed=build.rs");
    let home = env::var_os("CARGO_HOME").map(PathBuf::from).or_else(|| env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(|h| PathBuf::from(h).join(".cargo"))).expect("no cargo home");
    let registries: Vec<PathBuf> = fs::read_dir(home.join("registry/src")).into_iter().flatten().flatten().map(|e| e.path()).collect();
    let mut checkouts: HashMap<PathBuf, Vec<(String, PathBuf)>> = HashMap::new();
    let mut texts: Vec<String> = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut entries = Vec::new();
    for package in fs::read_to_string(&lock).unwrap().split("[[package]]").skip(1) {
        let field = |key: &str| package.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix(" = \"")?.strip_suffix('"')).unwrap_or_default();
        let (name, version, source) = (field("name"), field("version"), field("source"));
        let dir = if source.starts_with("registry+") {
            registries.iter().map(|r| r.join(format!("{name}-{version}"))).find(|d| d.is_dir())
        } else if let Some(git) = source.strip_prefix("git+") {
            git_dir(&home, git, name, &mut checkouts)
        } else if source.is_empty() && !name.starts_with("daw") {
            Some(manifest.join("..").join(name)).filter(|d| d.is_dir())
        } else {
            None
        };
        let Some(dir) = dir else { continue };
        let mut files: Vec<PathBuf> = license_files(&dir);
        let short = source.rsplit('#').next().and_then(|s| s.get(..7)).unwrap_or_default();
        let mut up = dir.as_path();
        while files.is_empty() && source.starts_with("git+") && !up.ends_with(short) {
            let Some(parent) = up.parent() else { break };
            up = parent;
            files = license_files(up);
        }
        for (_, dirs) in VENDORED.iter().filter(|(n, _)| *n == name) {
            files.extend(dirs.iter().flat_map(|d| license_files(&dir.join(d))));
        }
        files.sort();
        let ids = files
            .iter()
            .filter_map(|f| fs::read_to_string(f).ok())
            .map(|t| t.replace("\r\n", "\n").trim().to_string())
            .filter(|t| !t.is_empty())
            .map(|t| {
                *seen.entry(t.clone()).or_insert_with(|| {
                    texts.push(t);
                    texts.len() - 1
                })
            })
            .collect();
        entries.push(Entry { name: name.into(), version: version.into(), license: license(&dir), texts: ids });
    }
    entries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.version.cmp(&b.version)));
    let mut code = String::from("pub static CRATES: &[Crate] = &[\n");
    for e in &entries {
        code += &format!("    Crate {{ name: {:?}, version: {:?}, license: {:?}, texts: &{:?} }},\n", e.name, e.version, e.license, e.texts);
    }
    code += "];\npub static TEXTS: &[&str] = &[\n";
    for t in &texts {
        code += &format!("    {t:?},\n");
    }
    code += "];\n";
    fs::write(PathBuf::from(env::var("OUT_DIR").unwrap()).join("crates.rs"), code).unwrap();
    remote();
}

/// Embeds the web remote `cargo remote` left gzipped in `target/remote`, or nothing when it
/// hasn't been built (the web interface then says to build it), as `$OUT_DIR/remote.rs`.
fn remote() {
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    // OUT_DIR is <target>[/<triple>]/<profile>/build/ then the package's folders.
    let build = out.ancestors().find(|a| a.file_name().is_some_and(|n| n == "build")).expect("OUT_DIR inside the target folder");
    let mut target = build.parent().and_then(Path::parent).expect("OUT_DIR inside the target folder").to_path_buf();
    if env::var_os("TARGET").is_some_and(|t| target.ends_with(t)) {
        target.pop();
    }
    let dir = target.join("remote");
    // Watching a folder that's missing would run this script on every build.
    let _ = fs::create_dir_all(&dir);
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files = Vec::new();
    gz_files(&dir, &mut files);
    files.sort();
    let mut code = String::from("pub static FILES: &[(&str, &[u8])] = &[\n");
    for f in &files {
        let name = f.strip_prefix(&dir).unwrap().to_string_lossy().replace('\\', "/");
        code += &format!("    ({:?}, include_bytes!({:?})),\n", name.trim_end_matches(".gz"), f.display().to_string());
    }
    code += "];\n";
    fs::write(out.join("remote.rs"), code).unwrap();
}

fn gz_files(dir: &Path, files: &mut Vec<PathBuf>) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            gz_files(&p, files);
        } else if p.extension().is_some_and(|x| x == "gz") {
            files.push(p);
        }
    }
}

fn license_files(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let upper = e.file_name().to_string_lossy().to_uppercase();
        if !LICENSE_FILES.iter().any(|p| upper.starts_with(p)) {
            continue;
        }
        let path = e.path();
        if path.is_file() {
            files.push(path);
        } else if path.is_dir() {
            files.extend(fs::read_dir(&path).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_file()));
        }
    }
    files
}

/// The `license` from a crate's manifest, or from its workspace's when it inherits it.
fn license(dir: &Path) -> String {
    for d in dir.ancestors().take(4) {
        let Ok(manifest) = fs::read_to_string(d.join("Cargo.toml")) else { continue };
        if let Some(l) = manifest.lines().find_map(|l| l.trim().strip_prefix("license = \"")?.strip_suffix('"').map(str::to_string)) {
            return l;
        }
    }
    String::new()
}

/// A git dependency's package directory in cargo's checkouts, found by its commit and name.
fn git_dir(home: &Path, git: &str, name: &str, cache: &mut HashMap<PathBuf, Vec<(String, PathBuf)>>) -> Option<PathBuf> {
    let (url, sha) = git.split_once('#')?;
    let repo = url.split('?').next()?.trim_end_matches('/').trim_end_matches(".git").rsplit('/').next()?;
    let short = sha.get(..7)?;
    let root = fs::read_dir(home.join("git/checkouts"))
        .ok()?
        .flatten()
        .map(|e| e.path().join(short))
        .find(|p| p.is_dir() && p.parent().and_then(Path::file_name).is_some_and(|n| n.to_string_lossy().starts_with(&format!("{repo}-"))))?;
    let packages = cache.entry(root.clone()).or_insert_with(|| {
        let mut found = Vec::new();
        manifests(&root, 0, &mut found);
        found
    });
    packages.iter().find(|(n, _)| n == name).map(|(_, d)| d.clone())
}

fn manifests(dir: &Path, depth: usize, found: &mut Vec<(String, PathBuf)>) {
    if let Ok(m) = fs::read_to_string(dir.join("Cargo.toml"))
        && let Some(package) = m.split("[package]").nth(1)
        && let Some(name) = package.lines().find_map(|l| l.trim().strip_prefix("name = \"")?.strip_suffix('"'))
    {
        found.push((name.to_string(), dir.to_path_buf()));
    }
    if depth >= 4 {
        return;
    }
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name();
        if e.path().is_dir() && !matches!(name.to_str(), Some(".git" | "target" | "tests" | "examples" | "benches")) {
            manifests(&e.path(), depth + 1, found);
        }
    }
}
