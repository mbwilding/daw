//! The reverb's editor: the tail's decay time across the spectrum, shaped by the decay EQ, and
//! the EQ after it, over the live spectrum, with cards for the space, character and dynamics.

use crate::fx_kit::{FreqView, PIANO_H, piano, snap};
use crate::fx_kit::{self, bar, change, circle, controls, display_h, editor, group, knobs_in, picker, read, ring, toggle, under};
use crate::fx_kit::ModDrops;
use crate::fx_host::FxHost;
use crate::kit::Gesture;
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::{DECAY_BANDS, DecayShape, FilterShape, NitrousMode, POST_BANDS, Placement, REVERB_DECAY_START, REVERB_POST_START, Reverb, ReverbStyle};
use rune_ui::{Cursor, Drag, El, Key, KeyEvent, Phase, PointerEvent, PopupItem, PopupMenu, Shape, Tx, WheelEvent, canvas, col, el, text};
use std::time::Instant;

pub const SHORTEST: f32 = 0.1;
pub const LONGEST: f32 = 20.0;
/// The post EQ layer's ranges either side of 0 dB, and the decay layer's.
pub const RANGES: [f32; 3] = [30.0, 18.0, 9.0];
pub const DB: f32 = 24.0;
pub const MARGIN: f32 = 16.0;
pub const HIT: f32 = 12.0;
pub const RATE: f32 = crate::fx_kit::RATE;

/// The post EQ shapes a reverb band can take.
pub const POST_SHAPES: [FilterShape; 6] = [FilterShape::Bell, FilterShape::LowShelf, FilterShape::LowCut, FilterShape::HighShelf, FilterShape::HighCut, FilterShape::Notch];
pub const SLOPES: [u8; 8] = [6, 12, 18, 24, 36, 48, 72, 96];

pub fn slope_name(v: u8) -> &'static str {
    match v {
        6 => "6 dB/oct",
        12 => "12 dB/oct",
        18 => "18 dB/oct",
        24 => "24 dB/oct",
        36 => "36 dB/oct",
        48 => "48 dB/oct",
        72 => "72 dB/oct",
        _ => "96 dB/oct",
    }
}

/// What a drag on the display holds.
#[derive(Clone, Copy, Debug)]
pub struct ReverbGrab {
    band: Option<usize>,
    start: Reverb,
}

/// The display's range either side of 0 dB: the post EQ layer's as picked, the decay layer's fixed.
pub fn range<S: FxHost>(s: &S) -> f32 {
    if s.ui().reverb_post { RANGES[s.ui().reverb_range.min(RANGES.len() - 1)] } else { DB }
}

pub fn secs_y(s: f32, h: f32) -> f32 {
    let t = (s.clamp(SHORTEST, LONGEST) / SHORTEST).ln() / (LONGEST / SHORTEST).ln();
    h - MARGIN - t * (h - 2.0 * MARGIN)
}

pub fn y_secs(y: f32, h: f32) -> f32 {
    let t = ((h - MARGIN - y) / (h - 2.0 * MARGIN).max(1.0)).clamp(0.0, 1.0);
    SHORTEST * (LONGEST / SHORTEST).powf(t)
}

pub fn gain_y(g: f32, h: f32, db: f32) -> f32 {
    h / 2.0 - g / db * (h / 2.0 - MARGIN)
}

pub fn y_gain(y: f32, h: f32, db: f32) -> f32 {
    ((h / 2.0 - y) / (h / 2.0 - MARGIN) * db).clamp(-30.0, 30.0)
}

pub fn dots(r: &Reverb, v: FreqView, post: bool, [w, h]: [f32; 2], db: f32) -> Vec<(usize, [f32; 2])> {
    if post {
        return r.post.iter().enumerate().filter(|(_, b)| b.used).map(|(i, b)| (i, [v.x(b.freq, w), gain_y(if b.shape.has_gain() { b.gain_db } else { 0.0 }, h, db)])).collect();
    }
    r.decay.iter().enumerate().filter(|(_, b)| b.used).map(|(i, b)| (i, [v.x(b.freq, w), secs_y(r.decay_secs() * b.ratio, h)])).collect()
}

