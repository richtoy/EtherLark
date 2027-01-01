//! Inside pager messages: POCSAG and FLEX (P2000).
//!
//! ```text
//!  POCSAG  | 101010… | sync word | 16 words of 32 bits | sync word | …
//!  FLEX    | start: speed, number of the frame | 11 blocks of 8 words, shuffled |    every 1.875 s
//! ```
//!
//! What a message says is shown here only as long as in the mode itself: it stays in memory, and
//! `ui::microscope` forgets it when the mode is left.

use super::fsk::Tones;
use super::*;
use crate::dsp::resampler::Channelizer;
use crate::pager::fsk::{RATE, Signal};
use crate::pager::{Kind, Message as Paged, System, flex, pocsag};

/// The most that a list shows.
const MOST: usize = 500;

/// The channel and what the decoders saw in it.
struct Channel {
    /// after the filter; place 0 is where the decoders count from
    arrow: Vec<C32>,
    noise_db: f32,
    messages: Vec<Paged>,
    words: Vec<pocsag::Seen>,
    frames: Vec<flex::Seen>,
}

pub fn find(f: &Frozen, channel: f64) -> Vec<Story> {
    let rate = f.tuning.rate as f64;
    let offset = channel - f.tuning.center;
    if offset.abs() > rate / 2.0 {
        return Vec::new();
    }
    let mut ch = Channelizer::new(rate, RATE, 10_000.0);
    ch.set_offset(offset);
    let mut bb = Vec::new();
    let step = 1 << 18;
    for from in (0..f.len()).step_by(step as usize) {
        ch.process(&f.samples(from, from + step), &mut bb);
    }
    // the decoders wait until a message is whole, and a bit longer
    bb.extend(vec![C32::default(); RATE as usize / 10]);
    listen(&bb).stories()
}

fn listen(bb: &[C32]) -> Channel {
    let (mut s, mut f, mut p) = (Signal::new(), flex::Decoder::new(), pocsag::Decoder::new());
    (f.trace, p.trace) = (Some(Vec::new()), Some(Vec::new()));
    let mut messages = Vec::new();
    let mut arrow = Vec::with_capacity(bb.len());
    for b in bb.chunks(2400) {
        s.push(b, flex::HISTORY.max(pocsag::HISTORY));
        arrow.extend_from_slice(s.filtered());
        f.process(&s, &mut messages);
        p.process(&s, &mut messages);
    }
    // the quietest pieces of 20 ms are the noise, if the transmitter ever pauses
    let mut quiet: Vec<f32> = arrow.chunks(960).map(power).filter(|p| *p > 1e-12).collect();
    quiet.sort_by(f32::total_cmp);
    let noise_db = db(quiet.get(quiet.len() / 50).copied().unwrap_or(0.0));
    Channel { arrow, noise_db, messages, words: p.trace.unwrap_or_default(), frames: f.trace.unwrap_or_default() }
}

impl Channel {
    fn stories(&self) -> Vec<Story> {
        let mut all: Vec<Story> = (self.messages.iter().take(MOST))
            .filter_map(|m| match m.system {
                System::Pocsag => self.pocsag(m),
                System::Flex => self.flex(m),
            })
            .collect();
        all.sort_by(|a, b| a.at.total_cmp(&b.at));
        all
    }

    /// From `a` to `b` samples, as far as they exist, and where that begins.
    fn piece(&self, a: f64, b: f64) -> (&[C32], f64) {
        let from = (a.max(0.0) as usize).min(self.arrow.len());
        (&self.arrow[from..(b.max(0.0) as usize).clamp(from, self.arrow.len())], from as f64)
    }

    fn arrives(&self, from: f64, to: f64) -> (Page, f32) {
        let (x, _) = self.piece(from - 0.03 * RATE, to + 0.03 * RATE);
        let (body, _) = self.piece(from, to);
        let signal_db = db(power(body));
        let a = Arrival { signal_db, noise_db: self.noise_db, threshold_db: None };
        let mut p = arrival(x, Unit::ms(RATE), "pager transmission", ((to - from) / RATE * 1e3) as f32, &a)
            .source("windows/src/pager/fsk.rs", "Signal::power");
        if signal_db - self.noise_db < 6.0 {
            // a transmitter that never pauses
            p.short = "This transmitter sends all the time, so there is no pause to compare with. The app looks for the \
                       beginning of a message in the signal itself."
                .into();
            p.curious.remove(0);
        }
        (p, signal_db - self.noise_db)
    }

