//! Dispatch only genuine x86 libraries to the bundled i686 host.
use super::*;
use std::fs::{self, File, OpenOptions};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{Read, Seek, SeekFrom};
use std::os::windows::{fs::OpenOptionsExt, process::CommandExt};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

fn x86(mut file: impl Read + Seek) -> io::Result<bool> {
    let mut dos = [0; 64];
    file.read_exact(&mut dos)?;
    if &dos[..2] != b"MZ" {
        return Ok(false);
    }
    let offset = u32::from_le_bytes(dos[60..].try_into().unwrap());
    file.seek(SeekFrom::Start(offset.into()))?;
    let mut header = [0; 6];
    file.read_exact(&mut header)?;
    Ok(&header == b"PE\0\0\x4c\x01") // IMAGE_FILE_MACHINE_I386
}

pub(super) fn needed(path: &Path) -> bool {
    File::open(crate::library::binary(path)).and_then(x86).unwrap_or(false)
}

static IMAGE: &[u8] = include_bytes!(env!("DAW_X86_WORKER"));
static INSTALLED: OnceLock<(PathBuf, File)> = OnceLock::new();

fn install() -> io::Result<(PathBuf, File)> {
    let root = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
        .filter(|p| p.is_absolute()).ok_or_else(|| io::Error::other("Missing LocalAppData"))?;
    let mut hash = DefaultHasher::new();
    IMAGE.hash(&mut hash);
    let dir = root.join("daw").join("workers").join(format!("{:016x}", hash.finish()));
    fs::create_dir_all(&dir)?;
    let path = dir.join("daw-plugin-x86.exe");
    if !path.is_file() {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let (tmp, mut file) = loop {
            let tmp = dir.join(format!("{}-{}.tmp", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
            match File::create_new(&tmp) {
                Ok(file) => break (tmp, file),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        };
        let result = file.write_all(IMAGE);
        drop(file);
        // Concurrent scanners may publish the same image while we're writing.
        if let Err(e) = result.and_then(|_| fs::rename(&tmp, &path)) {
            let _ = fs::remove_file(&tmp);
            if !path.is_file() { return Err(e); }
        }
    }
    // The hash is just a version key. Compare every byte and deny writes and deletes
    // for the lifetime of this host before launching anything from the cache.
    let mut file = OpenOptions::new().read(true).share_mode(1).open(&path)?;
    let mut buf = [0; 16384];
    if file.metadata()?.len() != IMAGE.len() as u64 || !IMAGE.chunks(buf.len()).all(|chunk| {
        let bytes = &mut buf[..chunk.len()];
        file.read_exact(bytes).is_ok() && bytes == chunk
    }) {
        return Err(io::Error::other(format!("Damaged plugin worker at {}", path.display())));
    }
    Ok((path, file))
}

pub(super) fn command() -> io::Result<Command> {
    let (path, _) = if let Some(worker) = INSTALLED.get() {
        worker
    } else {
        let worker = install()?;
        INSTALLED.get_or_init(|| worker)
    };
    let mut cmd = Command::new(path);
    cmd.creation_flags(CREATE_NO_WINDOW);
    Ok(cmd)
}

pub(crate) fn describe(format: Format, path: &Path) -> crate::Result<Vec<crate::PluginInfo>> {
    let err = |e: io::Error| crate::Error(format!("Couldn't scan 32-bit plugin: {e}"));
    let out = command().map_err(err)?.arg("scan-plugin").arg(format!("{format:?}")).arg(path)
        .output().map_err(err)?;
    let body = payload(&out.stdout);
    if !out.status.success() {
        return Err(crate::Error(format!("32-bit scanner {}: {body}", out.status)));
    }
    serde_yaml_ng::from_str(&body).map_err(|e| crate::Error(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_x86_and_rejects_native_and_bad_images() {
        use std::io::Cursor;
        assert!(x86(Cursor::new(IMAGE)).unwrap());
        assert!(!needed(&std::env::current_exe().unwrap()));
        assert!(!x86(Cursor::new([0; 64])).unwrap());
        assert!(x86(Cursor::new(b"MZ")).is_err());
    }
}
