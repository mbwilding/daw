//! Channel routing under the blocks: a block's pin connector, as REAPER's, a grid of the
//! channels it sits on against its input pins and its output pins, and the channels a cable
//! carries from one block into another, a grid of the channels it hears against the ones it
//! feeds. A wide track shows 16 channels and 16 pins at a time, paged.

use crate::app::State;
use crate::kit::{Gesture, caption, text_button};
use crate::theme::*;
use daw_core::chans::{ChanMap, PIN_CHANNELS, Pins};
use daw_core::flow::{self, From};
use daw_core::{FxSlot, TrackId};
use rune_ui::{Color, El, col, el, row, text};

/// What the routing panel shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Routing {
    /// The pin connector of the block in this slot.
    Pins(usize),
    /// The channels the cable from one place into a block carries, into the output with `None`.
    Cable(From, Option<usize>),
}

const CELL: f32 = 22.0;
const LABEL_W: f32 = 44.0;

/// How many channels or pins a grid shows at once.
pub const PAGE: usize = 16;

/// How many pins a slot has each way: a plugin is as wide as its chain, a built-in is stereo.
pub fn pin_count(slot: &FxSlot, width: usize) -> usize {
    if slot.plugin.is_some() { width } else { 2 }
}

/// The channels a cable carries: its link's map, or the block's into the output.
pub fn cable_chans(chain: &[FxSlot], from: From, to: Option<usize>) -> Option<ChanMap> {
    match (to, from) {
        (Some(t), _) => flow::sources(chain, t).find(|(f, _)| *f == from).and_then(|(_, l)| l.chans),
        (None, From::Slot(k)) => chain.get(k)?.out_chans.clone(),
        (None, From::Input) => None,
    }
}

/// Set the channels a cable carries, each its own with `None`.
pub fn set_cable_chans(chain: &mut Vec<FxSlot>, from: From, to: Option<usize>, chans: Option<ChanMap>) {
    match (to, from) {
        (Some(t), _) => flow::set_chans(chain, from, t, chans),
        (None, From::Slot(k)) => {
            if let Some(s) = chain.get_mut(k) {
                s.out_chans = chans;
            }
        }
        (None, From::Input) => {}
    }
}

/// The part of `0..n` page `page` covers.
fn paged(page: usize, n: usize) -> std::ops::Range<usize> {
    let start = (page * PAGE).min(n.saturating_sub(1) / PAGE * PAGE);
    start..(start + PAGE).min(n)
}

impl State {
    /// Physical monitor pairs are stereo. Project buses can be wider.
    pub fn chain_width(&self, owner: Option<TrackId>) -> usize {
        match owner {
            None => usize::from(self.project.master.pairs()) * 2,
            Some(id) => self.project.track(id).map_or(2, |t| usize::from(t.pairs()) * 2),
        }
    }

    /// Turn on or off the route between channel `c` and pin `p` of slot `k`: into the pin, or
    /// with `output` out of it.
    pub fn toggle_pin(&mut self, owner: Option<TrackId>, k: usize, output: bool, p: usize, c: usize) {
        if p.max(c) >= PIN_CHANNELS {
            return;
        }
        let width = self.chain_width(owner);
        self.change_chain(owner, "Pin connector", Gesture::Step, |fx| {
            let Some(slot) = fx.get_mut(k) else { return };
            let n = pin_count(slot, width);
            let straight = Pins::straight(n, n);
            let mut pins = slot.pins.take().unwrap_or_else(|| straight.clone());
            let map = if output { &mut pins.outs } else { &mut pins.ins };
            let on = map.get(p) & (1 << c) == 0;
            map.set(p, c, on);
            slot.pins = (pins != straight).then_some(pins);
        });
    }

    /// Turn on or off channel `c` of a cable's source feeding channel `d` where it goes.
    pub fn toggle_cable_chan(&mut self, owner: Option<TrackId>, from: From, to: Option<usize>, d: usize, c: usize) {
        if d.max(c) >= PIN_CHANNELS {
            return;
        }
        let width = self.chain_width(owner);
        self.change_chain(owner, "Cable channels", Gesture::Step, |fx| {
            let straight = ChanMap::straight(width);
            let mut m = cable_chans(fx, from, to).unwrap_or_else(|| straight.clone());
            let on = m.get(d) & (1 << c) == 0;
            m.set(d, c, on);
            set_cable_chans(fx, from, to, (m != straight).then_some(m));
        });
    }

    /// Put what the routing panel shows back to each channel on its own.
    pub fn reset_routing(&mut self, owner: Option<TrackId>, routing: Routing) {
        self.change_chain(owner, "Reset channels", Gesture::Step, |fx| match routing {
            Routing::Pins(k) => {
                if let Some(s) = fx.get_mut(k) {
                    s.pins = None;
                }
            }
            Routing::Cable(from, to) => set_cable_chans(fx, from, to, None),
        });
    }
}

