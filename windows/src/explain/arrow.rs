//! Radio as an arrow: AM, FM, single sideband, Morse, and what a radio station hides beside the music.
//!
//! ```text
//!  frozen signal ─▶ Channelizer ─▶ the mode's demodulator ─▶ sound      (the same code as when listening)
//!                                    │ arrow()      │ MPX (broadcast FM)
//!                                    ▼              ▼
//!                                  Motion    pilot, stereo, RDS ─▶ arrow, bits, blocks, name
//! ```
//!
//! A receiver sees a radio wave as an arrow, 96 000 or 192 000 times a second: how long it is and where
//! it points. AM puts the sound into its length, FM into how fast it turns. The [`Motion`] picture
//! shows the arrow moving, slowed down, beside the sound that the demodulator made from it. The sound
//! is moved to where it belongs, as the filters let it come out a little later.

use super::*;
use crate::dsp::demod::{AUDIO_RATE, Demod};
use crate::dsp::filters::{DecimFirR, design_lowpass};
use crate::dsp::lab::{LabAnalyzer, LabMod, LabParams};
use crate::dsp::mpx::{MAX_DEVIATION_HZ, MPX_RATE, fm_modulate};
use crate::dsp::resampler::Channelizer;
use crate::rds::{BlockSync, GroupParser, PTY_RDS, RdsBlock, RdsDemodulator, RdsTrace};
use rustfft::FftPlanner;
use std::f64::consts::TAU;

/// Longer pieces show nothing more, and take memory. Morse is slow and needs more.
fn longest(mode: Mode) -> f64 {
    if mode == Mode::Cw { 12.0 } else { 4.0 }
}

/// How much of the running signal the live view needs for one picture, seconds.
pub fn live_seconds(mode: Mode) -> f64 {
    match mode {
        // the stereo and RDS loops need a moment to lock
        Mode::Wfm => 1.6,
        Mode::Cw => 1.5,
        _ => 0.3,
    }
}

/// What the mode's demodulator made of the signal.
struct Heard {
    /// the channel before the mode's own filter
    wide: Vec<C32>,
    /// the arrow the sound was made from, at `arrow_rate`
    arrow: Vec<C32>,
    rate: f64,
    arrow_rate: f64,
    /// left and right at 48 kHz, starting where `arrow` starts
    sound: Vec<[f32; 2]>,
    /// broadcast FM: everything the transmitter put into the frequency; 1.0 = 75 kHz
    mpx: Vec<f32>,
    /// how strong its 19 kHz tone is, if the stereo decoder has locked to it
    pilot: Option<f32>,
}

fn hear(f: &Frozen, l: &Listening) -> Option<Heard> {
    let rate_in = f.tuning.rate as f64;
    let offset = l.channel - f.tuning.center;
    let rate = l.mode.baseband_rate() as f64;
    if offset.abs() > rate_in / 2.0 || f.seconds() < 0.1 || rate_in < rate {
        return None;
    }
    let from = f.len().saturating_sub((longest(l.mode) * rate_in) as u64);
    // the same steps as in the engine
    let pass = if l.mode == Mode::Wfm { 96_000.0 } else { rate * 0.45 };
    let mut channel = Channelizer::new(rate_in, rate, pass);
    channel.set_offset(offset);
    let mut demod = Demod::new(l.mode, l.width);
    let (mut wide, mut arrow, mut sound, mut mpx) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let piece = (rate_in * 0.02) as u64;
    let mut at = from;
    let (mut bb, mut out) = (Vec::new(), Vec::new());
    while at < f.len() {
        bb.clear();
        out.clear();
        channel.process(&f.samples(at, at + piece), &mut bb);
        demod.process(&bb, &mut out);
        arrow.extend_from_slice(demod.arrow().unwrap_or(&bb));
        if let Demod::Wfm(w) = &demod {
            mpx.extend_from_slice(&w.mpx.mpx);
        }
        wide.extend_from_slice(&bb);
        sound.extend_from_slice(&out);
        at += piece;
    }
    let pilot = match &demod {
        Demod::Wfm(w) if w.mpx.pilot_locked => Some(w.mpx.pilot_level),
        _ => None,
    };
    // the sound comes out later than the arrow it belongs to
    let late = (demod.sound_delay() * AUDIO_RATE as f64).round() as usize;
    sound.drain(..late.min(sound.len()));
    // the filters have to fill first, and the stereo decoder has to lock
    let long = sound.len() as f64 / AUDIO_RATE as f64;
    let settle = if l.mode == Mode::Wfm { (long / 2.0).min(0.8) } else { (long / 3.0).min(0.1) };
    let arrow_rate = if matches!(l.mode, Mode::Lsb | Mode::Usb) { AUDIO_RATE as f64 } else { rate };
    let long = long - settle;
    let cut = |rate: f64| (settle * rate) as usize..((settle + long) * rate) as usize;
    let keep = |v: Vec<C32>, rate: f64| v.get(cut(rate)).map(<[C32]>::to_vec);
    Some(Heard {
        wide,
        arrow: keep(arrow, arrow_rate)?,
        sound: sound.get(cut(AUDIO_RATE as f64))?.to_vec(),
        // (from the start: RDS needs every bit it can get)
        mpx,
        rate,
        arrow_rate,
        pilot,
    })
    .filter(|h| h.arrow.len() > 1000 && h.sound.len() > 100)
}

impl Heard {
    fn mono(&self) -> Vec<f32> {
        self.sound.iter().map(|s| (s[0] + s[1]) / 2.0).collect()
    }
    /// The sound as a curve below the arrow.
    fn sound_curve(&self) -> Curve {
        Curve::around_zero("The sound", "", self.mono(), GOOD)
    }
    fn strip(&self) -> Strip {
        Strip::new(&self.arrow, 0.0, self.arrow_rate as f32, "s", &[])
    }
    /// The channel in the spectrum, with what the filter lets through.
    fn spectrum(&self, from: f64, to: f64, reach: f64, what: &str) -> Graph {
        let y = spectrum(&self.wide, self.rate, -reach, reach);
        let top = y.iter().copied().fold(f32::MIN, f32::max);
        Graph::of(y, (-reach as f32 / 1e3, reach as f32 / 1e3), "kHz", "dB")
            .range(top - 80.0, top + 8.0)
            .span(from as f32 / 1e3, to as f32 / 1e3, what, GOOD)
    }
}

