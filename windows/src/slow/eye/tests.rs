//! Made-up signals of every kind and shaping, sent through [`analyse`].

use super::*;
use crate::adsb::demod::tests::{Rng, noise};

/// A sender. Levels are −1 to 1 of `size` (Hz, radians or amplitude), or phases.
pub struct Sender {
    pub kind: Kind,
    pub shape: Shape,
    pub baud: f64,
    pub count: usize,
    pub size: f64,
    /// energy per symbol over the noise density, dB
    pub es_n0: f64,
    /// carrier from the tuned frequency (Hz) and its drift (Hz/s), as phase in turns
    pub phase: fn(f64) -> f64,
    pub fade: fn(f64) -> f64,
    pub seed: u64,
}

impl Sender {
    pub fn new(kind: Kind) -> Self {
        let size = match kind {
            Kind::Fsk2 | Kind::Fsk4 => 1.0,
            Kind::Pm2 | Kind::Pm4 => 45f64.to_radians(),
            _ => 1.0,
        };
        Self { kind, shape: Shape::Hard, baud: 1.0, count: 130, size, es_n0: 25.0, phase: |t| 0.03 * t, fade: |_| 1.0, seed: 7 }
    }
    pub fn config(&self) -> EyeConfig {
        EyeConfig { on: true, kind: self.kind, baud: self.baud, shape: self.shape, ..Default::default() }
    }
    /// The pulse of one symbol, 64 points per symbol, ±8 symbols.
    fn pulse(&self) -> Vec<f64> {
        let c = self.config();
        let band = |f: f64, r: f64| if f <= (1.0 - r) / 2.0 { 1.0 } else if f >= (1.0 + r) / 2.0 { 0.0 } else { 0.5 * (1.0 + (PI / r * (f - (1.0 - r) / 2.0)).cos()) };
        let spectrum = |f: f64| match self.shape {
            Shape::Gauss => (PI * f).sin() / (PI * f) * (-(f / c.bt).powi(2) * 2f64.ln() / 2.0).exp(),
            Shape::RootRaised => band(f, c.rolloff).sqrt(),
            _ => band(f, c.rolloff),
        };
        (-512..=512)
            .map(|i| {
                let t = i as f64 / 64.0;
                if self.shape == Shape::Hard {
                    return if (-0.5..0.5).contains(&t) { 1.0 } else { 0.0 };
                }
                (0..400).map(|k| (k as f64 + 0.5) / 200.0).map(|f| spectrum(f) * (TAU * f * t).cos()).sum::<f64>() / 100.0
            })
            .collect()
    }
    /// The signal at [`RATE`], and the symbols in it.
    pub fn send(&self) -> (Vec<C32>, Vec<usize>) {
        let mut rng = Rng(self.seed);
        let m = self.kind.phases().unwrap_or(self.kind.levels());
        let symbols: Vec<usize> = (0..self.count).map(|_| (rng.uniform() * m as f64) as usize % m).collect();
        let mut turn = 0;
        let points: Vec<C32> = symbols
            .iter()
            .map(|&s| match self.kind.phases() {
                Some(_) => {
                    turn = if self.kind.differential() { (turn + s) % m } else { s };
                    C32::from_polar(1.0, (turn as f64 / m as f64 * TAU) as f32)
                }
                None if self.kind.ask() => C32::new((0.2 + 0.8 * s as f64 / (m - 1) as f64) as f32, 0.0),
                None => C32::new((2.0 * s as f64 / (m - 1) as f64 - 1.0) as f32, 0.0),
            })
            .collect();
        let pulse = self.pulse();
        let n = (self.count as f64 / self.baud * RATE) as usize;
        let sigma = (RATE / self.baud / 10f64.powf(self.es_n0 / 10.0) / 2.0).sqrt();
        let hiss = noise(n, sigma, &mut rng);
        let mut turns = 0.0f64;
        let x = (0..n)
            .map(|i| {
                let t = i as f64 / RATE;
                let u = t * self.baud;
                let near = (u as usize).saturating_sub(8)..(u as usize + 9).min(self.count);
                let v = near.fold(C32::default(), |s, k| {
                    let at = (u - k as f64 - 0.5) * 64.0 + 512.0;
                    let p = if (0.0..1023.5).contains(&at) { pulse[at.round() as usize] } else { 0.0 };
                    s + points[k] * p as f32
                });
                let carrier = |p: f64| C32::from_polar(1.0, (TAU * p.fract()) as f32);
                let y = if self.kind.fsk() {
                    turns += v.re as f64 * self.size / RATE;
                    carrier(turns)
                } else if matches!(self.kind, Kind::Pm2 | Kind::Pm4) {
                    carrier(v.re as f64 * self.size / TAU)
                } else {
                    v
                };
                y * carrier((self.phase)(t)) * (self.fade)(t) as f32 + hiss[i]
            })
            .collect();
        (x, symbols)
    }
}

