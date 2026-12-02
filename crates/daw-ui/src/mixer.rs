use crate::engine::Snapshot;
use crate::lives::{DOCK_METER_H, Lives, STRIP_METER_H};

#[derive(Clone, Copy)]
pub struct Geo {
    pub w: f32,
    pub master_w: f32,
    pub band_h: f32,
    pub fader_h: f32,
}

impl Geo {
    pub fn fit(size: Option<[f32; 2]>, fader_h: Option<f32>) -> Self {
        let [width, height] = size.unwrap_or([1440.0, 780.0]);
        let avail = width - 32.0 - GAP * MASTER as f32;
        let w = (avail / (MASTER as f32 + 1.3)).clamp(116.0, 210.0);
        let master_w = (w * 1.3).max(150.0);
        let band_h = (height * 0.16).clamp(124.0, 260.0);
        Geo { w, master_w, band_h, fader_h: fader_h.unwrap_or(STRIP_METER_H).max(40.0) }
    }

    fn width(&self) -> f32 {
        MASTER as f32 * (self.w + GAP) + self.master_w
    }

    fn centre(&self, i: usize) -> f32 {
        if i == MASTER {
            MASTER as f32 * (self.w + GAP) + self.master_w / 2.0
        } else {
            i as f32 * (self.w + GAP) + self.w / 2.0
        }
    }
}
use crate::theme::*;
use crate::{State, toggle_bit};
use rune_ui::{Color, El, LineCap, Path, Shape, canvas, col, el, memo, row, text};

const GAP: f32 = 8.0;

pub struct Strip {
    pub name: &'static str,
    pub sub: &'static str,
    pub color: Color,
    pub db: f32,
    pub pan: f32,
    pub out: Option<usize>,
    pub sends: &'static [(usize, f32)],
    pub inserts: &'static [(&'static str, &'static str)],
}

const KICK: usize = 0;
const SNARE: usize = 1;
const HATS: usize = 2;
const DRUMS: usize = 3;
const BASS: usize = 4;
const PAD: usize = 5;
const VOX: usize = 6;
const RISER: usize = 7;
const REVERB: usize = 8;
const DELAY: usize = 9;
const MASTER: usize = 10;

pub static STRIPS: [Strip; 11] = [
    Strip { name: "Kick", sub: "Audio · In 1", color: hex(0xFF8A4C), db: -3.2, pan: 0.0, out: Some(DRUMS), sends: &[], inserts: &[("Equaliser", ""), ("Transient", "")] },
    Strip { name: "Snare", sub: "Audio · In 2", color: hex(0xFF5C8A), db: -5.0, pan: 0.06, out: Some(DRUMS), sends: &[(REVERB, -14.0)], inserts: &[("Equaliser", ""), ("Compressor", "")] },
    Strip { name: "Hats", sub: "Audio · In 3", color: hex(0xFFC23D), db: -9.5, pan: 0.22, out: Some(DRUMS), sends: &[], inserts: &[("Equaliser", "")] },
    Strip { name: "Drums", sub: "Folder bus", color: hex(0xFF8A4C), db: 0.0, pan: 0.0, out: Some(MASTER), sends: &[], inserts: &[("Glue Comp", ""), ("Saturation", "")] },
    Strip { name: "Bass", sub: "MIDI · Instrument", color: hex(0xB07CFF), db: -4.1, pan: 0.0, out: Some(MASTER), sends: &[], inserts: &[("Mono Synth", "CLAP"), ("Equaliser", ""), ("Compressor", "")] },
    Strip { name: "Pad", sub: "Audio · Stereo", color: hex(0x5B8CFF), db: -11.0, pan: -0.1, out: Some(MASTER), sends: &[(REVERB, -6.0)], inserts: &[("Wide Pad", "VST3"), ("Chorus", "")] },
    Strip { name: "Lead Vox", sub: "Audio · In 5", color: hex(0x2FD6B4), db: -1.8, pan: 0.0, out: Some(MASTER), sends: &[(REVERB, -9.0), (DELAY, -16.0)], inserts: &[("Pitch Fix", "AU"), ("De-esser", ""), ("Vintage Comp", "VST")] },
    Strip { name: "Riser", sub: "Audio · Stereo", color: hex(0xA3E05C), db: -14.0, pan: 0.0, out: Some(MASTER), sends: &[], inserts: &[("Filter", "")] },
    Strip { name: "Reverb", sub: "Bus · 3 receives", color: hex(0x7FA8FF), db: -8.0, pan: 0.0, out: Some(MASTER), sends: &[], inserts: &[("Hall Reverb", "")] },
    Strip { name: "Delay", sub: "Bus · 1 receive", color: hex(0x5FE0F0), db: -12.5, pan: 0.0, out: Some(MASTER), sends: &[], inserts: &[("Tape Delay", "CLAP")] },
    Strip { name: "Master", sub: "Out 1/2", color: hex(0xE8EAF0), db: 0.0, pan: 0.0, out: None, sends: &[], inserts: &[("Equaliser", ""), ("Limiter", "")] },
];

