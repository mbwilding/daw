//! Track channel counts and the channel pairs routes take and land on: the pickers in the
//! routing window, a side chain key's pair, and the menu on a cable's plug.

use crate::app::State;
use crate::kit::{self, Gesture};
use crate::theme::*;
use daw_core::chans::{Chans, MAX_PAIRS, channels_for, counts, pair_label};
use daw_core::{Edit, SendId, Track, TrackId};
use rune_ui::{El, PopupItem, PopupMenu};

/// A routing cable, by what it carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Plug {
    /// A track playing into its folder or the master.
    Output(TrackId),
    Send(TrackId, SendId),
    /// A side chain key into effect `slot` of a track's chain, or the master's with `None`.
    Key(Option<TrackId>, usize),
    /// A plugin's extra output played on this track.
    Tap(TrackId),
}

/// Pairs from 1/2 up, each checked when chosen. Those past `has` are marked as adding channels,
/// or left out unless `raises`.
fn pairs(prefix: &str, chosen: u8, has: u8, raises: bool) -> PopupMenu {
    let last = if raises { MAX_PAIRS } else { has };
    (0..last).fold(PopupMenu::new(), |m, p| {
        let label = if p < has { pair_label(p) } else { format!("{} · adds channels", pair_label(p)) };
        m.item(PopupItem::new(format!("{prefix}{p}"), label).checked(p == chosen))
    })
}

fn parse(prefix: &str, picked: &str) -> Option<u8> {
    picked.strip_prefix(prefix)?.parse().ok()
}

/// A route's pairs as its chip names them: "1/2→3/4".
pub fn route_label(c: Chans) -> String {
    format!("{}→{}", pair_label(c.from), pair_label(c.to))
}

/// The track whose channels a key comes from: the sidechain track, or the chain's own.
fn key_source(s: &State, owner: Option<TrackId>, slot: usize) -> Option<(&Track, u8)> {
    let f = s.chain(owner).get(slot)?;
    Some((s.project.track(f.sidechain.or(owner)?)?, f.key_pair))
}

/// The pairs a cable takes and lands on, for its chip in the routing window and its plug's
/// right click.
pub fn route_menu(s: &State, plug: Plug) -> PopupMenu {
    let p = &s.project;
    let none = || PopupMenu::new().item(PopupItem::new("none", "Plays 1/2 into 1/2").enabled(false));
    match plug {
        Plug::Output(id) => {
            let Some(t) = p.track(id) else { return none() };
            let to = match t.parent.and_then(|f| p.track(f)) {
                Some(f) => pairs("to-", t.parent_chans.to, f.pairs(), true),
                None => pairs("to-", t.parent_chans.to, p.master.pairs(), true),
            };
            PopupMenu::new().submenu("From", pairs("from-", t.parent_chans.from, t.pairs(), true)).submenu("To", to)
        }
        Plug::Send(id, k) => {
            let (Some(t), Some(x)) = (p.track(id), p.track(id).and_then(|t| t.send(k))) else { return none() };
            let to = p.track(x.to).map_or(1, Track::pairs);
            PopupMenu::new().submenu("From", pairs("from-", x.chans.from, t.pairs(), true)).submenu("To", pairs("to-", x.chans.to, to, true))
        }
        Plug::Key(owner, slot) => match key_source(s, owner, slot) {
            Some((t, pair)) => PopupMenu::new().submenu("From", pairs("from-", pair, t.pairs(), false)),
            None => none(),
        },
        Plug::Tap(_) => none(),
    }
}

/// Run a pick from [`route_menu`].
pub fn pick_route(s: &mut State, plug: Plug, picked: &str) {
    let (from, to) = (parse("from-", picked), parse("to-", picked));
    match plug {
        Plug::Output(id) => {
            let Some(t) = s.project.track(id) else { return };
            let c = t.parent_chans;
            let chans = Chans { from: from.unwrap_or(c.from), to: to.unwrap_or(c.to) };
            if chans != c {
                s.edit("Parent channels", Edit::ParentChannels { id, chans });
            }
        }
        Plug::Send(id, k) => {
            if let Some(e) = s.send_edit(id, k, |x| x.chans = Chans { from: from.unwrap_or(x.chans.from), to: to.unwrap_or(x.chans.to) }) {
                s.edit("Send channels", e);
            }
        }
        Plug::Key(owner, slot) => {
            let has = key_source(s, owner, slot).map_or(0, |(t, _)| t.pairs());
            if let Some(p) = from.filter(|&p| p < has) {
                s.change_chain(owner, "Key channels", Gesture::Step, |fx| {
                    if let Some(f) = fx.get_mut(slot) {
                        f.key_pair = p;
                    }
                });
            }
        }
        Plug::Tap(_) => {}
    }
}

/// A chip naming the pairs a route takes and lands on, which opens [`route_menu`].
pub fn route_chip(key: &str, plug: Plug, chans: Chans) -> El {
    let face = kit::chip(key, &route_label(chans), chans != Chans::default(), TEAL(), "Channels it takes and lands on", 76.0).role("button");
    kit::on_menu(face, key, move |s: &State| route_menu(s, plug), move |s: &mut State, p| pick_route(s, plug, p))
}

/// A chip naming the pair of track `owner`, or the master with `None`, that a device output
/// plays, out of the `has` it carries, which picks it.
pub fn hw_from_chip(key: &str, owner: Option<TrackId>, has: u8, pair: u16, from: u8) -> El {
    let face = kit::chip(key, &pair_label(from), from != 0, TEAL(), "The channels it plays", 44.0).role("button");
    kit::on_menu(face, key, move |_: &State| pairs("from-", from, has, false), move |s: &mut State, p| {
        if let Some(e) = parse("from-", p).and_then(|v| s.hw_edit(owner, pair, |o| o.from = v)) {
            s.edit("Output channels", e);
        }
    })
}