fn width(s: &Sender) -> f64 {
    let c = s.config();
    c.bandwidth() * 1.5 + if s.kind.fsk() { 2.0 * s.size } else { 0.0 }
}

/// Share of the symbols that came out right. PSK phases are only known up to a turn of the circle.
fn right(e: &Eye, s: &Sender, sent: &[usize]) -> f64 {
    let m = s.kind.phases();
    let got: Vec<usize> = e
        .values
        .iter()
        .map(|v| match m {
            Some(m) => (0..m).max_by(|&a, &b| (v * point(a, m).conj()).re.total_cmp(&(v * point(b, m).conj()).re)).unwrap(),
            None => (0..e.levels.len()).min_by(|&a, &b| (v.re as f64 - e.levels[a]).abs().total_cmp(&(v.re as f64 - e.levels[b]).abs())).unwrap(),
        })
        .collect();
    let mut best = 0;
    for skip in 0..=sent.len() - got.len() {
        for turn in 0..m.unwrap_or(1) {
            let n = got.iter().zip(&sent[skip..]).filter(|(g, s)| (**g + turn) % m.unwrap_or(99) == **s).count();
            best = best.max(n);
        }
    }
    best as f64 / got.len() as f64
}

fn go(s: &Sender) -> (Eye, f64) {
    let (x, sent) = s.send();
    let e = analyse(&x, 0.0, width(s), &s.config());
    let r = if e.values.is_empty() { 0.0 } else { right(&e, s, &sent) };
    (e, r)
}

fn show(s: &Sender, e: &Eye, r: f64) -> String {
    format!(
        "{:11} {:18} n {:3} found {:5} right {:.2} baud {:.4} offset {:+.3} drift {:+.3} opening {:.2} snr {:4.1} levels {:.2?} {:?}",
        s.kind.label(), s.shape.label(), e.symbols, e.found, r, e.baud / s.baud, e.offset, e.drift, e.opening, e.snr_db, e.levels, e.counts
    )
}

/// Every kind with every shaping: all symbols right, and rate and carrier measured.
#[test]
fn every_kind_and_shape() {
    std::thread::scope(|t| {
        for shape in Shape::ALL {
            t.spawn(move || {
                for kind in Kind::ALL {
                    let s = Sender { shape, ..Sender::new(kind) };
                    let (e, r) = go(&s);
                    let told = show(&s, &e, r);
                    assert!(e.found && e.symbols == 100 && r > 0.98, "{told}");
                    assert!((e.baud / s.baud - 1.0).abs() < 0.002, "{told}");
                    // the phase changes of a differential PSK also fit a carrier beside the true one
                    let unsure = if kind.differential() { 0.13 } else { 0.0 };
                    assert!((e.offset - 0.03).abs() < 0.015 + unsure, "{told}");
                    let least = if matches!(kind, Kind::Ask4 | Kind::Pm4) { 0.15 } else { 0.45 };
                    assert!(e.opening > least, "{told}");
                    assert_eq!((e.i.len() > 95, e.q.len()), (true, if kind.phases().is_some() { e.i.len() } else { 0 }));
                }
            });
        }
    });
}

/// The levels come out in the units they were sent in.
#[test]
fn levels_are_true() {
    let e = go(&Sender { size: 0.75, ..Sender::new(Kind::Fsk2) }).0;
    assert!((e.levels[1] - 0.75).abs() < 0.03 && (e.levels[0] + 0.75).abs() < 0.03, "{:?}", e.levels);
    let e = go(&Sender::new(Kind::Pm2)).0;
    assert!((e.levels[1] - 45.0).abs() < 3.0, "{:?}", e.levels);
    let e = go(&Sender::new(Kind::Ask2)).0;
    assert!((e.levels[0] / e.levels[1] - 0.2).abs() < 0.04, "{:?}", e.levels);
}

