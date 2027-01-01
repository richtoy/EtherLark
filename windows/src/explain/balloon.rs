//! Inside the messages of weather balloons: Vaisala RS41, Graw DFM, Meteomodem M10 and M20, InterMet iMet.
//!
//! ```text
//!  RS41     | start | check bytes | blocks: who, sensors, time, position | 1 a second, 0.5 s long
//!  DFM      | start | settings | data | data |                            4.5 a second, without a pause
//!  M10, M20 | start | length, kind, contents, checksum |                  1 a second, 0.1 to 0.2 s long
//!  iMet     | start, kind, contents, checksum |                          2 a second, 0.15 s long
//! ```
//!
//! What is shown comes from the mode's own decoder, which ran over the frozen signal a second time and kept
//! what it saw ([`sonde::examine`]).

use super::fsk::Tones;
use super::*;
use crate::sonde::example::{self, Flight};
use crate::sonde::{self, Channel, Kind, Report, Seen, dfm, ecc, imet, meteomodem, rs41};

/// A channel's samples for one kind of balloon, and what was read from them.
struct Look<'a> {
    arrow: &'a [C32],
    rate: f64,
    /// Hz from the middle of the band
    offset: f64,
    /// the middle of the band, Hz
    center: f64,
    /// of this kind, in order of time
    seen: Vec<&'a Seen>,
}

pub fn find(f: &Frozen) -> Vec<Story> {
    let rate = f.tuning.rate;
    let step = (rate / 20).max(1) as u64;
    let (bank, channels) = sonde::examine(rate, |feed| (0..f.len()).step_by(step as usize).for_each(|from| feed(&f.samples(from, from + step))));
    stories(f.tuning.center, bank.channel_rate(), &channels)
}

fn stories(center: f64, rate: f64, channels: &[Channel]) -> Vec<Story> {
    let mut all = Vec::new();
    for c in channels {
        let Some(seen) = &c.trace else { continue };
        for (kind, arrow) in &c.kept {
            let seen: Vec<&Seen> = seen.iter().filter(|s| s.kind == *kind).collect();
            if seen.is_empty() {
                continue;
            }
            let look = Look { arrow, rate, offset: c.offset, center, seen };
            for (i, s) in look.seen.iter().enumerate() {
                all.extend(match kind {
                    Kind::Rs41 => look.rs41(s),
                    // one story for each second: for the frame that completes a position
                    Kind::Dfm if s.report.is_some() => look.dfm(i),
                    Kind::Dfm => None,
                    Kind::Meteomodem => look.meteomodem(s),
                    Kind::Imet => look.imet(s),
                });
            }
        }
    }
    all.sort_by(|a, b| a.at.total_cmp(&b.at));
    all
}

/// Who it is, as far as it says so.
fn name(r: &Option<Report>) -> String {
    match r {
        Some(r) if !r.serial.is_empty() => format!("{} {}", r.model, r.serial),
        Some(r) => r.model.clone(),
        None => "balloon".into(),
    }
}

fn says(r: &Option<Report>) -> String {
    let Some(r) = r else { return "no position".into() };
    match (r.position, r.climb) {
        (Some(p), Some(c)) => format!("{:.2} km high, {} {:.0} m/s", p.2 / 1000.0, if c < 0.0 { "falls" } else { "climbs" }, c.abs()),
        _ if r.encrypted => "encrypted".into(),
        (Some(p), None) => format!("{:.2} km high", p.2 / 1000.0),
        _ if r.measured.temperature.is_some() => format!("{:.1} °C outside", r.measured.temperature.unwrap_or_default()),
        _ => "no position".into(),
    }
}

/// The last page: what the position means.
fn place(r: &Report, part: usize, first: Vec<Row>, how: &str, (path, function): (&str, &str)) -> Option<Page> {
    let (lat, lon, alt) = r.position?;
    let mut rows = first;
    rows.push(row("", "Latitude", format!("{lat:.5}°")));
    rows.push(row("", "Longitude", format!("{lon:.5}°")));
    rows.push(row("", "Height", format!("{alt:.0} m")));
    if let Some((v, h)) = r.speed.zip(r.heading) {
        rows.push(row("", "Wind", format!("{v:.1} m/s ({:.0} km/h), towards {h:.0}°", v * 3.6)));
    }
    if let Some(c) = r.climb {
        rows.push(row("", if c < 0.0 { "Falls" } else { "Climbs" }, format!("{:.1} m/s", c.abs())));
    }
    if let Some(t) = r.time {
        rows.push(row("", "Time", format!("{} UTC", t.format("%Y-%m-%d %H:%M:%S"))));
    }
    if let Some(t) = r.clock {
        rows.push(row("", "Time", format!("{} UTC, without a date", t.format("%H:%M:%S"))));
    }
    let m = r.measured;
    if let Some(t) = m.temperature {
        rows.push(row("", "Air temperature", format!("{t:.1} °C")));
    }
    if let Some(h) = m.humidity {
        rows.push(row("", "Humidity", format!("{h:.0} %")));
    }
    Some(Page {
        title: "Where it is",
        part: Some(part),
        pictures: vec![picture("", Drawn::Rows(rows))],
        short: format!("{how} There is no instrument for the wind: the balloon drifts with the air, so its own speed is the wind at its height."),
        curious: vec![
            if r.maker == imet::MAKER { "The height is above the sea." } else { "The height is measured from the ellipsoid that GPS uses. In the Benelux, sea level is about 45 m above it." }.into(),
            "A balloon climbs about 5 m/s, and bursts somewhere between 25 and 35 km, where the air is so thin that it has grown to several times its size.".into(),
            source(path, function),
        ],
    })
}

