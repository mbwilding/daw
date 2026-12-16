//! The routing window: where a track plays, its sends, the sends it receives and
//! its outputs straight to the device, each with its controls; or the master's outputs. The
//! routing matrix shows every track's at once.

use crate::app::State;
use crate::kit::{self, Gesture, icon};
use crate::theme::*;
use daw_core::{Edit, HwOut, SendId, SendMode, SendSignal, Track, TrackId, TrackSend};
use rune_ui::{Color, El, PopupItem, PopupMenu, PointerPress, Tx, col, row, text};

/// How wide the name at the start of each row is, so their controls line up.
const NAME_W: f32 = 160.0;

/// The window over everything, for track `owner` or the master with `None`.
pub fn view(s: &State, owner: Option<TrackId>, height: f32) -> El {
    let title = match owner.and_then(|id| s.project.track(id)) {
        Some(t) => format!("{} routing", t.name),
        None if owner.is_none() => "Master channels and outputs".to_string(),
        None => "Routing".to_string(),
    };
    let close = kit::ghost_button("io-close", icon::CLOSE, 28.0, "Close").on_press(|s: &mut State| s.io_window = None);
    let card = kit::dialog::<State>("io-window", &title, 780.0, 18.0)
        .gap(12.0)
        .child(row().w_full().center_y().justify_between().child(text(title.clone()).font(TITLE).color(TEXT())).child(close))
        .child(kit::dialog_body("io-body", body(s, owner, "io"), height, 100., 640.));
    kit::scrim("io-scrim", card, |s: &mut State| s.io_window = None)
}

/// The routing of track `owner`, or the master's outputs with `None`, its keys starting `base`.
pub fn body(s: &State, owner: Option<TrackId>, base: &str) -> El {
    let Some(id) = owner else {
        let n = s.project.master.channels;
        let channels = row().gap(10.0).center_y().child(text("The master carries").font(BODY).color(TEXT_2())).child(super::chans::channels_picker(&format!("{base}-master-channels"), None, "The master", n));
        return col().gap(10.0).child(kit::caption("Channels")).child(channels).child(outputs(s, None, &s.project.master.outputs, base));
    };
    let Some(t) = s.project.track(id) else { return col() };
    let up = t.parent.and_then(|p| s.project.track(p)).map_or("Master", |f| f.name.as_str());
    let parent = kit::chip(&format!("{base}-parent"), "On", t.parent_send, CYAN(), format!("Send {} to {up}", t.name), 40.0).on_press(move |s: &mut State| s.toggle_output(id, None));
    let sends = t.sends.iter().map(|snd| {
        let to = s.project.track(snd.to);
        send_row(t, &s.autorec.send(t.id, snd), (to.map_or("?", |x| x.name.as_str()), to.map_or(FAINT(), |x| track_rgb(x.color))), &format!("{base}-send-{}", snd.id.0))
    });
    let receives: Vec<El> = s.project.receives(id).map(|(from, snd)| send_row(from, &s.autorec.send(from.id, snd), (from.name.as_str(), track_rgb(from.color)), &format!("{base}-recv-{}", snd.id.0))).collect();
    let add_send = format!("{base}-add-send");
    let add_recv = format!("{base}-add-receive");
    col()
        .gap(10.0)
        .child(row().center_y().gap(10.).child(kit::caption("Recording input").w(NAME_W))
            .child(super::arrange::input_selector(s, t, format!("{base}-input"), 260., 28.)))
        .child(kit::caption("Parent send"))
        .child(
            row()
                .gap(10.0)
                .center_y()
                .child(kit::dot(track_rgb(t.color), 7.0))
                .child(text(t.name.clone()).font(BODY).color(TEXT_2()))
                .child(text("→").font(BODY).color(GHOST()))
                .child(output_picker(s, t, base))
                .child(parent)
                .child(super::chans::route_chip(&format!("{base}-parent-chans"), super::chans::Plug::Output(id), t.parent_chans))
                .child(super::chans::channels_picker(&format!("{base}-channels"), Some(id), &t.name, t.channels)),
        )
        .child(kit::caption("Playback offset"))
        .child(play_offset(t, base))
        .child(kit::caption("Sends"))
        .children(sends)
        .children(t.sends.is_empty().then(|| text("No sends").font(SMALL).color(FAINT())))
        .child(row().child(kit::text_button(&add_send, "Add send…", None).on_press(move |s: &mut State, tx: &mut Tx| super::dock::add_send_menu(s, id, &add_send, tx))))
        .child(kit::caption("Receives"))
        .children(receives.is_empty().then(|| text("No receives").font(SMALL).color(FAINT())))
        .children(receives)
        .child(row().child(kit::text_button(&add_recv, "Add receive…", None).on_press(move |s: &mut State, tx: &mut Tx| add_receive_menu(s, id, &add_recv, tx))))
        .child(outputs(s, Some(id), &t.output.pairs, base))
        .children(plugin_out(s, t, base))
}

