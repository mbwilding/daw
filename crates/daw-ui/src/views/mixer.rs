use super::{DragFrom, menus};
use crate::app::State;
use crate::kit::{self, Gesture, Meter, Palette, caption, chip, icon, meter, scale};
use crate::theme::*;
use daw_core::{Edit, FxSlot, PluginFormat, Project, Track, TrackId};
use rune_ui::{Color, Drag, El, LineCap, Path, Shape, Tx, canvas, col, el, row, text};

const GAP: f32 = 8.0;
pub const FADER_H: f32 = 196.0;
const DOCK_FADER_H: f32 = 110.0;
/// Below this a fader is too short for its dB scale to read.
const SCALE_MIN_H: f32 = 150.0;

/// How the strips are laid out: on the mixer screen, or docked under the arrange view, where
/// the same strips leave out what doesn't fit.
#[derive(Clone, Copy)]
pub struct Geo {
    pub w: f32,
    pub master_w: f32,
    pub band_h: f32,
    pub fader_h: f32,
    pub from: DragFrom,
    /// Inserts shown before the list scrolls.
    pub inserts: usize,
    pub sends: bool,
    /// The height the mixer has, so strips fill it when they fit and scroll when they don't.
    pub height: f32,
}

impl Geo {
    pub fn fit(size: Option<[f32; 2]>, fader_h: Option<f32>, tracks: usize) -> Self {
        let [width, height] = size.unwrap_or([1408.0, 780.0]);
        let n = tracks as f32;
        let avail = width - 32.0 - GAP * n;
        let w = (avail / (n + 1.3)).clamp(116.0, 210.0);
        Geo { w, master_w: (w * 1.3).max(150.0), band_h: (height * 0.16).clamp(124.0, 260.0), fader_h: fader_h.unwrap_or(FADER_H).max(40.0), from: DragFrom::Mixer, inserts: 4, sends: true, height }
    }

    pub fn docked(size: Option<[f32; 2]>, fader_h: Option<f32>, tracks: usize) -> Self {
        Geo { fader_h: fader_h.unwrap_or(DOCK_FADER_H).max(40.0), from: DragFrom::Dock, inserts: 2, sends: false, ..Geo::fit(size, None, tracks) }
    }

    fn docked_here(&self) -> bool {
        self.from == DragFrom::Dock
    }

    /// Keys for this layout, so the screen and the dock never share one.
    fn key(&self, k: &str) -> String {
        if self.docked_here() { format!("dock-{k}") } else { k.to_string() }
    }

    fn width(&self, n: usize) -> f32 {
        n as f32 * (self.w + GAP) + self.master_w
    }

    fn centre(&self, i: Option<usize>, n: usize) -> f32 {
        match i {
            Some(i) => self.centre_at(i as f32),
            None => n as f32 * (self.w + GAP) + self.master_w / 2.0,
        }
    }

    /// The middle of a strip at a slot that may be between two while it moves.
    fn centre_at(&self, slot: f32) -> f32 {
        slot * (self.w + GAP) + self.w / 2.0
    }
}

pub fn format_color(f: PluginFormat) -> Color {
    match f {
        PluginFormat::Builtin => TEAL(),
        PluginFormat::Clap => CYAN(),
        PluginFormat::Vst3 => VIOLET(),
        PluginFormat::Au => AMBER(),
        PluginFormat::Vst2 => ORANGE(),
    }
}

fn subtitle(p: &Project, t: &Track) -> String {
    if let Some(k) = t.output {
        return format!("To {}", menus::out_name(k));
    }
    let n = p.children(t.id).count();
    match (n, t.parent.and_then(|id| p.track(id))) {
        (0, None) => "Track".into(),
        (0, Some(f)) => format!("In {}", f.name),
        (n, _) => format!("Folder · {n} {}", if n == 1 { "track" } else { "tracks" }),
    }
}

/// A routing link: from a strip to its folder or the master, or a send. A track playing
/// straight to a device output has no output wire.
struct Wire {
    from: usize,
    to: Option<usize>,
    send: bool,
    color: Color,
}

