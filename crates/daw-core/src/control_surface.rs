//! Control surfaces this machine drives, as REAPER's Preferences > Control/OSC/web lists them:
//! each a kind of device with its MIDI ports and how it follows the project's tracks. They're
//! this machine's own settings, as audio and MIDI devices are, never part of the project.

use serde::{Deserialize, Serialize};

/// A kind of control surface: what protocol it speaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SurfaceKind {
    /// Native Instruments Komplete Kontrol S-series MK2 (and A and M series, and S MK3) through
    /// NI's host integration: transport, the 4D encoder, the mixer on the screens and the
    /// keyboard following the selected track's Komplete Kontrol plugin.
    KompleteKontrol,
    /// Mackie Control Universal, and the many controllers that speak it (Behringer X-Touch,
    /// iCON, PreSonus in MCU mode): eight motor faders and a master, V-pots, the two-line
    /// display, the time display, transport and the function buttons.
    MackieControl,
    /// Mackie Control Extender: eight more strips, banking after the main unit.
    MackieExtender,
    /// Mackie's HUI, as Pro Tools surfaces speak it: faders, zones of switches, the
    /// four-character scribble strips, the main display and the time display.
    Hui,
    /// Any MIDI controller, its knobs, faders and buttons mapped by learning them.
    GenericMidi,
    /// REAPER's OSC (Open Sound Control): messages over UDP to and from an app such as
    /// TouchOSC, which addresses do what set by a pattern file.
    Osc,
    /// REAPER's web browser interface: a page a browser opens to drive the transport, the
    /// mixer, markers and actions, from this machine or the network.
    Web,
}

impl SurfaceKind {
    pub const ALL: [SurfaceKind; 7] = [SurfaceKind::KompleteKontrol, SurfaceKind::MackieControl, SurfaceKind::MackieExtender, SurfaceKind::Hui, SurfaceKind::GenericMidi, SurfaceKind::Osc, SurfaceKind::Web];

    pub fn label(self) -> &'static str {
        match self {
            SurfaceKind::KompleteKontrol => "Komplete Kontrol S MK2 / A / M",
            SurfaceKind::MackieControl => "Mackie Control Universal",
            SurfaceKind::MackieExtender => "Mackie Control Extender",
            SurfaceKind::Hui => "HUI",
            SurfaceKind::GenericMidi => "Generic MIDI controller",
            SurfaceKind::Osc => "OSC (Open Sound Control)",
            SurfaceKind::Web => "Web browser interface",
        }
    }

    /// Its id in commands, as its serde name with dashes.
    pub fn key(self) -> &'static str {
        match self {
            SurfaceKind::KompleteKontrol => "komplete-kontrol",
            SurfaceKind::MackieControl => "mackie-control",
            SurfaceKind::MackieExtender => "mackie-extender",
            SurfaceKind::Hui => "hui",
            SurfaceKind::GenericMidi => "generic-midi",
            SurfaceKind::Osc => "osc",
            SurfaceKind::Web => "web",
        }
    }

    pub fn parse(key: &str) -> Option<SurfaceKind> {
        Self::ALL.into_iter().find(|k| k.key() == key)
    }

    /// How many tracks it shows at once when that's fixed by the device, as the eight knobs
    /// of a Komplete Kontrol are.
    pub fn fixed_bank(self) -> Option<u16> {
        match self {
            SurfaceKind::KompleteKontrol | SurfaceKind::MackieControl | SurfaceKind::MackieExtender | SurfaceKind::Hui => Some(8),
            SurfaceKind::GenericMidi | SurfaceKind::Osc => None,
            SurfaceKind::Web => Some(u16::MAX),
        }
    }

    /// Whether a MIDI port's name is one this kind of device shows up as, to pick its ports
    /// when it's added.
    pub fn matches_port(self, name: &str) -> bool {
        match self {
            SurfaceKind::KompleteKontrol => {
                ["Komplete Kontrol DAW - 1", "Komplete Kontrol A DAW", "Komplete Kontrol M DAW", "MK3 - DAW"].iter().any(|s| name.ends_with(s))
                    || (name.starts_with("MIDIIN2 (KONTROL S") || name.starts_with("MIDIOUT2 (KONTROL S")) && name.ends_with("MK3)")
            }
            SurfaceKind::MackieControl => {
                let n = name.to_ascii_lowercase();
                ["mackie", "mcu", "x-touch"].iter().any(|s| n.contains(s)) && !extender_port(&n)
            }
            SurfaceKind::MackieExtender => extender_port(&name.to_ascii_lowercase()),
            SurfaceKind::Hui => name.to_ascii_lowercase().contains("hui"),
            SurfaceKind::GenericMidi | SurfaceKind::Osc | SurfaceKind::Web => false,
        }
    }

    /// It talks over the network rather than on MIDI ports.
    pub fn network(self) -> bool {
        matches!(self, SurfaceKind::Osc | SurfaceKind::Web)
    }

    /// The port it listens on unless told otherwise: TouchOSC's usual 8000 for OSC, and
    /// REAPER's 8080 for the web interface.
    pub fn default_listen(self) -> u16 {
        match self {
            SurfaceKind::Web => 8080,
            _ => 8000,
        }
    }

    /// Whether it banks with the others of its family, as REAPER's Mackie units share a bank.
    pub fn links(self) -> bool {
        matches!(self, SurfaceKind::MackieControl | SurfaceKind::MackieExtender | SurfaceKind::Hui)
    }
}