/// Track `t`'s playback offset in milliseconds. Its items
/// and MIDI play early or late by it.
fn play_offset(t: &Track, base: &str) -> El {
    let id = t.id;
    let max = daw_core::edit::MAX_PLAY_OFFSET * 1000.0;
    let field = super::item_props::number(&format!("{base}-play-offset"), "Offset", t.play_offset * 1000.0, super::item_props::param("Playback offset", -max, max, daw_core::fx::Unit::Ms), (0.5, 0.0), move |s, v, g| {
        s.gesture("Track playback offset", Edit::PlayOffset { id, secs: v / 1000.0 }, g);
    });
    row().gap(10.0).center_y().child(field).child(text("Plays the track's items and MIDI early (below 0) or late; automation stays put.").font(SMALL).color(FAINT()).wrap().max_w(420.0))
}

/// Where `t` plays, as a button that picks it.
fn output_picker(s: &State, t: &Track, base: &str) -> El {
    let (out, id) = (s.output_summary(t), t.id);
    let key = format!("{base}-output");
    let face = kit::text_button(&key, &out, None).label(format!("{} plays to {out}; choose where", t.name));
    kit::on_menu(face, &key, move |s: &State| s.project.track(id).map_or_else(PopupMenu::new, |t| s.output_menu(t)), move |s: &mut State, p| s.pick_output(id, p))
}

/// The wheel over send `k` of track `id`'s level, half a decibel a notch.
pub fn send_level_wheel(s: &mut State, id: TrackId, k: daw_core::SendId, e: &rune_ui::WheelEvent) -> bool {
    let Some(db) = s.project.track(id).and_then(|t| t.send(k)).map(|x| s.autorec.send(id, x).level_db.max(-80.0) as f64) else { return false };
    let Some(v) = super::strip::wheel_value(s, super::strip::KNOB_WHEEL, e, db, super::strip::LEVEL_NOTCH, (-80.0, daw_core::mix::MAX_DB as f64)) else { return false };
    if let Some(e) = s.send_edit(id, k, |x| x.level_db = if v <= -80.0 { daw_core::mix::MIN_DB } else { v as f32 }) {
        s.gesture("Send level", e, Gesture::Step);
    }
    true
}

