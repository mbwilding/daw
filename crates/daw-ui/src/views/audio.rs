//! The audio device dialog.

use crate::app::State;
use crate::kit::{self, label};
use crate::theme::*;
use daw_core::{AudioSettings, Ports, Settings};
use daw_engine::{DeviceInfo, HostDevices, OutputDevice};
use rune_ui::{El, PopupMenu, TextEdit, col, row, text, text_input};

pub struct AudioDialog {
    pub hosts: Vec<HostDevices>,
    pub draft: AudioSettings,
    /// The running device's channels: how many to offer and their names.
    pub channels: Option<Channels>,
}

pub struct Channels {
    device: String,
    out_key: String,
    in_key: Option<String>,
    out_total: usize,
    in_total: usize,
    out_first: u16,
    in_first: u16,
    out_count: Option<u16>,
    in_count: Option<u16>,
    outs: Vec<TextEdit>,
    ins: Vec<TextEdit>,
    naming: bool,
}

impl Channels {
    fn new(settings: &Settings, info: &DeviceInfo) -> Channels {
        let out_key = crate::ports::out_key(info);
        let in_key = crate::ports::in_key(info);
        let none = Ports::default();
        let outs = settings.output_ports.get(&out_key).unwrap_or(&none);
        let ins = in_key.as_ref().and_then(|k| settings.input_ports.get(k)).unwrap_or(&none);
        let out_total = info.channels as usize;
        let in_total = info.input.as_ref().map_or(0, |i| i.channels as usize);
        let edits = |p: &Ports, n: usize| (0..n).map(|k| TextEdit::new(p.names.get(k).cloned().unwrap_or_default())).collect();
        Channels { device: info.name.clone(), out_first: outs.first, in_first: ins.first, out_count: outs.count, in_count: ins.count, outs: edits(outs, out_total), ins: edits(ins, in_total), out_key, in_key, out_total, in_total, naming: false }
    }

    /// Keep the counts and names in `settings`.
    pub fn apply(&self, settings: &mut Settings) -> bool {
        fn put(map: &mut std::collections::BTreeMap<String, Ports>, key: &str, first: u16, count: Option<u16>, edits: &[TextEdit]) -> bool {
            let mut names: Vec<String> = edits.iter().map(|e| e.text.trim().to_string()).collect();
            while names.last().is_some_and(String::is_empty) {
                names.pop();
            }
            let ports = Ports { first, count, names };
            let old = map.get(key).cloned().unwrap_or_default();
            let changed = (first, count) != (old.first, old.count);
            if ports == Ports::default() {
                map.remove(key);
            } else {
                map.insert(key.to_string(), ports);
            }
            changed
        }
        let mut changed = put(&mut settings.output_ports, &self.out_key, self.out_first, self.out_count, &self.outs);
        if let Some(k) = &self.in_key {
            changed |= put(&mut settings.input_ports, k, self.in_first, self.in_count, &self.ins);
        }
        changed
    }
}

impl State {
    /// Channel `k`'s name field in the audio dialog, inputs or outputs.
    pub fn channel_edit(&mut self, input: bool, k: usize) -> &mut TextEdit {
        let here = self.audio_dialog.as_ref().and_then(|d| d.channels.as_ref()).is_some_and(|c| k < if input { c.ins.len() } else { c.outs.len() });
        if !here {
            return &mut self.spare_edit;
        }
        let c = self.audio_dialog.as_mut().and_then(|d| d.channels.as_mut()).expect("checked above");
        if input { &mut c.ins[k] } else { &mut c.outs[k] }
    }
}

const BUFFERS: [u32; 7] = [32, 64, 128, 256, 512, 1024, 2048];

impl AudioDialog {
    pub fn new(settings: &Settings, running: Option<&DeviceInfo>) -> Self {
        let channels = running.filter(|i| i.error.is_none()).map(|i| Channels::new(settings, i));
        Self { hosts: daw_engine::devices(), draft: settings.audio.clone(), channels }
    }

