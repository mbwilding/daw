//! Scan workers stream checkpoints to let a shell resume after a faulty member.
//! No deadline stops a scan. Skip and Cancel are checked even during vendor calls.
use super::{PluginFormat, PluginInfo, SKIPPED, SUBCOMMAND, ScanControl, daw_host, isolated, wait_for_scan};
use daw_host::worker::{self, members::{self, Event, Member}};
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::Stdio;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

const WARNING: Duration = Duration::from_secs(12);

pub(crate) struct Detail {
    pub index: Option<usize>,
    pub label: String,
    pub fraction: Option<f32>,
    pub slow: bool,
}

enum Frame {
    Event(Event),
    Result(String),
}

fn read_frames(stream: impl Read, tx: mpsc::Sender<Frame>) {
    let mut reader = BufReader::new(stream);
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        if !matches!(reader.read_until(0x1f, &mut bytes), Ok(n) if n > 0) { break; }
        let text = String::from_utf8_lossy(&bytes);
        if text.contains(worker::BEGIN) && text.ends_with(worker::END) {
            let _ = tx.send(Frame::Result(worker::payload(&bytes)));
            break;
        }
        // Drivers can print ordinary resource warnings between messages.
        if let Some((_, body)) = text.rsplit_once(members::PREFIX)
            && let Some(body) = body.strip_suffix(worker::END)
            && let Ok(event) = serde_yaml_ng::from_str(body)
            && tx.send(Frame::Event(event)).is_err()
        { break; }
    }
    drop(tx);
    // A vendor helper can inherit the pipe. Never delay the final result for it.
    let _ = std::io::copy(&mut reader, &mut std::io::sink());
}

#[derive(Default)]
struct Shell {
    active: Option<Member>,
    last: Option<Member>,
    seen: std::collections::HashSet<String>,
    found: Vec<PluginInfo>,
    failures: Vec<String>,
    excluded: Vec<usize>,
    response: Option<String>,
}

impl Shell {
    fn fail(&mut self, reason: &str) -> bool {
        let Some(member) = self.active.take() else { return false };
        if self.excluded.contains(&member.index) { return false; }
        self.excluded.push(member.index);
        self.failures.push(format!("{} (#{}): {reason}", member.name, member.number));
        true
    }

    fn remember(&mut self, info: PluginInfo) {
        if self.seen.insert(info.id.clone()) { self.found.push(info); }
    }

    fn apply(&mut self, frame: Frame) {
        match frame {
            Frame::Event(Event::Checking(member)) => self.active = Some(member),
            Frame::Event(Event::Found(info)) => {
                self.last = self.active.take();
                self.remember(info);
            }
            Frame::Event(Event::Failed(reason)) => { self.fail(&reason); }
            Frame::Event(Event::Idle) => self.active = None,
            Frame::Result(body) => {
                self.active = None;
                self.response = Some(body);
            }
        }
    }

    fn interrupted(&self, control: &ScanControl, number: usize, path: &Path) -> bool {
        control.interrupted(number, path) || self.active.as_ref().is_some_and(|m| {
            *control.member.lock().unwrap() == Some((number, m.index))
        })
    }

    fn detail(&self, elapsed: Duration) -> Option<Detail> {
        let slow = elapsed >= WARNING;
        if let Some(m) = self.active.as_ref().or(self.last.as_ref()) {
            let count = if m.total > 0 { format!("{}/{}", m.number, m.total) } else { m.number.to_string() };
            Some(Detail {
                index: self.active.as_ref().map(|m| m.index), label: format!("{count} · {}", m.name),
                fraction: (m.total > 0).then(|| m.number.saturating_sub(usize::from(self.active.is_some())) as f32 / m.total as f32), slow,
            })
        } else if let Some(last) = self.found.last() {
            Some(Detail { index: None, label: format!("{} found · {}", self.found.len(), last.name), fraction: None, slow })
        } else if slow {
            Some(Detail { index: None, label: String::new(), fraction: None, slow })
        } else { None }
    }
}

// Only after a failed process has exited. Its final checkpoint can still be
// in the pipe or waiting for the reader thread to run. A vendor helper may have
// inherited stdout, so EOF is not guaranteed. This never stops a live worker.
fn drain_failed_exit(shell: &mut Shell, rx: &mpsc::Receiver<Frame>) {
    while let Ok(frame) = rx.recv_timeout(Duration::from_millis(200)) {
        shell.apply(frame);
    }
}

