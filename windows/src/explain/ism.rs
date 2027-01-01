//! Inside the short messages of remote controls, weather and tyre sensors, and smart homes (ISM mode).
//!
//! ```text
//!  frozen signal ─▶ ism::Receiver, as in the mode ─▶ what, when, where ─┬▶ on and off:   pulses, their lengths, bits
//!                                                                       └▶ two tones:    the turning arrow, bits
//! ```
//!
//! **Privacy.** The same rules as in the mode. Smart home messages: who talks to whom, never what they
//! say. Codes and numbers are only in memory, and go when the mode is left ([`super::forgets`]).
//! Encrypted parts stay encrypted. The examples use invented numbers.

use super::fsk::Tones;
use super::*;
use crate::dsp::resampler::Channelizer;
use crate::home::ieee802154::Address;
use crate::home::{self, Class, Device, Packet, System, To, link};
use crate::ism::{self, Item, Receiver};
use crate::remote::protocols::PROTOCOLS;
use crate::remote::pulse::{Order, Pulse};
use crate::remote::{self, Message as Press};
use crate::sensor::{self, Kind, Sensor};

/// More than anybody clicks through.
const MOST: usize = 200;
/// Shown before and after a message, as a part of its length.
const AROUND: f64 = 0.15;

// ---------------------------------------------------------------- examples

/// A stretch of a signal: how long (µs), how many Hz beside the carrier; None = off.
type Tone = (f64, Option<f64>);

fn transmit(x: &mut [C32], rate: f64, at: f64, off: f64, level: f32, tones: &[Tone]) {
    let (mut t, mut turns) = (at * rate, 0.0f64);
    for &(us, tone) in tones {
        let to = t + us * 1e-6 * rate;
        for v in x.iter_mut().take(to as usize).skip(t as usize) {
            turns = (turns + (off + tone.unwrap_or(0.0)) / rate).fract();
            if tone.is_some() {
                *v += C32::from_polar(level, (turns * std::f64::consts::TAU) as f32);
            }
        }
        t = to;
    }
}

const ON: Option<f64> = Some(0.0);

/// An invented code of a cheap remote control for sockets, sent six times.
pub fn remote_example() -> Option<Story> {
    let (rate, code) = (1_000_000u32, 0x5A17C4u32);
    let mut x = noise::noise(rate as usize * 5 / 4, 0.01, &mut noise::Rng(11));
    let (short, long) = (390.0, 1170.0);
    let mut one: Vec<Tone> = (0..24)
        .rev()
        .flat_map(|k| if code >> k & 1 == 1 { [(long, ON), (short, None)] } else { [(short, ON), (long, None)] })
        .collect();
    one.extend([(short, ON), (12_090.0, None)]);
    transmit(&mut x, rate as f64, 0.3, 42_000.0, 0.15, &one.repeat(6));
    find(&Frozen::from_samples(&x, rate, 433.92e6)).pop()
}

/// An invented weather sensor: 21.5 °C and 45 %.
pub fn sensor_example() -> Option<Story> {
    let rate = 1_000_000u32;
    let mut x = noise::noise(rate as usize * 7 / 2, 0.01, &mut noise::Rng(12));
    // number, battery and channel, temperature, 1111, humidity
    let bits = 0x5Bu64 << 28 | 0b1001 << 24 | 215 << 12 | 15 << 8 | 45;
    let mut one: Vec<Tone> = (0..36).rev().flat_map(|k| [(500.0, ON), (if bits >> k & 1 == 1 { 2000.0 } else { 1000.0 }, None)]).collect();
    one.extend([(500.0, ON), (4000.0, None)]);
    // twice: the mode believes such a short message only when it comes again
    for at in [0.3, 2.2] {
        transmit(&mut x, rate as f64, at, -120_000.0, 0.15, &one.repeat(7));
    }
    find(&Frozen::from_samples(&x, rate, 433.92e6)).pop()
}