/// Average spectrum from `lo` to `hi` Hz, dB.
fn spectrum(x: &[C32], rate: f64, lo: f64, hi: f64) -> Vec<f32> {
    let n = 4096.min(x.len());
    let fft = FftPlanner::new().plan_fft_forward(n);
    let window: Vec<f32> = (0..n)
        .map(|i| {
            let a = TAU * i as f64 / n as f64;
            ((0.42 - 0.5 * a.cos() + 0.08 * (2.0 * a).cos()) / 0.42 / n as f64) as f32
        })
        .collect();
    let mut sum = vec![0f32; n];
    // up to 50 pieces, spread over the whole length
    let pieces = (x.len() / n).clamp(1, 50);
    for k in 0..pieces {
        let from = if pieces > 1 { (x.len() - n) * k / (pieces - 1) } else { 0 };
        let mut b: Vec<C32> = x[from..from + n].iter().zip(&window).map(|(v, w)| v * w).collect();
        fft.process(&mut b);
        sum.iter_mut().zip(&b).for_each(|(s, v)| *s += v.norm_sqr() / pieces as f32);
    }
    let bin = |hz: f64| (hz / rate * n as f64).round() as i64;
    (bin(lo)..=bin(hi)).map(|k| db(sum[k.rem_euclid(n as i64) as usize])).collect()
}

/// A steady tone in a sound: its frequency in Hz. None for speech, music and noise.
pub fn tone(y: &[f32], rate: f64) -> Option<f64> {
    let n = y.len().min(16_384);
    let y = &y[y.len() - n..];
    let mean = y.iter().sum::<f32>() / n as f32;
    let mut b: Vec<C32> = (y.iter().enumerate())
        .map(|(i, v)| C32::new((v - mean) * (0.5 - 0.5 * (TAU * i as f64 / n as f64).cos()) as f32, 0.0))
        .collect();
    FftPlanner::new().plan_fft_forward(n).process(&mut b);
    let p: Vec<f32> = b[..n / 2].iter().map(|v| v.norm_sqr()).collect();
    let k = (3..p.len().saturating_sub(3)).max_by(|&a, &b| p[a].total_cmp(&p[b]))?;
    let all: f32 = p.iter().sum();
    let near: f32 = p[k - 3..=k + 3].iter().sum();
    if near < 0.8 * all {
        return None;
    }
    // the exact place between the points of the spectrum
    let middle: f64 = (k - 3..=k + 3).map(|i| i as f64 * p[i] as f64).sum::<f64>() / near as f64;
    Some(middle * rate / n as f64)
}

/// The lowest and highest value, without the outermost half percent.
fn extremes(y: &[f32]) -> (f32, f32) {
    let step = (y.len() / 50_000).max(1);
    let mut v: Vec<f32> = y.iter().copied().step_by(step).collect();
    v.sort_by(f32::total_cmp);
    (v[v.len() / 200], v[v.len() - 1 - v.len() / 200])
}

/// Removes what is above `hz`, without a delay.
fn smooth(y: &[f32], rate: f64, hz: f64) -> Vec<f32> {
    let mut low = DecimFirR::new(design_lowpass(rate, hz, hz * 0.3, 801), 1);
    let late = low.delay();
    let mut out = Vec::with_capacity(y.len() + late);
    low.process(y, &mut out);
    low.process(&vec![0.0; late], &mut out);
    out.drain(..late);
    out
}

/// "a tone of 1000 Hz", or what else it could be.
fn heard_words(t: Option<f64>) -> String {
    t.map_or("speech, music or noise".into(), |hz| format!("a tone of {hz:.0} Hz"))
}

fn khz(hz: f64) -> String {
    format!("{:.3} kHz", hz / 1e3)
}

const MOVING: &str = "The arrow, slowed down";

fn story(name: &str, says: String, h: &Heard, pages: Vec<Page>) -> Story {
    Story { name: name.into(), says, at: 0.0, strength_db: None, complete: true, strip: h.strip(), pages }
}

/// Listens to the frozen signal with the demodulator of the mode, and shows how it does that.
pub fn look(f: &Frozen, l: &Listening) -> Option<Story> {
    let h = hear(f, l)?;
    match l.mode {
        Mode::Am => Some(am(&h, l)),
        Mode::Nfm => Some(narrow_fm(&h, l)),
        Mode::Wfm => Some(broadcast(&h)),
        Mode::Lsb | Mode::Usb => Some(sideband(&h, l)),
        Mode::Cw => Some(morse(&h, l)),
        Mode::Lab => Some(lab(&h, l)),
        _ => None,
    }
}

fn am(h: &Heard, l: &Listening) -> Story {
    let rate = h.arrow_rate;
    // how fast the arrow turns on average: that is only how far the receiver is tuned beside the carrier
    let turn: C32 = h.arrow.windows(2).map(|w| w[1] * w[0].conj()).sum();
    let beside = turn.arg() as f64 / TAU * rate;
    let still: Vec<C32> = (h.arrow.iter().enumerate())
        .map(|(i, v)| v * C32::from_polar(1.0, -(i as f64 * beside / rate * TAU).rem_euclid(TAU) as f32))
        .collect();
    let length: Vec<f32> = still.iter().map(|v| v.norm()).collect();
    let (lo, hi) = extremes(&length);
    let hi = hi.max(1e-6);
    let depth = (hi - lo) / (hi + lo).max(1e-9) * 100.0;
    let (in_length, in_sound) = (tone(&length, rate), tone(&h.mono(), AUDIO_RATE as f64));
    let w = l.width as f64;
    let part = &length[..((0.02 * rate) as usize).min(length.len())];
    let hz = in_sound.or(in_length);
    let pages = vec![
        Page {
            title: "AM: the arrow's length is the sound",
            part: None,
            pictures: vec![picture(
                MOVING,
                Drawn::Motion(Motion {
                    range: hi * 1.15,
                    slow: 1000.0,
                    curves: vec![Curve::of("Length of the arrow", "", length.clone(), 0.0, hi * 1.1, POINT), h.sound_curve()],
                    ..Motion::new(still, rate)
                }),
            )],
            short: "The receiver sees the radio wave as an arrow. In AM its length carries the sound: when the \
                    loudspeaker should move forward the arrow gets longer, when it should move back the arrow gets \
                    shorter. The app measures the length, and that is the sound."
                .into(),
            curious: vec![
                format!("The length goes up and down like {}. The sound that comes out is {}.", heard_words(in_length), heard_words(in_sound)),
                format!(
                    "The station is {beside:.0} Hz beside the frequency that is tuned in. Because of that the arrow would \
                     turn {:.0} times a second. For AM that makes no difference, so it is left out here.",
                    beside.abs()
                ),
                "The app removes the average length (that is the carrier, which holds no sound) and evens out the volume.".into(),
                format!("There are {rate:.0} arrows a second."),
                source("windows/src/dsp/demod.rs", "AmDemod::process"),
            ],
        },
        Page {
            title: "How deep, and how wide",
            part: None,
            pictures: vec![
                picture(
                    "Length of the arrow",
                    Drawn::Graph(
                        Graph::of(part.to_vec(), (0.0, 1e3 * part.len() as f32 / rate as f32), "ms", "")
                            .range(0.0, hi * 1.2)
                            .level(hi, "longest", SECOND)
                            .level(lo, "shortest", SECOND)
                            .level((hi + lo) / 2.0, "carrier", TEXT),
                    ),
                ),
                picture("Spectrum of the channel (dB)", Drawn::Graph(h.spectrum(-w, w, (w * 1.8).min(rate * 0.45), "filter"))),
            ],
            short: format!(
                "The modulation depth says how much the length changes: here {depth:.0} %. At 100 % the arrow just \
                 shrinks to nothing. In the spectrum the carrier stands in the middle, and the sound is on both \
                 sides of it, mirrored."
            ),
            curious: vec![
                "Depth = (longest - shortest) / (longest + shortest).".into(),
                match hz {
                    Some(hz) => format!("The tone of {hz:.0} Hz makes two lines, {hz:.0} Hz to the left and to the right of the carrier."),
                    None => "Every tone in the sound makes two lines, as far from the carrier as its own frequency.".into(),
                },
                "Most of the power is in the carrier, which says nothing. Single sideband leaves out the carrier and one of the two sides.".into(),
                format!("The filter lets {:.1} kHz through on each side.", w / 1e3),
                source("windows/src/dsp/demod.rs", "AmDemod::process"),
            ],
        },
    ];
    story("AM signal", format!("{}, depth {depth:.0} %", heard_words(hz)), h, pages)
}

