//! The plugins' editors: the app's own, drawn by rune in a window of their own inside the
//! host's, changing the effect through its parameters as the host sees them.

mod meters;
pub(crate) mod pace;
mod win32;

pub(crate) use crate::effect::ParamEdit;
use crate::effect::{Kind, Watch};
use daw_core::TrackId;
use daw_core::fx::Builtin;
use daw_gui::fx_host::FxHost;
use daw_gui::fx_kit::{GAP, HEAD_H};
use daw_gui::fx_ui::FxUi;
use daw_gui::kit::Gesture;
use daw_gui::theme::{AMBER_TEXT, NAME, PANEL, SMALL, TEXT};
use rune_plugin::{AppSpec, Cx, El, ScrollSpec, TextEdit, col, row, text};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub(crate) use win32::Window;

/// The editor's size before the host asks for another, and the smallest it goes, in points.
const SIZE: (f32, f32) = (920.0, 600.0);
const SMALLEST: (f32, f32) = (560.0, 400.0);

/// Where an editor reads its effect's parameters, and where the changes made in it go.
pub(crate) trait Params {
    fn kind(&self) -> &'static Kind;
    /// A count that moves whenever the values change.
    fn changes(&self) -> pace::Changes;
    /// Parameter `pos`'s plain value.
    fn get(&self, pos: usize) -> f64;
    /// The settings beyond the parameters.
    fn template(&self) -> Builtin {
        self.kind().default
    }
    /// Change the settings beyond the parameters.
    fn set_template(&self, b: Builtin);
    /// The sample rate the effect runs at.
    fn rate(&self) -> f64 {
        48_000.0
    }
    fn edit(&self, e: ParamEdit);
    /// What the audio thread says about the sound, where the editor can reach it.
    fn watch(&self) -> Option<&Watch> {
        None
    }
}

/// An open editor's state: the effect as its parameters make it, and what the app's editors
/// keep while shown.
pub(crate) struct View {
    params: Rc<dyn Params>,
    kind: &'static Kind,
    values: Vec<f64>,
    builtin: Builtin,
    ui: FxUi<View>,
    spare: TextEdit,
    notice: Option<String>,
    /// The parameters the gesture under way has begun on, and the values before it.
    touched: Vec<usize>,
    /// The values and the other settings as a gesture found them.
    before: Option<(Vec<f64>, Builtin)>,
    /// The parameters listening changed, with the values to put back.
    heard: Option<Vec<(usize, f64)>>,
    meters: meters::Meters,
    /// Something shown is still moving: draw again.
    pub(crate) busy: bool,
    popup: Option<rune_plugin::PopupMenuRequest>,
}

impl View {
    fn new(params: Rc<dyn Params>) -> View {
        let kind = params.kind();
        let values: Vec<f64> = (0..kind.params.len()).map(|pos| params.get(pos)).collect();
        let builtin = kind.with_values(&params.template(), &values);
        let ui = FxUi::default();
        let meters = meters::Meters::new(params.rate(), ui.analyser);
        View { params, kind, values, builtin, ui, spare: TextEdit::default(), notice: None, touched: Vec::new(), before: None, heard: None, meters, busy: false, popup: None }
    }

    /// Bring the values up to date with the host's and the meters with the sound, saying
    /// whether any value changed.
    fn refresh(&mut self) -> bool {
        let params = self.params.clone();
        self.busy = params.watch().is_some_and(|w| self.meters.follow(w, self.ui.analyser, params.rate(), &self.ui.fx_lives));
        let mut changed = false;
        for (pos, v) in self.values.iter_mut().enumerate() {
            let now = self.params.get(pos);
            if *v != now {
                *v = now;
                changed = true;
            }
        }
        if changed {
            self.builtin = self.kind.with_values(&self.params.template(), &self.values);
        }
        changed
    }

    /// The values `b` makes, keeping those it doesn't hold.
    fn values_for(&self, b: &Builtin) -> Vec<f64> {
        let mut next = self.values.clone();
        self.kind.fill_values(b, &mut next);
        next
    }

