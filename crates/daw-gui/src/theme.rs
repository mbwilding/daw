use daw_core::Rgb;
use rune_ui::{Color, Shadow, TextStyle};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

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

/// The color that lifts or presses things against the background: white over the dark
/// palette, black over the light one, at `a`.
pub fn fg(a: f32) -> Color {
    if is_light() { Color { r: 0.0, g: 0.0, b: 0.0, a } } else { white(a) }
}

/// Colors from a palette file, over the built-in ones: per base (dark, light) and token, the
/// color's bits and whether it's set.
static CUSTOM: [[[AtomicU32; 5]; TOKENS.len()]; 2] = [const { [const { [const { AtomicU32::new(0) }; 5] }; TOKENS.len()] }; 2];
static CUSTOMIZED: AtomicBool = AtomicBool::new(false);
static GENERATION: AtomicU64 = AtomicU64::new(0);

fn custom(token: usize, light: bool) -> Option<Color> {
    let c = &CUSTOM[light as usize][token];
    (c[4].load(Ordering::Relaxed) != 0).then(|| Color { r: f32::from_bits(c[0].load(Ordering::Relaxed)), g: f32::from_bits(c[1].load(Ordering::Relaxed)), b: f32::from_bits(c[2].load(Ordering::Relaxed)), a: f32::from_bits(c[3].load(Ordering::Relaxed)) })
}

/// Lay `colors` (by base, token name and color) over the built-in palette, or go back to it
/// with none. Returns what couldn't be used.
pub fn customize(colors: &[(bool, String, Color)]) -> Vec<String> {
    let mut unknown = Vec::new();
    for base in &CUSTOM {
        for c in base {
            c[4].store(0, Ordering::Relaxed);
        }
    }
    for (light, name, color) in colors {
        let Some(k) = TOKENS.iter().position(|(n, ..)| n == name) else {
            unknown.push(name.clone());
            continue;
        };
        let c = &CUSTOM[*light as usize][k];
        for (slot, v) in c.iter().zip([color.r, color.g, color.b, color.a]) {
            slot.store(v.to_bits(), Ordering::Relaxed);
        }
        c[4].store(1, Ordering::Relaxed);
    }
    CUSTOMIZED.store(!colors.is_empty(), Ordering::Relaxed);
    GENERATION.fetch_add(1, Ordering::Relaxed);
    unknown
}

/// Make caches drawn with the theme draw again.
pub fn touch() {
    GENERATION.fetch_add(1, Ordering::Relaxed);
}

/// Changes each time the colors do, for caches drawn with them.
pub fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

