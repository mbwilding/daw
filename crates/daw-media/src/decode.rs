use crate::{Clip, MediaError, Peaks};
use std::hash::{Hash, Hasher};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use rubato::audioadapter_buffers::direct::SequentialSliceOfVecs;
use rubato::{Fft, FixedSync, Resampler};
use std::path::Path;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;

/// How far a decode has got: the fraction of the file read, and the audio so far at `rate`.
pub struct Progress<'a> {
    pub fraction: f32,
    pub planes: &'a [Vec<f32>; 2],
    pub rate: u32,
}

/// Files longer than this many seconds stream from the disk cache instead of staying in memory.
pub static STREAM_ABOVE_SECS: AtomicU64 = AtomicU64::new(30);

const MAGIC: &[u8; 4] = b"DAWP";
const VERSION: u32 = 2;

/// Decode a whole file into memory as stereo at `rate`. Mono is copied to both sides; channels
/// past the second are dropped, unless `path` is a [`daw_core::project::channel_key`] that picks
/// others.
pub fn decode(path: &Path, rate: u32) -> Result<Clip, MediaError> {
    let (planes, source_rate, channels) = decode_planes(path, rate, &|_| {})?;
    let mut clip = Clip::from_planes(path, rate, planes);
    clip.source_rate = source_rate;
    clip.source_channels = channels;
    Ok(clip)
}

/// Like `decode`, but long files are written to `cache` once and streamed from there, and a
/// file already in the cache skips decoding.
pub fn load(path: &Path, rate: u32, cache: Option<&Path>) -> Result<Clip, MediaError> {
    load_with(path, rate, cache, &|_| {})
}

