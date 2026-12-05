use super::act::Act;
use super::conv::{Conv, Film};
use super::{Dsp, NamError, Weights, build, int, opt_int, req};
use serde_json::Value;

#[derive(Clone)]
enum Gate {
    None,
    Gated(Act),
    Blended(Act),
}

#[derive(Clone, Copy, Default)]
struct FilmP {
    active: bool,
    shift: bool,
    groups: usize,
}

const LAYER1X1_POST: usize = 6;
const HEAD1X1_POST: usize = 7;
const FILMS: [&str; 8] = ["conv_pre_film", "conv_post_film", "input_mixin_pre_film", "input_mixin_post_film", "activation_pre_film", "activation_post_film", "layer1x1_post_film", "head1x1_post_film"];

/// One layer array's configuration.
#[derive(Clone)]
struct ArrayP {
    input_size: usize,
    condition_size: usize,
    head_size: usize,
    head_kernel: usize,
    head_dilation: usize,
    head_bias: bool,
    channels: usize,
    bottleneck: usize,
    kernel_sizes: Vec<usize>,
    dilations: Vec<usize>,
    acts: Vec<Act>,
    gates: Vec<Gate>,
    groups_input: usize,
    groups_mixin: usize,
    layer1x1: Option<usize>,
    head1x1: Option<(usize, usize)>,
    films: [FilmP; 8],
    slim: Option<Vec<usize>>,
}

impl ArrayP {
    fn head_inputs(&self) -> usize {
        self.head1x1.map_or(self.bottleneck, |(out, _)| out)
    }
}

#[derive(Clone)]
struct HeadP {
    channels: usize,
    out_channels: usize,
    kernel_sizes: Vec<usize>,
    act: Act,
}

const SLICE: &str = "slice_channels_uniform";

