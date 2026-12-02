use crate::Peaks;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};

/// Frames per page.
pub const PAGE: usize = 1 << 15;

/// One page of interleaved stereo frames.
#[repr(transparent)]
pub struct Page(pub [f32; PAGE * 2]);

impl Page {
    fn zeroed() -> Box<Page> {
        let data: Box<[f32; PAGE * 2]> = vec![0.0f32; PAGE * 2].into_boxed_slice().try_into().expect("page size");
        // SAFETY: Page is repr(transparent) over the array.
        unsafe { Box::from_raw(Box::into_raw(data) as *mut Page) }
    }
}

enum Store {
    Memory,
    Disk(File),
}

/// Decoded audio as stereo at one sample rate, held in pages. Short files keep every page in
/// memory; long ones stream pages from a cache file as the engine asks for them.
pub struct Clip {
    pub path: PathBuf,
    pub rate: u32,
    pub source_rate: u32,
    pub source_channels: usize,
    pub peaks: Peaks,
    frames: usize,
    pages: Box<[AtomicPtr<Page>]>,
    store: Store,
    pins: AtomicUsize,
}

impl std::fmt::Debug for Clip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Clip").field("path", &self.path).field("rate", &self.rate).field("frames", &self.frames).field("streamed", &self.is_streamed()).finish()
    }
}

fn page_count(frames: usize) -> usize {
    frames.div_ceil(PAGE)
}

impl Clip {
    /// A clip held wholly in memory.
    pub fn from_planes(path: impl Into<PathBuf>, rate: u32, planes: [Vec<f32>; 2]) -> Self {
        let peaks = Peaks::build(&planes, rate);
        let frames = planes[0].len().min(planes[1].len());
        let pages: Box<[AtomicPtr<Page>]> = (0..page_count(frames))
            .map(|i| {
                let mut page = Page::zeroed();
                let start = i * PAGE;
                for (k, f) in (start..(start + PAGE).min(frames)).enumerate() {
                    page.0[k * 2] = planes[0][f];
                    page.0[k * 2 + 1] = planes[1][f];
                }
                AtomicPtr::new(Box::into_raw(page))
            })
            .collect();
        Self { path: path.into(), rate, source_rate: rate, source_channels: 2, peaks, frames, pages, store: Store::Memory, pins: AtomicUsize::new(0) }
    }

    /// A clip streamed from a file of interleaved little endian `f32` stereo frames.
    pub fn from_cache(path: impl Into<PathBuf>, rate: u32, frames: usize, peaks: Peaks, cache: &Path) -> std::io::Result<Self> {
        let file = File::open(cache)?;
        let pages = (0..page_count(frames)).map(|_| AtomicPtr::new(ptr::null_mut())).collect();
        Ok(Self { path: path.into(), rate, source_rate: rate, source_channels: 2, peaks, frames, pages, store: Store::Disk(file), pins: AtomicUsize::new(0) })
    }

    pub fn frames(&self) -> usize {
        self.frames
    }

    pub fn secs(&self) -> f64 {
        self.frames as f64 / self.rate as f64
    }

