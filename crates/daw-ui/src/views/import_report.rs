use crate::{app::State, kit, theme::*};
use rune_ui::{El, ScrollSpec, col, text};

pub fn rows(s: &State) -> Vec<String> {
    let Some(mut rows) = s.import_report.clone() else { return Vec::new() };
    rows.push("Current plug-in status".into());
    daw_session::report::plugins(&s.project, |owner, slot, r| {
        let state = if r.state.contains_key("reaper-raw") { "unreadable state retained" }
            else if r.state.is_empty() && r.params.is_empty() { "no saved state" } else { "saved state retained" };
        let status = if let Some(e) = s.engine.as_ref().and_then(|e| e.plugin_error(r.instance)) { e }
            else if s.engine.as_ref().is_some_and(|e| e.plugin_ref(r.instance).is_some()) { "loaded" }
            else if s.catalog.installed(slot.format, r).is_some() { "installed" } else { "not in catalog" };
        rows.push(format!("{owner} • {} ({}) • {status} • {state}", slot.name, slot.format.label()));
    });
    rows
}

fn close(s: &mut State) { s.report_open = false; }

pub fn view(s: &State) -> El {
    let mut replace = Vec::new();
    let mut check = |owner, name: &str, chain: &[daw_core::FxSlot]| {
        for (k, slot) in chain.iter().enumerate() {
            let Some(r) = &slot.plugin else { continue };
            if slot.offline || s.engine.as_ref().is_some_and(|e| e.plugin_ref(r.instance).is_some() && e.plugin_error(r.instance).is_none()) { continue }
            if s.catalog.installed(slot.format, r).is_some() && s.engine.as_ref().is_none_or(|e| e.plugin_error(r.instance).is_none()) { continue }
            let title = format!("Replace {} on {name}…", slot.name);
            replace.push(kit::text_button(&format!("report-replace-{}", replace.len()), &title, Some(AMBER()))
                .on_press_tx(move |s: &mut State, tx: &mut rune_ui::Tx| {
                    close(s);
                    s.show_fx(owner, k);
                    super::fx_chain::finish(s, super::fx_chain::FxChainUi::Replace(owner, k), tx);
                }));
        }
    };
    check(None, "Master", &s.project.master.fx);
    for t in &s.project.tracks {
        check(Some(t.id), &t.name, &t.fx);
        check(Some(t.id.input_chain()), &format!("{} input", t.name), &t.input_fx);
    }
    let list = crate::kit::scroll_bar(col().key("report-entries").max_h(360.0).w_full().gap(6.0).scroll(ScrollSpec::default())
        .children(replace)
        .children(rows(s).into_iter().map(|row| text(row).font(BODY).color(TEXT_2()).wrap().max_w(610.0))));
    let card = kit::dialog::<State>("import-report-dialog", "Import report", 660.0, 20.0)
        .gap(12.0).child(text("Import report").font(TITLE).color(TEXT())).child(list)
        .child(kit::dialog_actions([kit::text_button("report-close", "Close", Some(CYAN())).on_press(close)]));
    kit::scrim("report-scrim", card, close)
}
