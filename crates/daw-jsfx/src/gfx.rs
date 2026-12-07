//! `@gfx` drawing: the `gfx_*` functions over RGBA images, rasterised here as REAPER's LICE
//! draws them. It runs on the UI thread, never the audio thread: a machine without a [`Gfx`]
//! draws nothing.

use crate::compile::special;
use crate::run::{Machine, Node, Place};
use std::collections::{HashMap, VecDeque};
use std::f64::consts::TAU;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

/// Offscreen images an effect can draw into and blit from, as `0` to `1023`.
pub const IMAGES: usize = 1024;
const FONTS: usize = 16;
/// The largest side an image can have.
const MAX_SIDE: usize = 4096;
/// The height of a line in the default font, as `gfx_texth` starts.
pub const TEXTH: f64 = 8.0;

/// The first of the `gfx_*` and `mouse_*` variables in [`compile::SPECIAL`].
pub const FIRST: usize = 21;
pub const R: u32 = special(FIRST);
pub const G: u32 = special(FIRST + 1);
pub const B: u32 = special(FIRST + 2);
pub const A: u32 = special(FIRST + 3);
pub const A2: u32 = special(FIRST + 4);
pub const W: u32 = special(FIRST + 5);
pub const H: u32 = special(FIRST + 6);
pub const X: u32 = special(FIRST + 7);
pub const Y: u32 = special(FIRST + 8);
pub const MODE: u32 = special(FIRST + 9);
pub const CLEAR: u32 = special(FIRST + 10);
pub const TEXTH_VAR: u32 = special(FIRST + 11);
pub const DEST: u32 = special(FIRST + 12);
pub const RETINA: u32 = special(FIRST + 13);
pub const MOUSE_X: u32 = special(FIRST + 15);
pub const MOUSE_Y: u32 = special(FIRST + 16);
pub const MOUSE_CAP: u32 = special(FIRST + 17);
pub const MOUSE_WHEEL: u32 = special(FIRST + 18);
pub const MOUSE_HWHEEL: u32 = special(FIRST + 19);
/// The slots the drawing side keeps to itself: never taken from the audio side's copy.
pub const OWN: std::ops::Range<u32> = R..MOUSE_HWHEEL + 1;

/// A drawing function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Set,
    Lineto,
    Line,
    Rectto,
    Rect,
    Circle,
    Roundrect,
    Arc,
    Triangle,
    Drawnumber,
    Drawchar,
    Drawstr,
    Measurestr,
    Measurechar,
    Printf,
    Setfont,
    Getfont,
    Blit,
    Blitext,
    Gradrect,
    Muladdrect,
    Deltablit,
    Transformblit,
    Setimgdim,
    Getimgdim,
    Loadimg,
    Getpixel,
    Setpixel,
    Showmenu,
    Setcursor,
    Getchar,
    Getsyscol,
}

/// The function a name calls, with the kinds of its arguments as `compile` reads them.
pub fn op(name: &str) -> Option<(Op, &'static str)> {
    Some(match name {
        "gfx_set" => (Op::Set, "v*"),
        "gfx_lineto" => (Op::Lineto, "v*"),
        "gfx_line" => (Op::Line, "v*"),
        "gfx_rectto" => (Op::Rectto, "v*"),
        "gfx_rect" => (Op::Rect, "v*"),
        "gfx_circle" => (Op::Circle, "v*"),
        "gfx_roundrect" => (Op::Roundrect, "v*"),
        "gfx_arc" => (Op::Arc, "v*"),
        "gfx_triangle" => (Op::Triangle, "v*"),
        "gfx_drawnumber" => (Op::Drawnumber, "v*"),
        "gfx_drawchar" => (Op::Drawchar, "v*"),
        "gfx_drawstr" => (Op::Drawstr, "v*"),
        "gfx_measurestr" => (Op::Measurestr, "vpp"),
        "gfx_measurechar" => (Op::Measurechar, "vpp"),
        "gfx_printf" => (Op::Printf, "v*"),
        "gfx_setfont" => (Op::Setfont, "v*"),
        "gfx_getfont" => (Op::Getfont, "v*"),
        "gfx_blit" => (Op::Blit, "v*"),
        "gfx_blitext" => (Op::Blitext, "v*"),
        "gfx_gradrect" => (Op::Gradrect, "v*"),
        "gfx_muladdrect" => (Op::Muladdrect, "v*"),
        "gfx_deltablit" => (Op::Deltablit, "v*"),
        "gfx_transformblit" => (Op::Transformblit, "v*"),
        "gfx_setimgdim" => (Op::Setimgdim, "v*"),
        "gfx_getimgdim" => (Op::Getimgdim, "vpp"),
        "gfx_loadimg" => (Op::Loadimg, "v*"),
        "gfx_getpixel" => (Op::Getpixel, "ppp"),
        "gfx_setpixel" => (Op::Setpixel, "v*"),
        "gfx_showmenu" => (Op::Showmenu, "v*"),
        "gfx_setcursor" => (Op::Setcursor, "v*"),
        "gfx_getchar" => (Op::Getchar, "v*"),
        "gfx_getsyscol" => (Op::Getsyscol, "v*"),
        _ => return None,
    })
}

/// Whether a function takes strings, so the effect needs room for them.
pub fn takes_strings(op: Op) -> bool {
    matches!(op, Op::Drawstr | Op::Measurestr | Op::Printf | Op::Setfont | Op::Getfont | Op::Showmenu | Op::Loadimg)
}

/// A straight alpha RGBA image.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Image {
    pub w: usize,
    pub h: usize,
    pub px: Vec<[u8; 4]>,
}

impl Image {
    pub fn new(w: usize, h: usize) -> Image {
        Image { w, h, px: vec![[0; 4]; w * h] }
    }

    /// Change the size, keeping what still fits.
    pub fn resize(&mut self, w: usize, h: usize) {
        if (w, h) == (self.w, self.h) {
            return;
        }
        let mut next = Image::new(w, h);
        for y in 0..h.min(self.h) {
            let n = w.min(self.w);
            next.px[y * w..y * w + n].copy_from_slice(&self.px[y * self.w..y * self.w + n]);
        }
        *self = next;
    }

    pub fn get(&self, x: i64, y: i64) -> Option<[u8; 4]> {
        (x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h).then(|| self.px[y as usize * self.w + x as usize])
    }

