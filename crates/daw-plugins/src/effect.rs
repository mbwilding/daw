//! The built-in effects as plugins see them, shared by the CLAP and VST3 layers: each kind's
//! parameters, read from what the app already knows (the numbers from its parameter tables,
//! every switch and choice from its settings' schema), and an instance's running state.
//!
//! Numbers reach the effect on the audio thread as they change. A switch or choice is applied
//! by a thread of the instance's own, which builds new settings, or a new effect when the
//! change alters how it's built, and hands them over, so the audio thread never allocates.

use daw_core::fx::{Builtin, Unit};
use daw_dsp::Fx;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{JoinHandle, Thread};
use std::time::Duration;

/// Frames the effect is run on at a time, as the app's engine runs it.
const BLOCK: usize = 256;

/// Settings that are how the app shows an effect, not how it sounds.
const SKIP: [&str; 2] = ["meter", "compact"];

/// One kind of built-in effect.
pub struct Kind {
    pub name: &'static str,
    /// Its plugin id, `rs.daw.` and its name in lower case.
    pub id: String,
    pub default: Builtin,
    pub params: Vec<Param>,
    /// Where each parameter is in `params`, by its id.
    pub by_id: HashMap<u32, usize>,
    /// It listens to a sidechain.
    pub keyed: bool,
    /// Each list of bands kept by number, by its path: every band's settings when in use.
    pub bands: HashMap<String, (Vec<Seg>, Vec<Value>)>,
}

pub struct Param {
    pub id: u32,
    pub name: String,
    pub min: f64,
    pub max: f64,
    pub default: f64,
    pub what: What,
}

pub enum What {
    /// The built-in's parameter `index`.
    Number { index: usize, def: daw_core::fx::Param },
    /// A switch or choice at `path` in its settings, one of `options`.
    Choice { path: Vec<Seg>, options: Vec<Value>, labels: Vec<String> },
    /// Listen to the sidechain input rather than the sound itself. Hosts feed an unrouted
    /// sidechain silence, so it starts off, as most plugins' does.
    External,
}

/// The external sidechain switch's id.
pub const EXTERNAL: u32 = 0x3FFF_FF01;

#[derive(Clone, Debug, PartialEq)]
pub enum Seg {
    Key(String),
    Index(usize),
    /// The entry for band `n` (from 0) of a list that keeps only the bands in use, each with
    /// its number, as the EQ's bands. At the end of a path, whether the band is in use.
    Band(usize),
}

impl Param {
    /// Steps between its lowest and highest value, or 0 when it moves smoothly.
    pub fn steps(&self) -> u32 {
        match &self.what {
            What::Choice { options, .. } => options.len().saturating_sub(1) as u32,
            What::Number { def, .. } if matches!(def.unit, Unit::Switch | Unit::Count) => (self.max - self.min).round().max(1.0) as u32,
            What::Number { .. } => 0,
            What::External => 1,
        }
    }

    /// It's applied off the audio thread, as switches and choices are.
    pub fn is_choice(&self) -> bool {
        matches!(self.what, What::Choice { .. })
    }

    pub fn clamp(&self, v: f64) -> f64 {
        let v = v.clamp(self.min.min(self.max), self.max.max(self.min));
        if self.steps() > 0 { v.round() } else { v }
    }

    /// From its value to 0 to 1, on a log scale where it's dragged on one, in full precision
    /// so a value survives the trip through VST3's 0 to 1 unchanged.
    pub fn normalize(&self, v: f64) -> f64 {
        let span = (self.max - self.min).max(1e-12);
        match &self.what {
            What::Number { def, .. } if self.steps() == 0 && def.log && self.min > 0.0 => ((v.clamp(self.min, self.max) / self.min).ln() / (self.max / self.min).ln()).clamp(0.0, 1.0),
            _ => ((v - self.min) / span).clamp(0.0, 1.0),
        }
    }

    pub fn denormalize(&self, n: f64) -> f64 {
        let n = n.clamp(0.0, 1.0);
        match &self.what {
            What::Number { def, .. } if self.steps() == 0 && def.log && self.min > 0.0 => self.min * (self.max / self.min).powf(n),
            _ => self.clamp(self.min + (self.max - self.min) * n),
        }
    }

    pub fn text(&self, v: f64) -> String {
        match &self.what {
            What::Number { def, .. } => def.format(v as f32),
            What::Choice { labels, .. } => labels.get(v.round().max(0.0) as usize).cloned().unwrap_or_default(),
            What::External => (if v >= 0.5 { "On" } else { "Off" }).into(),
        }
    }

    pub fn parse(&self, text: &str) -> Option<f64> {
        match &self.what {
            What::Number { def, .. } => def.parse(text).map(|v| self.clamp(v as f64)),
            What::Choice { labels, .. } => labels.iter().position(|l| l.eq_ignore_ascii_case(text.trim())).map(|i| i as f64),
            What::External => ["off", "on"].iter().position(|l| l.eq_ignore_ascii_case(text.trim())).map(|i| i as f64),
        }
    }
}

