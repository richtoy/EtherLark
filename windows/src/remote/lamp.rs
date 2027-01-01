//! Remote controls of lamps at 2.4 GHz: Lalumi / Brilliant LD201594. HackRF only.
//!
//! Measured from one such remote; nothing about it is published. It sends on 2450.1 MHz only, GFSK
//! with 1 Mbit/s and ±273 kHz. While a button is held it repeats one frame of 0.24 ms every 6 ms:
//!
//! ```text
//! 101010… (24 bits)  sync (32)  trailer (4)  0E  14 bytes, each lowest bit first       CRC-16
//!                                                ├ 5 number of the remote
//!                                                ├ switch: 1-4, 0 = all
//!                                                ├ counts the presses
//!                                                ├ command, value
//!                                                ├ 00 00 00 01
//!                                                └ sum of the 13 before it, + FF
//! ```
//!
//! The sync word may differ per remote (only one was seen), so it is not used: the length, the tail,
//! the sum and the CRC together are 64 known bits.

use super::protocols::Info;
use crate::dsp::C32;

/// Middle of the channel, Hz.
pub const FREQ: u64 = 2_450_100_000;
pub const NAME: &str = "Lalumi / Brilliant";
/// Distance of the two frequencies from the middle, Hz.
const SHIFT: f64 = 273e3;
/// Length of one frame, µs.
const FRAME: f64 = 240.0;
/// Bits from the length byte to the end of the CRC.
const BITS: usize = 8 * 15 + 16;

pub struct Frame {
    /// seconds from the first sample
    pub at: f64,
    pub level_db: f32,
    pub bytes: [u8; 14],
}

/// CRC-16 over bits in the order they are sent.
fn crc(bits: &[bool]) -> u16 {
    bits.iter().fold(0, |c: u16, &b| if (c >> 15 == 1) != b { c << 1 ^ 0x1021 } else { c << 1 })
}

fn parse(bits: &[bool]) -> Option<[u8; 14]> {
    let byte = |k: usize| (0..8).fold(0, |b, i| b | (bits[8 * k + i] as u8) << i);
    if byte(0) != 0x0E {
        return None;
    }
    let b: [u8; 14] = std::array::from_fn(|k| byte(k + 1));
    let sum = b[..13].iter().fold(0xFF, |s: u8, x| s.wrapping_add(*x));
    let sent = bits[120..BITS].iter().fold(0, |c, &b| c << 1 | b as u16);
    (b[9..13] == [0, 0, 0, 1] && b[13] == sum && crc(&bits[..120]) == sent).then_some(b)
}

/// All frames in the block.
pub fn find(iq: &[C32], rate: f64) -> Vec<Frame> {
    // power in steps of 4 µs, and its mean over five of them, which is steadier
    let n = ((rate * 4e-6) as usize).max(1);
    let power: Vec<f32> = iq.chunks_exact(n).map(|c| c.iter().map(|x| x.norm_sqr()).sum::<f32>() / c.len() as f32).collect();
    if power.len() < 100 {
        return Vec::new();
    }
    let smooth: Vec<f32> = power.windows(5).map(|w| w.iter().sum::<f32>() / 5.0).collect();
    let mut sorted = smooth.clone();
    let (_, noise, _) = sorted.select_nth_unstable_by(smooth.len() / 4, |a, b| a.total_cmp(b));
    // Wi-Fi is often there at the same time and hides the edges of a burst, if one looks just above
    // the noise. A remote that is stronger than the Wi-Fi stands out at a higher limit.
    let mut limit = *noise * 2.0;
    let loudest = smooth.iter().fold(0.0, |a: f32, p| a.max(*p));
    let mut out: Vec<Frame> = Vec::new();
    while limit < loudest {
        let mut start = None;
        for (k, p) in smooth.iter().enumerate() {
            match (*p > limit, start) {
                (true, None) => start = Some(k),
                (false, Some(s)) => {
                    start = None;
                    let us = (k - s) as f64 * n as f64 / rate * 1e6;
                    let at = (s * n) as f64 / rate;
                    if (FRAME * 0.75..FRAME * 1.5).contains(&us)
                        && !out.iter().any(|f| (f.at - at).abs() < FRAME * 1e-6)
                        && let Some(bytes) = read(&iq[s.saturating_sub(5) * n..((k + 10) * n).min(iq.len())], rate)
                    {
                        // without the edges
                        let (a, b) = (s + 5, k - 1);
                        let level = power[a..b].iter().sum::<f32>() / (b - a) as f32;
                        out.push(Frame { at, level_db: 10.0 * level.log10(), bytes });
                    }
                }
                _ => {}
            }
        }
        limit *= 2.0;
    }
    out.sort_by(|a, b| a.at.total_cmp(&b.at));
    out
}

