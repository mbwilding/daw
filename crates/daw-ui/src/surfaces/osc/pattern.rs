//! OSC patterns: which addresses do what, kept as YAML files of our own in the app's `osc`
//! folder, as REAPER keeps its `.ReaperOSC` files. REAPER's files can be read into ours; ours
//! are the only ones written.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Something an address can do or show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Control {
    Play,
    Stop,
    Pause,
    Record,
    Repeat,
    Metronome,
    Rewind,
    Forward,
    Undo,
    Redo,
    GoStart,
    GoEnd,
    /// Where the playhead is, in seconds.
    Time,
    /// Where the playhead is, in bars and beats.
    Beat,
    Tempo,
    /// Run a command, by its id or REAPER's number for it.
    Action,
    /// Go to a marker, by its number from 1.
    Marker,
    MarkerNext,
    MarkerPrev,
    /// Go to a region's start, by its number from 1.
    Region,
    /// Show a bank of tracks, by its number from 1.
    Bank,
    BankNext,
    BankPrev,
    TrackNext,
    TrackPrev,
    TrackSelect,
    TrackName,
    TrackNumber,
    TrackVolume,
    TrackPan,
    TrackMute,
    TrackSolo,
    TrackArm,
    TrackVu,
    MasterVolume,
    MasterPan,
    MasterMute,
    MasterVu,
    /// The focused effect's name.
    FxName,
    FxNext,
    FxPrev,
    FxPageNext,
    FxPagePrev,
    FxParamName,
    FxParamValue,
    /// A send's name, level or pan: the hardware outputs first, then the sends to tracks, as
    /// REAPER numbers them.
    TrackSendName,
    TrackSendVolume,
    TrackSendPan,
    /// A receive's name (the track it's from), level or pan.
    TrackRecvName,
    TrackRecvVolume,
    TrackRecvPan,
    /// The master's hardware outputs.
    MasterSendName,
    MasterSendVolume,
    MasterSendPan,
    /// Scrub the edit cursor, a step each way.
    Scrub,
}

/// How an address carries its value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// 0 to 1 along the control's travel.
    Norm,
    /// In the control's own units: dB, pan from -1 to 1, BPM, seconds.
    Value,
    /// 1 on, 0 off, both ways.
    Switch,
    /// Above 0 presses; its state is sent back.
    Press,
    /// Text, sent only.
    Text,
    /// REAPER's rotary: above the pattern's rotary center goes up, below goes down, by how
    /// far; nothing is sent back.
    Step,
    /// A whole number.
    Number,
}

impl Kind {
    const ALL: [(Kind, &'static str); 7] = [(Kind::Norm, "norm"), (Kind::Value, "value"), (Kind::Switch, "switch"), (Kind::Press, "press"), (Kind::Text, "text"), (Kind::Step, "step"), (Kind::Number, "number")];

    fn parse(word: &str) -> Option<Kind> {
        Self::ALL.iter().find(|(_, w)| *w == word).map(|(k, _)| *k)
    }

    fn word(self) -> &'static str {
        Self::ALL.iter().find(|(k, _)| *k == self).map_or("", |(_, w)| w)
    }

    /// REAPER's letter for a kind in its pattern files.
    fn from_reaper(letter: char) -> Option<Kind> {
        Some(match letter {
            'n' => Kind::Norm,
            'f' => Kind::Value,
            'b' => Kind::Switch,
            't' => Kind::Press,
            's' => Kind::Text,
            'r' => Kind::Step,
            'i' => Kind::Number,
            _ => return None,
        })
    }
}

/// A pattern file: each control and the addresses that reach it, as `kind /address`, and how
/// its step addresses read.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Pattern {
    /// REAPER's `DEVICE_ROTARY_CENTER`: the value a step address sends for no change, 0 or 0.5.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rotary_center: f32,
    #[serde(flatten)]
    pub controls: BTreeMap<Control, Vec<String>>,
}

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

/// What an `@` in an address stands for, from the word before it: a track's place in the bank
/// after `track`, an effect's place in the chain after `fx`, and otherwise the control's own
/// number (a parameter, send, marker or command).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Track,
    Fx,
    Item,
}