/// Every kind of built-in effect, in the app's order.
pub fn kinds() -> &'static [Kind] {
    static KINDS: OnceLock<Vec<Kind>> = OnceLock::new();
    KINDS.get_or_init(|| {
        let schema = serde_json::to_value(schemars::schema_for!(Builtin)).unwrap_or_default();
        Builtin::KINDS.iter().map(|&name| {
            let builtin = Builtin::new(name).expect("every registered effect must have a constructor");
            kind(name, builtin, &schema)
        }).collect()
    })
}

pub fn kind_by_id(id: &str) -> Option<&'static Kind> {
    kinds().iter().find(|k| k.id == id)
}

fn kind(name: &'static str, default: Builtin, schema: &Value) -> Kind {
    let json = serde_json::to_value(default).unwrap_or_default();
    let (tag, inner) = json.as_object().and_then(|o| o.iter().next()).map(|(k, v)| (k.clone(), v.clone())).unwrap_or_default();
    let mut found = Vec::new();
    let mut bands = HashMap::new();
    let node = schema["oneOf"].as_array().into_iter().flatten().find_map(|o| o["properties"].get(&tag)).cloned().unwrap_or_default();
    let probe = |path: &[Seg]| -> Vec<Value> {
        let mut all = json.clone();
        let every: Vec<Value> = (1..=64).map(|n| serde_json::json!({ "band": n })).collect();
        set_path(&mut all[tag.as_str()], path, Value::Array(every));
        let back = serde_json::from_value::<Builtin>(all).ok().and_then(|b| serde_json::to_value(b).ok());
        back.and_then(|v| at_path(&v[tag.as_str()], path).and_then(Value::as_array).cloned()).unwrap_or_default()
    };
    choices(schema, &node, Some(&inner), &mut Vec::new(), &mut found, &mut |path| {
        let entries = probe(path);
        bands.insert(path_text(path), (path.to_vec(), entries.clone()));
        entries
    });
    let mut params: Vec<Param> = default.params().iter().enumerate().map(|(index, def)| Param { id: index as u32, name: def.name.to_string(), min: def.min as f64, max: def.max as f64, default: default.get(index).unwrap_or(def.default) as f64, what: What::Number { index, def: *def } }).collect();
    for (path, options, labels, at) in found {
        if options.len() < 2 {
            continue;
        }
        let key = path_text(&path);
        let id = 0x4000_0000 | (fnv(&key) & 0x3FFF_FFFF);
        if path.len() == 1 && options[0].is_boolean() {
            widen(&mut params, &default, &tag, &key);
        }
        params.push(Param { id, name: path_name(&path), min: 0.0, max: (options.len() - 1) as f64, default: at as f64, what: What::Choice { path, options, labels } });
    }
    if default.keyable() {
        params.push(Param { id: EXTERNAL, name: "External sidechain".into(), min: 0.0, max: 1.0, default: 0.0, what: What::External });
    }
    let by_id = params.iter().enumerate().map(|(k, p)| (p.id, k)).collect();
    Kind { name, id: format!("rs.daw.{}", name.to_lowercase().replace([' ', '-'], "")), default, params, by_id, keyed: default.keyable(), bands }
}

/// Where a switch swaps the effect's parameter table, as true peak does a limiter's, give
/// each number the range of both.
fn widen(params: &mut [Param], default: &Builtin, tag: &str, key: &str) {
    let mut json = serde_json::to_value(default).unwrap_or_default();
    json[tag][key] = Value::Bool(true);
    let Ok(other) = serde_json::from_value::<Builtin>(json) else { return };
    if std::ptr::eq(other.params(), default.params()) || other.params().len() != default.params().len() {
        return;
    }
    for (p, o) in params.iter_mut().zip(other.params()) {
        p.min = p.min.min(o.min as f64);
        p.max = p.max.max(o.max as f64);
    }
}

type Found = (Vec<Seg>, Vec<Value>, Vec<String>, usize);

/// Every switch and choice under `node` of the schema, with `value` the default settings
/// there, for the numbers of array items and each one's default.
fn choices(root: &Value, node: &Value, value: Option<&Value>, path: &mut Vec<Seg>, out: &mut Vec<Found>, probe: &mut dyn FnMut(&[Seg]) -> Vec<Value>) {
    let resolved = resolve(root, node);
    if let Some(items) = resolved.get("items").filter(|i| resolve(root, i)["properties"].get("band").is_some()) {
        let entries = probe(path);
        let props = resolve(root, items)["properties"].as_object().cloned().unwrap_or_default();
        for (i, entry) in entries.iter().enumerate() {
            path.push(Seg::Band(i));
            let used = value.and_then(Value::as_array).is_some_and(|l| l.iter().any(|e| e["band"] == i + 1));
            out.push((path.clone(), vec![Value::Bool(false), Value::Bool(true)], vec!["Off".into(), "On".into()], used as usize));
            for (name, sub) in props.iter().filter(|(n, _)| n.as_str() != "band") {
                path.push(Seg::Key(name.clone()));
                choices(root, sub, entry.get(name), path, out, probe);
                path.pop();
            }
            path.pop();
        }
        return;
    }
    if let Some((options, labels)) = options(root, resolved) {
        let at = value.or_else(|| node.get("default")).and_then(|v| options.iter().position(|o| o == v)).unwrap_or(0);
        out.push((path.clone(), options, labels, at));
        return;
    }
    if let Some(props) = resolved["properties"].as_object() {
        for (name, sub) in props {
            if SKIP.contains(&name.as_str()) {
                continue;
            }
            path.push(Seg::Key(name.clone()));
            choices(root, sub, value.and_then(|v| v.get(name)), path, out, probe);
            path.pop();
        }
    } else if let (Some(items), Some(list)) = (resolved.get("items"), value.and_then(Value::as_array)) {
        for (i, v) in list.iter().enumerate() {
            path.push(Seg::Index(i));
            choices(root, items, Some(v), path, out, probe);
            path.pop();
        }
    }
}