    /// The running device now asks for `frames` per callback. A device that fixes its buffer
    /// changes it in its own settings, so take that size without asking every driver again.
    pub fn running_buffer(&mut self, info: &DeviceInfo, frames: u32) {
        let device = self.hosts.iter_mut().filter(|h| h.id == info.host).flat_map(|h| &mut h.devices).find(|d| d.name == info.name);
        if let Some(d) = device
            && let Some((lo, hi)) = d.buffer.as_mut()
            && lo == hi
        {
            (*lo, *hi) = (frames, frames);
        }
    }

    fn host(&self) -> Option<&HostDevices> {
        match &self.draft.host {
            Some(id) => self.hosts.iter().find(|h| &h.id == id),
            None => self.hosts.iter().find(|h| h.default),
        }
    }

    fn asio(&self) -> bool {
        self.host().is_some_and(|h| h.id.eq_ignore_ascii_case("ASIO"))
    }

    fn choose_host(&mut self, id: &str) {
        self.draft.host = (id != DEFAULT).then(|| id.to_string());
        self.draft.device = None;
        if self.draft.input.as_deref() != Some("") { self.draft.input = None; }
    }

    fn choose_device(&mut self, id: &str) {
        self.draft.device = (id != DEFAULT).then(|| id.to_string());
        if self.asio() && self.draft.input.as_deref() != Some("") {
            self.draft.input.clone_from(&self.draft.device);
        }
    }

    fn choose_input(&mut self, id: &str) {
        self.draft.input = match id {
            OFF => Some(String::new()),
            DEFAULT if self.asio() => self.draft.device.clone(),
            DEFAULT => None,
            _ => Some(id.to_string()),
        };
    }

    fn input_key(&self) -> &str {
        match self.draft.input.as_deref() {
            Some("") => OFF,
            Some(id) if !self.asio() => id,
            _ => DEFAULT,
        }
    }

    fn device(&self) -> Option<&OutputDevice> {
        let host = self.host()?;
        match &self.draft.device {
            Some(id) => host.devices.iter().find(|d| &d.id == id),
            None => host.devices.iter().find(|d| d.default),
        }
    }
}

type Options = fn(&State, &AudioDialog) -> Vec<(String, String)>;

/// A dropdown of `count` choices, or just the value when there's nothing else to pick.
fn picker(key: &str, value: &str, count: usize, current: String, options: Options, pick: fn(&mut AudioDialog, &str)) -> El {
    if count < 2 {
        return row().key(key).w(280.0).h(32.0).px(10.0).center_y().radius(8.0).border(1.0, fg(0.06)).label(value).child(text(value).font(BODY).color(TEXT_2()).truncate());
    }
    kit::picker(
        key,
        value,
        280.0,
        move |s: &State| PopupMenu::picker(s.audio_dialog.as_ref().map_or(Vec::new(), |d| options(s, d)), &current),
        move |s: &mut State, id| {
            if let Some(d) = s.audio_dialog.as_mut() {
                pick(d, id);
            }
        },
    )
}

fn hosts(_: &State, d: &AudioDialog) -> Vec<(String, String)> {
    std::iter::once((DEFAULT.to_string(), "System default".to_string())).chain(d.hosts.iter().map(|h| (h.id.clone(), h.id.clone()))).collect()
}

fn devices(_: &State, d: &AudioDialog) -> Vec<(String, String)> {
    std::iter::once((DEFAULT.to_string(), "System default".to_string())).chain(d.host().into_iter().flat_map(|h| &h.devices).map(|x| (x.id.clone(), x.name.clone()))).collect()
}

const OFF: &str = "off";

fn input_devices(_: &State, d: &AudioDialog) -> Vec<(String, String)> {
    let default = if d.asio() { "Same ASIO device as output" } else { "System default" };
    let mut choices = vec![(DEFAULT.to_string(), default.to_string()), (OFF.to_string(), "Off".into())];
    if let Some(host) = d.host().filter(|_| !d.asio()) {
        choices.extend(host.inputs.iter().map(|x| (x.id.clone(), x.name.clone())));
    }
    choices
}

fn rates(_: &State, d: &AudioDialog) -> Vec<(String, String)> {
    std::iter::once((DEFAULT.to_string(), "Device default".to_string())).chain(d.device().into_iter().flat_map(|x| &x.rates).map(|&r| (r.to_string(), super::render::khz(r)))).collect()
}

