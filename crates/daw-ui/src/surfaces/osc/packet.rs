//! OSC 1.0 packets, read and written by hand: the format is small. A message is its address,
//! its type tags and its arguments, each padded to four bytes; a bundle is `#bundle`, a time
//! tag and its elements, each with its length before it.

/// One argument, as much of it as surfaces use.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Arg<'a> {
    Int(i32),
    Float(f32),
    Str(&'a str),
    Bool(bool),
}

impl Arg<'_> {
    /// It as a number: strings that read as one, and true and false as 1 and 0.
    pub fn number(&self) -> Option<f32> {
        match *self {
            Arg::Int(i) => Some(i as f32),
            Arg::Float(f) => Some(f),
            Arg::Bool(b) => Some(b as u8 as f32),
            Arg::Str(s) => s.trim().parse().ok(),
        }
    }
}

/// Pad to the next four bytes with zeros.
fn pad(buf: &mut Vec<u8>) {
    while !buf.len().is_multiple_of(4) {
        buf.push(0);
    }
}

fn write_str(buf: &mut Vec<u8>, s: &str) {
    buf.extend_from_slice(s.as_bytes());
    buf.push(0);
    pad(buf);
}

/// Write a message of `address` with one argument, or none, into `buf`, emptied first.
pub fn write(buf: &mut Vec<u8>, address: &str, arg: Option<Arg>) {
    buf.clear();
    write_str(buf, address);
    match arg {
        None => write_str(buf, ","),
        Some(Arg::Int(i)) => {
            write_str(buf, ",i");
            buf.extend_from_slice(&i.to_be_bytes());
        }
        Some(Arg::Float(f)) => {
            write_str(buf, ",f");
            buf.extend_from_slice(&f.to_be_bytes());
        }
        Some(Arg::Str(s)) => {
            write_str(buf, ",s");
            write_str(buf, s);
        }
        Some(Arg::Bool(b)) => write_str(buf, if b { ",T" } else { ",F" }),
    }
}

/// A padded string at `at`, and where what follows starts.
fn read_str(data: &[u8], at: usize) -> Option<(&str, usize)> {
    let len = data.get(at..)?.iter().position(|&b| b == 0)?;
    let s = std::str::from_utf8(&data[at..at + len]).ok()?;
    Some((s, (at + len + 4) & !3))
}

fn read_u32(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

/// A message's address and its arguments, as read from a packet.
pub struct Message<'a> {
    pub address: &'a str,
    tags: &'a [u8],
    data: &'a [u8],
    from: usize,
}

impl<'a> Message<'a> {
    /// Its arguments, in order, stopping at one of a type not read here.
    pub fn args(&self) -> impl Iterator<Item = Arg<'a>> + 'a {
        let (tags, data) = (self.tags, self.data);
        let mut at = self.from;
        tags.iter().map_while(move |&t| {
            let arg = match t {
                b'i' => {
                    let v = read_u32(data, at)? as i32;
                    at += 4;
                    Arg::Int(v)
                }
                b'f' => {
                    let v = f32::from_bits(read_u32(data, at)?);
                    at += 4;
                    Arg::Float(v)
                }
                b'd' => {
                    let v = f64::from_be_bytes(data.get(at..at + 8)?.try_into().ok()?);
                    at += 8;
                    Arg::Float(v as f32)
                }
                b'h' => {
                    let v = i64::from_be_bytes(data.get(at..at + 8)?.try_into().ok()?);
                    at += 8;
                    Arg::Int(v as i32)
                }
                b's' | b'S' => {
                    let (s, next) = read_str(data, at)?;
                    at = next;
                    Arg::Str(s)
                }
                b'T' => Arg::Bool(true),
                b'F' => Arg::Bool(false),
                _ => return None,
            };
            Some(arg)
        })
    }

    pub fn first(&self) -> Option<Arg<'a>> {
        self.args().next()
    }
}

/// Call `f` with each message in a packet, looking into bundles. A packet that doesn't read
/// as OSC is skipped where it stops reading.
pub fn each<'a>(packet: &'a [u8], f: &mut impl FnMut(Message<'a>)) {
    if packet.starts_with(b"#bundle\0") {
        let mut at = 16;
        while let Some(len) = read_u32(packet, at) {
            let Some(element) = packet.get(at + 4..at + 4 + len as usize) else { return };
            each(element, f);
            at += 4 + len as usize;
        }
        return;
    }
    let Some((address, next)) = read_str(packet, 0).filter(|(a, _)| a.starts_with('/')) else { return };
    let (tags, from) = match read_str(packet, next) {
        Some((t, from)) if t.starts_with(',') => (&t.as_bytes()[1..], from),
        _ => (&[][..], next),
    };
    f(Message { address, tags, data: packet, from });
}

/// The address a written message is sent to.
pub fn address(message: &[u8]) -> Option<&str> {
    read_str(message, 0).map(|(a, _)| a)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(packet: &[u8]) -> Vec<(String, Vec<String>)> {
        let mut all = Vec::new();
        each(packet, &mut |m| all.push((m.address.to_string(), m.args().map(|a| format!("{a:?}")).collect())));
        all
    }

    #[test]
    fn messages_round_trip_padded() {
        let mut buf = Vec::new();
        write(&mut buf, "/track/1/volume", Some(Arg::Float(0.5)));
        assert_eq!(buf.len() % 4, 0);
        assert_eq!(&buf[..16], b"/track/1/volume\0");
        assert_eq!(&buf[16..20], b",f\0\0");
        assert_eq!(read(&buf), [("/track/1/volume".to_string(), vec!["Float(0.5)".to_string()])]);
        write(&mut buf, "/a", Some(Arg::Str("four")));
        assert_eq!(buf, b"/a\0\0,s\0\0four\0\0\0\0");
        write(&mut buf, "/play", None);
        assert_eq!(read(&buf), [("/play".to_string(), vec![])]);
        assert_eq!(address(&buf), Some("/play"));
    }

    #[test]
    fn bundles_and_odd_packets_read() {
        let mut a = Vec::new();
        write(&mut a, "/x", Some(Arg::Int(3)));
        let mut b = Vec::new();
        write(&mut b, "/y", Some(Arg::Bool(true)));
        let mut bundle = b"#bundle\0".to_vec();
        bundle.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 1]);
        for m in [&a, &b] {
            bundle.extend_from_slice(&(m.len() as u32).to_be_bytes());
            bundle.extend_from_slice(m);
        }
        let got = read(&bundle);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].1, ["Int(3)"]);
        assert_eq!(got[1].1, ["Bool(true)"]);
        assert!(read(b"nonsense").is_empty());
        assert!(read(b"/cut\0\0\0\0,f\0\0\0\0").iter().all(|(_, args)| args.is_empty()), "a truncated argument is left out");
        assert_eq!(read(b"/old\0\0\0\0").len(), 1, "a message without type tags still reads");
    }
}