    fn end_gesture(&mut self) {
        for pos in self.touched.drain(..) {
            self.params.edit(ParamEdit::End(pos));
        }
        self.before = None;
    }

    fn cancel_gesture(&mut self) {
        if let Some((before, template)) = self.before.take() {
            for &pos in &self.touched {
                if self.values[pos] != before[pos] {
                    self.params.edit(ParamEdit::Set(pos, before[pos]));
                }
            }
            if self.params.template() != template {
                self.params.set_template(template);
            }
            self.builtin = self.kind.with_values(&template, &before);
            self.values = before;
        }
        self.end_gesture();
    }
}

impl FxHost for View {
    fn ui(&self) -> &FxUi<Self> {
        &self.ui
    }

    fn ui_mut(&mut self) -> &mut FxUi<Self> {
        &mut self.ui
    }

    fn builtin(&self, _: Option<TrackId>, _: usize) -> Option<&Builtin> {
        Some(&self.builtin)
    }

    fn open_fx(&self) -> Option<(Option<TrackId>, usize)> {
        Some((None, 0))
    }

    fn fx_id(&self, _: Option<TrackId>, _: usize) -> Option<u32> {
        Some(0)
    }

    fn change_builtin(&mut self, _: Option<TrackId>, _: usize, _: &str, g: Gesture, f: impl FnOnce(&mut Builtin)) {
        if g == Gesture::Cancel {
            return self.cancel_gesture();
        }
        let mut b = self.builtin;
        f(&mut b);
        let next = self.values_for(&b);
        if self.before.is_none() && g != Gesture::Step {
            self.before = Some((self.values.clone(), self.params.template()));
        }
        if self.kind.with_values(&self.builtin, &next) != b {
            self.params.set_template(b);
        }
        for (pos, (&now, &was)) in next.iter().zip(&self.values).enumerate() {
            if now == was {
                continue;
            }
            if !self.touched.contains(&pos) {
                self.params.edit(ParamEdit::Begin(pos));
                self.touched.push(pos);
            }
            self.params.edit(ParamEdit::Set(pos, now));
        }
        self.values = next;
        self.builtin = b;
        if matches!(g, Gesture::Commit | Gesture::Step) {
            self.end_gesture();
        }
    }

    fn listen(&mut self, _: Option<TrackId>, _: usize, f: impl FnOnce(&mut Builtin)) {
        let mut b = self.builtin;
        f(&mut b);
        let next = self.values_for(&b);
        let heard = self.heard.get_or_insert_with(Vec::new);
        for (pos, (&now, &was)) in next.iter().zip(&self.values).enumerate() {
            if now != was {
                if !heard.iter().any(|&(p, _)| p == pos) {
                    heard.push((pos, was));
                }
                self.params.edit(ParamEdit::Hear(pos, now));
            }
        }
        self.values = next;
        self.builtin = b;
    }

    fn listening(&self) -> bool {
        self.heard.is_some()
    }

    fn unlisten(&mut self) {
        let Some(heard) = self.heard.take() else { return };
        for (pos, v) in heard {
            self.params.edit(ParamEdit::Hear(pos, v));
            self.values[pos] = v;
        }
        self.builtin = self.kind.with_values(&self.params.template(), &self.values);
    }

    fn reset_loudness(&mut self) {
        self.meters.reset_loudness();
    }

    fn pause_loudness(&mut self, on: bool) {
        self.meters.pause_loudness(on);
    }

    fn spare_edit(&mut self) -> &mut TextEdit {
        &mut self.spare
    }

    fn notice(&mut self, text: String) {
        self.notice = Some(text);
    }

    fn frame(&self, _: Option<TrackId>, _: usize, display: El, bar: El, cards: El) -> El {
        let head = row().h(HEAD_H).gap(10.0).center_y().child(text(self.kind.name).font(NAME).color(TEXT())).child(bar);
        let notice = self.notice.as_deref().map(|n| text(n.to_string()).font(SMALL).color(AMBER_TEXT()));
        col().grow(1.0).min_w(0.0).gap(GAP).child(head).child(display).child(cards).children(notice)
    }
}

