use super::*;
use rune_ui::Phase;
use std::borrow::Cow;

impl Style {
    pub(super) fn strength(self) -> f64 {
        match self {
            Self::Custom(p, _) => p.strength.min(100) as f64 / 100.0,
            Self::Surgical(_) => 1.0,
            Self::Natural(_) => 0.75,
        }
    }

    fn protect(self) -> bool {
        !matches!(self, Self::Custom(TimingProfile { protect: false, .. }, _))
    }
}

impl Anchor {
    pub(super) fn movement(self, amount: f64) -> f64 {
        if self.excluded { 0.0 } else { self.manual.unwrap_or(self.shift * amount) }
    }
}

impl Preview {
    pub(super) fn amount(&self, pass: &Pass) -> f64 {
        if self.mixed { pass.style.strength() } else { self.strength }
    }

    // Only publish the result once every item, including hidden passes, validates.
    fn items(&self, s: &State) -> Result<Vec<(TrackId, usize, Item)>, String> {
        if self.revision != s.history.revision() || s.recording.is_some() {
            return Err("Timing preview expired".into());
        }
        let mut groups = BTreeMap::<_, Vec<_>>::new();
        for pass in &self.passes {
            if pass.points.iter().any(|a| a.movement(self.amount(pass)) != 0.0 || (included(a) && self.amount(pass) > 0.0)) { groups.entry(pass.id).or_default().push(pass); }
        }
        let mut output = Vec::new();
        for (id, passes) in groups {
            let (track, index) = s.project.find_item(id).ok_or("Timing item missing")?;
            let mut it = s.item(ItemRef { track, index }).ok_or("Timing item missing")?.clone();
            let active = it.active_take;
            if it.takes.len() > 1 { it.separate_take_playback(); }
            for pass in passes {
                it.select_take(pass.take);
                let mut points = pass.points.clone();
                for a in &mut points { a.shift = a.movement(self.amount(pass)); }
                apply_protected(&mut it, &points, pass.material, pass.style.protect())?;
            }
            it.select_take(active);
            output.push((track, index, it));
        }
        Ok(output)
    }
}

impl Timing {
    pub(crate) fn overlay(&self, view: &mut Cow<'_, daw_core::Project>, revision: u64) {
        let Some(items) = &self.listening else { return };
        if self.preview.as_ref().is_none_or(|p| p.revision != revision) { return }
        let view = view.to_mut();
        for (id, index, item) in items {
            if let Some(old) = view.track_mut(*id).and_then(|t| t.items.get_mut(*index))
                && old.id == item.id {
                old.clone_from(item);
            }
        }
    }
}

impl State {
    pub(crate) fn cancel_timing(&mut self) {
        self.timing.scope = None;
        self.timing.selection = None;
        self.timing.preview = None;
        self.timing.drag = None;
        if self.timing.listening.take().is_some() { self.sync(); }
    }

    pub(super) fn toggle_timing_audio(&mut self) {
        if self.timing.listening.take().is_none() {
            let Some(p) = self.timing.preview.as_ref() else { return };
            match p.items(self) {
                Ok(items) => self.timing.listening = Some(items),
                Err(e) => { self.notice = Some(e); return }
            }
        }
        self.sync();
    }

    pub(super) fn refresh_timing(&mut self) {
        if self.timing.listening.take().is_some() {
            self.toggle_timing_audio();
            if self.timing.listening.is_none() { self.sync(); }
        }
    }

    pub(super) fn apply_timing(&mut self) -> Result<(), String> {
        if let Some(reason) = self.timing_changed() { return Err(format!("{reason}. Reanalyze before applying.")) }
        let p = self.timing.preview.as_ref().ok_or("No timing preview")?;
        let items = p.items(self)?;
        if items.is_empty() { return Err("No timing changes at this strength".into()); }
        let mut edits = Vec::new();
        for (track, index, it) in items {
            edits.push(Edit::set_item(&self.project, track, index, it).ok_or("Timing item changed")?);
        }
        let count = p.passes.iter().filter(|v| v.points.iter().any(included)).count();
        let listening = self.timing.listening.take();
        if let Err(e) = self.try_edit("Auto edit timing", Edit::Batch(edits)) {
            self.timing.listening = listening;
            return Err(e.to_string())
        }
        self.timing.scope = None;
        self.timing.preview = None;
        self.timing.drag = None;
        self.notice = Some(format!("Applied timing to {count} passes"));
        Ok(())
    }

    // A single correction is shared by the reference and its linked items.
    pub(super) fn change_anchor(&mut self, pass: usize, index: usize, change: impl Fn(&mut Anchor)) {
        let Some(p) = &mut self.timing.preview else { return };
        let Some(link) = p.passes.get(pass).map(|v| v.link) else { return };
        for v in p.passes.iter_mut().filter(|v| v.link == link) {
            if let Some(a) = v.points.get_mut(index) { change(a); }
        }
    }

