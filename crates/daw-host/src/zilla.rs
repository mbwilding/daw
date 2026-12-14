//! Zilla 1.5.23 dereferences a missing custom IR during setupProcessing.
//! Check the saved selection before sending state to either a local or remote
//! instance. Never substitute another cabinet or change the state on open.
use crate::Format;
use daw_core::PluginRef;
use std::path::Path;

pub(crate) const CLASS: &str = "ABCDEF019182FAEB4747444C47535A32";

fn after(bytes: &[u8], key: &[u8]) -> Option<usize> {
    bytes
        .windows(key.len())
        .position(|w| w == key)
        .map(|i| i + key.len())
}

fn custom(bytes: &[u8], channel: u8) -> bool {
    let key = format!("IRChannel{channel}IRID\0value\0\x01\x09\x04");
    after(bytes, key.as_bytes()).is_some_and(|i| bytes[i..].starts_with(&106f64.to_le_bytes()))
}

// JUCE ValueTree string: compressed length, string tag, UTF-8 and NUL.
// Return the whole encoded value so replacing a path preserves all other bytes.
fn path_range(bytes: &[u8], channel: u8) -> Option<(std::ops::Range<usize>, &str)> {
    let start = after(bytes, format!("customIRFile{channel}ID\0").as_bytes())?;
    let n = *bytes.get(start)? as usize;
    if !(1..=4).contains(&n) {
        return None;
    }
    let mut len = [0; 4];
    let data = start + 1 + n;
    len[..n].copy_from_slice(bytes.get(start + 1..data)?);
    let end = data.checked_add(u32::from_le_bytes(len) as usize)?;
    let path = bytes
        .get(data..end)?
        .strip_prefix(&[5])?
        .strip_suffix(&[0])?;
    Some((start..end, std::str::from_utf8(path).ok()?))
}

pub fn missing_ir(format: Format, id: &str, r: &PluginRef) -> Option<u8> {
    if format != Format::Vst3 || !CLASS.eq_ignore_ascii_case(id) {
        return None;
    }
    let bytes = r.state.get("processor")?.as_bytes();
    if !bytes.starts_with(b"irloader\0") {
        return None;
    }
    (1..=7).find(|&ch| {
        custom(bytes, ch)
            && !path_range(bytes, ch).is_some_and(|(_, path)| Path::new(path).is_file())
    })
}

pub(crate) fn problem(channel: u8) -> String {
    format!(
        "Zilla channel {channel} needs a custom impulse response. Processing was skipped to prevent a crash."
    )
}

/// Match the stored host error without touching the filesystem in the UI frame.
pub fn problem_channel(error: &str) -> Option<u8> {
    let channel = error
        .strip_prefix("Zilla channel ")?
        .split_once(' ')?
        .0
        .parse()
        .ok()?;
    ((1..=7).contains(&channel) && problem(channel) == error).then_some(channel)
}

