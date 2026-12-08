//! Neural Amp Modeler: loads the `.nam` files NAM Core v0.7 loads and plays them the same way.
//! A port of NAM Core (MIT, Steven Atkinson); every architecture it registers is here: WaveNet
//! (with slimming and a condition DSP), LSTM, Linear, ConvNet, SlimmableContainer and
//! Sequential. Blocks are kept channel-major so the inner loops run along frames.

mod about;
mod act;
mod conv;
mod convnet;
mod kernel;
mod linear;
mod lstm;
mod stft;
pub mod train;
mod wavenet;

pub use about::{About, KnobAbout, has_cab, reading_text};
use serde_json::Value;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamError(String);

impl NamError {
    fn new(msg: impl Into<String>) -> NamError {
        NamError(msg.into())
    }
}

impl fmt::Display for NamError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NamError {}

/// What the file says about the capture.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Metadata {
    /// Output loudness in dB for NAM's standard input.
    pub loudness: Option<f32>,
    /// The gain the trainer measured.
    pub gain: Option<f32>,
    /// dBu RMS that 0 dBFS (a 1 kHz sine's peak) stands for at the input and output.
    pub input_level_dbu: Option<f32>,
    pub output_level_dbu: Option<f32>,
    pub name: Option<String>,
    pub modeled_by: Option<String>,
    pub gear_type: Option<String>,
    pub gear_make: Option<String>,
    pub gear_model: Option<String>,
    pub tone_type: Option<String>,
    /// What each input after the audio stands for, in order.
    pub knobs: Vec<Knob>,
}

/// A conditioned model's extra input: the knob it was trained on, the values it saw, and
/// where it starts. `unit` and `display` say what the gear's knob read, which NAM's files
/// don't name: the unit, and the reading at points along the knob's turn as (0 to 1 across
/// `min` to `max`, reading), between which it reads in a straight line. With no points it
/// reads its own value.
#[derive(Debug, Clone, PartialEq)]
pub struct Knob {
    pub name: String,
    pub min: f32,
    pub max: f32,
    pub default: Option<f32>,
    pub unit: Option<String>,
    pub display: Vec<(f32, f32)>,
}

impl Knob {
    pub fn new(name: impl Into<String>, min: f32, max: f32) -> Knob {
        Knob { name: name.into(), min, max, default: None, unit: None, display: Vec::new() }
    }

    /// What the gear's knob read at `t`, 0 to 1 across the knob's turn.
    pub fn reading(&self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        let d = &self.display;
        match d.len() {
            0 => self.min + (self.max - self.min) * t,
            1 => d[0].1,
            _ => {
                let i = d.partition_point(|p| p.0 <= t).clamp(1, d.len() - 1);
                let ((x0, y0), (x1, y1)) = (d[i - 1], d[i]);
                if (x1 - x0).abs() < 1e-9 { y1 } else { y0 + (y1 - y0) * (t - x0) / (x1 - x0) }
            }
        }
    }

    /// Where it starts, from 0 to 1 across its range.
    pub fn start(&self) -> f32 {
        match self.default {
            Some(d) if (self.max - self.min).abs() > 1e-9 => ((d - self.min) / (self.max - self.min)).clamp(0.0, 1.0),
            _ => 0.5,
        }
    }
}

impl Metadata {
    /// The fields of a file's `metadata` object.
    pub fn parse(v: Option<&Value>) -> Metadata {
        let num = |k: &str| v.and_then(|v| v.get(k)).and_then(Value::as_f64).map(|v| v as f32);
        let text = |k: &str| v.and_then(|v| v.get(k)).and_then(Value::as_str).map(str::to_owned);
        Metadata {
            loudness: num("loudness"),
            gain: num("gain"),
            input_level_dbu: num("input_level_dbu"),
            output_level_dbu: num("output_level_dbu"),
            name: text("name"),
            modeled_by: text("modeled_by"),
            gear_type: text("gear_type"),
            gear_make: text("gear_make"),
            gear_model: text("gear_model"),
            tone_type: text("tone_type"),
            knobs: v.and_then(|v| v.get("knobs")).and_then(Value::as_array).map_or_else(Vec::new, |k| {
                k.iter()
                    .map(|k| {
                        let num = |key: &str, default: f32| k.get(key).and_then(Value::as_f64).map_or(default, |v| v as f32);
                        let display = k.get("display").and_then(Value::as_array).map_or_else(Vec::new, |d| {
                            d.iter().filter_map(|p| Some((p.get(0)?.as_f64()? as f32, p.get(1)?.as_f64()? as f32))).collect()
                        });
                        Knob { name: k.get("name").and_then(Value::as_str).unwrap_or_default().to_owned(), min: num("min", 0.0), max: num("max", 1.0), default: k.get("default").and_then(Value::as_f64).map(|v| v as f32), unit: k.get("unit").and_then(Value::as_str).map(str::to_owned), display }
                    })
                    .collect()
            }),
        }
    }

