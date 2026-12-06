//! A run loop on the main thread for plugin editors that ask the host to call them back on a
//! timer or when a file descriptor is ready, as Linux plugins do through VST3's IRunLoop and
//! CLAP's timer and posix fd extensions. `run` fires whatever is due; the editor pump calls it.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) const READ: u32 = 1;
#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) const WRITE: u32 = 2;
#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) const ERROR: u32 = 4;

type Call = Rc<dyn Fn(u32)>;

enum Watch {
    Timer { every: Duration, due: Instant },
    #[cfg_attr(not(unix), allow(dead_code))]
    Fd { fd: i32, flags: u32 },
}

struct Entry {
    id: u64,
    owner: usize,
    watch: Watch,
    call: Call,
}

#[derive(Default)]
struct Loop {
    next: u64,
    entries: Vec<Entry>,
}

thread_local! {
    static LOOP: RefCell<Loop> = RefCell::new(Loop::default());
}

fn add(owner: usize, watch: Watch, call: Call) -> u64 {
    LOOP.with(|l| {
        let mut l = l.borrow_mut();
        l.next += 1;
        let id = l.next;
        l.entries.push(Entry { id, owner, watch, call });
        id
    })
}

/// Call `call` every `every_ms` milliseconds for `owner` until removed. Gives its id.
pub(crate) fn timer(owner: usize, every_ms: u64, call: impl Fn() + 'static) -> u64 {
    let every = Duration::from_millis(every_ms.max(1));
    add(owner, Watch::Timer { every, due: Instant::now() + every }, Rc::new(move |_| call()))
}

/// Call `call` with what's ready whenever `fd` is ready for any of `flags`.
#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) fn fd(owner: usize, fd: i32, flags: u32, call: impl Fn(u32) + 'static) -> u64 {
    add(owner, Watch::Fd { fd, flags }, Rc::new(call))
}

/// Change what `owner`'s watch of `fd` waits for.
#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) fn set_fd_flags(owner: usize, fd: i32, flags: u32) -> bool {
    LOOP.with(|l| {
        let mut l = l.borrow_mut();
        let found = l.entries.iter_mut().find(|e| e.owner == owner && matches!(e.watch, Watch::Fd { fd: f, .. } if f == fd));
        found.map(|e| e.watch = Watch::Fd { fd, flags }).is_some()
    })
}

fn remove_where(f: impl Fn(&Entry) -> bool) -> bool {
    LOOP.with(|l| {
        let mut l = l.borrow_mut();
        let before = l.entries.len();
        l.entries.retain(|e| !f(e));
        l.entries.len() != before
    })
}

pub(crate) fn remove(id: u64) -> bool {
    remove_where(|e| e.id == id)
}

#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) fn remove_fd(owner: usize, fd: i32) -> bool {
    remove_where(|e| e.owner == owner && matches!(e.watch, Watch::Fd { fd: f, .. } if f == fd))
}

/// Forget everything `owner` asked for, as when its plugin goes.
pub(crate) fn remove_owner(owner: usize) {
    remove_where(|e| e.owner == owner);
}

#[cfg(unix)]
fn ready(fds: &[(i32, u32)]) -> Vec<u32> {
    let mut polls: Vec<libc::pollfd> = fds
        .iter()
        .map(|&(fd, flags)| {
            let mut events = 0;
            if flags & READ != 0 {
                events |= libc::POLLIN;
            }
            if flags & WRITE != 0 {
                events |= libc::POLLOUT;
            }
            libc::pollfd { fd, events, revents: 0 }
        })
        .collect();
    if polls.is_empty() || unsafe { libc::poll(polls.as_mut_ptr(), polls.len() as _, 0) } <= 0 {
        return vec![0; fds.len()];
    }
    polls
        .iter()
        .map(|p| {
            let mut got = 0;
            if p.revents & libc::POLLIN != 0 {
                got |= READ;
            }
            if p.revents & libc::POLLOUT != 0 {
                got |= WRITE;
            }
            if p.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                got |= ERROR;
            }
            got
        })
        .collect()
}

#[cfg(not(unix))]
fn ready(fds: &[(i32, u32)]) -> Vec<u32> {
    vec![0; fds.len()]
}

/// Fire every timer that's due by `now` and every file descriptor that's ready. A callback may
/// add or remove watches.
pub(crate) fn run(now: Instant) {
    let calls: Vec<(Call, u32)> = LOOP.with(|l| {
        let mut l = l.borrow_mut();
        let mut calls = Vec::new();
        let mut fds = Vec::new();
        for e in l.entries.iter_mut() {
            match &mut e.watch {
                Watch::Timer { every, due } => {
                    if *due <= now {
                        calls.push((e.call.clone(), 0));
                        *due += *every;
                        if *due <= now {
                            *due = now + *every;
                        }
                    }
                }
                Watch::Fd { fd, flags } => fds.push((*fd, *flags, e.call.clone())),
            }
        }
        let got = ready(&fds.iter().map(|&(fd, flags, _)| (fd, flags)).collect::<Vec<_>>());
        calls.extend(fds.into_iter().zip(got).filter(|(_, g)| *g != 0).map(|((_, _, c), g)| (c, g)));
        calls
    });
    for (call, flags) in calls {
        call(flags);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn timers_fire_when_due_and_stop_when_removed_or_their_owner_goes() {
        let fired = Rc::new(Cell::new(0));
        let f = fired.clone();
        let id = timer(1, 10, move || f.set(f.get() + 1));
        let g = fired.clone();
        timer(2, 10, move || g.set(g.get() + 100));
        let start = Instant::now();
        run(start);
        assert_eq!(fired.get(), 0, "nothing is due straight away");
        run(start + Duration::from_millis(11));
        assert_eq!(fired.get(), 101);
        run(start + Duration::from_millis(15));
        assert_eq!(fired.get(), 101, "not again until another period passes");
        run(start + Duration::from_millis(500));
        assert_eq!(fired.get(), 202, "a late loop fires once rather than catching up");
        assert!(remove(id));
        remove_owner(2);
        run(start + Duration::from_secs(5));
        assert_eq!(fired.get(), 202);
        assert!(!remove(id));
    }

    #[test]
    fn a_callback_can_remove_its_own_timer() {
        let id = Rc::new(Cell::new(0));
        let me = id.clone();
        id.set(timer(7, 1, move || {
            remove(me.get());
        }));
        run(Instant::now() + Duration::from_millis(5));
        assert!(!remove(id.get()), "it removed itself while being called");
    }
}
