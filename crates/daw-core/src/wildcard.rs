//! REAPER's render wildcards: a file name pattern such as `$project - $region` filled in for
//! each file a render makes.

use crate::project::{Item, Project, Region, Track, TrackId};
use crate::render::{RenderFormat, RenderSpec, Stamp};
use std::path::{Path, PathBuf};

/// The wildcards a render's name can hold, as REAPER's, and what each becomes. A `/` in a name
/// makes folders. As in REAPER, a capital first letter (`$Track`) capitalises the first letter,
/// the first two (`$TRack`) each word's, all of them every letter, and a small first and capital
/// second letter (`$tRack`) none. After a wildcard, `[01]` pads a number to that many digits
/// (counters start at the number given), `[<N]` keeps the first N characters and `<XY>` puts Y
/// for each X (`$track< >` drops spaces). When one comes out empty, a space, dash, underscore or
/// dot next to it goes too.
pub const WILDCARDS: &[(&str, &str)] = &[
    ("$project", "the project's name"),
    ("$projectbase", "the project's name without a number on its end"),
    ("$title", "the project's title, its name when it has none"),
    ("$author", "the project's author"),
    ("$projectnotes", "the project's notes"),
    ("$projectnotes(name)", "the value of a name=value line in the project's notes"),
    ("$projectdirectory", "the folder the project is in"),
    ("$projectdirectory2", "that folder's parent, 3 for its parent's and so on"),
    ("$projectlength", "how long the project is"),
    ("$projectlength(format)", "how long the project is, as time, beats, meas.beat, totbeat, hmsf, frames and the rest"),
    ("$tempo", "the tempo where the file starts"),
    ("$timesignature", "the time signature where the file starts, as 4-4"),
    ("$timesigfull", "the time signature, as 4/4"),
    ("$timesignum", "its beats in a bar"),
    ("$timesigdenom", "its beat's note"),
    ("$playrate", "the transport's play rate"),
    ("$track", "the stem's track, or Master"),
    ("$trackslashes", "the stem's track, a / in its name making a folder"),
    ("$tracknumber", "the stem's track number"),
    ("$tracknameornumber", "the stem's track, or Track and its number when it has no name"),
    ("$seltrack", "the first selected track that isn't muted, rendered or not"),
    ("$folders", "every folder the stem's track is in, as folders"),
    ("$folders[X]", "every folder the stem's track is in, joined by X"),
    ("$parent", "the folder the stem's track is in"),
    ("$fx", "the effects on the stem's track (and the item's take), joined by _"),
    ("$fx[X]", "the effects, joined by X"),
    ("$region", "the region's name, or its number when it has none"),
    ("$regionname", "the region's name"),
    ("$region(name)", "the value of name=value in the region's name"),
    ("$region(name)[s]", "the value of name=value in the region's name, parts split by s"),
    ("$regionnumber", "the region's number"),
    ("$regionnumber[N]", "N for region 1, N+1 for region 2 and so on"),
    ("$region{lane}", "a region in that ruler lane (there is one, lane 1)"),
    ("$marker", "the marker where the file starts, or the last one before it, or its number"),
    ("$markername", "that marker's name"),
    ("$marker(name)", "the value of name=value in that marker's name"),
    ("$marker(name)[s]", "the value of name=value in that marker's name, parts split by s"),
    ("$markernumber", "that marker's number"),
    ("$markernumber[N]", "N for marker 1, N+1 for marker 2 and so on"),
    ("$marker{lane}", "a marker in that ruler lane (there is one, lane 1)"),
    ("$item", "the item's take"),
    ("$itemnumber", "the item's number on its track"),
    ("$itemnotes", "the item's notes"),
    ("$itemnotes(name)", "the value of a name=value line in the item's notes"),
    ("$takemarker", "the first take marker inside the item"),
    ("$takemarker(name)", "the value of name=value in that take marker"),
    ("$takemarker(name)[s]", "the value of name=value in that take marker, parts split by s"),
    ("$lane", "the item's fixed lane, or the stem's track's only playing lane"),
    ("$start", "where the file starts, as M-SS.TTT"),
    ("$end", "where the file ends, as M-SS.TTT"),
    ("$length", "how long the file is, as M-SS.TTT"),
    ("$startbeats", "where the file starts, as measures.beats"),
    ("$endbeats", "where the file ends, as measures.beats"),
    ("$lengthbeats", "how long the file is, as measures.beats"),
    ("$starttc", "where the file starts, as HH.MM.SS.FF at the project frame rate"),
    ("$endtc", "where the file ends, as HH.MM.SS.FF"),
    ("$startframes", "where the file starts, in frames at the project frame rate"),
    ("$endframes", "where the file ends, in frames"),
    ("$lengthframes", "how long the file is, in frames"),
    ("$startseconds", "where the file starts, in whole seconds"),
    ("$endseconds", "where the file ends, in whole seconds"),
    ("$lengthseconds", "how long the file is, in whole seconds"),
    ("$lenhh", "its length's hours"),
    ("$lenmm", "its length's minutes past the hour"),
    ("$lenss", "its length's seconds past the minute"),
    ("$lentt", "its length's milliseconds past the second"),
    ("$filenumber", "1 for the first file, 2 for the second"),
    ("$filenumber[N]", "N for the first file, N+1 for the second"),
    ("$filecount", "how many files this render makes"),
    ("$note", "C0 for the first file, C#0 for the second"),
    ("$note[X]", "X (as B2) for the first file, the note above for the second"),
    ("$natural", "C0 for the first file, D0 for the second"),
    ("$namenumber", "1 for the first region or item with its name, 2 for the second"),
    ("$timelineorder", "1 for the first file in time, 2 for the second"),
    ("$timelineorder[N]", "N for the first file in time, N+1 for the second"),
    ("$timelineorder_track", "1 for the first file in time on its track, 2 for the second"),
    ("$timelineorder_track[N]", "N for the first file in time on its track"),
    ("$format", "the file format, as wav"),
    ("$samplerate", "the sample rate, as 48000"),
    ("$sampleratek", "the sample rate in kHz, as 48"),
    ("$bitdepth", "the bit depth, as 24"),
    ("$channels", "how many channels the file has"),
    ("$chid", "a channel's name when a file is split into one per channel (none here)"),
    ("$date", "today, as 2026-12-04"),
    ("$time", "the time, as 14-30-05"),
    ("$datetime", "the date and time"),
    ("$year", "the year, as 2026"),
    ("$year2", "the year, as 26"),
    ("$month", "the month, as 12"),
    ("$monthname", "the month's name"),
    ("$day", "the day of the month, as 04"),
    ("$dayname", "the day of the week"),
    ("$hour", "the hour, 00 to 23"),
    ("$hour12", "the hour, 1 to 12"),
    ("$ampm", "am or pm"),
    ("$minute", "the minute"),
    ("$second", "the second"),
    ("$localtime", "the date and time written out"),
    ("$uniqueid", "a random hexadecimal string"),
    ("$uniqueid[N]", "N random hexadecimal digits, 8 to 16"),
    ("$ifprev(text)", "text when the wildcard before comes out as anything"),
    ("$ifnext(text)", "text when the wildcard after comes out as anything"),
    ("$ifboth(text)", "text when the wildcards before and after both do"),
    ("$ifprevis(condition,text)", "the wildcard before as text when it comes out as condition"),
    ("$ifnextis(condition,text)", "the wildcard after as text when it comes out as condition"),
    ("$user", "who is logged in"),
    ("$computer", "the computer's name"),
];

