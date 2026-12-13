use crate::{app::State, kit, theme::*};
use daw_core::{Input, instrument::note_name};
use rune_ui::{El, PopupItem, PopupMenu, el, row, text};

pub(crate) const WIDTH: f32 = 148.0;

#[derive(Default)]
pub(crate) struct Tuner {
    in_tune: bool,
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
    pub(crate) fn tuning(&self) -> bool {
        self.settings.tuner_enabled && !self.settings.hide_tuner
    }
    fn enable_tuner(&mut self, on: bool) {
        self.settings.tuner_enabled = on;
        if on {
            self.settings.hide_tuner = false;
        }
        self.tuner.reset();
        if let Some(e) = &self.engine {
            e.tune_input(None);
        }
        self.save_settings();
    }
    pub(crate) fn toggle_tuner(&mut self) {
        self.enable_tuner(!self.tuning());
    }
    pub(crate) fn show_tuner(&mut self, visible: bool) {
        self.settings.hide_tuner = !visible;
        if visible {
            self.save_settings();
        } else {
            self.enable_tuner(false);
        }
    }
    pub(crate) fn poll_tuner(&mut self, t: f64) -> bool {
        if self.tuning() {
            let reference = self.settings.tuner_reference.unwrap_or(440).clamp(430, 450);
            let changed = self.tuner.poll(self.engine.as_ref(), self.settings.tuner_input.unwrap_or(0), reference, t);
            let cents = self.tuner.pitch.zip(self.tuner.note).map(|(hz, n)| 100.0 * (69.0 + 12.0 * (hz / reference as f32).log2() - n as f32));
            return changed | self.tuner.update_lock(cents, self.settings.tuner_tolerance.unwrap_or(2));
        }
        if self.tuner.from.is_some() {
            self.tuner.reset();
            if let Some(e) = &self.engine {
                e.tune_input(None);
            }
            return true;
        }
        false
    }
}

fn shown_cents(c: f32) -> f32 {
    (c * 10.0).round() / 10.0
}

impl Tuner {
    pub(crate) fn demo_note(&mut self) {
        self.pitch=Some(20.615);
        self.note=Some(16);
        self.in_tune=true;
        self.due=f64::INFINITY;
    }

    fn update_lock(&mut self, cents: Option<f32>, tolerance: u8) -> bool {
        let was = self.in_tune;
        let threshold = tolerance.min(25) as f32 + if was && tolerance > 0 { 1.0 } else { 0.0 };
        self.in_tune = cents.is_some_and(|c| shown_cents(c).abs() <= threshold);
        was != self.in_tune
    }
    fn reset(&mut self) {
        self.pitch = None;
        self.in_tune = false;
        self.from = None;
        self.worker = None;
        self.note = None;
        self.last = 0;
        self.due = 0.0;
    }