    fn pocsag(&self, m: &Paged) -> Option<Story> {
        let first = self.words.iter().position(|w| (w.at / RATE - m.at).abs() < 1e-6)?;
        let is_body = |w: &pocsag::Seen| w.word.is_none_or(|(w, _)| w >> 31 == 1);
        let body = self.words[first + 1..].iter().take_while(|w| is_body(w) && (w.at - self.words[first].at) / RATE < 30.0).count();
        let words = &self.words[first..=first + body];
        let len = words[0].len;
        // the sync word before the batch that it begins in
        let sync = words[0].at - (words[0].place as f64 * 32.0 + 32.0) * len;
        let end = words.last()?.at + 32.0 * len;
        let ms = |t: f64| ((t - sync) / RATE * 1e3) as f32;
        let from = sync - 40.0 * len;
        let (x, x0) = self.piece(from, end + 8.0 * len);
        let mut parts = vec![("101010…", ms(x0), 0.0), ("Sync word", 0.0, ms(sync + 32.0 * len))];
        if words[0].place > 0 {
            parts.push(("For others", ms(sync + 32.0 * len), ms(words[0].at)));
        }
        let address = parts.len();
        parts.push(("Pager's number", ms(words[0].at), ms(words[0].at + 32.0 * len)));
        if body > 0 {
            parts.push(("Message", ms(words[0].at + 32.0 * len), ms(end)));
        }
        let w = &words[0];
        // the sync word's bits, read again in their places
        let value = |at: f64| if pocsag::SYNC >> (31 - ((at - sync) / len) as u32).min(31) & 1 == 1 { "1" } else { "0" };
        let symbols = (0..32).map(|k| sync + (k as f64 + 0.5) * len).map(|at| (at - x0, value(at).to_string())).collect();
        let (near, _) = self.piece(from, sync + 34.0 * len);
        let tones = Tones { arrow: near, rate: RATE, baud: RATE / len, middle: w.offset, deviation: w.deviation, symbols };
        let (came, strength) = self.arrives(sync - 600.0 * len, end);
        let shown = &words[..words.len().min(16)];
        let cells = shown.iter().flat_map(|w| {
            let wrong = w.word.map_or(0, |(good, _)| good ^ w.raw);
            (0..32).rev().map(move |i| {
                let color = match (wrong >> i & 1, i) {
                    (1, _) => BAD,
                    (_, 31) => SECOND,
                    (_, 11..) => POINT,
                    _ => TEXT,
                };
                ((w.raw >> i & 1).to_string(), color)
            })
        });
        let repaired: u32 = words.iter().filter_map(|w| w.word).map(|w| w.1).sum();
        let mut pages = vec![
            came,
            tones.page(Some(1), vec![
                "The lower frequency means 1, the higher one 0.".into(),
                "The transmission starts with a long 101010…, so that a sleeping pager can wake up and find the rhythm.".into(),
            ])
            .source("windows/src/pager/fsk.rs", "Signal::symbol"),
            Page {
                title: "Words that repair themselves",
                part: Some(address),
                pictures: vec![picture("32 bits a word", Drawn::Cells(Cells { cells: cells.collect(), per_row: 32 }))],
                short: format!(
                    "The sync word shows where the words begin. Each word has 21 bits of information and 11 bits to check them. {}",
                    match repaired {
                        0 => "Here everything arrived correctly.".to_string(),
                        1 => "One bit was wrong (red). The app could work out which one and turned it round.".into(),
                        n => format!("{n} bits were wrong (red). The app could work out which ones and turned them round."),
                    }
                ),
                curious: vec![
                    "Yellow: 0 for a pager's number, 1 for a piece of the message. Blue: the information. Grey: the check bits.".into(),
                    "The code is called BCH(31,21). It repairs two wrong bits in a word and notices three.".into(),
                    "A pager wakes up only for its own of the 8 pairs of words. The last three bits of its number aren't sent, as they follow from the pair.".into(),
                    source("windows/src/pager/bch.rs", "repair"),
                ],
            },
        ];
        let last = parts.len() - 1;
        pages.push(message(m, Some(last), match m.kind {
            Kind::Numeric => "4 bits make a digit, with the smallest bit first.",
            Kind::Tone => "Without a message the pager only beeps. Which of four beeps, two bits beside the number say.",
            _ => "7 bits make a letter, with the smallest bit first.",
        }));
        Some(self.story(m, sync, strength, Strip::new(x, ms(x0), (RATE / 1e3) as f32, "ms", &parts), pages))
    }