/// Whether a port's name, in lower case, is a Mackie extender's.
fn extender_port(n: &str) -> bool {
    ["x-touch-ext", "x-touch ext", "mcu xt", "mcu ext", "extender", "mackie control xt"].iter().any(|s| n.contains(s))
}

/// The OSC device's port feedback goes to unless told otherwise, TouchOSC's usual.
pub const OSC_SEND: u16 = 9000;

/// How a network surface is reached: OSC's ports and device, or the web interface's port and
/// login.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct NetSurface {
    /// The port it listens on: OSC's UDP port, or the web interface's HTTP port.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listen: Option<u16>,
    /// The OSC device's address, which feedback goes to. With none it goes to wherever
    /// messages last came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// The OSC device's port, which feedback goes to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send: Option<u16>,
    /// The OSC pattern, by the name of its file in the app's `osc` folder; none is the built-in
    /// default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    /// The web interface answers other machines on the network, not only this one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lan: bool,
    /// The web interface asks for this `user:password`, as REAPER's access control does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login: Option<String>,
}

/// Which tracks a surface steps through, as REAPER's surfaces follow the track or mixer view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SurfaceTracks {
    /// Every track, in order.
    #[default]
    All,
    /// The tracks the track list shows, leaving out hidden ones and those in folded folders.
    Arrange,
    /// The tracks the mixer shows.
    Mixer,
}

impl SurfaceTracks {
    pub const ALL: [SurfaceTracks; 3] = [SurfaceTracks::All, SurfaceTracks::Arrange, SurfaceTracks::Mixer];

    pub fn label(self) -> &'static str {
        match self {
            SurfaceTracks::All => "Every track",
            SurfaceTracks::Arrange => "Tracks the track list shows",
            SurfaceTracks::Mixer => "Tracks the mixer shows",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            SurfaceTracks::All => "all",
            SurfaceTracks::Arrange => "arrange",
            SurfaceTracks::Mixer => "mixer",
        }
    }

    pub fn parse(key: &str) -> Option<SurfaceTracks> {
        Self::ALL.into_iter().find(|t| t.key() == key)
    }
}