/// The sample rate the buffer's length in time is worked out at.
fn rate(s: &State, d: &AudioDialog) -> u32 {
    d.draft.sample_rate.or_else(|| s.engine.as_ref().map(|e| e.info().sample_rate)).unwrap_or(48_000)
}

fn buffer_range(d: &AudioDialog) -> (u32, u32) {
    d.device().and_then(|x| x.buffer).unwrap_or((0, u32::MAX))
}

/// A buffer size and how long it lasts at `rate`.
fn buffer_text(frames: u32, rate: u32) -> String {
    format!("{frames} samples · {:.1} ms", frames as f32 / rate as f32 * 1000.0)
}

fn buffers(s: &State, d: &AudioDialog) -> Vec<(String, String)> {
    let (lo, hi) = buffer_range(d);
    let rate = rate(s, d);
    buffer_sizes(lo, hi).into_iter().map(|b| (b.to_string(), buffer_text(b, rate))).collect()
}

const AHEADS: [Option<u32>; 5] = [None, Some(0), Some(50), Some(100), Some(200)];

fn ahead_label(ms: Option<u32>) -> String {
    match ms {
        None => "Auto (heavy mixes)".to_string(),
        Some(0) => "Off".to_string(),
        Some(n) => format!("{n} ms"),
    }
}

fn ahead_key(ms: Option<u32>) -> String {
    ms.map_or_else(|| "auto".into(), |n| n.to_string())
}

/// The buffer sizes to offer within the device's range: the usual powers of two, or the
/// range's ends when none of them fit.
fn buffer_sizes(lo: u32, hi: u32) -> Vec<u32> {
    let sizes: Vec<u32> = BUFFERS.into_iter().filter(|b| (lo..=hi).contains(b)).collect();
    match sizes.is_empty() {
        true if lo == hi => vec![lo],
        true => vec![lo, hi],
        false => sizes,
    }
}

/// How many channels to offer, all of them or the first few.
fn count_picker(key: &str, total: usize, count: Option<u16>, input: bool, pick: fn(&mut AudioDialog, &str)) -> El {
    let shown = count.map_or(format!("All ({total})"), |c| (c as usize).min(total).to_string());
    let options: Options = if input { |_, d| counts(d.channels.as_ref().map_or(0, |c| c.in_total.saturating_sub(c.in_first as usize))) } else { |_, d| counts(d.channels.as_ref().map_or(0, |c| c.out_total.saturating_sub(c.out_first as usize))) };
    picker(key, &shown, total, count.map_or("all".into(), |c| c.to_string()), options, pick)
}

fn counts(total: usize) -> Vec<(String, String)> {
    std::iter::once(("all".to_string(), format!("All ({total})"))).chain((1..total).map(|n| (n.to_string(), n.to_string()))).collect()
}

