//! Hosting or joining a shared session, and who's in it.

use crate::app::State;
use crate::kit;
use crate::theme::*;
use rune_ui::{El, TextEdit, Tx, col, el, row, text};

#[derive(Default)]
pub struct Dialog {
    /// Joining rather than hosting.
    pub join: bool,
    pub name: TextEdit,
    pub target: TextEdit,
    pub password: TextEdit,
    pub error: Option<String>,
}

impl State {
    pub fn open_collab(&mut self, join: bool, tx: &mut Tx) {
        let name = self.settings.collab.name.clone();
        self.collab_dialog = Some(Dialog { join, name: TextEdit::new(&name), ..Default::default() });
        if self.collab.is_none() {
            tx.focus(if join { "collab-target" } else { "collab-name" }, false);
        }
    }

    fn collab_go(&mut self) {
        let Some(d) = self.collab_dialog.as_mut() else { return };
        let name = d.name.text.trim().to_string();
        let (join, target, password) = (d.join, d.target.text.trim().to_string(), d.password.text.trim().to_string());
        if !name.is_empty() && name != self.settings.collab.name {
            self.settings.collab.name = name;
            self.save_settings();
        }
        let result = if join {
            if target.is_empty() { Err("paste an invite code, or type the host's address".to_string()) } else { self.join_session(&target, Some(&password)) }
        } else {
            self.host_session(Some(password)).map(|_| ())
        };
        match result {
            Ok(()) => {
                if let Some(d) = self.collab_dialog.as_mut() {
                    d.error = None;
                }
            }
            Err(e) => {
                if let Some(d) = self.collab_dialog.as_mut() {
                    d.error = Some(e);
                }
            }
        }
    }
}

fn mins(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

fn card(title: &str, body: El) -> El {
    let card = col()
        .key("collab")
        .w(520.0)
        .padding(20.0)
        .gap(14.0)
        .radius(14.0)
        .fill(PANEL().alpha(0.97))
        .border(1.0, fg(0.1))
        .shadow(20.0, 60.0, SHADOW())
        .role("dialog")
        .label(title.to_string())
        .on_press(|_: &mut State| {})
        .child(text(title.to_string()).font(TITLE).color(TEXT()))
        .child(body);
    el().key("collab-scrim").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).fill(hex(0x000000).alpha(0.45)).center().on_press(|s: &mut State| s.collab_dialog = None).child(card)
}

fn field(label: &str, input: El) -> El {
    col().w_full().gap(6.0).child(kit::label(label)).child(row().w_full().child(input))
}

fn check(key: &str, label: &str, on: bool) -> El {
    row()
        .key(key.to_string())
        .gap(8.0)
        .py(4.0)
        .center_y()
        .role("checkbox")
        .checked(on)
        .label(label.to_string())
        .child(el().w(16.0).h(16.0).radius(4.0).center().fill(if on { CYAN() } else { fg(0.04) }).border(1.0, if on { CYAN() } else { fg(0.25) }).children(on.then(|| text("✓").font(SMALL).color(BG()))))
        .child(text(label.to_string()).font(SMALL).color(TEXT_2()))
}

pub fn view(s: &State, d: &Dialog) -> El {
    match &s.collab {
        Some(c) => people(s, c),
        None => setup(s, d),
    }
}

fn setup(s: &State, d: &Dialog) -> El {
    let tabs = kit::segmented(&[(false, "Host"), (true, "Join")], d.join, |s: &mut State, join| {
        if let Some(d) = s.collab_dialog.as_mut() {
            d.join = join;
            d.error = None;
        }
    });
    let mut body = col()
        .w_full()
        .gap(12.0)
        .child(tabs)
        .child(field("Your name", kit::field::plain("collab-name", &d.name, "Your name", |s: &mut State| &mut s.collab_dialog.get_or_insert_with(Default::default).name)));
    if d.join {
        body = body
            .child(field("Invite code, or the host's address", kit::field::plain("collab-target", &d.target, "Invite code or address", |s: &mut State| &mut s.collab_dialog.get_or_insert_with(Default::default).target)))
            .child(field("Password (only with an address)", kit::field::plain("collab-password", &d.password, "Password", |s: &mut State| &mut s.collab_dialog.get_or_insert_with(Default::default).password)))
            .child(text("Joining replaces the open project with the host's. Each person keeps their own solo, arming, inputs and playhead; the song and mix are shared.").font(SMALL).color(DIM()).wrap());
    } else {
        body = body
            .child(field("Password (leave empty for one made up)", kit::field::plain("collab-password", &d.password, "Password", |s: &mut State| &mut s.collab_dialog.get_or_insert_with(Default::default).password)))
            .child(text(format!("Others join with the invite code. It listens on port {}; the router is asked to open it, or forward it yourself, or share a VPN such as Tailscale.", s.settings.collab.port)).font(SMALL).color(DIM()).wrap());
    }
    if let Some(e) = &d.error {
        let mut e = e.clone();
        if let Some(f) = e.get(..1) {
            e.replace_range(..1, &f.to_uppercase());
        }
        body = body.child(text(e).font(SMALL).color(AMBER_TEXT()).wrap());
    }
    let go = kit::text_button("collab-go", if d.join { "Join" } else { "Start hosting" }, Some(CYAN())).on_press(|s: &mut State| s.collab_go());
    body = body.child(row().w_full().gap(10.0).child(el().grow(1.0)).child(kit::text_button("collab-cancel", "Cancel", None).on_press(|s: &mut State| s.collab_dialog = None)).child(go));
    card("Collaborate", body)
}