    fn flex(&self, m: &Paged) -> Option<Story> {
        let f = self.frames.iter().find(|f| (f.end / RATE - m.at).abs() < 1e-6)?;
        let phase = m.channel.bytes().last()?.checked_sub(b'A')?;
        let (_, raw, words) = f.phases.iter().find(|p| p.0 == phase)?;
        let start = f.start();
        let sync = RATE / 1600.0;
        let ms = |t: f64| ((t - start) / RATE * 1e3) as f32;
        let (x, x0) = self.piece(start - 40.0 * sync, f.end + 200.0);
        let parts = [
            ("0101…", ms(x0), 0.0),
            ("Start", 0.0, ms(start + 80.0 * sync)),
            ("Number", ms(start + 80.0 * sync), ms(start + 112.0 * sync)),
            ("Sync", ms(start + 112.0 * sync), ms(f.data)),
            ("11 blocks", ms(f.data), ms(f.end)),
        ];
        // the first half of the blocks' first 64 symbols
        let (near, near0) = self.piece(f.data - 8.0 * f.len, f.data + 66.0 * f.len);
        let two = f.levels == 2;
        let mut tones =
            Tones { arrow: near, rate: RATE, baud: RATE / f.len, middle: f.fit.offset, deviation: f.fit.deviation, symbols: Vec::new() };
        let speed = tones.frequency();
        let read = |k: usize| {
            let at = f.data + (k as f64 + 0.5) * f.len - near0;
            let hz = speed.get(at as usize).map_or(0.0, |v| v * 1e3);
            let y = (hz - f.fit.offset) / f.fit.deviation;
            let text = match (two, y > 0.0, y.abs() < 2.0 / 3.0) {
                (true, high, _) => if high { "1" } else { "0" },
                (_, true, false) => "10",
                (_, true, true) => "11",
                (_, false, true) => "01",
                (_, false, false) => "00",
            };
            (at, text.to_string())
        };
        tones.symbols = (0..64).map(read).collect();
        let (came, strength) = self.arrives(start - 32.0 * sync, f.end);
        // one block as it was sent: a column for each of its 8 words
        let block = (0..11).find(|b| (0..8).any(|i| wrong(raw[b * 8 + i], words[b * 8 + i]) != 0)).unwrap_or(0);
        let sent = (0..256).map(|k| {
            let w = block * 8 + k % 8;
            let bit = (k / 8) as u32;
            let bad = wrong(raw[w], words[w]) >> bit & 1 == 1;
            ((raw[w] >> bit & 1).to_string(), if bad { BAD } else { part_color(k % 8) })
        });
        let repaired: u32 = raw.iter().zip(words).map(|(r, w)| wrong(*r, *w).count_ones()).sum();
        let lost = words.iter().filter(|w| w.is_none()).count();
        let info = words[0].unwrap_or(0);
        let (first, vectors) = ((info >> 8 & 3) as usize + 1, (info >> 10 & 0x3F) as usize);
        let own = words[first..vectors.clamp(first, 88)].iter().filter(|w| w.is_some_and(|w| m.to.contains(&w.wrapping_sub(0x8000)))).count();
        let role = |i: usize| match i {
            i if i < first => (SECOND, "info"),
            i if i < vectors => (POINT, "number"),
            i if i < 2 * vectors - first => (part_color(2), "where"),
            _ => (GOOD, "text"),
        };
        // the filling words at the end say nothing
        let used = 88 - words.iter().rev().take_while(|w| matches!(w, Some(0 | 0x1F_FFFF))).count();
        let table = (0..used.max(1)).map(|i| {
            let (color, name) = role(i);
            (if words[i].is_some() { name.into() } else { "lost".to_string() }, if words[i].is_some() { color } else { BAD })
        });
        let pages = vec![
            came,
            tones.page(Some(4), vec![
                format!("This frame has {} bits a second. The first part of it is always sent at 1600, so that every pager can read it.", m.baud),
                "The first part also says which speed the rest has, and which of the 128 frames of a cycle it is. A pager wakes up only for its own.".into(),
            ])
            .source("windows/src/pager/fsk.rs", "Signal::symbol"),
            Page {
                title: "Shuffled bits",
                part: Some(4),
                pictures: vec![picture(
                    format!("Block {} of 11, in the order it was sent; each colour is a word", block + 1),
                    Drawn::Cells(Cells { cells: sent.collect(), per_row: 32 }),
                )],
                short: format!(
                    "Eight words are sent at once: first the first bit of each, then the second bit of each, and so on. A \
                     short disturbance then costs every word only one bit, and that can be repaired. {}",
                    match (repaired, lost) {
                        (0, 0) => "Here everything arrived correctly.".to_string(),
                        (n, 0) => format!("In this frame {n} bits were wrong, and all were repaired."),
                        (n, l) => format!("In this frame {n} bits were repaired, but {l} words were lost."),
                    }
                ),
                curious: vec![
                    "The words are the same as in POCSAG: 21 bits of information, 10 check bits (BCH) and a parity bit.".into(),
                    "Repaired bits are red.".into(),
                    match f.phases.len() {
                        1 => "The frame carries one stream of data.".into(),
                        n => format!("The frame carries {n} streams of data that take turns. This message is in stream {}.", (b'A' + phase) as char),
                    },
                    source("windows/src/pager/flex.rs", "Decoder::frame"),
                ],
            },
            Page {
                title: "Who, where, what",
                part: Some(4),
                pictures: vec![picture("The words of this frame, put in order", Drawn::Cells(Cells { cells: table.collect(), per_row: 11 }))],
                short: if m.group {
                    format!(
                        "First come the numbers of the pagers, then for each of them where in the frame its message is. This \
                         message is for {} at once: each was told to listen to a common number, so the text is sent only once.",
                        if m.to.len() == 1 { "one pager".into() } else { format!("{} pagers", m.to.len()) }
                    )
                } else {
                    "First come the numbers of the pagers, then for each of them where in the frame its message is. A pager that \
                     doesn't find its number can go back to sleep at once."
                        .into()
                },
                curious: vec![
                    format!("This is frame {} of 128 in cycle {} of 15. Of its 88 words {used} are in use. It lasts 1.875 s.", f.frame, f.cycle),
                    format!("{} numbers in this frame belong to this message.", if m.group { m.to.len() } else { own.max(1) }),
                    source("windows/src/pager/flex.rs", "Decoder::phase"),
                ],
            },
            message(m, Some(4), match m.kind {
                Kind::Numeric => "4 bits make a digit.",
                Kind::Secure => "This message is encrypted.",
                _ => "7 bits make a letter, three letters fit into a word.",
            }),
        ];
        Some(self.story(m, start, strength, Strip::new(x, ms(x0), (RATE / 1e3) as f32, "ms", &parts), pages))
    }