/// Names REAPER also takes, and what each stands for.
const ALIASES: &[(&str, &str)] = &[
    ("$projectname", "$project"),
    ("$notes", "$projectnotes"),
    ("$directory", "$projectdirectory"),
    ("$projectlen", "$projectlength"),
    ("$bpm", "$tempo"),
    ("$sig", "$timesignature"),
    ("$timesignumerator", "$timesignum"),
    ("$timesigdenominator", "$timesigdenom"),
    ("$trackname", "$track"),
    ("$tracknamenumber", "$tracknameornumber"),
    ("$parenttrack", "$parent"),
    ("$fold", "$folders"),
    ("$reg", "$region"),
    ("$mark", "$marker"),
    ("$itemname", "$item"),
    ("$itemnote", "$itemnotes"),
    ("$starttimecode", "$starttc"),
    ("$endtimecode", "$endtc"),
    ("$namecount", "$namenumber"),
    ("$timeline", "$timelineorder"),
    ("$timelinecount", "$timelineorder"),
    ("$index", "$filenumber"),
    ("$yyyy", "$year"),
    ("$srate", "$srate"),
];

/// The rest a name needs: the whole render, how it's written, and the window it came from.
pub(crate) struct Whole<'a> {
    pub project: &'a Project,
    pub spec: &'a RenderSpec,
    pub stamp: &'a Stamp,
    /// The project's sample rate, for the rate wildcards when the spec keeps it.
    pub rate: u32,
    pub count: usize,
    /// The project's file, for its folder.
    pub file: Option<&'a Path>,
    /// The tracks selected, for `$seltrack`.
    pub selected: &'a [TrackId],
    /// The transport's play rate.
    pub play_rate: f64,
    /// The format being named, the spec's or its secondary's.
    pub format: RenderFormat,
}

/// What one file's name is made from.
#[derive(Clone, Copy, Default)]
pub(crate) struct Names<'a> {
    /// The stem's track and its number, none for the master.
    pub track: Option<(&'a Track, usize)>,
    /// A stem's file, whose track's name is added when the pattern doesn't place it.
    pub stem: bool,
    /// The stems' one multichannel file, whose `$track` is Stems.
    pub stems_file: bool,
    /// The region and its number.
    pub region: Option<(&'a Region, usize)>,
    /// The item, its take's name and its number on its track.
    pub item: Option<(&'a Item, &'a str, usize)>,
    pub start: f64,
    pub end: f64,
    /// The file's number in the render, in time, in time on its track, and among the regions
    /// or items with its name.
    pub index: usize,
    pub order: usize,
    pub track_order: usize,
    pub name_number: Option<usize>,
    pub channels: usize,
}

const NOTES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
const NATURALS: [usize; 7] = [0, 2, 4, 5, 7, 9, 11];

/// A note's name from semitones above C0.
fn note_name(k: i64) -> String {
    format!("{}{}", NOTES[k.rem_euclid(12) as usize], k.div_euclid(12))
}

/// Semitones above C0 of a note named as `B2`, `C#3` or `Eb-1`.
fn note_number(name: &str) -> Option<i64> {
    let mut ch = name.chars();
    let base = match ch.next()?.to_ascii_uppercase() {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let rest = ch.as_str();
    let (shift, rest) = match rest.chars().next() {
        Some('#') => (1, &rest[1..]),
        Some('b') if rest.len() > 1 => (-1, &rest[1..]),
        _ => (0, rest),
    };
    let octave: i64 = rest.parse().ok()?;
    Some(octave * 12 + base + shift)
}

/// A time as REAPER's render wildcards give it: minutes and seconds with milliseconds, made
/// safe for a file name.
fn mmss(secs: f64) -> String {
    let ms = (secs.max(0.0) * 1000.0).round() as u64;
    format!("{}-{:02}.{:03}", ms / 60_000, ms / 1000 % 60, ms % 1000)
}

/// The value part of `text` for `key`, as REAPER's `$marker(key)`: with no separator the text
/// must start `key=` and the rest is the value; with one, the part that does.
fn keyed(text: &str, key: &str, sep: Option<&str>) -> String {
    let find = |part: &str| part.trim_start().strip_prefix(key).and_then(|r| r.trim_start().strip_prefix('=')).map(str::to_string);
    match sep.filter(|s| !s.is_empty()) {
        Some(s) => text.split(s).find_map(find).unwrap_or_default(),
        None => find(text).unwrap_or_default(),
    }
}

/// The line of `text` that sets `key`, as `$projectnotes(key)` and `$itemnotes(key)` read.
fn keyed_line(text: &str, key: &str) -> String {
    text.lines().find_map(|l| l.trim().strip_prefix(key).and_then(|r| r.trim_start().strip_prefix('='))).map_or(String::new(), |v| v.trim().to_string())
}

/// A wildcard as written: its name, lane, arguments and the bracket after them.
struct Call<'p> {
    name: &'static str,
    /// The name as typed, in lower case, for the level a `$projectdirectory2` climbs.
    typed: String,
    lane: Option<&'p str>,
    args: Option<&'p str>,
    bracket: Option<&'p str>,
}

/// The canonical name of a wildcard written `name` (lower case, with `$`), if there is one.
fn known(name: &str) -> Option<&'static str> {
    let canonical = |n: &str| WILDCARDS.iter().map(|(w, _)| *w).find(|w| w.split(['(', '[', '{']).next() == Some(n));
    canonical(name).or_else(|| ALIASES.iter().find(|(a, _)| *a == name).map(|(_, to)| *to)).or_else(|| {
        let digits = name.trim_end_matches(|c: char| c.is_ascii_digit());
        (digits.len() < name.len() && matches!(digits, "$projectdirectory" | "$directory")).then_some("$projectdirectory2")
    })
}

/// Wildcards whose `{lane}`, `(args)` and `[X]` mean something of their own.
fn takes_lane(w: &str) -> bool {
    matches!(w, "$region" | "$regionname" | "$regionnumber" | "$marker" | "$markername" | "$markernumber" | "$chid")
}

