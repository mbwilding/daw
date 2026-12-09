//! Help > About: the version, daw's licence, and every library daw includes with its licence.

use crate::app::State;
use crate::kit;
use crate::theme::*;
use rune_ui::{El, ScrollSpec, col, row, text};

fn spdx_links(licence: &str) -> String {
    let ids = licence.split(|c: char| c == '/' || c == '(' || c == ')' || c.is_whitespace()).filter(|w| !w.is_empty() && !matches!(*w, "OR" | "AND" | "WITH"));
    ids.map(|id| format!("https://spdx.org/licenses/{id}.html")).collect::<Vec<_>>().join("
")
}

pub fn view(selected: usize) -> El {
    let parts = crate::about::parts();
    let selected = selected.min(parts.len() - 1);
    let list = parts.iter().enumerate().fold(col().gap(2.0).padding(6.0), |l, (i, p)| {
        let on = i == selected;
        l.child(
            col()
                .key(format!("about-part-{i}"))
                .px(10.0)
                .py(6.0)
                .gap(2.0)
                .radius(8.0)
                .fill(if on { CYAN().alpha(0.1) } else { fg(0.0) })
                .hover_fill(fg(0.05))
                .role("button")
                .label(p.name)
                .on_press(move |s: &mut State| s.about = Some(i))
                .child(row().gap(6.0).child(text(p.name).font(BODY).color(TEXT()).truncate()).child(text(p.version).font(MONO).color(FAINT())))
                .child(text(if p.licence.is_empty() { "See its licence" } else { p.licence }).font(SUB).color(DIM()).truncate()),
        )
    });
    let p = &parts[selected];
    let detail = col()
        .gap(12.0)
        .padding(16.0)
        .child(text(format!("{} {}", p.name, p.version)).font(TITLE).color(TEXT()))
        .children((!p.licence.is_empty()).then(|| text(p.licence).font(SMALL).color(CYAN_TEXT())))
        .children((!p.url.is_empty()).then(|| text(format!("Source: {}", p.url)).font(SMALL).color(DIM())))
        .children(p.texts.is_empty().then(|| text(format!("This crate ships without a licence file. The standard text of its licence:
{}", spdx_links(p.licence))).font(SMALL).color(DIM()).wrap()))
        .children(p.texts.iter().map(|t| text(*t).font(MONO).color(TEXT_2()).wrap()));
    let b = crate::about::build();
    let facts = [("Commit", b.commit_label()), ("Built", format!("{} ({})", b.date, b.profile)), ("Rust", b.rustc.trim_start_matches("rustc ").to_string()), ("Target", b.target.to_string())];
    let build = facts.into_iter().fold(row().gap(16.0).flex_wrap(), |r, (name, value)| r.child(row().gap(5.0).child(text(name).font(SMALL).color(FAINT())).child(text(value).font(MONO).color(TEXT_2()))));
    let card = kit::dialog::<State>("about", "About daw", 900.0, 20.0)
        .h(640.0)
        .gap(14.0)
        .fill(PANEL().alpha(0.98))
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(12.0)
                .child(
                    col()
                        .gap(4.0)
                        .grow(1.0)
                        .min_w(0.0)
                        .child(text(format!("daw {}", b.version)).font(TITLE).color(TEXT()))
                        .child(build)
                        .child(text(format!("MIT licence. Includes {} libraries, listed with their licences.", parts.len() - 1)).font(SMALL).color(DIM())),
                )
                .child(
                    row()
                        .gap(10.0)
                        .child(kit::text_button("about-copy", "Copy build details", None).help("Copy the version, commit, build and system for a bug report").on_press_tx(|s: &mut State, tx: &mut rune_ui::Tx| {
                            tx.copy(crate::about::build().report());
                            s.notice = Some("Build details copied".into());
                        }))
                        .child(kit::text_button("about-close", "Close", Some(CYAN())).on_press(|s: &mut State| s.about = None)),
                ),
        )
        .child(
            row()
                .grow(1.0)
                .min_h(0.0)
                .gap(12.0)
                .child(kit::scroll_bar(col().key("about-list").w(280.0).h_full().radius(10.0).fill(fg(0.03)).scroll(ScrollSpec::default()).child(list)))
                .child(kit::scroll_bar(col().key(format!("about-text-{selected}")).grow(1.0).min_w(0.0).h_full().radius(10.0).fill(fg(0.03)).scroll(ScrollSpec::default()).child(detail))),
        );
    kit::scrim("about-scrim", card, |s: &mut State| s.about = None)
}