    /// The colour at a point between pixels, from 0 to 1, blending the four around it.
    fn sample(&self, x: f64, y: f64, filter: bool) -> [f64; 4] {
        let at = |x: i64, y: i64| {
            let p = self.px[y.clamp(0, self.h as i64 - 1) as usize * self.w + x.clamp(0, self.w as i64 - 1) as usize];
            [p[0] as f64, p[1] as f64, p[2] as f64, p[3] as f64]
        };
        if !filter {
            let p = at(x.floor() as i64, y.floor() as i64);
            return p.map(|c| c / 255.0);
        }
        let (fx, fy) = (x - 0.5, y - 0.5);
        let (x0, y0) = (fx.floor(), fy.floor());
        let (tx, ty) = (fx - x0, fy - y0);
        let (x0, y0) = (x0 as i64, y0 as i64);
        let (a, b, c, d) = (at(x0, y0), at(x0 + 1, y0), at(x0, y0 + 1), at(x0 + 1, y0 + 1));
        std::array::from_fn(|i| ((a[i] * (1.0 - tx) + b[i] * tx) * (1.0 - ty) + (c[i] * (1.0 - tx) + d[i] * tx) * ty) / 255.0)
    }

    /// The image as opaque RGBA bytes, as the window shows it.
    pub fn opaque(&self, out: &mut Vec<u8>) {
        out.clear();
        out.extend(self.px.iter().flat_map(|p| [p[0], p[1], p[2], 255]));
    }
}

/// How drawing mixes into what's there: the colour and alpha from `gfx_r` and the rest.
#[derive(Clone, Copy, Debug)]
struct Pen {
    rgb: [f64; 3],
    a: f64,
    a2: f64,
    add: bool,
    /// Blits ignore the source's alpha.
    no_src_alpha: bool,
    /// Blits take the nearest pixel rather than blending.
    nearest: bool,
}

impl Pen {
    fn of(m: &Machine) -> Pen {
        let v = |s: u32| m.vars[s as usize];
        let mode = v(MODE) as i64;
        Pen { rgb: [v(R), v(G), v(B)], a: v(A), a2: v(A2), add: mode & 1 != 0, no_src_alpha: mode & 2 != 0, nearest: mode & 4 != 0 }
    }
}

fn byte(v: f64) -> u8 {
    (v * 255.0 + 0.5).clamp(0.0, 255.0) as u8
}

/// Mix `rgb` into a pixel with `alpha`, as LICE does: over it, or added to it.
fn mix(p: &mut [u8; 4], rgb: [f64; 3], alpha: f64, pen: &Pen) {
    if alpha == 0.0 {
        return;
    }
    for i in 0..3 {
        let d = p[i] as f64 / 255.0;
        p[i] = byte(if pen.add { d + rgb[i] * alpha } else { d + (rgb[i] - d) * alpha.clamp(0.0, 1.0) });
    }
    let d = p[3] as f64 / 255.0;
    p[3] = byte(d + (pen.a2 - d) * alpha.abs().min(1.0));
}

/// An image being drawn on with a pen.
struct Canvas<'a> {
    img: &'a mut Image,
    pen: Pen,
}

