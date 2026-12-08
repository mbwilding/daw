//! An editor's view on macOS: an `NSView` inside the one the host gives, backed by a
//! `CAMetalLayer` rune draws into, AppKit's events passed on from the view's methods, and frames
//! signalled to the main run loop when there's something to show (`pace`, timed by a
//! `CVDisplayLink`). Sizes are in points, as hosts give them on macOS.
//!
//! Type-checked and linted from Windows but not yet run on a Mac.

use super::pace::{self, Slot};
use super::{Params, View, spec};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel};
use objc2::{ClassType, msg_send, sel};
use objc2_app_kit::{NSAutoresizingMaskOptions, NSCursor, NSEvent, NSEventModifierFlags, NSTrackingArea, NSView};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use rune_plugin::embed::LayerHost;
use rune_plugin::{Cursor, Key, KeyEvent, Mods, PhysicalInput};
use std::cell::RefCell;
use std::ffi::{CString, c_void};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

/// Points a mouse wheel's line moves, as rune's own windows have it.
const NOTCH: f32 = 40.0;
const IVAR: &std::ffi::CStr = c"dawInner";

#[repr(C)]
struct SourceContext {
    version: isize,
    info: *mut c_void,
    retain: *const c_void,
    release: *const c_void,
    copy_description: *const c_void,
    equal: *const c_void,
    hash: *const c_void,
    schedule: *const c_void,
    cancel: *const c_void,
    perform: unsafe extern "C" fn(*mut c_void),
}

type Output = unsafe extern "C" fn(*mut c_void, *const c_void, *const c_void, u64, *mut u64, *mut c_void) -> i32;

#[allow(non_upper_case_globals)]
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFRunLoopCommonModes: *const c_void;
    fn CFRunLoopGetMain() -> *mut c_void;
    fn CFRunLoopSourceCreate(alloc: *const c_void, order: isize, context: *mut SourceContext) -> *mut c_void;
    fn CFRunLoopAddSource(run_loop: *mut c_void, source: *mut c_void, mode: *const c_void);
    fn CFRunLoopSourceSignal(source: *mut c_void);
    fn CFRunLoopSourceInvalidate(source: *mut c_void);
    fn CFRunLoopWakeUp(run_loop: *mut c_void);
    fn CFRelease(cf: *const c_void);
}

#[link(name = "CoreVideo", kind = "framework")]
unsafe extern "C" {
    fn CVDisplayLinkCreateWithActiveCGDisplays(out: *mut *mut c_void) -> i32;
    fn CVDisplayLinkSetOutputCallback(link: *mut c_void, callback: Option<Output>, context: *mut c_void) -> i32;
    fn CVDisplayLinkStart(link: *mut c_void) -> i32;
    fn CVDisplayLinkStop(link: *mut c_void) -> i32;
    fn CVDisplayLinkRelease(link: *mut c_void);
}

#[link(name = "QuartzCore", kind = "framework")]
unsafe extern "C" {}

/// Hosts give sizes in points on macOS: the view follows its screen's scale itself.
pub(crate) fn scale_of(_: *mut c_void) -> f32 {
    1.0
}

/// A source on the main run loop that draws one editor's frame when signalled.
struct Source {
    source: *mut c_void,
    main: *mut c_void,
}

// SAFETY: signalling a source and waking a run loop are thread-safe in CoreFoundation.
unsafe impl Send for Source {}
unsafe impl Sync for Source {}

impl Source {
    fn post(&self) {
        unsafe {
            CFRunLoopSourceSignal(self.source);
            CFRunLoopWakeUp(self.main);
        }
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        unsafe { CFRelease(self.source) };
    }
}

unsafe extern "C" fn perform(info: *mut c_void) {
    let cell = info as *const RefCell<Inner>;
    if let Some(cell) = unsafe { cell.as_ref() }
        && let Ok(mut inner) = cell.try_borrow_mut()
    {
        inner.draw();
    }
}

