//! Several EQ bands worked on together: picked with Ctrl-click or by dragging a rectangle round
//! their dots, then moved, their gains scaled or deleted as one step.

use crate::fx_kit::FreqView;
use daw_core::fx::{EQ_BANDS, Eq, EqBand};

pub fn bit(i: usize) -> u32 {
    1 << i
}

/// The bands in `mask`, lowest first.
pub fn bands(mask: u32) -> impl Iterator<Item = usize> {
    (0..EQ_BANDS).filter(move |&i| mask & bit(i) != 0)
}

/// The bands picked: `extra` and the selected band, those in use.
pub fn picked(e: &Eq, selected: Option<usize>, extra: u32) -> u32 {
    let all = extra | selected.map_or(0, bit);
    bands(all).filter(|&i| e.bands[i].used).fold(0, |m, i| m | bit(i))
}

/// Where a band's dot sits on a display `w` by `h` showing `v` and ±`range` dB.
pub fn dot(b: &EqBand, v: FreqView, [w, h]: [f32; 2], range: f32) -> [f32; 2] {
    let g = if b.shape.has_gain() { b.gain_db } else { 0.0 };
    [v.x(b.freq, w), h / 2.0 - g.clamp(-range, range) / range * (h / 2.0)]
}

/// The bands in use whose dots lie in the rectangle from one corner to the other.
pub fn in_rect(e: &Eq, v: FreqView, size: [f32; 2], range: f32, [x0, y0, x1, y1]: [f32; 4]) -> u32 {
    let (l, r, t, b) = (x0.min(x1), x0.max(x1), y0.min(y1), y0.max(y1));
    e.bands.iter().enumerate().filter(|(_, b)| b.used).filter(|(_, band)| {
        let [x, y] = dot(band, v, size, range);
        (l..=r).contains(&x) && (t..=b).contains(&y)
    })
    .fold(0, |m, (i, _)| m | bit(i))
}

/// The picked bands as they were at `from`, moved with the one being dragged: each slid as far
/// across the display, and their gains scaled by as much as its gain changed (shifted by the
/// change while its gain is near 0 dB). With a lead band that has no gain, `q` scales every Q.
#[allow(clippy::too_many_arguments)]
pub fn move_group(e: &mut Eq, from: &Eq, mask: u32, lead: usize, dx: f32, gain: f32, q: f32, v: FreqView, w: f32) {
    let g0 = from.bands[lead].gain_db;
    let lead_gain = from.bands[lead].shape.has_gain();
    for i in bands(mask) {
        let (start, b) = (from.bands[i], &mut e.bands[i]);
        b.freq = v.shift(start.freq, dx, w).clamp(10.0, 30_000.0);
        if !lead_gain {
            b.q = (start.q * q).clamp(0.025, 40.0);
        } else if b.shape.has_gain() {
            b.gain_db = if g0.abs() >= 0.5 { start.gain_db * gain / g0 } else { start.gain_db + gain - g0 }.clamp(-30.0, 30.0);
        }
    }
}

/// Take every band in `mask` out.
pub fn delete(e: &mut Eq, mask: u32) {
    for i in bands(mask) {
        e.bands[i] = EqBand::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eq() -> Eq {
        let mut e = Eq::default();
        e.add(EqBand::at(100.0, 6.0));
        e.add(EqBand::at(1000.0, -3.0));
        e.add(EqBand::at(8000.0, 2.0));
        e
    }

    #[test]
    fn a_group_slides_together_and_its_gains_scale_with_the_lead() {
        let from = eq();
        let mut e = from;
        let (v, w) = (FreqView::FULL, 1000.0);
        let octave = v.x(2000.0, w) - v.x(1000.0, w);
        move_group(&mut e, &from, bit(0) | bit(1), 0, octave, 12.0, 1.0, v, w);
        assert!((e.bands[0].freq - 200.0).abs() < 0.5 && (e.bands[1].freq - 2000.0).abs() < 2.0, "both up an octave");
        assert_eq!((e.bands[0].gain_db, e.bands[1].gain_db), (12.0, -6.0), "gains doubled, keeping their sign");
        assert_eq!(e.bands[2], from.bands[2], "the band not picked stays");
        let mut flat = from;
        flat.bands[0].gain_db = 0.0;
        let mut e = flat;
        move_group(&mut e, &flat, bit(0) | bit(1), 0, 0.0, 4.0, 1.0, v, w);
        assert_eq!((e.bands[0].gain_db, e.bands[1].gain_db), (4.0, 1.0), "from flat the change is added");
    }

    #[test]
    fn a_rectangle_picks_the_dots_inside_it_and_a_pick_deletes_together() {
        let e = eq();
        let (v, size, range) = (FreqView::FULL, [1000.0, 200.0], 18.0);
        let [x1, _] = dot(&e.bands[1], v, size, range);
        let [x2, _] = dot(&e.bands[2], v, size, range);
        let mask = in_rect(&e, v, size, range, [x2 + 5.0, 200.0, x1 - 5.0, 0.0]);
        assert_eq!(mask, bit(1) | bit(2));
        assert_eq!(picked(&e, Some(0), mask), 0b111);
        assert_eq!(picked(&e, Some(5), 0), 0, "unused bands aren't picked");
        let mut gone = e;
        delete(&mut gone, mask);
        assert_eq!(gone.bands.iter().filter(|b| b.used).count(), 1);
    }
}