impl Canvas<'_> {
    fn plot(&mut self, x: i64, y: i64, cover: f64) {
        if x < 0 || y < 0 || x as usize >= self.img.w || y as usize >= self.img.h || cover <= 0.0 {
            return;
        }
        let i = y as usize * self.img.w + x as usize;
        let pen = self.pen;
        mix(&mut self.img.px[i], pen.rgb, pen.a * cover.min(1.0), &pen);
    }

    fn clip(&self, x0: f64, y0: f64, x1: f64, y1: f64) -> (i64, i64, i64, i64) {
        (x0.floor().max(0.0) as i64, y0.floor().max(0.0) as i64, x1.ceil().min(self.img.w as f64) as i64, y1.ceil().min(self.img.h as f64) as i64)
    }

    fn rect(&mut self, x: f64, y: f64, w: f64, h: f64, fill: bool) {
        let (x, y, w, h) = (x.floor(), y.floor(), w.floor(), h.floor());
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        if !fill {
            self.line(x, y, x + w - 1.0, y, false);
            self.line(x, y + h - 1.0, x + w - 1.0, y + h - 1.0, false);
            self.line(x, y + 1.0, x, y + h - 2.0, false);
            self.line(x + w - 1.0, y + 1.0, x + w - 1.0, y + h - 2.0, false);
            return;
        }
        let (x0, y0, x1, y1) = self.clip(x, y, x + w, y + h);
        for py in y0..y1 {
            for px in x0..x1 {
                self.plot(px, py, 1.0);
            }
        }
    }

    /// A line through both ends: Xiaolin Wu's when smoothed, Bresenham's when not.
    fn line(&mut self, x0: f64, y0: f64, x1: f64, y1: f64, aa: bool) {
        if !(x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite()) {
            return;
        }
        let limit = 1e6;
        let (x0, y0, x1, y1) = (x0.clamp(-limit, limit), y0.clamp(-limit, limit), x1.clamp(-limit, limit), y1.clamp(-limit, limit));
        if !aa || (x0 == x1 || y0 == y1) {
            let (mut x, mut y) = (x0.floor() as i64, y0.floor() as i64);
            let (ex, ey) = (x1.floor() as i64, y1.floor() as i64);
            let (dx, dy) = ((ex - x).abs(), -(ey - y).abs());
            let (sx, sy) = (if x < ex { 1 } else { -1 }, if y < ey { 1 } else { -1 });
            let mut err = dx + dy;
            for _ in 0..=(dx - dy).min(1 << 16) {
                self.plot(x, y, 1.0);
                if x == ex && y == ey {
                    break;
                }
                let e2 = 2 * err;
                if e2 >= dy {
                    err += dy;
                    x += sx;
                }
                if e2 <= dx {
                    err += dx;
                    y += sy;
                }
            }
            return;
        }
        let steep = (y1 - y0).abs() > (x1 - x0).abs();
        let (mut x0, mut y0, mut x1, mut y1) = if steep { (y0, x0, y1, x1) } else { (x0, y0, x1, y1) };
        if x0 > x1 {
            std::mem::swap(&mut x0, &mut x1);
            std::mem::swap(&mut y0, &mut y1);
        }
        let grad = (y1 - y0) / (x1 - x0);
        let put = |c: &mut Self, a: i64, b: i64, v: f64| if steep { c.plot(b, a, v) } else { c.plot(a, b, v) };
        let (a0, a1) = (x0.round() as i64, x1.round() as i64);
        for a in a0..=a1.min(a0 + (1 << 16)) {
            let y = y0 + grad * (a as f64 - x0);
            let b = y.floor();
            let f = y - b;
            put(self, a, b as i64, 1.0 - f);
            put(self, a, b as i64 + 1, f);
        }
    }

    /// A circle centred on a pixel, filled or as a ring a pixel wide.
    fn circle(&mut self, cx: f64, cy: f64, r: f64, fill: bool, aa: bool) {
        if !(r.is_finite() && cx.is_finite() && cy.is_finite()) || r < 0.0 {
            return;
        }
        let (x0, y0, x1, y1) = self.clip(cx - r - 1.0, cy - r - 1.0, cx + r + 2.0, cy + r + 2.0);
        for py in y0..y1 {
            for px in x0..x1 {
                let d = ((px as f64 - cx).powi(2) + (py as f64 - cy).powi(2)).sqrt();
                let c = if fill { (r - d + 0.5).clamp(0.0, 1.0) } else { (1.0 - (d - r).abs()).clamp(0.0, 1.0) };
                self.plot(px, py, if aa { c } else { (c >= 0.5) as u8 as f64 });
            }
        }
    }

    /// Part of a ring from angle `a0` to `a1`, in radians clockwise from the top.
    fn arc(&mut self, cx: f64, cy: f64, r: f64, a0: f64, a1: f64, aa: bool) {
        if !(r.is_finite() && a0.is_finite() && a1.is_finite()) || r < 0.0 {
            return;
        }
        let (lo, span) = if a1 >= a0 { (a0, a1 - a0) } else { (a1, a0 - a1) };
        let (x0, y0, x1, y1) = self.clip(cx - r - 1.0, cy - r - 1.0, cx + r + 2.0, cy + r + 2.0);
        for py in y0..y1 {
            for px in x0..x1 {
                let (dx, dy) = (px as f64 - cx, py as f64 - cy);
                let t = (dx.atan2(-dy) - lo).rem_euclid(TAU);
                if span < TAU && t > span {
                    continue;
                }
                let c = (1.0 - ((dx * dx + dy * dy).sqrt() - r).abs()).clamp(0.0, 1.0);
                self.plot(px, py, if aa { c } else { (c >= 0.5) as u8 as f64 });
            }
        }
    }

    /// The outline of a rectangle with corners rounded to `radius`.
    fn roundrect(&mut self, x: f64, y: f64, w: f64, h: f64, radius: f64, aa: bool) {
        if !(w > 0.0 && h > 0.0 && radius.is_finite()) {
            return;
        }
        let (hw, hh) = ((w - 1.0) / 2.0, (h - 1.0) / 2.0);
        let r = radius.clamp(0.0, hw.min(hh));
        let (cx, cy) = (x + hw, y + hh);
        let (x0, y0, x1, y1) = self.clip(x - 1.0, y - 1.0, x + w + 1.0, y + h + 1.0);
        for py in y0..y1 {
            for px in x0..x1 {
                let qx = (px as f64 - cx).abs() - (hw - r);
                let qy = (py as f64 - cy).abs() - (hh - r);
                let d = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r;
                let c = (1.0 - d.abs()).clamp(0.0, 1.0);
                self.plot(px, py, if aa { c } else { (c >= 0.5) as u8 as f64 });
            }
        }
    }

    /// A filled polygon, by the nonzero rule at each pixel's centre.
    fn polygon(&mut self, pts: &[(f64, f64)]) {
        if pts.len() < 3 || pts.iter().any(|p| !p.0.is_finite() || !p.1.is_finite()) {
            return;
        }
        let (mut lx, mut ly, mut hx, mut hy) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for &(x, y) in pts {
            (lx, ly, hx, hy) = (lx.min(x), ly.min(y), hx.max(x), hy.max(y));
        }
        let (x0, y0, x1, y1) = self.clip(lx, ly, hx + 1.0, hy + 1.0);
        for py in y0..y1 {
            for px in x0..x1 {
                let (x, y) = (px as f64 + 0.5, py as f64 + 0.5);
                let mut wind = 0;
                for i in 0..pts.len() {
                    let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                    let (a, b) = ((a.0 + 0.5, a.1 + 0.5), (b.0 + 0.5, b.1 + 0.5));
                    let side = (b.0 - a.0) * (y - a.1) - (x - a.0) * (b.1 - a.1);
                    if a.1 <= y && b.1 > y && side > 0.0 {
                        wind += 1;
                    } else if a.1 > y && b.1 <= y && side < 0.0 {
                        wind -= 1;
                    }
                }
                let on_edge = pts.iter().any(|&(ex, ey)| ex.floor() as i64 == px && ey.floor() as i64 == py);
                if wind != 0 || on_edge {
                    self.plot(px, py, 1.0);
                }
            }
        }
    }

    /// Fill a rectangle with a colour that changes across and down it.
    fn gradrect(&mut self, (x, y, w, h): (f64, f64, f64, f64), c: [f64; 4], dx: [f64; 4], dy: [f64; 4]) {
        let (x0, y0, x1, y1) = self.clip(x.floor(), y.floor(), (x + w).floor(), (y + h).floor());
        let pen = self.pen;
        for py in y0..y1 {
            for px in x0..x1 {
                let (i, j) = ((px as f64 - x.floor()), (py as f64 - y.floor()));
                let v: [f64; 4] = std::array::from_fn(|k| c[k] + dx[k] * i + dy[k] * j);
                let at = py as usize * self.img.w + px as usize;
                mix(&mut self.img.px[at], [v[0], v[1], v[2]], v[3].clamp(0.0, 1.0), &Pen { add: false, ..pen });
            }
        }
    }

    /// Multiply each pixel's channels, then add to them.
    fn muladd(&mut self, (x, y, w, h): (f64, f64, f64, f64), mul: [f64; 4], add: [f64; 4]) {
        let (x0, y0, x1, y1) = self.clip(x.floor(), y.floor(), (x + w).floor(), (y + h).floor());
        for py in y0..y1 {
            for px in x0..x1 {
                let p = &mut self.img.px[py as usize * self.img.w + px as usize];
                for k in 0..4 {
                    p[k] = byte(p[k] as f64 / 255.0 * mul[k] + add[k]);
                }
            }
        }
    }

    /// Draw from `src` into the destination rectangle, finding each pixel's source point with
    /// `from`, which gives `None` outside what's drawn.
    fn blit(&mut self, src: &Image, (x0, y0, x1, y1): (f64, f64, f64, f64), from: impl Fn(f64, f64) -> Option<(f64, f64)>) {
        if src.w == 0 || src.h == 0 {
            return;
        }
        let (x0, y0, x1, y1) = self.clip(x0, y0, x1, y1);
        let pen = self.pen;
        for py in y0..y1 {
            for px in x0..x1 {
                let Some((sx, sy)) = from(px as f64 + 0.5, py as f64 + 0.5) else { continue };
                if sx < 0.0 || sy < 0.0 || sx >= src.w as f64 || sy >= src.h as f64 {
                    continue;
                }
                let s = src.sample(sx, sy, !pen.nearest);
                let alpha = pen.a * if pen.no_src_alpha { 1.0 } else { s[3] };
                let at = py as usize * self.img.w + px as usize;
                mix(&mut self.img.px[at], [s[0], s[1], s[2]], alpha, &pen);
            }
        }
    }
}

