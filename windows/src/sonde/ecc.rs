//! The error correction of weather balloons: Reed-Solomon for the RS41, Hamming for the DFM.

use std::sync::OnceLock;

/// Bytes of a code word, and how many of them are for checking.
pub const N: usize = 255;
pub const CHECK: usize = 24;

/// Reed-Solomon code RS(255, 231) over the bytes: repairs up to 12 wrong bytes, or up to 24 if it is known
/// which ones are wrong.
///
/// A code word is a polynomial whose value is 0 at α⁰ … α²³. Byte `i` belongs to xⁱ; the check bytes come first.
pub struct Rs {
    exp: [u8; 510],
    log: [u8; 256],
}

pub fn rs() -> &'static Rs {
    static RS: OnceLock<Rs> = OnceLock::new();
    RS.get_or_init(|| {
        let (mut exp, mut log) = ([0; 510], [0; 256]);
        let mut x = 1u16;
        for i in 0..255 {
            exp[i] = x as u8;
            exp[i + 255] = x as u8;
            log[x as usize] = i as u8;
            // (the polynomial x⁸ + x⁴ + x³ + x² + 1)
            x = x << 1 ^ if x & 0x80 != 0 { 0x11D } else { 0 };
        }
        Rs { exp, log }
    })
}

impl Rs {
    fn mul(&self, a: u8, b: u8) -> u8 {
        if a == 0 || b == 0 { 0 } else { self.exp[self.log[a as usize] as usize + self.log[b as usize] as usize] }
    }
    fn div(&self, a: u8, b: u8) -> u8 {
        if a == 0 { 0 } else { self.exp[self.log[a as usize] as usize + 255 - self.log[b as usize] as usize] }
    }
    /// Value of a polynomial (lowest power first) at αᵉ.
    fn value(&self, p: &[u8], e: usize) -> u8 {
        let x = self.exp[e % 255];
        p.iter().rev().fold(0, |v, c| self.mul(v, x) ^ c)
    }

    /// Repairs the word. `unsure`: places that are probably wrong. Gives the number of bytes that were changed.
    pub fn repair(&self, word: &mut [u8; N], unsure: &[usize]) -> Option<usize> {
        let syndromes: [u8; CHECK] = std::array::from_fn(|j| self.value(word, j));
        if syndromes == [0; CHECK] {
            return Some(0);
        }
        // The locator: a polynomial that is 0 at α⁻ⁱ for every wrong byte i. It starts with the unsure places,
        // and Berlekamp and Massey's method adds those that nobody knew about.
        let known = unsure.len();
        let mut locator = [0u8; CHECK + 1];
        locator[0] = 1;
        for &i in unsure {
            for k in (1..=CHECK).rev() {
                locator[k] ^= self.mul(locator[k - 1], self.exp[i]);
            }
        }
        let (mut before, mut size, mut shift, mut old) = (locator, known, 1, 1u8);
        for n in known..CHECK {
            let miss = (0..=n).fold(0, |d, i| d ^ self.mul(locator[i], syndromes[n - i]));
            if miss == 0 {
                shift += 1;
                continue;
            }
            let now = locator;
            let k = self.div(miss, old);
            for i in shift..=CHECK {
                locator[i] ^= self.mul(k, before[i - shift]);
            }
            if 2 * size <= n + known {
                size = n + 1 + known - size;
                (before, old, shift) = (now, miss, 1);
            } else {
                shift += 1;
            }
        }
        if 2 * size > CHECK + known {
            return None;
        }
        let places: Vec<usize> = (0..N).filter(|i| self.value(&locator, 255 - i) == 0).collect();
        if places.len() != size {
            return None;
        }
        // Forney's formula: what has to be added at each of them
        let evaluator: [u8; CHECK] = std::array::from_fn(|i| (0..=i).fold(0, |v, j| v ^ self.mul(locator[j], syndromes[i - j])));
        // (the derivative has only the odd powers, one lower)
        let derivative: [u8; CHECK] = std::array::from_fn(|i| if i % 2 == 0 { locator[i + 1] } else { 0 });
        let mut fixed = *word;
        for &i in &places {
            let (v, d) = (self.value(&evaluator, 255 - i), self.value(&derivative, 255 - i));
            if d == 0 {
                return None;
            }
            fixed[i] ^= self.mul(self.exp[i], self.div(v, d));
        }
        if (0..CHECK).any(|j| self.value(&fixed, j) != 0) {
            return None;
        }
        let changed = fixed.iter().zip(word.iter()).filter(|(a, b)| a != b).count();
        *word = fixed;
        Some(changed)
    }

