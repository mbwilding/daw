//! What surfaces show, built from the project once a frame for every surface to read. Its
//! buffers are kept and refilled, so a frame costs no allocation once tracks' names have room,
//! and each surface sends only what differs from what it sent before.

use crate::app::State;
use daw_core::{TrackId, control_surface::SurfaceTracks};

/// A fader's level as surfaces show it, such as "-6.0 dB" or "-inf dB".
pub fn write_volume(out: &mut String, db: f32) {
    use std::fmt::Write as _;
    if db <= daw_core::mix::MIN_DB || !db.is_finite() {
        out.push_str("-inf dB");
    } else {
        let _ = write!(out, "{:.1} dB", if db.abs() < 0.05 { 0.0 } else { db });
    }
}

/// What a surface shows of a track.
#[derive(Clone, Debug, PartialEq)]
pub struct Strip {
    pub id: TrackId,
    pub name: String,
    pub db: f32,
    pub pan: f32,
    pub mute: bool,
    pub solo: bool,
    pub armed: bool,
    pub selected: bool,
    pub kind: StripKind,
    /// Its peaks, left and right, as gains, held and falling as meters do.
    pub meter: [f32; 2],
    /// How its automation plays.
    pub auto: daw_core::Mode,
    /// Its hardware outputs, then its sends to tracks, as REAPER numbers them.
    pub sends: Vec<RouteView>,
    /// How many of `sends` are hardware outputs.
    pub hw: usize,
    /// The sends from other tracks to it, in the project's order.
    pub receives: Vec<RouteView>,
    /// Its colour, as 0xRRGGBB, or none for the theme's.
    pub color: Option<u32>,
}

impl Default for Strip {
    fn default() -> Self {
        Self { id: TrackId(0), name: String::new(), db: 0.0, pan: 0.0, mute: false, solo: false, armed: false, selected: false, kind: StripKind::Audio, meter: [0.0; 2], auto: daw_core::Mode::Read, sends: Vec::new(), hw: 0, receives: Vec::new(), color: None }
    }
}

impl Strip {
    /// Its sends to tracks, without the hardware outputs.
    pub fn track_sends(&self) -> &[RouteView] {
        &self.sends[self.hw.min(self.sends.len())..]
    }
}

/// A send, receive or hardware output as surfaces show it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RouteView {
    /// The track at its other end, or the output pair's name.
    pub name: String,
    pub db: f32,
    pub pan: f32,
    pub mute: bool,
    /// The track at its other end, as an index into the model's tracks; none for an output.
    pub other: Option<usize>,
    /// The output pair `name` was made for.
    pair: Option<u16>,
}

impl RouteView {
    fn set(&mut self, name: &str, db: f32, pan: f32, mute: bool, other: Option<usize>) {
        if self.name != name || self.pair.is_some() {
            self.name.clear();
            self.name.push_str(name);
        }
        (self.db, self.pan, self.mute, self.other, self.pair) = (db, pan, mute, other, None);
    }

    fn set_hw(&mut self, s: &State, o: &daw_core::project::HwOut) {
        if self.pair != Some(o.pair) {
            self.name = s.pair_name(o.pair);
            self.pair = Some(o.pair);
        }
        (self.db, self.pan, self.mute, self.other) = (o.level_db, o.pan, o.mute, None);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StripKind {
    #[default]
    Audio,
    /// It plays an instrument.
    Instrument,
    /// Other tracks are in it.
    Folder,
}

/// The transport and the buttons around it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Transport {
    pub playing: bool,
    pub recording: bool,
    pub looping: bool,
    pub metronome: bool,
    pub count_in: bool,
    /// The tempo where the playhead is.
    pub bpm: f64,
    pub can_undo: bool,
    pub can_redo: bool,
    /// The selected track's automation writes when its controls move.
    pub writing: bool,
    /// How the transport's second clock reads.
    pub clock: crate::lives::Clock,
}

/// Where the playhead is, in seconds and in the tempo map's bars and beats.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Position {
    pub secs: f64,
    /// Quarter notes from the start.
    pub qn: f64,
    /// The bar it's in, counted from 0.
    pub bar: f64,
    /// Beats into the bar, with a fraction, counted from 0.
    pub beat: f64,
    pub num: u32,
    pub den: u32,
}

