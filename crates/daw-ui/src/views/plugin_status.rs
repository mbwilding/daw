//! Project plugin problems, grouped by plugin rather than by mixer strip.
use crate::{app::State, kit, theme::*};
use daw_core::{FxSlot, TrackId};
use rune_ui::{El, ScrollSpec, col, el, row, text};
use std::collections::{BTreeMap, HashSet};

#[derive(Default)]
pub(crate) struct Status {
    pub open: bool,
    pub pending: bool,
    expanded: HashSet<String>,
    attempted: HashSet<u64>,
    waiting: Vec<u64>,
    checked: Option<(u64, usize)>,
    warnings: std::collections::HashMap<Option<TrackId>, String>,
}

struct Location {
    owner: Option<TrackId>,
    path: Vec<u32>,
    index: usize,
    instance: u64,
    inactive: bool,
    label: String,
    problem: String,
}

struct Group {
    name: String,
    format: &'static str,
    slots: Vec<Location>,
}

fn collect(s: &State) -> BTreeMap<String, Group> {
    let mut groups = BTreeMap::new();
    let mut add = |owner, label: &str, chain: &[FxSlot], inactive| {
        visit(s, owner, label, chain, inactive, &mut Vec::new(), &mut groups);
    };
    add(None, "Master", &s.project.master.fx, false);
    for (i, t) in s.project.tracks.iter().enumerate() {
        let label = format!("{:02}  {}", i + 1, t.name);
        add(Some(t.id), &label, &t.fx, false);
        add(Some(t.id.input_chain()), &format!("{label} · Input"), &t.input_fx, false);
        for (clip, item) in t.items.iter().enumerate() {
            for (k, take) in item.takes.iter().enumerate().filter(|(_, take)| !take.fx.is_empty()) {
                let inactive = k != item.active_take;
                let tag = if inactive { " (inactive)" } else { "" };
                let place = format!("{label} · Clip {} · Take {}{tag} {}", clip + 1, k + 1, take.name);
                add(Some(item.id.chain()), place.trim_end(), &take.fx, inactive);
            }
        }
    }
    groups
}

fn visit(s: &State, owner: Option<TrackId>, label: &str, chain: &[FxSlot], inactive: bool, path: &mut Vec<u32>, groups: &mut BTreeMap<String, Group>) {
    for (index, f) in chain.iter().enumerate() {
        if f.offline {
            continue;
        }
        if let Some(c) = &f.container {
            path.push(f.id);
            visit(s, owner, &format!("{label} / {}", f.name), &c.fx, inactive, path, groups);
            path.pop();
        }
        let Some(r) = &f.plugin else { continue };
        let problem = if let Some(reason) = s.plugin_problem(f) {
            reason.to_owned()
        } else if s.engine.as_ref().is_some_and(|e| e.plugin_ref(r.instance).is_some()) || s.catalog.installed(f.format, r).is_some() {
            continue;
        } else {
            "Not found in the plugin catalog".into()
        };
        let format = f.format.label();
        let name = s.catalog.installed(f.format, r).map_or(&f.name, |p| &p.name);
        let id = if r.id.is_empty() { name } else { &r.id };
        let key = format!("{format}/{id}");
        groups
            .entry(key)
            .or_insert_with(|| Group {
                name: name.clone(),
                format,
                slots: Vec::new(),
            })
            .slots
            .push(Location {
                owner,
                index,
                path: path.clone(),
                instance: r.instance,
                inactive,
                label: label.into(),
                problem,
            });
    }
}

/// Resolve the same locations as File > Plugin status once per graph change.
/// Scrolling and meter updates read only the cached message for each row.
fn refresh_warnings(s: &mut State) -> bool {
    if s.project_io.loading() { return false; }
    let stamp = s.engine.as_ref().map_or((0, 0), |e| (e.builds(), e.failed_plugin_count()));
    if s.plugin_status.checked == Some(stamp) { return false; }
    s.plugin_status.checked = Some(stamp);
    let mut warnings = std::collections::HashMap::new();
    for group in collect(s).into_values() {
        let mut seen = HashSet::new();
        for loc in group.slots {
            let track = loc.owner.map(|id| s.project.chain_track(id).unwrap_or(id));
            if !seen.insert((track, loc.inactive)) { continue; }
            let msg = warnings.entry(track).or_insert_with(|| String::from("Unavailable plugins"));
            msg.push_str(&format!("\n{} ({})", group.name, group.format));
            if loc.inactive { msg.push_str(" · inactive take"); }
        }
    }
    if warnings == s.plugin_status.warnings { return false; }
    s.plugin_status.warnings = warnings;
    true
}

