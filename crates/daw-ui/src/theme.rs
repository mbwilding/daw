use daw_core::Rgb;
use rune_ui::{Color, Shadow, TextStyle};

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
pub const VIOLET: Color = hex(0xB07CFF);
pub const ORANGE: Color = hex(0xFF8A4C);
pub const MENU: Color = hex(0xAEB6C6);
pub const SUBTLE: Color = hex(0x4A5263);
pub const STRIP: Color = hex(0x12161E);
pub const STRIP_MASTER: Color = hex(0x1A1F2A);
pub const KNOB: Color = hex(0x1C2029);
pub const THUMB_TOP: Color = hex(0x3A4150);
pub const SHADOW: Color = Color { r: 0.0, g: 0.0, b: 0.0, a: 0.4 };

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
pub const SUB: TextStyle = TextStyle::new(10.0, 500.0);
pub const SCALE: TextStyle = TextStyle::new(8.0, 500.0).mono();
pub const READOUT: TextStyle = TextStyle::new(12.0, 640.0).mono().features("'tnum' 1");

pub fn glow(color: Color, blur: f32, alpha: f32) -> Shadow {
    Shadow { blur, color: color.alpha(alpha), ..Shadow::default() }
}

pub const fn rgb(c: Rgb) -> Color {
    hex(c.0)
}
