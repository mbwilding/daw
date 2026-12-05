use crate::{Clip, MediaError, Peaks, PeaksBuilder};
use std::hash::{Hash, Hasher};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use rubato::audioadapter_buffers::direct::SequentialSliceOfVecs;
use rubato::{Fft, FixedSync, Resampler};
use std::path::Path;
use symphonia::core::audio::conv::FromSample;
use symphonia::core::audio::sample::Sample;
use symphonia::core::audio::{Audio, AudioBuffer, GenericAudioBufferRef};
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;

/// How far a decode has got: the fraction of the file read, and the waveform of the audio so
/// far, whose frames count at `peaks.rate`.
pub struct Progress<'a> {
    pub fraction: f32,
    pub peaks: &'a PeaksBuilder,
}

/// Stereo audio decoded from a file, with its waveform built as it arrived.
#[derive(Default)]
pub(crate) struct Decoded {
    pub planes: [Vec<f32>; 2],
    pub peaks: PeaksBuilder,
    pub source_rate: u32,
    pub channels: usize,
}

impl Decoded {
    /// Room for the `frames` a header promises, if it can be had.
    pub(crate) fn reserve(&mut self, frames: u64) {
        let frames = usize::try_from(frames).unwrap_or(usize::MAX);
        for p in &mut self.planes {
            let _ = p.try_reserve_exact(frames);
        }
    }

    /// Bring the waveform up to the audio so far, counting frames at `rate`, and tell `progress`.
    pub(crate) fn report(&mut self, fraction: f32, rate: u32, progress: &dyn Fn(Progress)) {
        if self.peaks.rate != rate {
            self.peaks = PeaksBuilder::new(rate);
        }
        self.peaks.feed(&self.planes, false);
        progress(Progress { fraction, peaks: &self.peaks });
    }

    /// The whole waveform at `rate`, reusing the one built as the audio arrived if it counts at `rate`.
    fn peaks(&mut self, rate: u32) -> Peaks {
        if self.peaks.rate != rate {
            return Peaks::build(&self.planes, rate);
        }
        self.peaks.feed(&self.planes, true);
        std::mem::take(&mut self.peaks).finish()
    }

    fn into_clip(mut self, path: &Path, rate: u32) -> Clip {
        let peaks = self.peaks(rate);
        Clip::with_peaks(path, rate, self.planes, peaks).source(self.source_rate, self.channels)
    }
}

/// The channels of interleaved `audio` into `planes`, one each.
pub(crate) fn deinterleave(audio: &[f32], planes: &mut [Vec<f32>]) {
    let n = planes.len();
    for (c, p) in planes.iter_mut().enumerate() {
        p.clear();
        p.extend(audio.iter().skip(c).step_by(n).copied());
    }
}

/// Files longer than this many seconds stream from the disk cache instead of staying in memory.
pub static STREAM_ABOVE_SECS: AtomicU64 = AtomicU64::new(30);

const MAGIC: &[u8; 4] = b"DAWP";
const VERSION: u32 = 3;

/// Decode a whole file into memory as stereo at `rate`. Mono is copied to both sides; channels
/// past the second are dropped, unless `path` is a [`daw_core::project::channel_key`] that picks
/// others.
pub fn decode(path: &Path, rate: u32) -> Result<Clip, MediaError> {
    Ok(decode_planes(path, rate, &|_| {})?.into_clip(path, rate))
}

/// Like `decode`, but long files are written to `cache` once and streamed from there, and a
/// file already in the cache skips decoding.
pub fn load(path: &Path, rate: u32, cache: Option<&Path>) -> Result<Clip, MediaError> {
    load_with(path, rate, cache, &|_| {})
}