/// One control surface: its kind, the MIDI ports it talks on and how it banks through tracks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ControlSurface {
    /// Stays the same while it's kept, so commands and tools can name it.
    pub id: u32,
    pub kind: SurfaceKind,
    /// The MIDI input it listens to, by port name. Tracks don't record or play from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<String>,
    /// The MIDI output it's sent on, by port name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    /// Its bank moves to show the selected track, as ReaKontrol's does.
    #[serde(default = "crate::serde_util::yes", skip_serializing_if = "crate::serde_util::is_yes")]
    pub follow: bool,
    /// The first track it shows when it starts, counted from 0, as REAPER's surface offset.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub offset: u16,
    /// How many tracks it shows at once, for kinds where that isn't fixed; `None` is the kind's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u16>,
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub tracks: SurfaceTracks,
    /// Kept but not opened.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub off: bool,
    /// Mackie: a fader moves its track only while it's touched, and goes back to where the
    /// track is when it's moved untouched, as REAPER's fader touch option.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub touch_only: bool,
    /// Mackie: F1 to F8 go to markers 1 to 8, as REAPER's option for them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub marker_keys: bool,
    /// Mackie and HUI: bank on its own rather than with the others of its family, as REAPER's
    /// "no bank offset" option.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub own_bank: bool,
    /// What the controller's controls do: everything a generic controller does, and on other
    /// kinds the buttons given a meaning of their own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mappings: Vec<Mapping>,
    /// How a network surface is reached.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub net: NetSurface,
}

impl ControlSurface {
    pub fn new(id: u32, kind: SurfaceKind) -> Self {
        Self { id, kind, input: None, output: None, follow: true, offset: 0, size: None, tracks: SurfaceTracks::All, off: false, touch_only: false, marker_keys: false, own_bank: false, mappings: Vec::new(), net: NetSurface::default() }
    }

    /// How many tracks it shows at once.
    pub fn bank(&self) -> usize {
        self.kind.fixed_bank().or(self.size).unwrap_or(8).max(1) as usize
    }

    /// The port a network surface listens on.
    pub fn listen(&self) -> u16 {
        self.net.listen.unwrap_or(self.kind.default_listen())
    }

    /// The OSC device's port feedback goes to.
    pub fn send(&self) -> u16 {
        self.net.send.unwrap_or(OSC_SEND)
    }

    /// The MIDI input it holds while it's on, kept away from tracks.
    pub fn held_input(&self) -> Option<&str> {
        self.input.as_deref().filter(|_| !self.off)
    }
}

/// A control on a MIDI controller, channels counted from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case", tag = "type")]
pub enum SurfaceControl {
    Cc { channel: u8, number: u8 },
    Note { channel: u8, note: u8 },
    PitchBend { channel: u8 },
    /// Channel pressure (aftertouch).
    Pressure { channel: u8 },
}

impl SurfaceControl {
    /// The control a message moves and its raw value: to 16383 for pitch bend, else to 127.
    /// A note off is the note at 0.
    pub fn read(m: &[u8]) -> Option<(SurfaceControl, u16)> {
        let (&status, rest) = m.split_first()?;
        let channel = status & 0x0F;
        let a = rest.first().map_or(0, |b| b & 0x7F);
        let b = rest.get(1).map_or(0, |b| b & 0x7F);
        let two = rest.len() >= 2;
        Some(match status & 0xF0 {
            0xB0 if two && a < 120 => (SurfaceControl::Cc { channel, number: a }, b as u16),
            0x90 if two => (SurfaceControl::Note { channel, note: a }, b as u16),
            0x80 if two => (SurfaceControl::Note { channel, note: a }, 0),
            0xE0 if two => (SurfaceControl::PitchBend { channel }, (b as u16) << 7 | a as u16),
            0xD0 if !rest.is_empty() => (SurfaceControl::Pressure { channel }, a as u16),
            _ => return None,
        })
    }

    /// Its highest raw value.
    pub fn max(self) -> u16 {
        match self {
            SurfaceControl::PitchBend { .. } => 16383,
            _ => 127,
        }
    }