pub fn hit(r: &Reverb, v: FreqView, post: bool, at: [f32; 2], size: [f32; 2], db: f32) -> Option<usize> {
    dots(r, v, post, size, db).into_iter().map(|(i, p)| (i, (p[0] - at[0]).hypot(p[1] - at[1]))).filter(|(_, d)| *d <= HIT * 1.6).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
}

pub fn shape(r: &Reverb, v: FreqView, post: bool, chosen: Option<usize>, [w, h]: [f32; 2], db: f32, keys: bool) -> Shape {
    let freqs: Vec<f32> = (0..=200).map(|k| v.f(k as f32 / 200.0 * w, w)).collect();
    let mut sh = Shape::new();
    for s in [0.2, 0.5, 1.0, 2.0, 5.0, 10.0] {
        sh = sh.rect([0.0, secs_y(s, h), w, 1.0], fg(if post { 0.015 } else { 0.035 }));
    }
    let decay: Vec<[f32; 2]> = daw_dsp::reverb_decay_curve(r, crate::fx_kit::rate(), &freqs).iter().zip(&freqs).map(|(s, &f)| [v.x(f, w), secs_y(*s, h)]).collect();
    let eq: Vec<[f32; 2]> = daw_dsp::reverb_post_response(r, crate::fx_kit::rate(), &freqs).iter().zip(&freqs).map(|(g, &f)| [v.x(f, w), gain_y(g.clamp(-db * 1.4, db), h, db)]).collect();
    let (front, back) = if post { (&eq, &decay) } else { (&decay, &eq) };
    sh = sh.stroke(back.clone(), 1.5, fg(0.25));
    let color = if post { TEAL() } else { VIOLET() };
    sh = under(sh, front, if post { h / 2.0 } else { h - MARGIN }, color.alpha(0.12));
    sh = sh.stroke(front.clone(), 2.0, color);
    if keys {
        sh = piano(sh, v, [w, h]);
    }
    for (i, p) in dots(r, v, post, [w, h], db) {
        let on = if post { r.post[i].on } else { r.decay[i].on };
        sh = circle(sh, p, 6.0, if on { fx_kit::band_color(i) } else { fg(0.3) });
        if chosen == Some(i) {
            sh = ring(sh, p, 9.5, 2.0, TEXT().alpha(0.9));
        }
    }
    sh
}

pub fn drag<S: FxHost>(s: &mut S, d: &mut Drag, tx: &mut Tx, owner: Option<TrackId>, slot: usize) {
    let Some(r) = read::<Reverb>(s, owner, slot) else { return };
    let post = s.ui_mut().reverb_post;
    let size = [d.w, d.h];
    let (db, keys) = (range(s), s.ui_mut().reverb_piano);
    let v = crate::fx_view::view_at(s, owner, slot);
    match d.phase {
        Phase::Down if crate::kit::double(d.clicks) => {
            s.ui_mut().reverb_grab = None;
            let freq = snap(v.f(d.x, d.w), keys);
            let mut next = r;
            let added = if post {
                let shape = if freq < 120.0 {
                    FilterShape::LowCut
                } else if freq > 10_000.0 {
                    FilterShape::HighCut
                } else {
                    FilterShape::Bell
                };
                next.add_post(shape, freq)
            } else {
                let shape = if freq < 200.0 {
                    DecayShape::LowShelf
                } else if freq > 6000.0 {
                    DecayShape::HighShelf
                } else {
                    DecayShape::Bell
                };
                next.add_decay(shape, freq)
            };
            if let Some(i) = added {
                s.ui_mut().reverb_band = Some(i);
                change::<Reverb>(s, owner, slot, "Add band", Gesture::Step, |x| *x = next);
            }
        }
        Phase::Down => {
            let band = hit(&r, v, post, [d.x, d.y], size, db);
            s.ui_mut().reverb_band = band;
            if band.is_none() && post {
                return;
            }
            s.ui_mut().reverb_grab = Some(ReverbGrab { band, start: r });
            change::<Reverb>(s, owner, slot, if band.is_some() { "Reverb band" } else { "Space" }, Gesture::Begin, |_| {});
        }
        Phase::Move => {
            let Some(g) = s.ui_mut().reverb_grab else { return };
            let k = if tx.mods().shift { 0.15 } else { 1.0 };
            let start = g.start;
            let (w, h) = (d.w, d.h);
            let label = if g.band.is_some() { "Reverb band" } else { "Space" };
            change::<Reverb>(s, owner, slot, label, Gesture::Update, |r| {
                *r = start;
                match g.band {
                    None => {
                        let to = y_secs(secs_y(start.decay_secs(), h) + d.dy * k, h) / start.decay_rate;
                        r.space = to.clamp(0.2, 10.0);
                    }
                    Some(i) => {
                        let Some(&(_, [x, y])) = dots(&start, v, post, [w, h], db).iter().find(|(j, _)| *j == i) else { return };
                        let (x, y) = (x + d.dx * k, y + d.dy * k);
                        let freq = snap(v.f(x, w), keys).clamp(20.0, 20_000.0);
                        if post {
                            let b = &mut r.post[i];
                            b.freq = freq;
                            if b.shape.has_gain() {
                                b.gain_db = y_gain(y, h, db);
                            }
                        } else {
                            let b = &mut r.decay[i];
                            b.freq = freq;
                            if b.shape != DecayShape::Notch {
                                b.ratio = (y_secs(y, h) / start.decay_secs()).clamp(0.25, 4.0);
                            }
                        }
                    }
                }
            });
        }
        Phase::Up => {
            if let Some(g) = s.ui_mut().reverb_grab.take() {
                let label = if g.band.is_some() { "Reverb band" } else { "Space" };
                change::<Reverb>(s, owner, slot, label, if d.cancelled() { Gesture::Cancel } else { Gesture::Commit }, |_| {});
            }
        }
    }
}