/// The running device's channels: how many to offer, and a name for each.
fn channels(c: &Channels) -> El {
    let available_in = c.in_total.saturating_sub(c.in_first as usize);
    let available_out = c.out_total.saturating_sub(c.out_first as usize);
    let names = |input: bool, n: usize| {
        let first = usize::from(if input { c.in_first } else { c.out_first });
        (first..first+n).map(move |k| {
            let edit = if input { &c.ins[k] } else { &c.outs[k] };
            let (prefix, kind) = if input { ("In", "input") } else { ("Out", "output") };
            row()
                .gap(10.0)
                .center_y()
                .child(text(format!("{prefix} {}", k + 1)).font(SMALL).color(DIM()).w(56.0))
                .child(
                    text_input(edit, BODY)
                        .key(format!("audio-name-{kind}-{k}"))
                        .single_line()
                        .grow(1.0)
                        .min_w(0.0)
                        .px(8.0)
                        .py(4.0)
                        .radius(6.0)
                        .fill(WELL())
                        .border(1.0, fg(0.1))
                        .color(TEXT())
                        .placeholder("No name", GHOST())
                        .label(format!("Name of {kind} {}", k + 1))
                        .on_edit(move |s: &mut State| s.channel_edit(input, k)),
                )
        })
    };
    let (ins, outs) = (c.in_count.map_or(available_in, |n| (n as usize).min(available_in)), c.out_count.map_or(available_out, |n| (n as usize).min(available_out)));
    let toggle = kit::text_button("audio-naming", if c.naming { "Done naming" } else { "Name channels" }, None).on_press(|s: &mut State| {
        if let Some(c) = s.audio_dialog.as_mut().and_then(|d| d.channels.as_mut()) {
            c.naming = !c.naming;
        }
    });
    let mut out = col()
        .gap(10.0)
        .child(row().justify_between().center_y().child(label(&format!("Channels of {}", c.device))).child(toggle))
        .children((c.in_total > 0).then(|| col().gap(6.0).child(field("First input", picker("audio-in-first", &(u32::from(c.in_first)+1).to_string(), c.in_total, c.in_first.to_string(),
            |_, d| (0..d.channels.as_ref().map_or(0, |c| c.in_total)).map(|i| (i.to_string(), (i+1).to_string())).collect(),
            |d, id| if let Some(c) = &mut d.channels { c.in_first = id.parse().unwrap_or(0); }
        ))).child(field("Inputs", count_picker("audio-in-count", available_in, c.in_count, true, |d, id| {
            if let Some(c) = d.channels.as_mut() {
                c.in_count = id.parse().ok();
            }
        })))))
        .child(col().gap(6.0).child(field("First output", picker("audio-out-first", &(u32::from(c.out_first)+1).to_string(), c.out_total, c.out_first.to_string(),
            |_, d| (0..d.channels.as_ref().map_or(0, |c| c.out_total)).map(|i| (i.to_string(), (i+1).to_string())).collect(),
            |d, id| if let Some(c) = &mut d.channels { c.out_first = id.parse().unwrap_or(0); }
        ))).child(field("Outputs", count_picker("audio-out-count", available_out, c.out_count, false, |d, id| {
            if let Some(c) = d.channels.as_mut() {
                c.out_count = id.parse().ok();
            }
        }))));
    if c.naming {
        out = out.child(
            crate::kit::scroll_bar(col()
                .key("audio-names")
                .max_h(240.0)
                .gap(6.0)
                .scroll(rune_ui::ScrollSpec::default())
                .children((ins > 0).then(|| kit::caption("Inputs")))
                .children(names(true, ins))
                .child(kit::caption("Outputs"))
                .children(names(false, outs))),
        );
    }
    out
}

fn field(name: &str, control: El) -> El {
    kit::field::labeled(name, 16.0, control)
}

const DEFAULT: &str = "default";