    /// Put these fields into a file's `metadata`, keeping the keys this doesn't know.
    pub fn write(&self, m: &mut serde_json::Map<String, Value>) {
        let texts = [("name", &self.name), ("modeled_by", &self.modeled_by), ("gear_type", &self.gear_type), ("gear_make", &self.gear_make), ("gear_model", &self.gear_model), ("tone_type", &self.tone_type)];
        for (k, v) in texts {
            match v {
                Some(v) => m.insert(k.into(), v.as_str().into()),
                None => m.remove(k),
            };
        }
        for (k, v) in [("loudness", self.loudness), ("gain", self.gain), ("input_level_dbu", self.input_level_dbu), ("output_level_dbu", self.output_level_dbu)] {
            match v {
                Some(v) => m.insert(k.into(), v.into()),
                None => m.remove(k),
            };
        }
        if self.knobs.is_empty() {
            m.remove("knobs");
        } else {
            let knob = |k: &Knob| {
                let mut v = serde_json::json!({"name": k.name, "min": k.min, "max": k.max});
                if let Some(d) = k.default {
                    v["default"] = d.into();
                }
                if let Some(u) = &k.unit {
                    v["unit"] = u.as_str().into();
                }
                if !k.display.is_empty() {
                    v["display"] = k.display.iter().map(|&(t, r)| serde_json::json!([t, r])).collect();
                }
                v
            };
            m.insert("knobs".into(), self.knobs.iter().map(knob).collect());
        }
    }
}

/// A model file's text with its metadata changed by `f`, everything else as it was.
pub fn rewrite_metadata(json: &str, f: impl FnOnce(&mut Metadata)) -> Result<String, NamError> {
    let mut v: Value = serde_json::from_str(json).map_err(|e| NamError(e.to_string()))?;
    let root = v.as_object_mut().ok_or_else(|| NamError("not a model file".into()))?;
    let mut meta = Metadata::parse(root.get("metadata"));
    f(&mut meta);
    let m = root.entry("metadata").or_insert_with(|| Value::Object(Default::default()));
    if !m.is_object() {
        *m = Value::Object(Default::default());
    }
    if let Some(m) = m.as_object_mut() {
        meta.write(m);
    }
    serde_json::to_string(&v).map_err(|e| NamError(e.to_string()))
}

/// A loaded model. Parse it and `prepare` it off the audio thread; `process`, `reset` and
/// `set_slim` never allocate.
#[derive(Clone)]
pub struct Model {
    dsp: Dsp,
    rate: f64,
    meta: Metadata,
    m: usize,
    xin: Box<[f32]>,
    zin: Box<[f32]>,
    yout: Box<[f32]>,
}

impl Model {
    pub fn parse(json: &str) -> Result<Model, NamError> {
        let v: Value = serde_json::from_str(json).map_err(|e| NamError::new(format!("not a .nam file: {e}")))?;
        if !v.is_object() {
            return Err(NamError::new("a .nam file is a JSON object"));
        }
        let (dsp, rate) = build(&v)?;
        Ok(Model { dsp, rate, meta: Metadata::parse(v.get("metadata")), m: 0, xin: Box::default(), zin: Box::default(), yout: Box::default() })
    }

    /// The rate the model was trained at, when the file says.
    pub fn sample_rate(&self) -> Option<f64> {
        (self.rate > 0.0).then_some(self.rate)
    }

    /// Audio is input 0; any more are the knob values a conditioned model takes.
    pub fn inputs(&self) -> usize {
        self.dsp.inputs()
    }