/// An invented smart thermostat's bridge confirms a message.
pub fn home_example() -> Option<Story> {
    let rate = 2_000_000u32;
    let mut x = noise::noise(rate as usize * 3 / 5, 0.02, &mut noise::Rng(13));
    let address = |n: u8| [n, 0xB0 + n, 0x5E, 0x34, 7, 0, 0, 2];
    let mut b = vec![0u8, 0x42, 0xEE, 9];
    b.extend(address(1));
    b.extend(address(2));
    b.extend([0x04, 0x0D, 0xED, 0xC6, 0x35, 0x0C, 0x80, 0x3F, 0xFF, 0xFF]);
    b[0] = b.len() as u8 - 1;
    let sum = link::crc16(&b, 0x8005, 0xFFFF);
    let mut all = vec![0xAA, 0xAA, 0xAA, 0xAA, 0xD3, 0x91, 0xD3, 0x91];
    all.extend(b);
    all.extend(sum.to_be_bytes());
    let tones: Vec<Tone> = link::symbols(&all, false).iter().map(|&s| (20.0, Some(s as f64 * 25e3))).collect();
    let center = ism::BANDS[1].1 as f64;
    transmit(&mut x, rate as f64, 0.2, home::CHANNELS[0].1 - center, 0.3, &tones);
    find(&Frozen::from_samples(&x, rate, center)).pop()
}

// ---------------------------------------------------------------- finding

pub fn find(f: &Frozen) -> Vec<Story> {
    let (rate, center) = (f.tuning.rate, f.tuning.center);
    if rate < 500_000 {
        return Vec::new();
    }
    let mut r = Receiver::new(rate, center);
    let step = rate as u64 / 20;
    for from in (0..f.len()).step_by(step as usize) {
        r.process(&f.samples(from, from + step));
    }
    let s = r.finish();
    let mut all: Vec<Story> = ism::messages(&s).iter().take(MOST).filter_map(|r| story(f, &r.item)).collect();
    all.sort_by(|a, b| a.at.total_cmp(&b.at));
    all
}

/// A piece of the signal around `freq` (Hz as displayed).
struct Piece {
    z: Vec<C32>,
    rate: f64,
    /// where it starts, seconds
    from: f64,
}

/// `pass`: how far to either side of `freq` it goes, Hz; `least`: samples a second at least.
fn piece(f: &Frozen, from: f64, to: f64, freq: f64, pass: f64, least: f64) -> Piece {
    let rate = f.tuning.rate as f64;
    let out = least.clamp(pass * 2.5, (pass * 2.5).max(rate)).min(rate);
    let mut c = Channelizer::new(rate, out, pass);
    c.set_offset(freq - f.tuning.center);
    let a = (from * rate).max(0.0) as u64;
    let mut z = Vec::new();
    c.process(&f.samples(a, ((to * rate) as u64).min(f.len())), &mut z);
    Piece { z, rate: out, from: a as f64 / rate }
}

/// What all these messages have: the way they are sent, before their meaning.
struct Way {
    begin: f64,
    end: f64,
    freq: f64,
    fsk: bool,
    /// of one message, from its first pulse on
    pulses: Vec<Pulse>,
    /// the bits, if each is a pulse and a pause: number of pulses before the first, pulse first?, bits
    bits: Option<(usize, bool, Vec<bool>)>,
    /// symbols a second with two tones, if known
    baud: Option<f64>,
    /// where the decoder measures this: file and function
    code: (&'static str, &'static str),
}

impl Way {
    /// The decoder's filters let everything out a little later. Moves the pulses to where they
    /// lie in the pictures, which come through another filter.
    fn settle(&mut self, f: &Frozen) {
        let to = self.end.min(self.begin + 0.03);
        let p = piece(f, self.begin - 0.003, to + 0.001, self.freq, 30e3, 200e3);
        let y: Vec<f32> = p.z.iter().map(|v| v.norm()).collect();
        // strong where there are pulses, and weak in the pauses
        let fit = |late: f64| -> f32 {
            (self.pulses.iter().take_while(|q| q.at < to))
                .map(|q| {
                    let at = |t: f64| (((t - late - p.from) * p.rate).max(0.0) as usize).min(y.len());
                    let sum = y[at(q.at)..at(q.at + q.us as f64 * 1e-6)].iter().sum::<f32>();
                    if q.on { sum } else { -sum }
                })
                .sum()
        };
        let Some(late) = (-10..=80).map(|k| k as f64 * 1e-5).max_by(|&a, &b| fit(a).total_cmp(&fit(b))) else { return };
        self.begin -= late;
        self.end -= late;
        self.pulses.iter_mut().for_each(|q| q.at -= late);
    }
}

