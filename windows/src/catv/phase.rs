//! Repairs symbols hit by a phase jump of the receiver's oscillator.
//!
//! The received phase jumps by 6 to 20 degrees many times a second, stays there for some 20 to
//! 150 symbols and jumps back; the amplitude stays the same. An averaging loop such as
//! [`super::qam::refine_phase`] can't follow that, and its decisions go wrong together.
//!
//! [`track`] looks for the most likely path of the phase instead. It gives every symbol a cost for
//! each of [`STATES`] phases: the distance to the point that was sent, where a corrected packet
//! tells it, else to the nearest point. Along the path the phase stays, moves a step at a small
//! cost, or jumps anywhere at a larger one. The costs of the best paths from both ends, added
//! up, give the phase of each symbol.

use super::qam::Decision;
use crate::dsp::C32;

/// Number of phases tried, and the step between them (degrees).
const STATES: usize = 24;
const STEP: f32 = 2.0;
/// Grid units for 256-QAM with unit power: sqrt(2·255/3).
const SCALE: f32 = 13.038405;
/// 1 / (2 · noise variance per axis), noise variance 0.12 (grid units²): ~28.5 dB MER.
const PER_VARIANCE: f32 = 1.0 / 0.24;
/// The largest cost of one symbol, so that a single bad one doesn't force a jump.
const MOST: f32 = 10.0;
/// Costs of a step to the next phase and of a jump to any other.
const COST_STEP: f32 = 2.0;
const COST_JUMP: f32 = 16.0;
/// Symbols on either side of an unknown one that are looked at too.
const PAD: usize = 48;
/// Longest stretch handled at once: short enough for its costs to stay in the CPU's cache.
const STRETCH: usize = 512;

type Costs = [f32; STATES];
type Turns = [(f32, f32); STATES];

/// Angle of phase `j` (may be between two), radians.
fn angle(j: f32) -> f32 {
    ((j - (STATES as f32 - 1.0) / 2.0) * STEP).to_radians()
}

#[inline(always)]
fn nearest(v: f32) -> f32 {
    (2.0 * (v * 0.5).floor() + 1.0).max(-15.0).min(15.0)
}

#[inline(always)]
fn least(q: &Costs) -> f32 {
    q.iter().fold(f32::MAX, |a, &b| if b < a { b } else { a })
}

/// Costs one symbol further along the path (without the cost of that symbol itself).
#[inline(always)]
fn advance(q: &Costs) -> Costs {
    let least = least(q);
    let mut e = [COST_JUMP; STATES + 2];
    for j in 0..STATES {
        e[j + 1] = (q[j] - least).min(COST_JUMP);
    }
    let mut out = [0f32; STATES];
    for j in 0..STATES {
        out[j] = e[j + 1].min(e[j].min(e[j + 2]) + COST_STEP);
    }
    out
}

