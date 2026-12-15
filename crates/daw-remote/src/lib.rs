//! daw's web remote: a rune app built for WebAssembly that daw's web interface serves (`/?rune`),
//! talking to daw over the `/_/` command scheme as the HTML page does. `cargo remote`
//! builds it into `target/remote`, where `daw-ui` embeds it.

extern crate rune_web as rune;

mod icon;
#[cfg(target_arch = "wasm32")]
mod link;
pub mod protocol;
mod theme;
mod view;

use protocol::Session;

pub struct State {
    pub session: Session,
    /// Track number in the remote protocol. Zero selects the master.
    pub shown: usize,
    /// The fader's level while a finger or the mouse holds it.
    pub held: Option<f32>,
    /// Whether the last request reached daw.
    pub online: bool,
    /// Commands sent, kept off the web for tests.
    #[cfg(not(target_arch = "wasm32"))]
    pub sent: Vec<String>,
    #[cfg(target_arch = "wasm32")]
    handle: rune::AppHandle<State>,
}

impl State {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn new() -> State {
        State { session: Session::default(), shown: 1, held: None, online: false, sent: Vec::new() }
    }

    /// The track shown: the one picked, or the last there is.
    pub fn shown(&self) -> usize {
        self.shown.min(self.session.tracks.len().saturating_sub(1))
    }

    /// Send `cmd` to daw, taking in what it says back.
    pub fn send(&mut self, cmd: String) {
        #[cfg(target_arch = "wasm32")]
        link::send(&self.handle, cmd);
        #[cfg(not(target_arch = "wasm32"))]
        self.sent.push(cmd);
    }

    /// Take in an answer, or `None` when daw couldn't be reached, saying whether anything changed.
    pub fn take(&mut self, answer: Option<&str>) -> bool {
        let was = std::mem::replace(&mut self.online, answer.is_some());
        let changed = answer.is_some_and(|a| self.session.apply(a));
        changed || was != self.online
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Default for State {
    fn default() -> State {
        State::new()
    }
}

pub use view::view;

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
    let mut spec = rune::AppSpec::new("daw remote", (390.0, 760.0), || unreachable!(), view::view);
    spec.families = theme::FAMILIES;
    let app = rune::App::new(spec).font_url("/remote/mono.ttf");
    let handle = app.handle();
    let init = handle.clone();
    app.init(move || State { session: Session::default(), shown: 1, held: None, online: false, handle: init }).on_ready(move |_| link::poll(handle.clone())).run();
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWER: &str = "TRANSPORT\t0\t0.000000\t0\t0:00.000\t1.1.000\nNTRACK\t1\nTRACK\t0\tMASTER\t0\t1.000000\t0.000000\t-1500\t-1500\t1.000000\t0\t0\t0\t0\t0\nTRACK\t1\tVox\t0\t1.000000\t0.000000\t-60\t-60\t1.000000\t0\t0\t0\t0\t0\n";

    fn window() -> rune::Runtime<State> {
        let mut s = State::new();
        assert!(s.take(Some(ANSWER)));
        let mut rt = rune::Runtime::new(s, view, (390.0, 760.0), rune::Env::new(true, 1.0));
        rt.frame(0.0);
        rt
    }

    fn middle(rt: &rune::Runtime<State>, key: &str) -> (f32, f32) {
        let r = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("no {key}")).rect;
        (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0)
    }

    fn sent(rt: &mut rune::Runtime<State>) -> Vec<String> {
        let mut out = Vec::new();
        rt.update(|s, _| out = std::mem::take(&mut s.sent));
        out
    }

    #[test]
    fn the_transport_and_the_strip_send_rpp_commands() {
        let mut rt = window();
        let mut t = 0.1;
        for key in ["play", "stop", "record", "loop", "mute", "solo"] {
            let (x, y) = middle(&rt, key);
            rt.pointer_move(x, y);
            rt.frame(t);
            rt.pointer_down(x, y);
            rt.frame(t + 0.02);
            rt.pointer_up(x, y);
            rt.frame(t + 0.04);
            t += 0.5;
        }
        assert_eq!(sent(&mut rt), ["1007", "1016", "1013", "SET/REPEAT/-1", "SET/TRACK/1/MUTE/-1", "SET/TRACK/1/SOLO/-1"]);
    }

    #[test]
    fn dragging_the_fader_down_lowers_the_track() {
        let mut rt = window();
        let (x, y) = middle(&rt, "fader");
        rt.pointer_move(x, y);
        rt.frame(0.1);
        rt.pointer_down(x, y);
        rt.frame(0.12);
        for k in 1..=8 {
            rt.pointer_move(x, y + 8.0 * k as f32);
            rt.frame(0.12 + k as f64 / 60.0);
        }
        rt.pointer_up(x, y + 64.0);
        rt.frame(0.5);
        let sent = sent(&mut rt);
        let last = sent.last().expect("the fader sends its level");
        let gain: f32 = last.strip_prefix("SET/TRACK/1/VOL/").unwrap().parse().unwrap();
        assert!(gain < 1.0, "{last}");
        let mut held = Some(0.0);
        rt.update(|s, _| held = s.held);
        assert_eq!(held, None, "the answer shows again once it's let go");
    }
}