/// The view class, registered once under a name of this library's own: the CLAP and the VST3
/// are copies of one library, and a host may load both.
fn view_class() -> &'static AnyClass {
    static CLASS: OnceLock<usize> = OnceLock::new();
    let at = *CLASS.get_or_init(|| {
        let name = CString::new(format!("DawEditorView{:x}", view_class as *const () as usize)).unwrap_or_default();
        if let Some(found) = AnyClass::get(&name) {
            return found as *const AnyClass as usize;
        }
        let Some(mut b) = ClassBuilder::new(&name, NSView::class()) else { return NSView::class() as *const AnyClass as usize };
        b.add_ivar::<usize>(IVAR);
        unsafe {
            b.add_method(sel!(isFlipped), yes as extern "C-unwind" fn(_, _) -> _);
            b.add_method(sel!(acceptsFirstResponder), yes as extern "C-unwind" fn(_, _) -> _);
            b.add_method(sel!(acceptsFirstMouse:), first_mouse as extern "C-unwind" fn(_, _, _) -> _);
            b.add_method(sel!(viewDidChangeBackingProperties), changed as extern "C-unwind" fn(_, _));
            b.add_method(sel!(viewDidMoveToWindow), changed as extern "C-unwind" fn(_, _));
            let event = on_event as extern "C-unwind" fn(_, _, _);
            for s in [
                sel!(mouseDown:),
                sel!(mouseUp:),
                sel!(mouseDragged:),
                sel!(mouseMoved:),
                sel!(mouseEntered:),
                sel!(mouseExited:),
                sel!(rightMouseDown:),
                sel!(rightMouseUp:),
                sel!(rightMouseDragged:),
                sel!(scrollWheel:),
                sel!(keyDown:),
                sel!(keyUp:),
                sel!(flagsChanged:),
            ] {
                b.add_method(s, event);
            }
        }
        b.register() as *const AnyClass as usize
    });
    unsafe { &*(at as *const AnyClass) }
}

/// The editor a view of ours carries, while it does.
fn inner_of(this: &AnyObject) -> Option<&RefCell<Inner>> {
    let ivar = this.class().instance_variable(IVAR)?;
    let at = unsafe { *ivar.load::<usize>(this) };
    unsafe { (at as *const RefCell<Inner>).as_ref() }
}

extern "C-unwind" fn yes(_: &AnyObject, _: Sel) -> Bool {
    Bool::YES
}

extern "C-unwind" fn first_mouse(_: &AnyObject, _: Sel, _: *mut AnyObject) -> Bool {
    Bool::YES
}

extern "C-unwind" fn changed(this: &AnyObject, _: Sel) {
    if let Some(cell) = inner_of(this) {
        let inner = cell.try_borrow();
        if let Ok(inner) = inner {
            inner.slot.want();
        }
    }
}

extern "C-unwind" fn on_event(this: &AnyObject, sel: Sel, ev: &NSEvent) {
    let handled = inner_of(this).and_then(|c| c.try_borrow_mut().ok()).is_some_and(|mut inner| inner.event(sel, ev));
    // Keys the editor doesn't take go on up to the host, for its own shortcuts.
    if !handled && (sel == sel!(keyDown:) || sel == sel!(keyUp:)) {
        unsafe {
            if sel == sel!(keyDown:) {
                let _: () = msg_send![super(this, NSView::class()), keyDown: ev];
            } else {
                let _: () = msg_send![super(this, NSView::class()), keyUp: ev];
            }
        }
    }
}

fn mods_of(flags: NSEventModifierFlags) -> Mods {
    let cmd = flags.contains(NSEventModifierFlags::Command);
    Mods { shift: flags.contains(NSEventModifierFlags::Shift), cmd, alt: flags.contains(NSEventModifierFlags::Option), ctrl: flags.contains(NSEventModifierFlags::Control), logo: cmd }
}

/// The key rune knows for macOS virtual key `code`, beyond those that type text.
fn key_of(code: u16) -> Option<Key> {
    Some(match code {
        36 | 76 => Key::Enter,
        53 => Key::Escape,
        51 => Key::Backspace,
        117 => Key::Delete,
        48 => Key::Tab,
        123 => Key::Left,
        124 => Key::Right,
        125 => Key::Down,
        126 => Key::Up,
        115 => Key::Home,
        119 => Key::End,
        116 => Key::PageUp,
        121 => Key::PageDown,
        _ => return None,
    })
}