fn resolve<'a>(root: &'a Value, node: &'a Value) -> &'a Value {
    match node["$ref"].as_str().and_then(|r| r.strip_prefix("#/$defs/")) {
        Some(name) => resolve(root, &root["$defs"][name]),
        None => node,
    }
}

/// A switch's or choice's options and what to call them.
fn options(root: &Value, node: &Value) -> Option<(Vec<Value>, Vec<String>)> {
    if node["type"] == "boolean" {
        return Some((vec![Value::Bool(false), Value::Bool(true)], vec!["Off".into(), "On".into()]));
    }
    let listed: Vec<Value> = match (node["enum"].as_array(), node["oneOf"].as_array().or(node["anyOf"].as_array())) {
        (Some(e), _) => e.clone(),
        (None, Some(alts)) => alts.iter().map(|a| resolve(root, a)).flat_map(|a| a.get("const").cloned().into_iter().chain(a["enum"].as_array().cloned().into_iter().flatten())).collect(),
        _ => return None,
    };
    let strings: Vec<Value> = listed.into_iter().filter(Value::is_string).collect();
    (!strings.is_empty()).then(|| {
        let labels = strings.iter().map(|s| label(s.as_str().unwrap_or_default())).collect();
        (strings, labels)
    })
}

/// `slow_down` as "Slow down", `x4` as "4×".
fn label(s: &str) -> String {
    if let Some(n) = s.strip_prefix('x').filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) {
        return format!("{n}×");
    }
    let t = s.replace('_', " ");
    let mut c = t.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

fn path_text(path: &[Seg]) -> String {
    path.iter().map(|s| match s {
        Seg::Key(k) => k.clone(),
        Seg::Index(i) => i.to_string(),
        Seg::Band(i) => format!("band{i}"),
    }).collect::<Vec<_>>().join(".")
}

/// `bands.2.shape` as "Band 3 shape".
fn path_name(path: &[Seg]) -> String {
    let mut words = Vec::new();
    for (k, s) in path.iter().enumerate() {
        match s {
            Seg::Key(key) if matches!(path.get(k + 1), Some(Seg::Index(_) | Seg::Band(_))) => words.push(key.strip_suffix('s').unwrap_or(key).replace('_', " ")),
            Seg::Key(key) => words.push(key.replace('_', " ")),
            Seg::Index(i) | Seg::Band(i) => words.push((i + 1).to_string()),
        }
    }
    label(&words.join(" "))
}

fn fnv(s: &str) -> u32 {
    s.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193))
}

fn at_path<'a>(v: &'a Value, path: &[Seg]) -> Option<&'a Value> {
    path.iter().try_fold(v, |v, s| match s {
        Seg::Key(k) => v.get(k),
        Seg::Index(i) => v.get(*i),
        Seg::Band(i) => v.as_array()?.iter().find(|e| e["band"] == i + 1),
    })
}

fn set_path(v: &mut Value, path: &[Seg], to: Value) {
    let Some((last, head)) = path.split_last() else { return };
    let mut at = v;
    for s in head {
        at = match s {
            Seg::Key(k) => &mut at[k.as_str()],
            Seg::Index(i) => &mut at[*i],
            Seg::Band(i) => match at.as_array_mut().and_then(|l| l.iter_mut().find(|e| e["band"] == i + 1)) {
                Some(e) => e,
                None => return,
            },
        };
    }
    match last {
        Seg::Key(k) => at[k.as_str()] = to,
        Seg::Index(i) => at[*i] = to,
        Seg::Band(_) => {}
    }
}

impl Kind {
    /// Each parameter's value in `b`.
    pub fn values_of(&self, b: &Builtin) -> Vec<f64> {
        let mut out: Vec<f64> = self.params.iter().map(|p| p.default).collect();
        self.fill_values(b, &mut out);
        out
    }