fn wires(shown: &[&Track]) -> Vec<Wire> {
    let slot = |id: TrackId| shown.iter().position(|t| t.id == id);
    let mut out = Vec::new();
    for (i, t) in shown.iter().enumerate() {
        if t.output.is_none() {
            out.push(Wire { from: i, to: t.parent.and_then(slot), send: false, color: rgb(t.color) });
        }
        for s in &t.sends {
            if let Some(to) = slot(s.to) {
                out.push(Wire { from: i, to: Some(to), send: true, color: rgb(t.color) });
            }
        }
    }
    out
}

fn wire_shape(w: &Wire, x0: f32, x1: f32, g: Geo, n: usize) -> Shape {
    let h = (26.0 + (x1 - x0).abs() * 0.09).min(g.band_h - 40.0);
    let y = g.band_h - 12.0;
    let path = Path::new().move_to([x0, y]).cubic_to([x0, y - h], [x1, y - h], [x1, y]);
    let wide = if w.send { 1.5 } else { 2.2 };
    Shape::new().stroke_path(&path, wide * 4.0, LineCap::Round, w.color.alpha(0.12)).stroke_path(&path, wide, LineCap::Round, w.color).view_box(g.width(n), g.band_h)
}

fn routing(s: &State, shown: &[&Track], g: Geo) -> El {
    let n = shown.len();
    let (width, band_h) = (g.width(n), g.band_h);
    let mut band = el().key("routing").w(width).h(band_h).radius(16.0).clip_rounded(16.0).fill(SIDE().alpha(0.72)).border(1.0, fg(0.06));
    let last = n.saturating_sub(1) as f32;
    let centre = |slot: Option<usize>| match slot {
        Some(i) => g.centre_at(s.slots.get(&shown[i].id).map_or(i as f32, |x| x.clamp(0.0, last))),
        None => g.centre(None, n),
    };
    for (k, w) in wires(shown).iter().enumerate() {
        let (x0, x1) = (centre(Some(w.from)), centre(w.to));
        let key = (width as i32, band_h as i32, x0 as i32, x1 as i32, w.send, shown[w.from].color.0);
        let meter = s.lives.track(shown[w.from].id);
        band = band.child(memo(format!("wire-{k}"), key, || canvas(wire_shape(w, x0, x1, g, n)).absolute(0.0, 0.0).size(width, band_h)).live_opacity(&meter.activity));
    }
    let nodes = (0..=n).fold(Shape::new(), |sh, i| {
        let (slot, color) = if i < n { (Some(i), rgb(shown[i].color)) } else { (None, TEXT()) };
        let (x, y) = (centre(slot), band_h - 12.0);
        let ring: Vec<[f32; 2]> = (0..24)
            .map(|k| {
                let a = k as f32 * std::f32::consts::TAU / 24.0;
                [x + a.cos() * 5.0, y + a.sin() * 5.0]
            })
            .collect();
        sh.fill(ring.clone(), BG()).stroke(ring.into_iter().chain([[x + 5.0, y]]).collect::<Vec<_>>(), 2.0, color)
    });
    let legend = |name: &str, c: Color| row().gap(6.0).center_y().child(kit::dot(c, 6.0)).child(text(name.to_string()).font(SMALL).color(DIM()));
    band.child(canvas(nodes.view_box(width, band_h)).absolute(0.0, 0.0).size(width, band_h))
        .child(kit::label("Routing").absolute(14.0, 12.0))
        .child(
            row()
                .pin(None, Some(12.0), Some(16.0), None)
                .gap(14.0)
                .child(row().gap(6.0).center_y().child(el().size(18.0, 2.0).fill(TEXT_2())).child(text("Output").font(SMALL).color(DIM())))
                .child(row().gap(6.0).center_y().child(el().size(18.0, 1.0).fill(DIM())).child(text("Send").font(SMALL).color(DIM())))
                .child(el().w(8.0))
                .children(PluginFormat::ALL.into_iter().filter(|&f| daw_engine::daw_host::supports(f)).map(|f| legend(f.label(), format_color(f)))),
        )
}

