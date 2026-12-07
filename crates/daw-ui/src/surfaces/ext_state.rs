//! REAPER's extended state: values a page or script keeps by section and key, for as long as
//! the app runs, and across restarts when asked (REAPER's `reaper-extstate.ini`, ours
//! `extstate.yaml` in the app's data folder).

use std::collections::BTreeMap;

type Sections = BTreeMap<String, BTreeMap<String, String>>;

#[derive(Default)]
pub struct ExtState {
    values: Sections,
    /// Those kept across restarts.
    kept: Sections,
    loaded: bool,
}

fn file() -> Option<std::path::PathBuf> {
    crate::dirs::data().map(|d| d.join("extstate.yaml"))
}

impl ExtState {
    /// Read the values kept across restarts, the first time it's asked.
    pub fn load(&mut self) {
        if std::mem::replace(&mut self.loaded, true) {
            return;
        }
        let kept: Sections = file().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| serde_yaml_ng::from_str(&t).ok()).unwrap_or_default();
        for (section, keys) in &kept {
            self.values.entry(section.clone()).or_default().extend(keys.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        self.kept = kept;
    }

    pub fn get(&self, section: &str, key: &str) -> Option<&str> {
        self.values.get(section)?.get(key).map(String::as_str)
    }

    /// Keep `value` under `section` and `key`, written to the data folder too when `persist`.
    pub fn set(&mut self, section: String, key: String, value: String, persist: bool) {
        self.load();
        if persist {
            self.kept.entry(section.clone()).or_default().insert(key.clone(), value.clone());
            if let (Some(f), Ok(text)) = (file(), daw_core::yaml::to_string(&self.kept)) {
                if let Some(dir) = f.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = std::fs::write(f, text);
            }
        }
        self.values.entry(section).or_default().insert(key, value);
    }

    /// Forget the values set while the app ran, keeping those kept across restarts, as a fresh
    /// start would.
    #[cfg(test)]
    pub fn restart(&mut self) {
        *self = ExtState::default();
        self.load();
    }
}
