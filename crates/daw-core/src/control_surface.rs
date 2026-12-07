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
    /// REAPER's OSC (Open Sound Control): messages over UDP to and from an app such as
    /// TouchOSC, which addresses do what set by a pattern file.
    Osc,
    /// REAPER's web browser interface: a page a browser opens to drive the transport, the
    /// mixer, markers and actions, from this machine or the network.
    Web,
}

impl SurfaceKind {
    pub const ALL: [SurfaceKind; 3] = [SurfaceKind::KompleteKontrol, SurfaceKind::Osc, SurfaceKind::Web];

    pub fn label(self) -> &'static str {
        match self {
            SurfaceKind::KompleteKontrol => "Komplete Kontrol S MK2 / A / M",
            SurfaceKind::Osc => "OSC (Open Sound Control)",
            SurfaceKind::Web => "Web browser interface",
        }
    }

    /// Its id in commands, as its serde name with dashes.
    pub fn key(self) -> &'static str {
        match self {
            SurfaceKind::KompleteKontrol => "komplete-kontrol",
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
            SurfaceKind::KompleteKontrol => Some(8),
            SurfaceKind::Osc => None,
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
            SurfaceKind::Osc | SurfaceKind::Web => false,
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
    /// How a network surface is reached.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub net: NetSurface,
}

impl ControlSurface {
    pub fn new(id: u32, kind: SurfaceKind) -> Self {
        Self { id, kind, input: None, output: None, follow: true, offset: 0, size: None, tracks: SurfaceTracks::All, off: false, net: NetSurface::default() }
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