impl Drop for View {
    fn drop(&mut self) {
        if let Some(w) = self.params.watch() {
            self.meters.close(w);
        }
    }
}

fn view(v: &View, cx: &mut Cx<View>) -> El {
    daw_gui::typing::mirror(v.ui.typing.as_ref());
    daw_gui::fx_kit::show_rate(v.params.rate() as u32);
    cx.foreground(TEXT());
    if let Some(size) = cx.layout_size("fx-display") {
        v.ui.fx_lives.size.set(size);
    }
    if let Some(size) = cx.layout_size("fx-editor") {
        v.ui.fx_lives.room.set(size);
    }
    v.ui.fx_lives.graph.set([0.0, -60.0, 0.0]);
    let body = daw_gui::editors::view(v, None, 0, &v.builtin).unwrap_or_else(|| v.frame(None, 0, rune_plugin::el(), rune_plugin::el(), daw_gui::fx_kit::knob_row(v, &v.builtin, None, 0)));
    let editor = col().key("fx-editor").w_full().h_full().padding(14.0).fill(PANEL()).scroll(ScrollSpec::default()).child(body);
    rune_plugin::el().w_full().h_full().child(editor).children(daw_gui::popup::layer(v))
}

impl daw_gui::popup::Popups for View {
    fn popup(&self) -> Option<&rune_plugin::PopupMenuRequest> {
        self.popup.as_ref()
    }

    fn set_popup(&mut self, request: Option<rune_plugin::PopupMenuRequest>) {
        self.popup = request;
    }
}

/// Menus open inside the editor: it has no window of its own to open them from.
fn menus_inside(rt: &mut rune_plugin::Runtime<View>) {
    rt.set_in_window_popup_menus(true);
    rt.set_on_popup_menu(Some(daw_gui::popup::open::<View>));
}

fn spec() -> AppSpec<View> {
    AppSpec::new("daw", SIZE, || unreachable!("an editor's state comes from its plugin"), view)
}

/// A plugin's editor as the host sees it: its size and scale, and its window while open.
#[derive(Default)]
pub(crate) struct Editor {
    points: Cell<Option<(f32, f32)>>,
    scale: Cell<Option<f32>>,
    window: RefCell<Option<Window>>,
}

impl Editor {
    fn scale(&self) -> f32 {
        self.scale.get().unwrap_or_else(|| win32::scale_of(std::ptr::null_mut()))
    }

    /// Its size in pixels.
    pub(crate) fn pixels(&self) -> (u32, u32) {
        let (w, h) = self.points.get().unwrap_or(SIZE);
        let s = self.scale();
        ((w * s).round() as u32, (h * s).round() as u32)
    }

    /// The smallest it goes, in pixels.
    pub(crate) fn smallest(&self) -> (u32, u32) {
        let s = self.scale();
        ((SMALLEST.0 * s).round() as u32, (SMALLEST.1 * s).round() as u32)
    }

    /// Open inside the host's window `parent`.
    ///
    /// # Safety
    /// `parent` must be a live window on this thread, kept until [`Self::close`].
    pub(crate) unsafe fn open(&self, parent: *mut std::ffi::c_void, params: Rc<dyn Params>) -> bool {
        self.close();
        if self.scale.get().is_none() {
            self.scale.set(Some(win32::scale_of(parent)));
        }
        match unsafe { Window::open(parent, params, self.pixels(), self.scale()) } {
            Ok(w) => {
                *self.window.borrow_mut() = Some(w);
                true
            }
            Err(_) => false,
        }
    }

    pub(crate) fn close(&self) {
        drop(self.window.borrow_mut().take());
    }

    pub(crate) fn set_scale(&self, scale: f32) {
        self.scale.set(Some(scale));
        if let Some(w) = self.window.borrow().as_ref() {
            w.set_scale(scale);
        }
    }