/// A picker of how many channels track `owner`, or the master with `None`, carries: `n` now.
pub fn channels_picker(key: &str, owner: Option<TrackId>, name: &str, n: u8) -> El {
    let face = kit::chip(key, &format!("{n} ch"), n > 2, TEAL(), format!("{name} carries {n} channels; choose how many"), 52.0).role("button");
    let menu = move |_: &State| counts().fold(PopupMenu::new(), |m, c| m.item(PopupItem::new(c.to_string(), format!("{c} channels")).checked(c == n)));
    kit::on_menu(face, key, menu, move |s: &mut State, p| {
        if let Ok(channels) = p.parse() {
            match owner {
                Some(id) => s.edit("Track channels", Edit::Channels { id, channels }),
                None => s.edit("Master channels", Edit::MasterChannels { channels }),
            }
        }
    })
}

/// The pill naming where a route lands, when it isn't 1/2 into 1/2: "Key 3/4" when an effect of
/// `target` keys from that pair.
pub fn landing(target: Option<&Track>, c: Chans) -> Option<String> {
    let tag = c.tag()?;
    let keyed = c.to > 0 && target.is_some_and(|t| t.fx.iter().any(|f| f.sidechain.is_none() && f.key_pair == c.to));
    Some(if keyed { format!("Key {tag}") } else { tag })
}

/// What a side chain key listens to, in words.
pub fn key_name(s: &State, id: TrackId, slot: usize) -> String {
    let Some(f) = s.chain(Some(id)).get(slot) else { return String::new() };
    match (f.sidechain.and_then(|k| s.project.track(k)), f.key_pair) {
        (None, 0) => "Its own sound".into(),
        (None, p) => format!("This track {}", pair_label(p)),
        (Some(t), 0) => t.name.clone(),
        (Some(t), p) => format!("{} {}", t.name, pair_label(p)),
    }
}

/// Every key effect `slot` of track `id` can listen to: its own sound, its own pairs past 1/2,
/// and each track that doesn't hear it, by its pairs.
pub fn key_options(s: &State, id: TrackId) -> Vec<(String, String)> {
    let p = &s.project;
    let routing = p.routing();
    let own = p.track(id).map_or(1, Track::pairs);
    let mut out = vec![("own".to_string(), "Its own sound".to_string())];
    out.extend((1..own).map(|k| (format!("own:{k}"), format!("This track {}", pair_label(k)))));
    if own < MAX_PAIRS {
        out.push((format!("own:{own}"), format!("This track {} · adds channels", pair_label(own))));
    }
    for t in p.tracks.iter().filter(|t| t.id != id && !routing.feeds(id, t.id)) {
        out.push((t.id.0.to_string(), t.name.clone()));
        out.extend((1..t.pairs()).map(|k| (format!("{}:{k}", t.id.0), format!("{} {}", t.name, pair_label(k)))));
    }
    out
}

/// The key effect `f` listens to, as [`key_options`] names it.
pub fn key_code(f: &daw_core::FxSlot) -> String {
    let who = f.sidechain.map_or("own".to_string(), |t| t.0.to_string());
    if f.key_pair == 0 { who } else { format!("{who}:{}", f.key_pair) }
}

/// Point effect `slot` of track `id` at the key `picked` from [`key_options`], adding channels
/// to the track when the key is a pair of its own it doesn't carry yet.
pub fn pick_key(s: &mut State, id: TrackId, slot: usize, picked: &str) {
    let (who, pair) = picked.split_once(':').map_or((picked, 0), |(w, p)| (w, p.parse().unwrap_or(0)));
    let key = who.parse().ok().map(TrackId);
    let mut fx = s.chain(Some(id)).to_vec();
    let Some(f) = fx.get_mut(slot) else { return };
    (f.sidechain, f.key_pair) = (key, pair);
    let set = Edit::SetFx { owner: Some(id), fx };
    let raise = s.project.track(id).filter(|t| key.is_none() && pair >= t.pairs()).map(|_| Edit::Channels { id, channels: channels_for(pair) });
    s.edit("Sidechain", match raise {
        Some(r) => Edit::Batch(vec![r, set]),
        None => set,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_from_a_pair_the_track_lacks_adds_channels_in_one_step() {
        let mut s = State::new();
        crate::demo::routing(&mut s);
        let (drums, bass) = (s.project.tracks[0].id, s.project.tracks[1].id);
        s.add_fx(Some(bass), "Compressor");
        assert!(key_options(&s, bass).iter().any(|(k, n)| k == "own:1" && n.ends_with("adds channels")));
        pick_key(&mut s, bass, 0, "own:1");
        let t = s.project.track(bass).unwrap();
        assert_eq!((t.channels, t.fx[0].sidechain, t.fx[0].key_pair), (4, None, 1));
        assert_eq!(key_name(&s, bass, 0), "This track 3/4");
        assert_eq!(key_code(&s.project.track(bass).unwrap().fx[0]), "own:1");
        s.undo();
        let t = s.project.track(bass).unwrap();
        assert_eq!((t.channels, t.fx[0].key_pair), (2, 0), "one undo takes both back");
        s.edit("Channels", Edit::Channels { id: drums, channels: 4 });
        assert!(key_options(&s, bass).iter().any(|(k, _)| *k == format!("{}:1", drums.0)), "another track's pairs are offered");
        pick_key(&mut s, bass, 0, &format!("{}:1", drums.0));
        assert_eq!(key_name(&s, bass, 0), "Drums 3/4");
    }
}