    pub fn poll(&mut self, engine: Option<&daw_engine::Engine>, channel: usize, reference: u16, t: f64) -> bool {
        if t < self.due {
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

fn choices(s: &State) -> PopupMenu {
    let count = s.engine.as_ref().map_or(0, |e| e.input_channels());
    let reference = s.settings.tuner_reference.unwrap_or(440).clamp(430, 450);
    let mut menu = PopupMenu::new().item(PopupItem::new("off", "Off").checked(!s.tuning())).separator();
    let selected = s.settings.tuner_input.unwrap_or(0);
    for i in 0..count {
        menu = menu.item(PopupItem::new(i.to_string(), label(s, i)).checked(s.tuning() && i == selected));
    }
    if count == 0 {
        menu = menu.item(PopupItem::new("audio", "No input · Audio settings…"));
    } else if selected >= count {
        menu = menu.item(PopupItem::new("missing", format!("{} unavailable", label(s, selected))).enabled(false));
    }
    let tolerance = s.settings.tuner_tolerance.unwrap_or(2).min(25);
    let window =
        (0u8..=25).fold(PopupMenu::new(), |m, i| m.item(PopupItem::new(format!("tol-{i}"), format!("\u{b1}{i} cents")).checked(i == tolerance)));
    let calibration =
        (430..=450).fold(PopupMenu::new(), |m, i| m.item(PopupItem::new(format!("a-{i}"), format!("{i} Hz")).checked(i == reference)));
    menu.separator()
        .submenu(format!("In tune \u{b7} \u{b1}{tolerance} cents"), window)
        .submenu(format!("A4 · {reference} Hz"), calibration)
        .item(PopupItem::new("hide", "Hide tuner"))
}

fn choose(s: &mut State, id: &str) {
    match id {
        "off" => s.enable_tuner(false),
        "hide" => s.show_tuner(false),
        "audio" => s.open_audio_settings(),
        _ if id.starts_with("tol-") => {
            s.settings.tuner_tolerance = id[4..].parse().ok();
            s.tuner.in_tune = false;
            s.save_settings();
        }
        _ if id.starts_with("a-") => {
            s.settings.tuner_reference = id[2..].parse().ok();
            s.tuner.note = None;
            s.save_settings();
        }
        _ => {
            if let Ok(channel) = id.parse() {
                s.settings.tuner_input = Some(channel);
                s.enable_tuner(true);
            }
        }
    }
}

pub(crate) fn view(s: &State) -> Option<El> {
    if s.settings.hide_tuner {
        return None;
    }
    let t = &s.tuner;
    let enabled = s.tuning();
    let input = s.settings.tuner_input.unwrap_or(0);
    let available = s.engine.as_ref().is_some_and(|e| input < e.input_channels());
    let reference = s.settings.tuner_reference.unwrap_or(440).clamp(430, 450);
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
    let detail = if !enabled {
        "Off".into()
    } else if !available {
        "No input".into()
    } else {
        t.pitch.map_or_else(|| label(s, input), |hz| format!("{} · {hz:.2} Hz", label(s, input)))
    };
    let face = if let (Some(n), Some(c)) = (note, cents) {
        row()
            .center_y()
            .w(WIDTH - 20.0)
            .justify_between()
            .child(text(note_name(n)).key("tuner-note").font(MONO_BIG).color(color))
            .child(text(if c == 0.0 { "0.0 ct".to_string() } else { format!("{c:+.1} ct") }).font(MONO_MID).color(color))
    } else {
        row()
            .w(WIDTH - 20.0)
            .center()
            .gap(6.0)
            .child(kit::dot(color, 5.0))
            .child(text(if enabled && !available { "No input" } else { "Tuner" }).font(NAME).color(color))
    };
    let scale = row()
        .size(WIDTH - 20.0, 14.0)
        .justify_between()
        .center_y()
        .children((-10i32..=10).map(|i| el().w(1.0).h(if i % 5 == 0 { 13.0 } else { 6.0 }).fill(if i == 0 { color } else { fg(0.25) })))
        .children(cents.map(|c| {
            el().absolute(62.0 + c.clamp(-50.0, 50.0) * 1.24, 0.0).size(4.0, 14.0).radius(1.5).fill(color).box_shadow(glow(color, 4.0, 0.7))
        }));
    Some(rune_ui::col().key("tuner").size(WIDTH, crate::views::toolbar::READOUT_H).center().gap(4.0).fill(WELL()).hover_fill(fg(0.07))
        .radius(11.0).border(1.0,if enabled {color.alpha(0.4)}else{fg(0.07)})
        .role("button").label(format!("Tuner · {detail}"))
        .help(format!("Tuner · {detail} · A4 {reference} Hz\nLeft is flat, right is sharp. Click to switch on or off. Right-click for input and calibration."))
        .child(face).child(scale)
        .on_press(|s:&mut State|s.toggle_tuner())
        .on_secondary_press(|s:&mut State,at,tx:&mut rune_ui::Tx|{
            tx.popup_menu(choices(s),at,|s:&mut State,picked,_|if let Some(id)=picked {choose(s,id)});
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn green_range_is_adjustable_with_one_cent_of_hysteresis() {
        let mut t = Tuner::default();
        assert!(t.update_lock(Some(-0.049), 0));
        assert!(t.in_tune);
        assert!(t.update_lock(Some(0.051), 0));
        assert!(!t.in_tune);
        assert!(!t.update_lock(Some(2.1), 2));
        assert!(t.update_lock(Some(-2.0), 2));
        assert!(!t.update_lock(Some(2.9), 2));
        assert!(t.update_lock(Some(3.1), 2));
        assert!(!t.in_tune);
        assert!(t.update_lock(Some(9.9), 10));
        assert!(t.update_lock(None, 10));
        assert!(!t.in_tune);
    }
    #[test]
    fn raw_input_worker_locks_to_e_zero_without_monitoring() {
        let (mut e, _) = daw_engine::Engine::offline(&Default::default(), 48000);
        let mut t = Tuner::default();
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
        choose(&mut s, "tol-0");
        s.toggle_tuner();
        let mut rt = crate::cursor::window(s);
        rt.frame(0.1);
        assert!(crate::cursor::rect(&rt, "tuner")[2] > 80.0);
        let before = crate::cursor::rect(&rt, "toolbar")[3];
        choose(&mut rt.state, "off");
        assert!(!rt.state.tuning() && !rt.state.settings.hide_tuner);
        choose(&mut rt.state, "1");
        assert!(rt.state.tuning());
        choose(&mut rt.state, "hide");
        assert!(!rt.state.tuning() && rt.state.settings.hide_tuner);
        assert!(view(&rt.state).is_none());
        rt.state.show_tuner(true);
        rt.frame(0.2);
        assert_eq!(crate::cursor::rect(&rt, "toolbar")[3], before);
        assert_eq!(rt.state.project, project);
        let path = daw_core::scratch::path("tuner-settings.yaml");
        rt.state.settings.save(&path).unwrap();
        let loaded = daw_core::settings::Settings::load(&path);
        assert_eq!(loaded.tuner_tolerance, Some(0));
        assert_eq!((loaded.tuner_input, loaded.tuner_reference), (Some(1), Some(442)));
        let _ = std::fs::remove_file(path);
    }
}