    pub(crate) fn set_pixels(&self, (w, h): (u32, u32)) {
        let s = self.scale();
        self.points.set(Some((w as f32 / s, h as f32 / s)));
        if let Some(win) = self.window.borrow().as_ref() {
            win.set_pixels((w, h));
        }
    }

    pub(crate) fn show(&self, on: bool) {
        if let Some(w) = self.window.borrow().as_ref() {
            w.show(on);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effect::kinds;
    use std::sync::Arc;
    use std::sync::atomic::AtomicU32;

    /// Parameters kept here, with every change the editor sends.
    struct Fake {
        kind: &'static Kind,
        values: RefCell<Vec<f64>>,
        sent: RefCell<Vec<ParamEdit>>,
        changes: Arc<AtomicU32>,
        template: Cell<Builtin>,
    }

    impl Params for Fake {
        fn kind(&self) -> &'static Kind {
            self.kind
        }
        fn changes(&self) -> pace::Changes {
            pace::Changes::Count(self.changes.clone(), Default::default())
        }
        fn get(&self, pos: usize) -> f64 {
            self.values.borrow()[pos]
        }
        fn template(&self) -> Builtin {
            self.template.get()
        }
        fn set_template(&self, b: Builtin) {
            self.template.set(b);
        }
        fn edit(&self, e: ParamEdit) {
            if let ParamEdit::Set(pos, v) | ParamEdit::Hear(pos, v) = e {
                self.values.borrow_mut()[pos] = v;
            }
            self.sent.borrow_mut().push(e);
        }
    }

    fn fake(name: &str) -> Rc<Fake> {
        let kind = kinds().iter().find(|k| k.name == name).unwrap();
        Rc::new(Fake { kind, values: RefCell::new(kind.params.iter().map(|p| p.default).collect()), sent: RefCell::new(Vec::new()), changes: Default::default(), template: Cell::new(kind.default) })
    }

    #[test]
    fn a_drag_is_one_gesture_on_each_parameter_it_moves() {
        let p = fake("Compressor");
        let mut v = View::new(p.clone());
        let threshold = p.kind.params.iter().position(|q| q.name == "Threshold").unwrap();
        let index = daw_gui::fx_kit::param_named(&v.builtin, "Threshold").unwrap();
        for (g, db) in [(Gesture::Begin, -20.0), (Gesture::Update, -24.0), (Gesture::Commit, -30.0)] {
            v.change_builtin(None, 0, "", g, |b| b.set(index, db));
        }
        assert_eq!(*p.sent.borrow(), [ParamEdit::Begin(threshold), ParamEdit::Set(threshold, -20.0), ParamEdit::Set(threshold, -24.0), ParamEdit::Set(threshold, -30.0), ParamEdit::End(threshold)]);
        assert_eq!(v.builtin.get(index), Some(-30.0));

        p.sent.borrow_mut().clear();
        v.change_builtin(None, 0, "", Gesture::Begin, |b| b.set(index, -10.0));
        v.change_builtin(None, 0, "", Gesture::Cancel, |_| {});
        assert_eq!(*p.sent.borrow(), [ParamEdit::Begin(threshold), ParamEdit::Set(threshold, -10.0), ParamEdit::Set(threshold, -30.0), ParamEdit::End(threshold)]);
        assert_eq!(v.builtin.get(index), Some(-30.0));
    }

    #[test]
    fn listening_changes_the_sound_alone_and_puts_it_back() {
        let p = fake("De-esser");
        let mut v = View::new(p.clone());
        v.listen(None, 0, |b| {
            if let Builtin::DeEsser(d) = b {
                d.listen = true;
            }
        });
        assert!(v.listening() && matches!(v.builtin, Builtin::DeEsser(d) if d.listen));
        v.unlisten();
        assert!(!v.listening() && matches!(v.builtin, Builtin::DeEsser(d) if !d.listen));
        assert!(p.sent.borrow().iter().all(|e| matches!(e, ParamEdit::Hear(..))));
    }

    #[test]
    fn every_kind_draws_its_editor() {
        for kind in kinds() {
            let p = fake(kind.name);
            let mut rt = rune_plugin::App::new(spec()).init(move || View::new(p)).headless_runtime(SIZE, rune_plugin::Env::new(true, 1.0));
            menus_inside(&mut rt);
            rt.frame(0.0);
            rt.frame(1.0 / 60.0);
            let keys: Vec<String> = rt.elements().iter().filter_map(|e| e.key.clone()).collect();
            assert!(keys.iter().any(|k| k == "fx-editor"), "{}", kind.name);
            let drawn_here = daw_gui::editors::view(&View::new(fake(kind.name)), None, 0, &kind.default).is_some();
            assert_eq!(keys.iter().any(|k| k == "fx-display"), drawn_here, "{}", kind.name);
        }
    }

    #[test]
    fn a_dropdown_opens_in_the_editor_and_its_pick_reaches_the_host() {
        let p = fake("Compressor");
        let style = p.kind.params.iter().position(|q| q.name == "Style").unwrap();
        let fake = p.clone();
        let mut rt = rune_plugin::App::new(spec()).init(move || View::new(fake)).headless_runtime(SIZE, rune_plugin::Env::new(true, 1.0));
        menus_inside(&mut rt);
        let mut t = 0.0;
        let mut settle = |rt: &mut rune_plugin::Runtime<View>| {
            for _ in 0..4 {
                t += 1.0 / 60.0;
                rt.frame(t);
            }
        };
        let mut press = |rt: &mut rune_plugin::Runtime<View>, at: [f32; 4]| {
            let (x, y) = (at[0] + at[2] / 2.0, at[1] + at[3] / 2.0);
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            settle(rt);
        };
        rt.frame(0.0);
        let face = rt.elements().iter().find(|e| e.label.as_deref() == Some("Clean")).map(|e| e.rect).expect("the style dropdown");
        press(&mut rt, face);
        assert!(rt.state.popup.is_some(), "the menu opened in the editor");
        let items: Vec<(String, [f32; 4])> = rt.elements().iter().filter_map(|e| Some((e.key.as_deref()?.strip_prefix("popup-item-")?.to_owned(), e.rect))).collect();
        assert!(items.len() > 1, "with its choices: {items:?}");
        press(&mut rt, items[1].1);
        assert!(rt.state.popup.is_none(), "picking closes it");
        let sent = p.sent.borrow();
        assert!(sent.iter().any(|e| matches!(e, ParamEdit::Set(pos, v) if *pos == style && *v != p.kind.params[style].default)), "and the pick reached the host: {sent:?}");
    }

    #[test]
    fn a_setting_beyond_the_parameters_reaches_the_effect_and_stays() {
        let p = fake("Compressor");
        let mut v = View::new(p.clone());
        let pulse = |b: Builtin| match b {
            Builtin::Compressor(c) => c.side.pulse,
            _ => 0.0,
        };
        let set = |to: f32| move |b: &mut Builtin| {
            if let Builtin::Compressor(c) = b {
                c.side.pulse = to;
            }
        };
        v.change_builtin(None, 0, "", Gesture::Step, set(0.5));
        assert_eq!(pulse(p.template.get()), 0.5, "the pulse length reached the effect");
        let threshold = p.kind.params.iter().position(|q| q.name == "Threshold").unwrap();
        p.values.borrow_mut()[threshold] = -40.0;
        assert!(v.refresh());
        assert_eq!(pulse(v.builtin), 0.5, "and stays when the host moves a parameter");

        v.change_builtin(None, 0, "", Gesture::Begin, set(2.0));
        assert_eq!(pulse(p.template.get()), 2.0);
        v.change_builtin(None, 0, "", Gesture::Cancel, |_| {});
        assert_eq!((pulse(p.template.get()), pulse(v.builtin)), (0.5, 0.5), "a cancelled gesture puts it back");
    }
}
