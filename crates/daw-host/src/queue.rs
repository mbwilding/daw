//! Parameter changes between the main thread and a running plugin, both ways, without locks.

const SIZE: usize = 1024;

pub(crate) struct MainEnd {
    to_audio: rtrb::Producer<(u32, f64)>,
    from_audio: rtrb::Consumer<(u32, f64, bool)>,
}

pub(crate) struct AudioEnd {
    from_main: rtrb::Consumer<(u32, f64)>,
    to_main: rtrb::Producer<(u32, f64, bool)>,
}

pub(crate) fn pair() -> (MainEnd, AudioEnd) {
    let (to_audio, from_main) = rtrb::RingBuffer::new(SIZE);
    let (to_main, from_audio) = rtrb::RingBuffer::new(SIZE);
    (MainEnd { to_audio, from_audio }, AudioEnd { from_main, to_main })
}

impl MainEnd {
    pub fn send(&mut self, id: u32, value: f64) {
        let _ = self.to_audio.push((id, value));
    }

    pub fn received(&mut self) -> impl Iterator<Item = (u32, f64, bool)> + '_ {
        std::iter::from_fn(|| self.from_audio.pop().ok())
    }
}

impl AudioEnd {
    /// Changes from the main thread since the last block.
    pub fn next(&mut self) -> Option<(u32, f64)> {
        self.from_main.pop().ok()
    }

    /// A change the plugin made itself, for the main thread to show.
    pub fn report(&mut self, id: u32, value: f64) {
        self.report_change(id, value, false);
    }

    /// Only explicit, recordable control events may feed automation writing.
    pub fn report_change(&mut self, id: u32, value: f64, live: bool) {
        let _ = self.to_main.push((id, value, live));
    }
}
