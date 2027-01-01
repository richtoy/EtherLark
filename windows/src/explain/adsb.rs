//! Inside a message of an aircraft's transponder on 1090 MHz: Mode S and ADS-B.
//!
//! ```text
//!  | 4 pulses | kind, address | contents | checksum |     1 bit per µs: the pulse is in its first
//!  | 8 µs     | 32 µs         | 56 µs    | 24 µs    |     half (1) or in its second half (0)
//! ```

use super::*;
use crate::adsb::demod::{CHIP, Candidate, Demod, PREAMBLE};
use crate::adsb::modes::{self, Info};
use std::collections::HashMap;

/// Shown before and after the message, seconds.
const AROUND: f64 = 8e-6;
/// More than anybody clicks through.
const MOST: usize = 2000;

/// A made-up aircraft (its address is from the range for tests) says its name.
pub fn example() -> Option<Story> {
    let letters = b"ETHER42 ";
    let code = |c: u8| if c.is_ascii_uppercase() { c - b'A' + 1 } else { c } as u64;
    let me = letters.iter().fold((4u64 << 3) | 5, |v, &c| v << 6 | code(c) & 0x3F);
    let mut m = vec![0x8D, 0xF0, 0x00, 0x42];
    m.extend_from_slice(&me.to_be_bytes()[1..]);
    m.extend([0; 3]);
    modes::seal(&mut m, 0);
    let rate = 2_400_000u32;
    let mut seed = 5u32;
    let mut noise = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed as f32 / u32::MAX as f32 - 0.5) * 0.05
    };
    let mut x: Vec<C32> = (0..24_000).map(|_| C32::new(noise(), noise())).collect();
    crate::adsb::demod::transmit(&mut x, rate as f64, 0.004, &m, 0.4, 30e3);
    find(&Frozen::from_samples(&x, rate, crate::adsb::FREQ as f64)).pop()
}

/// A message that the decoder found.
struct Heard {
    c: Candidate,
    /// after a repair
    bytes: Vec<u8>,
    /// the bit that was turned
    repaired: Option<usize>,
    address: u32,
}

pub fn find(f: &Frozen) -> Vec<Story> {
    let rate = f.tuning.rate as f64;
    if f.tuning.rate < crate::adsb::demod::MIN_RATE {
        return Vec::new();
    }
    // Twice, as in a frozen signal one may look ahead: first who is there, then everything they say.
    // (The mode itself has to wait until it knows an aircraft.)
    let mut known: HashMap<u32, usize> = HashMap::new();
    run(f, |c| {
        let m = &c.bytes[..c.len];
        let ok = matches!(modes::df(m), 11 | 17 | 18) && modes::syndrome(m) == 0 && modes::address(m) != 0;
        if ok {
            *known.entry(modes::address(m)).or_default() += 1;
        }
        ok
    });
    let mut all = Vec::new();
    let noise = run(f, |c| {
        let h = check(c, &known);
        let ok = h.is_some();
        all.extend(h.filter(|_| all.len() < MOST));
        ok
    });
    all.iter().map(|h| story(f, rate, h, noise)).collect()
}

/// Runs the decoder over the signal. Returns the noise, dB.
fn run(f: &Frozen, mut accept: impl FnMut(&Candidate) -> bool) -> f32 {
    let mut d = Demod::new(f.tuning.rate as f64);
    let step = 1 << 20;
    for from in (0..f.len()).step_by(step as usize) {
        d.process(&f.samples(from, from + step), &mut accept);
    }
    db(d.noise)
}

/// The same checks as in the mode (`adsb::Tracker::accept`).
fn check(c: &Candidate, known: &HashMap<u32, usize>) -> Option<Heard> {
    let mut bytes = c.bytes[..c.len].to_vec();
    let syn = modes::syndrome(&bytes);
    let heard = |a: u32| known.contains_key(&a);
    let mut repaired = None;
    let address = match modes::df(&bytes) {
        17 | 18 => {
            if syn != 0 {
                let bit = modes::single_error(syn)?;
                bytes[bit / 8] ^= 0x80 >> (bit % 8);
                repaired = Some(bit);
                heard(modes::address(&bytes)).then_some(())?;
            }
            modes::address(&bytes)
        }
        11 => {
            let a = modes::address(&bytes);
            (syn == 0 || syn <= 0x7F && heard(a)).then_some(a)?
        }
        0 | 4 | 5 | 16 | 20 | 21 if c.clarity > 0.5 && heard(syn) => syn,
        _ => return None,
    };
    (address != 0).then(|| Heard {
        c: Candidate { bytes: c.bytes, len: c.len, time: c.time, level_db: c.level_db, clarity: c.clarity },
        bytes,
        repaired,
        address,
    })
}