impl Position {
    /// The bar and beat, from 1, and thousandths of the beat, as REAPER's displays count.
    pub fn bbt(&self) -> [u64; 3] {
        let beat = self.beat.max(0.0);
        [self.bar as u64 + 1, beat.floor() as u64 + 1, ((beat.fract() * 1000.0).round() as u64).min(999)]
    }
}

/// A marker or region as surfaces list it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mark {
    pub name: String,
    pub start: f64,
    /// Where a region ends; a marker's is its start.
    pub end: f64,
    /// As 0xRRGGBB, or none for the theme's.
    pub color: Option<u32>,
}

/// Everything surfaces show, built once a frame.
#[derive(Default)]
pub struct Model {
    pub transport: Transport,
    /// Every track, in the project's order.
    pub tracks: Vec<Strip>,
    /// Where the selected track is in `tracks`.
    pub selected: Option<usize>,
    /// Some track is soloed.
    pub soloing: bool,
    /// The name the selected track's Komplete Kontrol (or other NI) plugin goes by, which the
    /// keyboard focuses, or empty.
    pub instance: String,
    /// The master, its id unused.
    pub master: Strip,
    pub position: Position,
    /// The project's markers and regions, in its order, kept while it doesn't change.
    pub markers: Vec<Mark>,
    pub regions: Vec<Mark>,
    /// Every menu command, as (id, where it is and its title), for a surface that lists them,
    /// filled the first time one asks.
    pub actions: Vec<(String, String)>,
    pub wants_actions: bool,
    /// Values pages keep by section and key, as REAPER's extended state.
    pub ext: super::ext_state::ExtState,
    marks_of: Option<u64>,
    orders: [Vec<usize>; 3],
    orders_of: Option<(u64, bool, usize)>,
    instance_of: (Option<TrackId>, Vec<(u64, bool)>),
    /// How many receives each track has, kept to count into.
    counts: Vec<usize>,
}

/// How far a held meter falls a second, as a gain factor: 20 dB.
const FALL: f32 = 0.1;