fn story(f: &Frozen, item: &Item) -> Option<Story> {
    let (way, name, says, page) = match item {
        Item::Press(m) => (press_way(f, m)?, m.name.to_string(), press_says(m), press_page(m)),
        Item::Sensor(s) => (sensor_way(f, s)?, s.name.to_string(), sensor_says(s), sensor_page(s)),
        Item::Packet(p) => {
            let speed = p.speed as f64 * 1e3;
            let way = Way {
                begin: p.start,
                end: p.end,
                freq: p.freq,
                fsk: true,
                pulses: Vec::new(),
                bits: None,
                // at the slowest speed of Z-Wave each bit is two symbols
                baud: Some(if speed < 10e3 { speed * 2.0 } else { speed }),
                code: ("windows/src/home/link.rs", "Link::search"),
            };
            (way, format!("{}: {}", p.system.name(), p.kind), packet_says(p), packet_page(p))
        }
        Item::Device(_) => return None,
    };
    let mut way = way;
    if !way.fsk {
        way.settle(f);
    }
    let long = way.end - way.begin;
    let around = (long * AROUND).clamp(0.0005, 0.02);
    // (some more before it, for the filter to fill)
    let settle = 0.002f64.min(way.begin);
    let wide = if way.freq > 1e9 { 900e3 } else if way.fsk { 75e3 } else { 30e3 };
    let mut p = piece(f, way.begin - around - settle, way.end + around, way.freq, wide, 200e3);
    let cut = ((way.begin - around - p.from).max(0.0) * p.rate) as usize;
    p.z.drain(..cut.min(p.z.len()));
    p.from += cut as f64 / p.rate;
    if p.z.len() < 50 {
        return None;
    }
    let unit = if long < 0.002 { Unit::us(p.rate) } else { Unit::ms(p.rate) };
    let (signal_db, noise_db) = levels(&p.z);
    let on_axis = |t: f64| (t - way.begin) as f32 * p.rate as f32 / unit.samples;
    let strip = Strip::new(&p.z, on_axis(p.from), unit.samples, unit.name, &[("Message", 0.0, on_axis(way.end))]);
    let mut pages = vec![arrival(&p.z, unit, "message", on_axis(way.end), &Arrival { signal_db, noise_db, threshold_db: None }).source(way.code.0, way.code.1)];
    if way.fsk {
        pages.extend(tones(f, &way));
    } else {
        pages.extend(on_and_off(&p, &way));
        pages.extend(lengths(&way));
    }
    pages.push(page);
    Some(Story { name, says, at: way.begin, strength_db: Some(signal_db - noise_db), complete: true, strip, pages })
}

/// Power of the message and of the noise beside it, dB.
fn levels(z: &[C32]) -> (f32, f32) {
    let mut p: Vec<f32> = z.chunks(8).map(power).collect();
    p.sort_by(f32::total_cmp);
    (db(p[p.len() * 9 / 10]), db(p[p.len() / 25]))
}

fn us(p: &[Pulse]) -> f64 {
    p.iter().map(|p| p.us as f64 * 1e-6).sum()
}