pub fn remove<S: FxHost>(s: &mut S, owner: Option<TrackId>, slot: usize, i: usize) {
    let post = s.ui_mut().reverb_post;
    change::<Reverb>(s, owner, slot, "Delete band", Gesture::Step, |r| {
        if post {
            r.post[i] = Default::default();
        } else {
            r.decay[i] = Default::default();
        }
    });
    s.ui_mut().reverb_band = None;
}

pub fn toggle_band<S: FxHost>(s: &mut S, owner: Option<TrackId>, slot: usize, i: usize) {
    let post = s.ui_mut().reverb_post;
    change::<Reverb>(s, owner, slot, "Band on", Gesture::Step, |r| {
        if post {
            r.post[i].on = !r.post[i].on;
        } else {
            r.decay[i].on = !r.decay[i].on;
        }
    });
}

pub fn menu<S: FxHost>(s: &mut S, tx: &mut Tx, at: rune_ui::PointerPress, owner: Option<TrackId>, slot: usize, i: usize) {
    let Some(r) = read::<Reverb>(s, owner, slot) else { return };
    let post = s.ui_mut().reverb_post;
    let (shapes, on) = if post {
        let b = r.post[i];
        (POST_SHAPES.iter().enumerate().fold(PopupMenu::new(), |m, (k, sh)| m.item(PopupItem::new(format!("shape:{k}"), sh.name()).checked(b.shape == *sh))), b.on)
    } else {
        let b = r.decay[i];
        (DecayShape::ALL.iter().enumerate().fold(PopupMenu::new(), |m, (k, sh)| m.item(PopupItem::new(format!("shape:{k}"), sh.name()).checked(b.shape == *sh))), b.on)
    };
    let menu = PopupMenu::new().submenu("Shape", shapes).separator().item(PopupItem::new("toggle", if on { "Disable band" } else { "Enable band" })).item(PopupItem::new("delete", "Delete band"));
    tx.popup_menu(s.hint(menu), at, move |s: &mut S, picked, _| {
        let Some(id) = picked else { return };
        if let Some(k) = id.strip_prefix("shape:").and_then(|k| k.parse::<usize>().ok()) {
            return change::<Reverb>(s, owner, slot, "Band shape", Gesture::Step, |r| {
                if post {
                    r.post[i].shape = POST_SHAPES[k.min(POST_SHAPES.len() - 1)];
                } else {
                    r.decay[i].shape = DecayShape::ALL[k.min(DecayShape::ALL.len() - 1)];
                }
            });
        }
        match id {
            "toggle" => toggle_band(s, owner, slot, i),
            "delete" => remove(s, owner, slot, i),
            _ => {}
        }
    });
}

