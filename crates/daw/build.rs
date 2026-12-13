//! Draws the app icon, the logo the toolbar shows, into an .ico for the executable and a PNG
//! for the window icon elsewhere, so the icon has one source.

use std::path::Path;

const BOX: f32 = 38.0;
const RADIUS: f32 = 11.0;
const TOP: [f32; 3] = rgb(0x1A2030);
const BOTTOM: [f32; 3] = rgb(0x0E1118);
const BARS: [(u32, f32); 4] = [(0x3DD8FF, 10.0), (0xB07CFF, 18.0), (0x2FD6B4, 13.0), (0xFF5C8A, 7.0)];
const BAR_W: f32 = 3.0;
const GAP: f32 = 2.0;
const GLOW: f32 = 6.0;
const SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];

const fn rgb(c: u32) -> [f32; 3] {
    [((c >> 16) & 255) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, (c & 255) as f32 / 255.0]
}

/// Signed distance from `p` to a rounded box centered on `c` with half size `h`.
fn rounded(p: [f32; 2], c: [f32; 2], h: [f32; 2], r: f32) -> f32 {
    let q = [(p[0] - c[0]).abs() - h[0] + r, (p[1] - c[1]).abs() - h[1] + r];
    let outside = (q[0].max(0.0).powi(2) + q[1].max(0.0).powi(2)).sqrt();
    outside + q[0].max(q[1]).min(0.0) - r
}

fn over(dst: [f32; 4], c: [f32; 3], a: f32) -> [f32; 4] {
    let a = a.clamp(0.0, 1.0);
    let out = a + dst[3] * (1.0 - a);
    if out <= 0.0 {
        return [0.0; 4];
    }
    let mix = |i: usize| (c[i] * a + dst[i] * dst[3] * (1.0 - a)) / out;
    [mix(0), mix(1), mix(2), out]
}

/// The logo at one point in its 38 point box.
fn shade(p: [f32; 2]) -> [f32; 4] {
    let half = BOX / 2.0;
    let d = rounded(p, [half, half], [half, half], RADIUS);
    if d > 0.0 {
        return [0.0; 4];
    }
    let t = p[1] / BOX;
    let base: [f32; 3] = std::array::from_fn(|i| TOP[i] + (BOTTOM[i] - TOP[i]) * t);
    let mut px = [base[0], base[1], base[2], 1.0];
    if d > -1.0 {
        px = over(px, [1.0; 3], 0.1);
    }
    let width = BARS.len() as f32 * BAR_W + (BARS.len() - 1) as f32 * GAP;
    for (k, (c, h)) in BARS.iter().enumerate() {
        let x = half - width / 2.0 + k as f32 * (BAR_W + GAP) + BAR_W / 2.0;
        let dist = rounded(p, [x, half], [BAR_W / 2.0, h / 2.0], BAR_W / 2.0);
        let c = rgb(*c);
        if dist > 0.0 {
            px = over(px, c, 0.8 * (-(dist / (GLOW / 2.0)).powi(2)).exp() * 0.6);
        }
    }
    for (k, (c, h)) in BARS.iter().enumerate() {
        let x = half - width / 2.0 + k as f32 * (BAR_W + GAP) + BAR_W / 2.0;
        if rounded(p, [x, half], [BAR_W / 2.0, h / 2.0], BAR_W / 2.0) <= 0.0 {
            px = over(px, rgb(*c), 1.0);
        }
    }
    px
}

/// The icon at `size` pixels square as RGBA rows, top first.
fn draw(size: u32) -> Vec<u8> {
    const SS: u32 = 4;
    let scale = BOX / size as f32;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let mut acc = [0.0f32; 4];
            for sy in 0..SS {
                for sx in 0..SS {
                    let p = [(x as f32 + (sx as f32 + 0.5) / SS as f32) * scale, (y as f32 + (sy as f32 + 0.5) / SS as f32) * scale];
                    let s = shade(p);
                    for i in 0..3 {
                        acc[i] += s[i] * s[3];
                    }
                    acc[3] += s[3];
                }
            }
            let n = (SS * SS) as f32;
            let a = acc[3] / n;
            let c = |i: usize| if acc[3] > 0.0 { acc[i] / acc[3] } else { 0.0 };
            out.extend([c(0), c(1), c(2), a].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8));
        }
    }
    out
}

fn png(size: u32, rgba: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut e = png::Encoder::new(&mut bytes, size, size);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().unwrap().write_image_data(rgba).unwrap();
    bytes
}

/// A 32 bit bitmap entry for an .ico: a BITMAPINFOHEADER of double height, BGRA rows bottom
/// first, then an empty AND mask.
fn dib(size: u32, rgba: &[u8]) -> Vec<u8> {
    let mut b = Vec::new();
    for v in [40u32, size, size * 2] {
        b.extend(v.to_le_bytes());
    }
    b.extend(1u16.to_le_bytes());
    b.extend(32u16.to_le_bytes());
    b.extend([0u8; 24]);
    for y in (0..size).rev() {
        for x in 0..size {
            let i = ((y * size + x) * 4) as usize;
            b.extend([rgba[i + 2], rgba[i + 1], rgba[i], rgba[i + 3]]);
        }
    }
    let mask_row = size.div_ceil(32) * 4;
    b.extend(std::iter::repeat_n(0u8, (mask_row * size) as usize));
    b
}

