//! Level meters driven by `Live` offsets, so they repaint without rebuilding the view.

use super::scale;
use crate::theme::*;
use daw_core::mix::gain_to_db;
use rune_ui::{Color, El, Live, LiveText, col, el, row, text};
use std::cell::{Cell, RefCell};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Axis {
    Vertical,
    Horizontal,
    /// A bar hanging from the top.
    Down,
}

fn offset(axis: Axis, size: f32, v: f32) -> [f32; 2] {
    match axis {
        Axis::Vertical => [0.0, size * (1.0 - v)],
        Axis::Horizontal => [-size * (1.0 - v), 0.0],
        Axis::Down => [0.0, -size * (1.0 - v)],
    }
}

type Bind = (Axis, f32, Live<[f32; 2]>);

/// A 0 to 1 value that any number of bars of any size can show at once.
#[derive(Default)]
pub struct Level {
    value: Cell<f32>,
    binds: RefCell<Vec<Bind>>,
}

impl Level {
    pub fn get(&self) -> f32 {
        self.value.get()
    }

    pub fn set(&self, v: f32) {
        let v = v.clamp(0.0, 1.0);
        if v == self.value.get() {
            return;
        }
        self.value.set(v);
        for (axis, size, live) in self.binds.borrow().iter() {
            live.set(offset(*axis, *size, v));
        }
    }

    /// The offset a bar `size` points long along `axis` should take.
    pub fn bind(&self, axis: Axis, size: f32) -> Live<[f32; 2]> {
        let mut binds = self.binds.borrow_mut();
        if let Some((_, _, live)) = binds.iter().find(|(a, s, _)| *a == axis && (s - size).abs() < 0.5) {
            return live.clone();
        }
        if binds.len() >= 6 {
            binds.remove(0);
        }
        let live = Live::new(offset(axis, size, self.get()));
        binds.push((axis, size, live.clone()));
        live
    }
}

const FALL_PER_SEC: f32 = 1.1;
const HOLD_SECS: f32 = 1.4;
/// How long an RMS reading averages over, in seconds.
const RMS_SECS: f32 = 0.3;

/// A stereo meter with peak hold and a readout, fed with linear peaks.
pub struct Meter {
    pub level: [Level; 2],
    pub hold: [Level; 2],
    pub mono: Level,
    pub readout: LiveText,
    /// 0.25 at rest up to 1 at full level, for glows and routing wires.
    pub activity: Live<f32>,
    /// 1 once a peak reached full scale, until [`Meter::reset`].
    pub clip: Live<f32>,
    held: [Cell<f32>; 2],
    /// The mean squares an RMS reading has averaged so far.
    mean: [Cell<f32>; 2],
}

impl Default for Meter {
    fn default() -> Self {
        Self { level: Default::default(), hold: Default::default(), mono: Level::default(), readout: LiveText::new("−∞".to_string()), activity: Live::new(0.25), clip: Live::new(0.0), held: Default::default(), mean: Default::default() }
    }
}

impl Meter {
    pub fn apply(&self, peaks: [f32; 2], dt: f32) {
        self.show(peaks, peaks, dt, true);
    }

    /// Show RMS levels worked out from mean squares `power`, averaged over a moment, while
    /// `peaks` still light the clip indicator.
    pub fn apply_rms(&self, power: [f32; 2], peaks: [f32; 2], dt: f32) {
        let k = 1.0 - (-dt / RMS_SECS).exp();
        let rms = std::array::from_fn(|c| {
            let m = &self.mean[c];
            m.set(m.get() + (power[c] - m.get()) * k);
            m.get().max(0.0).sqrt()
        });
        self.show(rms, peaks, dt, false);
    }

    /// Clear the held peaks and the clip indicator.
    pub fn reset(&self) {
        for k in 0..2 {
            self.hold[k].set(self.level[k].get());
            self.held[k].set(0.0);
        }
        self.clip.set(0.0);
        self.readout.set("−∞");
    }

    pub fn clipped(&self) -> bool {
        self.clip.get() > 0.5
    }