fn narrow_fm(h: &Heard, l: &Listening) -> Story {
    let rate = h.arrow_rate;
    let speed: Vec<f32> = frequency(&h.arrow, rate as f32, 1).iter().map(|f| f / 1e3).collect();
    // the noise turns the arrow too, but much faster than the sound does
    let calm = smooth(&speed, rate, 5_000.0);
    let inner = &calm[500.min(calm.len() / 4)..calm.len() - 500.min(calm.len() / 4)];
    let (lo, hi) = extremes(inner);
    let (deviation, middle) = ((hi - lo) / 2.0, inner.iter().sum::<f32>() / inner.len() as f32);
    let (in_speed, in_sound) = (tone(inner, rate), tone(&h.mono(), AUDIO_RATE as f64));
    let hz = in_sound.or(in_speed);
    let long = rms(&h.arrow);
    let w = l.width as f64;
    let part = &inner[..((0.02 * rate) as usize).min(inner.len())];
    let show = (hi - middle).max(0.5) * 1.6;
    let pages = vec![
        Page {
            title: "FM: the arrow's turning is the sound",
            part: None,
            pictures: vec![picture(
                MOVING,
                Drawn::Motion(Motion {
                    range: long * 1.6,
                    slow: 3000.0,
                    curves: vec![
                        Curve::of("How fast it turns", "kHz", speed, middle - show, middle + show, POINT),
                        h.sound_curve(),
                    ],
                    ..Motion::new(h.arrow.clone(), rate)
                }),
            )],
            short: "In FM the arrow always has the same length. The sound is in how fast it turns: to the left when the \
                    loudspeaker should move forward, to the right when it should move back. The app measures from one \
                    arrow to the next how far it has turned, and that is the sound."
                .into(),
            curious: vec![
                format!("The turning speeds up and slows down like {}. The sound that comes out is {}.", heard_words(in_speed), heard_words(in_sound)),
                "One turn a second is 1 Hz, so the speed of the arrow is the same as the frequency.".into(),
                "Noise mostly changes the length, which FM doesn't use. That is why FM sounds clean.".into(),
                format!("There are {rate:.0} arrows a second."),
                source("windows/src/dsp/demod.rs", "NfmDemod::process"),
            ],
        },
        Page {
            title: "How far the frequency moves",
            part: None,
            pictures: vec![
                picture(
                    "Frequency (kHz)",
                    Drawn::Graph(
                        Graph::of(part.to_vec(), (0.0, 1e3 * part.len() as f32 / rate as f32), "ms", "kHz")
                            .range(middle - show, middle + show)
                            .level(hi, "highest", SECOND)
                            .level(lo, "lowest", SECOND)
                            .level(middle, "middle", TEXT),
                    ),
                ),
                picture("Spectrum of the channel (dB)", Drawn::Graph(h.spectrum(-w, w, (w * 1.8).min(rate * 0.45), "filter"))),
            ],
            short: format!(
                "The frequency moves {deviation:.2} kHz up and down. That is the deviation: the further, the louder. \
                 Handheld radios use up to 2.5 or 5 kHz."
            ),
            curious: vec![
                format!("The middle is {:.0} Hz beside the frequency that is tuned in.", middle * 1e3),
                match hz {
                    Some(hz) => format!(
                        "The lines in the spectrum are {hz:.0} Hz apart, the frequency of the tone. FM makes many of them, \
                         and the deviation decides how many are strong."
                    ),
                    None => "A tone makes a whole row of lines in the spectrum, not just two as in AM.".into(),
                },
                "A rule of thumb for the width: twice the deviation plus twice the highest tone.".into(),
                "The deviation is measured on what is below 5 kHz, so that noise doesn't count.".into(),
                source("windows/src/dsp/demod.rs", "NfmDemod::process"),
            ],
        },
    ];
    story("FM signal", format!("{}, deviation {deviation:.2} kHz", heard_words(hz)), h, pages)
}