macro_rules! tokens {
    ($($name:ident = $dark:expr, $light:expr;)*) => {
        #[allow(non_camel_case_types, clippy::upper_case_acronyms)]
        enum Token { $($name),* }

        /// Every color token with its built-in dark and light values, as 0xRRGGBB.
        pub const TOKENS: &[(&str, u32, u32)] = &[$((stringify!($name), $dark, $light)),*];

        $(
            #[allow(non_snake_case)]
            #[inline]
            pub fn $name() -> Color {
                const DARK: Color = hex($dark);
                const LIGHT: Color = hex($light);
                let light = is_light();
                if CUSTOMIZED.load(Ordering::Relaxed)
                    && let Some(c) = custom(Token::$name as usize, light)
                {
                    return c;
                }
                if light { LIGHT } else { DARK }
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
    DIM = 0x9AA3B5, 0x465164;
    FAINT = 0x8C95A8, 0x535D6E;
    GHOST = 0x6B7385, 0x5C6575;
    CYAN = 0x3DD8FF, 0x0AA5D4;
    CYAN_TEXT = 0x7FE3FF, 0x006387;
    AMBER = 0xFFC23D, 0xE8A200;
    AMBER_TEXT = 0xFFD37A, 0x805600;
    MUTE = 0xFFB547, 0xE08A00;
    REC = 0xFF4D5E, 0xE5263A;
    TEAL = 0x2FD6B4, 0x12A487;
    VIOLET = 0xB07CFF, 0x8650EE;
    ORANGE = 0xFF8A4C, 0xEE6A24;
    JS = 0x9BE15D, 0x4E9A1A;
    MENU = 0xAEB6C6, 0x3D4555;
    SUBTLE = 0x4A5263, 0xB5BCC8;
    STRIP = 0x12161E, 0xF7F8FA;
    STRIP_MASTER = 0x1A1F2A, 0xECEFF4;
    KNOB = 0x1C2029, 0xE3E7ED;
    THUMB_TOP = 0x3A4150, 0xC6CCD6;
    STRETCH_FAST = 0xFF5C5C, 0xD62828;
    STRETCH_SLOW = 0x5C9DFF, 0x2466D6;
    TRACK = 0x8E9BB4, 0x66748C;
    REGION = 0x8C9EC8, 0x5A6E9C;
}

// Rune colors already use linear-light RGB.
fn luminance(c: Color) -> f32 {
    0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b
}

fn limit_luminance(c: Color, max: f32) -> Color {
    let y = luminance(c);
    if y <= max { return c; }
    let scale = max / y;
    Color { r: c.r * scale, g: c.g * scale, b: c.b * scale, ..c }
}

/// Use the accent's hue for small labels without losing it on a light surface.
pub fn accent_text(c: Color) -> Color {
    if is_light() { limit_luminance(c, 0.10) } else { c }
}

/// Keep a graph line distinct from the light plot background.
pub(crate) fn graph_accent(c: Color) -> Color {
    if is_light() { limit_luminance(c, 0.21) } else { c }
}

/// Choose the higher contrast foreground on a solid accent, including user colors.
pub fn on_accent(fill: Color) -> Color {
    let dark = INK();
    let y = luminance(fill) + 0.05;
    if y * y >= (luminance(dark) + 0.05) * 1.05 { dark } else { white(1.) }
}

#[allow(non_snake_case)]
pub fn SHADOW() -> Color {
    Color { r: 0.0, g: 0.0, b: 0.0, a: if is_light() { 0.14 } else { 0.4 } }
}

/// `rune_ui::memo`, rebuilt when the palette changes.
/// A color from hue in degrees, saturation and lightness 0 to 1.
pub fn hsl(h: f32, s: f32, l: f32) -> Color {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    Color { r: decode(r + m), g: decode(g + m), b: decode(b + m), a: 1.0 }
}

pub fn memo<K: std::hash::Hash + PartialEq + Clone + 'static>(key: impl Into<String>, k: K, f: impl FnOnce() -> rune_ui::El) -> rune_ui::El {
    rune_ui::memo(key.into(), (is_light(), generation(), k), f)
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
    if low_effects() {
        return Shadow { color: color.alpha(0.0), ..Shadow::default() };
    }
    Shadow { blur, color: color.alpha(alpha), ..Shadow::default() }
}

static LOW_EFFECTS: AtomicBool = AtomicBool::new(false);

/// Draw without blur and glow from now on, or with them.
pub fn set_low_effects(on: bool) {
    if LOW_EFFECTS.swap(on, Ordering::Relaxed) != on {
        GENERATION.fetch_add(1, Ordering::Relaxed);
    }
}

pub fn low_effects() -> bool {
    LOW_EFFECTS.load(Ordering::Relaxed)
}

/// A backdrop blur's strength, or none with low effects.
pub fn blur(sigma: f32) -> f32 {
    if low_effects() { 0.0 } else { sigma }
}

pub const fn rgb(c: Rgb) -> Color {
    hex(c.0)
}

/// A track's color: its own, or the theme's for a track with none, as the host draws them.
pub fn track_rgb(c: Option<Rgb>) -> Color {
    c.map_or_else(TRACK, rgb)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_labels_have_contrast_on_the_light_plot_surface() {
        let light = |name| hex(TOKENS.iter().find(|t| t.0 == name).unwrap().2);
        let contrast = |c| (luminance(light("WELL")) + 0.05) / (luminance(c) + 0.05);
        for token in ["TEXT", "TEXT_2", "DIM", "FAINT", "GHOST", "CYAN_TEXT", "AMBER_TEXT"] {
            assert!(contrast(light(token)) >= 4.5, "{token}");
        }
        for hue in 0..360 {
            let c = hsl(hue as f32, 0.85, 0.64);
            assert!(contrast(limit_luminance(c, 0.21)) >= 3.);
            assert!(contrast(limit_luminance(c, 0.10)) >= 4.5);
        }
    }
}