impl Role {
    fn after(word: Option<&str>) -> Role {
        match word {
            Some("track") => Role::Track,
            Some("fx") => Role::Fx,
            _ => Role::Item,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Seg {
    Lit(String),
    At(Role),
}

/// What stood in an address's `@`s, by [`Role`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Ats<'a>(pub [Option<&'a str>; 3]);

impl<'a> Ats<'a> {
    pub fn get(&self, r: Role) -> Option<&'a str> {
        self.0[r as usize]
    }
}

/// One address of a pattern, ready to match against.
#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    pub control: Control,
    pub kind: Kind,
    segs: Vec<Seg>,
}

impl Binding {
    /// A line of a pattern. An address with two `@`s of the same role doesn't read.
    fn parse(control: Control, line: &str) -> Option<Binding> {
        let (word, address) = line.trim().split_once(char::is_whitespace)?;
        let kind = Kind::parse(word)?;
        let address = address.trim().strip_prefix('/')?;
        let mut segs: Vec<Seg> = Vec::new();
        let mut seen = [false; 3];
        for part in address.split('/') {
            if part != "@" {
                segs.push(Seg::Lit(part.to_string()));
                continue;
            }
            let role = Role::after(match segs.last() {
                Some(Seg::Lit(l)) => Some(l.as_str()),
                _ => None,
            });
            if std::mem::replace(&mut seen[role as usize], true) {
                return None;
            }
            segs.push(Seg::At(role));
        }
        Some(Binding { control, kind, segs })
    }

    /// It has a place for a track, effect, parameter, send, marker or command.
    pub fn indexed(&self) -> bool {
        self.segs.iter().any(|s| matches!(s, Seg::At(_)))
    }

    /// It has a place of role `r`.
    pub fn has(&self, r: Role) -> bool {
        self.segs.contains(&Seg::At(r))
    }

    /// Whether `address` is this one, and what stands in its `@`s.
    pub fn matches<'a>(&self, address: &'a str) -> Option<Ats<'a>> {
        let mut parts = address.strip_prefix('/')?.split('/');
        let mut at = Ats::default();
        for seg in &self.segs {
            let part = parts.next()?;
            match seg {
                Seg::Lit(l) if l == part => {}
                Seg::At(r) if !part.is_empty() => at.0[*r as usize] = Some(part),
                _ => return None,
            }
        }
        parts.next().is_none().then_some(at)
    }

    /// Write its address into `out`, emptied first, with `at[role]` in each `@`.
    pub fn write(&self, at: [usize; 3], out: &mut String) {
        use std::fmt::Write as _;
        out.clear();
        for seg in &self.segs {
            out.push('/');
            match seg {
                Seg::Lit(l) => out.push_str(l),
                Seg::At(r) => {
                    let _ = write!(out, "{}", at[*r as usize]);
                }
            }
        }
    }
}

/// The pattern the app comes with.
pub const DEFAULT: &str = include_str!("default.yaml");

impl Pattern {
    pub fn parse(text: &str) -> Result<Pattern, String> {
        serde_yaml_ng::from_str(text).map_err(|e| e.to_string())
    }

    /// Its addresses, ready to match, leaving out lines that don't read.
    pub fn bindings(&self) -> Vec<Binding> {
        self.controls.iter().flat_map(|(&c, lines)| lines.iter().filter_map(move |l| Binding::parse(c, l))).collect()
    }

    /// A REAPER `.ReaperOSC` file as a pattern of ours: the actions we have, with their
    /// addresses, and its rotary center. Actions we don't have are left out.
    pub fn from_reaper(text: &str) -> Pattern {
        let mut map: BTreeMap<Control, Vec<String>> = BTreeMap::new();
        let mut rotary_center = 0.0;
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or("").trim();
            let mut words = line.split_whitespace();
            let Some(name) = words.next() else { continue };
            if name == "DEVICE_ROTARY_CENTER" {
                rotary_center = words.next().and_then(|v| v.parse::<f32>().ok()).filter(|v| *v == 0.5).unwrap_or(0.0);
                continue;
            }
            let Some(control) = reaper_control(name) else { continue };
            for w in words {
                let mut chars = w.chars();
                let (Some(letter), Some('/')) = (chars.next(), chars.next()) else { continue };
                let Some(kind) = Kind::from_reaper(letter) else { continue };
                let line = format!("{} {}", kind.word(), &w[1..]);
                if Binding::parse(control, &line).is_some() {
                    let list = map.entry(control).or_default();
                    if !list.contains(&line) {
                        list.push(line);
                    }
                }
            }
        }
        Pattern { rotary_center, controls: map }
    }
}

