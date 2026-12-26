//! What 2 Mbit/s-like packets a recording holds, without assuming any protocol: for finding out why
//! a decoder misses a device. For every MHz of the band it lists the short bursts with a steady
//! level, as frequency-modulated packets have, by duration, level and deviation.
//!
//! ```text
//! cargo run --release --example bursts -- recording.cs8 2412.0 [2412.5]
//! ```
//! `bursts --runs recording.cs8 2412.0 2414` looks at one frequency instead: the times between
//! frequency changes (in 1/20 µs) in the first 50 µs of some bursts of each duration. They tell the
//! symbol rate and how a packet starts.
//!
//! `bursts --trace recording.cs8 2412.0 2414 0.010480 0.018885` prints the frequency and level of the
//! first 64 µs from 4 µs before each of these times (s), every quarter microsecond.
//!
//! The numbers are the recording's centre and, optionally, the centre of one of the Logitech ranges
//! (2412.5, 2430.5, 2448.5, 2466.5): then the Logitech decoder runs on it too. No packet contents
//! are printed, only addresses.
use rfa_wireless::{C32, logitech};
use std::collections::BTreeMap;
use std::f64::consts::TAU;

/// Moves the signal down by `hz`.
fn shift(x: &[C32], hz: f64) -> Vec<C32> {
    let step = -TAU * hz / 20e6;
    x.iter()
        .enumerate()
        .map(|(i, v)| v * C32::from_polar(1.0, (step * i as f64 % TAU) as f32))
        .collect()
}

fn runs(x: &[C32], hz: f64) {
    let y = shift(x, hz);
    // average of 8 samples, twice: about 2 MHz wide, full rate
    let smooth = |x: &[C32]| -> Vec<C32> { x.windows(8).map(|w| w.iter().sum::<C32>() / 8.0).collect() };
    let y = smooth(&smooth(&y));
    let p: Vec<f32> = y.chunks_exact(20).map(|c| c.iter().map(|v| v.norm_sqr()).sum::<f32>() / 20.0).collect();
    let noise = *p.clone().select_nth_unstable_by(p.len() / 4, f32::total_cmp).1;
    let mut shown: BTreeMap<usize, u32> = BTreeMap::new();
    let mut last = 0.0;
    let mut i = 4;
    while i + 200 < p.len() {
        // strong ones only: 25 dB over the noise
        if p[i] < 300.0 * noise || p[i] < 4.0 * p[i - 3] {
            i += 1;
            continue;
        }
        let level = p[i..i + 6].iter().copied().fold(0.0, f32::max);
        let e = (i + 5..i + 200).find(|&k| p[k] < level / 4.0).unwrap_or(i + 200);
        let len = e - i;
        if !(30..=180).contains(&len) {
            i += 1;
            continue;
        }
        let z = &y[(i - 2) * 20..e * 20];
        let mean = z[60..].iter().map(|v| v.norm()).sum::<f32>() / (z.len() - 60) as f32;
        let var = z[60..].iter().map(|v| (v.norm() - mean).powi(2)).sum::<f32>() / (z.len() - 60) as f32;
        let count = shown.entry(len / 4 * 4).or_default();
        if var.sqrt() < 0.3 * mean && *count < 6 {
            *count += 1;
            let f: Vec<f32> = z.windows(3).map(|w| (w[2] * w[0].conj()).arg() * 1e4 / std::f32::consts::TAU).collect();
            let mut sorted = f[80..].to_vec();
            sorted.sort_by(f32::total_cmp);
            let (lo, hi) = (sorted[sorted.len() / 10], sorted[sorted.len() * 9 / 10]);
            let mid = (lo + hi) / 2.0;
            let (mut out, mut from) = (Vec::new(), 0);
            for k in 1..f.len().min(1040) {
                if (f[k] > mid) != (f[k - 1] > mid) {
                    out.push(format!("{}{}", if f[k - 1] > mid { '+' } else { '-' }, k - from));
                    from = k;
                }
            }
            let t = i as f64 / 1e6;
            println!("{t:.6} s ({:+.0} us) {len} us {:.1} dBFS {lo:.0}/{hi:.0} kHz: {}", (t - last) * 1e6, 10.0 * level.log10(), out.join(" "));
            last = t;
        }
        i = e;
    }
}

/// Frequency in units of 10 kHz, then the level in dBFS every 2 µs.
fn trace(x: &[C32], hz: f64, at: f64) {
    let from = ((at - 4e-6) * 20e6) as usize;
    let y = shift(&x[from..(from + 1400).min(x.len())], hz);
    let y: Vec<C32> = y.windows(6).map(|w| w.iter().sum::<C32>() / 6.0).collect();
    let f: Vec<String> = y
        .windows(6)
        .step_by(5)
        .take(272)
        .map(|w| format!("{:.0}", (w[5] * w[0].conj()).arg() / 5.0 * 2e3 / std::f32::consts::TAU))
        .collect();
    let db: Vec<String> = y
        .chunks_exact(40)
        .map(|c| format!("{:.0}", 10.0 * (c.iter().map(|v| v.norm_sqr()).sum::<f32>() / 40.0).log10()))
        .collect();
    println!("{at:.6} s: {}\n  level {}", f.join(" "), db.join(" "));
}

