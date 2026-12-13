//! The plugins' editors: the app's own, drawn by rune in a window of their own inside the
//! host's, changing the effect through its parameters as the host sees them.

#[cfg(target_os = "macos")]
mod cocoa;
mod meters;
pub(crate) mod pace;
#[cfg(windows)]
mod win32;
#[cfg(all(unix, not(target_os = "macos")))]
mod x11;

pub(crate) use crate::effect::ParamEdit;
use crate::effect::{Kind, Watch, What};
use daw_core::TrackId;
use daw_core::fx::Builtin;
use daw_dsp::nam::About;
use daw_gui::fx_host::FxHost;
use daw_gui::fx_kit::{GAP, HEAD_H};
use daw_gui::fx_ui::FxUi;
use daw_gui::kit::Gesture;
use daw_gui::theme::{AMBER_TEXT, NAME, PANEL, SMALL, TEXT};
use rune_plugin::{AppSpec, Cx, El, ScrollSpec, TextEdit, col, row, text};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

#[cfg(target_os = "macos")]
use cocoa as platform;
#[cfg(windows)]
use win32 as platform;
#[cfg(all(unix, not(target_os = "macos")))]
use x11 as platform;

pub(crate) use platform::Window;
#[cfg(all(unix, not(target_os = "macos")))]
pub(crate) use x11::{fds, service};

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
    /// When the values and meters were last brought up to date.
    ticked: Option<std::time::Instant>,
    /// Where the capture or impulse to play is among the parameters, the built-in one played
    /// by its key, and what a capture says about itself.
    asset: Option<usize>,
    file: Option<PathBuf>,
    capture: Option<Result<About, String>>,
}

impl View {
    fn new(params: Rc<dyn Params>) -> View {
        let kind = params.kind();
        let values: Vec<f64> = (0..kind.params.len()).map(|pos| params.get(pos)).collect();
        let builtin = kind.with_values(&params.template(), &values);
        let ui = FxUi::default();
        let meters = meters::Meters::new(params.rate(), ui.analyser);
        let asset = kind.params.iter().position(|p| matches!(p.what, What::Asset { .. }));
        let mut v = View { params, kind, values, builtin, ui, spare: TextEdit::default(), notice: None, touched: Vec::new(), before: None, heard: None, meters, busy: false, popup: None, ticked: None, asset, file: None, capture: None };
        v.follow_file();
        v
    }

    /// The built-in file the asset parameter picks, by its key: none for its first choice.
    fn file_now(&self) -> Option<PathBuf> {
        let pos = self.asset?;
        let v = self.values[pos];
        let name = (v >= 0.5).then(|| self.kind.params[pos].text(v))?;
        Some(match self.builtin {
            Builtin::Amp(_) => daw_assets::models::key(&name),
            _ => daw_assets::impulses::key(&name),
        })
    }

    /// Keep the file played, and what its capture says, in step with the parameters.
    fn follow_file(&mut self) -> bool {
        let file = self.file_now();
        if file == self.file {
            return false;
        }
        self.capture = file.as_deref().filter(|_| matches!(self.builtin, Builtin::Amp(_))).map(|p| {
            let text = daw_assets::models::text(p).ok_or_else(|| format!("{} isn't built in", p.display()))?;
            daw_dsp::nam::Model::parse(text).map(|m| About::of(&m)).map_err(|e| e.to_string())
        });
        self.file = file;
        true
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
            self.follow_file();
        }
        let now = std::time::Instant::now();
        let dt = self.ticked.replace(now).map_or(0.0, |t| (now - t).as_secs_f32().min(0.25));
        let eq = matches!(self.builtin, Builtin::Eq(_));
        // A pointer resting on the display grabs after a while: keep drawing to see it out.
        self.busy |= eq && self.ui.hovered("eq").is_some() && !self.ui.fx_view.hover_grab;
        daw_gui::editors::eq::follow_grab(&mut self.ui, eq, self.meters.output(), dt) || changed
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
            self.follow_file();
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

    fn fx_file(&self, _: Option<TrackId>, _: usize) -> Option<&Path> {
        self.file.as_deref()
    }

    fn set_fx_file(&mut self, _: Option<TrackId>, _: usize, path: Option<&Path>) -> Result<(), String> {
        let pos = self.asset.ok_or("this effect plays no file")?;
        let What::Asset { names } = &self.kind.params[pos].what else { return Err("this effect plays no file".into()) };
        let at = match path {
            None => 0,
            Some(p) => {
                let name = daw_assets::models::name(p).or_else(|| daw_assets::impulses::name(p)).ok_or_else(|| format!("{} isn't built into the plugin", p.display()))?;
                names.iter().position(|n| n == name).ok_or_else(|| format!("{name} isn't one this effect plays"))?
            }
        };
        let v = at as f64;
        if self.values[pos] != v {
            for e in [ParamEdit::Begin(pos), ParamEdit::Set(pos, v), ParamEdit::End(pos)] {
                self.params.edit(e);
            }
            self.values[pos] = v;
        }
        self.follow_file();
        if let Some(Ok(about)) = &self.capture {
            let mut starts = [None; daw_core::fx::AMP_KNOBS];
            for (start, knob) in starts.iter_mut().zip(&about.knobs) {
                *start = Some(knob.start);
            }
            self.change_builtin(None, 0, "Load capture", Gesture::Step, |b| {
                if let Builtin::Amp(a) = b {
                    for (k, start) in a.knobs.iter_mut().zip(starts) {
                        *k = start.unwrap_or(*k);
                    }
                }
            });
        }
        Ok(())
    }