    fn move_anchor(&mut self, pass: usize, index: usize, scale: f64, d: &Drag) {
        let Some(p) = self.timing.preview.as_ref() else { return };
        let Some(v) = p.passes.get(pass) else { return };
        let Some(a) = v.points.get(index) else { return };
        if index == 0 || index + 1 == v.points.len() { return }
        let amount = p.amount(v);
        let original = a.movement(amount);
        if d.phase == Phase::Down {
            self.timing.drag = Some((index, original));
            return
        }
        let Some((key, start)) = self.timing.drag else { return };
        if key != index { return }
        if d.dx.abs() >= 2.0 {
            let left = v.points[index-1];
            let right = v.points[index+1];
            let reserve = if v.style.protect() { BEFORE + AFTER } else { 0.0 };
            let l = a.at - left.at - reserve;
            let r = right.at - a.at - reserve;
            if l >= MIN_GAP && r >= MIN_GAP {
                let lo = (left.movement(amount) - l/2.0).max(right.movement(amount) - r);
                let hi = (left.movement(amount) + l).min(right.movement(amount) + r/2.0);
                if lo <= hi {
                    let shift = (start + d.dx as f64 * scale).clamp(lo, hi);
                    self.change_anchor(pass, index, |a| { a.manual = Some(shift); a.excluded = false; });
                }
            }
        } else if d.phase == Phase::Up {
            self.change_anchor(pass, index, |a| a.excluded = !a.excluded);
        }
        if d.phase == Phase::Up {
            self.timing.drag = None;
            self.refresh_timing();
        }
    }

    fn insert_anchor(&mut self, pass: usize, at: f64) {
        let Some(p) = &mut self.timing.preview else { return };
        let Some(v) = p.passes.get(pass) else { return };
        let i = v.points.partition_point(|a| a.at < at);
        if i == 0 || i >= v.points.len() { return }
        if at - v.points[i-1].at < MIN_GAP || v.points[i].at - at < MIN_GAP {
            self.notice = Some("An attack or boundary is already here".into());
            return
        }
        let link = v.link;
        for v in p.passes.iter_mut().filter(|v| v.link == link) {
            v.points.insert(i, Anchor { at, shift: 0.0, manual: Some(0.0), pin: Pin::Manual, excluded: false });
        }
        self.refresh_timing();
    }

    pub(crate) fn timing_handles(&self, item: &Item, x: f32, w: f32, top: f32, h: f32) -> Option<El> {
        let p = self.timing.preview.as_ref()?;
        if self.timing_changed().is_some() { return None }
        let (k,v) = p.passes.iter().enumerate().find(|(_,v)| v.id == item.id && v.take == item.active_take)?;
        if w <= 0.0 || h <= top { return None }
        let start = item.position;
        let scale = item.length / w as f64;
        let right = self.lives.lane_width.get();
        let mut handles = el().key(format!("timing-handles-{}", item.id.0)).absolute(0.0, top).size(w, h-top)
            .help("Double-click a missed attack to add a pin, then drag it into time")
            .on_drag(move |s: &mut State, d: &mut Drag, _| {
                if d.phase == Phase::Down && crate::kit::double(d.clicks) {
                    s.insert_anchor(k, start + d.x as f64 * scale);
                }
            });
        for (i,a) in v.points.iter().enumerate() {
            if !included(a) || i == 0 || i+1 == v.points.len() { continue }
            let shift = a.movement(p.amount(v));
            let pos = ((a.at + shift - start) / scale) as f32;
            if pos + x < -5.0 || pos + x > right + 5.0 { continue }
            let name = if a.excluded { "Excluded" } else if a.manual.is_some() { "Manual" }
                else if matches!(a.pin, Pin::Held) { "Held for review" } else { "Attack" };
            let color = if a.excluded { FAINT() } else if matches!(a.pin, Pin::Held) && a.manual.is_none() { AMBER() } else { TEAL() };
            handles = handles.child(el().key(format!("timing-pin-{}-{i}",item.id.0)).absolute(pos-4.0,0.0)
                .size(8.0,h-top).cursor(Cursor::ResizeEw)
                .child(el().size(8.0,5.0).radius(2.0).fill(color))
                .help(format!("{name}   {:+.2} ms   Drag to adjust • Click to exclude or restore", shift*1000.0))
                .on_drag(move |s: &mut State, d: &mut Drag, _| s.move_anchor(k,i,scale,d)));
        }
        Some(handles)
    }
}