fn press_way(f: &Frozen, m: &Press) -> Option<Way> {
    if m.freq_hz > 1e9 {
        // 16 bytes and the start, a microsecond a bit
        let code = ("windows/src/remote/lamp.rs", "read");
        return Some(Way { begin: m.at, end: m.at + 150e-6, freq: m.freq_hz, fsk: true, pulses: vec![], bits: None, baud: Some(1e6), code });
    }
    // Once more around the first message, now keeping the pulses. (The signal's level is measured
    // over the piece, so there has to be silence in it.)
    let p = piece(f, m.at - 0.12, m.at + 0.6, m.freq_hz, 100e3, 400e3);
    let code = ("windows/src/remote/signal.rs", if m.fsk { "Signal::fsk" } else { "Signal::pulses" });
    let s = remote::signal::Signal::new(&p.z, p.rate, 0.0, p.from);
    for t in s.trains().into_iter().filter(|t| t.fsk == m.fsk) {
        if !m.known() {
            let i = t.pulses.iter().position(|q| q.on && (q.at - m.at).abs() < 0.002)?;
            let n = t.pulses[i..].iter().position(|q| !q.on && q.us > 5_000.0).unwrap_or(t.pulses.len() - i);
            let pulses = t.pulses[i..i + n].to_vec();
            return Some(Way { begin: m.at, end: m.at + us(&pulses), freq: m.freq_hz, fsk: false, pulses, bits: None, baud: None, code });
        }
        let Some((h, _)) = remote::best(remote::decode(&t.pulses)).into_iter().find(|(h, _)| h.data == m.code && h.bits == m.bits) else {
            continue;
        };
        // from the first pulse after the silence
        let first = h.first + !t.pulses[h.first].on as usize;
        let pulses = t.pulses[first..h.end.min(t.pulses.len())].to_vec();
        let begin = pulses.first()?.at;
        let bits = PROTOCOLS.iter().find(|p| p.name == h.name && p.pwm.bits.contains(&h.bits)).map(|p| {
            let lead = h.first + p.pwm.lead.len() - first;
            (lead, p.pwm.order == Order::OnOff, (0..h.bits).rev().map(|k| h.data >> k & 1 == 1).collect())
        });
        return Some(Way { begin, end: begin + us(&pulses), freq: m.freq_hz, fsk: t.fsk, pulses, bits, baud: None, code });
    }
    None
}

fn sensor_way(f: &Frozen, s: &Sensor) -> Option<Way> {
    let p = piece(f, s.last - 0.15, s.last + 0.9, s.freq_hz, 200e3, 500e3);
    let trains = sensor::radio::trains(&p.z, p.rate, p.from, vec![0.0]);
    let (t, at) = trains.iter().filter(|t| t.fsk == s.fsk).find_map(|t| {
        let h = sensor::decode(t).into_iter().find(|h| h.name == s.name && h.reading.id == s.reading.id)?;
        Some((t, h.at))
    })?;
    let i = t.pulses.iter().position(|q| q.on && q.at + q.us as f64 * 1e-6 > at)?;
    // until the silence, which is longer than anything in the message
    let quiet = if s.fsk { 1_000.0 } else { 3_500.0 };
    let n = t.pulses[i..].iter().position(|q| !q.on && q.us > quiet).unwrap_or(t.pulses.len() - i);
    let pulses = t.pulses[i..i + n].to_vec();
    let begin = pulses.first()?.at;
    let code = ("windows/src/sensor/radio.rs", if s.fsk { "fsk" } else { "ook" });
    Some(Way { begin, end: begin + us(&pulses), freq: s.freq_hz, fsk: s.fsk, pulses, bits: None, baud: None, code })
}

// ---------------------------------------------------------------- how it is sent

