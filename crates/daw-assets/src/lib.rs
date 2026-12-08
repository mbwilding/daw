//! Files built into daw, its neural captures and cab impulses, apart from the media code so
//! the plugins can carry them without FFmpeg.

mod builtin;
pub mod impulses;
pub mod models;

use rubato::audioadapter_buffers::direct::SequentialSliceOfVecs;
use rubato::{Fft, FixedSync, Resampler};

/// Two channels from `from` Hz to `to` Hz, through the band limited FFT resampler.
pub fn resample(planes: &[Vec<f32>; 2], from: u32, to: u32) -> Result<[Vec<f32>; 2], String> {
    let frames = planes[0].len();
    let err = |e: &dyn std::fmt::Display| format!("resampling: {e}");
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
