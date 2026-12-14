use rune_ui::{Color, El, LineCap, Shape, canvas};

/// An icon drawn from SVG path data in a 24 point box.
#[derive(Clone, Copy)]
pub struct Icon {
    pub paths: &'static [&'static str],
    pub filled: bool,
}

impl Icon {
    pub fn el(self, size: f32, color: Color) -> El {
        let mut shape = Shape::new();
        for d in self.paths {
            shape = if self.filled { shape.fill_svg(d, color) } else { shape.stroke_svg(d, 2.0, LineCap::Round, color) };
        }
        canvas(shape.view_box(24.0, 24.0)).size(size, size)
    }
}

const fn line(paths: &'static [&'static str]) -> Icon {
    Icon { paths, filled: false }
}

const fn solid(paths: &'static [&'static str]) -> Icon {
    Icon { paths, filled: true }
}

pub const WARNING: Icon = line(&["M10.3 4a2 2 0 0 1 3.4 0l8.1 14a2 2 0 0 1-1.7 3H3.9a2 2 0 0 1-1.7-3z", "M12 9v5", "M12 17h.01"]);
pub const TO_START: Icon = line(&["M6 5v14", "M18 6l-8 6 8 6z"]);
pub const STOP: Icon = solid(&["M7.5 5h9a2.5 2.5 0 0 1 2.5 2.5v9a2.5 2.5 0 0 1-2.5 2.5h-9A2.5 2.5 0 0 1 5 16.5v-9A2.5 2.5 0 0 1 7.5 5z"]);
pub const PLAY: Icon = solid(&["M8 5l11 7-11 7z"]);
pub const PAUSE: Icon = solid(&[
    "M7.5 5h1a1.5 1.5 0 0 1 1.5 1.5v11A1.5 1.5 0 0 1 8.5 19h-1A1.5 1.5 0 0 1 6 17.5v-11A1.5 1.5 0 0 1 7.5 5z",
    "M15.5 5h1a1.5 1.5 0 0 1 1.5 1.5v11a1.5 1.5 0 0 1-1.5 1.5h-1a1.5 1.5 0 0 1-1.5-1.5v-11A1.5 1.5 0 0 1 15.5 5z",
]);
pub const RECORD: Icon = solid(&["M12 5a7 7 0 1 1 0 14a7 7 0 1 1 0-14z"]);
pub const LOOP: Icon = line(&["M17 2l4 4-4 4", "M3 11V9a3 3 0 0 1 3-3h15", "M7 22l-4-4 4-4", "M21 13v2a3 3 0 0 1-3 3H3"]);
pub const METRONOME: Icon = line(&["M9 3h6l3.5 18h-13z", "M12 15l5-8", "M7 16h10"]);
pub const SEARCH: Icon = line(&["M11 4a7 7 0 1 1 0 14a7 7 0 1 1 0-14z", "M20 20l-3.5-3.5"]);
pub const IMAGE: Icon = line(&["M4 5h16v14H4z", "M4 16l5-5 4 4 2-2 5 5", "M15 9h.01"]);
pub const DRIVE: Icon = line(&["M3 14h18v5a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1z", "M3 14l2.5-8a1 1 0 0 1 1-1h11a1 1 0 0 1 1 1l2.5 8", "M17 17h.01"]);
pub const FOLDER: Icon = line(&["M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"]);
pub const FILE: Icon = line(&["M6 3h8l4 4v14H6z", "M14 3v4h4", "M9 15v-3", "M12 17v-7", "M15 15v-2"]);
pub const CLOSE: Icon = line(&["M6 6l12 12", "M18 6L6 18"]);
pub const POWER: Icon = line(&["M12 3v9", "M6.3 7a8 8 0 1 0 11.4 0"]);
pub const PLUS: Icon = line(&["M12 5v14", "M5 12h14"]);
pub const MENU: Icon = line(&["M4 7h16", "M4 12h16", "M4 17h16"]);
pub const GRID: Icon = line(&["M5 4h5a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1z", "M14 4h5a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1h-5a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1z", "M5 13h5a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1v-5a1 1 0 0 1 1-1z", "M14 13h5a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1h-5a1 1 0 0 1-1-1v-5a1 1 0 0 1 1-1z"]);
pub const LINES: Icon = line(&["M4 7h16", "M4 12h10", "M4 17h6"]);
pub const CHEVRON_DOWN: Icon = line(&["M6 9l6 6 6-6"]);
pub const CHEVRON_RIGHT: Icon = line(&["M9 6l6 6-6 6"]);
pub const UP: Icon = line(&["M12 19V5", "M6 11l6-6 6 6"]);
pub const ENVELOPE: Icon = line(&["M3 17l5-6 4 3 5-7 4 4"]);
pub const PLUG: Icon = line(&["M9 3v5", "M15 3v5", "M6 8h12v3a6 6 0 0 1-12 0z", "M12 17v4"]);
pub const ROUTE: Icon = line(&["M5 6a2 2 0 1 0 0.01 0", "M19 18a2 2 0 1 0 0.01 0", "M7 6h5a3 3 0 0 1 3 3v6a3 3 0 0 0 3 3"]);
pub const PIANO: Icon = line(&["M4 5h16v14H4z", "M9 5v9", "M15 5v9", "M12 14v5", "M7 14h4", "M13 14h4"]);
pub const SIDEBAR: Icon = line(&["M4 5h16v14H4z", "M9 5v14"]);
pub const PARALLEL: Icon = line(&["M2 12h3q2 0 2-2V7q0-2 2-2h6q2 0 2 2v3q0 2 2 2h3", "M5 12q2 0 2 2v3q0 2 2 2h6q2 0 2-2v-3q0-2 2-2"]);
pub const SIDEBAR_RIGHT: Icon = line(&["M4 5h16v14H4z", "M15 5v14"]);
pub const FULL_SCREEN: Icon = line(&["M4 9V4h5", "M20 9V4h-5", "M4 15v5h5", "M20 15v5h-5"]);
pub const EXIT_FULL_SCREEN: Icon = line(&["M9 4v5H4", "M15 4v5h5", "M9 20v-5H4", "M15 20v-5h5"]);
pub const POP_OUT: Icon = line(&["M14 4h6v6", "M20 4l-8 8", "M18 14v5H5V6h5"]);
pub const DOCK: Icon = line(&["M4 5h16v14H4z", "M4 14h16", "M12 4v7", "M9 8l3 3 3-3"]);
pub const PANEL_BOTTOM: Icon = line(&["M4 5h16v14H4z", "M4 14h16"]);
pub const RIPPLE_ONE: Icon = line(&["M3 9h5v6H3z", "M15 9h6v6h-6z", "M13 12H9", "M10.5 10l-1.5 2 1.5 2"]);
pub const RIPPLE_ALL: Icon = line(&["M3 4h5v6H3z", "M15 4h6v6h-6z", "M3 14h5v6H3z", "M15 14h6v6h-6z", "M13 7H9", "M13 17H9"]);
pub const WAVE: Icon = line(&["M3 12h2", "M7 8v8", "M11 5v14", "M15 9v6", "M19 11v2"]);