fn takes_args(w: &str) -> bool {
    matches!(w, "$region" | "$marker" | "$takemarker" | "$itemnotes" | "$projectnotes" | "$projectlength" | "$chid" | "$ifprev" | "$ifnext" | "$ifboth" | "$ifprevis" | "$ifnextis")
}

/// Counters whose `[N]` starts them at N, padded to its digits.
fn counts(w: &str) -> bool {
    matches!(w, "$filenumber" | "$timelineorder" | "$timelineorder_track" | "$regionnumber" | "$markernumber" | "$namenumber")
}

/// Wildcards whose `[X]` is some text of their own rather than padding.
fn own_bracket(w: &str, args: bool) -> bool {
    matches!(w, "$note" | "$natural" | "$folders" | "$fx" | "$uniqueid") || (args && matches!(w, "$region" | "$marker" | "$takemarker"))
}

/// The text inside the brackets that open `rest`, up to the one that closes them.
fn enclosed(rest: &str, open: char, close: char) -> Option<(&str, &str)> {
    let r = rest.strip_prefix(open)?;
    let end = r.find(close)?;
    Some((&r[..end], &r[end + 1..]))
}

/// The item the file is about: the one rendered, or as REAPER does otherwise, an item on the
/// stem's track (any track for the master) exactly spanning the file, or the longest one
/// inside it.
fn item_of<'a>(n: &Names<'a>, p: &'a Project) -> Option<(&'a Item, &'a str, usize)> {
    if n.item.is_some() {
        return n.item;
    }
    let tracks: Vec<&Track> = match n.track {
        Some((t, _)) => vec![t],
        None => p.tracks.iter().collect(),
    };
    let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
    let mut best: Option<(&Track, usize, f64)> = None;
    for t in tracks {
        for (k, i) in t.items.iter().enumerate().filter(|(_, i)| !i.muted) {
            let score = if near(i.position, n.start) && near(i.end(), n.end) { f64::INFINITY } else if i.position >= n.start - 1e-9 && i.end() <= n.end + 1e-9 { i.length } else { continue };
            if best.is_none_or(|(_, _, s)| score > s) {
                best = Some((t, k, score));
            }
        }
    }
    best.map(|(t, k, _)| {
        let i = &t.items[k];
        (i, i.take().map(|t| t.name.as_str()).filter(|n| !n.trim().is_empty()).unwrap_or(&t.name), k + 1)
    })
}

/// The region the file is about: the one rendered, or one spanning exactly the file's time.
fn region_of<'a>(n: &Names<'a>, p: &'a Project) -> Option<(&'a Region, usize)> {
    n.region.or_else(|| p.regions.iter().enumerate().find(|(_, r)| (r.start - n.start).abs() < 1e-6 && (r.end - n.end).abs() < 1e-6).map(|(k, r)| (r, k + 1)))
}

