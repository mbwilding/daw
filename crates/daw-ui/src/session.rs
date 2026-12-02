use crate::theme::hex;
use rune_ui::Color;

pub const BPM: f64 = 124.0;
pub const BAR_SECS: f64 = 240.0 / BPM;
pub const BARS: f64 = 32.0;
pub const EDIT_BAR: f64 = 8.0;
pub const START_BAR: f64 = 15.2;
pub const LOOP: (f64, f64) = (16.0, 24.0);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Folder,
    Kick,
    Snare,
    Hats,
    Midi,
    Pad,
    Vox,
    Envelope,
    Riser,
}

pub struct Item {
    pub start: f32,
    pub len: f32,
    pub name: &'static str,
}

pub struct Track {
    pub name: &'static str,
    pub color: Color,
    pub kind: Kind,
    pub height: f32,
    pub child: bool,
    pub items: &'static [Item],
}

const fn it(start: f32, len: f32, name: &'static str) -> Item {
    Item { start, len, name }
}

pub const DRUMS: usize = 0;
pub const KICK: usize = 1;
pub const SNARE: usize = 2;
pub const HATS: usize = 3;
pub const BASS: usize = 4;
pub const PAD: usize = 5;
pub const VOX: usize = 6;
pub const RISER: usize = 8;

pub static TRACKS: [Track; 9] = [
    Track { name: "Drums", color: hex(0xFF8A4C), kind: Kind::Folder, height: 40.0, child: false, items: &[] },
    Track {
        name: "Kick",
        color: hex(0xFF8A4C),
        kind: Kind::Kick,
        height: 56.0,
        child: true,
        items: &[it(4.0, 4.0, "Kick 01"), it(8.0, 8.0, "Kick 01"), it(16.0, 12.0, "Kick 01")],
    },
    Track {
        name: "Snare",
        color: hex(0xFF5C8A),
        kind: Kind::Snare,
        height: 56.0,
        child: true,
        items: &[it(8.0, 8.0, "Snare Body"), it(16.0, 12.0, "Snare Body")],
    },
    Track {
        name: "Hats",
        color: hex(0xFFC23D),
        kind: Kind::Hats,
        height: 56.0,
        child: true,
        items: &[
            it(0.0, 8.0, "Hats Loop 124"),
            it(8.0, 8.0, "Hats Loop 124"),
            it(16.0, 12.0, "Hats Loop 124"),
            it(28.0, 4.0, "Hats Open"),
        ],
    },
    Track {
        name: "Bass",
        color: hex(0xB07CFF),
        kind: Kind::Midi,
        height: 64.0,
        child: false,
        items: &[it(8.0, 8.0, "Bass"), it(16.0, 12.0, "Bass")],
    },
    Track {
        name: "Pad",
        color: hex(0x5B8CFF),
        kind: Kind::Pad,
        height: 56.0,
        child: false,
        items: &[it(0.0, 16.0, "Pad Wide"), it(16.0, 16.0, "Pad Wide")],
    },
    Track {
        name: "Lead Vox",
        color: hex(0x2FD6B4),
        kind: Kind::Vox,
        height: 64.0,
        child: false,
        items: &[
            it(8.0, 4.0, "Vox · Take 3"),
            it(12.0, 4.0, "Vox · Take 1"),
            it(18.0, 6.0, "Vox · Take 2"),
            it(24.0, 4.0, "Vox · Take 3"),
        ],
    },
    Track { name: "Volume", color: hex(0x2FD6B4), kind: Kind::Envelope, height: 40.0, child: false, items: &[] },
    Track {
        name: "Riser",
        color: hex(0xA3E05C),
        kind: Kind::Riser,
        height: 56.0,
        child: false,
        items: &[it(12.0, 4.0, "Riser Up"), it(26.0, 2.0, "Riser Up")],
    },
];

