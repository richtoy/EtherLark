//! A small Wi-Fi transmitter: makes the packets that the automatic tests decode and that the
//! Microscope of the Windows app takes apart. Nothing here is ever sent.
//!
//! ```text
//!  beacon_psdu ─▶ bytes ─▶ ofdm_packet ─▶ samples ─▶ channel ─▶ as an antenna would hear them
//!  (name, address)        (preamble, coding, 52 carriers)      (echo, frequency error, noise)
//! ```
//!
//! [`dsss_packet`] does the same for the older 802.11b, and [`adv_pdu`] with [`ble_signal`] for a
//! Bluetooth advertisement, and [`piconet_signal`] for two devices with a Bluetooth connection.

use crate::C32;
use crate::{bleconn, btclassic, logitech};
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

// ------------------------------------------------------------------ 802.11b

/// Scrambler matching the receiver's descrambler (`wifi::Descrambler`).
struct Scrambler(u8);
impl Scrambler {
    fn bit(&mut self, b: u8) -> u8 {
        let out = b ^ ((self.0 >> 3) & 1) ^ ((self.0 >> 6) & 1);
        self.0 = ((self.0 << 1) | out) & 0x7F;
        out
    }
}

fn header_bits(signal: u8, service: u8, length: u16) -> Vec<u8> {
    let mut b: Vec<u8> = (0..8).map(|k| (signal >> k) & 1).collect();
    b.extend((0..8).map(|k| (service >> k) & 1));
    b.extend((0..16).map(|k| ((length >> k) & 1) as u8));
    let mut reg: u16 = 0xFFFF;
    for &x in &b {
        let fb = ((reg >> 15) as u8 & 1) ^ x;
        reg <<= 1;
        if fb != 0 {
            reg ^= 0x1021;
        }
    }
    let crc = !reg;
    b.extend((0..16).map(|i| ((crc >> (15 - i)) & 1) as u8));
    b
}

/// A 1 or 2 Mbit/s long-preamble DSSS packet at 20 MS/s, with carrier offset `cfo_hz`,
/// a fractional start delay, noise at `snr_db` (per sample, over 20 MHz) and silence around.
pub fn dsss_packet(
    psdu: &[u8],
    rate2: bool,
    cfo_hz: f64,
    snr_db: f64,
    delay: f64,
    seed: u64,
) -> Vec<C32> {
    let mut bits: Vec<u8> = vec![1; 128];
    bits.extend((0..16).map(|k| ((0xF3A0u16 >> k) & 1) as u8));
    let signal = if rate2 { 0x14 } else { 0x0A };
    let len_us = if rate2 {
        psdu.len() * 4
    } else {
        psdu.len() * 8
    } as u16;
    bits.extend(header_bits(signal, 0, len_us));
    let hdr_end = bits.len();
    for &byte in psdu {
        bits.extend((0..8).map(|k| (byte >> k) & 1));
    }
    let mut s = Scrambler(0x6C);
    let sb: Vec<u8> = bits.iter().map(|&b| s.bit(b)).collect();
    // symbols: DBPSK for preamble+header, then DBPSK or DQPSK
    let mut phase = 0.0f64;
    let mut sym_phase = Vec::new();
    let mut i = 0;
    while i < sb.len() {
        if i >= hdr_end && rate2 {
            let (a, b) = (sb[i], sb[i + 1]);
            phase += match (a, b) {
                (0, 0) => 0.0,
                (0, 1) => std::f64::consts::FRAC_PI_2,
                (1, 1) => std::f64::consts::PI,
                _ => -std::f64::consts::FRAC_PI_2,
            };
            i += 2;
        } else {
            if sb[i] == 1 {
                phase += std::f64::consts::PI;
            }
            i += 1;
        }
        sym_phase.push(phase);
    }
    let mut rng = seed;
    let mut noise = || {
        // Box-Muller from a small LCG
        rng = rng
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let u1 = ((rng >> 11) as f64 / (1u64 << 53) as f64).max(1e-12);
        rng = rng
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let u2 = (rng >> 11) as f64 / (1u64 << 53) as f64;
        let r = (-2.0 * u1.ln()).sqrt();
        (
            r * (std::f64::consts::TAU * u2).cos(),
            r * (std::f64::consts::TAU * u2).sin(),
        )
    };
    let amp = 0.3;
    let sigma = amp * 10f64.powf(-snr_db / 20.0) / std::f64::consts::SQRT_2;
    let lead = 2000;
    let dur = sym_phase.len() as f64 * 1e-6;
    let total = lead + (dur * 20e6) as usize + 2000;
    let mut out = Vec::with_capacity(total);
    for n in 0..total {
        let t = (n as f64 - lead as f64 - delay) / 20e6;
        let mut v = C32::new(0.0, 0.0);
        if t >= 0.0 && t < dur {
            let sym = (t * 1e6) as usize;
            let chip = ((t * 11e6) as usize) % 11;
            let ph = sym_phase[sym] + std::f64::consts::TAU * cfo_hz * t;
            let a = amp * crate::wifi::BARKER[chip] as f64;
            v = C32::new((a * ph.cos()) as f32, (a * ph.sin()) as f32);
        }
        let (nr, ni) = noise();
        out.push(v + C32::new((nr * sigma) as f32, (ni * sigma) as f32));
    }
    out
}

