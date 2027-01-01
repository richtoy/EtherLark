//! Inside a packet of Zigbee (Philips Hue) or Thread, at 2.4 GHz.
//!
//! ```text
//!  | 8 × symbol 0 | start mark | length | message            |   a symbol: 4 bits, as 32 "chips", in 16 µs
//!  | 128 µs       | 32 µs      | 32 µs  | 32 µs per byte     |
//! ```
//!
//! **Privacy.** The same rules as in the mode: who talks to whom, never what they say. The example is invented.

use super::*;
use crate::home::ieee802154::Address;
use crate::zigbee::phy::{self, Ddc, Demod, Trace};
use crate::zigbee::{self, Class, Family, example, frame};

/// More than anybody clicks through.
const MOST: usize = 200;
/// Samples per µs in the channel.
const US: f32 = 4.0;

/// An invented bridge switches all lamps.
pub fn example() -> Option<Story> {
    let (rate, center) = (zigbee::RATE, zigbee::tune(20, 0) as f64);
    let mut x = noise::noise(rate as usize / 50, 0.02, &mut noise::Rng(14));
    let hop = example::Hop {
        hop: example::BRIDGE,
        next: 0xFFFF,
        from: example::BRIDGE,
        dest: 0xFFFD,
        mac_sequence: 130,
        sequence: 9,
        radius: 30,
        command: false,
        contents: 24,
    };
    example::transmit(&mut x, rate as f64, 0.008, zigbee::freq(20) - center + 21e3, 0.15, &hop.frame(), 8.0);
    find(&Frozen::from_samples(&x, rate, center)).pop()
}

pub fn find(f: &Frozen) -> Vec<Story> {
    let (rate, center) = (f.tuning.rate, f.tuning.center);
    let channels: Vec<u8> = zigbee::received(center, rate).collect();
    // (each channel on a thread of its own)
    let mut all: Vec<(u8, phy::Frame)> = std::thread::scope(|s| {
        let work: Vec<_> = (channels.iter())
            .filter_map(|&c| {
                let (mut ddc, mut demod) = (Ddc::new(rate as f64, zigbee::freq(c) - center)?, Demod::new());
                Some(s.spawn(move || {
                    let mut got = Vec::new();
                    let step = rate as u64 / 50;
                    for from in (0..f.len()).step_by(step as usize) {
                        let mut z = Vec::new();
                        ddc.process(&f.samples(from, from + step), &mut z);
                        demod.process(&z, &mut got);
                    }
                    got.into_iter().filter(|f| f.crc_ok).map(|f| (c, f)).collect::<Vec<_>>()
                }))
            })
            .collect();
        work.into_iter().flat_map(|w| w.join().unwrap_or_default()).collect()
    });
    all.sort_by(|a, b| a.1.start.total_cmp(&b.1.start));
    all.truncate(MOST);
    all.iter().filter_map(|(c, g)| story(f, *c, g)).collect()
}

fn who(a: Option<Address>) -> String {
    match a {
        None => "not said".into(),
        Some(Address::Short(0xFFF8..)) => "all".into(),
        Some(Address::Short(n)) => secret(format!("{n:04X}")),
        Some(Address::Long(n)) => secret(format!("{:08X}:{:08X}", n >> 32, n & 0xFFFF_FFFF)),
    }
}

fn story(f: &Frozen, channel: u8, g: &phy::Frame) -> Option<Story> {
    let rate = f.tuning.rate as f64;
    // the same piece once more, now keeping what the decoder sees
    let from = ((g.start - 150e-6).max(0.0) * rate) as u64;
    let mut z = Vec::new();
    Ddc::new(rate, zigbee::freq(channel) - f.tuning.center)?.process(&f.samples(from, ((g.end + 100e-6) * rate) as u64), &mut z);
    let (g2, t) = phy::explain(&z)?;
    if g2.bytes != g.bytes {
        return None;
    }
    let h = frame::parse(&g.bytes[..g.bytes.len() - 2]);
    // µs since the preamble began
    let begin = (g2.start * phy::RATE) as f32;
    let long = (g2.end - g2.start) as f32 * 1e6;
    let parts = [("Wake-up", 0.0, 128.0), ("Start mark", 128.0, 160.0), ("Length", 160.0, 192.0), ("Message", 192.0, long)];
    let strip = Strip::new(&z, -begin / US, US, "µs", &parts);
    let quiet = &z[..(begin as usize).saturating_sub(40).max(16).min(z.len())];
    let noise_db = db(power(quiet)).min(g.level_db - 1.0);
    let mut pages = vec![arrival(
        &z,
        Unit::us(phy::RATE),
        "packet",
        long,
        &Arrival { signal_db: g.level_db, noise_db, threshold_db: None },
    )
    .source("windows/src/zigbee/phy.rs", "Ddc::process")];
    pages.extend(arrow(&z, &t, g2.offset));
    pages.extend(patterns(&t));
    pages.push(start(&t, g.bytes.len()));
    pages.push(message(&g.bytes, h.as_ref()));
    let (name, says) = match &h {
        None => ("Unknown".to_string(), String::new()),
        Some(h) => {
            let (from, to) = ends(h);
            let says = if h.class == Class::Confirmation { String::new() } else { format!("{} to {}", if from.is_none() { "somebody".into() } else { who(from) }, who(to)) };
            (if h.family == Family::Other { h.what.into() } else { format!("{}: {}", h.family.name(), h.what) }, says)
        }
    };
    Some(Story { name, says, at: g.start, strength_db: Some(g.level_db - noise_db), complete: true, strip, pages })
}