const SCALE: [(f32, f32); 7] = [(6.0, 0.0), (0.0, 15.0), (-6.0, 30.0), (-12.0, 45.0), (-24.0, 65.0), (-40.0, 82.0), (-200.0, 100.0)];

fn db_to_top(db: f32) -> f32 {
    for w in SCALE.windows(2) {
        let (a, b) = (w[0], w[1]);
        if db <= a.0 && db >= b.0 {
            return a.1 + (b.1 - a.1) * (a.0 - db) / (a.0 - b.0);
        }
    }
    100.0
}

fn format_color(fmt: &str) -> Option<Color> {
    match fmt {
        "CLAP" => Some(CYAN),
        "VST3" => Some(hex(0xB07CFF)),
        "AU" => Some(AMBER),
        "VST" => Some(hex(0xFF8A4C)),
        _ => None,
    }
}

pub fn strip_levels(s: &Snapshot) -> [f32; 11] {
    let gain = |i: usize| 10f32.powf(STRIPS[i].db.min(0.0) / 40.0);
    let t = &s.tracks;
    let mut l = [0.0f32; 11];
    l[KICK] = t[1] * gain(KICK);
    l[SNARE] = t[2] * gain(SNARE);
    l[HATS] = t[3] * gain(HATS);
    l[DRUMS] = t[0];
    l[BASS] = t[4] * gain(BASS);
    l[PAD] = t[5] * gain(PAD);
    l[VOX] = t[6] * gain(VOX);
    l[RISER] = t[8] * gain(RISER);
    l[REVERB] = s.reverb;
    l[DELAY] = s.delay;
    l[MASTER] = s.master[0].max(s.master[1]);
    l
}

pub struct Wire {
    from: usize,
    to: usize,
    send: Option<f32>,
}

pub fn wires() -> Vec<Wire> {
    let mut out = Vec::new();
    for (i, s) in STRIPS.iter().enumerate() {
        if let Some(to) = s.out {
            out.push(Wire { from: i, to, send: None });
        }
        for &(to, db) in s.sends {
            out.push(Wire { from: i, to, send: Some(db) });
        }
    }
    out
}

pub fn wire_levels(levels: &[f32; 11]) -> Vec<f32> {
    wires()
        .iter()
        .map(|w| match w.send {
            Some(db) => levels[w.from] * 10f32.powf(db / 20.0) * 2.0,
            None => levels[w.from],
        })
        .collect()
}

fn wire_shape(w: &Wire, g: Geo) -> Shape {
    let (x0, x1) = (g.centre(w.from), g.centre(w.to));
    let h = (26.0 + (x1 - x0).abs() * 0.09).min(g.band_h - 40.0);
    let y = g.band_h - 12.0;
    let path = Path::new().move_to([x0, y]).cubic_to([x0, y - h], [x1, y - h], [x1, y]);
    let color = STRIPS[w.from].color;
    let wide = if w.send.is_some() { 1.5 } else { 2.2 };
    Shape::new()
        .stroke_path(&path, wide * 4.0, LineCap::Round, color.alpha(0.12))
        .stroke_path(&path, wide, LineCap::Round, color)
        .view_box(g.width(), g.band_h)
}

