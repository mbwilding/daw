//! The code editor panel for JS effects: the open files as tabs, the code colored by what
//! each word is, problems underlined and listed, completion and hover documentation.

use crate::app::State;
use crate::code::Doc;
use crate::kit::{self, text_button};
use crate::theme::*;
use daw_jsfx::lang::{self, ItemKind, Kind, Severity};
use rune_kit::CodeEditor;
use rune_ui::{Color, El, LineFill, PointerEvent, Shape, Span, TextStyle, Tx, col, el, row, text};

/// The scroll view the code sits in.
pub const SCROLL: &str = "code-scroll";
/// The element the code editor and what floats over it sit in.
pub const AREA: &str = "code-area";
pub const STYLE: TextStyle = TextStyle::new(12.5, 450.0).mono();
const PAD_X: f32 = 10.0;
const PAD_Y: f32 = 8.0;
const GUTTER_PAD: f32 = 10.0;
/// How many completions show at once around the picked one.
const SHOWN: usize = 12;

/// Where line `line` (from 0) starts down the code.
pub fn line_y(line: usize) -> f32 {
    PAD_Y + line as f32 * STYLE.line_px()
}

fn char_widths() -> (f32, f32) {
    (rune_ui::text::measure("0", &[], STYLE, None).0, rune_ui::text::measure("\t", &[], STYLE, None).0)
}

/// How wide the line numbers are, as the editor lays them out.
fn gutter(text: &str) -> f32 {
    let lines = text.bytes().filter(|b| *b == b'\n').count() + 1;
    let digits = lines.to_string().len().max(2);
    (rune_ui::text::measure(&"8".repeat(digits), &[], STYLE, None).0 + 2.0 * GUTTER_PAD).ceil()
}

fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |i| i + 1)
}

/// Where byte `at` is drawn, relative to the code area: its left and its line's top.
pub(crate) fn place(text: &str, at: usize) -> (f32, f32) {
    let start = line_start(text, at);
    let line = text[..start].bytes().filter(|b| *b == b'\n').count();
    let (cw, tw) = char_widths();
    let x = text[start..at].chars().map(|c| if c == '\t' { tw } else { cw }).sum::<f32>();
    (gutter(text) + PAD_X + x, line_y(line))
}

/// How wide the code is drawn: the gutter, the padding and its longest line.
fn content_width(text: &str) -> f32 {
    let (cw, tw) = char_widths();
    let widest = text.split('\n').map(|l| l.chars().map(|c| if c == '\t' { tw } else { cw }).sum::<f32>()).fold(0.0, f32::max);
    gutter(text) + 2.0 * PAD_X + widest + 4.0 * cw
}

/// A wavy line under `x0..x1` with its middle at `y`.
fn wave(sh: Shape, x0: f32, x1: f32, y: f32, c: Color) -> Shape {
    const STEP: f32 = 2.0;
    const DEPTH: f32 = 1.5;
    let n = (((x1 - x0) / STEP).ceil() as usize).max(2);
    let points: Vec<[f32; 2]> = (0..=n).map(|i| [(x0 + i as f32 * STEP).min(x1), y + if i % 2 == 0 { -DEPTH } else { DEPTH }]).collect();
    sh.stroke(points, 1.1, c)
}

/// The byte under a point in the code area.
fn offset_at(text: &str, x: f32, y: f32) -> Option<usize> {
    let line = ((y - PAD_Y) / STYLE.line_px()).floor();
    let mut x = x - gutter(text) - PAD_X;
    if line < 0.0 || x < 0.0 {
        return None;
    }
    let start = match line as usize {
        0 => 0,
        n => text.match_indices('\n').nth(n - 1)? .0 + 1,
    };
    let (cw, tw) = char_widths();
    for (i, c) in text[start..].char_indices() {
        if c == '\n' {
            return None;
        }
        let w = if c == '\t' { tw } else { cw };
        if x < w {
            return Some(start + i);
        }
        x -= w;
    }
    None
}

#[derive(Clone, Copy)]
struct Palette {
    section: Color,
    keyword: Color,
    header: Color,
    comment: Color,
    builtin: Color,
    builtin_var: Color,
    function: Color,
    parameter: Color,
    slider: Color,
    number: Color,
    string: Color,
    operator: Color,
    preprocessor: Color,
}

impl Palette {
    fn now() -> Palette {
        Palette {
            section: accent_text(VIOLET()),
            keyword: accent_text(VIOLET()),
            header: TEXT_2(),
            comment: GHOST(),
            builtin: accent_text(CYAN()),
            builtin_var: accent_text(TEAL()),
            function: AMBER_TEXT(),
            parameter: CYAN_TEXT(),
            slider: accent_text(JS()),
            number: accent_text(ORANGE()),
            string: accent_text(AMBER()),
            operator: DIM(),
            preprocessor: accent_text(MUTE()),
        }
    }

