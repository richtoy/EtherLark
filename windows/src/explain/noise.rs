//! Chance that repeats exactly: noise for the computed signals of the examples and the tests.

use crate::dsp::C32;

/// Small random generator that gives the same numbers every time.
pub struct Rng(pub u64);
impl Rng {
    pub fn uniform(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn gauss(&mut self) -> f64 {
        (-2.0 * (1.0 - self.uniform()).ln()).sqrt() * (std::f64::consts::TAU * self.uniform()).cos()
    }
}

/// `n` samples of noise.
pub fn noise(n: usize, sigma: f64, rng: &mut Rng) -> Vec<C32> {
    (0..n).map(|_| C32::new((rng.gauss() * sigma) as f32, (rng.gauss() * sigma) as f32)).collect()
}