fn routing(lives: &Lives, g: Geo) -> El {
    let (width, band_h) = (g.width(), g.band_h);
    let mut band = el()
        .key("routing")
        .w(width)
        .h(band_h)
        .radius(16.0)
        .clip_rounded(16.0)
        .fill(SIDE.alpha(0.72))
        .border(1.0, white(0.06));
    for (k, w) in wires().iter().enumerate() {
        band = band.child(
            memo(format!("wire-{k}"), (width as i32, band_h as i32), || canvas(wire_shape(w, g)).absolute(0.0, 0.0).size(width, band_h))
                .live_opacity(&lives.wires[k]),
        );
    }
    let nodes = STRIPS.iter().enumerate().fold(Shape::new(), |s, (i, strip)| {
        let (x, y) = (g.centre(i), band_h - 12.0);
        let ring: Vec<[f32; 2]> = (0..24)
            .map(|k| {
                let a = k as f32 * std::f32::consts::TAU / 24.0;
                [x + a.cos() * 5.0, y + a.sin() * 5.0]
            })
            .collect();
        s.fill(ring.clone(), BG).stroke(ring.into_iter().chain([[x + 5.0, y]]).collect::<Vec<_>>(), 2.0, strip.color)
    });
    band.child(canvas(nodes.view_box(width, band_h)).absolute(0.0, 0.0).size(width, band_h))
        .child(label("Routing").absolute(14.0, 12.0))
        .child(
            row()
                .absolute(width - 640.0, 12.0)
                .gap(14.0)
                .child(row().gap(6.0).center_y().child(el().size(18.0, 2.0).fill(TEXT_2)).child(text("Main out").font(SMALL).color(DIM)))
                .child(row().gap(6.0).center_y().child(el().size(18.0, 1.0).fill(DIM)).child(text("Send").font(SMALL).color(DIM))),
        )
        .child(
            row().absolute(width - 410.0, 12.0).gap(14.0).children(
                [("Built-in", TEAL), ("CLAP", CYAN), ("VST3", hex(0xB07CFF)), ("AU", AMBER), ("VST", hex(0xFF8A4C))].into_iter().map(|(n, c)| {
                    row().gap(6.0).center_y().child(el().size(6.0, 6.0).radius(3.0).fill(c).box_shadow(glow(c, 6.0, 1.0))).child(text(n).font(SMALL).color(DIM))
                }),
            ),
        )
}

fn knob(color: Color, pan: f32) -> El {
    let arc = |a0: f32, a1: f32, r: f32| -> Vec<[f32; 2]> {
        (0..=32).map(|k| {
            let a = a0 + (a1 - a0) * k as f32 / 32.0;
            [20.0 + r * a.cos(), 20.0 + r * a.sin()]
        }).collect()
    };
    let start = std::f32::consts::PI * 0.75;
    let top = -std::f32::consts::FRAC_PI_2;
    let value = top + pan * std::f32::consts::PI * 0.75;
    let mut s = Shape::new().stroke(arc(start, start + std::f32::consts::PI * 1.5, 15.0), 4.0, white(0.08));
    if pan.abs() > 0.001 {
        s = s.stroke(arc(top.min(value), top.max(value), 15.0), 4.0, color);
    }
    let dot: Vec<[f32; 2]> = arc(0.0, std::f32::consts::TAU, 9.0);
    s = s.fill(dot, hex(0x1C2029)).line([20.0, 20.0], [20.0 + 9.0 * value.cos(), 20.0 + 9.0 * value.sin()], 2.0, LineCap::Round, TEXT);
    canvas(s.view_box(40.0, 40.0)).size(40.0, 40.0)
}