fn people(s: &State, c: &crate::collab::Collab) -> El {
    let host_name = c.person(0).map_or("the host".to_string(), |p| p.name.clone());
    let title = if c.is_host() {
        "Hosting a session".to_string()
    } else if c.ready() {
        format!("In {host_name}'s session")
    } else {
        "Joining…".to_string()
    };
    let rows = c.people.iter().map(|p| {
        let you = p.peer == c.me;
        let what = if you {
            if s.is_recording() { "Recording".to_string() } else if s.playing { format!("Playing at {}", mins(s.cursor)) } else { format!("Stopped at {}", mins(s.cursor)) }
        } else {
            match c.presence.get(&p.peer) {
                Some(x) if x.recording => "Recording".to_string(),
                Some(x) if x.playing => format!("Playing at {}", mins(x.playhead)),
                Some(x) => format!("Stopped at {}", mins(x.playhead)),
                None => "Joined".to_string(),
            }
        };
        let track = if you { s.selected } else { c.presence.get(&p.peer).and_then(|x| x.track) };
        let track = track.and_then(|t| s.project.track(t)).map(|t| format!(" · {}", t.name)).unwrap_or_default();
        let mut name = p.name.clone();
        if you {
            name.push_str(" (you)");
        }
        row()
            .key(format!("person-{}", p.peer))
            .w_full()
            .h(34.0)
            .px(10.0)
            .gap(10.0)
            .center_y()
            .radius(8.0)
            .fill(fg(0.04))
            .child(kit::dot(rgb(p.colour), 10.0))
            .child(text(name).font(BODY).color(TEXT()).truncate().grow(1.0).min_w(0.0))
            .children((p.peer == 0).then(|| text("host").font(SMALL).color(DIM())))
            .child(text(format!("{what}{track}")).font(SMALL).color(TEXT_2()).truncate().max_w(220.0))
    });
    let mut body = col().w_full().gap(10.0).child(col().key("people").w_full().gap(4.0).children(rows));
    if let Some(code) = c.invite() {
        let copy = code.clone();
        body = body
            .child(kit::label("Invite"))
            .child(
                row()
                    .w_full()
                    .gap(10.0)
                    .center_y()
                    .child(text(code).font(MONO).color(TEXT_2()).wrap().grow(1.0).min_w(0.0))
                    .child(kit::text_button("collab-copy", "Copy", Some(CYAN())).on_press_tx(move |s: &mut State, tx: &mut Tx| {
                        tx.copy(copy.clone());
                        s.notice = Some("Invite copied".into());
                    })),
            )
            .child(text(format!("Password {} · {}", c.password, c.addresses().iter().map(|a| a.to_string()).collect::<Vec<_>>().join(", "))).font(SMALL).color(DIM()).wrap());
        let router = match c.router() {
            None => "Asking the router to open the port…".to_string(),
            Some(Ok(ip)) => format!("The router opened the port: people outside your network reach {ip}"),
            Some(Err(e)) => format!("The router didn't open the port ({e}). People on your network can join; others need the port forwarded or a shared VPN"),
        };
        body = body.child(text(router).font(SMALL).color(DIM()).wrap());
    } else if !c.ready() {
        body = body.child(text(c.status.clone()).font(SMALL).color(DIM()));
    }
    let mut actions = row().w_full().gap(10.0).center_y();
    if c.is_guest() {
        actions = actions.child(check("collab-follow", "Follow the host's playback", c.follow).on_press(|s: &mut State| {
            if let Some(c) = s.collab.as_mut() {
                c.follow = !c.follow;
            }
        }));
    }
    actions = actions
        .child(el().grow(1.0))
        .child(kit::text_button("collab-play-all", "Play for everyone", None).on_press(|s: &mut State| {
            let at = s.cursor;
            s.play_for_everyone(at);
        }))
        .child(kit::text_button("collab-leave", if c.is_host() { "End session" } else { "Leave" }, Some(REC())).on_press(|s: &mut State| {
            s.leave_session();
            s.collab_dialog = None;
        }))
        .child(kit::text_button("collab-close", "Close", None).on_press(|s: &mut State| s.collab_dialog = None));
    card(&title, body.child(actions))
}

/// The people in the session, as dots in the toolbar, to open the list.
pub fn pill(s: &State) -> Option<El> {
    let c = s.collab.as_ref()?;
    let label = if c.ready() { format!("{} {}", c.people.len(), if c.people.len() == 1 { "person" } else { "people" }) } else { "Joining…".to_string() };
    Some(
        kit::pill()
            .key("collab-pill")
            .role("button")
            .label(format!("Collaborate: {label}"))
            .hover_fill(fg(0.06))
            .on_press_tx(|s: &mut State, tx: &mut Tx| s.open_collab(false, tx))
            .child(row().gap(3.0).children(c.people.iter().take(6).map(|p| kit::dot(rgb(p.colour), 8.0))))
            .child(text(if c.ready() { c.people.len().to_string() } else { "…".into() }).font(MONO).color(TEXT_2())),
    )
}