/// Reads one burst. Its clock is good enough to count through from one end to the other, so only
/// the phase is tried.
fn read(iq: &[C32], rate: f64) -> Option<[u8; 14]> {
    let step = rate * 1e-6;
    // The middle between the two frequencies: the remote and the receiver are both a little off.
    let mut turn: Vec<f32> = iq.windows(2).map(|w| (w[1] * w[0].conj()).arg()).collect();
    turn.sort_by(f32::total_cmp);
    let middle = (turn[turn.len() / 8] + turn[turn.len() * 7 / 8]) / 2.0;
    // Which of the two frequencies is stronger during a bit? That uses all samples of the bit, and
    // reads weaker signals than looking at the frequency in its middle.
    let tone = |shift: f64| {
        let w = shift * std::f64::consts::TAU / rate + middle as f64;
        let mut sum = C32::new(0.0, 0.0);
        let mut sums = Vec::with_capacity(iq.len() + 1);
        sums.push(sum);
        for (k, x) in iq.iter().enumerate() {
            let (sin, cos) = (-w * k as f64).sin_cos();
            sum += x * C32::new(cos as f32, sin as f32);
            sums.push(sum);
        }
        sums
    };
    let (high, low) = (tone(SHIFT), tone(-SHIFT));
    let between = |s: &[C32], t: f64| {
        let (k, f) = (t as usize, t.fract() as f32);
        s[k] * (1.0 - f) + s[k + 1] * f
    };
    let mut bits = Vec::with_capacity(400);
    for phase in 0..8 {
        bits.clear();
        let mut t = phase as f64 / 8.0 * step;
        while t + step + 1.0 < high.len() as f64 {
            let strength = |s: &[C32]| (between(s, t + step) - between(s, t)).norm_sqr();
            bits.push(strength(&high) > strength(&low));
            t += step;
        }
        if let Some(b) = bits.windows(BITS).find_map(parse) {
            return Some(b);
        }
    }
    None
}

pub fn info(b: &[u8; 14]) -> Info {
    let (group, command, value) = (b[5], b[7], b[8]);
    let button = match command {
        0x31 => "All on".into(),
        0x38 => "All off".into(),
        // the four switches at the bottom, 1 to 4 from left to right; each has commands of its own
        0x34 | 0x35 | 0x3C | 0x3B => format!("On, switch {group}"),
        0x36 | 0x37 | 0x3E | 0x3D => format!("Off, switch {group}"),
        0x32 => "+".into(),
        0x3A => "−".into(),
        0x33 => "Sun (warmer)".into(),
        0x39 => "Snowflake (cooler)".into(),
        0x42 => "Sun (held)".into(),
        0x41 => "Snowflake (held)".into(),
        c => format!("{c:02X}"),
    };
    // The other buttons work on the lamps of the switch that was pressed last.
    let note = match command {
        0x31 | 0x38 => "all lamps".into(),
        0x34..=0x37 | 0x3B..=0x3E => String::new(),
        _ => {
            let place = if group == 0 { "all lamps".into() } else { format!("lamps of switch {group}") };
            if matches!(command, 0x32 | 0x3A) { format!("{place}, level {value} %") } else { place }
        }
    };
    Info {
        serial: Some(b[..5].iter().fold(0, |n, x| n << 8 | *x as u64)),
        button,
        counter: Some(b[6] as u32),
        note,
        // A held sun or snowflake counts on after 40 frames, without a pause: still one press.
        same: matches!(command, 0x41 | 0x42).then(|| b[..6].iter().chain(&b[7..9]).fold(0, |n, x| n << 8 | *x as u128)),
        sure: true,
        ..Default::default()
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// The bits of a frame, first one first, with an invented sync word.
    pub fn frame(number: [u8; 5], group: u8, counter: u8, command: u8, value: u8) -> Vec<bool> {
        let mut b = vec![0x0E];
        b.extend(number);
        b.extend([group, counter, command, value, 0, 0, 0, 1]);
        let sum = b[1..].iter().map(|x| *x as u32).sum::<u32>() + 0xFF;
        b.push(sum as u8);
        let low_first = |b: &[u8]| b.iter().flat_map(|x| (0..8).map(move |k| x >> k & 1 == 1)).collect::<Vec<_>>();
        let data = low_first(&b);
        // CRC as a long division: data and 16 zeros by x^16 + x^12 + x^5 + 1
        let mut d = data.clone();
        d.extend([false; 16]);
        for k in 0..data.len() {
            if d[k] {
                for j in [0, 4, 11, 16] {
                    d[k + j] ^= true;
                }
            }
        }
        let mut out: Vec<bool> = (0..24).map(|k| k % 2 == 0).collect();
        out.extend(low_first(&[0x12, 0x34, 0x56, 0x78]));
        out.extend([false, true, false, true]);
        out.extend(&data);
        out.extend(&d[data.len()..]);
        out
    }

    #[test]
    fn reads_the_fields() {
        let f = frame([0x11, 0x22, 0x33, 0x44, 0x55], 2, 0x2A, 0x3A, 65);
        // sum and CRC that a separate program, which read the real remote, gives for these fields
        let number = |b: &[bool]| b.iter().fold(0u32, |n, b| n << 1 | *b as u32);
        assert_eq!((f.len(), number(&f[172..180]), number(&f[180..])), (196, 0xA6u32.reverse_bits() >> 24, 0x6384));
        let b = f.windows(BITS).find_map(parse).unwrap();
        let i = info(&b);
        assert_eq!((i.serial, i.counter), (Some(0x11_2233_4455), Some(42)));
        assert_eq!((i.button.as_str(), i.note.as_str()), ("−", "lamps of switch 2, level 65 %"));
        for (switch, on, off) in [(1, 0x34, 0x36), (2, 0x35, 0x37), (3, 0x3C, 0x3E), (4, 0x3B, 0x3D)] {
            let name = |command| info(&frame([1; 5], switch, 1, command, 0).windows(BITS).find_map(parse).unwrap()).button;
            assert_eq!((name(on), name(off)), (format!("On, switch {switch}"), format!("Off, switch {switch}")));
        }
        // one wrong bit anywhere behind the trailer is noticed
        for k in 60..f.len() {
            let mut g = f.clone();
            g[k] ^= true;
            assert!(g.windows(BITS).find_map(parse).is_none(), "{k}");
        }
    }
}