fn insert_list(s: &State, fx: &[FxSlot], owner: &str, id: Option<TrackId>, g: Geo) -> El {
    let slots = fx.iter().enumerate().map(|(k, f)| {
        let c = if s.plugin_problem(f).is_some() { GHOST() } else { format_color(f.format) };
        let plugin = f.plugin.is_some();
        row()
            .key(g.key(&format!("insert-{}-{k}", id.map_or(0, |t| t.0))))
            .h(24.0)
            .role("button")
            .label(format!("{} on {owner}", f.name))
            .hover_fill(fg(0.06))
            .on_press(move |s: &mut State| s.show_fx(id, k))
            .on_double_press(move |s: &mut State| {
                if plugin {
                    s.open_plugin_editor(id, k);
                }
            })
            .px(7.0)
            .gap(7.0)
            .center_y()
            .radius(6.0)
            .fill(fg(0.035))
            .border(1.0, fg(0.07))
            .opacity(if f.bypass { 0.5 } else { 1.0 })
            .child(kit::dot(c, 6.0))
            .child(text(f.name.clone()).font(SMALL).color(TEXT_2()).truncate())
    });
    let add_key = g.key(&format!("insert-add-{}", id.map_or(0, |t| t.0)));
    let add = row()
            .key(add_key.clone())
            .h(24.0)
            .center()
            .radius(6.0)
            .border(1.0, fg(0.07))
            .hover_fill(fg(0.05))
            .role("button")
            .label(format!("Add insert to {owner}"))
            .child(text("+").font(SMALL).color(GHOST()))
            .on_press_tx(move |s: &mut State, tx: &mut rune_ui::Tx| super::fx::add_menu(s, id, &add_key, tx));
    let list = col().key(g.key(&format!("inserts-{}", id.map_or(0, |t| t.0)))).gap(4.0).grow(1.0).min_h(0.0).scroll(rune_ui::ScrollSpec::default()).children(slots).child(add);
    col().gap(4.0).h(g.inserts as f32 * 28.0 + 14.0).child(caption("Inserts")).child(list)
}

/// The strip's sends: drag one for its level, right click it for the rest, + for another.
fn send_list(s: &State, t: Option<&Track>, color: Color, base: &str) -> El {
    let p = &s.project;
    let sends = t.map(|t| t.sends.as_slice()).unwrap_or(&[]);
    const SHOWN: usize = 2;
    let add = t.map(|t| {
        let (id, anchor) = (t.id, format!("{base}-add"));
        row()
            .key(anchor.clone())
            .w(18.0)
            .h(14.0)
            .center()
            .radius(4.0)
            .hover_fill(fg(0.1))
            .role("button")
            .label(format!("Add a send from {}", t.name))
            .child(text("+").font(SMALL).color(DIM()))
            .on_press_tx(move |s: &mut State, tx: &mut Tx| super::dock::add_send_menu(s, id, &anchor, tx))
    });
    let list = sends.iter().enumerate().take(SHOWN).map(|(k, snd)| {
        let id = t.map(|t| t.id).unwrap_or(TrackId(0));
        let frac = scale::fill(snd.level_db);
        let name = p.track(snd.to).map(|t| t.name.clone()).unwrap_or_else(|| "?".into());
        let ink = if snd.mute { fg(0.25) } else { color };
        let tag = format!("{}{}", scale::db_text(snd.level_db), if snd.pre_fader { " pre" } else { "" });
        let face = col()
            .w_full()
            .gap(3.0)
            .child(row().justify_between().gap(4.0).child(text(name.clone()).font(MONO).color(DIM()).truncate().min_w(0.0)).child(text(tag).font(MONO).color(if snd.mute { GHOST() } else { DIM() })))
            .child(el().w_full().h(4.0).radius(2.0).fill(fg(0.06)).child(el().w_frac(frac.max(0.03)).h_full().radius(2.0).fill(ink).box_shadow(glow(ink, 6.0, if snd.mute { 0.0 } else { 0.8 }))));
        let range = kit::NumberRange { per_point: 0.004, min: 0.0, max: 1.0, reset: scale::fill(0.0) as f64 };
        kit::drag_number(&format!("{base}-{k}"), frac as f64, range, face, &format!("Send to {name} level"), move |s: &mut State, v, g| {
            let db = scale::top_to_db(1.0 - v as f32);
            if let Some(e) = change_send(s, id, k, |x| x.level_db = db) {
                s.gesture("Send level", e, g);
            }
        })
        .on_secondary_press(move |s: &mut State, at, tx| send_menu(s, id, k, at, tx))
    });
    let more = (sends.len() > SHOWN).then(|| text(format!("{} more in Routing", sends.len() - SHOWN)).font(SCALE).color(GHOST()));
    col().gap(4.0).h(62.0).child(row().justify_between().center_y().child(caption("Sends")).children(add)).children(list).children(more)
}