// The resize cursors still work, if no longer the newest.
#[allow(deprecated)]
fn ns_cursor(c: Cursor) -> Retained<NSCursor> {
    match c {
        Cursor::Pointer => NSCursor::pointingHandCursor(),
        Cursor::Text => NSCursor::IBeamCursor(),
        Cursor::Grab | Cursor::Move | Cursor::AllScroll => NSCursor::openHandCursor(),
        Cursor::Grabbing => NSCursor::closedHandCursor(),
        Cursor::NotAllowed => NSCursor::operationNotAllowedCursor(),
        Cursor::ResizeColumn | Cursor::ResizeEw | Cursor::ResizeE | Cursor::ResizeW => NSCursor::resizeLeftRightCursor(),
        Cursor::ResizeRow | Cursor::ResizeNs | Cursor::ResizeN | Cursor::ResizeS => NSCursor::resizeUpDownCursor(),
        Cursor::Crosshair | Cursor::Cell => NSCursor::crosshairCursor(),
        _ => NSCursor::arrowCursor(),
    }
}

struct Inner {
    ui: LayerHost<View>,
    slot: Arc<Slot>,
    view: Retained<NSView>,
    layer: Retained<AnyObject>,
    points: (f32, f32),
    scale: f32,
    mods: Mods,
    cursor: Cursor,
    inside: bool,
}

pub(crate) struct Window {
    view: Retained<NSView>,
    inner: *mut RefCell<Inner>,
    source: Arc<Source>,
    slot: Arc<Slot>,
}

impl Window {
    /// Open inside the host's `NSView` `parent`, `points` big.
    ///
    /// # Safety
    /// `parent` must be a live `NSView`, outliving the one returned, and this the main thread.
    pub(crate) unsafe fn open(parent: *mut c_void, params: Rc<dyn Params>, points: (u32, u32), _: f32) -> Result<Window, String> {
        super::pin();
        let parent = unsafe { (parent as *const NSView).as_ref() }.ok_or("no view to open in")?;
        let points = (points.0.max(1) as f32, points.1.max(1) as f32);
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(points.0 as f64, points.1 as f64));
        let view: Retained<NSView> = unsafe {
            let made: *mut AnyObject = msg_send![view_class(), alloc];
            let made: *mut AnyObject = msg_send![made, initWithFrame: frame];
            Retained::from_raw(made as *mut NSView).ok_or("couldn't make the editor's view")?
        };
        let metal = AnyClass::get(c"CAMetalLayer").ok_or("there's no Metal here")?;
        let layer: Retained<AnyObject> = unsafe { msg_send![metal, layer] };
        let scale = parent.window().map_or(1.0, |w| w.backingScaleFactor()) as f32;
        unsafe {
            let _: () = msg_send![&*layer, setContentsScale: scale as f64];
            let _: () = msg_send![&*view, setLayer: &*layer];
        }
        view.setWantsLayer(true);
        view.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
        parent.addSubview(&view);
        unsafe {
            const OPTIONS: usize = 0x01 | 0x02 | 0x80 | 0x200 | 0x400;
            let area: *mut AnyObject = msg_send![NSTrackingArea::class(), alloc];
            let area: *mut AnyObject = msg_send![area, initWithRect: NSRect::ZERO, options: OPTIONS, owner: &*view, userInfo: std::ptr::null_mut::<AnyObject>()];
            if let Some(area) = Retained::from_raw(area as *mut NSTrackingArea) {
                view.addTrackingArea(&area);
            }
        }
        let mut context = SourceContext {
            version: 0,
            info: std::ptr::null_mut(),
            retain: std::ptr::null(),
            release: std::ptr::null(),
            copy_description: std::ptr::null(),
            equal: std::ptr::null(),
            hash: std::ptr::null(),
            schedule: std::ptr::null(),
            cancel: std::ptr::null(),
            perform,
        };
        let fail = |view: &NSView, e: String| {
            view.removeFromSuperview();
            Err(e)
        };
        let posts = Arc::new(OnceLock::<Arc<Source>>::new());
        let to = posts.clone();
        let post: pace::Post = Box::new(move || to.get().inspect(|s| s.post()).is_some());
        let slot = Slot::new(post, params.changes());
        let state = View::new(params);
        let wake = slot.clone();
        // SAFETY: the layer lives as long as the host, which `Drop` lets go of first.
        let made = unsafe { LayerHost::from_core_animation_layer(Retained::as_ptr(&layer) as *mut c_void, &spec(), state, points, scale, true, Arc::new(move || wake.want())) };
        let mut ui = match made {
            Ok(ui) => ui,
            Err(e) => return fail(&view, e),
        };
        super::menus_inside(ui.runtime_mut());
        let inner = Box::into_raw(Box::new(RefCell::new(Inner { ui, slot: slot.clone(), view: view.clone(), layer, points, scale, mods: Mods::default(), cursor: Cursor::Default, inside: false })));
        context.info = inner.cast();
        let source = unsafe { CFRunLoopSourceCreate(std::ptr::null(), 0, &mut context) };
        if source.is_null() {
            drop(unsafe { Box::from_raw(inner) });
            return fail(&view, "couldn't make a run loop source for the editor's frames".into());
        }
        let source = Arc::new(Source { source, main: unsafe { CFRunLoopGetMain() } });
        unsafe { CFRunLoopAddSource(source.main, source.source, kCFRunLoopCommonModes) };
        let _ = posts.set(source.clone());
        if let Some(ivar) = view_class().instance_variable(IVAR) {
            let obj: &AnyObject = &view;
            unsafe { *ivar.load_ptr::<usize>(obj) = inner as usize };
        }
        pace::add(slot.clone());
        Ok(Window { view, inner, source, slot })
    }

    pub(crate) fn set_pixels(&self, (w, h): (u32, u32)) {
        self.view.setFrameSize(NSSize::new(w.max(1) as f64, h.max(1) as f64));
        self.slot.want();
    }

    pub(crate) fn set_scale(&self, _: f32) {}

    pub(crate) fn show(&self, on: bool) {
        self.view.setHidden(!on);
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        pace::remove(&self.slot);
        unsafe { CFRunLoopSourceInvalidate(self.source.source) };
        if let Some(ivar) = view_class().instance_variable(IVAR) {
            let obj: &AnyObject = &self.view;
            unsafe { *ivar.load_ptr::<usize>(obj) = 0 };
        }
        self.view.removeFromSuperview();
        drop(unsafe { Box::from_raw(self.inner) });
    }
}

