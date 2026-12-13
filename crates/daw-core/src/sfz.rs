//! Reading SFZ instruments into the regions a multisample oscillator plays.

use crate::synthesizer::Region;
use std::collections::HashMap;
use std::path::Path;

/// A MIDI note from a number or a name such as `c4`, `f#3` or `eb5`, middle C being `c4`.
pub fn note(v: &str) -> Option<u8> {
    if let Ok(n) = v.parse::<i32>() {
        return Some(n.clamp(0, 127) as u8);
    }
    let mut chars = v.chars();
    let base = match chars.next()?.to_ascii_lowercase() {
        'c' => 0,
        'd' => 2,
        'e' => 4,
        'f' => 5,
        'g' => 7,
        'a' => 9,
        'b' => 11,
        _ => return None,
    };
    let rest: String = chars.collect();
    let (shift, octave) = match rest.chars().next() {
        Some('#') => (1, &rest[1..]),
        Some('b') if rest.len() > 1 => (-1, &rest[1..]),
        _ => (0, rest.as_str()),
    };
    let octave: i32 = octave.parse().ok()?;
    Some(((octave + 1) * 12 + base + shift).clamp(0, 127) as u8)
}

fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        match (rest.find("//"), rest.find("/*")) {
            (Some(a), b) if b.is_none_or(|b| a < b) => {
                out.push_str(&rest[..a]);
                rest = rest[a..].find('\n').map_or("", |e| &rest[a + e..]);
            }
            (_, Some(b)) => {
                out.push_str(&rest[..b]);
                rest = rest[b..].find("*/").map_or("", |e| &rest[b + e + 2..]);
            }
            _ => {
                out.push_str(rest);
                rest = "";
            }
        }
    }
    out
}

type Opcodes = HashMap<String, String>;

fn region(levels: [&Opcodes; 4], dir: &Path, default_path: &str) -> Option<Region> {
    let get = |k: &str| levels.iter().rev().find_map(|l| l.get(k)).map(String::as_str);
    let num = |k: &str| get(k).and_then(|v| v.parse::<f32>().ok());
    let key = |k: &str| get(k).and_then(note);
    let sample = get("sample")?.replace('\\', "/");
    let path = dir.join(format!("{}{}", default_path.replace('\\', "/"), sample));
    let at = key("key");
    let root = key("pitch_keycenter").or(at).unwrap_or(60) as i32 - num("transpose").unwrap_or(0.0) as i32;
    let looped = matches!(get("loop_mode").or(get("loopmode")), Some("loop_continuous" | "loop_sustain"));
    let loop_frames = match (num("loop_start").or(num("loopstart")), num("loop_end").or(num("loopend"))) {
        (Some(a), Some(b)) if b > a => Some([a as u32, b as u32]),
        _ => None,
    };
    Some(Region {
        path,
        root: root.clamp(0, 127) as u8,
        keys: [key("lokey").or(at).unwrap_or(0), key("hikey").or(at).unwrap_or(127)],
        velocities: [num("lovel").unwrap_or(1.0).clamp(1.0, 127.0) as u8, num("hivel").unwrap_or(127.0).clamp(1.0, 127.0) as u8],
        tune: num("tune").unwrap_or(0.0),
        gain_db: num("volume").unwrap_or(0.0),
        looped,
        loop_frames,
    })
}

/// The regions of an SFZ file's text, its samples found from `dir`, the file's folder.
pub fn parse(text: &str, dir: &Path) -> Vec<Region> {
    let text = strip_comments(text).replace('<', "\n<").replace('>', ">\n");
    let (mut global, mut master, mut group, mut current) = (Opcodes::new(), Opcodes::new(), Opcodes::new(), Opcodes::new());
    let mut default_path = String::new();
    let mut header = String::new();
    let mut out = Vec::new();
    let mut flush = |header: &str, global: &Opcodes, master: &Opcodes, group: &Opcodes, current: &Opcodes, default_path: &str| {
        if header == "region" {
            out.extend(region([global, master, group, current], dir, default_path));
        }
    };
    for line in text.lines() {
        let line = line.trim();
        if let Some(h) = line.strip_prefix('<').and_then(|l| l.strip_suffix('>')) {
            flush(&header, &global, &master, &group, &current, &default_path);
            header = h.trim().to_ascii_lowercase();
            current.clear();
            match header.as_str() {
                "global" => {
                    global.clear();
                    master.clear();
                    group.clear();
                }
                "master" => {
                    master.clear();
                    group.clear();
                }
                "group" => group.clear(),
                _ => {}
            }
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        let mut pairs: Vec<(String, String)> = Vec::new();
        for token in line.split_whitespace() {
            match token.split_once('=') {
                Some((k, v)) if !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') => pairs.push((k.to_ascii_lowercase(), v.to_string())),
                _ => {
                    if let Some(last) = pairs.last_mut() {
                        last.1.push(' ');
                        last.1.push_str(token);
                    }
                }
            }
        }
        for (k, v) in pairs {
            let level = match header.as_str() {
                "control" => {
                    if k == "default_path" {
                        default_path = v;
                    }
                    continue;
                }
                "global" => &mut global,
                "master" => &mut master,
                "group" => &mut group,
                _ => &mut current,
            };
            level.insert(k, v);
        }
    }
    flush(&header, &global, &master, &group, &current, &default_path);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regions_take_their_group_and_global_opcodes_and_names_read_as_notes() {
        let text = "// a piano\n<control> default_path=Samples\\\n<global> volume=-3\n<group> lovel=1 hivel=64 loop_mode=loop_continuous\n<region> sample=Piano C4 soft.wav lokey=b3 hikey=c#4 pitch_keycenter=c4 tune=-12\n<region>sample=D4.wav key=62 loop_start=100 loop_end=900 /* inline */\n<group> lovel=65\n<region> sample=loud.wav key=60 volume=1";
        let r = parse(text, Path::new("/kits/piano"));
        assert_eq!(r.len(), 3);
        assert_eq!(r[0].path, Path::new("/kits/piano").join("Samples/Piano C4 soft.wav"));
        assert_eq!((r[0].keys, r[0].root, r[0].velocities, r[0].tune, r[0].gain_db, r[0].looped), ([59, 61], 60, [1, 64], -12.0, -3.0, true));
        assert_eq!((r[1].keys, r[1].root, r[1].loop_frames), ([62, 62], 62, Some([100, 900])));
        assert_eq!((r[2].velocities, r[2].gain_db, r[2].looped), ([65, 127], 1.0, false), "a new group starts afresh, the region's own volume wins");
        assert_eq!([note("c-1"), note("a4"), note("eb5"), note("x")], [Some(0), Some(69), Some(75), None]);
    }
}
