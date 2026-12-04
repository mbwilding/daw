//! The audio device's channels as this machine uses them: how many are offered, what they're
//! called, and where tracks and the master play.

use crate::app::State;
use daw_core::{Edit, Input, Ports, Track, TrackId};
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

const NO_PORTS: &Ports = &Ports { count: None, names: Vec::new() };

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
        self.out_ports().count.map_or(total, |c| (c as usize).min(total)).max(1)
    }

    /// The output pairs offered.
    pub fn out_pairs(&self) -> usize {
        (self.out_channels() / 2).clamp(1, OUT_PAIRS)
    }

    /// The input channels offered: the device's, or fewer when chosen.
    pub fn in_channels(&self) -> usize {
        let total = self.engine.as_ref().and_then(|e| e.info().input.as_ref()).map_or(2, |i| i.channels as usize).max(1);
        self.in_ports().count.map_or(total, |c| (c as usize).min(total)).max(1)
    }

    /// An output pair's name, such as "Out 3/4 · Monitors L / Monitors R".
    pub fn pair_name(&self, k: u16) -> String {
        let p = self.out_ports();
        named(short(k), [p.name(2 * k as usize), p.name(2 * k as usize + 1)])
    }

    /// An input's name, such as "In 1 · Vocal".
    pub fn input_label(&self, i: Input) -> String {
        let p = self.in_ports();
        let c = i.channel as usize;
        named(i.label(), if i.stereo { [p.name(c), p.name(c + 1)] } else { [p.name(c), None] })
    }

    /// Where a track plays: its folder or the master, and the pairs it goes straight to.
    pub fn output_summary(&self, t: &Track) -> String {
        let up = t.output.master.then(|| t.parent.and_then(|p| self.project.track(p)).map_or("Master".to_string(), |f| f.name.clone()));
        let parts: Vec<String> = up.into_iter().chain(t.output.pairs.iter().map(|&k| short(k))).collect();
        if parts.is_empty() { "No output".into() } else { parts.join(", ") }
    }

    /// The pairs the master plays to.
    pub fn master_summary(&self) -> String {
        let outs = &self.project.master.outputs;
        if outs.is_empty() { "No output".into() } else { outs.iter().map(|&k| short(k)).collect::<Vec<_>>().join(", ") }
    }

    /// Turn a track's send to its folder or the master on or off with `None`, or one of its
    /// output pairs.
    pub fn toggle_output(&mut self, id: TrackId, pair: Option<u16>) {
        let Some(mut output) = self.project.track(id).map(|t| t.output.clone()) else { return };
        match pair {
            None => output.master = !output.master,
            Some(k) => toggle(&mut output.pairs, k),
        }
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
        let top = t.output.pairs.iter().map(|&k| k as usize + 1).max().unwrap_or(0);
        (0..self.out_pairs().max(top)).fold(PopupMenu::new().item(PopupItem::new("output-master", format!("Send to {up}")).checked(t.output.master)).separator(), |m, k| {
            m.item(PopupItem::new(format!("output-{k}"), self.pair_name(k as u16)).checked(t.output.pairs.contains(&(k as u16))))
        })
    }

    /// The pairs the master can play to, each ticked when it does.
    pub fn master_output_menu(&self) -> PopupMenu {
        let outs = &self.project.master.outputs;
        let top = outs.iter().map(|&k| k as usize + 1).max().unwrap_or(0);
        (0..self.out_pairs().max(top)).fold(PopupMenu::new(), |m, k| m.item(PopupItem::new(format!("master-out-{k}"), self.pair_name(k as u16)).checked(outs.contains(&(k as u16)))))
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

fn toggle(pairs: &mut Vec<u16>, k: u16) {
    match pairs.iter().position(|&x| x == k) {
        Some(i) => {
            pairs.remove(i);
        }
        None => {
            pairs.push(k);
            pairs.sort_unstable();
        }
    }
}

fn short(k: u16) -> String {
    format!("Out {}/{}", 2 * k + 1, 2 * k + 2)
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
    fn names_follow_the_channels_and_outputs_toggle() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = s.project.tracks[0].id;
        s.toggle_output(id, Some(1));
        s.toggle_output(id, None);
        let t = s.project.track(id).unwrap().clone();
        assert_eq!((t.output.master, t.output.pairs.clone()), (false, vec![1]));
        assert_eq!(s.output_summary(&t), "Out 3/4");
        s.toggle_output(id, Some(1));
        assert_eq!(s.output_summary(s.project.track(id).unwrap()), "No output");
        s.toggle_master_output(0);
        s.toggle_master_output(2);
        assert_eq!(s.project.master.outputs, vec![2]);
        assert_eq!(named("Out 1/2".into(), [Some("Mon L"), Some("Mon R")]), "Out 1/2 · Mon L / Mon R");
        assert_eq!(named("In 1".into(), [Some("Vocal"), None]), "In 1 · Vocal");
    }
}
