//! System monitoring chains are keyed by the output device and first physical
//! channel. The open song borrows a runtime view so it can use the FX editor.
use crate::{app::State, kit::Gesture};
use daw_core::{Edit, EditError, MonitorFx};
use std::{collections::BTreeMap, path::PathBuf, time::{Duration, Instant}};

type Devices = BTreeMap<String, BTreeMap<usize, MonitorFx>>;

#[derive(Default)]
pub(crate) struct Rack {
    devices: Devices,
    path: Option<PathBuf>,
    loaded: bool,
    active: Option<(String, usize)>,
    gesture: Option<Edit>,
    changed: Option<Instant>,
}

impl Rack {
    fn load(&mut self, path: PathBuf) -> Result<(), String> {
        self.loaded = true;
        self.devices = match std::fs::read_to_string(&path) {
            Ok(text) => serde_yaml_ng::from_str(&text).map_err(|e| e.to_string())?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Devices::new(),
            Err(e) => return Err(e.to_string()),
        };
        // Leave the file untouched if reading or decoding it failed.
        self.path = Some(path);
        Ok(())
    }

    fn chains(&self, device: &str, first: usize, count: usize) -> Vec<MonitorFx> {
        let saved = self.devices.get(device);
        (0..count).map(|i| saved.and_then(|m| m.get(&(first + 2 * i))).cloned().unwrap_or_default()).collect()
    }

    fn store(&mut self, chains: &[MonitorFx]) -> Result<(), String> {
        let Some((device, first)) = &self.active else { return Ok(()) };
        let saved = self.devices.entry(device.clone()).or_default();
        for (i, chain) in chains.iter().enumerate() {
            let channel = first + 2 * i;
            if chain == &MonitorFx::default() {
                saved.remove(&channel);
            } else {
                saved.insert(channel, chain.clone());
            }
        }
        if saved.is_empty() { self.devices.remove(device); }
        let Some(path) = &self.path else { return Ok(()) };
        let yaml = daw_core::yaml::to_string(&self.devices).map_err(|e| e.to_string())?;
        if let Some(dir) = path.parent() { std::fs::create_dir_all(dir).map_err(|e| e.to_string())?; }
        daw_core::file::write(&yaml, path).map_err(|e| e.to_string())
    }
}

impl State {
    pub(crate) fn monitor_pair_name(&self, pair: usize) -> String {
        self.pair_label(pair as u16)
    }

    pub(crate) fn ensure_monitor_fx(&mut self) {
        if self.settings_loaded && !self.monitor.loaded
            && let Some(dir) = crate::dirs::data()
            && let Err(e) = self.monitor.load(dir.join("monitor-fx.yaml"))
        {
            self.notice = Some(format!("Could not load Monitor FX. Changes are temporary. {e}"));
        }
        let key = &self.port_keys.0;
        let first = self.settings.output_ports.get(key).map_or(0, |p| usize::from(p.first));
        let count = self.out_pairs();
        if self.monitor.active.as_ref().is_some_and(|(device, start)| device == key && *start == first)
            && self.project.monitor_fx.len() == count { return; }
        self.project.monitor_fx = self.monitor.chains(key, first, count);
        self.monitor.active = Some((key.clone(), first));
    }

    pub(crate) fn detach_monitors(&mut self) {
        self.project.monitor_fx.clear();
        self.monitor.active = None;
        self.monitor.gesture = None;
        self.monitor.changed = None;
    }

    pub(crate) fn persist_monitor_fx(&mut self) {
        self.monitor.changed = None;
        if let Err(e) = self.monitor.store(&self.project.monitor_fx) {
            self.notice = Some(format!("Could not save Monitor FX. {e}"));
        }
    }

    pub(crate) fn poll_monitor_fx(&mut self, changed: bool) {
        if changed { self.monitor.changed = Some(Instant::now()); }
        if self.monitor.gesture.is_none()
            && self.monitor.changed.is_some_and(|t| t.elapsed() >= Duration::from_millis(500))
        {
            self.monitor.changed = None;
            self.capture_plugins();
        }
    }

