//! What daw is built from and the licenses it ships under, for the About page.

pub struct Crate {
    pub name: &'static str,
    pub version: &'static str,
    pub license: &'static str,
    pub texts: &'static [usize],
}

include!(concat!(env!("OUT_DIR"), "/crates.rs"));

pub const LICENSE: &str = include_str!("../../../LICENSE");

/// How this binary was built: the `daw` binary's build script finds it and hands it over at
/// startup with [`set_build`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Build {
    pub version: &'static str,
    /// The git commit, short.
    pub commit: &'static str,
    /// Whether tracked files had changes the commit doesn't hold.
    pub dirty: bool,
    /// The day it was built, as YYYY-MM-DD in UTC.
    pub date: &'static str,
    /// The cargo profile: debug, release-fast or release.
    pub profile: &'static str,
    /// The compiler's own `rustc --version`.
    pub rustc: &'static str,
    pub target: &'static str,
}

static BUILD: std::sync::OnceLock<Build> = std::sync::OnceLock::new();

pub fn set_build(b: Build) {
    let _ = BUILD.set(b);
}

/// This binary's build, or what the library knows by itself when nothing handed it over, as in
/// its own tests.
pub fn build() -> Build {
    BUILD.get().copied().unwrap_or(Build {
        version: daw_core::VERSION,
        commit: "unknown",
        dirty: false,
        date: "unknown",
        profile: if cfg!(debug_assertions) { "debug" } else { "release" },
        rustc: "unknown",
        target: "unknown",
    })
}

impl Build {
    /// The commit with `-dirty` after it when the tree had changes.
    pub fn commit_label(&self) -> String {
        if self.dirty { format!("{}-dirty", self.commit) } else { self.commit.to_string() }
    }

    /// Every field on its own line, to paste into a bug report.
    pub fn report(&self) -> String {
        format!("daw {}\nCommit: {}\nBuilt: {} ({})\nRust: {}\nTarget: {}\nOS: {} {}", self.version, self.commit_label(), self.date, self.profile, self.rustc, self.target, std::env::consts::OS, std::env::consts::ARCH)
    }
}

/// One thing daw includes: its name, version, license, where to get it, and its license texts.
pub struct Part {
    pub name: &'static str,
    pub version: &'static str,
    pub license: &'static str,
    pub url: &'static str,
    pub texts: Vec<&'static str>,
}

/// daw itself, the native libraries, then every crate.
pub fn parts() -> Vec<Part> {
    let own = Part { name: "daw", version: daw_core::VERSION, license: "MIT", url: "", texts: vec![LICENSE] };
    let native = daw_media::NATIVE.iter().map(|n| Part { name: n.name, version: n.version, license: n.license, url: n.url, texts: vec![n.text] });
    let crates = CRATES.iter().map(|c| Part { name: c.name, version: c.version, license: c.license, url: "", texts: c.texts.iter().map(|&i| TEXTS[i]).collect() });
    std::iter::once(own).chain(native).chain(crates).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_dependency_is_disclosed_with_its_license() {
        let parts = super::parts();
        let find = |name: &str| parts.iter().find(|p| p.name == name).unwrap_or_else(|| panic!("{name} isn't listed"));
        assert!(find("daw").texts[0].starts_with("MIT License"));
        assert!(find("FFmpeg").texts[0].contains("LESSER GENERAL PUBLIC LICENSE"));
        for name in ["symphonia", "serde", "cpal"] {
            assert!(parts.iter().any(|p| p.name == name && !p.license.is_empty() && !p.texts.is_empty()), "{name} has no license text");
        }
        assert!(find("rune").texts.iter().any(|t| t.contains("MIT")));
        assert!(find("mp3lame-sys").texts.iter().any(|t| t.contains("LIBRARY GENERAL PUBLIC LICENSE") || t.contains("LESSER GENERAL PUBLIC LICENSE")), "LAME's own license is shown");
        assert!(find("aotuv_lancer_vorbis_sys").texts.len() >= 2, "libogg's and libvorbis's licenses are shown");
        assert!(!find("unsafe-libopus").texts.is_empty());
    }
}