fn sideband(h: &Heard, l: &Listening) -> Story {
    let upper = l.mode == Mode::Usb;
    let w = l.width as f64;
    let shadow: Vec<f32> = h.arrow.iter().map(|v| v.re).collect();
    let (lo, hi) = extremes(&shadow);
    let top = hi.max(-lo).max(1e-9);
    let hz = tone(&h.mono(), AUDIO_RATE as f64);
    let (side, way, from, to) = if upper { ("upper", "left", 200.0, w) } else { ("lower", "right", -w, -200.0) };
    let pages = vec![
        Page {
            title: "Single sideband: the arrow is the sound",
            part: None,
            pictures: vec![picture(
                MOVING,
                Drawn::Motion(Motion {
                    range: top * 1.3,
                    slow: 1000.0,
                    curves: vec![Curve::around_zero("How far to the right it points", "", shadow, POINT), h.sound_curve()],
                    ..Motion::new(h.arrow.clone(), h.arrow_rate)
                }),
            )],
            short: format!(
                "Here the transmitter sends no carrier, only the sound itself, moved up to a radio frequency. A tone is \
                 an arrow that turns evenly, for the {side} sideband to the {way}. The app looks at the arrow from \
                 below: how far it points to the right is the sound."
            ),
            curious: vec![
                format!("The sound that comes out is {}.", heard_words(hz)),
                "Each turn of the arrow is one wave of the tone. Several tones are several arrows, added up.".into(),
                "If the receiver is tuned 100 Hz beside the station, every tone is 100 Hz too high or too low. That is why voices sound odd until the tuning is right.".into(),
                source("windows/src/dsp/demod.rs", "SsbDemod::process"),
            ],
        },
        Page {
            title: "Only one side",
            part: None,
            pictures: vec![picture("Spectrum of the channel (dB)", Drawn::Graph(h.spectrum(from, to, (w * 1.8).min(h.rate * 0.45), "filter").mark(0.0, "tuned in")))],
            short: format!(
                "AM sends the same sound on both sides of its carrier. Single sideband sends only the {side} side, and \
                 no carrier. So it needs half the room and much less power."
            ),
            curious: vec![
                format!("The filter lets through what is between {} and {}.", khz(from), khz(to)),
                "In amateur radio the lower sideband is usual below 10 MHz and the upper one above it.".into(),
                source("windows/src/dsp/demod.rs", "SsbDemod::set_width"),
            ],
        },
    ];
    story(if upper { "Upper sideband" } else { "Lower sideband" }, heard_words(hz), h, pages)
}

fn morse(h: &Heard, l: &Listening) -> Story {
    let rate = h.arrow_rate;
    let length: Vec<f32> = h.arrow.iter().map(|v| v.norm()).collect();
    let hi = extremes(&length).1.max(1e-6);
    let hz = tone(&h.mono(), AUDIO_RATE as f64);
    let step = (length.len() / 1200).max(1);
    let slow: Vec<f32> = length.chunks(step).map(|c| c.iter().sum::<f32>() / c.len() as f32).collect();
    let mut reader = LabAnalyzer::new(
        rate,
        LabParams { modulation: LabMod::Morse, baud: 100.0, baud_auto: false, window_s: 0.05, trigger: false, width: 2_000 },
    );
    if let Some(dot) = dot_length(&length, hi / 2.0, rate as f32) {
        reader.set_morse_dot(dot);
    }
    reader.process(&h.arrow);
    let s = reader.status(100);
    let read = s.morse.trim().to_string();
    let mut pages = vec![
        Page {
            title: "Morse: the arrow is there, or not",
            part: None,
            pictures: vec![picture(
                MOVING,
                Drawn::Motion(Motion {
                    range: hi * 1.3,
                    slow: 300.0,
                    curves: vec![Curve::of("Length of the arrow", "", length, 0.0, hi * 1.2, POINT), h.sound_curve()],
                    ..Motion::new(h.arrow.clone(), rate)
                }),
            )],
            short: "Morse code is the simplest way to send: the transmitter is on or off. While it is on, the arrow is long. \
                    The app lets it turn 750 times a second, and that is the tone you hear."
                .into(),
            curious: vec![
                format!("The sound that comes out is {}.", heard_words(hz)),
                "Without that trick the arrow would stand still, and there would be nothing to hear.".into(),
                format!("The filter is only {} Hz wide. The narrower it is, the less noise comes through.", l.width),
                source("windows/src/dsp/demod.rs", "CwDemod::process"),
            ],
        },
        Page {
            title: "Dots and dashes",
            part: None,
            pictures: vec![picture(
                "Length of the arrow",
                Drawn::Graph(Graph::of(slow, (0.0, h.arrow.len() as f32 / rate as f32), "s", "").range(0.0, hi * 1.2).level(hi / 2.0, "half", SECOND)),
            )],
            short: if read.is_empty() {
                "A dash is as long as three dots. Between two letters there is a pause of three dots, between two words one of seven.".into()
            } else {
                format!("A dash is as long as three dots, and longer pauses separate letters and words. The app reads: {read}")
            },
            curious: vec![
                if s.morse_wpm > 0.0 && !read.is_empty() {
                    format!("The speed is about {:.0} words a minute. A dot lasts {:.0} ms.", s.morse_wpm, 1200.0 / s.morse_wpm)
                } else {
                    "The speed is given in words a minute. At 20 words a minute a dot lasts 60 ms.".into()
                },
                "The reader comes from the LAB mode. It copes with a steady hand, not with every one.".into(),
                source("windows/src/dsp/lab.rs", "MorseDec::step"),
            ],
        },
    ];
    if h.arrow.len() < (0.5 * rate) as usize {
        // too short for a dot and a dash
        pages.truncate(1);
    }
    story("Morse", if read.is_empty() { heard_words(hz) } else { read }, h, pages)
}

/// How long a dot is, seconds: the average of the shorter ones of the tones. None if they are all alike.
fn dot_length(length: &[f32], half: f32, rate: f32) -> Option<f32> {
    let mut tones = Vec::new();
    let mut run = 0;
    for v in length.iter().chain(&[0.0]) {
        if *v > half {
            run += 1;
        } else {
            // (shorter than 10 ms is a click)
            if run as f32 > 0.01 * rate {
                tones.push(run as f32 / rate);
            }
            run = 0;
        }
    }
    let (lo, hi) = tones.iter().fold((f32::MAX, 0f32), |a, &t| (a.0.min(t), a.1.max(t)));
    let short: Vec<f32> = tones.into_iter().filter(|t| t * t < lo * hi).collect();
    (hi > 2.0 * lo).then(|| short.iter().sum::<f32>() / short.len() as f32)
}

