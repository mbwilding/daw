//! What every built-in function, variable, section and header line does, for completion and
//! hover. Each function's `kinds` says which arguments it writes to, as the compiler's table
//! does: `v` a value, `p` a variable it sets, a trailing `*` repeating the kind before it.

/// A built-in function.
pub struct Builtin {
    pub name: &'static str,
    /// Its parameters as written in a call, optional ones in brackets.
    pub params: &'static str,
    pub least: usize,
    /// The most arguments it takes, `None` for any number.
    pub most: Option<usize>,
    pub kinds: &'static str,
    pub doc: &'static str,
}

impl Builtin {
    pub fn signature(&self) -> String {
        format!("{}({})", self.name, self.params)
    }

    /// Whether argument `i` is a variable the function sets.
    pub fn writes(&self, i: usize) -> bool {
        let k = self.kinds.as_bytes();
        let kind = match k.get(i) {
            Some(b'*') => k.get(i.wrapping_sub(1)).copied(),
            Some(&c) => Some(c),
            None if k.last() == Some(&b'*') => k.len().checked_sub(2).map(|j| k[j]),
            None => None,
        };
        kind == Some(b'p')
    }
}

const fn f(name: &'static str, params: &'static str, least: usize, most: Option<usize>, kinds: &'static str, doc: &'static str) -> Builtin {
    Builtin { name, params, least, most, kinds, doc }
}

const ANY: Option<usize> = None;
const fn n(k: usize) -> Option<usize> {
    Some(k)
}