fn strip(s: &State, i: usize, lives: &Lives, g: Geo) -> El {
    let st = &STRIPS[i];
    let master = i == MASTER;
    let selected = s.mixer_selected == i;
    let width = if master { g.master_w } else { g.w };
    let meter_w = if master { 12.0 } else { 7.0 };

    let inserts = col().gap(4.0).h(4.0 * 28.0 + 14.0).child(text("INSERTS").font(TINY).color(GHOST)).children(st.inserts.iter().map(|(name, fmt)| {
        let dot = format_color(fmt).unwrap_or(TEAL);
        let aria = if fmt.is_empty() { format!("{name} on {}", st.name) } else { format!("{name} ({fmt}) on {}", st.name) };
        row()
            .h(24.0)
            .px(7.0)
            .gap(7.0)
            .center_y()
            .radius(6.0)
            .fill(white(0.035))
            .border(1.0, white(0.07))
            .hover_fill(white(0.08))
            .role("button")
            .label(aria)
            .child(el().size(6.0, 6.0).radius(3.0).fill(dot).box_shadow(glow(dot, 6.0, 1.0)))
            .child(text(*name).font(SMALL).color(TEXT_2).truncate())
    })).child(
        row().h(24.0).center().radius(6.0).border(1.0, white(0.07)).hover_fill(white(0.05)).role("button")
            .label(format!("Add insert to {}", st.name)).child(text("+").font(SMALL).color(GHOST)),
    );

    let sends = col().gap(4.0).h(62.0).child(text("SENDS").font(TINY).color(GHOST)).children(st.sends.iter().map(|&(to, db)| {
        let frac = ((100.0 - db_to_top(db)) / 100.0).max(0.05);
        col()
            .gap(3.0)
            .child(row().justify_between().child(text(STRIPS[to].name).font(MONO).color(DIM)).child(text(format!("{db:.0}")).font(MONO).color(DIM)))
            .child(el().w_full().h(4.0).radius(2.0).fill(white(0.06)).child(el().w_frac(frac).h_full().radius(2.0).fill(st.color).box_shadow(glow(st.color, 6.0, 0.8))))
    }));

    let pan_text = if st.pan == 0.0 { "C".to_string() } else { format!("{}{:.0}", if st.pan < 0.0 { "L" } else { "R" }, st.pan.abs() * 100.0) };
    let pan = row().gap(8.0).center().child(knob(st.color, st.pan)).child(text(pan_text).font(MONO).color(TEXT_2).w(30.0));

    let top = db_to_top(st.db);
    let fader_h = g.fader_h;
    let scale = SCALE.iter().fold(el().w(22.0).h_full(), |c, (db, at)| {
        let txt = if *db < -100.0 { "−∞".to_string() } else if *db > 0.0 { format!("+{db:.0}") } else { format!("{db:.0}") };
        c.child(text(txt).font(TextStyleTiny::SCALE).color(GHOST).absolute(0.0, at / 100.0 * fader_h - 5.0))
    });
    let fader = el()
        .key(format!("fader-{i}"))
        .grow(1.0)
        .h_full()
        .child(el().absolute(0.0, 0.0).w_full().h(fader_h).center().child(el().w(4.0).h_full().radius(2.0).fill(white(0.08))))
        .child(el().absolute(0.0, top / 100.0 * fader_h).w_full().h(fader_h * (1.0 - top / 100.0)).center().child(el().w(4.0).h_full().radius(2.0).fill(st.color.alpha(0.55))))
        .child(
            el().absolute(0.0, top / 100.0 * fader_h - 9.0).w_full().h(18.0).center().child(
                row()
                    .key(format!("thumb-{i}"))
                    .size(34.0, 18.0)
                    .radius(5.0)
                    .gradient(hex(0x3A4150), hex(0x1C2029))
                    .border(1.0, white(0.25))
                    .shadow(4.0, 10.0, Color { r: 0.0, g: 0.0, b: 0.0, a: 0.5 })
                    .role("slider")
                    .label(format!("{} volume {:+.1} dB", st.name, st.db))
                    .center()
                    .child(el().w(22.0).h(2.0).fill(st.color).box_shadow(glow(st.color, 6.0, 1.0))),
            ),
        );
    let meters = row().h_full().gap(3.0).children((0..2).map(|k| {
        let color = if master { TEAL } else { st.color };
        let top_color = if master { CYAN } else { st.color.mix(TEXT, 0.35) };
        el()
            .w(meter_w)
            .h_full()
            .radius(3.0)
            .clip_rounded(3.0)
            .fill(white(0.05))
            .child(
                el().absolute(0.0, 0.0).size(meter_w, fader_h)
                    .linear_gradient(0.0, [(0.0, color), (0.7, top_color), (0.88, AMBER), (1.0, REC)])
                    .live_offset(&lives.strip_meters[i][k]),
            )
            .child(el().absolute(0.0, 0.0).size(meter_w, 2.0).fill(TEXT).live_offset(&lives.strip_peaks[i][k]))
    }));
    let fader_area = row().grow(1.0).min_h(STRIP_METER_H + 16.0).gap(6.0).py(8.0).px(4.0).radius(10.0).fill(WELL).border(1.0, white(0.05)).child(scale).child(fader).child(meters);

    let readout = row()
        .justify_between()
        .child(text(format!("{:+.1}", st.db)).font(TextStyleTiny::READOUT).color(TEXT))
        .child(text("−∞").key(format!("peak-db-{i}")).font(MONO).color(FAINT).w(40.0).live_text(&lives.strip_peak_db[i]));

    let buttons = mute_solo(s, i, 24.0);

    let mut card = col()
        .key(format!("strip-{i}"))
        .w(width)
        .gap(12.0)
        .padding(10.0)
        .radius(14.0)
        .fill(if master { hex(0x1A1F2A).alpha(0.82) } else { hex(0x12161E).alpha(0.74) })
        .backdrop_blur(14.0)
        .border(1.0, if selected { st.color.alpha(0.66) } else { white(0.07) })
        .child(el().w_full().h(4.0).radius(2.0).fill(st.color).box_shadow(glow(st.color, 14.0, 0.9)))
        .child(
            col()
                .gap(2.0)
                .role("button")
                .on_press(move |s: &mut State| s.mixer_selected = i)
                .child(text(st.name).font(NAME).color(TEXT).truncate())
                .child(text(st.sub).font(TextStyleTiny::SUB).color(FAINT).truncate()),
        )
        .child(inserts)
        .child(sends)
        .child(pan)
        .child(fader_area)
        .child(readout)
        .child(buttons);
    card = if selected { card.box_shadow(glow(st.color, 30.0, 0.19)) } else { card.shadow(10.0, 30.0, Color { r: 0.0, g: 0.0, b: 0.0, a: 0.35 }) };
    card
}