/// The test signals of the LAB mode, with its own analyser.
fn lab(h: &Heard, l: &Listening) -> Story {
    let rate = h.arrow_rate;
    let p = l.lab.clone().unwrap_or(LabParams {
        modulation: LabMod::Fsk2,
        baud: 1000.0,
        baud_auto: true,
        window_s: 0.05,
        trigger: false,
        width: l.width,
    });
    let turns = matches!(p.modulation, LabMod::Fsk2 | LabMod::Fsk4);
    let mut a = LabAnalyzer::new(rate, LabParams { trigger: false, ..p.clone() });
    h.wide.chunks(4096).for_each(|c| a.process(c));
    let s = a.status(1200);
    let length: Vec<f32> = h.arrow.iter().map(|v| v.norm()).collect();
    let hi = extremes(&length).1.max(1e-6);
    let speed: Vec<f32> = frequency(&h.arrow, rate as f32, 1).iter().map(|f| f / 1e3).collect();
    let reach = l.width as f32 / 1e3;
    let mut pages = vec![Page {
        title: "The arrow carries symbols",
        part: None,
        pictures: vec![picture(
            MOVING,
            Drawn::Motion(Motion {
                range: hi * 1.3,
                slow: (s.baud_est.max(p.baud) * 1.5).max(10.0),
                curves: vec![
                    Curve::of("Length of the arrow", "", length, 0.0, hi * 1.2, POINT),
                    Curve::of("How fast it turns", "kHz", speed, -reach, reach, SECOND),
                ],
                ..Motion::new(h.arrow.clone(), rate)
            }),
        )],
        short: if turns {
            "This signal carries data. The arrow keeps its length, and turns at one of a few speeds. Each speed is a symbol."
        } else {
            "This signal carries data. The arrow has one of a few lengths. Each length is a symbol."
        }
        .into(),
        curious: vec![
            format!("Chosen in the LAB mode: {}.", p.modulation.name()),
            format!("The signal is {:.0} Hz beside the frequency that is tuned in.", s.offset_hz),
            source("windows/src/dsp/lab.rs", "LabAnalyzer::process"),
        ],
    }];
    let trace = if turns { &s.trace_f } else { &s.trace_a };
    if trace.len() > 1 && trace.iter().all(|v| v.is_finite()) {
        let mut g = Graph::of(trace.clone(), (0.0, trace.len() as f32 * s.trace_dt * 1e3), "ms", s.unit);
        for (i, v) in s.levels.iter().enumerate() {
            g = g.level(*v, format!("symbol {i}"), part_color(i));
        }
        pages.push(Page {
            title: "Which symbol is it?",
            part: None,
            pictures: vec![picture(if turns { "Frequency (Hz)" } else { "Strength (dB)" }, Drawn::Graph(g))],
            short: "The app measures in the middle of each symbol and takes the level that is nearest.".into(),
            curious: vec![
                format!("Measured speed: {:.0} symbols a second. {} symbols were read.", s.baud_est, s.symbols),
                format!("{:.0} dB above the noise.", s.signal_db - s.noise_db),
                source("windows/src/dsp/lab.rs", "LabAnalyzer::slice"),
            ],
        });
    }
    if !s.frames.is_empty() {
        let rows = s.frames.iter().rev().take(8).map(|f| row(if f.crc_ok { "✔" } else { "✘" }, "frame", f.text.clone())).collect();
        pages.push(Page {
            title: "Read the message",
            part: None,
            pictures: vec![picture("Frames, newest first", Drawn::Rows(rows))],
            short: "The symbols make bits, and a fixed pattern shows where a message starts. At its end stands a checksum. A tick means that it fits.".into(),
            curious: vec![
                format!("Correct: {}, wrong: {}.", s.frames_ok, s.frames_bad),
                "The pattern is 2D D4, then follow the length, the text and a CRC-16.".into(),
                source("windows/src/dsp/lab.rs", "Framer::bit"),
            ],
        });
    }
    let says = s.frames.iter().rev().find(|f| f.crc_ok).map_or(p.modulation.name().into(), |f| f.text.clone());
    story("Test signal", says, h, pages)
}

fn broadcast(h: &Heard) -> Story {
    let rate = h.rate;
    // (what is shown starts where the sound starts)
    let shown = h.mpx.len() - h.arrow.len().min(h.mpx.len());
    let speed: Vec<f32> = h.mpx[shown..].iter().map(|m| m * MAX_DEVIATION_HZ as f32 / 1e3).collect();
    let (lo, hi) = extremes(&speed);
    let deviation = (hi - lo) / 2.0;
    let long = rms(&h.arrow);
    let rds = Rds::read(&h.mpx, rate);
    let hz = tone(&h.mono(), AUDIO_RATE as f64);
    let tail: Vec<C32> = h.mpx[shown..].iter().map(|&v| C32::new(v, 0.0)).collect();
    let y = spectrum(&tail, rate, 0.0, 66_000.0);
    let top = y.iter().copied().fold(f32::MIN, f32::max);
    let mut pages = vec![
        Page {
            title: "FM: the arrow's turning is the sound",
            part: None,
            pictures: vec![picture(
                MOVING,
                Drawn::Motion(Motion {
                    range: long * 1.6,
                    slow: 10_000.0,
                    curves: vec![Curve::of("How fast it turns", "kHz", speed, -80.0, 80.0, POINT), h.sound_curve()],
                    ..Motion::new(h.arrow.clone(), rate)
                }),
            )],
            short: "A radio station's arrow always has the same length. The music is in how fast it turns, and in which \
                    direction. But it trembles much faster than the sound that comes out: there is more in it than music."
                .into(),
            curious: vec![
                format!("The sound that comes out is {}.", heard_words(hz)),
                format!("The turning speed goes up to {deviation:.0} kHz to either side. 75 kHz is the most that is allowed in Europe."),
                format!("There are {rate:.0} arrows a second."),
                source("windows/src/dsp/mpx.rs", "MpxDemodulator::process"),
            ],
        },
        Page {
            title: "Several signals in one",
            part: None,
            pictures: vec![picture(
                "What the turning contains (dB)",
                Drawn::Graph(
                    Graph::of(y, (0.0, 66.0), "kHz", "dB")
                        .range(top - 80.0, top + 14.0)
                        .span(0.0, 15.0, "left + right", GOOD)
                        .span(23.0, 53.0, "left - right", POINT)
                        .span(54.6, 59.4, "RDS", SECOND)
                        .mark(19.0, "pilot"),
                ),
            )],
            short: "The turning speed is a mixture. The lowest part is what an old mono radio plays. Above what we can hear \
                    there are a steady tone (the pilot), the difference between left and right, and a small data signal \
                    with the station's name."
                .into(),
            curious: vec![
                match h.pilot {
                    Some(p) => format!("The pilot tone at 19 kHz takes {:.1} % of the deviation. 8 to 10 % is usual.", p * 100.0),
                    None => "No pilot tone was found at 19 kHz: this station is in mono, or too weak.".into(),
                },
                match &rds {
                    Some(r) => format!("The data signal at 57 kHz takes {:.1} %.", r.level * 100.0),
                    None => "The app could not read a data signal at 57 kHz.".into(),
                },
                "Noise in FM rises with the frequency. That is why weak stations hiss in stereo but not in mono, and why RDS is the first to go.".into(),
                source("windows/src/dsp/mpx.rs", "MpxDemodulator::process"),
            ],
        },
    ];
    if let Some(pilot) = h.pilot {
        pages.push(stereo(h, &tail, pilot));
    }
    let mut says = heard_words(hz);
    if let Some(r) = rds {
        if !r.station.ps.trim().is_empty() {
            says = r.station.ps.trim().to_string();
        }
        pages.extend(r.pages());
    }
    story("Radio station", says, h, pages)
}