/// Which of our controls a REAPER pattern action is.
fn reaper_control(name: &str) -> Option<Control> {
    use Control::*;
    Some(match name {
        "PLAY" => Play,
        "STOP" => Stop,
        "PAUSE" => Pause,
        "RECORD" => Record,
        "REPEAT" => Repeat,
        "METRONOME" | "CLICK" => Metronome,
        "REWIND" => Rewind,
        "FORWARD" => Forward,
        "TIME" => Time,
        "BEAT" => Beat,
        "TEMPO" => Tempo,
        "ACTION" => Action,
        "MARKER" => Marker,
        "REGION" => Region,
        "DEVICE_TRACK_BANK_SELECT" => Bank,
        "DEVICE_TRACK_BANK+" => BankNext,
        "DEVICE_TRACK_BANK-" => BankPrev,
        "DEVICE_TRACK+" => TrackNext,
        "DEVICE_TRACK-" => TrackPrev,
        "DEVICE_TRACK_SELECT" | "TRACK_SELECT" => TrackSelect,
        "TRACK_NAME" => TrackName,
        "TRACK_NUMBER" => TrackNumber,
        "TRACK_VOLUME" | "TRACK_VOLUME_STR" => TrackVolume,
        "TRACK_PAN" | "TRACK_PAN_STR" => TrackPan,
        "TRACK_MUTE" | "TRACK_MUTE_TOGGLE" => TrackMute,
        "TRACK_SOLO" | "TRACK_SOLO_TOGGLE" => TrackSolo,
        "TRACK_REC_ARM" | "TRACK_REC_ARM_TOGGLE" => TrackArm,
        "TRACK_VU" => TrackVu,
        "MASTER_VOLUME" | "MASTER_VOLUME_STR" => MasterVolume,
        "MASTER_PAN" | "MASTER_PAN_STR" => MasterPan,
        "MASTER_MUTE" | "MASTER_MUTE_TOGGLE" => MasterMute,
        "MASTER_VU" => MasterVu,
        "FX_NAME" => FxName,
        "DEVICE_FX+" => FxNext,
        "DEVICE_FX-" => FxPrev,
        "DEVICE_FX_PARAM_BANK+" => FxPageNext,
        "DEVICE_FX_PARAM_BANK-" => FxPagePrev,
        "FX_PARAM_NAME" => FxParamName,
        "FX_PARAM_VALUE" | "FX_PARAM_VALUE_STR" => FxParamValue,
        "TRACK_SEND_NAME" => TrackSendName,
        "TRACK_SEND_VOLUME" => TrackSendVolume,
        "TRACK_SEND_PAN" => TrackSendPan,
        "TRACK_RECV_NAME" => TrackRecvName,
        "TRACK_RECV_VOLUME" => TrackRecvVolume,
        "TRACK_RECV_PAN" => TrackRecvPan,
        "MASTER_SEND_NAME" => MasterSendName,
        "MASTER_SEND_VOLUME" => MasterSendVolume,
        "MASTER_SEND_PAN" => MasterSendPan,
        "SCRUB" => Scrub,
        _ => return None,
    })
}

/// The folder patterns are kept in.
pub fn folder() -> Option<PathBuf> {
    crate::dirs::data().map(|d| d.join("osc"))
}

/// The patterns there are, by name, besides the built-in one.
pub fn names() -> Vec<String> {
    let Some(dir) = folder() else { return Vec::new() };
    let Ok(read) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut names: Vec<String> = read
        .filter_map(|e| {
            let path = e.ok()?.path();
            if path.extension()? != "yaml" {
                return None;
            }
            path.file_stem()?.to_str().map(str::to_string)
        })
        .collect();
    names.sort();
    names
}

/// The pattern called `name`, or the built-in one with none.
pub fn load(name: Option<&str>) -> Result<Pattern, String> {
    let Some(name) = name else { return Pattern::parse(DEFAULT) };
    let path = folder().ok_or("there's no folder for OSC patterns")?.join(format!("{name}.yaml"));
    let text = std::fs::read_to_string(&path).map_err(|e| format!("couldn't read the OSC pattern {name}: {e}"))?;
    Pattern::parse(&text).map_err(|e| format!("the OSC pattern {name} doesn't read: {e}"))
}

