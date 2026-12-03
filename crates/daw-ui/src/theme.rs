use daw_core::Rgb;
use rune_ui::{Color, Shadow, TextStyle};
use std::sync::atomic::{AtomicBool, Ordering};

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

static LIGHT: AtomicBool = AtomicBool::new(false);

/// Draw with the light palette from now on, or the dark one.
pub fn set_light(on: bool) {
    LIGHT.store(on, Ordering::Relaxed);
}

pub fn is_light() -> bool {
    LIGHT.load(Ordering::Relaxed)
}

/// The colour that lifts or presses things against the background: white over the dark
/// palette, black over the light one, at `a`.
pub fn fg(a: f32) -> Color {
    if is_light() { Color { r: 0.0, g: 0.0, b: 0.0, a } } else { white(a) }
}

macro_rules! tokens {
    ($($name:ident = $dark:expr, $light:expr;)*) => {
        $(
            #[allow(non_snake_case)]
            #[inline]
            pub fn $name() -> Color {
                const DARK: Color = hex($dark);
                const LIGHT: Color = hex($light);
                if is_light() { LIGHT } else { DARK }
            }
        )*
    };
}

tokens! {
    BG = 0x090B10, 0xEEF0F4;
    PANEL = 0x10131A, 0xFBFBFD;
    SIDE = 0x0D1016, 0xE7EAEF;
    WELL = 0x05070B, 0xE1E5EB;
    INK = 0x0B0D12, 0x0B0D12;
    TEXT = 0xE8EAF0, 0x13161D;
    TEXT_2 = 0xC9D0DC, 0x2B313D;
    DIM = 0x9AA3B5, 0x535D6E;
    FAINT = 0x8C95A8, 0x657083;
    GHOST = 0x6B7385, 0x8B94A5;
    CYAN = 0x3DD8FF, 0x0AA5D4;
    CYAN_TEXT = 0x7FE3FF, 0x067DA6;
    AMBER = 0xFFC23D, 0xE8A200;
    AMBER_TEXT = 0xFFD37A, 0x8F6200;
    MUTE = 0xFFB547, 0xE08A00;
    REC = 0xFF4D5E, 0xE5263A;
    TEAL = 0x2FD6B4, 0x12A487;
    VIOLET = 0xB07CFF, 0x8650EE;
    ORANGE = 0xFF8A4C, 0xEE6A24;
    MENU = 0xAEB6C6, 0x3D4555;
    SUBTLE = 0x4A5263, 0xB5BCC8;
    STRIP = 0x12161E, 0xF7F8FA;
    STRIP_MASTER = 0x1A1F2A, 0xECEFF4;
    KNOB = 0x1C2029, 0xE3E7ED;
    THUMB_TOP = 0x3A4150, 0xC6CCD6;
}

#[allow(non_snake_case)]
pub fn SHADOW() -> Color {
    Color { r: 0.0, g: 0.0, b: 0.0, a: if is_light() { 0.14 } else { 0.4 } }
}

/// `rune_ui::memo`, rebuilt when the palette changes.
pub fn memo<K: std::hash::Hash + PartialEq + Clone + 'static>(key: impl Into<String>, k: K, f: impl FnOnce() -> rune_ui::El) -> rune_ui::El {
    rune_ui::memo(key, (is_light(), k), f)
}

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