// ------------------------------------------------------------------ Bluetooth

/// The contents of a Bluetooth advertisement: address, name and a maker's own data.
pub fn adv_pdu(addr: [u8; 6], name: &str) -> Vec<u8> {
    let mut payload: Vec<u8> = addr.iter().rev().copied().collect();
    payload.extend_from_slice(&[2, 0x01, 0x06]);
    payload.push(name.len() as u8 + 1);
    payload.push(0x09);
    payload.extend_from_slice(name.as_bytes());
    payload.extend_from_slice(&[5, 0xFF, 0xE5, 0x02, 0x01, 0x02]); // Espressif
    let mut pdu = vec![0x40, payload.len() as u8]; // ADV_IND, TxAdd random
    pdu.extend(payload);
    pdu
}

/// GFSK (BT 0.5, h 0.5) packet at 20 MS/s, placed at +5 MHz (hardware tuned 5 MHz low).
pub fn ble_signal(pdu: &[u8], ch: u8, cfo_hz: f64, snr_db: f64, seed: u64) -> Vec<C32> {
    let mut bits: Vec<u8> = (0..8).map(|k| (0xAAu8 >> k) & 1).collect();
    bits.extend((0..32).map(|k| ((crate::ble::ACCESS_ADDRESS >> k) & 1) as u8));
    let mut w = crate::ble::Whitener::new(ch);
    let crc = crate::ble::crc24(pdu);
    for &b in pdu.iter().chain(crc.iter()) {
        let wb = w.byte(b);
        bits.extend((0..8).map(|k| (wb >> k) & 1));
    }
    let sps = 20usize;
    let lead = 4000;
    let n = lead + bits.len() * sps + 4000;
    // NRZ
    let mut nrz = vec![0f64; n];
    for (i, &b) in bits.iter().enumerate() {
        for k in 0..sps {
            nrz[lead + i * sps + k] = if b == 1 { 1.0 } else { -1.0 };
        }
    }
    // Gaussian filter BT = 0.5
    let bt = 0.5;
    let sigma = (2f64.ln()).sqrt() / (std::f64::consts::TAU * bt) * sps as f64;
    let half = (3.0 * sigma) as i64;
    let g: Vec<f64> = (-half..=half)
        .map(|k| (-(k as f64).powi(2) / (2.0 * sigma * sigma)).exp())
        .collect();
    let gs: f64 = g.iter().sum();
    let mut ph = 0.0f64;
    let mut rng = seed;
    let mut noise = || {
        rng = rng
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let u1 = ((rng >> 11) as f64 / (1u64 << 53) as f64).max(1e-12);
        rng = rng
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let u2 = (rng >> 11) as f64 / (1u64 << 53) as f64;
        let r = (-2.0 * u1.ln()).sqrt();
        (
            r * (std::f64::consts::TAU * u2).cos(),
            r * (std::f64::consts::TAU * u2).sin(),
        )
    };
    let amp = 0.3;
    let sig = amp * 10f64.powf(-snr_db / 20.0) / std::f64::consts::SQRT_2;
    let mut out = Vec::with_capacity(n);
    for t in 0..n {
        let mut f = 0.0;
        for (j, gk) in g.iter().enumerate() {
            let idx = t as i64 + j as i64 - half;
            if idx >= 0 && (idx as usize) < n {
                f += nrz[idx as usize] * gk;
            }
        }
        f /= gs;
        let on = t >= lead && t < lead + bits.len() * sps;
        ph += std::f64::consts::TAU * (250_000.0 * f + 5e6 + cfo_hz) / 20e6;
        let mut v = if on {
            C32::new((amp * ph.cos()) as f32, (amp * ph.sin()) as f32)
        } else {
            C32::new(0.0, 0.0)
        };
        let (a, b) = noise();
        v += C32::new((a * sig) as f32, (b * sig) as f32);
        out.push(v);
    }
    out
}