/// The wrong shaping, or no receive filter, closes the eye: that is what one sees it by.
#[test]
fn wrong_shape_closes_the_eye() {
    let s = Sender { shape: Shape::RootRaised, es_n0: 35.0, ..Sender::new(Kind::Qpsk) };
    let x = s.send().0;
    let opening = |c: EyeConfig| analyse(&x, 0.0, 4.0, &c).opening;
    let good = opening(s.config());
    assert!(good > 0.85, "{good}");
    assert!(opening(EyeConfig { filter: false, ..s.config() }) < good - 0.1);
    assert!(opening(EyeConfig { shape: Shape::Hard, ..s.config() }) < good - 0.1);
}

/// Shortwave: 0.6 Hz per minute of drift with a slow wander on it, and fading by a third.
#[test]
fn drift_and_fading() {
    let phase = |t: f64| 0.2 * t + 0.005 * t * t + 0.3 * (t / 9.0).sin();
    for kind in [Kind::Fsk2, Kind::Fsk4, Kind::Ask2, Kind::Bpsk, Kind::Dbpsk, Kind::Dqpsk] {
        let s = Sender { phase, fade: |t| 1.0 + 0.33 * (t / 15.0).cos(), size: if kind.fsk() { 0.75 } else { 1.0 }, ..Sender::new(kind) };
        let (x, sent) = s.send();
        let e = analyse(&x, 0.5, 5.0, &s.config());
        let r = right(&e, &s, &sent);
        assert!(e.found && r > 0.96, "{}", show(&s, &e, r));
        let unsure = if kind.differential() { 0.51 } else { 0.0 };
        assert!((e.offset - 1.5).abs() < 0.12 + unsure, "{}", show(&s, &e, r));
    }
}

/// From ten seconds to a minute per symbol, and five symbols per second.
#[test]
fn other_rates() {
    for baud in [1.0 / 30.0, 0.1, 5.0] {
        for kind in [Kind::Fsk2, Kind::Ask2, Kind::Qpsk] {
            let s = Sender { baud, count: 80, phase: |_| 0.0, size: if kind.fsk() { baud } else { 1.0 }, ..Sender::new(kind) };
            let (x, sent) = s.send();
            let c = EyeConfig { symbols: 50, ..s.config() };
            let e = analyse(&x, 0.0, (6.0 * baud).max(0.1), &c);
            let r = right(&e, &s, &sent);
            assert!(e.found && r > 0.97, "{baud} Bd {}", show(&s, &e, r));
        }
    }
}

/// The sender's clock is 1 % off.
#[test]
fn finds_the_rate() {
    for kind in [Kind::Fsk2, Kind::Pm2, Kind::Bpsk] {
        let s = Sender { baud: 1.01, ..Sender::new(kind) };
        let e = analyse(&s.send().0, 0.0, width(&s), &EyeConfig { baud: 1.0, ..s.config() });
        assert!(e.found && (e.baud - 1.01).abs() < 0.002, "{kind:?} {}", e.baud);
    }
}

/// DCF77: the carrier goes down for 0.1 or 0.2 s at the start of each second, except one a minute.
/// Without the receive filter the eye shows both lengths, and the best moment lies between their
/// ends. The second without a pulse stands out more than anything else, but is no symbol of its own.
#[test]
fn time_signal() {
    for (seed, sigma, width) in [(3, 0.1, 20.0), (4, 0.01, 20.0), (5, 0.03, 20.0), (6, 0.01, 5.0), (7, 0.1, 5.0), (8, 0.3, 20.0)] {
        let mut rng = Rng(seed);
        let bits: Vec<bool> = (0..180).map(|_| rng.uniform() > 0.6).collect();
        let hiss = noise(180 * 375, sigma, &mut rng);
        let x: Vec<C32> = hiss
            .into_iter()
            .enumerate()
            .map(|(i, n)| {
                let t = i as f64 / RATE;
                let low = t.fract() < if bits[t as usize] { 0.2 } else { 0.1 } && t as usize % 60 != 59;
                n + C32::new(if low { 0.15 } else { 1.0 }, 0.0)
            })
            .collect();
        let c = EyeConfig { on: true, kind: Kind::Ask2, filter: false, ..Default::default() };
        for end in (125..=180).step_by(5) {
            let e = analyse(&x[..end * 375], 0.0, width, &c);
            let told = format!("noise {sigma} width {width} until {end}: {} {} {} {:?}", e.found, e.baud, e.opening, e.counts);
            assert!(e.found && (e.baud - 1.0).abs() < 0.0015, "{told}");
            assert!(e.counts.iter().all(|&n| n > 15), "{told}");
        }
    }
}