impl Model {
    /// Bring the model up to date with `s`, `dt` seconds after the last time.
    pub fn build(&mut self, s: &State, dt: f32) {
        let p = &s.project;
        let pos = s.feed.as_ref().filter(|f| f.playing).and_then(|f| Some(f.pos as f64 / s.engine.as_ref()?.sample_rate())).unwrap_or(s.cursor);
        let selected = s.selected.and_then(|id| p.track(id));
        self.transport = Transport {
            playing: s.playing,
            recording: s.is_recording(),
            looping: p.looping,
            metronome: p.metronome,
            count_in: s.settings.metronome.count_in.record,
            bpm: p.tempo.bpm_at(pos),
            can_undo: s.history.undo_label().is_some(),
            can_redo: s.history.redo_label().is_some(),
            writing: selected.is_some_and(|t| t.auto_mode.writes()),
            clock: s.clock_shown(),
        };
        let fall = FALL.powf(dt.max(0.0));
        let peaks = s.feed.as_ref().map_or(&[][..], |f| &f.tracks[..]);
        self.tracks.resize_with(p.tracks.len(), Strip::default);
        for (i, (strip, t)) in self.tracks.iter_mut().zip(&p.tracks).enumerate() {
            let peak = peaks.get(i).copied().unwrap_or_default();
            let held = if strip.id == t.id { strip.meter } else { [0.0; 2] };
            strip.meter = [peak[0].abs().max(held[0] * fall), peak[1].abs().max(held[1] * fall)];
            strip.id = t.id;
            if strip.name != t.name {
                strip.name.clone_from(&t.name);
            }
            strip.db = s.autorec.audible(Some(t.id), daw_core::Target::Volume, t.volume_db);
            strip.pan = s.autorec.audible(Some(t.id), daw_core::Target::Pan, t.pan);
            strip.mute = s.autorec.muted(Some(t.id), t.mute);
            strip.solo = t.solo;
            strip.armed = t.armed;
            strip.auto = t.auto_mode;
            let hw = &t.output.pairs;
            strip.hw = hw.len();
            strip.sends.resize_with(hw.len() + t.sends.len(), RouteView::default);
            let (outs, sends) = strip.sends.split_at_mut(hw.len());
            for (r, o) in outs.iter_mut().zip(hw) {
                r.set_hw(s, o);
            }
            for (r, x) in sends.iter_mut().zip(&t.sends) {
                let x = s.autorec.send(t.id, x);
                let other = p.index_of(x.to);
                r.set(other.map_or("", |j| p.tracks[j].name.as_str()), x.level_db, x.pan, x.mute, other);
            }
            strip.color = t.color.map(|c| c.0 & 0xFF_FFFF);
            strip.selected = s.selected == Some(t.id) || s.picked.contains(&t.id);
            strip.kind = if p.tracks.get(i + 1).is_some_and(|n| n.parent == Some(t.id)) {
                StripKind::Folder
            } else if t.fx.iter().any(|f| f.instrument.is_some() || f.plugin.as_ref().is_some_and(|r| r.instrument)) {
                StripKind::Instrument
            } else {
                StripKind::Audio
            };
        }
        self.fill_receives(p);
        let m = &mut self.master;
        m.hw = p.master.outputs.len();
        m.sends.resize_with(m.hw, RouteView::default);
        for (r, o) in m.sends.iter_mut().zip(&p.master.outputs) {
            r.set_hw(s, o);
        }
        let peak = s.feed.as_ref().map_or([0.0; 2], |f| f.master);
        m.meter = [peak[0].abs().max(m.meter[0] * fall), peak[1].abs().max(m.meter[1] * fall)];
        if m.name.is_empty() {
            m.name.push_str("Master");
        }
        m.db = s.autorec.audible(None, daw_core::Target::Volume, p.master.volume_db);
        m.pan = s.autorec.audible(None, daw_core::Target::Pan, p.master.pan);
        m.mute = s.autorec.muted(None, p.master.mute);
        m.auto = p.master.auto_mode;
        let qn = p.tempo.qn_at(pos.max(0.0));
        let bar = p.tempo.bar_at_qn(qn).floor().max(0.0);
        let (num, den) = p.tempo.signature(bar);
        let beat = (qn - p.tempo.qn_at_bar(bar)) / (4.0 / den.max(1) as f64);
        self.position = Position { secs: pos, qn, bar, beat: beat.max(0.0), num, den };
        if self.marks_of != Some(s.changes) {
            self.marks_of = Some(s.changes);
            self.markers.resize_with(p.markers.len(), Mark::default);
            for (k, m) in self.markers.iter_mut().zip(&p.markers) {
                k.name.clone_from(&m.name);
                (k.start, k.end, k.color) = (m.position, m.position, m.color.map(|c| c.0 & 0xFF_FFFF));
            }
            self.regions.resize_with(p.regions.len(), Mark::default);
            for (k, r) in self.regions.iter_mut().zip(&p.regions) {
                k.name.clone_from(&r.name);
                (k.start, k.end, k.color) = (r.start, r.end, r.color.map(|c| c.0 & 0xFF_FFFF));
            }
        }
        if self.wants_actions {
            self.ext.load();
        }
        if self.wants_actions && self.actions.is_empty() {
            self.actions = crate::views::menus::all(s).into_iter().map(|(path, item)| (item.id().to_string(), format!("{path} > {}", item.title()))).collect();
        }
        self.selected = s.selected.and_then(|id| p.index_of(id));
        self.soloing = p.tracks.iter().any(|t| t.solo);
        let of = (s.changes, s.settings.mixer_top_level, p.tracks.len());
        if self.orders_of != Some(of) {
            self.orders_of = Some(of);
            let routing = p.routing();
            for (order, view) in self.orders.iter_mut().zip([None, Some(crate::views::DragFrom::Arrange), Some(crate::views::DragFrom::Mixer)]) {
                order.clear();
                match view {
                    None => order.extend(0..p.tracks.len()),
                    Some(v) => order.extend(crate::views::listed(s, &routing, v).into_iter().filter_map(|id| p.index_of(id))),
                }
            }
        }
        self.find_instance(s);
    }