    /// Fills in the check bytes, for the test transmitter.
    pub fn seal(&self, word: &mut [u8; N]) {
        // the check bytes are "unsure": repairing finds what they must be
        word[..CHECK].fill(0);
        self.repair(word, &std::array::from_fn::<_, CHECK, _>(|i| i));
    }
}

/// The 8 bits that stand for 4 bits in a DFM. Any two of these words differ in at least 4 bits.
pub fn hamming(nibble: u8) -> u8 {
    let b = |i: u8| nibble >> (3 - i) & 1;
    nibble << 4 | (b(1) ^ b(2) ^ b(3)) << 3 | (b(0) ^ b(2) ^ b(3)) << 2 | (b(0) ^ b(1) ^ b(3)) << 1 | (b(0) ^ b(1) ^ b(2))
}

/// The 4 bits whose word fits best to eight received bits (positive = 1), and how many of them are different.
pub fn nearest(soft: &[f32; 8]) -> (u8, u32) {
    let fit = |n: u8| (0..8).map(|i| if hamming(n) >> (7 - i) & 1 == 1 { soft[i] } else { -soft[i] }).sum::<f32>();
    let best = (0..16).max_by(|a, b| fit(*a).total_cmp(&fit(*b))).unwrap_or(0);
    let hard = (0..8).fold(0u8, |v, i| v << 1 | (soft[i] > 0.0) as u8);
    (best, (hard ^ hamming(best)).count_ones())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adsb::demod::tests::Rng;

    #[test]
    fn repairs_as_much_as_it_can() {
        let mut rng = Rng(9);
        let mut word: [u8; N] = std::array::from_fn(|i| (i * 7 + 3) as u8);
        rs().seal(&mut word);
        assert_eq!(rs().repair(&mut word.clone(), &[]), Some(0));
        for (wrong, known) in [(1, 0), (12, 0), (24, 24), (16, 8), (10, 4)] {
            let mut w = word;
            let mut places = Vec::new();
            while places.len() < wrong {
                let p = (rng.uniform() * N as f64) as usize;
                if !places.contains(&p) {
                    places.push(p);
                    w[p] ^= (rng.uniform() * 256.0) as u8 | 1;
                }
            }
            assert_eq!(rs().repair(&mut w, &places[..known]), Some(wrong), "{wrong}, {known} of them known");
            assert!(w == word);
            // unsure places that were right do no harm
            let mut w = word;
            w[200] ^= 0x55;
            assert_eq!(rs().repair(&mut w, &places[..known.min(20)]), Some(1));
            assert!(w == word);
        }
        // too many: it says so, and leaves the word alone
        let mut w = word;
        (0..13).for_each(|i| w[i * 17] ^= 0x5A);
        let before = w;
        assert_eq!(rs().repair(&mut w, &[]), None);
        assert!(w == before);
    }

    #[test]
    fn hamming_repairs_a_bit() {
        for n in 0..16u8 {
            for wrong in 0..8 {
                let word = hamming(n) ^ 1 << wrong;
                let soft = std::array::from_fn(|i| if word >> (7 - i) & 1 == 1 { 1.0 } else { -1.0 });
                assert_eq!(nearest(&soft), (n, 1));
            }
            assert!((0..n).all(|m| (hamming(m) ^ hamming(n)).count_ones() >= 4));
        }
    }
}