/// An explicit relink creates a new instance so a failed slot can retry and
/// undo can return to the exact original state.
pub fn relink(r: &PluginRef, channel: u8, path: &Path) -> Option<PluginRef> {
    if !r.id.eq_ignore_ascii_case(CLASS) || !(1..=7).contains(&channel) || !path.is_file() {
        return None;
    }
    let mut bytes = r.state.get("processor")?.as_bytes().to_vec();
    if !bytes.starts_with(b"irloader\0") || !custom(&bytes, channel) {
        return None;
    }
    let (range, _) = path_range(&bytes, channel)?;
    let raw = path.to_str()?.as_bytes();
    let len = u32::try_from(raw.len() + 2).ok()?;
    let n = (32 - len.leading_zeros()).div_ceil(8) as usize;
    let mut value = vec![n as u8];
    value.extend_from_slice(&len.to_le_bytes()[..n]);
    value.push(5);
    value.extend_from_slice(raw);
    value.push(0);
    bytes.splice(range, value);
    let mut next = r.duplicate();
    next.state.insert(
        "processor".into(),
        daw_core::plugin::Blob::from_bytes(&bytes),
    );
    Some(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker() {
        if std::env::var_os("DAW_ZILLA_TEST_WORKER").is_some() {
            std::process::exit(crate::sandbox::serve());
        }
    }

    #[test]
    #[ignore = "requires DAW_QA_RPP, DAW_QA_CATALOG and GGD Studio Cabs Zilla 1.5"]
    fn hiron_zilla_restores_only_after_relinking() {
        use std::path::PathBuf;
        let project =
            daw_core::rpp::load(&PathBuf::from(std::env::var_os("DAW_QA_RPP").unwrap())).unwrap();
        let catalog =
            crate::Catalog::load(&PathBuf::from(std::env::var_os("DAW_QA_CATALOG").unwrap()));
        crate::sandbox::set_launcher(|| {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child
                .args([
                    "zilla::tests::worker",
                    "--exact",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env("DAW_ZILLA_TEST_WORKER", "1");
            child
        });
        let mut live = Vec::new();
        for track in &project.tracks {
            for slot in &track.fx {
                let Some(r) = slot.plugin.as_ref().filter(|r| r.id == CLASS) else {
                    continue;
                };
                let info = catalog.resolve(slot.format, r).unwrap();
                let mut plugin = crate::load_sandboxed(&info).unwrap();
                assert!(plugin.process_id().is_some());
                // Reproduce the broken reference only in memory, then relink
                // to the fixture's real IR and check the exact original bytes.
                let mut bytes = r.state["processor"].as_bytes().to_vec();
                let (range, path) = path_range(&bytes, 1).unwrap();
                let path = PathBuf::from(path);
                assert!(
                    path.is_file(),
                    "Hiron needs its linked custom IR at {path:?}"
                );
                bytes.splice(range, [1, 2, 5, 0]);
                let mut missing = r.duplicate();
                missing.state.insert(
                    "processor".into(),
                    daw_core::plugin::Blob::from_bytes(&bytes),
                );
                let error = plugin.restore(&missing).unwrap_err();
                assert_eq!(problem_channel(&error.0), Some(1));
                let mut fixed = relink(&missing, 1, &path).unwrap();
                assert_eq!(fixed.state, r.state);
                plugin.restore(&fixed).unwrap();
                let mut audio = plugin
                    .activate(48000., 256, track.channels as usize)
                    .unwrap();
                audio.set_patience(std::time::Duration::from_secs(2));
                let mut buf = [0.; 512];
                buf[..2].fill(1.);
                let mut energy = 0.;
                for _ in 0..24 {
                    audio.process(&mut buf, &[]);
                    energy += buf.iter().map(|x| x * x).sum::<f32>();
                    buf.fill(0.);
                    plugin.idle();
                }
                assert!(energy.is_finite() && energy > 0.);
                plugin.capture(&mut fixed).unwrap();
                assert_eq!(missing_ir(info.format, &info.id, &fixed), None);
                live.push((audio, plugin));
            }
        }
        assert_eq!(live.len(), 4);
    }

    #[test]
    fn custom_ir_requires_a_file_but_factory_presets_do_not() {
        let mut r = PluginRef::new(CLASS, "", None);
        let mut bytes = b"irloader\0IRChannel1IRID\0value\0\x01\x09\x04".to_vec();
        let pos = bytes.len();
        bytes.extend_from_slice(&106f64.to_le_bytes());
        bytes.extend_from_slice(b"customIRFile1ID\0\x01\x02\x05\0trailer");
        r.state.insert(
            "processor".into(),
            daw_core::plugin::Blob::from_bytes(&bytes),
        );
        assert_eq!(missing_ir(Format::Vst3, CLASS, &r), Some(1));
        assert_eq!(missing_ir(Format::Vst3, "other", &r), None);
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../daw-assets/src/impulses/ZillaCabDjent.wav");
        let fixed = relink(&r, 1, &path).unwrap();
        assert_ne!(fixed.instance, r.instance);
        assert_eq!(missing_ir(Format::Vst3, CLASS, &fixed), None);
        assert_eq!(
            path_range(fixed.state["processor"].as_bytes(), 1)
                .unwrap()
                .1,
            path.to_str().unwrap()
        );
        assert!(fixed.state["processor"].as_bytes().ends_with(b"trailer"));
        assert_eq!(r.state["processor"].as_bytes(), bytes);
        bytes[pos..pos + 8].copy_from_slice(&90f64.to_le_bytes());
        r.state.insert(
            "processor".into(),
            daw_core::plugin::Blob::from_bytes(&bytes),
        );
        assert_eq!(missing_ir(Format::Vst3, CLASS, &r), None);
    }
}
