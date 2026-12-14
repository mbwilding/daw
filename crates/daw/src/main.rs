// Release builds open no console window on Windows, as REAPER doesn't.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bench;
mod render;

use clap::{CommandFactory, FromArgMatches, Parser, Subcommand, ValueEnum};
use rune_ui::tooling::{FlagSpec, FlagValue, flags};
use std::path::PathBuf;
use std::process::ExitCode;

#[cfg(debug_assertions)]
#[global_allocator]
static ALLOC: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;

/// A digital audio workstation.
#[derive(Parser, Debug)]
#[command(name = "daw", version = daw_core::VERSION, args_conflicts_with_subcommands = true)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    /// A project to open.
    project: Option<PathBuf>,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Render a project to a WAV file, or a video file (.mp4, .mov, .mkv, .avi, .webm, .gif) with its pictures, without a window or an audio device.
    Render {
        /// The project to render.
        project: PathBuf,
        /// The file to write: .wav, or .mp4, .mov, .mkv, .avi, .webm or .gif for video.
        out: PathBuf,
        /// Sample rate in Hz.
        #[arg(long, default_value_t = 48_000)]
        rate: u32,
        /// Sample format.
        #[arg(long, value_enum, default_value_t = Format::F32)]
        format: Format,
    },
    /// Serve MCP over stdin and stdout, so an AI can drive the open window live. It runs
    /// headless only with --headless or when asked through its headless tool.
    Mcp {
        /// A project to open when running headless.
        project: Option<PathBuf>,
        /// Run headless from the start, without the window.
        #[arg(long)]
        headless: bool,
    },
    /// Run a Rhai script headless against a project, with the state and engine `daw mcp
    /// --headless` uses: its edits apply as one undo step, its notices and the value it ends
    /// with print, and a failure exits non-zero.
    Script {
        /// The .rhai file to run. Paths in it are named from its folder.
        file: PathBuf,
        /// A project to open first.
        #[arg(long)]
        project: Option<PathBuf>,
        /// Save the project once the script is done: to this path, or the project's own file.
        #[arg(long, num_args = 0..=1)]
        save: Option<Option<PathBuf>>,
        /// Call this function of the script in place of its top level. One taking a value is
        /// given the args as a map.
        #[arg(long)]
        call: Option<String>,
        /// A value the script reads with args(), as name=value; a value that reads as JSON,
        /// such as a number, is one.
        #[arg(long = "arg", value_name = "NAME=VALUE", value_parser = name_value)]
        args: Vec<(String, String)>,
    },
    /// Serve the Language Server Protocol over stdin and stdout for JS effect files (.jsfx and
    /// .jsfx-inc): highlighting, problems, completion, hover and go to definition.
    Lsp,
    /// Measure how fast the engine and media code run, on a busy synthetic session or a
    /// project, block by block against the time each block has. Use a release build.
    Bench {
        /// A project to measure instead of the synthetic session.
        project: Option<PathBuf>,
        /// Audio tracks in the synthetic session, each with four effects.
        #[arg(long, default_value_t = 48)]
        tracks: usize,
        /// Synth tracks playing chords in the synthetic session.
        #[arg(long, default_value_t = 8)]
        synths: usize,
        /// Seconds of the synthetic session to play.
        #[arg(long, default_value_t = 30.0)]
        seconds: f64,
        #[arg(long, default_value_t = 48_000)]
        rate: u32,
        /// Frames per block, as the audio device's buffer size.
        #[arg(long, default_value_t = 256)]
        block: usize,
        /// Also write the numbers to this JSON file.
        #[arg(long)]
        json: Option<PathBuf>,
        /// Strip every effect, instrument, send and envelope, leaving items summed to the master.
        #[arg(long)]
        dry: bool,
    },
    /// List the plugins in one file, for a scan that keeps each plugin in its own process.
    #[command(hide = true)]
    ScanPlugin { #[arg(long)] watch_parent: bool, format: String, path: PathBuf },
    /// Open one plugin's window out of sight and keep a picture of it.
    #[command(hide = true)]
    SnapPlugin { #[arg(long)] watch_parent: bool, format: String, path: PathBuf, id: String },
    /// Host one plugin for the app, which talks to it over stdin and stdout, so a crash takes
    /// down only this process.
    #[command(hide = true)]
    PluginHost,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum Format {
    /// 32-bit float.
    F32,
    /// 24-bit integer.
    #[value(name = "24")]
    I24,
    /// 16-bit integer.
    #[value(name = "16")]
    I16,
}

fn name_value(s: &str) -> Result<(String, String), String> {
    s.split_once('=').filter(|(k, _)| !k.is_empty()).map(|(k, v)| (k.to_string(), v.to_string())).ok_or_else(|| format!("{s:?} isn't name=value"))
}

fn rune_flag(arg: &str) -> Option<&'static FlagSpec> {
    flags().iter().find(|f| f.name != "--help" && (f.name == arg || f.short.is_some_and(|s| s != "-h" && s == arg)))
}

/// Separate Rune's tooling flags (`--snap`, `--scene` and the rest) from the app's own.
fn split(argv: Vec<String>) -> (Vec<String>, Vec<String>) {
    let (mut ours, mut rune) = (Vec::new(), Vec::new());
    let mut it = argv.into_iter().peekable();
    while let Some(a) = it.next() {
        let Some(flag) = rune_flag(&a) else {
            ours.push(a);
            continue;
        };
        rune.push(a);
        let takes = match flag.value {
            FlagValue::Required(_) => true,
            FlagValue::Optional(_) => it.peek().is_some_and(|v| !v.starts_with('-')),
            _ => false,
        };
        if takes && let Some(v) = it.next() {
            rune.push(v);
        }
    }
    (ours, rune)
}

fn tooling_help() -> String {
    let lines: Vec<String> = flags()
        .iter()
        .filter(|f| f.name != "--help")
        .map(|f| {
            let usage = match f.value {
                FlagValue::Required(v) => format!("{} {v}", f.name),
                FlagValue::Optional(v) => format!("{} [{v}]", f.name),
                _ => f.name.to_string(),
            };
            format!("  {usage:<28} {}", f.description)
        })
        .collect();
    if lines.is_empty() { String::new() } else { format!("UI tooling (headless snapshots and traces):\n{}", lines.join("\n")) }
}

/// The app icon on windows and the taskbar: the executable's own icon resource on Windows, the
/// same picture as a PNG elsewhere. build.rs draws both.
fn set_icon() {
    #[cfg(windows)]
    rune_ui::set_app_icon_resource(1);
    #[cfg(not(windows))]
    let _ = rune_ui::set_app_icon(&include_bytes!(concat!(env!("OUT_DIR"), "/icon.png"))[..]);
}

/// How this binary was built, as build.rs found it, for the About page and MCP.
const BUILD: daw_ui::about::Build = daw_ui::about::Build {
    version: daw_core::VERSION,
    commit: env!("DAW_COMMIT"),
    dirty: matches!(env!("DAW_DIRTY").as_bytes(), b"true"),
    date: env!("DAW_BUILD_DATE"),
    profile: env!("DAW_PROFILE"),
    rustc: env!("DAW_RUSTC"),
    target: env!("DAW_TARGET"),
};

/// Print to the terminal `daw` was started from, if any: a release build on Windows has no
/// console of its own. Handles a caller already redirected, as MCP's pipes are, stay.
#[cfg(all(windows, not(debug_assertions)))]
fn use_parent_terminal() {
    use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
    use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle};
    let unset = |which: STD_HANDLE| {
        let h = unsafe { GetStdHandle(which) };
        h.is_null() || h == INVALID_HANDLE_VALUE
    };
    let wanted: Vec<STD_HANDLE> = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE].into_iter().filter(|&w| unset(w)).collect();
    if wanted.is_empty() || unsafe { AttachConsole(ATTACH_PARENT_PROCESS) } == 0 {
        return;
    }
    for which in wanted {
        let (name, access) = if which == STD_INPUT_HANDLE { ("CONIN$", GENERIC_READ | GENERIC_WRITE) } else { ("CONOUT$", GENERIC_READ | GENERIC_WRITE) };
        let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let h = unsafe { CreateFileW(wide.as_ptr(), access, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut()) };
        if h != INVALID_HANDLE_VALUE {
            unsafe { SetStdHandle(which, h) };
        }
    }
}