/// Packets of one piconet on random channels at 20 MS/s: access code, header, random payload.
/// As a strong phone sends them: with a carrier rising for 8 µs and steady for 20 before the
/// packet.
pub fn piconet_signal(lap: u32, uap: u8, clk0: u8, packets: usize, snr_db: f32) -> Vec<C32> {
    let mut seed = 12345u64;
    let mut rnd = move || {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as u32
    };
    // 625 µs; an odd number of slots apart, as master and slave take turns
    let slot = 12_500;
    let mut x = vec![C32::new(0.0, 0.0); slot * 3 * (packets + 1)];
    for i in 0..packets {
        let clk = (clk0 as usize + 3 * i) as u8 & 63;
        let sync = btclassic::sync_word(lap);
        // 2 = carrier without modulation
        let mut bits = vec![2u8; 28];
        let first = (sync & 1) as u8;
        bits.extend([first, first ^ 1, first, first ^ 1]);
        bits.extend((0..64).map(|b| ((sync >> b) & 1) as u8));
        let last = (sync >> 63) as u8;
        bits.extend([last ^ 1, last, last ^ 1, last]);
        // LT_ADDR 1; POLL (header only), DH1 and DH3 in turn
        let (kind, payload) = [(1, 0), (4, 200), (11, 1300)][i % 3];
        let data = 1 | (kind << 3) | ((i as u32 & 1) << 8);
        let head = (data | (btclassic::hec(data, uap) as u32) << 10) ^ btclassic::header_whitening(clk);
        for b in 0..18 {
            bits.extend([((head >> b) & 1) as u8; 3]);
        }
        bits.extend((0..payload).map(|_| (rnd() & 1) as u8));
        let ch = 2 + rnd() % 16;
        let f0 = (btclassic::ClassicReceiver::offset_mhz(ch as usize) as f32 + 0.02) / 20.0;
        let (mut ph, mut dev) = (0f32, 0f32);
        for (k, o) in x[slot * 3 * i + 2000..]
            .iter_mut()
            .take(bits.len() * 20)
            .enumerate()
        {
            let b = [-1.0, 1.0, 0.0][bits[k / 20] as usize];
            let level = if k < 160 { 0.01 } else { 0.2 };
            dev += (b - dev) * 0.15; // roughly the Gaussian filter
            ph += std::f32::consts::TAU * (f0 + dev * 0.16 / 20.0);
            *o = C32::from_polar(level, ph % std::f32::consts::TAU);
        }
    }
    let sigma = 0.2 * 10f32.powf(-snr_db / 20.0) / 2f32.sqrt();
    let mut g = || {
        (0..12)
            .map(|_| (rnd() & 0xFFFF) as f32 / 65536.0)
            .sum::<f32>()
            - 6.0
    };
    for v in &mut x {
        *v += C32::new(g() * sigma, g() * sigma);
    }
    x
}