/// A font set with `gfx_setfont`.
#[derive(Clone)]
struct Font {
    face: Option<ab_glyph::FontArc>,
    name: String,
    px: f32,
    flags: u32,
}

/// The installed families, and those looked up by name, bold and italic.
type Fonts = (fontique::Collection, HashMap<(String, bool, bool), Option<ab_glyph::FontArc>>);

/// What the fonts on this machine are, found once.
fn fonts() -> &'static Mutex<Fonts> {
    static FONTS: OnceLock<Mutex<Fonts>> = OnceLock::new();
    FONTS.get_or_init(|| Mutex::new((fontique::Collection::new(fontique::CollectionOptions { shared: false, system_fonts: true }), HashMap::new())))
}

/// An installed font by family name, bold and italic when it has them.
fn find_font(name: &str, bold: bool, italic: bool) -> Option<ab_glyph::FontArc> {
    let mut guard = fonts().lock().unwrap_or_else(|e| e.into_inner());
    let (collection, cache) = &mut *guard;
    let key = (name.to_ascii_lowercase(), bold, italic);
    if let Some(f) = cache.get(&key) {
        return f.clone();
    }
    let found = (|| {
        let family = collection.family_by_name(name)?;
        let style = if italic { fontique::FontStyle::Italic } else { fontique::FontStyle::Normal };
        let weight = if bold { fontique::FontWeight::BOLD } else { fontique::FontWeight::NORMAL };
        let info = family.match_font(fontique::FontWidth::NORMAL, style, weight, false)?;
        let blob = info.load(None)?;
        let face = ab_glyph::FontVec::try_from_vec_and_index(blob.as_ref().to_vec(), info.index()).ok()?;
        Some(ab_glyph::FontArc::new(face))
    })();
    cache.insert(key, found.clone());
    found
}

/// The face the default font draws with: a monospaced one, fitted to 8 pixel cells.
fn default_face() -> Option<ab_glyph::FontArc> {
    ["Consolas", "Menlo", "DejaVu Sans Mono", "Liberation Mono", "Courier New", "monospace"].iter().find_map(|n| find_font(n, false, false))
}

impl Font {
    fn default_font() -> Font {
        Font { face: default_face(), name: String::new(), px: 10.0, flags: 0 }
    }

    fn is_default(&self) -> bool {
        self.name.is_empty()
    }

    fn line(&self) -> f64 {
        if self.is_default() { TEXTH } else { self.px.round().max(1.0) as f64 }
    }

    fn advance(&self, c: char) -> f64 {
        use ab_glyph::{Font as _, ScaleFont};
        if self.is_default() {
            return 8.0;
        }
        self.face.as_ref().map_or(self.px as f64 * 0.5, |f| f.as_scaled(self.px).h_advance(f.glyph_id(c)) as f64)
    }

    /// The width and height of text, its lines split at newlines.
    fn measure(&self, s: &[u8]) -> (f64, f64) {
        let mut lines = 0;
        let mut widest: f64 = 0.0;
        for l in s.split(|&b| b == b'\n') {
            lines += 1;
            widest = widest.max(l.iter().map(|&b| self.advance(b as char)).sum());
        }
        (widest, lines as f64 * self.line())
    }

    /// Draw one line of text with its top left at `x`, `y`; returns where it ends.
    fn draw(&self, c: &mut Canvas, s: &[u8], mut x: f64, y: f64) -> f64 {
        use ab_glyph::{Font as _, ScaleFont};
        let start = x;
        for &b in s {
            let ch = b as char;
            let adv = self.advance(ch);
            if let Some(face) = &self.face {
                let scaled = face.as_scaled(self.px);
                let (gx, base) = if self.is_default() {
                    let w = scaled.h_advance(face.glyph_id(ch)) as f64;
                    (x + ((8.0 - w) / 2.0).floor(), y + 7.0)
                } else {
                    (x, y + scaled.ascent() as f64)
                };
                let glyph = face.glyph_id(ch).with_scale_and_position(self.px, ab_glyph::point(gx as f32, base as f32));
                if let Some(o) = face.outline_glyph(glyph) {
                    let r = o.px_bounds();
                    o.draw(|px, py, v| c.plot(r.min.x as i64 + px as i64, r.min.y as i64 + py as i64, v as f64));
                }
            }
            x += adv;
        }
        if self.flags & 0x100 != 0 || (self.flags & 0xFF) as u8 == b'u' || (self.flags >> 8 & 0xFF) as u8 == b'u' {
            let uy = y + self.line() - 1.0;
            c.line(start, uy, x - 1.0, uy, false);
        }
        x
    }
}

/// A menu entry from `gfx_showmenu`'s text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuItem {
    pub label: String,
    /// How many submenus deep it sits.
    pub depth: usize,
    /// What `gfx_showmenu` returns for it, or 0 for a submenu's title or a separator.
    pub id: usize,
    pub checked: bool,
    pub greyed: bool,
}

/// Read `gfx_showmenu`'s text: items split by `|`, each led by `#` to grey it, `!` to check
/// it, `>` to start a submenu with it as the title and `<` to end one after it. An empty item
/// is a separator.
pub fn menu_items(s: &str) -> Vec<MenuItem> {
    let (mut out, mut depth, mut id) = (Vec::new(), 0, 0);
    for part in s.split('|') {
        let (mut checked, mut greyed, mut opens, mut closes) = (false, false, false, false);
        let mut label = part;
        while let Some(c) = label.chars().next().filter(|c| "#!><".contains(*c)) {
            match c {
                '#' => greyed = true,
                '!' => checked = true,
                '>' => opens = true,
                _ => closes = true,
            }
            label = &label[1..];
        }
        let item_id = if opens || label.is_empty() {
            0
        } else {
            id += 1;
            id
        };
        out.push(MenuItem { label: label.to_string(), depth, id: item_id, checked, greyed });
        if opens {
            depth += 1;
        }
        if closes {
            depth = depth.saturating_sub(1);
        }
    }
    out
}