fn main() -> ExitCode {
    #[cfg(all(windows, not(debug_assertions)))]
    use_parent_terminal();
    daw_ui::about::set_build(BUILD);
    set_icon();
    daw_ui::file_type::set_icon_png(include_bytes!(concat!(env!("OUT_DIR"), "/icon.png")));
    daw_ui::console::init();
    daw_ui::crash::install();
    let mut argv: Vec<String> = std::env::args().collect();
    let program = argv.remove(0);
    let (ours, rune) = split(argv);
    let matches = Cli::command().after_long_help(tooling_help()).get_matches_from(std::iter::once(program).chain(ours));
    let cli = match Cli::from_arg_matches(&matches) {
        Ok(cli) => cli,
        Err(e) => e.exit(),
    };
    let status = match cli.command {
        Some(Command::Render { project, out, rate, format }) => match render::run(&project, &out, rate, format) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                log::error!("{e}");
                ExitCode::FAILURE
            }
        },
        Some(Command::Bench { project, tracks, synths, seconds, rate, block, json, dry }) => match bench::run(&bench::Options { project, tracks, synths, seconds, rate, block: block.clamp(16, daw_engine::MAX_BLOCK * 16), json, dry }) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                log::error!("{e}");
                ExitCode::FAILURE
            }
        },
        Some(Command::Mcp { project, headless }) => daw_ui::mcp::serve(project, headless),
        Some(Command::Script { file, project, save, call, args }) => daw_ui::run_script(daw_ui::ScriptCli { file, project, save, call, args }),
        Some(Command::Lsp) => daw_ui::lsp::serve(),
        Some(Command::ScanPlugin { watch_parent, format, path }) => daw_ui::plugins::scan_one(&format, &path, watch_parent),
        Some(Command::SnapPlugin { watch_parent, format, path, id }) => daw_ui::pictures::snap_one(&format, &path, &id, watch_parent),
        Some(Command::PluginHost) => ExitCode::from(daw_engine::daw_host::sandbox::serve().clamp(0, 255) as u8),
        None => {
            if rune.is_empty() {
                daw_ui::file_type::auto();
            }
            daw_ui::run(daw_ui::Options { project: cli.project, rune });
            ExitCode::SUCCESS
        }
    };
    #[cfg(windows)]
    daw_engine::daw_host::shutdown_vst3();
    status
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|a| a.to_string()).collect()
    }

    #[test]
    fn the_build_is_described() {
        assert!(!BUILD.commit.is_empty() && BUILD.commit != "unknown", "{BUILD:?}");
        let date: Vec<_> = BUILD.date.split('-').collect();
        assert!(matches!(date[..], [y, m, d] if y.len() == 4 && m.len() == 2 && d.len() == 2 && BUILD.date.chars().all(|c| c.is_ascii_digit() || c == '-')), "{}", BUILD.date);
        assert_eq!(BUILD.profile, "debug", "tests build in the dev profile, under target/debug");
        assert!(BUILD.rustc.starts_with("rustc "), "{}", BUILD.rustc);
        assert!(BUILD.target.contains('-'), "{}", BUILD.target);
        assert!(BUILD.report().lines().count() >= 6);
    }

    #[test]
    fn rune_flags_are_split_from_ours() {
        let (ours, rune) = split(s(&["song.daw", "--snap", "out.png", "--scene", "items", "--size", "1600x960"]));
        assert_eq!(ours, s(&["song.daw"]));
        assert_eq!(rune, s(&["--snap", "out.png", "--scene", "items", "--size", "1600x960"]));
        let (ours, rune) = split(s(&["render", "a.daw", "b.wav", "--rate", "44100", "--format", "24"]));
        assert_eq!((ours.len(), rune.len()), (7, 0));
    }

    #[test]
    fn the_command_line_parses() {
        Cli::command().debug_assert();
        let cli = Cli::try_parse_from(["daw", "render", "a.daw", "b.wav", "--format", "16"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Render { rate: 48_000, format: Format::I16, .. })));
        let cli = Cli::try_parse_from(["daw", "mcp", "--headless"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Mcp { headless: true, project: None })));
        let cli = Cli::try_parse_from(["daw", "script", "tidy.rhai", "--project", "a.daw", "--save", "--arg", "gain=-6", "--arg", "name=Lead"]).unwrap();
        let Some(Command::Script { file, project, save, call: None, args }) = cli.command else { panic!("{cli:?}") };
        assert_eq!((file, project, save), (PathBuf::from("tidy.rhai"), Some(PathBuf::from("a.daw")), Some(None)));
        assert_eq!(args, [("gain".to_string(), "-6".to_string()), ("name".to_string(), "Lead".to_string())]);
        let cli = Cli::try_parse_from(["daw", "script", "tidy.rhai", "--save", "out.daw", "--call", "tidy"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Script { save: Some(Some(_)), call: Some(_), .. })));
        assert!(Cli::try_parse_from(["daw", "script", "tidy.rhai", "--arg", "novalue"]).is_err());
        let cli = Cli::try_parse_from(["daw", "song.daw"]).unwrap();
        assert_eq!(cli.project, Some(PathBuf::from("song.daw")));
    }

    /// Claude Code starts the MCP server from the repo's `.mcp.json`; keep it naming this
    /// binary's own `mcp` subcommand.
    #[test]
    fn the_repo_mcp_config_starts_this_server() {
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../.mcp.json")).expect(".mcp.json at the repo root");
        let config: serde_json::Value = serde_json::from_str(&text).unwrap();
        let daw = &config["mcpServers"]["daw"];
        let command = daw["command"].as_str().unwrap();
        assert!(std::path::Path::new(command).file_stem().is_some_and(|s| s == env!("CARGO_BIN_NAME")), "{command}");
        let args: Vec<&str> = daw["args"].as_array().unwrap().iter().map(|a| a.as_str().unwrap()).collect();
        let cli = Cli::try_parse_from(std::iter::once("daw").chain(args)).unwrap();
        assert!(matches!(cli.command, Some(Command::Mcp { .. })));
    }
}
