//! The import inventory stays separate from the editable native project.
use daw_core::{Project, FxSlot};
use std::path::PathBuf;

pub fn summary(format: &str, p: &Project, missing: &[PathBuf], warnings: Vec<String>) -> Vec<String> {
    let items = p.tracks.iter().map(|t| t.items.len()).sum::<usize>();
    let sends = p.tracks.iter().map(|t| t.sends.len()).sum::<usize>();
    let lanes = p.master.automation.len() + p.tracks.iter().map(|t| t.automation.len()).sum::<usize>();
    let mut rows = vec![format!("{format} • {} tracks, {items} items, {sends} sends, {lanes} track and master envelopes", p.tracks.len())];
    rows.extend(warnings.into_iter().map(|s| format!("Review • {s}")));
    rows.extend(missing.iter().map(|path| format!("Missing at import • {}", path.display())));
    for (i, track) in p.tracks.iter().enumerate() {
        rows.push(format!("{}. {} • {} items, {} envelopes", i + 1, track.name, track.items.len(), track.automation.len()));
        for send in &track.sends {
            let to = p.track(send.to).map_or("unknown", |t| t.name.as_str());
            rows.push(format!("Send to {to} • {:?}, {:?}, {:.1} dB", send.signal, send.mode, send.level_db));
        }
    }
    rows
}

/// Include nested containers, input effects and inactive takes.
pub fn plugins(p: &Project, mut visit: impl FnMut(&str, &FxSlot, &daw_core::PluginRef)) {
    let mut chain = |name: &str, slots: &[FxSlot]| {
        for slot in daw_core::container::walk(slots) {
            if let Some(r) = &slot.plugin { visit(name, slot, r); }
        }
    };
    chain("Master", &p.master.fx);
    for t in &p.tracks {
        chain(&t.name, &t.fx);
        chain(&t.name, &t.input_fx);
        for take in t.items.iter().flat_map(|i| &i.takes) {
            chain(&t.name, &take.fx);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn report_and_missing_plugin_payload_survive_import() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Test.rpp");
        std::fs::write(&file, r#"<REAPER_PROJECT
<TRACK
NAME Bass
AUXRECV 42 0 1
<FXCHAIN
<VST "VST: Absent (Vendor)" fx.dll 0 "" 123<00> ""
AQIDBA==
>
>
>
>"#).unwrap();
        let opened = crate::open(&file).unwrap();
        assert!(opened.report.unwrap().iter().any(|s| s.contains("skipped receive")));
        let text = daw_core::file::to_string(&opened.project).unwrap();
        let project = daw_core::file::from_str(&text).unwrap();
        let plugin = project.tracks[0].fx[0].plugin.as_ref().unwrap();
        assert_eq!(plugin.state["reaper-raw"].to_bytes().unwrap(), [1, 2, 3, 4]);
    }
}
