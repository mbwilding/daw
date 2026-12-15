//! Operations on a focused FX instance. Automation and track controls use
//! stable parameter IDs, while the modulation and MIDI engines use indices.
use crate::{app::State, kit::{self, Gesture}, theme::*};
use daw_core::{Edit, FxSlot, Owner, Target, Track, midi_map::MidiTarget, param_mod::{Direction, LfoShape, ModLfo, ParamMod}};
use daw_core::modulation::{ModTarget, SourceKind, SOURCES, SLOTS};
use rune_ui::{El, PopupItem, PopupMenu, Tx, row};

struct Param {
    id: u32,
    index: usize,
    name: String,
    value: f64,
    reset: f64,
    shown: String,
}

fn parameter(s: &State, f: &FxSlot, index: usize) -> Option<Param> {
    if let Some(r) = &f.plugin {
        let host = s.engine.as_ref()?.plugin_ref(r.instance)?;
        let p = host.params().get(index)?;
        if p.hidden { return None; }
        let value = host.normalized(index)?;
        return Some(Param { id: p.id, index, name: p.name.clone(), value, reset: p.normalize(p.default), shown: format!("{:.1}%", value * 100.) });
    }
    let p = f.params().get(index)?;
    let v = f.get_param(index)?;
    let name = super::amp::capture_knob(f, index).map_or_else(|| p.name.into(), |k| k.name);
    Some(Param { id: index as u32, index, name, value: p.normalize(v) as f64, reset: p.normalize(p.default) as f64, shown: p.format(v) })
}

fn index_of(s: &State, f: &FxSlot, id: u32) -> Option<usize> {
    match &f.plugin {
        Some(r) => s.engine.as_ref()?.plugin_ref(r.instance)?.params().iter().position(|i| i.id == id),
        None => Some(id as usize),
    }
}

fn last(s: &State, owner: Owner, f: &FxSlot) -> Option<u32> {
    if let Some(r) = &f.plugin {
        let (key, id) = s.midi.last_plugin_param?;
        (key == r.instance).then_some(id)
    } else {
        let (o, fx, id) = s.midi.last_builtin_param?;
        (o == owner && fx == f.id).then_some(id)
    }
}

fn builtin_lfo(f: &FxSlot, index: usize) -> Option<usize> {
    f.modulation.slots.iter().position(|slot| {
        slot.target == ModTarget::Param(index as u16)
            && f.modulation.sources.get(usize::from(slot.source)).is_some_and(|s| matches!(s.kind, SourceKind::Lfo(_)))
    })
}

const ACTIONS: [(&str, &str); 5] = [
    ("env", "Show automation envelope"),
    ("tcp", "Show in track controls"),
    ("learn", "Learn MIDI"),
    ("forget", "Forget MIDI"),
    ("lfo", "Modulate with LFO · 1 Hz"),
];

