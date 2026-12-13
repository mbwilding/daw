//! Colours files: YAML in the themes folder giving tokens new colours for the dark and light
//! themes, read again whenever the file changes.

use crate::app::State;
use crate::theme::{TOKENS, hex};
use rune_ui::Color;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

#[derive(Default, serde::Deserialize, serde::Serialize)]
struct File {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    dark: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    light: BTreeMap<String, String>,
}

/// The colours file in use, and when it and the theme's shaders last changed.
pub struct Watch {
    name: String,
    stamps: [Option<SystemTime>; 3],
    checked: Instant,
}

const EVERY: Duration = Duration::from_millis(500);

pub fn folder() -> Option<PathBuf> {
    crate::dirs::data().map(|d| d.join("themes"))
}

fn path(name: &str) -> Option<PathBuf> {
    folder().map(|f| f.join(format!("{name}.yaml")))
}

/// The colours files there are, by name.
pub fn names() -> Vec<String> {
    let Some(dir) = folder() else { return Vec::new() };
    let mut out: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("yaml")))
        .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .collect();
    out.sort();
    out
}

/// `#RRGGBB` or `#RRGGBBAA`.
pub fn colour(s: &str) -> Option<Color> {
    let h = s.trim().trim_start_matches('#');
    let v = u32::from_str_radix(h, 16).ok()?;
    match h.len() {
        6 => Some(hex(v)),
        8 => Some(hex(v >> 8).alpha((v & 255) as f32 / 255.0)),
        _ => None,
    }
}

/// A colours file's colours, by base (light or not) and token.
pub fn read(text: &str) -> Result<Vec<(bool, String, Color)>, String> {
    let f: File = serde_yaml_ng::from_str(text).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for (light, map) in [(false, &f.dark), (true, &f.light)] {
        for (k, v) in map {
            out.push((light, k.clone(), colour(v).ok_or_else(|| format!("{k}: {v} isn't a colour"))?));
        }
    }
    Ok(out)
}

/// Every built-in colour, as a file to start from.
pub fn template() -> String {
    let f = File {
        dark: TOKENS.iter().map(|(n, d, _)| (n.to_string(), format!("#{d:06X}"))).collect(),
        light: TOKENS.iter().map(|(n, _, l)| (n.to_string(), format!("#{l:06X}"))).collect(),
    };
    let body = daw_core::yaml::to_string(&f).unwrap_or_default();
    format!("# Colours for daw's dark and light themes, as #RRGGBB or #RRGGBBAA. Remove any to keep the\n# built-in one. Saving this file changes the open window straight away.\n{body}")
}

/// Frames below this rate while playing drop automatic effects to low.
const SLOW_FPS: f32 = 30.0;
const PACE_FRAMES: u32 = 120;

impl State {
    /// Follow the effects setting, dropping automatic effects when playback stutters.
    pub fn pace_effects(&mut self, dt: f32) -> bool {
        use daw_core::settings::Effects;
        if self.settings.effects == Effects::Auto && !self.effects_dropped && self.playing && dt > 0.0 && dt < 0.1 {
            let (n, sum) = &mut self.frame_pace;
            *n += 1;
            *sum += dt;
            if *n >= PACE_FRAMES {
                if *sum / *n as f32 > 1.0 / SLOW_FPS {
                    self.effects_dropped = true;
                    self.notice = Some("Blur and glow are off so playback stays smooth; Preferences > Appearance > Blur and glow brings them back".into());
                }
                self.frame_pace = (0, 0.0);
            }
        }
        let low = match self.settings.effects {
            Effects::Auto => self.effects_dropped,
            Effects::Full => false,
            Effects::Low => true,
        };
        let changed = crate::theme::low_effects() != low;
        crate::theme::set_low_effects(low);
        changed
    }