fn parse_array(lc: &Value, i: usize) -> Result<ArrayP, NamError> {
    let err = |what: String| NamError::new(format!("layer array {i}: {what}"));
    let channels = int(lc, "channels")?;
    let bottleneck = opt_int(lc, "bottleneck")?.unwrap_or(channels);
    let layer1x1 = match lc.get("layer1x1") {
        Some(l) => {
            let groups = int(l, "groups")?;
            req(l, "active")?.as_bool().unwrap_or(false).then_some(groups)
        }
        None => Some(1),
    };
    let (head_size, head_kernel, head_dilation, head_bias) = match lc.get("head").filter(|h| !h.is_null()) {
        Some(h) if !h.is_object() => return Err(err("'head' must be an object".into())),
        Some(h) => (int(h, "out_channels")?, int(h, "kernel_size")?, opt_int(h, "head_dilation")?.unwrap_or(1), req(h, "bias")?.as_bool().unwrap_or(false)),
        None if lc.get("head_size").is_some() => (int(lc, "head_size")?, 1, 1, req(lc, "head_bias")?.as_bool().unwrap_or(false)),
        None => return Err(err("expected a 'head' object or 'head_size' and 'head_bias'".into())),
    };
    if head_kernel < 1 {
        return Err(err("head kernel_size must be at least 1".into()));
    }
    let dilations: Vec<usize> = req(lc, "dilations")?.as_array().ok_or_else(|| err("dilations must be an array".into()))?.iter().map(as_usize).collect::<Result<_, _>>()?;
    let layers = dilations.len();
    let kernel_sizes: Vec<usize> = match (lc.get("kernel_size"), lc.get("kernel_sizes")) {
        (Some(_), Some(_)) => return Err(err("only one of kernel_size and kernel_sizes may be given".into())),
        (None, Some(ks)) => ks.as_array().ok_or_else(|| err("kernel_sizes must be an array".into()))?.iter().map(as_usize).collect::<Result<_, _>>()?,
        (Some(k), None) => vec![as_usize(k)?; layers],
        (None, None) => return Err(err("either kernel_size or kernel_sizes must be given".into())),
    };
    let per_layer = |v: &Value| -> Result<Vec<Act>, NamError> {
        match v.as_array() {
            Some(a) => a.iter().map(Act::parse).collect(),
            None => Ok(vec![Act::parse(v)?; layers]),
        }
    };
    let acts = per_layer(req(lc, "activation")?)?;
    let secondary = lc.get("secondary_activation");
    let gate = |mode: &str, idx: Option<usize>| -> Result<Gate, NamError> {
        let second = || -> Result<Act, NamError> {
            match (secondary, idx) {
                (None, _) => Ok(Act::Sigmoid),
                (Some(s), Some(idx)) if s.is_array() => Act::parse(s.get(idx).ok_or_else(|| err(format!("secondary_activation needs at least {} entries", idx + 1)))?),
                (Some(s), _) => Act::parse(s),
            }
        };
        match mode {
            "none" => Ok(Gate::None),
            "gated" => Ok(Gate::Gated(second()?)),
            "blended" => Ok(Gate::Blended(second()?)),
            _ => Err(err(format!("invalid gating_mode: {mode}"))),
        }
    };
    let gates: Vec<Gate> = match (lc.get("gating_mode"), lc.get("gated")) {
        (Some(Value::Array(modes)), _) => {
            let gates = modes.iter().enumerate().map(|(k, m)| gate(m.as_str().unwrap_or_default(), Some(k))).collect::<Result<Vec<_>, _>>()?;
            if let Some(Value::Array(s)) = secondary
                && s.len() != layers
            {
                return Err(err("secondary_activation must have one entry per layer".into()));
            }
            gates
        }
        (Some(mode), _) => vec![gate(mode.as_str().unwrap_or_default(), None)?; layers],
        (None, Some(g)) if g.as_bool().unwrap_or(false) => vec![Gate::Gated(Act::Sigmoid); layers],
        _ => vec![Gate::None; layers],
    };
    if kernel_sizes.is_empty() || kernel_sizes.len() != layers || acts.len() != layers || gates.len() != layers {
        return Err(err("kernel sizes, activations and gating modes need one entry per dilation".into()));
    }
    let head1x1 = match lc.get("head1x1") {
        Some(h) => req(h, "active")?.as_bool().unwrap_or(false).then(|| Ok::<_, NamError>((int(h, "out_channels")?, int(h, "groups")?))).transpose()?,
        None => None,
    };
    let mut films = [FilmP::default(); 8];
    for (f, key) in films.iter_mut().zip(FILMS) {
        if let Some(v) = lc.get(key).filter(|v| **v != Value::Bool(false)) {
            let flag = |k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(true);
            *f = FilmP { active: flag("active"), shift: flag("shift"), groups: opt_int(v, "groups")?.unwrap_or(1) };
        }
    }
    if films[LAYER1X1_POST].active && layer1x1.is_none() {
        return Err(err("layer1x1_post_film needs layer1x1".into()));
    }
    if films[HEAD1X1_POST].active && head1x1.is_none() {
        return Err(err("head1x1_post_film needs head1x1".into()));
    }
    if layer1x1.is_none() && bottleneck != channels {
        return Err(err("without layer1x1 the bottleneck must equal the channels".into()));
    }
    let slim = match lc.get("slimmable").filter(|s| s.is_object()) {
        Some(s) => match s.get("method").and_then(Value::as_str).unwrap_or_default() {
            SLICE => Some(match s.get("kwargs").and_then(|k| k.get("allowed_channels")) {
                Some(a) => a.as_array().ok_or_else(|| err("allowed_channels must be an array".into()))?.iter().map(as_usize).collect::<Result<_, _>>()?,
                None => (1..=channels).collect(),
            }),
            "" => None,
            m => return Err(err(format!("unsupported slimmable method '{m}'"))),
        },
        None => None,
    };
    Ok(ArrayP {
        input_size: int(lc, "input_size")?,
        condition_size: int(lc, "condition_size")?,
        head_size,
        head_kernel,
        head_dilation,
        head_bias,
        channels,
        bottleneck,
        kernel_sizes,
        dilations,
        acts,
        gates,
        groups_input: opt_int(lc, "groups_input")?.unwrap_or(1),
        groups_mixin: opt_int(lc, "groups_input_mixin")?.unwrap_or(1),
        layer1x1,
        head1x1,
        films,
        slim,
    })
}