fn run(shell: &mut Shell, cmd: &mut std::process::Command, format: PluginFormat, path: &Path,
       number: usize, control: &ScanControl, report: &mut impl FnMut(Option<Detail>)) -> daw_host::Result<Vec<PluginInfo>> {
    let fail = |msg: &str| daw_host::Error(msg.to_string());
    let mut child = worker::Worker::spawn(cmd, format, path).map_err(|e| fail(&e.to_string()))?;
    let out = child.take_stdout().expect("piped stdout");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || read_frames(out, tx));
    let mut changed = Instant::now();
    let mut warned = false;
    let mut tick = || {
        let mut dirty = false;
        for frame in rx.try_iter() {
            shell.apply(frame);
            dirty = true;
        }
        if dirty {
            changed = Instant::now();
            warned = false;
            report(shell.detail(Duration::ZERO));
        } else if !warned && changed.elapsed() >= WARNING {
            warned = true;
            report(shell.detail(changed.elapsed()));
        }
        shell.interrupted(control, number, path)
    };
    let status = wait_for_scan(&mut child, &mut tick)?;
    let _ = tick();
    if !status.success() {
        drain_failed_exit(shell, &rx);
        if let Some(body) = shell.response.take() && status.code() == Some(2) {
            return Err(fail(body.trim()));
        }
    } else {
        while shell.response.is_none() {
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(frame) => shell.apply(frame),
                Err(RecvTimeoutError::Timeout) if !control.interrupted(number, path) => continue,
                Err(RecvTimeoutError::Timeout) => return Err(fail(SKIPPED)),
                Err(_) => return Err(fail("Scanner returned no plugin information")),
            }
        }
        let body = shell.response.take().unwrap();
        return serde_yaml_ng::from_str(&body).map_err(|e| fail(&e.to_string()));
    }
    #[cfg(windows)]
    if status.code() == Some(0xc0000005u32 as i32) {
        return Err(fail("access violation while loading (0xC0000005)"));
    }
    Err(fail("crashed while loading"))
}

pub(super) fn probe(format: PluginFormat, path: &Path, number: usize, control: &ScanControl,
                    report: impl FnMut(Option<Detail>), partial: &mut Vec<daw_host::Failed>) -> daw_host::Result<Vec<PluginInfo>> {
    let exe = std::env::current_exe().map_err(|e| daw_host::Error(e.to_string()))?;
    probe_with(format, path, number, control, report, partial, || {
        let mut cmd = isolated(exe.clone());
        cmd.arg(SUBCOMMAND).arg("--watch-parent").arg(super::format_name(format)).arg(path);
        cmd
    })
}