/// What `call` becomes for one file, or none for a name it doesn't know.
fn value(call: &Call, n: &Names, w: &Whole) -> Option<String> {
    let p = w.project;
    let s = w.stamp;
    let wildcard = call.name;
    let qn = p.tempo.qn_at(n.start);
    let bar_beats = |secs: f64| p.tempo.bbt(secs).replace(':', ".");
    let counter = |k: usize| match call.bracket.filter(|b| !b.is_empty() && b.bytes().all(|c| c.is_ascii_digit())) {
        Some(b) => format!("{:0width$}", b.parse::<u64>().unwrap_or(0) + k as u64 - 1, width = b.len()),
        None => k.to_string(),
    };
    let lane_ok = call.lane.is_none_or(|l| matches!(l.trim(), "1" | ""));
    let rate = w.format.rate_for(w.spec.rate.unwrap_or(w.rate));
    let hour12 = if s.hour % 12 == 0 { 12 } else { s.hour % 12 };
    let len = (n.end - n.start).max(0.0);
    let track = n.track.map(|(t, _)| t);
    Some(match wildcard {
        "$project" => clean(&p.name),
        "$title" => clean(&p.name),
        "$projectbase" => clean(p.name.trim_end_matches(|c: char| c.is_ascii_digit()).trim_end_matches([' ', '-', '_', '.']).trim_end()),
        "$author" => String::new(),
        "$projectnotes" => match call.args {
            Some(key) => clean(&keyed_line(&p.notes, key.trim())),
            None => clean(&p.notes.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ")),
        },
        "$projectdirectory2" => {
            let up = call.typed.trim_start_matches(|c: char| !c.is_ascii_digit()).parse::<usize>().unwrap_or(1).max(1);
            let dir = w.file.and_then(|f| f.ancestors().nth(up));
            dir.and_then(|d| d.file_name()).map_or(String::new(), |d| clean(&d.to_string_lossy()))
        }
        "$projectdirectory" => w.file.and_then(Path::parent).and_then(Path::file_name).map_or(String::new(), |d| clean(&d.to_string_lossy())),
        "$projectlength" => clean(&formatted(p, p.end(), call.args.unwrap_or("time"))),
        "$tempo" => format!("{}", (p.tempo.bpm_at_qn(qn) * 100.0).round() / 100.0),
        "$timesignature" | "$timesigfull" | "$timesignum" | "$timesigdenom" => {
            let (num, den) = p.tempo.signature(p.tempo.bar_at_qn(qn).floor());
            match wildcard {
                "$timesignum" => num.to_string(),
                "$timesigdenom" => den.to_string(),
                "$timesigfull" => clean(&format!("{num}/{den}")),
                _ => format!("{num}-{den}"),
            }
        }
        "$playrate" => format!("{}", (w.play_rate * 1000.0).round() / 1000.0),
        "$track" if n.stems_file => "Stems".into(),
        "$track" => track.map_or("Master".to_string(), |t| clean(&t.name)),
        "$trackslashes" => track.map_or("Master".to_string(), |t| t.name.split('/').map(clean).collect::<Vec<_>>().join("/")),
        "$tracknumber" => n.track.map_or(String::new(), |(_, k)| k.to_string()),
        "$tracknameornumber" => match n.track {
            Some((t, k)) if t.name.trim().is_empty() => format!("Track {k:02}"),
            Some((t, _)) => clean(&t.name),
            None => "Master".into(),
        },
        "$seltrack" => w.selected.iter().filter_map(|&id| p.track(id)).find(|t| !t.mute).map_or(String::new(), |t| clean(&t.name)),
        "$folders" => {
            let mut chain = Vec::new();
            let mut at = track.and_then(|t| t.parent);
            while let Some(id) = at {
                let Some(t) = p.track(id) else { break };
                chain.push(clean(&t.name));
                at = t.parent;
                if chain.len() > p.tracks.len() {
                    break;
                }
            }
            chain.reverse();
            chain.join(call.bracket.unwrap_or("/"))
        }
        "$parent" => track.and_then(|t| p.track(t.parent?)).map_or(String::new(), |t| clean(&t.name)),
        "$fx" => {
            let take = item_of(n, p).and_then(|(i, _, _)| i.take()).map_or(&[][..], |t| &t.fx[..]);
            let chain = match track {
                Some(t) => &t.fx[..],
                None if n.stem => &[][..],
                None => &p.master.fx[..],
            };
            take.iter().chain(chain).filter(|f| !f.bypass).map(|f| clean(&f.name)).filter(|f| !f.is_empty()).collect::<Vec<_>>().join(call.bracket.unwrap_or("_"))
        }
        "$region" | "$regionname" | "$regionnumber" if !lane_ok => String::new(),
        "$region" => match (region_of(n, p), call.args) {
            (Some((r, _)), Some(key)) => clean(&keyed(&r.name, key.trim(), call.bracket)),
            (Some((r, k)), None) => if r.name.trim().is_empty() { k.to_string() } else { clean(&r.name) },
            (None, _) => String::new(),
        },
        "$regionname" => region_of(n, p).map_or(String::new(), |(r, _)| clean(&r.name)),
        "$regionnumber" => region_of(n, p).map_or(String::new(), |(_, k)| counter(k)),
        "$marker" | "$markername" | "$markernumber" => {
            if !lane_ok {
                return Some(String::new());
            }
            let inside = p.markers.iter().position(|m| m.position >= n.start - 1e-9 && m.position < n.end);
            let k = inside.or_else(|| p.markers.partition_point(|m| m.position <= n.start + 1e-9).checked_sub(1));
            match k {
                Some(k) if wildcard == "$markernumber" => counter(k + 1),
                Some(k) if wildcard == "$marker" && call.args.is_some() => clean(&keyed(&p.markers[k].name, call.args.unwrap_or("").trim(), call.bracket)),
                Some(k) if wildcard == "$marker" && p.markers[k].name.trim().is_empty() => (k + 1).to_string(),
                Some(k) => clean(&p.markers[k].name),
                None => String::new(),
            }
        }
        "$item" => item_of(n, p).map_or(String::new(), |(_, t, _)| clean(t)),
        "$itemnumber" => item_of(n, p).map_or(String::new(), |(_, _, k)| k.to_string()),
        "$itemnotes" => match (item_of(n, p), call.args) {
            (Some((i, _, _)), Some(key)) => clean(&keyed_line(&i.notes, key.trim())),
            (Some((i, _, _)), None) => clean(&i.notes.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ")),
            (None, _) => String::new(),
        },
        "$takemarker" => {
            let marker = item_of(n, p).and_then(|(i, _, _)| {
                let span = (i.offset, i.offset + i.length * i.rate.max(1e-9));
                i.take()?.markers.iter().find(|m| m.at >= span.0 - 1e-9 && m.at < span.1)
            });
            match (marker, call.args) {
                (Some(m), Some(key)) => clean(&keyed(&m.name, key.trim(), call.bracket)),
                (Some(m), None) => clean(&m.name),
                (None, _) => String::new(),
            }
        }
        "$lane" => match item_of(n, p).filter(|_| n.item.is_some()) {
            Some((i, _, _)) if track.is_some_and(|t| t.fixed_lanes.is_some()) => (i.lane + 1).to_string(),
            _ => track.and_then(|t| t.fixed_lanes.as_ref()).and_then(|f| {
                let mut playing = f.lanes.iter().enumerate().filter(|(_, l)| l.plays);
                let (k, _) = playing.next()?;
                playing.next().is_none().then(|| (k + 1).to_string())
            }).unwrap_or_default(),
        },
        "$start" => mmss(n.start),
        "$end" => mmss(n.end),
        "$length" => mmss(len),
        "$startbeats" => bar_beats(n.start),
        "$endbeats" => bar_beats(n.end),
        "$lengthbeats" => {
            let (num, den) = p.tempo.signature(p.tempo.bar_at_qn(qn).floor());
            let beats = (p.tempo.qn_at(n.end) - qn) * den as f64 / 4.0;
            let bars = (beats / num.max(1) as f64 + 1e-9).floor();
            format!("{}.{:.2}", bars as u64, beats - bars * num as f64)
        }
        "$starttc" => p.frame_rate.timecode(n.start, '.'),
        "$endtc" => p.frame_rate.timecode(n.end, '.'),
        "$startframes" => p.frame_rate.frames(n.start).to_string(),
        "$endframes" => p.frame_rate.frames(n.end).to_string(),
        "$lengthframes" => p.frame_rate.frames(len).to_string(),
        "$startseconds" => (n.start.max(0.0) + 1e-9).floor().to_string(),
        "$endseconds" => (n.end.max(0.0) + 1e-9).floor().to_string(),
        "$lengthseconds" => (len + 1e-9).floor().to_string(),
        "$lenhh" | "$lenmm" | "$lenss" | "$lentt" => {
            let ms = (len * 1000.0).round() as u64;
            match wildcard {
                "$lenhh" => format!("{:02}", ms / 3_600_000),
                "$lenmm" => format!("{:02}", ms / 60_000 % 60),
                "$lenss" => format!("{:02}", ms / 1000 % 60),
                _ => format!("{:03}", ms % 1000),
            }
        }
        "$filenumber" => counter(n.index),
        "$filecount" => w.count.to_string(),
        "$note" => {
            let base = call.bracket.and_then(note_number).unwrap_or(0);
            note_name(base + n.index as i64 - 1)
        }
        "$natural" => {
            let base = call.bracket.and_then(note_number).unwrap_or(0);
            let (octave, step) = (base.div_euclid(12), NATURALS.iter().position(|&s| s as i64 >= base.rem_euclid(12)).unwrap_or(7) as i64);
            let k = octave * 7 + step + n.index as i64 - 1;
            note_name(k.div_euclid(7) * 12 + NATURALS[k.rem_euclid(7) as usize] as i64)
        }
        "$namenumber" => n.name_number.map_or(String::new(), counter),
        "$timelineorder" => match call.bracket {
            Some(_) => counter(n.order),
            None => format!("{:0width$}", n.order, width = w.count.to_string().len().max(2)),
        },
        "$timelineorder_track" => counter(n.track_order),
        "$format" => w.format.extension().to_string(),
        "$samplerate" => rate.to_string(),
        "$sampleratek" => format!("{}", (rate as f64 / 100.0).round() / 10.0),
        "$srate" => format!("{}k", (rate as f64 / 100.0).round() / 10.0),
        "$bitdepth" => w.format.bits().map_or(if w.format == RenderFormat::Wav32 { "32".to_string() } else { String::new() }, |b| b.to_string()),
        "$channels" => n.channels.to_string(),
        "$chid" => String::new(),
        "$date" => s.date(),
        "$time" => s.time(),
        "$datetime" => format!("{} {}", s.date(), s.time()),
        "$year" => format!("{:04}", s.year),
        "$year2" => format!("{:02}", s.year % 100),
        "$month" => format!("{:02}", s.month),
        "$monthname" => crate::render::MONTHS.get(s.month.wrapping_sub(1) as usize).copied().unwrap_or("").to_string(),
        "$day" => format!("{:02}", s.day),
        "$dayname" => crate::render::DAYS[s.weekday()].to_string(),
        "$hour" => format!("{:02}", s.hour),
        "$hour12" => hour12.to_string(),
        "$ampm" => if s.hour < 12 { "am" } else { "pm" }.to_string(),
        "$minute" => format!("{:02}", s.minute),
        "$second" => format!("{:02}", s.second),
        "$localtime" => format!("{} {} {} {} {}", crate::render::DAYS[s.weekday()], s.day, crate::render::MONTHS.get(s.month.wrapping_sub(1) as usize).copied().unwrap_or(""), s.year, s.time()),
        "$uniqueid" => {
            let digits = call.bracket.and_then(|b| b.parse::<usize>().ok()).unwrap_or(16).clamp(8, 16);
            use std::hash::{BuildHasher, Hasher};
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_usize(n.index);
            h.write_u64(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64));
            format!("{:016x}", h.finish())[..digits].to_string()
        }
        "$user" => clean(&std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_default()),
        "$computer" => clean(&std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).unwrap_or_default()),
        _ => return None,
    })
}