    fn of(&self, k: Kind) -> Option<Color> {
        Some(match k {
            Kind::Section | Kind::HeaderKey => self.section,
            Kind::Keyword => self.keyword,
            Kind::HeaderText => self.header,
            Kind::Comment => self.comment,
            Kind::Builtin => self.builtin,
            Kind::BuiltinVar => self.builtin_var,
            Kind::Function => self.function,
            Kind::Parameter => self.parameter,
            Kind::Slider => self.slider,
            Kind::Number => self.number,
            Kind::String => self.string,
            Kind::Operator | Kind::Namespace => self.operator,
            Kind::Preprocessor => self.preprocessor,
            Kind::Variable => return None,
        })
    }
}

fn color(text: &str, p: &Palette) -> Vec<Span> {
    lang::tokens(text)
        .into_iter()
        .filter_map(|t| {
            let c = p.of(t.kind)?;
            Some(Span { color: Some(c), weight: (t.kind == Kind::Section).then_some(650.0), italic: t.kind == Kind::Comment, ..Span::new(t.start as usize, t.end as usize) })
        })
        .collect()
}

fn severity_color(s: Severity) -> Color {
    match s {
        Severity::Error => REC(),
        Severity::Warning => AMBER(),
    }
}

/// Underlines and line marks for the problems.
pub(crate) fn marks(d: &Doc) -> (Vec<Span>, Vec<LineFill>, Shape) {
    let text = &d.edit.text;
    let mut spans = Vec::with_capacity(d.problems.len());
    let mut waves = Shape::new();
    let mut lines: Vec<(usize, usize, bool)> = Vec::new();
    for p in &d.problems {
        let c = severity_color(p.severity);
        let (mut a, mut b) = (p.start.min(text.len()), p.end.min(text.len()));
        if a == b {
            match text[a..].chars().next().filter(|c| *c != '\n') {
                Some(ch) => b = a + ch.len_utf8(),
                None => a = text[..a].char_indices().next_back().filter(|(_, c)| *c != '\n').map_or(a, |(i, _)| i),
            }
        }
        if a < b {
            spans.push(Span { bg: Some(c.alpha(0.12)), ..Span::new(a, b) });
            let mut from = a;
            for piece in text[a..b].split_inclusive('\n') {
                let to = from + piece.trim_end_matches('\n').len();
                if to > from {
                    let ((x0, y), (x1, _)) = (place(text, from), place(text, to));
                    waves = wave(waves, x0, x1, y + STYLE.line_px() - 1.5, c);
                }
                from += piece.len();
            }
        }
        let ls = line_start(text, p.start.min(text.len()));
        let le = text[ls..].find('\n').map_or(text.len(), |i| ls + i + 1);
        let error = p.severity == Severity::Error;
        match lines.iter_mut().find(|l| l.0 == ls) {
            Some(l) => l.2 |= error,
            None => lines.push((ls, le, error)),
        }
    }
    let fills = lines
        .into_iter()
        .map(|(a, b, error)| {
            let c = if error { REC() } else { AMBER() };
            LineFill::new(a, b.max(a + 1)).bg(c.alpha(0.06)).left_bar(3.0, c).radius(0.0)
        })
        .collect();
    (spans, fills, waves)
}

pub fn view(s: &State) -> El {
    layout(s, false, 0.)
}