/// Send `k` of track `id` changed by `f`, as an edit.
fn change_send(s: &State, id: TrackId, k: usize, f: impl FnOnce(&mut daw_core::TrackSend)) -> Option<Edit> {
    let mut sends = s.project.track(id)?.sends.clone();
    f(sends.get_mut(k)?);
    Some(Edit::SetSends { id, sends })
}

fn send_menu(s: &mut State, id: TrackId, k: usize, at: rune_ui::PointerPress, tx: &mut Tx) {
    let Some(snd) = s.project.track(id).and_then(|t| t.sends.get(k)) else { return };
    let menu = rune_ui::PopupMenu::new()
        .item(rune_ui::PopupItem::new("pre", "Before the fader").checked(snd.pre_fader))
        .item(rune_ui::PopupItem::new("mute", "Mute").checked(snd.mute))
        .separator()
        .item(rune_ui::PopupItem::new("remove", "Remove send"));
    tx.popup_menu(menu, at, move |s: &mut State, picked, _| {
        let edit = match picked {
            Some("pre") => change_send(s, id, k, |x| x.pre_fader = !x.pre_fader).map(|e| ("Send pre-fader", e)),
            Some("mute") => change_send(s, id, k, |x| x.mute = !x.mute).map(|e| ("Mute send", e)),
            Some("remove") => s.project.track(id).map(|t| ("Remove send", Edit::SetSends { id, sends: t.sends.iter().enumerate().filter(|(j, _)| *j != k).map(|(_, x)| x.clone()).collect() })),
            _ => None,
        };
        if let Some((label, e)) = edit {
            s.edit(label, e);
        }
    });
}

fn fader_scale(h: f32) -> El {
    scale::MARKS.iter().fold(el().w(22.0).h(h), |c, (db, at)| {
        let txt = if *db <= -60.0 { "−∞".to_string() } else if *db > 0.0 { format!("+{db:.0}") } else { format!("{db:.0}") };
        c.child(text(txt).font(SCALE).color(GHOST()).absolute(0.0, at * h - 5.0))
    })
}

struct StripSpec<'a> {
    key: String,
    id: Option<TrackId>,
    name: String,
    sub: String,
    color: Color,
    db: f32,
    pan: f32,
    meter: &'a Meter,
    palette: Palette,
    fx: &'a [FxSlot],
    track: Option<&'a Track>,
}

fn volume_edit(id: Option<TrackId>, db: f32) -> Edit {
    match id {
        Some(id) => Edit::Volume { id, db },
        None => Edit::MasterVolume { db },
    }
}

fn pan_edit(id: Option<TrackId>, pan: f32) -> Edit {
    match id {
        Some(id) => Edit::Pan { id, pan },
        None => Edit::MasterPan { pan },
    }
}