/// One send, from track `from`, with the track at its other end named: its level, pan, where it
/// taps the track, polarity, mono, what it carries, mute, and remove.
fn send_row(from: &Track, snd: &TrackSend, (name, color): (&str, Color), key: &str) -> El {
    let (id, k) = (from.id, snd.id);
    let level = kit::drag_number(
        &format!("{key}-level"),
        snd.level_db as f64,
        kit::NumberRange { per_point: 0.25, min: daw_core::mix::MIN_DB.max(-80.0) as f64, max: daw_core::mix::MAX_DB as f64, reset: 0.0 },
        row().w(76.0).h(26.0).px(8.0).center_y().radius(6.0).fill(fg(0.04)).border(1.0, fg(0.08)).child(text(kit::scale::db_text(snd.level_db)).font(MONO).color(TEXT())),
        &format!("Send to {name} level"),
        move |s: &mut State, v, g| {
            if let Some(e) = s.send_edit(id, k, |x| x.level_db = if v <= -80.0 { daw_core::mix::MIN_DB } else { v as f32 }) {
                s.gesture("Send level", e, g)
            }
        },
    )
    .on_wheel(move |s: &mut State, e: rune_ui::WheelEvent, _| send_level_wheel(s, id, k, &e));
    let pan_at = snd.pan;
    let pan = kit::pan_knob(&format!("{key}-pan"), snd.pan, track_rgb(from.color), &format!("Send to {name} pan"), move |s: &mut State, v, g| {
        if let Some(e) = s.send_edit(id, k, |x| x.pan = v) {
            s.gesture("Send pan", e, g)
        }
    })
    .on_wheel(move |s: &mut State, e: rune_ui::WheelEvent, _| {
        let Some(v) = super::strip::wheel_value(s, super::strip::KNOB_WHEEL, &e, pan_at as f64, super::strip::KNOB_NOTCH, (-1.0, 1.0)) else { return false };
        if let Some(e) = s.send_edit(id, k, |x| x.pan = v as f32) {
            s.gesture("Send pan", e, Gesture::Step);
        }
        true
    });
    let flag = |what: &'static str, label: &'static str, on: bool, c: Color, aria: &str, w: f32, f: fn(&mut TrackSend)| {
        kit::chip(&format!("{key}-{what}"), label, on, c, aria.to_string(), w).on_press(move |s: &mut State| {
            if let Some(e) = s.send_edit(id, k, f) {
                s.edit(aria_label(what), e)
            }
        })
    };
    let mode = choose(&format!("{key}-mode"), short_mode(snd.mode), snd.mode != SendMode::PostFader, AMBER(), "Where the send taps the track", 54.0, PopupMenu::picker(SendMode::ALL.map(|m| (format!("mode-{}", mode_id(m)), m.label())), &format!("mode-{}", mode_id(snd.mode))), id, k);
    let signal = choose(&format!("{key}-signal"), short_signal(snd.signal), snd.signal != SendSignal::Audio, VIOLET(), "What the send carries", 54.0, PopupMenu::picker(SendSignal::ALL.map(|v| (format!("signal-{}", signal_id(v)), v.label())), &format!("signal-{}", signal_id(snd.signal))), id, k);
    let remove = kit::ghost_button(&format!("{key}-remove"), icon::CLOSE, 26.0, format!("Remove send to {name}")).on_press(move |s: &mut State| s.remove_send(id, k));
    row()
        .key(key.to_string())
        .gap(8.0)
        .center_y()
        .child(kit::dot(color, 7.0))
        .child(text(name.to_string()).font(BODY).color(TEXT()).w(NAME_W).truncate())
        .child(level)
        .child(pan)
        .child(super::chans::route_chip(&format!("{key}-chans"), super::chans::Plug::Send(id, k), snd.chans))
        .child(mode)
        .child(flag("polarity", "Ø", snd.polarity, CYAN(), "Flip send polarity", 28.0, |x| x.polarity = !x.polarity))
        .child(flag("mono", "Mono", snd.mono, CYAN(), "Send in mono", 44.0, |x| x.mono = !x.mono))
        .child(signal)
        .child(flag("mute", "M", snd.mute, MUTE(), "Mute send", 28.0, |x| x.mute = !x.mute))
        .child(remove)
}

fn aria_label(what: &str) -> &'static str {
    match what {
        "polarity" => "Send polarity",
        "mono" => "Send mono",
        _ => "Mute send",
    }
}