    pub fn outputs(&self) -> usize {
        self.dsp.outputs()
    }

    pub fn metadata(&self) -> &Metadata {
        &self.meta
    }

    pub fn loudness(&self) -> Option<f32> {
        self.meta.loudness
    }

    pub fn gain(&self) -> Option<f32> {
        self.meta.gain
    }

    /// Whether `set_slim` does anything.
    pub fn slimmable(&self) -> bool {
        matches!(self.dsp, Dsp::Slim(_) | Dsp::Container(_))
    }

    /// NAM models are causal, so this is always zero.
    pub fn latency(&self) -> usize {
        0
    }

    /// Size every buffer for blocks of up to `max_block` frames, then `reset`.
    pub fn prepare(&mut self, max_block: usize) {
        let m = max_block.max(1);
        self.m = m;
        self.dsp.prepare(m);
        self.xin = vec![0.0; self.inputs() * m].into();
        self.zin = vec![0.0; self.inputs() * m].into();
        self.yout = vec![0.0; self.outputs() * m].into();
        self.reset();
    }

    /// Forget all state, then prewarm on silence the way NAM's `Reset` does.
    pub fn reset(&mut self) {
        if self.m > 0 {
            self.dsp.reset(self.m, &self.zin, &mut self.yout);
        }
    }

    /// Pick a slimmable model's size, from 0 (smallest) to 1 (full). A change resets the size
    /// it switches to.
    pub fn set_slim(&mut self, value: f32) {
        let ratio = value as f64;
        let changed = match &mut self.dsp {
            Dsp::Container(c) => c.index_for(ratio).map(|i| c.active = i).is_some(),
            Dsp::Slim(s) => s.index_for(ratio).map(|i| s.active = i).is_some(),
            _ => false,
        };
        if changed {
            self.reset();
        }
    }

    /// Run a block. `inputs[c]` is input `c`'s frames (missing inputs are silent) and `out`
    /// receives output 0. Any length works; it runs in pieces of at most `max_block`.
    pub fn process(&mut self, inputs: &[&[f32]], out: &mut [f32]) {
        let m = self.m;
        if m == 0 {
            out.fill(0.0);
            return;
        }
        let mut start = 0;
        while start < out.len() {
            let n = (out.len() - start).min(m);
            for (c, row) in self.xin.chunks_exact_mut(m).enumerate() {
                match inputs.get(c).and_then(|i| i.get(start..start + n)) {
                    Some(src) => row[..n].copy_from_slice(src),
                    None => row[..n].fill(0.0),
                }
            }
            let dst = &mut out[start..start + n];
            if self.dsp.outputs() == 1 {
                self.dsp.process(&self.xin, m, dst, m, n);
            } else {
                self.dsp.process(&self.xin, m, &mut self.yout, m, n);
                dst.copy_from_slice(&self.yout[..n]);
            }
            start += n;
        }
    }
}

#[derive(Clone)]
pub(crate) struct Weights<'a>(&'a [f32]);

impl<'a> Weights<'a> {
    fn new(w: &'a [f32]) -> Weights<'a> {
        Weights(w)
    }

    fn take(&mut self, n: usize) -> Result<&'a [f32], NamError> {
        if n > self.0.len() {
            return Err(NamError::new("the model expects more weights than the file has"));
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }

    fn finish(&self) -> Result<(), NamError> {
        match self.0.len() {
            0 => Ok(()),
            n => Err(NamError::new(format!("the file has {n} more weights than the model uses"))),
        }
    }
}

fn req<'a>(v: &'a Value, key: &str) -> Result<&'a Value, NamError> {
    v.get(key).ok_or_else(|| NamError::new(format!("missing '{key}'")))
}

fn opt_int(v: &Value, key: &str) -> Result<Option<usize>, NamError> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(x) => x.as_u64().map(|x| Some(x as usize)).ok_or_else(|| NamError::new(format!("'{key}' must be a non-negative integer"))),
    }
}

fn int(v: &Value, key: &str) -> Result<usize, NamError> {
    opt_int(v, key)?.ok_or_else(|| NamError::new(format!("missing '{key}'")))
}

