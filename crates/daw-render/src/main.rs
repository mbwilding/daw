//! Render a project to a WAV file without a window or an audio device.

use daw_media::{WavFormat, decode, write_wav};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

const USAGE: &str = "usage: daw-render <project.daw> <out.wav> [--rate 48000] [--format f32|24|16]";

struct Args {
    project: PathBuf,
    out: PathBuf,
    rate: u32,
    format: WavFormat,
}

fn args() -> Result<Args, String> {
    let mut paths = Vec::new();
    let (mut rate, mut format) = (48_000, WavFormat::Float32);
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--rate" => rate = it.next().and_then(|v| v.parse().ok()).ok_or("--rate needs a number")?,
            "--format" => {
                format = match it.next().as_deref() {
                    Some("f32") => WavFormat::Float32,
                    Some("24") => WavFormat::Int24,
                    Some("16") => WavFormat::Int16,
                    _ => return Err("--format is f32, 24 or 16".into()),
                }
            }
            "-h" | "--help" => return Err(USAGE.into()),
            _ => paths.push(PathBuf::from(a)),
        }
    }
    let [project, out]: [PathBuf; 2] = paths.try_into().map_err(|_| USAGE.to_string())?;
    Ok(Args { project, out, rate, format })
}

fn run() -> Result<(), String> {
    let a = args()?;
    let project = daw_core::file::load(&a.project).map_err(|e| format!("{}: {e}", a.project.display()))?;
    let mut clips = HashMap::new();
    for path in project.media() {
        if clips.contains_key(path) {
            continue;
        }
        match decode(path, a.rate) {
            Ok(c) => {
                clips.insert(path.to_path_buf(), Arc::new(c));
            }
            Err(e) => eprintln!("warning: {}: {e}", path.display()),
        }
    }
    let mut shown = 0;
    let out = daw_engine::render(&project, a.rate, |p| clips.get(p).cloned(), |p| {
        let pct = (p * 100.0) as i32;
        if pct >= shown + 10 {
            shown = pct;
            eprint!("\r{pct}%");
        }
    });
    eprintln!();
    write_wav(&a.out, a.rate, &out, a.format).map_err(|e| format!("{}: {e}", a.out.display()))?;
    println!("{} ({:.1} s)", a.out.display(), out.len() as f64 / 2.0 / a.rate as f64);
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
