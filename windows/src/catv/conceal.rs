//! Fills short holes in decoded sound from what is around them.
//!
//! From each side the sound is continued with the stretch that fits it best a little further away
//! (the pitch repeats), and the two continuations are blended across the hole. Silence would be
//! heard as a click; this mostly isn't, up to some 30 ms.

/// Samples compared when looking for the best fit (8 ms at 48 kHz).
const TEMPLATE: usize = 384;
/// Shortest and longest repeat, 2.5 and 33 ms.
const LAG: std::ops::Range<usize> = 120..1600;
/// Blend from the sound into its continuation.
const EDGE: usize = 64;
/// Frames needed on a side to continue the sound from it.
pub const CONTEXT: usize = TEMPLATE + LAG.end;
/// From here on into a longer hole the sound fades out (30 ms), over the same length again.
const HOLD: usize = 1440;

/// The repeat after which the frames next to `at` come again, `dir` = -1 looking back from it,
/// 1 looking ahead. `limit` is the first or last frame that may be used.
fn best_lag(x: &[[f32; 2]], at: usize, dir: isize) -> Option<usize> {
    let mono = |i: isize| x.get(i as usize).map_or(0.0, |f| f[0] + f[1]);
    // the template's k-th frame counted away from the hole
    let pos = |k: usize| if dir < 0 { at as isize - 1 - k as isize } else { at as isize + k as isize };
    let room = if dir < 0 { at } else { x.len().saturating_sub(at) };
    if room < TEMPLATE + LAG.start {
        return None;
    }
    let last = LAG.end.min(room - TEMPLATE);
    // coarse (every 2nd lag, every 4th frame), then fine around the best
    let score = |lag: usize, step: usize| {
        let (mut xy, mut yy) = (0.0f32, 1e-9f32);
        for k in (0..TEMPLATE).step_by(step) {
            let (a, b) = (mono(pos(k)), mono(pos(k + lag)));
            xy += a * b;
            yy += b * b;
        }
        xy / yy.sqrt()
    };
    let max = |r: &mut dyn Iterator<Item = usize>, step| r.map(|l| (l, score(l, step))).max_by(|a, b| a.1.total_cmp(&b.1)).map(|m| m.0);
    let c = max(&mut (LAG.start..last).step_by(2), 4)?;
    max(&mut (c.saturating_sub(2).max(LAG.start)..(c + 3).min(last)), 1)
}

/// Replaces the frames `a..b` of `x`.
pub fn fill(x: &mut [[f32; 2]], a: usize, b: usize) {
    let b = b.min(x.len());
    if a >= b {
        return;
    }
    let n = b - a;
    let (back, ahead) = (best_lag(x, a, -1), best_lag(x, b, 1));
    // d = distance from the edge into the hole (negative: outside it)
    let from_left = |x: &[[f32; 2]], lag: usize, i: usize| x[if i < a { i - lag } else { a - lag + (i - a) % lag }];
    let from_right = |x: &[[f32; 2]], lag: usize, i: usize| x[if i >= b { i + lag } else { b - 1 + lag - (b - 1 - i) % lag }];
    let fade = |d: usize| 1.0 - (d.saturating_sub(HOLD) as f32 / HOLD as f32).min(1.0);
    let mut new = vec![[0.0f32; 2]; n];
    for (k, out) in new.iter_mut().enumerate() {
        let i = a + k;
        // share of the right-hand continuation
        let w = match (back, ahead) {
            (Some(_), Some(_)) => (k as f32 + 0.5) / n as f32,
            (Some(_), None) => 0.0,
            _ => 1.0,
        };
        let l = back.map_or([0.0; 2], |g| from_left(x, g, i));
        let r = ahead.map_or([0.0; 2], |g| from_right(x, g, i));
        let (gl, gr) = ((1.0 - w) * fade(k), w * fade(n - 1 - k));
        *out = [l[0] * gl + r[0] * gr, l[1] * gl + r[1] * gr];
    }
    // the edges, from copies of the sound just outside
    let mix = |p: [f32; 2], q: [f32; 2], w: f32| [p[0] + (q[0] - p[0]) * w, p[1] + (q[1] - p[1]) * w];
    if let Some(g) = back {
        let e: Vec<_> = (a - EDGE..a).map(|i| from_left(x, g, i)).collect();
        for (k, q) in e.into_iter().enumerate() {
            x[a - EDGE + k] = mix(x[a - EDGE + k], q, (k + 1) as f32 / (EDGE + 1) as f32);
        }
    }
    if let Some(g) = ahead {
        let e: Vec<_> = (b..b + EDGE).map(|i| from_right(x, g, i)).collect();
        for (k, q) in e.into_iter().enumerate() {
            x[b + k] = mix(q, x[b + k], (k + 1) as f32 / (EDGE + 1) as f32);
        }
    }
    x[a..b].copy_from_slice(&new);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tone_goes_on_through_the_hole() {
        let tone = |i: usize| {
            let v = (i as f32 * 0.0573).sin() * 0.5;
            [v, -0.5 * v]
        };
        let good: Vec<_> = (0..9600).map(tone).collect();
        let mut x = good.clone();
        x[4000..4700].fill([0.9, 0.9]);
        // mono is what is compared, so the two channels must not cancel
        fill(&mut x, 4000, 4700);
        let err = x.iter().zip(&good).map(|(a, b)| (a[0] - b[0]).abs()).fold(0.0, f32::max);
        assert!(err < 0.05, "largest error {err}");
    }

    #[test]
    fn works_at_the_ends() {
        for (a, b, n) in [(0, 500, 6000), (5600, 6000, 6000), (100, 5900, 6000), (0, 10, 10)] {
            let mut x = vec![[0.1f32; 2]; n];
            fill(&mut x, a, b);
            assert!(x.iter().all(|f| f[0].abs() <= 0.11));
        }
    }
}