fn story(f: &Frozen, rate: f64, h: &Heard, noise_db: f32) -> Story {
    let bits = h.bytes.len() * 8;
    let long = 8.0 + bits as f32;
    let from = ((h.c.time - AROUND) * rate).max(0.0);
    let x = f.samples(from as u64, ((h.c.time + long as f64 * 1e-6 + AROUND) * rate) as u64);
    let us = Unit::us(rate);
    // where the message starts in `x`, µs
    let before = (h.c.time * rate - from.floor()) as f32 / us.samples;
    let top = 10f32.powf(h.c.level_db / 20.0);
    let height: Vec<f32> = x.iter().map(|v| v.norm()).collect();
    // `a`..`b` of the message in µs, as a piece of the curve
    // (as stairs: a sample is the average over its own stretch of time, and a pulse is hardly longer)
    let piece = |a: f32, b: f32| {
        let at = |t: f32| height.get(((t + before) * us.samples).max(0.0) as usize).copied().unwrap_or(0.0);
        let y = (0..800).map(|k| at(a + (b - a) * k as f32 / 799.0)).collect();
        Graph::of(y, (a, b), "µs", "").range(0.0, top * 1.5)
    };
    let extended = matches!(modes::df(&h.bytes), 17 | 18);
    let parts: &[(&'static str, f32, f32)] = if bits == 112 {
        &[("Pulses", 0.0, 8.0), ("Kind, address", 8.0, 40.0), ("Contents", 40.0, 96.0), ("Check", 96.0, 120.0)]
    } else {
        &[("Pulses", 0.0, 8.0), ("Contents", 8.0, 40.0), ("Check", 40.0, 64.0)]
    };
    let last = parts.len() - 1;
    let mut start = piece(-2.0, 12.0);
    for p in [0.0, 1.0, 3.5, 4.5] {
        start = start.span(p, p + 0.5, "", part_color(0));
    }
    let bit = |k: usize| h.bytes[k / 8] >> (7 - k % 8) & 1 == 1;
    let mut read = piece(8.0, 24.0);
    for k in 0..16 {
        let (at, one) = (8.0 + k as f32, bit(k));
        read = read.span(at, at + 0.5, if one { "1" } else { "" }, if one { GOOD } else { TEXT });
        read = read.span(at + 0.5, at + 1.0, if one { "" } else { "0" }, if one { TEXT } else { POINT });
    }
    let all: Vec<bool> = (0..bits).map(bit).collect();
    let part_of = |k: usize| parts.iter().position(|p| 8.0 + (k as f32) < p.2).unwrap_or(last);
    let (says, meaning, value) = contents(&h.bytes, h.address);
    let kind = modes::kind(&h.bytes);
    let who = secret(format!("{:06X}", h.address));
    let pages = vec![
        arrival(&x, us, "message from an aircraft", long, &Arrival { signal_db: h.c.level_db, noise_db, threshold_db: None })
            .source("windows/src/adsb/demod.rs", "Demod::measure_noise"),
        Page {
            title: "Four pulses say: a message begins",
            part: Some(0),
            pictures: vec![picture("Length of the arrow", Drawn::Graph(start))],
            short: "The transponder is either on or off, nothing in between. Every message starts with four short pulses, \
                    always at the same distances. The app looks for exactly this pattern."
                .into(),
            curious: vec![
                "A pulse lasts half a millionth of a second. They stand at 0, 1, 3.5 and 4.5 µs; then there is a pause.".into(),
                format!(
                    "The receiver takes {:.1} samples a µs, so a pulse has only about {:.1}. The app also finds pulses \
                     that start between two samples.",
                    us.samples,
                    CHIP * rate
                ),
                "All aircraft use the same frequency and nobody arranges turns. Messages often collide, and are simply sent again.".into(),
                source("windows/src/adsb/demod.rs", "Demod::preamble"),
            ],
        },
        Page {
            title: "Pulses become bits",
            part: Some(1),
            pictures: vec![picture("The first 16 bits", Drawn::Graph(read))],
            short: "Every bit takes a millionth of a second and has one pulse. If it is in the first half the bit is 1, in \
                    the second half it is 0. So the app only has to compare the two halves."
                .into(),
            curious: vec![
                "That is called pulse position modulation. It works without knowing how strong the signal is.".into(),
                format!("These bits were {:.0} % clear: 100 % means they fit perfectly.", h.c.clarity * 100.0),
                "As the pulses fall between the samples, the app compares whole sequences of bits with what was received, and takes the one that fits best (Viterbi).".into(),
                format!("The first pulse and the first bit are {} half bits apart.", PREAMBLE),
                source("windows/src/adsb/demod.rs", "Demod::read"),
            ],
        },
        Page {
            title: "Is every bit right?",
            part: Some(last),
            pictures: vec![picture(
                format!("All {bits} bits"),
                super::bits(&all, 1, 28, |k| if h.repaired == Some(k) { BAD } else { part_color(part_of(k)) }),
            )],
            short: match (extended, h.repaired) {
                (_, Some(_)) => "The last 24 bits are a checksum. It didn't fit at first, but it shows which bit was wrong (red). The app turned it round.".into(),
                (true, None) => "The last 24 bits are a checksum over all others. It fits, so every bit is right.".into(),
                (false, None) => "The last 24 bits are a checksum. In this kind of message the aircraft's address is mixed into it: what is left over is the address, and the app knows it from other messages.".to_string(),
            },
            curious: vec![
                "The checksum is a CRC-24. A wrong message gets through once in 16 million times.".into(),
                "The app repairs a single wrong bit only for aircraft that it has already heard. Otherwise noise would now and then become an aircraft.".into(),
                source("windows/src/adsb/modes.rs", "syndrome"),
            ],
        },
        Page {
            title: "Read the message",
            part: Some(1),
            pictures: vec![picture("", Drawn::Message(Message { bytes: h.bytes.clone(), fields: fields(h, kind, &value), title: format!("All {} bytes", h.bytes.len()) }))],
            short: meaning,
            curious: vec![
                "Every aircraft has a number of its own, the same all its life. Lists on the internet tell which aircraft it is.".into(),
                "Nothing is encrypted. That is on purpose: other aircraft should be able to see it.".into(),
                "A position is sent in two halves, half a second apart. Each is precise but could be in many places on earth; only together they give one place.".into(),
                source("windows/src/adsb/modes.rs", "decode"),
            ],
        },
    ];
    Story {
        name: if says.is_empty() { kind.into() } else { format!("{kind}: {says}") },
        says: who,
        at: h.c.time,
        strength_db: Some(h.c.level_db - noise_db),
        complete: true,
        strip: Strip::new(&x, -before, us.samples, us.name, parts),
        pages,
    }
}

/// What a message says: for the list, as a sentence, and the value for the table.
fn contents(m: &[u8], address: u32) -> (String, String, String) {
    let or = |v: Option<String>| v.unwrap_or("not given".into());
    let (short, value) = match modes::decode(m) {
        Info::Callsign { name, category } => {
            let v = if category.is_empty() { secret(&name) } else { format!("{}, size: {category}", secret(&name)) };
            (secret(name), v)
        }
        Info::Airborne { alt_ft, cpr, .. } => {
            let a = or(alt_ft.map(|a| format!("{a} ft")));
            (a.clone(), format!("altitude {a}; {} half of the position, {} and {}", if cpr.odd { "second" } else { "first" }, cpr.lat, cpr.lon))
        }
        Info::Surface { speed_kt, .. } => {
            let v = or(speed_kt.map(|v| format!("{v:.0} kt")));
            (format!("on the ground, {v}"), format!("on the ground, speed {v}, and half of the position"))
        }
        Info::Velocity { speed_kt, heading, climb_fpm, .. } => {
            let v = or(speed_kt.map(|v| format!("{v:.0} kt")));
            let more = format!(
                "speed {v}, direction {}, climbs {}",
                or(heading.map(|h| format!("{h:.0}°"))),
                or(climb_fpm.map(|c| format!("{c} ft a minute")))
            );
            (v, more)
        }
        Info::Status { emergency, squawk } => (
            format!("{squawk:04}"),
            format!("squawk {squawk:04}, {}", if emergency == 0 { "no emergency" } else { "EMERGENCY" }),
        ),
        Info::Target { alt_ft, .. } => {
            let a = or(alt_ft.map(|a| format!("{a} ft")));
            (a.clone(), format!("the autopilot is set to {a}"))
        }
        Info::Version(v) => (format!("version {v}"), format!("speaks ADS-B version {v}")),
        Info::Altitude(ft) => (format!("{ft} ft"), format!("altitude {ft} ft")),
        Info::Squawk(s) => (format!("{s:04}"), format!("squawk {s:04}, the number that air traffic control gave it")),
        Info::Other => (String::new(), "something the app doesn't use".into()),
    };
    let sentence = match modes::df(m) {
        17 | 18 => format!("Aircraft {} tells everybody around it: {value}.", secret(format!("{address:06X}"))),
        11 => format!("Aircraft {} says that it is there.", secret(format!("{address:06X}"))),
        _ => format!("Aircraft {} answers a radar: {value}.", secret(format!("{address:06X}"))),
    };
    (short, sentence, value)
}

fn fields(h: &Heard, kind: &'static str, value: &str) -> Vec<Field> {
    let field = |bytes, name, value: String, main, private| Field { bytes, name, value, main, hidden: false, private };
    let n = h.bytes.len();
    let who = secret(format!("{:06X}", h.address));
    let format = modes::df(&h.bytes);
    match format {
        17 | 18 => vec![
            field(0..1, "Format", format!("{format}: sent on its own accord"), false, false),
            field(1..4, "Address", who, true, true),
            field(4..n - 3, kind, value.into(), true, true),
            field(n - 3..n, "Checksum", if h.repaired.is_some() { "correct after a repair" } else { "correct" }.into(), false, false),
        ],
        11 => vec![
            field(0..1, "Format", format!("{format}: \"I am here\""), false, false),
            field(1..4, "Address", who, true, true),
            field(4..n, "Checksum", "correct".into(), false, false),
        ],
        _ => vec![
            field(0..1, "Format", format!("{format}: answer to a radar"), false, false),
            field(1..n - 3, kind, value.into(), true, false),
            field(n - 3..n, "Checksum and address", who, true, true),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adsb::demod::transmit;

    #[test]
    fn example_aircraft() {
        let s = example().unwrap();
        s.check();
        assert_eq!(s.pages.len(), 5);
        assert!((s.at - 0.004).abs() < 1e-6);
        let text = s.texts(false);
        assert!(text.contains("callsign: ETHER42") && text.contains("F00042"), "{text}");
        assert!(text.contains("size: heavy"), "{text}");
        let hidden = s.texts(true);
        assert!(!hidden.contains("ETHER") && !hidden.contains("F00042"), "{hidden}");
    }

    /// A reply to a radar counts only when the aircraft is known, also from a later message. A
    /// single wrong bit is repaired, and shown.
    #[test]
    fn replies_and_repairs() {
        let mut x = vec![C32::default(); 48_000];
        let mut m = crate::adsb::tests::position_message(0xF00001, 12_000, 52.0, 4.0, true);
        let mut reply = vec![4 << 3, 0, 0, 0, 0, 0, 0];
        modes::seal(&mut reply, 0xF00001);
        let mut stranger = reply.clone();
        modes::seal(&mut stranger, 0xF00002);
        transmit(&mut x, 2.4e6, 0.002, &reply, 0.5, 0.0);
        transmit(&mut x, 2.4e6, 0.004, &stranger, 0.5, 0.0);
        transmit(&mut x, 2.4e6, 0.006, &m, 0.5, 0.0);
        m[6] ^= 4;
        transmit(&mut x, 2.4e6, 0.008, &m, 0.5, 0.0);
        // a bit of noise, or the levels mean nothing
        x.iter_mut().enumerate().for_each(|(i, v)| *v += C32::new((i as f32 * 1.7).sin(), (i as f32 * 2.3).cos()) * 0.01);
        let all = find(&Frozen::from_samples(&x, 2_400_000, 1090e6));
        all.iter().for_each(Story::check);
        assert_eq!(all.len(), 3);
        assert!(all[0].texts(false).contains("answers a radar"));
        assert!(all[1].name.contains("12000 ft"), "{}", all[1].name);
        assert!(all[2].texts(false).contains("which bit was wrong"));
    }
}
