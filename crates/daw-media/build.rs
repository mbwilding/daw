//! Finds the licenses of the native libraries linked into daw (FFmpeg and the codecs
//! vcpkg builds with it) and writes them to `$OUT_DIR/native.rs` for the About page.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

struct Native {
    name: &'static str,
    version: String,
    license: &'static str,
    url: &'static str,
    text: String,
}

const LGPL_NOTE: &str = "FFmpeg is linked statically. To use daw with a modified FFmpeg, build daw from its source against it.\n\n";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let natives = vcpkg(&out);
    let mut code = String::from("&[\n");
    for n in &natives {
        code += &format!("    Native {{ name: {:?}, version: {:?}, license: {:?}, url: {:?}, text: {:?} }},\n", n.name, n.version, n.license, n.url, n.text);
    }
    code += "]\n";
    fs::write(out.join("native.rs"), code).unwrap();
}

fn ffmpeg(version: String, text: String) -> Native {
    Native { name: "FFmpeg", version, license: "LGPL-2.1-or-later", url: "https://ffmpeg.org/download.html", text: format!("{LGPL_NOTE}{text}") }
}

fn missing(what: &str) -> Vec<Native> {
    println!("cargo:warning=No license found for {what}; the About page will only name it");
    vec![ffmpeg(String::new(), "FFmpeg is licensed under the GNU Lesser General Public License, version 2.1 or later: https://www.gnu.org/licenses/old-licenses/lgpl-2.1.html".into())]
}

/// The copyright files vcpkg installs beside each port.
fn vcpkg(out: &Path) -> Vec<Native> {
    let arch = if env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("aarch64") { "arm64" } else { "x64" };
    let triplet = match env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("windows") => format!("{arch}-windows-static-md"),
        Ok("macos") => format!("{arch}-osx"),
        _ => format!("{arch}-linux"),
    };
    let Some(share) = out.ancestors().map(|a| a.join("vcpkg/installed").join(&triplet).join("share")).find(|p| p.is_dir()) else {
        return missing("FFmpeg (no vcpkg tree)");
    };
    let port = |name: &str| -> Option<(String, String)> {
        let dir = share.join(name);
        let copyright = dir.join("copyright");
        println!("cargo:rerun-if-changed={}", copyright.display());
        let text = fs::read_to_string(copyright).ok()?;
        let spdx = fs::read_to_string(dir.join("vcpkg.spdx.json")).unwrap_or_default();
        let version = spdx.split_once('@').and_then(|(_, r)| r.split([' ', '#', '"']).next()).unwrap_or_default().to_string();
        Some((version, text))
    };
    let Some((version, text)) = port("ffmpeg") else { return missing("FFmpeg") };
    let mut natives = vec![ffmpeg(version, text)];
    for (name, license, url) in [
        ("dav1d", "BSD-2-Clause", "https://code.videolan.org/videolan/dav1d"),
        ("openh264", "BSD-2-Clause", "https://github.com/cisco/openh264"),
        ("libvpx", "BSD-3-Clause", "https://chromium.googlesource.com/webm/libvpx"),
        ("svt-av1", "BSD-3-Clause-Clear AND AOM-Patent-License-1.0", "https://gitlab.com/AOMediaCodec/SVT-AV1"),
        ("fastfeat", "BSD-3-Clause", "https://github.com/edrosten/fast-C-src"),
    ] {
        if let Some((version, text)) = port(name) {
            natives.push(Native { name, version, license, url, text });
        }
    }
    natives
}