pub fn key<S: FxHost>(s: &mut S, k: &KeyEvent, owner: Option<TrackId>, slot: usize) -> bool {
    let Some(i) = s.ui_mut().reverb_band else { return false };
    match &k.key {
        Key::Delete | Key::Backspace => remove(s, owner, slot, i),
        Key::Text(t) if t.eq_ignore_ascii_case("e") => toggle_band(s, owner, slot, i),
        _ => return false,
    }
    true
}

pub fn wheel<S: FxHost>(s: &mut S, e: &WheelEvent, owner: Option<TrackId>, slot: usize) -> bool {
    let Some(i) = s.ui_mut().reverb_band else { return false };
    let post = s.ui_mut().reverb_post;
    let by = (e.dy * if e.mods.shift { 0.002 } else { 0.01 }).exp();
    change::<Reverb>(s, owner, slot, "Band Q", Gesture::Step, |r| {
        if post {
            r.post[i].q = (r.post[i].q * by).clamp(0.1, 18.0);
        } else {
            r.decay[i].q = (r.decay[i].q * by).clamp(0.1, 10.0);
        }
    });
    true
}

pub fn band_card<S: FxHost>(s: &S, owner: Option<TrackId>, slot: usize, b: &daw_core::fx::Builtin, r: &Reverb) -> El {
    let post = s.ui().reverb_post;
    let chosen = s.ui().reverb_band.filter(|&i| if post { i < POST_BANDS && r.post[i].used } else { i < DECAY_BANDS && r.decay[i].used });
    let Some(i) = chosen else {
        let auto = post.then(|| toggle(&format!("reverb-auto-{slot}"), "Auto gain", r.auto_gain, TEAL(), "Make up the EQ's change in level", move |s: &mut S| change::<Reverb>(s, owner, slot, "Auto gain", Gesture::Step, |r| r.auto_gain = !r.auto_gain)));
        let hint = if post { "Double-click to add an EQ band" } else { "Double-click to add a decay band · drag up and down for the space" };
        return group(if post { "EQ" } else { "Decay EQ" }, auto.into_iter().chain([fx_kit::hint(hint).max_w(200.0)]));
    };
    let c = fx_kit::band_color(i);
    let on = toggle(&format!("reverb-band-on-{slot}"), "On", if post { r.post[i].on } else { r.decay[i].on }, c, "Turn this band on or off", move |s: &mut S| toggle_band(s, owner, slot, i));
    let drop = fx_kit::action(&format!("reverb-band-remove-{slot}"), "Remove", "Remove this band", 92.0).on_press(move |s: &mut S| remove(s, owner, slot, i));
    if !post {
        let band = r.decay[i];
        let pick = picker(&format!("reverb-decay-shape-{slot}"), &DecayShape::ALL, DecayShape::name, band.shape, Some(c), move |s: &mut S, v| change::<Reverb>(s, owner, slot, "Band shape", Gesture::Step, |r| r.decay[i].shape = v));
        let dials: Vec<usize> = (0..3).filter(|&k| k != 1 || band.shape != DecayShape::Notch).map(|k| REVERB_DECAY_START + 3 * i + k).collect();
        return group(&format!("Decay band {}", i + 1), [col().gap(5.0).child(pick).child(on).child(drop)].into_iter().chain(knobs_in::<S>(owner, slot, b, dials, c)));
    }
    let band = r.post[i];
    let mut pick = col().gap(5.0).child(picker(&format!("reverb-post-shape-{slot}"), &POST_SHAPES, FilterShape::name, band.shape, Some(c), move |s: &mut S, v| change::<Reverb>(s, owner, slot, "Band shape", Gesture::Step, |r| r.post[i].shape = v)));
    if matches!(band.shape, FilterShape::LowCut | FilterShape::HighCut) {
        pick = pick.child(picker(&format!("reverb-slope-{slot}"), &SLOPES, slope_name, band.slope, None, move |s: &mut S, v| change::<Reverb>(s, owner, slot, "Band slope", Gesture::Step, |r| r.post[i].slope = v)));
    }
    let pick = pick.child(picker(&format!("reverb-place-{slot}"), &Placement::ALL, Placement::name, band.placement, None, move |s: &mut S, v| change::<Reverb>(s, owner, slot, "Band placement", Gesture::Step, |r| r.post[i].placement = v)));
    let dials: Vec<usize> = (0..3).filter(|&k| k != 1 || band.shape.has_gain()).map(|k| REVERB_POST_START + 3 * i + k).collect();
    group(&format!("EQ band {}", i + 1), [pick, col().gap(5.0).child(on).child(drop)].into_iter().chain(knobs_in::<S>(owner, slot, b, dials, c)))
}

