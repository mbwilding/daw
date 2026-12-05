use super::act::Act;
use super::conv::Conv;
use super::{NamError, Weights};

#[derive(Clone)]
struct Norm {
    scale: Box<[f32]>,
    loc: Box<[f32]>,
}

#[derive(Clone)]
struct Block {
    conv: Conv,
    norm: Option<Norm>,
    act: Act,
}

/// Dilated two-tap convolutions, each with an optional batch norm and an activation, then a
/// 1x1 head.
#[derive(Clone)]
pub struct ConvNet {
    pub inputs: usize,
    pub outputs: usize,
    blocks: Vec<Block>,
    head: Conv,
    prewarm: usize,
    m: usize,
}

impl ConvNet {
    #[allow(clippy::too_many_arguments)]
    pub fn new(inputs: usize, outputs: usize, channels: usize, dilations: &[usize], batchnorm: bool, act: &Act, groups: usize, weights: &[f32]) -> Result<ConvNet, NamError> {
        if dilations.is_empty() {
            return Err(NamError::new("a ConvNet needs dilations"));
        }
        let mut w = Weights::new(weights);
        let mut blocks = Vec::with_capacity(dilations.len());
        for (i, &d) in dilations.iter().enumerate() {
            let mut conv = Conv::new(if i == 0 { inputs } else { channels }, channels, 2, d, groups, !batchnorm)?;
            conv.load(&mut w)?;
            let norm = if batchnorm {
                let (mean, var, gain, bias) = (w.take(channels)?, w.take(channels)?, w.take(channels)?, w.take(channels)?);
                let eps = w.take(1)?[0];
                let scale: Box<[f32]> = gain.iter().zip(var).map(|(g, v)| g / (eps + v).sqrt()).collect();
                let loc = bias.iter().zip(&scale).zip(mean).map(|((b, s), m)| b - s * m).collect();
                Some(Norm { scale, loc })
            } else {
                None
            };
            blocks.push(Block { conv, norm, act: act.clone() });
        }
        let mut head = Conv::new(channels, outputs, 1, 1, 1, true)?;
        head.load(&mut w)?;
        w.finish()?;
        Ok(ConvNet { inputs, outputs, blocks, head, prewarm: 1 + dilations.iter().sum::<usize>(), m: 0 })
    }

    pub fn prewarm_samples(&self) -> usize {
        self.prewarm
    }

    pub fn prepare(&mut self, m: usize) {
        self.m = m;
        self.blocks.iter_mut().for_each(|b| b.conv.prepare(m));
        self.head.prepare(m);
    }

    pub fn clear(&mut self) {
        self.blocks.iter_mut().for_each(|b| b.conv.clear());
    }

    pub fn process(&mut self, x: &[f32], xs: usize, y: &mut [f32], ys: usize, n: usize) {
        let m = self.m;
        for i in 0..self.blocks.len() {
            let (done, rest) = self.blocks.split_at_mut(i);
            let b = &mut rest[0];
            match done.last() {
                Some(prev) => b.conv.process(&prev.conv.out, m, n),
                None => b.conv.process(x, xs, n),
            }
            for (ch, row) in b.conv.out.chunks_exact_mut(m).enumerate() {
                let row = &mut row[..n];
                if let Some(Norm { scale, loc }) = &b.norm {
                    row.iter_mut().for_each(|v| *v = *v * scale[ch] + loc[ch]);
                }
                b.act.apply(row, ch);
            }
        }
        self.head.process(&self.blocks.last().expect("checked in new").conv.out, m, n);
        for o in 0..self.outputs {
            y[o * ys..][..n].copy_from_slice(&self.head.out[o * m..][..n]);
        }
    }
}