fn menu(s: &State, owner: Owner, f: &FxSlot) -> PopupMenu {
    let count = f.plugin.as_ref().and_then(|r| s.engine.as_ref()?.plugin_ref(r.instance)).map_or_else(|| f.params().len(), |h| h.params().len());
    let params: Vec<_> = (0..count).filter_map(|i| parameter(s, f, i)).collect();
    let mut m = PopupMenu::new();
    if params.is_empty() || owner.is_some_and(|id| s.project.track(id).is_none()) {
        return m.item(PopupItem::new("none", "No editable track parameters").enabled(false));
    }
    let recent = last(s, owner, f).and_then(|id| params.iter().find(|p| p.id == id));
    let top = s.project.chain_of(owner).is_some_and(|fx| fx.iter().any(|x| x.id == f.id));
    let maps = s.midi_maps_of(owner, f.id);
    let checked = |action: &str, p: &Param| match action {
        "env" => s.project.lanes(owner).is_some_and(|l| l.iter().any(|a| a.target == Target::Param { fx: f.id, param: p.id })),
        "tcp" => f.track_controls.contains(&p.id),
        "learn" => s.midi.learning.is_some_and(|t| t.owner == owner && t.fx == f.id && usize::from(t.param) == p.index),
        "forget" => maps.iter().any(|(i, _)| usize::from(*i) == p.index),
        "lfo" if f.builtin.is_some() => builtin_lfo(f, p.index).is_some_and(|i| f.modulation.slots[i].on),
        "lfo" => f.mods.iter().any(|v| v.param as usize == p.index && v.on && v.lfo.is_some()),
        _ => false,
    };
    let available = |action: &str, p: &Param| match action {
        "tcp" => owner.is_some() && top,
        "learn" => top && u16::try_from(p.index).is_ok(),
        "forget" => top && checked(action, p),
        "lfo" if f.builtin.is_some() => builtin_lfo(f, p.index).is_some() || (f.modulation.sources.len() < SOURCES && f.modulation.slots.len() < SLOTS),
        "lfo" => top && f.plugin.is_some() && !f.mods.iter().any(|v| v.param as usize == p.index && (v.audio.is_some() || v.link.is_some())),
        _ => true,
    };
    if let Some(p) = recent {
        m = m.item(PopupItem::new("recent", format!("Last touched · {}  {}", p.name, p.shown)).enabled(false));
        for (action, label) in ACTIONS {
            if available(action, p) {
                m = m.item(PopupItem::new(format!("recent-{action}:{}", p.id), label).checked(checked(action, p)));
            }
        }
        m = m.separator();
    }
    for (action, label) in ACTIONS {
        let mut sub = PopupMenu::new();
        let mut any = false;
        for group in params.chunks(24) {
            let mut page = PopupMenu::new();
            let mut has = false;
            for p in group.iter().filter(|p| available(action, p)) {
                page = page.item(PopupItem::new(format!("{action}:{}", p.id), format!("{}  {}", p.index + 1, p.name)).checked(checked(action, p)));
                has = true;
            }
            if has {
                any = true;
                sub = if params.len() <= 24 { page } else {
                    sub.submenu(format!("{}–{} · {}", group[0].index + 1, group[group.len()-1].index + 1, group[0].name), page)
                };
            }
        }
        if any { m = m.submenu(label, sub); }
    }
    m
}

fn pick(s: &mut State, owner: Owner, fx: u32, choice: &str) {
    let choice = choice.strip_prefix("recent-").unwrap_or(choice);
    let Some((action, id)) = choice.split_once(':').and_then(|(a, n)| Some((a, n.parse::<u32>().ok()?))) else { return };
    let Some(f) = s.chain(owner).iter().find(|f| f.id == fx) else { return };
    let Some(p) = index_of(s, f, id).and_then(|i| parameter(s, f, i)) else { return };
    match action {
        "env" => {
            if owner.is_none() && s.project.master.hide_in_arrange {
                s.edit("Show master", Edit::MasterShowInArrange { on: true });
            }
            s.add_lane(owner, Target::Param { fx, param: id });
        }
        "tcp" => {
            let Some(track) = owner else { return };
            let on = !f.track_controls.contains(&id);
            s.change_chain(owner, "Track parameter control", Gesture::Step, |chain| {
                if let Some(f) = chain.iter_mut().find(|f| f.id == fx) {
                    if on { f.track_controls.push(id); } else { f.track_controls.retain(|&k| k != id); }
                }
            });
            if on && let Some(t) = s.project.track_mut(track) {
                let min = super::arrange::ROW_H + if t.fx.iter().any(|f| f.embed_tcp) { 90. } else { 55. };
                t.height = Some(t.height.unwrap_or_default().max(min));
            }
        }
        "learn" | "forget" => {
            let Ok(param) = u16::try_from(p.index) else { return };
            let target = MidiTarget { owner, fx, param };
            crate::midi_learn::pick(s, target, if action == "learn" { "midi-learn" } else { "midi-forget" });
        }
        "lfo" => s.change_chain(owner, "Parameter modulation", Gesture::Step, |chain| {
            let Some(f) = chain.iter_mut().find(|f| f.id == fx) else { return };
            if f.builtin.is_some() {
                if let Some(i) = builtin_lfo(f, p.index) {
                    f.modulation.slots[i].on ^= true;
                } else if f.modulation.slots.len() < SLOTS
                    && let Some(i) = f.modulation.add(SourceKind::Lfo(Default::default()))
                {
                    f.modulation.connect(i, 0, ModTarget::Param(p.index as u16));
                }
                return;
            }
            let param = p.index as u32;
            if let Some(i) = f.mods.iter().position(|m| m.param == param) {
                let m = &mut f.mods[i];
                if m.on && m.lfo.is_some() {
                    m.on = false;
                } else {
                    m.on = true;
                    m.lfo.get_or_insert_with(lfo);
                }
            } else {
                let mut m = ParamMod::new(param, p.value);
                m.lfo = Some(lfo());
                f.mods.push(m);
            }
        }),
        _ => {}
    }
}