fn check_version(v: &str) -> Result<(), NamError> {
    let parts: Vec<&str> = v.split('.').collect();
    let nums: Option<Vec<u64>> = (parts.len() == 3).then(|| parts.iter().map(|p| if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) { p.parse().ok() } else { None }).collect()).flatten();
    match nums.as_deref() {
        Some(&[major, minor, _]) if major == 0 && (5..=7).contains(&minor) => Ok(()),
        _ => Err(NamError::new(format!("unsupported model version {v}"))),
    }
}

/// Build a whole model object (version, architecture, config, weights), returning it with the
/// sample rate it expects, or -1 when unknown.
fn build(j: &Value) -> Result<(Dsp, f64), NamError> {
    check_version(req(j, "version")?.as_str().ok_or_else(|| NamError::new("version must be a string"))?)?;
    let arch = req(j, "architecture")?.as_str().ok_or_else(|| NamError::new("architecture must be a string"))?;
    let c = req(j, "config")?;
    let weights: Vec<f32> = req(j, "weights")?.as_array().ok_or_else(|| NamError::new("weights must be an array"))?.iter().map(|w| w.as_f64().map(|w| w as f32).ok_or_else(|| NamError::new("weights must be numbers"))).collect::<Result<_, _>>()?;
    let rate = j.get("sample_rate").and_then(Value::as_f64).unwrap_or(-1.0);
    let ins = || opt_int(c, "in_channels").map(|v| v.unwrap_or(1));
    let outs = || opt_int(c, "out_channels").map(|v| v.unwrap_or(1));
    let dsp = match arch {
        "WaveNet" => wavenet::build_wavenet(c, &weights, rate)?,
        "LSTM" => Dsp::Lstm(Box::new(lstm::Lstm::new(ins()?, outs()?, int(c, "num_layers")?, int(c, "input_size")?, int(c, "hidden_size")?, &weights, rate)?)),
        "Linear" => {
            if let Some(i) = c.get("implementation").and_then(Value::as_str)
                && !["auto", "direct", "legacy", "old", "fft", "partitioned_fft", "partitioned-fft"].contains(&i.to_ascii_lowercase().as_str())
            {
                return Err(NamError::new(format!("unsupported Linear implementation: {i}")));
            }
            Dsp::Linear(Box::new(linear::Linear::new(ins()?, outs()?, int(c, "receptive_field")?, req(c, "bias")?.as_bool().unwrap_or(false), &weights)?))
        }
        "ConvNet" => {
            let dilations: Vec<usize> = req(c, "dilations")?.as_array().ok_or_else(|| NamError::new("dilations must be an array"))?.iter().map(|d| d.as_u64().map(|d| d as usize).ok_or_else(|| NamError::new("dilations must be integers"))).collect::<Result<_, _>>()?;
            let act = act::Act::parse(req(c, "activation")?)?;
            Dsp::ConvNet(Box::new(convnet::ConvNet::new(ins()?, outs()?, int(c, "channels")?, &dilations, req(c, "batchnorm")?.as_bool().unwrap_or(false), &act, opt_int(c, "groups")?.unwrap_or(1), &weights)?))
        }
        "SlimmableContainer" => Dsp::Container(Box::new(Container::new(c, rate)?)),
        "Sequential" => {
            if !weights.is_empty() {
                return Err(NamError::new("Sequential: weights belong to the child models"));
            }
            let (seq, r) = Sequential::new(c, rate)?;
            return Ok((Dsp::Sequential(Box::new(seq)), r));
        }
        _ => return Err(NamError::new(format!("unknown architecture: {arch}"))),
    };
    Ok((dsp, rate))
}

/// Submodels for ranges of the slim value; the first whose `max_value` is above it plays.
#[derive(Clone)]
pub(crate) struct Container {
    models: Vec<(f64, Dsp)>,
    active: usize,
}