/// `secs` in one of REAPER's custom time formats: time (min:sec.ms), min:sec, beats
/// (meas.beat.dec), meas.beat/len, meas.beat, meas, beat, totbeat.dec, totbeat, hmsf or frames.
fn formatted(p: &Project, secs: f64, format: &str) -> String {
    let qn = p.tempo.qn_at(secs);
    let bar = p.tempo.bar_at_qn(qn);
    let whole = bar.floor();
    let (num, den) = p.tempo.signature(whole);
    let beat = (qn - p.tempo.qn_at_bar(whole)) * den as f64 / 4.0;
    let total = qn * den as f64 / 4.0;
    match format.trim().to_ascii_lowercase().as_str() {
        "min:sec" => format!("{}:{:02}", (secs / 60.0).floor(), (secs % 60.0).floor()),
        "beats" | "meas.beat.dec" => format!("{}.{}.{:02}", whole as i64 + 1, beat.floor() as i64 + 1, ((beat.fract()) * 100.0).floor() as i64),
        "meas.beat/len" => format!("{}.{}/{}", whole as i64 + 1, beat.floor() as i64 + 1, num),
        "meas.beat" => format!("{}.{}", whole as i64 + 1, beat.floor() as i64 + 1),
        "meas" => format!("{}", whole as i64 + 1),
        "beat" => format!("{}", beat.floor() as i64 + 1),
        "totbeat.dec" => format!("{:.2}", total),
        "totbeat" => format!("{}", total.floor() as i64),
        "hmsf" => p.frame_rate.timecode(secs, ':'),
        "frames" => p.frame_rate.frames(secs).to_string(),
        _ => {
            let ms = (secs.max(0.0) * 1000.0).round() as u64;
            format!("{}:{:02}.{:03}", ms / 60_000, ms / 1000 % 60, ms % 1000)
        }
    }
}

/// A part of a pattern: text as written, a wildcard's value, or one of the `$if` forms.
enum Part<'p> {
    Text(&'p str),
    Value(String),
    If { name: &'static str, args: &'p str },
}

/// `pattern` with its wildcards filled in, the longest name matching at each `$`, as a path
/// relative to the render's folder: `/` and `\` make folders. A stem's track and a region's
/// name are added after a dash when the pattern doesn't place them, so every file is told apart.
pub(crate) fn expand(pattern: &str, n: &Names, w: &Whole) -> PathBuf {
    let mut parts: Vec<Part> = Vec::new();
    let mut rest = pattern;
    while let Some(at) = rest.find('$') {
        if at > 0 {
            parts.push(Part::Text(&rest[..at]));
        }
        rest = &rest[at..];
        let len = rest[1..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).map_or(rest.len(), |k| k + 1);
        let found = (2..=len).rev().find_map(|l| Some((l, known(&rest[..l].to_ascii_lowercase())?)));
        let Some((l, canonical)) = found else {
            parts.push(Part::Text("$"));
            rest = &rest[1..];
            continue;
        };
        let written = &rest[1..l];
        let typed = rest[..l].to_ascii_lowercase();
        rest = &rest[l..];
        let base = canonical.split(['(', '[', '{']).next().unwrap_or(canonical);
        if base.starts_with("$if") {
            let (args, after) = enclosed(rest, '(', ')').unwrap_or(("", rest));
            rest = after;
            parts.push(Part::If { name: base, args });
            continue;
        }
        let mut call = Call { name: base, typed, lane: None, args: None, bracket: None };
        if takes_lane(base)
            && let Some((lane, after)) = enclosed(rest, '{', '}')
        {
            call.lane = Some(lane);
            rest = after;
        }
        if takes_args(base)
            && let Some((args, after)) = enclosed(rest, '(', ')')
        {
            call.args = Some(args);
            rest = after;
        }
        if (counts(base) || own_bracket(base, call.args.is_some()))
            && !rest.starts_with("[<")
            && let Some((b, after)) = enclosed(rest, '[', ']')
            && (!counts(base) || b.bytes().all(|c| c.is_ascii_digit()))
        {
            call.bracket = Some(b);
            rest = after;
        }
        let v = value(&call, n, w).unwrap_or_default();
        let v = cased(written, v);
        let v = modify(v, &mut rest);
        parts.push(Part::Value(v));
    }
    if !rest.is_empty() {
        parts.push(Part::Text(rest));
    }
    let name = join(parts);
    let lower = pattern.to_ascii_lowercase();
    let places = |ws: &[&str]| ws.iter().any(|w| lower.contains(w));
    let region = n.region.map(|(r, k)| if r.name.trim().is_empty() { format!("Region {k}") } else { r.name.clone() });
    let extra = [
        (region.as_deref(), places(&["$region", "$reg"])),
        (n.track.filter(|_| n.stem).map(|t| t.0.name.as_str()).or(n.stems_file.then_some("Stems")), places(&["$track", "$folders", "$fold"])),
        (n.item.map(|i| i.1), places(&["$item"])),
    ];
    let mut name = name;
    for (part, placed) in extra {
        if let Some(part) = part.filter(|_| !placed) {
            name.push_str(" - ");
            name.push_str(&clean(part));
        }
    }
    let parts: Vec<String> = name.split(['/', '\\']).map(clean).filter(|p| !p.is_empty() && p != "..").collect();
    let mut path: PathBuf = parts.iter().collect();
    if path.as_os_str().is_empty() {
        path = PathBuf::from("Render");
    }
    path
}

