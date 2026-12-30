//! Reading codes from a train of pulses.
//!
//! Nearly all these remotes use *pulse width* coding. A bit is one "on" and one "off" time, a
//! short and a long one, and the order says whether it is 0 or 1:
//!
//! ```text
//! on-first (OnOff)          ┌─┐     ┌────┐        off-first (OffOn)      ┌─┐    ┌─┐  ┌────┐
//!                           │ │     │    │                               │ │    │ │  │    │
//!                        ───┘ └─────┘    └──                          ───┘ └────┘ └──┘    └──
//!                           │   0  │   1  │                            start│   1  │   0   │
//! ```
//!
//! A frame is a *lead* (a long silence, often with a start pulse), the bits, and silence again.
//! [`Pwm`] describes one such format, [`Pwm::read`] looks for it at one place in the train.
//!
//! A few formats use Manchester code instead: every bit has a change of level in its middle.
//! [`chips`] and [`manchester`] read those.
//!
//! All times are in microseconds.

/// A stretch of the signal without a change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pulse {
    pub on: bool,
    pub us: f32,
    /// seconds since the start of the signal
    pub at: f64,
}

/// A silence longer than this ends every frame.
pub const LONG: f32 = 1e9;

/// One pulse of a lead: level, shortest, longest.
pub type Span = (bool, f32, f32);
pub const ON: bool = true;
pub const OFF: bool = false;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Order {
    /// a bit is on, then off. The off time of the last bit runs into the silence.
    OnOff,
    /// a bit is off, then on. So a start pulse has to come first.
    OffOn,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Last {
    /// the pulse before the silence is the last bit
    Bit,
    /// it is a stop pulse, without meaning
    Stop,
    /// a stop pulse, and the next frame can follow without a silence
    StopThenNext,
}

/// A pulse width format.
#[derive(Clone, Copy, Debug)]
pub struct Pwm {
    pub order: Order,
    /// first and second half of a 0
    pub zero: (f32, f32),
    pub one: (f32, f32),
    /// what comes directly before the first bit
    pub lead: &'static [Span],
    pub last: Last,
    /// possible numbers of bits, smallest first
    pub bits: &'static [usize],
    /// normal silence after a frame, 0 = varies
    pub gap: f32,
    /// smallest and largest clock period relative to the times above. Cheap remotes set it with a resistor.
    pub clock: (f32, f32),
}

/// Bits as read, before their contents were checked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// the last bit received is bit 0
    pub data: u128,
    pub bits: usize,
    /// index of the first pulse and of the one after the last
    pub first: usize,
    pub end: usize,
    /// measured length of the short pulse over the nominal one
    pub clock: f32,
    /// how badly the times fit: 0 = perfect
    pub misfit: f32,
}

fn off_by(a: f32, b: f32) -> f32 {
    (a / b).ln().abs()
}