fn mute_solo(s: &State, i: usize, h: f32) -> El {
    let st = &STRIPS[i];
    let master = i == MASTER;
    let bit = 1u32 << i;
    let mute_on = s.mute & bit != 0 && !master;
    let solo_on = s.solo & bit != 0 && !master;
    row().gap(4.0).children([("M", mute_on, MUTE, true), ("S", solo_on, CYAN, false)].into_iter().map(move |(t, on, c, is_mute)| {
        row()
            .grow(1.0)
            .h(h)
            .center()
            .radius(6.0)
            .fill(if on { c } else { white(0.03) })
            .border(1.0, if on { c } else { white(0.1) })
            .role("button")
            .label(format!("{} {}", if is_mute { "Mute" } else { "Solo" }, st.name))
            .on_press(move |s: &mut State| {
                if let Some(track) = strip_track(i) {
                    if is_mute { toggle_bit(&mut s.mute, track, &s.control.mute) } else { toggle_bit(&mut s.solo, track, &s.control.solo) }
                }
            })
            .child(text(t).font(MONO).color(if on { INK } else { DIM }))
    }))
}

fn compact_strip(s: &State, i: usize, lives: &Lives) -> El {
    let st = &STRIPS[i];
    let master = i == MASTER;
    let selected = s.mixer_selected == i;
    let h = DOCK_METER_H;
    let top = db_to_top(st.db) / 100.0 * h;
    let fader = el()
        .grow(1.0)
        .h(h)
        .child(el().absolute(0.0, 0.0).w_full().h(h).center().child(el().w(3.0).h_full().radius(2.0).fill(white(0.08))))
        .child(el().absolute(0.0, top).w_full().h(h - top).center().child(el().w(3.0).h_full().radius(2.0).fill(st.color.alpha(0.55))))
        .child(
            el().absolute(0.0, top - 7.0).w_full().h(14.0).center().child(
                row()
                    .size(26.0, 14.0)
                    .radius(4.0)
                    .gradient(hex(0x3A4150), hex(0x1C2029))
                    .border(1.0, white(0.25))
                    .role("slider")
                    .label(format!("{} volume {:+.1} dB", st.name, st.db))
                    .center()
                    .child(el().w(16.0).h(2.0).fill(st.color).box_shadow(glow(st.color, 5.0, 1.0))),
            ),
        );
    let meter_w = if master { 8.0 } else { 5.0 };
    let meters = row().gap(2.0).children((0..2).map(|k| {
        let color = if master { TEAL } else { st.color };
        let top_color = if master { CYAN } else { st.color.mix(TEXT, 0.35) };
        el()
            .w(meter_w)
            .h(h)
            .radius(2.0)
            .clip_rounded(2.0)
            .fill(white(0.05))
            .child(
                el().absolute(0.0, 0.0)
                    .size(meter_w, h)
                    .linear_gradient(0.0, [(0.0, color), (0.7, top_color), (0.88, AMBER), (1.0, REC)])
                    .live_offset(&lives.dock_meters[i][k]),
            )
            .child(el().absolute(0.0, 0.0).size(meter_w, 2.0).fill(TEXT).live_offset(&lives.dock_peaks[i][k]))
    }));
    let card = col()
        .key(format!("dock-strip-{i}"))
        .grow(if master { 1.3 } else { 1.0 })
        .min_w(0.0)
        .max_w(if master { 170.0 } else { 130.0 })
        .gap(6.0)
        .padding(8.0)
        .radius(10.0)
        .fill(if master { hex(0x1A1F2A).alpha(0.82) } else { hex(0x12161E).alpha(0.74) })
        .border(1.0, if selected { st.color.alpha(0.66) } else { white(0.07) })
        .child(el().w_full().h(3.0).radius(2.0).fill(st.color).box_shadow(glow(st.color, 10.0, 0.9)))
        .child(
            col()
                .gap(1.0)
                .role("button")
                .label(format!("Select {}", st.name))
                .on_press(move |s: &mut State| s.mixer_selected = i)
                .child(text(st.name).font(NAME).color(TEXT).truncate())
                .child(text(format!("{:+.1} dB", st.db)).font(MONO).color(DIM).truncate()),
        )
        .child(row().gap(4.0).px(4.0).py(6.0).radius(8.0).fill(WELL).border(1.0, white(0.05)).child(fader).child(meters))
        .child(mute_solo(s, i, 20.0));
    if selected { card.box_shadow(glow(st.color, 18.0, 0.16)) } else { card }
}