/// The first pulses, with their bits if these are plain to see.
fn on_and_off(p: &Piece, way: &Way) -> Option<Page> {
    let shown = &way.pulses[..way.pulses.len().min(28)];
    let last = shown.last()?;
    let (a, b) = (way.begin - 0.0006, last.at + last.us as f64 * 1e-6 + 0.0003);
    let ms = |t: f64| ((t - way.begin) * 1e3) as f32;
    let at = |t: f64| (((t - p.from) * p.rate).max(0.0) as usize).min(p.z.len() - 1);
    let y: Vec<f32> = (0..1000).map(|k| p.z[at(a + (b - a) * k as f64 / 999.0)].norm()).collect();
    let top = y.iter().fold(1e-9f32, |a, &v| a.max(v));
    let mut g = Graph::of(y.iter().map(|v| v / top).collect(), (ms(a), ms(b)), "ms", "").range(0.0, 1.35).level(0.5, "on above this", TEXT);
    match &way.bits {
        Some((lead, _, bits)) => {
            for (k, &one) in bits.iter().enumerate() {
                let Some([x, y]) = shown.get(lead + 2 * k..lead + 2 * k + 2) else { break };
                g = g.span(ms(x.at), ms(y.at + y.us as f64 * 1e-6) - 0.02, if one { "1" } else { "0" }, if one { GOOD } else { POINT });
            }
        }
        None => {
            for q in shown.iter().filter(|q| q.on) {
                g = g.span(ms(q.at), ms(q.at + q.us as f64 * 1e-6), "", part_color(0));
            }
        }
    }
    Some(Page {
        title: "The transmitter is switched on and off",
        part: Some(0),
        pictures: vec![picture("Length of the arrow, at the start of the message", Drawn::Graph(g))],
        short: if way.bits.is_some() {
            "The simplest kind of radio there is: on, off, on, off. Every bit is one pulse and one pause. One of the two is short and the \
             other long, and which of them it is says 0 or 1."
                .into()
        } else {
            "The simplest kind of radio there is: on, off, on, off. How long the pulses and the pauses last is the message.".into()
        },
        curious: vec![
            "It is called OOK, on-off keying. It is Morse code for machines. The transmitter costs a few cents, and uses no power in the pauses.".into(),
            format!("It is sent at {:.3} MHz. Cheap transmitters are rarely exactly where they should be, so the app looks 1 MHz to either side.", way.freq / 1e6),
            source(way.code.0, way.code.1),
        ],
    })
}

/// How long the pulses are: a few kinds, not anything between.
fn lengths(way: &Way) -> Option<Page> {
    let shown = &way.pulses[..way.pulses.len().min(120)];
    let of = |on: bool| -> Vec<f32> { shown.iter().filter(|p| p.on == on).map(|p| p.us).collect() };
    let (on, off) = (of(true), of(false));
    if on.len() < 2 || off.len() < 2 {
        return None;
    }
    let draw = |v: &[f32]| {
        let mut s = v.to_vec();
        s.sort_by(f32::total_cmp);
        // (a long start pulse would make the others small)
        let top = s[s.len() * 9 / 10] * 1.4;
        let (low, high) = (s[s.len() / 20], s[s.len() * 9 / 10]);
        let mut g = Graph::of(v.to_vec(), (0.0, v.len() as f32), "", "µs").range(0.0, top).bars().level(high, format!("{high:.0} µs"), SECOND);
        if low < high * 0.8 {
            g = g.level(low, format!("{low:.0} µs"), GOOD);
        }
        Drawn::Graph(g)
    };
    Some(Page {
        title: "Measure every pulse",
        part: Some(0),
        pictures: vec![picture("How long each pulse is", draw(&on)), picture("How long each pause is", draw(&off))],
        short: "The app measures all pulses and pauses with a stopwatch. There are only two or three lengths. They are the handwriting of the \
                maker: from them the app knows which kind of device it can be."
            .into(),
        curious: vec![
            format!("The app knows {} kinds of remote controls of this sort, and over a hundred sensors and others.", PROTOCOLS.len()),
            "In cheap devices a resistor sets the beat, and it varies with the temperature and the battery. So the app allows for some difference.".into(),
            "Often several kinds fit the same pulses. Then the one that fits best is shown, or the one with a checksum that is right.".into(),
            source(way.code.0, way.code.1),
        ],
    })
}