pub fn view(s: &State, d: &AudioDialog) -> El {
    let host = d.host();
    let device = d.device();
    let rate = rate(s, d);
    let (lo, hi) = buffer_range(d);

    let host_name = d.draft.host.clone().unwrap_or_else(|| format!("System default ({})", host.map_or("none", |h| h.id.as_str())));
    let device_name = match &d.draft.device {
        Some(_) => device.map_or("Not connected".to_string(), |x| x.name.clone()),
        None => format!("System default ({})", device.map_or("none", |x| x.name.as_str())),
    };
    let rate_name = d.draft.sample_rate.map_or("Device default".to_string(), super::render::khz);
    let buffer = d.draft.buffer.unwrap_or(256).clamp(lo, hi);
    let asio = d.asio();
    let inputs = input_devices(s, d);
    let input = inputs.iter().find(|(id, _)| id == d.input_key()).map_or("Not connected", |(_, name)| name.as_str());
    let input_status = s.engine.as_ref().and_then(|e| {
        if let Some(i) = &e.info().input {
            Some(format!("Active input · {} ({} channels){}", i.name, i.channels, i.note.as_ref().map_or(String::new(), |n| format!(" · {n}"))))
        } else {
            e.info().input_error.as_ref().map(|error| format!("Input · {error}"))
        }
    });
    let panel = asio && s.engine.as_ref().is_some_and(|e| e.has_driver_panel());
    let fixed = (lo == hi).then(|| match (asio, panel) {
        (true, true) => format!("The driver sets the buffer size, {buffer} samples now. Change it in its settings."),
        (true, false) => format!("The driver sets the buffer size, {buffer} samples now. Apply, then change it in its settings."),
        _ => format!("This device sets its own buffer size of {buffer} samples."),
    });
    let buffer_name = buffer_text(buffer, rate);
    let ahead = d.draft.ahead_ms;

    let running = match s.engine.as_ref() {
        Some(e) if e.info().error.is_none() => format!("Running: {} on {}", e.info().name, e.info().host),
        Some(e) => format!("Not running: {}", e.info().error.clone().unwrap_or_default()),
        None => "Audio is off".into(),
    };
    let note = s.engine.as_ref().and_then(|e| e.info().note.clone());

    let card = kit::dialog::<State>("audio-dialog", "Audio device", 480.0, 20.0)
        .gap(14.0)
        .child(text("Audio device").font(TITLE).color(TEXT()))
        .child(crate::kit::scroll_bar(col().key("audio-options").w_full().gap(14.0)
        .max_h((s.lives.work_h.get() - 104.0).clamp(170.0, 1000.0)).scroll(rune_ui::ScrollSpec::default())
        .child(label("Devices"))
        .child(field("Audio system", picker("audio-host", &host_name, d.hosts.len() + 1, d.draft.host.clone().unwrap_or(DEFAULT.into()), hosts, AudioDialog::choose_host)))
        .child(field("Device", picker("audio-device", &device_name, host.map_or(0, |h| h.devices.len()) + 1, d.draft.device.clone().unwrap_or(DEFAULT.into()), devices, AudioDialog::choose_device)))
        .child(field("Input device", picker("audio-input", input, inputs.len(), d.input_key().to_string(), input_devices, AudioDialog::choose_input)))
        .children(input_status.map(|value| text(value).font(SMALL).color(DIM()).wrap().max_w(440.0)))
        .child(field("Sample rate", picker("audio-rate", &rate_name, device.map_or(0, |x| x.rates.len()) + 1, d.draft.sample_rate.map_or(DEFAULT.into(), |r| r.to_string()), rates, |d, id| d.draft.sample_rate = id.parse().ok())))
        .child(field("Buffer size", picker("audio-buffer", &buffer_name, buffer_sizes(lo, hi).len(), buffer.to_string(), buffers, |d, id| d.draft.buffer = id.parse().ok())))
        .child(field("Work ahead", picker("audio-ahead", &ahead_label(ahead), AHEADS.len(), ahead_key(ahead), |_, _| AHEADS.into_iter().map(|ms| (ahead_key(ms), ahead_label(ms))).collect(), |d, id| d.draft.ahead_ms = id.parse().ok())))
        .children(d.channels.as_ref().map(channels))
        .child(text(running).font(SMALL).color(DIM()))
        .children(note.map(|n| text(format!("Note: {n}")).font(SMALL).color(AMBER_TEXT())))
        .children(fixed.map(|f| text(f).font(SMALL).color(DIM()).wrap().max_w(440.0)))
        .children(panel.then(|| row().child(kit::text_button("audio-driver-panel", "Driver settings", None).on_press(|s: &mut State| s.open_driver_panel()))))
        .child(text("Smaller buffers lower latency but need more CPU headroom. Work ahead buffers playback and dry audio recording. Monitoring or recording through effects uses direct processing. Buffered controls can take longer to be heard. Changing the sample rate reloads audio files.").font(SMALL).color(GHOST()).wrap().max_w(440.0))))
        .child(kit::dialog_actions([kit::text_button("audio-test", "Test active output", None).on_press(test_output), kit::cancel("audio-cancel", close), kit::text_button("audio-apply", "Apply", Some(CYAN())).on_press(|s: &mut State| s.apply_audio())]));
    kit::scrim("audio-scrim", card, close)
}

fn close(s: &mut State) {
    s.audio_dialog = None;
}

fn output_test_clip() -> daw_media::Clip {
    const RATE: usize = 48000;
    let burst = |start: usize| {
        let mut samples = vec![0.0; RATE];
        for (i, sample) in samples[start..start + 16800].iter_mut().enumerate() {
            let fade = i.min(16799 - i).min(960) as f32 / 960.0;
            *sample = 0.03 * fade * (std::f32::consts::TAU * 440.0 * i as f32 / RATE as f32).sin();
        }
        samples
    };
    daw_media::Clip::from_planes("Output test", RATE as u32, [burst(0), burst(RATE / 2)])
}