fn as_usize(v: &Value) -> Result<usize, NamError> {
    v.as_u64().map(|v| v as usize).ok_or_else(|| NamError::new("expected a non-negative integer"))
}

#[derive(Clone)]
struct Layer {
    conv: Conv,
    mixin: Conv,
    layer1x1: Option<Conv>,
    head1x1: Option<Conv>,
    films: [Option<Film>; 8],
    act: Act,
    gate: Gate,
    bottleneck: usize,
    z: Box<[f32]>,
    next: Box<[f32]>,
    tmp: Box<[f32]>,
    m: usize,
}

impl Layer {
    fn new(p: &ArrayP, l: usize) -> Result<Layer, NamError> {
        let (c, b, cond) = (p.channels, p.bottleneck, p.condition_size);
        let gate = p.gates[l].clone();
        let zc = if matches!(gate, Gate::None) { b } else { 2 * b };
        let dims = [c, zc, cond, zc, zc, b, c, p.head1x1.map_or(0, |h| h.0)];
        let mut films: [Option<Film>; 8] = Default::default();
        for ((slot, f), dim) in films.iter_mut().zip(p.films).zip(dims) {
            if f.active {
                *slot = Some(Film::new(cond, dim, f.shift, f.groups)?);
            }
        }
        Ok(Layer {
            conv: Conv::new(c, zc, p.kernel_sizes[l], p.dilations[l], p.groups_input, true)?,
            mixin: Conv::new(cond, zc, 1, 1, p.groups_mixin, false)?,
            layer1x1: p.layer1x1.map(|g| Conv::new(b, c, 1, 1, g, true)).transpose()?,
            head1x1: p.head1x1.map(|(out, g)| Conv::new(b, out, 1, 1, g, true)).transpose()?,
            films,
            act: p.acts[l].clone(),
            gate,
            bottleneck: b,
            z: Box::default(),
            next: Box::default(),
            tmp: Box::default(),
            m: 0,
        })
    }

    fn load(&mut self, w: &mut Weights) -> Result<(), NamError> {
        self.conv.load(w)?;
        self.mixin.load(w)?;
        for c in self.layer1x1.iter_mut().chain(self.head1x1.iter_mut()) {
            c.load(w)?;
        }
        for f in self.films.iter_mut().flatten() {
            f.load(w)?;
        }
        Ok(())
    }

    fn prepare(&mut self, m: usize) {
        self.m = m;
        for c in [&mut self.conv, &mut self.mixin].into_iter().chain(self.layer1x1.iter_mut()).chain(self.head1x1.iter_mut()) {
            c.prepare(m);
        }
        for f in self.films.iter_mut().flatten() {
            f.prepare(m);
        }
        self.z = vec![0.0; self.conv.rows * m].into();
        self.next = vec![0.0; self.conv.cols * m].into();
        self.tmp = vec![0.0; m].into();
    }

    fn clear(&mut self) {
        self.conv.clear();
    }

    /// The rows this layer adds to the head.
    fn head(&self) -> &[f32] {
        self.head1x1.as_ref().map_or(&self.z, |h| &h.out)
    }

