//! Stereo image for master channels 1/2. The analyzer tap supplies aligned
//! samples. Only a visible panel renders the density plot, at most 30 times/s.
use crate::{kit::well, theme::*};
use rune_ui::{El, Live, LiveText, Pixels, Shape, canvas, el, row, text};
use std::cell::Cell;

const SIZE: usize = 320;
const CENTER: f32 = (SIZE - 1) as f32 * 0.5;

pub(crate) struct Scope {
    trace: Pixels,
    rgba: Vec<u8>,
    density: Vec<[u32; 4]>,
    touched: Vec<usize>,
    side: LiveText,
    positions: [(Live<[f32; 2]>, Cell<f32>); 2],
    correlation: Cell<Option<f32>>,
    gain: f32,
    due: f64,
}

fn project([l, r]: [f32; 2]) -> (f32, f32) {
    ((r - l) * 0.5, (l + r) * 0.5)
}

impl Scope {
    pub fn new() -> Self {
        Self {
            trace: Pixels::new(),
            rgba: Vec::new(),
            density: Vec::new(),
            touched: Vec::new(),
            side: LiveText::new("Side --"),
            positions: std::array::from_fn(|_| (Live::new([-12.0, 0.0]), Cell::default())),
            correlation: Cell::default(),
            gain: 0.0,
            due: 0.0,
        }
    }

    pub fn update(&mut self, engine: &daw_engine::Engine, t: f64, correlation: f32, plain: bool) {
        if t < self.due {
            return;
        }
        let mut pairs = [[0.0; 4]; 4096];
        if engine.stereo_trace(&mut pairs) {
            self.draw(&pairs, correlation, plain);
            self.due = t + 1.0 / 30.0;
        }
    }

    fn position(&self) {
        for (position, width) in &self.positions {
            let offset = self.correlation.get().map_or(-12.0, |c| (width.get() - 4.0) * (c + 1.0) * 0.5);
            position.set([offset, 0.0]);
        }
    }

    pub fn draw(&mut self, pairs: &[[f32; 4]; 4096], correlation: f32, plain: bool) {
        let (mut side, mut total, mut peak) = (0.0, 0.0, 0.0f32);
        for &sample in pairs {
            let (x, y) = project([sample[0], sample[1]]);
            let power = x * x + y * y;
            side += x * x;
            total += power;
            peak = peak.max(power);
        }
        let signal = total.is_finite() && total > 1e-8;
        if !signal && self.correlation.get().is_none() {
            return;
        }
        self.correlation.set(signal.then_some(correlation.clamp(-1.0, 1.0)));
        self.position();
        self.rgba.resize(SIZE * SIZE * 4, 0);
        self.rgba.fill(0);
        if signal {
            self.side.set(format!("Side {:.0}%", 100.0 * side / total));
            // Instant attack, slower release keeps soft passages legible.
            self.gain = (self.gain * 0.93).max(peak.sqrt()).max(0.002);
            let scale = (CENTER - 2.0) / self.gain;
            self.density.resize(SIZE * SIZE, [0; 4]);
            for (i, &sample) in pairs.iter().enumerate() {
                let (x, y) = project([sample[0], sample[1]]);
                let (x, y) = (x * scale, y * scale);
                if x * x + y * y < 0.1 {
                    continue;
                }
                let tint = if plain {
                    [35, 219, 248]
                } else {
                    let [_, _, low, high] = sample;
                    let mid = (1.0 - low - high).max(0.0);
                    [
                        255.0 * low + 36.0 * mid + 178.0 * high,
                        155.0 * low + 228.0 * mid + 126.0 * high,
                        66.0 * low + 217.0 * mid + 255.0 * high,
                    ]
                    .map(|v| v as u8)
                };
                let (x, y) = (CENTER + x, CENTER - y);
                let weight = 200.0 + i as f32 * (320.0 / pairs.len() as f32);
                for (dy, wy) in [1.0 - y.fract(), y.fract()].into_iter().enumerate() {
                    for (dx, wx) in [1.0 - x.fract(), x.fract()].into_iter().enumerate() {
                        // Mix all samples that land in a pixel. A nearly transparent
                        // late sample used to recolor the entire earlier trace.
                        let alpha = (weight * wx * wy).round() as u32;
                        if alpha == 0 { continue }
                        let at = (y as usize + dy) * SIZE + x as usize + dx;
                        let sum = &mut self.density[at];
                        if sum[3] == 0 { self.touched.push(at); }
                        for k in 0..3 { sum[k] += tint[k] as u32 * alpha; }
                        sum[3] += alpha;
                    }
                }
            }
            for at in self.touched.drain(..) {
                let sum = std::mem::take(&mut self.density[at]);
                let pixel = &mut self.rgba[at * 4..at * 4 + 4];
                for k in 0..3 { pixel[k] = ((sum[k] + sum[3] / 2) / sum[3]) as u8; }
                pixel[3] = sum[3].min(255) as u8;
            }
        } else {
            self.side.set("Side --");
            self.gain = 0.0;
        }
        self.rgba = self.trace.replace(SIZE as u32, SIZE as u32, std::mem::take(&mut self.rgba));
    }

