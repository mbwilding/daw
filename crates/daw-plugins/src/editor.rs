//! The plugins' editors: a window of their own inside the host's, drawn by rune. For now each
//! shows its effect's parameters as they stand; the app's own editors come later.

mod pace;
mod win32;

use crate::effect::{Kind, Shared};
use rune_plugin::{AppSpec, Cx, El, ScrollSpec, TextStyle, col, oklch, row, text};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicU32;

pub(crate) use win32::Window;

/// The editor's size before the host asks for another, and the smallest it goes, in points.
const SIZE: (f32, f32) = (480.0, 360.0);
const SMALLEST: (f32, f32) = (240.0, 160.0);

/// Where an editor reads the parameters from: the plugin's own values (CLAP), or a VST3
/// controller's, from 0 to 1, with a count it moves on each change.
pub(crate) enum Source {
    Shared(Arc<Shared>),
    Normalised(&'static Kind, Rc<RefCell<Vec<f64>>>, Arc<AtomicU32>),
}

impl Source {
    fn kind(&self) -> &'static Kind {
        match self {
            Source::Shared(s) => s.kind,
            Source::Normalised(k, ..) => k,
        }
    }

    fn changes(&self) -> pace::Changes {
        match self {
            Source::Shared(s) => pace::Changes::Shared(s.clone()),
            Source::Normalised(.., c) => pace::Changes::Count(c.clone()),
        }
    }

    /// Bring `values` up to date, saying whether any changed.
    fn fill(&self, values: &mut [f64]) -> bool {
        let mut changed = false;
        let mut put = |slot: &mut f64, v: f64| {
            if *slot != v {
                *slot = v;
                changed = true;
            }
        };
        match self {
            Source::Shared(s) => values.iter_mut().enumerate().for_each(|(i, slot)| put(slot, s.get(i))),
            Source::Normalised(k, n, _) => values.iter_mut().zip(k.params.iter().zip(n.borrow().iter())).for_each(|(slot, (p, &n))| put(slot, p.denormalise(n))),
        }
        changed
    }
}

#[derive(Default)]
pub(crate) struct View {
    kind: Option<&'static Kind>,
    values: Vec<f64>,
}

impl View {
    fn new(source: &Source) -> View {
        let kind = source.kind();
        let mut values = vec![f64::NAN; kind.params.len()];
        source.fill(&mut values);
        View { kind: Some(kind), values }
    }
}

const BAR: f32 = 120.0;

fn view(v: &View, _: &mut Cx<View>) -> El {
    let Some(kind) = v.kind else { return col() };
    let rows = kind.params.iter().zip(&v.values).map(|(p, &x)| {
        row().key(format!("param-{}", p.id)).w_full().h(22.0).gap(10.0).items_center()
            .child(text(p.name.as_str()).grow(1.0).min_w(0.0).color(oklch(0.78, 0.01, 265.0)))
            .child(row().w(BAR).h(4.0).radius(2.0).fill(oklch(0.3, 0.02, 265.0))
                .child(row().w(BAR * p.normalise(x) as f32).h_full().radius(2.0).fill(oklch(0.7, 0.13, 220.0))))
            .child(text(p.text(x)).w(90.0).color(oklch(0.95, 0.0, 0.0)))
    });
    col().key("root").w_full().h_full().padding(16.0).gap(12.0).fill(oklch(0.18, 0.02, 265.0))
        .child(text(kind.name).font(TextStyle::new(18.0, 600.0)))
        .child(col().key("params").w_full().grow(1.0).min_h(0.0).gap(2.0).scroll(ScrollSpec::default()).children(rows))
}

fn spec() -> AppSpec<View> {
    AppSpec::new("daw", SIZE, View::default, view)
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
    pub(crate) unsafe fn open(&self, parent: *mut std::ffi::c_void, source: Source) -> bool {
        self.close();
        if self.scale.get().is_none() {
            self.scale.set(Some(win32::scale_of(parent)));
        }
        match unsafe { Window::open(parent, source, self.pixels(), self.scale()) } {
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