pub(super) fn warning(s: &State, track: Option<TrackId>) -> Option<El> {
    let message = s.plugin_status.warnings.get(&track)?;
    let key = track.map_or_else(|| "plugin-warning-master".to_owned(), |t| format!("plugin-warning-{}", t.0));
    let tip = format!("{message}\nClick for details and recovery options.");
    Some(row().key(key).size(18., 18.).center().radius(4.).hover_fill(AMBER().alpha(0.14))
        .role("button").label(tip.clone()).help(tip)
        .child(kit::icon::WARNING.el(16., AMBER_TEXT()))
        .on_press(|s: &mut State| {
            s.plugin_status.pending = false;
            s.plugin_status.open = true;
        }))
}

fn retry(s: &mut State, keys: &[u64]) {
    let Some(engine) = &mut s.engine else { return };
    engine.reload_plugins(&mut s.project, keys);
    s.sync();
}

pub(crate) fn poll(s: &mut State) -> bool {
    let Some(engine) = &mut s.engine else { return false };
    let stopped = engine.take_stopped_plugins();
    let mut changed = !stopped.is_empty();
    for key in stopped {
        if !engine.plugin_crashed(key) {
            continue;
        }
        let name = engine.plugin_ref(key).map_or("Plugin", |p| p.info().name.as_str());
        if s.plugin_status.attempted.insert(key) {
            s.plugin_status.waiting.push(key);
            s.notice = Some(format!("{name} stopped. Audio is passing through. Retrying when playback stops."));
        } else {
            s.notice = Some(format!("{name} stopped again. Check File > Plugin status."));
            s.plugin_status.pending = true;
        }
    }
    if changed { s.plugin_status.checked = None; }
    changed |= refresh_warnings(s);
    if s.project_io.loading() || s.playing || s.is_recording() {
        return changed;
    }
    if !s.plugin_status.waiting.is_empty() {
        let mut keys = std::mem::take(&mut s.plugin_status.waiting);
        keys.retain(|&k| s.engine.as_ref().is_some_and(|e| e.plugin_crashed(k)));
        if !keys.is_empty() {
            retry(s, &keys);
            let failed = keys
                .iter()
                .any(|&k| s.engine.as_ref().is_none_or(|e| e.plugin_ref(k).is_none() || e.plugin_error(k).is_some()));
            s.plugin_status.pending |= failed;
            s.notice = Some(
                if failed {
                    "Plugin recovery failed. Check File > Plugin status."
                } else {
                    "Restarted the stopped plugin from its last saved settings."
                }
                .into(),
            );
            changed = true;
        }
    }
    if s.plugin_status.pending && !s.dialog_open() && s.plugin_scan.is_none() {
        s.plugin_status.pending = false;
        s.plugin_status.open = !s.plugin_status.warnings.is_empty();
        changed |= s.plugin_status.open;
    }
    changed
}

fn close(s: &mut State) {
    s.plugin_status.open = false;
}