/// Pack a key's name as REAPER does, its bytes high to low: `'left'` and the rest.
pub const fn key(name: &str) -> u32 {
    let b = name.as_bytes();
    let mut v = 0u32;
    let mut i = 0;
    while i < b.len() {
        v = v << 8 | b[i] as u32;
        i += 1;
    }
    v
}

/// What reaches the drawing between frames: the mouse in image pixels, its buttons and
/// modifiers as `mouse_cap` holds them, the wheel turned, and keys typed and held.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Input {
    pub x: f64,
    pub y: f64,
    pub cap: u32,
    pub wheel: f64,
    pub hwheel: f64,
    pub typed: Vec<u32>,
    pub held: Vec<u32>,
    pub focused: bool,
    pub hovered: bool,
    /// Pixels a point on the screen it shows on, which `gfx_ext_retina` reads once the code
    /// sets it.
    pub scale: f64,
}

/// `mouse_cap`'s bits.
pub mod cap {
    pub const LEFT: u32 = 1;
    pub const RIGHT: u32 = 2;
    pub const CTRL: u32 = 4;
    pub const SHIFT: u32 = 8;
    pub const ALT: u32 = 16;
    pub const WIN: u32 = 32;
    pub const MIDDLE: u32 = 64;
}

/// Everything drawing holds beyond the variables: the window's image, the offscreen ones,
/// fonts, and what the user did.
pub struct Gfx {
    pub frame: Image,
    pub images: Vec<Image>,
    fonts: Vec<Option<Font>>,
    font: usize,
    /// Where `gfx_loadimg` looks: the effect's folder, then the Data folder beside the Effects folder.
    pub dirs: Vec<PathBuf>,
    pub filenames: Vec<(u32, String)>,
    /// The menu the code asked for this frame, and the answer to give when it runs again.
    pub menu: Option<String>,
    pub answer: Option<usize>,
    pub cursor: i32,
    pub typed: VecDeque<u32>,
    pub held: Vec<u32>,
    pub focused: bool,
    pub hovered: bool,
    /// The colour `gfx_getsyscol` gives, as packed RGB.
    pub syscol: u32,
}

impl Default for Gfx {
    fn default() -> Self {
        Gfx { frame: Image::default(), images: vec![Image::default(); IMAGES], fonts: vec![None; FONTS], font: 0, dirs: Vec::new(), filenames: Vec::new(), menu: None, answer: None, cursor: 0, typed: VecDeque::new(), held: Vec::new(), focused: false, hovered: false, syscol: 0x30_2a_26 }
    }
}

impl Gfx {
    fn current_font(&mut self) -> &Font {
        let i = self.font;
        if self.fonts[0].is_none() {
            self.fonts[0] = Some(Font::default_font());
        }
        if self.fonts[i].is_none() {
            self.font = 0;
        }
        self.fonts[self.font].as_ref().expect("the default font is made above")
    }

    /// Set up the variables and the window for a frame `w` by `h`, clearing it when
    /// `gfx_clear` asks.
    pub fn begin(m: &mut Machine, w: usize, h: usize, input: &Input) {
        let Some(g) = m.gfx.as_mut() else { return };
        g.frame.resize(w, h);
        g.typed.extend(input.typed.iter().copied());
        g.held.clone_from(&input.held);
        (g.focused, g.hovered) = (input.focused, input.hovered);
        let texth = g.current_font().line();
        let v = &mut m.vars;
        v[W as usize] = w as f64;
        v[H as usize] = h as f64;
        v[DEST as usize] = -1.0;
        v[TEXTH_VAR as usize] = texth;
        v[MOUSE_X as usize] = input.x.floor();
        v[MOUSE_Y as usize] = input.y.floor();
        v[MOUSE_CAP as usize] = input.cap as f64;
        v[MOUSE_WHEEL as usize] += input.wheel;
        v[MOUSE_HWHEEL as usize] += input.hwheel;
        if v[RETINA as usize] > 0.0 {
            v[RETINA as usize] = input.scale.max(1.0);
        }
        let clear = v[CLEAR as usize];
        if clear > -1.0 {
            let c = clear as u32;
            let g = m.gfx.as_mut().expect("checked above");
            g.frame.px.fill([(c & 255) as u8, (c >> 8 & 255) as u8, (c >> 16 & 255) as u8, 255]);
        }
    }

    /// Set the variables drawing starts with.
    pub fn defaults(vars: &mut [f64]) {
        for s in [R, G, B, A, A2] {
            vars[s as usize] = 1.0;
        }
        vars[CLEAR as usize] = 0.0;
        vars[DEST as usize] = -1.0;
        vars[TEXTH_VAR as usize] = TEXTH;
    }

    fn image(&mut self, i: f64) -> Option<&mut Image> {
        if i <= -0.5 {
            return Some(&mut self.frame);
        }
        self.images.get_mut(i as usize)
    }

    fn load(&mut self, name: &str) -> Option<Image> {
        let path = self.dirs.iter().map(|d| d.join(name)).find(|p| p.is_file())?;
        let bytes = std::fs::read(path).ok()?;
        if bytes.starts_with(&[0xFF, 0xD8]) {
            return jpeg(&bytes);
        }
        let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
        dec.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
        let mut reader = dec.read_info().ok()?;
        let mut buf = vec![0; reader.output_buffer_size()?];
        let info = reader.next_frame(&mut buf).ok()?;
        let (w, h) = (info.width as usize, info.height as usize);
        let px = match info.color_type {
            png::ColorType::Rgba => buf.as_chunks::<4>().0.iter().take(w * h).map(|c| [c[0], c[1], c[2], c[3]]).collect(),
            png::ColorType::GrayscaleAlpha => buf.as_chunks::<2>().0.iter().take(w * h).map(|c| [c[0], c[0], c[0], c[1]]).collect(),
            _ => return None,
        };
        Some(Image { w, h, px })
    }

    /// Load the PNG and JPEG files the effect's `filename:` lines name into the images of the
    /// same number.
    pub fn preload(&mut self) {
        for (i, name) in self.filenames.clone() {
            let lower = name.to_ascii_lowercase();
            if (i as usize) < IMAGES
                && [".png", ".jpg", ".jpeg"].iter().any(|e| lower.ends_with(e))
                && let Some(img) = self.load(&name)
            {
                self.images[i as usize] = img;
            }
        }
    }
}

/// A JPEG file's pixels, opaque.
fn jpeg(bytes: &[u8]) -> Option<Image> {
    use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut dec = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    let buf = dec.decode().ok()?;
    let info = dec.info()?;
    let (w, h) = (info.width as usize, info.height as usize);
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || buf.len() < w * h * 4 {
        return None;
    }
    Some(Image { w, h, px: buf.as_chunks::<4>().0.iter().take(w * h).map(|c| [c[0], c[1], c[2], 255]).collect() })
}