/// Two frequencies instead of on and off.
fn tones(f: &Frozen, way: &Way) -> Option<Page> {
    let baud = way.baud.or_else(|| {
        // the shortest pulses are one symbol long
        let mut v: Vec<f32> = way.pulses.iter().map(|p| p.us).filter(|&u| u > 5.0).collect();
        v.sort_by(f32::total_cmp);
        let low = *v.get(v.len() / 10)?;
        let near: Vec<f32> = v.into_iter().filter(|u| (u / low - 1.0).abs() < 0.25).collect();
        Some(1e6 * near.len() as f64 / near.iter().sum::<f32>() as f64)
    })?;
    let wide = if way.freq > 1e9 { 900e3 } else { 75e3 };
    // (the start only: of smart home messages, nothing that could be contents)
    let count = ((way.end - way.begin) * baud).min(54.0);
    let settle = 0.0005f64.min(way.begin);
    let p = piece(f, way.begin - settle, way.begin + (count + 4.0) / baud, way.freq, wide, baud * 16.0);
    let cut = ((way.begin - p.from) * p.rate) as usize;
    let z = p.z.get(cut..)?;
    let len = p.rate / baud;
    let mut t = Tones { arrow: z, rate: p.rate, baud, middle: 0.0, deviation: 1.0, symbols: Vec::new() };
    let hz: Vec<f32> = t.frequency().iter().map(|v| v * 1e3).collect();
    let mut sorted = hz.get(..(count * len) as usize)?.to_vec();
    sorted.sort_by(f32::total_cmp);
    let (lo, hi) = (*sorted.get(sorted.len() / 8)?, *sorted.get(sorted.len() * 7 / 8)?);
    (t.middle, t.deviation) = ((lo + hi) / 2.0, ((hi - lo) / 2.0).max(1.0));
    // the beat: where the frequency is furthest from the middle in all symbols together
    let read = |shift: f64, k: usize| hz.get((shift + (k as f64 + 0.5) * len) as usize).map(|v| v - t.middle);
    let symbols = count as usize;
    let fit = |shift: f64| (0..symbols).filter_map(|k| read(shift, k)).map(f32::abs).sum::<f32>();
    let shift = (0..16).map(|k| k as f64 / 16.0 * len).max_by(|&a, &b| fit(a).total_cmp(&fit(b)))?;
    let marks: Vec<(f64, String)> =
        (0..symbols).filter_map(|k| Some((shift + (k as f64 + 0.5) * len, if read(shift, k)? > 0.0 { "1" } else { "0" }.to_string()))).collect();
    t.symbols = marks;
    Some(t.page(
        Some(0),
        vec![
            "It is called FSK, frequency shift keying. It takes a better transmitter than switching on and off, but noise does less harm.".into(),
            "A message usually starts with 1 0 1 0 1 0, so that the receiver finds the beat. Then comes a pattern that says: here it begins.".into(),
        ],
    )
    .source(way.code.0, way.code.1))
}

// ---------------------------------------------------------------- what it says

fn press_says(m: &Press) -> String {
    if !m.known() {
        return "unknown".into();
    }
    let button = if m.info.button.is_empty() { String::new() } else { format!("button {}, ", m.info.button) };
    format!("{button}code {}", secret(m.code_text()))
}

fn press_page(m: &Press) -> Page {
    let mut rows = vec![row("", "Kind", format!("{}: {}", m.name, m.used))];
    if m.known() {
        rows.push(row("", "Code", secret(m.code_text())));
        rows.push(row("", "Length", format!("{} bits", m.bits)));
    }
    if let Some(n) = m.info.serial {
        rows.push(row("", "Number", secret(format!("{n:X}"))));
    }
    if !m.info.button.is_empty() {
        rows.push(row("", "Button", m.info.button.clone()));
    }
    if let Some(n) = m.info.counter {
        rows.push(row("", "Counter", n.to_string()));
    }
    if !m.info.note.is_empty() {
        rows.push(row("", "Besides", if m.known() { secret(&m.info.note) } else { m.info.note.clone() }));
    }
    if m.rolling {
        rows.push(row("", "The rest", "encrypted: not shown"));
    }
    rows.push(row("", "Sent", format!("{} times", m.frames)));
    if !m.also.is_empty() {
        rows.push(row("", "Fits too", m.also.join(", ")));
    }
    Page {
        title: "What the remote control says",
        part: Some(0),
        pictures: vec![picture("", Drawn::Rows(rows))],
        short: if !m.known() {
            "The pulses are regular, so it is a message. But they fit none of the kinds that the app knows.".into()
        } else if m.rolling {
            "The remote says which one it is, and sends a new secret number at every press. So a recording of it is worthless: the receiver \
             accepts each number only once."
                .into()
        } else {
            "The message is the same at every press: a number, and which button it was. The receiver compares it with the one it knows.".into()
        },
        curious: vec![
            "Nobody confirms anything. So the remote simply sends the same several times, as long as the button is held.".into(),
            "The app only listens. It cannot send, and it keeps codes only until the mode is left.".into(),
            source("windows/src/remote/mod.rs", "decode"),
        ],
    }
}