    pub fn is_streamed(&self) -> bool {
        matches!(self.store, Store::Disk(_))
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// The page holding frame `index * PAGE`, if it is in memory. Safe on the audio thread.
    #[inline]
    pub fn page(&self, index: usize) -> Option<&Page> {
        let p = self.pages.get(index)?.load(Ordering::Acquire);
        // SAFETY: a non-null page stays allocated until the clip drops, or until an evictor that
        // has promised no reader can still hold it frees it (see `evict`).
        unsafe { p.as_ref() }
    }

    pub fn resident(&self, index: usize) -> bool {
        self.pages.get(index).is_some_and(|p| !p.load(Ordering::Acquire).is_null())
    }

    /// One frame, if its page is in memory.
    pub fn frame(&self, frame: usize) -> Option<[f32; 2]> {
        if frame >= self.frames {
            return None;
        }
        let p = self.page(frame / PAGE)?;
        let i = (frame % PAGE) * 2;
        Some([p.0[i], p.0[i + 1]])
    }

    /// Read page `index` from disk if it isn't in memory. Never call on the audio thread.
    pub fn load(&self, index: usize) -> std::io::Result<()> {
        let Store::Disk(file) = &self.store else { return Ok(()) };
        let Some(slot) = self.pages.get(index) else { return Ok(()) };
        if !slot.load(Ordering::Acquire).is_null() {
            return Ok(());
        }
        let mut page = Page::zeroed();
        let frames = PAGE.min(self.frames - index * PAGE);
        let mut bytes = vec![0u8; frames * 8];
        read_at(file, &mut bytes, (index * PAGE * 8) as u64)?;
        for (d, s) in page.0.iter_mut().zip(bytes.as_chunks::<4>().0) {
            *d = f32::from_le_bytes(*s);
        }
        let raw = Box::into_raw(page);
        if slot.compare_exchange(ptr::null_mut(), raw, Ordering::AcqRel, Ordering::Acquire).is_err() {
            // SAFETY: `raw` came from Box::into_raw above and was never shared.
            drop(unsafe { Box::from_raw(raw) });
        }
        Ok(())
    }

    /// Load every page covering `frames`.
    pub fn ensure(&self, frames: std::ops::Range<usize>) -> std::io::Result<()> {
        if !self.is_streamed() || frames.start >= frames.end {
            return Ok(());
        }
        let last = frames.end.min(self.frames).saturating_sub(1) / PAGE;
        for i in frames.start / PAGE..=last.min(self.pages.len().saturating_sub(1)) {
            self.load(i)?;
        }
        Ok(())
    }

    /// Take page `index` out of a streamed, unpinned clip.
    ///
    /// # Safety
    /// The caller must keep the returned page alive until no reader can still be using a
    /// reference from `page`, such as until the audio thread finishes its current cycle.
    pub unsafe fn evict(&self, index: usize) -> Option<Box<Page>> {
        if !self.is_streamed() || self.pins.load(Ordering::Acquire) > 0 {
            return None;
        }
        let p = self.pages.get(index)?.swap(ptr::null_mut(), Ordering::AcqRel);
        // SAFETY: non-null pointers in `pages` always come from Box::into_raw.
        (!p.is_null()).then(|| unsafe { Box::from_raw(p) })
    }

    /// Keep every loaded page in memory until the guard drops, for readers outside the
    /// audio thread such as an offline render.
    pub fn pin(self: &Arc<Self>) -> Pinned {
        self.pins.fetch_add(1, Ordering::AcqRel);
        Pinned(self.clone())
    }
}

impl Drop for Clip {
    fn drop(&mut self) {
        for slot in self.pages.iter() {
            let p = slot.swap(ptr::null_mut(), Ordering::AcqRel);
            if !p.is_null() {
                // SAFETY: the clip is going away, so nothing else holds its pages.
                drop(unsafe { Box::from_raw(p) });
            }
        }
    }
}

pub struct Pinned(Arc<Clip>);

impl Pinned {
    pub fn clip(&self) -> &Arc<Clip> {
        &self.0
    }
}

impl Drop for Pinned {
    fn drop(&mut self) {
        self.0.pins.fetch_sub(1, Ordering::AcqRel);
    }
}

#[cfg(unix)]
fn read_at(file: &File, buf: &mut [u8], offset: u64) -> std::io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, buf, offset)
}

#[cfg(windows)]
fn read_at(file: &File, mut buf: &mut [u8], mut offset: u64) -> std::io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        match file.seek_read(buf, offset)? {
            0 => return Err(std::io::ErrorKind::UnexpectedEof.into()),
            n => {
                buf = &mut buf[n..];
                offset += n as u64;
            }
        }
    }
    Ok(())
}
