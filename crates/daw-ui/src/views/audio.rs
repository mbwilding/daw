//! The audio device dialog.

use crate::app::State;
use crate::kit::{self, label};
use crate::theme::*;
use daw_core::AudioSettings;
use daw_engine::{HostDevices, OutputDevice};
use rune_ui::{El, PopupMenu, Tx, col, el, row, text};

pub struct AudioDialog {
    pub hosts: Vec<HostDevices>,
    pub draft: AudioSettings,
}

const BUFFERS: [u32; 7] = [32, 64, 128, 256, 512, 1024, 2048];

impl AudioDialog {
    pub fn new(current: &AudioSettings) -> Self {
        Self { hosts: daw_engine::devices(), draft: current.clone() }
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
    let fixed = (sizes.len() == 1).then(|| format!("This device sets its own buffer size of {buffer} samples."));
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
        .child(text(running).font(SMALL).color(DIM()))
        .children(note.map(|n| text(format!("Note: {n}")).font(SMALL).color(AMBER_TEXT())))
        .children(fixed.map(|f| text(f).font(SMALL).color(DIM())))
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
    fn a_device_that_fixes_its_buffer_still_offers_that_size() {
        assert_eq!(buffer_sizes(80, 80), vec![80]);
        assert_eq!(buffer_sizes(100, 120), vec![100, 120]);
        assert_eq!(buffer_sizes(64, 512), vec![64, 128, 256, 512]);
        assert_eq!(buffer_sizes(0, u32::MAX).len(), 7);
    }
}