impl Look<'_> {
    /// The signal from `a` to `b` samples, as far as it exists, and where that begins.
    fn piece(&self, a: f64, b: f64) -> (&[C32], f64) {
        let from = (a.max(0.0) as usize).min(self.arrow.len());
        (&self.arrow[from..(b.max(0.0) as usize).clamp(from, self.arrow.len())], from as f64)
    }

    /// The first page: the message rises out of the noise. And how strong it is.
    fn arrives(&self, s: &Seen) -> (Page, f32) {
        let (from, to) = (s.at, s.at + s.soft.len() as f64 * self.rate / s.kind.baud());
        let (x, _) = self.piece(from - 0.05 * self.rate, to + 0.05 * self.rate);
        let signal_db = db(power(self.piece(from, to).0));
        let noise_db = db(s.noise);
        let a = Arrival { signal_db, noise_db, threshold_db: None };
        let mut p = arrival(x, Unit::ms(self.rate), "message of a weather balloon", ((to - from) / self.rate * 1e3) as f32, &a);
        if s.kind == Kind::Dfm {
            p.short = "This balloon sends without a pause, so there is no silence to compare with: the noise was measured beside it. The app looks for the pattern that every message begins with.".into();
        }
        p.curious.push("It sends with 0.1 watt or less, much less than a bicycle lamp. As nothing stands in the way, that reaches several hundred kilometres.".into());
        p.curious.push(source("windows/src/sonde/bank.rs", "Bank::noise"));
        (p, signal_db - noise_db)
    }

    /// The moving arrow over the first `n` symbols.
    fn tones(&self, s: &Seen, n: usize, more: Vec<String>) -> Page {
        let len = self.rate / s.kind.baud();
        let n = n.min(s.times.len());
        let (near, near0) = self.piece(s.times[0] - 4.0 * len, s.times[n - 1] + 3.0 * len);
        let tones = Tones {
            arrow: near,
            rate: self.rate,
            baud: s.kind.baud(),
            middle: s.fit.offset,
            deviation: s.fit.deviation,
            symbols: (0..n).map(|k| (s.times[k] + len / 2.0 - near0, if s.soft[k] > 0.0 { "1" } else { "0" }.to_string())).collect(),
        };
        let mut p = tones.page(Some(0), more);
        // (the pages in common speak of the frequency that is tuned in)
        p.curious[0] = format!(
            "The frequencies are {:.1} kHz to either side of the middle, which is at {:.4} MHz.",
            s.fit.deviation.abs() / 1e3,
            (self.center + self.offset + s.fit.offset as f64) / 1e6
        );
        p.curious.push(source("windows/src/pager/fsk.rs", "Signal::symbol"));
        p
    }

    /// `parts`: names with the symbols where each begins and ends.
    fn story(&self, s: &Seen, strength: f32, parts: &[(&'static str, usize, usize)], pages: Vec<Page>) -> Story {
        let len = self.rate / s.kind.baud();
        let ms = |t: f64| ((t - s.at) / self.rate * 1e3) as f32;
        let at = |k: usize| ms(s.times.get(k).copied().unwrap_or_else(|| s.times[s.times.len() - 1] + len));
        let parts: Vec<_> = parts.iter().map(|&(n, a, b)| (n, at(a), at(b))).collect();
        let end = parts.last().map_or(0.0, |p| p.2) as f64 / 1e3 * self.rate + s.at;
        let (x, x0) = self.piece(s.at - 0.03 * self.rate, end + 0.03 * self.rate);
        Story {
            name: name(&s.report),
            says: says(&s.report),
            at: s.at / self.rate,
            strength_db: (strength > 3.0).then_some(strength),
            complete: s.report.is_some(),
            strip: Strip::new(x, ms(x0), (self.rate / 1e3) as f32, "ms", &parts),
            pages,
        }
    }

    // ------------------------------------------------------------ Vaisala RS41

    fn rs41(&self, s: &Seen) -> Option<Story> {
        let n = s.soft.len() / 8;
        let f = rs41::frame(&s.soft);
        let (came, strength) = self.arrives(s);
        let hex = |b: &[u8], color: &dyn Fn(usize) -> Color32| Drawn::Cells(Cells { cells: b.iter().enumerate().map(|(i, b)| (format!("{b:02X}"), color(i))).collect(), per_row: 8 });
        // the beginning of the blocks, with the mask and without
        let from = rs41::BLOCKS;
        let sent: Vec<u8> = (from..from + 64).map(|i| f.raw[i] ^ rs41::MASK[i % 64]).collect();
        let fixed = |i: usize| f.raw[i] != f.bytes[i];
        let bytes: usize = (0..n).filter(|i| fixed(*i)).count();
        let lost = f.repaired.iter().filter(|r| r.is_none()).count();
        let repair = Page {
            title: "Repair the errors",
            part: Some(1),
            pictures: vec![picture(
                "All bytes as they arrived",
                Drawn::Cells(Cells {
                    cells: (0..n).map(|i| (format!("{:02X}", f.raw[i]), if fixed(i) { BAD } else if i < 8 { TEXT } else if i < 56 { SECOND } else { [POINT, GOOD][i % 2] })).collect(),
                    per_row: 32,
                }),
            )],
            short: format!(
                "48 bytes at the beginning (yellow) are there only to repair the others. {}",
                match (bytes, lost) {
                    (0, 0) => "Here every byte arrived correctly, so there was nothing to do.".to_string(),
                    (1, 0) => "One byte was wrong (red), and could be put right.".into(),
                    (b, 0) => format!("{b} bytes were wrong (red), and all could be put right."),
                    (_, 2) => "Here more bytes were wrong than that can repair. The blocks that arrived whole are used all the same.".into(),
                    (b, _) => format!("Here one half had too many wrong bytes. In the other half {b} were put right (red)."),
                }
            ),
            curious: vec![
                "The code is Reed-Solomon, as on a CD. Blue and green bytes belong to two separate words, which take turns: a crackle that destroys 20 bytes in a row costs each only 10.".into(),
                "24 check bytes can repair 12 wrong bytes in any place, or up to 24 if it is known which ones are wrong. So the app gives the places that were hard to read.".into(),
                source("windows/src/sonde/ecc.rs", "Rs::repair"),
            ],
        };
        let blocks = rs41::blocks(&f.bytes);
        let mut pages = vec![
            came,
            self.tones(s, 64, vec![
                format!("The {} frequency means 1. A Gaussian filter rounds the jumps, so that the signal stays narrow.", if s.fit.deviation < 0.0 { "lower" } else { "higher" }),
                "These are the 64 bits that every message begins with. The app compares them with what it receives, at every moment and frequency.".into(),
            ]),
            Page {
                title: "Take the mask off",
                part: Some(2),
                pictures: vec![picture("As it is sent", hex(&sent, &|_| TEXT)), picture("Without the mask", hex(&f.raw[from..from + 64], &|i| if f.raw[from + i] == 0 { TEXT } else { POINT }))],
                short: "A message has long rows of zeros, and then the frequency would stay where it is and the receiver would lose the rhythm. \
                        So the transmitter mixes all bytes with a fixed row of 64 bytes that looks like chance. Doing the same again takes it off."
                    .into(),
                curious: vec![
                    format!("The mixing is an exclusive or (XOR): the first of these bytes was sent as {:02X}, the mask there is {:02X}, and together they make {:02X}.", sent[0], rs41::MASK[from], f.raw[from]),
                    "This is no secret: the mask is the same in every balloon of this type.".into(),
                    source("windows/src/sonde/rs41.rs", "frame"),
                ],
            },
            repair,
            Page {
                title: "Read the message",
                part: Some(2),
                pictures: vec![picture("", Drawn::Message(Message { title: format!("All {n} bytes"), fields: rs41_fields(&f.bytes, &blocks, &s.report), bytes: f.bytes.clone() }))],
                short: format!(
                    "The message consists of blocks. Each begins with its number and its length, and ends with a checksum of its own. Here {} of {} blocks are right.",
                    blocks.iter().filter(|b| b.ok).count(),
                    blocks.len()
                ),
                curious: vec![
                    "The checksums are CRC-16. They notice what slipped through the repair.".into(),
                    "The balloon numbers its messages, and counts on from the moment it is switched on.".into(),
                    "The last block is only zeros, to make all messages equally long.".into(),
                    source("windows/src/sonde/rs41.rs", "blocks"),
                ],
            },
        ];
        pages.extend(sensors(&f.bytes, &blocks));
        let of = |id: u8| blocks.iter().find(|b| b.ok && b.id == id).map(|b| b.contents(&f.bytes));
        let earth = of(0x7B).or(of(0x82)).filter(|b| b.len() >= 12).map(|b| {
            ["towards the Gulf of Guinea", "towards the Indian Ocean", "towards the North Pole"]
                .iter()
                .enumerate()
                .map(|(i, name)| {
                    let b = &b[4 * i..4 * i + 4];
                    row(b.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" "), *name, format!("{:.2} km", i32::from_le_bytes(b.try_into().unwrap()) as f64 / 1e5))
                })
                .collect()
        });
        if let Some(p) = s.report.as_ref().zip(earth).and_then(|(r, rows)| {
            place(r, 2, rows, "The balloon has a GPS receiver. It sends its position as three distances from the middle of the Earth, and the app turns them into latitude, longitude and height.", ("windows/src/sonde/rs41.rs", "read"))
        }) {
            pages.push(p);
        }
        let story = self.story(s, strength, &[("Start", 0, 64), ("Check bytes", 64, 448), ("Message", 448, 8 * n)], pages);
        // some blocks can be right while others are lost
        Some(Story { complete: story.complete && blocks.iter().all(|b| b.ok), ..story })
    }

    // ------------------------------------------------------------ Graw DFM

    fn dfm(&self, i: usize) -> Option<Story> {
        let s = self.seen[i];
        let bits = |s: &Seen| -> Vec<f32> { s.soft.chunks_exact(2).map(|h| h[1] - h[0]).collect() };
        let now = bits(s);
        let (came, strength) = self.arrives(s);
        let half = |k: usize| if s.soft[k] > 0.0 { '1' } else { '0' };
        let halves = (0..16).map(|k| (format!("{}{}", half(2 * k), half(2 * k + 1)), part_color(k % 2)));
        let whole = (0..16).map(|k| (if now[k] > 0.0 { "1" } else { "0" }.to_string(), part_color(k % 2)));
        // a data part as it was sent: a column for each of its 13 words
        let part = [1, 2].into_iter().max_by_key(|p| {
            // the one with more to see: errors, or else words that aren't 0
            let w = dfm::words(&now, *p);
            (w.iter().map(|w| w.1).sum::<u32>(), w.iter().filter(|w| w.0 != 0).count())
        })?;
        let words = dfm::words(&now, part);
        let (from, columns) = dfm::PARTS[part];
        let grid = (0..8 * columns).map(|k| {
            let (r, w) = (k / columns, k % columns);
            let bit = (now[from + k] > 0.0) as u8;
            let good = ecc::hamming(words[w].0) >> (7 - r) & 1;
            (bit.to_string(), if bit != good { BAD } else if r < 4 { POINT } else { TEXT })
        });
        let wrong: u32 = words.iter().map(|w| w.1).sum();
        // the portions of the last second, newest last
        let mut portions: Vec<Row> = Vec::new();
        for f in &self.seen[i.saturating_sub(5)..=i] {
            let b = bits(f);
            for p in [1, 2] {
                let w = dfm::words(&b, p);
                let id = w[12].0;
                // (a 0 starts the next round)
                if id == 0 {
                    portions.clear();
                }
                let value = if w.iter().all(|w| w.1 < 2) {
                    [
                        "counter, kind of contents", "satellites, milliseconds", "latitude, speed", "longitude, heading", "height, climb", "accuracy", "accuracy", "accuracy", "date, hour, minute",
                    ]
                    .get(id as usize)
                    .copied()
                    .unwrap_or("nothing")
                } else {
                    "too many errors, not used"
                };
                let digits: String = w[..12].iter().map(|w| format!("{:X}", w.0)).collect();
                portions.push(row(digits, format!("portion {id}"), value));
            }
        }
        let mut pages = vec![
            came,
            self.tones(s, 32, vec!["These are the first 32 halves of a message, always the same. By them the app finds where it begins.".into()]),
            Page {
                title: "Two halves make a bit",
                part: Some(0),
                pictures: vec![
                    picture("Halves", Drawn::Cells(Cells { cells: halves.collect(), per_row: 8 })),
                    picture("Bits", Drawn::Cells(Cells { cells: whole.collect(), per_row: 8 })),
                ],
                short: "Every bit is sent as two halves: 01 for a 1, and 10 for a 0. So the frequency changes in every bit, whatever the message is, and the receiver keeps the rhythm.".into(),
                curious: vec![
                    "This is called Manchester code. It costs half of the speed: 2500 halves a second make 1250 bits.".into(),
                    "To decide on a bit, the app compares its two halves with each other. That is surer than reading each of them alone.".into(),
                    if s.fit.deviation < 0.0 { "In this balloon the lower frequency stands for 1, as in the newer DFM-17." } else { "In this balloon the higher frequency stands for 1." }.into(),
                    source("windows/src/sonde/dfm.rs", "words"),
                ],
            },
            Page {
                title: "Words that repair themselves",
                part: Some(part + 1),
                pictures: vec![picture("104 bits in the order they were sent; each column is a word", Drawn::Cells(Cells { cells: grid.collect(), per_row: columns }))],
                short: format!(
                    "First come the first bits of all 13 words, then all second bits, and so on. So a crackle hits many words, but each only once. \
                     Blue bits carry the message and grey ones check them: together they can repair one wrong bit in each word. {}",
                    match wrong {
                        0 => "Here everything arrived correctly.".to_string(),
                        1 => "Here one bit was wrong (red).".into(),
                        n => format!("Here {n} bits were wrong (red)."),
                    }
                ),
                curious: vec![
                    "The code is a Hamming code with 4 bits of message in 8. It notices two wrong bits in a word, but can't tell which ones: then the app leaves the part out.".into(),
                    "There is no checksum over the whole message. So now and then something wrong slips through, and the app compares each position with the one before.".into(),
                    source("windows/src/sonde/ecc.rs", "nearest"),
                ],
            },
            Page {
                title: "Put the portions together",
                part: Some(part + 1),
                pictures: vec![picture("", Drawn::Rows(portions))],
                short: "A message is too short for everything. So each carries two numbered portions, and after about a second all nine were there. Only then the app knows the whole position.".into(),
                curious: vec![
                    "The settings and sensors go the same way, in portions of their own in the first part of each message. A whole round of them takes two to three seconds.".into(),
                    "Also the serial number comes in there, in two halves. That is why a new balloon has no name for the first seconds.".into(),
                    source("windows/src/sonde/dfm.rs", "Collector::setting"),
                ],
            },
        ];
        pages.extend(s.report.as_ref().and_then(|r| place(r, 2, Vec::new(), "The balloon has a GPS receiver, and sends latitude and longitude in steps of a ten-millionth of a degree: about a centimetre.", ("windows/src/sonde/dfm.rs", "Collector::report"))));
        let at = |p: usize| 2 * dfm::PARTS[p].0;
        Some(self.story(s, strength, &[("Start", 0, 32), ("Settings", 32, at(1)), ("Data", at(1), at(2)), ("Data", at(2), 2 * dfm::BITS)], pages))
    }

    // ------------------------------------------------------------ Meteomodem

    fn meteomodem(&self, s: &Seen) -> Option<Story> {
        let f = meteomodem::frame(&s.soft[32..])?;
        let (came, strength) = self.arrives(s);
        let half = |k: usize| if s.soft[k] > 0.0 { '1' } else { '0' };
        let halves = (0..32).map(|k| (format!("{}{}", half(32 + 2 * k), half(33 + 2 * k)), part_color(k / 8 % 2)));
        let whole = (0..32).map(|k| ((f.bytes[k / 8] >> (7 - k % 8) & 1).to_string(), part_color(k / 8 % 2)));
        let n = f.bytes.len();
        let mut pages = vec![
            came,
            self.tones(s, 32, vec!["Before these halves the balloon sends 11001100… for a moment, so that a receiver can find the rhythm.".into()]),
            Page {
                title: "Two halves make a bit",
                part: Some(1),
                pictures: vec![
                    picture("Halves", Drawn::Cells(Cells { cells: halves.collect(), per_row: 8 })),
                    picture("Bits", Drawn::Cells(Cells { cells: whole.collect(), per_row: 8 })),
                ],
                short: "Every bit is sent as two different halves, so that the frequency never stays the same for long. What counts is the comparison with the bit before it: the same halves mean 1, the other way round means 0.".into(),
                curious: vec![
                    "So it doesn't matter which of the two frequencies is which, and a receiver that has them upside down reads the same.".into(),
                    "The two colours are bytes. These are the first four; the first says how long the message is, the second which kind of balloon it is.".into(),
                    "9600 halves a second make 4800 bits.".into(),
                    source("windows/src/sonde/meteomodem.rs", "frame"),
                ],
            },
            Page {
                title: "Read the message",
                part: Some(1),
                pictures: vec![picture("", Drawn::Message(Message { title: format!("All {n} bytes"), fields: meteomodem_fields(&f.bytes, &s.report), bytes: f.bytes.clone() }))],
                short: format!(
                    "The bits make {n} bytes. Nothing in them helps to repair an error, but the last two are a checksum: {}",
                    match f.repaired {
                        0 => "it fits, so every bit is right.".to_string(),
                        1 => "it didn't fit until the app turned the least sure bit round.".into(),
                        k => format!("it didn't fit until the app turned {k} of the least sure bits round."),
                    }
                ),
                curious: vec![
                    "A whole message in a fraction of a second, and then silence until the next one: that saves the battery, and leaves room for other balloons.".into(),
                    "If the checksum is wrong, the app tries the four bits that were hardest to read, alone and two at a time.".into(),
                    source("windows/src/sonde/meteomodem.rs", "checksum"),
                ],
            },
        ];
        pages.extend(s.report.as_ref().and_then(|r| place(r, 1, Vec::new(), "The balloon has a GPS receiver, and sends position, height and speed once a second.", ("windows/src/sonde/meteomodem.rs", "read"))));
        Some(self.story(s, strength, &[("Start", 0, 32), ("Message", 32, 32 + 16 * n)], pages))
    }
}