/// The pilot tone, and what it is good for.
fn stereo(h: &Heard, mpx: &[C32], pilot: f32) -> Page {
    let rate = h.rate;
    let piece = &mpx[..20_000.min(mpx.len())];
    // the pilot tone alone: moved to 0 Hz, filtered, and moved back
    let slow = baseband(piece, rate, 19_000.0, 1_000.0, 1);
    let n = (rate * 0.0004) as usize;
    let from = 5_000.min(piece.len() / 2);
    // (eight points per sample, as five for a whole wave would look like a saw)
    let turn = |i: usize| C32::from_polar(1.0, ((i as f64 / 8.0 * 19_000.0 / rate).fract() * TAU) as f32);
    let arrow: Vec<C32> = (from * 8..(from + n) * 8).map(|i| slow[i / 8] * turn(i) / (pilot / 2.0)).collect();
    // doubling the angle doubles the frequency
    let double: Vec<f32> = arrow.iter().map(|v| (v * v).re).collect();
    let k = ((from as f64 / rate) * AUDIO_RATE as f64) as usize;
    let part = &h.sound[k..(k + 960).min(h.sound.len())];
    let side = |c: usize| part.iter().map(|s| s[c]).collect::<Vec<f32>>();
    let top = part.iter().flatten().fold(1e-3f32, |a, v| a.max(v.abs())) * 1.2;
    Page {
        title: "Stereo",
        part: None,
        pictures: vec![
            picture(
                "The pilot tone, and the same twice as fast",
                Drawn::Graph(
                    Graph::of(arrow.iter().map(|v| v.re).collect(), (0.0, 0.4), "ms", "")
                        .range(-1.4, 1.6)
                        .named("19 kHz")
                        .and(double, SECOND, "38 kHz"),
                ),
            ),
            picture(
                "What comes out",
                Drawn::Graph(
                    Graph::of(side(0), (0.0, part.len() as f32 / 48.0), "ms", "")
                        .range(-top, top)
                        .named("left")
                        .and(side(1), SECOND, "right"),
                ),
            ),
        ],
        short: "The difference between left and right was moved up to 38 kHz, out of the way of mono radios. To bring it down \
                again the receiver needs exactly the same 38 kHz. It gets them from the pilot tone, by doubling it. \
                Sum plus difference gives left, sum minus difference gives right."
            .into(),
        curious: vec![
            "The app follows the pilot tone with a loop that corrects itself (a PLL), so its own tone is in step to a fraction of a turn.".into(),
            "38 kHz itself is not sent, as it would only cost power. The weak pilot tone in the gap between the two parts is enough.".into(),
            source("windows/src/dsp/mpx.rs", "MpxDemodulator::process"),
        ],
    }
}

/// The data signal of a radio station.
struct Rds {
    trace: Box<RdsTrace>,
    bits: Vec<u8>,
    blocks: Vec<RdsBlock>,
    station: crate::rds::RdsStation,
    level: f32,
}

/// The rate of the RDS arrow, and how many of them a bit has.
const RDS_RATE: f64 = MPX_RATE as f64 / 16.0;
const PER_BIT: f64 = RDS_RATE / 1187.5;

impl Rds {
    /// The app's RDS decoder, one part after the other. None if it doesn't find a station.
    fn read(mpx: &[f32], rate: f64) -> Option<Rds> {
        let mut demod = RdsDemodulator::new(rate);
        demod.trace = Some(Box::default());
        let mut bits = Vec::new();
        mpx.chunks(4096).for_each(|c| demod.process(c, &mut bits));
        let mut sync = BlockSync::new();
        sync.trace = Some(Vec::new());
        let mut groups = Vec::new();
        bits.iter().for_each(|&b| sync.push_bit(b, &mut groups));
        let mut parser = GroupParser::new();
        groups.into_iter().for_each(|g| parser.parse(g));
        let blocks = sync.trace.take()?;
        let good = blocks.iter().filter(|b| b.ok).count();
        (good >= 4 && good * 2 > blocks.len()).then(|| Rds {
            trace: demod.trace.take().unwrap_or_default(),
            bits,
            blocks,
            station: parser.st,
            level: demod.carrier_level,
        })
    }

    /// The last blocks A, B, C, D in a row, whole if possible: number of the first.
    fn group(&self) -> Option<usize> {
        let whole = |all: bool| {
            (0..self.blocks.len().saturating_sub(3)).rev().find(|&i| {
                self.blocks[i].position == 0 && self.blocks[i].end >= 26 && (!all || self.blocks[i..i + 4].iter().all(|b| b.ok))
            })
        };
        whole(true).or_else(|| whole(false))
    }

