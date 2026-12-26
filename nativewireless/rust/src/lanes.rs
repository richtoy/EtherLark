//! Input side of the filter banks in [`crate::bleconn`] and [`crate::logitech`], which make one
//! output of every five samples at 20 MS/s.
//!
//! They run all the time and take most of their receivers' time, so they are laid out for the
//! processor's vector units: each step is a loop over [`BATCH`] outputs, on real and imaginary
//! parts kept apart. For that, the samples are dealt out to five lanes by their place among five:
//! what a filter tap multiplies for successive outputs is then side by side in one lane.

use crate::C32;

/// Input samples per output.
pub(crate) const DECIM: usize = 5;
/// Outputs made together, a multiple of eight.
pub(crate) const BATCH: usize = 64;

/// A value for each output of a batch.
pub(crate) type Batch = [f32; BATCH];

/// `LEN` is [`BATCH`] plus the groups of five samples a filter needs besides the newest.
/// `TURNING` turns every group a quarter further back than the one before.
pub(crate) struct Lanes<const LEN: usize, const TURNING: bool> {
    /// The five lanes' real parts, then their imaginary parts. Each has the last values of the
    /// batch before, then new ones.
    lanes: Box<[[f32; LEN]; 2 * DECIM]>,
    /// new values in the lanes
    fill: usize,
    /// input that doesn't make five samples yet
    rest: Vec<C32>,
    /// quarter turns of the next group
    turn: usize,
    /// outputs to leave out at the start, for which the filter isn't full yet
    skip: usize,
}

impl<const LEN: usize, const TURNING: bool> Lanes<LEN, TURNING> {
    pub fn new() -> Self {
        Self {
            lanes: Box::new([[0.0; LEN]; 2 * DECIM]),
            fill: 0,
            rest: Vec::new(),
            turn: 0,
            skip: LEN - BATCH,
        }
    }

    /// Adds samples. Calls `batch` for each full batch, with the lanes and the number of outputs
    /// to leave out at its start.
    pub fn process(&mut self, x: &[C32], mut batch: impl FnMut(&[[f32; LEN]; 2 * DECIM], usize)) {
        let missing = (DECIM - self.rest.len()) % DECIM;
        let (head, x) = x.split_at(missing.min(x.len()));
        self.rest.extend_from_slice(head);
        if self.rest.len() == DECIM {
            let five = std::mem::take(&mut self.rest);
            self.add(&five, &mut batch);
        }
        let whole = x.len() / DECIM * DECIM;
        self.add(&x[..whole], &mut batch);
        self.rest.extend_from_slice(&x[whole..]);
    }

    /// `x`: a multiple of five samples.
    fn add(&mut self, mut x: &[C32], batch: &mut impl FnMut(&[[f32; LEN]; 2 * DECIM], usize)) {
        while !x.is_empty() {
            let n = (BATCH - self.fill).min(x.len() / DECIM);
            let (now, later) = x.split_at(n * DECIM);
            x = later;
            let first = LEN - BATCH + self.fill;
            for (at, five) in (first..LEN).zip(now.chunks_exact(DECIM)) {
                // times (-j)^turn
                let (c, s) = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)][self.turn];
                if TURNING {
                    self.turn = (self.turn + 1) % 4;
                }
                let five: &[C32; DECIM] = five.try_into().unwrap();
                for (p, v) in five.iter().enumerate() {
                    let (re, im) = if TURNING {
                        (v.re * c + v.im * s, v.im * c - v.re * s)
                    } else {
                        (v.re, v.im)
                    };
                    self.lanes[p][at] = re;
                    self.lanes[DECIM + p][at] = im;
                }
            }
            self.fill += n;
            if self.fill == BATCH {
                batch(&self.lanes, self.skip);
                self.skip = 0;
                self.lanes.iter_mut().for_each(|l| l.copy_within(BATCH.., 0));
                self.fill = 0;
            }
        }
    }
}
