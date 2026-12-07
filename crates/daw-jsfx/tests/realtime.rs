//! Running an effect never allocates, and a simple one is quick per sample.

use daw_jsfx::{Instance, MidiEvent, Program, Transport};
use std::sync::Arc;
use std::time::Instant;

#[cfg(debug_assertions)]
#[global_allocator]
static ALLOC: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;

const GAIN: &str = "desc:Volume\n\
    slider1:-6<-60,12,0.1>Gain (dB)\n\
    @slider\ntarget = 10 ^ (slider1 / 20);\n\
    @block\nstep = (target - g) / samplesblock;\n\
    @sample\nspl0 = min(max(spl0 * g, -2), 2);\nspl1 = min(max(spl1 * g, -2), 2);\ng += step;\n";

const BUSY: &str = "desc:Busy\n\
    slider1:1000<20,20000,1>Cutoff\n\
    @init\nfunction lp(x c) instance(y) (y += (x - y) * c);\nbuf = 0; size = 4800;\n\
    @slider\nc = 1 - exp(-2 * $pi * slider1 / srate);\n\
    @block\nwhile (midirecv(o, a, b, d)) (midisend(o, a, b + 1, d));\n100[0] = 0x43; 100[1] = 0x10; midisend_buf(0, 100, 2);\nsprintf(#s, \"%d\", samplesblock);\n\
    @sample\nbuf[pos] = spl0; pos = (pos + 1) % size;\nspl0 = l.lp(spl0 + buf[pos] * 0.3, c);\nspl1 = r.lp(spl1, c);\n\
    @serialize\nfile_var(0, pos);\n";

fn instance(text: &str) -> Instance {
    let p = Arc::new(Program::compile(text, None, &[]).unwrap());
    let mut i = Instance::new(p, 48000.0);
    i.start(None);
    i
}

#[test]
fn processing_never_allocates() {
    let mut i = instance(BUSY);
    let input = vec![0.25f32; 512];
    let (mut l, mut r) = (vec![0.0f32; 512], vec![0.0f32; 512]);
    let midi = [MidiEvent { frame: 1, data: [0x90, 60, 100] }];
    let mut state = Vec::with_capacity(daw_jsfx::SERIAL_ROOM);
    assert_no_alloc::assert_no_alloc(|| {
        for n in 0..8 {
            i.set_slider(1, 500.0 + n as f64);
            i.give_sysex(&[0xF0, 0x7E, 0xF7]);
            i.process([&input, &input], [&mut l, &mut r], &[midi[0], MidiEvent::sysex(2, 0)], &Transport { playing: n > 2, ..Transport::default() });
            i.save_state(&mut state);
            let _ = i.take_changes().count();
        }
        let t = Transport { playing: true, ..Transport::default() };
        i.process_timed(&[&input, &input], &mut [&mut l, &mut r], &[], &t, [(100, 1, 700.0), (300, 1, 900.0)].into_iter());
        i.process([&input, &input], [&mut l, &mut r], &[midi[0], MidiEvent::sysex(2, 0)], &t);
    });
    assert_eq!(i.midi_out(), [MidiEvent::sysex(0, 3), MidiEvent { frame: 1, data: [0x90, 61, 100] }, MidiEvent::sysex(2, 0)]);
    assert_eq!(i.sysex_out(), [0xF0, 0x7E, 0xF7, 0xF0, 0x43, 0x10, 0xF7], "what midirecv passed over goes first");
    assert_eq!(state.len(), 4);
}

#[test]
fn a_simple_effect_is_quick_per_sample() {
    let mut i = instance(GAIN);
    let input: Vec<f32> = (0..512).map(|n| (n as f32 * 0.01).sin()).collect();
    let (mut l, mut r) = (vec![0.0f32; 512], vec![0.0f32; 512]);
    let t = Transport::default();
    let blocks = 400;
    let start = Instant::now();
    assert_no_alloc::assert_no_alloc(|| {
        for _ in 0..blocks {
            i.process([&input, &input], [&mut l, &mut r], &[], &t);
        }
    });
    let ns = start.elapsed().as_nanos() as f64 / (blocks * 512) as f64;
    println!("{ns:.1} ns per stereo frame");
    let limit = if cfg!(debug_assertions) { 5000.0 } else { 300.0 };
    assert!(ns < limit, "{ns:.1} ns per frame");
    assert!((l[100] - input[100] * 0.501).abs() < 0.01);
}