fn test_output(s: &mut State) {
    if s.playing || s.is_recording() {
        s.notice = Some("Stop transport before testing the output".into());
    } else if let Some(e) = &mut s.engine {
        e.preview(Some(std::sync::Arc::new(output_test_clip())));
        s.notice = Some("Active output • left then right. Apply changes before testing a new device.".into());
    } else {
        s.notice = Some("Apply a working device before testing".into());
    }
}

#[cfg(test)]
mod tests {
    use super::buffer_sizes;

    #[test]
    fn asio_tracks_the_duplex_device_and_other_hosts_keep_separate_inputs() {
        use super::*;
        let host = |id: &str| HostDevices { id: id.into(), default: false, devices: vec![], inputs: vec![] };
        let mut dialog = AudioDialog { hosts: vec![host("ASIO"), host("WASAPI")], draft: AudioSettings::default(), channels: None };
        dialog.choose_host("WASAPI");
        dialog.choose_input("usb-mic");
        dialog.choose_device("speakers");
        assert_eq!(dialog.input_key(), "usb-mic");
        dialog.choose_host("ASIO");
        for id in ["asio:Yamaha Steinberg USB ASIO", "asio:UR22C"] {
            dialog.choose_device(id);
            assert_eq!(dialog.draft.input.as_deref(), Some(id));
            assert_eq!(dialog.input_key(), DEFAULT);
        }
        dialog.choose_input(OFF);
        dialog.choose_device("asio:UR22");
        assert_eq!(dialog.input_key(), OFF);
        dialog.choose_input(DEFAULT);
        assert_eq!(dialog.draft.input.as_deref(), Some("asio:UR22"));
        dialog.choose_host("WASAPI");
        assert_eq!(dialog.draft.input, None);
    }

    #[test]
    fn test_tone_is_quiet_and_separated() {
        let clip = super::output_test_clip();
        let mut peak = [0.0f32; 2];
        for i in 0..48000 {
            let frame = clip.frame(i).unwrap();
            let ch = i / 24000;
            assert_eq!(frame[1-ch], 0.0);
            peak[ch] = peak[ch].max(frame[ch].abs());
        }
        assert!(peak.iter().all(|v| (0.029..=0.03).contains(v)));
    }

    #[test]
    fn channel_names_and_counts_are_kept_for_the_device_and_name_its_ports() {
        let info = daw_engine::DeviceInfo { host: "ASIO".into(), name: "Fireface".into(), sample_rate: 48_000, channels: 6, error: None, note: None, input: Some(daw_engine::InputInfo { name: "Fireface".into(), channels: 4, note: None }), input_error: None };
        let mut settings = daw_core::Settings::default();
        let mut c = super::Channels::new(&settings, &info);
        c.outs[2].text = "Mon L".into();
        c.outs[3].text = "Mon R".into();
        c.ins[0].text = " Vocal ".into();
        c.in_first = 1;
        c.in_count = Some(2);
        c.apply(&mut settings);
        let outs = &settings.output_ports["ASIO/Fireface"];
        assert_eq!((outs.count, outs.names.len(), outs.name(2)), (None, 4, Some("Mon L")));
        let ins = &settings.input_ports["ASIO/Fireface"];
        assert_eq!(ins.range(4), 1..3);
        assert_eq!((ins.count, ins.names.clone()), (Some(2), vec!["Vocal".to_string()]));
        let again = super::Channels::new(&settings, &info);
        assert_eq!((again.outs[3].text.as_str(), again.in_count), ("Mon R", Some(2)));
        for e in c.outs.iter_mut().chain(c.ins.iter_mut()) {
            e.text.clear();
        }
        c.in_first = 0;
        c.in_count = None;
        c.apply(&mut settings);
        assert!(settings.output_ports.is_empty() && settings.input_ports.is_empty(), "nothing set leaves nothing behind");
    }