/// A chip naming a choice that opens `menu`, run through [`pick_send`] on send `k` of `id`.
#[allow(clippy::too_many_arguments)]
fn choose(key: &str, label: &str, on: bool, c: Color, aria: &str, w: f32, menu: PopupMenu, id: TrackId, k: SendId) -> El {
    let face = kit::chip(key, label, on, c, aria.to_string(), w).role("button");
    kit::on_menu(face, key, move |_: &State| menu.clone(), move |s: &mut State, p| pick_send(s, id, k, Some(p)))
}

fn short_mode(m: SendMode) -> &'static str {
    match m {
        SendMode::PostFader => "Post",
        SendMode::PreFader => "Pre",
        SendMode::PreFx => "Pre-FX",
    }
}

fn mode_id(m: SendMode) -> &'static str {
    match m {
        SendMode::PostFader => "post",
        SendMode::PreFader => "pre",
        SendMode::PreFx => "pre-fx",
    }
}

fn short_signal(v: SendSignal) -> &'static str {
    match v {
        SendSignal::Audio => "Audio",
        SendSignal::Midi => "MIDI",
        SendSignal::Both => "A+M",
    }
}

fn signal_id(v: SendSignal) -> &'static str {
    match v {
        SendSignal::Audio => "audio",
        SendSignal::Midi => "midi",
        SendSignal::Both => "both",
    }
}

/// The send context menu includes muting it
/// first and removing it last.
pub fn send_menu(snd: &TrackSend) -> PopupMenu {
    let m = PopupMenu::new().item(PopupItem::new("mute", "Mute send").checked(snd.mute)).separator();
    let m = SendMode::ALL.into_iter().fold(m, |m, x| m.item(PopupItem::new(format!("mode-{}", mode_id(x)), x.label()).checked(snd.mode == x)));
    let m = m.separator().item(PopupItem::new("polarity", "Invert polarity").checked(snd.polarity)).item(PopupItem::new("mono", "Mono").checked(snd.mono)).separator();
    let m = SendSignal::ALL.into_iter().fold(m, |m, x| m.item(PopupItem::new(format!("signal-{}", signal_id(x)), x.label()).checked(snd.signal == x)));
    m.separator().item(PopupItem::new("remove", "Remove send"))
}

/// Run a pick from [`send_menu`] on send `k` of track `id`.
pub fn pick_send(s: &mut State, id: TrackId, k: SendId, picked: Option<&str>) {
    let Some(p) = picked else { return };
    if p == "remove" {
        return s.remove_send(id, k);
    }
    let mode = SendMode::ALL.into_iter().find(|&m| p.strip_prefix("mode-") == Some(mode_id(m)));
    let signal = SendSignal::ALL.into_iter().find(|&v| p.strip_prefix("signal-") == Some(signal_id(v)));
    let (label, e) = match p {
        "polarity" => ("Send polarity", s.send_edit(id, k, |x| x.polarity = !x.polarity)),
        "mono" => ("Send mono", s.send_edit(id, k, |x| x.mono = !x.mono)),
        "mute" => ("Mute send", s.send_edit(id, k, |x| x.mute = !x.mute)),
        _ if mode.is_some() => ("Send mode", s.send_edit(id, k, |x| x.mode = mode.unwrap_or_default())),
        _ if signal.is_some() => ("Send carries", s.send_edit(id, k, |x| x.signal = signal.unwrap_or_default())),
        _ => return,
    };
    if let Some(e) = e {
        s.edit(label, e);
    }
}

/// The tracks that could send to `id` without feeding back.
fn sources(s: &State, id: TrackId) -> Vec<&Track> {
    let routing = s.project.routing();
    s.project.tracks.iter().filter(|x| x.id != id && !routing.feeds(id, x.id)).collect()
}

