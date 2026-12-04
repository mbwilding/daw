//! What daw is built from and the licences it ships under, for the About page.

pub struct Crate {
    pub name: &'static str,
    pub version: &'static str,
    pub licence: &'static str,
    pub texts: &'static [usize],
}

include!(concat!(env!("OUT_DIR"), "/crates.rs"));

pub const LICENCE: &str = include_str!("../../../LICENSE");

/// One thing daw includes: its name, version, licence, where to get it, and its licence texts.
pub struct Part {
    pub name: &'static str,
    pub version: &'static str,
    pub licence: &'static str,
    pub url: &'static str,
    pub texts: Vec<&'static str>,
}

/// daw itself, the native libraries, then every crate.
pub fn parts() -> Vec<Part> {
    let own = Part { name: "daw", version: daw_core::VERSION, licence: "MIT", url: "", texts: vec![LICENCE] };
    let native = daw_media::NATIVE.iter().map(|n| Part { name: n.name, version: n.version, licence: n.licence, url: n.url, texts: vec![n.text] });
    let crates = CRATES.iter().map(|c| Part { name: c.name, version: c.version, licence: c.licence, url: "", texts: c.texts.iter().map(|&i| TEXTS[i]).collect() });
    std::iter::once(own).chain(native).chain(crates).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_dependency_is_disclosed_with_its_licence() {
        let parts = super::parts();
        let find = |name: &str| parts.iter().find(|p| p.name == name).unwrap_or_else(|| panic!("{name} isn't listed"));
        assert!(find("daw").texts[0].starts_with("MIT License"));
        assert!(find("FFmpeg").texts[0].contains("LESSER GENERAL PUBLIC LICENSE"));
        for name in ["symphonia", "serde", "cpal"] {
            assert!(parts.iter().any(|p| p.name == name && !p.licence.is_empty() && !p.texts.is_empty()), "{name} has no licence text");
        }
        assert!(find("rune").texts.iter().any(|t| t.contains("MIT")));
        assert!(find("mp3lame-sys").texts.iter().any(|t| t.contains("LIBRARY GENERAL PUBLIC LICENSE") || t.contains("LESSER GENERAL PUBLIC LICENSE")), "LAME's own licence is shown");
        assert!(find("aotuv_lancer_vorbis_sys").texts.len() >= 2, "libogg's and libvorbis's licences are shown");
        assert!(!find("unsafe-libopus").texts.is_empty());
    }
}