impl Container {
    fn new(c: &Value, rate: f64) -> Result<Container, NamError> {
        let subs = req(c, "submodels")?.as_array().filter(|s| !s.is_empty()).ok_or_else(|| NamError::new("SlimmableContainer: 'submodels' must be a non-empty array"))?;
        let mut models = Vec::with_capacity(subs.len());
        for s in subs {
            let max = req(s, "max_value")?.as_f64().ok_or_else(|| NamError::new("max_value must be a number"))?;
            let (dsp, r) = build(req(s, "model")?)?;
            if r != rate && r != -1.0 && rate != -1.0 {
                return Err(NamError::new(format!("SlimmableContainer: submodel sample rate mismatch (expected {rate}, got {r})")));
            }
            models.push((max, dsp));
        }
        if models.windows(2).any(|w| w[1].0 <= w[0].0) || models.last().is_some_and(|m| m.0 < 1.0) {
            return Err(NamError::new("SlimmableContainer: max_values must rise to at least 1"));
        }
        if models.iter().any(|m| m.1.inputs() != models[0].1.inputs() || m.1.outputs() != models[0].1.outputs()) {
            return Err(NamError::new("SlimmableContainer: submodels must share channel counts"));
        }
        Ok(Container { active: models.len() - 1, models })
    }

    fn index_for(&self, ratio: f64) -> Option<usize> {
        let i = self.models.iter().position(|m| ratio < m.0).unwrap_or(self.models.len() - 1);
        (i != self.active).then_some(i)
    }
}

/// Models run one into the next.
#[derive(Clone)]
pub(crate) struct Sequential {
    models: Vec<Dsp>,
    stages: Vec<Box<[f32]>>,
    m: usize,
}

impl Sequential {
    fn new(c: &Value, rate: f64) -> Result<(Sequential, f64), NamError> {
        let list = req(c, "models")?.as_array().filter(|s| !s.is_empty()).ok_or_else(|| NamError::new("Sequential: 'models' must be a non-empty array"))?;
        let mut models = Vec::with_capacity(list.len());
        let mut resolved = rate;
        for j in list {
            if ["version", "architecture", "config", "weights"].iter().any(|k| j.get(k).is_none()) {
                return Err(NamError::new("Sequential: each child must be a complete NAM model"));
            }
            let (dsp, r) = build(j)?;
            if r != -1.0 {
                if resolved == -1.0 {
                    resolved = r;
                } else if r != resolved {
                    return Err(NamError::new(format!("Sequential: submodel sample rate mismatch (expected {resolved}, got {r})")));
                }
            }
            if let Some(prev) = models.last().map(Dsp::outputs)
                && prev != dsp.inputs()
            {
                return Err(NamError::new("Sequential: a child's inputs don't match the previous child's outputs"));
            }
            models.push(dsp);
        }
        Ok((Sequential { models, stages: Vec::new(), m: 0 }, resolved))
    }
}

#[derive(Clone)]
pub(crate) enum Dsp {
    WaveNet(Box<wavenet::WaveNet>),
    Slim(Box<wavenet::Slim>),
    Lstm(Box<lstm::Lstm>),
    Linear(Box<linear::Linear>),
    ConvNet(Box<convnet::ConvNet>),
    Container(Box<Container>),
    Sequential(Box<Sequential>),
}

impl Dsp {
    fn inputs(&self) -> usize {
        match self {
            Dsp::WaveNet(w) => w.inputs(),
            Dsp::Slim(s) => s.inputs(),
            Dsp::Lstm(l) => l.inputs,
            Dsp::Linear(l) => l.inputs,
            Dsp::ConvNet(c) => c.inputs,
            Dsp::Container(c) => c.models[c.active].1.inputs(),
            Dsp::Sequential(s) => s.models[0].inputs(),
        }
    }

    fn outputs(&self) -> usize {
        match self {
            Dsp::WaveNet(w) => w.outputs(),
            Dsp::Slim(s) => s.outputs(),
            Dsp::Lstm(l) => l.outputs,
            Dsp::Linear(l) => l.outputs,
            Dsp::ConvNet(c) => c.outputs,
            Dsp::Container(c) => c.models[c.active].1.outputs(),
            Dsp::Sequential(s) => s.models.last().expect("checked in new").outputs(),
        }
    }

    /// How many samples of silence NAM's prewarm runs through this model.
    fn prewarm_samples(&self) -> usize {
        match self {
            Dsp::WaveNet(w) => w.prewarm_samples(),
            Dsp::Slim(_) => 0,
            Dsp::Lstm(l) => l.prewarm_samples(),
            Dsp::Linear(l) => l.prewarm_samples(),
            Dsp::ConvNet(c) => c.prewarm_samples(),
            Dsp::Container(c) => c.models[c.active].1.prewarm_samples(),
            Dsp::Sequential(s) => s.models.iter().map(Dsp::prewarm_samples).sum(),
        }
    }