fn sensor_says(s: &Sensor) -> String {
    s.reading.values().iter().take(3).map(|v| v.1.clone()).collect::<Vec<_>>().join(", ")
}

fn sensor_page(s: &Sensor) -> Page {
    let r = &s.reading;
    let mut rows = vec![row("", "Kind", format!("{}: {}", s.name, s.used))];
    if let Some(n) = r.id {
        rows.push(row("", "Number", secret(format!("{n:X}"))));
    }
    if let Some(c) = r.channel {
        rows.push(row("", "Channel", c.to_string()));
    }
    rows.extend(r.values().into_iter().map(|(what, value)| row("", what[..1].to_uppercase() + &what[1..], value)));
    if let Some(low) = r.battery_low {
        rows.push(row("", "Battery", if low { "low" } else { "good" }));
    }
    if !r.note.is_empty() {
        rows.push(row("", "Besides", r.note.clone()));
    }
    rows.push(row("", "Checked", format!("{} bits had to be right", r.check)));
    if !s.also.is_empty() {
        rows.push(row("", "Fits too", s.also.join(", ")));
    }
    let tyre = s.kind == Kind::Tyre;
    Page {
        title: "What the sensor says",
        part: Some(0),
        pictures: vec![picture("", Drawn::Rows(rows))],
        short: if tyre {
            "A small sensor inside the tyre sends its pressure and temperature, about once a minute while the car drives.".into()
        } else {
            "The sensor simply counts in tenths of a degree, and sends the number. Every half minute or so it says the same few things.".into()
        },
        curious: vec![
            "Nobody answers. The sensor sleeps nearly all the time, so that its battery lasts for years.".into(),
            if tyre {
                "Its number never changes, so it could tell which car passed. The app forgets it when the mode is left.".into()
            } else {
                "The number is chosen by chance when a new battery is put in. That is why the display at home has to look for the sensor again.".into()
            },
            "The makers don't publish how their messages are built. Hobbyists have found it out, by comparing many of them.".into(),
            source("windows/src/sensor/mod.rs", "decode"),
        ],
    }
}

/// A smart home address as the mode shows it.
fn who(p: &Packet, address: Address) -> String {
    secret(Device { system: p.system, network: p.network, address }.address_text())
}

fn to(p: &Packet) -> String {
    match p.to {
        To::One(a) => who(p, a),
        To::Several => "several".into(),
        To::All => "all".into(),
        To::Unknown => "not said".into(),
    }
}

fn packet_says(p: &Packet) -> String {
    format!("{} to {}", p.from.map_or("somebody".into(), |a| who(p, a)), to(p))
}