impl Look<'_> {
    // ------------------------------------------------------------ InterMet

    fn imet(&self, s: &Seen) -> Option<Story> {
        let n = s.soft.len() / imet::CHARACTER;
        let p = imet::check(&s.soft)?;
        let (bytes, repaired) = p;
        let (came, strength) = self.arrives(s);
        // the sound of the first character
        let shown = imet::CHARACTER + 4;
        let len = self.rate / imet::BAUD;
        let (x, x0) = self.piece(s.times[0], s.times[0] + shown as f64 * len);
        let f = frequency(x, self.rate as f32, 1);
        let near = (self.rate / 16_000.0) as usize;
        let sound: Vec<f32> = (0..f.len())
            .map(|i| {
                let part = &f[i.saturating_sub(near)..(i + near + 1).min(f.len())];
                (part.iter().sum::<f32>() / part.len() as f32 - s.fit.offset) / 1e3
            })
            .collect();
        let ms = |t: f64| ((t - x0) / self.rate * 1e3) as f32;
        let bit = |k: usize| if s.soft[k] > 0.0 { "1" } else { "0" };
        let mut graph = Graph::of(sound, (0.0, ms(x0 + x.len() as f64)), "ms", "kHz");
        for k in 0..shown {
            graph = graph.mark(ms(s.times[k] + len / 2.0), bit(k));
        }
        let characters = (0..n.min(6)).flat_map(|c| {
            let at = c * imet::CHARACTER;
            let eight: String = (1..9).map(|i| bit(at + i)).collect();
            [(bit(at).to_string(), TEXT), (eight, part_color(c % 2)), (bit(at + 9).to_string(), TEXT), (format!("{:02X}", bytes[c]), part_color(c % 2))]
        });
        let r = s.report.as_ref();
        let mut pages = vec![
            came,
            Page {
                title: "A whistle on the radio",
                part: Some(0),
                pictures: vec![picture("How far the frequency is from the middle", Drawn::Graph(graph))],
                short: "This balloon uses ordinary FM, and sends a sound: a whistle that changes between two pitches. The low one, 1200 waves a second, is a 1, \
                        and the high one, 2200 waves a second, is a 0. On an FM receiver you would hear it chirp."
                    .into(),
                curious: vec![
                    "The first modems, in the 1960s, sent data over telephone lines with these same two whistles. It is known as Bell 202, and amateur radio still uses it for APRS.".into(),
                    "There are 1200 bits a second. So a 1 is one whole wave, and a 0 is not quite two. The upright lines show the middle of each bit.".into(),
                    "The app compares how loud each of the two pitches is during a bit.".into(),
                    "To send a sound in place of the bits themselves is simple, but costs strength: this balloon needs to be stronger than an RS41 to be read.".into(),
                    source("windows/src/sonde/imet.rs", "Modem::listen"),
                ],
            },
            Page {
                title: "Ten bits make a character",
                part: Some(0),
                pictures: vec![picture("Start, eight bits, stop, and the byte", Drawn::Cells(Cells { cells: characters.collect(), per_row: 4 }))],
                short: "Before every eight bits comes a 0, and after them a 1. Between messages the whistle stays at 1, so the 0 tells the receiver that a character begins.".into(),
                curious: vec![
                    "Serial ports of computers work in the same way. The lowest bit comes first, so the eight bits have to be read from right to left.".into(),
                    "Every message begins with the character 01, which has meant \"start of heading\" since the days of the telex. The next one tells what kind it is.".into(),
                    source("windows/src/sonde/imet.rs", "Modem::packet"),
                ],
            },
            Page {
                title: "Read the message",
                part: Some(0),
                pictures: vec![picture("", Drawn::Message(Message { title: format!("All {n} bytes"), fields: imet_fields(&bytes, &s.report), bytes: bytes.clone() }))],
                short: format!(
                    "The balloon sends its position in one message and what it measured in another. The last two bytes are a checksum: {}",
                    match repaired {
                        0 => "it fits, so every bit is right.".to_string(),
                        1 => "it didn't fit until the app turned the least sure bit round.".into(),
                        k => format!("it didn't fit until the app turned {k} of the least sure bits round."),
                    }
                ),
                curious: vec![
                    "It sends no serial number, no date and no speed. The app works the speed out from how the position changes, and tells two balloons apart by their frequencies.".into(),
                    "The app tries to repair a message that doesn't fit by turning up to three of its seven least sure bits round. It believes the result only if it agrees with another message.".into(),
                    source("windows/src/sonde/imet.rs", "check"),
                ],
            },
        ];
        if let Some(r) = r.filter(|r| r.position.is_some()) {
            pages.extend(place(r, 0, Vec::new(), "The balloon has a GPS receiver, and sends its position once a second.", ("windows/src/sonde/imet.rs", "read")));
        } else if let Some(r) = r.filter(|r| r.measured.temperature.is_some()) {
            let m = r.measured;
            let or = |v: Option<f64>, unit: &str| v.map_or("-".to_string(), |v| format!("{v:.1} {unit}"));
            pages.push(Page {
                title: "What it measures",
                part: Some(0),
                pictures: vec![picture("", Drawn::Rows(vec![
                    row("", "Air temperature", or(m.temperature, "°C")),
                    row("", "Humidity", or(m.humidity, "%")),
                    row("", "Air pressure", or(m.pressure, "hPa")),
                    row("", "Battery", or(r.battery, "V")),
                ]))],
                short: "This one sends finished values, where others send only the counts of their sensors. It also has a sensor for the pressure of the air.".into(),
                curious: vec![
                    "On the ground the pressure is about 1000 hPa. At 5.5 km it is half of that, and where the balloon bursts, about a hundredth.".into(),
                    source("windows/src/sonde/imet.rs", "read"),
                ],
            });
        }
        Some(self.story(s, strength, &[("Message", 0, s.soft.len())], pages))
    }
}

