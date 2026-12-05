use super::{NamError, Weights};

#[derive(Clone)]
struct Cell {
    inputs: usize,
    hidden: usize,
    /// Column `j` of the gate matrix is `w[j * 4h..][..4h]`.
    w: Box<[f32]>,
    b: Box<[f32]>,
    h0: Box<[f32]>,
    c0: Box<[f32]>,
    xh: Box<[f32]>,
    c: Box<[f32]>,
    ifgo: Box<[f32]>,
}

impl Cell {
    fn new(inputs: usize, hidden: usize, w: &mut Weights) -> Result<Cell, NamError> {
        let (rows, cols) = (4 * hidden, inputs + hidden);
        let raw = w.take(rows * cols)?;
        let mut t = vec![0.0; rows * cols];
        for r in 0..rows {
            for j in 0..cols {
                t[j * rows + r] = raw[r * cols + j];
            }
        }
        let b = w.take(rows)?.into();
        let h0: Box<[f32]> = w.take(hidden)?.into();
        let c0: Box<[f32]> = w.take(hidden)?.into();
        let mut cell = Cell { inputs, hidden, w: t.into(), b, xh: vec![0.0; cols].into(), c: c0.clone(), h0, c0, ifgo: vec![0.0; rows].into() };
        cell.clear();
        Ok(cell)
    }

    fn clear(&mut self) {
        self.xh[self.inputs..].copy_from_slice(&self.h0);
        self.c.copy_from_slice(&self.c0);
    }

    fn hidden(&self) -> &[f32] {
        &self.xh[self.inputs..]
    }

    fn step(&mut self) {
        let rows = 4 * self.hidden;
        self.ifgo.fill(0.0);
        for (col, &x) in self.w.chunks_exact(rows).zip(self.xh.iter()) {
            for (g, w) in self.ifgo.iter_mut().zip(col) {
                *g += w * x;
            }
        }
        for (g, b) in self.ifgo.iter_mut().zip(&self.b) {
            *g += b;
        }
        let h = self.hidden;
        let (i, rest) = self.ifgo.split_at(h);
        let (f, rest) = rest.split_at(h);
        let (g, o) = rest.split_at(h);
        for k in 0..h {
            self.c[k] = sigmoid(f[k]) * self.c[k] + sigmoid(i[k]) * g[k].tanh();
        }
        for k in 0..h {
            self.xh[self.inputs + k] = sigmoid(o[k]) * self.c[k].tanh();
        }
    }
}

fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

#[derive(Clone)]
pub struct Lstm {
    pub inputs: usize,
    pub outputs: usize,
    cells: Vec<Cell>,
    head_w: Box<[f32]>,
    head_b: Box<[f32]>,
    rate: f64,
}

impl Lstm {
    pub fn new(inputs: usize, outputs: usize, layers: usize, input_size: usize, hidden: usize, weights: &[f32], rate: f64) -> Result<Lstm, NamError> {
        let mut w = Weights::new(weights);
        let cells = (0..layers).map(|l| Cell::new(if l == 0 { input_size } else { hidden }, hidden, &mut w)).collect::<Result<Vec<_>, _>>()?;
        let head_w = w.take(outputs * hidden)?.into();
        let head_b = w.take(outputs)?.into();
        w.finish()?;
        Ok(Lstm { inputs, outputs, cells, head_w, head_b, rate })
    }

    pub fn prewarm_samples(&self) -> usize {
        ((0.5 * self.rate) as i64).max(1) as usize
    }

    pub fn clear(&mut self) {
        self.cells.iter_mut().for_each(Cell::clear);
    }

    pub fn process(&mut self, x: &[f32], xs: usize, y: &mut [f32], ys: usize, n: usize) {
        for f in 0..n {
            let Some((first, _)) = self.cells.split_first_mut() else {
                for o in 0..self.outputs {
                    y[o * ys + f] = if o < self.inputs { x[o * xs + f] } else { 0.0 };
                }
                continue;
            };
            for (k, v) in first.xh[..first.inputs].iter_mut().enumerate() {
                *v = if k < self.inputs { x[k * xs + f] } else { 0.0 };
            }
            first.step();
            for l in 1..self.cells.len() {
                let (done, rest) = self.cells.split_at_mut(l);
                let cell = &mut rest[0];
                cell.xh[..cell.inputs].copy_from_slice(done[l - 1].hidden());
                cell.step();
            }
            let h = self.cells.last().expect("checked above").hidden();
            for (o, (w, b)) in self.head_w.chunks_exact(h.len()).zip(&self.head_b).enumerate() {
                y[o * ys + f] = w.iter().zip(h).map(|(w, h)| w * h).sum::<f32>() + b;
            }
        }
    }
}
