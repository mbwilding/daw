//! The audio device dialog.

use crate::app::State;
use crate::kit::{self, label};
use crate::theme::*;
use daw_core::{AudioSettings, Ports, Settings};
use daw_engine::{DeviceInfo, HostDevices, OutputDevice};
use rune_ui::{El, PopupMenu, TextEdit, Tx, col, el, row, text, text_input};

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
        Channels { device: info.name.clone(), out_count: outs.count, in_count: ins.count, outs: edits(outs, out_total), ins: edits(ins, in_total), out_key, in_key, out_total, in_total, naming: false }
    }

    /// Keep the counts and names in `settings`.
    pub fn apply(&self, settings: &mut Settings) {
        fn put(map: &mut std::collections::BTreeMap<String, Ports>, key: &str, count: Option<u16>, edits: &[TextEdit]) {
            let mut names: Vec<String> = edits.iter().map(|e| e.text.trim().to_string()).collect();
            while names.last().is_some_and(String::is_empty) {
                names.pop();
            }
            let ports = Ports { count, names };
            if ports == Ports::default() {
                map.remove(key);
            } else {
                map.insert(key.to_string(), ports);
            }
        }
        put(&mut settings.output_ports, &self.out_key, self.out_count, &self.outs);
        if let Some(k) = &self.in_key {
            put(&mut settings.input_ports, k, self.in_count, &self.ins);
        }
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

    fn device(&self) -> Option<&OutputDevice> {
        let host = self.host()?;
        match &self.draft.device {
            Some(id) => host.devices.iter().find(|d| &d.id == id),
            None => host.devices.iter().find(|d| d.default),
        }
    }
}