impl Inner {
    /// Follow the view's size and its screen's scale.
    fn follow_size(&mut self) {
        let size = self.view.bounds().size;
        let points = (size.width.max(1.0) as f32, size.height.max(1.0) as f32);
        let scale = self.view.window().map_or(self.scale, |w| w.backingScaleFactor() as f32);
        if points != self.points || scale != self.scale {
            self.points = points;
            self.scale = scale;
            unsafe {
                let _: () = msg_send![&*self.layer, setContentsScale: scale as f64];
            }
            self.ui.resize(points, scale);
        }
    }

    fn draw(&mut self) {
        self.follow_size();
        let cursor = super::draw(&mut self.ui, &self.slot);
        if cursor != self.cursor {
            self.cursor = cursor;
            if self.inside {
                ns_cursor(cursor).set();
            }
        }
    }

    fn rt(&mut self) -> &mut rune_plugin::Runtime<View> {
        self.ui.runtime_mut()
    }

    /// Hand AppKit's event `ev`, sent as `sel`, to rune, saying whether it was taken.
    fn event(&mut self, sel: Sel, ev: &NSEvent) -> bool {
        let mods = mods_of(ev.modifierFlags());
        if mods != self.mods {
            self.mods = mods;
            self.rt().physical_input(PhysicalInput::Modifiers(mods));
        }
        let p = self.view.convertPoint_fromView(ev.locationInWindow(), None);
        let (x, y) = (p.x as f32, p.y as f32);
        if sel == sel!(mouseDown:) {
            if let Some(w) = self.view.window() {
                w.makeFirstResponder(Some(&self.view));
            }
            self.rt().pointer_down(x, y);
        } else if sel == sel!(mouseUp:) {
            self.rt().pointer_up(x, y);
        } else if sel == sel!(mouseMoved:) || sel == sel!(mouseDragged:) || sel == sel!(rightMouseDragged:) || sel == sel!(mouseEntered:) {
            if !self.inside {
                self.inside = true;
                ns_cursor(self.cursor).set();
            }
            self.rt().pointer_move(x, y);
        } else if sel == sel!(mouseExited:) {
            self.inside = false;
            self.rt().pointer_leave();
        } else if sel == sel!(rightMouseDown:) {
            self.rt().secondary_down(x, y);
        } else if sel == sel!(rightMouseUp:) {
            self.rt().secondary_up(x, y);
        } else if sel == sel!(scrollWheel:) {
            let unit = if ev.hasPreciseScrollingDeltas() { 1.0 } else { NOTCH };
            let (dx, dy) = (ev.scrollingDeltaX() as f32 * unit, ev.scrollingDeltaY() as f32 * unit);
            self.rt().wheel_xy(x, y, dx, dy);
        } else if sel == sel!(keyDown:) {
            if let Some(key) = key_of(ev.keyCode()) {
                self.rt().key(KeyEvent { key, mods });
            } else if mods.cmd || mods.ctrl {
                let letter = ev.charactersIgnoringModifiers().map(|s| s.to_string()).and_then(|s| s.chars().next()).filter(|c| c.is_ascii_alphabetic());
                let Some(c) = letter.filter(|_| mods.cmd) else { return false };
                self.rt().key(KeyEvent { key: Key::Command(c.to_ascii_lowercase()), mods });
            } else {
                // The arrows and function keys come as private use characters.
                let typed: String = ev.characters().map(|s| s.to_string()).unwrap_or_default().chars().filter(|c| !c.is_control() && !('\u{F700}'..='\u{F8FF}').contains(c)).collect();
                if typed.is_empty() {
                    return false;
                }
                self.rt().key(KeyEvent { key: Key::Text(typed), mods });
            }
        } else if sel == sel!(keyUp:) {
            return key_of(ev.keyCode()).is_some();
        } else if sel != sel!(flagsChanged:) {
            return false;
        }
        self.slot.want();
        true
    }
}

