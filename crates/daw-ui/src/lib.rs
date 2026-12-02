mod arrange;
mod chrome;
mod engine;
mod lives;
mod mixer;
mod session;
mod theme;
mod waves;

use engine::{Control, Snapshot};
use lives::Lives;
use rune_ui::{AppSpec, Cx, El, Key, KeyEvent, Tx, Waker, col, el, row};
use session::{BAR_SECS, BARS, EDIT_BAR, START_BAR, VOX};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use theme::*;

static WINDOWED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Dock {
    Mixer,
    Analyser,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Screen {
    Arrange,
    Mixer,
}

pub struct State {
    screen: Screen,
    dock: Dock,
    playing: bool,
    recording: bool,
    looping: bool,
    selected: usize,
    mixer_selected: usize,
    mute: u32,
    solo: u32,
    armed: u32,
    file: usize,
    control: Arc<Control>,
    feed: Option<triple_buffer::Output<Snapshot>>,
    lives: Lives,
    last: Snapshot,
    applied_lane: f32,
    headless_pos: f64,
}

impl State {
    fn new() -> Self {
        Self {
            screen: Screen::Arrange,
            dock: Dock::Analyser,
            playing: true,
            recording: false,
            looping: false,
            selected: VOX,
            mixer_selected: 6,
            mute: 0,
            solo: 0,
            armed: 1 << VOX,
            file: 0,
            control: Arc::new(Control::new(true)),
            feed: None,
            lives: Lives::new(mixer::wires().len()),
            last: Snapshot::default(),
            applied_lane: 0.0,
            headless_pos: START_BAR,
        }
    }

    fn set_playing(&mut self, on: bool) {
        self.playing = on;
        self.control.playing.store(on, Ordering::Release);
    }

    fn stop(&mut self) {
        self.set_playing(false);
        self.recording = false;
        self.seek(EDIT_BAR);
    }

    fn seek(&mut self, bar: f64) {
        self.control.seek(bar);
        self.headless_pos = bar;
    }
}

pub(crate) fn toggle_bit(mask: &mut u32, i: usize, shared: &AtomicU32) {
    *mask ^= 1 << i;
    shared.store(*mask, Ordering::Relaxed);
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    let bar_w = cx.layout_size("toolbar").map(|[w, _]| w).unwrap_or(1440.0);
    let lane = cx.layout_size("ruler").map(|[w, _]| w).unwrap_or(920.0);
    s.lives.lane_width.set(lane);
    let arrange_h = cx.layout_size("arrange").map(|[_, h]| h).unwrap_or(560.0);
    let geo = mixer::Geo::fit(cx.layout_size("mixer"), cx.layout_size("fader-0").map(|[_, h]| h));
    s.lives.strip_meter_h.set(geo.fader_h);
    let body = match s.screen {
        Screen::Arrange => row()
            .key("arrange-screen")
            .grow(1.0)
            .min_h(0.0)
            .child(chrome::browser(s))
            .child(el().w(1.0).h_full().fill(white(0.06)))
            .child(col().grow(1.0).min_w(0.0).child(arrange::view(s, &s.lives, lane, arrange_h)).child(chrome::docker(s, &s.lives))),
        Screen::Mixer => mixer::view(s, &s.lives, geo),
    };
    el().key("root")
        .w_full()
        .h_full()
        .fill(BG)
        .radial_gradient([0.78, -0.12], [1100.0, 520.0], [(0.0, hex(0x5B8CFF).alpha(0.10)), (1.0, hex(0x5B8CFF).alpha(0.0))])
        .child(
            el().absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .radial_gradient([0.06, 1.12], [900.0, 480.0], [(0.0, TEAL.alpha(0.07)), (1.0, TEAL.alpha(0.0))]),
        )
        .child(col().w_full().h_full().child(chrome::toolbar(s, &s.lives, bar_w)).child(hairline()).child(body))
}

fn setup(s: &mut State, wake: Waker) {
    if !WINDOWED.load(Ordering::Relaxed) {
        return;
    }
    let (input, output) = triple_buffer::triple_buffer(&Snapshot::default());
    engine::spawn(s.control.clone(), input, wake, START_BAR);
    s.feed = Some(output);
}

fn poll(s: &mut State, t: f64, _: &mut Tx) -> bool {
    let lane = s.lives.lane_width.get() + s.lives.strip_meter_h.get() * 4096.0;
    match s.feed.as_mut() {
        Some(out) => {
            let fresh = out.updated();
            if !fresh && lane == s.applied_lane {
                return false;
            }
            s.last = out.read().clone();
        }
        None => {
            let pos = if s.playing { (s.headless_pos + t / BAR_SECS) % BARS } else { s.headless_pos };
            s.last = engine::compute(pos, s.playing, s.mute, s.solo, t);
        }
    }
    s.applied_lane = lane;
    let snap = std::mem::take(&mut s.last);
    s.lives.apply(&snap);
    s.last = snap;
    false
}

fn on_key(s: &mut State, e: &KeyEvent, _: &mut Tx) -> bool {
    if matches!(&e.key, Key::Text(t) if t == " ") {
        s.set_playing(!s.playing);
        return true;
    }
    false
}

const HEADLESS_FLAGS: [&str; 8] = ["--snap", "--trace", "--tree", "--frames", "--strip", "--first-pixels", "--list-scenes", "--video"];

pub fn run() {
    WINDOWED.store(!std::env::args().any(|a| HEADLESS_FLAGS.contains(&a.as_str())), Ordering::Relaxed);
    rune_ui::run(AppSpec::<State> {
        scenes: &[
            ("mixer", |s| s.screen = Screen::Mixer),
            ("dock-mixer", |s| s.dock = Dock::Mixer),
            ("stopped", |s| s.set_playing(false)),
            ("loop", |s| s.looping = true),
        ],
        setup: Some(setup),
        poll: Some(poll),
        on_key: Some(on_key),
        min_size: Some((1100.0, 720.0)),
        ..AppSpec::new("daw", (1440.0, 900.0), State::new, view)
    });
}