    /// The message that puts it at a raw value, to light a button or move a motor fader.
    pub fn message(self, value: u16) -> [u8; 3] {
        let v = value.min(self.max());
        match self {
            SurfaceControl::Cc { channel, number } => [0xB0 | (channel & 0x0F), number & 0x7F, v as u8],
            SurfaceControl::Note { channel, note } => [0x90 | (channel & 0x0F), note & 0x7F, v as u8],
            SurfaceControl::PitchBend { channel } => [0xE0 | (channel & 0x0F), (v & 0x7F) as u8, (v >> 7) as u8],
            SurfaceControl::Pressure { channel } => [0xD0 | (channel & 0x0F), v as u8, 0],
        }
    }

    /// How many bytes its message takes.
    pub fn message_len(self) -> usize {
        match self {
            SurfaceControl::Pressure { .. } => 2,
            _ => 3,
        }
    }

    /// As people say it: "CC 7 (ch 1)", "Note 36 (ch 10)".
    pub fn label(self) -> String {
        match self {
            SurfaceControl::Cc { channel, number } => format!("CC {number} (ch {})", channel + 1),
            SurfaceControl::Note { channel, note } => format!("Note {note} (ch {})", channel + 1),
            SurfaceControl::PitchBend { channel } => format!("Pitch bend (ch {})", channel + 1),
            SurfaceControl::Pressure { channel } => format!("Channel pressure (ch {})", channel + 1),
        }
    }
}

/// How a control's values move what it's mapped to, as REAPER's MIDI CC modes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ControlMode {
    /// The value is where it goes.
    #[default]
    Absolute,
    /// An endless encoder: 1 is a step up and 127 a step down (two's complement).
    Relative,
    /// An endless encoder centered on 64: 65 is a step up and 63 a step down.
    RelativeOffset,
    /// An endless encoder with a sign bit: 1 is a step up and 65 a step down.
    RelativeSigned,
}

impl ControlMode {
    pub const ALL: [ControlMode; 4] = [ControlMode::Absolute, ControlMode::Relative, ControlMode::RelativeOffset, ControlMode::RelativeSigned];

    pub fn key(self) -> &'static str {
        match self {
            ControlMode::Absolute => "absolute",
            ControlMode::Relative => "relative",
            ControlMode::RelativeOffset => "relative-offset",
            ControlMode::RelativeSigned => "relative-signed",
        }
    }

    pub fn parse(key: &str) -> Option<ControlMode> {
        Self::ALL.into_iter().find(|m| m.key() == key)
    }

    pub fn label(self) -> &'static str {
        match self {
            ControlMode::Absolute => "Absolute",
            ControlMode::Relative => "Relative 1 (127 = -1, 1 = +1)",
            ControlMode::RelativeOffset => "Relative 2 (63 = -1, 65 = +1)",
            ControlMode::RelativeSigned => "Relative 3 (65 = -1, 1 = +1)",
        }
    }

    /// How many steps a relative value moves, signed; 0 for absolute.
    pub fn steps(self, v: u16) -> i32 {
        let v = (v & 0x7F) as i32;
        match self {
            ControlMode::Absolute => 0,
            ControlMode::Relative => {
                if v < 64 {
                    v
                } else {
                    v - 128
                }
            }
            ControlMode::RelativeOffset => v - 64,
            ControlMode::RelativeSigned => {
                if v & 0x40 != 0 {
                    -(v & 0x3F)
                } else {
                    v
                }
            }
        }
    }
}

/// What a mapped control does. Slots count from 0 in the surface's bank of tracks; no slot is
/// the selected track.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case", tag = "to")]
pub enum ControlTarget {
    Volume {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        slot: Option<u16>,
    },
    Pan {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        slot: Option<u16>,
    },
    Mute {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        slot: Option<u16>,
    },
    Solo {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        slot: Option<u16>,
    },
    Arm {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        slot: Option<u16>,
    },
    /// Select the slot's track alone.
    Select { slot: u16 },
    MasterVolume,
    /// A parameter of the selected track's focused effect, by its place on the page.
    Param { slot: u16 },
    /// A menu command, by its id as the command tool lists them.
    Command { id: String },
    /// Move the bank this many banks along.
    Bank { by: i8 },
    /// Select the track this many along.
    Track { by: i8 },
    /// Show the page of parameters this many along.
    Page { by: i8 },
    /// Focus the effect this many along the selected track's chain.
    Fx { by: i8 },
}