fn strip(s: &State, spec: StripSpec, width: f32, g: Geo) -> El {
    let StripSpec { key, id, name, sub, color, db, pan, meter: m, palette, fx, track } = spec;
    let master = id.is_none();
    let selected = id.is_some() && s.selected == id;
    let target = id.map_or(super::devices::Target::Master, super::devices::Target::Track);
    let h = g.fader_h;
    let docked = g.docked_here();
    let fader_key = g.key(&if master { "fader-master".to_string() } else { format!("fader-{key}") });
    let fader = kit::fader(&fader_key, db, h, color, &format!("{name} volume"), move |s: &mut State, db, gst: Gesture| s.gesture("Volume", volume_edit(id, db), gst));
    let knob = kit::pan_knob(&g.key(&format!("pan-{key}")), pan, color, &format!("{name} pan"), move |s: &mut State, pan, gst| s.gesture("Pan", pan_edit(id, pan), gst));
    let fader_area = el()
        .key(g.key(&if master { "fader-well".to_string() } else { format!("fader-well-{key}") }))
        .grow(1.0)
        .min_h(if docked { 56.0 } else { FADER_H + 16.0 })
        .radius(10.0)
        .fill(WELL())
        .border(1.0, fg(0.05))
        .child(row().pin(Some(4.0), Some(8.0), Some(4.0), Some(8.0)).gap(6.0).children((h >= SCALE_MIN_H).then(|| fader_scale(h))).child(fader).child(meter::stereo(m, h, if master { 12.0 } else { 7.0 }, 3.0, &palette)));
    let readout = row()
        .justify_between()
        .child(text(scale::db_text(db)).font(READOUT).color(TEXT()))
        .child(text("−∞").key(g.key(&format!("peak-{key}"))).font(MONO).color(FAINT()).w(40.0).live_text(&m.readout));
    let buttons: El = match track {
        Some(t) => {
            let tid = t.id;
            let (mute, solo) = (t.mute, t.solo);
            row()
                .gap(4.0)
                .child(chip(&g.key(&format!("strip-mute-{key}")), "M", mute, MUTE(), &format!("Mute {name}"), (width - 24.0) / 2.0).on_press(move |s: &mut State| s.edit("Mute", Edit::Mute { id: tid, on: !mute })))
                .child(chip(&g.key(&format!("strip-solo-{key}")), "S", solo, CYAN(), &format!("Solo {name}"), (width - 24.0) / 2.0).on_press(move |s: &mut State| s.edit("Solo", Edit::Solo { id: tid, on: !solo })))
        }
        None => row().h(24.0).center().child(text("Out 1/2").font(MONO).color(GHOST())),
    };
    let mut card = col()
        .key(g.key(&format!("strip-{key}")))
        .w(width)
        .gap(if docked { 6.0 } else { 12.0 })
        .padding(if docked { 8.0 } else { 10.0 })
        .radius(14.0)
        .fill(if master { STRIP_MASTER().alpha(0.82) } else { STRIP().alpha(0.74) })
        .backdrop_blur(14.0)
        .border(1.0, if s.device_hover == Some(target) { CYAN().alpha(0.8) } else if selected { color.alpha(0.66) } else { fg(0.07) })
        .child(el().w_full().h(4.0).radius(2.0).fill(color).box_shadow(glow(color, 14.0, 0.9)))
        .child(col().gap(2.0).child(text(name.clone()).font(NAME).color(TEXT()).truncate()).child(text(sub).font(SUB).color(FAINT()).truncate()))
        .child(insert_list(s, fx, &name, id, g))
        .children(g.sends.then(|| send_list(s, track, color, &g.key(&format!("sends-{key}")))))
        .child(row().gap(8.0).center().child(knob).child(text(kit::pan_text(pan)).font(MONO).color(TEXT_2()).w(30.0)))
        .child(fader_area)
        .child(readout)
        .child(buttons);
    card = super::devices::target(card, target);
    if let Some(tid) = id {
        let index = shown(&s.project).iter().position(|t| t.id == tid).unwrap_or(0);
        card = card
            .on_press(move |s: &mut State| s.selected = Some(tid))
            .on_secondary_press(move |s: &mut State, at, tx| menus::track_context(s, tid, at, tx))
            .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| super::reorder(s, d, tx, tid, index, width + GAP, g.from));
    }
    if selected { card.box_shadow(glow(color, 30.0, 0.19)) } else { card.shadow(10.0, 30.0, SHADOW()) }
}

fn shown(p: &Project) -> Vec<&Track> {
    p.tracks.iter().filter(|t| !p.hidden(t.id)).collect()
}

/// The shown tracks in the order they are drawn, making room for one being dragged.
fn drawn(s: &State) -> Vec<&Track> {
    super::order(s).into_iter().filter_map(|id| s.project.track(id)).collect()
}

fn master_spec<'a>(s: &'a State, key: &str) -> StripSpec<'a> {
    let p = &s.project;
    StripSpec {
        key: key.into(),
        id: None,
        name: "Master".into(),
        sub: "Output".into(),
        color: TEXT(),
        db: p.master.volume_db,
        pan: p.master.pan,
        meter: &s.lives.master,
        palette: Palette::master(),
        fx: &p.master.fx,
        track: None,
    }
}

