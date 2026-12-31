//! Pager transmitters, for the tests and the Microscope's examples. All messages are made up.

use super::bch;
use super::flex::{A_FIXED, SPEEDS};
use super::pocsag::{IDLE, SYNC};
use crate::dsp::C32;
use crate::explain::noise::Rng;

/// FM signal at `rate` from frequencies per symbol, with noise at an SNR measured in the
/// ±7 kHz channel. `ppm`: error of the sender's clock.
pub fn modulate(symbols: &[(f64, f64)], rate: f64, offset: f64, snr_db: f64, seed: u64) -> Vec<C32> {
    let mut rng = Rng(seed);
    let sigma = (10f64.powf(-snr_db / 10.0) * rate / 14_000.0 / 2.0).sqrt();
    let (mut out, mut phase, mut time, mut f) = (Vec::new(), 0.0f64, 0.0, 0.0);
    // real transmitters round the edges a little: a one-pole filter of 4 kHz
    let k = 1.0 - (-std::f64::consts::TAU * 4000.0 / rate).exp();
    for &(freq, seconds) in symbols {
        time += seconds;
        while (out.len() as f64) < time * rate {
            f += k * (freq - f);
            phase += std::f64::consts::TAU * (f + offset) / rate;
            out.push(C32::new(
                (phase.cos() + sigma * rng.gauss()) as f32,
                (phase.sin() + sigma * rng.gauss()) as f32,
            ));
        }
    }
    out
}

// ---------------------------------------------------------------- POCSAG

/// Bits of a message, 20 per word: `size` bits per character, lowest first.
fn pack(chars: impl Iterator<Item = u32>, size: u32, fill: &[u32]) -> Vec<u32> {
    let mut bits: Vec<u32> = chars.flat_map(|c| (0..size).map(move |i| c >> i & 1)).collect();
    while bits.len() % 20 != 0 {
        bits.push(fill[bits.len() % fill.len()]);
    }
    bits.chunks(20).map(|c| c.iter().fold(0, |v, b| v << 1 | b)).collect()
}
pub fn text(s: &str) -> Vec<u32> {
    pack(s.bytes().map(|b| b as u32), 7, &[0])
}
#[cfg(test)]
pub fn digits(s: &str) -> Vec<u32> {
    pack(s.bytes().map(|c| b"0123456789.U -][".iter().position(|&x| x == c).unwrap() as u32), 4, &[0, 0, 1, 1])
}

/// Frequencies and durations of a transmission of (address, function, message words).
pub fn transmission(baud: f64, items: &[(u32, u32, Vec<u32>)], invert: bool) -> Vec<(f64, f64)> {
    let mut words: Vec<u32> = Vec::new();
    for (address, function, body) in items {
        while words.len() % 16 / 2 != (address & 7) as usize {
            words.push(IDLE);
        }
        words.push(bch::encode((address >> 3) << 2 | function));
        words.extend(body.iter().map(|b| bch::encode(1 << 20 | b)));
    }
    words.push(IDLE);
    while words.len() % 16 != 0 {
        words.push(IDLE);
    }
    let mut stream = vec![0xAAAA_AAAA; 18];
    for batch in words.chunks(16) {
        stream.push(SYNC);
        stream.extend(batch);
    }
    stream
        .iter()
        .flat_map(|w| (0..32).rev().map(move |i| w >> i & 1 == 1))
        .map(|b| (if b != invert { -4500.0 } else { 4500.0 }, 1.0 / baud))
        .collect()
}

// ---------------------------------------------------------------- FLEX

pub fn word(info: u32) -> u32 {
    bch::encode(info.reverse_bits() >> 11).reverse_bits()
}
/// Fills in the lowest four bits so that the word adds up to 15.
pub fn summed(w: u32) -> u32 {
    let s: u32 = (1..6).map(|i| w >> (4 * i) & 0xF).sum();
    w | (0xF - (s & 0xF))
}