pub fn compact(s: &State, lives: &Lives) -> El {
    row()
        .key("dock-mixer")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(6.0)
        .padding(16.0)
        .pt(12.0)
        .children((0..MASTER).map(|i| compact_strip(s, i, lives)))
        .child(compact_strip(s, MASTER, lives))
}

fn strip_track(i: usize) -> Option<usize> {
    use crate::session;
    match i {
        KICK => Some(session::KICK),
        SNARE => Some(session::SNARE),
        HATS => Some(session::HATS),
        DRUMS => Some(session::DRUMS),
        BASS => Some(session::BASS),
        PAD => Some(session::PAD),
        VOX => Some(session::VOX),
        RISER => Some(session::RISER),
        _ => None,
    }
}

pub fn view(s: &State, lives: &Lives, g: Geo) -> El {
    col()
        .key("mixer")
        .grow(1.0)
        .min_h(0.0)
        .padding(16.0)
        .gap(10.0)
        .items_center()
        .child(routing(lives, g))
        .child(row().grow(1.0).min_h(0.0).gap(GAP).items_stretch().children((0..STRIPS.len()).map(|i| strip(s, i, lives, g))))
}

pub struct TextStyleTiny;

impl TextStyleTiny {
    pub const SCALE: rune_ui::TextStyle = rune_ui::TextStyle::new(8.0, 500.0).mono();
    pub const SUB: rune_ui::TextStyle = rune_ui::TextStyle::new(10.0, 500.0);
    pub const READOUT: rune_ui::TextStyle = rune_ui::TextStyle::new(12.0, 640.0).mono().features("'tnum' 1");
}
