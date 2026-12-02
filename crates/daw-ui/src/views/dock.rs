use super::mixer;
use crate::app::{Dock, State};
use crate::kit::{self, empty_state, icon, meter, stat, tab_bar, well};
use crate::theme::*;
use daw_engine::BANDS;
use rune_ui::{Color, El, col, el, row, text};

const SPECTRUM_H: f32 = 150.0;
const MASTER_H: f32 = 170.0;

fn hsl(h: f32, s: f32, l: f32) -> Color {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    Color { r: decode(r + m), g: decode(g + m), b: decode(b + m), a: 1.0 }
}

fn analyser(s: &State) -> El {
    let lives = &s.lives;
    let bars = row().h(SPECTRUM_H).gap(3.0).items_end().children((0..BANDS).map(|i| {
        let f = i as f32 / (BANDS - 1) as f32;
        meter::column(&lives.spectrum[i], SPECTRUM_H, hsl((20.0 - f * 190.0 + 360.0) % 360.0, 0.92, 0.62))
    }));
    let spectrum = well()
        .grow(1.0)
        .min_w(0.0)
        .gap(8.0)
        .py(12.0)
        .px(14.0)
        .child(row().justify_between().child(text("Master · Spectrum").font(SMALL).color(TEXT_2)).child(text("4096 pt · Hann").font(MONO).color(FAINT)))
        .child(bars)
        .child(row().justify_between().children(["20", "100", "500", "1k", "5k", "10k", "20k"].into_iter().map(|f| text(f).font(MONO).color(GHOST))));
    let loudness = row()
        .w(340.0)
        .gap(14.0)
        .py(12.0)
        .px(14.0)
        .radius(14.0)
        .fill(WELL)
        .border(1.0, white(0.06))
        .child(
            col()
                .grow(1.0)
                .gap(12.0)
                .child(stat("Short-term", row().gap(6.0).items_end().child(text("−∞").key("lufs").font(MONO_HUGE).color(TEXT).w(120.0).live_text(&lives.short_term)).child(text("LUFS").font(SMALL).color(FAINT))))
                .child(
                    row()
                        .gap(12.0)
                        .child(stat("Integrated", text("−∞").key("lufs-i").font(MONO_MID).color(TEXT).w(130.0).live_text(&lives.integrated)).grow(1.0))
                        .child(stat("Peak", text("−∞").key("peak").font(MONO_MID).color(TEXT).w(90.0).live_text(&lives.peak)).grow(1.0)),
                )
                .child(
                    row()
                        .gap(12.0)
                        .child(stat("Momentary", text("−∞").key("lufs-m").font(MONO_MID).color(TEXT).w(90.0).live_text(&lives.momentary)).grow(1.0))
                        .child(stat("Phase", text("+0.00").key("phase").font(MONO_MID).color(hex(0x7EEBD4)).w(90.0).live_text(&lives.correlation)).grow(1.0)),
                ),
        )
        .child(meter::stereo_labelled(&lives.master, MASTER_H, 12.0, &kit::Palette::master()));
    row().grow(1.0).min_h(0.0).gap(16.0).padding(16.0).pt(14.0).child(spectrum).child(loudness)
}

fn fx_chain(s: &State) -> El {
    let Some(t) = s.selected.and_then(|id| s.project.track(id)) else {
        return empty_state(icon::PLUG, "No track selected", "Select a track to see its FX chain.");
    };
    let fx = if t.fx.is_empty() {
        col().w(260.0).gap(6.0).padding(4.0).child(kit::caption("FX")).child(text("No plugins yet: CLAP, VST3, AU and VST hosting arrives in a later phase.").font(SMALL).color(FAINT).wrap())
    } else {
        col().gap(10.0).children(t.fx.iter().map(|f| {
            let c = mixer::format_color(f.format);
            row().h(40.0).px(12.0).gap(8.0).center_y().radius(10.0).fill(white(0.04)).border(1.0, white(0.08)).child(kit::dot(c, 7.0)).child(text(f.name.clone()).font(BODY).color(TEXT_2))
        }))
    };
    row().grow(1.0).min_h(0.0).gap(16.0).padding(14.0).child(super::instrument::panel(s, t)).child(fx)
}

fn routing(s: &State) -> El {
    let Some(t) = s.selected.and_then(|id| s.project.track(id)) else {
        return empty_state(icon::ROUTE, "No track selected", "Select a track to see where its signal goes.");
    };
    let out = t.parent.and_then(|p| s.project.track(p)).map(|p| p.name.clone()).unwrap_or_else(|| "Master".into());
    let line = |from: &str, to: String, c: Color| row().gap(10.0).center_y().child(kit::dot(c, 7.0)).child(text(from.to_string()).font(BODY).color(TEXT_2)).child(text("→").font(BODY).color(GHOST)).child(text(to).font(BODY).color(TEXT));
    let color = rgb(t.color);
    col()
        .grow(1.0)
        .gap(10.0)
        .padding(18.0)
        .child(kit::caption("Output"))
        .child(line(&t.name, out, color))
        .child(kit::caption("Sends"))
        .children(t.sends.iter().map(|snd| line(&t.name, format!("{} at {:.1} dB", s.project.track(snd.to).map(|x| x.name.as_str()).unwrap_or("?"), snd.level_db), color)))
        .children(t.sends.is_empty().then(|| text("No sends").font(SMALL).color(FAINT)))
}

pub fn view(s: &State) -> El {
    let tabs = row()
        .px(12.0)
        .pt(6.0)
        .center_y()
        .child(tab_bar(&[(Dock::Mixer, "Mixer"), (Dock::Midi, "MIDI Editor"), (Dock::Fx, "FX Chain"), (Dock::Routing, "Routing"), (Dock::Analyser, "Analyser")], s.dock, |s: &mut State, d| s.dock = d))
        .child(el().grow(1.0));
    let body = match s.dock {
        Dock::Mixer => mixer::compact(s),
        Dock::Analyser => analyser(s),
        Dock::Midi => super::piano::view(s),
        Dock::Fx => fx_chain(s),
        Dock::Routing => routing(s),
    };
    col()
        .key("docker")
        .w_full()
        .h(if s.dock == Dock::Midi { 360.0 } else { 280.0 })
        .fill(SIDE.alpha(0.84))
        .backdrop_blur(20.0)
        .shadow(-18.0, 40.0, SHADOW)
        .child(kit::hairline())
        .child(tabs)
        .child(kit::hairline())
        .child(body)
}
