//! Inside a ship's message on 162 MHz: AIS.
//!
//! ```text
//!  | 0101… | flag   | message, lowest bit of each byte first | checksum | flag   |     27 ms, or
//!  | 24    | 8 bits | 168 bits, or up to 1000                | 16 bits  | 8 bits |     a few times that
//! ```

use super::fsk::Tones;
use super::*;
use crate::ais::demod::{BAUD, Burst, Channel, RATE, SPS, bits as to_bits, checksum};
use crate::ais::message::{self, Kind, Report};
use crate::ais::{CHANNELS, FREQ, PASS, Receiver, country::country};
use crate::dsp::resampler::Channelizer;

/// More than anybody clicks through.
const MOST: usize = 500;
/// Symbols of the 0101… at the start
const START: usize = 24;
/// Shown of them together with the flag, before the message begins
const BEFORE: usize = 12;

/// A made-up ship off the Dutch coast says where it is. (No country has its number.)
pub fn example() -> Option<Story> {
    use crate::ais::example::{modulate, position, transmission};
    let rate = 240_000u32;
    let mut x = super::noise::noise(rate as usize / 10, 0.02, &mut super::noise::Rng(4));
    let m = position(1, 299_000_042, 0, Some((52.47, 4.31)), 12.4, 63.0, 511, None);
    modulate(&mut x, rate as f64, 0.03, &transmission(&m), CHANNELS[0].1 + 150.0, 0.4);
    find(&Frozen::from_samples(&x, rate, FREQ as f64)).pop()
}

pub fn find(f: &Frozen) -> Vec<Story> {
    let rate = f.tuning.rate as f64;
    if !Receiver::in_band(rate, f.tuning.center) {
        return Vec::new();
    }
    let mut all = Vec::new();
    for (name, offset) in CHANNELS {
        let mut tuner = Channelizer::new(rate, RATE, PASS);
        tuner.set_offset(FREQ as f64 + offset - f.tuning.center);
        let mut x = Vec::new();
        let step = 1 << 18;
        for from in (0..f.len()).step_by(step as usize) {
            tuner.process(&f.samples(from, from + step), &mut x);
        }
        let heard = x.len();
        // the decoder waits until the longest message would be over
        x.resize(heard + RATE as usize / 5, C32::default());
        let (mut demod, mut found) = (Channel::default(), Vec::new());
        demod.process(&x, &mut found);
        x.truncate(heard);
        // the quietest pieces of 10 ms are the noise
        let mut quiet: Vec<f32> = x.chunks(480).map(power).filter(|p| *p > 1e-12).collect();
        quiet.sort_by(f32::total_cmp);
        let noise_db = db(quiet.get(quiet.len() / 10).copied().unwrap_or(0.0));
        let known = found.iter().filter_map(|b| Some((b, message::decode(&b.bytes)?)));
        all.extend(known.take(MOST).map(|(b, r)| story(&x, name, b, &r, noise_db)));
    }
    all.sort_by(|a, b| a.at.total_cmp(&b.at));
    all
}