    /// Set each value in `out` that `b` holds to its value there, leaving the sidechain switch alone.
    pub fn fill_values(&self, b: &Builtin, out: &mut [f64]) {
        let json = serde_json::to_value(b).unwrap_or_default();
        let inner = json.as_object().and_then(|o| o.values().next()).cloned().unwrap_or_default();
        for (p, v) in self.params.iter().zip(out) {
            *v = match &p.what {
                What::Number { index, .. } => b.get(*index).map_or(p.default, |v| v as f64),
                What::Choice { path, .. } if matches!(path.last(), Some(Seg::Band(_))) => at_path(&inner, path).is_some() as u8 as f64,
                What::Choice { path, options, .. } => at_path(&inner, path).and_then(|v| options.iter().position(|o| o == v)).map_or(p.default, |i| i as f64),
                What::External => continue,
            };
        }
    }

    /// `template` with `values` for each parameter.
    pub fn with_values(&self, template: &Builtin, values: &[f64]) -> Builtin {
        let mut json = serde_json::to_value(template).unwrap_or_default();
        if let Some(inner) = json.as_object_mut().and_then(|o| o.values_mut().next()) {
            for (path, defaults) in self.bands.values() {
                let was = at_path(inner, path).and_then(Value::as_array).cloned().unwrap_or_default();
                let used = |i: usize| self.params.iter().zip(values).any(|(p, &v)| matches!(&p.what, What::Choice { path: q, .. } if q.len() == path.len() + 1 && q.starts_with(path) && q.last() == Some(&Seg::Band(i))) && v >= 0.5);
                let list = defaults.iter().enumerate().filter(|&(i, _)| used(i)).map(|(i, d)| was.iter().find(|e| e["band"] == i + 1).unwrap_or(d).clone()).collect();
                set_path(inner, path, Value::Array(list));
            }
            for (p, &v) in self.params.iter().zip(values) {
                if let What::Choice { path, options, .. } = &p.what
                    && !matches!(path.last(), Some(Seg::Band(_)))
                    && let Some(o) = options.get(v.round().max(0.0) as usize)
                {
                    set_path(inner, path, o.clone());
                }
            }
        }
        let mut b = serde_json::from_value(json).unwrap_or(*template);
        self.set_numbers(&mut b, values.iter().copied());
        b
    }

    /// Set each number in `b` to its value in `values`, without allocating.
    pub fn set_numbers(&self, b: &mut Builtin, values: impl Iterator<Item = f64>) {
        for (p, v) in self.params.iter().zip(values) {
            if let What::Number { index, .. } = p.what {
                b.set(index, v as f32);
            }
        }
    }
}

/// A change an editor makes to parameter `pos`, by position in its kind's list, with plain
/// values. `Hear` changes the sound for a moment without telling the host, to hear part of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ParamEdit {
    Begin(usize),
    Set(usize, f64),
    End(usize),
    Hear(usize, f64),
}

/// What the audio thread tells an open editor about the sound, never waiting on it.
pub struct Watch {
    /// What the editor's analyzer asks for, packed, with the top bit set while one shows.
    pub asked: AtomicU32,
    /// The loudest input and output on each side since the editor last read them, linear,
    /// as `f32` bits: never negative, so they order as the numbers do.
    pub input: AtomicU32,
    pub output: [AtomicU32; 2],
    /// The effect's gain changes at the end of the last block, and how many it has.
    pub changes: [AtomicU32; daw_dsp::METERS],
    pub count: AtomicU32,
    /// Counts blocks heard while watched, so an editor draws as sound flows.
    pub heard: AtomicU32,
    /// The tagged blocks of the effect's sound for the analyzers, while an editor holds them.
    pub taps: Mutex<Option<rtrb::Consumer<f32>>>,
}

/// The top bit of [`Watch::asked`]: an editor is showing.
pub const SHOWING: u32 = 1 << 31;

impl Default for Watch {
    fn default() -> Self {
        Watch { asked: AtomicU32::new(0), input: AtomicU32::new(0), output: Default::default(), changes: Default::default(), count: AtomicU32::new(0), heard: AtomicU32::new(0), taps: Mutex::new(None) }
    }
}

/// What a running instance and its host's threads share.
pub struct Shared {
    pub kind: &'static Kind,
    values: Box<[AtomicU64]>,
    /// Counts the changes to numbers and to switches and choices.
    numbers: AtomicU32,
    choices: AtomicU32,
    /// Settings beyond the parameters, as the last state loaded had them.
    template: Mutex<Builtin>,
    file: Mutex<Option<Arc<FileSource>>>,
    file_revision: AtomicU32,
    worker: Mutex<Option<Thread>>,
    /// The audio thread found a number changed how the effect is built.
    rebuild: AtomicBool,
    pub bpm: AtomicU64,
    /// The sample rate it last ran at.
    pub rate: AtomicU64,
    pub watch: Watch,
    pub tuner: Mutex<Option<Arc<daw_dsp::pitch::Tap>>>,
}