/// Set the reverb in `slot` to sound like the impulse response in `path`. One undo step.
pub fn match_impulse<S: FxHost>(s: &mut S, owner: Option<TrackId>, slot: usize, path: &std::path::Path) -> Result<(), String> {
    let Some(base) = read::<Reverb>(s, owner, slot) else { return Err("that slot isn't a reverb".into()) };
    let ir = s.decode(path, RATE as u32, 12.0)?;
    let fit = daw_dsp::reverb_fit(&ir, RATE, &base)?;
    change::<Reverb>(s, owner, slot, "Match impulse response", Gesture::Step, |r| *r = fit);
    s.notice(format!("Matched {}", path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())));
    Ok(())
}

pub fn pick_impulse<S: FxHost>(s: &mut S, tx: &mut Tx, owner: Option<TrackId>, slot: usize) {
    s.pick_audio(tx, "Impulse response to match", move |s: &mut S, path| match_impulse(s, owner, slot, path));
}

/// How long freeze is held down before letting go of it unfreezes, rather than latching it.
pub const HOLD_SECS: f32 = 0.35;

/// Whether a press on freeze latches it: not when it follows straight on from the button being
/// held down, so that letting go of a hold doesn't freeze it again.
pub fn freeze_latches(held: Option<(Instant, bool)>, now: Instant) -> bool {
    !held.is_some_and(|(up, long)| long && now.duration_since(up).as_secs_f32() < 0.25)
}

/// Freeze while the button is held down, without an undo step or automation.
pub fn freeze_drag<S: FxHost>(s: &mut S, phase: Phase, cancelled: bool, owner: Option<TrackId>, slot: usize) {
    match phase {
        Phase::Down => {
            s.ui_mut().reverb_freeze_held = Some((Instant::now(), false));
            if read::<Reverb>(s, owner, slot).is_some_and(|r| !r.freeze) {
                fx_kit::listen(s, owner, slot, |b| {
                    if let daw_core::Builtin::Reverb(r) = b {
                        r.freeze = true;
                    }
                });
            }
        }
        Phase::Move => {}
        Phase::Up => {
            fx_kit::unlisten(s);
            let long = s.ui_mut().reverb_freeze_held.is_some_and(|(at, _)| at.elapsed().as_secs_f32() >= HOLD_SECS);
            s.ui_mut().reverb_freeze_held = (!cancelled).then(|| (Instant::now(), long));
        }
    }
}

/// The freeze switch: a click latches it, holding it down freezes only while held.
pub fn freeze_switch<S: FxHost>(r: &Reverb, owner: Option<TrackId>, slot: usize) -> El {
    toggle(&format!("reverb-freeze-{slot}"), "Freeze", r.freeze, CYAN(), "Hold the tail forever, taking nothing new: click to latch, or hold it down to freeze while held", move |s: &mut S| {
        if freeze_latches(s.ui_mut().reverb_freeze_held.take(), Instant::now()) {
            change::<Reverb>(s, owner, slot, "Freeze", Gesture::Step, |r| r.freeze = !r.freeze);
        }
    })
    .on_drag(move |s: &mut S, d: &mut Drag, _: &mut Tx| freeze_drag(s, d.phase, d.cancelled(), owner, slot))
}

/// The reverb's output level, each channel, with its peak, along the display's right edge.
pub fn output_meter<S: FxHost>(s: &S, [w, h]: [f32; 2]) -> El {
    let meter = crate::kit::meter::stereo(&s.ui().fx_lives.out, (h - 44.0).max(24.0), 5.0, 2.0, &crate::kit::Palette::of(VIOLET()));
    col().absolute(w - 44.0, 8.0).w(36.0).gap(4.0).items_center().child(text("−∞").w(36.0).font(SCALE).color(TEXT_2()).live_text(&s.ui().fx_lives.out.readout)).child(meter)
}

