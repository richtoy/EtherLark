//! A small Wi-Fi transmitter: makes the packets that the automatic tests decode and that the
//! Microscope of the Windows app takes apart. Nothing here is ever sent.
//!
//! ```text
//!  beacon_psdu ─▶ bytes ─▶ ofdm_packet ─▶ samples ─▶ channel ─▶ as an antenna would hear them
//!  (name, address)        (preamble, coding, 52 carriers)      (echo, frequency error, noise)
//! ```

use crate::C32;
use crate::ofdm::{
    FFT64, LTF, PILOT_K, PILOT_V, bin, conv_encode, data_k, interleaver, pilot_polarity,
    rate_from_bits,
};
use crate::wifi::crc32;

/// A beacon: the packet with which a network tells its name. With checksum.
pub fn beacon_psdu(ssid: &str, bssid: [u8; 6], channel: u8) -> Vec<u8> {
    let mut f = vec![0x80, 0x00, 0x00, 0x00];
    f.extend_from_slice(&[0xFF; 6]);
    f.extend_from_slice(&bssid);
    f.extend_from_slice(&bssid);
    f.extend_from_slice(&[0x10, 0x00]); // sequence
    f.extend_from_slice(&[0; 8]); // timestamp
    f.extend_from_slice(&100u16.to_le_bytes());
    f.extend_from_slice(&0x0411u16.to_le_bytes()); // ESS + privacy
    f.push(0);
    f.push(ssid.len() as u8);
    f.extend_from_slice(ssid.as_bytes());
    f.extend_from_slice(&[1, 4, 0x82, 0x84, 0x8B, 0x96]);
    f.extend_from_slice(&[3, 1, channel]);
    // RSN: WPA2-PSK
    f.extend_from_slice(&[
        48, 20, 1, 0, 0x00, 0x0F, 0xAC, 4, 1, 0, 0x00, 0x0F, 0xAC, 4, 1, 0, 0x00, 0x0F, 0xAC,
        2, 0, 0,
    ]);
    let crc = crc32(&f);
    f.extend_from_slice(&crc.to_le_bytes());
    f
}

/// Bits of one carrier as a point (802.11's Gray mapping).
fn map(bits: &[u8], bpsc: usize) -> C32 {
    let lvl = |b: &[u8]| -> f32 {
        match b.len() {
            1 => {
                if b[0] == 1 {
                    1.0
                } else {
                    -1.0
                }
            }
            2 => match (b[0], b[1]) {
                (0, 0) => -3.0,
                (0, 1) => -1.0,
                (1, 1) => 1.0,
                _ => 3.0,
            },
            _ => match (b[0], b[1], b[2]) {
                (0, 0, 0) => -7.0,
                (0, 0, 1) => -5.0,
                (0, 1, 1) => -3.0,
                (0, 1, 0) => -1.0,
                (1, 1, 0) => 1.0,
                (1, 1, 1) => 3.0,
                (1, 0, 1) => 5.0,
                _ => 7.0,
            },
        }
    };
    match bpsc {
        1 => C32::new(lvl(&bits[..1]), 0.0),
        2 => C32::new(lvl(&bits[..1]), lvl(&bits[1..2])) / std::f32::consts::SQRT_2,
        4 => C32::new(lvl(&bits[..2]), lvl(&bits[2..4])) / 10f32.sqrt(),
        _ => C32::new(lvl(&bits[..3]), lvl(&bits[3..6])) / 42f32.sqrt(),
    }
}

fn ifft64(f: &[C32; 64]) -> [C32; 64] {
    let mut b = *f;
    for v in b.iter_mut() {
        *v = v.conj();
    }
    FFT64.with(|p| p.process(&mut b));
    for v in b.iter_mut() {
        *v = v.conj() / 8.0;
    }
    b
}

fn symbol(data: &[C32], polarity: f32, out: &mut Vec<C32>) {
    let mut f = [C32::new(0.0, 0.0); 64];
    for (d, &v) in data.iter().enumerate() {
        f[bin(data_k(d))] = v;
    }
    for (p, &k) in PILOT_K.iter().enumerate() {
        f[bin(k)] = C32::new(PILOT_V[p] * polarity, 0.0);
    }
    let t = ifft64(&f);
    out.extend_from_slice(&t[48..]);
    out.extend_from_slice(&t);
}

fn puncture(c: &[u8], punct: u8) -> Vec<u8> {
    match punct {
        2 => c.chunks(4).flat_map(|g| g[..3].to_vec()).collect(),
        3 => c
            .chunks(6)
            .flat_map(|g| vec![g[0], g[1], g[2], g[5]])
            .collect(),
        _ => c.to_vec(),
    }
}