impl Shared {
    pub fn new(kind: &'static Kind) -> Arc<Shared> {
        Arc::new(Shared {
            kind,
            values: kind.params.iter().map(|p| AtomicU64::new(p.default.to_bits())).collect(),
            numbers: AtomicU32::new(0),
            choices: AtomicU32::new(0),
            template: Mutex::new(kind.default),
            file: Mutex::new(None),
            file_revision: AtomicU32::new(0),
            worker: Mutex::new(None),
            rebuild: AtomicBool::new(false),
            bpm: AtomicU64::new(120f64.to_bits()),
            rate: AtomicU64::new(48_000f64.to_bits()),
            watch: Watch::default(),
            tuner: Mutex::default(),
        })
    }

    pub fn position(&self, id: u32) -> Option<usize> {
        self.kind.by_id.get(&id).copied()
    }

    pub fn get(&self, pos: usize) -> f64 {
        self.values.get(pos).map_or(0.0, |v| f64::from_bits(v.load(Ordering::Relaxed)))
    }

    /// A count that moves with every change to the values.
    pub fn changes(&self) -> u32 {
        self.numbers.load(Ordering::Acquire).wrapping_add(self.choices.load(Ordering::Acquire))
    }

    /// Set parameter `pos`, from any thread.
    pub fn set(&self, pos: usize, v: f64) {
        let Some(p) = self.kind.params.get(pos) else { return };
        let v = p.clamp(v);
        if self.values[pos].swap(v.to_bits(), Ordering::Relaxed) == v.to_bits() {
            return;
        }
        if p.is_choice() {
            self.choices.fetch_add(1, Ordering::Release);
            self.wake();
        } else {
            self.numbers.fetch_add(1, Ordering::Release);
        }
    }

    fn wake(&self) {
        if let Ok(w) = self.worker.try_lock()
            && let Some(t) = w.as_ref()
        {
            t.unpark();
        }
    }

    fn values(&self) -> Vec<f64> {
        (0..self.values.len()).map(|k| self.get(k)).collect()
    }