fn ico(images: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut head = Vec::new();
    head.extend([0u16, 1, images.len() as u16].iter().flat_map(|v| v.to_le_bytes()));
    let mut offset = 6 + 16 * images.len() as u32;
    let mut body: Vec<u8> = Vec::new();
    for (size, data) in images {
        let dim = if *size >= 256 { 0 } else { *size as u8 };
        head.extend([dim, dim, 0, 0]);
        head.extend(1u16.to_le_bytes());
        head.extend(32u16.to_le_bytes());
        head.extend((data.len() as u32).to_le_bytes());
        head.extend(offset.to_le_bytes());
        offset += data.len() as u32;
        body.extend(data);
    }
    head.extend(body);
    head
}

/// Runs a program and gives back the first line it prints, if it ran and succeeded.
fn first_line(program: &str, args: &[&str], dir: &Path) -> Option<String> {
    let out = std::process::Command::new(program).args(args).current_dir(dir).output().ok().filter(|o| o.status.success())?;
    String::from_utf8(out.stdout).ok()?.lines().next().map(|l| l.trim().to_string())
}

/// Days since 1970-01-01 as a year, month and day, by Howard Hinnant's civil from days.
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// What the About page and MCP say about this build: its commit and whether the tree had
/// changes, when it was built, its profile, Rust and target. The script reruns when the sources
/// or the checked out commit change, so the dirty marker stays honest.
fn build_info() {
    // Cargo can reuse this compiled script across worktrees sharing a target directory.
    let manifest = std::env::var_os("CARGO_MANIFEST_DIR").expect("Cargo manifest directory");
    let root = Path::new(&manifest).join("../..");
    for watched in ["crates", "docs", "Cargo.toml", "Cargo.lock"] {
        println!("cargo:rerun-if-changed={}", root.join(watched).display());
    }
    let git = |args: &[&str]| first_line("git", args, &root);
    if let Some(dir) = git(&["rev-parse", "--git-dir"]) {
        let dir = root.join(dir);
        println!("cargo:rerun-if-changed={}", dir.join("HEAD").display());
        println!("cargo:rerun-if-changed={}", dir.join("index").display());
    }
    if let (Some(head), Some(common)) = (git(&["symbolic-ref", "-q", "HEAD"]), git(&["rev-parse", "--git-common-dir"])) {
        let common = root.join(common);
        println!("cargo:rerun-if-changed={}", common.join(head).display());
        println!("cargo:rerun-if-changed={}", common.join("packed-refs").display());
    }
    let commit = git(&["rev-parse", "--short=10", "HEAD"]).unwrap_or_else(|| "unknown".into());
    let dirty = std::process::Command::new("git").args(["status", "--porcelain", "--untracked-files=no"]).current_dir(&root).output().ok().filter(|o| o.status.success()).is_some_and(|o| !o.stdout.is_empty());
    println!("cargo:rerun-if-env-changed=SOURCE_DATE_EPOCH");
    let secs = std::env::var("SOURCE_DATE_EPOCH").ok().and_then(|s| s.parse::<i64>().ok()).unwrap_or_else(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64));
    let (y, m, d) = civil(secs.div_euclid(86_400));
    let out = std::env::var("OUT_DIR").unwrap_or_default();
    let build = Path::new(&out).ancestors().find(|p| p.file_name().is_some_and(|n| n == "build"));
    let profile = build.and_then(Path::parent).and_then(Path::file_name).map_or("unknown".into(), |n| n.to_string_lossy().into_owned());
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
    let rust = first_line(&rustc, &["--version"], &root).unwrap_or_else(|| "unknown".into());
    let target = std::env::var("TARGET").unwrap_or_else(|_| "unknown".into());
    for (key, value) in [("DAW_COMMIT", commit), ("DAW_DIRTY", dirty.to_string()), ("DAW_BUILD_DATE", format!("{y:04}-{m:02}-{d:02}")), ("DAW_PROFILE", profile), ("DAW_RUSTC", rust), ("DAW_TARGET", target)] {
        println!("cargo:rustc-env={key}={value}");
    }
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    build_info();
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/STACK:8388608");
    }
    let out = std::env::var("OUT_DIR").unwrap();
    let out = Path::new(&out);
    let images: Vec<(u32, Vec<u8>)> = SIZES.iter().map(|&s| (s, draw(s))).collect();
    let big = &images.last().unwrap().1;
    std::fs::write(out.join("icon.png"), png(256, big)).unwrap();
    let entries: Vec<(u32, Vec<u8>)> = images.iter().map(|(s, px)| (*s, if *s >= 256 { png(*s, px) } else { dib(*s, px) })).collect();
    let ico_path = out.join("icon.ico");
    std::fs::write(&ico_path, ico(&entries)).unwrap();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        std::fs::write(out.join("icon-1024.png"), png(1024, &draw(1024))).unwrap();
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let rc = out.join("icon.rc");
        std::fs::write(&rc, format!("1 ICON \"{}\"\n", ico_path.display().to_string().replace('\\', "/"))).unwrap();
        embed_resource::compile(&rc, embed_resource::NONE).manifest_optional().unwrap();
    }
}
