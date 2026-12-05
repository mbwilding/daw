use super::{NamError, Weights, kernel};

/// A causal, dilated, grouped 1D convolution over channel-major blocks, keeping each input
/// channel's history in a flat buffer that rewinds when full. A kernel size of one is NAM's
/// `Conv1x1`. Rows of every block are `m` frames apart.
#[derive(Clone)]
pub struct Conv {
    pub cols: usize,
    pub rows: usize,
    taps: usize,
    dilation: usize,
    groups: usize,
    w: Box<[f32]>,
    b: Option<Box<[f32]>>,
    look: usize,
    span: usize,
    pos: usize,
    hist: Box<[f32]>,
    offs: Box<[usize]>,
    pub out: Box<[f32]>,
    m: usize,
}

impl Conv {
    pub fn new(cols: usize, rows: usize, taps: usize, dilation: usize, groups: usize, bias: bool) -> Result<Conv, NamError> {
        if groups == 0 || !cols.is_multiple_of(groups) || !rows.is_multiple_of(groups) {
            return Err(NamError::new(format!("{cols} in and {rows} out channels don't divide into {groups} groups")));
        }
        if taps == 0 || cols == 0 || rows == 0 {
            return Err(NamError::new("a convolution needs channels and a kernel"));
        }
        Ok(Conv {
            cols,
            rows,
            taps,
            dilation,
            groups,
            w: vec![0.0; rows * cols / groups * taps].into(),
            b: bias.then(|| vec![0.0; rows].into()),
            look: (taps - 1) * dilation,
            span: 0,
            pos: 0,
            hist: Box::default(),
            offs: Box::default(),
            out: Box::default(),
            m: 0,
        })
    }

    /// Weights in NAM's order: each output channel's taps for each of its group's inputs, then
    /// the bias.
    pub fn load(&mut self, w: &mut Weights) -> Result<(), NamError> {
        self.w.copy_from_slice(w.take(self.w.len())?);
        if let Some(b) = self.b.as_mut() {
            b.copy_from_slice(w.take(b.len())?);
        }
        Ok(())
    }

    /// The weight of tap `k` (oldest first) from input `i` of output `o`'s group.
    pub fn set(&mut self, o: usize, i: usize, k: usize, v: f32) {
        self.w[(o * self.cols / self.groups + i) * self.taps + k] = v;
    }

    pub fn receptive_field(&self) -> usize {
        self.look
    }

    pub fn prepare(&mut self, m: usize) {
        self.m = m;
        self.span = if self.look > 0 { 2 * self.look + m } else { 0 };
        self.hist = vec![0.0; self.cols * self.span].into();
        self.offs = vec![0; self.cols * self.taps].into();
        self.out = vec![0.0; self.rows * m].into();
        self.pos = self.look;
    }

    pub fn clear(&mut self) {
        self.hist.fill(0.0);
        self.pos = self.look;
    }

    /// Convolve the first `n` frames of `x` (rows `xs` apart) into `out`.
    pub fn process(&mut self, x: &[f32], xs: usize, n: usize) {
        if self.look == 0 {
            for (i, o) in self.offs.chunks_exact_mut(self.taps).enumerate() {
                o.fill(i * xs);
            }
            kernel::gemm(&mut self.out, self.m, self.rows, self.groups, &self.w, self.b.as_deref(), x, &self.offs, n);
            return;
        }
        let (look, span) = (self.look, self.span);
        if self.pos + n > span {
            for row in self.hist.chunks_exact_mut(span) {
                row.copy_within(self.pos - look..self.pos, 0);
            }
            self.pos = look;
        }
        for (i, row) in self.hist.chunks_exact_mut(span).enumerate() {
            row[self.pos..self.pos + n].copy_from_slice(&x[i * xs..][..n]);
        }
        for (i, o) in self.offs.chunks_exact_mut(self.taps).enumerate() {
            for (k, o) in o.iter_mut().enumerate() {
                *o = i * span + self.pos - self.dilation * (self.taps - 1 - k);
            }
        }
        kernel::gemm(&mut self.out, self.m, self.rows, self.groups, &self.w, self.b.as_deref(), &self.hist, &self.offs, n);
        self.pos += n;
    }
}

/// Feature-wise linear modulation: a 1x1 convolution of the condition gives a scale, and
/// optionally a shift, for each of `dim` channels.
#[derive(Clone)]
pub struct Film {
    conv: Conv,
    dim: usize,
    shift: bool,
    pub out: Box<[f32]>,
}

impl Film {
    pub fn new(cond: usize, dim: usize, shift: bool, groups: usize) -> Result<Film, NamError> {
        Ok(Film { conv: Conv::new(cond, if shift { 2 * dim } else { dim }, 1, 1, groups, true)?, dim, shift, out: Box::default() })
    }

    pub fn load(&mut self, w: &mut Weights) -> Result<(), NamError> {
        self.conv.load(w)
    }

    pub fn prepare(&mut self, m: usize) {
        self.conv.prepare(m);
        self.out = vec![0.0; self.dim * m].into();
    }

    /// Modulate `x` into `out`.
    pub fn apply(&mut self, cond: &[f32], x: &[f32], n: usize) {
        let m = self.conv.m;
        self.conv.process(cond, m, n);
        for r in 0..self.dim {
            let (dst, src) = (&mut self.out[r * m..][..n], &x[r * m..][..n]);
            let scale = &self.conv.out[r * m..][..n];
            if self.shift {
                let shift = &self.conv.out[(self.dim + r) * m..][..n];
                for (((d, s), a), b) in dst.iter_mut().zip(src).zip(scale).zip(shift) {
                    *d = s * a + b;
                }
            } else {
                for ((d, s), a) in dst.iter_mut().zip(src).zip(scale) {
                    *d = s * a;
                }
            }
        }
    }

    /// Modulate the first `dim` rows of `x` where they are.
    pub fn apply_in_place(&mut self, cond: &[f32], x: &mut [f32], n: usize) {
        let m = self.conv.m;
        self.conv.process(cond, m, n);
        for r in 0..self.dim {
            let row = &mut x[r * m..][..n];
            let scale = &self.conv.out[r * m..][..n];
            if self.shift {
                let shift = &self.conv.out[(self.dim + r) * m..][..n];
                for ((v, a), b) in row.iter_mut().zip(scale).zip(shift) {
                    *v = *v * a + b;
                }
            } else {
                for (v, a) in row.iter_mut().zip(scale) {
                    *v *= a;
                }
            }
        }
    }
}
