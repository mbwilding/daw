//! Shared tuner detection worker and readout for the application and exported plugins.
use crate::{kit, kit::icon::LEFT, theme::*};
use daw_core::instrument::note_name;
use rune_ui::{El, col, el, row, text};

#[derive(Default)]
pub struct Meter {
    pub in_tune: bool,
    worker: Option<Worker>,
    pub note: Option<i32>,
    from: Option<usize>,
    last: usize,
    due: f64,
    stale: f64,
    pub pitch: Option<f32>,
}

// Keep detection off both the input callback and the UI thread. A slow
// detector drops stale snapshots rather than building a backlog.
struct Worker {
    send: std::sync::mpsc::SyncSender<(Vec<f32>, u32, usize)>,
    recv: std::sync::mpsc::Receiver<Option<f32>>,
}

impl Worker {
    fn start() -> Option<Self> {
        let (send, rx) = std::sync::mpsc::sync_channel::<(Vec<f32>, u32, usize)>(1);
        let (tx, recv) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("input-tuner".into())
            .spawn(move || {
                let mut tracker = daw_dsp::pitch::Tracker::default();
                let mut last = None;
                while let Ok((samples, rate, end)) = rx.recv() {
                    let dt = end.saturating_sub(last.replace(end).unwrap_or(end)) as f32 / rate.max(1) as f32;
                    if dt > 1.0 { tracker = Default::default(); }
                    if tx.send(tracker.update_elapsed(&samples, rate, dt)).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self { send, recv })
    }
}

fn shown_cents(c: f32) -> f32 {
    (c * 10.0).round() / 10.0
}

impl Meter {
    pub fn active(&self) -> bool { self.from.is_some() }

    pub fn demo_note(&mut self) {
        self.pitch = Some(20.615);
        self.note = Some(16);
        self.in_tune = true;
        self.due = f64::INFINITY;
    }

    pub fn calibrate(&mut self, reference: u16, tolerance: u8) -> bool {
        let cents = self.pitch.zip(self.note).map(|(hz, n)| 100.0 * (69.0 + 12.0 * (hz / reference as f32).log2() - n as f32));
        self.update_lock(cents, tolerance)
    }

    pub fn update_lock(&mut self, cents: Option<f32>, tolerance: u8) -> bool {
        let was = self.in_tune;
        let hold = match tolerance { 0 => 0.0, 1 => 0.2, _ => 1.0 };
        let threshold = tolerance.min(25) as f32 + if was { hold } else { 0.0 };
        self.in_tune = cents.is_some_and(|c| shown_cents(c).abs() <= threshold);
        was != self.in_tune
    }
    pub fn reset(&mut self) {
        self.pitch = None;
        self.in_tune = false;
        self.from = None;
        self.worker = None;
        self.note = None;
        self.last = 0;
        self.due = 0.0;
    }

    pub fn analyze(&mut self, reference: u16, t: f64, end: usize, rate: u32, read: impl FnOnce(usize) -> (usize, Vec<f32>)) -> bool {
        if end < self.last {
            self.reset();
        }
        let new = self.from.is_none();
        let from = *self.from.get_or_insert(end);
        if new {
            self.worker = Worker::start();
        }
        let Some(worker) = &self.worker else { return new };
        let prev = self.pitch;
        // Rate-limit new analyses, but show a result as soon as it arrives.
        if t >= self.due && end != self.last {
            let (at, samples) = read(from);
            self.last = at;
            self.due = t + 0.04;
            self.stale = t + 0.25;
            let _ = worker.send.try_send((samples, rate, at));
        }
        if let Some(pitch) = worker.recv.try_iter().last() {
            self.pitch = pitch;
        }
        if t > self.stale {
            self.pitch = None;
        }
        self.note = self.pitch.map(|hz| {
            let n = 69.0 + 12.0 * (hz / reference as f32).log2();
            self.note.filter(|&last| (n - last as f32).abs() <= 0.535).unwrap_or_else(|| (n.round() as i32).clamp(0, 127))
        });
        new || self.pitch != prev
    }
}

pub fn reading(reference: u16, t: &Meter, enabled: bool, available: bool) -> (Option<u8>, Option<f32>, rune_ui::Color) {
    let midi = t.pitch.map(|hz| 69.0 + 12.0 * (hz / reference as f32).log2());
    let note = midi.map(|n| t.note.unwrap_or(n.round() as i32) as u8);
    let cents = midi.zip(note).map(|(n, key)| shown_cents((n - key as f32) * 100.0));
    let color = match cents {
        Some(_) if t.in_tune => hex(0x48E68A),
        Some(_) => hex(0xFF586D),
        None if enabled && !available => AMBER(),
        None if enabled => CYAN(),
        _ => DIM(),
    };
    (note, cents, color)
}

pub fn arrows(cents: Option<f32>, locked: bool) -> (bool, bool) {
    (cents.is_some_and(|c| locked || c < 0.0), cents.is_some_and(|c| locked || c > 0.0))
}

pub fn gauge(width: f32, height: f32, cents: Option<f32>, color: rune_ui::Color) -> El {
    let needle = if height > 20.0 { 5.0 } else { 4.0 };
    row().size(width, height).justify_between().center_y()
        .children((-10i32..=10).map(|i| el().w(if i == 0 { 2.0 } else { 1.0 })
            .h(height * if i % 5 == 0 { 0.94 } else { 0.43 }).fill(if i == 0 { color } else { fg(0.25) })))
        .children(cents.map(|c| el().absolute((width - needle) * (0.5 + c.clamp(-50.0, 50.0) / 100.0), 0.0)
            .size(needle, height).radius(1.5).fill(color).box_shadow(glow(color, 4.0, 0.7))))
}

pub fn display(reference: u16, t: &Meter, width: f32, h: f32, available: bool, idle: &str) -> El {
    let size = (h * 0.26).clamp(44.0, 120.0).min(width * 0.17);
    let (note, cents, color) = reading(reference, t, true, available);
    let (raise, lower) = arrows(cents, t.in_tune);
    let light = |on| if on { hex(0x48E68A) } else { fg(0.12) };
    let value = match (t.pitch, cents) {
        (Some(hz), Some(c)) => format!("{hz:.2} Hz    {c:+.1} ct"),
        _ => idle.into(),
    };
    let marks = row().w(width).justify_between().children(["-50", "-25", "0", "+25", "+50"].map(|n| text(n).font(MONO).color(DIM())));
    let face = row().center_y().gap(size * 0.2)
        .child(kit::icon::PLAY.el(size * 0.68, light(raise)).key("tuner-raise"))
        .child(row().w(size * 2.5).center().child(text(note.map(note_name).unwrap_or_else(|| "--".into()))
            .key("tuner-large-note").font(rune_ui::TextStyle::new(size, 650.0).mono()).color(color)))
        .child(LEFT.el(size * 0.68, light(lower)).key("tuner-lower"));
    col().w_full().grow(1.0).center().gap(6.0)
        .child(marks).child(gauge(width, (h * 0.14).clamp(24.0, 72.0), cents, color).key("tuner-large-gauge"))
        .child(face).child(text(value).font(MONO_MID).color(TEXT_2()))
}