    fn process(&mut self, input: &[f32], cond: &[f32], n: usize) {
        let (m, b) = (self.m, self.bottleneck);
        let [conv_pre, conv_post, mixin_pre, mixin_post, act_pre, act_post, layer1x1_post, head1x1_post] = &mut self.films;
        match conv_pre {
            Some(f) => {
                f.apply(cond, input, n);
                self.conv.process(&f.out, m, n);
            }
            None => self.conv.process(input, m, n),
        }
        if let Some(f) = conv_post {
            f.apply_in_place(cond, &mut self.conv.out, n);
        }
        match mixin_pre {
            Some(f) => {
                f.apply(cond, cond, n);
                self.mixin.process(&f.out, m, n);
            }
            None => self.mixin.process(cond, m, n),
        }
        if let Some(f) = mixin_post {
            f.apply_in_place(cond, &mut self.mixin.out, n);
        }
        for ((z, a), c) in self.z.chunks_exact_mut(m).zip(self.conv.out.chunks_exact(m)).zip(self.mixin.out.chunks_exact(m)) {
            for ((z, a), c) in z[..n].iter_mut().zip(&a[..n]).zip(&c[..n]) {
                *z = a + c;
            }
        }
        if let Some(f) = act_pre {
            f.apply_in_place(cond, &mut self.z, n);
        }
        let (top, bottom) = self.z.split_at_mut(b * m);
        for (ch, row) in top.chunks_exact_mut(m).enumerate() {
            let row = &mut row[..n];
            match &self.gate {
                Gate::None => self.act.apply(row, ch),
                Gate::Gated(second) => {
                    let gate = &mut bottom[ch * m..][..n];
                    self.act.apply(row, ch);
                    second.apply(gate, ch);
                    for (v, g) in row.iter_mut().zip(gate.iter()) {
                        *v *= g;
                    }
                }
                Gate::Blended(second) => {
                    let alpha = &mut bottom[ch * m..][..n];
                    let pre = &mut self.tmp[..n];
                    pre.copy_from_slice(row);
                    self.act.apply(row, ch);
                    second.apply(alpha, ch);
                    for ((v, a), p) in row.iter_mut().zip(alpha.iter()).zip(pre.iter()) {
                        *v = a * *v + (1.0 - a) * p;
                    }
                }
            }
        }
        if let Some(f) = act_post {
            f.apply_in_place(cond, &mut self.z, n);
        }
        if let Some(l) = self.layer1x1.as_mut() {
            l.process(&self.z, m, n);
            if let Some(f) = layer1x1_post {
                f.apply_in_place(cond, &mut l.out, n);
            }
        }
        if let Some(h) = self.head1x1.as_mut() {
            h.process(&self.z, m, n);
            if let Some(f) = head1x1_post {
                f.apply_in_place(cond, &mut h.out, n);
            }
        }
        for (r, next) in self.next.chunks_exact_mut(m).enumerate() {
            let (next, x) = (&mut next[..n], &input[r * m..][..n]);
            match &self.layer1x1 {
                Some(l) => {
                    for ((d, x), y) in next.iter_mut().zip(x).zip(&l.out[r * m..][..n]) {
                        *d = x + y;
                    }
                }
                None => next.copy_from_slice(x),
            }
        }
    }
}

#[derive(Clone)]
struct Array {
    rechannel: Conv,
    layers: Vec<Layer>,
    head_in: Box<[f32]>,
    head: Conv,
    m: usize,
}

impl Array {
    fn new(p: &ArrayP) -> Result<Array, NamError> {
        Ok(Array {
            rechannel: Conv::new(p.input_size, p.channels, 1, 1, 1, false)?,
            layers: (0..p.dilations.len()).map(|l| Layer::new(p, l)).collect::<Result<_, _>>()?,
            head_in: Box::default(),
            head: Conv::new(p.head_inputs(), p.head_size, p.head_kernel, p.head_dilation, 1, p.head_bias)?,
            m: 0,
        })
    }

    fn load(&mut self, w: &mut Weights) -> Result<(), NamError> {
        self.rechannel.load(w)?;
        for l in &mut self.layers {
            l.load(w)?;
        }
        self.head.load(w)
    }

    fn prepare(&mut self, m: usize) {
        self.m = m;
        self.rechannel.prepare(m);
        self.head.prepare(m);
        self.layers.iter_mut().for_each(|l| l.prepare(m));
        self.head_in = vec![0.0; self.head.cols * m].into();
    }

    fn clear(&mut self) {
        self.layers.iter_mut().for_each(Layer::clear);
        self.head.clear();
    }

    fn receptive_field(&self) -> usize {
        self.layers.iter().map(|l| l.conv.receptive_field()).sum::<usize>() + self.head.receptive_field()
    }

    fn out(&self) -> &[f32] {
        &self.layers.last().expect("a layer array has layers").next
    }