    fn pages(&self) -> Vec<Page> {
        let Some(first) = self.group() else { return Vec::new() };
        let blocks = &self.blocks[first..first + 4];
        let start = blocks[0].end - 26;
        let t = &self.trace;
        // the arrow around this group, with 2 bits before and after it
        let place = |bit: usize| t.decisions.get(bit).map_or(t.arrow.len() as f64, |d| d.0);
        let from = (place(start) - 3.0 * PER_BIT).max(0.0) as usize;
        let to = ((place(blocks[3].end - 1) + 2.0 * PER_BIT) as usize).min(t.arrow.len());
        let arrow: Vec<C32> = t.arrow[from..to].iter().map(|v| C32::new(v[0], v[1])).collect();
        let size = rms(&arrow);
        let matched: Vec<f32> = t.matched[from..to].to_vec();
        let marks = (start..blocks[3].end)
            .filter_map(|b| Some((((t.decisions.get(b)?.0 - from as f64) / RDS_RATE) as f32, self.bits[b].to_string())))
            .collect();
        let points = arrow.iter().map(|v| v.re / size).collect();
        let bits: Vec<bool> = self.bits[start..blocks[3].end].iter().map(|&b| b == 1).collect();
        let st = &self.station;
        let kind = blocks[1].data >> 11;
        let group = format!("{}{}", kind >> 1, if kind & 1 == 0 { 'A' } else { 'B' });
        let letters: String = blocks[3].data.to_be_bytes().iter().map(|&b| crate::rds::rds_char(b as u16)).collect();
        let what = match kind >> 1 {
            0 => format!("letters {} and {} of the name: \"{letters}\"", (blocks[1].data & 3) * 2 + 1, (blocks[1].data & 3) * 2 + 2),
            2 => "a piece of the text about the programme".into(),
            4 => "the time of day".into(),
            14 => "about another station of the same broadcaster".into(),
            _ => "a piece of another service".into(),
        };
        let names = ["A: which station", "B: what kind", "C: extra", "D: contents"];
        let state = |b: &RdsBlock| match (b.ok, b.corrected) {
            (true, false) => "correct",
            (true, true) => "repaired",
            _ => "wrong, not used",
        };
        let good = self.blocks.iter().filter(|b| b.ok).count();
        let text = |s: &str| if s.trim().is_empty() { "not yet complete".to_string() } else { s.trim().to_string() };
        let mut rows = vec![
            row("", "Name", text(&st.ps)),
            row("", "Text", text(&st.rt)),
            row("", "Kind of programme", st.pty.map_or("", |p| PTY_RDS[p as usize & 31])),
            row("", "Number (PI)", st.pi.map_or(String::new(), |p| format!("{p:04X}"))),
            row("", "Traffic news", if st.tp { "yes, sometimes" } else { "no" }),
        ];
        if !st.af.is_empty() {
            let all: Vec<String> = st.af.iter().map(|f| format!("{f:.1}")).collect();
            rows.push(row("", "Also on (MHz)", all.join(", ")));
        }
        if let Some(c) = &st.clock {
            rows.push(row("", "Time", c.clone()));
        }
        vec![
            Page {
                title: "RDS: an arrow that flips",
                part: None,
                pictures: vec![picture(
                    "The arrow of the data signal, slowed down",
                    Drawn::Motion(Motion {
                        range: size * 2.2,
                        slow: 1000.0,
                        curves: vec![
                            Curve::of("Right or left", "", points, -2.2, 2.2, POINT),
                            Curve { marks, ..Curve::around_zero("First half minus second half", "", matched, SECOND) },
                        ],
                        ..Motion::new(arrow, RDS_RATE)
                    }),
                )],
                short: "The data signal is an arrow as well. It doesn't turn, it flips: to the right or to the left. In the middle \
                        of every bit it changes sides. The app compares the first half of each bit with the second half, \
                        and then with the bit before: changed means 1, the same means 0."
                    .into(),
                curious: vec![
                    "There are 1187.5 bits a second: 57 kHz divided by 48.".into(),
                    "Because the arrow flips in every bit, the data signal is on average zero at 57 kHz, where the pilot tone's third multiple would disturb it.".into(),
                    "The app can't know which side is right and which is left. As only the change counts, that doesn't matter.".into(),
                    "The upright lines show where each bit was decided, and which one it is.".into(),
                    source("windows/src/rds.rs", "RdsDemodulator::baseband"),
                ],
            },
            Page {
                title: "Bits make blocks",
                part: None,
                pictures: vec![
                    picture(
                        "One group: 104 bits",
                        super::bits(&bits, 1, 26, |i| if i % 26 < 16 { part_color(i / 26) } else { TEXT }),
                    ),
                    picture(
                        "What they mean",
                        Drawn::Rows(blocks.iter().zip(names).map(|(b, n)| row(format!("{:04X}", b.data), n, state(b))).collect()),
                    ),
                ],
                short: format!(
                    "26 bits make a block: 16 bits of data (coloured) and 10 bits to check them (grey). Four blocks make a group. \
                     This one is of the kind {group}, {what}."
                ),
                curious: vec![
                    "The 10 check bits do two jobs. They show whether the block is right, and which of the four it is. So the app finds the start of a block without any mark in between.".into(),
                    "If one or two neighbouring bits are wrong, the check bits tell which ones, and the app repairs them.".into(),
                    format!("In this piece of signal {good} of {} blocks were good, {} of them repaired.", self.blocks.len(), self.blocks.iter().filter(|b| b.corrected).count()),
                    source("windows/src/rds.rs", "BlockSync::push_bit"),
                ],
            },
            Page {
                title: "The station introduces itself",
                part: None,
                pictures: vec![picture("Collected from all groups", Drawn::Rows(rows))],
                short: if st.ps.trim().is_empty() {
                    "The name has 8 letters and comes in four pieces of two letters. This piece of signal is too short for all of them.".into()
                } else {
                    format!(
                        "The name has 8 letters and comes in four pieces of two letters. Put together they say \"{}\". That is what a \
                         car radio shows.",
                        st.ps.trim()
                    )
                },
                curious: vec![
                    "A group takes 88 ms, so there are about 11 a second. The longer text takes several seconds.".into(),
                    "The number (PI) is the same on all transmitters of a station. With it a car radio finds the strongest one while driving.".into(),
                    source("windows/src/rds.rs", "GroupParser::parse"),
                ],
            },
        ]
    }
}

// ---------------------------------------------------------------- examples

/// Something to listen to that is computed at the mode's own rate.
fn computed(mode: Mode, width: u32, x: Vec<C32>) -> Option<Story> {
    // a little noise, as there always is
    let mut seed = 7u32;
    let mut noise = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed as f32 / u32::MAX as f32 - 0.5) * 0.004
    };
    let x: Vec<C32> = x.iter().map(|v| v * 0.4 + C32::new(noise(), noise())).collect();
    let f = Frozen::from_samples(&x, mode.baseband_rate(), 0.0);
    look(&f, &Listening { width, ..Listening::new(mode, 0.0) })
}

/// A carrier at `beside` Hz with a tone of `hz` in its length.
fn am_tone(rate: f64, seconds: f64, beside: f64, hz: f64, depth: f64) -> Vec<C32> {
    (0..(rate * seconds) as usize)
        .map(|i| {
            let t = i as f64 / rate;
            C32::from_polar((0.5 * (1.0 + depth * (TAU * hz * t).sin())) as f32, (TAU * beside * t).rem_euclid(TAU) as f32)
        })
        .collect()
}

/// A carrier whose frequency goes `deviation` Hz up and down, `hz` times a second.
fn fm_tone(rate: f64, seconds: f64, beside: f64, hz: f64, deviation: f64) -> Vec<C32> {
    (0..(rate * seconds) as usize)
        .map(|i| {
            let t = i as f64 / rate;
            C32::from_polar(1.0, (TAU * beside * t - deviation / hz * (TAU * hz * t).cos()).rem_euclid(TAU) as f32)
        })
        .collect()
}

pub fn am_example() -> Option<Story> {
    computed(Mode::Am, 5_000, am_tone(96_000.0, 1.0, 40.0, 1_000.0, 0.5))
}

pub fn fm_example() -> Option<Story> {
    computed(Mode::Nfm, 6_000, fm_tone(96_000.0, 1.0, 0.0, 1_000.0, 2_500.0))
}

pub fn ssb_example() -> Option<Story> {
    let x = (0..96_000).map(|i| {
        let t = i as f64 / 96_000.0;
        C32::from_polar(0.6, (TAU * 700.0 * t).rem_euclid(TAU) as f32) + C32::from_polar(0.3, (TAU * 1_900.0 * t).rem_euclid(TAU) as f32)
    });
    computed(Mode::Usb, 2_800, x.collect())
}