/// The parts joined: the `$if` forms worked out against the wildcards either side, and a
/// separator beside anything that came out empty dropped.
fn join(mut parts: Vec<Part>) -> String {
    let near = |parts: &[Part], k: usize, ahead: bool| -> Option<usize> {
        let mut at = k;
        loop {
            at = if ahead { at + 1 } else { at.checked_sub(1)? };
            match parts.get(at)? {
                Part::Value(_) => return Some(at),
                _ => continue,
            }
        }
    };
    for k in 0..parts.len() {
        let Part::If { name, args } = parts[k] else { continue };
        if !matches!(name, "$ifprevis" | "$ifnextis") {
            continue;
        }
        let (cond, text) = args.split_once(',').unwrap_or((args, ""));
        if let Some(at) = near(&parts, k, name == "$ifnextis")
            && let Part::Value(v) = &mut parts[at]
            && v == cond
        {
            *v = text.to_string();
        }
    }
    let filled = |parts: &[Part], at: Option<usize>| at.is_some_and(|a| matches!(&parts[a], Part::Value(v) if !v.is_empty()));
    let ifs: Vec<Option<String>> = (0..parts.len())
        .map(|k| match parts[k] {
            Part::If { name, args } => Some(match name {
                "$ifprev" if filled(&parts, near(&parts, k, false)) => args.to_string(),
                "$ifnext" if filled(&parts, near(&parts, k, true)) => args.to_string(),
                "$ifboth" if filled(&parts, near(&parts, k, false)) && filled(&parts, near(&parts, k, true)) => args.to_string(),
                _ => String::new(),
            }),
            _ => None,
        })
        .collect();
    const SEPARATORS: [char; 4] = [' ', '-', '_', '.'];
    let mut name = String::new();
    let mut skip = false;
    for (k, part) in parts.iter().enumerate() {
        let v: &str = match part {
            Part::Text(t) => {
                let t = if skip { t.strip_prefix(SEPARATORS).unwrap_or(t) } else { t };
                skip = false;
                name.push_str(t);
                continue;
            }
            Part::Value(v) => v,
            Part::If { name: n, .. } if matches!(*n, "$ifprevis" | "$ifnextis") => continue,
            Part::If { .. } => ifs[k].as_deref().unwrap_or(""),
        };
        if v.is_empty() {
            if name.ends_with(SEPARATORS) {
                name.pop();
            } else {
                skip = true;
            }
        } else {
            skip = false;
        }
        name.push_str(v);
    }
    name
}

/// A wildcard's value cased as REAPER cases it from how the wildcard's `name` is written.
fn cased(name: &str, v: String) -> String {
    let mut c = name.chars();
    let (a, b) = (c.next().is_some_and(|c| c.is_ascii_uppercase()), c.next().is_some_and(|c| c.is_ascii_uppercase()));
    let all = name.chars().all(|c| !c.is_ascii_lowercase());
    let first_up = |w: &str| {
        let mut ch = w.chars();
        ch.next().map_or(String::new(), |f| f.to_uppercase().chain(ch).collect())
    };
    match (a, b) {
        _ if all && name.len() > 2 => v.to_uppercase(),
        (true, true) => v.split(' ').map(first_up).collect::<Vec<_>>().join(" "),
        (true, false) => first_up(&v),
        (false, true) => v.to_lowercase(),
        _ => v,
    }
}

/// A wildcard's value after the modifiers that follow it in `rest`, which moves past them:
/// `<XY>` puts Y for each X, `[<N]` keeps the first N characters and `[0..]` pads a number.
fn modify(mut v: String, rest: &mut &str) -> String {
    loop {
        if let Some(r) = rest.strip_prefix('<')
            && let Some(close) = r.char_indices().skip(1).find(|(_, c)| *c == '>').map(|(i, _)| i)
        {
            let mut ch = r[..close].chars();
            if let Some(from) = ch.next() {
                v = v.replace(from, ch.as_str());
            }
            *rest = &r[close + 1..];
        } else if let Some(r) = rest.strip_prefix("[<")
            && let Some(close) = r.find(']')
            && let Ok(keep) = r[..close].parse::<usize>()
        {
            v = v.chars().take(keep).collect();
            *rest = &r[close + 1..];
        } else if let Some(r) = rest.strip_prefix('[')
            && let Some(close) = r.find(']')
            && close > 0
            && r[..close].bytes().all(|b| b.is_ascii_digit())
        {
            if let Ok(k) = v.parse::<u64>() {
                v = format!("{k:0width$}", width = close);
            }
            *rest = &r[close + 1..];
        } else {
            return v;
        }
    }
}