    /// Each track's receives: the sends to it from the others, in the project's order.
    fn fill_receives(&mut self, p: &daw_core::Project) {
        let count = &mut self.counts;
        count.clear();
        count.resize(p.tracks.len(), 0);
        for x in p.tracks.iter().flat_map(|t| &t.sends) {
            if let Some(j) = p.index_of(x.to) {
                count[j] += 1;
            }
        }
        for (strip, n) in self.tracks.iter_mut().zip(count.iter_mut()) {
            strip.receives.resize_with(*n, RouteView::default);
            *n = 0;
        }
        for (i, t) in p.tracks.iter().enumerate() {
            for x in &t.sends {
                let Some(j) = p.index_of(x.to) else { continue };
                let k = count[j];
                count[j] += 1;
                if let Some(r) = self.tracks[j].receives.get_mut(k) {
                    r.set(&t.name, x.level_db, x.pan, x.mute, Some(i));
                }
            }
        }
    }

    /// The tracks a surface steps through, as indexes into `tracks`.
    pub fn order(&self, which: SurfaceTracks) -> &[usize] {
        match which {
            SurfaceTracks::All => &self.orders[0],
            SurfaceTracks::Arrange => &self.orders[1],
            SurfaceTracks::Mixer => &self.orders[2],
        }
    }

    /// Look for the selected track's NI plugin instance again when its plugins have changed.
    fn find_instance(&mut self, s: &State) {
        let id = s.selected.filter(|id| s.project.track(*id).is_some());
        let chain = id.and_then(|id| s.project.chain_of(Some(id))).unwrap_or(&[]);
        let loaded = |key: u64| s.engine.as_ref().is_some_and(|e| e.plugin_ref(key).is_some());
        let keys = chain.iter().filter_map(|f| f.plugin.as_ref()).map(|r| (r.instance, loaded(r.instance)));
        if self.instance_of.0 == id && self.instance_of.1.iter().copied().eq(keys.clone()) {
            return;
        }
        self.instance_of = (id, keys.collect());
        self.instance.clear();
        let found = chain.iter().filter_map(|f| s.engine.as_ref()?.plugin_ref(f.plugin.as_ref()?.instance)).find_map(|p| p.params().iter().map(|i| i.name.as_str()).find(|n| ni_instance(n)));
        if let Some(name) = found {
            self.instance.push_str(name);
        }
    }
}

/// Whether a parameter's name is the id NI's plugins give each instance for the keyboard to
/// follow: NI, two or more letters, then two or more digits, such as "NIKB01".
pub fn ni_instance(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("NI") else { return false };
    let letters = rest.bytes().take_while(u8::is_ascii_alphabetic).count();
    let digits = &rest[letters..];
    letters >= 2 && digits.len() >= 2 && digits.bytes().all(|b| b.is_ascii_digit())
}

/// A parameter of the focused effect as a surface shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParamView {
    /// Its index among the effect's parameters.
    pub index: usize,
    pub name: String,
    /// Where it is, 0 to 1 along its range.
    pub norm: f32,
    pub text: String,
    /// It's on or off.
    pub switch: bool,
}

/// The selected track's effects and a page of the focused one's parameters, for a surface
/// whose knobs move them. Each surface keeps its own, at its own page.
#[derive(Default)]
pub struct FxView {
    pub track: Option<TrackId>,
    /// The track's effects, by name, in order.
    pub names: Vec<String>,
    /// The effect whose parameters show: the one focused in the effects panel.
    pub focus: Option<usize>,
    pub page: usize,
    pub pages: usize,
    pub params: Vec<ParamView>,
    /// The focused effect's parameters a surface reaches, by index: a plugin's shown ones.
    reach: Vec<usize>,
    reach_of: Option<(u32, usize)>,
    /// The selected track's effects, then each banked track's, for addresses that name an
    /// effect, such as `/track/@/fx/@/fxparam/@/value`.
    pub chains: Vec<ChainView>,
    scratch: Vec<usize>,
}