/// Run a drawing function. Without a [`Gfx`] it only reads its arguments.
pub fn call(m: &mut Machine, op: Op, v: &[Node], p: &[Place]) -> f64 {
    let mut a = [0.0f64; 24];
    let n = v.len().min(a.len());
    for i in 0..n {
        a[i] = v[i].eval(m);
    }
    let a = &a[..n];
    if m.gfx.is_none() {
        return 0.0;
    }
    let arg = |i: usize, d: f64| a.get(i).copied().unwrap_or(d);
    let var = |m: &Machine, s: u32| m.vars[s as usize];
    let set = |m: &mut Machine, s: u32, x: f64| m.vars[s as usize] = x;
    let pen = Pen::of(m);
    let text = |m: &Machine, h: f64| m.text.get(h).map(<[u8]>::to_vec).unwrap_or_default();
    macro_rules! canvas {
        ($m:expr) => {{
            let dest = var($m, DEST);
            let g = $m.gfx.as_mut().expect("checked above");
            g.image(dest).map(|img| Canvas { img, pen })
        }};
    }
    match op {
        Op::Set => {
            let r = arg(0, 1.0);
            set(m, R, r);
            set(m, G, arg(1, r));
            set(m, B, arg(2, r));
            set(m, A, arg(3, 1.0));
            if n > 4 {
                set(m, MODE, a[4]);
            }
            if n > 5 {
                set(m, DEST, a[5]);
            }
            if n > 6 {
                set(m, A2, a[6]);
            }
            0.0
        }
        Op::Line => {
            if let Some(mut c) = canvas!(m) {
                c.line(arg(0, 0.0), arg(1, 0.0), arg(2, 0.0), arg(3, 0.0), arg(4, 1.0) != 0.0);
            }
            0.0
        }
        Op::Lineto => {
            let (x0, y0) = (var(m, X), var(m, Y));
            let (x1, y1) = (arg(0, x0), arg(1, y0));
            if let Some(mut c) = canvas!(m) {
                c.line(x0, y0, x1, y1, arg(2, 1.0) != 0.0);
            }
            set(m, X, x1);
            set(m, Y, y1);
            x1
        }
        Op::Rect => {
            if let Some(mut c) = canvas!(m) {
                c.rect(arg(0, 0.0), arg(1, 0.0), arg(2, 0.0), arg(3, 0.0), arg(4, 1.0) != 0.0);
            }
            0.0
        }
        Op::Rectto => {
            let (x0, y0) = (var(m, X), var(m, Y));
            let (x1, y1) = (arg(0, x0), arg(1, y0));
            if let Some(mut c) = canvas!(m) {
                c.rect(x0.min(x1), y0.min(y1), (x1 - x0).abs(), (y1 - y0).abs(), true);
            }
            set(m, X, x1);
            set(m, Y, y1);
            x1
        }
        Op::Circle => {
            if let Some(mut c) = canvas!(m) {
                c.circle(arg(0, 0.0), arg(1, 0.0), arg(2, 0.0), arg(3, 0.0) != 0.0, arg(4, 1.0) != 0.0);
            }
            0.0
        }
        Op::Arc => {
            if let Some(mut c) = canvas!(m) {
                c.arc(arg(0, 0.0), arg(1, 0.0), arg(2, 0.0), arg(3, 0.0), arg(4, 0.0), arg(5, 1.0) != 0.0);
            }
            0.0
        }
        Op::Roundrect => {
            if let Some(mut c) = canvas!(m) {
                c.roundrect(arg(0, 0.0), arg(1, 0.0), arg(2, 0.0), arg(3, 0.0), arg(4, 0.0), arg(5, 1.0) != 0.0);
            }
            0.0
        }
        Op::Triangle => {
            let pts: Vec<(f64, f64)> = a.as_chunks::<2>().0.iter().map(|c| (c[0], c[1])).collect();
            if let Some(mut c) = canvas!(m) {
                c.polygon(&pts);
            }
            0.0
        }
        Op::Gradrect => {
            let g = |i: usize| [arg(i, 0.0), arg(i + 1, 0.0), arg(i + 2, 0.0), arg(i + 3, 0.0)];
            if let Some(mut c) = canvas!(m) {
                c.gradrect((arg(0, 0.0), arg(1, 0.0), arg(2, 0.0), arg(3, 0.0)), g(4), g(8), g(12));
            }
            0.0
        }
        Op::Muladdrect => {
            let mul = [arg(4, 1.0), arg(5, 1.0), arg(6, 1.0), arg(7, 1.0)];
            let add = [arg(8, 0.0), arg(9, 0.0), arg(10, 0.0), arg(11, 0.0)];
            if let Some(mut c) = canvas!(m) {
                c.muladd((arg(0, 0.0), arg(1, 0.0), arg(2, 0.0), arg(3, 0.0)), mul, add);
            }
            0.0
        }
        Op::Getpixel => {
            let (x, y, dest) = (var(m, X), var(m, Y), var(m, DEST));
            let px = m.gfx.as_mut().and_then(|g| g.image(dest)).and_then(|i| i.get(x.floor() as i64, y.floor() as i64)).unwrap_or([0; 4]);
            for (k, place) in p.iter().enumerate().take(3) {
                m.put(place, px[k] as f64 / 255.0);
            }
            1.0
        }
        Op::Setpixel => {
            let (x, y) = (var(m, X).floor() as i64, var(m, Y).floor() as i64);
            let rgb = [arg(0, 0.0), arg(1, 0.0), arg(2, 0.0)];
            if let Some(c) = canvas!(m)
                && x >= 0
                && y >= 0
                && (x as usize) < c.img.w
                && (y as usize) < c.img.h
            {
                let w = c.img.w;
                c.img.px[y as usize * w + x as usize] = [byte(rgb[0]), byte(rgb[1]), byte(rgb[2]), byte(pen.a2)];
            }
            1.0
        }
        Op::Drawstr | Op::Drawchar | Op::Drawnumber | Op::Printf => {
            let s: Vec<u8> = match op {
                Op::Drawstr => text(m, arg(0, 0.0)),
                Op::Drawchar => {
                    let c = arg(0, 0.0) as u32;
                    (0..4).rev().map(|k| (c >> (8 * k)) as u8).filter(|&b| b != 0).collect()
                }
                Op::Drawnumber => format!("{:.*}", arg(1, 0.0).clamp(0.0, 16.0) as usize, arg(0, 0.0)).into_bytes(),
                _ => {
                    let mut out = Vec::new();
                    crate::text::format(m.text.get(arg(0, 0.0)).unwrap_or(&[]), a.get(1..).unwrap_or(&[]), &m.text, &mut out);
                    out
                }
            };
            draw_text(m, &s, if op == Op::Drawstr { (arg(1, 0.0) as u32, a.get(2).copied(), a.get(3).copied()) } else { (0, None, None) });
            if op == Op::Drawchar { arg(0, 0.0) } else { s.len() as f64 }
        }
        Op::Measurestr | Op::Measurechar => {
            let s: Vec<u8> = if op == Op::Measurestr { text(m, arg(0, 0.0)) } else { vec![arg(0, 0.0) as u8] };
            let (w, h) = m.gfx.as_mut().expect("checked above").current_font().measure(&s);
            if let Some(pl) = p.first() {
                m.put(pl, w);
            }
            if let Some(pl) = p.get(1) {
                m.put(pl, h);
            }
            w
        }
        Op::Setfont => {
            let idx = arg(0, 0.0);
            let g = m.gfx.as_mut().expect("checked above");
            let i = if idx >= 0.5 && (idx as usize) < FONTS { idx as usize } else { 0 };
            if n >= 2 && i > 0 {
                let name = String::from_utf8_lossy(m.text.get(a[1]).unwrap_or(&[])).into_owned();
                let flags = arg(3, 0.0) as u32;
                let has = |c: u8| (0..4).any(|k| (flags >> (8 * k)) as u8 == c);
                let px = arg(2, 10.0).abs().clamp(1.0, 512.0) as f32;
                let face = find_font(if name.is_empty() { "Arial" } else { &name }, has(b'b'), has(b'i')).or_else(|| find_font("Arial", has(b'b'), has(b'i'))).or_else(default_face);
                g.fonts[i] = Some(Font { face, name: if name.is_empty() { "Arial".into() } else { name }, px, flags: if has(b'u') { 0x100 } else { 0 } });
            }
            g.font = if g.fonts[i].is_some() { i } else { 0 };
            let texth = g.current_font().line();
            set(m, TEXTH_VAR, texth);
            1.0
        }
        Op::Getfont => {
            let g = m.gfx.as_mut().expect("checked above");
            let i = g.font;
            let name = g.current_font().name.clone();
            if n >= 1 {
                m.text.set(a[0], name.as_bytes());
            }
            i as f64
        }
        Op::Setimgdim => {
            let (w, h) = (arg(1, 0.0).clamp(0.0, MAX_SIDE as f64) as usize, arg(2, 0.0).clamp(0.0, MAX_SIDE as f64) as usize);
            let g = m.gfx.as_mut().expect("checked above");
            if let Some(img) = (arg(0, -1.0) >= 0.0).then(|| g.images.get_mut(arg(0, 0.0) as usize)).flatten() {
                *img = Image::new(w, h);
                return 1.0;
            }
            0.0
        }
        Op::Getimgdim => {
            let g = m.gfx.as_mut().expect("checked above");
            let (w, h) = g.image(arg(0, -1.0)).map_or((0, 0), |i| (i.w, i.h));
            if let Some(pl) = p.first() {
                m.put(pl, w as f64);
            }
            if let Some(pl) = p.get(1) {
                m.put(pl, h as f64);
            }
            w as f64
        }
        Op::Loadimg => {
            let (i, f) = (arg(0, -1.0), arg(1, 0.0));
            let g = m.gfx.as_ref().expect("checked above");
            let name = match g.filenames.iter().find(|(k, _)| *k as f64 == f.floor() && f < crate::text::NAMED as f64 && f >= 0.0 && m.text.get(f).is_none()) {
                Some((_, n)) => n.clone(),
                None => String::from_utf8_lossy(m.text.get(f).unwrap_or(&[])).into_owned(),
            };
            let g = m.gfx.as_mut().expect("checked above");
            if i < 0.0 || i as usize >= IMAGES {
                return -1.0;
            }
            match g.load(&name) {
                Some(img) => {
                    g.images[i as usize] = img;
                    i.floor()
                }
                None => -1.0,
            }
        }
        Op::Blit | Op::Blitext => {
            let src = arg(0, -1.0);
            let r = |k: usize| a.get(k).copied();
            let mem: Vec<f64> = if op == Op::Blitext {
                let span = m.span(arg(1, 0.0), 10.0);
                m.ram[span].to_vec()
            } else {
                Vec::new()
            };
            let (scale, rot) = if op == Op::Blitext { (1.0, arg(2, 0.0)) } else { (arg(1, 1.0), arg(2, 0.0)) };
            let pick = |k: usize, d: f64| if op == Op::Blitext { mem.get(k - 3).copied().unwrap_or(d) } else { r(k).unwrap_or(d) };
            let (gx, gy, dest) = (var(m, X), var(m, Y), var(m, DEST));
            let g = m.gfx.as_mut().expect("checked above");
            let Some(source) = g.image(src).cloned() else { return 0.0 };
            let (sx, sy) = (pick(3, 0.0), pick(4, 0.0));
            let (sw, sh) = (pick(5, source.w as f64), pick(6, source.h as f64));
            let (dx, dy) = (pick(7, gx), pick(8, gy));
            let (dw, dh) = (pick(9, sw * scale), pick(10, sh * scale));
            let (ox, oy) = (pick(11, 0.0), pick(12, 0.0));
            if dw == 0.0 || dh == 0.0 {
                return 0.0;
            }
            let Some(img) = g.image(dest) else { return 0.0 };
            let (cx, cy) = (dx + dw / 2.0 + ox, dy + dh / 2.0 + oy);
            let (sin, cos) = (-rot).sin_cos();
            let (lo_x, hi_x) = (sx.min(sx + sw), sx.max(sx + sw));
            let (lo_y, hi_y) = (sy.min(sy + sh), sy.max(sy + sh));
            Canvas { img, pen }.blit(&source, (dx.min(dx + dw), dy.min(dy + dh), dx.max(dx + dw), dy.max(dy + dh)), |x, y| {
                let (rx, ry) = if rot == 0.0 { (x, y) } else { (cx + (x - cx) * cos - (y - cy) * sin, cy + (x - cx) * sin + (y - cy) * cos) };
                let (u, v) = (sx + (rx - dx) / dw * sw, sy + (ry - dy) / dh * sh);
                (u >= lo_x && u < hi_x && v >= lo_y && v < hi_y).then_some((u, v))
            });
            0.0
        }
        Op::Deltablit => {
            let k = |i: usize| arg(i, 0.0);
            let dest = var(m, DEST);
            let g = m.gfx.as_mut().expect("checked above");
            let Some(source) = g.image(k(0)).cloned() else { return 0.0 };
            let Some(img) = g.image(dest) else { return 0.0 };
            let (sx, sy, sw, sh) = (k(1), k(2), k(3), k(4));
            let (dx, dy, dw, dh) = (k(5).floor(), k(6).floor(), k(7), k(8));
            let (dsdx, dtdx, dsdy, dtdy, dsdxdy, dtdxdy) = (k(9), k(10), k(11), k(12), k(13), k(14));
            let clip = arg(15, 1.0) != 0.0;
            Canvas { img, pen }.blit(&source, (dx, dy, dx + dw, dy + dh), |x, y| {
                let (i, j) = (x - 0.5 - dx, y - 0.5 - dy);
                let (u, v) = (sx + dsdx * i + dsdy * j + dsdxdy * i * j, sy + dtdx * i + dtdy * j + dtdxdy * i * j);
                (!clip || (u >= sx && v >= sy && u < sx + sw && v < sy + sh)).then_some((u, v))
            });
            0.0
        }
        Op::Transformblit => {
            let k = |i: usize| arg(i, 0.0);
            let (dw_n, dh_n) = (k(5).max(0.0) as usize, k(6).max(0.0) as usize);
            if dw_n < 2 || dh_n < 2 || dw_n * dh_n > 1 << 16 {
                return 0.0;
            }
            let span = m.span(k(7), (dw_n * dh_n * 2) as f64);
            let table = m.ram[span].to_vec();
            if table.len() < dw_n * dh_n * 2 {
                return 0.0;
            }
            let dest = var(m, DEST);
            let g = m.gfx.as_mut().expect("checked above");
            let Some(source) = g.image(k(0)).cloned() else { return 0.0 };
            let Some(img) = g.image(dest) else { return 0.0 };
            let (dx, dy, dw, dh) = (k(1).floor(), k(2).floor(), k(3), k(4));
            Canvas { img, pen }.blit(&source, (dx, dy, dx + dw, dy + dh), |x, y| {
                let gx = ((x - 0.5 - dx) / dw * (dw_n - 1) as f64).clamp(0.0, (dw_n - 1) as f64);
                let gy = ((y - 0.5 - dy) / dh * (dh_n - 1) as f64).clamp(0.0, (dh_n - 1) as f64);
                let (ix, iy) = ((gx as usize).min(dw_n - 2), (gy as usize).min(dh_n - 2));
                let (tx, ty) = (gx - ix as f64, gy - iy as f64);
                let at = |cx: usize, cy: usize, c: usize| table[(cy * dw_n + cx) * 2 + c];
                let lerp = |c: usize| (at(ix, iy, c) * (1.0 - tx) + at(ix + 1, iy, c) * tx) * (1.0 - ty) + (at(ix, iy + 1, c) * (1.0 - tx) + at(ix + 1, iy + 1, c) * tx) * ty;
                Some((lerp(0), lerp(1)))
            });
            0.0
        }
        Op::Showmenu => {
            let g = m.gfx.as_mut().expect("checked above");
            if let Some(answer) = g.answer.take() {
                return answer as f64;
            }
            let s = String::from_utf8_lossy(m.text.get(arg(0, 0.0)).unwrap_or(&[])).into_owned();
            m.gfx.as_mut().expect("checked above").menu = Some(s);
            0.0
        }
        Op::Setcursor => {
            m.gfx.as_mut().expect("checked above").cursor = arg(0, 0.0) as i32;
            0.0
        }
        Op::Getchar => {
            let g = m.gfx.as_mut().expect("checked above");
            match arg(0, 0.0) as u32 {
                0 => g.typed.pop_front().map_or(0.0, |k| k as f64),
                65536 => (1 | if g.focused { 2 } else { 0 } | 4 | if g.hovered { 8 } else { 0 }) as f64,
                k => g.held.contains(&k) as u8 as f64,
            }
        }
        Op::Getsyscol => m.gfx.as_ref().map_or(0.0, |g| g.syscol as f64),
    }
}

