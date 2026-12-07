//! What REAPER keeps in its own settings rather than in a project, read from its resource
//! folder to apply as REAPER would on opening one of its projects: the numbers it gives MIDI
//! outputs and the ripple options.

/// The value of `key` in `[section]` of an ini file's text.
fn value<'a>(text: &'a str, section: &str, key: &str) -> Option<&'a str> {
    let mut inside = false;
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            inside = name.eq_ignore_ascii_case(section);
        } else if inside && let Some((k, v)) = line.split_once('=') {
            if k.trim().eq_ignore_ascii_case(key) {
                return Some(v.trim());
            }
        }
    }
    None
}

/// The name of the MIDI output REAPER numbers `n`, as a project's `MIDIOUT` gives it. Its
/// `reaper-midihw.ini` keeps each device's name at the number it gave it (`on{n}` in
/// `[mididevcache]`), so the numbers stay put as devices come and go; REAPER 7.86 numbers its
/// outputs by that list, not by the order Windows lists them in.
pub fn midi_output(midihw: &str, n: usize) -> Option<&str> {
    value(midihw, "mididevcache", &format!("on{n}")).filter(|v| !v.is_empty())
}

/// REAPER's `env_reduce` when reaper.ini has none: ripple all moves markers and envelopes on
/// every track but not the tempo map, and adds envelope edge points.
const ENV_REDUCE_DEFAULT: i64 = 0x407;
const EDGE_POINTS: i64 = 0x4;
const TEMPO: i64 = 0x80;
const NOT_ENVELOPES: i64 = 0x2000;
const NOT_MARKERS: i64 = 0x10000;

/// Ripple editing's options REAPER keeps in reaper.ini rather than the project, put on `r`:
/// whether rippling all tracks moves markers, the tempo map and every track's envelopes, and
/// whether envelopes get edge points. REAPER 7.86 keeps them as bits of `env_reduce`, found by
/// toggling each action and reading the file.
pub fn ripple(reaper_ini: Option<&str>, r: &mut crate::ripple::Ripple) {
    let bits = reaper_ini.and_then(|t| value(t, "reaper", "env_reduce")).and_then(|v| v.parse::<i64>().ok()).unwrap_or(ENV_REDUCE_DEFAULT);
    r.markers = bits & NOT_MARKERS == 0;
    r.tempo = bits & TEMPO != 0;
    r.envelopes = bits & NOT_ENVELOPES == 0;
    r.edge_points = bits & EDGE_POINTS != 0;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn midi_outputs_go_by_reapers_own_numbers() {
        let midihw = "[mididevcache]\not0=1\non0=Babyface Midi Port 1\not1=1\non1=Microsoft GS Wavetable Synth\nit0=1\nin0=Babyface Midi Port 1\n";
        assert_eq!(midi_output(midihw, 0), Some("Babyface Midi Port 1"));
        assert_eq!(midi_output(midihw, 1), Some("Microsoft GS Wavetable Synth"));
        assert_eq!(midi_output(midihw, 2), None);
        assert_eq!(midi_output("[other]\non0=x", 0), None);
    }

    #[test]
    fn ripple_options_come_from_env_reduce() {
        let mut r = crate::ripple::Ripple { markers: false, tempo: true, envelopes: false, edge_points: false, ..Default::default() };
        ripple(Some("[reaper]\nprefs_x=1\n"), &mut r);
        assert!(r.markers && !r.tempo && r.envelopes && r.edge_points, "REAPER's defaults when it saved none");
        ripple(Some("[reaper]\nenv_reduce=74883\n"), &mut r);
        assert!(!r.markers && r.tempo && !r.envelopes && !r.edge_points, "74883 is every option turned over from the default 1031");
        ripple(Some("[reaper]\nenv_reduce=74887\n"), &mut r);
        assert!(r.edge_points);
        ripple(None, &mut r);
        assert!(r.markers && !r.tempo && r.envelopes && r.edge_points);
    }
}