pub(super) fn layout(s: &State, narrow: bool, height: f32) -> El {
    let Some(d) = s.code.doc() else {
        return col()
            .w_full()
            .h_full()
            .center()
            .gap(10.0)
            .child(text("No file open in the code editor").font(SMALL).color(FAINT()))
            .child(text_button("code-new", "New JS effect", Some(JS())).on_press(|s: &mut State| report(s, State::new_js_effect)));
    };
    let tabs = row().gap(2.0).children(s.code.docs.iter().enumerate().map(|(i, doc)| {
        let on = i == s.code.active;
        let label = format!("{}{}", doc.name(), if doc.dirty() { " •" } else { "" });
        let t = row().key(format!("code-tab-{i}")).px(10.0).py(4.0).radius(5.0).child(text(label).font(SMALL).color(if on { TEXT() } else { FAINT() })).on_press(move |s: &mut State| s.show_code_doc(i));
        if on { t.fill(fg(0.08)) } else { t }
    }));
    let save = if d.read_only {
        text_button("code-save-copy", "Save a copy", Some(JS())).help("REAPER's own effects open read only: this writes yours into the app's Effects folder").on_press(|s: &mut State| s.save_code_copy())
    } else {
        text_button("code-save", "Save", d.dirty().then(JS)).help("Ctrl+S: write the file; when it compiles, every slot running it hears the new code").on_press(|s: &mut State| s.save_code())
    };
    let badge = d.read_only.then(|| text("Read only").font(TINY).color(AMBER_TEXT()));
    let bar = row()
        .gap(8.0)
        .center_y()
        .px(8.0)
        .py(6.0)
        .child(if narrow { tabs } else { kit::scroll_bar_x(tabs.key("code-tabs").grow(1.0).min_w(0.0).scroll_x()) })
        .children(badge)
        .child(text_button("code-new", "New", None).help("A new JS effect from a template in the app's Effects folder").on_press(|s: &mut State| report(s, State::new_js_effect)))
        .child(save)
        .child(text_button("code-close", "Close", None).on_press(|s: &mut State| s.close_code()));
    let failed = d.failed.as_ref().map(|e| text(format!("The last save didn't compile, so its slots still run the code before it: {e}")).key("code-failed").font(SMALL).color(accent_text(REC())).wrap().w_full().px(10.0).py(4.0));
    let code = crate::kit::scroll_bars_xy(col().key(SCROLL).grow(1.0).min_w(0.0).h_full().scroll_xy().child(editor(s, d)));
    let bar = if narrow { kit::scroll_bar_x(bar.key("code-tabs").w_full().scroll_x()) } else { bar };
    let detail = if narrow {
        let h = if d.problems.is_empty() { 34. } else { (height * 0.26).clamp(64., 180.) };
        col().child(col().grow(1.).min_h(0.).child(code)).child(problems(d).w_full().h(h))
    } else {
        row().child(code).child(problems(d))
    };
    col().w_full().grow(1.0).min_h(0.0).child(bar).child(kit::hairline()).children(failed)
        .child(detail.w_full().grow(1.).min_h(0.))
}

fn report<T>(s: &mut State, f: fn(&mut State) -> Result<T, String>) {
    if let Err(e) = f(s) {
        s.notice = Some(e);
    }
}

fn editor(s: &State, d: &Doc) -> El {
    let k = rune_kit::Kit::from_palette(rune_kit::PaletteSeed { bg: WELL(), fg: TEXT(), accent: CYAN() });
    let palette = Palette::now();
    let (spans, fills, waves) = marks(d);
    let [width, height] = s.lives.code_size.get();
    let ed = CodeEditor::new(&d.edit)
        .style(STYLE)
        .plain()
        .gutter_width(gutter(&d.edit.text))
        .rows(((height - 2.0 * PAD_Y) / STYLE.line_px()).floor().max(1.0) as usize)
        .label(d.name())
        .read_only(d.read_only)
        .highlight_spans(move |t| color(t, &palette))
        .highlight_key((generation(), is_light()))
        .spans(spans)
        .line_fills(fills)
        .on_edit(|s: &mut State| match s.code.docs.get_mut(s.code.active) {
            Some(d) => &mut d.edit,
            None => &mut s.spare_edit,
        })
        .on_key(|s: &mut State, e, _: &mut Tx| s.code_key(e))
        .on_change(|s: &mut State, _: &mut Tx| s.code_changed())
        .on_input_selection(|s: &mut State, _: &mut Tx| {
            s.code.tip = None;
            let caret = s.code.doc().map_or(0, |d| d.edit.focus);
            if s.code.popup.as_ref().is_some_and(|p| caret < p.start) {
                s.code.popup = None;
            }
        })
        .build(&k);
    col()
        .key(AREA)
        .w_full()
        .min_w(content_width(&d.edit.text).max(width))
        .min_h(height)
        .fill(WELL())
        .shape(waves)
        .on_pointer_move_local(|s: &mut State, p: PointerEvent, tx: &mut Tx| {
            let at = s.code.doc().and_then(|d| offset_at(&d.edit.text, p.x, p.y));
            s.hover_code(at, tx);
        })
        .on_hover_change(|s: &mut State, inside, _: &mut Tx| {
            if !inside {
                s.code.tip = None;
            }
        })
        .child(ed)
        .children(popup(s, d))
        .children(tip(s, d))
}

fn kind_label(k: ItemKind) -> (&'static str, Color) {
    match k {
        ItemKind::Function => ("fn", AMBER_TEXT()),
        ItemKind::Builtin => ("fn", CYAN()),
        ItemKind::Variable => ("var", TEXT_2()),
        ItemKind::BuiltinVar => ("var", TEAL()),
        ItemKind::Parameter => ("arg", CYAN_TEXT()),
        ItemKind::Slider => ("sl", JS()),
        ItemKind::Keyword => ("kw", VIOLET()),
        ItemKind::Section => ("@", VIOLET()),
        ItemKind::Header => ("hd", VIOLET()),
    }
}