impl ControlTarget {
    /// It moves through a range rather than acting on a press.
    pub fn continuous(&self) -> bool {
        matches!(self, ControlTarget::Volume { .. } | ControlTarget::Pan { .. } | ControlTarget::MasterVolume | ControlTarget::Param { .. })
    }

    /// Its id in commands, such as "volume-0", "mute-sel", "bank--1" or "cmd:play-pause".
    pub fn key(&self) -> String {
        let slot = |s: &Option<u16>| s.map_or("sel".to_string(), |s| s.to_string());
        match self {
            ControlTarget::Volume { slot: s } => format!("volume-{}", slot(s)),
            ControlTarget::Pan { slot: s } => format!("pan-{}", slot(s)),
            ControlTarget::Mute { slot: s } => format!("mute-{}", slot(s)),
            ControlTarget::Solo { slot: s } => format!("solo-{}", slot(s)),
            ControlTarget::Arm { slot: s } => format!("arm-{}", slot(s)),
            ControlTarget::Select { slot } => format!("select-{slot}"),
            ControlTarget::MasterVolume => "master-volume".into(),
            ControlTarget::Param { slot } => format!("param-{slot}"),
            ControlTarget::Command { id } => format!("cmd:{id}"),
            ControlTarget::Bank { by } => format!("bank-{by}"),
            ControlTarget::Track { by } => format!("track-{by}"),
            ControlTarget::Page { by } => format!("page-{by}"),
            ControlTarget::Fx { by } => format!("fx-{by}"),
        }
    }

    pub fn parse(key: &str) -> Option<ControlTarget> {
        if let Some(id) = key.strip_prefix("cmd:") {
            return (!id.is_empty()).then(|| ControlTarget::Command { id: id.to_string() });
        }
        if key == "master-volume" {
            return Some(ControlTarget::MasterVolume);
        }
        let (what, n) = key.split_once('-')?;
        let slot = || if n == "sel" { Some(None) } else { n.parse().ok().map(Some) };
        let by = || n.parse::<i8>().ok().filter(|b| *b != 0);
        Some(match what {
            "volume" => ControlTarget::Volume { slot: slot()? },
            "pan" => ControlTarget::Pan { slot: slot()? },
            "mute" => ControlTarget::Mute { slot: slot()? },
            "solo" => ControlTarget::Solo { slot: slot()? },
            "arm" => ControlTarget::Arm { slot: slot()? },
            "select" => ControlTarget::Select { slot: n.parse().ok()? },
            "param" => ControlTarget::Param { slot: n.parse().ok()? },
            "bank" => ControlTarget::Bank { by: by()? },
            "track" => ControlTarget::Track { by: by()? },
            "page" => ControlTarget::Page { by: by()? },
            "fx" => ControlTarget::Fx { by: by()? },
            _ => return None,
        })
    }

    /// As the Preferences page says it, given how to name a command from its id.
    pub fn label(&self, command: impl FnOnce(&str) -> Option<String>) -> String {
        let track = |s: &Option<u16>| s.map_or("Selected track".to_string(), |s| format!("Track {}", s + 1));
        let along = |by: i8, what: &str| match by {
            1 => format!("{what}: next"),
            -1 => format!("{what}: previous"),
            n => format!("{what}: {n:+}"),
        };
        match self {
            ControlTarget::Volume { slot } => format!("{} volume", track(slot)),
            ControlTarget::Pan { slot } => format!("{} pan", track(slot)),
            ControlTarget::Mute { slot } => format!("{} mute", track(slot)),
            ControlTarget::Solo { slot } => format!("{} solo", track(slot)),
            ControlTarget::Arm { slot } => format!("{} record arm", track(slot)),
            ControlTarget::Select { slot } => format!("Select track {}", slot + 1),
            ControlTarget::MasterVolume => "Master volume".into(),
            ControlTarget::Param { slot } => format!("Effect parameter {}", slot + 1),
            ControlTarget::Command { id } => command(id).unwrap_or_else(|| id.clone()),
            ControlTarget::Bank { by } => along(*by, "Bank"),
            ControlTarget::Track { by } => along(*by, "Track"),
            ControlTarget::Page { by } => along(*by, "Parameter page"),
            ControlTarget::Fx { by } => along(*by, "Effect"),
        }
    }
}