    fn process(&mut self, x: &[f32], cond: &[f32], head: Option<&[f32]>, n: usize) {
        let m = self.m;
        for (r, row) in self.head_in.chunks_exact_mut(m).enumerate() {
            match head {
                Some(h) => row[..n].copy_from_slice(&h[r * m..][..n]),
                None => row[..n].fill(0.0),
            }
        }
        self.rechannel.process(x, m, n);
        for i in 0..self.layers.len() {
            let (done, rest) = self.layers.split_at_mut(i);
            let input = done.last().map_or(&self.rechannel.out, |l| &l.next);
            rest[0].process(input, cond, n);
            let src = rest[0].head();
            for (r, row) in self.head_in.chunks_exact_mut(m).enumerate() {
                for (d, s) in row[..n].iter_mut().zip(&src[r * m..][..n]) {
                    *d += s;
                }
            }
        }
        self.head.process(&self.head_in, m, n);
    }
}

#[derive(Clone)]
struct Head {
    convs: Vec<Conv>,
    acts: Vec<Act>,
}

impl Head {
    fn new(p: &HeadP, inputs: usize) -> Result<Head, NamError> {
        let mut cin = inputs;
        let mut convs = Vec::with_capacity(p.kernel_sizes.len());
        for (i, &k) in p.kernel_sizes.iter().enumerate() {
            let cout = if i + 1 == p.kernel_sizes.len() { p.out_channels } else { p.channels };
            if k < 1 {
                return Err(NamError::new("head kernel sizes must be at least 1"));
            }
            convs.push(Conv::new(cin, cout, k, 1, 1, true)?);
            cin = cout;
        }
        Ok(Head { acts: vec![p.act.clone(); convs.len()], convs })
    }

    fn receptive_field(&self) -> usize {
        1 + self.convs.iter().map(Conv::receptive_field).sum::<usize>()
    }

    fn process(&mut self, work: &mut [f32], m: usize, n: usize) {
        for i in 0..self.convs.len() {
            let (done, rest) = self.convs.split_at_mut(i);
            let input: &mut [f32] = match done.last_mut() {
                Some(c) => &mut c.out,
                None => &mut *work,
            };
            for (ch, row) in input.chunks_exact_mut(m).take(rest[0].cols).enumerate() {
                self.acts[i].apply(&mut row[..n], ch);
            }
            rest[0].process(input, m, n);
        }
    }

    fn out(&self) -> &[f32] {
        &self.convs.last().expect("a head has convolutions").out
    }
}

#[derive(Clone)]
pub struct WaveNet {
    inputs: usize,
    outputs: usize,
    arrays: Vec<Array>,
    head: Option<Head>,
    head_scale: f32,
    cond: Option<Box<Dsp>>,
    cond_in: Box<[f32]>,
    cond_out: Box<[f32]>,
    scratch: Box<[f32]>,
    prewarm: usize,
    m: usize,
}

#[derive(Clone)]
struct Config {
    inputs: usize,
    arrays: Vec<ArrayP>,
    head: Option<HeadP>,
    cond: Option<Value>,
}

fn parse_config(c: &Value, rate: f64) -> Result<Config, NamError> {
    let cond = match c.get("condition_dsp").filter(|v| !v.is_null()) {
        Some(j) => {
            let (_, r) = build(j)?;
            if r != rate {
                return Err(NamError::new(format!("the condition DSP's sample rate ({r}) doesn't match the WaveNet's ({rate})")));
            }
            Some(j.clone())
        }
        None => None,
    };
    let arrays = req(c, "layers")?.as_array().ok_or_else(|| NamError::new("layers must be an array"))?.iter().enumerate().map(|(i, l)| parse_array(l, i)).collect::<Result<Vec<_>, _>>()?;
    let last = arrays.last().ok_or_else(|| NamError::new("a WaveNet needs at least one layer array"))?;
    let head = match c.get("head").filter(|h| !h.is_null()) {
        Some(h) => {
            if let Some(i) = opt_int(h, "in_channels")?
                && i != last.head_size
            {
                return Err(NamError::new(format!("head in_channels ({i}) must equal the last layer array's head size ({})", last.head_size)));
            }
            let kernel_sizes: Vec<usize> = req(h, "kernel_sizes")?.as_array().ok_or_else(|| NamError::new("head kernel_sizes must be an array"))?.iter().map(as_usize).collect::<Result<_, _>>()?;
            if kernel_sizes.is_empty() {
                return Err(NamError::new("head kernel_sizes must not be empty"));
            }
            Some(HeadP { channels: int(h, "channels")?, out_channels: int(h, "out_channels")?, kernel_sizes, act: Act::parse(req(h, "activation")?)? })
        }
        None => None,
    };
    req(c, "head_scale")?;
    Ok(Config { inputs: opt_int(c, "in_channels")?.unwrap_or(1), arrays, head, cond })
}