/// `load`, telling `progress` how far decoding has got as it goes.
pub fn load_with(path: &Path, rate: u32, cache: Option<&Path>, progress: &dyn Fn(Progress)) -> Result<Clip, MediaError> {
    let Some(dir) = cache else {
        let (planes, source_rate, channels) = decode_planes(path, rate, progress)?;
        let mut clip = Clip::from_planes(path, rate, planes);
        clip.source_rate = source_rate;
        clip.source_channels = channels;
        return Ok(clip);
    };
    let (pcm, meta) = cache_files(dir, path, rate)?;
    if let Some(clip) = from_cache(path, rate, &pcm, &meta) {
        return Ok(clip);
    }
    let (planes, source_rate, channels) = decode_planes(path, rate, progress)?;
    let frames = planes[0].len();
    if (frames as u64) <= STREAM_ABOVE_SECS.load(Ordering::Relaxed) * rate as u64 {
        let mut clip = Clip::from_planes(path, rate, planes);
        clip.source_rate = source_rate;
        clip.source_channels = channels;
        return Ok(clip);
    }
    let peaks = Peaks::build(&planes, rate);
    std::fs::create_dir_all(dir)?;
    write_cache(&pcm, &meta, &planes, &peaks, source_rate, channels)?;
    drop(planes);
    let mut clip = Clip::from_cache(path, rate, frames, peaks, &pcm)?;
    clip.source_rate = source_rate;
    clip.source_channels = channels;
    Ok(clip)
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

fn from_cache(path: &Path, rate: u32, pcm: &Path, meta: &Path) -> Option<Clip> {
    let mut bytes = Vec::new();
    std::fs::File::open(meta).ok()?.read_to_end(&mut bytes).ok()?;
    let mut at = 0usize;
    let mut take = |n: usize| -> Option<Vec<u8>> {
        let s = bytes.get(at..at + n)?.to_vec();
        at += n;
        Some(s)
    };
    if take(4)? != MAGIC {
        return None;
    }
    let u32_of = |b: Vec<u8>| u32::from_le_bytes(b.try_into().unwrap());
    let u64_of = |b: Vec<u8>| u64::from_le_bytes(b.try_into().unwrap());
    if u32_of(take(4)?) != VERSION {
        return None;
    }
    let source_rate = u32_of(take(4)?);
    let channels = u32_of(take(4)?) as usize;
    let frames = u64_of(take(8)?) as usize;
    let count = u64_of(take(8)?) as usize;
    let data = take(count * 8)?;
    let base = data.as_chunks::<8>().0.iter().map(|c| [f32::from_le_bytes([c[0], c[1], c[2], c[3]]), f32::from_le_bytes([c[4], c[5], c[6], c[7]])]).collect();
    let bright = take(count)?;
    if std::fs::metadata(pcm).ok()?.len() != frames as u64 * 8 {
        return None;
    }
    let mut clip = Clip::from_cache(path, rate, frames, Peaks::from_base(base, bright), pcm).ok()?;
    clip.source_rate = source_rate;
    clip.source_channels = channels;
    if let Ok(f) = std::fs::File::options().write(true).open(meta) {
        let _ = f.set_modified(std::time::SystemTime::now());
    }
    Some(clip)
}

fn write_cache(pcm: &Path, meta: &Path, planes: &[Vec<f32>; 2], peaks: &Peaks, source_rate: u32, channels: usize) -> std::io::Result<()> {
    let tmp = pcm.with_extension("tmp");
    let mut w = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
    for (l, r) in planes[0].iter().zip(&planes[1]) {
        w.write_all(&l.to_le_bytes())?;
        w.write_all(&r.to_le_bytes())?;
    }
    w.into_inner().map_err(|e| e.into_error())?.sync_all()?;
    std::fs::rename(&tmp, pcm)?;
    let base = peaks.base();
    let mut m = Vec::with_capacity(32 + base.len() * 8);
    m.extend_from_slice(MAGIC);
    m.extend_from_slice(&VERSION.to_le_bytes());
    m.extend_from_slice(&source_rate.to_le_bytes());
    m.extend_from_slice(&(channels as u32).to_le_bytes());
    m.extend_from_slice(&(planes[0].len() as u64).to_le_bytes());
    m.extend_from_slice(&(base.len() as u64).to_le_bytes());
    for [lo, hi] in base {
        m.extend_from_slice(&lo.to_le_bytes());
        m.extend_from_slice(&hi.to_le_bytes());
    }
    m.extend_from_slice(peaks.base_bright());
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

fn decode_planes(key: &Path, rate: u32, progress: &dyn Fn(Progress)) -> Result<([Vec<f32>; 2], u32, usize), MediaError> {
    let (path, picks) = daw_core::project::split_channel_key(key);
    let picks = picks.unwrap_or([0, 1]);
    match symphonia_planes(&path, rate, picks, progress) {
        Err(MediaError::Io(e)) => Err(MediaError::Io(e)),
        Err(first) => crate::video::decode_audio(&path, rate, picks, progress).map_err(|_| first),
        ok => ok,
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

fn symphonia_planes(path: &Path, rate: u32, [a, b]: [usize; 2], progress: &dyn Fn(Progress)) -> Result<([Vec<f32>; 2], u32, usize), MediaError> {
    let file = std::fs::File::open(path)?;
    let len = file.metadata()?.len().max(1);
    let at = std::sync::Arc::new(AtomicU64::new(0));
    let mss = MediaSourceStream::new(Box::new(Counted { file, len, at: at.clone() }), MediaSourceStreamOptions::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let mut format = symphonia::default::get_probe().probe(&hint, mss, FormatOptions::default(), MetadataOptions::default()).map_err(unsupported)?;
    let track = format.first_track_known_codec(TrackType::Audio).ok_or_else(|| MediaError::Unsupported("no audio track".into()))?;
    let id = track.id;
    let params = track.codec_params.as_ref().and_then(|p| p.audio()).cloned().ok_or_else(|| MediaError::Unsupported("no codec parameters".into()))?;
    let mut decoder = symphonia::default::get_codecs().make_audio_decoder(&params, &AudioDecoderOptions::default()).map_err(unsupported)?;

    let mut source_rate = params.sample_rate.unwrap_or(0);
    let mut channels = params.channels.as_ref().map(|c| c.count()).unwrap_or(0);
    let mut planes: [Vec<f32>; 2] = Default::default();
    let mut scratch: Vec<Vec<f32>> = Vec::new();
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
        source_rate = buf.spec().rate();
        channels = buf.spec().channels().count();
        buf.copy_to_vecs_planar(&mut scratch);
        let left = scratch.get(a).unwrap_or(&scratch[0]);
        let right = scratch.get(b).unwrap_or(left);
        planes[0].extend_from_slice(left);
        planes[1].extend_from_slice(right);
        progress(Progress { fraction: at.load(Ordering::Relaxed) as f32 / len as f32, planes: &planes, rate: source_rate });
    }
    if source_rate == 0 || planes[0].is_empty() {
        return Err(MediaError::Decode("no audio decoded".into()));
    }
    if source_rate != rate {
        planes = resample(planes, source_rate, rate)?;
    }
    Ok((planes, source_rate, channels))
}

fn unsupported(e: Error) -> MediaError {
    MediaError::Unsupported(e.to_string())
}

/// Interleaved stereo at `from` Hz, at `to` Hz instead.
pub fn resample_stereo(audio: &[f32], from: u32, to: u32) -> Result<Vec<f32>, MediaError> {
    if from == to || audio.is_empty() {
        return Ok(audio.to_vec());
    }
    let planes = [audio.iter().step_by(2).copied().collect(), audio.iter().skip(1).step_by(2).copied().collect()];
    let [l, r] = resample(planes, from, to)?;
    Ok(l.into_iter().zip(r).flat_map(|(l, r)| [l, r]).collect())
}

fn resample(planes: [Vec<f32>; 2], from: u32, to: u32) -> Result<[Vec<f32>; 2], MediaError> {
    let frames = planes[0].len();
    let err = |e: &dyn std::fmt::Display| MediaError::Decode(format!("resampling: {e}"));
    let mut r = Fft::<f32>::new(from as usize, to as usize, 1024, 2, FixedSync::Input).map_err(|e| err(&e))?;
    let input = planes.to_vec();
    let needed = r.process_all_needed_output_len(frames);
    let mut output = vec![vec![0.0f32; needed]; 2];
    let src = SequentialSliceOfVecs::new(&input, 2, frames).map_err(|e| err(&e))?;
    let mut dst = SequentialSliceOfVecs::new_mut(&mut output, 2, needed).map_err(|e| err(&e))?;
    let (_, produced) = r.process_all_into_buffer(&src, &mut dst, frames, None).map_err(|e| err(&e))?;
    let [mut l, mut rr]: [Vec<f32>; 2] = output.try_into().map_err(|_| MediaError::Decode("resampling".into()))?;
    l.truncate(produced);
    rr.truncate(produced);
    Ok([l, rr])
}