/// A name with the characters file systems refuse taken out.
pub(crate) fn clean(name: &str) -> String {
    let s: String = name.chars().map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { '_' } else { c }).collect();
    s.trim().trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use crate::project::{Marker, Project, Region, RenderTarget, TakeMarker};
    use crate::render::{Bounds, Context, RenderFormat, RenderSpec, Secondary, Stamp, plan_in};
    use std::path::{Path, PathBuf};

    /// A band folder holding a lead guitar with effects and an item, an unnamed track, regions
    /// (two called Verse, one holding name=value pairs) and markers.
    fn project() -> Project {
        let mut p = Project { name: "Night Drive 3".into(), notes: "artist = Mia\nisrc=AU123".into(), ..Default::default() };
        let mut band = p.new_track();
        band.name = "Band".into();
        p.tracks.push(band);
        let mut gtr = p.new_track();
        gtr.name = "Gtr/Lead".into();
        gtr.parent = Some(p.tracks[0].id);
        for (name, bypass) in [("ReaEQ", false), ("Comp", true), ("Delay", false)] {
            let mut f = crate::FxSlot::builtin(crate::Builtin::new("Saturation").unwrap());
            f.name = name.into();
            f.bypass = bypass;
            gtr.fx.push(f);
        }
        let mut item = crate::Item::audio("riff.wav", 4.0, 4.0);
        item.takes[0].name = "Riff".into();
        item.takes[0].markers.push(TakeMarker { at: 0.5, name: "id=7;take=2".into(), color: None });
        item.notes = "mood = dark\nkey=E".into();
        gtr.items.push(item);
        p.tracks.push(gtr);
        let mut unnamed = p.new_track();
        unnamed.name = String::new();
        unnamed.items.push(crate::Item::audio("pad.wav", 0.0, 16.0));
        p.tracks.push(unnamed);
        p.assign_item_ids();
        let color = p.tracks[0].color;
        let region = |name: &str, start: f64, end: f64| Region { name: name.into(), start, end, color, matrix: Default::default() };
        p.regions = vec![region("Verse", 0.0, 4.0), region("Chorus", 4.0, 8.0), region("Verse", 8.0, 12.0), region("isrc=AB12;year=2026", 12.0, 16.0)];
        p.markers = vec![Marker { position: 0.0, name: "Intro".into() }, Marker { position: 4.0, name: "lyric=hello;pace=slow".into() }];
        p
    }

    /// Every file's name for `pattern`, as a path with forward slashes.
    fn names(p: &Project, spec: &RenderSpec, pattern: &str) -> Vec<String> {
        let file = PathBuf::from("C:/Music/Album/Night Drive 3.daw");
        let selected = [p.tracks[1].id];
        let cx = Context { stamp: Stamp { year: 2026, month: 12, day: 6, hour: 9, minute: 5, second: 7 }, file: Some(&file), selected: &selected, play_rate: 1.5 };
        let base = Path::new("out").join(format!("{pattern}.flac"));
        plan_in(p, spec, &base, &cx).unwrap().iter().map(|j| j.path.strip_prefix("out").unwrap().with_extension("").to_string_lossy().replace('\\', "/")).collect()
    }

    fn check(p: &Project, spec: &RenderSpec, table: &[(&str, &[(usize, &str)])]) {
        for (pattern, want) in table {
            let got = names(p, spec, pattern);
            for &(k, w) in want.iter() {
                assert_eq!(got[k], w, "{pattern}, file {}", k + 1);
            }
        }
    }

    #[test]
    fn project_and_time_wildcards_expand_as_reapers() {
        let p = project();
        let whole = RenderSpec { format: RenderFormat::Flac24, rate: Some(44_100), ..Default::default() };
        check(&p, &whole, &[
            ("$project", &[(0, "Night Drive 3")]),
            ("$projectbase", &[(0, "Night Drive")]),
            ("$projectname", &[(0, "Night Drive 3")]),
            ("$projectnotes(artist)", &[(0, "Mia")]),
            ("$notes(isrc)", &[(0, "AU123")]),
            ("$projectnotes", &[(0, "artist = Mia isrc=AU123")]),
            ("$projectdirectory", &[(0, "Album")]),
            ("$projectdirectory2 $directory2", &[(0, "Music Music")]),
            ("$projectlength", &[(0, "0_16.000")]),
            ("$projectlength(meas.beat)", &[(0, "9.1")]),
            ("$tempo $bpm", &[(0, "120 120")]),
            ("$timesignature $timesigfull $timesignum $timesigdenom", &[(0, "4-4 4_4 4 4")]),
            ("$playrate", &[(0, "1.5")]),
            ("$track $tracknumber", &[(0, "Master")]),
            ("$start $end $length", &[(0, "0-00.000 0-16.000 0-16.000")]),
            ("$starttc $endtimecode $startframes $endframes $lengthframes", &[(0, "00.00.00.00 00.00.16.00 0 480 480")]),
            ("$startseconds $endseconds $lengthseconds $lenhh $lenmm $lenss $lentt", &[(0, "0 16 16 00 00 16 000")]),
            ("$format $FORMAT $samplerate $sampleratek $bitdepth $channels", &[(0, "flac FLAC 44100 44.1 24 2")]),
            ("$date $time $datetime", &[(0, "2026-12-06 09-05-07 2026-12-06 09-05-07")]),
            ("$year $year2 $month $monthname $day $dayname $hour $hour12 $ampm $minute $second", &[(0, "2026 26 12 December 06 Sunday 09 9 am 05 07")]),
            ("$localtime", &[(0, "Sunday 6 December 2026 09-05-07")]),
            ("$chid$project", &[(0, "Night Drive 3")]),
            ("$Project $PROJECT $pRoject", &[(0, "Night Drive 3 NIGHT DRIVE 3 night drive 3")]),
            ("$track$ifprevis(Master,Mix)", &[(0, "Mix")]),
            ("$project $tracknumber$ifprev(x)", &[(0, "Night Drive 3")]),
            ("$author", &[(0, "Render")]),
        ]);
        let ids = names(&p, &whole, "$uniqueid[8]_$uniqueid");
        let (short, long) = ids[0].split_once('_').unwrap();
        assert!(short.len() == 8 && long.len() == 16 && ids[0].replace('_', "").chars().all(|c| c.is_ascii_hexdigit()), "{}", ids[0]);
    }

    #[test]
    fn track_region_marker_and_counter_wildcards_expand_as_reapers() {
        let p = project();
        let spec = RenderSpec { bounds: Bounds::Regions, stems: vec![p.tracks[1].id], format: RenderFormat::Flac24, ..Default::default() };
        check(&p, &spec, &[
            ("$region-$track", &[(0, "Verse-Master"), (1, "Verse-Gtr_Lead"), (2, "Chorus-Master")]),
            ("$region-$trackslashes", &[(0, "Verse-Master"), (1, "Verse-Gtr/Lead")]),
            ("$track $tracknumber$ifprev(x)$region", &[(0, "MasterVerse"), (1, "Gtr_Lead 2xVerse")]),
            ("$track_$folders", &[(0, "Master - Verse"), (1, "Gtr_Lead_Band - Verse")]),
            ("$track $parent $parenttrack", &[(0, "Master - Verse"), (1, "Gtr_Lead Band Band - Verse")]),
            ("$region $seltrack", &[(0, "Verse Gtr_Lead")]),
            ("$track $fx", &[(0, "Master - Verse"), (1, "Gtr_Lead ReaEQ_Delay - Verse")]),
            ("$track $fx[+]", &[(1, "Gtr_Lead ReaEQ+Delay - Verse")]),
            ("$region $regionname $regionnumber $regionnumber[001] $regionnumber[7]", &[(0, "Verse Verse 1 001 7"), (2, "Chorus Chorus 2 002 8")]),
            ("$reg{1}$region{2}", &[(0, "Verse")]),
            ("$region(isrc)[;]_$region(year)[;]", &[(6, "AB12_2026")]),
            ("$region $marker $markername $markernumber $markernumber[10] $track", &[(0, "Verse Intro Intro 1 10 Master"), (2, "Chorus lyric=hello;pace=slow lyric=hello;pace=slow 2 11 Master")]),
            ("$region $marker(lyric)[;] $mark(pace)[;] $track", &[(2, "Chorus hello slow Master")]),
            ("$region $start $end $length $track", &[(2, "Chorus 0-04.000 0-08.000 0-04.000 Master")]),
            ("$region $starttc $startframes $track", &[(2, "Chorus 00.00.04.00 120 Master")]),
            ("$region $startbeats $lengthbeats $track", &[(0, "Verse 1.1.000 2.0.00 Master"), (2, "Chorus 3.1.000 2.0.00 Master")]),
            ("$filenumber $filenumber[5] $index $filecount $region $track", &[(0, "1 5 1 8 Verse Master"), (1, "2 6 2 8 Verse Gtr_Lead"), (2, "3 7 3 8 Chorus Master")]),
            ("$note $note[B2] $natural $natural[B2] $region $track", &[(0, "C0 B2 C0 B2 Verse Master"), (1, "C#0 C3 D0 C3 Verse Gtr_Lead"), (2, "D0 C#3 E0 D3 Chorus Master"), (3, "D#0 D3 F0 E3 Chorus Gtr_Lead")]),
            ("$region $namenumber $namecount $track", &[(0, "Verse 1 1 Master"), (2, "Chorus 1 1 Master"), (4, "Verse 2 2 Master")]),
            ("$region $timelineorder $timelineorder[1] $timelineorder_track $track", &[(0, "Verse 01 1 1 Master"), (1, "Verse 02 2 1 Gtr_Lead"), (2, "Chorus 03 3 2 Master"), (3, "Chorus 04 4 2 Gtr_Lead")]),
            ("$region$ifboth(+)$tracknumber$track", &[(0, "VerseMaster"), (1, "Verse+2Gtr_Lead")]),
            ("$ifnextis(Verse,V)$region $track", &[(0, "V Master"), (2, "Chorus Master")]),
            ("$region$ifnext(_)$marker", &[(0, "Verse_Intro")]),
            ("$region$ifnext(_)$marker{2}", &[(0, "Verse")]),
            ("$Region $REGION $tRack", &[(0, "Verse VERSE master")]),
        ]);
    }

    #[test]
    fn frame_wildcards_follow_the_project_frame_rate_as_reapers() {
        let mut p = project();
        let color = p.tracks[0].color;
        p.regions = vec![Region { name: "Two".into(), start: 0.99, end: 2.3, color, matrix: Default::default() }, Region { name: "One".into(), start: 61.5, end: 3661.5, color, matrix: Default::default() }];
        p.tracks[0].items.push(crate::Item::audio("long.wav", 0.0, 3661.5));
        let spec = RenderSpec { bounds: Bounds::Regions, format: RenderFormat::Flac24, ..Default::default() };
        let pattern = "$starttc $endtc $startframes $endframes $lengthframes $projectlength(hmsf) $projectlength(frames) $region";
        let table = [
            ((30, 0), ["00.00.00.29 00.00.02.09 29 69 39 01_01_01_15 109845 Two", "00.01.01.15 01.01.01.15 1845 109845 108000 01_01_01_15 109845 One"]),
            ((30, 1), ["0.00.00.29 0.00.02.08 29 68 39 1_01_01_15 109735 Two", "0.01.01.15 1.01.01.15 1843 109735 107892 1_01_01_15 109735 One"]),
            ((30, 2), ["00.00.00.29 00.00.02.08 29 68 39 01_00_57_25 109735 Two", "00.01.01.13 01.00.57.25 1843 109735 107892 01_00_57_25 109735 One"]),
            ((24, 2), ["00.00.00.23 00.00.02.07 23 55 31 01_00_57_20 87788 Two", "00.01.01.10 01.00.57.20 1474 87788 86313 01_00_57_20 87788 One"]),
            ((60, 1), ["0.00.00.59 0.00.02.17 59 137 78 1_00_59_40 219470 Two", "0.01.01.28 1.00.59.40 3686 219470 215784 1_00_59_40 219470 One"]),
            ((120, 0), ["00.00.00.118 00.00.02.36 118 276 157 01_01_01_60 439380 Two", "00.01.01.60 01.01.01.60 7380 439380 432000 01_01_01_60 439380 One"]),
        ];
        for ((base, drop), want) in table {
            p.frame_rate = crate::FrameRate::from_rpp(base, drop);
            assert_eq!(names(&p, &spec, pattern), want, "as REAPER 7.86 names them at {}", p.frame_rate.label());
        }
    }

    #[test]
    fn item_wildcards_name_each_item() {
        let p = project();
        let spec = RenderSpec { bounds: Bounds::Items, items: vec![p.tracks[1].items[0].id, p.tracks[2].items[0].id], ..Default::default() };
        assert_eq!(names(&p, &spec, "$item $itemnumber $itemnotes(mood) $itemnotes $takemarker(take)[;] $takemarker"), ["Riff 1 dark mood = dark key=E 2 id=7;take=2", "pad 1"]);
        assert_eq!(names(&p, &spec, "$tracknameornumber $timelineorder_track $namenumber $fx"), ["Gtr_Lead 1 1 ReaEQ_Delay - Riff", "Track 03 1 1 - pad"]);
        let regions = RenderSpec { bounds: Bounds::Regions, mix: false, stems: vec![p.tracks[1].id], ..Default::default() };
        assert_eq!(names(&p, &regions, "$region $item")[1], "Chorus Riff - Gtr_Lead", "an item filling the span names it");
    }

    #[test]
    fn a_secondary_format_gets_its_own_name() {
        let p = project();
        let spec = RenderSpec { secondary: Some(Secondary { format: RenderFormat::Mp3, bitrate: Some(192) }), format: RenderFormat::Wav24, ..Default::default() };
        let jobs = plan_in(&p, &spec, Path::new("out/$project $format.wav"), &Context::default()).unwrap();
        assert_eq!(jobs[0].path, Path::new("out").join("Night Drive 3 wav.wav"));
        assert_eq!(jobs[0].second, Some(Path::new("out").join("Night Drive 3 mp3.mp3")));
        let same = RenderSpec { secondary: Some(Secondary { format: RenderFormat::Wav16, bitrate: None }), ..spec };
        let jobs = plan_in(&p, &same, Path::new("out/Song.wav"), &Context::default()).unwrap();
        assert_eq!(jobs[0].second, Some(Path::new("out").join("Song (2).wav")), "the same extension doesn't overwrite the first file");
    }

    #[test]
    fn the_matrix_forces_each_cells_channels() {
        let mut p = project();
        let gtr = p.tracks[1].id;
        p.regions[0].matrix.render = vec![RenderTarget::Master, RenderTarget::Track(gtr)];
        p.regions[0].matrix.set_channels(RenderTarget::Master, Some(6));
        p.regions[0].matrix.set_channels(RenderTarget::Track(gtr), Some(1));
        let spec = RenderSpec { matrix: true, ..Default::default() };
        let jobs = plan_in(&p, &spec, Path::new("out/$region $track $channels.wav"), &Context::default()).unwrap();
        let got: Vec<(String, Option<u16>)> = jobs.iter().map(|j| (j.path.file_name().unwrap().to_string_lossy().into_owned(), j.channels)).collect();
        assert_eq!(got, [("Verse Master 6.wav".to_string(), Some(6)), ("Verse Gtr_Lead 1.wav".to_string(), Some(1))]);
        let mp3 = RenderSpec { format: RenderFormat::Mp3, ..spec };
        assert_eq!(mp3.job_channels(&jobs[0], &p), 2, "MP3 holds two at most");
        p.regions[0].matrix.set_channels(RenderTarget::Master, None);
        assert_eq!(p.regions[0].matrix.render_channels, [(RenderTarget::Track(gtr), 1)]);
    }
}