fn tracks_menu(tracks: &[&Track], prefix: &str) -> PopupMenu {
    if tracks.is_empty() {
        return PopupMenu::new().item(PopupItem::new(format!("{prefix}none"), "No other tracks").enabled(false));
    }
    tracks.iter().fold(PopupMenu::new(), |m, x| m.item(PopupItem::new(format!("{prefix}{}", x.id.0), x.name.clone())))
}

/// Pick a track to send to `id`.
fn add_receive_menu(s: &State, id: TrackId, anchor: &str, tx: &mut Tx) {
    tx.popup_menu(crate::keys::hint(&s.settings, tracks_menu(&sources(s, id), "")), anchor.to_string(), move |s: &mut State, picked, _| {
        if let Some(from) = picked.and_then(|p| p.parse().ok()).map(TrackId) {
            s.add_send(from, id);
        }
    });
}

/// The I/O button's right click menu: add a send, a receive or an output straight to the device
/// to track `owner`, or an output to the master with `None`.
pub fn add_menu(s: &mut State, owner: Option<TrackId>, at: PointerPress, tx: &mut Tx) {
    let menu = match owner.and_then(|id| s.project.track(id)) {
        Some(t) => {
            let routing = s.project.routing();
            let targets: Vec<&Track> = s.project.tracks.iter().filter(|x| x.id != t.id && !routing.feeds(x.id, t.id)).collect();
            PopupMenu::new()
                .submenu("Add send", tracks_menu(&targets, "send-"))
                .submenu("Add receive", tracks_menu(&sources(s, t.id), "receive-"))
                .submenu("Add hardware output", s.free_pairs_menu(&t.output.pairs, "out-"))
                .separator()
                .item(PopupItem::new("open", "Routing…"))
        }
        None => s.free_pairs_menu(&s.project.master.outputs, "out-").separator().item(PopupItem::new("open", "Master outputs…")),
    };
    tx.popup_menu(crate::keys::hint(&s.settings, menu), at, move |s: &mut State, picked, _| {
        let Some(p) = picked else { return };
        let number = |prefix: &str| p.strip_prefix(prefix).and_then(|n| n.parse::<u64>().ok());
        match (owner, p) {
            (_, "open") => s.io_window = Some(owner),
            (Some(id), _) if number("send-").is_some() => s.add_send(id, TrackId(number("send-").unwrap_or_default())),
            (Some(id), _) if number("receive-").is_some() => s.add_send(TrackId(number("receive-").unwrap_or_default()), id),
            _ => {
                if let Some(k) = number("out-") {
                    s.toggle_pair(owner, k as u16);
                }
            }
        }
    });
}

/// Outputs straight to the device, of track `owner` or the master with `None`: each with its
/// level, pan, polarity and mute, and a way to add another.
fn outputs(s: &State, owner: Option<TrackId>, outs: &[HwOut], base: &str) -> El {
    let add = format!("{base}-add-output");
    let rows = outs.iter().map(|o| hw_row(s, owner, o, &format!("{base}-out-{}", o.pair)));
    let anchor = add.clone();
    col()
        .gap(10.0)
        .child(kit::caption("Hardware outputs"))
        .children(rows)
        .children(outs.is_empty().then(|| text("None").font(SMALL).color(FAINT())))
        .child(row().child(kit::text_button(&add, "Add hardware output…", None).on_press(move |s: &mut State, tx: &mut Tx| {
            let outs = match owner {
                Some(id) => s.project.track(id).map(|t| t.output.pairs.as_slice()).unwrap_or(&[]),
                None => &s.project.master.outputs,
            };
            tx.popup_menu(crate::keys::hint(&s.settings, s.free_pairs_menu(outs, "")), anchor.clone(), move |s: &mut State, picked, _| {
                if let Some(k) = picked.and_then(|p| p.parse().ok()) {
                    s.toggle_pair(owner, k);
                }
            });
        })))
}