/// Adds a packet of a Low Energy connection at 20 MS/s to `x`, amplitude 0.1, from sample `at` on. Returns its length.
#[allow(clippy::too_many_arguments)]
pub fn link_packet(
    x: &mut [C32],
    at: usize,
    center: u16,
    mhz: u16,
    cfo_hz: f64,
    fast: bool,
    (addr, init): (u32, u32),
    pdu: &[u8],
) -> usize {
    use std::f64::consts::TAU;
    let bits_of = |b: u8| (0..8).map(move |k| b >> k & 1 == 1);
    let preamble = if addr & 1 == 1 { 0x55 } else { 0xAA };
    let mut bytes = vec![preamble; 1 + fast as usize];
    bytes.extend(addr.to_le_bytes());
    let mut w = crate::ble::Whitener::new(bleconn::data_channel(mhz).unwrap());
    let crc = bleconn::crc_end(init, pdu).to_le_bytes();
    bytes.extend(pdu.iter().chain(&crc[..3]).map(|&b| w.byte(b)));
    let bits: Vec<bool> = bytes.into_iter().flat_map(bits_of).collect();
    let sps = if fast { 10 } else { 20 };
    let sigma = 2f64.ln().sqrt() / (TAU * 0.5) * sps as f64;
    let half = (3.0 * sigma) as i64;
    let g: Vec<f64> = (-half..=half)
        .map(|k| (-(k * k) as f64 / (2.0 * sigma * sigma)).exp())
        .collect();
    let norm: f64 = g.iter().sum();
    let level = |i: i64| match usize::try_from(i.div_euclid(sps as i64)) {
        Ok(b) if b < bits.len() => bits[b] as i32 as f64 * 2.0 - 1.0,
        _ => 0.0,
    };
    let f0 = (mhz as f64 - center as f64) * 1e6 + cfo_hz;
    let mut phase = 1.0f64;
    for i in 0..bits.len() * sps {
        let dev: f64 = (-half..=half)
            .zip(&g)
            .map(|(k, g)| g * level(i as i64 + k))
            .sum::<f64>()
            / norm;
        phase += TAU * (f0 + 0.25e6 * 20.0 / sps as f64 * dev) / 20e6;
        x[at + i] += C32::new((0.1 * phase.cos()) as f32, (0.1 * phase.sin()) as f32);
    }
    bits.len() * sps
}

/// The bits of a packet of a Logitech device as sent, preamble included.
fn mouse_bits(addr: [u8; 5], number: u8, payload: &[u8]) -> Vec<bool> {
    let msb = |v: u16, n: usize| (0..n).rev().map(move |k| v >> k & 1 == 1);
    let mut b: Vec<bool> = addr.iter().flat_map(|&a| msb(a as u16, 8)).collect();
    b.extend(
        msb(payload.len() as u16, 6)
            .chain(msb(number as u16, 2))
            .chain([false]),
    );
    b.extend(payload.iter().flat_map(|&p| msb(p as u16, 8)));
    let crc = logitech::crc16(b.iter().copied());
    b.extend(msb(crc, 16));
    let preamble = if b[0] { 0xAA } else { 0x55 };
    msb(preamble, 8).chain(b).collect()
}

/// Adds a packet of a wireless mouse or keyboard at 20 MS/s to `x`, from sample `at` on.
pub fn mouse_packet(
    x: &mut [C32],
    at: usize,
    channel: usize,
    cfo_hz: f64,
    (addr, number, payload): ([u8; 5], u8, &[u8]),
) {
    use std::f64::consts::TAU;
    let bits = mouse_bits(addr, number, payload);
    // Gaussian filter (BT 0.5) over the bits, 10 samples each
    let sigma = 2f64.ln().sqrt() / (TAU * 0.5) * 10.0;
    let level = |i: i64| match usize::try_from(i.div_euclid(10)) {
        Ok(b) if b < bits.len() => {
            if bits[b] {
                1.0
            } else {
                -1.0
            }
        }
        _ => 0.0,
    };
    let g: Vec<f64> = (-12..=12)
        .map(|k| (-(k * k) as f64 / (2.0 * sigma * sigma)).exp())
        .collect();
    let norm: f64 = g.iter().sum();
    let f0 = logitech::Receiver::offset_hz(channel) as f64 + cfo_hz;
    let mut phase = 1.0f64;
    for i in 0..bits.len() * 10 {
        let dev: f64 = (-12..=12i64)
            .zip(&g)
            .map(|(k, g)| g * level(i as i64 + k))
            .sum::<f64>()
            / norm;
        phase += TAU * (f0 + 320e3 * dev) / 20e6;
        x[at + i] += C32::new((0.1 * phase.cos()) as f32, (0.1 * phase.sin()) as f32);
    }
}