pub const FUNCTIONS: &[Builtin] = &[
    f("sin", "angle", 1, n(1), "v", "The sine of an angle in radians."),
    f("cos", "angle", 1, n(1), "v", "The cosine of an angle in radians."),
    f("tan", "angle", 1, n(1), "v", "The tangent of an angle in radians."),
    f("asin", "x", 1, n(1), "v", "The arc sine of x, in radians."),
    f("acos", "x", 1, n(1), "v", "The arc cosine of x, in radians."),
    f("atan", "x", 1, n(1), "v", "The arc tangent of x, in radians."),
    f("atan2", "y, x", 2, n(2), "vv", "The angle of the point (x, y) from the x axis, in radians, using both signs to pick the quadrant."),
    f("sqrt", "x", 1, n(1), "v", "The square root of x's magnitude."),
    f("sqr", "x", 1, n(1), "v", "x squared."),
    f("pow", "x, y", 2, n(2), "vv", "x raised to the power y."),
    f("exp", "x", 1, n(1), "v", "e raised to the power x."),
    f("log", "x", 1, n(1), "v", "The natural logarithm of x."),
    f("log10", "x", 1, n(1), "v", "The base 10 logarithm of x."),
    f("abs", "x", 1, n(1), "v", "The magnitude of x."),
    f("min", "a, b", 2, n(2), "vv", "The smaller of a and b."),
    f("max", "a, b", 2, n(2), "vv", "The larger of a and b."),
    f("sign", "x", 1, n(1), "v", "1 when x is positive, -1 when negative, 0 when zero."),
    f("floor", "x", 1, n(1), "v", "The largest whole number not above x."),
    f("ceil", "x", 1, n(1), "v", "The smallest whole number not below x."),
    f("invsqrt", "x", 1, n(1), "v", "A fast approximation of 1 / sqrt(x)."),
    f("rand", "max", 1, n(1), "v", "A random number from 0 up to max."),
    f("loop", "count, code", 2, n(2), "vv", "Run code count times. The count is read once, before the first run."),
    f("while", "code", 1, n(2), "vv", "Run code until it evaluates to zero, at least once. while(condition) (code) checks the condition first instead."),
    f("spl", "channel", 1, n(1), "v", "The sample of a channel from 0, as splN is, picked at run time."),
    f("slider", "index", 1, n(1), "v", "The value of a slider by its number from 1, as sliderN is, picked at run time."),
    f("memcpy", "dest, src, length", 3, n(3), "vvv", "Copy length values of memory from src to dest. The ranges may overlap."),
    f("memset", "dest, value, length", 3, n(3), "vvv", "Set length values of memory from dest to value."),
    f("freembuf", "top", 1, n(1), "v", "Tell the host memory from top up is no longer used, so it may be freed."),
    f("mem_get_values", "offset, ...", 1, ANY, "vp*", "Read memory from offset into each variable named after it, one value each."),
    f("mem_set_values", "offset, ...", 1, ANY, "v*", "Write each value after offset into memory from offset on."),
    f("mem_multiply_sum", "src1, src2, length", 3, n(3), "vvv", "The sum of length products of src1 and src2 taken pairwise. src2 of -1 sums the squares of src1, -2 sums its magnitudes."),
    f("mem_insert_shuffle", "buf, length, value", 3, n(3), "vvv", "Shift length values at buf up by one, put value at buf, and give the value that fell off the end."),
    f("__memtop", "", 0, n(0), "", "The size of the effect's memory, in values."),
    f("stack_push", "value", 1, n(1), "v", "Push a value onto the stack and give it."),
    f("stack_pop", "var", 1, n(1), "p", "Pop the top of the stack into var, and give it."),
    f("stack_peek", "index", 1, n(1), "v", "The value index places below the top of the stack, 0 being the top."),
    f("stack_exch", "var", 1, n(1), "p", "Swap var with the top of the stack."),
    f("sliderchange", "mask_or_slider", 1, n(1), "v", "Tell the host sliders changed: a bit mask (2^0 for slider1) or a slider itself."),
    f("slider_automate", "mask_or_slider, [end_touch]", 1, n(2), "vv", "Record a change to sliders as automation: a bit mask or a slider. end_touch ends the touch."),
    f("slider_show", "mask_or_slider, [value]", 1, n(2), "vv", "Show (1), hide (0) or toggle (-1) sliders, a bit mask or a slider, and give the mask of those shown."),
    f("slider_next_chg", "index, next_value", 2, n(2), "vv", "When sample accurate automation is on, the frame of a slider's next change in this block. This host gives -1: no more changes."),
    f("__denormal_likely", "x", 1, n(1), "v", "A hint that x is likely to be denormal. Gives x."),
    f("__denormal_unlikely", "x", 1, n(1), "v", "A hint that x is unlikely to be denormal. Gives x."),
    f("midirecv", "offset, msg1, msg2, [msg3]", 3, n(4), "pppp", "Take the next MIDI message of the block: its frame in offset and its bytes in msg1 and msg2 (with msg3), or msg1 and msg23 packed. Gives zero when there are none left."),
    f("midisend", "offset, msg1, msg2, [msg3]", 3, n(4), "vvvv", "Send a MIDI message at a frame of the block: status msg1, data msg2 and msg3, or msg2 holding both data bytes."),
    f("midisend_buf", "offset, buf, length", 3, n(3), "vvv", "Send a message of length bytes from memory at buf, SysEx included."),
    f("midirecv_buf", "offset, buf, max_length", 3, n(3), "pvv", "Take the next MIDI message into memory at buf, SysEx included, its frame in offset. Gives its length, or zero."),
    f("midisyx", "offset, buf, length", 3, n(3), "vvv", "Send SysEx from memory at buf, one byte per value, without the F0 and F7."),
    f("midisend_str", "offset, string", 2, n(2), "vv", "Send a MIDI message held in a string."),
    f("midirecv_str", "offset, string", 2, n(2), "pv", "Take the next MIDI message into a string."),
    f("fft", "buf, size", 2, n(2), "vv", "A complex FFT in place over size pairs of real and imaginary values at buf. size is a power of two from 16 to 32768. The output is in a shuffled order: fft_permute puts it in order."),
    f("ifft", "buf, size", 2, n(2), "vv", "The inverse of fft, in place. Shuffled input as fft gives: fft_ipermute shuffles ordered input."),
    f("fft_real", "buf, size", 2, n(2), "vv", "An FFT of size real values at buf, in place, giving size/2 complex bins."),
    f("ifft_real", "buf, size", 2, n(2), "vv", "The inverse of fft_real, in place."),
    f("fft_permute", "buf, size", 2, n(2), "vv", "Put fft's output in order."),
    f("fft_ipermute", "buf, size", 2, n(2), "vv", "Shuffle ordered values into the order ifft takes."),
    f("convolve_c", "dest, src, size", 3, n(3), "vvv", "Multiply size complex values at dest by those at src, for convolution after an fft."),
    f("mdct", "buf, size", 2, n(2), "vv", "A modified discrete cosine transform in place over size values at buf."),
    f("imdct", "buf, size", 2, n(2), "vv", "The inverse of mdct, in place."),
    f("file_open", "slider_or_name", 1, n(1), "p", "Open the file a file slider picks, or a named file in REAPER's Data folder. Gives a handle, or a negative number when it can't."),
    f("file_close", "handle", 1, n(1), "v", "Close a file."),
    f("file_rewind", "handle", 1, n(1), "v", "Go back to the start of a file."),
    f("file_var", "handle, var", 2, n(2), "vp", "Read the next value into var, or write var in @serialize when saving. Handle 0 is the saved state."),
    f("file_mem", "handle, offset, length", 3, n(3), "vvv", "Read or write length values of memory at offset. Gives how many."),
    f("file_avail", "handle", 0, n(1), "v", "How many values are left to read, or -1 while @serialize writes."),
    f("file_riff", "handle, channels, rate", 3, n(3), "vpp", "Read a WAV file's header, setting channels and rate, so file_mem reads its samples."),
    f("file_text", "handle", 1, n(1), "v", "Read the file as text, numbers taken from it one by one. Gives 1 for a text file."),
    f("file_string", "handle, string", 2, n(2), "vv", "Read or write a string in @serialize."),
    f("file_exists", "name", 1, n(1), "v", "Whether a file exists. This host gives 0."),
    f("strlen", "str", 1, n(1), "v", "The length of a string in bytes."),
    f("strcpy", "dest, src", 2, n(2), "vv", "Copy src into dest, and give dest."),
    f("strcat", "dest, src", 2, n(2), "vv", "Add src to the end of dest, and give dest."),
    f("strcmp", "a, b", 2, n(2), "vv", "Compare two strings: negative, zero or positive."),
    f("stricmp", "a, b", 2, n(2), "vv", "Compare two strings ignoring case."),
    f("strncmp", "a, b, n", 3, n(3), "vvv", "Compare at most n bytes of two strings."),
    f("strnicmp", "a, b, n", 3, n(3), "vvv", "Compare at most n bytes of two strings ignoring case."),
    f("strncpy", "dest, src, n", 3, n(3), "vvv", "Copy at most n bytes of src into dest."),
    f("strncat", "dest, src, n", 3, n(3), "vvv", "Add at most n bytes of src to the end of dest."),
    f("strcpy_from", "dest, src, offset", 3, n(3), "vvv", "Copy src into dest from byte offset on."),
    f("strcpy_substr", "dest, src, offset, [length]", 3, n(4), "vvvv", "Copy part of src into dest: from offset (from the end when negative), length bytes (all but that many when negative)."),
    f("str_getchar", "str, index, [type]", 2, n(3), "vvv", "The byte at index of a string (from the end when negative). type reads wider values: 's' 16 bit, 'i' 32 bit, 'f' float and so on."),
    f("str_setchar", "str, index, value, [type]", 3, n(4), "vvvv", "Set the byte at index of a string, as str_getchar reads it."),
    f("str_delsub", "str, pos, length", 3, n(3), "vvv", "Delete length bytes from pos of a string."),
    f("str_insert", "str, src, pos", 3, n(3), "vvv", "Insert src into a string at pos."),
    f("strcpy_fromslider", "str, slider", 2, n(2), "vv", "Copy the text a file slider shows into a string."),
    f("sprintf", "dest, format, ...", 2, ANY, "v*", "Format values into dest as C's sprintf does: %d, %f, %x, %s, %c, %%, with widths and precision. Gives dest."),
    f("printf", "format, ...", 1, ANY, "v*", "Format values as sprintf does, for the debug output."),
    f("match", "needle, haystack, ...", 2, ANY, "vvp*", "Whether haystack matches a pattern: * any text, ? one character, %d %s and so on to read parts into the variables after it."),
    f("matchi", "needle, haystack, ...", 2, ANY, "vvp*", "match, ignoring case."),
    f("atomic_setifequal", "var, value, compare", 3, n(3), "pvv", "Set var to value when it equals compare, atomically, and give what it held."),
    f("atomic_exch", "var, value", 2, n(2), "pv", "Swap var with value atomically, and give what it held."),
    f("atomic_add", "var, value", 2, n(2), "pv", "Add value to var atomically, and give the sum."),
    f("atomic_set", "var, value", 2, n(2), "pv", "Set var to value atomically."),
    f("atomic_get", "var", 1, n(1), "p", "Read var atomically."),
    f("get_host_numchan", "", 0, n(0), "", "How many channels the track has."),
    f("set_host_numchan", "channels", 1, n(1), "v", "Ask for the track to have this many channels. This host leaves it."),
    f("get_pin_mapping", "inout, pin, start_channel, channel_mask", 4, n(4), "vvvv", "Read the pin mapper's routing. This host gives 0."),
    f("set_pin_mapping", "inout, pin, start_channel, channel_mask, mapping", 5, n(5), "vvvvv", "Set the pin mapper's routing. This host leaves it."),
    f("get_pinmapper_flags", "", 0, n(1), "v", "The pin mapper's flags. This host gives 0."),
    f("set_pinmapper_flags", "flags", 1, n(1), "v", "Set the pin mapper's flags. This host leaves them."),
    f("get_host_placement", "[chain_pos], [flags]", 0, n(2), "pp", "Where the effect sits: a track's chain, a take's and so on. This host gives 0."),
    f("export_buffer_to_project", "buf, length, channels, rate, track, [flags], [tempo], [planar_pitch]", 5, n(8), "vvvvvvvv", "Put audio from memory into the project as a new item. This host leaves it."),
    f("sleep", "ms", 1, n(1), "v", "Wait a number of milliseconds, in @gfx only. This host doesn't wait."),
    f("time", "[var]", 0, n(1), "p", "The time of day in seconds. This host gives 0."),
    f("time_precise", "[var]", 0, n(1), "p", "A precise time in seconds for measuring. This host gives 0."),
    f("extension_api", "name, ...", 1, ANY, "v*", "Call a function a REAPER extension provides. This host gives 0."),
    f("gfx_set", "r, [g], [b], [a], [mode], [dest], [a2]", 1, n(7), "vvvvvvv", "Set gfx_r, gfx_g, gfx_b, gfx_a, gfx_mode, gfx_dest and gfx_a2 at once. g and b default to r."),
    f("gfx_lineto", "x, y, [antialias]", 2, n(3), "vvv", "Draw a line from gfx_x, gfx_y to x, y and move there."),
    f("gfx_line", "x, y, x2, y2, [antialias]", 4, n(5), "vvvvv", "Draw a line from x, y to x2, y2."),
    f("gfx_rectto", "x, y", 2, n(2), "vv", "Fill a rectangle from gfx_x, gfx_y to x, y and move there."),
    f("gfx_rect", "x, y, w, h, [filled]", 4, n(5), "vvvvv", "Fill (or outline) a rectangle."),
    f("gfx_roundrect", "x, y, w, h, radius, [antialias]", 5, n(6), "vvvvvv", "Outline a rectangle with round corners."),
    f("gfx_arc", "x, y, r, angle1, angle2, [antialias]", 5, n(6), "vvvvvv", "Draw an arc of a circle between two angles in radians."),
    f("gfx_circle", "x, y, r, [fill], [antialias]", 3, n(5), "vvvvv", "Draw a circle, filled or not."),
    f("gfx_triangle", "x1, y1, x2, y2, x3, y3, ...", 6, ANY, "v*", "Fill a polygon of three or more points."),
    f("gfx_gradrect", "x, y, w, h, r, g, b, a, [drdx], [dgdx], [dbdx], [dadx], [drdy], [dgdy], [dbdy], [dady]", 8, n(16), "v*", "Fill a rectangle with a colour that changes across and down it."),
    f("gfx_muladdrect", "x, y, w, h, mul_r, mul_g, mul_b, [mul_a], [add_r], [add_g], [add_b], [add_a]", 7, n(12), "v*", "Multiply a rectangle's colours and add to them."),
    f("gfx_deltablit", "src, srcs, srct, srcw, srch, destx, desty, destw, desth, dsdx, dtdx, dsdy, dtdy, dsdxdy, dtdxdy, [usecliprect]", 15, n(16), "v*", "Blit an image with source coordinates that change across the destination."),
    f("gfx_transformblit", "src, destx, desty, destw, desth, div_w, div_h, table", 8, n(8), "v*", "Blit an image through a grid of source coordinates in memory."),
    f("gfx_blurto", "x, y", 2, n(2), "vv", "Blur the rectangle from gfx_x, gfx_y to x, y and move there."),
    f("gfx_drawnumber", "n, digits", 2, n(2), "vv", "Draw a number with this many digits after the point at gfx_x, gfx_y."),
    f("gfx_drawchar", "char", 1, n(1), "v", "Draw a character at gfx_x, gfx_y."),
    f("gfx_drawstr", "str, [flags], [right], [bottom]", 1, n(4), "vvvv", "Draw a string at gfx_x, gfx_y, or aligned in the box to right, bottom by flags."),
    f("gfx_measurestr", "str, w, h", 3, n(3), "vpp", "Set w and h to the size a string draws at."),
    f("gfx_measurechar", "char, w, h", 3, n(3), "vpp", "Set w and h to the size a character draws at."),
    f("gfx_printf", "format, ...", 1, ANY, "v*", "Draw formatted text at gfx_x, gfx_y, as sprintf formats it."),
    f("gfx_setfont", "index, [face], [size], [flags]", 1, n(4), "vvvv", "Pick font index, giving it a face, size and flags. 0 is the default font."),
    f("gfx_getfont", "[str]", 0, n(1), "v", "The font in use, and its face into str."),
    f("gfx_blit", "src, scale, rotation, [srcx], [srcy], [srcw], [srch], [destx], [desty], [destw], [desth], [rotxoffs], [rotyoffs]", 3, n(13), "v*", "Draw image src (or -1, the frame) scaled and rotated, or a part of it into a rectangle."),
    f("gfx_blitext", "src, coordinates, rotation", 3, n(3), "vvv", "gfx_blit with its coordinates read from memory."),
    f("gfx_setimgdim", "image, w, h", 3, n(3), "vvv", "Size an offscreen image, clearing it."),
    f("gfx_getimgdim", "image, w, h", 3, n(3), "vpp", "Set w and h to an image's size."),
    f("gfx_loadimg", "image, filename", 2, n(2), "vv", "Load a PNG or JPEG into an image. Gives the image, or -1."),
    f("gfx_setpixel", "r, g, b", 3, n(3), "vvv", "Set the pixel at gfx_x, gfx_y."),
    f("gfx_getpixel", "r, g, b", 3, n(3), "ppp", "Read the pixel at gfx_x, gfx_y into r, g and b."),
    f("gfx_showmenu", "str", 1, n(1), "v", "Show a menu at the mouse: items split by |, # greys one out, ! ticks it, > opens a submenu and < ends it. Gives the item picked from 1, or 0."),
    f("gfx_setcursor", "resource_id, [name]", 1, n(2), "vv", "Set the mouse cursor's shape."),
    f("gfx_getdropfile", "index, [str]", 1, n(2), "vv", "The name of a file dropped on the effect's interface by its number from 0, into str. Gives 0 past the last; a negative index clears the list."),
    f("gfx_getsyscol", "", 0, n(1), "v", "The system's window colour, as 0xRRGGBB."),
    f("gfx_getchar", "[char], [unicode]", 0, n(2), "vp", "The next key pressed, or with char, whether that key is down."),
];

