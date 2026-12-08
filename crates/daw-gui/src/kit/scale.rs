//! The shared fader and meter scale, so a meter reading lines up with the fader beside it.

use daw_core::mix::{MAX_DB, MIN_DB};

/// (dB, distance from the top as a fraction of the travel).
pub const MARKS: [(f32, f32); 7] = [(6.0, 0.0), (0.0, 0.15), (-6.0, 0.30), (-12.0, 0.45), (-24.0, 0.65), (-40.0, 0.82), (-60.0, 1.0)];

pub fn db_to_top(db: f32) -> f32 {
    if !db.is_finite() || db <= MARKS[6].0 {
        return 1.0;
    }
    if db >= MARKS[0].0 {
        return 0.0;
    }
    for w in MARKS.windows(2) {
        let ((d0, t0), (d1, t1)) = (w[0], w[1]);
        if db <= d0 && db >= d1 {
            return t0 + (t1 - t0) * (d0 - db) / (d0 - d1);
        }
    }
    1.0
}

pub fn top_to_db(top: f32) -> f32 {
    if top >= 0.999 {
        return MIN_DB;
    }
    let top = top.max(0.0);
    for w in MARKS.windows(2) {
        let ((d0, t0), (d1, t1)) = (w[0], w[1]);
        if top >= t0 && top <= t1 {
            return (d0 + (d1 - d0) * (top - t0) / (t1 - t0)).min(MAX_DB);
        }
    }
    MIN_DB
}

/// How full a meter is for a level in dB.
pub fn fill(db: f32) -> f32 {
    1.0 - db_to_top(db)
}

pub fn db_text(db: f32) -> String {
    if !db.is_finite() || db <= -100.0 { "−∞".into() } else if db.abs() < 0.05 { "0.0".into() } else { format!("{db:+.1}").replace('-', "−") }
}

/// A level with its sign and unit, such as "+1.5 dB".
pub fn db_unit(db: f32) -> String {
    format!("{db:+.1} dB")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_round_trips() {
        for db in [6.0, 3.0, 0.0, -3.0, -12.0, -30.0, -50.0] {
            assert!((top_to_db(db_to_top(db)) - db).abs() < 1e-3, "{db}");
        }
        assert_eq!(db_to_top(f32::NEG_INFINITY), 1.0);
        assert_eq!(top_to_db(1.0), MIN_DB);
    }
}
