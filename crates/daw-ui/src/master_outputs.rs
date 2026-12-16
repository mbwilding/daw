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

// Match surviving destinations first. A moved send keeps its level, mute,
// polarity, pan and source channels. Never reconnect a disconnected master.
fn retarget(current: &[HwOut], mut destinations: Vec<HwOut>) -> Vec<HwOut> {
    if current.is_empty() { return Vec::new(); }
    let mut moved = current.iter().filter(|o| !destinations.iter().any(|d| d.pair == o.pair)).collect::<Vec<_>>().into_iter();
    for out in &mut destinations {
        let pair = out.pair;
        if let Some(source) = current.iter().find(|o| o.pair == pair).or_else(|| moved.next()).or_else(|| current.first()) {
            *out = source.clone();
            out.pair = pair;
        }
    }
    destinations
}

impl State {
    pub(crate) fn apply_device_master_outputs(&mut self) {
        if self.settings.use_project_master_outputs || !self.settings.master_output_pairs.contains_key(&self.port_keys.0)
            || self.engine.as_ref().is_some_and(|e| e.info().error.is_some()) { return; }
        let outputs = self.default_master_outputs();
        if !self.same_master_pairs(&outputs) {
            self.project.master.outputs = retarget(&self.project.master.outputs, outputs);
        }
    }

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
    fn moving_destinations_keeps_send_controls_and_existing_matches() {
        let mut moved = HwOut::new(0);
        moved.mute = true;
        moved.pan = 0.25;
        moved.level_db = -8.;
        moved.from = 1;
        let same = HwOut::new(1);
        let result = retarget(&[moved.clone(), same.clone()], vec![HwOut::new(1), HwOut::new(2)]);
        moved.pair = 2;
        assert_eq!(result, [same, moved]);
        assert!(retarget(&[], vec![HwOut::new(1)]).is_empty());
    }

    #[test]
    fn installed_projects_follow_the_device_without_changing_the_preference() {
        let mut s = State::new();
        s.port_keys.0 = "ASIO/Studio".into();
        s.settings.master_output_pairs.insert(s.port_keys.0.clone(), vec![0]);
        let mut project = Project::default();
        project.master.outputs = vec![HwOut::new(1)];
        s.install_project(project.clone(), None, false);
        assert_eq!(s.project.master.outputs, [HwOut::new(0)]);
        assert!(!s.history.dirty());
        s.settings.use_project_master_outputs = true;
        s.install_project(project, None, false);
        assert_eq!(s.project.master.outputs, [HwOut::new(1)]);
        assert_eq!(s.settings.master_output_pairs["ASIO/Studio"], [0]);
    }

    #[test]
    fn imported_default_respects_explicit_hardware_routes_when_requested() {
        let mut s = State::new();
        s.port_keys.0 = "ASIO/Studio".into();
        s.settings.master_output_pairs.insert(s.port_keys.0.clone(), vec![]);
        s.settings.use_project_master_outputs = true;
        let path = std::env::temp_dir().join(format!("master-route-{}.rpp", std::process::id()));
        for (route, expected) in [("", vec![]), ("MASTERHWOUT 0 0 1 0 0 0 0", vec![HwOut::new(0)])] {
            std::fs::write(&path, format!("<REAPER_PROJECT\n{route}\n>\n")).unwrap();
            s.try_open(&path).unwrap();
            assert_eq!(s.project.master.outputs, expected);
            s.settings.use_project_master_outputs = false;
            s.try_open(&path).unwrap();
            assert!(s.project.master.outputs.is_empty());
            s.settings.use_project_master_outputs = true;
        }
        std::fs::remove_file(path).unwrap();
    }
}
