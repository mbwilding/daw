//! Editors for the frequency shifter, dimension and utility. Each draws what it does to the
//! sound, and dragging across its display sets the two settings it draws most plainly. The
//! chorus, flanger and phaser have their own in [`super::sweep`], sharing the tempo sync here.

pub use daw_gui::editors::motion::*;

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::fx::Builtin;

    #[test]
    fn every_editor_drags_settings_it_has() {
        for kind in ["Frequency shifter", "Dimension", "Utility"] {
            let mut b = Builtin::new(kind).unwrap();
            let n = b.params().len();
            assert!(axes(&b).iter().flatten().all(|&i| i < n), "{kind}");
            assert!(cards(&b).iter().flat_map(|(_, ids)| ids.iter()).all(|&i| i < n), "{kind}");
            apply(&mut b, 0, [0.0, 0.0], [400.0, 0.0], [400.0, 200.0], false);
            let [x, y] = axes(&b);
            assert_eq!(b.get(x.unwrap()), Some(b.params()[x.unwrap()].max), "{kind}");
            assert_eq!(b.get(y.unwrap()), Some(b.params()[y.unwrap()].max), "{kind}");
            let mut shown: Vec<usize> = cards(&b).iter().flat_map(|(_, ids)| ids.iter().copied()).collect();
            shown.extend(sync(&b).map(|(_, _, beats)| beats));
            shown.sort_unstable();
            shown.dedup();
            assert_eq!(shown, (0..n).collect::<Vec<_>>(), "{kind} shows every dial");
        }
        let mut c = Builtin::new("Chorus").unwrap();
        flip_sync(&mut c);
        assert_eq!(synced(&c, 0), 10, "a synced chorus shows its rate in beats");
    }
}