pub const HINT: &str = "Drag up and down for the space · double-click to add a band · drag a band for frequency and decay, scroll for Q · right-click for its shape · Delete removes it";
pub const POST_HINT: &str = "Double-click to add an EQ band · drag a band for frequency and gain, scroll for Q · right-click for its shape · Delete removes it";

pub fn view<S: FxHost>(s: &S, owner: Option<TrackId>, slot: usize, r: &Reverb) -> El {
    s.ui().fx_lives.graph.set([0.0, -60.0, 0.0]);
    let Some(b) = s.builtin(owner, slot).copied() else { return el() };
    let [w, _] = s.ui().fx_lives.size.get();
    let h = display_h(s);
    let post = s.ui().reverb_post;
    let chosen = s.ui().reverb_band.filter(|&i| if post { i < POST_BANDS && r.post[i].used } else { i < DECAY_BANDS && r.decay[i].used });
    let bpm = s.bpm();
    let mut caption = format!("{} · {:.2} s · predelay {:.0} ms", r.style.name(), r.decay_secs(), r.predelay_secs(bpm) * 1000.0);
    if r.freeze {
        caption.push_str(" · frozen");
    }
    let db = range(s);
    let v = crate::fx_view::view_at(s, owner, slot);
    let mut layers = vec![canvas(shape(r, v, post, chosen, [w, h], db, s.ui().reverb_piano).view_box(w, h)).absolute(0.0, 0.0).size(w, h)];
    if !post {
        let mut last = f32::INFINITY;
        for secs in [0.5, 1.0, 2.0, 5.0, 10.0] {
            let y = secs_y(secs, h) - 12.0;
            if y >= 26.0 && last - y >= 14.0 {
                layers.push(text(format!("{secs} s")).font(SCALE).color(GHOST()).absolute(6.0, y));
                last = y;
            }
        }
    }
    layers.push(fx_kit::tag(caption, TEXT_2(), 6.0, 5.0));
    layers.push(output_meter(s, [w, h]));
    layers.push(fx_kit::zoom_strip::<S>(owner, slot, [w, h - fx_kit::ZOOM_H - if s.ui().reverb_piano { PIANO_H } else { 0.0 }]));
    let shown = fx_kit::display_in(s, "fx-display", [w, h], v, db, if post { db / 3.0 } else { f32::INFINITY }, layers)
        .help(if post { POST_HINT } else { HINT })
        .cursor(if s.ui().reverb_grab.is_some() { Cursor::Grabbing } else { Cursor::Grab })
        .focusable(true)
        .on_key(move |s: &mut S, k: &KeyEvent, _: &mut Tx| key(s, k, owner, slot))
        .on_wheel(move |s: &mut S, e: WheelEvent, _| s.wheel_adjusts() && wheel(s, &e, owner, slot))
        .on_drag(move |s: &mut S, d: &mut Drag, tx: &mut Tx| drag(s, d, tx, owner, slot))
        .mod_drops::<S>(owner, slot, |b, _, _| fx_kit::param_named(b, "Space"))
        .on_secondary_press_local(move |s: &mut S, p: PointerEvent, tx: &mut Tx| {
            let Some(r) = read::<Reverb>(s, owner, slot) else { return };
            if let Some(i) = hit(&r, crate::fx_view::view_at(s, owner, slot), s.ui_mut().reverb_post, [p.x, p.y], [p.w, p.h], range(s)) {
                s.ui_mut().reverb_band = Some(i);
                menu(s, tx, p.window(), owner, slot, i);
            }
        });
    let layer = fx_kit::toggle(&format!("reverb-layer-{slot}"), "Post EQ", post, TEAL(), "Edit the EQ after the reverb instead of the decay EQ", |s: &mut S| {
        s.ui_mut().reverb_post = !s.ui_mut().reverb_post;
        s.ui_mut().reverb_band = None;
    });
    let style = picker(&format!("reverb-style-{slot}"), &ReverbStyle::ALL, ReverbStyle::name, r.style, Some(VIOLET()), move |s: &mut S, v| change::<Reverb>(s, owner, slot, "Reverb style", Gesture::Step, |r| r.style = v));
    let freeze = freeze_switch::<S>(r, owner, slot);
    let sync = toggle(&format!("reverb-presync-{slot}"), "Sync", r.predelay_sync, VIOLET(), "Predelay follows the tempo", move |s: &mut S| change::<Reverb>(s, owner, slot, "Predelay sync", Gesture::Step, |r| r.predelay_sync = !r.predelay_sync));
    let gate = toggle(&format!("reverb-gate-{slot}"), "Gate", r.gate, VIOLET(), "Cut the tail once the input stops", move |s: &mut S| change::<Reverb>(s, owner, slot, "Gate", Gesture::Step, |r| r.gate = !r.gate));
    let gate_sync = toggle(&format!("reverb-gatesync-{slot}"), "Sync", r.gate_sync, VIOLET(), "The gate's hold follows the tempo", move |s: &mut S| change::<Reverb>(s, owner, slot, "Gate sync", Gesture::Step, |r| r.gate_sync = !r.gate_sync));
    let (space, character, motion) = style_cards(r.style);
    let mut picks = col().gap(5.0).child(style.clone());
    if r.style == ReverbStyle::Nitrous {
        picks = picks.child(picker(&format!("reverb-nitrous-{slot}"), &NitrousMode::ALL, NitrousMode::name, r.nitrous, Some(VIOLET()), move |s: &mut S, v| change::<Reverb>(s, owner, slot, "Nitrous mode", Gesture::Step, |r| r.nitrous = v)));
    }
    let motion = (!motion.is_empty()).then(|| group(if r.style == ReverbStyle::Hall { "Spin" } else { "Chorus" }, knobs_in::<S>(owner, slot, &b, motion.iter().copied(), VIOLET())));
    let cards = controls([
        group("Space", std::iter::once(picks.child(freeze)).chain(knobs_in::<S>(owner, slot, &b, space.iter().copied(), VIOLET()))),
        group("Character", knobs_in::<S>(owner, slot, &b, character.iter().copied(), VIOLET())),
    ]
    .into_iter()
    .chain(motion)
    .chain([
        group("Predelay", std::iter::once(sync).chain(knobs_in::<S>(owner, slot, &b, [if r.predelay_sync { 3 } else { 2 }], VIOLET()))),
        group("Cut", knobs_in::<S>(owner, slot, &b, [15, 16], TEAL())),
        group("Dynamics", [col().gap(5.0).child(gate).child(gate_sync)].into_iter().chain(knobs_in::<S>(owner, slot, &b, [9, if r.gate_sync { 11 } else { 10 }], VIOLET()))),
        band_card(s, owner, slot, &b, r),
        group("Output", knobs_in::<S>(owner, slot, &b, [12, 13, 14], TEAL())),
    ]));
    let matching = s.opens_files().then(|| fx_kit::action(&format!("reverb-match-{slot}"), "Match IR…", "Set the reverb to sound like an impulse response file", 104.0).on_press_tx(move |s: &mut S, tx: &mut Tx| pick_impulse(s, tx, owner, slot)));
    let keys = fx_kit::toggle(&format!("reverb-piano-{slot}"), "Piano", s.ui().reverb_piano, TEAL(), "Show a keyboard along the display, and move bands from note to note", |s: &mut S| s.ui_mut().reverb_piano = !s.ui_mut().reverb_piano);
    let ranges = post.then(|| fx_kit::choices(&format!("reverb-range-{slot}"), &["±30 dB", "±18 dB", "±9 dB"], s.ui().reverb_range.min(RANGES.len() - 1), None, |s: &mut S, k| s.ui_mut().reverb_range = k));
    editor(s, owner, slot, shown, bar([layer, keys].into_iter().chain(ranges), matching), cards)
}

/// The dials each style shows in its Space, Character and motion cards.
pub fn style_cards(style: ReverbStyle) -> (&'static [usize], &'static [usize], &'static [usize]) {
    match style {
        ReverbStyle::Modern | ReverbStyle::Plate => (&[0, 1, 6], &[4, 5, 7, 8], &[]),
        ReverbStyle::Vintage => (&[0, 1, 6, 25], &[24, 26, 27, 5, 7, 8], &[22, 23]),
        ReverbStyle::Hall => (&[17, 0, 1, 6], &[5, 7, 8], &[18, 19]),
        ReverbStyle::Nitrous => (&[17, 20, 1, 6], &[21, 7, 8], &[22, 23]),
        ReverbStyle::Basin => (&[17, 20, 1, 6], &[7, 8], &[22, 23]),
    }
}
