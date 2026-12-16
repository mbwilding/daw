//! Capture real DAW views using the debug headless renderer.
use std::{env, fs, path::Path, process::Command};

// Image ID, scene, panel, guide, caption.
#[rustfmt::skip]
const VIEWS: &[(&str, &str, &str, &str, &str)] = &[
    ("daw", "daw", "workspace", "ARRANGER", "Arranger"),
    ("daw-light", "daw", "workspace", "SETTINGS", "Light theme"),
    ("performance", "daw", "performance", "PERFORMANCE", "Performance"),
    ("mixer", "daw", "mixer", "MIXER", "Mixer"),
    ("media", "daw", "media", "MEDIA", "Media browser"),
    ("analyzer", "analyzer", "analyzer", "ANALYZER", "Analyzer"),
    ("tuner", "tuner-display", "workspace", "TUNER", "Tuner"),
    ("fx-parallel-window", "fx-parallel-window", "fx", "FX", "Parallel FX"),
    ("mastering", "mastering", "workspace", "MASTERING", "Mastering"),
    ("midi-expression", "midi-expression", "midi", "MIDI", "Piano roll"),
    ("synthesizer", "synthesizer", "fx", "SYNTHESIZER", "Synthesizer"),
    ("synthesizer-matrix", "synthesizer-matrix", "fx", "SYNTHESIZER", "Modulation matrix"),
    ("automation", "automation", "workspace", "AUTOMATION", "Automation"),
    ("auto-items", "auto-items", "workspace", "AUTOMATION", "Automation items"),
    ("recording", "recording", "workspace", "RECORDING", "Recording"),
    ("comp", "comp", "workspace", "RECORDING", "Take lanes"),
    ("auto-edit", "auto-edit", "workspace", "AUTO-EDIT", "Auto Edit"),
    ("correction", "correction", "workspace", "CORRECTION", "Correction"),
    ("stretch", "stretch", "workspace", "AUTO-EDIT", "Stretch markers"),
    ("track-io", "track-io", "workspace", "MIXER", "Track routing"),
    ("groups", "groups", "groups", "MIXER", "Track groups"),
    ("matrix", "matrix", "matrix", "MIXER", "Routing matrix"),
    ("settings-search", "settings-search", "workspace", "SETTINGS", "Settings search"),
    ("actions", "actions", "workspace", "SETTINGS", "Actions"),
    ("metronome", "metronome", "workspace", "RECORDING", "Metronome"),
    ("docked-analyzer", "docked-analyzer", "workspace", "WINDOWS", "Docked analyzer"),
    ("startup", "startup", "workspace", "PROJECTS", "Startup choices"),
    ("project-tabs", "project-tabs", "workspace", "PROJECTS", "Project tabs"),
    ("collab-host", "collab-host", "workspace", "COLLABORATION", "Collaboration"),
    ("render", "render", "workspace", "RENDER", "Render"),
    ("plugin-status", "plugin-status", "workspace", "PLUGINS", "Plugin status"),
    ("plugin-scan", "plugin-scan", "workspace", "PLUGINS", "Plugin scan"),
    ("fx-picker", "fx-picker", "workspace", "PLUGINS", "FX browser"),
    ("script-panels", "script-panels", "workspace", "SCRIPTS", "Script panels"),
    ("fx-js", "fx-js", "fx", "JSFX", "JS effects"),
    ("fx-compressor", "fx-compressor", "fx", "EFFECTS", "Compressor"),
    ("fx-gate-side", "fx-gate-side", "fx", "EFFECTS", "Gate"),
    ("fx-limiter", "fx-limiter", "fx", "EFFECTS", "Limiter"),
    ("fx-eq-dynamic", "fx-eq-dynamic", "fx", "EFFECTS", "Dynamic EQ"),
    ("fx-mb", "fx-mb", "fx", "EFFECTS", "Multiband"),
    ("fx-deesser", "fx-deesser", "fx", "EFFECTS", "De-esser"),
    ("fx-clipper", "fx-clipper", "fx", "EFFECTS", "Clipper"),
    ("fx-transient", "fx-transient", "fx", "EFFECTS", "Transient"),
    ("fx-saturation", "fx-saturation", "fx", "EFFECTS", "Saturation"),
    ("fx-delay-taps", "fx-delay-taps", "fx", "EFFECTS", "Delay"),
    ("fx-reverb", "fx-reverb", "fx", "EFFECTS", "Reverb"),
    ("fx-convolution", "fx-convolution", "fx", "EFFECTS", "Convolution"),
    ("fx-chorus", "fx-chorus", "fx", "EFFECTS", "Chorus"),
    ("fx-flanger", "fx-flanger", "fx", "EFFECTS", "Flanger"),
    ("fx-phaser", "fx-phaser", "fx", "EFFECTS", "Phaser"),
    ("fx-shifter", "fx-shifter", "fx", "EFFECTS", "Frequency shifter"),
    ("fx-dimension", "fx-dimension", "fx", "EFFECTS", "Dimension"),
    ("fx-utility", "fx-utility", "fx", "EFFECTS", "Utility"),
    ("fx-tone", "fx-tone", "fx", "EFFECTS", "Tone generator"),
    ("fx-filter", "fx-filter", "fx", "EFFECTS", "Filter"),
    ("fx-modulation", "fx-modulation", "fx", "EFFECTS", "Modulation"),
    ("fx-amp", "fx-amp", "fx", "EFFECTS", "Amp"),
    ("fx-cab", "fx-cab", "fx", "EFFECTS", "Cab"),
    ("fx-capture", "fx-capture", "fx", "CAPTURING", "Capture"),
];