/// `load`, telling `progress` how far decoding has got as it goes.
pub fn load_with(path: &Path, rate: u32, cache: Option<&Path>, progress: &dyn Fn(Progress)) -> Result<Clip, MediaError> {
    let Some(dir) = cache.filter(|_| crate::impulses::bytes(path).is_none()) else {
        return Ok(decode_planes(path, rate, progress)?.into_clip(path, rate));
    };
    let (pcm, meta) = cache_files(dir, path, rate)?;
    if let Some(clip) = from_cache(path, rate, &pcm, &meta) {
        return Ok(clip);
    }
    let mut d = decode_planes(path, rate, progress)?;
    let frames = d.planes[0].len();
    if (frames as u64) <= STREAM_ABOVE_SECS.load(Ordering::Relaxed) * rate as u64 {
        return Ok(d.into_clip(path, rate));
    }
    let peaks = d.peaks(rate);
    std::fs::create_dir_all(dir)?;
    write_cache(&pcm, &meta, &d.planes, &peaks, d.source_rate, d.channels)?;
    drop(d.planes);
    Ok(Clip::from_cache(path, rate, frames, peaks, &pcm)?.source(d.source_rate, d.channels))
}

fn cache_files(dir: &Path, path: &Path, rate: u32) -> Result<(PathBuf, PathBuf), MediaError> {
    let m = std::fs::metadata(daw_core::project::split_channel_key(path).0)?;
    let mut h = std::hash::DefaultHasher::new();
    (VERSION, rate, m.len()).hash(&mut h);
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()).hash(&mut h);
    m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos()).hash(&mut h);
    let stem = format!("{:016x}", h.finish());
    Ok((dir.join(format!("{stem}.pcm")), dir.join(format!("{stem}.meta"))))
}

/// The next `n` bytes of `rest`.
fn take<'a>(rest: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (s, r) = rest.split_at_checked(n)?;
    *rest = r;
    Some(s)
}

fn take_u32(rest: &mut &[u8]) -> Option<u32> {
    Some(u32::from_le_bytes(take(rest, 4)?.try_into().ok()?))
}

fn take_u64(rest: &mut &[u8]) -> Option<u64> {
    Some(u64::from_le_bytes(take(rest, 8)?.try_into().ok()?))
}

fn from_cache(path: &Path, rate: u32, pcm: &Path, meta: &Path) -> Option<Clip> {
    let bytes = std::fs::read(meta).ok()?;
    let rest = &mut bytes.as_slice();
    if take(rest, 4)? != MAGIC.as_slice() || take_u32(rest)? != VERSION {
        return None;
    }
    let source_rate = take_u32(rest)?;
    let channels = take_u32(rest)? as usize;
    let frames = take_u64(rest)? as usize;
    let count = take_u64(rest)? as usize;
    let data = take(rest, count * 16)?;
    let bright = take(rest, count)?;
    if std::fs::metadata(pcm).ok()?.len() != frames as u64 * 8 {
        return None;
    }
    let base = data.as_chunks::<16>().0.iter().map(|c| std::array::from_fn(|k| f32::from_le_bytes([c[4 * k], c[4 * k + 1], c[4 * k + 2], c[4 * k + 3]])));
    let clip = Clip::from_cache(path, rate, frames, Peaks::from_base(base, bright.iter().copied()), pcm).ok()?.source(source_rate, channels);
    if let Ok(f) = std::fs::File::options().write(true).open(meta) {
        let _ = f.set_modified(std::time::SystemTime::now());
    }
    Some(clip)
}

fn write_cache(pcm: &Path, meta: &Path, planes: &[Vec<f32>; 2], peaks: &Peaks, source_rate: u32, channels: usize) -> std::io::Result<()> {
    const CHUNK: usize = 1 << 14;
    let tmp = pcm.with_extension("tmp");
    let mut w = std::fs::File::create(&tmp)?;
    let mut bytes = Vec::with_capacity(CHUNK * 8);
    for (l, r) in planes[0].chunks(CHUNK).zip(planes[1].chunks(CHUNK)) {
        bytes.clear();
        for (l, r) in l.iter().zip(r) {
            bytes.extend_from_slice(&l.to_le_bytes());
            bytes.extend_from_slice(&r.to_le_bytes());
        }
        w.write_all(&bytes)?;
    }
    w.sync_all()?;
    std::fs::rename(&tmp, pcm)?;
    let count = peaks.base_len();
    let mut m = Vec::with_capacity(32 + count * 17);
    m.extend_from_slice(MAGIC);
    m.extend_from_slice(&VERSION.to_le_bytes());
    m.extend_from_slice(&source_rate.to_le_bytes());
    m.extend_from_slice(&(channels as u32).to_le_bytes());
    m.extend_from_slice(&(planes[0].len() as u64).to_le_bytes());
    m.extend_from_slice(&(count as u64).to_le_bytes());
    for v in peaks.base().flatten() {
        m.extend_from_slice(&v.to_le_bytes());
    }
    m.extend(peaks.base_bright());
    let tmp = meta.with_extension("mtmp");
    std::fs::write(&tmp, m)?;
    std::fs::rename(&tmp, meta)
}