impl WaveNet {
    fn new(cfg: &Config, arrays: &[ArrayP], weights: &[f32]) -> Result<WaveNet, NamError> {
        let cond = cfg.cond.as_ref().map(|j| build(j).map(|(d, _)| Box::new(d))).transpose()?;
        let cond_dim = match &cond {
            Some(d) => {
                if d.inputs() != cfg.inputs {
                    return Err(NamError::new("the condition DSP's inputs don't match the WaveNet's"));
                }
                d.outputs()
            }
            None => cfg.inputs,
        };
        for (i, p) in arrays.iter().enumerate() {
            if p.condition_size != cond_dim {
                return Err(NamError::new(format!("layer array {i} has condition size {} but the condition has {cond_dim} channels", p.condition_size)));
            }
            if i == 0 && p.input_size != cfg.inputs {
                return Err(NamError::new("the first layer array's input size must match the inputs"));
            }
            if i > 0 && p.channels != arrays[i - 1].head_size {
                return Err(NamError::new(format!("layer array {i}'s channels don't match the previous head size")));
            }
            if i > 0 && p.input_size != arrays[i - 1].channels {
                return Err(NamError::new(format!("layer array {i}'s input size doesn't match the previous array's channels")));
            }
        }
        let last = arrays.last().ok_or_else(|| NamError::new("a WaveNet needs at least one layer array"))?;
        let mut head = cfg.head.as_ref().map(|h| Head::new(h, last.head_size)).transpose()?;
        let outputs = cfg.head.as_ref().map_or(last.head_size, |h| h.out_channels);
        let mut arrays: Vec<Array> = arrays.iter().map(Array::new).collect::<Result<_, _>>()?;
        let mut w = Weights::new(weights);
        for a in &mut arrays {
            a.load(&mut w)?;
        }
        if let Some(h) = head.as_mut().map(|h| &mut h.convs) {
            for c in h {
                c.load(&mut w)?;
            }
        }
        let head_scale = w.take(1)?[0];
        w.finish()?;
        let prewarm = cond.as_ref().map_or(1, |c| c.prewarm_samples()) + arrays.iter().map(Array::receptive_field).sum::<usize>() + head.as_ref().map_or(0, |h| h.receptive_field() - 1);
        Ok(WaveNet { inputs: cfg.inputs, outputs, arrays, head, head_scale, cond, cond_in: Box::default(), cond_out: Box::default(), scratch: Box::default(), prewarm, m: 0 })
    }

    pub fn inputs(&self) -> usize {
        self.inputs
    }

    pub fn outputs(&self) -> usize {
        self.outputs
    }

    pub fn prewarm_samples(&self) -> usize {
        self.prewarm
    }

    pub fn prepare(&mut self, m: usize) {
        self.m = m;
        self.cond_in = vec![0.0; self.inputs * m].into();
        if let Some(c) = self.cond.as_mut() {
            c.prepare(m);
            self.cond_out = vec![0.0; c.outputs() * m].into();
        }
        self.arrays.iter_mut().for_each(|a| a.prepare(m));
        if let Some(h) = self.head.as_mut() {
            h.convs.iter_mut().for_each(|c| c.prepare(m));
            self.scratch = vec![0.0; h.convs[0].cols * m].into();
        }
    }

    pub fn clear(&mut self) {
        if let Some(c) = self.cond.as_mut() {
            c.clear();
        }
        self.arrays.iter_mut().for_each(Array::clear);
        if let Some(h) = self.head.as_mut() {
            h.convs.iter_mut().for_each(Conv::clear);
        }
    }