fn cell(key: String, on: bool, color: Color, label: String, press: impl Fn(&mut State) + 'static) -> El {
    let face = el().key(key).size(CELL - 4.0, CELL - 4.0).radius(4.0).role("switch").checked(on).label(label);
    let face = if on { face.fill(color.alpha(0.85)).border(1.0, color).hover_fill(color) } else { face.fill(fg(0.03)).border(1.0, fg(0.08)).hover_fill(fg(0.1)) };
    row().size(CELL, CELL).center().child(face.on_press(press))
}

/// A grid of the `rows` against the `cols` ranges, `on(row, col)` lighting a cell and `press`
/// toggling it.
fn grid(key: &str, title: &str, rows: (&str, std::ops::Range<usize>), cols: (&str, std::ops::Range<usize>), color: Color, on: impl Fn(usize, usize) -> bool, press: impl Fn(&mut State, usize, usize) + Clone + 'static) -> El {
    let head = row().child(el().w(LABEL_W)).children(cols.1.clone().map(|c| text(format!("{}{}", cols.0, c + 1)).font(TINY).color(DIM()).w(CELL).align(rune_ui::Align::Center)));
    let body = rows.1.map(|r| {
        let label = text(format!("{}{}", rows.0, r + 1)).font(TINY).color(DIM()).w(LABEL_W);
        row().center_y().child(label).children(cols.1.clone().map(|c| {
            let press = press.clone();
            cell(format!("{key}-{r}-{c}"), on(r, c), color, format!("{title}: {}{} and {}{}", rows.0, r + 1, cols.0, c + 1), move |s: &mut State| press(s, r, c))
        }))
    });
    col().gap(2.0).child(caption(title)).child(head).children(body)
}

/// Buttons stepping page `which` of `s.routing_page` through `n` channels or pins, named by
/// `what`, or nothing when `n` fits one page.
fn pager(which: usize, what: &str, page: usize, n: usize) -> Option<El> {
    if n <= PAGE {
        return None;
    }
    let shown = paged(page, n);
    let last = (n - 1) / PAGE;
    let step = move |by: isize| move |s: &mut State| s.routing_page[which] = (shown.start / PAGE).saturating_add_signed(by).min(last);
    Some(
        row()
            .gap(4.0)
            .center_y()
            .child(text_button(&format!("routing-page-{which}-back"), "‹", None).on_press(step(-1)))
            .child(text(format!("{what} {}–{} of {n}", shown.start + 1, shown.end)).font(SMALL).color(TEXT_2()))
            .child(text_button(&format!("routing-page-{which}-on"), "›", None).on_press(step(1))),
    )
}