    fn story(&self, m: &Paged, start: f64, strength: f32, strip: Strip, pages: Vec<Page>) -> Story {
        Story {
            name: format!("{} for {}", if m.system == System::Flex { "FLEX" } else { "POCSAG" }, numbers(m)),
            says: match m.kind {
                Kind::Tone if m.text.is_empty() => "a beep".into(),
                Kind::Binary => "data".into(),
                Kind::Secure => "encrypted".into(),
                _ => secret(&m.text),
            },
            at: start / RATE,
            strength_db: (strength > 3.0).then_some(strength),
            complete: m.lost == 0,
            strip,
            pages,
        }
    }
}

/// The bits that the repair turned round.
fn wrong(raw: u32, word: Option<u32>) -> u32 {
    // (the information is in the lowest 21 bits; a wrong check bit doesn't matter)
    word.map_or(0, |w| (raw ^ w) & 0x1F_FFFF)
}

fn numbers(m: &Paged) -> String {
    match &m.to[..] {
        [] => "nobody".into(),
        [one] => format!("pager {}", secret(one)),
        many => format!("{} pagers", many.len()),
    }
}

fn message(m: &Paged, part: Option<usize>, letters: &str) -> Page {
    let (code, name) = match m.system {
        System::Flex => ("windows/src/pager/flex.rs", "Decoder::text"),
        System::Pocsag => ("windows/src/pager/pocsag.rs", "contents"),
    };
    let to: Vec<String> = m.to.iter().take(20).map(secret).collect();
    let mut rows = vec![
        row("", "To", to.join(", ")),
        row("", "Kind", match m.kind {
            Kind::Text => "text",
            Kind::Numeric => "digits",
            Kind::Tone => "a beep only",
            Kind::Binary => "data",
            Kind::Secure => "encrypted",
        }),
        row("", "Sent as", format!("{}, {} bits a second, {}", if m.system == System::Flex { "FLEX" } else { "POCSAG" }, m.baud, m.channel)),
    ];
    if !m.text.is_empty() {
        rows.push(row("", "Message", secret(&m.text)));
    }
    if m.lost > 0 {
        rows.push(row("", "Lost", format!("{} words could not be repaired; � marks the letters in them", m.lost)));
    }
    Page {
        title: "Read the message",
        part,
        pictures: vec![picture("", Drawn::Rows(rows))],
        short: format!("Now the information is put together. {letters}"),
        curious: vec![
            "Pager messages are usually not encrypted. The app keeps them in memory only and forgets them when you leave the PAGER mode.".into(),
            "Pagers only listen and never answer, so nobody can tell where they are. That, and the strong transmitters, is why they are still used.".into(),
            source(code, name),
        ],
    }
}

