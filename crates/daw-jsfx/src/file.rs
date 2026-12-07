//! The `file_*` functions: handle 0 is the effect's saved state while `@serialize` runs, and
//! other handles read files a file slider picked, which the host loads ahead of time so
//! nothing touches the disk while the effect runs.

use crate::run::{Ext, Machine, Node, Place};
use std::path::PathBuf;
use std::sync::Arc;

const HANDLES: usize = 16;

/// The saved state as `@serialize` reads or writes it, in REAPER's bytes: a value is a
/// little endian 32-bit float and a string its bytes and a zero.
#[derive(Default)]
pub struct Serial {
    pub active: bool,
    pub writing: bool,
    pub data: Vec<u8>,
    pub pos: usize,
}

impl Serial {
    fn put(&mut self, v: f64) {
        if self.data.len() + 4 <= self.data.capacity() {
            self.data.extend_from_slice(&(v as f32).to_le_bytes());
        }
    }

    fn take(&mut self) -> Option<f64> {
        let b = self.data.get(self.pos..self.pos + 4)?;
        self.pos += 4;
        Some(f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64)
    }

    /// A string as REAPER writes one: its length in 32 bits, its bytes, then zeros to the next
    /// 4 bytes.
    fn put_str(&mut self, bytes: &[u8]) {
        let pad = bytes.len().wrapping_neg() % 4;
        if self.data.len() + 4 + bytes.len() + pad <= self.data.capacity() {
            self.data.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            self.data.extend_from_slice(bytes);
            self.data.extend_from_slice(&[0; 3][..pad]);
        }
    }

    fn take_str(&mut self) -> &[u8] {
        let rest = &self.data[self.pos.min(self.data.len())..];
        let Some(len) = rest.get(..4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize) else {
            self.pos += rest.len();
            return &[];
        };
        let body = &rest[4..4 + len.min(rest.len() - 4)];
        self.pos += (4 + body.len() + body.len().wrapping_neg() % 4).min(rest.len());
        body
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Binary,
    Text,
    Riff { bits: u16, float: bool, end: usize },
}

struct Handle {
    data: Arc<[u8]>,
    pos: usize,
    kind: Kind,
}

#[derive(Default)]
pub struct Files {
    pub serial: Serial,
    /// The bytes of the file each file slider picked, by slider from 0.
    pub slider: Vec<Option<Arc<[u8]>>>,
    /// Which variable each slider is, to tell `file_open(slider3)` from a string.
    pub first_slider: u32,
    /// Where named files are read from, and whether reading the disk is allowed now.
    pub data_dir: Option<PathBuf>,
    pub can_read: bool,
    /// Files read from the disk, held here so closing one never frees memory mid block.
    kept: Vec<Arc<[u8]>>,
    handles: [Option<Handle>; HANDLES],
}

fn handle(v: f64) -> Option<usize> {
    let h = crate::run::slot(v);
    (1..=HANDLES).contains(&h).then_some(h - 1)
}

impl Handle {
    fn remaining(&self) -> usize {
        match self.kind {
            Kind::Binary => (self.data.len().saturating_sub(self.pos)) / 4,
            Kind::Text => self.data[self.pos.min(self.data.len())..].iter().any(|b| !b.is_ascii_whitespace()) as usize,
            Kind::Riff { bits, end, .. } => end.saturating_sub(self.pos) / (bits as usize / 8).max(1),
        }
    }