fn hw_row(s: &State, owner: Option<TrackId>, o: &HwOut, key: &str) -> El {
    let pair = o.pair;
    let name = s.pair_detail(pair);
    let change = move |s: &mut State, label: &str, g: Gesture, f: &dyn Fn(&mut HwOut)| {
        if let Some(e) = s.hw_edit(owner, pair, f) {
            s.gesture(label, e, g);
        }
    };
    let level = kit::drag_number(
        &format!("{key}-level"),
        o.level_db as f64,
        kit::NumberRange { per_point: 0.25, min: daw_core::mix::MIN_DB.max(-80.0) as f64, max: daw_core::mix::MAX_DB as f64, reset: 0.0 },
        row().w(76.0).h(26.0).px(8.0).center_y().radius(6.0).fill(fg(0.04)).border(1.0, fg(0.08)).child(text(kit::scale::db_text(o.level_db)).font(MONO).color(TEXT())),
        &format!("{name} level"),
        move |s: &mut State, v, g| change(s, "Output level", g, &|o| o.level_db = if v <= -80.0 { daw_core::mix::MIN_DB } else { v as f32 }),
    );
    let (db, pan_at) = (o.level_db.max(-80.0) as f64, o.pan as f64);
    let level = level.on_wheel(move |s: &mut State, e: rune_ui::WheelEvent, _| {
        let Some(v) = super::strip::wheel_value(s, super::strip::KNOB_WHEEL, &e, db, super::strip::LEVEL_NOTCH, (-80.0, daw_core::mix::MAX_DB as f64)) else { return false };
        change(s, "Output level", Gesture::Step, &|o| o.level_db = if v <= -80.0 { daw_core::mix::MIN_DB } else { v as f32 });
        true
    });
    let pan = kit::pan_knob(&format!("{key}-pan"), o.pan, TEAL(), &format!("{name} pan"), move |s: &mut State, v, g| change(s, "Output pan", g, &|o| o.pan = v)).on_wheel(move |s: &mut State, e: rune_ui::WheelEvent, _| {
        let Some(v) = super::strip::wheel_value(s, super::strip::KNOB_WHEEL, &e, pan_at, super::strip::KNOB_NOTCH, (-1.0, 1.0)) else { return false };
        change(s, "Output pan", Gesture::Step, &|o| o.pan = v as f32);
        true
    });
    let polarity = kit::chip(&format!("{key}-polarity"), "Ø", o.polarity, CYAN(), format!("Flip {name} polarity"), 28.0).on_press(move |s: &mut State| change(s, "Output polarity", Gesture::Step, &|o| o.polarity = !o.polarity));
    let mute = kit::chip(&format!("{key}-mute"), "M", o.mute, MUTE(), format!("Mute {name}"), 28.0).on_press(move |s: &mut State| change(s, "Mute output", Gesture::Step, &|o| o.mute = !o.mute));
    let remove = kit::ghost_button(&format!("{key}-remove"), icon::CLOSE, 26.0, format!("Stop playing to {name}")).on_press(move |s: &mut State| s.toggle_pair(owner, pair));
    row()
        .key(key.to_string())
        .gap(8.0)
        .center_y()
        .child(kit::dot(TEAL(), 7.0))
        .child(text(name).font(BODY).color(TEXT()).w(NAME_W).truncate())
        .children(match owner {
            Some(id) => s.project.track(id).map(|t| t.pairs()),
            None => Some(s.project.master.pairs()),
        }
        .map(|has| super::chans::hw_from_chip(&format!("{key}-from"), owner, has, pair, o.from)))
        .child(level)
        .child(pan)
        .child(polarity)
        .child(mute)
        .child(remove)
}