fn popup(s: &State, d: &Doc) -> Option<El> {
    let p = s.code.popup.as_ref()?;
    let (x, y) = place(&d.edit.text, p.start.min(d.edit.text.len()));
    let first = p.pick.saturating_sub(SHOWN / 2).min(p.items.len().saturating_sub(SHOWN));
    let rows = p.items.iter().enumerate().skip(first).take(SHOWN).map(|(i, it)| {
        let (tag, c) = kind_label(it.kind);
        let r = row()
            .key(format!("code-item-{i}"))
            .gap(8.0)
            .px(8.0)
            .py(3.0)
            .center_y()
            .child(text(tag).font(TINY).color(c).w(24.0))
            .child(text(it.label.clone()).font(MONO).color(TEXT()))
            .child(text(it.detail.clone()).font(SMALL).color(FAINT()).truncate().grow(1.0).min_w(0.0))
            .on_press(move |s: &mut State| {
                if let Some(p) = s.code.popup.as_mut() {
                    p.pick = i;
                }
                s.accept_completion();
            });
        if i == p.pick { r.fill(fg(0.10)) } else { r }
    });
    let doc = p.items.get(p.pick).filter(|it| !it.doc.is_empty()).map(|it| col().px(8.0).py(6.0).child(kit::hairline()).child(text(it.doc.clone()).font(SMALL).color(TEXT_2()).wrap().w_full()));
    Some(
        col()
            .key("code-popup")
            .pin(Some(x), Some(y + STYLE.line_px() + 2.0), None, None)
            .w(460.0)
            .py(4.0)
            .radius(6.0)
            .fill(PANEL())
            .border(1.0, fg(0.14))
            .shadow(6.0, 18.0, SHADOW())
            .children(rows)
            .children(doc),
    )
}

fn tip(s: &State, d: &Doc) -> Option<El> {
    let t = s.code.tip.as_ref().filter(|_| s.code.popup.is_none())?;
    let (x, y) = place(&d.edit.text, t.start.min(d.edit.text.len()));
    let (head, rest) = t.text.split_once('\n').unwrap_or((&t.text, ""));
    Some(
        col()
            .key("code-tip")
            .pin(Some(x), Some(y + STYLE.line_px() + 2.0), None, None)
            .max_w(520.0)
            .gap(4.0)
            .px(10.0)
            .py(8.0)
            .radius(6.0)
            .fill(PANEL())
            .border(1.0, fg(0.14))
            .shadow(6.0, 18.0, SHADOW())
            .child(text(head.to_string()).font(MONO).color(TEXT()).wrap())
            .children((!rest.trim().is_empty()).then(|| text(rest.trim().to_string()).font(SMALL).color(TEXT_2()).wrap())),
    )
}

fn problems(d: &Doc) -> El {
    let errors = d.problems.iter().filter(|p| p.severity == Severity::Error).count();
    let warnings = d.problems.len() - errors;
    let head = match (errors, warnings) {
        (0, 0) if d.checked == d.rev => "No problems".to_string(),
        (0, 0) => "Checking…".to_string(),
        (e, w) => format!("{e} error(s), {w} warning(s)"),
    };
    let text_ = &d.edit.text;
    let (mut line, mut seen) = (1, 0);
    let rows = d.problems.iter().enumerate().take(300).map(|(i, p)| {
        let at = p.start.min(text_.len()).max(seen);
        line += text_[seen..at].bytes().filter(|b| *b == b'\n').count();
        seen = at;
        row()
            .key(format!("code-problem-{i}"))
            .gap(8.0)
            .px(8.0)
            .py(4.0)
            .radius(4.0)
            .items_start()
            .child(el().w(7.0).h(7.0).mt(4.0).radius(4.0).fill(severity_color(p.severity)))
            .child(text(line.to_string()).font(MONO).color(FAINT()).w(34.0))
            .child(text(p.message.clone()).font(SMALL).color(TEXT_2()).wrap().grow(1.0).min_w(0.0))
            .on_press(move |s: &mut State, tx: &mut Tx| s.jump_to_problem(i, tx))
    });
    col()
        .key("code-problems")
        .w(300.0)
        .h_full()
        .min_h(0.0)
        .child(text(head).font(LABEL).color(FAINT()).px(10.0).py(8.0))
        .child(crate::kit::scroll_bar(col().key("code-problem-list").grow(1.0).min_h(0.0).gap(1.0).px(4.0).scroll(rune_ui::ScrollSpec::default()).children(rows)))
}