    pub fn process(&mut self, x: &[f32], xs: usize, y: &mut [f32], ys: usize, n: usize) {
        let m = self.m;
        for (r, row) in self.cond_in.chunks_exact_mut(m).enumerate() {
            row[..n].copy_from_slice(&x[r * xs..][..n]);
        }
        let cond: &[f32] = match self.cond.as_mut() {
            Some(c) => {
                c.process(&self.cond_in, m, &mut self.cond_out, m, n);
                &self.cond_out
            }
            None => &self.cond_in,
        };
        for i in 0..self.arrays.len() {
            let (done, rest) = self.arrays.split_at_mut(i);
            match done.last() {
                Some(prev) => rest[0].process(prev.out(), cond, Some(&prev.head.out), n),
                None => rest[0].process(&self.cond_in, cond, None, n),
            }
        }
        let last = &self.arrays.last().expect("a WaveNet has layer arrays").head.out;
        let scale = self.head_scale;
        let gain = if self.head.is_some() { 1.0 } else { scale };
        let out: &[f32] = match self.head.as_mut() {
            Some(h) => {
                for (d, s) in self.scratch.chunks_exact_mut(m).zip(last.chunks_exact(m)) {
                    for (d, s) in d[..n].iter_mut().zip(&s[..n]) {
                        *d = scale * s;
                    }
                }
                h.process(&mut self.scratch, m, n);
                h.out()
            }
            None => last,
        };
        for c in 0..self.outputs {
            for (d, s) in y[c * ys..][..n].iter_mut().zip(&out[c * m..][..n]) {
                *d = gain * s;
            }
        }
    }
}

/// A WaveNet that can run with fewer channels in its slimmable layer arrays. Every size it can
/// take is built up front so switching never allocates.
#[derive(Clone)]
pub struct Slim {
    allowed: Vec<Vec<usize>>,
    full: Vec<usize>,
    sizes: Vec<(Vec<usize>, WaveNet)>,
    pub active: usize,
}

impl Slim {
    pub fn inputs(&self) -> usize {
        self.sizes[self.active].1.inputs
    }

    pub fn outputs(&self) -> usize {
        self.sizes[self.active].1.outputs
    }

    pub fn net(&mut self) -> &mut WaveNet {
        &mut self.sizes[self.active].1
    }

    pub fn nets(&mut self) -> impl Iterator<Item = &mut WaveNet> {
        self.sizes.iter_mut().map(|s| &mut s.1)
    }

    fn channels_for(&self, ratio: f64) -> impl Iterator<Item = usize> {
        self.allowed.iter().zip(&self.full).map(move |(a, &full)| if a.is_empty() { full } else { a[((ratio * a.len() as f64).floor().max(0.0) as usize).min(a.len() - 1)] })
    }

    /// The size for `ratio`, if it differs from the active one.
    pub fn index_for(&self, ratio: f64) -> Option<usize> {
        let i = self.sizes.iter().position(|s| s.0.iter().copied().eq(self.channels_for(ratio)))?;
        (i != self.active).then_some(i)
    }
}

pub fn build_wavenet(c: &Value, weights: &[f32], rate: f64) -> Result<Dsp, NamError> {
    let cfg = parse_config(c, rate)?;
    if !cfg.arrays.iter().any(|a| a.slim.is_some()) {
        return Ok(Dsp::WaveNet(Box::new(WaveNet::new(&cfg, &cfg.arrays, weights)?)));
    }
    if let Some(l) = c.get("layers").and_then(Value::as_array) {
        for s in l.iter().filter_map(|l| l.get("slimmable")).filter(|s| s.is_object()) {
            if s.get("method").and_then(Value::as_str) != Some(SLICE) {
                return Err(NamError::new("SlimmableWavenet: unsupported slimmable method"));
            }
        }
    }
    if cfg.head.is_some() {
        return Err(NamError::new("SlimmableWavenet: post-stack head is not supported"));
    }
    let allowed: Vec<Vec<usize>> = cfg.arrays.iter().map(|a| a.slim.clone().unwrap_or_default()).collect();
    for (a, p) in allowed.iter().zip(&cfg.arrays) {
        if !a.is_empty() && (a.windows(2).any(|w| w[1] <= w[0]) || a.last() != Some(&p.channels) || a[0] == 0) {
            return Err(NamError::new("SlimmableWavenet: allowed_channels must rise to the full channel count"));
        }
    }
    let full: Vec<usize> = cfg.arrays.iter().map(|a| a.channels).collect();
    let mut slim = Slim { allowed, full: full.clone(), sizes: Vec::new(), active: 0 };
    let mut ratios = vec![0.0, 1.0];
    for a in &slim.allowed {
        ratios.extend((1..a.len()).map(|i| i as f64 / a.len() as f64));
    }
    for r in ratios {
        let ch: Vec<usize> = slim.channels_for(r).collect();
        if slim.sizes.iter().any(|s| s.0 == ch) {
            continue;
        }
        let net = if ch == full {
            WaveNet::new(&cfg, &cfg.arrays, weights)?
        } else {
            let (params, w) = slimmed(&cfg.arrays, weights, &ch)?;
            WaveNet::new(&cfg, &params, &w)?
        };
        slim.sizes.push((ch, net));
    }
    slim.active = slim.sizes.iter().position(|s| s.0 == full).expect("the full size is built");
    Ok(Dsp::Slim(Box::new(slim)))
}