/// A built-in variable, or a family of them (`spl`, `slider`, `reg`).
pub struct Var {
    pub name: &'static str,
    pub doc: &'static str,
}

const fn v(name: &'static str, doc: &'static str) -> Var {
    Var { name, doc }
}

pub const VARS: &[Var] = &[
    v("srate", "The sample rate, in Hz."),
    v("num_ch", "How many channels the effect has."),
    v("samplesblock", "How many frames this block has, in @block."),
    v("tempo", "The tempo in beats per minute."),
    v("play_state", "0 stopped, 1 playing, 2 paused, 5 recording, 6 paused while recording."),
    v("play_position", "Where playback is, in seconds from the project's start."),
    v("beat_position", "Where playback is, in beats from the project's start."),
    v("ts_num", "The time signature's beats per bar."),
    v("ts_denom", "The time signature's beat length: 4 for quarter notes."),
    v("pdc_delay", "Frames of delay the effect adds, for the host to make up."),
    v("pdc_bot_ch", "The first channel pdc_delay applies to."),
    v("pdc_top_ch", "The channel after the last that pdc_delay applies to."),
    v("pdc_midi", "Set to 1 to delay MIDI by pdc_delay too."),
    v("ext_noinit", "Set to 1 in @init so starting playback doesn't run @init again."),
    v("ext_nodenorm", "Set to 1 so input samples don't get a tiny offset against denormals."),
    v("ext_tail_size", "How long the effect rings after its input stops, in frames: -1 forever, -2 silent from the start."),
    v("ext_midi_bus", "Set to 1 to see MIDI on every bus, midi_bus naming each message's."),
    v("midi_bus", "The bus of the MIDI message just received, or to send on."),
    v("ext_gr_meter", "Gain reduction in dB to show on the track's meter."),
    v("ext_reset_mode", "What resetting the effect does."),
    v("trigger", "Bits set by the host's trigger buttons, cleared as read."),
    v("gmem", "Memory shared by every effect naming the same options:gmem, read as gmem[index]."),
    v("this", "The namespace a function was called through, as in this.phase."),
    v("gfx_r", "The red part of the drawing colour, from 0 to 1."),
    v("gfx_g", "The green part of the drawing colour, from 0 to 1."),
    v("gfx_b", "The blue part of the drawing colour, from 0 to 1."),
    v("gfx_a", "The drawing colour's opacity, from 0 to 1."),
    v("gfx_a2", "The opacity written into the destination's alpha."),
    v("gfx_w", "The drawing area's width in pixels."),
    v("gfx_h", "The drawing area's height in pixels."),
    v("gfx_x", "Where drawing starts across, moved by text and lineto."),
    v("gfx_y", "Where drawing starts down."),
    v("gfx_mode", "How drawing blends: 0 normal, 1 additive and so on."),
    v("gfx_clear", "The colour the frame is cleared to, as 0xBBGGRR, or -1 to leave it."),
    v("gfx_dest", "The image drawing goes into, -1 being the frame."),
    v("gfx_texth", "The height of a line of text in the current font."),
    v("gfx_ext_retina", "Set to 1 to draw at a high DPI screen's full size, then 2 when it's that."),
    v("gfx_ext_flags", "Flags about how @gfx runs: 1 when embedded in the track's controls."),
    v("mouse_x", "The mouse's position across the drawing area."),
    v("mouse_y", "The mouse's position down the drawing area."),
    v("mouse_cap", "Which buttons and keys are held: 1 left, 2 right, 4 Ctrl, 8 Shift, 16 Alt, 32 Windows, 64 middle."),
    v("mouse_wheel", "The wheel's movement since last cleared, 120 a notch."),
    v("mouse_hwheel", "The sideways wheel's movement since last cleared."),
];

