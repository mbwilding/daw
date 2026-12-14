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

// SVG sources in daw-gui/icons. Colors are supplied by the control at draw time.
include!(concat!(env!("OUT_DIR"), "/icons.rs"));
