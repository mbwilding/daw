//! The device remembers only destinations. Levels, pans, mutes and source
//! channels belong to each project's individual hardware sends.
use crate::app::State;
use daw_core::{HwOut, Project};

fn resolve(saved: Option<&[usize]>, first: usize, count: usize) -> Vec<HwOut> {
    let Some(saved) = saved else { return vec![HwOut::new(0)] };
    let mut outputs = Vec::new();
    for channel in saved {
        let Some(offset) = channel.checked_sub(first) else { continue };
        let pair = offset / 2;
        if offset % 2 == 0 && pair < count {
            outputs.push(HwOut::new(pair as u16));
        }
    }
    HwOut::tidy(&mut outputs);
    // An empty list deliberately disconnects the master. A list entirely
    // outside the current device range falls back without losing the setting.
    if outputs.is_empty() && !saved.is_empty() { outputs.push(HwOut::new(0)); }
    outputs
}

impl State {
    fn first_channel(&self) -> usize {
        self.settings.output_ports.get(&self.port_keys.0).map_or(0, |p| usize::from(p.first))
    }

    pub(crate) fn default_master_outputs(&self) -> Vec<HwOut> {
        let saved = self.settings.master_output_pairs.get(&self.port_keys.0);
        resolve(saved.map(Vec::as_slice), self.first_channel(), self.out_pairs())
    }

    pub(crate) fn same_master_pairs(&self, other: &[HwOut]) -> bool {
        self.project.master.outputs.iter().map(|o| o.pair).eq(other.iter().map(|o| o.pair))
    }

    pub(crate) fn remember_current_outputs(&mut self) {
        let outputs = self.project.master.outputs.clone();
        self.remember_master_outputs(&outputs);
    }

    pub(crate) fn remember_master_outputs(&mut self, outputs: &[HwOut]) {
        let key = &self.port_keys.0;
        if key.is_empty() || self.engine.as_ref().is_some_and(|e| e.info().error.is_some()) { return; }
        let first = self.first_channel();
        let count = self.out_pairs();
        let pairs = outputs.iter().map(|o| usize::from(o.pair));
        let channels: Vec<_> = pairs.filter(|&pair| pair < count).map(|pair| first + pair * 2).collect();
        if channels.is_empty() && !outputs.is_empty() { return; }
        if self.settings.master_output_pairs.get(key) != Some(&channels) {
            self.settings.master_output_pairs.insert(key.clone(), channels);
            self.save_settings();
        }
    }

    pub(crate) fn blank_project(&self) -> Project {
        let mut project = Project::default();
        project.master.outputs = self.default_master_outputs();
        project
    }

    pub(crate) fn has_project_content(&mut self) -> bool {
        // Ignore the borrowed monitor rack when deciding whether to prompt
        // for a new tab. Moving it avoids cloning potentially large FX states.
        let monitors = std::mem::take(&mut self.project.monitor_fx);
        let changed = self.project != self.blank_project();
        self.project.monitor_fx = monitors;
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_follow_physical_pairs_across_port_ranges() {
        let saved = Some(&[2, 4, 2][..]);
        assert_eq!(resolve(saved, 0, 3), [HwOut::new(1), HwOut::new(2)]);
        assert_eq!(resolve(saved, 2, 2), [HwOut::new(0), HwOut::new(1)]);
        assert_eq!(resolve(saved, 3, 2), [HwOut::new(0)]);
        assert_eq!(resolve(saved, 6, 1), [HwOut::new(0)]);
        assert!(resolve(Some(&[]), 0, 2).is_empty());
    }

    #[test]
    fn master_route_memory_is_per_device_and_follows_history() {
        let mut s = State::new();
        s.port_keys.0 = "ASIO/Studio".into();
        s.settings.output_ports.entry(s.port_keys.0.clone()).or_default().first = 2;
        s.toggle_master_output(0);
        assert!(s.default_master_outputs().is_empty());
        s.undo();
        assert_eq!(s.settings.master_output_pairs["ASIO/Studio"], [2]);
        s.redo();
        s.new_project();
        assert!(s.project.master.outputs.is_empty());
        assert!(!s.has_project_content());
        s.port_keys.0 = "ASIO/Other".into();
        s.new_project();
        assert_eq!(s.project.master.outputs, [HwOut::new(0)]);
    }

    #[test]
    fn imported_default_respects_explicit_hardware_routes() {
        let mut s = State::new();
        s.port_keys.0 = "ASIO/Studio".into();
        s.settings.master_output_pairs.insert(s.port_keys.0.clone(), vec![]);
        let path = std::env::temp_dir().join(format!("master-route-{}.rpp", std::process::id()));
        for (route, expected) in [("", vec![]), ("MASTERHWOUT 0 0 1 0 0 0 0", vec![HwOut::new(0)])] {
            std::fs::write(&path, format!("<REAPER_PROJECT\n{route}\n>\n")).unwrap();
            s.try_open(&path).unwrap();
            assert_eq!(s.project.master.outputs, expected);
        }
        std::fs::remove_file(path).unwrap();
    }
}
