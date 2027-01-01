//! Takes a steady carrier out of a channel.
//!
//! In FM only the strongest wins: a thin line of interference from a screen or a power supply, a bit stronger than the
//! balloon, and nothing of the balloon is left. But such a line is always there, in one place, while a message keeps the
//! balloon's signal moving. So the line is found as what never went away, and a filter of its width removes it.

use crate::dsp::C32;
use rustfft::{Fft, FftPlanner};
use std::f64::consts::TAU;
use std::sync::Arc;

const N: usize = 4096;
/// A line must stay so long, seconds: longer than the pause between two messages.
const STAYS_S: f64 = 1.3;
/// Half the width that is taken out, Hz.
const WIDTH: f64 = 100.0;
/// So much stronger than the rest of the channel, as a factor, it is taken for a line.
const THRESHOLD: f32 = 10.0;

pub struct Notch {
    rate: f64,
    /// Hz to either side where lines matter
    pub reach: f64,
    fft: Arc<dyn Fft<f32>>,
    block: Vec<C32>,
    /// the least that each bin had in this period
    least: Vec<f32>,
    blocks: usize,
    /// Hz
    pub line: Option<f64>,
    phase: f64,
    /// the line, turned so that it stands still
    mean: C32,
}

impl Notch {
    pub fn new(rate: f64, reach: f64) -> Self {
        Self {
            rate,
            reach,
            fft: FftPlanner::new().plan_fft_forward(N),
            block: Vec::with_capacity(N),
            least: vec![f32::MAX; N],
            blocks: 0,
            line: None,
            phase: 0.0,
            mean: C32::default(),
        }
    }

    /// Looks for a line in new samples.
    pub fn listen(&mut self, x: &[C32]) {
        for &v in x {
            self.block.push(v);
            if self.block.len() == N {
                // (Hann window)
                self.block.iter_mut().enumerate().for_each(|(i, v)| *v *= 0.5 - 0.5 * (i as f32 / N as f32 * std::f32::consts::TAU).cos());
                self.fft.process(&mut self.block);
                self.least.iter_mut().zip(&self.block).for_each(|(l, v)| *l = l.min(v.norm_sqr()));
                self.block.clear();
                self.blocks += 1;
                if self.blocks as f64 * N as f64 >= STAYS_S * self.rate {
                    self.blocks = 0;
                    self.find();
                    self.least.fill(f32::MAX);
                }
            }
        }
    }

    fn find(&mut self) {
        let bins = (self.reach / self.rate * N as f64) as i64;
        let at = |k: i64| self.least[k.rem_euclid(N as i64) as usize];
        // a line reaches over three bins
        let three: Vec<f32> = (-bins..=bins).map(|k| at(k - 1) + at(k) + at(k + 1)).collect();
        let mut sorted = three.clone();
        sorted.sort_by(f32::total_cmp);
        let (i, top) = three.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap();
        let hz = (i as i64 - bins) as f64 * self.rate / N as f64;
        let line = (*top > THRESHOLD * sorted[sorted.len() / 2]).then_some(hz);
        // one that only moves a little stays the same
        if !line.zip(self.line).is_some_and(|(a, b)| (a - b).abs() < WIDTH / 2.0) {
            self.line = line;
            self.mean = C32::default();
        }
    }

    /// Takes the line out, if there is one.
    pub fn remove(&mut self, x: &mut [C32]) {
        let Some(hz) = self.line else { return };
        let share = (1.0 - (-TAU * WIDTH / self.rate).exp()) as f32;
        for v in x {
            let turn = C32::from_polar(1.0, (self.phase * TAU) as f32);
            self.phase = (self.phase + hz / self.rate).fract();
            self.mean += (*v * turn.conj() - self.mean) * share;
            *v -= self.mean * turn;
        }
    }
}
