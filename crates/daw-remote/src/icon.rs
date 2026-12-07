//! The transport's icons, copied from `daw-ui`'s kit: SVG path data in a 24 point box.

use rune::{Color, El, LineCap, Shape, canvas};

#[derive(Clone, Copy)]
pub struct Icon {
    paths: &'static [&'static str],
    filled: bool,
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

pub const TO_START: Icon = line(&["M6 5v14", "M18 6l-8 6 8 6z"]);
pub const STOP: Icon = solid(&["M7.5 5h9a2.5 2.5 0 0 1 2.5 2.5v9a2.5 2.5 0 0 1-2.5 2.5h-9A2.5 2.5 0 0 1 5 16.5v-9A2.5 2.5 0 0 1 7.5 5z"]);
pub const PLAY: Icon = solid(&["M8 5l11 7-11 7z"]);
pub const PAUSE: Icon = solid(&[
    "M7.5 5h1a1.5 1.5 0 0 1 1.5 1.5v11A1.5 1.5 0 0 1 8.5 19h-1A1.5 1.5 0 0 1 6 17.5v-11A1.5 1.5 0 0 1 7.5 5z",
    "M15.5 5h1a1.5 1.5 0 0 1 1.5 1.5v11a1.5 1.5 0 0 1-1.5 1.5h-1a1.5 1.5 0 0 1-1.5-1.5v-11A1.5 1.5 0 0 1 15.5 5z",
]);
pub const RECORD: Icon = solid(&["M12 5a7 7 0 1 1 0 14a7 7 0 1 1 0-14z"]);
pub const LOOP: Icon = line(&["M17 2l4 4-4 4", "M3 11V9a3 3 0 0 1 3-3h15", "M7 22l-4-4 4-4", "M21 13v2a3 3 0 0 1-3 3H3"]);
pub const LEFT: Icon = line(&["M15 6l-6 6 6 6"]);
pub const RIGHT: Icon = line(&["M9 6l6 6-6 6"]);