    fn next(&mut self) -> Option<f64> {
        match self.kind {
            Kind::Binary => {
                let b = self.data.get(self.pos..self.pos + 4)?;
                self.pos += 4;
                Some(f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64)
            }
            Kind::Text => {
                let d = &self.data[self.pos.min(self.data.len())..];
                let start = d.iter().position(|b| b.is_ascii_digit() || matches!(b, b'-' | b'+' | b'.'))?;
                let len = d[start..].iter().position(|b| !(b.is_ascii_alphanumeric() || matches!(b, b'-' | b'+' | b'.'))).unwrap_or(d.len() - start);
                self.pos += start + len;
                Some(std::str::from_utf8(&d[start..start + len]).ok().and_then(|s| s.parse().ok()).unwrap_or(0.0))
            }
            Kind::Riff { bits, float, end } => {
                let size = bits as usize / 8;
                if self.pos + size > end {
                    return None;
                }
                let b = &self.data[self.pos..self.pos + size];
                self.pos += size;
                Some(match (bits, float) {
                    (32, true) => f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
                    (64, true) => f64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]),
                    (8, _) => (b[0] as f64 - 128.0) / 128.0,
                    (16, _) => i16::from_le_bytes([b[0], b[1]]) as f64 / 32768.0,
                    (24, _) => (i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) as f64 / 8_388_608.0,
                    (32, _) => i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64 / 2_147_483_648.0,
                    _ => 0.0,
                })
            }
        }
    }

    /// Read a WAV header: the channel count and rate, leaving the handle at the samples.
    fn riff(&mut self) -> Option<(u16, u32)> {
        let d = &self.data;
        if d.get(0..4)? != b"RIFF" || d.get(8..12)? != b"WAVE" {
            return None;
        }
        let mut at = 12;
        let mut fmt = None;
        while at + 8 <= d.len() {
            let id = &d[at..at + 4];
            let size = u32::from_le_bytes([d[at + 4], d[at + 5], d[at + 6], d[at + 7]]) as usize;
            let body = at + 8;
            if id == b"fmt " && size >= 16 {
                let tag = u16::from_le_bytes([d[body], d[body + 1]]);
                let ch = u16::from_le_bytes([d[body + 2], d[body + 3]]);
                let rate = u32::from_le_bytes([d[body + 4], d[body + 5], d[body + 6], d[body + 7]]);
                let bits = u16::from_le_bytes([d[body + 14], d[body + 15]]);
                fmt = Some((tag, ch, rate, bits));
            } else if id == b"data" {
                let (tag, ch, rate, bits) = fmt?;
                self.kind = Kind::Riff { bits, float: tag == 3, end: (body + size).min(d.len()) };
                self.pos = body;
                return Some((ch, rate));
            }
            at = body + size + (size & 1);
        }
        None
    }
}

impl Files {
    fn open(&mut self, data: Arc<[u8]>) -> f64 {
        match self.handles.iter().position(Option::is_none) {
            Some(i) => {
                self.handles[i] = Some(Handle { data, pos: 0, kind: Kind::Binary });
                (i + 1) as f64
            }
            None => -1.0,
        }
    }
}

