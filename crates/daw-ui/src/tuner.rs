use crate::{app::State, kit, theme::*};
use daw_core::{Input, instrument::note_name};
use rune_ui::{Cx, El, PopupItem, PopupMenu, SharedWindowSpec, Tx, WindowHandle, WindowOptions, col, el, row, text};

pub(crate) const DEFAULT_TOLERANCE: u8 = 1;
pub(crate) const PIN: kit::icon::Icon = kit::icon::Icon { paths: &["M8 3h8M9 3v7l-4 5h14l-4-5V3M12 15v6"], filled: false };
const LEFT: kit::icon::Icon = kit::icon::Icon { paths: &["M16 5L5 12l11 7z"], filled: true };

pub(crate) const WIDTH: f32 = 148.0;

#[derive(Default)]
pub(crate) struct Tuner {
    window: Option<WindowHandle>,
    pinned: bool,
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

impl State {
    pub(crate) fn tuning(&self) -> bool {
        self.settings.tuner_enabled && !self.settings.hide_tuner
    }
    fn enable_tuner(&mut self, on: bool) {
        if !on { self.tuner.close(); }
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
            return changed | self.tuner.update_lock(cents, self.settings.tuner_tolerance.unwrap_or(DEFAULT_TOLERANCE));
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
    fn close(&mut self) {
        if let Some(handle) = self.window.take() { handle.close(); }
        self.pinned = false;
    }

    fn pin(&mut self) {
        self.pinned = !self.pinned;
        if let Some(handle) = &self.window { handle.set_always_on_top(self.pinned); }
    }

    pub(crate) fn demo_note(&mut self) {
        self.pitch=Some(20.615);
        self.note=Some(16);
        self.in_tune=true;
        self.due=f64::INFINITY;
    }

    fn update_lock(&mut self, cents: Option<f32>, tolerance: u8) -> bool {
        let was = self.in_tune;
        let hold = match tolerance { 0 => 0.0, 1 => 0.2, _ => 1.0 };
        let threshold = tolerance.min(25) as f32 + if was { hold } else { 0.0 };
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
        // Rate-limit new analyses, but show a result as soon as it arrives.
        if t >= self.due && end != self.last {
            let (at, samples) = e.tuner_samples(from);
            self.last = at;
            self.due = t + 0.04;
            self.stale = t + 0.25;
            let _ = worker.send.try_send((samples, e.sample_rate() as u32, at));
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

pub(crate) fn label(s: &State, i: usize) -> String {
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
    let tolerance = s.settings.tuner_tolerance.unwrap_or(DEFAULT_TOLERANCE).min(25);
    let window =
        (0u8..=25).fold(PopupMenu::new(), |m, i| m.item(PopupItem::new(format!("tol-{i}"), format!("\u{b1}{i} cents")).checked(i == tolerance)));
    let calibration =
        (430..=450).fold(PopupMenu::new(), |m, i| m.item(PopupItem::new(format!("a-{i}"), format!("{i} Hz")).checked(i == reference)));
    menu.separator()
        .submenu(format!("In tune \u{b7} \u{b1}{tolerance} cents"), window)
        .submenu(format!("A4 · {reference} Hz"), calibration)
        .item(PopupItem::new("hide", "Hide tuner"))
}

pub(crate) fn choose(s: &mut State, id: &str) {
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

fn reading(s: &State) -> (Option<u8>, Option<f32>, rune_ui::Color) {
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
    (note, cents, color)
}

fn expand(s: &mut State, tx: &mut Tx) {
    if !s.tuning() { s.enable_tuner(true); }
    if let Some(window) = &s.tuner.window {
        window.focus();
        return;
    }
    let mut options = WindowOptions::default();
    options.min_size = Some((380.0, 236.0));
    let spec = SharedWindowSpec::new("tuner-window", "Tuner", (564.0, 288.0), expanded)
        .titlebar(rune_ui::Titlebar::new(60.0).own_frame(true))
        .options(options)
        .centered()
        .on_key_capture(|s, key, _| {
            if key.key != rune_ui::Key::Escape { return false; }
            s.tuner.close();
            true
        })
        .on_close(|s, _| {
            s.tuner.window = None;
            s.tuner.pinned = false;
        });
    s.tuner.window = Some(tx.open_shared_window(spec));
}

fn arrows(cents: Option<f32>, locked: bool) -> (bool, bool) {
    (cents.is_some_and(|c| locked || c < 0.0), cents.is_some_and(|c| locked || c > 0.0))
}

fn gauge(width: f32, height: f32, cents: Option<f32>, color: rune_ui::Color) -> El {
    let needle = if height > 20.0 { 5.0 } else { 4.0 };
    row().size(width, height).justify_between().center_y()
        .children((-10i32..=10).map(|i| el().w(if i == 0 { 2.0 } else { 1.0 })
            .h(height * if i % 5 == 0 { 0.94 } else { 0.43 }).fill(if i == 0 { color } else { fg(0.25) })))
        .children(cents.map(|c| el().absolute((width - needle) * (0.5 + c.clamp(-50.0, 50.0) / 100.0), 0.0)
            .size(needle, height).radius(1.5).fill(color).box_shadow(glow(color, 4.0, 0.7))))
}

fn expanded(s: &State, cx: &mut Cx<State>) -> El {
    crate::app::theme_for(s, cx);
    let (w, h) = cx.window_size();
    let width = (w - 48.0).max(100.0);
    let size = (h * 0.26).clamp(44.0, 120.0).min(width * 0.17);
    let (note, cents, color) = reading(s);
    let (raise, lower) = arrows(cents, s.tuner.in_tune);
    let light = |on| if on { hex(0x48E68A) } else { fg(0.12) };
    let reference = s.settings.tuner_reference.unwrap_or(440).clamp(430, 450);
    let tolerance = s.settings.tuner_tolerance.unwrap_or(DEFAULT_TOLERANCE).min(25);
    let pin = s.tuner.pinned;
    let input = s.settings.tuner_input.unwrap_or(0);
    let channel = if s.engine.as_ref().is_some_and(|e| input < e.input_channels()) { label(s, input) } else { "No input".into() };
    let value = match (s.tuner.pitch, cents) {
        (Some(hz), Some(c)) => format!("{hz:.2} Hz    {c:+.1} ct"),
        _ => "Waiting for signal".into(),
    };
    cx.titlebar_height(60.0 * s.settings.ui_zoom());
    let chrome = cx.chrome_insets();
    let header = row().window_drag().pl(chrome.leading).pr(chrome.trailing).w_full().center_y().gap(10.0)
        .children(crate::windows::caption_tiles(chrome, w, [24.0, 12.0]))
        .child(text(channel).font(NAME).color(TEXT_2()).grow(1.0).min_w(0.0).truncate())
        .child(text(format!("A4 {reference} Hz   \u{b1}{tolerance} ct")).font(SMALL).color(DIM()))
        .child(row().radius(7.0).fill(if pin { CYAN().alpha(0.18) } else { fg(0.04) })
            .child(kit::ghost_button("tuner-pin", PIN, crate::windows::CONTROL, if pin { "Unpin tuner" } else { "Pin tuner on top" })
                .on_press(|s: &mut State| s.tuner.pin())));
    let marks = row().w(width).justify_between().children(["-50", "-25", "0", "+25", "+50"].map(|n| text(n).font(MONO).color(DIM())));
    let face = row().center_y().gap(size * 0.2)
        .child(kit::icon::PLAY.el(size * 0.68, light(raise)).key("tuner-raise"))
        .child(row().w(size * 2.5).center().child(text(note.map(note_name).unwrap_or_else(|| "--".into()))
            .key("tuner-large-note").font(rune_ui::TextStyle::new(size, 650.0).mono()).color(color)))
        .child(LEFT.el(size * 0.68, light(lower)).key("tuner-lower"));
    col().key("root").w_full().h_full().fill(BG()).px(24.0).py(12.0)
        .child(header)
        .child(col().w_full().grow(1.0).center().gap(6.0)
            .child(marks).child(gauge(width, (h * 0.14).clamp(24.0, 72.0), cents, color).key("tuner-large-gauge"))
            .child(face).child(text(value).font(MONO_MID).color(TEXT_2())))
        .on_window_focus(|s: &mut State, focused, _| {
            if !focused && !s.tuner.pinned { s.tuner.close(); }
        })
}

pub(crate) fn view(s: &State) -> Option<El> {
    if s.settings.hide_tuner {
        return None;
    }
    let (note, cents, color) = reading(s);
    let t = &s.tuner;
    let enabled = s.tuning();
    let input = s.settings.tuner_input.unwrap_or(0);
    let available = s.engine.as_ref().is_some_and(|e| input < e.input_channels());
    let reference = s.settings.tuner_reference.unwrap_or(440).clamp(430, 450);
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
    let scale = gauge(WIDTH - 20.0, 14.0, cents, color);
    Some(rune_ui::col().key("tuner").size(WIDTH, crate::views::toolbar::READOUT_H).center().gap(4.0).fill(WELL()).hover_fill(fg(0.07))
        .radius(11.0).border(1.0,if enabled {color.alpha(0.4)}else{fg(0.07)})
        .role("button").label(format!("Tuner · {detail}"))
        .help(format!("Tuner · {detail} · A4 {reference} Hz\nLeft is flat, right is sharp. Click to expand. Right-click for input and calibration."))
        .child(face).child(scale)
        .on_press(expand)
        .on_secondary_press(|s:&mut State,at,tx:&mut rune_ui::Tx|{
            tx.popup_menu(choices(s),at,|s:&mut State,picked,_|if let Some(id)=picked {choose(s,id)});
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expanded_tuner_points_toward_the_target_and_pins_until_closed() {
        assert_eq!(arrows(None, false), (false, false));
        assert_eq!(arrows(Some(-4.0), false), (true, false));
        assert_eq!(arrows(Some(4.0), false), (false, true));
        assert_eq!(arrows(Some(0.2), true), (true, true));
        for size in [(380.0, 236.0), (564.0, 288.0), (1100.0, 640.0)] {
            let mut s = State::new();
            s.tuner.demo_note();
            let mut rt = rune_ui::Runtime::new(s, expanded, size, rune_ui::Env::new(true, 1.0));
            rt.frame(0.0);
            rt.frame(0.1);
            let rect = |id: &str| crate::cursor::rect(&rt, id);
            let gauge = rect("tuner-large-gauge");
            let note = rect("tuner-large-note");
            let left = rect("tuner-raise");
            let right = rect("tuner-lower");
            assert!(gauge[1] + gauge[3] <= note[1]);
            assert!(left[0] + left[2] <= note[0] && note[0] + note[2] <= right[0]);
            assert!((note[0] + note[2] / 2.0 - size.0 / 2.0).abs() < 2.0);
            let mut clock = 0.2;
            crate::cursor::click_with(&mut rt, "tuner-pin", Default::default(), &mut clock);
            rt.window_focus(false);
            assert!(rt.state.tuner.pinned);
            rt.state.tuner.close();
            assert!(!rt.state.tuner.pinned);
        }
    }

    #[test]
    fn green_range_is_adjustable_with_hysteresis() {
        let mut t = Tuner::default();
        assert!(t.update_lock(Some(-0.049), 0));
        assert!(t.in_tune);
        assert!(t.update_lock(Some(0.051), 0));
        assert!(!t.in_tune);
        assert!(t.update_lock(Some(1.0), DEFAULT_TOLERANCE));
        assert!(!t.update_lock(Some(1.2), DEFAULT_TOLERANCE));
        assert!(t.update_lock(Some(1.3), DEFAULT_TOLERANCE));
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
