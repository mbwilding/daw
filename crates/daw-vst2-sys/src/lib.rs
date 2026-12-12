//! Clean room definitions of the VST 2.4 interface, from its publicly documented behaviour.
//! No Steinberg headers were used.

#![allow(non_upper_case_globals)]

use std::ffi::c_void;

pub type HostCallback = unsafe extern "C" fn(effect: *mut AEffect, opcode: i32, index: i32, value: isize, ptr: *mut c_void, opt: f32) -> isize;
pub type Dispatcher = unsafe extern "C" fn(effect: *mut AEffect, opcode: i32, index: i32, value: isize, ptr: *mut c_void, opt: f32) -> isize;
pub type ProcessFn = unsafe extern "C" fn(effect: *mut AEffect, inputs: *const *const f32, outputs: *mut *mut f32, frames: i32);
pub type ProcessF64Fn = unsafe extern "C" fn(effect: *mut AEffect, inputs: *const *const f64, outputs: *mut *mut f64, frames: i32);
pub type SetParameter = unsafe extern "C" fn(effect: *mut AEffect, index: i32, value: f32);
pub type GetParameter = unsafe extern "C" fn(effect: *mut AEffect, index: i32) -> f32;
pub type PluginMain = unsafe extern "C" fn(host: HostCallback) -> *mut AEffect;

/// `VstP`, at the start of every effect.
pub const MAGIC: i32 = i32::from_be_bytes(*b"VstP");

#[repr(C)]
pub struct AEffect {
    pub magic: i32,
    pub dispatcher: Dispatcher,
    pub process: Option<ProcessFn>,
    pub set_parameter: SetParameter,
    pub get_parameter: GetParameter,
    pub num_programs: i32,
    pub num_params: i32,
    pub num_inputs: i32,
    pub num_outputs: i32,
    pub flags: i32,
    /// Reserved for the host.
    pub host_data: isize,
    pub reserved: isize,
    pub initial_delay: i32,
    pub real_qualities: i32,
    pub off_qualities: i32,
    pub io_ratio: f32,
    pub object: *mut c_void,
    pub user: *mut c_void,
    pub unique_id: i32,
    pub version: i32,
    pub process_replacing: Option<ProcessFn>,
    pub process_double_replacing: Option<ProcessF64Fn>,
    pub future: [u8; 56],
}

pub mod flags {
    pub const HAS_EDITOR: i32 = 1;
    pub const CAN_REPLACING: i32 = 1 << 4;
    pub const PROGRAM_CHUNKS: i32 = 1 << 5;
    pub const IS_SYNTH: i32 = 1 << 8;
    pub const NO_SOUND_IN_STOP: i32 = 1 << 9;
    pub const CAN_DOUBLE_REPLACING: i32 = 1 << 12;
}

/// What the host asks of an effect.
pub mod effect {
    pub const OPEN: i32 = 0;
    pub const CLOSE: i32 = 1;
    pub const SET_PROGRAM: i32 = 2;
    pub const GET_PROGRAM: i32 = 3;
    pub const GET_PARAM_LABEL: i32 = 6;
    pub const GET_PARAM_DISPLAY: i32 = 7;
    pub const GET_PARAM_NAME: i32 = 8;
    pub const SET_SAMPLE_RATE: i32 = 10;
    pub const SET_BLOCK_SIZE: i32 = 11;
    pub const MAINS_CHANGED: i32 = 12;
    pub const EDIT_GET_RECT: i32 = 13;
    pub const EDIT_OPEN: i32 = 14;
    pub const EDIT_CLOSE: i32 = 15;
    pub const EDIT_IDLE: i32 = 19;
    pub const GET_CHUNK: i32 = 23;
    pub const SET_CHUNK: i32 = 24;
    pub const PROCESS_EVENTS: i32 = 25;
    pub const CAN_BE_AUTOMATED: i32 = 26;
    pub const STRING_TO_PARAMETER: i32 = 27;
    /// `value` points at the input [`super::SpeakerArrangement`] and `ptr` at the output's.
    pub const SET_SPEAKER_ARRANGEMENT: i32 = 42;
    pub const GET_PLUG_CATEGORY: i32 = 35;
    pub const SET_BYPASS: i32 = 44;
    pub const GET_EFFECT_NAME: i32 = 45;
    pub const GET_VENDOR_STRING: i32 = 47;
    pub const GET_PRODUCT_STRING: i32 = 48;
    pub const GET_VENDOR_VERSION: i32 = 49;
    pub const CAN_DO: i32 = 51;
    pub const GET_TAIL_SIZE: i32 = 52;
    pub const GET_PARAMETER_PROPERTIES: i32 = 56;
    pub const GET_VST_VERSION: i32 = 58;
    /// Ask a key's name on the channel given as the index, into a [`MidiKeyName`](crate::MidiKeyName).
    pub const GET_MIDI_KEY_NAME: i32 = 66;
    pub const SHELL_GET_NEXT_PLUGIN: i32 = 70;
    pub const START_PROCESS: i32 = 71;
    pub const STOP_PROCESS: i32 = 72;
    pub const SET_PROCESS_PRECISION: i32 = 77;
}

