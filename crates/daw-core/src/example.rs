//! A short song made only of built-in instruments and effects, so it plays with nothing beside
//! the app: a pad, a bass and an arpeggio ducking under a kick, with a reverb bus.

use crate::fx::Builtin;
use crate::instrument::{Instrument, Wave};
use crate::synthesizer::{Env, Filter, Osc, Synthesizer};
use crate::project::{FxSlot, Item, Marker, Note, Project, Region, TrackSend};

const BPM: f64 = 112.0;
const BARS: usize = 16;

/// A minor, F, C and G, a bar each: the pad's voicing, then the bass's root.
const CHORDS: [([u8; 3], u8); 4] = [([57, 60, 64], 45), ([53, 57, 60], 41), ([55, 60, 64], 36), ([55, 59, 62], 43)];

fn bar_secs() -> f64 {
    4.0 * 60.0 / BPM
}

fn note(start: f64, length: f64, pitch: u8, velocity: u8) -> Note {
    Note { start, length, pitch, velocity, release_velocity: 0, id: 0, muted: false, channel: 0 }
}

/// One MIDI item from bar `from` up to bar `to`, with `bar` giving each bar's notes from its
/// own start in quarter notes.
fn part(from: usize, to: usize, bar: impl Fn(usize) -> Vec<Note>) -> Item {
    let notes = (from..to).flat_map(|b| bar(b).into_iter().map(move |n| Note { start: n.start + 4.0 * (b - from) as f64, ..n })).collect();
    Item::midi(from as f64 * bar_secs(), (to - from) as f64 * bar_secs(), notes)
}

/// `tone` is the cutoff, resonance and filter envelope depth; envelopes are attack, decay,
/// sustain and release.
fn synth(wave: Wave, detune: f32, tone: [f32; 3], amp: [f32; 4], filter: [f32; 4], gain_db: f32) -> Instrument {
    let [cutoff, resonance, filter_env] = tone;
    let env = |e: [f32; 4]| Env { attack: e[0], decay: e[1], sustain: e[2], release: e[3], ..Env::default() };
    let position = match wave {
        Wave::Sine => 0.0,
        Wave::Triangle => 1.0 / 3.0,
        Wave::Saw => 2.0 / 3.0,
        Wave::Square => 1.0,
    };
    let unison = if detune > 0.0 { 2 } else { 1 };
    let osc = Osc { position, unison, detune: detune / 200.0, ..Osc::default() };
    Instrument::Synthesizer(Box::new(Synthesizer::patch(osc, Filter { cutoff, resonance, ..Filter::default() }, filter_env / 9.97, env(amp), env(filter), gain_db)))
}

fn fx(kind: &str, set: impl FnOnce(&mut Builtin)) -> FxSlot {
    let mut b = Builtin::new(kind).expect("built in");
    set(&mut b);
    FxSlot::builtin(b)
}

/// A compressor keyed from the kick, so the track ducks on each beat.
fn ducker(threshold_db: f32, ratio: f32, kick: crate::TrackId) -> FxSlot {
    let mut slot = fx("Compressor", |b| {
        if let Builtin::Compressor(c) = b {
            (c.threshold_db, c.ratio, c.attack_ms, c.release_ms) = (threshold_db, ratio, 2.0, 140.0);
        }
    });
    slot.sidechain = Some(kick);
    slot
}