fn card(s: &State, key: String, group: Group) -> El {
    let id = group.slots[0].instance;
    let expanded = s.plugin_status.expanded.contains(&key);
    let mut seen = HashSet::new();
    let names = group.slots.iter().map(|p| p.label.as_str()).filter(|label| seen.insert(*label)).collect::<Vec<_>>().join("    ·    ");
    let mut body = col()
        .key(format!("issue-{id}"))
        .w_full()
        .gap(6.)
        .padding(12.)
        .radius(10.)
        .fill(WELL())
        .border(1., fg(0.07))
        .child(
            row()
                .center_y()
                .gap(10.)
                .w_full()
                .child(el().size(4., 18.).radius(2.).fill(AMBER()))
                .child(text(group.name).font(NAME).color(TEXT()).truncate().grow(1.).min_w(0.))
                .child(text(group.format).font(SMALL).color(DIM()))
                .child(
                    kit::text_button(&format!("issue-expand-{id}"), if expanded { "Collapse" } else { "Manage" }, Some(CYAN())).on_press(
                        move |s: &mut State| {
                            if !s.plugin_status.expanded.remove(&key) {
                                s.plugin_status.expanded.insert(key.clone());
                            }
                        },
                    ),
                ),
        );
    let first = &group.slots[0].problem;
    let same = group.slots.iter().all(|l| &l.problem == first);
    body = body.child(
        text(if same {
            first.clone()
        } else {
            "Multiple issues. Select Manage for details.".into()
        })
        .font(SMALL)
        .color(AMBER_TEXT())
        .wrap()
        .w_full(),
    );
    if !expanded {
        return body.child(text(names).font(BODY).color(TEXT_2()).wrap().w_full());
    }
    for loc in group.slots {
        let Location {
            owner,
            path,
            index,
            instance,
            inactive,
            label,
            problem,
        } = loc;
        let mut details = col()
            .grow(1.)
            .min_w(0.)
            .gap(3.)
            .child(text(format!("{label} · FX {}", index + 1)).font(BODY).color(TEXT_2()).wrap().w_full());
        if !same {
            details = details.child(text(problem).font(SMALL).color(AMBER_TEXT()).wrap());
        }
        // A take chain owner resolves to the active take only. Never send a
        // retry or editor action for a different lane to that owner.
        if inactive {
            body = body.child(details);
            continue;
        }
        body = body.child(
            row()
                .center_y()
                .gap(8.)
                .w_full()
                .child(details)
                .children(
                    (!s.project_io.loading()
                        && s.engine.as_ref().is_some_and(|e| e.plugin_error(instance).is_some())
                        && !s.playing
                        && !s.is_recording())
                    .then(|| {
                        kit::text_button(&format!("issue-retry-{instance}"), "Retry", None).on_press(move |s: &mut State| {
                            if !s.project_io.loading() && !s.playing && !s.is_recording() {
                                retry(s, &[instance]);
                            }
                        })
                    }),
                )
                .child(
                    kit::text_button(&format!("issue-fx-{instance}"), "Go to FX", None).on_press(move |s: &mut State| {
                        let top = s.project.chain_of(owner).unwrap_or(&[]);
                        if !daw_core::container::inner(top, &path)
                            .unwrap_or(top)
                            .get(index)
                            .is_some_and(|f| f.plugin.as_ref().is_some_and(|p| p.instance == instance))
                        {
                            return;
                        }
                        close(s);
                        s.show_fx(owner, index);
                        if !path.is_empty() {
                            s.fx_inside = Some((owner, path.clone()));
                        }
                    }),
                ),
        );
    }
    body
}

pub(crate) fn view(s: &State) -> El {
    let groups = collect(s);
    let count = groups.len();
    let instances = groups.values().map(|g| g.slots.len()).sum::<usize>();
    let summary = if s.project_io.loading() {
        "Checking plugins...".into()
    } else if count == 0 {
        "No plugin problems detected".into()
    } else {
        format!("{count} plugin{} unavailable", if count == 1 { "" } else { "s" })
    };
    let mut body = kit::dialog::<State>("plugin-status", "Plugin status", 720., 20.)
        .gap(12.)
        .child(kit::label("Plugin status"))
        .child(text(summary).font(TITLE).color(TEXT()));
    if count > 0 {
        let list = col()
            .key("plugin-status-list")
            .w_full()
            .max_h(360.)
            .gap(8.)
            .pr(14.)
            .scroll(ScrollSpec::default())
            .children(groups.into_iter().map(|(key, group)| card(s, key, group)));
        body = body
            .child(
                text(format!(
                    "{instances} affected FX slot{}. Saved settings are retained. Playback may sound different.",
                    if instances == 1 { "" } else { "s" }
                ))
                .font(BODY)
                .color(TEXT_2())
                .wrap(),
            )
            .child(kit::scroll_bar(list));
    }
    body = body.child(kit::dialog_actions([
        super::prefs::scan_button(s, "plugin-status-scan"),
        kit::text_button("plugin-status-close", "Close", Some(CYAN())).on_press(close),
    ]));
    kit::scrim("plugin-status-scrim", body, close)
}