fn story(x: &[C32], channel: char, b: &Burst, r: &Report, noise_db: f32) -> Story {
    let n = b.symbols.len();
    let symbol = |k: f64| b.at + k * SPS as f64;
    // from `a` to `b` symbols after the flag begins, as far as it exists, and where that is
    let piece = |from: f64, to: f64| {
        let a = (symbol(from).max(0.0) as usize).min(x.len());
        (&x[a..(symbol(to).max(0.0) as usize).clamp(a, x.len())], a as f64)
    };
    let ms = |k: f64| (k / BAUD * 1e3) as f32;
    let parts = [
        ("0101…", ms(-(START as f64)), 0.0),
        ("Flag", 0.0, ms(8.0)),
        ("Message", ms(8.0), ms(n as f64 - 24.0)),
        ("Check", ms(n as f64 - 24.0), ms(n as f64 - 8.0)),
        ("Flag", ms(n as f64 - 8.0), ms(n as f64)),
    ];
    let whole = (START + n) as f64;
    let (around, around0) = piece(-90.0, n as f64 + 66.0);

    let symbols: Vec<bool> = std::iter::once(b.before).chain(b.symbols.iter().copied()).collect();
    let sent: Vec<bool> = to_bits(&symbols).collect();
    let (near, near0) = piece(-(BEFORE as f64), 26.0);
    let marks = (0..24).map(|k| (symbol(k as f64 + 0.5) - near0, if sent[k] { "1" } else { "0" }.to_string())).collect();
    let tones = Tones { arrow: near, rate: RATE, baud: BAUD, middle: b.offset_hz, deviation: 2400.0, symbols: marks };

    // what each bit that was sent is for
    let mut ones = 0;
    let mut extra = 0;
    let colors: Vec<Color32> = (sent.iter().enumerate())
        .map(|(k, &bit)| {
            if k < 8 || k >= n - 8 {
                return SECOND;
            }
            let added = ones == 5;
            ones = if bit { ones + 1 } else { 0 };
            extra += added as usize;
            match added {
                true => BAD,
                _ if k >= n - 24 => TEXT,
                _ => POINT,
            }
        })
        .collect();
    let added = match extra {
        0 => "In this message that wasn't necessary.".to_string(),
        1 => "Here that is one (red).".into(),
        n => format!("Here those are {n} (red)."),
    };

    let (short, sentence, value) = contents(r);
    let kind = message::title(r.number);
    let who = secret(format!("{:09}", r.mmsi));
    let mut bytes = b.bytes.clone();
    bytes.extend(checksum(&b.bytes).to_le_bytes());
    let end = b.bytes.len();
    let field = |bytes, name, value: String, main, private| Field { bytes, name, value, main, hidden: false, private };
    let whose = match country(r.mmsi) {
        "" => who.clone(),
        c => format!("{who}, {c}"),
    };
    let fields = vec![
        field(0..1, "Type", format!("{}: {kind}", r.number), false, false),
        field(1..5, "Number", whose, true, true),
        field(5..end, "Contents", value, true, true),
        field(end..end + 2, "Checksum", "correct".into(), false, false),
    ];
    let pages = vec![
        arrival(around, Unit::ms(RATE), "message from a ship", ms(whole), &Arrival { signal_db: b.level_db, noise_db, threshold_db: None })
            .source("windows/src/ais/mod.rs", "Receiver::status"),
        tones.page(
            Some(1),
            vec![
                "A jump to the other frequency means 0. No jump means 1. So it doesn't matter which frequency is which.".into(),
                "Every transmission starts with 0101…, and then comes 01111110, the flag. The app looks for this.".into(),
                "The jumps have soft edges, so that the signal needs little room beside the next channel. This is called GMSK.".into(),
                "The app reads the bits from the angle of the arrow and not only from its speed. That also works with weaker signals.".into(),
            ],
        )
        .source("windows/src/ais/demod.rs", "Channel::read"),
        Page {
            title: "Flags, and bits that don't belong",
            part: Some(2),
            pictures: vec![picture(format!("All {n} bits, as they were sent"), super::bits(&sent, 1, 32, |k| colors[k]))],
            short: format!(
                "A flag (yellow) has six 1s in a row, and stands at the beginning and at the end. So that the message can't look like \
                 a flag, the sender puts a 0 after every five 1s, and the app takes it out again. {added}"
            ),
            curious: vec![
                "Blue is the message, grey is the checksum.".into(),
                "The checksum is a CRC-16. Something wrong gets through once in 65 000 times, so the app also looks whether the length fits the type of message.".into(),
                format!("This was sent on channel {channel}. Ships use two channels in turn, so that they are heard even if one is disturbed."),
                source("windows/src/ais/demod.rs", "unpack"),
            ],
        },
        Page {
            title: "Read the message",
            part: Some(2),
            pictures: vec![picture("", Drawn::Message(Message { title: format!("All {} bytes", bytes.len()), bytes, fields }))],
            short: sentence,
            curious: vec![
                "Nobody hands out the turns. Each minute has 2250 slots, and every ship says in its messages which one it will use next. The others keep away from that.".into(),
                "Every byte is sent with its lowest bit first, but the message in it is read from the highest bit on.".into(),
                "Nothing is encrypted: other ships should see it, so that nobody collides. Big ships have to send it, small ones may.".into(),
                source("windows/src/ais/message.rs", "decode"),
            ],
        },
    ];
    Story {
        name: if short.is_empty() { kind.into() } else { format!("{kind}: {short}") },
        says: who,
        at: symbol(-(START as f64)).max(0.0) / RATE,
        strength_db: Some(b.level_db - noise_db),
        complete: true,
        strip: Strip::new(around, ((around0 - b.at) / RATE * 1e3) as f32, (RATE / 1e3) as f32, "ms", &parts),
        pages,
    }
}