    fn show(&self, levels: [f32; 2], peaks: [f32; 2], dt: f32, falls: bool) {
        if peaks.iter().any(|&p| p >= 1.0) && !self.clipped() {
            self.clip.set(1.0);
        }
        for k in 0..2 {
            let target = scale::fill(gain_to_db(levels[k]));
            let shown = if falls { target.max(self.level[k].get() - dt * FALL_PER_SEC) } else { target };
            self.level[k].set(shown);
            let held = self.held[k].get() + dt;
            if target >= self.hold[k].get() {
                self.hold[k].set(target);
                self.held[k].set(0.0);
            } else {
                self.held[k].set(held);
                if held > HOLD_SECS {
                    self.hold[k].set(target.max(self.hold[k].get() - dt * 0.5));
                }
            }
        }
        self.mono.set(self.level[0].get().max(self.level[1].get()));
        self.activity.set(0.25 + 0.75 * self.mono.get());
        let top = self.hold[0].get().max(self.hold[1].get());
        self.readout.set(if top <= 0.001 { "−∞".into() } else { scale::db_text(scale::top_to_db(1.0 - top)) });
    }

    pub fn active(&self) -> bool {
        self.hold.iter().chain(&self.level).any(|l| l.get() > 0.0005)
    }
}

pub struct Palette {
    pub low: Color,
    pub mid: Color,
}

impl Palette {
    pub fn of(color: Color) -> Self {
        Self { low: color, mid: color.mix(TEXT(), 0.35) }
    }

    pub fn master() -> Self {
        Self { low: TEAL(), mid: CYAN() }
    }
}

fn bar(level: &Level, hold: Option<&Level>, w: f32, h: f32, p: &Palette) -> El {
    let mut b = el()
        .w(w)
        .h(h)
        .radius(w.min(4.0) / 1.5)
        .clip_rounded(w.min(4.0) / 1.5)
        .fill(fg(0.05))
        .child(el().absolute(0.0, 0.0).size(w, h).linear_gradient(0.0, [(0.0, p.low), (0.7, p.mid), (0.88, AMBER()), (1.0, REC())]).live_offset(&level.bind(Axis::Vertical, h)));
    if let Some(hold) = hold {
        b = b.child(el().absolute(0.0, 0.0).size(w, 2.0).fill(TEXT()).live_offset(&hold.bind(Axis::Vertical, h)));
    }
    match crate::shaders::get(crate::shaders::Kind::Meter) {
        Some(spec) => b.shader(rune_ui::ElementShader::new(spec)),
        None => b,
    }
}

/// Two vertical bars with peak hold lines.
pub fn stereo(m: &Meter, h: f32, w: f32, gap: f32, p: &Palette) -> El {
    row().gap(gap).child(bar(&m.level[0], Some(&m.hold[0]), w, h, p)).child(bar(&m.level[1], Some(&m.hold[1]), w, h, p))
}

/// Two labelled bars for a master section.
pub fn stereo_labelled(m: &Meter, h: f32, w: f32, p: &Palette) -> El {
    row().gap(6.0).children((0..2).map(|k| {
        col().gap(6.0).items_center().child(bar(&m.level[k], Some(&m.hold[k]), w, h, p)).child(text(if k == 0 { "L" } else { "R" }).font(MONO).color(FAINT()))
    }))
}

/// A thin horizontal bar of the louder channel, for track headers.
pub fn horizontal(level: &Level, w: f32, h: f32, color: Color) -> El {
    el().w(w).h(h).radius(h / 2.0).clip_rounded(h / 2.0).fill(fg(0.06)).child(
        el().absolute(0.0, 0.0)
            .size(w, h)
            .radius(h / 2.0)
            .linear_gradient(std::f32::consts::FRAC_PI_2, [(0.0, color.alpha(0.85)), (0.8, color.mix(TEXT(), 0.4)), (1.0, AMBER())])
            .live_offset(&level.bind(Axis::Horizontal, w)),
    )
}

/// A vertical bar for one value, such as a spectrum band.
pub fn column(level: &Level, h: f32, color: Color) -> El {
    el().grow(1.0).h(h).radius(3.0).clip_rounded(3.0).child(
        el().absolute(0.0, 0.0).w_full().h(h).radius(3.0).linear_gradient(std::f32::consts::PI, [(0.0, color), (1.0, color.alpha(0.2))]).live_offset(&level.bind(Axis::Vertical, h)),
    )
}