/// A control mapped to what it does.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Mapping {
    pub control: SurfaceControl,
    pub target: ControlTarget,
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub mode: ControlMode,
    /// Send its value back to the controller, for motor faders, LED rings and lit buttons.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub feedback: bool,
}

impl Mapping {
    pub fn new(control: SurfaceControl, target: ControlTarget) -> Self {
        Mapping { control, target, mode: ControlMode::Absolute, feedback: false }
    }
}

/// Put `map` in `maps`, in place of any mapping from its control.
pub fn mapped(maps: &mut Vec<Mapping>, map: Mapping) {
    match maps.iter_mut().find(|m| m.control == map.control) {
        Some(m) => *m = map,
        None => maps.push(map),
    }
}

/// The next unused surface id.
pub fn next_id(surfaces: &[ControlSurface]) -> u32 {
    surfaces.iter().map(|s| s.id + 1).max().unwrap_or(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surfaces_round_trip_and_know_their_ports() {
        let mut s = ControlSurface::new(next_id(&[]), SurfaceKind::KompleteKontrol);
        s.input = Some("Komplete Kontrol DAW - 1".into());
        let text = crate::yaml::to_string(&s).unwrap();
        assert!(!text.contains("follow") && !text.contains("offset"), "defaults aren't written: {text}");
        assert_eq!(serde_yaml_ng::from_str::<ControlSurface>(&text).unwrap(), s);
        assert_eq!(s.bank(), 8);
        assert_eq!(s.held_input(), Some("Komplete Kontrol DAW - 1"));
        assert_eq!(ControlSurface { off: true, ..s.clone() }.held_input(), None, "a surface turned off holds no port");
        assert_eq!(next_id(&[s]), 2);
        let kk = SurfaceKind::KompleteKontrol;
        assert!(kk.matches_port("Komplete Kontrol DAW - 1") && kk.matches_port("Native Instruments - KONTROL S61 MK3 - DAW") && kk.matches_port("MIDIIN2 (KONTROL S61 MK3)"));
        assert!(!kk.matches_port("KOMPLETE KONTROL - 1"), "the keys' own port isn't the DAW port");
        assert_eq!(SurfaceKind::parse(kk.key()), Some(kk));
    }

    #[test]
    fn mackie_and_hui_ports_are_told_apart() {
        let (mcu, ext, hui) = (SurfaceKind::MackieControl, SurfaceKind::MackieExtender, SurfaceKind::Hui);
        assert!(mcu.matches_port("X-Touch") && mcu.matches_port("MCU Pro USB v3.1") && !mcu.matches_port("X-Touch-Ext"));
        assert!(ext.matches_port("X-Touch-Ext") && ext.matches_port("MCU XT USB") && !ext.matches_port("X-Touch"));
        assert!(hui.matches_port("HUI MIDI 1") && !hui.matches_port("X-Touch"));
        assert!(mcu.links() && hui.links() && !SurfaceKind::GenericMidi.links());
        for k in SurfaceKind::ALL {
            assert_eq!(SurfaceKind::parse(k.key()), Some(k));
        }
    }

    #[test]
    fn controls_read_and_write_their_messages() {
        assert_eq!(SurfaceControl::read(&[0xB1, 7, 100]), Some((SurfaceControl::Cc { channel: 1, number: 7 }, 100)));
        assert_eq!(SurfaceControl::read(&[0x99, 36, 0x7F]), Some((SurfaceControl::Note { channel: 9, note: 36 }, 127)));
        assert_eq!(SurfaceControl::read(&[0x89, 36, 0x40]), Some((SurfaceControl::Note { channel: 9, note: 36 }, 0)), "a note off is the note at nothing");
        assert_eq!(SurfaceControl::read(&[0xE0, 0x7F, 0x7F]), Some((SurfaceControl::PitchBend { channel: 0 }, 16383)));
        assert_eq!(SurfaceControl::read(&[0xB0, 121, 0]), None, "channel mode messages aren't controls");
        assert_eq!(SurfaceControl::read(&[0xF0, 0x7E, 0xF7]), None);
        let pb = SurfaceControl::PitchBend { channel: 2 };
        assert_eq!(pb.message(8192), [0xE2, 0, 64]);
        assert_eq!(SurfaceControl::Cc { channel: 0, number: 1 }.message(300), [0xB0, 1, 127], "values keep to the control's range");
        assert_eq!([1, 127, 65, 63].map(|v| ControlMode::Relative.steps(v)), [1, -1, -63, 63]);
        assert_eq!([65, 63].map(|v| ControlMode::RelativeOffset.steps(v)), [1, -1]);
        assert_eq!([1, 65, 70].map(|v| ControlMode::RelativeSigned.steps(v)), [1, -1, -6]);
    }

    #[test]
    fn targets_have_keys_that_parse_back_and_mappings_round_trip() {
        let targets = [
            ControlTarget::Volume { slot: Some(0) },
            ControlTarget::Pan { slot: None },
            ControlTarget::Mute { slot: Some(7) },
            ControlTarget::Select { slot: 2 },
            ControlTarget::MasterVolume,
            ControlTarget::Param { slot: 3 },
            ControlTarget::Command { id: "play-pause".into() },
            ControlTarget::Bank { by: -1 },
            ControlTarget::Fx { by: 1 },
        ];
        for t in &targets {
            assert_eq!(ControlTarget::parse(&t.key()).as_ref(), Some(t), "{}", t.key());
        }
        assert_eq!(ControlTarget::parse("bank-0"), None);
        assert_eq!(ControlTarget::Bank { by: -1 }.label(|_| None), "Bank: previous");
        assert_eq!(ControlTarget::Volume { slot: None }.label(|_| None), "Selected track volume");
        let mut s = ControlSurface::new(1, SurfaceKind::GenericMidi);
        let cc = SurfaceControl::Cc { channel: 0, number: 7 };
        mapped(&mut s.mappings, Mapping::new(cc, ControlTarget::Volume { slot: Some(0) }));
        mapped(&mut s.mappings, Mapping { mode: ControlMode::Relative, feedback: true, ..Mapping::new(cc, ControlTarget::Pan { slot: Some(0) }) });
        assert_eq!(s.mappings.len(), 1, "a control has one mapping");
        let text = crate::yaml::to_string(&s).unwrap();
        assert_eq!(serde_yaml_ng::from_str::<ControlSurface>(&text).unwrap(), s);
        assert_eq!(s.bank(), 8, "a generic controller's bank is eight unless set");
    }

    #[test]
    fn network_surfaces_keep_their_ports() {
        let mut s = ControlSurface::new(1, SurfaceKind::Osc);
        assert_eq!((s.listen(), s.send(), s.kind.network()), (8000, OSC_SEND, true));
        assert!(!crate::yaml::to_string(&s).unwrap().contains("net"), "a default net isn't written");
        s.net = NetSurface { listen: Some(9001), host: Some("10.0.0.2".into()), pattern: Some("Mine".into()), ..Default::default() };
        let text = crate::yaml::to_string(&s).unwrap();
        assert_eq!(serde_yaml_ng::from_str::<ControlSurface>(&text).unwrap(), s);
        assert_eq!(ControlSurface::new(2, SurfaceKind::Web).listen(), 8080);
        assert_eq!(SurfaceKind::parse("web"), Some(SurfaceKind::Web));
    }
}