pub struct Region {
    pub name: &'static str,
    pub start: f32,
    pub end: f32,
    pub color: Color,
}

pub static REGIONS: [Region; 4] = [
    Region { name: "Intro", start: 0.0, end: 8.0, color: hex(0x5B8CFF) },
    Region { name: "Build", start: 8.0, end: 16.0, color: hex(0xB07CFF) },
    Region { name: "Drop", start: 16.0, end: 28.0, color: hex(0xFF5C8A) },
    Region { name: "Outro", start: 28.0, end: 32.0, color: hex(0x2FD6B4) },
];

pub static VOX_ENVELOPE: [(f32, f32); 11] = [
    (0.0, 0.62),
    (8.0, 0.62),
    (11.5, 0.62),
    (12.0, 0.8),
    (16.0, 0.8),
    (18.0, 0.7),
    (22.0, 0.74),
    (24.0, 0.86),
    (28.0, 0.86),
    (28.5, 0.3),
    (32.0, 0.3),
];

const BASS_ROOTS: [u8; 4] = [29, 25, 27, 24];

pub struct Note {
    pub beat: f32,
    pub len: f32,
    pub pitch: u8,
    pub octave_up: bool,
}

pub fn bass_notes(start_bar: u32, bars: u32) -> Vec<Note> {
    let mut out = Vec::new();
    for b in 0..bars {
        let root = BASS_ROOTS[((start_bar + b) % 4) as usize];
        for (beat, len, up) in [(0.0, 0.75, false), (1.5, 0.4, true), (2.5, 0.4, false), (3.5, 0.4, true)] {
            out.push(Note {
                beat: b as f32 * 4.0 + beat,
                len,
                pitch: root + if up { 12 } else { 0 },
                octave_up: up,
            });
        }
    }
    out
}

pub fn active_item(track: &Track, pos: f64) -> Option<&Item> {
    let p = pos as f32;
    track.items.iter().find(|i| p >= i.start && p < i.start + i.len)
}

pub fn level(track: &Track, pos: f64) -> f32 {
    let Some(item) = active_item(track, pos) else { return 0.0 };
    let beat = (pos * 4.0) as f32;
    let fb = beat.fract();
    match track.kind {
        Kind::Kick => 0.92 * (-fb * 6.0).exp(),
        Kind::Snare => {
            if (beat.floor() as i32) % 2 == 1 {
                0.86 * (-fb * 4.0).exp()
            } else {
                0.04
            }
        }
        Kind::Hats => 0.12 + 0.48 * (-((beat * 2.0).fract()) * 7.0).exp(),
        Kind::Midi => 0.2 + 0.55 * (-((beat * 2.0).fract()) * 3.0).exp(),
        Kind::Pad => 0.6 + 0.06 * (pos as f32 * 3.0).sin(),
        Kind::Vox => ((beat * 0.85 + 3.0).sin() * 1.1).clamp(0.03, 0.9),
        Kind::Riser => 0.1 + 0.8 * ((pos as f32 - item.start) / item.len).powf(1.5),
        Kind::Folder | Kind::Envelope => 0.0,
    }
}

pub fn db_text(level: f32) -> String {
    if level > 0.001 { format!("{:.1}", 20.0 * level.log10()) } else { "−∞".into() }
}

pub fn bbt(pos: f64) -> String {
    let bar = pos.floor() as u32 + 1;
    let beat = ((pos * 4.0) % 4.0).floor() as u32 + 1;
    let ticks = (((pos * 4.0).fract()) * 960.0).floor() as u32;
    format!("{bar}.{beat}.{ticks:03}")
}

pub fn clock(pos: f64) -> String {
    let secs = pos * BAR_SECS;
    let m = (secs / 60.0).floor() as u32;
    let s = (secs % 60.0).floor() as u32;
    let ms = ((secs.fract()) * 1000.0).floor() as u32;
    format!("{m:02}:{s:02}.{ms:03}")
}
