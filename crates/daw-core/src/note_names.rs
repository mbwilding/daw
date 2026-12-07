//! Names for a track's MIDI notes and controllers, as REAPER's MIDI editor keeps them: shown on
//! the piano roll's keys and lanes, loaded from and saved to REAPER's note name files.

use serde::{Deserialize, Serialize};

/// A name for a note number or a controller, on one channel or all of them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct NoteName {
    /// The channel it names on, 0 to 15, or every channel with none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<u8>,
    /// The note number, or the controller number when `cc` is set.
    pub number: u8,
    /// It names a controller (CC 0 to 127) rather than a note.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cc: bool,
    pub name: String,
}

impl NoteName {
    pub fn note(channel: Option<u8>, number: u8, name: impl Into<String>) -> Self {
        NoteName { channel, number, cc: false, name: name.into() }
    }

    pub fn cc(channel: Option<u8>, number: u8, name: impl Into<String>) -> Self {
        NoteName { channel, number, cc: true, name: name.into() }
    }

    /// How it is written into a MIDI file as a text event, so the names travel with it.
    pub fn event_text(&self) -> String {
        let channel = self.channel.map_or(-1, i32::from);
        if self.cc { format!("{EVENT_PREFIX} {channel} CC{} {}", self.number, self.name) } else { format!("{EVENT_PREFIX} {channel} {} {}", self.number, self.name) }
    }
}

/// What starts the text event a note name is written into a MIDI file as.
const EVENT_PREFIX: &str = "NOTE";

/// Keep names in order (every channel's first, then by channel, notes before controllers),
/// one for each number, with no empty ones.
pub fn tidy(names: &mut Vec<NoteName>) {
    for n in names.iter_mut() {
        n.number &= 0x7F;
        n.channel = n.channel.map(|c| c & 0x0F);
        if n.name.trim() != n.name {
            n.name = n.name.trim().to_string();
        }
    }
    names.retain(|n| !n.name.is_empty());
    names.sort_by_key(|n| (n.channel.map_or(-1, i32::from), n.cc, n.number));
    names.dedup_by_key(|n| (n.channel, n.cc, n.number));
}

/// The name of note `number` on `channel`: that channel's own, or the one for every channel.
pub fn name_of(names: &[NoteName], channel: u8, number: u8) -> Option<&str> {
    lookup(names, channel, number, false)
}

/// The name of controller `number` on `channel`.
pub fn cc_name_of(names: &[NoteName], channel: u8, number: u8) -> Option<&str> {
    lookup(names, channel, number, true)
}

fn lookup(names: &[NoteName], channel: u8, number: u8, cc: bool) -> Option<&str> {
    let mine = |c: Option<u8>| names.iter().find(|n| n.number == number && n.cc == cc && n.channel == c);
    mine(Some(channel)).or_else(|| mine(None)).map(|n| n.name.as_str())
}

/// A custom note order with each note number once, in its first place, and none past 127.
pub fn tidy_order(mut order: Vec<u8>) -> Vec<u8> {
    let mut seen = [false; 128];
    order.retain(|&n| n < 128 && !std::mem::replace(&mut seen[n as usize], true));
    order
}

/// Names given channel by channel, those the same on all 16 channels made one for every channel.
pub fn merge_channels(mut names: Vec<NoteName>) -> Vec<NoteName> {
    tidy(&mut names);
    let everywhere = |n: &NoteName| (0..16).all(|c| names.iter().any(|m| m.cc == n.cc && m.number == n.number && m.channel == Some(c) && m.name == n.name));
    let common: Vec<NoteName> = names.iter().filter(|n| n.channel == Some(0) && everywhere(n)).map(|n| NoteName { channel: None, ..n.clone() }).collect();
    names.retain(|n| !common.iter().any(|c| c.cc == n.cc && c.number == n.number && c.name == n.name));
    names.extend(common);
    tidy(&mut names);
    names
}

/// Whether note `number` has a name on any channel.
pub fn named(names: &[NoteName], number: u8) -> bool {
    names.iter().any(|n| !n.cc && n.number == number)
}

/// Whether note `number`'s name on `channel` isn't the one every channel has, so it's
/// worth saying which channel it's for.
pub fn differs(names: &[NoteName], channel: u8, number: u8) -> bool {
    let all = names.iter().find(|n| !n.cc && n.number == number && n.channel.is_none()).map(|n| n.name.as_str());
    names.iter().any(|n| !n.cc && n.number == number && n.channel == Some(channel)) && name_of(names, channel, number) != all
}

/// Name note `number` on `channel` (every channel with none), or take its name away with an
/// empty one.
pub fn set(names: &mut Vec<NoteName>, channel: Option<u8>, number: u8, name: &str) {
    names.retain(|n| !(n.number == number && !n.cc && n.channel == channel));
    names.push(NoteName::note(channel, number, name));
    tidy(names);
}

/// Name controller `number` on `channel` (every channel with none), or take its name away
/// with an empty one.
pub fn set_cc(names: &mut Vec<NoteName>, channel: Option<u8>, number: u8, name: &str) {
    names.retain(|n| !(n.number == number && n.cc && n.channel == channel));
    names.push(NoteName::cc(channel, number, name));
    tidy(names);
}

