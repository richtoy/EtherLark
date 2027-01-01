//! Freeze: the last moments of the running signal, kept so that the Microscope can open them.
//!
//! ```text
//!  source ─▶ engine ─▶ spectrum, decoders, recording     (goes on all the time)
//!              └─ Ring: the blocks' raw bytes, newest at the end
//!                        │ freeze(): notes which blocks are there now
//!                        ▼
//!                     Frozen ─▶ Microscope
//! ```
//!
//! The engine doesn't copy anything for this: when it is done with a block, it hands the raw bytes to
//! the ring instead of throwing them away. Freezing doesn't copy them either. The blocks are shared
//! ([`Arc`]), and disappear when neither the ring nor a frozen signal needs them any longer.

use crate::dsp::C32;
use crate::settings::FileFormat;
use crate::source::convert;
use std::collections::VecDeque;
use std::sync::Arc;

/// The most that is kept: 1.2 s from a HackRF at 20 MS/s ...
const MAX_BYTES: usize = 48_000_000;
/// ... or this long at lower rates.
const MAX_SECONDS: f64 = 12.0;

/// How the samples of a stretch were received.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tuning {
    pub format: FileFormat,
    /// middle of the band as displayed, Hz
    pub center: f64,
    pub rate: u32,
}

/// The newest blocks, all received the same way and without a gap.
#[derive(Default)]
pub struct Ring {
    blocks: VecDeque<Arc<Vec<u8>>>,
    bytes: usize,
    tuning: Option<Tuning>,
}

impl Ring {
    /// Takes a block's raw bytes. If it was received otherwise than those before, they go.
    pub fn push(&mut self, raw: Vec<u8>, tuning: Tuning) {
        if self.tuning != Some(tuning) {
            self.clear();
            self.tuning = Some(tuning);
        }
        self.bytes += raw.len();
        self.blocks.push_back(Arc::new(raw));
        let per_second = tuning.rate as f64 * tuning.format.bytes_per_sample() as f64;
        let most = MAX_BYTES.min((MAX_SECONDS * per_second) as usize);
        while self.bytes > most && self.blocks.len() > 1 {
            self.bytes -= self.blocks.pop_front().map_or(0, |b| b.len());
        }
    }

    /// What comes next doesn't follow on from what is here.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// The signal up to now. None if there is nothing yet.
    pub fn freeze(&self) -> Option<Frozen> {
        Some(Frozen {
            tuning: self.tuning?,
            blocks: self.blocks.iter().cloned().collect(),
        })
    }

    /// The newest `seconds`, or as much as there is.
    pub fn latest(&self, seconds: f64) -> Option<Frozen> {
        let tuning = self.tuning?;
        let want = (seconds * tuning.rate as f64) as usize * tuning.format.bytes_per_sample();
        let (mut have, mut n) = (0, 0);
        for b in self.blocks.iter().rev() {
            if have >= want {
                break;
            }
            have += b.len();
            n += 1;
        }
        Some(Frozen {
            tuning,
            blocks: self.blocks.iter().skip(self.blocks.len() - n).cloned().collect(),
        })
    }
}

/// A stretch of signal that no longer changes.
#[derive(Clone, Debug)]
pub struct Frozen {
    pub tuning: Tuning,
    blocks: Vec<Arc<Vec<u8>>>,
}

impl Frozen {
    /// Wraps samples that were computed, for the built-in examples.
    pub fn from_samples(x: &[C32], rate: u32, center: f64) -> Self {
        let raw = x.iter().flat_map(|v| [v.re, v.im]).flat_map(f32::to_le_bytes).collect();
        Self {
            tuning: Tuning { format: FileFormat::Cf32, center, rate },
            blocks: vec![Arc::new(raw)],
        }
    }

    /// Length in samples.
    pub fn len(&self) -> u64 {
        let bytes: usize = self.blocks.iter().map(|b| b.len()).sum();
        (bytes / self.tuning.format.bytes_per_sample()) as u64
    }

    pub fn seconds(&self) -> f64 {
        self.len() as f64 / self.tuning.rate as f64
    }

    /// The raw bytes of samples `from..to`, as far as they exist.
    pub fn raw(&self, from: u64, to: u64) -> Vec<u8> {
        let bps = self.tuning.format.bytes_per_sample();
        let (mut from, to) = (from as usize * bps, to.min(self.len()) as usize * bps);
        let mut out = Vec::with_capacity(to.saturating_sub(from));
        let mut at = 0;
        for b in &self.blocks {
            let end = at + b.len();
            if from < end.min(to) {
                out.extend_from_slice(&b[from - at..end.min(to) - at]);
                from = end;
            }
            at = end;
        }
        out
    }

    pub fn samples(&self, from: u64, to: u64) -> Vec<C32> {
        let mut x = Vec::new();
        convert(self.tuning.format, &self.raw(from, to), &mut x);
        x
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: Tuning = Tuning { format: FileFormat::Cs8, center: 1e6, rate: 1000 };

    /// Reception goes on while a frozen signal stays as it is.
    #[test]
    fn frozen_stays_and_the_ring_goes_on() {
        let mut r = Ring::default();
        assert!(r.freeze().is_none());
        let block = |n: usize| (0..200).map(|i| (n * 200 + i) as u8).collect::<Vec<u8>>();
        for n in 0..5 {
            r.push(block(n), T);
        }
        let f = r.freeze().unwrap();
        for n in 5..300 {
            r.push(block(n), T);
        }
        assert_eq!(f.len(), 500);
        // across the blocks' borders, and no further than there is
        let all: Vec<u8> = (0..5).flat_map(block).collect();
        assert_eq!(f.raw(0, 500), all);
        assert_eq!(f.raw(90, 310), all[180..620]);
        assert_eq!(f.raw(450, 9999), all[900..]);
        assert_eq!((f.raw(600, 700).len(), f.samples(10, 20).len()), (0, 10));
        // the ring holds the newest 12 s, without a gap
        let now = r.freeze().unwrap();
        assert_eq!(now.len(), 12_000);
        let all: Vec<u8> = (300 - 120..300).flat_map(block).collect();
        assert_eq!(now.raw(0, 12_000), all);
        assert_eq!(r.latest(0.25).unwrap().raw(0, 999), all[all.len() - 600..]);
    }

    /// Signals from before a retune are not mixed with those after it.
    #[test]
    fn another_frequency_starts_anew() {
        let mut r = Ring::default();
        r.push(vec![1; 200], T);
        r.push(vec![2; 200], Tuning { center: 2e6, ..T });
        let f = r.freeze().unwrap();
        assert_eq!((f.len(), f.tuning.center), (100, 2e6));
        r.clear();
        assert!(r.freeze().is_none());
    }
}