fn probe_with(format: PluginFormat, path: &Path, number: usize, control: &ScanControl,
              mut report: impl FnMut(Option<Detail>), partial: &mut Vec<daw_host::Failed>,
              command: impl Fn() -> std::process::Command) -> daw_host::Result<Vec<PluginInfo>> {
    let mut shell = Shell::default();
    loop {
        if control.interrupted(number, path) { return Err(daw_host::Error(SKIPPED.into())); }
        let mut cmd = command();
        cmd.stdout(Stdio::piped()).stderr(Stdio::null());
        // The Line 6 compatibility launcher accepts only unmodified environments.
        if !shell.excluded.is_empty() {
            cmd.env(members::EXCLUDE, shell.excluded.iter().map(usize::to_string).collect::<Vec<_>>().join(","));
        }
        match run(&mut shell, &mut cmd, format, path, number, control, &mut report) {
            Ok(found) => {
                // Retain all completed checkpoints across restarts. A later
                // attempt may fault on a member that previously succeeded.
                for info in found { shell.remember(info); }
                break;
            }
            Err(e) if !control.interrupted(number, path) && shell.fail(&e.0) => {
                // Restart only after identifying a new bad member. Never retry
                // a fault in the library loader, iterator, or shutdown.
                shell.last = None;
                report(None);
            }
            Err(e) if !shell.found.is_empty() => {
                shell.failures.push(e.0);
                break;
            }
            Err(e) => return Err(e),
        }
    }
    if !shell.failures.is_empty() {
        partial.push(daw_host::Failed { format, path: path.to_owned(), reason: shell.failures.join("\n"), partial: !shell.found.is_empty() });
    }
    Ok(shell.found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::ScanProgress;

    fn member() -> Member {
        Member { index: 443, number: 222, total: 725, name: "Electric Grand".into() }
    }

    #[test]
    fn long_wait_warns_without_interruption_and_skip_targets_only_the_current_member() {
        let mut shell = Shell::default();
        let file = "WaveShell1-VST3 17.2_x64.vst3";
        let control = ScanControl::default();
        let path = Path::new(file);
        assert!(shell.detail(Duration::from_secs(3600)).unwrap().slow);
        assert!(!shell.interrupted(&control, 2, path));
        shell.apply(Frame::Event(Event::Checking(member())));
        let detail = shell.detail(Duration::from_secs(3600)).unwrap();
        assert!(detail.slow);
        let scan = ScanProgress { completed: 1, total: 5, skippable: true, file: file.into(), member: Some(detail) };
        assert_eq!(scan.label(), "Waves 222/725 · Electric Grand");
        assert!(!shell.interrupted(&control, 2, path));
        control.skip_member(2, 443);
        assert!(!shell.interrupted(&control, 3, path));
        assert!(shell.interrupted(&control, 2, path));
        assert!(shell.fail(SKIPPED));
        assert!(!shell.interrupted(&control, 2, path));
        control.skip_waves();
        assert!(shell.interrupted(&control, 3, path));
    }

    #[test]
    fn checkpoint_survives_a_truncated_response_and_vendor_noise() {
        let (tx, rx) = mpsc::channel();
        let msg = Event::Checking(member());
        let wire = format!("Resource warning\n{}{}{}{}", members::PREFIX, serde_yaml_ng::to_string(&msg).unwrap(), worker::END, worker::BEGIN);
        read_frames(wire.as_bytes(), tx);
        let mut shell = Shell::default();
        for frame in rx { shell.apply(frame); }
        assert!(shell.fail("crashed"));
        assert_eq!(shell.excluded, [443]);
    }

    #[test]
    fn late_failure_checkpoint_preserves_a_previous_healthy_sibling() {
        let (tx, rx) = mpsc::channel();
        let mut shell = Shell::default();
        let healthy = PluginInfo {
            format: PluginFormat::Vst3, path: "WaveShell.vst3".into(), name: "Healthy".into(),
            id: "good".into(), version: String::new(), vendor: String::new(), instrument: false,
        };
        shell.apply(Frame::Event(Event::Found(healthy.clone())));
        let reader = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(10));
            tx.send(Frame::Event(Event::Checking(member()))).unwrap();
        });
        drain_failed_exit(&mut shell, &rx);
        reader.join().unwrap();
        assert!(shell.fail("crashed"));
        shell.apply(Frame::Event(Event::Checking(member())));
        assert!(!shell.fail("crashed again"), "never restart twice for the same index");
        shell.remember(healthy.clone());
        assert_eq!(shell.found, [healthy]);
    }

    #[test]
    fn scanner_restarts_without_the_crashing_member() {
        let mut healthy = PluginInfo {
            format: PluginFormat::Vst3, path: "WaveShell.vst3".into(), name: "Healthy".into(), id: "good".into(),
            version: String::new(), vendor: String::new(), instrument: false,
        };
        if std::env::var_os("DAW_TEST_SHELL").is_some() {
            use std::io::Write;
            let checkpoint = |event| {
                print!("{}{}{}", members::PREFIX, serde_yaml_ng::to_string(&event).unwrap(), worker::END);
                std::io::stdout().flush().unwrap();
            };
            if std::env::var(members::EXCLUDE).unwrap_or_default().is_empty() {
                checkpoint(Event::Found(healthy));
                checkpoint(Event::Checking(member()));
                std::process::exit(3);
            }
            assert_eq!(std::env::var(members::EXCLUDE).unwrap(), "443");
            let first = healthy.clone();
            healthy.id = "also-good".into();
            let _ = worker::write_scan(Ok(serde_yaml_ng::to_string(&[first, healthy]).unwrap()), true);
            return;
        }
        let mut partial = Vec::new();
        let found = probe_with(PluginFormat::Vst3, &healthy.path, 2, &ScanControl::default(), |_| {}, &mut partial, || {
            let mut cmd = isolated(std::env::current_exe().unwrap());
            cmd.args(["--exact", "plugins::scan::tests::scanner_restarts_without_the_crashing_member", "--nocapture", "--test-threads=1"])
                .env("DAW_TEST_SHELL", "1");
            cmd
        }).unwrap();
        assert_eq!(found.len(), 2);
        assert_eq!(partial.len(), 1);
        assert!(partial[0].partial && partial[0].reason.contains("Electric Grand"));
    }
}