/// The first sender and the last receiver.
fn ends(h: &frame::Parsed) -> (Option<Address>, Option<Address>) {
    match h.network {
        Some(n) => (Some(Address::Short(n.from)), Some(Address::Short(n.to))),
        None => (h.mac.from, h.mac.to),
    }
}

/// The arrow during the wake-up, with the half waves in both directions.
fn arrow(z: &[C32], t: &Trace, offset: f32) -> Option<Page> {
    let at = *t.at.get(1)? as usize;
    let chips = 40;
    let turn = |n: usize| C32::from_polar(1.0, (-(n as f64 * t.step).fract() * std::f64::consts::TAU) as f32);
    let y: Vec<C32> = z.get(at..at + 2 * chips + 2)?.iter().enumerate().map(|(n, v)| v * turn(n)).collect();
    // turned so that the sender's two directions lie along ours
    let sent = phy::waveform(&[0, 0], 0.0);
    let c: C32 = y.iter().zip(&sent).skip(2).map(|(a, b)| a * b.conj()).sum();
    let y: Vec<C32> = y.iter().map(|v| v * c.conj() / c.norm().max(1e-12) / rms(&y)).collect();
    let pattern = phy::chips(0);
    let marks = |odd: usize| -> Vec<(f32, String)> {
        (0..chips).skip(odd).step_by(2).map(|i| ((2 * i + 2) as f32 / phy::RATE as f32, (pattern >> (31 - i % 32) & 1).to_string())).collect()
    };
    let curve = |name, y: Vec<f32>, color, odd| Curve { marks: marks(odd), ..Curve::of(name, "", y, -1.6, 1.6, color) };
    Some(Page {
        title: "The arrow turns by quarters",
        part: Some(0),
        pictures: vec![picture(
            "The arrow, slowed down",
            Drawn::Motion(Motion {
                slow: 1.5e6,
                curves: vec![
                    curve("Left and right", y.iter().map(|v| v.re).collect(), POINT, 0),
                    curve("Up and down", y.iter().map(|v| v.im).collect(), SECOND, 1),
                ],
                ..Motion::new(y.clone(), phy::RATE)
            }),
        )],
        short: "The sender swings its arrow left and right, and in between up and down. Each swing is one chip: to one side it is a 1, to the \
                other a 0. Because the two take turns, the arrow never gets shorter. It just runs round, a quarter at a time, one way or the \
                other."
            .into(),
        curious: vec![
            "It is called O-QPSK with half-sine pulses. An arrow of constant length is easy on the battery: the transmitter needs no precise amplifier.".into(),
            "There are two million chips a second.".into(),
            format!("The sender is {:+.1} kHz off. That is already taken out here, or the arrow would drift.", offset / 1e3),
            source("windows/src/zigbee/phy.rs", "waveform"),
        ],
    })
}