pub fn morse_example() -> Option<Story> {
    // "CQ" twice, a dot lasts 50 ms
    let mut on = vec![false; 4];
    for letter in ["-.-.", "--.-", " ", "-.-.", "--.-", " "] {
        for c in letter.chars() {
            on.extend(match c {
                '-' => &[true, true, true, false][..],
                '.' => &[true, false][..],
                _ => &[false, false, false, false][..],
            });
        }
        on.extend([false, false]);
    }
    let dot = 2_400;
    let mut size = 0f32;
    let x = (0..on.len() * dot).map(|i| {
        // (it doesn't switch on at once: that would click)
        size += (on[i / dot] as u8 as f32 - size) * 0.01;
        C32::new(size, 0.0)
    });
    computed(Mode::Cw, 400, x.collect())
}

/// A made-up station in stereo: a different tone in each ear, and its name.
fn station(seconds: f64) -> Vec<C32> {
    let rate = MPX_RATE as f64;
    let groups = crate::rds::example::ps_groups(0x8ABC, "ARROW FM");
    let long = (seconds * 1187.5 / 416.0).ceil() as usize;
    let bits: Vec<u8> = (0..long).flat_map(|_| groups.iter().flat_map(|g| crate::rds::example::group_bits(*g, false))).collect();
    let data = crate::rds::example::subcarrier(&bits, rate);
    let mpx: Vec<f32> = (data[..(seconds * rate) as usize].iter().enumerate())
        .map(|(i, rds)| {
            let t = i as f64 / rate;
            let (l, r) = (0.6 * (TAU * 440.0 * t).sin(), 0.5 * (TAU * 1_100.0 * t).sin());
            let pilot = 0.09 * (TAU * 19_000.0 * t).sin();
            let difference = (l - r) / 2.0 * (TAU * 38_000.0 * t).sin();
            ((l + r) / 2.0 + pilot + difference + 0.045 * rds) as f32
        })
        .collect();
    fm_modulate(&mpx)
}

pub fn station_example() -> Option<Story> {
    computed(Mode::Wfm, 100_000, station(2.2))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn motion(s: &Story, page: usize) -> &Motion {
        match &s.pages[page].pictures[0].what {
            Drawn::Motion(m) => m,
            _ => panic!("{}", s.pages[page].title),
        }
    }

    /// The step's goal: the arrow matches the sound. A tone of 1 kHz and 50 % arrives as such, from
    /// anywhere in the band.
    #[test]
    fn am_tone_is_right() {
        let f = Frozen::from_samples(&am_tone(1_024_000.0, 0.6, 150_300.0, 1_000.0, 0.5), 1_024_000, 7e6);
        let s = look(&f, &Listening::new(Mode::Am, 7.15e6)).unwrap();
        s.check();
        assert_eq!(s.says, "a tone of 1000 Hz, depth 50 %");
        let text = s.texts(false);
        assert!(text.contains("The length goes up and down like a tone of 1000 Hz. The sound that comes out is a tone of 1000 Hz."), "{text}");
        assert!(text.contains("is 300 Hz beside"), "{text}");
        // the arrow is long exactly when the sound is high
        let m = motion(&s, 0);
        let sound = &m.curves[1].y;
        let same = (100..sound.len() - 100)
            .filter(|&i| {
                let long = m.arrow[(i as f64 / 48_000.0 * m.rate) as usize].norm() > m.curves[0].hi / 1.1 * 2.0 / 3.0;
                long == (sound[i] > 0.0)
            })
            .count();
        assert!(same as f32 > 0.93 * (sound.len() - 200) as f32, "{same} of {}", sound.len());
    }

    #[test]
    fn fm_deviation_is_right() {
        let f = Frozen::from_samples(&fm_tone(1_024_000.0, 0.6, -99_800.0, 800.0, 3_000.0), 1_024_000, 145e6);
        let s = look(&f, &Listening { width: 6_000, ..Listening::new(Mode::Nfm, 144.9e6) }).unwrap();
        s.check();
        // (the filter that keeps the noise out takes a little off)
        assert!(["a tone of 800 Hz, deviation 2.99 kHz", "a tone of 800 Hz, deviation 3.00 kHz"].contains(&s.says.as_str()), "{}", s.says);
        assert!(s.texts(false).contains("The middle is 200 Hz beside"), "{}", s.texts(false));
    }

    #[test]
    fn sidebands_and_morse() {
        let s = ssb_example().unwrap();
        s.check();
        assert!(s.pages[0].short.contains("upper sideband to the left"));
        // the lower sideband's filter doesn't let it through
        let s = morse_example().unwrap();
        s.check();
        assert_eq!(s.says, "CQ CQ");
        assert!(s.texts(false).contains("a tone of 750 Hz") || s.texts(false).contains("speech"), "{}", s.texts(false));
    }

    #[test]
    fn station_with_rds() {
        let s = station_example().unwrap();
        s.check();
        assert_eq!((s.says.as_str(), s.pages.len()), ("ARROW FM", 6));
        let text = s.texts(false);
        assert!(text.contains("takes 9.0 % of the deviation"), "{text}");
        assert!(text.contains("8ABC A: which station correct"), "{text}");
        // a bit is decided where the picture shows the mark, and most halves differ clearly
        let m = motion(&s, 3);
        assert_eq!(m.curves[1].marks.len(), 104);
        // the live view works with less
        let f = Frozen::from_samples(&station(live_seconds(Mode::Wfm)), MPX_RATE, 0.0);
        let s = look(&f, &Listening { width: 100_000, ..Listening::new(Mode::Wfm, 0.0) }).unwrap();
        assert_eq!(s.pages.len(), 6);
    }

    /// Noise alone, silence, and far too little: no crash, and no station.
    #[test]
    fn nothing_there() {
        for mode in [Mode::Am, Mode::Nfm, Mode::Wfm, Mode::Lsb, Mode::Cw, Mode::Lab] {
            let mut seed = 1u32;
            let mut r = || {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                seed as f32 / u32::MAX as f32 - 0.5
            };
            let noise: Vec<C32> = (0..400_000).map(|_| C32::new(r(), r())).collect();
            for x in [&noise[..], &vec![C32::default(); 100_000], &noise[..9]] {
                if let Some(s) = look(&Frozen::from_samples(x, 240_000, 0.0), &Listening::new(mode, 0.0)) {
                    s.check();
                    assert!(s.pages.len() < 4, "{}", mode.name());
                }
            }
        }
    }
}