/// Names read from a REAPER note name file: `# comments`, then a line for each name, a note
/// number or `CC` and a controller number, a space and the name. Anything else is skipped.
pub fn parse(text: &str) -> Vec<NoteName> {
    let mut out = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with(['#', ';']) || line.starts_with("//") {
            continue;
        }
        let Some((head, name)) = line.split_once(char::is_whitespace) else { continue };
        let name = name.trim().trim_matches('"');
        if name.is_empty() {
            continue;
        }
        let cc = head.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("cc"));
        let number = if cc { head[2..].parse::<u8>().ok() } else { head.parse::<u8>().ok() };
        if let Some(number) = number.filter(|n| *n < 128) {
            out.push(NoteName { channel: None, number, cc, name: name.to_string() });
        }
    }
    tidy(&mut out);
    out
}

/// Names as a REAPER note name file, notes from the top down then controllers, every
/// channel's names: those of `channel` when given override them, as REAPER saves the names
/// the MIDI editor shows.
pub fn write(names: &[NoteName], channel: Option<u8>) -> String {
    let mut out = String::from("# MIDI note/CC name map\n");
    let mut shown: Vec<&NoteName> = names.iter().filter(|n| n.channel.is_none() || n.channel == channel).collect();
    shown.sort_by_key(|n| (n.cc, if n.cc { i32::from(n.number) } else { -i32::from(n.number) }, n.channel.is_none()));
    shown.dedup_by(|b, a| a.cc == b.cc && a.number == b.number);
    for n in shown {
        let (prefix, number, name) = (if n.cc { "CC" } else { "" }, n.number, n.name.as_str());
        out.push_str(&format!("{prefix}{number} {name}\n"));
    }
    out
}

/// A note name read from a text event in a MIDI file, as [`NoteName::event_text`] writes it.
pub fn from_event(text: &str) -> Option<NoteName> {
    let rest = text.strip_prefix(EVENT_PREFIX)?.strip_prefix(' ')?;
    let mut it = rest.splitn(3, ' ');
    let channel: i32 = it.next()?.parse().ok()?;
    let head = it.next()?;
    let name = it.next()?.trim();
    let channel = u8::try_from(channel).ok().filter(|c| *c < 16);
    let (cc, number) = match head.strip_prefix("CC") {
        Some(n) => (true, n.parse::<u8>().ok()?),
        None => (false, head.parse::<u8>().ok()?),
    };
    (number < 128 && !name.is_empty()).then(|| NoteName { channel, number, cc, name: name.to_string() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reaper_note_name_file_reads_and_writes_back() {
        let file = "# MIDI note name map.\n#\n# examples:\n# 60 Middle C\n36 Kick\n38   Snare  \nCC7 Loudness\n42 \"HH Closed\"\nnonsense\n200 Too high\n60 Middle\n";
        let names = parse(file);
        assert_eq!(names, [NoteName::note(None, 36, "Kick"), NoteName::note(None, 38, "Snare"), NoteName::note(None, 42, "HH Closed"), NoteName::note(None, 60, "Middle"), NoteName::cc(None, 7, "Loudness")]);
        let written = write(&names, None);
        assert_eq!(written, "# MIDI note/CC name map\n60 Middle\n42 HH Closed\n38 Snare\n36 Kick\nCC7 Loudness\n");
        assert_eq!(parse(&written), names);
    }

    #[test]
    fn a_channels_own_name_wins_over_every_channels() {
        let mut names = vec![NoteName::note(None, 36, "Kick"), NoteName::note(Some(9), 36, "Kick 10")];
        tidy(&mut names);
        assert_eq!(name_of(&names, 9, 36), Some("Kick 10"));
        assert_eq!(name_of(&names, 0, 36), Some("Kick"));
        assert_eq!(name_of(&names, 0, 37), None);
        assert_eq!(write(&names, Some(9)), "# MIDI note/CC name map\n36 Kick 10\n");
        set(&mut names, None, 36, "");
        assert_eq!(names, [NoteName::note(Some(9), 36, "Kick 10")]);
    }

    #[test]
    fn a_name_for_one_channel_says_so_only_where_it_differs() {
        let names = vec![NoteName::note(None, 36, "Kick"), NoteName::note(Some(9), 36, "Kick 10"), NoteName::note(Some(2), 36, "Kick"), NoteName::note(Some(9), 40, "Rim")];
        assert!(differs(&names, 9, 36));
        assert!(!differs(&names, 2, 36), "the same name as every channel's");
        assert!(!differs(&names, 0, 36));
        assert!(differs(&names, 9, 40));
        assert!(named(&names, 40) && !named(&names, 41));
        assert_eq!(tidy_order(vec![36, 38, 36, 200, 42]), [36, 38, 42]);
        let mut each: Vec<NoteName> = (0..16).map(|c| NoteName::note(Some(c), 36, "Kick")).collect();
        each.push(NoteName::note(Some(9), 38, "Snare"));
        assert_eq!(merge_channels(each), [NoteName::note(None, 36, "Kick"), NoteName::note(Some(9), 38, "Snare")]);
    }

    #[test]
    fn names_go_into_midi_text_events_and_come_back() {
        for n in [NoteName::note(None, 36, "Bass Drum 1"), NoteName::note(Some(9), 38, "Snare"), NoteName::cc(Some(0), 74, "Cutoff")] {
            assert_eq!(from_event(&n.event_text()), Some(n));
        }
        assert_eq!(from_event("NOTES and more"), None);
    }
}