/// The display's refresh, from a `CVDisplayLink` that runs while the frames thread does.
pub(crate) struct Clock {
    link: *mut c_void,
}

/// Refreshes counted by the display link, for the frames thread to wait on.
static TICKS: (Mutex<u64>, Condvar) = (Mutex::new(0), Condvar::new());

unsafe extern "C" fn tick(_: *mut c_void, _: *const c_void, _: *const c_void, _: u64, _: *mut u64, _: *mut c_void) -> i32 {
    let (count, ready) = &TICKS;
    if let Ok(mut c) = count.lock() {
        *c = c.wrapping_add(1);
    }
    ready.notify_all();
    0
}

impl pace::Vblank for Clock {
    fn new() -> Clock {
        let mut link = std::ptr::null_mut();
        unsafe {
            if CVDisplayLinkCreateWithActiveCGDisplays(&mut link) != 0 || link.is_null() {
                return Clock { link: std::ptr::null_mut() };
            }
            CVDisplayLinkSetOutputCallback(link, Some(tick), std::ptr::null_mut());
            CVDisplayLinkStart(link);
        }
        Clock { link }
    }

    fn wait(&mut self) {
        let (count, ready) = &TICKS;
        let Ok(c) = count.lock() else { return std::thread::sleep(pace::FRAME) };
        if self.link.is_null() {
            drop(c);
            return pace::sleep_to_tick(pace::FRAME);
        }
        let seen = *c;
        // A display asleep sends nothing: fall back to 60 Hz rather than stall.
        let _ = ready.wait_timeout_while(c, Duration::from_millis(50), |c| *c == seen);
    }
}

impl Drop for Clock {
    fn drop(&mut self) {
        if !self.link.is_null() {
            unsafe {
                CVDisplayLinkStop(self.link);
                CVDisplayLinkRelease(self.link);
            }
        }
    }
}
