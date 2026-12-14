//! Startup protection runs on the control thread only. A process dying inside
//! load, state restore or activation leaves a nonempty marker for that build.
use crate::{Format, PluginInfo};
use std::fs::File;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{
    OnceLock,
    atomic::{AtomicBool, Ordering},
};

static FOLDER: OnceLock<PathBuf> = OnceLock::new();
static ALL: AtomicBool = AtomicBool::new(false);

pub fn configure(folder: Option<PathBuf>, all: bool) {
    ALL.store(all, Ordering::Relaxed);
    if let Some(dir) = folder {
        let _ = std::fs::create_dir_all(&dir);
        let _ = FOLDER.set(dir);
    }
}

pub struct Startup {
    pub isolated: bool,
    marker: Option<File>,
}

impl Drop for Startup {
    fn drop(&mut self) {
        if let Some(f) = &self.marker {
            let _ = f.set_len(0);
        }
    }
}

fn watch(dir: &Path, info: &PluginInfo) -> std::io::Result<Startup> {
    let mut hash = DefaultHasher::new();
    (&info.path, &info.id, &info.version).hash(&mut hash);
    let file = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join(format!("{:016x}.start", hash.finish())))?;
    // Another running DAW may be opening the same plugin. Never clear its marker.
    if file.try_lock().is_err() || file.metadata()?.len() > 0 {
        return Ok(Startup {
            isolated: true,
            marker: None,
        });
    }
    file.set_len(1)?;
    Ok(Startup {
        isolated: false,
        marker: Some(file),
    })
}

pub fn begin(info: &PluginInfo, requested: bool) -> Startup {
    let local = Startup {
        isolated: false,
        marker: None,
    };
    if matches!(info.format, Format::Js | Format::Builtin) {
        return local;
    }
    let remote = Startup {
        isolated: true,
        marker: None,
    };
    if requested || ALL.load(Ordering::Relaxed) {
        return remote;
    }
    let Some(dir) = FOLDER.get() else { return local };
    if (info.format == Format::Vst3 && info.id.eq_ignore_ascii_case(crate::zilla::CLASS))
        || crate::worker::requires_legacy_layout(info.format, &info.path)
    {
        return remote;
    }
    watch(dir, info).unwrap_or(local)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_return_clears_marker_and_interrupted_start_is_scoped_to_one_version() {
        let dir = daw_core::scratch::path("plugin-start");
        std::fs::create_dir_all(&dir).unwrap();
        let mut info = PluginInfo {
            format: Format::Vst3,
            id: "test".into(),
            path: "one.vst3".into(),
            version: "1".into(),
            name: "Test".into(),
            vendor: String::new(),
            instrument: false,
        };
        let first = watch(&dir, &info).unwrap();
        assert!(!first.isolated);
        assert!(watch(&dir, &info).unwrap().isolated);
        drop(first);
        let mut interrupted = watch(&dir, &info).unwrap();
        assert!(!interrupted.isolated);
        drop(interrupted.marker.take());
        assert!(watch(&dir, &info).unwrap().isolated);
        info.version = "2".into();
        assert!(!watch(&dir, &info).unwrap().isolated);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