pub fn call(m: &mut Machine, e: Ext, v: &[Node], p: &[Place]) -> f64 {
    let arg = |m: &mut Machine, i: usize| v.get(i).map_or(0.0, |n| n.eval(m));
    match e {
        Ext::FileOpen => {
            let Some(place) = p.first() else { return -1.0 };
            if let Place::Var(i) = place
                && let Some(k) = i.checked_sub(m.files.first_slider)
                && let Some(Some(data)) = m.files.slider.get(k as usize)
            {
                let data = data.clone();
                return m.files.open(data);
            }
            let name = m.get(place);
            if !m.files.can_read {
                return -1.0;
            }
            let Some(dir) = m.files.data_dir.clone() else { return -1.0 };
            let name = m.text.string(name);
            match std::fs::read(dir.join(name)) {
                Ok(bytes) => {
                    let data: Arc<[u8]> = bytes.into();
                    m.files.kept.push(data.clone());
                    m.files.open(data)
                }
                Err(_) => -1.0,
            }
        }
        Ext::FileClose => {
            if let Some(h) = handle(arg(m, 0)) {
                m.files.handles[h] = None;
            }
            0.0
        }
        Ext::FileRewind => {
            let h = arg(m, 0);
            if h.abs() < 0.5 {
                m.files.serial.pos = 0;
            } else if let Some(Some(f)) = handle(h).map(|h| &mut m.files.handles[h]) {
                f.pos = 0;
                f.kind = Kind::Binary;
            }
            0.0
        }
        Ext::FileText => {
            let h = arg(m, 0);
            match handle(h).and_then(|h| m.files.handles[h].as_mut()) {
                Some(f) => {
                    f.kind = Kind::Text;
                    1.0
                }
                None => 0.0,
            }
        }
        Ext::FileAvail => {
            let h = arg(m, 0);
            if h.abs() < 0.5 {
                let s = &m.files.serial;
                return if !s.active { 0.0 } else if s.writing { -1.0 } else { (s.data.len().saturating_sub(s.pos) / 4) as f64 };
            }
            handle(h).and_then(|h| m.files.handles[h].as_ref()).map_or(0.0, |f| f.remaining() as f64)
        }
        Ext::FileVar => {
            let h = arg(m, 0);
            let Some(place) = p.first() else { return 0.0 };
            if h.abs() < 0.5 {
                if !m.files.serial.active {
                    return 0.0;
                }
                if m.files.serial.writing {
                    let x = m.get(place);
                    m.files.serial.put(x);
                } else if let Some(x) = m.files.serial.take() {
                    m.put(place, x);
                }
                return 1.0;
            }
            let Some(x) = handle(h).and_then(|h| m.files.handles[h].as_mut()).and_then(Handle::next) else { return 0.0 };
            m.put(place, x);
            1.0
        }
        Ext::FileMem => {
            let (h, buf, len) = (arg(m, 0), arg(m, 1), arg(m, 2));
            let r = m.span(buf, len);
            let Machine { files, ram, .. } = m;
            let mut n = 0;
            if h.abs() < 0.5 {
                if !files.serial.active {
                    return 0.0;
                }
                for s in &mut ram[r] {
                    if files.serial.writing {
                        files.serial.put(*s);
                    } else if let Some(x) = files.serial.take() {
                        *s = x;
                    } else {
                        break;
                    }
                    n += 1;
                }
                return n as f64;
            }
            let Some(f) = handle(h).and_then(|h| files.handles[h].as_mut()) else { return 0.0 };
            for s in &mut ram[r] {
                let Some(x) = f.next() else { break };
                *s = x;
                n += 1;
            }
            n as f64
        }
        Ext::FileRiff => {
            let h = arg(m, 0);
            let found = handle(h).and_then(|h| m.files.handles[h].as_mut()).and_then(Handle::riff);
            let (ch, rate) = found.map_or((0.0, 0.0), |(c, r)| (c as f64, r as f64));
            if let Some(place) = p.first() {
                m.put(place, ch);
            }
            if let Some(place) = p.get(1) {
                m.put(place, rate);
            }
            ch
        }
        Ext::FileString => {
            let (h, s) = (arg(m, 0), arg(m, 1));
            let Machine { files, text, scratch, .. } = m;
            scratch.clear();
            if h.abs() >= 0.5 {
                let Some(f) = handle(h).and_then(|h| files.handles[h].as_mut()) else { return 0.0 };
                let rest = &f.data[f.pos.min(f.data.len())..];
                if rest.is_empty() {
                    return 0.0;
                }
                let end = rest.iter().position(|&b| b == b'\n').map_or(rest.len(), |i| i + 1);
                let take = end.min(scratch.capacity());
                scratch.extend_from_slice(&rest[..take]);
                f.pos += end;
                text.set(s, scratch);
                return take as f64;
            }
            if !files.serial.active {
                return 0.0;
            }
            if files.serial.writing {
                files.serial.put_str(text.get(s).unwrap_or(&[]));
                return 1.0;
            }
            let got = files.serial.take_str();
            scratch.extend_from_slice(&got[..got.len().min(scratch.capacity())]);
            text.set(s, scratch);
            1.0
        }
        _ => 0.0,
    }
}
