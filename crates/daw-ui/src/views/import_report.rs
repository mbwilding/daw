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
            else if s.catalog.of(slot.format).any(|p| p.id == r.id) { "installed" } else { "not in catalog" };
        rows.push(format!("{owner} • {} ({}) • {status} • {state}", slot.name, slot.format.label()));
    });
    rows
}

fn close(s: &mut State) { s.report_open = false; }

pub fn view(s: &State) -> El {
    let list = col().key("report-entries").max_h(360.0).w_full().gap(6.0).scroll(ScrollSpec::default())
        .children(rows(s).into_iter().map(|row| text(row).font(BODY).color(TEXT_2()).wrap().max_w(610.0)));
    let card = kit::dialog::<State>("import-report-dialog", "Import report", 660.0, 20.0)
        .gap(12.0).child(text("Import report").font(TITLE).color(TEXT())).child(list)
        .child(kit::dialog_actions([kit::text_button("report-close", "Close", Some(CYAN())).on_press(close)]));
    kit::scrim("report-scrim", card, close)
}