#[test]
fn noise_has_no_eye() {
    for kind in Kind::ALL {
        let s = Sender { es_n0: -40.0, ..Sender::new(kind) };
        assert!(!go(&s).0.found, "{kind:?}");
    }
}

/// Too little signal, none at all, or odd settings: no eye, and no crash.
#[test]
fn edges() {
    for kind in Kind::ALL {
        let s = Sender::new(kind);
        let x = s.send().0;
        for n in [0, 1, 100, 5000, 8000, 9000] {
            let e = analyse(&x[..n], 0.0, 3.0, &s.config());
            assert!(!e.found || e.symbols >= MIN_SYMBOLS, "{kind:?} {n}");
        }
        analyse(&vec![C32::default(); 20_000], 0.0, 3.0, &s.config());
        analyse(&x, 150.0, 0.1, &EyeConfig { baud: 10.0, ..s.config() });
        analyse(&x, 0.0, 50.0, &EyeConfig { symbols: 800, bt: 0.2, shape: Shape::Gauss, ..s.config() });
    }
}

#[test]
fn names_from_the_command_line() {
    for k in Kind::ALL {
        let short = k.label().split(" /").next().unwrap().replace('-', "").to_lowercase();
        assert_eq!(Kind::parse(&short), Some(k));
    }
    assert_eq!(Kind::parse("9psk"), None);
}

#[test]
#[ignore]
fn table() {
    for shape in Shape::ALL {
        for kind in Kind::ALL {
            let s = Sender { shape, ..Sender::new(kind) };
            let t = std::time::Instant::now();
            let (e, r) = go(&s);
            println!("{} {:.0?}", show(&s, &e, r), t.elapsed());
        }
    }
}

/// WSPR: four tones 1.4648 Hz apart, one after the other as fast. Share of tries that are found.
#[test]
#[ignore]
fn wspr_table() {
    for es_n0 in [14.0, 16.0, 18.0, 20.0, 22.0, 25.0] {
        for width in [6.0, 8.0, 10.0] {
            let (mut found, mut good) = (0, 0.0);
            for seed in 1..=10 {
                let s = Sender { baud: 1.4648, size: 1.5 * 1.4648, count: 162, es_n0, seed, ..Sender::new(Kind::Fsk4) };
                let (x, sent) = s.send();
                let e = analyse(&x, 0.0, width, &s.config());
                found += e.found as usize;
                good += right(&e, &s, &sent) / 10.0;
            }
            println!("Es/N0 {es_n0} dB ({:.0} dB in 2500 Hz) width {width}: found {found} of 10, right {good:.2}", es_n0 - 32.3);
        }
    }
}

/// How well noise can pass for a signal, over many tries.
#[test]
#[ignore]
fn noise_table() {
    let run = |kind: Kind| {
        for symbols in [25, 50, 100, 200] {
            let (mut q, mut c) = (Vec::new(), 0);
            for seed in 1..=60 {
                let s = Sender { es_n0: -40.0, seed, count: symbols + 30, ..Sender::new(kind) };
                let (x, _) = s.send();
                let e = analyse(&x, 0.0, width(&s), &EyeConfig { symbols, ..s.config() });
                c += e.found as usize;
                q.push(e.score);
            }
            q.sort_by(f64::total_cmp);
            println!("{:11} {symbols:3} median {:.2} 90% {:.2} max {:.2} found {c}", kind.label(), q[30], q[54], q[59]);
        }
    };
    std::thread::scope(|t| Kind::ALL.chunks(3).for_each(|k| { t.spawn(move || k.iter().for_each(|&k| run(k))); }));
}