/// A built-in variable's documentation, the numbered families included.
pub fn var(name: &str) -> Option<String> {
    if let Some(d) = VARS.iter().find(|v| v.name == name) {
        return Some(d.doc.to_string());
    }
    let num = |prefix: &str, max: u32| name.strip_prefix(prefix).filter(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()) && (d.len() == 1 || !d.starts_with('0'))).and_then(|d| d.parse::<u32>().ok()).filter(|&k| k <= max);
    if let Some(k) = num("spl", 63) {
        return Some(format!("Channel {}'s sample, read and written in @sample.", k + 1));
    }
    if let Some(k) = num("slider", 256).filter(|&k| k > 0) {
        return Some(format!("Slider {k}'s value."));
    }
    if name.len() == 5 && name.starts_with("reg") && name[3..].bytes().all(|b| b.is_ascii_digit()) {
        return Some("A register shared by every JS effect.".into());
    }
    if name.starts_with("_global.") {
        return Some("A variable shared by every JS effect.".into());
    }
    None
}

pub fn function(name: &str) -> Option<&'static Builtin> {
    FUNCTIONS.iter().find(|b| b.name == name)
}

pub const KEYWORDS: &[(&str, &str)] = &[
    ("function", "function name(params) local(...) instance(...) globals(...) ( body ): a function, inlined where it's called."),
    ("local", "local(names): variables of the function's own, kept between calls."),
    ("static", "static(names): the same as local."),
    ("instance", "instance(names): variables kept per namespace the function is called through."),
    ("globals", "globals(names): the only global variables the function reaches; other names are its own."),
    ("global", "global(names): the same as globals."),
];