/// The fields of an iMet's message.
fn imet_fields(b: &[u8], r: &Option<Report>) -> Vec<Field> {
    let n = b.len();
    let r = r.clone().unwrap_or_default();
    let or = |v: Option<f64>, unit: &str| v.map_or("none".to_string(), |v| format!("{v:.1} {unit}"));
    let place = |v: fn((f64, f64, f64)) -> f64| r.position.map(v);
    let clock = r.clock.map_or("none yet".into(), |t| format!("{} UTC", t.format("%H:%M:%S")));
    let degrees = |v: Option<f64>| v.map_or("none yet".to_string(), |v| format!("{v:.5}°"));
    let what = match b[1] { 1 | 4 => "weather", 2 | 5 => "position", _ => "another instrument" };
    let mut known: Vec<(std::ops::Range<usize>, &'static str, String)> = vec![(0..1, "start", "always 01".into()), (1..2, "kind", what.into())];
    match b[1] {
        1 | 4 => known.extend([
            (2..4, "number of the message", r.number.map_or(String::new(), |n| n.to_string())), (4..7, "pressure", or(r.measured.pressure, "hPa")),
            (7..9, "temperature", or(r.measured.temperature, "°C")), (9..11, "humidity", or(r.measured.humidity, "%")), (11..12, "battery", or(r.battery, "V")),
        ]),
        2 | 5 => known.extend([
            (2..6, "latitude", degrees(place(|p| p.0))), (6..10, "longitude", degrees(place(|p| p.1))), (10..12, "height", or(place(|p| p.2), "m")),
            (12..13, "GPS satellites", r.satellites.map_or(String::new(), |s| s.to_string())),
        ]),
        _ => known.extend([(2..3, "length", format!("{} bytes", b[2])), (3..n - 2, "contents", r.extra.clone().unwrap_or_default())]),
    }
    match b[1] {
        2 => known.push((13..16, "time", clock)),
        5 => known.extend([(13..25, "speed", or(r.speed, "m/s over ground")), (25..28, "time", clock)]),
        _ => {}
    }
    filled(n, known)
}

fn field(bytes: std::ops::Range<usize>, name: &'static str, value: impl Into<String>) -> Field {
    Field { bytes, name, value: value.into(), main: false, hidden: false, private: false }
}

/// The fields of an RS41's frame: every byte is in one of them.
fn rs41_fields(b: &[u8], blocks: &[rs41::Block], r: &Option<Report>) -> Vec<Field> {
    let mut all = vec![
        field(0..8, "start", "always the same"),
        field(8..rs41::LENGTH, "check bytes", "to repair errors"),
        field(rs41::LENGTH..rs41::BLOCKS, "length", if rs41::length(b[rs41::LENGTH]) == rs41::SHORT { "normal" } else { "long, for the data of another instrument" }),
    ];
    let mut at = rs41::BLOCKS;
    for k in blocks {
        let end = (k.at + k.len + 4).min(b.len());
        if k.at < at || end <= k.at {
            continue;
        }
        if k.at > at {
            all.push(field(at..k.at, "unreadable", "too many errors"));
        }
        at = end;
        let r = r.clone().unwrap_or_default();
        let (name, value) = match k.id {
            _ if !k.ok => ("damaged block", "the checksum is wrong, so it isn't used".into()),
            0x79 => ("who", format!("{}, message {}, battery {:.1} V, portion {} of the calibration data", r.serial, r.number.unwrap_or(0), r.battery.unwrap_or(0.0), b[k.at + 2 + 23])),
            0x7A | 0x7F => ("sensors", "what they count".into()),
            0x7B => ("position", r.position.map_or("none yet".into(), |p| format!("{:.5}, {:.5}, {:.0} m; {} satellites", p.0, p.1, p.2, r.satellites.unwrap_or(0)))),
            0x7C => ("time", r.time.map_or("none yet".into(), |t| format!("{} UTC", t.format("%H:%M:%S")))),
            0x82 => ("position and time", r.position.map_or("none yet".into(), |p| format!("{:.5}, {:.5}, {:.0} m", p.0, p.1, p.2))),
            0x7D | 0x83 => ("satellites", "what the GPS receiver hears of each".into()),
            0x7E => ("instrument", r.extra.clone().unwrap_or_default()),
            0x80 => ("encrypted", "only its owner can read it".into()),
            0x76 => ("filling", "only zeros".into()),
            _ => ("other", format!("block {:02X}", k.id)),
        };
        all.push(Field { main: matches!(k.id, 0x7B | 0x82) && k.ok, ..field(k.at..end, name, value) });
    }
    if at < b.len() {
        all.push(field(at..b.len(), "unreadable", "too many errors"));
    }
    all
}

/// How an RS41 measures: each sensor is compared with two parts that are known exactly.
fn sensors(b: &[u8], blocks: &[rs41::Block]) -> Option<Page> {
    let k = blocks.iter().find(|b| b.ok && b.id == 0x7A && b.len >= 27)?;
    let c = k.contents(b);
    let count = |i: usize| u32::from_le_bytes([c[3 * i], c[3 * i + 1], c[3 * i + 2], 0]);
    let mut rows = Vec::new();
    for (i, (name, known)) in [("Temperature", "from a resistor of 750 Ω to one of 1100 Ω"), ("Humidity", "from nothing to a capacitor of 47 pF"), ("Heat of the humidity sensor", "between the same two resistors")].into_iter().enumerate() {
        let [sensor, first, second] = [count(3 * i), count(3 * i + 1), count(3 * i + 2)];
        if second <= first {
            return None;
        }
        let share = (sensor as f64 - first as f64) / (second - first) as f64 * 100.0;
        rows.push(row(format!("{sensor}"), name, format!("{share:.1} % of the way {known} (they count {first} and {second})")));
    }
    Some(Page {
        title: "How it measures",
        part: Some(2),
        pictures: vec![picture("What the balloon counts", Drawn::Rows(rows))],
        short: "The balloon doesn't send a temperature, but bare counts: how fast a circuit oscillates with the sensor in it, and with two known parts in its place. \
                From that the app works out the sensor's resistance, and from the resistance the temperature."
            .into(),
        curious: vec![
            "The oscillator drifts with the cold, by far more than the temperature changes it. But it drifts in the same way for the known parts, so the comparison stays right.".into(),
            "No two sensors are alike. The balloon sends the calibration data of its own in 51 portions, one in each message, so the app shows temperature and humidity only after some time.".into(),
            "The humidity sensor is heated so that no ice grows on it in clouds.".into(),
            source("windows/src/sonde/rs41.rs", "Calibration::temperature"),
        ],
    })
}

/// The fields of an M10's or M20's frame: every byte is in one of them.
fn meteomodem_fields(b: &[u8], r: &Option<Report>) -> Vec<Field> {
    let n = b.len();
    let r = r.clone().unwrap_or_default();
    let p = r.position.unwrap_or_default();
    let speed = r.speed.zip(r.climb).map_or(String::new(), |(v, c)| format!("{v:.1} m/s over ground, {c:+.1} m/s up"));
    let time = r.time.map_or("none yet".into(), |t| format!("{} UTC", t.format("%Y-%m-%d %H:%M:%S")));
    let (lat, lon, alt) = (format!("{:.5}°", p.0), format!("{:.5}°", p.1), format!("{:.0} m", p.2));
    let t = r.measured.temperature.map_or("counts of the sensors".into(), |t| format!("{t:.1} °C"));
    let mut known: Vec<(std::ops::Range<usize>, &'static str, String)> = vec![(0..1, "length", format!("{} more bytes", n - 1)), (1..2, "kind", r.model.clone())];
    match b[1] {
        0x9F => known.extend([
            (4..10, "speed", speed), (0x0A..0x0E, "time", time), (0x0E..0x12, "latitude", lat), (0x12..0x16, "longitude", lon), (0x16..0x1A, "height", alt),
            (0x32..0x38, "humidity", "counts of the sensor".into()), (0x3E..0x41, "temperature", t), (0x5D..0x62, "serial number", r.serial), (0x62..0x63, "number of the message", b.get(0x62).map_or(String::new(), |v| v.to_string())),
        ]),
        0x20 => known.extend([
            (2..4, "humidity", "counts of the sensor".into()), (4..6, "temperature", t), (8..0x0B, "height", alt), (0x0B..0x0F, "speed", speed), (0x0F..0x12, "time", time), (0x12..0x15, "serial number", r.serial), (0x15..0x16, "number of the message", b[0x15].to_string()),
            (0x1C..0x20, "latitude", lat), (0x20..0x24, "longitude", lon),
        ]),
        0xAF => known.extend([(4..8, "latitude", lat), (8..0x0C, "longitude", lon), (0x0C..0x0F, "height", alt), (0x0F..0x15, "speed", speed), (0x15..0x1B, "time", time)]),
        _ => {}
    }
    filled(n, known)
}

/// Fields for `n` bytes, the last two being the checksum: what isn't `known` gets one, too.
fn filled(n: usize, known: Vec<(std::ops::Range<usize>, &'static str, String)>) -> Vec<Field> {
    let mut all = Vec::new();
    let mut at = 0;
    for (bytes, name, value) in known {
        if bytes.start < at || bytes.end > n - 2 {
            continue;
        }
        if bytes.start > at {
            all.push(field(at..bytes.start, "other", "not used by the app"));
        }
        at = bytes.end;
        all.push(Field { main: name == "height", ..field(bytes, name, value) });
    }
    if at < n - 2 {
        all.push(field(at..n - 2, "other", "not used by the app"));
    }
    all.push(field(n - 2..n, "checksum", "correct"));
    all
}

// ---------------------------------------------------------------- examples

/// Receives made-up transmissions, on a little noise, and takes the last one apart.
fn received(seconds: f64, send: impl Fn(&mut [C32], f64)) -> Option<Story> {
    let rate = 192_000u32;
    let mut x = noise::noise((rate as f64 * seconds) as usize, 0.012, &mut noise::Rng(7));
    send(&mut x, rate as f64);
    find(&Frozen::from_samples(&x, rate, 403e6)).pop()
}

pub fn rs41_example() -> Option<Story> {
    let f = example::rs41_frame("T1234567", 1207, &Flight::after(0.0), false);
    received(1.0, |x, rate| example::send(x, rate, 0.2, &example::rs41_symbols(&f), Kind::Rs41, 20_000.0, 0.1))
}

pub fn dfm_example() -> Option<Story> {
    let symbols: Vec<i8> = (0..2).flat_map(|i| example::dfm_symbols(17_031_234, i, &Flight::after(i as f64))).collect();
    received(2.3, |x, rate| example::send(x, rate, 0.0, &symbols, Kind::Dfm, 20_000.0, 0.1))
}

pub fn m10_example() -> Option<Story> {
    let f = example::m10_frame(88, &Flight::after(0.0));
    received(0.8, |x, rate| example::send(x, rate, 0.2, &example::meteomodem_symbols(&f), Kind::Meteomodem, 20_000.0, 0.1))
}

pub fn imet_example() -> Option<Story> {
    let p = example::imet_packets(2155, &Flight::after(0.0));
    // only the position
    received(0.8, |x, rate| example::send_imet(x, rate, 0.1, &p[..18], 20_000.0, 0.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn examples_read_the_same_as_the_mode() {
        for (s, title, pages, words) in [
            (rs41_example(), "RS41 T1234567", 7, ["5500 m", "Here 6 of 6 blocks"]),
            (dfm_example(), "DFM", 6, ["latitude, speed", "54.0000"]),
            (m10_example(), "M10 903-2-14153", 5, ["every bit is right", "2027-01-01 12:00:00"]),
            (imet_example(), "iMet", 5, ["every bit is right", "12:00:00 UTC"]),
        ] {
            let s = s.expect(title);
            s.check();
            assert_eq!((s.name.as_str(), s.pages.len()), (title, pages));
            assert!(s.says.starts_with("5.5") && s.complete && s.strength_db.is_some(), "{} {:?}", s.says, s.strength_db);
            let all = s.texts(false);
            for w in words {
                assert!(all.contains(w), "{w}: {all}");
            }
        }
    }

    /// An iMet's second message has the weather.
    #[test]
    fn imet_weather() {
        let p = example::imet_packets(2155, &Flight::after(0.0));
        let s = received(0.9, |x, rate| example::send_imet(x, rate, 0.1, &p, 20_000.0, 0.1)).unwrap();
        s.check();
        assert_eq!((s.name.as_str(), s.says.as_str(), s.pages.len()), ("iMet-4", "-18.5 °C outside", 5));
        assert!(s.texts(false).contains("500.2 hPa"), "{}", s.texts(false));
    }

    /// The halves beside the moving arrow are the start that the decoder looks for, also where the signal is upside down.
    #[test]
    fn marks_are_the_start() {
        for (s, kind) in [(rs41_example(), Kind::Rs41), (dfm_example(), Kind::Dfm), (m10_example(), Kind::Meteomodem)] {
            let s = s.unwrap();
            let Drawn::Motion(m) = &s.pages[1].pictures[0].what else { panic!() };
            let marks: Vec<i8> = m.curves[0].marks.iter().map(|m| if m.1 == "1" { 1 } else { -1 }).collect();
            assert_eq!(marks, kind.start(), "{kind:?}");
        }
    }

    /// A weak signal: what was repaired is red, and there is still a story.
    #[test]
    fn repaired_bytes_are_shown() {
        let f = example::rs41_frame("T1234567", 1207, &Flight::after(0.0), true);
        let rate = 192_000u32;
        let mut x = noise::noise(rate as usize, 0.06, &mut noise::Rng(3));
        example::send(&mut x, rate as f64, 0.05, &example::rs41_symbols(&f), Kind::Rs41, 0.0, 0.05);
        let s = find(&Frozen::from_samples(&x, rate, 403e6)).pop().unwrap();
        s.check();
        let Drawn::Cells(c) = &s.pages[3].pictures[0].what else { panic!() };
        let red = c.cells.iter().filter(|c| c.1 == BAD).count();
        assert!((1..=24).contains(&red), "{red}");
        assert!(s.pages[3].short.contains("put right"), "{}", s.pages[3].short);
    }
}