fn lfo() -> ModLfo {
    ModLfo { shape: LfoShape::Sine, speed: 1., sync: false, phase: 0., strength: 0.2, direction: Direction::Centered }
}

pub(super) fn button(s: &State, owner: Owner, slot: usize) -> El {
    let fx = s.chain(owner).get(slot).map(|f| f.id);
    kit::chip("fx-param", "Param", false, TEAL(), "FX parameters", 64.).h(28.)
        .help("Show automation, track controls, MIDI learn and parameter modulation")
        .on_press(move |s: &mut State, tx: &mut Tx| {
            let Some(fx) = fx else { return };
            let Some(f) = s.chain(owner).iter().find(|f| f.id == fx) else { return };
            tx.popup_menu(menu(s, owner, f), "fx-param", move |s: &mut State, picked, _| {
                if let Some(choice) = picked { pick(s, owner, fx, choice); }
            });
        })
}

pub(super) fn track_controls(s: &State, t: &Track, room: f32) -> Option<El> {
    if room < 40. || !t.fx.iter().any(|f| !f.track_controls.is_empty()) { return None; }
    let track = t.id;
    let mut strip = row().h(40.).pl(24.).gap(4.).scroll_x();
    for f in &t.fx {
        let fx = f.id;
        let key = f.plugin.as_ref().map(|r| r.instance);
        for &id in &f.track_controls {
            let Some(p) = index_of(s, f, id).and_then(|i| parameter(s, f, i)) else { continue };
            let index = p.index;
            let face = kit::value_tile(&p.name, p.shown, 84.);
            let range = kit::NumberRange { min: 0., max: 100., per_point: 0.4, reset: p.reset * 100. };
            strip = strip.child(kit::drag_number(&format!("tcp-param-{}-{fx}-{id}", track.0), p.value * 100., range, face, &format!("{} · {}", f.name, p.name), move |s: &mut State, v, g| {
                if let Some(key) = key {
                    s.set_plugin_param(key, index, v / 100.);
                } else if let Some(t) = s.project.track(track) {
                    let mut chain = t.fx.clone();
                    let Some(f) = chain.iter_mut().find(|f| f.id == fx) else { return };
                    let Some(param) = f.params().get(index) else { return };
                    f.set_param(index, param.denormalize((v / 100.) as f32));
                    s.gesture("Track FX parameter", Edit::SetFx { owner: Some(track), fx: chain }, g);
                }
            }));
        }
    }
    Some(kit::scroll_bar_x(strip))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_parameter_only_applies_to_the_touched_instance() {
        let mut s = State::new();
        s.add_fx(None, "Compressor");
        s.add_fx(None, "Compressor");
        let first = s.chain(None)[0].id;
        s.change_builtin(None, 0, "Touch", Gesture::Step, |b| {
            let p = b.params()[0];
            b.set(0, if b.get(0) == Some(p.min) { p.max } else { p.min });
        });
        assert_eq!(last(&s, None, &s.chain(None)[0]), Some(0));
        assert_eq!(last(&s, None, &s.chain(None)[1]), None);
        s.project.master.hide_in_arrange = true;
        pick(&mut s, None, first, "recent-env:0");
        assert!(!s.project.master.hide_in_arrange);
        assert_eq!(s.project.master.automation[0].target, Target::Param { fx: first, param: 0 });
    }

    #[test]
    fn param_actions_follow_the_instance_and_keep_existing_envelopes() {
        let mut s = State::new();
        let t = s.project.new_track();
        let id = Some(t.id);
        s.project.tracks.push(t);
        s.add_fx(id, "Compressor");
        let fx = s.chain(id)[0].id;
        pick(&mut s, id, fx, "env:0");
        pick(&mut s, id, fx, "env:0");
        assert_eq!(s.project.lanes(id).unwrap().len(), 1);
        pick(&mut s, id, fx, "tcp:0");
        assert!(track_controls(&s, &s.project.tracks[0], 50.).is_some());
        pick(&mut s, id, fx, "learn:0");
        assert_eq!(s.midi.learning.unwrap().fx, fx);
        pick(&mut s, id, fx, "lfo:0");
        assert!(s.chain(id)[0].modulation.slots[0].on);
        pick(&mut s, id, fx, "lfo:0");
        assert!(!s.chain(id)[0].modulation.slots[0].on);
        pick(&mut s, id, fx, "tcp:0");
        assert!(s.chain(id)[0].track_controls.is_empty());
    }
}