/// Remove cache files not used for `days` days.
pub fn prune_cache(dir: &Path, days: u64) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let limit = std::time::Duration::from_secs(days * 86_400);
    let stale = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > limit);
    for e in entries.flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "meta") && stale(&p) {
            let _ = std::fs::remove_file(p.with_extension("pcm"));
            let _ = std::fs::remove_file(&p);
        }
    }
}

fn decode_planes(key: &Path, rate: u32, progress: &dyn Fn(Progress)) -> Result<Decoded, MediaError> {
    let (path, picks) = daw_core::project::split_channel_key(key);
    let picks = picks.unwrap_or([0, 1]);
    let mut d = match symphonia_planes(&path, rate, picks, progress) {
        Err(MediaError::Io(e)) => Err(MediaError::Io(e)),
        Err(first) => crate::video::decode_audio(&path, rate, picks, progress).map_err(|_| first),
        ok => ok,
    }?;
    if let (_, Some(end)) = daw_core::project::split_reverse_key(key) {
        reverse(&mut d.planes, (end.max(0.0) * rate as f64).round() as usize);
        d.peaks = PeaksBuilder::default();
    }
    Ok(d)
}

/// The first `end` frames of `planes` (all of them if they're fewer), back to front.
fn reverse(planes: &mut [Vec<f32>; 2], end: usize) {
    for p in planes {
        p.truncate(end);
        p.reverse();
    }
}

/// A file that keeps count of how far into it reading has got.
struct Counted {
    file: std::fs::File,
    len: u64,
    at: std::sync::Arc<AtomicU64>,
}

impl Read for Counted {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.file.read(buf)?;
        self.at.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

impl std::io::Seek for Counted {
    fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
        let at = self.file.seek(to)?;
        self.at.store(at, Ordering::Relaxed);
        Ok(at)
    }
}

impl symphonia::core::io::MediaSource for Counted {
    fn is_seekable(&self) -> bool {
        true
    }

    fn byte_len(&self) -> Option<u64> {
        Some(self.len)
    }
}

fn symphonia_planes(path: &Path, rate: u32, picks: [usize; 2], progress: &dyn Fn(Progress)) -> Result<Decoded, MediaError> {
    let at = std::sync::Arc::new(AtomicU64::new(0));
    let (source, len): (Box<dyn symphonia::core::io::MediaSource>, u64) = match crate::impulses::bytes(path) {
        Some(b) => (Box::new(std::io::Cursor::new(b)), b.len() as u64),
        None => {
            let file = std::fs::File::open(path)?;
            let len = file.metadata()?.len().max(1);
            (Box::new(Counted { file, len, at: at.clone() }), len)
        }
    };
    let mss = MediaSourceStream::new(source, MediaSourceStreamOptions::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let mut format = symphonia::default::get_probe().probe(&hint, mss, FormatOptions::default(), MetadataOptions::default()).map_err(unsupported)?;
    let track = format.first_track_known_codec(TrackType::Audio).ok_or_else(|| MediaError::Unsupported("no audio track".into()))?;
    let id = track.id;
    let frames = track.num_frames;
    let params = track.codec_params.as_ref().and_then(|p| p.audio()).cloned().ok_or_else(|| MediaError::Unsupported("no codec parameters".into()))?;
    let mut decoder = symphonia::default::get_codecs().make_audio_decoder(&params, &AudioDecoderOptions::default()).map_err(unsupported)?;

    let mut out = Decoded { source_rate: params.sample_rate.unwrap_or(0), channels: params.channels.as_ref().map(|c| c.count()).unwrap_or(0), ..Default::default() };
    if let Some(n) = frames {
        out.reserve(n);
    }
    loop {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) | Err(Error::ResetRequired) => break,
            Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(MediaError::Decode(e.to_string())),
        };
        if packet.track_id != id {
            continue;
        }
        let buf = match decoder.decode(&packet) {
            Ok(b) => b,
            Err(Error::DecodeError(_)) => continue,
            Err(e) => return Err(MediaError::Decode(e.to_string())),
        };
        out.source_rate = buf.spec().rate();
        out.channels = buf.spec().channels().count();
        pick(&buf, picks, &mut out.planes);
        out.report(at.load(Ordering::Relaxed) as f32 / len as f32, out.source_rate, progress);
    }
    if out.source_rate == 0 || out.planes[0].is_empty() {
        return Err(MediaError::Decode("no audio decoded".into()));
    }
    if out.source_rate != rate {
        out.planes = resample(&out.planes, out.source_rate, rate)?;
    }
    Ok(out)
}