/// Draw text at `gfx_x`, `gfx_y`, moving `gfx_x` past it. `flags`, `right` and `bottom` place
/// it in a box as `gfx_drawstr` does: 1 centres it across, 2 puts it at the right, 4 centres
/// it down, 8 puts it at the bottom.
fn draw_text(m: &mut Machine, s: &[u8], (flags, right, bottom): (u32, Option<f64>, Option<f64>)) {
    let pen = Pen::of(m);
    let (x0, y0, dest) = (m.vars[X as usize], m.vars[Y as usize], m.vars[DEST as usize]);
    let g = m.gfx.as_mut().expect("drawing has a Gfx");
    let font = g.current_font().clone();
    let (w, h) = font.measure(s);
    let mut x = x0;
    let mut y = y0;
    if let Some(r) = right {
        if flags & 1 != 0 {
            x = x0 + ((r - x0 - w) / 2.0).floor();
        } else if flags & 2 != 0 {
            x = r - w;
        }
    }
    if let Some(b) = bottom {
        if flags & 4 != 0 {
            y = y0 + ((b - y0 - h) / 2.0).floor();
        } else if flags & 8 != 0 {
            y = b - h;
        }
    }
    let mut end = x;
    if let Some(img) = g.image(dest) {
        let mut c = Canvas { img, pen };
        for (k, line) in s.split(|&b| b == b'\n').enumerate() {
            end = font.draw(&mut c, line, x, y + k as f64 * font.line());
        }
    }
    m.vars[X as usize] = end;
}

#[cfg(test)]
pub(crate) fn canvas_for_test(img: &mut Image, rgb: [f64; 3], a: f64) -> impl FnMut(&str, &[f64]) + '_ {
    let pen = Pen { rgb, a, a2: 1.0, add: false, no_src_alpha: false, nearest: false };
    move |what, k| {
        let mut c = Canvas { img: &mut *img, pen };
        match what {
            "rect" => c.rect(k[0], k[1], k[2], k[3], k[4] != 0.0),
            "line" => c.line(k[0], k[1], k[2], k[3], k[4] != 0.0),
            "circle" => c.circle(k[0], k[1], k[2], k[3] != 0.0, k[4] != 0.0),
            "arc" => c.arc(k[0], k[1], k[2], k[3], k[4], true),
            "roundrect" => c.roundrect(k[0], k[1], k[2], k[3], k[4], true),
            "triangle" => c.polygon(&k.as_chunks::<2>().0.iter().map(|p| (p[0], p[1])).collect::<Vec<_>>()),
            _ => unreachable!(),
        }
    }
}