impl FxView {
    /// Bring the view up to date for `s`'s selected track, showing page `page` of `size`
    /// parameters. Text is formatted again only for parameters that moved.
    pub fn update(&mut self, s: &mut State, page: usize, size: usize) {
        let id = s.selected.filter(|id| s.project.track(*id).is_some());
        self.track = id;
        let Some(id) = id else {
            self.names.clear();
            self.focus = None;
            self.params.clear();
            (self.page, self.pages) = (0, 0);
            return;
        };
        let focus = {
            let top = s.project.chain_of(Some(id)).unwrap_or(&[]);
            if std::ptr::eq(s.chain(Some(id)), top) { s.focused_fx(Some(id)) } else { top.len().checked_sub(1) }
        };
        let top = s.project.chain_of(Some(id)).unwrap_or(&[]);
        self.names.resize_with(top.len(), String::new);
        for (n, f) in self.names.iter_mut().zip(top) {
            if *n != f.name {
                n.clone_from(&f.name);
            }
        }
        self.focus = focus;
        let Some(slot) = focus.and_then(|k| top.get(k)) else {
            self.params.clear();
            (self.page, self.pages) = (0, 0);
            return;
        };
        let mut plugin = slot.plugin.as_ref().and_then(|r| s.engine.as_mut()?.plugin(r.instance));
        let count = plugin.as_ref().map_or(slot.params().len(), |p| p.params().len());
        if self.reach_of != Some((slot.id, count)) {
            self.reach_of = Some((slot.id, count));
            self.reach.clear();
            match plugin.as_ref() {
                Some(p) => self.reach.extend(p.params().iter().enumerate().filter(|(_, i)| !i.hidden).map(|(k, _)| k)),
                None => self.reach.extend(0..count),
            }
        }
        let size = size.max(1);
        self.pages = self.reach.len().div_ceil(size).max(1);
        self.page = page.min(self.pages - 1);
        let shown = &self.reach[(self.page * size).min(self.reach.len())..((self.page + 1) * size).min(self.reach.len())];
        self.params.resize_with(shown.len(), ParamView::default);
        for (v, &index) in self.params.iter_mut().zip(shown) {
            v.fill(index, plugin.as_deref_mut(), slot);
        }
    }

    /// Bring `chains` up to date for `tracks`, each with its first [`FX_COUNT`] effects and the
    /// first `size` parameters a surface reaches of each.
    pub fn update_chains(&mut self, s: &mut State, tracks: impl Iterator<Item = Option<TrackId>>, size: usize) {
        let FxView { chains, scratch, .. } = self;
        let mut n = 0;
        for id in tracks {
            if chains.len() == n {
                chains.push(ChainView::default());
            }
            let c = &mut chains[n];
            n += 1;
            c.track = id.filter(|id| s.project.track(*id).is_some());
            let top = c.track.and_then(|id| s.project.chain_of(Some(id))).unwrap_or(&[]);
            let top = &top[..top.len().min(FX_COUNT)];
            c.fx.resize_with(top.len(), FxEntry::default);
            for (e, slot) in c.fx.iter_mut().zip(top) {
                if e.name != slot.name {
                    e.name.clone_from(&slot.name);
                }
                let mut plugin = slot.plugin.as_ref().and_then(|r| s.engine.as_mut()?.plugin(r.instance));
                scratch.clear();
                match plugin.as_deref() {
                    Some(p) => scratch.extend(p.params().iter().enumerate().filter(|(_, i)| !i.hidden).map(|(k, _)| k).take(size)),
                    None => scratch.extend(0..slot.params().len().min(size)),
                }
                e.params.resize_with(scratch.len(), ParamView::default);
                for (v, &index) in e.params.iter_mut().zip(scratch.iter()) {
                    v.fill(index, plugin.as_deref_mut(), slot);
                }
            }
        }
        chains.truncate(n);
    }
}

