//! Inside a very slow signal, such as a time signal on long wave: one symbol a second and less.
//!
//! The mode itself watches for minutes. The frozen piece is some seconds long, which is enough to
//! see the arrow, a few symbols, and what a narrow filter is good for.

use super::*;
use crate::dsp::resampler::Channelizer;
use crate::slow::{HALF_BAND, RATE, SlowConfig};

/// A line must stand this far above what is around it, dB.
const LINE: f32 = 15.0;
/// How far around the line the arrow is shown, Hz.
const SEEN: f64 = 15.0;

/// A steady carrier that grows weaker for a moment every second: shorter for a 0, longer for a 1.
/// (The bits are chance and no real time.)
pub fn example() -> Option<Story> {
    let rate = 8_000u32;
    let mut rng = noise::Rng(5);
    let mut x = noise::noise(rate as usize * 12, 0.05, &mut rng);
    let bit: Vec<bool> = (0..13).map(|_| rng.uniform() < 0.5).collect();
    let mut level = 1.0;
    for (n, v) in x.iter_mut().enumerate() {
        let t = n as f64 / rate as f64 + 0.4;
        let into = t.fract();
        let to = if into < if bit[t as usize] { 0.2 } else { 0.1 } { 0.15 } else { 1.0 };
        // the aerial's own ringing rounds the edges
        level += (to - level) * 0.02;
        *v += C32::from_polar(0.05 * level as f32, (std::f64::consts::TAU * (2.3 * t).fract()) as f32);
    }
    let cfg = SlowConfig { freq: 77_500, ..Default::default() };
    find(&Frozen::from_samples(&x, rate, 77_500.0), &cfg).pop()
}

pub fn find(f: &Frozen, cfg: &SlowConfig) -> Vec<Story> {
    let rate = f.tuning.rate as f64;
    // (as the receiver reads it)
    let tuned = cfg.freq as f64 * (1.0 + cfg.error_ppm * 1e-6);
    let offset = tuned - f.tuning.center;
    if offset.abs() + HALF_BAND > rate / 2.0 || f.seconds() < 3.0 {
        return Vec::new();
    }
    let mut c = Channelizer::new(rate, RATE, HALF_BAND);
    c.set_offset(offset);
    let mut z = Vec::new();
    let step = 1 << 18;
    for from in (0..f.len()).step_by(step) {
        c.process(&f.samples(from, from + step as u64), &mut z);
    }
    // (the filters have to fill first)
    z.drain(..(RATE * 0.3) as usize);
    let long = z.len() as f64 / RATE;
    let Some((all, line, snr)) = line(&z, cfg) else {
        return Vec::new();
    };
    let arrow = baseband(&z, RATE, line, SEEN, 1);
    let dips = dips(&arrow);
    let mut pages = vec![narrow(all, line, long, cfg, snr), turning(&arrow, line, cfg)];
    if let Some(d) = &dips {
        pages.push(seconds(&arrow, d));
    }
    pages.push(width(&z, line, cfg));
    let bits: String = dips.iter().flat_map(|d| &d.1).map(|d| if d.2 { '1' } else { '0' }).collect();
    vec![Story {
        name: format!("Line at {:.2} Hz", cfg.freq as f64 + line),
        says: if bits.is_empty() { String::new() } else { format!("seconds: {bits}") },
        at: 0.0,
        strength_db: Some(snr),
        complete: true,
        strip: Strip::new(&arrow, 0.0, RATE as f32, "s", &[]),
        pages,
    }]
}

/// The spectrum (dB, from -150 to 150 Hz), and the strongest line near the mode's filter: where
/// from the tuned frequency, and how far above the noise.
fn line(z: &[C32], cfg: &SlowConfig) -> Option<(Vec<f32>, f64, f32)> {
    let n = (z.len() * 2).next_power_of_two();
    let mut b: Vec<C32> = (z.iter().enumerate())
        .map(|(k, v)| v * (0.5 - 0.5 * (std::f32::consts::TAU * k as f32 / z.len() as f32).cos()))
        .collect();
    b.resize(n, C32::default());
    rustfft::FftPlanner::new().plan_fft_forward(n).process(&mut b);
    let hz = RATE / n as f64;
    let at = |k: i64| b[k.rem_euclid(n as i64) as usize].norm_sqr();
    let edge = (HALF_BAND / hz) as i64;
    let mut sorted: Vec<f32> = (-edge..=edge).map(at).collect();
    sorted.sort_by(f32::total_cmp);
    let floor = sorted[sorted.len() / 2];
    let reach = cfg.capture.max(cfg.width / 2.0);
    let near = ((cfg.offset - reach) / hz) as i64..=((cfg.offset + reach) / hz) as i64;
    let k = near.filter(|k| k.abs() < edge).max_by(|&a, &b| at(a).total_cmp(&at(b)))?;
    // between the bins: a parabola through the top
    let (l, m, r) = (db(at(k - 1)), db(at(k)), db(at(k + 1)));
    let snr = m - db(floor);
    if snr < LINE {
        return None;
    }
    let beside = if (l - 2.0 * m + r).abs() > 1e-6 { 0.5 * (l - r) / (l - 2.0 * m + r) } else { 0.0 };
    // the strongest in each of some 1200 columns
    let wide = (2 * edge as usize / 1200).max(1);
    let all: Vec<f32> = (-edge..edge).collect::<Vec<_>>().chunks(wide).map(|c| db(c.iter().map(|&k| at(k)).fold(0.0, f32::max) / floor)).collect();
    Some((all, (k as f64 + beside as f64) * hz, snr))
}

