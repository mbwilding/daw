//! The audio device's channels as this machine uses them: how many are offered, what they're
//! called, and where tracks and the master play.

use crate::app::State;
use daw_core::{Edit, HwOut, Input, Ports, Track, TrackId};
use daw_engine::{DeviceInfo, OUT_PAIRS};
use rune_ui::{PopupItem, PopupMenu};

pub fn out_key(info: &DeviceInfo) -> String {
    format!("{}/{}", info.host, info.name)
}

pub fn in_key(info: &DeviceInfo) -> Option<String> {
    info.input.as_ref().map(|i| format!("{}/{}", info.host, i.name))
}

/// The device's output and input keys, kept while it's open.
pub fn keys(info: &DeviceInfo) -> (String, Option<String>) {
    (out_key(info), in_key(info))
}

const NO_PORTS: &Ports = &Ports { first: 0, count: None, names: Vec::new() };

impl State {
    fn out_ports(&self) -> &Ports {
        self.engine.as_ref().and_then(|_| self.settings.output_ports.get(&self.port_keys.0)).unwrap_or(NO_PORTS)
    }

    fn in_ports(&self) -> &Ports {
        self.engine.as_ref().and(self.port_keys.1.as_ref()).and_then(|k| self.settings.input_ports.get(k)).unwrap_or(NO_PORTS)
    }

    /// The output channels offered: the device's, or fewer when chosen.
    pub fn out_channels(&self) -> usize {
        let total = self.engine.as_ref().map_or(2, |e| e.info().channels as usize).max(1);
        self.out_ports().range(total).len()
    }

    /// The output pairs offered.
    pub fn out_pairs(&self) -> usize {
        (self.out_channels() / 2).clamp(1, OUT_PAIRS)
    }

    /// The input channels offered: the device's, or fewer when chosen.
    pub fn in_channels(&self) -> usize {
        let total = self.engine.as_ref().and_then(|e| e.info().input.as_ref()).map_or(2, |i| i.channels as usize).max(1);
        self.in_ports().range(total).len().min(daw_engine::MAX_INPUTS)
    }

    /// An output pair's name, such as "Out 3/4 · Monitors L / Monitors R".
    pub fn pair_name(&self, k: u16) -> String {
        let p = self.out_ports();
        let c = p.first as usize + 2 * k as usize;
        named(self.short(k), [p.name(c), p.name(c + 1)])
    }

    pub(crate) fn compact_input_label(&self, input: &Input) -> String {
        match input {
            Input::Midi { device, channel } => match (device, channel) {
                (None, 0) => "MIDI All".into(),
                (None, n) => format!("MIDI {n}"),
                (Some(name), 0) => name.clone(),
                (Some(name), n) => format!("{n} / {name}"),
            },
            Input::Audio { channel, stereo } => {
                let ports = self.in_ports();
                let c = usize::from(ports.first) + usize::from(*channel);
                match (ports.name(c), if *stereo { ports.name(c + 1) } else { None }) {
                    (Some(l), Some(r)) if l != r => format!("{l}/{r}"),
                    (Some(n), _) | (_, Some(n)) => n.into(),
                    _ => self.input_label(input),
                }
            }
            Input::None => input.label(),
        }
    }

    /// An input's name, such as "In 1 · Vocal".
    pub fn input_label(&self, i: &Input) -> String {
        let Some((c, stereo)) = i.audio() else { return i.label() };
        let p = self.in_ports();
        let c = c + p.first as usize;
        let label = if stereo { format!("In {}/{}", c + 1, c + 2) } else { format!("In {}", c + 1) };
        named(label, if stereo { [p.name(c), p.name(c + 1)] } else { [p.name(c), None] })
    }

    /// Where a track plays: its folder or the master, and the pairs it goes straight to.
    pub fn output_summary(&self, t: &Track) -> String {
        let up = t.parent_send.then(|| t.parent.and_then(|p| self.project.track(p)).map_or("Master".to_string(), |f| f.name.clone()));
        let parts: Vec<String> = up.into_iter().chain(t.output.pairs.iter().map(|o| self.short(o.pair))).collect();
        if parts.is_empty() { "No output".into() } else { parts.join(", ") }
    }

    fn pair_alias(&self, k: u16) -> Option<String> {
        let ports = self.out_ports();
        let c = ports.first as usize + 2 * k as usize;
        let right = if 2 * k as usize + 1 == self.out_channels() { None } else { ports.name(c + 1) };
        match (ports.name(c), right) {
            (Some(l), Some(r)) if l != r => Some(format!("{l}/{r}")),
            (Some(n), _) | (_, Some(n)) => Some(n.into()),
            _ => None,
        }
    }