/// What a message says: for the list, as a sentence, and the value for the table.
fn contents(r: &Report) -> (String, String, String) {
    let mut all: Vec<String> = Vec::new();
    all.extend(r.name.as_ref().map(|n| format!("name {}", secret(n))));
    all.extend(r.callsign.as_ref().map(|c| format!("call sign {}", secret(c))));
    all.extend(r.ship_type.map(|t| format!("kind: {}", message::ship_type(t))));
    all.extend(r.mark.map(|t| format!("kind: {}", message::mark(t))));
    all.extend(r.size.map(|s| format!("{} × {} m", s[0] + s[1], s[2] + s[3])).filter(|_| r.kind != Some(Kind::Mark)));
    all.extend(r.draught_m.map(|d| format!("draught {d:.1} m")));
    all.extend(r.destination.as_ref().map(|d| format!("destination {}", secret(d))));
    all.extend(r.place.map(|p| format!("position {}", secret(format!("{:.4}, {:.4}", p.0, p.1)))));
    all.extend(r.speed_kt.map(|v| format!("{v:.1} knots")));
    all.extend(r.course.map(|c| format!("course {c:.0}°")));
    all.extend(r.status.map(message::status).filter(|s| !s.is_empty()).map(String::from));
    all.extend(r.clock.as_ref().map(|c| format!("time {c}")));
    all.extend(r.text.as_ref().map(|t| format!("\"{}\"", secret(t))));
    let value = if all.is_empty() { "something the app doesn't use".into() } else { all.join(", ") };
    let short = match (&r.name, r.speed_kt, &r.text) {
        (Some(n), ..) => secret(n),
        (_, Some(v), _) => format!("{v:.1} kt"),
        (.., Some(t)) => secret(t),
        _ => String::new(),
    };
    let sender = match r.kind {
        None | Some(Kind::ClassA | Kind::ClassB) => "Ship",
        Some(Kind::Base) => "Coast station",
        Some(Kind::Aircraft) => "Aircraft",
        Some(Kind::Mark) => "Buoy or beacon",
        Some(Kind::Distress) => "Emergency beacon",
    };
    (short, format!("{sender} {} tells everybody around it: {value}.", secret(format!("{:09}", r.mmsi))), value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ais::example::{position, voyage};
    use crate::ais::tests::send;

    #[test]
    fn example_ship() {
        let s = example().unwrap();
        s.check();
        assert_eq!(s.pages.len(), 4);
        assert!((s.at - 0.03).abs() < 3e-3, "{}", s.at);
        let text = s.texts(false);
        assert!(text.contains("299000042") && text.contains("12.4 knots") && text.contains("52.4700, 4.3100"), "{text}");
        assert!(text.contains("(red)"), "{text}");
        // the marks beside the arrow: the flag, then the message
        assert!(text.contains("0 1 1 1 1 1 1 0"), "{text}");
        let hidden = s.texts(true);
        assert!(!hidden.contains("299000042") && !hidden.contains("52.47"), "{hidden}");
    }

    /// Both channels, in order of time, also when the piece ends right after a message.
    #[test]
    fn frozen_signal() {
        let rate = 1_024_000.0;
        let mut x = super::super::noise::noise(rate as usize / 2, 0.01, &mut super::super::noise::Rng(8));
        send(&mut x, rate, 1, 0.10, &position(1, 244_000_001, 5, None, 0.0, 0.0, 511, None), 0.1, 400.0);
        send(&mut x, rate, 0, 0.20, &voyage(244_000_001, "PTEST", "ETHER BREEZE", 70, (120, 18), 6.5, "ROTTERDAM"), 0.1, 400.0);
        send(&mut x, rate, 1, 0.465, &position(3, 244_000_002, 0, Some((52.0, 4.0)), 9.0, 90.0, 90, None), 0.1, -400.0);
        let all = find(&Frozen::from_samples(&x, rate as u32, FREQ as f64));
        all.iter().for_each(Story::check);
        assert_eq!(all.len(), 3);
        assert!(all[1].texts(false).contains("destination ROTTERDAM") && all[1].texts(false).contains("channel A"));
        assert!(!all[1].texts(true).contains("BREEZE"));
        assert!(all[2].name.contains("9.0 kt") && all[2].texts(false).contains("channel B"));
        // not tuned to it
        assert!(find(&Frozen::from_samples(&x, rate as u32, 161e6)).is_empty());
    }
}
