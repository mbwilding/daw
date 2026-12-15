//! Where the app's panels are: the docked panel, the panels in windows of their own
//! and where those windows sit, saved as named layouts as Reaper's screensets are.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A panel that docks under the arrange view or has a window of its own.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Panel {
    #[default]
    Mixer,
    Midi,
    Fx,
    Analyzer,
    /// The picture of the video at the playhead.
    Video,
    /// Controls that scripts lay out.
    Scripts,
    /// Where the audio thread's time goes, and the latency each track and plugin adds.
    Performance,
    /// The log and engine numbers. Only debug builds show its tab.
    Console,
    /// Track groups: making, naming, coloring and who's in them.
    Groups,
    /// Every track's sends and outputs as a grid.
    #[serde(alias = "routing")]
    Matrix,
    /// The code editor for JS effects. Its tab shows while a file is open in it.
    Code,
    Media,
}

impl Panel {
    /// Whether its tab is always in the dock, rather than only once opened.
    pub fn core(self) -> bool {
        matches!(self, Panel::Mixer | Panel::Midi | Panel::Fx | Panel::Analyzer)
    }

    pub const ALL: [Panel; 12] = [Panel::Mixer, Panel::Midi, Panel::Fx, Panel::Analyzer, Panel::Video, Panel::Scripts, Panel::Performance, Panel::Groups, Panel::Matrix, Panel::Code, Panel::Console, Panel::Media];

    pub fn name(self) -> &'static str {
        match self {
            Panel::Mixer => "Mixer",
            Panel::Midi => "MIDI Editor",
            Panel::Fx => "FX Chain",
            Panel::Analyzer => "Analyzer",
            Panel::Video => "Video",
            Panel::Scripts => "Scripts",
            Panel::Performance => "Performance",
            Panel::Console => "Console",
            Panel::Groups => "Groups",
            Panel::Matrix => "Routing Matrix",
            Panel::Code => "Code",
            Panel::Media => "Media",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Panel::Mixer => "mixer",
            Panel::Midi => "midi",
            Panel::Fx => "fx",
            Panel::Analyzer => "analyzer",
            Panel::Video => "video",
            Panel::Scripts => "scripts",
            Panel::Performance => "performance",
            Panel::Console => "console",
            Panel::Groups => "groups",
            Panel::Matrix => "matrix",
            Panel::Code => "code",
            Panel::Media => "media",
        }
    }

    pub fn parse(id: &str) -> Option<Panel> {
        Panel::ALL.into_iter().find(|p| p.id() == id)
    }

    /// The size its window opens at the first time, in points.
    pub fn window_size(self) -> (f32, f32) {
        match self {
            Panel::Mixer => (1280.0, 760.0),
            Panel::Midi => (1100.0, 560.0),
            Panel::Fx => (1100.0, 520.0),
            Panel::Analyzer => (980.0, 420.0),
            Panel::Video => (960.0, 580.0),
            Panel::Scripts => (520.0, 480.0),
            Panel::Performance => (980.0, 560.0),
            Panel::Console => (1100.0, 460.0),
            Panel::Groups => (900.0, 480.0),
            Panel::Matrix => (980.0, 560.0),
            Panel::Code => (1000.0, 680.0),
            Panel::Media => (460.0, 680.0),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Edge { Left, Right, Bottom }

impl Edge {
    pub const ALL: [Edge; 3] = [Edge::Left, Edge::Right, Edge::Bottom];

    pub fn id(self) -> &'static str {
        match self { Self::Left => "left", Self::Right => "right", Self::Bottom => "bottom" }
    }

    pub fn name(self) -> &'static str {
        match self { Self::Left => "Left", Self::Right => "Right", Self::Bottom => "Bottom" }
    }

    pub fn parse(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|edge| edge.id() == id)
    }
}

/// A panel has one home. Floating it temporarily leaves its home intact.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Docking {
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub closed: std::collections::BTreeSet<Panel>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub placements: BTreeMap<Panel, Edge>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub active: BTreeMap<Edge, Panel>,
}

impl Docking {
    pub fn is_empty(&self) -> bool {
        self.placements.is_empty() && self.active.is_empty() && self.closed.is_empty()
    }

    pub fn home(&self, panel: Panel) -> Option<Edge> {
        self.placements.get(&panel).copied().or(match panel {
            Panel::Media => Some(Edge::Left),
            Panel::Performance => Some(Edge::Right),
            Panel::Mixer => Some(Edge::Bottom),
            _ => None,
        })
    }
}

/// A display's top left and size in physical pixels.
pub type Rect = ((i32, i32), (u32, u32));

/// A window's frame on the desktop in physical pixels: the frame's top left and the content's
/// size, as the window had it when not maximized.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Frame {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub maximized: bool,
}