    pub(crate) fn pair_label(&self, k: u16) -> String {
        self.pair_alias(k).unwrap_or_else(|| self.pair_numbers(k))
    }

    /// Include physical numbers in menus and tooltips to distinguish duplicate names.
    pub(crate) fn pair_detail(&self, k: u16) -> String {
        let numbers = self.pair_numbers(k);
        match self.pair_alias(k) {
            Some(alias) if alias != numbers => format!("{alias} · {numbers}"),
            _ => numbers,
        }
    }

    pub(crate) fn monitor_choice(&self, k: u16) -> String {
        let numbers = self.pair_numbers(k);
        match self.pair_alias(k) {
            Some(alias) if alias != numbers => format!("{numbers} · {alias}"),
            _ => numbers,
        }
    }

    pub(crate) fn master_summary(&self) -> (String, usize) {
        match self.project.master.outputs.split_first() {
            Some((first, rest)) => (self.pair_label(first.pair), rest.len()),
            None => ("No output".into(), 0),
        }
    }

    /// Turn a track's send to its folder or the master on or off with `None`, and every
    /// selected track's with it, or one of its output pairs.
    pub fn toggle_output(&mut self, id: TrackId, pair: Option<u16>) {
        let Some(k) = pair else { return self.toggle_track(id, "Parent") };
        let Some(mut output) = self.project.track(id).map(|t| t.output.clone()) else { return };
        toggle(&mut output.pairs, k);
        self.edit("Output", Edit::Output { id, output });
    }

    pub fn toggle_master_output(&mut self, k: u16) {
        let mut outputs = self.project.master.outputs.clone();
        toggle(&mut outputs, k);
        self.edit("Master outputs", Edit::MasterOutputs { outputs });
    }

    /// Where a track can play, each ticked when it does: picking one turns it on or off.
    pub fn output_menu(&self, t: &Track) -> PopupMenu {
        let up = t.parent.and_then(|p| self.project.track(p)).map_or("Master".to_string(), |f| f.name.clone());
        let m = PopupMenu::new().item(PopupItem::new("output-master", format!("Send to {up}")).checked(t.parent_send)).separator();
        self.pairs_menu(m, &t.output.pairs, "output-")
    }

    /// The pairs the master can play to, each ticked when it does.
    pub fn master_output_menu(&self) -> PopupMenu {
        self.pairs_menu(PopupMenu::new(), &self.project.master.outputs, "master-out-")
    }

    /// Every output pair offered, and any beyond them in `outs`, each ticked when it's in `outs`
    /// and picked as `prefix` and its number.
    fn pairs_menu(&self, m: PopupMenu, outs: &[HwOut], prefix: &str) -> PopupMenu {
        let top = outs.iter().map(|o| o.pair as usize + 1).max().unwrap_or(0);
        (0..self.out_pairs().max(top)).fold(m, |m, k| m.item(PopupItem::new(format!("{prefix}{k}"), self.pair_detail(k as u16)).checked(outs.iter().any(|o| o.pair as usize == k))))
    }

    /// The output pairs offered that aren't in `outs`, picked as `prefix` and their number, to
    /// add one.
    pub fn free_pairs_menu(&self, outs: &[HwOut], prefix: &str) -> PopupMenu {
        let free: Vec<u16> = (0..self.out_pairs() as u16).filter(|&k| outs.iter().all(|o| o.pair != k)).collect();
        if free.is_empty() {
            return PopupMenu::new().item(PopupItem::new(format!("{prefix}none"), "Every output pair is in use").enabled(false));
        }
        free.into_iter().fold(PopupMenu::new(), |m, k| m.item(PopupItem::new(format!("{prefix}{k}"), self.pair_detail(k))))
    }

    /// The edit that changes output pair `pair` of track `owner`, or of the master with `None`.
    pub fn hw_edit(&self, owner: Option<TrackId>, pair: u16, f: impl FnOnce(&mut HwOut)) -> Option<Edit> {
        match owner {
            Some(id) => {
                let mut output = self.project.track(id)?.output.clone();
                f(output.pairs.iter_mut().find(|o| o.pair == pair)?);
                Some(Edit::Output { id, output })
            }
            None => {
                let mut outputs = self.project.master.outputs.clone();
                f(outputs.iter_mut().find(|o| o.pair == pair)?);
                Some(Edit::MasterOutputs { outputs })
            }
        }
    }