    /// The settings beyond the parameters, as the last state loaded had them.
    pub fn template(&self) -> Builtin {
        *self.template.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Change the settings beyond the parameters, from the editor. Not for the audio thread.
    pub fn set_template(&self, b: Builtin) {
        if b.kind() != self.kind.default.kind() {
            return;
        }
        *self.template.lock().unwrap_or_else(|e| e.into_inner()) = b;
        self.choices.fetch_add(1, Ordering::Release);
        self.wake();
    }

    /// The settings the parameters make. Not for the audio thread.
    pub fn settings(&self) -> Builtin {
        self.kind.with_values(&self.template(), &self.values())
    }

    /// Whether it listens to its sidechain input.
    pub fn external(&self) -> bool {
        self.position(EXTERNAL).is_some_and(|pos| self.get(pos) >= 0.5)
    }

    pub(crate) fn file(&self) -> Option<Arc<FileSource>> {
        self.file.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub(crate) fn set_file(&self, file: Option<Arc<FileSource>>) {
        *self.file.lock().unwrap_or_else(|e| e.into_inner()) = file;
        self.file_revision.fetch_add(1, Ordering::Release);
        self.choices.fetch_add(1, Ordering::Release);
        self.wake();
    }

    pub fn save(&self) -> String {
        serde_json::json!({ "version": 1, "settings": self.settings(), "external": self.external(), "file": self.file().map(|f| f.path.clone()) }).to_string()
    }

    pub fn load(&self, text: &str) -> bool {
        let Ok(state) = serde_json::from_str::<Value>(text) else { return false };
        let Ok(b) = serde_json::from_value::<Builtin>(state["settings"].clone()) else { return false };
        if b.kind() != self.kind.default.kind() {
            return false;
        }
        *self.template.lock().unwrap_or_else(|e| e.into_inner()) = b;
        for (slot, v) in self.values.iter().zip(self.kind.values_of(&b)) {
            slot.store(v.to_bits(), Ordering::Relaxed);
        }
        if matches!(b, Builtin::Cab(_) | Builtin::Amp(_)) {
            // Only file-backed effects need to reload their source. Rebuilding
            // unrelated effects here would disconnect an active tuner listener.
            let file = state["file"].as_str().map(Path::new).filter(|p| p.is_absolute())
                .map(|path| Arc::new(FileSource::read(&b, path)));
            *self.file.lock().unwrap_or_else(|e| e.into_inner()) = file;
            self.file_revision.fetch_add(1, Ordering::Release);
        }
        if let Some(pos) = self.position(EXTERNAL) {
            self.values[pos].store(f64::from(u8::from(state["external"] == true)).to_bits(), Ordering::Relaxed);
        }
        self.numbers.fetch_add(1, Ordering::Release);
        self.choices.fetch_add(1, Ordering::Release);
        self.wake();
        true
    }

    /// How many frames the effect delays its sound by at `rate`, as the parameters stand.
    pub fn latency(&self, rate: f64) -> u32 {
        self.build(&self.settings(), rate).latency() as u32
    }

    /// The effect for `b` at `rate`, playing its capture or impulse. Not for the audio thread.
    pub fn build(&self, b: &Builtin, rate: f64) -> Fx {
        let mut fx = Fx::new(b, rate as f32, f64::from_bits(self.bpm.load(Ordering::Relaxed)) as f32);
        if let Some(source) = self.file() {
            let id = self.file_revision.load(Ordering::Acquire) as u64;
            match &source.data {
                Ok(Audio::Model(m)) => fx.set_model(id, (**m).clone()),
                Ok(Audio::Impulse(ir, from)) => {
                    if *from == rate as u32 {
                        fx.set_impulse(id, [&ir[0], &ir[1]]);
                    } else if let Ok(out) = daw_assets::resample(ir, *from, rate as u32) {
                        fx.set_impulse(id, [&out[0], &out[1]]);
                    }
                }
                Err(_) => {}
            }
        }
        fx
    }
}

/// Decode once on the state-loading or editor thread. Keep the path even
/// when restoring a session with a missing file, so saving preserves it.
pub(crate) struct FileSource {
    pub path: PathBuf,
    pub data: Result<Audio, String>,
}

pub(crate) enum Audio {
    Model(Box<daw_dsp::nam::Model>),
    Impulse([Vec<f32>; 2], u32),
}

impl FileSource {
    pub fn read(b: &Builtin, path: &Path) -> Self {
        let data = match b {
            Builtin::Amp(_) => std::fs::read_to_string(path).map_err(|e| e.to_string())
                .and_then(|text| daw_dsp::nam::Model::parse(&text).map_err(|e| e.to_string()))
                .map(|model| Audio::Model(Box::new(model))),
            Builtin::Cab(_) => read_ir(path)
                .map(|(audio, rate)| Audio::Impulse(audio, rate)),
            _ => Err("This effect does not use a file".into()),
        };
        Self { path: path.to_owned(), data }
    }
}

fn read_ir(path: &Path) -> Result<([Vec<f32>; 2], u32), String> {
    let mut wav = hound::WavReader::open(path).map_err(|e| e.to_string())?;
    let spec = wav.spec();
    if !(1..=2).contains(&spec.channels) || !(1..=32).contains(&spec.bits_per_sample)
        || !(8_000..=768_000).contains(&spec.sample_rate) || wav.duration() == 0 {
        return Err("Choose a nonempty mono or stereo WAV impulse".into());
    }
    let count = wav.duration().min((daw_dsp::LONGEST_SECS * spec.sample_rate as f32) as u32) as usize;
    let mut samples = [Vec::with_capacity(count), Vec::with_capacity(count)];
    let scale = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f32;
    let mut next = || match spec.sample_format {
        hound::SampleFormat::Float => wav.samples::<f32>().next().and_then(Result::ok),
        hound::SampleFormat::Int => wav.samples::<i32>().next().and_then(Result::ok).map(|v| v as f32 * scale),
    }.filter(|v| v.is_finite()).ok_or("Invalid WAV samples");
    for _ in 0..count {
        let left = next()?;
        samples[0].push(left);
        samples[1].push(if spec.channels == 1 { left } else { next()? });
    }
    Ok((samples, spec.sample_rate))
}

/// Settings go by value, so the audio thread never frees a box for them.
#[allow(clippy::large_enum_variant)]
enum Update {
    Settings(Builtin),
    Rebuild(Box<Fx>),
}

/// An instance running: the effect, on the audio thread, and the thread that applies switches
/// and choices to it.
pub struct Runner {
    shared: Arc<Shared>,
    fx: Box<Fx>,
    base: Builtin,
    seen: u32,
    key: (u32, u32),
    updates: rtrb::Consumer<Update>,
    spent: rtrb::Producer<Box<Fx>>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    buf: Box<[f32]>,
    key_buf: Box<[f32]>,
    bpm: f64,
    latency: u32,
    taps: rtrb::Producer<f32>,
}

impl Runner {
    /// Start running at `rate`. Not for the audio thread.
    pub fn new(shared: Arc<Shared>, rate: f64) -> Runner {
        shared.rate.store(rate.to_bits(), Ordering::Relaxed);
        let base = shared.settings();
        let bpm = f64::from_bits(shared.bpm.load(Ordering::Relaxed));
        let fx = Box::new(shared.build(&base, rate));
        if let Some(tap) = fx.tuner() {
            *shared.tuner.lock().unwrap_or_else(|e| e.into_inner()) = Some(tap.clone());
        }
        let latency = fx.latency() as u32;
        let (mut send, updates) = rtrb::RingBuffer::new(8);
        let (spent, mut trash) = rtrb::RingBuffer::<Box<Fx>>::new(8);
        let stop = Arc::new(AtomicBool::new(false));
        let (s, halt) = (shared.clone(), stop.clone());
        let mut key = (std::mem::discriminant(&base), base.latency_key(), shared.file_revision.load(Ordering::Acquire));
        let mut seen = shared.choices.load(Ordering::Acquire);
        let worker = std::thread::Builder::new()
            .name("daw-plugin-settings".into())
            .spawn(move || {
                while !halt.load(Ordering::Relaxed) {
                    std::thread::park_timeout(Duration::from_millis(250));
                    while trash.pop().is_ok() {}
                    let now = s.choices.load(Ordering::Acquire);
                    if now == seen && !s.rebuild.swap(false, Ordering::AcqRel) {
                        continue;
                    }
                    seen = now;
                    let b = s.settings();
                    let k = (std::mem::discriminant(&b), b.latency_key(), s.file_revision.load(Ordering::Acquire));
                    let update = if k == key { Update::Settings(b) } else { Update::Rebuild(Box::new(s.build(&b, rate))) };
                    key = k;
                    let _ = send.push(update);
                }
            })
            .ok();
        if let Some(w) = &worker {
            *shared.worker.lock().unwrap_or_else(|e| e.into_inner()) = Some(w.thread().clone());
        }
        let seen = shared.numbers.load(Ordering::Acquire);
        let (taps, watched) = rtrb::RingBuffer::new(1 << 15);
        *shared.watch.taps.lock().unwrap_or_else(|e| e.into_inner()) = Some(watched);
        Runner { key: base.latency_key(), shared, fx, base, seen, updates, spent, stop, worker, buf: vec![0.0; BLOCK * 2].into_boxed_slice(), key_buf: vec![0.0; BLOCK * 2].into_boxed_slice(), bpm, latency, taps }
    }

    /// The frames its sound is delayed by now.
    pub fn latency(&self) -> u32 {
        self.latency
    }

    /// Run a block: `ins` and `outs` are each channel's samples, `key` the sidechain's, at
    /// tempo `bpm` when the host says. Answers whether its latency changed.
    pub fn process(&mut self, ins: &[&[f32]], outs: &mut [&mut [f32]], key: Option<&[&[f32]]>, bpm: Option<f64>) -> bool {
        let mut dirty = false;
        while let Ok(u) = self.updates.pop() {
            match u {
                Update::Settings(b) => self.base = b,
                Update::Rebuild(mut fx) => {
                    fx.adopt(&mut self.fx);
                    std::mem::swap(&mut fx, &mut self.fx);
                    let _ = self.spent.push(fx);
                    self.base = *self.fx.settings();
                    self.key = self.base.latency_key();
                }
            }
            dirty = true;
        }
        let numbers = self.shared.numbers.load(Ordering::Acquire);
        if numbers != self.seen || dirty {
            self.seen = numbers;
            let s = &self.shared;
            s.kind.set_numbers(&mut self.base, (0..s.values.len()).map(|k| s.get(k)));
            if self.base.latency_key() == self.key {
                self.fx.configure(&self.base);
            } else {
                s.rebuild.store(true, Ordering::Release);
                s.wake();
            }
        }
        if let Some(t) = bpm.filter(|&t| t > 0.0 && t != self.bpm) {
            self.bpm = t;
            self.shared.bpm.store(t.to_bits(), Ordering::Relaxed);
            self.fx.set_tempo(t as f32);
        }
        let frames = outs.iter().map(|o| o.len()).min().unwrap_or(0);
        let asked = self.shared.watch.asked.load(Ordering::Relaxed);
        let watching = asked & SHOWING != 0;
        let (pre, wants_key) = (asked & 1 != 0, asked & 4 != 0);
        let (mut loudest_in, mut loudest_out) = (0.0f32, [0.0f32; 2]);
        let mut at = 0;
        while at < frames {
            let n = (frames - at).min(BLOCK);
            let buf = &mut self.buf[..n * 2];
            for (f, d) in buf.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                let l = ins.first().map_or(0.0, |c| c.get(at + f).copied().unwrap_or(0.0));
                let r = ins.get(1).map_or(l, |c| c.get(at + f).copied().unwrap_or(l));
                *d = [l, r];
            }
            if watching {
                loudest_in = buf.iter().fold(loudest_in, |m, s| m.max(s.abs()));
                if pre {
                    daw_dsp::analysis::tap(&mut self.taps, daw_dsp::analysis::PRE, buf);
                }
            }
            match key.filter(|k| !k.is_empty() && self.shared.external()) {
                Some(k) => {
                    let kb = &mut self.key_buf[..n * 2];
                    for (f, d) in kb.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                        let l = k[0].get(at + f).copied().unwrap_or(0.0);
                        let r = k.get(1).map_or(l, |c| c.get(at + f).copied().unwrap_or(l));
                        *d = [l, r];
                    }
                    if watching && wants_key {
                        daw_dsp::analysis::tap(&mut self.taps, daw_dsp::analysis::KEY, kb);
                    }
                    self.fx.process_keyed(buf, kb);
                }
                None => self.fx.process(buf),
            }
            if watching {
                daw_dsp::analysis::tap(&mut self.taps, daw_dsp::analysis::POST, buf);
                for [l, r] in buf.as_chunks::<2>().0 {
                    loudest_out = [loudest_out[0].max(l.abs()), loudest_out[1].max(r.abs())];
                }
            }
            for (c, out) in outs.iter_mut().enumerate() {
                for (f, s) in out[at..at + n].iter_mut().enumerate() {
                    *s = buf[f * 2 + c.min(1)];
                }
            }
            at += n;
        }
        if watching {
            let w = &self.shared.watch;
            w.input.fetch_max(loudest_in.to_bits(), Ordering::Relaxed);
            for (o, v) in w.output.iter().zip(loudest_out) {
                o.fetch_max(v.to_bits(), Ordering::Relaxed);
            }
            let (changes, n) = self.fx.changes();
            for (c, v) in w.changes.iter().zip(changes) {
                c.store(v.to_bits(), Ordering::Relaxed);
            }
            w.count.store(n as u32, Ordering::Relaxed);
            w.heard.fetch_add(1, Ordering::Release);
        }
        let latency = self.fx.latency() as u32;
        std::mem::replace(&mut self.latency, latency) != latency
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        *self.shared.worker.lock().unwrap_or_else(|e| e.into_inner()) = None;
        if let Some(w) = self.worker.take() {
            w.thread().unpark();
            let _ = w.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_builtins_are_exported() {
        let mut ids = std::collections::HashSet::new();
        assert_eq!(kinds().len(), Builtin::KINDS.len());
        for (k, name) in kinds().iter().zip(Builtin::KINDS) {
            assert_eq!(k.default.kind(), name);
            assert!(ids.insert(&k.id), "duplicate plugin id {}", k.id);
        }
    }

    #[test]
    fn every_kind_has_its_numbers_switches_and_choices_with_ids_of_their_own() {
        for k in kinds() {
            assert_eq!(k.by_id.len(), k.params.len(), "{}: two parameters share an id", k.name);
            assert!(k.params.iter().filter(|p| matches!(p.what, What::Number { .. })).count() == k.default.params().len());
            assert_eq!(k.keyed, k.params.iter().any(|p| p.id == EXTERNAL));
            for p in &k.params {
                assert!(p.min <= p.default && p.default <= p.max, "{} {}: {} outside {}..{}", k.name, p.name, p.default, p.min, p.max);
            }
        }
        let limiter = kind_by_id("rs.daw.limiter").unwrap();
        let names: Vec<&str> = limiter.params.iter().map(|p| p.name.as_str()).collect();
        for want in ["Ceiling", "Style", "True peak", "Oversampling", "Dither"] {
            assert!(names.contains(&want), "{want} in {names:?}");
        }
        let comp = kind_by_id("rs.daw.compressor").unwrap();
        let placement = comp.params.iter().find(|p| p.name == "Placement").unwrap();
        assert_eq!((placement.steps(), placement.text(placement.default).as_str()), (6, "Stereo"), "documented and undocumented variants both count");
        let style = limiter.params.iter().find(|p| p.name == "Style").unwrap();
        assert_eq!((style.text(0.0).as_str(), style.steps()), ("Transparent", 7));
        let eq = kind_by_id("rs.daw.eq").unwrap();
        for want in ["Band 3", "Band 3 shape", "Band 24 placement"] {
            assert!(eq.params.iter().any(|p| p.name == want), "{want}");
        }
    }

    #[test]
    fn an_eq_band_comes_into_use_with_its_settings() {
        let k = kind_by_id("rs.daw.eq").unwrap();
        let s = Shared::new(k);
        let pos = |name: &str| k.params.iter().position(|p| p.name == name).unwrap();
        let Builtin::Eq(e) = s.settings() else { panic!() };
        assert!(!e.bands[2].used);
        s.set(pos("Band 3"), 1.0);
        s.set(pos("Band 3 Gain"), 6.0);
        let Builtin::Eq(e) = s.settings() else { panic!() };
        assert!(e.bands[2].used && (e.bands[2].gain_db - 6.0).abs() < 1e-6 && !e.bands[1].used);
        let again = Shared::new(k);
        assert!(again.load(&s.save()));
        assert_eq!(again.get(pos("Band 3")), 1.0);
    }

    #[test]
    fn values_round_trip_through_settings() {
        let k = kind_by_id("rs.daw.limiter").unwrap();
        let s = Shared::new(k);
        let pos = |name: &str| k.params.iter().position(|p| p.name == name).unwrap();
        s.set(pos("Style"), 3.0);
        s.set(pos("True peak"), 1.0);
        s.set(pos("Ceiling"), -1.0);
        let b = s.settings();
        let Builtin::Limiter(l) = b else { panic!() };
        assert!(l.true_peak && (l.ceiling_db + 1.0).abs() < 1e-6);
        let What::Choice { options, .. } = &k.params[pos("Style")].what else { panic!() };
        assert_eq!(serde_json::to_value(l.style).unwrap(), options[3]);
        let again = Shared::new(k);
        assert!(again.load(&s.save()));
        assert_eq!(again.values(), s.values());
    }

    #[test]
    fn a_new_instance_has_the_built_ins_defaults() {
        for k in kinds() {
            let s = Shared::new(k);
            assert_eq!(serde_json::to_value(s.settings()).unwrap(), serde_json::to_value(k.default).unwrap(), "{}", k.name);
        }
    }
}

