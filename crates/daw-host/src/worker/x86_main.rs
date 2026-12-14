//! Native i686 entry point for the same protocols as the main executable.
use daw_host::{Format, worker};
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let status = match args.next().as_deref().and_then(|s| s.to_str()) {
        Some("plugin-host") => ExitCode::from(daw_host::sandbox::serve() as u8),
        Some("scan-plugin") => {
            let mut name = args.next();
            let watch = name.as_deref() == Some("--watch-parent".as_ref());
            if watch {
                worker::watch_parent(true);
                name = args.next();
            }
            let Some(format) = Format::ALL.into_iter().find(|f| name.as_deref().and_then(|s| s.to_str()) == Some(&format!("{f:?}"))) else {
                return ExitCode::FAILURE;
            };
            let Some(path) = args.next() else { return ExitCode::FAILURE };
            let result = worker::members::describe(format, path.as_ref(), watch).map_err(|e| e.0)
                .and_then(|found| daw_core::yaml::to_string(&found).map_err(|e| e.to_string()));
            worker::write_scan(result, true)
        }
        _ => ExitCode::FAILURE,
    };
    #[cfg(windows)]
    daw_host::shutdown_vst3();
    status
}