impl Pwm {
    /// Reads a frame whose lead starts at pulse `i`.
    pub fn read(&self, p: &[Pulse], i: usize) -> Option<Frame> {
        for (k, &(on, min, max)) in self.lead.iter().enumerate() {
            let q = p.get(i + k)?;
            if q.on != on || q.us < min || q.us > max {
                return None;
            }
        }
        let start = i + self.lead.len();
        let first_on = self.order == Order::OnOff;
        let pair = |n: usize| {
            let a = p.get(start + 2 * n)?;
            let b = p.get(start + 2 * n + 1).map_or(LONG, |b| b.us);
            (a.on == first_on).then_some((a.us, b))
        };

        // When both bits take equally long, the first four measure the clock of this remote.
        let (len0, len1) = (self.zero.0 + self.zero.1, self.one.0 + self.one.1);
        let clock = if (len0 - len1).abs() < 0.02 * len0 {
            let mut sum = 0.0;
            for n in 0..4 {
                let (a, b) = pair(n)?;
                sum += a + b;
            }
            sum / (4.0 * len0)
        } else {
            1.0
        };
        if clock < self.clock.0 || clock > self.clock.1 {
            return None;
        }

        // the half in which 0 and 1 differ most decides
        let by_second = (self.zero.1 - self.one.1).abs() > (self.zero.0 - self.one.0).abs() * 1.01;
        let short = self.zero.0.min(self.zero.1).min(self.one.0).min(self.one.1) * clock;
        let spread = (self.zero.0 - self.one.0).abs().max((self.zero.1 - self.one.1).abs()) * clock;
        let longest = self.zero.1.max(self.one.1) * clock;
        let tol = 0.33 * spread + 25.0;
        let most = *self.bits.last()?;
        let (mut data, mut n, mut err) = (0u128, 0usize, 0.0f32);
        let mut end = start;
        while n < most {
            let Some((a, b)) = pair(n) else { break };
            let pick = |second: bool| {
                let (x, z, o) = if second { (b, self.zero.1, self.one.1) } else { (a, self.zero.0, self.one.0) };
                (x / clock - o).abs() < (x / clock - z).abs()
            };
            let silence = self.order == Order::OnOff && b > longest + tol;
            let one = pick(by_second && !silence);
            let want = if one { self.one } else { self.zero };
            let (ea, eb) = (a - want.0 * clock, b - want.1 * clock);
            if ea.abs() > tol {
                break;
            }
            if eb.abs() > tol {
                // the last off time runs into whatever follows
                if self.order == Order::OnOff && self.last == Last::Bit && self.bits.contains(&(n + 1)) {
                    data = data << 1 | one as u128;
                    n += 1;
                    end = start + 2 * n - 1;
                }
                break;
            }
            err += ea * ea + eb * eb;
            data = data << 1 | one as u128;
            n += 1;
            end = start + 2 * n;
        }
        if !self.bits.contains(&n) {
            return None;
        }
        if self.order == Order::OnOff && self.last == Last::Bit && n == most {
            // one more bit of the same kind: a longer format
            let fits = |x: f32, y: f32| (x - y * clock).abs() < tol;
            let bit = |a, b, w: (f32, f32)| fits(a, w.0) && fits(b, w.1);
            if end == start + 2 * n && pair(n).is_some_and(|(a, b)| bit(a, b, self.zero) || bit(a, b, self.one)) {
                return None;
            }
        }
        // The frame must really end here: otherwise this is a piece of something longer.
        let mut after = p.get(end);
        if self.order == Order::OnOff && self.last != Last::Bit {
            after = p.get(end + 1);
            let least = if self.last == Last::Stop { longest + tol } else { short };
            if p.get(end).is_none_or(|q| !q.on) || after.is_some_and(|q| q.us < least) {
                return None;
            }
            end += 1;
        }
        if self.order == Order::OffOn && after.is_some_and(|q| q.us < longest + tol) && n < 80 {
            return None;
        }
        let mut misfit = (err / (2 * n) as f32).sqrt() / short;
        // a clock that is off counts, but less for remotes that are known to vary
        misfit += off_by(clock, 1.0) * if self.clock.1 > 1.3 { 0.25 } else { 1.0 };
        if self.gap > 0.0 {
            // the silence on either side; the first and last one of a transmission are longer
            let silence = |q: Option<&Pulse>| q.filter(|q| !q.on && q.us < 80_000.0).map(|q| off_by(q.us / clock, self.gap));
            let best = [silence(p.get(i)), silence(after)].into_iter().flatten().fold(f32::MAX, f32::min);
            misfit += if best == f32::MAX { 0.15 } else { best.min(1.0) * 0.6 };
        }
        Some(Frame { data, bits: n, first: i, end, clock, misfit })
    }
}

/// Cuts pulses into pieces of one clock period ("chips"), from pulse `i` until one doesn't fit.
/// Returns the chips, the index of the first pulse that didn't fit, and the misfit.
pub fn chips(p: &[Pulse], i: usize, te: f32, most: u32, limit: usize) -> (Vec<bool>, usize, f32) {
    let (mut out, mut err, mut k) = (Vec::new(), 0.0f32, i);
    while let Some(q) = p.get(k) {
        let n = (q.us / te).round();
        let e = q.us - n * te;
        if n < 1.0 || n > most as f32 || e.abs() > 0.38 * te + 10.0 || out.len() >= limit {
            break;
        }
        err += e * e;
        out.extend(std::iter::repeat_n(q.on, n as usize));
        k += 1;
    }
    let n = (k - i).max(1) as f32;
    (out, k, (err / n).sqrt() / te)
}

