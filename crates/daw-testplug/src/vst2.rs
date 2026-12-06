use crate::{GAIN, GAIN_RANGE, MODE, MODES, Settings};
use daw_vst2_sys::{self as v, AEffect, effect as op};
use std::ffi::{c_char, c_void};

#[repr(C)]
struct Effect {
    raw: AEffect,
    settings: Settings,
    chunk: Vec<u8>,
    /// How wide its main bus is; at 2 it also has a sidechain and a second output pair.
    width: i32,
    host: v::HostCallback,
}

fn this<'a>(e: *mut AEffect) -> &'a mut Effect {
    unsafe { &mut *(e as *mut Effect) }
}

unsafe fn put(ptr: *mut c_void, s: &str) {
    let dst = ptr as *mut c_char;
    unsafe {
        std::ptr::copy_nonoverlapping(s.as_ptr() as *const c_char, dst, s.len());
        *dst.add(s.len()) = 0;
    }
}

fn to_normal(id: u32, plain: f64) -> f32 {
    match id {
        GAIN => ((plain - GAIN_RANGE.0) / (GAIN_RANGE.1 - GAIN_RANGE.0)) as f32,
        _ => (plain / 2.0) as f32,
    }
}

fn to_plain(id: u32, t: f32) -> f64 {
    match id {
        GAIN => GAIN_RANGE.0 + (GAIN_RANGE.1 - GAIN_RANGE.0) * t as f64,
        _ => (t as f64 * 2.0).round(),
    }
}

unsafe extern "C" fn dispatcher(e: *mut AEffect, opcode: i32, index: i32, value: isize, ptr: *mut c_void, _: f32) -> isize {
    let id = index as u32;
    unsafe {
        match opcode {
            op::CLOSE => {
                drop(Box::from_raw(e as *mut Effect));
                1
            }
            op::GET_PARAM_NAME => {
                put(ptr, if id == GAIN { "Gain" } else { "Mode" });
                1
            }
            op::GET_PARAM_DISPLAY => {
                let v = this(e).settings.get(id);
                put(ptr, &if id == GAIN { format!("{v:.1}") } else { MODES[(v as usize).min(2)].to_string() });
                1
            }
            op::GET_PARAM_LABEL => {
                put(ptr, if id == GAIN { "dB" } else { "" });
                1
            }
            op::GET_CHUNK => {
                let me = this(e);
                me.chunk = me.settings.save().into_bytes();
                *(ptr as *mut *mut u8) = me.chunk.as_mut_ptr();
                me.chunk.len() as isize
            }
            op::SET_CHUNK => {
                let bytes = std::slice::from_raw_parts(ptr as *const u8, value as usize);
                this(e).settings.load(&String::from_utf8_lossy(bytes)) as isize
            }
            op::GET_EFFECT_NAME | op::GET_PRODUCT_STRING => {
                put(ptr, "Test Gain");
                1
            }
            op::GET_VENDOR_STRING => {
                put(ptr, "daw");
                1
            }
            op::GET_VENDOR_VERSION => 1000,
            op::GET_PLUG_CATEGORY => v::category::EFFECT,
            op::GET_PARAMETER_PROPERTIES if id == MODE => {
                let p = &mut *(ptr as *mut v::ParameterProperties);
                p.flags = v::param_flags::USES_INTEGER_MIN_MAX;
                p.min_integer = 0;
                p.max_integer = 2;
                1
            }
            op::GET_VST_VERSION => 2400,
            op::SET_SPEAKER_ARRANGEMENT => {
                let n = (*(ptr as *const v::SpeakerArrangement)).channels;
                if !(2..=crate::WIDEST as i32).contains(&n) || n % 2 != 0 {
                    return 0;
                }
                let me = this(e);
                me.width = n;
                (me.raw.num_inputs, me.raw.num_outputs) = if n == 2 { (4, 4) } else { (n, n) };
                1
            }
            op::CAN_BE_AUTOMATED => 1,
            op::GET_MIDI_KEY_NAME => {
                let k = &mut *(ptr as *mut v::MidiKeyName);
                let Some(name) = crate::key_name(this(e).settings.get(MODE), u8::try_from(index).ok(), k.key as u8) else { return 0 };
                put(k.name.as_mut_ptr() as *mut c_void, &name);
                1
            }
            _ => 0,
        }
    }
}

unsafe extern "C" fn set_parameter(e: *mut AEffect, index: i32, value: f32) {
    let me = this(e);
    let mode = me.settings.get(MODE);
    me.settings.set(index as u32, to_plain(index as u32, value));
    if me.settings.get(MODE) != mode {
        unsafe { (me.host)(e, v::host::UPDATE_DISPLAY, 0, 0, std::ptr::null_mut(), 0.0) };
    }
}

unsafe extern "C" fn get_parameter(e: *mut AEffect, index: i32) -> f32 {
    to_normal(index as u32, this(e).settings.get(index as u32))
}

unsafe extern "C" fn process(e: *mut AEffect, inputs: *const *const f32, outputs: *mut *mut f32, frames: i32) {
    let me = this(e);
    let g = me.settings.factor();
    let n = frames as usize;
    if me.width != 2 {
        for c in 0..me.width as usize {
            unsafe {
                let src = std::slice::from_raw_parts(*inputs.add(c), n);
                std::slice::from_raw_parts_mut(*outputs.add(c), n).iter_mut().zip(src).for_each(|(d, s)| *d = s * g);
            }
        }
        return;
    }
    for c in 0..2 {
        unsafe {
            let src = std::slice::from_raw_parts(*inputs.add(c), n);
            let key = std::slice::from_raw_parts(*inputs.add(c + 2), n);
            let dst = std::slice::from_raw_parts_mut(*outputs.add(c), n);
            for ((d, s), k) in dst.iter_mut().zip(src).zip(key) {
                *d = s * g + k;
            }
            std::slice::from_raw_parts_mut(*outputs.add(c + 2), n).copy_from_slice(src);
        }
    }
}

/// # Safety
/// Called by a VST2 host with its callback.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn VSTPluginMain(host: v::HostCallback) -> *mut AEffect {
    let effect = Box::new(Effect {
        raw: AEffect {
            magic: v::MAGIC,
            dispatcher,
            process: None,
            set_parameter,
            get_parameter,
            num_programs: 1,
            num_params: 2,
            num_inputs: 4,
            num_outputs: 4,
            flags: v::flags::CAN_REPLACING | v::flags::PROGRAM_CHUNKS,
            host_data: 0,
            reserved: 0,
            initial_delay: 0,
            real_qualities: 0,
            off_qualities: 0,
            io_ratio: 1.0,
            object: std::ptr::null_mut(),
            user: std::ptr::null_mut(),
            unique_id: i32::from_be_bytes(*b"DwTg"),
            version: 1000,
            process_replacing: Some(process),
            process_double_replacing: None,
            future: [0; 56],
        },
        settings: Settings::default(),
        chunk: Vec::new(),
        width: 2,
        host,
    });
    Box::into_raw(effect) as *mut AEffect
}
