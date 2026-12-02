use rune_ui::{Color, El, LineCap, Shadow, Shape, TextStyle, canvas, el, text};

pub const fn decode(c: f32) -> f32 {
    if c <= 0.04045 {
        return c / 12.92;
    }
    let x = (c + 0.055) / 1.055;
    let mut y = 1.0f32;
    let mut i = 0;
    while i < 40 {
        let y4 = y * y * y * y;
        y -= (y4 * y - x) / (5.0 * y4);
        i += 1;
    }
    x * x * y * y
}

pub const fn hex(v: u32) -> Color {
    Color {
        r: decode(((v >> 16) & 255) as f32 / 255.0),
        g: decode(((v >> 8) & 255) as f32 / 255.0),
        b: decode((v & 255) as f32 / 255.0),
        a: 1.0,
    }
}

pub const fn white(a: f32) -> Color {
    Color { r: 1.0, g: 1.0, b: 1.0, a }
}

pub const BG: Color = hex(0x090B10);
pub const PANEL: Color = hex(0x10131A);
pub const SIDE: Color = hex(0x0D1016);
pub const WELL: Color = hex(0x05070B);
pub const INK: Color = hex(0x0B0D12);
pub const TEXT: Color = hex(0xE8EAF0);
pub const TEXT_2: Color = hex(0xC9D0DC);
pub const DIM: Color = hex(0x9AA3B5);
pub const FAINT: Color = hex(0x8C95A8);
pub const GHOST: Color = hex(0x6B7385);
pub const CYAN: Color = hex(0x3DD8FF);
pub const CYAN_TEXT: Color = hex(0x7FE3FF);
pub const AMBER: Color = hex(0xFFC23D);
pub const AMBER_TEXT: Color = hex(0xFFD37A);
pub const MUTE: Color = hex(0xFFB547);
pub const REC: Color = hex(0xFF4D5E);
pub const TEAL: Color = hex(0x2FD6B4);

pub const LABEL: TextStyle = TextStyle::new(10.5, 650.0).tracking(0.9);
pub const BODY: TextStyle = TextStyle::new(13.0, 450.0);
pub const NAME: TextStyle = TextStyle::new(13.0, 640.0);
pub const SMALL: TextStyle = TextStyle::new(11.5, 500.0);
pub const TINY: TextStyle = TextStyle::new(10.0, 620.0);
pub const MONO: TextStyle = TextStyle::new(10.5, 520.0).mono().features("'tnum' 1");
pub const MONO_MID: TextStyle = TextStyle::new(15.0, 620.0).mono().features("'tnum' 1");
pub const MONO_BIG: TextStyle = TextStyle::new(20.0, 640.0).mono().features("'tnum' 1");
pub const MONO_HUGE: TextStyle = TextStyle::new(34.0, 640.0).mono().features("'tnum' 1");
pub const TITLE: TextStyle = TextStyle::new(17.0, 720.0).tracking(-0.3);

pub fn glow(color: Color, blur: f32, alpha: f32) -> Shadow {
    Shadow { blur, color: color.alpha(alpha), ..Shadow::default() }
}

pub fn label(s: &str) -> El {
    text(s.to_uppercase()).font(LABEL).color(FAINT)
}

pub fn hairline() -> El {
    el().w_full().h(1.0).fill(white(0.06))
}

pub fn icon(paths: &[&str], size: f32, color: Color) -> El {
    let mut shape = Shape::new();
    for d in paths {
        shape = shape.stroke_svg(d, 2.0, LineCap::Round, color);
    }
    canvas(shape.view_box(24.0, 24.0)).size(size, size)
}

pub fn icon_fill(paths: &[&str], size: f32, color: Color) -> El {
    let mut shape = Shape::new();
    for d in paths {
        shape = shape.fill_svg(d, color);
    }
    canvas(shape.view_box(24.0, 24.0)).size(size, size)
}

pub mod paths {
    pub const TO_START: [&str; 2] = ["M6 5v14", "M18 6l-8 6 8 6z"];
    pub const STOP: [&str; 1] = ["M7.5 5h9a2.5 2.5 0 0 1 2.5 2.5v9a2.5 2.5 0 0 1-2.5 2.5h-9A2.5 2.5 0 0 1 5 16.5v-9A2.5 2.5 0 0 1 7.5 5z"];
    pub const PLAY: [&str; 1] = ["M8 5l11 7-11 7z"];
    pub const PAUSE: [&str; 2] = ["M7.5 5h1a1.5 1.5 0 0 1 1.5 1.5v11A1.5 1.5 0 0 1 8.5 19h-1A1.5 1.5 0 0 1 6 17.5v-11A1.5 1.5 0 0 1 7.5 5z", "M15.5 5h1a1.5 1.5 0 0 1 1.5 1.5v11a1.5 1.5 0 0 1-1.5 1.5h-1a1.5 1.5 0 0 1-1.5-1.5v-11A1.5 1.5 0 0 1 15.5 5z"];
    pub const RECORD: [&str; 1] = ["M12 5a7 7 0 1 1 0 14a7 7 0 1 1 0-14z"];
    pub const LOOP: [&str; 4] = ["M17 2l4 4-4 4", "M3 11V9a3 3 0 0 1 3-3h15", "M7 22l-4-4 4-4", "M21 13v2a3 3 0 0 1-3 3H3"];
    pub const SEARCH: [&str; 2] = ["M11 4a7 7 0 1 1 0 14a7 7 0 1 1 0-14z", "M20 20l-3.5-3.5"];
    pub const FOLDER: [&str; 1] = ["M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"];
    pub const PLUS: [&str; 2] = ["M12 5v14", "M5 12h14"];
    pub const LINES: [&str; 3] = ["M4 7h16", "M4 12h10", "M4 17h6"];
    pub const CHEVRON: [&str; 1] = ["M6 9l6 6 6-6"];
    pub const ENVELOPE: [&str; 1] = ["M3 17l5-6 4 3 5-7 4 4"];
}