#[cfg(test)]
pub(crate) fn verify_failures(s: &State) {
    let engine = s.engine.as_ref().unwrap();
    let mut shown = HashSet::new();
    for group in collect(s).into_values() {
        eprintln!("{} {} => {:?}", group.format, group.name, group.slots.iter().map(|l| &l.label).collect::<Vec<_>>());
        for loc in group.slots {
            if engine.plugin_error(loc.instance).is_some() {
                shown.insert(loc.instance);
            }
        }
    }
    assert_eq!(shown.len(), engine.failed_plugin_count(), "every failed instance must have a location");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn identical_names_and_all_take_lanes_keep_their_own_locations() {
        let mut s = State::new();
        let missing = || FxSlot::plugin("Room", daw_core::PluginFormat::Vst3, daw_core::PluginRef::new("room", "", None));
        s.project.master.fx.push(missing());
        for _ in 0..2 {
            let mut t = s.project.new_track();
            t.name = "Guitar".into();
            t.fx.push(FxSlot::container(vec![missing()]));
            t.input_fx.push(missing());
            let mut item = daw_core::Item::audio("one.wav", 0., 1.);
            item.takes.push(daw_core::Take::audio("two.wav"));
            item.active_take = 1;
            for take in &mut item.takes { take.fx.push(missing()); }
            t.items.push(item);
            s.project.tracks.push(t);
        }
        let groups = collect(&s);
        assert_eq!(groups.len(), 1);
        let slots = &groups.values().next().unwrap().slots;
        assert_eq!(slots.len(), 9);
        assert_eq!(slots.iter().filter(|l| l.inactive).count(), 2);
        assert_eq!(slots.iter().filter(|l| !l.path.is_empty()).count(), 2);
        assert_eq!(slots.iter().map(|l| &l.label).collect::<HashSet<_>>().len(), 9);
    }

    #[test]
    fn warnings_open_status_and_disappear_when_the_chain_is_repaired() {
        let mut s = State::new();
        let mut t = s.project.new_track();
        let id = t.id;
        let missing = || FxSlot::plugin("Absent EQ", daw_core::PluginFormat::Vst3, daw_core::PluginRef::new("absent", "", None));
        t.input_fx.push(missing());
        t.fx.push(FxSlot::container(vec![missing()]));
        s.project.master.fx.push(missing());
        s.project.tracks.push(t);
        s.engine = Some(daw_engine::Engine::offline(&s.project, 48000).0);
        s.sync();
        assert!(refresh_warnings(&mut s));
        assert!(!refresh_warnings(&mut s));
        assert_eq!(s.plugin_status.warnings[&Some(id)].matches("Absent EQ").count(), 1);
        assert!(s.plugin_status.warnings.contains_key(&None));
        let mut rt = crate::cursor::window(s);
        let mut time = 0.1;
        rt.frame(time);
        let key = format!("plugin-warning-{}", id.0);
        let (x, y) = crate::cursor::middle(&rt, &key);
        rt.pointer_move(x, y);
        rt.frame(0.);
        rt.frame(0.95);
        assert!(rt.help_tooltip().is_none());
        rt.frame(0.06);
        assert!(rt.help_tooltip().is_some_and(|(text, _)| text.contains("Absent EQ")));
        crate::cursor::click_with(&mut rt, key.as_str(), Default::default(), &mut time);
        assert!(rt.state.plugin_status.open);
        let s = &mut rt.state;
        s.project.tracks[0].input_fx.clear();
        s.project.tracks[0].fx.clear();
        s.sync();
        refresh_warnings(s);
        assert!(warning(s, Some(id)).is_none());
        assert!(warning(s, None).is_some());
    }

    #[test]
    fn issues_group_by_plugin_and_wait_for_other_dialogs() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        for track in &mut s.project.tracks {
            let r = daw_core::PluginRef::new("missing", "", None);
            track.fx.push(FxSlot::plugin("Test FX", daw_core::PluginFormat::Vst3, r));
        }
        s.project.tracks[0].fx.last_mut().unwrap().offline = true;
        let groups = collect(&s);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups.values().next().unwrap().slots.len(), 3);
        s.engine = Some(daw_engine::Engine::offline(&s.project, 48000).0);
        s.plugin_status.pending = true;
        s.report_open = true;
        assert!(poll(&mut s));
        assert!(!s.plugin_status.open);
        s.report_open = false;
        assert!(poll(&mut s) && s.plugin_status.open);
        close(&mut s);
        assert!(!poll(&mut s) && !s.plugin_status.open);
    }
}