/// A text message body: header, signature, characters.
pub fn text_words(text: &str, piece: u32, more: bool, number: u32) -> Vec<u32> {
    let mut c: Vec<u32> = text.bytes().map(|b| b as u32).collect();
    if piece == 3 {
        c.insert(0, !c.iter().sum::<u32>() & 0x7F);
    }
    while c.len() % 3 != 0 {
        c.push(3);
    }
    let mut w = vec![(more as u32) << 10 | piece << 11 | number << 13];
    w.extend(c.chunks(3).map(|c| c[0] | c[1] << 7 | c[2] << 14));
    let sum: u32 = w.iter().map(|x| (x & 0xFF) + (x >> 8 & 0xFF) + (x >> 16)).sum();
    w[0] |= !sum & 0x3FF;
    w
}

/// What unused words hold: 0 and all ones in turn, which keeps the signal alternating.
pub fn filling() -> Vec<u32> {
    (0..88).map(|k| if k % 2 == 0 { 0 } else { 0x1F_FFFF }).collect()
}

/// Puts (address words, vector type, extra vector bits, body) into the 88 words of a phase.
pub fn layout(items: &[(Vec<u32>, u32, u32, Vec<u32>)]) -> Vec<u32> {
    let slots: usize = items.iter().map(|i| i.0.len()).sum();
    let first = 3; // block information, date, time
    let vectors = first + slots;
    let mut next = vectors + slots;
    let mut w = filling();
    w[0] = summed((first as u32 - 1) << 8 | (vectors as u32) << 10);
    w[1] = summed(1 << 4 | ((2026 - 1994) & 31) << 7 | 28 << 12 | 12 << 17);
    w[2] = summed(2 << 4 | 13 << 7 | 37 << 12 | 4 << 18);
    let mut i = first;
    for (address, kind, extra, body) in items {
        w[i..i + address.len()].copy_from_slice(address);
        let v = i - first + vectors;
        let mut v_word = kind << 4 | extra;
        if !body.is_empty() {
            let inline = address.len() - 1;
            w[v + 1..v + 1 + inline].copy_from_slice(&body[..inline]);
            let n = if *kind == 5 { body.len() } else { body.len() - 1 };
            v_word |= (next as u32) << 7 | (n as u32) << 14;
            w[next..next + body.len() - inline].copy_from_slice(&body[inline..]);
            next += body.len() - inline;
        }
        w[v] = summed(v_word);
        i += address.len();
    }
    w
}

/// Frequencies and durations of a frame. `phases`: 1, 2 or 4 lists of 88 words.
pub fn frame(speed: usize, cycle: u32, number: u32, phases: &[Vec<u32>], invert: bool) -> Vec<(f64, f64)> {
    let (code, baud, levels) = SPEEDS[speed];
    let mut bits: Vec<bool> = Vec::new();
    let mut put = |v: u32, n: u32| bits.extend((0..n).rev().map(|i| v >> i & 1 == 1));
    put(0xAAAA_AAAA, 32);
    put((code as u32) << 16 | A_FIXED, 32);
    put(0x5555, 16);
    put(!((code as u32) << 16 | A_FIXED), 32);
    put(word(summed(cycle << 4 | number << 8)).reverse_bits(), 32);
    let high = |b: bool| if b { 4800.0 } else { -4800.0 };
    let mut out: Vec<(f64, f64)> = bits.iter().map(|&b| (high(b), 1.0 / 1600.0)).collect();
    let sym = 1.0 / baud as f64;
    for k in 0..baud / 40 {
        out.push((high(k % 2 == 0), sym));
    }
    let words: Vec<Vec<u32>> = phases.iter().map(|p| p.iter().map(|&w| word(w)).collect()).collect();
    for block in 0..11 {
        for k in 0..256 {
            let bit = |p: usize| words[p][block * 8 + k % 8] >> (k / 8) & 1 == 1;
            for pair in 0..(baud / 1600) as usize {
                out.push((
                    match levels {
                        2 => high(bit(pair)),
                        _ => match (bit(2 * pair), bit(2 * pair + 1)) {
                            (true, false) => 4800.0,
                            (true, true) => 1600.0,
                            (false, true) => -1600.0,
                            (false, false) => -4800.0,
                        },
                    },
                    sym,
                ));
            }
        }
    }
    if invert {
        out.iter_mut().for_each(|s| s.0 = -s.0);
    }
    out
}