impl Frame {
    /// Whether enough of it is on one of `displays` (each a top left and size) to grab.
    pub fn visible_on(&self, displays: &[Rect]) -> bool {
        displays.iter().any(|&((dx, dy), (dw, dh))| {
            let (l, t) = (self.x.max(dx), self.y.max(dy));
            let (r, b) = ((self.x + self.w as i32).min(dx + dw as i32), (self.y + 40).min(dy + dh as i32));
            r - l >= 80 && b - t >= 20
        })
    }
}

/// How wide the browser is until it's dragged wider or narrower, and how narrow it goes. The
/// window, not a constant, sets how wide the browser and how tall the bottom panel can be.
pub const BROWSER_W: f32 = 288.0;
pub const BROWSER_MIN: f32 = 264.0;
pub const DOCK_MIN: f32 = 160.0;
/// How tall the bottom panel is until it's dragged, whichever tab shows.
pub const DOCK_H: f32 = 440.0;

/// Panel sizes dragged away from their defaults.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Sizes {
    /// Preferred width of the arranger's track headers, independent of the media dock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_headers: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser: Option<f32>,
    /// Preferred Performance sidebar width in logical pixels. None fits the window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub performance: Option<f32>,
    /// Width of the FX routing pane in logical pixels. None fits the current chain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fx_chain: Option<f32>,
    /// The bottom panel's height, for tabs without one of their own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dock: Option<f32>,
    /// Keep saved individual heights available while the shared height is active.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub per_tab: bool,
    /// Each tab's own height, once it's been dragged.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub docks: BTreeMap<Panel, f32>,
}

impl Sizes {
    pub fn is_empty(&self) -> bool {
        !self.per_tab && self.track_headers.is_none() && self.performance.is_none() && self.fx_chain.is_none() && self.browser.is_none() && self.dock.is_none() && self.docks.is_empty()
    }

    pub fn browser(&self) -> f32 {
        self.browser.map_or(BROWSER_W, |w| w.max(BROWSER_MIN))
    }

    pub fn dock(&self) -> f32 {
        self.dock.map_or(DOCK_H, |h| h.max(DOCK_MIN))
    }

    /// How tall the bottom panel is while it shows `p`.
    pub fn dock_for(&self, p: Panel) -> f32 {
        self.saved_height(p).unwrap_or(DOCK_H).max(DOCK_MIN)
    }

    pub fn saved_height(&self, p: Panel) -> Option<f32> {
        if self.per_tab { self.docks.get(&p).copied().or(self.dock) }
        else { self.dock.or_else(|| self.docks.get(&Panel::Mixer).copied()) }
    }

    pub fn resize_dock(&mut self, p: Panel, height: f32) {
        if self.per_tab { self.docks.insert(p, height); }
        else { self.dock = Some(height); }
    }
}

/// How the app's panels are arranged.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Layout {
    pub name: String,
    #[serde(default, skip_serializing_if = "Docking::is_empty")]
    pub docking: Docking,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panels_in_windows: Option<bool>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_performance: bool,
    /// The panel under the arrange view.
    #[serde(default)]
    pub dock: Panel,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_dock: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_browser: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_toolbar: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub show_tempo: bool,
    /// Panels in windows of their own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub floating: Vec<Panel>,
    /// Where each panel's window sits.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub frames: BTreeMap<Panel, Frame>,
    /// Where the main window sits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main: Option<Frame>,
    #[serde(default, skip_serializing_if = "Sizes::is_empty")]
    pub sizes: Sizes,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panels_round_trip_by_id() {
        for p in Panel::ALL {
            assert_eq!(Panel::parse(p.id()), Some(p));
        }
    }

    #[test]
    fn a_frame_on_a_screen_that_went_away_is_not_visible() {
        let one = [((0, 0), (1920, 1080))];
        let two = [((0, 0), (1920, 1080)), ((1920, 0), (2560, 1440))];
        let f = Frame { x: 2200, y: 100, w: 1200, h: 700, maximized: false };
        assert!(f.visible_on(&two));
        assert!(!f.visible_on(&one));
        assert!(!Frame { x: 1880, ..f }.visible_on(&one));
        assert!(Frame { x: 1700, ..f }.visible_on(&one));
    }

    #[test]
    fn layouts_save_with_panels_as_names() {
        let mut l = Layout { name: "Mix".into(), floating: vec![Panel::Mixer], ..Layout::default() };
        l.sizes.performance = Some(464.);
        assert!(!l.sizes.is_empty());
        l.sizes.fx_chain = Some(215.);
        assert!(!l.sizes.is_empty());
        l.frames.insert(Panel::Mixer, Frame { x: 1920, y: 0, w: 1280, h: 760, maximized: true });
        let json = serde_json::to_string(&l).unwrap();
        assert!(json.contains("\"mixer\":{"), "{json}");
        assert_eq!(serde_json::from_str::<Layout>(&json).unwrap(), l);
    }
}