pub const SECTIONS: &[(&str, &str)] = &[
    ("init", "Runs when the effect loads, when the sample rate changes and when playback starts."),
    ("slider", "Runs after @init and whenever a slider changes."),
    ("block", "Runs before each block of samples."),
    ("sample", "Runs for every sample frame, with spl0 and the rest holding the channels."),
    ("serialize", "Saves and loads state beyond the sliders with file_var and file_mem."),
    ("gfx", "Draws the effect's own interface. @gfx width height asks for a size."),
];

pub const HEADERS: &[(&str, &str)] = &[
    ("desc:", "The effect's name, as lists show it."),
    ("tags:", "Words to find the effect by."),
    ("author:", "Who made the effect."),
    ("slider1:", "sliderN:var=default<min,max,step{option,...}>Name: a control. A leading - in the name hides it, /folder:default:Name picks a file."),
    ("in_pin:", "Names an input channel, one line each. in_pin:none means none."),
    ("out_pin:", "Names an output channel, one line each. out_pin:none means none."),
    ("import", "import file.jsfx-inc: puts another file's code before this one's, section by section."),
    ("options:", "options: gmem=name maxmem=values no_meter and so on."),
    ("filename:", "filename:N,path: a file the effect reads, for file_open(N)."),
];

pub fn header(key: &str) -> Option<&'static str> {
    let key = if key.starts_with("slider") && key.ends_with(':') { "slider1:" } else { key };
    HEADERS.iter().find(|(k, _)| *k == key).map(|(_, d)| *d)
}