/// Which of the 16 patterns is it? Shown with the 7 of the start mark, which is the same in every packet.
fn patterns(t: &Trace) -> Option<Page> {
    let i = t.symbols.iter().position(|&s| s == 7)?;
    let like = t.likeness.get(i)?;
    let second = like.iter().enumerate().filter(|(s, _)| *s != 7).map(|v| *v.1).fold(0.0, f32::max);
    let (chips, pattern) = (t.chips.get(i)?, phy::chips(7));
    let wrong = chips.iter().enumerate().filter(|(k, v)| (**v > 0.0) != (pattern >> (31 - k) & 1 == 1)).count();
    let expected = (0..32).map(|k| if pattern >> (31 - k) & 1 == 1 { 1.0 } else { -1.0 }).collect();
    Some(Page {
        title: "Which pattern is it?",
        part: Some(1),
        pictures: vec![
            picture("The 32 chips, as received", Drawn::Graph(Graph::of(chips.to_vec(), (0.0, 32.0), "chips", "").range(-1.7, 1.7).bars().and(expected, SECOND, "pattern 7").named("received"))),
            picture(
                "Likeness to each of the 16 patterns",
                Drawn::Graph(Graph::of(like.to_vec(), (0.0, 16.0), "pattern", "").range(0.0, 1.1).bars().mark(7.5, "7")),
            ),
        ],
        short: "Zigbee has an alphabet of 16 letters. Each is a pattern of 32 chips, and all are as different as can be. The app compares what \
                came in with all 16 and takes the most similar one. Even if several chips are wrong, the right letter still wins."
            .into(),
        curious: vec![
            format!("The best is {:.0} % alike, the next {:.0} %. Of its 32 chips, {wrong} came in wrong.", like[7] * 100.0, second * 100.0),
            "A letter stands for 4 bits. So eight times as much is sent as needed: 2 million chips for 250,000 bits a second. That is why a lamp is heard through walls, with little power and beside Wi-Fi.".into(),
            "The app compares whole patterns, without first deciding about every chip. That works with signals less than half as strong.".into(),
            source("windows/src/zigbee/phy.rs", "Demod::receive"),
        ],
    })
}

fn start(t: &Trace, len: usize) -> Page {
    let zeros = t.symbols.iter().take_while(|&&s| s == 0).count();
    let shown: Vec<(String, Color32)> =
        (t.symbols.iter().take(zeros + 4).enumerate()).map(|(i, s)| (format!("{s:X}"), if i < zeros { TEXT } else if i < zeros + 2 { SECOND } else { POINT })).collect();
    Page {
        title: "Find the start mark",
        part: Some(1),
        pictures: vec![
            picture("The first letters", Drawn::Cells(Cells { cells: shown, per_row: 12 })),
            picture("", Drawn::Rows(vec![row("0 0 0 ...", "wake-up", "here comes something"), row("7 A", "start mark", "now it begins"), row(format!("{:X} {:X}", len & 15, len >> 4), "length", format!("{len} bytes"))])),
        ],
        short: format!(
            "Every packet starts with the same letter eight times. That gives the receiver time to find the frequency and the beat. Then come 7 \
             and A, and everybody knows: here it begins. The next two letters say how long the message is, here {len} bytes."
        ),
        curious: vec![
            format!("The app needed the first {} letters to notice the packet, and read {zeros}.", 8usize.saturating_sub(zeros)),
            "The lower half of every byte comes first. So the mark is the byte A7, and the length can be 127 at most.".into(),
            "To find the wake-up, the app compares the signal with itself 16 µs earlier. Only something that repeats looks alike. Wi-Fi doesn't.".into(),
            source("windows/src/zigbee/phy.rs", "Demod::process"),
        ],
    }
}