fn packet_page(p: &Packet) -> Page {
    let code = if p.system == System::ZWave { "windows/src/home/zwave.rs" } else { "windows/src/home/ieee802154.rs" };
    let mut rows = vec![row("", "Kind", format!("{}, {}", p.system.name(), p.kind)), row("", "From", p.from.map_or("not said".into(), |a| who(p, a))), row("", "To", to(p))];
    if p.system == System::ZWave {
        rows.push(row("", "Home", secret(format!("{:08X}", p.network))));
    }
    if let Some(n) = p.sequence {
        rows.push(row("", "Message", format!("number {n}")));
    }
    rows.push(row("", "Answer", if p.confirmed { "it was confirmed" } else if p.ack_wanted { "asks for a confirmation" } else { "none wanted" }));
    if let Some(s) = p.listens {
        rows.push(row("", "Sleeps", format!("listens every {s:.1} seconds")));
    }
    if p.count > 1 {
        rows.push(row("", "Sent", format!("{} in a row", p.count)));
    }
    rows.push(row("", "Contents", format!("not shown ({} bytes in all{})", p.bytes, if p.secure { ", encrypted" } else { "" })));
    Page {
        title: "Who talks to whom",
        part: Some(0),
        pictures: vec![picture("", Drawn::Rows(rows))],
        short: match p.class {
            Class::Message => "This is a letter in an envelope. The app reads the outside: from whom, to whom, and how long. The inside stays closed.".into(),
            Class::Confirmation => "\"I got it.\" In a smart home every message is answered like this. If the answer doesn't come, the sender tries again.".into(),
            Class::WakeUp => {
                "\"Wake up!\" Devices with a battery sleep and only listen for a moment now and then. So the sender calls again and again, until \
                 the moment has surely come."
                    .to_string()
            }
        },
        curious: vec![
            format!("It was sent at {:.1} kbit/s, on {:.3} MHz.", p.speed, p.freq / 1e6),
            "The checksum at the end was right, or the app wouldn't show the message.".into(),
            "Your neighbours' devices are on the same channel. That is one reason why the app never shows the contents, not even where they aren't encrypted.".into(),
            source(code, "parse"),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bits that the turning arrow shows.
    fn turned(s: &Story) -> String {
        let Drawn::Motion(m) = &s.pages[1].pictures[0].what else { panic!("no arrow") };
        m.curves[0].marks.iter().map(|m| m.1.as_str()).collect()
    }

    #[test]
    fn remote() {
        let s = remote_example().unwrap();
        s.check();
        assert_eq!((s.name.as_str(), s.pages.len()), ("Princeton", 4));
        assert!((s.at - 0.3).abs() < 0.0001, "{}", s.at);
        let (open, closed) = (s.texts(false), s.texts(true));
        assert!(open.contains("5A17C4") && !closed.contains("5A17C4"), "{closed}");
        // the bits beside the pulses are the code: 0101 1010 0001 ...
        let Drawn::Graph(g) = &s.pages[1].pictures[0].what else { panic!() };
        let bits: String = g.spans.iter().map(|s| s.2.as_str()).collect();
        assert_eq!(bits, "01011010000101");
    }

    #[test]
    fn sensor() {
        let s = sensor_example().unwrap();
        s.check();
        assert_eq!((s.name.as_str(), s.says.as_str(), s.pages.len()), ("Nexus", "21.5 °C, 45 %", 4));
        assert!(s.texts(false).contains("Number 5B") && !s.texts(true).contains("5B"));
        // pauses of 1 and 2 ms
        assert!(s.texts(false).contains("\n1000 µs\n") || s.texts(false).contains("\n999 µs\n"), "{}", s.texts(false));
    }

    #[test]
    fn smart_home() {
        let s = home_example().unwrap();
        s.check();
        assert_eq!(s.pages.len(), 3);
        let text = s.texts(false);
        assert!(text.contains("Tado") && text.contains("Contents not shown"), "{text}");
        // the preamble and the start pattern, and nothing of what follows
let bits = turned(&s);
        let known = [0xAAu8, 0xAA, 0xAA, 0xAA, 0xD3, 0x91, 0xD3, 0x91].map(|b| format!("{b:08b}")).concat();
        assert!(bits.len() == 54 && known.contains(&bits), "{bits}");
        // no address when hidden
        assert!(text.contains("345EB2") && !s.texts(true).contains("345EB2"), "{text}");
    }

    /// Everything that the mode lists in a busy band can be opened, also what jumps between two
    /// frequencies and what is at 2.4 GHz.
    #[test]
    fn everything_opens() {
        let lamps = crate::remote::tests::lamp_presses(2.4e6);
        for (iq, center) in [(ism::tests::band_433(), ism::BANDS[0].1), (ism::tests::band_868(), ism::BANDS[1].1), (lamps, ism::BANDS[4].1)] {
            let f = Frozen::from_samples(&iq, 2_400_000, center as f64);
            let mut r = Receiver::new(2_400_000, center as f64);
            iq.chunks(120_000).for_each(|b| drop(r.process(b)));
            let s = r.finish();
            let rows = ism::messages(&s);
            assert!(rows.len() >= 2);
            for r in &rows {
                let s = story(&f, &r.item).unwrap_or_else(|| panic!("{} at {}", r.id.type_name, r.at));
                s.check();
                assert!(s.pages.len() >= 3, "{}: {} pages", s.name, s.pages.len());
            }
        }
    }
}
