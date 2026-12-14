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

pub const DIVS: [u32; 8] = [1, 2, 4, 8, 16, 32, 64, 128];
/// Leave space for 1/128 triplet lines even in a narrow arranger.
pub const MIN_BARS: f32 = 0.125;

impl Feel {
    pub const ALL: [Self; 3] = [Self::Straight, Self::Triplet, Self::Dotted];

    fn icon(self) -> crate::kit::Icon {
        use crate::kit::icon;
        match self {
            Self::Straight => icon::GRID_STRAIGHT,
            Self::Triplet => icon::GRID_TRIPLET,
            Self::Dotted => icon::GRID_DOTTED,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Straight => "Straight",
            Self::Triplet => "Triplet",
            Self::Dotted => "Dotted",
        }
    }
}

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
        Feel::ALL.into_iter().flat_map(|feel| DIVS.into_iter().map(move |div| Grid { div, feel })).collect()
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

/// Durations retain the current feel. The command IDs still accept complete
/// values like grid-128T for shortcuts and scripts.
pub fn divisions(current: Grid) -> rune_ui::PopupMenu {
    DIVS.into_iter().fold(rune_ui::PopupMenu::new(), |m, div| {
        let grid = Grid { div, ..current };
        m.item(rune_ui::PopupItem::new(format!("grid-{}", grid.id()), format!("1/{div}")).checked(div == current.div))
    })
}

pub fn menu(current: Grid) -> rune_ui::PopupMenu {
    Feel::ALL.into_iter().fold(divisions(current).separator(), |m, feel| {
        m.item(rune_ui::PopupItem::new(format!("grid-feel-{}", feel.name()), feel.name()).checked(feel == current.feel))
    })
}

pub fn feel_selector(current: Feel, compact: bool, set: fn(&mut crate::app::State, Feel)) -> rune_ui::El {
    let key = if compact { "snap" } else { "quantize" };
    let color = if compact { crate::theme::AMBER() } else { crate::theme::VIOLET() };
    rune_ui::row().gap(if compact { 1.0 } else { 3.0 }).children(Feel::ALL.into_iter().map(|feel| {
        let name = feel.name();
        crate::kit::icon_chip(&format!("{key}-feel-{name}"), feel.icon(), (!compact).then_some(name), current == feel,
            color, format!("{name} grid"), if compact { 24.0 } else { 88.0 })
            .h(if compact { 22.0 } else { 24.0 })
            .help(name)
            .on_press(move |s: &mut crate::app::State| set(s, feel))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_icons_keep_accessible_names_and_full_division_range() {
        let mut s = crate::app::State::new();
        s.grid.div = 128;
        let mut rt = crate::cursor::window(s);
        let mut clock = 0.5;
        for feel in Feel::ALL {
            let name = feel.name();
            let key = format!("snap-feel-{name}");
            let control = rt.elements().into_iter().find(|e| e.key.as_ref() == Some(&key)).unwrap();
            assert_eq!(control.label, Some(format!("{name} grid")));
            assert_eq!(control.role, "switch");
            assert_eq!(&control.rect[2..], &[24., 22.]);
            crate::cursor::click_with(&mut rt, key.as_str(), Default::default(), &mut clock);
            assert_eq!(rt.state.grid, Grid { div: 128, feel });
        }
    }

    /// Exercise a live theme change and multiple display scales on a real
    /// renderer. Set DAW_QA_GRID_DIR to keep the compact and labeled samples.
    #[test]
    #[ignore = "requires a GPU and switches the process-wide theme"]
    fn grid_svg_theme_contrast() {
        use crate::{app::State, kit, theme::*};
        use rune_ui::{AppSpec, Cx, El, row};

        fn view(s: &State, cx: &mut Cx<State>) -> El {
            crate::app::theme_for(s, cx);
            row().w_full().h_full().center().gap(12.).fill(PANEL())
                .child(feel_selector(s.grid.feel, true, |_, _| {}))
                .child(feel_selector(s.grid.feel, false, |_, _| {}))
                .child(kit::unavailable(kit::icon_chip("disabled-grid", Feel::Dotted.icon(), None, false, AMBER(), "Dotted grid", 24.), "Disabled"))
        }

        let size = (430., 56.);
        let mut ui = AppSpec::new("Snap icons", size, State::new, view).with_state(State::new())
            .headless_stepper(rune_ui::tooling::HeadlessStepperConfig::default()).unwrap();
        for scale in [1., 1.25, 1.5, 2.] {
            ui.resize(size, scale).unwrap();
            for (theme, light) in [(daw_core::Theme::Dark, false), (daw_core::Theme::Light, true)] {
                for selected in Feel::ALL {
                    ui.runtime_mut().update(|s, tx| {
                        s.settings.theme = theme;
                        s.grid.feel = selected;
                        tx.instant();
                    });
                    ui.step_frames(3).unwrap();
                    let image = ui.read_rgba_buffer().unwrap();
                    assert_eq!(image.bytes[1] > 128, light);
                    for feel in Feel::ALL {
                        let key = format!("snap-feel-{}", feel.name());
                        let [x, y, w, h] = crate::cursor::rect(ui.runtime(), &key);
                        // Compare foreground pixels with the face, excluding
                        // borders, shadows and surrounding controls.
                        let green = |dx: usize, dy: usize| image.bytes[(dy * image.width as usize + dx) * 4 + 1];
                        let face = green(((x + 2.) * scale) as usize, ((y + h * 0.5) * scale) as usize);
                        let mut ink = 0;
                        for j in ((y + 2.) * scale).round() as usize..((y + h - 2.) * scale).round() as usize {
                            for i in ((x + 3.) * scale).round() as usize..((x + w - 3.) * scale).round() as usize {
                                if green(i, j).abs_diff(face) >= 56 { ink += 1; }
                            }
                        }
                        assert!(ink as f32 > 20. * scale * scale, "{theme:?} {scale}x {feel:?} selected {selected:?}: {ink} contrasting pixels");
                    }
                    if selected == Feel::Triplet && let Some(dir) = std::env::var_os("DAW_QA_GRID_DIR") {
                        std::fs::create_dir_all(&dir).unwrap();
                        let path = std::path::PathBuf::from(dir).join(format!("grid-{theme:?}-{scale}x.png"));
                        let file = std::fs::File::create(path).unwrap();
                        let mut png = png::Encoder::new(file, image.width, image.height);
                        png.set_color(png::ColorType::Rgba);
                        png.write_header().unwrap().write_image_data(&image.bytes).unwrap();
                    }
                }
            }
        }
    }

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
    fn the_finest_triplet_fits_on_a_narrow_timeline() {
        let tempo = Tempo::default();
        let grid = Grid::parse("128T").unwrap();
        let step = grid.step(&tempo, 0.0, 360.0 / MIN_BARS as f64, 12.0);
        assert_eq!(step, Step::Qn(1.0 / 48.0));
        assert_eq!(Grid::parse("128.").unwrap().qn(), 3.0 / 64.0);
        assert_eq!(Grid::parse("64").unwrap().qn(), 1.0 / 16.0);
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