/// Read a REAPER `.ReaperOSC` file into a pattern of ours in the patterns folder, giving the
/// name it's kept under.
pub fn import_reaper(path: &std::path::Path) -> Result<String, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("couldn't read {}: {e}", path.display()))?;
    let pattern = Pattern::from_reaper(&text);
    if pattern.controls.is_empty() {
        return Err(format!("{} has no OSC addresses we know", path.display()));
    }
    let dir = folder().ok_or("there's no folder for OSC patterns")?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Imported");
    let name = crate::dirs::free_name(&dir, stem, ".yaml", |n| format!("{stem} {n}"));
    let body = daw_core::yaml::to_string(&pattern).map_err(|e| e.to_string())?;
    let text = format!("# OSC pattern read from {}\n{body}", path.file_name().and_then(|n| n.to_str()).unwrap_or("a REAPER pattern"));
    std::fs::write(dir.join(format!("{name}.yaml")), text).map_err(|e| e.to_string())?;
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_pattern_reads_whole() {
        let p = Pattern::parse(DEFAULT).unwrap();
        let bindings = p.bindings();
        assert_eq!(bindings.len(), p.controls.values().map(Vec::len).sum::<usize>(), "every line of the default reads");
        let vol = bindings.iter().find(|b| b.control == Control::TrackVolume && b.kind == Kind::Norm && b.indexed()).unwrap();
        assert_eq!(vol.matches("/track/3/volume").and_then(|a| a.get(Role::Track)), Some("3"));
        assert_eq!(vol.matches("/track/volume"), None);
        assert_eq!(vol.matches("/track/3/volume/db"), None);
        let mut addr = String::new();
        vol.write([7; 3], &mut addr);
        assert_eq!(addr, "/track/7/volume");
        let play = bindings.iter().find(|b| b.control == Control::Play).unwrap();
        assert_eq!(play.matches("/play"), Some(Ats::default()));
    }

    #[test]
    fn several_wildcards_each_have_a_role() {
        let b = Binding::parse(Control::FxParamValue, "norm /track/@/fx/@/fxparam/@/value").unwrap();
        let at = b.matches("/track/2/fx/3/fxparam/14/value").unwrap();
        assert_eq!((at.get(Role::Track), at.get(Role::Fx), at.get(Role::Item)), (Some("2"), Some("3"), Some("14")));
        let mut addr = String::new();
        b.write([1, 2, 3], &mut addr);
        assert_eq!(addr, "/track/1/fx/2/fxparam/3/value");
        let send = Binding::parse(Control::TrackSendVolume, "norm /track/send/@/volume").unwrap();
        assert!(send.has(Role::Item) && !send.has(Role::Track));
        assert!(Binding::parse(Control::Action, "number /vkb_midi/@/note/@").is_none(), "two places of the same role don't read");
    }

    #[test]
    fn reaper_patterns_come_in_as_ours() {
        let reaper = "# a comment\nDEVICE_TRACK_COUNT 8\nDEVICE_ROTARY_CENTER 0.5\nPLAY t/play\nTRACK_VOLUME n/track/volume n/track/@/volume f/track/@/volume/db\nTRACK_VOLUME_STR s/track/@/volume/str\nFX_PARAM_VALUE n/track/@/fx/@/fxparam/@/value n/fxparam/@/value\nSCROLL_X+ r/scroll/x\nTRACK_SEND_VOLUME n/track/@/send/@/volume\n";
        let p = Pattern::from_reaper(reaper);
        assert_eq!(p.controls[&Control::Play], ["press /play"]);
        assert_eq!(p.controls[&Control::TrackVolume], ["norm /track/volume", "norm /track/@/volume", "value /track/@/volume/db", "text /track/@/volume/str"]);
        assert_eq!(p.controls[&Control::FxParamValue], ["norm /track/@/fx/@/fxparam/@/value", "norm /fxparam/@/value"], "addresses with several wildcards come in");
        assert_eq!(p.controls[&Control::TrackSendVolume], ["norm /track/@/send/@/volume"]);
        assert_eq!(p.controls.len(), 4, "actions we don't have are left out");
        assert_eq!(p.rotary_center, 0.5, "the rotary center comes too");
        let text = daw_core::yaml::to_string(&p).unwrap();
        assert_eq!(Pattern::parse(&text).unwrap(), p, "it's kept as our own YAML");
        assert!(!text.contains("t/play") && text.contains("rotary_center: 0.5"), "{text}");
    }

    #[test]
    fn importing_writes_ours_into_the_folder() {
        let dir = daw_core::scratch::path("osc-import");
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("Phone.ReaperOSC");
        std::fs::write(&src, "STOP t/stop\n").unwrap();
        let name = import_reaper(&src).unwrap();
        assert!(name.starts_with("Phone"));
        assert_eq!(load(Some(&name)).unwrap().controls[&Control::Stop], ["press /stop"]);
        assert!(names().contains(&name));
        std::fs::write(&src, "NOTHING here\n").unwrap();
        assert!(import_reaper(&src).is_err());
    }
}
