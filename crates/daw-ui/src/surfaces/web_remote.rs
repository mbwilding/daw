//! The rune web remote (`crates/daw-remote`): the app's own look in a browser, built for
//! WebAssembly by `cargo remote` and embedded gzipped. While it's a spike the web interface
//! serves it at `/?rune` (and `/remote/`), the HTML page staying at `/`.

mod built {
    include!(concat!(env!("OUT_DIR"), "/remote.rs"));
}

const INDEX: &str = include_str!("web/remote.html");
const MISSING: &str = "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>daw remote</title></head><body style=\"background:#090B10;color:#E8EAF0;font:15px system-ui;padding:24px\">This daw was built without the web remote. Run <code>cargo remote</code>, then build daw again.</body></html>";

/// An answer the web interface sends as it is.
pub struct Reply {
    pub kind: &'static str,
    pub gzip: bool,
    pub body: &'static [u8],
}

/// The remote's answer for a request's `path` (with its query), or `None` when it isn't the
/// remote's to answer.
pub fn serve(path: &str) -> Option<Reply> {
    serve_from(built::FILES, path)
}

fn serve_from(files: &'static [(&str, &[u8])], path: &str) -> Option<Reply> {
    let path = path.split('#').next().unwrap_or(path);
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let page = |html: &'static str| Some(Reply { kind: "text/html; charset=utf-8", gzip: false, body: html.as_bytes() });
    if (path == "/" && query.split('&').any(|q| q == "rune")) || path == "/remote" || path == "/remote/" {
        return page(if files.is_empty() { MISSING } else { INDEX });
    }
    let name = path.strip_prefix("/remote/")?;
    if name == "mono.ttf" {
        return mono().map(|body| Reply { kind: "font/ttf", gzip: false, body });
    }
    files.iter().find(|(n, _)| *n == name).map(|&(n, body)| Reply { kind: super::http_port::content_type(n), gzip: true, body })
}

/// The mono face the app draws with on this machine, for the remote to draw with too.
fn mono() -> Option<&'static [u8]> {
    static MONO: std::sync::OnceLock<Option<Vec<u8>>> = std::sync::OnceLock::new();
    MONO.get_or_init(|| {
        let fonts = std::env::var_os("WINDIR").map(|w| std::path::PathBuf::from(w).join("Fonts"));
        let candidates: Vec<std::path::PathBuf> = if cfg!(windows) {
            fonts.into_iter().flat_map(|f| [f.join("CascadiaMono.ttf"), f.join("consola.ttf")]).collect()
        } else if cfg!(target_os = "macos") {
            vec!["/System/Library/Fonts/SFNSMono.ttf".into()]
        } else {
            vec!["/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf".into(), "/usr/share/fonts/TTF/DejaVuSansMono.ttf".into()]
        };
        candidates.iter().find_map(|p| std::fs::read(p).ok())
    })
    .as_deref()
}

#[cfg(test)]
mod tests {
    use super::*;

    static FILES: &[(&str, &[u8])] = &[("app.js", b"js"), ("app_bg.wasm", b"\0asm"), ("snippets/rune/bridge.js", b"bridge"), ("Inter-Regular.ttf", b"font")];

    #[test]
    fn the_remote_is_served_behind_its_flag() {
        assert!(serve_from(FILES, "/").is_none(), "the HTML page stays at /");
        let index = serve_from(FILES, "/?rune").unwrap();
        assert!(index.kind.starts_with("text/html") && !index.gzip && index.body == INDEX.as_bytes());
        assert_eq!(serve_from(&[], "/?rune").unwrap().body, MISSING.as_bytes(), "a daw built without it says how to build it");
        let wasm = serve_from(FILES, "/remote/app_bg.wasm").unwrap();
        assert!(wasm.kind == "application/wasm" && wasm.gzip && wasm.body == b"\0asm");
        assert!(serve_from(FILES, "/remote/app.js").unwrap().kind.starts_with("text/javascript"));
        assert_eq!(serve_from(FILES, "/remote/snippets/rune/bridge.js").unwrap().body, b"bridge");
        assert_eq!(serve_from(FILES, "/remote/Inter-Regular.ttf").unwrap().kind, "font/ttf");
        assert!(serve_from(FILES, "/remote/nothing.js").is_none());
        assert!(serve_from(FILES, "/app.js").is_none());
    }

    #[test]
    fn what_cargo_remote_built_is_embedded_whole() {
        let names: Vec<&str> = built::FILES.iter().map(|(n, _)| *n).collect();
        if names.is_empty() {
            return;
        }
        for want in ["app.js", "app_bg.wasm", "Inter-Regular.ttf", "Inter-Medium.ttf", "Inter-SemiBold.ttf"] {
            assert!(names.contains(&want), "{want} missing from {names:?}");
        }
        assert!(built::FILES.iter().all(|(_, b)| b.starts_with(&[0x1f, 0x8b])), "every file is gzipped");
    }
}