/// VST 2.4 host time query. Positions in the musical timeline are quarter notes.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct TimeInfo {
    pub sample_pos: f64,
    pub sample_rate: f64,
    pub nanos: f64,
    pub ppq: f64,
    pub tempo: f64,
    pub bar_start: f64,
    pub cycle_start: f64,
    pub cycle_end: f64,
    pub numerator: i32,
    pub denominator: i32,
    pub smpte_offset: i32,
    pub smpte_rate: i32,
    pub next_clock: i32,
    pub flags: i32,
}

impl TimeInfo {
    pub const PLAYING: i32 = 1 << 1;
    pub const LOOPING: i32 = 1 << 2;
    pub const RECORDING: i32 = 1 << 3;
    pub const CYCLE: i32 = 1 << 12;
    pub const PPQ: i32 = 1 << 9;
    pub const TEMPO: i32 = 1 << 10;
    pub const BAR: i32 = 1 << 11;
    pub const SIGNATURE: i32 = 1 << 13;
}

/// What an effect asks of its host.
pub mod host {
    pub const AUTOMATE: i32 = 0;
    pub const VERSION: i32 = 1;
    pub const CURRENT_ID: i32 = 2;
    pub const IDLE: i32 = 3;
    pub const GET_TIME: i32 = 7;
    pub const PROCESS_EVENTS: i32 = 8;
    pub const IO_CHANGED: i32 = 13;
    pub const SIZE_WINDOW: i32 = 15;
    pub const GET_SAMPLE_RATE: i32 = 16;
    pub const GET_BLOCK_SIZE: i32 = 17;
    pub const GET_INPUT_LATENCY: i32 = 18;
    pub const GET_OUTPUT_LATENCY: i32 = 19;
    pub const GET_CURRENT_PROCESS_LEVEL: i32 = 23;
    pub const GET_AUTOMATION_STATE: i32 = 24;
    pub const GET_VENDOR_STRING: i32 = 32;
    pub const GET_PRODUCT_STRING: i32 = 33;
    pub const GET_VENDOR_VERSION: i32 = 34;
    pub const CAN_DO: i32 = 37;
    pub const GET_LANGUAGE: i32 = 38;
    pub const UPDATE_DISPLAY: i32 = 42;
    pub const BEGIN_EDIT: i32 = 43;
    pub const END_EDIT: i32 = 44;
}

pub mod category {
    pub const EFFECT: isize = 1;
    pub const SYNTH: isize = 2;
    pub const SHELL: isize = 10;
}

pub const MIDI_TYPE: i32 = 1;

/// Speaker layouts by their arrangement type.
pub mod speakers {
    pub const USER_DEFINED: i32 = -2;
    pub const EMPTY: i32 = -1;
    pub const MONO: i32 = 0;
    pub const STEREO: i32 = 1;
    pub const QUAD: i32 = 11;
    pub const SURROUND_51: i32 = 15;
    pub const SURROUND_71: i32 = 22;
    /// A speaker that isn't one of the named ones.
    pub const UNDEFINED: i32 = 0x7fff_ffff;
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct SpeakerProperties {
    pub azimuth: f32,
    pub elevation: f32,
    pub radius: f32,
    pub reserved: f32,
    pub name: [std::ffi::c_char; 64],
    pub kind: i32,
    pub future: [u8; 28],
}

/// A bus's speakers. Plugins read as many as `channels` says, so this holds more than the
/// eight the layout is usually declared with.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct SpeakerArrangement {
    pub kind: i32,
    pub channels: i32,
    pub speakers: [SpeakerProperties; 16],
}

