//! The snap grid: a note length, straight, triplet or dotted.

use daw_core::Tempo;
use daw_core::tempo::Step;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Feel {
    #[default]
    Straight,
    Triplet,
    Dotted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grid {
    /// The note: 4 for quarters, 16 for sixteenths.
    pub div: u32,
    pub feel: Feel,
}

impl Default for Grid {
    fn default() -> Self {
        Grid { div: 16, feel: Feel::Straight }
    }
}

pub const DIVS: [u32; 5] = [2, 4, 8, 16, 32];

impl Grid {
    /// Its length in quarter notes.
    pub fn qn(self) -> f64 {
        4.0 / self.div.max(1) as f64
            * match self.feel {
                Feel::Straight => 1.0,
                Feel::Triplet => 2.0 / 3.0,
                Feel::Dotted => 1.5,
            }
    }

    pub fn label(self) -> String {
        let mark = match self.feel {
            Feel::Straight => "",
            Feel::Triplet => "T",
            Feel::Dotted => ".",
        };
        format!("1/{}{mark}", self.div)
    }

    /// Its menu id, which is also how MCP names it: "16", "8T", "4.".
    pub fn id(self) -> String {
        self.label().trim_start_matches("1/").to_string()
    }

    pub fn parse(id: &str) -> Option<Grid> {
        let id = id.trim().trim_start_matches("1/");
        let (num, feel) = if let Some(n) = id.strip_suffix(['T', 't']) {
            (n, Feel::Triplet)
        } else if let Some(n) = id.strip_suffix('.') {
            (n, Feel::Dotted)
        } else {
            (id, Feel::Straight)
        };
        let div = num.parse().ok().filter(|d| DIVS.contains(d))?;
        Some(Grid { div, feel })
    }

    /// Every grid on offer, straight, then triplets, then dotted.
    pub fn all() -> Vec<Grid> {
        [Feel::Straight, Feel::Triplet, Feel::Dotted].into_iter().flat_map(|feel| DIVS.into_iter().map(move |div| Grid { div, feel })).collect()
    }

    /// The step to snap and draw at around bar `bar` when a bar is `bar_px` points wide: this
    /// grid, made coarser until lines are at least `min_px` apart, so snapping follows the
    /// lines on screen.
    pub fn step(self, tempo: &Tempo, bar: f64, bar_px: f64, min_px: f64) -> Step {
        let den = tempo.signature(bar).1;
        let bar_qn = tempo.bar_qn(bar);
        let px = bar_px / bar_qn;
        let beat = 4.0 / den.max(1) as f64;
        let mut q = self.qn();
        while q * px < min_px && q < beat - 1e-9 {
            q *= 2.0;
        }
        if q * px >= min_px && q < bar_qn - 1e-9 {
            return Step::Qn(q);
        }
        if beat * px >= min_px && beat < bar_qn - 1e-9 {
            return Step::Qn(beat);
        }
        let mut n = 1;
        while (n as f64) * bar_px < min_px && n < 1024 {
            n *= 2;
        }
        Step::Bars(n)
    }
}

/// The grids to pick from, straight, triplet and dotted, with `current` ticked.
pub fn menu(current: Grid) -> rune_ui::PopupMenu {
    let mut m = rune_ui::PopupMenu::new();
    for (i, feel) in [Feel::Straight, Feel::Triplet, Feel::Dotted].into_iter().enumerate() {
        if i > 0 {
            m = m.separator();
        }
        for div in DIVS {
            let g = Grid { div, feel };
            let name = match feel {
                Feel::Straight => g.label(),
                Feel::Triplet => format!("1/{div} triplet"),
                Feel::Dotted => format!("1/{div} dotted"),
            };
            m = m.item(rune_ui::PopupItem::new(format!("grid-{}", g.id()), name).checked(g == current));
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grids_name_and_measure_themselves() {
        for g in Grid::all() {
            assert_eq!(Grid::parse(&g.id()), Some(g));
        }
        assert_eq!(Grid::parse("1/8T").map(|g| g.qn()), Some(1.0 / 3.0));
        assert_eq!(Grid::parse("8.").map(|g| g.qn()), Some(0.75));
        assert_eq!(Grid::parse("3"), None);
    }

    #[test]
    fn a_fine_grid_coarsens_when_zoomed_out() {
        let t = Tempo::default();
        let g = Grid::parse("16T").unwrap();
        assert!(matches!(g.step(&t, 0.0, 400.0, 12.0), Step::Qn(q) if (q - 1.0 / 6.0).abs() < 1e-9));
        assert!(matches!(g.step(&t, 0.0, 100.0, 12.0), Step::Qn(q) if (q - 2.0 / 3.0).abs() < 1e-9));
        assert_eq!(g.step(&t, 0.0, 30.0, 12.0), Step::Bars(1));
        assert_eq!(g.step(&t, 0.0, 5.0, 12.0), Step::Bars(4));
    }

    #[test]
    fn a_bar_cut_short_measures_its_grid_by_its_own_length() {
        let mut t = Tempo::default();
        t.set_signature(5.0, Some((4, 4)));
        let beats = Grid::parse("4").unwrap();
        assert_eq!(beats.step(&t, 0.0, 60.0, 12.0), Step::Qn(1.0));
        assert_eq!(beats.step(&t, 1.0, 60.0, 12.0), Step::Bars(1), "a one beat bar drawn a bar wide has no beat lines inside it");
    }
}