/// Add channels `a` and `b` of `buf` to `planes`, the first channel standing in for one it lacks.
fn pick(buf: &GenericAudioBufferRef, picks: [usize; 2], planes: &mut [Vec<f32>; 2]) {
    fn copy<S: Sample>(buf: &AudioBuffer<S>, [a, b]: [usize; 2], planes: &mut [Vec<f32>; 2])
    where
        f32: FromSample<S>,
    {
        let Some(first) = buf.plane(0) else { return };
        let left = buf.plane(a).unwrap_or(first);
        let right = buf.plane(b).unwrap_or(left);
        planes[0].extend(left.iter().map(|&s| f32::from_sample(s)));
        planes[1].extend(right.iter().map(|&s| f32::from_sample(s)));
    }
    use GenericAudioBufferRef as B;
    match *buf {
        B::U8(x) => copy(x, picks, planes),
        B::U16(x) => copy(x, picks, planes),
        B::U24(x) => copy(x, picks, planes),
        B::U32(x) => copy(x, picks, planes),
        B::S8(x) => copy(x, picks, planes),
        B::S16(x) => copy(x, picks, planes),
        B::S24(x) => copy(x, picks, planes),
        B::S32(x) => copy(x, picks, planes),
        B::F32(x) => copy(x, picks, planes),
        B::F64(x) => copy(x, picks, planes),
    }
}

fn unsupported(e: Error) -> MediaError {
    MediaError::Unsupported(e.to_string())
}

/// Interleaved stereo at `from` Hz, at `to` Hz instead.
pub fn resample_stereo(audio: &[f32], from: u32, to: u32) -> Result<Vec<f32>, MediaError> {
    if from == to || audio.is_empty() {
        return Ok(audio.to_vec());
    }
    let mut planes: [Vec<f32>; 2] = Default::default();
    deinterleave(audio, &mut planes);
    let [l, r] = resample(&planes, from, to)?;
    let mut out = Vec::with_capacity(l.len() * 2);
    for (l, r) in l.into_iter().zip(r) {
        out.extend([l, r]);
    }
    Ok(out)
}

fn resample(planes: &[Vec<f32>; 2], from: u32, to: u32) -> Result<[Vec<f32>; 2], MediaError> {
    let frames = planes[0].len();
    let err = |e: &dyn std::fmt::Display| MediaError::Decode(format!("resampling: {e}"));
    let mut r = Fft::<f32>::new(from as usize, to as usize, 1024, 2, FixedSync::Input).map_err(|e| err(&e))?;
    let needed = r.process_all_needed_output_len(frames);
    let mut output = [vec![0.0f32; needed], vec![0.0f32; needed]];
    let src = SequentialSliceOfVecs::new(&planes[..], 2, frames).map_err(|e| err(&e))?;
    let mut dst = SequentialSliceOfVecs::new_mut(&mut output[..], 2, needed).map_err(|e| err(&e))?;
    let (_, produced) = r.process_all_into_buffer(&src, &mut dst, frames, None).map_err(|e| err(&e))?;
    for p in &mut output {
        p.truncate(produced);
    }
    Ok(output)
}