impl SpeakerArrangement {
    /// The usual layout for `n` channels: stereo, quad, 5.1 and 7.1 by name, others user
    /// defined, with the speakers numbered from left in order.
    pub fn of(n: usize) -> SpeakerArrangement {
        let n = n.min(16);
        let kind = match n {
            0 => speakers::EMPTY,
            1 => speakers::MONO,
            2 => speakers::STEREO,
            4 => speakers::QUAD,
            6 => speakers::SURROUND_51,
            8 => speakers::SURROUND_71,
            _ => speakers::USER_DEFINED,
        };
        let speaker = |i: usize| SpeakerProperties { azimuth: 0.0, elevation: 0.0, radius: 0.0, reserved: 0.0, name: [0; 64], kind: if i < 11 { i as i32 + 1 } else { speakers::UNDEFINED }, future: [0; 28] };
        SpeakerArrangement { kind, channels: n as i32, speakers: std::array::from_fn(speaker) }
    }
}

/// A key's name, as `GET_MIDI_KEY_NAME` fills it in: empty for the usual name.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct MidiKeyName {
    pub program: i32,
    pub key: i32,
    pub name: [std::ffi::c_char; 64],
    pub reserved: i32,
    pub flags: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct MidiEvent {
    pub kind: i32,
    pub byte_size: i32,
    pub delta_frames: i32,
    pub flags: i32,
    pub note_length: i32,
    pub note_offset: i32,
    pub data: [u8; 4],
    pub detune: i8,
    pub note_off_velocity: u8,
    pub reserved: [u8; 2],
}

/// A list of events; the array really runs to `count`.
#[repr(C)]
pub struct Events {
    pub count: i32,
    pub reserved: isize,
    pub events: [*mut MidiEvent; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Rect {
    pub top: i16,
    pub left: i16,
    pub bottom: i16,
    pub right: i16,
}

pub mod param_flags {
    pub const IS_SWITCH: i32 = 1;
    pub const USES_INTEGER_MIN_MAX: i32 = 1 << 1;
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ParameterProperties {
    pub step: f32,
    pub small_step: f32,
    pub large_step: f32,
    pub label: [u8; 64],
    pub flags: i32,
    pub min_integer: i32,
    pub max_integer: i32,
    pub step_integer: i32,
    pub large_step_integer: i32,
    pub short_label: [u8; 8],
    pub display_index: i16,
    pub category: i16,
    pub params_in_category: i16,
    pub reserved: i16,
    pub category_label: [u8; 24],
    pub future: [u8; 16],
}

impl Default for ParameterProperties {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

/// A unique id as the four characters it usually spells, or `#` and its number when it doesn't.
pub fn id_text(id: i32) -> String {
    let b = id.to_be_bytes();
    if b.iter().all(|c| c.is_ascii_alphanumeric()) { String::from_utf8_lossy(&b).into_owned() } else { format!("#{id}") }
}

pub fn parse_id(text: &str) -> Option<i32> {
    match text.strip_prefix('#') {
        Some(n) => n.parse().ok(),
        None => <[u8; 4]>::try_from(text.as_bytes()).ok().map(i32::from_be_bytes),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_match_the_interface() {
        assert_eq!(size_of::<MidiEvent>(), 32);
        assert_eq!(size_of::<Rect>(), 8);
        if cfg!(target_pointer_width = "64") {
            assert_eq!(std::mem::offset_of!(AEffect, num_programs), 40);
            assert_eq!(std::mem::offset_of!(AEffect, unique_id), 112);
            assert_eq!(std::mem::offset_of!(AEffect, process_replacing), 120);
            assert_eq!(size_of::<AEffect>(), 192);
        }
    }

    #[test]
    fn ids_read_as_text() {
        assert_eq!(id_text(i32::from_be_bytes(*b"DwTg")), "DwTg");
        assert_eq!(parse_id("DwTg"), Some(i32::from_be_bytes(*b"DwTg")));
        assert_eq!(id_text(7), "#7");
        assert_eq!(parse_id("#7"), Some(7));
    }
}