fn picker(key: &str, value: String, options: Vec<(String, String)>, current: String, pick: fn(&mut AudioDialog, &str)) -> El {
    if options.len() < 2 {
        return row().key(key).w(280.0).h(32.0).px(10.0).center_y().radius(8.0).border(1.0, fg(0.06)).label(value.clone()).child(text(value).font(BODY).color(TEXT_2()).truncate());
    }
    let anchor = key.to_string();
    row()
        .key(key)
        .w(280.0)
        .h(32.0)
        .px(10.0)
        .center_y()
        .justify_between()
        .radius(8.0)
        .fill(fg(0.04))
        .border(1.0, fg(0.1))
        .hover_fill(fg(0.08))
        .role("button")
        .label(value.clone())
        .child(text(value).font(BODY).color(TEXT()).truncate())
        .child(kit::icon::CHEVRON_DOWN.el(12.0, DIM()))
        .on_press_tx(move |_: &mut State, tx: &mut Tx| {
            tx.popup_menu(PopupMenu::picker(options.clone(), &current), anchor.clone(), move |s: &mut State, picked, _| {
                if let (Some(id), Some(d)) = (picked, s.audio_dialog.as_mut()) {
                    pick(d, id);
                }
            });
        })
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
fn count_picker(key: &str, total: usize, count: Option<u16>, pick: fn(&mut AudioDialog, &str)) -> El {
    let shown = count.map_or(format!("All ({total})"), |c| (c as usize).min(total).to_string());
    let options = std::iter::once(("all".to_string(), format!("All ({total})"))).chain((1..total).map(|n| (n.to_string(), n.to_string()))).collect();
    picker(key, shown, options, count.map_or("all".into(), |c| c.to_string()), pick)
}

/// The running device's channels: how many to offer, and a name for each.
fn channels(c: &Channels) -> El {
    let names = |input: bool, n: usize| {
        (0..n).map(move |k| {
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
    let (ins, outs) = (c.in_count.map_or(c.in_total, |n| (n as usize).min(c.in_total)), c.out_count.map_or(c.out_total, |n| (n as usize).min(c.out_total)));
    let toggle = kit::text_button("audio-naming", if c.naming { "Done naming" } else { "Name channels" }, None).on_press(|s: &mut State| {
        if let Some(c) = s.audio_dialog.as_mut().and_then(|d| d.channels.as_mut()) {
            c.naming = !c.naming;
        }
    });
    let mut out = col()
        .gap(10.0)
        .child(row().justify_between().center_y().child(label(&format!("Channels of {}", c.device))).child(toggle))
        .children((c.in_total > 0).then(|| field("Inputs", count_picker("audio-in-count", c.in_total, c.in_count, |d, id| {
            if let Some(c) = d.channels.as_mut() {
                c.in_count = id.parse().ok();
            }
        }))))
        .child(field("Outputs", count_picker("audio-out-count", c.out_total, c.out_count, |d, id| {
            if let Some(c) = d.channels.as_mut() {
                c.out_count = id.parse().ok();
            }
        })));
    if c.naming {
        out = out.child(
            col()
                .key("audio-names")
                .max_h(240.0)
                .gap(6.0)
                .scroll(rune_ui::ScrollSpec::default())
                .children((ins > 0).then(|| kit::caption("Inputs")))
                .children(names(true, ins))
                .child(kit::caption("Outputs"))
                .children(names(false, outs)),
        );
    }
    out
}

fn field(name: &str, control: El) -> El {
    row().w_full().gap(16.0).center_y().justify_between().child(text(name.to_string()).font(BODY).color(TEXT_2())).child(control)
}

const DEFAULT: &str = "default";

pub fn view(s: &State, d: &AudioDialog) -> El {
    let host = d.host();
    let device = d.device();
    let hosts: Vec<(String, String)> = std::iter::once((DEFAULT.to_string(), "System default".to_string())).chain(d.hosts.iter().map(|h| (h.id.clone(), h.id.clone()))).collect();
    let devices: Vec<(String, String)> = std::iter::once((DEFAULT.to_string(), "System default".to_string())).chain(host.into_iter().flat_map(|h| &h.devices).map(|x| (x.id.clone(), x.name.clone()))).collect();
    let rates: Vec<(String, String)> = std::iter::once((DEFAULT.to_string(), "Device default".to_string())).chain(device.into_iter().flat_map(|x| &x.rates).map(|r| (r.to_string(), format!("{:.1} kHz", *r as f32 / 1000.0)))).collect();
    let rate = d.draft.sample_rate.or_else(|| s.engine.as_ref().map(|e| e.info().sample_rate)).unwrap_or(48_000);
    let (lo, hi) = device.and_then(|x| x.buffer).unwrap_or((0, u32::MAX));
    let sizes = buffer_sizes(lo, hi);
    let buffers: Vec<(String, String)> = sizes.iter().map(|&b| (b.to_string(), format!("{b} samples · {:.1} ms", b as f32 / rate as f32 * 1000.0))).collect();

    let host_name = d.draft.host.clone().unwrap_or_else(|| format!("System default ({})", host.map_or("none", |h| h.id.as_str())));
    let device_name = match &d.draft.device {
        Some(_) => device.map_or("Not connected".to_string(), |x| x.name.clone()),
        None => format!("System default ({})", device.map_or("none", |x| x.name.as_str())),
    };
    let rate_name = d.draft.sample_rate.map_or("Device default".to_string(), |r| format!("{:.1} kHz", r as f32 / 1000.0));
    let buffer = d.draft.buffer.unwrap_or(256).clamp(lo, hi);
    let asio = host.is_some_and(|h| h.id == "ASIO");
    let panel = asio && s.engine.as_ref().is_some_and(|e| e.has_driver_panel());
    let fixed = (lo == hi).then(|| match (asio, panel) {
        (true, true) => format!("The driver sets the buffer size, {buffer} samples now. Change it in its settings."),
        (true, false) => format!("The driver sets the buffer size, {buffer} samples now. Apply, then change it in its settings."),
        _ => format!("This device sets its own buffer size of {buffer} samples."),
    });
    let buffer_name = format!("{buffer} samples · {:.1} ms", buffer as f32 / rate as f32 * 1000.0);
    let ahead_label = |ms: u32| if ms == 0 { "Off".to_string() } else { format!("{ms} ms") };
    let ahead = d.draft.ahead_ms.unwrap_or(0);
    let aheads: Vec<(String, String)> = [0u32, 50, 100, 200].into_iter().map(|ms| (ms.to_string(), ahead_label(ms))).collect();

    let running = match s.engine.as_ref() {
        Some(e) if e.info().error.is_none() => format!("Running: {} on {}", e.info().name, e.info().host),
        Some(e) => format!("Not running: {}", e.info().error.clone().unwrap_or_default()),
        None => "Audio is off".into(),
    };
    let note = s.engine.as_ref().and_then(|e| e.info().note.clone());

    let card = col()
        .key("audio-dialog")
        .w(480.0)
        .padding(20.0)
        .gap(14.0)
        .radius(14.0)
        .fill(PANEL().alpha(0.97))
        .border(1.0, fg(0.1))
        .shadow(20.0, 60.0, SHADOW())
        .role("dialog")
        .label("Audio device")
        .on_press(|_: &mut State| {})
        .child(text("Audio device").font(TITLE).color(TEXT()))
        .child(label("Output"))
        .child(field("Audio system", picker("audio-host", host_name, hosts, d.draft.host.clone().unwrap_or(DEFAULT.into()), |d, id| {
            d.draft.host = (id != DEFAULT).then(|| id.to_string());
            d.draft.device = None;
        })))
        .child(field("Device", picker("audio-device", device_name, devices, d.draft.device.clone().unwrap_or(DEFAULT.into()), |d, id| d.draft.device = (id != DEFAULT).then(|| id.to_string()))))
        .child(field("Sample rate", picker("audio-rate", rate_name, rates, d.draft.sample_rate.map_or(DEFAULT.into(), |r| r.to_string()), |d, id| d.draft.sample_rate = id.parse().ok())))
        .child(field("Buffer size", picker("audio-buffer", buffer_name, buffers, buffer.to_string(), |d, id| d.draft.buffer = id.parse().ok())))
        .child(field("Work ahead", picker("audio-ahead", ahead_label(ahead), aheads, ahead.to_string(), |d, id| d.draft.ahead_ms = id.parse().ok().filter(|&ms: &u32| ms > 0))))
        .children(d.channels.as_ref().map(channels))
        .child(text(running).font(SMALL).color(DIM()))
        .children(note.map(|n| text(format!("Note: {n}")).font(SMALL).color(AMBER_TEXT())))
        .children(fixed.map(|f| text(f).font(SMALL).color(DIM()).wrap().max_w(440.0)))
        .children(panel.then(|| row().child(kit::text_button("audio-driver-panel", "Driver settings", None).on_press(|s: &mut State| s.open_driver_panel()))))
        .child(text("Smaller buffers lower latency but need more CPU headroom. Working ahead plays heavy sessions without dropouts while nothing is armed, at the cost of controls taking that long to be heard. Changing the sample rate reloads audio files.").font(SMALL).color(GHOST()).wrap().max_w(440.0))
        .child(
            row()
                .w_full()
                .gap(10.0)
                .justify_end()
                .child(kit::text_button("audio-cancel", "Cancel", None).on_press(|s: &mut State| s.audio_dialog = None))
                .child(kit::text_button("audio-apply", "Apply", Some(CYAN())).on_press(|s: &mut State| s.apply_audio())),
        );
    el().key("audio-scrim").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).fill(hex(0x000000).alpha(0.45)).center().on_press(|s: &mut State| s.audio_dialog = None).child(card)
}

#[cfg(test)]
mod tests {
    use super::buffer_sizes;

    #[test]
    fn channel_names_and_counts_are_kept_for_the_device_and_name_its_ports() {
        let info = daw_engine::DeviceInfo { host: "ASIO".into(), name: "Fireface".into(), sample_rate: 48_000, channels: 6, error: None, note: None, input: Some(daw_engine::InputInfo { name: "Fireface".into(), channels: 4, note: None }), input_error: None };
        let mut settings = daw_core::Settings::default();
        let mut c = super::Channels::new(&settings, &info);
        c.outs[2].text = "Mon L".into();
        c.outs[3].text = "Mon R".into();
        c.ins[0].text = " Vocal ".into();
        c.in_count = Some(2);
        c.apply(&mut settings);
        let outs = &settings.output_ports["ASIO/Fireface"];
        assert_eq!((outs.count, outs.names.len(), outs.name(2)), (None, 4, Some("Mon L")));
        let ins = &settings.input_ports["ASIO/Fireface"];
        assert_eq!((ins.count, ins.names.clone()), (Some(2), vec!["Vocal".to_string()]));
        let again = super::Channels::new(&settings, &info);
        assert_eq!((again.outs[3].text.as_str(), again.in_count), ("Mon R", Some(2)));
        for e in c.outs.iter_mut().chain(c.ins.iter_mut()) {
            e.text.clear();
        }
        c.in_count = None;
        c.apply(&mut settings);
        assert!(settings.output_ports.is_empty() && settings.input_ports.is_empty(), "nothing set leaves nothing behind");
    }

    #[test]
    fn a_device_that_fixes_its_buffer_still_offers_that_size() {
        assert_eq!(buffer_sizes(80, 80), vec![80]);
        assert_eq!(buffer_sizes(100, 120), vec![100, 120]);
        assert_eq!(buffer_sizes(64, 512), vec![64, 128, 256, 512]);
        assert_eq!(buffer_sizes(0, u32::MAX).len(), 7);
    }
}