/// The layer arrays and weights with `ch` channels in each array, taking the first rows and
/// columns of every matrix the way NAM's `slice_channels_uniform` does.
fn slimmed(arrays: &[ArrayP], full: &[f32], ch: &[usize]) -> Result<(Vec<ArrayP>, Vec<f32>), NamError> {
    let mut src = Weights::new(full);
    let mut dst = Vec::with_capacity(full.len());
    let mut params = Vec::with_capacity(arrays.len());
    let last = arrays.len() - 1;
    for (a, p) in arrays.iter().enumerate() {
        if p.head_kernel != 1 {
            return Err(NamError::new("SlimmableWavenet: the head rechannel's kernel size must be 1"));
        }
        if p.groups_input != 1 || p.groups_mixin != 1 || p.layer1x1.is_some_and(|g| g != 1) || p.head1x1.is_some_and(|h| h.1 != 1) {
            return Err(NamError::new("SlimmableWavenet: grouped convolutions can't be slimmed"));
        }
        let (fc, fb, sc) = (p.channels, p.bottleneck, ch[a]);
        let sb = if p.layer1x1.is_some() { (fb * sc / fc).max(1) } else { sc };
        let input = if a == 0 { p.input_size } else { ch[a - 1] };
        let head = if a < last { ch[a + 1] } else { p.head_size };
        let cond = p.condition_size;
        let mut mat = |fin: usize, fout: usize, sin: usize, sout: usize, taps: usize, bias: bool| -> Result<(), NamError> {
            let w = src.take(fin * fout * taps)?;
            for o in 0..sout {
                for i in 0..sin {
                    dst.extend_from_slice(&w[(o * fin + i) * taps..][..taps]);
                }
            }
            if bias {
                dst.extend_from_slice(&src.take(fout)?[..sout]);
            }
            Ok(())
        };
        mat(p.input_size, fc, input, sc, 1, false)?;
        for l in 0..p.dilations.len() {
            let g = if matches!(p.gates[l], Gate::None) { 1 } else { 2 };
            let (fg, sg) = (g * fb, g * sb);
            mat(fc, fg, sc, sg, p.kernel_sizes[l], true)?;
            mat(cond, fg, cond, sg, 1, false)?;
            if p.layer1x1.is_some() {
                mat(fb, fc, sb, sc, 1, true)?;
            }
            if let Some((out, _)) = p.head1x1 {
                mat(fb, out, sb, out, 1, true)?;
            }
            let h = p.head1x1.map_or(0, |h| h.0);
            let dims = [(fc, sc), (fg, sg), (cond, cond), (fg, sg), (fg, sg), (fb, sb), (fc, sc), (h, h)];
            for (f, (fd, sd)) in p.films.iter().zip(dims) {
                if f.active {
                    let k = if f.shift { 2 } else { 1 };
                    mat(cond, k * fd, cond, k * sd, 1, true)?;
                }
            }
        }
        mat(p.head_inputs(), p.head_size, if p.head1x1.is_some() { p.head_inputs() } else { sb }, head, 1, p.head_bias)?;
        params.push(ArrayP { input_size: input, head_size: head, channels: sc, bottleneck: sb, ..p.clone() });
    }
    dst.push(src.take(1)?[0]);
    Ok((params, dst))
}