/// The plugin output pair `t` plays, with a way to stop.
fn plugin_out(s: &State, t: &Track, base: &str) -> Option<El> {
    let o = t.plugin_out?;
    let from = s.project.track(o.track);
    let fx = from.and_then(|f| f.fx.iter().find(|x| x.id == o.fx)).map_or("a missing plugin".to_string(), |x| x.name.clone());
    let name = format!("{fx} on {}, outputs {} and {}", from.map_or("?", |f| f.name.as_str()), o.pair * 2 + 1, o.pair * 2 + 2);
    let id = t.id;
    let stop = kit::text_button(&format!("{base}-plugin-out-stop"), "✕", None).label("Stop playing this plugin output").on_press(move |s: &mut State| s.edit("Plugin output", Edit::PluginOut { id, out: None }));
    Some(col().gap(8.0).child(kit::caption("Plugin output")).child(row().gap(10.0).center_y().children(from.map(|f| kit::dot(track_rgb(f.color), 7.0))).child(text(name).font(BODY).color(TEXT_2())).child(stop)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_receive_is_added_from_the_receiving_track_and_edits_the_senders_send() {
        let mut s = State::new();
        crate::demo::routing(&mut s);
        let (drums, bus) = (s.project.tracks[0].id, s.project.tracks.last().unwrap().id);
        let before = s.project.receives(bus).count();
        s.add_send(drums, bus);
        assert_eq!(s.project.receives(bus).count(), before + 1);
        let k = s.project.track(drums).unwrap().sends[0].id;
        for p in ["mode-pre-fx", "polarity", "mono", "signal-both", "mute"] {
            pick_send(&mut s, drums, k, Some(p));
        }
        let x = s.project.track(drums).unwrap().send(k).unwrap();
        assert_eq!((x.mode, x.polarity, x.mono, x.signal, x.mute), (SendMode::PreFx, true, true, SendSignal::Both, true));
        pick_send(&mut s, drums, k, Some("remove"));
        assert!(s.project.track(drums).unwrap().sends.is_empty());
    }

    #[test]
    fn the_routing_window_sets_the_playback_offset() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = s.project.tracks[0].id;
        s.io_window = Some(Some(id));
        let mut rt = crate::cursor::window(s);
        let r = crate::cursor::rect(&rt, "io-play-offset");
        let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0);
        for (k, key) in [rune_ui::Key::Enter, rune_ui::Key::Text("-25".into()), rune_ui::Key::Enter].into_iter().enumerate() {
            rt.key(rune_ui::KeyEvent { key, mods: rune_ui::Mods::default() });
            rt.frame(1.1 + k as f64 * 0.1);
        }
        let mut secs = 0.0;
        rt.update(|s, _| secs = s.project.track(id).unwrap().play_offset);
        assert!((secs + 0.025).abs() < 1e-9, "25 ms early: {secs}");
    }

    #[test]
    fn hardware_outputs_have_levels_for_tracks_and_the_master() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = s.project.tracks[0].id;
        s.toggle_pair(Some(id), 1);
        let e = s.hw_edit(Some(id), 1, |o| (o.level_db, o.polarity) = (-6.0, true)).unwrap();
        s.edit("Output", e);
        let o = &s.project.track(id).unwrap().output.pairs[0];
        assert_eq!((o.pair, o.level_db, o.polarity), (1, -6.0, true));
        let e = s.hw_edit(None, 0, |o| o.pan = 2.0).unwrap();
        s.edit("Master output", e);
        assert_eq!(s.project.master.outputs[0].pan, 1.0, "kept in range");
        assert_eq!(Edit::MasterOutputs { outputs: Vec::new() }.scope(), daw_core::edit::Scope::Machine, "outputs stay this machine's");
    }

    #[test]
    fn the_window_opens_for_a_track_and_lists_its_routes() {
        let mut s = State::new();
        crate::demo::routing(&mut s);
        let bus = s.project.tracks.last().unwrap().id;
        let k = s.project.tracks[3].sends[0].id.0;
        s.io_window = Some(Some(bus));
        let rt = crate::cursor::window(s);
        let vox_send = crate::cursor::rect(&rt, &format!("io-recv-{k}"));
        assert!(vox_send[2] > 0.0, "the bus's window lists the vocal's send as a receive");
    }
}
