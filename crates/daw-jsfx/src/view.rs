//! Running `@gfx` on the UI thread, apart from the instance the audio thread runs: it draws
//! from a copy of that instance's variables and memory, and sends back what it changed.

use crate::compile::{SLIDER1, SLIDERS};
use crate::effect::{Instance, Program};
use crate::gfx::{self, Gfx, Image, Input};
use std::collections::VecDeque;
use std::sync::Arc;

/// How much memory a view shares with the running effect when nothing says otherwise: the
/// first quarter million slots.
pub const WINDOW: usize = 1 << 18;
/// The most changes a view keeps waiting for the running effect to take.
const PENDING: usize = 1 << 16;

/// Something the drawing code wrote that the running effect should take.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    Var(u32, f64),
    Ram(u32, f64),
}

/// A running effect's variables and the start of its memory, copied a part at a time.
pub struct Snapshot {
    pub vars: Box<[f64]>,
    pub ram: Box<[f64]>,
    /// How much of `ram` the copy under way has filled.
    pub filled: usize,
    /// The last change from the view the effect had taken when the copy finished.
    pub seq: u64,
}

impl Snapshot {
    /// Room for a copy of `program`'s variables and the first `window` slots of memory.
    pub fn new(program: &Program, window: usize) -> Snapshot {
        Snapshot { vars: vec![0.0; program.var_count()].into_boxed_slice(), ram: vec![0.0; window.min(program.memory_size())].into_boxed_slice(), filled: 0, seq: 0 }
    }
}

impl Instance {
    /// Copy the next part of the effect's state into `s`, at most `chunk` memory slots, and
    /// the variables with the last part. Returns whether `s` is whole. Never allocates.
    pub fn copy_into(&self, s: &mut Snapshot, chunk: usize) -> bool {
        let len = s.ram.len().min(self.m.ram.len());
        let end = (s.filled + chunk.max(1)).min(len);
        s.ram[s.filled..end].copy_from_slice(&self.m.ram[s.filled..end]);
        s.filled = end;
        if end < len {
            return false;
        }
        let n = s.vars.len().min(self.m.vars.len());
        s.vars[..n].copy_from_slice(&self.m.vars[..n]);
        s.filled = 0;
        true
    }

    /// Take a change the drawing code made. A slider runs `@slider` before the next block.
    pub fn apply(&mut self, c: Change) {
        match c {
            Change::Var(i, v) => {
                if let Some(x) = self.m.vars.get_mut(i as usize) {
                    *x = v;
                    self.slider_due |= (SLIDER1..SLIDER1 + SLIDERS).contains(&i);
                }
            }
            Change::Ram(i, v) => {
                if let Some(x) = self.m.ram.get_mut(i as usize) {
                    *x = v;
                }
            }
        }
    }
}

/// An effect's `@gfx`, run on the UI thread against its own copy of the effect's state.
pub struct View {
    inst: Instance,
    window: usize,
    base_vars: Box<[f64]>,
    base_ram: Box<[f64]>,
    base_frame: Image,
    base_typed: VecDeque<u32>,
    seq: u64,
    pending: VecDeque<(u64, Change)>,
    out: Vec<(u64, Change)>,
    /// What the frame that asked for a menu was given, to give it again with the answer.
    asked: Option<(usize, usize, Input)>,
}

impl View {
    /// Run `@init` with drawing ready, so images and fonts it sets up are there, then bring
    /// back `state` through `@serialize`. `window` is how much memory to share.
    pub fn new(program: Arc<Program>, srate: f64, state: Option<&[u8]>, window: usize) -> View {
        let mut inst = Instance::new(program.clone(), srate);
        let mut g = Gfx::default();
        g.dirs = program.path.as_ref().and_then(|p| p.parent()).map(|d| d.to_path_buf()).into_iter().chain(program.data_dir.clone()).collect();
        g.filenames.clone_from(&program.header.filenames);
        g.preload();
        inst.m.gfx = Some(Box::new(g));
        Gfx::defaults(&mut inst.m.vars);
        inst.start(state);
        let window = window.min(inst.m.ram.len());
        let vars = inst.m.vars.len();
        View { inst, window, base_vars: vec![0.0; vars].into_boxed_slice(), base_ram: vec![0.0; window].into_boxed_slice(), base_frame: Image::default(), base_typed: VecDeque::new(), seq: 0, pending: VecDeque::new(), out: Vec::new(), asked: None }
    }

    pub fn program(&self) -> &Arc<Program> {
        self.inst.program()
    }

    /// How much memory it shares with the running effect.
    pub fn window(&self) -> usize {
        self.window
    }

    /// Set slider `n` as the host has it, for when no running effect sends its state.
    pub fn set_slider(&mut self, n: u32, v: f64) {
        self.inst.set_slider(n, v);
    }