/// Moments of weakness once a second: the level that counts as weak, and from, to (seconds) and
/// whether it is a long one.
type Dips = (f32, Vec<(f32, f32, bool)>);

fn dips(arrow: &[C32]) -> Option<Dips> {
    let y: Vec<f32> = arrow.iter().map(|v| v.norm()).collect();
    let mut sorted = y.clone();
    sorted.sort_by(f32::total_cmp);
    let half = sorted[sorted.len() * 3 / 4] * 0.6;
    let mut all: Vec<(f32, f32)> = Vec::new();
    let mut from = None;
    for (k, &v) in y.iter().enumerate() {
        let t = k as f32 / RATE as f32;
        match from {
            None if v < half && k > 0 => from = Some(t),
            Some(a) if v > half => {
                // (shorter ones are noise)
                if t - a > 0.05 {
                    all.push((a, t));
                }
                from = None;
            }
            _ => {}
        }
    }
    let steady = all.windows(2).filter(|w| (w[1].0 - w[0].0 - 1.0).abs() < 0.06).count();
    (all.len() >= 3 && steady * 4 >= (all.len() - 1) * 3 && all.iter().all(|d| d.1 - d.0 < 0.6))
        .then(|| (half, all.into_iter().map(|(a, b)| (a, b, b - a > 0.15)).collect()))
}

fn narrow(all: Vec<f32>, line: f64, long: f64, cfg: &SlowConfig, snr: f32) -> Page {
    let top = all.iter().fold(0.0f32, |a, &b| a.max(b));
    let (a, b) = (-HALF_BAND as f32, HALF_BAND as f32);
    Page {
        title: "A line in a very narrow piece",
        part: None,
        pictures: vec![picture("Strength at every frequency (dB above the noise)", Drawn::Graph(Graph::of(all, (a, b), "Hz", "dB").range(-10.0, top + 8.0).mark(line as f32, "the line")))],
        short: "The whole picture is only 300 Hz wide, a thousandth of a radio station. A signal that hardly changes needs almost no room: \
                it is a thin line."
            .into(),
        curious: vec![
            format!("The line is at {:.2} Hz. It stands {snr:.0} dB above the noise.", cfg.freq as f64 + line),
            format!("In {long:.0} seconds the app can tell apart what is about {:.2} Hz apart. To see ten times finer, it must listen ten times longer. That is why the mode is so slow.", 1.5 / long),
            source("windows/src/slow.rs", "Receiver::row"),
        ],
    }
}

fn turning(arrow: &[C32], line: f64, cfg: &SlowConfig) -> Page {
    let level = rms(arrow);
    let y = arrow.iter().map(|v| v.norm() / level * 100.0).collect();
    let mean: C32 = arrow.iter().sum();
    let angle = arrow.iter().map(|v| (v * mean.conj()).arg().to_degrees()).collect();
    let turns = cfg.freq as f64 + line;
    Page {
        title: "Watch the arrow in real time",
        part: None,
        pictures: vec![picture(
            "The arrow, not slowed down",
            Drawn::Motion(Motion {
                slow: 1.0,
                curves: vec![Curve::of("Length", "%", y, 0.0, 160.0, POINT), Curve::of("Direction", "°", angle, -180.0, 180.0, SECOND)],
                ..Motion::new(arrow.to_vec(), RATE)
            }),
        )],
        short: format!(
            "The wave itself turns {turns:.0} times a second. The app turns along with it, so the arrow almost stands still. What still \
             moves is the message, and noise."
        ),
        curious: vec![
            "If the direction drifts slowly, the clocks of transmitter and receiver differ a little, or the way of the wave has changed.".into(),
            "One degree is a tiny piece of the way: with a wave 4 km long about 11 metres.".into(),
            source("windows/src/slow.rs", "Receiver::advance_points"),
        ],
    }
}