#[inline(always)]
fn stretch_body(pts: &[C32], known: &[Decision], turn: &Turns, dec: &mut [Decision]) {
    let n = pts.len();
    let (mut cos, mut sin) = ([0f32; STATES], [0f32; STATES]);
    for (j, t) in turn.iter().enumerate() {
        (cos[j], sin[j]) = *t;
    }
    let mut cost = vec![[0f32; STATES]; n];
    let mut before = vec![[0f32; STATES]; n];
    let mut q = [0f32; STATES];
    for i in 0..n {
        let (yr, yi, d) = (pts[i].re * SCALE, pts[i].im * SCALE, known[i]);
        let m = &mut cost[i];
        if d != Decision::UNKNOWN {
            let (tx, ty) = (d.x as f32, d.y as f32);
            for j in 0..STATES {
                let a = yr * cos[j] + yi * sin[j] - tx;
                let b = yi * cos[j] - yr * sin[j] - ty;
                m[j] = ((a * a + b * b) * PER_VARIANCE).min(2.0 * MOST);
            }
        } else {
            for j in 0..STATES {
                let a = yr * cos[j] + yi * sin[j];
                let b = yi * cos[j] - yr * sin[j];
                let (a, b) = (a - nearest(a), b - nearest(b));
                m[j] = ((a * a + b * b) * PER_VARIANCE).min(MOST);
            }
        }
        q = advance(&q);
        for j in 0..STATES {
            q[j] += m[j];
        }
        before[i] = q;
    }
    let mut after = [0f32; STATES];
    for i in (0..n).rev() {
        let mut total = [0f32; STATES];
        for j in 0..STATES {
            total[j] = before[i][j] + after[j];
        }
        // the average of the likely phases, each by its probability
        let least = least(&total);
        let (mut weight, mut sum) = (0f32, 0f32);
        for (j, t) in total.iter().enumerate() {
            let d = t - least;
            if d < 8.0 {
                let w = (-d).exp();
                weight += w;
                sum += w * j as f32;
            }
        }
        let (s, c) = angle(sum / weight).sin_cos();
        let (yr, yi) = (pts[i].re * SCALE, pts[i].im * SCALE);
        let (a, b) = (yr * c + yi * s, yi * c - yr * s);
        let (x, y) = (nearest(a), nearest(b));
        let edge = (1.0 - (a - x).abs()).min(1.0 - (b - y).abs()).max(0.0);
        dec[i] = Decision { x: x as i8, y: y as i8, q: (edge * 255.0) as u8 };
        for j in 0..STATES {
            after[j] += cost[i][j];
        }
        after = advance(&after);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn stretch_avx2(pts: &[C32], known: &[Decision], turn: &Turns, dec: &mut [Decision]) {
    stretch_body(pts, known, turn, dec)
}

fn stretch(pts: &[C32], known: &[Decision], turn: &Turns, dec: &mut [Decision]) {
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") {
        // SAFETY: the CPU has the features
        return unsafe { stretch_avx2(pts, known, turn, dec) };
    }
    stretch_body(pts, known, turn, dec)
}

/// Decides again on the 256-QAM symbols around those that aren't `known`; the others keep their
/// `dec`. Packets that were good stay good whatever comes out (see `fec::TsDecoder`).
pub fn track(pts: &[C32], known: &[Decision], dec: &mut [Decision]) {
    let n = pts.len();
    if known.len() != n || dec.len() != n {
        return;
    }
    let turn: Turns = std::array::from_fn(|j| {
        let (s, c) = angle(j as f32).sin_cos();
        (c, s)
    });
    let mut parts: Vec<(usize, usize)> = Vec::new();
    for (i, _) in known.iter().enumerate().filter(|(_, d)| **d == Decision::UNKNOWN) {
        let (a, b) = (i.saturating_sub(PAD), (i + PAD + 1).min(n));
        match parts.last_mut() {
            Some(last) if a <= last.1 => last.1 = b,
            _ => parts.push((a, b)),
        }
    }
    let mut out = Vec::new();
    for (from, to) in parts {
        for i in (from..to).step_by(STRETCH) {
            let end = (i + STRETCH).min(to);
            let (lo, hi) = (i.saturating_sub(PAD), (end + PAD).min(n));
            out.clear();
            out.resize(hi - lo, Decision::UNKNOWN);
            stretch(&pts[lo..hi], &known[lo..hi], &turn, &mut out);
            dec[i..end].copy_from_slice(&out[i - lo..end - lo]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 256-QAM at ~29 dB with phase jumps: wrong decisions without and with the tracker.
    #[test]
    fn follows_phase_jumps() {
        let mut seed = 1u32;
        let mut rnd = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / (1u32 << 24) as f32
        };
        let (mut pts, mut sent) = (Vec::new(), Vec::new());
        for i in 0..40_000usize {
            let (x, y) = ((rnd() * 16.0).floor() * 2.0 - 15.0, (rnd() * 16.0).floor() * 2.0 - 15.0);
            let mut noise = || ((0..12).map(|_| rnd()).sum::<f32>() - 6.0) * 0.3;
            let p = C32::new(x + noise(), y + noise());
            // 100 of every 1000 symbols turned by 12 degrees, one way and the other
            let a = match (i % 1000, i / 1000 % 2) {
                (500..=599, 0) => 12f32.to_radians(),
                (500..=599, _) => -12f32.to_radians(),
                _ => 0.0,
            };
            pts.push(p * C32::new(a.cos(), a.sin()) / SCALE);
            sent.push(Decision { x: x as i8, y: y as i8, q: 0 });
        }
        let wrong = |d: &[Decision]| d.iter().zip(&sent).filter(|(a, b)| (a.x, a.y) != (b.x, b.y)).count();
        let mut dec: Vec<Decision> = pts
            .iter()
            .map(|p| Decision { x: nearest(p.re * SCALE) as i8, y: nearest(p.im * SCALE) as i8, q: 0 })
            .collect();
        let plain = wrong(&dec);
        track(&pts, &vec![Decision::UNKNOWN; pts.len()], &mut dec);
        let tracked = wrong(&dec);
        assert!(plain > 2500, "{plain} wrong without the tracker");
        assert!(tracked * 10 < plain, "{plain} wrong without, {tracked} with the tracker");
    }
}