pub fn song() -> Project {
    let mut p = Project { metronome: false, ..Default::default() };
    p.tempo.bpm = BPM;
    let add = |p: &mut Project, name: &str| {
        let mut t = p.new_track();
        t.name = name.into();
        t.color = Some(crate::PALETTE[p.tracks.len() % crate::PALETTE.len()]);
        p.tracks.push(t);
        p.tracks.len() - 1
    };
    let (kick, bass, pad, arp, verb) = (add(&mut p, "Kick"), add(&mut p, "Bass"), add(&mut p, "Pad"), add(&mut p, "Arp"), add(&mut p, "Reverb"));
    let kick_id = p.tracks[kick].id;
    let verb_id = p.tracks[verb].id;

    let t = &mut p.tracks[kick];
    t.fx.push(FxSlot::instrument(synth(Wave::Sine, 0.0, [2000.0, 0.0, 0.0], [0.001, 0.22, 0.0, 0.05], [0.001, 0.1, 1.0, 0.1], 3.0)));
    t.items.push(part(4, BARS, |_| (0..4).map(|k| note(k as f64, 0.5, 33, 120)).collect()));

    let t = &mut p.tracks[bass];
    t.fx.push(FxSlot::instrument(synth(Wave::Saw, 6.0, [380.0, 0.35, 2.2], [0.003, 0.25, 0.6, 0.08], [0.001, 0.18, 0.1, 0.1], -3.0)));
    t.items.push(part(4, BARS, |b| (0..8).map(|k| note(k as f64 * 0.5, 0.42, CHORDS[b % 4].1, if k % 2 == 0 { 110 } else { 84 })).collect()));
    t.fx.push(ducker(-30.0, 6.0, kick_id));

    let t = &mut p.tracks[pad];
    t.fx.push(FxSlot::instrument(synth(Wave::Saw, 14.0, [1500.0, 0.15, 0.8], [0.8, 1.0, 0.8, 1.5], [1.2, 2.0, 0.5, 1.5], -8.0)));
    t.items.push(part(0, BARS, |b| CHORDS[b % 4].0.iter().map(|&n| note(0.0, 3.9, n, 90)).collect()));
    t.fx.push(ducker(-28.0, 4.0, kick_id));
    t.sends.push(TrackSend { level_db: -9.0, ..TrackSend::new(verb_id) });

    let t = &mut p.tracks[arp];
    t.fx.push(FxSlot::instrument(synth(Wave::Square, 4.0, [2400.0, 0.3, 1.5], [0.002, 0.12, 0.2, 0.1], [0.001, 0.1, 0.3, 0.1], -11.0)));
    t.items.push(part(8, BARS, |b| {
        let [a, c, e] = CHORDS[b % 4].0;
        let cycle = [a + 12, c + 12, e + 12, a + 24];
        (0..16).map(|k| note(k as f64 * 0.25, 0.2, cycle[k % 4], if k % 4 == 0 { 100 } else { 76 })).collect()
    }));
    t.fx.push(fx("Delay", |b| {
        if let Builtin::Delay(d) = b {
            (d.beats, d.feedback, d.mix) = (0.75, 0.35, 0.25);
        }
    }));
    t.sends.push(TrackSend { level_db: -8.0, ..TrackSend::new(verb_id) });

    let t = &mut p.tracks[verb];
    t.fx.push(fx("Reverb", |b| {
        if let Builtin::Reverb(r) = b {
            (r.space, r.mix) = (2.6, 1.0);
        }
    }));

    for t in &mut p.tracks {
        FxSlot::number(&mut t.fx);
    }
    p.master.fx.push(fx("Limiter", |b| {
        if let Builtin::Limiter(l) = b {
            l.ceiling_db = -1.0;
        }
    }));
    FxSlot::number(&mut p.master.fx);
    let bar = bar_secs();
    p.regions = [("Intro", 0, 4), ("Groove", 4, 8), ("Full", 8, BARS)].map(|(name, a, b)| Region { name: name.into(), start: a as f64 * bar, end: b as f64 * bar, color: Some(crate::PALETTE[a % crate::PALETTE.len()]), matrix: Default::default() }).to_vec();
    p.markers.push(Marker::new(8.0 * bar, "Arp in"));
    p.assign_item_ids();
    p
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_example_song_holds_together() {
        let p = super::song();
        assert_eq!(p.tracks.len(), 5);
        assert!((p.end() - 16.0 * super::bar_secs()).abs() < 1e-9);
        let ids: std::collections::HashSet<_> = p.tracks.iter().flat_map(|t| t.items.iter().map(|i| i.id)).collect();
        assert_eq!(ids.len(), 4, "every item has its own id");
        assert_eq!(p.process_order()[0], 0, "the kick is worked out before what it ducks");
        let text = crate::yaml::to_string(&p).unwrap();
        assert!(text.contains("sidechain"));
    }
}