    /// Load the colours file the settings name when it's new or has changed.
    pub fn palette_poll(&mut self) -> bool {
        use crate::shaders::{self, Kind};
        let Some(name) = self.settings.palette.clone() else {
            if self.colours.take().is_some() {
                crate::theme::customise(&[]);
                Kind::ALL.into_iter().for_each(|k| shaders::set(k, None));
                return true;
            }
            return false;
        };
        let same = self.colours.as_ref().filter(|w| w.name == name);
        if same.is_some_and(|w| w.checked.elapsed() < EVERY) {
            return false;
        }
        let file = path(&name);
        let stamp = |p: Option<PathBuf>| p.and_then(|p| std::fs::metadata(p).ok()).and_then(|m| m.modified().ok());
        let stamps = [stamp(file.clone()), stamp(shaders::path(&name, Kind::Background)), stamp(shaders::path(&name, Kind::Meter))];
        if let Some(w) = self.colours.as_mut().filter(|w| w.name == name && w.stamps == stamps) {
            w.checked = Instant::now();
            return false;
        }
        let before = self.colours.as_ref().filter(|w| w.name == name).map(|w| w.stamps);
        self.colours = Some(Watch { name: name.clone(), stamps, checked: Instant::now() });
        for (k, kind) in Kind::ALL.into_iter().enumerate() {
            if before.is_some_and(|b| b[k + 1] == stamps[k + 1]) {
                continue;
            }
            let source = shaders::path(&name, kind).and_then(|p| std::fs::read_to_string(p).ok());
            let spec = match source.map(|src| shaders::check(&src).map(|_| src)) {
                Some(Ok(src)) => {
                    if kind == Kind::Background && !self.settings.ambient && before.is_none() {
                        self.notice = Some(format!("{name} has a background; Preferences > Appearance > Ambient background shows it"));
                    }
                    Some(rune_ui::ShaderSpec::new(src))
                }
                Some(Err(e)) => {
                    self.notice = Some(format!("{name}'s {} shader: {e}", if kind == Kind::Background { "background" } else { "meter" }));
                    None
                }
                None => None,
            };
            shaders::set(kind, spec);
        }
        if before.is_some_and(|b| b[0] == stamps[0]) {
            return true;
        }
        let text = file.and_then(|p| std::fs::read_to_string(p).ok());
        match text.ok_or_else(|| "the file isn't there".to_string()).and_then(|t| read(&t)) {
            Ok(colours) => {
                let unknown = crate::theme::customise(&colours);
                if !unknown.is_empty() {
                    self.notice = Some(format!("{name} names colours there aren't: {}", unknown.join(", ")));
                }
            }
            Err(e) => {
                crate::theme::customise(&[]);
                self.notice = Some(format!("Can't use the colours in {name}: {e}"));
            }
        }
        true
    }

    /// Write the built-in colours to a new file and use it. Returns the file.
    pub fn new_palette(&mut self) -> Option<PathBuf> {
        let dir = folder()?;
        std::fs::create_dir_all(&dir).ok()?;
        let name = crate::dirs::free_name(&dir, "My colours", ".yaml", |k| format!("My colours {k}"));
        let file = dir.join(format!("{name}.yaml"));
        std::fs::write(&file, template()).ok()?;
        self.menu_files_changed();
        for (kind, source) in [(crate::shaders::Kind::Background, crate::shaders::AMBIENT), (crate::shaders::Kind::Meter, crate::shaders::METER)] {
            if let Some(p) = crate::shaders::path(&name, kind) {
                let _ = std::fs::write(p, source);
            }
        }
        self.settings.palette = Some(name);
        self.save_settings();
        Some(file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_template_reads_back_as_every_built_in_colour() {
        let colours = read(&template()).unwrap();
        assert_eq!(colours.len(), TOKENS.len() * 2);
        assert!(crate::theme::customise(&colours).is_empty());
        crate::theme::customise(&[]);
    }

    #[test]
    fn automatic_effects_drop_when_playback_stutters_and_come_back_when_asked() {
        let mut s = State::new();
        s.playing = true;
        for _ in 0..PACE_FRAMES {
            s.pace_effects(1.0 / 60.0);
        }
        assert!(!s.effects_dropped, "60 fps keeps them");
        for _ in 0..PACE_FRAMES {
            s.pace_effects(1.0 / 20.0);
        }
        assert!(s.effects_dropped && crate::theme::low_effects());
        crate::views::menus::run(&mut s, crate::views::menus::Cmd::Effects(daw_core::settings::Effects::Full));
        s.pace_effects(1.0 / 60.0);
        assert!(!crate::theme::low_effects());
    }

    #[test]
    fn colours_parse_with_and_without_alpha() {
        assert_eq!(colour("#FF0000"), Some(hex(0xFF0000)));
        assert!((colour("#FF000080").unwrap().a - 0.502).abs() < 0.01);
        assert_eq!(colour("red"), None);
        assert!(read("dark:\n  CYAN: nope\n").is_err());
    }
}