// ---------------------------------------------------------------- examples

fn example(symbols: &[(f64, f64)]) -> Option<Story> {
    let mut all = vec![(0.0, 0.0)];
    all.extend_from_slice(symbols);
    let mut x = crate::pager::example::modulate(&all, RATE, 600.0, 22.0, 3);
    // before and after it the transmitter is off
    let quiet = |seed| crate::explain::noise::noise(RATE as usize / 5, 0.1, &mut noise::Rng(seed));
    let mut y = quiet(5);
    y.append(&mut x);
    y.extend(quiet(6));
    y.extend(vec![C32::default(); RATE as usize / 10]);
    listen(&y).stories().into_iter().next()
}

pub fn pocsag_example() -> Option<Story> {
    let text = crate::pager::example::text("Coffee is ready. Please bring a cup.");
    example(&crate::pager::example::transmission(1200.0, &[(1_000_002, 3, text)], false))
}

pub fn flex_example() -> Option<Story> {
    use crate::pager::example::{frame, layout, text_words};
    let to = |n: u32| (vec![n + 0x8000], 1, 3 << 17, vec![]);
    let words = layout(&[
        to(100_002),
        to(100_003),
        (vec![0x1F_7803], 5, 0, text_words("TEST 1 Practice, nothing is on fire. Example Street 1, Nowhere", 3, false, 2)),
    ]);
    example(&frame(0, 3, 77, &[words], false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pager::example::{digits, frame, layout, modulate, text, text_words, transmission};

    #[test]
    fn examples_read_the_same_as_the_mode() {
        let s = pocsag_example().unwrap();
        s.check();
        let all = s.texts(false);
        assert_eq!(reveal(&s.name, false), "POCSAG for pager 1000002");
        assert_eq!(reveal(&s.says, false), "Coffee is ready. Please bring a cup.");
        // the motion's marks are the sync word
        assert!(all.contains("0 1 1 1 1 1 0 0 1 1 0 1"), "{all}");
        assert!(!s.texts(true).contains("Coffee") && !s.texts(true).contains("1000002"));

        let s = flex_example().unwrap();
        s.check();
        assert_eq!(s.pages.len(), 5);
        let all = s.texts(false);
        // the marks beside the arrow are the first bits as they were sent: "Shuffled bits" shows the same
        let s2 = s.clone();
        let (Drawn::Motion(m), Drawn::Cells(c)) = (&s2.pages[1].pictures[0].what, &s2.pages[2].pictures[0].what) else { panic!() };
        let marks: Vec<&str> = m.curves[0].marks.iter().map(|m| m.1.as_str()).collect();
        assert_eq!(marks[..64], c.cells[..64].iter().map(|c| c.0.as_str()).collect::<Vec<_>>()[..]);
        assert!(all.contains("Practice") && all.contains("100002, 100003") && all.contains("one stream"), "{all}");
        assert!(!s.texts(true).contains("Practice"));
    }

    /// Everything the decoder puts out becomes a story, at every speed; and the words of a message that
    /// is spread over two batches are found.
    #[test]
    fn every_message_has_a_story() {
        for speed in 0..4 {
            let phase = |n: u32| layout(&[(vec![700_000 + n + 0x8000], 5, 0, text_words(&format!("Phase {n}"), 3, false, n))]);
            let n = [1, 2, 2, 4][speed];
            let mut sym = vec![(0.0, 0.3)];
            sym.extend(frame(speed, 3, 77, &(0..n).map(phase).collect::<Vec<_>>(), speed == 1));
            sym.push((0.0, 0.2));
            let c = listen(&modulate(&sym, RATE, -500.0, 25.0, 3));
            let all = c.stories();
            all.iter().for_each(Story::check);
            assert_eq!((all.len(), c.messages.len()), (n as usize, n as usize), "speed {speed}");
        }
        let long = "word ".repeat(40);
        let mut sym = vec![(0.0, 0.2)];
        sym.extend(transmission(2400.0, &[(200_006, 3, text(&long)), (200_007, 0, digits("0123")), (300_004, 1, vec![])], true));
        sym.push((0.0, 0.5));
        let all = listen(&modulate(&sym, RATE, 0.0, 20.0, 6)).stories();
        all.iter().for_each(Story::check);
        let says: Vec<String> = all.iter().map(|s| reveal(&s.says, false)).collect();
        assert_eq!(says, [long.trim(), "0123", "a beep"]);
    }
}