/// A legacy OFDM packet (preamble, L-SIG, data) at 20 MS/s.
pub fn ofdm_packet(psdu: &[u8], mbps: u8) -> Vec<C32> {
    let rate_bits = |m: u8| -> [u8; 4] {
        match m {
            6 => [1, 1, 0, 1],
            9 => [1, 1, 1, 1],
            12 => [0, 1, 0, 1],
            18 => [0, 1, 1, 1],
            24 => [1, 0, 0, 1],
            36 => [1, 0, 1, 1],
            48 => [0, 0, 0, 1],
            _ => [0, 0, 1, 1],
        }
    };
    let rb = rate_bits(mbps);
    let rate = rate_from_bits(rb).unwrap();
    let pp = pilot_polarity();
    let mut out = Vec::new();
    // STF
    let mut s = [C32::new(0.0, 0.0); 64];
    let stf_k = [
        (-24, 1.0),
        (-20, -1.0),
        (-16, 1.0),
        (-12, -1.0),
        (-8, -1.0),
        (-4, 1.0),
        (4, -1.0),
        (8, -1.0),
        (12, 1.0),
        (16, 1.0),
        (20, 1.0),
        (24, 1.0),
    ];
    for (k, v) in stf_k {
        s[bin(k)] = C32::new(v, v) * (13f32 / 6.0).sqrt();
    }
    let st = ifft64(&s);
    for n in 0..160 {
        out.push(st[n % 64]);
    }
    // LTF
    let mut l = [C32::new(0.0, 0.0); 64];
    for (i, &v) in LTF.iter().enumerate() {
        l[bin(i as i32 - 26)] = C32::new(v as f32, 0.0);
    }
    let lt = ifft64(&l);
    out.extend_from_slice(&lt[32..]);
    out.extend_from_slice(&lt);
    out.extend_from_slice(&lt);
    // L-SIG
    let mut sig = vec![rb[0], rb[1], rb[2], rb[3], 0];
    sig.extend((0..12).map(|i| ((psdu.len() >> i) & 1) as u8));
    let par = sig.iter().fold(0, |a, &b| a ^ b);
    sig.push(par);
    sig.extend([0u8; 6]);
    let coded = conv_encode(&sig);
    let perm = interleaver(48, 1);
    let mut tx = vec![0u8; 48];
    for k in 0..48 {
        tx[perm[k]] = coded[k];
    }
    let d: Vec<C32> = tx.iter().map(|&b| map(&[b], 1)).collect();
    symbol(&d, pp[0], &mut out);
    // DATA
    let mut bits = vec![0u8; 16];
    for &b in psdu {
        bits.extend((0..8).map(|k| (b >> k) & 1));
    }
    bits.extend([0u8; 6]);
    let nsym = bits.len().div_ceil(rate.dbps);
    bits.resize(nsym * rate.dbps, 0);
    let mut st: u8 = 0b101_1101;
    let tail_at = 16 + 8 * psdu.len();
    for (n, b) in bits.iter_mut().enumerate() {
        let fb = ((st >> 6) ^ (st >> 3)) & 1;
        st = ((st << 1) | fb) & 0x7F;
        *b ^= fb;
        if (tail_at..tail_at + 6).contains(&n) {
            *b = 0;
        }
    }
    let coded = puncture(&conv_encode(&bits), rate.punct);
    let perm = interleaver(rate.cbps, rate.bpsc);
    for i in 0..nsym {
        let c = &coded[i * rate.cbps..(i + 1) * rate.cbps];
        let mut tx = vec![0u8; rate.cbps];
        for k in 0..rate.cbps {
            tx[perm[k]] = c[k];
        }
        let d: Vec<C32> = tx.chunks(rate.bpsc).map(|b| map(b, rate.bpsc)).collect();
        symbol(&d, pp[(1 + i) % 127], &mut out);
    }
    out
}

/// With silence before/after, a frequency offset, a two-path channel and noise.
pub fn channel(sig: &[C32], cfo_hz: f32, snr_db: f32, seed: u32) -> Vec<C32> {
    let mut x = vec![C32::new(0.0, 0.0); 1000];
    x.extend_from_slice(sig);
    x.extend(vec![C32::new(0.0, 0.0); 1000]);
    let echo: Vec<C32> = (0..x.len())
        .map(|n| {
            if n >= 3 {
                x[n - 3] * C32::new(0.25, -0.15)
            } else {
                C32::new(0.0, 0.0)
            }
        })
        .collect();
    let p: f32 = sig.iter().map(|v| v.norm_sqr()).sum::<f32>() / sig.len() as f32;
    let sigma = (p / 10f32.powf(snr_db / 10.0) / 2.0).sqrt();
    let mut s = seed;
    let mut g = || {
        s = s.wrapping_mul(1103515245).wrapping_add(12345);
        let u1 = ((s >> 8) as f32 / (1 << 24) as f32).max(1e-7);
        s = s.wrapping_mul(1103515245).wrapping_add(12345);
        let u2 = (s >> 8) as f32 / (1 << 24) as f32;
        (-2.0 * u1.ln()).sqrt() * (std::f32::consts::TAU * u2).cos()
    };
    x.iter()
        .zip(&echo)
        .enumerate()
        .map(|(n, (a, e))| {
            (a + e) * C32::from_polar(1.0, std::f32::consts::TAU * cfo_hz * n as f32 / 20e6)
                + C32::new(g() * sigma, g() * sigma)
        })
        .collect()
}