pub fn view(s: &State, g: Geo) -> El {
    let tracks = drawn(s);
    let mut strip_row = row().gap(GAP).grow(1.0).min_h(0.0).items_stretch().children(strips(s, g)).children(ghost(s, 0.0, 0.0, 0.0, g));
    if tracks.is_empty() {
        strip_row = strip_row.child(
            kit::empty_state(icon::ROUTE, "Only the master so far", "Tracks you add show up here as channel strips.").grow(0.0).w(360.0).child(kit::text_button("mixer-add", "Add track", Some(CYAN())).on_press(|s: &mut State| s.add_track())),
        );
    }
    col()
        .key("mixer")
        .grow(1.0)
        .min_h(0.0)
        .padding(16.0)
        .gap(10.0)
        .scroll_x()
        .child(col().gap(10.0).grow(1.0).min_h(0.0).items_center().children((!tracks.is_empty()).then(|| routing(s, &tracks, g))).child(strip_row))
}

fn track_spec<'a>(t: &'a Track, meter: &'a Meter, key: String, sub: String) -> StripSpec<'a> {
    StripSpec {
        key,
        id: Some(t.id),
        name: t.name.clone(),
        sub,
        color: rgb(t.color),
        db: t.volume_db,
        pan: t.pan,
        meter,
        palette: Palette::of(rgb(t.color)),
        fx: &t.fx,
        track: Some(t),
    }
}

/// A see-through copy of the strip being dragged, following the pointer. `x0` and `y0` are
/// where the first strip starts.
fn ghost(s: &State, x0: f32, y0: f32, bottom: f32, g: Geo) -> Option<El> {
    let f = s.float().filter(|f| f.from == g.from)?;
    let t = s.project.track(f.id)?;
    let meter = s.lives.track(f.id);
    let card = strip(s, track_spec(t, &meter, format!("ghost-{}", f.id.0), subtitle(&s.project, t)), g.w, g);
    Some(
        row()
            .key(g.key("strip-ghost"))
            .motion(rune_ui::Spring::NONE)
            .pin(Some(x0 + (f.place * f.pitch).max(0.0)), Some(y0), None, Some(bottom))
            .w(f.size)
            .radius(14.0)
            .fill(PANEL())
            .opacity(0.96)
            .shadow(0.0, 30.0, SHADOW())
            .child(card.grow(1.0)),
    )
}

/// The track strips and the master, as the screen and the dock both lay them out. Only the
/// strips in view are built, so a big session's mixer costs what a small one's does.
fn strips(s: &State, g: Geo) -> Vec<El> {
    let ids: std::rc::Rc<[TrackId]> = drawn(s).iter().map(|t| t.id).collect();
    let keys = ids.clone();
    let tracks = row().key(g.key("track-strips")).gap(GAP).items_stretch().virtual_cols(
        ids.len(),
        g.w + GAP,
        move |_: &State, i| format!("strip-{}", keys[i].0).into(),
        move |s: &State, i| match s.project.track(ids[i]) {
            Some(t) => {
                let m = s.lives.track(t.id);
                super::hide(s, strip(s, track_spec(t, &m, t.id.0.to_string(), subtitle(&s.project, t)), g.w, g), t.id, g.from)
            }
            None => el(),
        },
    );
    vec![tracks, strip(s, master_spec(s, "master"), g.master_w, g)]
}

/// The mixer docked under the arrange view: the same strips, with what doesn't fit left out.
/// The mixer under the arrange view. When the panel is too short for the strips they keep
/// their height and the panel scrolls, rather than squashing.
pub fn compact(s: &State, g: Geo) -> El {
    col().key("dock-mixer").w_full().grow(1.0).min_h(0.0).scroll_xy().child(
        row()
            .key("dock-mixer-strips")
            .min_h(g.height)
            .gap(GAP)
            .padding(16.0)
            .pt(12.0)
            .items_stretch()
            .children(strips(s, g))
            .children(ghost(s, 16.0, 12.0, 16.0, g)),
    )
}