    pub(crate) fn monitor_edit(&mut self, edit: Edit, phase: Gesture) -> Result<(), EditError> {
        let pair = edit.monitor_pair().ok_or_else(|| EditError::Invalid("Edit one monitor output at a time".into()))?;
        self.ensure_monitor_fx();
        if pair >= self.project.monitor_fx.len() {
            return Err(EditError::Invalid("This monitor output is unavailable".into()));
        }
        if matches!(phase, Gesture::Begin | Gesture::Step) { self.capture_plugins(); }
        match phase {
            Gesture::Cancel => {
                if let Some(inverse) = self.monitor.gesture.take() { inverse.apply(&mut self.project)?; }
            }
            Gesture::Begin => self.monitor.gesture = Some(edit.apply(&mut self.project)?),
            Gesture::Update => { edit.apply(&mut self.project)?; }
            Gesture::Commit | Gesture::Step => {
                edit.apply(&mut self.project)?;
                self.monitor.gesture = None;
                self.persist_monitor_fx();
            }
        }
        self.sync();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::{Builtin, FxSlot, TrackId};

    fn with(name: &str) -> MonitorFx {
        MonitorFx { fx: vec![FxSlot::builtin(Builtin::new(name).unwrap())], ..Default::default() }
    }

    #[test]
    fn monitor_fx_survive_restarts_and_follow_physical_channels() {
        let file = daw_core::scratch::path("monitor-output-pairs").join("monitor-fx.yaml");
        let mut rack = Rack::default();
        rack.load(file.clone()).unwrap();
        rack.active = Some(("ASIO/Device".into(), 0));
        let mut phones = with("EQ");
        phones.fx_bypass = true;
        rack.store(&[with("Compressor"), phones.clone()]).unwrap();
        let mut loaded = Rack::default();
        loaded.load(file.clone()).unwrap();
        assert_eq!(loaded.chains("ASIO/Device", 2, 1), vec![phones.clone()]);
        assert_eq!(loaded.chains("ASIO/Other", 2, 1), vec![MonitorFx::default()]);
        loaded.active = Some(("ASIO/Device".into(), 2));
        loaded.store(&[MonitorFx::default()]).unwrap();
        assert_eq!(loaded.chains("ASIO/Device", 0, 2), vec![with("Compressor"), MonitorFx::default()]);
        std::fs::write(&file, "[").unwrap();
        let mut corrupt = Rack::default();
        assert!(corrupt.load(file.clone()).is_err());
        corrupt.active = Some(("ASIO/Device".into(), 0));
        corrupt.store(&[phones]).unwrap();
        assert_eq!(std::fs::read_to_string(file).unwrap(), "[");
    }

    #[test]
    fn monitor_fx_edits_survive_tab_changes_without_song_history() {
        let mut s = State::new();
        let owner = Some(TrackId::monitor_chain(0));
        s.ensure_monitor_fx();
        let depth = s.history.depth();
        s.add_slots(owner, "Insert EQ", with("EQ").fx);
        assert_eq!(s.project.chain(owner).unwrap().len(), 1);
        let bypass = Edit::ChainBypass { owner, bypass: true };
        s.gesture("Monitor bypass", bypass.clone(), Gesture::Begin);
        s.gesture("Monitor bypass", bypass.clone(), Gesture::Cancel);
        assert_eq!(s.project.chain_bypass(owner), Some(false));
        s.try_edit("Monitor bypass", bypass).unwrap();
        assert_eq!(s.history.depth(), depth);
        assert!(!s.history.dirty());
        s.new_tab();
        s.ensure_monitor_fx();
        assert_eq!(s.project.chain_bypass(owner), Some(true));
        s.remove_fx(owner, 0, "Remove EQ");
        s.switch_tab(0);
        s.ensure_monitor_fx();
        assert!(s.project.chain(owner).unwrap().is_empty());
        assert!(s.project.master.fx.is_empty());
        assert!(!s.history.dirty());
    }
}
