use crate::{app::State, kit, theme::*};
use daw_core::{Input, instrument::note_name};
use rune_ui::{El, PopupItem, PopupMenu, el, row, text};

#[derive(Default)]
pub(crate) struct Tuner {
    pub open: bool,
    worker: Option<Worker>,
    note: Option<i32>,
    from: Option<usize>,
    last: usize,
    due: f64,
    stale: f64,
    pitch: Option<f32>,
}

// Keep detection off both the input callback and the UI thread. A slow
// detector drops stale snapshots rather than building a backlog.
struct Worker {
    send: std::sync::mpsc::SyncSender<(Vec<f32>, u32)>,
    recv: std::sync::mpsc::Receiver<Option<f32>>,
}

impl Worker {
    fn start() -> Option<Self> {
        let (send, rx) = std::sync::mpsc::sync_channel::<(Vec<f32>, u32)>(1);
        let (tx, recv) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("input-tuner".into())
            .spawn(move || {
                let mut tracker = daw_dsp::pitch::Tracker::default();
                while let Ok((samples, rate)) = rx.recv() {
                    if tx.send(tracker.update(&samples, rate)).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self { send, recv })
    }
}

impl State {
    pub(crate) fn toggle_tuner(&mut self) {
        self.tuner.open = !self.tuner.open;
        self.tuner.reset();
        if !self.tuner.open
            && let Some(e) = &self.engine
        {
            e.tune_input(None);
        }
    }
}

impl Tuner {
    fn reset(&mut self) {
        self.pitch = None;
        self.from = None;
        self.worker = None;
        self.note = None;
        self.last = 0;
        self.due = 0.0;
    }

    pub fn poll(&mut self, engine: Option<&daw_engine::Engine>, channel: usize, reference: u16, t: f64) -> bool {
        if !self.open || t < self.due {
            return false;
        }
        self.due = t + 0.04;
        let Some(e) = engine else {
            let dirty = self.from.is_some();
            self.reset();
            return dirty;
        };
        if channel >= e.input_channels() {
            e.tune_input(None);
            let dirty = self.from.is_some();
            self.reset();
            return dirty;
        }
        let end = e.tune_input(Some(channel));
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
        if end != self.last {
            self.last = end;
            self.stale = t + 0.25;
            let _ = worker.send.try_send((e.tuner_samples(from).1, e.sample_rate() as u32));
        }
        if let Some(pitch) = worker.recv.try_iter().last() {
            self.pitch = pitch;
        }
        if t > self.stale {
            self.pitch = None;
        }
        self.note = self.pitch.map(|hz| {
            let n = 69.0 + 12.0 * (hz / reference as f32).log2();
            self.note.filter(|&last| (n - last as f32).abs() <= 0.535).unwrap_or(n.round() as i32)
        });
        new || self.pitch != prev
    }
}

fn label(s: &State, i: usize) -> String {
    s.input_label(&Input::Audio { channel: i as u16, stereo: false })
}

pub(crate) fn view(s: &State) -> Option<El> {
    let t = &s.tuner;
    if !t.open {
        return None;
    }
    let count = s.engine.as_ref().map_or(0, |e| e.input_channels());
    let reference = s.settings.tuner_reference.unwrap_or(440).clamp(430, 450);
    let channel = s.settings.tuner_input.unwrap_or(0);
    let input = kit::picker(
        "tune-input",
        &if count == 0 {
            "No input".into()
        } else if channel >= count {
            "Unavailable".into()
        } else {
            label(s, channel)
        },
        146.0,
        move |s: &State| (0..count).fold(PopupMenu::new(), |m, i| m.item(PopupItem::new(i.to_string(), label(s, i)).checked(i == channel))),
        |s: &mut State, id| {
            if let Ok(i) = id.parse() {
                s.settings.tuner_input = Some(i);
                s.tuner.reset();
                s.save_settings();
            }
        },
    );
    let calibration = kit::picker(
        "tune-a",
        &format!("A4  {reference} Hz"),
        112.0,
        move |_| (430..=450).fold(PopupMenu::new(), |m, i| m.item(PopupItem::new(i.to_string(), format!("{i} Hz")).checked(i == reference))),
        |s: &mut State, id| {
            s.settings.tuner_reference = id.parse().ok();
            s.tuner.note = None;
            s.save_settings();
        },
    );
    let midi = t.pitch.map(|hz| 69.0 + 12.0 * (hz / reference as f32).log2());
    let cents = midi.map_or(0.0, |n| (n - t.note.map_or(n.round(), |key| key as f32)) * 100.0);
    let color = if cents.abs() <= 2.0 { TEAL() } else { AMBER() };
    let ticks = row()
        .w(208.0)
        .h(28.0)
        .center_y()
        .justify_between()
        .children((-10i32..=10).map(|i| el().w(2.0).h(if i % 5 == 0 { 20.0 } else { 9.0 }).fill(if i == 0 { TEAL() } else { fg(0.24) })))
        .children(midi.map(|_| {
            el().absolute(102.0 + cents.clamp(-50.0, 50.0) * 2.04, 1.0).size(4.0, 26.0).radius(2.0).fill(color).box_shadow(glow(color, 5.0, 0.8))
        }));
    Some(kit::scroll_bar_x(
        row()
            .w_full()
            .scroll_x()
            .h(48.0)
            .pb(5.0)
            .center_y()
            .gap(8.0)
            .px(12.0)
            .child(input)
            .child(
                text(midi.map_or_else(|| "—".into(), |n| note_name(t.note.unwrap_or(n.round() as i32) as u8))).font(TITLE).w(46.0).color(TEXT()),
            )
            .child(text("Flat").font(SMALL).color(if cents < -2.0 { color } else { DIM() }))
            .child(ticks)
            .child(text("Sharp").font(SMALL).color(if cents > 2.0 { color } else { DIM() }))
            .child(
                text(t.pitch.map_or_else(|| "Play or sing".into(), |hz| format!("{cents:+.1} ct   {hz:.2} Hz")))
                    .w(162.0)
                    .font(MONO)
                    .color(if midi.is_some() { color } else { DIM() }),
            )
            .child(calibration)
            .child(kit::text_button("close-tune", "Close", None).on_press(|s: &mut State| s.toggle_tuner())),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn raw_input_worker_locks_to_e_zero_without_monitoring() {
        let (mut e, _) = daw_engine::Engine::offline(&Default::default(), 48000);
        let mut t = Tuner { open: true, ..Default::default() };
        let samples: Vec<_> = (0..16000).map(|j| (j as f32 * std::f32::consts::TAU * 20.602 / 48000.0).sin()).collect();
        e.offline_input(&[0.0], 1, None);
        t.poll(Some(&e), 0, 440, 0.0);
        for i in 1..=60 {
            e.offline_input(&samples, 1, None);
            t.poll(Some(&e), 0, 440, i as f64 * 0.05);
            if t.pitch.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(12));
        }
        assert_eq!(t.note, Some(16));
        assert!((t.pitch.unwrap() - 20.602).abs() < 0.01);
    }

    #[test]
    fn tuner_is_independent_of_the_project_and_persists_calibration() {
        let mut s = State::new();
        let project = s.project.clone();
        s.settings.tuner_input = Some(1);
        s.settings.tuner_reference = Some(442);
        s.toggle_tuner();
        let mut rt = crate::cursor::window(s);
        rt.frame(0.1);
        assert!(crate::cursor::rect(&rt, "tune-input")[2] > 80.0);
        assert_eq!(rt.state.project, project);
        let path = daw_core::scratch::path("tuner-settings.yaml");
        rt.state.settings.save(&path).unwrap();
        let loaded = daw_core::settings::Settings::load(&path);
        assert_eq!((loaded.tuner_input, loaded.tuner_reference), (Some(1), Some(442)));
        let _ = std::fs::remove_file(path);
    }
}