/// Manchester bits from chips: off→on is 1, on→off is 0. Stops at a pair without a change.
pub fn manchester(chips: &[bool]) -> Vec<bool> {
    chips.chunks_exact(2).take_while(|c| c[0] != c[1]).map(|c| c[1]).collect()
}

/// Bits to a number, the first one highest.
pub fn number(bits: &[bool]) -> u128 {
    bits.iter().fold(0, |n, &b| n << 1 | b as u128)
}

/// The lowest `n` bits in opposite order.
pub fn reverse(x: u128, n: usize) -> u128 {
    (0..n).fold(0, |r, k| r << 1 | x >> k & 1)
}

/// Every run of pulses that a Manchester format with half-bit time `te` could hold: index of the
/// first pulse, index after the last, chips, misfit. The run includes one chip of the pulse
/// before and of the one after it, because the silence around a frame can hold half a bit.
pub fn runs(p: &[Pulse], te: f32, least: usize) -> Vec<(usize, usize, Vec<bool>, f32)> {
    let (mut out, mut i) = (Vec::new(), 1);
    while i < p.len() {
        let (mut c, end, err) = chips(p, i, te, 2, usize::MAX);
        if c.len() >= least {
            c.insert(0, p[i - 1].on);
            c.extend(p.get(end).map(|q| q.on));
            out.push((i, end, c, err));
        }
        i = end.max(i) + 1;
    }
    out
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Pulses from (level, µs), joining neighbours of the same level.
    pub fn train(t: &[(bool, f32)]) -> Vec<Pulse> {
        let (mut out, mut at): (Vec<Pulse>, f64) = (Vec::new(), 0.0);
        for &(on, us) in t {
            match out.last_mut() {
                Some(q) if q.on == on => q.us += us,
                _ => out.push(Pulse { on, us, at }),
            }
            at += us as f64 * 1e-6;
        }
        out
    }

    const SIMPLE: Pwm = Pwm {
        order: Order::OnOff,
        zero: (300.0, 900.0),
        one: (900.0, 300.0),
        lead: &[(OFF, 3000.0, LONG)],
        last: Last::Stop,
        bits: &[8],
        gap: 9000.0,
        clock: (0.5, 1.5),
    };

    fn simple(byte: u8, clock: f32) -> Vec<(bool, f32)> {
        let mut t = vec![(OFF, 9000.0 * clock)];
        for k in (0..8).rev() {
            let (a, b) = if byte >> k & 1 == 1 { SIMPLE.one } else { SIMPLE.zero };
            t.extend([(ON, a * clock), (OFF, b * clock)]);
        }
        t.extend([(ON, 300.0 * clock), (OFF, 9000.0 * clock)]);
        t
    }

    #[test]
    fn reads_all_bytes_at_any_clock() {
        for byte in 0..=255u8 {
            for clock in [0.6, 1.0, 1.4] {
                let f = SIMPLE.read(&train(&simple(byte, clock)), 0).unwrap();
                assert_eq!((f.data, f.bits), (byte as u128, 8));
                assert!((f.clock - clock).abs() < 0.01);
            }
        }
        assert!(SIMPLE.read(&train(&simple(5, 2.0)), 0).is_none());
    }

    #[test]
    fn refuses_a_cut_or_longer_frame() {
        let t = simple(0xA5, 1.0);
        let mut cut = t.clone();
        cut.drain(3..5);
        assert!(SIMPLE.read(&train(&cut), 0).is_none());
        let mut long = t.clone();
        long.splice(1..1, [(ON, 300.0), (OFF, 900.0)]);
        // nine bits
        assert!(SIMPLE.read(&train(&long), 0).is_none());
    }

    #[test]
    fn manchester_bits() {
        // 1 0 0 1: off on, on off, on off, off on
        let p = train(&[(ON, 9e3), (OFF, 500.0), (ON, 1000.0), (OFF, 500.0), (ON, 500.0), (OFF, 1000.0), (ON, 500.0), (OFF, 9e3)]);
        let (c, end, err) = chips(&p, 1, 500.0, 2, 99);
        assert_eq!((c.len(), end), (8, 7));
        assert!(err < 0.01);
        assert_eq!(number(&manchester(&c)), 0b1001);
        assert_eq!(reverse(0b1101, 4), 0b1011);
    }
}