    /// Take the running effect's state, keeping what the drawing changed that the effect
    /// hasn't taken yet.
    pub fn load(&mut self, s: &Snapshot) {
        let m = &mut self.inst.m;
        let own = gfx::OWN.start as usize..gfx::OWN.end as usize;
        for (i, (d, v)) in m.vars.iter_mut().zip(s.vars.iter()).enumerate() {
            if !own.contains(&i) {
                *d = *v;
            }
        }
        let n = s.ram.len().min(self.window);
        m.ram[..n].copy_from_slice(&s.ram[..n]);
        self.pending.retain(|&(q, _)| q > s.seq);
        for &(_, c) in &self.pending {
            match c {
                Change::Var(i, v) => m.vars[i as usize] = v,
                Change::Ram(i, v) => m.ram[i as usize] = v,
            }
        }
    }

    /// Run `@gfx` once on a `w` by `h` window. A frame that asks for a menu is undone, so it
    /// runs again with the answer: see [`Self::menu`] and [`Self::choose`].
    pub fn frame(&mut self, w: usize, h: usize, input: &Input) {
        if self.asked.is_some() {
            return;
        }
        let program = self.inst.program().clone();
        let Some(node) = program.gfx_node() else { return };
        let m = &mut self.inst.m;
        self.base_vars.copy_from_slice(&m.vars);
        self.base_ram.copy_from_slice(&m.ram[..self.window]);
        if let Some(g) = m.gfx.as_ref() {
            self.base_frame.clone_from(&g.frame);
            self.base_typed.clone_from(&g.typed);
        }
        Gfx::begin(m, w, h, input);
        node.eval(m);
        let g = m.gfx.as_mut().expect("a view draws");
        if g.menu.is_some() {
            std::mem::swap(&mut g.frame, &mut self.base_frame);
            std::mem::swap(&mut g.typed, &mut self.base_typed);
            m.vars.copy_from_slice(&self.base_vars);
            m.ram[..self.window].copy_from_slice(&self.base_ram);
            self.asked = Some((w, h, input.clone()));
            return;
        }
        let own = gfx::OWN.start as usize..gfx::OWN.end as usize;
        for (i, (now, was)) in m.vars.iter().zip(self.base_vars.iter()).enumerate().skip(crate::effect::CHANNELS) {
            if now.to_bits() != was.to_bits() && !own.contains(&i) {
                self.seq += 1;
                self.pending.push_back((self.seq, Change::Var(i as u32, *now)));
                self.out.push((self.seq, Change::Var(i as u32, *now)));
            }
        }
        for (i, (now, was)) in m.ram[..self.window].iter().zip(self.base_ram.iter()).enumerate() {
            if now.to_bits() != was.to_bits() {
                self.seq += 1;
                self.pending.push_back((self.seq, Change::Ram(i as u32, *now)));
                self.out.push((self.seq, Change::Ram(i as u32, *now)));
            }
        }
        while self.pending.len() > PENDING {
            self.pending.pop_front();
        }
    }

    /// What the drawing changed since the last call, numbered in order, for the running
    /// effect.
    pub fn take_changes(&mut self) -> impl Iterator<Item = (u64, Change)> + '_ {
        self.out.drain(..)
    }

    /// The menu the code asked for, waiting for an answer.
    pub fn menu(&self) -> Option<Vec<gfx::MenuItem>> {
        self.asked.as_ref()?;
        self.inst.m.gfx.as_ref()?.menu.as_deref().map(gfx::menu_items)
    }

    /// Answer the menu with an item's id, or 0 for none, running its frame again.
    pub fn choose(&mut self, id: usize) {
        let Some((w, h, input)) = self.asked.take() else { return };
        if let Some(g) = self.inst.m.gfx.as_mut() {
            g.menu = None;
            g.answer = Some(id);
        }
        self.frame(w, h, &input);
        if let Some(g) = self.inst.m.gfx.as_mut() {
            g.answer = None;
        }
    }

    /// What the window shows.
    pub fn image(&self) -> &Image {
        &self.inst.m.gfx.as_ref().expect("a view draws").frame
    }

    /// Whether the code asked to draw at the screen's own pixels with `gfx_ext_retina`.
    pub fn retina(&self) -> bool {
        self.inst.m.vars.get(gfx::RETINA as usize).is_some_and(|&v| v > 0.0)
    }

    /// The pointer the code asked for with `gfx_setcursor`, 0 for the usual one.
    pub fn cursor(&self) -> i32 {
        self.inst.m.gfx.as_ref().map_or(0, |g| g.cursor)
    }

    /// A variable's value by name, when the code names it.
    pub fn var(&self, name: &str) -> Option<f64> {
        self.inst.var(name)
    }
}
