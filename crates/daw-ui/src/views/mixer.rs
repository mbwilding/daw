use super::{DragFrom, menus};
use crate::app::State;
use crate::kit::{self, Gesture, Meter, Palette, caption, chip, icon, meter, scale, unavailable};
use crate::theme::*;
use daw_core::{Edit, FxSlot, PluginFormat, Project, Track, TrackId};
use rune_ui::{Color, Drag, El, LineCap, Path, Shape, canvas, col, el, memo, row, text};

const GAP: f32 = 8.0;
pub const FADER_H: f32 = 196.0;
const DOCK_FADER_H: f32 = 94.0;

#[derive(Clone, Copy)]
pub struct Geo {
    pub w: f32,
    pub master_w: f32,
    pub band_h: f32,
    pub fader_h: f32,
}

impl Geo {
    pub fn fit(size: Option<[f32; 2]>, fader_h: Option<f32>, tracks: usize) -> Self {
        let [width, height] = size.unwrap_or([1408.0, 780.0]);
        let n = tracks as f32;
        let avail = width - 32.0 - GAP * n;
        let w = (avail / (n + 1.3)).clamp(116.0, 210.0);
        Geo { w, master_w: (w * 1.3).max(150.0), band_h: (height * 0.16).clamp(124.0, 260.0), fader_h: fader_h.unwrap_or(FADER_H).max(40.0) }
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

/// How long the routing takes to follow strips to their new places.
pub const ROUTE_SECS: f64 = 0.3;

pub fn format_color(f: PluginFormat) -> Color {
    match f {
        PluginFormat::Builtin => TEAL,
        PluginFormat::Clap => CYAN,
        PluginFormat::Vst3 => VIOLET,
        PluginFormat::Au => AMBER,
        PluginFormat::Vst2 => ORANGE,
    }
}

fn subtitle(p: &Project, t: &Track) -> String {
    let n = p.children(t.id).count();
    match (n, t.parent.and_then(|id| p.track(id))) {
        (0, None) => "Track".into(),
        (0, Some(f)) => format!("In {}", f.name),
        (n, _) => format!("Folder · {n} {}", if n == 1 { "track" } else { "tracks" }),
    }
}

/// A routing link: from a strip to its folder or the master, or a send.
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
        out.push(Wire { from: i, to: t.parent.and_then(slot), send: false, color: rgb(t.color) });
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
    let mut band = el().key("routing").w(width).h(band_h).radius(16.0).clip_rounded(16.0).fill(SIDE.alpha(0.72)).border(1.0, white(0.06));
    let dragged = s.track_drag.filter(|d| d.from == DragFrom::Mixer).and_then(|d| Some((shown.iter().position(|t| t.id == d.id)?, d.at.clamp(0.0, width - g.w) + g.w / 2.0)));
    let eased = s.route_from.as_ref().map(|(start, left)| {
        let k = ((s.frame_time() - start) / ROUTE_SECS).clamp(0.0, 1.0) as f32;
        (1.0 - (1.0 - k).powi(3), left)
    });
    let centre = |slot: Option<usize>| match (slot, dragged, &eased) {
        (Some(i), Some((j, x)), _) if i == j => x,
        (Some(i), _, Some((k, left))) => {
            let from = left.iter().find(|(id, _)| *id == shown[i].id).map_or(i as f32, |&(_, f)| f);
            g.centre_at(from + (i as f32 - from) * k)
        }
        _ => g.centre(slot, n),
    };
    for (k, w) in wires(shown).iter().enumerate() {
        let (x0, x1) = (centre(Some(w.from)), centre(w.to));
        let key = (width as i32, band_h as i32, x0 as i32, x1 as i32, w.send, shown[w.from].color.0);
        let meter = s.lives.track(shown[w.from].id);
        band = band.child(memo(format!("wire-{k}"), key, || canvas(wire_shape(w, x0, x1, g, n)).absolute(0.0, 0.0).size(width, band_h)).live_opacity(&meter.activity));
    }
    let nodes = (0..=n).fold(Shape::new(), |sh, i| {
        let (slot, color) = if i < n { (Some(i), rgb(shown[i].color)) } else { (None, TEXT) };
        let (x, y) = (centre(slot), band_h - 12.0);
        let ring: Vec<[f32; 2]> = (0..24)
            .map(|k| {
                let a = k as f32 * std::f32::consts::TAU / 24.0;
                [x + a.cos() * 5.0, y + a.sin() * 5.0]
            })
            .collect();
        sh.fill(ring.clone(), BG).stroke(ring.into_iter().chain([[x + 5.0, y]]).collect::<Vec<_>>(), 2.0, color)
    });
    let legend = |name: &str, c: Color| row().gap(6.0).center_y().child(kit::dot(c, 6.0)).child(text(name.to_string()).font(SMALL).color(DIM));
    band.child(canvas(nodes.view_box(width, band_h)).absolute(0.0, 0.0).size(width, band_h))
        .child(kit::label("Routing").absolute(14.0, 12.0))
        .child(
            row()
                .pin(None, Some(12.0), Some(16.0), None)
                .gap(14.0)
                .child(row().gap(6.0).center_y().child(el().size(18.0, 2.0).fill(TEXT_2)).child(text("Output").font(SMALL).color(DIM)))
                .child(row().gap(6.0).center_y().child(el().size(18.0, 1.0).fill(DIM)).child(text("Send").font(SMALL).color(DIM)))
                .child(el().w(8.0))
                .children([("Built-in", PluginFormat::Builtin), ("CLAP", PluginFormat::Clap), ("VST3", PluginFormat::Vst3), ("AU", PluginFormat::Au), ("VST", PluginFormat::Vst2)].into_iter().map(|(n, f)| legend(n, format_color(f)))),
        )
}

fn insert_list(fx: &[FxSlot], owner: &str) -> El {
    col().gap(4.0).h(4.0 * 28.0 + 14.0).child(caption("Inserts")).children(fx.iter().map(|f| {
        let c = format_color(f.format);
        row()
            .h(24.0)
            .px(7.0)
            .gap(7.0)
            .center_y()
            .radius(6.0)
            .fill(white(0.035))
            .border(1.0, white(0.07))
            .opacity(if f.bypass { 0.5 } else { 1.0 })
            .child(kit::dot(c, 6.0))
            .child(text(f.name.clone()).font(SMALL).color(TEXT_2).truncate())
    }))
    .child(unavailable(row().h(24.0).center().radius(6.0).border(1.0, white(0.07)).role("button").label(format!("Add insert to {owner}")).child(text("+").font(SMALL).color(GHOST)), "Plugin hosting is coming in a later phase"))
}

fn send_list(p: &Project, t: Option<&Track>, color: Color) -> El {
    let sends = t.map(|t| t.sends.as_slice()).unwrap_or(&[]);
    col().gap(4.0).h(62.0).child(caption("Sends")).children(sends.iter().map(|snd| {
        let frac = scale::fill(snd.level_db).max(0.05);
        let name = p.track(snd.to).map(|t| t.name.clone()).unwrap_or_else(|| "?".into());
        col()
            .gap(3.0)
            .child(row().justify_between().child(text(name).font(MONO).color(DIM).truncate()).child(text(format!("{:.0}", snd.level_db)).font(MONO).color(DIM)))
            .child(el().w_full().h(4.0).radius(2.0).fill(white(0.06)).child(el().w_frac(frac).h_full().radius(2.0).fill(color).box_shadow(glow(color, 6.0, 0.8))))
    }))
}

fn fader_scale(h: f32) -> El {
    scale::MARKS.iter().fold(el().w(22.0).h(h), |c, (db, at)| {
        let txt = if *db <= -60.0 { "−∞".to_string() } else if *db > 0.0 { format!("+{db:.0}") } else { format!("{db:.0}") };
        c.child(text(txt).font(SCALE).color(GHOST).absolute(0.0, at * h - 5.0))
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
    let h = g.fader_h;
    let fader_key = if master { "fader-master".to_string() } else { format!("fader-{key}") };
    let fader = kit::fader(&fader_key, db, h, color, &format!("{name} volume"), move |s: &mut State, db, gst: Gesture| s.gesture("Volume", volume_edit(id, db), gst));
    let knob = kit::pan_knob(&format!("pan-{key}"), pan, color, &format!("{name} pan"), move |s: &mut State, pan, gst| s.gesture("Pan", pan_edit(id, pan), gst));
    let fader_area = el()
        .key(if master { "fader-well".to_string() } else { format!("fader-well-{key}") })
        .grow(1.0)
        .min_h(FADER_H + 16.0)
        .radius(10.0)
        .fill(WELL)
        .border(1.0, white(0.05))
        .child(row().pin(Some(4.0), Some(8.0), Some(4.0), Some(8.0)).gap(6.0).child(fader_scale(h)).child(fader).child(meter::stereo(m, h, if master { 12.0 } else { 7.0 }, 3.0, &palette)));
    let readout = row()
        .justify_between()
        .child(text(scale::db_text(db)).font(READOUT).color(TEXT))
        .child(text("−∞").key(format!("peak-{key}")).font(MONO).color(FAINT).w(40.0).live_text(&m.readout));
    let buttons: El = match track {
        Some(t) => {
            let tid = t.id;
            let (mute, solo) = (t.mute, t.solo);
            row()
                .gap(4.0)
                .child(chip(&format!("strip-mute-{key}"), "M", mute, MUTE, &format!("Mute {name}"), (width - 24.0) / 2.0).on_press(move |s: &mut State| s.edit("Mute", Edit::Mute { id: tid, on: !mute })))
                .child(chip(&format!("strip-solo-{key}"), "S", solo, CYAN, &format!("Solo {name}"), (width - 24.0) / 2.0).on_press(move |s: &mut State| s.edit("Solo", Edit::Solo { id: tid, on: !solo })))
        }
        None => row().h(24.0).center().child(text("Out 1/2").font(MONO).color(GHOST)),
    };
    let mut card = col()
        .key(format!("strip-{key}"))
        .w(width)
        .gap(12.0)
        .padding(10.0)
        .radius(14.0)
        .fill(if master { STRIP_MASTER.alpha(0.82) } else { STRIP.alpha(0.74) })
        .backdrop_blur(14.0)
        .border(1.0, if selected { color.alpha(0.66) } else { white(0.07) })
        .child(el().w_full().h(4.0).radius(2.0).fill(color).box_shadow(glow(color, 14.0, 0.9)))
        .child(col().gap(2.0).child(text(name.clone()).font(NAME).color(TEXT).truncate()).child(text(sub).font(SUB).color(FAINT).truncate()))
        .child(insert_list(fx, &name))
        .child(send_list(&s.project, track, color))
        .child(row().gap(8.0).center().child(knob).child(text(kit::pan_text(pan)).font(MONO).color(TEXT_2).w(30.0)))
        .child(fader_area)
        .child(readout)
        .child(buttons);
    if let Some(tid) = id {
        let index = shown(&s.project).iter().position(|t| t.id == tid).unwrap_or(0);
        card = card
            .on_press(move |s: &mut State| s.selected = Some(tid))
            .on_secondary_press(move |s: &mut State, at, tx| menus::track_context(s, tid, at, tx))
            .on_drag(move |s: &mut State, d: &mut Drag, _| super::reorder(s, d, tid, index, width + GAP, DragFrom::Mixer));
    }
    if selected { card.box_shadow(glow(color, 30.0, 0.19)) } else { card.shadow(10.0, 30.0, SHADOW) }
}

fn shown(p: &Project) -> Vec<&Track> {
    p.tracks.iter().filter(|t| !p.hidden(t.id)).collect()
}

fn master_spec<'a>(s: &'a State, key: &str) -> StripSpec<'a> {
    let p = &s.project;
    StripSpec {
        key: key.into(),
        id: None,
        name: "Master".into(),
        sub: "Output".into(),
        color: TEXT,
        db: p.master.volume_db,
        pan: p.master.pan,
        meter: &s.lives.master,
        palette: Palette::master(),
        fx: &p.master.fx,
        track: None,
    }
}

pub fn view(s: &State, g: Geo) -> El {
    let p = &s.project;
    let tracks = shown(p);
    let metres: Vec<_> = tracks.iter().map(|t| s.lives.track(t.id)).collect();
    let strips = tracks.iter().zip(&metres).map(|(t, m)| drag_marks(s, strip(s, track_spec(t, m, t.id.0.to_string(), subtitle(p, t)), g.w, g), Some(t.id), GAP));
    let mut strip_row = row()
        .gap(GAP)
        .grow(1.0)
        .min_h(0.0)
        .items_stretch()
        .children(strips.collect::<Vec<_>>())
        .child(drag_marks(s, strip(s, master_spec(s, "master"), g.master_w, g), None, GAP))
        .children(ghost(s, 0.0, 0.0, 0.0, Some(g)));
    if tracks.is_empty() {
        strip_row = strip_row.child(
            kit::empty_state(icon::ROUTE, "Only the master so far", "Tracks you add show up here as channel strips.").grow(0.0).w(360.0).child(kit::text_button("mixer-add", "Add track", Some(CYAN)).on_press(|s: &mut State| s.add_track())),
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

fn compact_strip(s: &State, spec: StripSpec) -> El {
    let StripSpec { key, id, name, color, db, meter: m, palette, track, .. } = spec;
    let master = id.is_none();
    let selected = id.is_some() && s.selected == id;
    let fader = kit::mini_fader(&format!("dock-fader-{key}"), db, DOCK_FADER_H, color, &format!("{name} volume"), move |s: &mut State, db, g| s.gesture("Volume", volume_edit(id, db), g));
    let buttons: El = match track {
        Some(t) => {
            let tid = t.id;
            let (mute, solo) = (t.mute, t.solo);
            row()
                .gap(4.0)
                .child(chip(&format!("dock-mute-{key}"), "M", mute, MUTE, &format!("Mute {name}"), 30.0).grow(1.0).on_press(move |s: &mut State| s.edit("Mute", Edit::Mute { id: tid, on: !mute })))
                .child(chip(&format!("dock-solo-{key}"), "S", solo, CYAN, &format!("Solo {name}"), 30.0).grow(1.0).on_press(move |s: &mut State| s.edit("Solo", Edit::Solo { id: tid, on: !solo })))
        }
        None => row().h(24.0),
    };
    let mut card = col()
        .key(format!("dock-strip-{key}"))
        .grow(if master { 1.3 } else { 1.0 })
        .min_w(if master { 96.0 } else { 74.0 })
        .max_w(if master { 170.0 } else { 130.0 })
        .gap(6.0)
        .padding(8.0)
        .radius(10.0)
        .fill(if master { STRIP_MASTER.alpha(0.82) } else { STRIP.alpha(0.74) })
        .border(1.0, if selected { color.alpha(0.66) } else { white(0.07) })
        .child(el().w_full().h(3.0).radius(2.0).fill(color).box_shadow(glow(color, 10.0, 0.9)))
        .child(col().gap(1.0).child(text(name).font(NAME).color(TEXT).truncate()).child(text(format!("{} dB", scale::db_text(db))).font(MONO).color(DIM).truncate()))
        .child(row().gap(4.0).px(4.0).py(6.0).radius(8.0).fill(WELL).border(1.0, white(0.05)).child(fader).child(meter::stereo(m, DOCK_FADER_H, if master { 8.0 } else { 5.0 }, 2.0, &palette)))
        .child(buttons);
    if let Some(tid) = id {
        let index = shown(&s.project).iter().position(|t| t.id == tid).unwrap_or(0);
        card = card.on_press(move |s: &mut State| s.selected = Some(tid)).on_drag(move |s: &mut State, d: &mut Drag, _| {
            let pitch = d.w + 6.0;
            super::reorder(s, d, tid, index, pitch, DragFrom::Dock)
        });
    }
    if selected { card.box_shadow(glow(color, 18.0, 0.16)) } else { card }
}

/// Dim the strip being dragged, and mark the gap before this strip (the master for the end)
/// where it would drop.
fn drag_marks(s: &State, card: El, id: Option<TrackId>, gap: f32) -> El {
    let Some(d) = s.track_drag else { return card };
    let shown = shown(&s.project);
    let index = match id {
        Some(t) => shown.iter().position(|x| x.id == t),
        None => Some(shown.len()),
    };
    let card = if id == Some(d.id) { card.opacity(0.3) } else { card };
    if index == Some(d.gap) { card.child(el().key("strip-drop").pin(Some(-gap / 2.0 - 1.0), Some(0.0), None, Some(0.0)).w(2.0).radius(1.0).fill(CYAN)) } else { card }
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
/// where the first strip starts; without `g` it is a docked strip.
fn ghost(s: &State, x0: f32, y0: f32, bottom: f32, g: Option<Geo>) -> Option<El> {
    let d = s.track_drag.filter(|d| d.from == if g.is_some() { DragFrom::Mixer } else { DragFrom::Dock })?;
    let t = s.project.track(d.id)?;
    let meter = s.lives.track(d.id);
    let key = format!("ghost-{}", d.id.0);
    let card = match g {
        Some(g) => strip(s, track_spec(t, &meter, key, subtitle(&s.project, t)), g.w, g),
        None => compact_strip(s, track_spec(t, &meter, key, String::new())),
    };
    Some(
        row()
            .key("strip-ghost")
            .motion(rune_ui::Spring::NONE)
            .pin(Some(x0 + d.at.max(0.0)), Some(y0), None, Some(bottom))
            .w(d.size)
            .radius(if g.is_some() { 14.0 } else { 10.0 })
            .fill(PANEL)
            .opacity(0.96)
            .shadow(0.0, 30.0, SHADOW)
            .child(card.grow(1.0)),
    )
}

/// The mixer docked under the arrange view.
pub fn compact(s: &State) -> El {
    let p = &s.project;
    let tracks = shown(p);
    let metres: Vec<_> = tracks.iter().map(|t| s.lives.track(t.id)).collect();
    let strips: Vec<El> = tracks.iter().zip(&metres).map(|(t, m)| drag_marks(s, compact_strip(s, track_spec(t, m, t.id.0.to_string(), String::new())), Some(t.id), 6.0)).collect();
    row()
        .key("dock-mixer")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(6.0)
        .padding(16.0)
        .pt(12.0)
        .scroll_x()
        .children(strips)
        .child(drag_marks(s, compact_strip(s, master_spec(s, "master")), None, 6.0))
        .children(ghost(s, 16.0, 12.0, 16.0, None))
}
