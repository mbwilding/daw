//! Isolated scanner, preview and playback processes.
use crate::Format;
use std::io;
use std::path::Path;
use std::process::{Child, Command, ExitStatus};

/// Line 6 TWXY 5.34 faults during VSTPluginMain with high-entropy allocations.
/// Use a dedicated process even if the project requests in-process hosting.
pub fn requires_legacy_layout(format: Format, path: &Path) -> bool {
    cfg!(all(windows, target_arch = "x86_64"))
        && format == Format::Vst2
        && path.extension().is_some_and(|s| s.eq_ignore_ascii_case("dll"))
        && path.file_stem().and_then(|s| s.to_str()).is_some_and(|s| {
            let name = s.to_ascii_lowercase();
            let base = name.strip_suffix(" (x64)").unwrap_or(&name);
            matches!(base, "pod farm 2" | "pod farm tuner" | "pod farm bass amps" | "pod farm delays"
                | "pod farm distortions" | "pod farm dynamics" | "pod farm filters" | "pod farm guitar amps"
                | "pod farm mods" | "pod farm preamps + eq" | "pod farm reverbs" | "pod farm wahs")
        })
}

pub enum Worker {
    Standard(Child),
    #[cfg(windows)]
    Legacy(windows::Process),
}

impl Worker {
    /// Commands run the current executable with piped stdin and stdout.
    pub fn spawn(cmd: &mut Command, format: Format, path: &Path) -> io::Result<Self> {
        if requires_legacy_layout(format, path) {
            #[cfg(windows)]
            return windows::spawn(cmd).map(Self::Legacy);
        }
        cmd.spawn().map(Self::Standard)
    }

    pub fn take_stdin(&mut self) -> Option<Box<dyn io::Write + Send>> {
        match self {
            Self::Standard(c) => c.stdin.take().map(|pipe| Box::new(pipe) as _),
            #[cfg(windows)]
            Self::Legacy(c) => c.stdin.take().map(|pipe| Box::new(pipe) as _),
        }
    }

    pub fn take_stdout(&mut self) -> Option<Box<dyn io::Read + Send>> {
        match self {
            Self::Standard(c) => c.stdout.take().map(|pipe| Box::new(pipe) as _),
            #[cfg(windows)]
            Self::Legacy(c) => c.stdout.take().map(|pipe| Box::new(pipe) as _),
        }
    }

    pub fn id(&self) -> u32 {
        match self {
            Self::Standard(c) => c.id(),
            #[cfg(windows)]
            Self::Legacy(c) => c.id,
        }
    }

    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        match self {
            Self::Standard(c) => c.try_wait(),
            #[cfg(windows)]
            Self::Legacy(c) => c.status(0),
        }
    }

    pub fn wait(&mut self) -> io::Result<ExitStatus> {
        match self {
            Self::Standard(c) => c.wait(),
            #[cfg(windows)]
            Self::Legacy(c) => {
                c.stdin.take();
                c.status(u32::MAX)?.ok_or_else(|| io::ErrorKind::TimedOut.into())
            }
        }
    }

    pub fn kill(&mut self) -> io::Result<()> {
        match self {
            Self::Standard(c) => c.kill(),
            #[cfg(windows)]
            Self::Legacy(c) => c.kill(),
        }
    }
}

#[cfg(windows)]
mod windows;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pod_farm_vst2_workers_need_the_legacy_layout() {
        let path = Path::new("Line 6/POD Farm 2 (x64).dll");
        assert_eq!(requires_legacy_layout(Format::Vst2, path), cfg!(all(windows, target_arch = "x86_64")));
        assert!(!requires_legacy_layout(Format::Vst3, path));
        assert!(!requires_legacy_layout(Format::Vst2, Path::new("POD Farm Helper.dll")));
        assert!(!requires_legacy_layout(Format::Vst2, Path::new("GTune.dll")));
    }
}