    fn about_capture(&self, path: &Path) -> Result<About, String> {
        match &self.capture {
            Some(about) if self.file.as_deref() == Some(path) => about.clone(),
            _ => Err(format!("{} isn't loaded", path.display())),
        }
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
    let body = daw_gui::editors::view(v, None, 0, &v.builtin);
    let editor = daw_gui::kit::scroll_bar(col().key("fx-editor").w_full().h_full().padding(14.0).fill(PANEL()).scroll(ScrollSpec::default()).child(body));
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

/// Draw the frame `slot` asked for, telling it what comes next, and give the cursor to show.
fn draw(ui: &mut rune_plugin::embed::LayerHost<View>, slot: &pace::Slot) -> rune_plugin::Cursor {
    ui.runtime_mut().update_if(|v, _| v.refresh());
    let f = ui.frame();
    slot.drew(f.animating || ui.runtime().state.busy, f.wake_after_secs);
    ui.runtime().cursor()
}

/// Keep this library loaded from now on: rune leaves threads running in it (the shared GPU
/// device's among them) that can't be joined, and they'd crash once the host unloaded it.
#[cfg(unix)]
fn pin() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        let mut info: libc::Dl_info = std::mem::zeroed();
        if libc::dladdr(pin as *const std::ffi::c_void, &mut info) != 0 && !info.dli_fname.is_null() {
            libc::dlopen(info.dli_fname, libc::RTLD_NOW | libc::RTLD_NODELETE);
        }
    });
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
        self.scale.get().unwrap_or_else(|| platform::scale_of(std::ptr::null_mut()))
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
            self.scale.set(Some(platform::scale_of(parent)));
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

    /// Take the host's scale, saying whether it was taken: on macOS sizes are in points, and
    /// the window follows its screen's scale itself.
    pub(crate) fn set_scale(&self, scale: f32) -> bool {
        if cfg!(target_os = "macos") {
            return false;
        }
        self.scale.set(Some(scale));
        if let Some(w) = self.window.borrow().as_ref() {
            w.set_scale(scale);
        }
        true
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
    fn eq_delta_only_sends_temporary_monitor_changes() {
        let p = fake("EQ");
        let mut v = View::new(p.clone());
        v.listen(None, 0, |b| {
            if let Builtin::Eq(e) = b { e.spectral_delta = true; }
        });
        v.unlisten();
        let events = p.sent.borrow();
        assert_eq!(events.len(), 2);
        assert!(events.iter().all(|e| matches!(e, ParamEdit::Hear(..))));
        assert!(matches!(v.builtin, Builtin::Eq(e) if !e.spectral_delta));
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
            assert!(keys.iter().any(|k| k == "fx-display"), "{} draws the app's editor", kind.name);
        }
    }

    #[test]
    fn picking_a_built_in_capture_or_impulse_sets_its_parameter() {
        let p = fake("Amp");
        let mut v = View::new(p.clone());
        assert!(v.fx_file(None, 0).is_none(), "an amp starts with no capture");
        let pos = p.kind.params.iter().position(|q| q.id == crate::effect::CAPTURE).unwrap();
        v.set_fx_file(None, 0, Some(&daw_assets::models::key("Granophyre"))).unwrap();
        assert!(p.sent.borrow().contains(&ParamEdit::End(pos)));
        assert_eq!(p.kind.params[pos].text(p.get(pos)), "Granophyre");
        let about = v.about_capture(&daw_assets::models::key("Granophyre")).unwrap();
        assert_eq!(about.knobs.len(), 8, "its knobs show");
        let Builtin::Amp(a) = v.builtin else { panic!() };
        assert_eq!(a.knobs[0], about.knobs[0].start, "starting where the capture says");

        let cab = fake("Cab");
        let mut c = View::new(cab.clone());
        assert!(c.fx_file(None, 0).is_some(), "a cab starts on the app's impulse");
        c.set_fx_file(None, 0, None).unwrap();
        assert!(c.fx_file(None, 0).is_none(), "and can make its own");
        assert!(c.set_fx_file(None, 0, Some(Path::new("elsewhere.wav"))).is_err(), "files from disk aren't played here");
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

    #[test]
    fn resting_on_the_eq_freezes_it_to_grab_a_peak() {
        let p = fake("EQ");
        let mut rt = rune_plugin::App::new(spec()).init(move || View::new(p)).headless_runtime(SIZE, rune_plugin::Env::new(true, 1.0));
        rt.frame(0.0);
        let r = rt.elements().iter().find(|e| e.key.as_deref() == Some("fx-display")).map(|e| e.rect).expect("the display");
        rt.pointer_move(r[0] + r[2] * 0.5, r[1] + r[3] * 0.5);
        let mut t = 0.0;
        for _ in 0..8 {
            std::thread::sleep(std::time::Duration::from_millis(200));
            rt.update(|v, _| {
                v.refresh();
            });
            t += 0.2;
            rt.frame(t);
        }
        assert!(rt.state.ui.fx_view.hover_grab, "after resting a moment it freezes to grab");
    }
}
