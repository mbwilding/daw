//! Layout inside the available area after a dock's header and divider.
use crate::{app::{Dock, State}, kit, popout::{self, Panel}};
use rune_ui::{El, Tx, col, row};
use super::{dock, mixer};

pub(crate) fn content(s: &State, panel: Dock, width: f32, height: f32) -> El {
    if panel == Dock::Analyzer {
        return analyzer(s, width, height);
    }
    // Most tools scroll internally. Give their controls a minimum canvas only
    // where the pane would otherwise hide a fixed header, column or footer.
    let (min_w, min_h) = match panel {
        Dock::Fx => (520., 220.),
        Dock::Console if width < 900. => (290., 420.),
        Dock::Console => (900., 270.),
        Dock::Groups => (286., 270.),
        Dock::Matrix => (242., 160.),
        Dock::Midi | Dock::Scripts | Dock::Code => (242., 204.),
        _ => (1., 1.),
    };
    let w = width.max(min_w);
    let h = height.max(min_h);
    let body = match panel {
        Dock::Groups => super::groups::layout(s, w < 660., h),
        Dock::Code => super::code::layout(s, w < 640., h),
        Dock::Console => dock::console(s, w < 900.),
        Dock::Performance => super::performance::content(s, w < 340.),
        _ => dock::body(s, panel, mixer::Geo::docked(Some([w, h]), None, s.project.tracks.len())),
    };
    if width >= min_w && height >= min_h { return body; }
    kit::scroll_bars_xy(col().key(format!("dock-overflow-{}", panel.id()))
        .grow(1.).min_h(0.).min_w(0.).w_full().scroll_xy().child(col().size(w, h).child(body)))
}

fn card(view: El, kind: Panel, name: &'static str, height: f32) -> El {
    view.h(height).on_press(move |s: &mut State, tx: &mut Tx| popout::launch(s, kind.clone(), name.into(), tx))
}

fn analyzer(s: &State, width: f32, height: f32) -> El {
    if width >= 920. { return dock::horizontal_analyzer(s, width, height); }
    // On a side keep each plot as wide as possible. A medium pane can
    // pair plots in two rows. Allocate extra height to the live plots.
    let paired = width >= 544.;
    let w = if paired { (width - 24.) * 0.5 } else { (width - 16.).max(250.) };
    let extra = (height - if paired { 424. } else { 818. }).max(0.);
    let wave_h = 190. + extra * if paired { 0.5 } else { 0.3 };
    let spectrum_h = if paired { wave_h } else { 164. + extra * 0.3 };
    let image_h = if paired { 210. + extra * 0.5 } else { 210. + extra * 0.4 };
    let meter_h = if paired { image_h } else { 214. };
    let wave = card(dock::waveform(s, w), Panel::Wave, "Master waveform", wave_h);
    let spectrum = card(dock::spectrum(s, w, s.lives.spectrum_size.get()), Panel::Spectrum, "Master spectrum", spectrum_h);
    // These two views take the outer height including the regular 12px
    // padding above and below. Use the docked correlation meter's live slot.
    let stereo = s.lives.stereo.view(w, image_h + 24., &s.lives.correlation, false, dock::color_toggle(s, false));
    let image = card(stereo, Panel::Image, "Stereo image", image_h);
    let levels = card(dock::loudness(s, w, meter_h + 24.).key("master-loudness"), Panel::Levels, "Master loudness", meter_h);
    let stack = col().key("analyzer-scroll").grow(1.).min_h(0.).min_w(0.).w_full().scroll_xy().padding(8.).gap(8.);
    kit::scroll_bars_xy(if paired {
        stack.child(row().gap(8.).child(wave).child(spectrum))
            .child(row().gap(8.).child(image).child(levels))
    } else {
        stack.child(wave).child(spectrum).child(image).child(levels)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::rect;

    fn pane(panel: Dock, width: f32, height: f32) -> rune_ui::Runtime<State> {
        let mut s = State::new();
        if panel == Dock::Midi { crate::demo::midi(&mut s); }
        s.snap_window = Some(panel);
        let mut rt = rune_ui::Runtime::new(s, |s, cx| {
            let (width, height) = cx.window_size();
            col().w_full().h_full().child(content(s, s.snap_window.unwrap(), width, height))
        }, (width, height), rune_ui::Env::new(true, 1.));
        rt.frame(0.);
        rt.frame(0.1);
        rt
    }

    #[test]
    fn analyzer_cards_reflow_from_one_to_two_to_four_columns() {
        for (w, h, columns) in [(320., 860., 1), (580., 450., 2), (1400., 262., 4)] {
            let rt = pane(Dock::Analyzer, w, h);
            let mut positions = Vec::new();
            for key in ["master-wave", "spectrum-area", "master-image", "master-loudness"] {
                let [x, y, width, height] = rect(&rt, key);
                assert!(width > 0. && height > 0. && x >= 0. && y >= 0. && x + width <= w + 1. && y + height <= h + 1.,
                    "{key} at {x},{y} {width}x{height} in {w}x{h}");
                if let Some(&(right, bottom)) = positions.last() {
                    if positions.len().is_multiple_of(columns) { assert!(y >= bottom); }
                    else { assert!(x >= right); }
                }
                positions.push((x + width, y + height));
            }
        }
    }

    #[test]
    fn docked_midi_scrolls_controls_independently_of_the_roll() {
        let mut rt = pane(Dock::Midi, 330., 720.);
        let grid = rect(&rt, "piano-grid");
        assert!(grid[2] > 200. && grid[2] < 330.);
        rt.update(|_, tx| tx.scroll_to_x("piano-tools", 1600.));
        for i in 1..=30 { rt.frame(0.1 + i as f64 / 30.); }
        let [x, _, w, _] = rect(&rt, "ghosts");
        assert!(x >= 0. && x + w <= 331., "last toolbar control {x} {w}");
        assert_eq!(rect(&rt, "piano-grid"), grid);
    }

    #[test]
    fn console_filter_and_actions_fit_a_side_pane() {
        let rt = pane(Dock::Console, 320., 660.);
        let [x, y, w, h] = rect(&rt, "console-filter");
        let [cx, cy, cw, _] = rect(&rt, "console-clear");
        assert!(x >= 0. && x + w <= 320. && cx + cw <= 320. && cy >= y + h);
    }

    #[test]
    fn side_code_editor_puts_diagnostics_below_the_document() {
        let file = daw_core::scratch::path("dock-script.jsfx");
        std::fs::write(&file, "desc:Side\n@sample\nspl0 *= 0.5;\n").unwrap();
        let mut rt = pane(Dock::Code, 320., 720.);
        rt.update(|s, _| s.open_code(&file).unwrap());
        rt.frame(0.2);
        let [_, y, width, height] = rect(&rt, "code-scroll");
        let [_, top, _, h] = rect(&rt, "code-problems");
        assert!(width >= 300. && height > 500. && y + height <= top + 1. && top + h <= 721.);
        let _ = std::fs::remove_file(file);
    }
}