    /// Turn output pair `k` of track `owner`, or of the master with `None`, on or off.
    pub fn toggle_pair(&mut self, owner: Option<TrackId>, k: u16) {
        match owner {
            Some(id) => self.toggle_output(id, Some(k)),
            None => self.toggle_master_output(k),
        }
    }

    /// Run a pick from `output_menu` for track `id`.
    pub fn pick_output(&mut self, id: TrackId, picked: &str) {
        match picked {
            "output-master" => self.toggle_output(id, None),
            o => {
                if let Some(k) = o.strip_prefix("output-").and_then(|k| k.parse().ok()) {
                    self.toggle_output(id, Some(k));
                }
            }
        }
    }

    /// Run a pick from `master_output_menu`.
    pub fn pick_master_output(&mut self, picked: &str) {
        if let Some(k) = picked.strip_prefix("master-out-").and_then(|k| k.parse().ok()) {
            self.toggle_master_output(k);
        }
    }
}

pub(crate) fn toggle(pairs: &mut Vec<HwOut>, k: u16) {
    match pairs.iter().position(|o| o.pair == k) {
        Some(i) => {
            pairs.remove(i);
        }
        None => {
            pairs.push(HwOut::new(k));
            pairs.sort_by_key(|o| o.pair);
        }
    }
}

impl State {
    fn short(&self, k: u16) -> String {
        format!("Out {}", self.pair_numbers(k))
    }

    fn pair_numbers(&self, k: u16) -> String {
        let c = self.out_ports().first as usize + 2 * k as usize;
        if c + 1 == self.out_ports().first as usize + self.out_channels() {
            (c + 1).to_string()
        } else {
            format!("{}/{}", c + 1, c + 2)
        }
    }
}

fn named(base: String, names: [Option<&str>; 2]) -> String {
    match names {
        [None, None] => base,
        [Some(a), Some(b)] if a != b => format!("{base} · {a} / {b}"),
        [Some(a), _] | [None, Some(a)] => format!("{base} · {a}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn master_and_monitor_show_custom_names_and_keep_extra_outputs_counted() {
        let mut s = State::new();
        s.engine = Some(daw_engine::Engine::offline(&s.project, 48000).0);
        let key = s.port_keys.0.clone();
        s.settings.output_ports.insert(key.clone(), Ports {
            names: ["ML", "MR", "HL", "HR", "Studio", "Studio"].map(String::from).into(),
            ..Default::default()
        });
        s.project.master.outputs = vec![HwOut::new(1)];
        assert_eq!(s.master_summary(), ("HL/HR".into(), 0));
        assert_eq!(s.monitor_pair_name(1), "HL/HR");
        assert_eq!(s.pair_detail(1), "HL/HR · 3/4");
        assert_eq!(s.monitor_choice(1), "3/4 · HL/HR");
        assert_eq!(s.monitor_choice(3), "7/8");
        s.project.master.outputs.insert(0, HwOut::new(0));
        assert_eq!(s.master_summary(), ("ML/MR".into(), 1));
        assert_eq!(s.pair_label(2), "Studio");
        assert_eq!(s.pair_detail(3), "7/8");
        s.settings.output_ports.get_mut(&key).unwrap().first = 2;
        assert_eq!(s.master_summary(), ("HL/HR".into(), 1));
        s.project.master.outputs.clear();
        assert_eq!(s.master_summary(), ("No output".into(), 0));
    }

    #[test]
    fn names_follow_the_channels_and_outputs_toggle() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = s.project.tracks[0].id;
        s.toggle_output(id, Some(1));
        s.toggle_output(id, None);
        let t = s.project.track(id).unwrap().clone();
        assert_eq!((t.parent_send, t.output.pairs.clone()), (false, vec![HwOut::new(1)]));
        assert_eq!(s.output_summary(&t), "Out 3/4");
        s.toggle_output(id, Some(1));
        assert_eq!(s.output_summary(s.project.track(id).unwrap()), "No output");
        s.toggle_master_output(0);
        s.toggle_master_output(2);
        assert_eq!(s.project.master.outputs, vec![HwOut::new(2)]);
        assert_eq!(named("Out 1/2".into(), [Some("Mon L"), Some("Mon R")]), "Out 1/2 · Mon L / Mon R");
        assert_eq!(named("In 1".into(), [Some("Vocal"), None]), "In 1 · Vocal");
    }
}