fn main() {
    let mut a: Vec<String> = std::env::args().skip(1).collect();
    let only_runs = a[0] == "--runs";
    let only_traces = a[0] == "--trace";
    if only_runs || only_traces {
        a.remove(0);
    }
    let raw = std::fs::read(&a[0]).expect("recording");
    let centre: f64 = a[1].parse().expect("centre in MHz");
    let x: Vec<C32> = raw
        .chunks_exact(2)
        .map(|c| C32::new(c[0] as i8 as f32 / 128.0, c[1] as i8 as f32 / 128.0))
        .collect();
    println!("{:.1} s at {centre} MHz", x.len() as f64 / 20e6);

    if only_traces {
        let mhz: f64 = a[2].parse().expect("frequency in MHz");
        a[3..].iter().for_each(|t| trace(&x, (mhz - centre) * 1e6, t.parse().expect("time in s")));
        return;
    }
    if only_runs {
        let mhz: f64 = a[2].parse().expect("frequency in MHz");
        return runs(&x, (mhz - centre) * 1e6);
    }
    if let Some(range) = a.get(2).map(|r| r.parse::<f64>().expect("range centre in MHz")) {
        let y = shift(&x, (range - centre) * 1e6);
        let mut rx = logitech::Receiver::new();
        let mut table = logitech::Table::default();
        let mut found = Vec::new();
        y.chunks(131_072).for_each(|b| rx.process(b, &mut found));
        for p in &found {
            let mhz = range + logitech::Receiver::offset_hz(p.channel) as f64 / 1e6;
            table.add(p, mhz as u16, p.t_us / 1e6);
        }
        println!("Logitech decoder: {} packets, noise {:.1} dBFS", found.len(), rx.noise_db());
        for d in table.devices(0.0) {
            println!("  {} {} MHz {:?}", logitech::fmt_addr(&d.addr), d.mhz, d);
        }
    }

    // steady bursts: average of 40 samples (2 MHz wide, 2 µs), good enough to tell them from Wi-Fi
    println!("MHz    noise  bursts 30-170 us, steady level: count of each duration (us), then the strongest");
    for mhz in (centre - 9.0) as i32..=(centre + 9.0) as i32 {
        let y: Vec<C32> = shift(&x, (mhz as f64 - centre) * 1e6)
            .chunks_exact(5)
            .collect::<Vec<_>>()
            .windows(3)
            .map(|w| w.iter().flat_map(|c| c.iter()).sum::<C32>() / 15.0)
            .collect();
        let p: Vec<f32> = y.chunks_exact(8).map(|c| c.iter().map(|v| v.norm_sqr()).sum::<f32>() / 8.0).collect();
        let noise = *p.clone().select_nth_unstable_by(p.len() / 4, f32::total_cmp).1;
        let mut lengths: BTreeMap<usize, u32> = BTreeMap::new();
        let mut best: Vec<(f32, usize, usize, f32, f32)> = Vec::new();
        let mut i = 2;
        while i + 90 < p.len() {
            if p[i] < 5.0 * noise || p[i] < 4.0 * p[i - 2] {
                i += 1;
                continue;
            }
            let level = p[i..i + 4].iter().copied().fold(0.0, f32::max);
            let e = (i + 3..i + 90).find(|&k| p[k] < level / 4.0);
            let Some(e) = e.filter(|e| e - i >= 15 && e - i <= 85) else {
                i += 1;
                continue;
            };
            let z = &y[(i + 2) * 8..(e - 2) * 8];
            let mean = z.iter().map(|v| v.norm()).sum::<f32>() / z.len() as f32;
            let var = z.iter().map(|v| (v.norm() - mean).powi(2)).sum::<f32>() / z.len() as f32;
            // turn per sample (0.25 µs), as MHz: mean and spread
            let f: Vec<f32> = z.windows(2).map(|w| (w[1] * w[0].conj()).arg() * 4.0 / std::f32::consts::TAU).collect();
            let off = f.iter().sum::<f32>() / f.len() as f32;
            let dev = (f.iter().map(|v| (v - off).powi(2)).sum::<f32>() / f.len() as f32).sqrt();
            if var.sqrt() < 0.25 * mean && off.abs() < 0.6 {
                *lengths.entry((e - i) * 2 / 4 * 4).or_default() += 1;
                best.push((10.0 * (mean * mean).log10(), i, e - i, off, dev));
                i = e;
            } else {
                i += 1;
            }
        }
        let list: Vec<String> = lengths.iter().map(|(l, n)| format!("{l}:{n}")).collect();
        println!("{mhz}  {:.1}  {}", 10.0 * noise.log10(), list.join(" "));
        best.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (db, i, l, off, dev) in best.iter().take(4) {
            println!("        {db:.1} dBFS at {:.4} s, {} us, offset {:+.0} kHz, deviation {:.0} kHz", *i as f64 * 2e-6, l * 2, off * 1e3, dev * 1e3);
        }
    }
}