fn seconds(arrow: &[C32], d: &Dips) -> Page {
    let long = arrow.len() as f32 / RATE as f32;
    let level = rms(arrow);
    let mut g = Graph::of(arrow.iter().map(|v| v.norm() / level).collect(), (0.0, long), "s", "").range(0.0, 1.6).level(d.0 / level, "weak below this", TEXT);
    for &(a, b, one) in &d.1 {
        g = g.span(a, b, "", if one { SECOND } else { POINT }).mark(a, if one { "1" } else { "0" });
    }
    let ones = d.1.iter().filter(|d| d.2).count();
    Page {
        title: "Once a second it grows weak",
        part: None,
        pictures: vec![picture("Length of the arrow", Drawn::Graph(g))],
        short: "The moment it grows weak is the start of a second. How long it stays weak is the message: a tenth of a second means 0, two \
                tenths mean 1. Radio clocks listen to exactly this."
            .into(),
        curious: vec![
            format!("In this piece were {} seconds, {ones} of them a 1.", d.1.len()),
            "The German time signal DCF77 works like this. It takes 59 bits, so a whole minute, to say the time and date once. The app doesn't read the time from it.".into(),
            source("windows/src/slow.rs", "Receiver::advance_points"),
        ],
    }
}

fn width(z: &[C32], line: f64, cfg: &SlowConfig) -> Page {
    // narrower than this the filter would be longer than the piece
    let (wide, thin) = (50.0, cfg.width.clamp(1.0, 20.0));
    let level = |w: f64| -> Vec<f32> { baseband(z, RATE, line, w / 2.0, 1).iter().map(|v| v.norm()).collect() };
    let (a, b) = (level(wide), level(thin));
    let k = 1.0 / rms(&b.iter().map(|&v| C32::new(v, 0.0)).collect::<Vec<_>>());
    let long = z.len() as f32 / RATE as f32;
    let scale = |v: Vec<f32>| v.iter().map(|v| v * k).collect::<Vec<_>>();
    let g = Graph::of(scale(a), (0.0, long), "s", "").range(0.0, 2.2).named("50 Hz wide").and(scale(b), SECOND, "narrow");
    Page {
        title: "Slow means far",
        part: None,
        pictures: vec![picture(format!("Length of the arrow with two filters: 50 Hz, and {thin} Hz"), Drawn::Graph(g))],
        short: format!(
            "A narrow filter lets the signal through but little of the noise. {thin} Hz instead of 50 Hz lets in {:.0} times less noise. The \
             price: everything quick is smoothed away as well.",
            wide / thin
        ),
        curious: vec![
            format!("That is {:.0} dB less noise. So a transmitter could be that much weaker and still be received.", 10.0 * (wide / thin).log10()),
            "Amateurs send this way around the world with less power than a torch: a few letters take minutes.".into(),
            source("windows/src/slow/eye.rs", "select"),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_time_signal() {
        let s = example().unwrap();
        s.check();
        assert_eq!(s.pages.len(), 4);
        assert_eq!(s.name, "Line at 77502.30 Hz");
        // the same chance as in the example
        let mut rng = noise::Rng(5);
        noise::noise(96_000, 0.05, &mut rng);
        let bits: String = (0..13).map(|_| if rng.uniform() < 0.5 { '1' } else { '0' }).collect();
        // (the first second had begun before)
        assert_eq!(s.says, format!("seconds: {}", &bits[1..]));
    }

    #[test]
    fn steady_and_nothing() {
        let mut rng = noise::Rng(6);
        let x = noise::noise(48_000, 0.05, &mut rng);
        let cfg = SlowConfig { freq: 77_500, offset: -4.0, ..Default::default() };
        assert!(find(&Frozen::from_samples(&x, 8_000, 77_000.0), &cfg).is_empty());
        let y: Vec<C32> = (x.iter().enumerate())
            .map(|(k, v)| v + C32::from_polar(0.03, ((k as f64 * 495.0 / 8_000.0).fract() * std::f64::consts::TAU) as f32))
            .collect();
        let s = find(&Frozen::from_samples(&y, 8_000, 77_000.0), &cfg);
        s[0].check();
        assert_eq!((s[0].pages.len(), s[0].name.as_str()), (3, "Line at 77495.00 Hz"));
    }
}