    #[test]
    fn channel_setup_keeps_apply_visible_on_small_displays() {
        let info = daw_engine::DeviceInfo { host: "ASIO".into(), name: "Test".into(), sample_rate: 48_000, channels: 8, error: None, note: None, input: Some(daw_engine::InputInfo { name: "Test".into(), channels: 8, note: None }), input_error: None };
        let mut s = crate::app::State::new();
        let mut channels = super::Channels::new(&s.settings, &info);
        channels.naming = true;
        s.audio_dialog = Some(super::AudioDialog { hosts: Vec::new(), draft: s.settings.audio.clone(), channels: Some(channels) });
        let mut rt = rune_ui::Runtime::new(s, crate::app::view, (900.0, 600.0), rune_ui::Env::new(true, 1.0));
        for i in 0..3 { rt.frame(i as f64); }
        let [_, y, _, h] = crate::cursor::rect(&rt, "audio-apply");
        assert!(y > 0.0 && y + h <= 600.0, "Apply at {y} + {h}");
    }

    #[test]
    fn tab_walks_the_dialog_and_escape_closes_it() {
        use rune_ui::{Key, KeyEvent, Mods};
        let info = daw_engine::DeviceInfo { host: "ASIO".into(), name: "Fireface".into(), sample_rate: 48_000, channels: 2, error: None, note: None, input: Some(daw_engine::InputInfo { name: "Fireface".into(), channels: 2, note: None }), input_error: None };
        let mut s = crate::app::State::new();
        let mut channels = super::Channels::new(&s.settings, &info);
        channels.naming = true;
        s.audio_dialog = Some(super::AudioDialog { hosts: Vec::new(), draft: s.settings.audio.clone(), channels: Some(channels) });
        let tab = KeyEvent { key: Key::Tab, mods: Mods::default() };
        assert!(!crate::app::on_key_capture(&mut s, &tab, &mut rune_ui::Tx::default()), "Tab reaches the dialog");

        let mut rt = crate::cursor::window(s);
        let r = crate::cursor::rect(&rt, "audio-name-input-0");
        rt.pointer_down(r[0] + 10.0, r[1] + r[3] / 2.0);
        rt.pointer_up(r[0] + 10.0, r[1] + r[3] / 2.0);
        rt.frame(0.1);
        let press = |rt: &mut rune_ui::Runtime<crate::app::State>, ev: KeyEvent, t: f64| {
            rt.key(ev);
            rt.frame(t);
            rt.presented_focus_key().map(str::to_string)
        };
        assert_eq!(press(&mut rt, tab.clone(), 0.2).as_deref(), Some("audio-name-input-1"));
        assert_eq!(press(&mut rt, tab.clone(), 0.3).as_deref(), Some("audio-name-output-0"));
        assert_eq!(press(&mut rt, KeyEvent { key: Key::Tab, mods: Mods { shift: true, ..Mods::default() } }, 0.4).as_deref(), Some("audio-name-input-1"));
        let mut seen = Vec::new();
        for k in 0..40 {
            seen.push(press(&mut rt, tab.clone(), 0.5 + k as f64 * 0.01));
        }
        let names: Vec<String> = rt.elements().into_iter().filter_map(|e| e.key).collect();
        assert!(seen.iter().flatten().all(|k| k.starts_with("audio-")), "Tab stays in the dialog: {seen:?}");
        assert!(["audio-apply", "audio-in-count", "audio-out-count"].iter().all(|k| seen.iter().flatten().any(|s| s == k)), "{seen:?}");
        assert!(names.iter().any(|k| k == "audio-dialog"));

        press(&mut rt, KeyEvent { key: Key::Escape, mods: Mods::default() }, 1.0);
        rt.frame(1.5);
        let mut open = true;
        rt.update(|s, _| open = s.audio_dialog.is_some());
        assert!(!open, "Escape closes it");
    }

    #[test]
    fn a_device_that_fixes_its_buffer_still_offers_that_size() {
        assert_eq!(buffer_sizes(80, 80), vec![80]);
        assert_eq!(buffer_sizes(100, 120), vec![100, 120]);
        assert_eq!(buffer_sizes(64, 512), vec![64, 128, 256, 512]);
        assert_eq!(buffer_sizes(0, u32::MAX).len(), 7);
    }
}