    fn prepare(&mut self, m: usize) {
        match self {
            Dsp::WaveNet(w) => w.prepare(m),
            Dsp::Slim(s) => s.nets().for_each(|w| w.prepare(m)),
            Dsp::Lstm(_) => {}
            Dsp::Linear(l) => l.prepare(m),
            Dsp::ConvNet(c) => c.prepare(m),
            Dsp::Container(c) => c.models.iter_mut().for_each(|s| s.1.prepare(m)),
            Dsp::Sequential(s) => {
                s.m = m;
                s.models.iter_mut().for_each(|c| c.prepare(m));
                s.stages = s.models[..s.models.len() - 1].iter().map(|c| vec![0.0; c.outputs() * m].into()).collect();
            }
        }
    }

    fn clear(&mut self) {
        match self {
            Dsp::WaveNet(w) => w.clear(),
            Dsp::Slim(s) => s.net().clear(),
            Dsp::Lstm(l) => l.clear(),
            Dsp::Linear(l) => l.clear(),
            Dsp::ConvNet(c) => c.clear(),
            Dsp::Container(c) => c.models[c.active].1.clear(),
            Dsp::Sequential(s) => s.models.iter_mut().for_each(Dsp::clear),
        }
    }

    /// NAM's `Reset`: clear, then run silence through for `prewarm_samples`, `m` at a time.
    /// `zin` is silent input and `zout` takes the output, both `m` frames per channel.
    fn reset(&mut self, m: usize, zin: &[f32], zout: &mut [f32]) {
        match self {
            Dsp::Linear(l) => l.clear(),
            Dsp::Container(c) => c.models[c.active].1.reset(m, zin, zout),
            Dsp::Slim(s) => {
                let net = s.net();
                net.clear();
                let samples = net.prewarm_samples();
                let mut done = 0;
                while done < samples {
                    net.process(zin, m, zout, m, m);
                    done += m;
                }
            }
            _ => {
                self.clear();
                let samples = self.prewarm_samples();
                let mut done = 0;
                while done < samples {
                    self.process(zin, m, zout, m, m);
                    done += m;
                }
            }
        }
    }

    /// Run `n` frames of `x` (rows `xs` apart) into `y` (rows `ys` apart).
    fn process(&mut self, x: &[f32], xs: usize, y: &mut [f32], ys: usize, n: usize) {
        match self {
            Dsp::WaveNet(w) => w.process(x, xs, y, ys, n),
            Dsp::Slim(s) => s.net().process(x, xs, y, ys, n),
            Dsp::Lstm(l) => l.process(x, xs, y, ys, n),
            Dsp::Linear(l) => l.process(x, xs, y, ys, n),
            Dsp::ConvNet(c) => c.process(x, xs, y, ys, n),
            Dsp::Container(c) => c.models[c.active].1.process(x, xs, y, ys, n),
            Dsp::Sequential(s) => {
                let last = s.models.len() - 1;
                for i in 0..=last {
                    let (done, rest) = s.stages.split_at_mut(i.min(last));
                    let (src, ss): (&[f32], usize) = match done.last() {
                        Some(prev) => (prev, s.m),
                        None => (x, xs),
                    };
                    if i == last {
                        s.models[i].process(src, ss, y, ys, n);
                    } else {
                        s.models[i].process(src, ss, &mut rest[0], s.m, n);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_knob_keeps_its_unit_and_readings_and_reads_between_them() {
        let knob = Knob { unit: Some("Hz".into()), display: vec![(0.0, 100.0), (0.5, 1000.0), (1.0, 10_000.0)], ..Knob::new("Tone", 0.0, 1.0) };
        assert_eq!(knob.reading(0.25), 550.0);
        assert_eq!(knob.reading(1.0), 10_000.0);
        assert_eq!(Knob::new("Gain", 0.0, 10.0).reading(0.3), 3.0, "with no readings it reads its own value");
        let meta = Metadata { knobs: vec![knob.clone()], ..Default::default() };
        let mut m = serde_json::Map::new();
        meta.write(&mut m);
        assert_eq!(Metadata::parse(Some(&Value::Object(m))).knobs, [knob]);
    }
}