    pub fn view(&self, width: f32, height: f32, correlation: &LiveText, floating: bool, toggle: El) -> El {
        let inner = width - 24.0;
        let (position, meter_width) = &self.positions[usize::from(floating)];
        if meter_width.replace(inner) != inner {
            self.position();
        }
        let d = inner.min(height - 118.0).max(96.0);
        let grid = Shape::new()
            .stroke_svg(
                "M50 1A49 49 0 1 0 50 99A49 49 0 1 0 50 1Z M50 25A25 25 0 1 0 50 75A25 25 0 1 0 50 25Z",
                0.6,
                rune_ui::LineCap::Round,
                fg(0.13),
            )
            .stroke_svg("M1 50H99M50 1V99M15 15L85 85M85 15L15 85", 0.5, rune_ui::LineCap::Round, fg(0.18));
        let plot = el().key("stereo-scope").size(d, d)
            .child(canvas(grid.view_box(100.0, 100.0)).size(d, d))
            .child(el().absolute(0.0, 0.0).size(d, d).pixels(&self.trace))
            .child(text("L").absolute(1.0, 0.0).font(MONO).color(DIM()))
            .child(text("R").absolute(d - 9.0, 0.0).font(MONO).color(DIM()))
            .help("Vertical is mono. Diagonals show left and right. Horizontal is opposite polarity. Side is the percentage of stereo energy in the difference signal.");
        let bar = row()
            .w(inner)
            .h(8.0)
            .clip_rounded(4.0)
            .child(el().grow(1.0).h_full().fill(hex(0xF66369).alpha(0.52)))
            .child(el().grow(1.0).h_full().fill(TEAL().alpha(0.38)))
            .child(el().absolute(inner * 0.5, 0.0).size(1.0, 8.0).fill(fg(0.65)))
            .child(el().absolute(0.0, 0.0).size(4.0, 8.0).fill(TEXT()).live_offset(position))
            .help("Phase correlation. Negative values warn of cancellation when summed to mono.");
        well()
            .key("master-image")
            .w(width)
            .px(12.0)
            .py(10.0)
            .gap(5.0)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .gap(4.0)
                    .child(text(if width < 212.0 { "Image" } else { "Stereo image" }).font(SMALL).color(TEXT_2()).grow(1.0))
                    .child(text("Side 100%").w(62.0).font(MONO).color(CYAN()).live_text(&self.side))
                    .child(toggle),
            )
            .child(row().w_full().grow(1.0).center().child(plot))
            .child(bar)
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .center_y()
                    .child(text("-1").font(MONO).color(hex(0xF66369)))
                    .child(text("Phase").font(MONO).color(DIM()))
                    .child(text("+0.00").key("phase").font(MONO).color(TEXT()).live_text(correlation))
                    .child(text("+1").font(MONO).color(TEAL())),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_single_treble_sample_cannot_recolor_a_dense_bass_trace() {
        let mut scope = Scope::new();
        for [l, r] in [[1., 0.], [0., 1.], [1., 1.], [1., -1.]] {
            let mut pairs = [[l, r, 1., 0.]; 4096];
            pairs[4095] = [l, r, 0., 1.];
            scope.draw(&pairs, 0., false);
            let pixels = scope.trace.rgba();
            let peak = pixels.as_chunks::<4>().0.iter().max_by_key(|p| p[3]).unwrap();
            assert_eq!(*peak, [255, 155, 66, 255]);
            scope.draw(&pairs, 0., true);
            assert!(scope.trace.rgba().as_chunks::<4>().0.iter().any(|p| *p == [35, 219, 248, 255]));
        }
    }

    #[test]
    fn stereo_axes_and_cancellation_follow_simultaneous_samples() {
        assert_eq!(project([1., 1.]), (0., 1.));
        assert_eq!(project([-1., 1.]), (1., 0.));
        assert_eq!(project([1., 0.]), (-0.5, 0.5));
        assert_eq!(project([0., 1.]), (0.5, 0.5));
        let mut s = Scope::new();
        s.draw(&[[0.4, 0.4, 1., 0.]; 4096], 1., false);
        assert!(s.trace.rgba().as_chunks::<4>().0.iter().any(|p| p[3] > 0));
        s.draw(&[[0.; 4]; 4096], 0., false);
        assert!(s.trace.rgba().iter().all(|b| *b == 0));
    }
}