fn verify(path: &Path) -> Result<(), String> {
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
        || bytes.get(16..20) != Some(&2560_u32.to_be_bytes()[..])
        || bytes.get(20..24) != Some(&1440_u32.to_be_bytes()[..])
    {
        return Err(format!("expected a 2560x1440 PNG at {}", path.display()));
    }
    Ok(())
}

pub fn run(args: Vec<String>) -> Result<(), String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    env::set_current_dir(root).map_err(|e| e.to_string())?;
    let mut gallery = String::from(
        "# Screenshot gallery\n\n[Overview](../README.md) · [Guides](README.md) · [Capture instructions](SCREENSHOTS.md)\n\nOpen an image at 2560 × 1440 or follow its guide. The arrangement uses the [demo project](../demo/README.md). Meter and profiler readings illustrate the controls and do not measure a real session.\n\n| Full resolution | Guide |\n| --- | --- |\n",
    );
    let mut seen = std::collections::HashSet::new();
    for &(id, _, _, page, title) in VIEWS {
        if !seen.insert(id) {
            return Err(format!("duplicate screenshot ID {id}"));
        }
        let guide =
            fs::read_to_string(format!("docs/{page}.md")).map_err(|e| format!("{page}: {e}"))?;
        let heading = guide
            .lines()
            .next()
            .and_then(|line| line.strip_prefix("# "))
            .ok_or_else(|| format!("missing title in {page}.md"))?;
        gallery.push_str(&format!(
            "| [{title}](images/{id}.png) | [{heading}]({page}.md) |\n"
        ));
    }
    if args == ["--list"] {
        for &(id, _, _, _, title) in VIEWS {
            println!("{id}  {title}");
        }
        return Ok(());
    }
    let index = "docs/GALLERY.md";
    if args == ["--check"] {
        if fs::read_to_string(index)
            .map_err(|e| e.to_string())?
            .replace("\r\n", "\n")
            != gallery
        {
            return Err("refresh the gallery with cargo screenshots".into());
        }
        for &(id, _, _, page, _) in VIEWS {
            let image = format!("images/{id}.png");
            verify(&Path::new("docs").join(&image))?;
            if !fs::read_to_string(format!("docs/{page}.md"))
                .map_err(|e| e.to_string())?
                .contains(&format!("]({image})"))
            {
                return Err(format!("link {image} from {page}.md"));
            }
        }
        return Ok(());
    }
    for id in &args {
        if !VIEWS.iter().any(|v| v.0 == id) {
            return Err(format!(
                "unknown screenshot {id}, see cargo screenshots --list"
            ));
        }
    }
    if !super::cargo()
        .args(["build", "--locked", "-p", "daw"])
        .status()
        .map_err(|e| e.to_string())?
        .success()
    {
        return Err("debug build failed".into());
    }
    let daw = env::current_exe()
        .map_err(|e| e.to_string())?
        .with_file_name(format!("daw{}", env::consts::EXE_SUFFIX));
    let home = daw.with_file_name(format!("screenshots-{}", std::process::id()));
    fs::create_dir(&home).map_err(|e| e.to_string())?;
    fs::create_dir_all("docs/images").map_err(|e| e.to_string())?;
    for &(id, scene, panel, _, _) in VIEWS {
        if !args.is_empty() && !args.iter().any(|a| a == id) {
            continue;
        }
        println!("Capturing {id}");
        let dest = home.join(format!("{id}.png"));
        let mut cmd = Command::new(&daw);
        for key in [
            "HOME",
            "USERPROFILE",
            "APPDATA",
            "LOCALAPPDATA",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_CACHE_HOME",
        ] {
            cmd.env(key, &home);
        }
        let theme = if id.ends_with("-light") {
            "light"
        } else {
            "dark"
        };
        // Show the full workspace at native 1440p with room for the stock docks.
        let (size, scale) = if scene == "daw" && panel == "workspace" {
            ("2560x1440", "1")
        } else {
            ("1600x900", "1.6")
        };
        let result = cmd
            .env("DAW_DOCS_PANEL", panel)
            .args([
                "--scene", scene, "--size", size, "--scale", scale, "--theme", theme, "--at",
                "0.45", "--snap",
            ])
            .arg(&dest)
            .output()
            .map_err(|e| e.to_string())?;
        if !result.status.success() || !dest.exists() {
            return Err(format!(
                "{id} failed: {} {}",
                String::from_utf8_lossy(&result.stderr),
                String::from_utf8_lossy(&result.stdout)
            ));
        }
        verify(&dest)?;
        fs::copy(&dest, format!("docs/images/{id}.png")).map_err(|e| e.to_string())?;
        fs::remove_file(dest).map_err(|e| e.to_string())?;
    }
    // The graphics driver can create its own cache under the disposable profile.
    fs::remove_dir_all(home).map_err(|e| e.to_string())?;
    fs::write(index, gallery).map_err(|e| e.to_string())
}