/// How many effects of each track a surface reaches by number, as REAPER's `DEVICE_FX_COUNT`.
pub const FX_COUNT: usize = 8;

/// A track's effects as a surface reaches them by number.
#[derive(Default)]
pub struct ChainView {
    pub track: Option<TrackId>,
    pub fx: Vec<FxEntry>,
}

/// An effect in a [`ChainView`] and its first parameters.
#[derive(Default)]
pub struct FxEntry {
    pub name: String,
    pub params: Vec<ParamView>,
}

impl ParamView {
    /// Show parameter `index` of `slot`, played by `plugin` when it's one, formatting its text
    /// again only when it moved.
    fn fill(&mut self, index: usize, plugin: Option<&mut daw_engine::daw_host::Plugin>, slot: &daw_core::FxSlot) {
        let fresh = self.index != index || self.text.is_empty();
        self.index = index;
        match plugin {
            Some(p) => {
                let (Some(info), Some(&value)) = (p.params().get(index), p.values().get(index)) else { return };
                let norm = info.normalise(value) as f32;
                if self.name != info.name {
                    self.name.clone_from(&info.name);
                }
                self.switch = info.steps == 1;
                if fresh || norm != self.norm {
                    self.norm = norm;
                    self.text = p.text(index);
                }
            }
            None => {
                let (Some(param), Some(value)) = (slot.params().get(index), slot.get_param(index)) else { return };
                let norm = param.normalise(value);
                if self.name != param.name {
                    self.name.clear();
                    self.name.push_str(param.name);
                }
                self.switch = param.unit == daw_core::fx::Unit::Switch;
                if fresh || norm != self.norm {
                    self.norm = norm;
                    self.text = param.format(value);
                }
            }
        }
    }
}

/// Parameter `k` of `slot` a surface reaches, from 0, as its index and where it is, 0 to 1: a
/// plugin's shown parameters, or every one of a built-in effect's.
pub fn reached_param(s: &State, slot: &daw_core::FxSlot, k: usize) -> Option<(usize, f32)> {
    match slot.plugin.as_ref() {
        Some(r) => {
            let p = s.engine.as_ref()?.plugin_ref(r.instance)?;
            let (index, info) = p.params().iter().enumerate().filter(|(_, i)| !i.hidden).nth(k)?;
            Some((index, info.normalise(*p.values().get(index)?) as f32))
        }
        None => {
            let param = slot.params().get(k)?;
            Some((k, param.normalise(slot.get_param(k)?)))
        }
    }
}

/// What one surface sees: the model through its bank of tracks, and its effect page.
pub struct View<'a> {
    pub model: &'a Model,
    /// The tracks it steps through, as indexes into the model's tracks.
    pub order: &'a [usize],
    /// Where its bank starts in `order`.
    pub start: usize,
    pub size: usize,
    pub fx: Option<&'a FxView>,
}

impl View<'_> {
    pub fn transport(&self) -> &Transport {
        &self.model.transport
    }

    /// The track in slot `k` of the bank.
    pub fn strip(&self, k: usize) -> Option<&Strip> {
        (k < self.size).then(|| self.order.get(self.start + k)).flatten().and_then(|&i| self.model.tracks.get(i))
    }

    pub fn selected(&self) -> Option<&Strip> {
        self.model.tracks.get(self.model.selected?)
    }

    pub fn bank_prev(&self) -> bool {
        self.start > 0
    }

    pub fn bank_next(&self) -> bool {
        self.start + self.size < self.order.len()
    }

    /// There's a track before (or after) the selected one to step to.
    pub fn track_step(&self, next: bool) -> bool {
        match self.order.iter().position(|&i| Some(i) == self.model.selected) {
            Some(at) if next => at + 1 < self.order.len(),
            Some(at) => at > 0,
            None => !self.order.is_empty(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ni_instance_names_are_recognised() {
        assert!(ni_instance("NIKB01") && ni_instance("NIKontakt12"));
        assert!(!ni_instance("NIK1") && !ni_instance("NIKB") && !ni_instance("Gain") && !ni_instance("NIKB01x"));
    }
}