fn message(b: &[u8], h: Option<&frame::Parsed>) -> Page {
    let end = b.len() - 2;
    let mut fields: Vec<Field> = Vec::new();
    let mut add = |name, to: usize, value: String, main, hidden, private| {
        let from = fields.last().map_or(0, |f: &Field| f.bytes.end);
        if to > from {
            fields.push(Field { bytes: from..to, name, value, main, hidden, private });
        }
    };
    if let Some(h) = h {
        let size = |a: Option<Address>| match a {
            None => 0,
            Some(Address::Short(_)) => 2,
            Some(Address::Long(_)) => 8,
        };
        let m = &h.mac;
        add("Kind", 2.min(m.len), h.what.into(), true, false, false);
        if let Some(n) = m.sequence {
            add("Number", 3.min(m.len), n.to_string(), false, false, false);
        }
        // (the usual order, with one network number for both)
        let (to, from) = (size(m.to), size(m.from));
        if m.len == 5 + to + from && m.sequence.is_some() {
            add("Network", 5, m.network.map_or("none".into(), |n| if n == 0xFFFF { "all".into() } else { secret(format!("{n:04X}")) }), false, false, true);
            add("To, this step", 5 + to, who(m.to), true, false, true);
            add("From, this step", m.len, who(m.from), true, false, true);
        } else {
            add("Addresses", m.len, format!("{} to {}", who(m.from), who(m.to)), true, false, true);
        }
        if let Some(n) = h.network {
            let at = m.len;
            add("Kind in Zigbee", at + 2, if h.class == Class::Message { "message" } else { "upkeep" }.into(), false, false, false);
            add("Last receiver", at + 4, who(Some(Address::Short(n.to))), true, false, true);
            add("First sender", at + 6, who(Some(Address::Short(n.from))), true, false, true);
            add("Steps left", at + 7, n.radius.to_string(), false, false, false);
            add("Number in Zigbee", at + 8, n.sequence.to_string(), false, false, false);
            if h.contents > at + 8 {
                let maker = h.hop_long.and_then(zigbee::makers::maker).map_or(String::new(), |m| format!(", made by {m}"));
                add("Security", h.contents, format!("a counter, and the sender's long address{maker}"), false, false, true);
            }
        }
        if end > h.contents.max(m.len) {
            add("Contents", end, format!("not shown{}", if h.secure { ", encrypted" } else { "" }), false, true, false);
        }
    } else {
        add("Contents", end, "not shown".into(), false, true, false);
    }
    add("Checksum", b.len(), "correct".into(), false, false, false);
    let short = match h {
        None => "The checksum is right, but it is a kind of message that the app doesn't know.",
        Some(h) if h.class == Class::Confirmation => {
            "\"I got it.\" This tiny message has no name on it, just the number of the message that it answers. It comes a fifth of a thousandth \
             of a second after it, so everybody knows what it is about."
        }
        Some(h) if h.network.is_some() => {
            "There are two envelopes in each other. The outer one says who sends this step to whom. The inner one says who wrote the message, and \
             who gets it in the end. For lamps pass messages on, from one to the next. What the letter says is encrypted."
        }
        Some(_) => "This is a letter in an envelope. The app reads the outside: from whom, to whom, and what kind it is. The inside stays closed.",
    };
    Page {
        title: "Who talks to whom",
        part: Some(3),
        pictures: vec![picture("", Drawn::Message(Message { bytes: b.to_vec(), fields, title: format!("All {} bytes", b.len()) }))],
        short: short.into(),
        curious: vec![
            "Each network has its own secret key. A new lamp gets it when you add it, and without it nobody can read or send commands.".into(),
            "To \"all\" means all lamps of the network: each decides by itself whether it is in the room that is meant. So switching a room takes one message, however many lamps there are.".into(),
            "Thread, which newer smart homes use with Matter, sends in exactly the same way. Only the inner envelope differs.".into(),
            source("windows/src/zigbee/frame.rs", "parse"),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_packet() {
        let s = example().unwrap();
        s.check();
        assert_eq!((s.name.as_str(), s.pages.len()), ("Zigbee: Message", 5));
        assert!((s.at - 0.008).abs() < 5e-6, "{}", s.at);
        let (open, closed) = (s.texts(false), s.texts(true));
        assert!(open.contains("made by Philips Hue") && open.contains("0001 to all") && open.contains("0 came in wrong"), "{open}");
        // no address when hidden, and never the contents
        assert!(open.contains("2B1A") && !closed.contains("2B1A") && !closed.contains("0001"), "{closed}");
        let Drawn::Message(m) = &s.pages[4].pictures[0].what else { panic!() };
        let contents = m.fields.iter().find(|f| f.name == "Contents").unwrap();
        assert!(contents.hidden && contents.bytes.len() == 24);
        // the swings show the pattern
        let Drawn::Motion(m) = &s.pages[1].pictures[0].what else { panic!() };
        for c in &m.curves {
            for (t, bit) in &c.marks {
                let v = c.y[(t * phy::RATE as f32).round() as usize];
                assert!((v > 0.5) == (bit == "1") && v.abs() > 0.5, "{} at {t}: {v} for {bit}", c.name);
            }
        }
    }

    /// Everything that the mode lists can be opened.
    #[test]
    fn a_whole_evening() {
        let (x, rate, center) = zigbee::tests::band(0.35);
        let all = find(&Frozen::from_samples(&x, rate, center));
        let sent = example::evening(0).iter().filter(|e| e.0 < 0.345).count() + 1;
        assert_eq!(all.len(), sent);
        all.iter().for_each(Story::check);
        let names: Vec<&str> = all.iter().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&"Confirmation") && names.contains(&"Anything for me?"), "{names:?}");
    }
}