/// The routing panel for what `s.routing` names in `owner`'s chain, if anything.
pub fn view(s: &State, owner: Option<TrackId>) -> Option<El> {
    let routing = s.routing?;
    if s.inactive_chain(owner).is_some() { return None; }
    let chain = s.chain(owner);
    let width = s.chain_width(owner);
    let rows = paged(s.routing_page[0], width);
    let name = |f: From| match f {
        From::Input => "Input".to_string(),
        From::Slot(j) => chain.get(j).map_or_else(String::new, |x| x.name.clone()),
    };
    let (title, body, n) = match routing {
        Routing::Pins(k) => {
            let slot = chain.get(k)?;
            let n = pin_count(slot, width);
            let cols = paged(s.routing_page[1], n);
            let pins = slot.pins.clone().unwrap_or_else(|| Pins::straight(n, n));
            let Pins { ins, outs } = pins;
            let ins = grid("pins-in", "Input pins", ("Ch ", rows.clone()), ("", cols.clone()), CYAN(), move |c, p| ins.get(p) & (1 << c) != 0, move |s: &mut State, c, p| s.toggle_pin(owner, k, false, p, c));
            let outs = grid("pins-out", "Output pins", ("Ch ", rows), ("", cols), AMBER(), move |c, q| outs.get(q) & (1 << c) != 0, move |s: &mut State, c, q| s.toggle_pin(owner, k, true, q, c));
            (format!("Routing · {}", slot.name), row().gap(24.0).child(ins).child(outs), n)
        }
        Routing::Cable(from, to) => {
            if to.is_some_and(|t| t >= chain.len()) || matches!(from, From::Slot(j) if j >= chain.len()) {
                return None;
            }
            let m = cable_chans(chain, from, to).unwrap_or_else(|| ChanMap::straight(width));
            let into = to.map_or_else(|| "Output".to_string(), |t| name(From::Slot(t)));
            let cols = paged(s.routing_page[1], width);
            let g = grid("cable-chans", "Channels heard, by channel fed", ("Ch ", rows), ("", cols), TEAL(), move |c, d| m.get(d) & (1 << c) != 0, move |s: &mut State, c, d| s.toggle_cable_chan(owner, from, to, d, c));
            (format!("Channels · {} into {into}", name(from)), row().child(g), width)
        }
    };
    let cols_what = if matches!(routing, Routing::Pins(_)) { "Pins" } else { "Fed" };
    let channels = match owner {
        Some(id) => s.project.track(id).map(|t| super::chans::channels_picker("routing-width", owner, &t.name, t.channels)),
        None => Some(super::chans::channels_picker("routing-width", None, "Master", s.project.master.channels)),
    };
    let header = row().w_full().center_y().gap(8.)
        .child(text(title).font(NAME).color(TEXT()).truncate().grow(1.).min_w(0.))
        .child(crate::kit::ghost_button("routing-close", crate::kit::icon::CLOSE, 28., "Close routing")
            .on_press(|s: &mut State| s.routing = None));
    let actions = row()
        .gap(8.0)
        .center_y()
        .children(channels)
        .child(text_button("routing-reset", "Reset", None).help("Restore one-to-one routing").on_press(move |s: &mut State| s.reset_routing(owner, routing)))
        .children(pager(0, "Channels", s.routing_page[0], width))
        .children(pager(1, cols_what, s.routing_page[1], n));
    let grids = col().key("routing-grids").w_full().grow(1.).min_h(0.).gap(14.).scroll_xy().padding(8.)
        .child(actions).child(body);
    Some(col().key("routing").w_full().grow(1.).min_h(0.).gap(8.).padding(10.).radius(10.)
        .fill(fg(0.025)).border(1., fg(0.07)).child(header).child(crate::kit::scroll_bars_xy(grids)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pin_connector_and_a_cables_channels_edit_the_chain_in_one_step_each() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[0].id);
        s.add_fx(id, "Utility");
        s.add_fx(id, "EQ");
        s.toggle_pin(id, 0, false, 0, 1);
        let pins = s.chain(id)[0].pins.clone().expect("a pin connector once a route changes");
        assert_eq!((pins.ins.get(0), pins.outs), (0b11, ChanMap::straight(2)), "pin 1 hears channels 1 and 2");
        s.toggle_pin(id, 0, false, 0, 1);
        assert_eq!(s.chain(id)[0].pins, None, "back to each on its own is no pin connector");
        s.toggle_cable_chan(id, From::Slot(0), Some(1), 0, 1);
        let m = cable_chans(s.chain(id), From::Slot(0), Some(1)).expect("the cable carries a map");
        assert_eq!((m.get(0), m.get(1)), (0b11, 0b10));
        assert!(!flow::is_plain(s.chain(id)), "a cable with a map makes the chain a graph");
        s.toggle_cable_chan(id, From::Slot(1), None, 1, 1);
        assert_eq!(s.chain(id)[1].out_chans.as_ref().map(|m| m.get(1)), Some(0), "the output can lose a channel");
        s.routing = Some(Routing::Cable(From::Slot(0), Some(1)));
        assert!(view(&s, id).is_some());
        s.reset_routing(id, Routing::Cable(From::Slot(0), Some(1)));
        assert_eq!(cable_chans(s.chain(id), From::Slot(0), Some(1)), None);
        s.undo();
        assert!(cable_chans(s.chain(id), From::Slot(0), Some(1)).is_some(), "each change is one step");
    }

    #[test]
    fn a_wide_tracks_routing_reaches_its_last_channel_a_page_at_a_time() {
        assert_eq!(paged(0, 2), 0..2);
        assert_eq!(paged(1, 40), 16..32);
        assert_eq!(paged(9, 40), 32..40, "a page past the end shows the last");
        let mut s = State::new();
        crate::demo::items(&mut s);
        let t = s.project.tracks[0].id;
        s.edit("Channels", daw_core::Edit::Channels { id: t, channels: 128 });
        let id = Some(t);
        assert_eq!(s.chain_width(id), 128);
        s.add_fx(id, "Utility");
        s.add_fx(id, "EQ");
        s.toggle_cable_chan(id, From::Slot(0), Some(1), 120, 5);
        let m = cable_chans(s.chain(id), From::Slot(0), Some(1)).expect("a map reaching channel 121");
        assert_eq!((m.get(120), m.entries()), (1 << 120 | 1 << 5, 1), "the one changed channel is all it keeps");
        s.routing = Some(Routing::Cable(From::Slot(0), Some(1)));
        s.routing_page = [7, 0];
        assert!(view(&s, id).is_some());
    }
}
