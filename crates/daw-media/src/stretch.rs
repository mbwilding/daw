//! Renders an item's stretched sound with Signalsmith Stretch, following its [`Warp`] block by
//! block so stretch markers change the speed as it goes.

use crate::Clip;
use daw_core::Warp;
use signalsmith_stretch::Stretch;
use std::path::PathBuf;
use std::sync::Arc;

/// Output frames per step; the warp's speed and pitch are read at each.
const BLOCK: usize = 256;

/// `source` stretched along `warp`, from the start of the stretched take to the end of the
/// source, as a clip at the source's rate called `key`. `progress` hears how far it has got.
pub fn stretch(source: &Arc<Clip>, warp: &Warp, key: impl Into<PathBuf>, progress: &dyn Fn(f32)) -> Clip {
    let pinned = source.pin();
    let _ = source.ensure(0..source.frames());
    let rate = source.rate as f64;
    let total = (warp.pos_at(source.secs()) * rate).ceil().max(0.0) as usize;
    let mut out = [Vec::with_capacity(total), Vec::with_capacity(total)];
    if total == 0 {
        return Clip::from_planes(key, source.rate, out);
    }
    let mut st = Stretch::preset_default(2, source.rate);
    let (lin, lout) = (st.input_latency() as i64, st.output_latency());
    let head = |h: i64| (warp.source_at(h as f64 / rate) * rate).round() as i64 + lin;
    let mut input = Vec::new();
    let read = |from: i64, n: usize, buf: &mut Vec<f32>| {
        buf.clear();
        buf.extend((from..from + n as i64).flat_map(|f| usize::try_from(f).ok().and_then(|f| pinned.clip().frame(f)).unwrap_or([0.0; 2])));
    };
    let preroll = (rate * 0.15).ceil() as usize + BLOCK;
    let mut ih = head(0);
    read(ih - preroll as i64, preroll, &mut input);
    st.set_transpose_factor(warp.transpose_at(0.0) as f32, None);
    st.seek(&input, warp.speed_at(0.0));
    let mut block = vec![0.0f32; BLOCK * 2];
    let mut written = 0usize;
    let mut shown = 0;
    while written < total + lout {
        let next = written + BLOCK;
        let target = head(next as i64).max(ih);
        read(ih, (target - ih) as usize, &mut input);
        st.set_transpose_factor(warp.transpose_at((written + BLOCK / 2) as f64 / rate - lout as f64 / rate) as f32, None);
        st.process(&input, &mut block);
        for (k, f) in block.as_chunks::<2>().0.iter().enumerate() {
            let at = written + k;
            if at >= lout && at - lout < total {
                out[0].push(f[0]);
                out[1].push(f[1]);
            }
        }
        ih = target;
        written = next;
        let pct = (written * 100 / (total + lout)) as u32;
        if pct > shown {
            shown = pct;
            progress(pct as f32 / 100.0);
        }
    }
    drop(pinned);
    Clip::from_planes(key, source.rate, out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::StretchMarker;

    const RATE: u32 = 48_000;

    fn tone(secs: f64, hz: f64) -> Arc<Clip> {
        let n = (secs * RATE as f64) as usize;
        let wave: Vec<f32> = (0..n).map(|i| (i as f64 * std::f64::consts::TAU * hz / RATE as f64).sin() as f32 * 0.5).collect();
        Arc::new(Clip::from_planes("tone", RATE, [wave.clone(), wave]))
    }

    fn crossings(c: &Clip, from: f64, to: f64) -> f64 {
        let (a, b) = ((from * RATE as f64) as usize, (to * RATE as f64) as usize);
        let ups = (a..b - 1).filter(|&i| c.frame(i).unwrap()[0] <= 0.0 && c.frame(i + 1).unwrap()[0] > 0.0).count();
        ups as f64 / (to - from)
    }

    #[test]
    fn slowing_down_keeps_the_pitch_and_tape_mode_drops_it() {
        let src = tone(1.0, 440.0);
        let slow = stretch(&src, &Warp::new(&[], 0.5, 0.0, true), "slow", &|_| {});
        assert!((slow.secs() - 2.0).abs() < 0.01, "{}", slow.secs());
        let hz = crossings(&slow, 0.3, 1.7);
        assert!((hz - 440.0).abs() < 5.0, "{hz} Hz");
        let tape = stretch(&src, &Warp::new(&[], 0.5, 0.0, false), "tape", &|_| {});
        let hz = crossings(&tape, 0.3, 1.7);
        assert!((hz - 220.0).abs() < 5.0, "{hz} Hz");
    }

    #[test]
    fn pitch_shifts_without_changing_the_length() {
        let src = tone(1.0, 440.0);
        let up = stretch(&src, &Warp::new(&[], 1.0, 12.0, true), "up", &|_| {});
        assert_eq!(up.frames(), src.frames());
        let hz = crossings(&up, 0.2, 0.8);
        assert!((hz - 880.0).abs() < 8.0, "{hz} Hz");
    }

    #[test]
    fn a_marker_moves_a_hit_to_where_it_is_pinned() {
        let n = RATE as usize * 2;
        let mut wave = vec![0.0f32; n];
        for (i, s) in wave.iter_mut().enumerate().skip(RATE as usize).take(2400) {
            *s = (i as f32 * 0.3).sin() * (1.0 - (i - RATE as usize) as f32 / 2400.0);
        }
        let src = Arc::new(Clip::from_planes("hit", RATE, [wave.clone(), wave]));
        let m = |pos, source| StretchMarker { pos, source };
        let warp = Warp::new(&[m(0.0, 0.0), m(1.5, 1.0), m(2.5, 2.0)], 1.0, 0.0, true);
        let out = stretch(&src, &warp, "hit", &|_| {});
        assert!((out.secs() - 2.5).abs() < 0.01);
        let loud = (0..out.frames()).find(|&i| out.frame(i).unwrap()[0].abs() > 0.2).unwrap() as f64 / RATE as f64;
        assert!((loud - 1.5).abs() < 0.01, "hit at {loud} s");
    }
}
