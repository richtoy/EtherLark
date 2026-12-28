//! POCSAG, the older pager system (512, 1200 or 2400 bit/s), today mostly used by radio amateurs
//! (DAPNET, 439.9875 MHz) and by hospitals and companies.
//!
//! ```text
//! ┌────────────────────┬──────┬──────────────────┬──────┬──────────────────┬─ …
//! │ 101010… (≥ 576)    │ sync │ 8 × 2 words      │ sync │ 8 × 2 words      │
//! └────────────────────┴──────┴──────────────────┴──────┴──────────────────┴─ …
//! ```
//!
//! Words have 32 bits. The first bit of a word tells an address (0) from a piece of message (1).
//! A pager's number has 21 bits but only 18 are sent: the last three follow from which of the 8
//! pairs the address is in, so a pager only has to wake up for its own pair. Two more bits choose
//! one of four functions, usually the sound. A message ends at the next address or idle word.
//!
//! Nothing says whether a message holds digits (4 bits each) or text (7 bits each): that is an
//! agreement between sender and pager. [`contents`] tries both and takes the one that makes sense.

use super::bch;
use super::fsk::{RATE, Signal, pattern};
use super::{Kind, Message, System};

const SYNC: u32 = 0x7CD2_15D8;
const IDLE: u32 = 0x7A89_C197;
const BAUDS: [f64; 3] = [512.0, 1200.0, 2400.0];
/// Signal to keep: a batch at the lowest speed and a bit.
pub const HISTORY: usize = (1.3 * RATE) as usize;

/// A transmission being received.
struct Batch {
    /// first bit of the next 16 words
    at: f64,
    baud: f64,
    offset: f32,
    /// negative = the normal polarity (1 = lower frequency)
    deviation: f32,
}

/// A message being put together.
struct Open {
    message: Message,
    function: u8,
    /// 20 bits per word, None = beyond repair
    words: Vec<Option<u32>>,
}

pub struct Decoder {
    sync: Vec<i8>,
    at: f64,
    batch: Option<Batch>,
    open: Option<Open>,
    pub words: u64,
    pub repaired: u64,
    pub lost: u64,
    pub batches: u64,
}

impl Decoder {
    pub fn new() -> Self {
        Self {
            sync: pattern(SYNC as u64, 32),
            at: 0.0,
            batch: None,
            open: None,
            words: 0,
            repaired: 0,
            lost: 0,
            batches: 0,
        }
    }

    pub fn process(&mut self, s: &Signal, out: &mut Vec<Message>) {
        loop {
            if self.batch.is_none() && !self.search(s) {
                return;
            }
            let b = self.batch.as_ref().unwrap();
            let len = RATE / b.baud;
            // the 16 words, the sync word after them and a symbol to spare
            if s.end() < b.at + (16.0 * 32.0 + 34.0) * len {
                return;
            }
            self.read_batch(s, out);
            // does another batch follow?
            let b = self.batch.as_mut().unwrap();
            let next = b.at + 512.0 * len;
            let (t, m) = s.align(next, len, &self.sync);
            if m.quality > 0.6 && m.deviation * b.deviation > 0.0 {
                b.at = t + 32.0 * len;
                b.offset = m.offset;
                b.deviation = m.deviation;
            } else {
                self.at = next;
                self.batch = None;
                self.finish(out);
            }
        }
    }

    fn search(&mut self, s: &Signal) -> bool {
        self.at = self.at.max(s.start());
        let longest = 34.0 * RATE / BAUDS[0];
        while self.at + longest < s.end() {
            for baud in BAUDS {
                let len = RATE / baud;
                let m = s.compare(self.at, len, &self.sync);
                if m.quality < 0.7 || !(1000.0..8000.0).contains(&m.deviation.abs()) {
                    continue;
                }
                let (t, m) = s.align(self.at, len, &self.sync);
                if m.quality > 0.8 {
                    self.batch = Some(Batch { at: t + 32.0 * len, baud, offset: m.offset, deviation: m.deviation });
                    return true;
                }
            }
            self.at += 4.0;
        }
        false
    }

    fn read_batch(&mut self, s: &Signal, out: &mut Vec<Message>) {
        let b = self.batch.as_ref().unwrap();
        let (at, baud, offset, deviation) = (b.at, b.baud, b.offset, b.deviation);
        let len = RATE / baud;
        self.batches += 1;
        for k in 0..16u32 {
            let start = at + (k * 32) as f64 * len;
            let raw = (0..32).fold(0u32, |w, i| {
                let y = s.symbol(start + i as f64 * len, len);
                w << 1 | ((y - offset) * deviation > 0.0) as u32
            });
            self.words += 1;
            let word = bch::repair(raw);
            match word {
                None => {
                    self.lost += 1;
                    let hopeless = self.open.as_mut().is_some_and(|o| {
                        o.words.push(None);
                        o.words.len() > 1 && o.words[o.words.len() - 2].is_none()
                    });
                    if hopeless {
                        self.finish(out);
                    }
                }
                Some((w, n)) => {
                    self.repaired += (n > 0) as u64;
                    if w == IDLE {
                        self.finish(out);
                    } else if w >> 31 == 1 {
                        if let Some(o) = &mut self.open {
                            o.words.push(Some(w >> 11 & 0xF_FFFF));
                        }
                    } else {
                        self.finish(out);
                        self.open = Some(Open {
                            message: Message {
                                system: System::Pocsag,
                                baud: baud as u32,
                                to: vec![(w >> 13) << 3 | (k / 2)],
                                at: start / RATE,
                                ..Default::default()
                            },
                            function: (w >> 11 & 3) as u8,
                            words: Vec::new(),
                        });
                    }
                }
            }
        }
    }

    fn finish(&mut self, out: &mut Vec<Message>) {
        let Some(mut o) = self.open.take() else { return };
        while o.words.last() == Some(&None) {
            o.words.pop();
        }
        let m = &mut o.message;
        m.channel = format!("function {}", (b'A' + o.function) as char);
        m.lost = o.words.iter().filter(|w| w.is_none()).count() as u32;
        (m.kind, m.text) = contents(&o.words, o.function);
        out.push(o.message);
    }
}

/// Digits or text? Decodes both ways and keeps the one that looks like something.
fn contents(words: &[Option<u32>], function: u8) -> (Kind, String) {
    if words.is_empty() {
        return (Kind::Tone, String::new());
    }
    // the bits in the order they were sent, None in lost words
    let bits: Vec<Option<u32>> = words.iter().flat_map(|w| (0..20).rev().map(move |i| w.map(|w| w >> i & 1))).collect();
    // in both, the lowest bit of a character is sent first
    let value = |c: &[Option<u32>]| c.iter().enumerate().try_fold(0, |v, (i, b)| b.map(|b| v | b << i));

    let digits: String = bits.chunks_exact(4).map(|c| value(c).map_or('\u{FFFD}', |v| b"0123456789.U -]["[v as usize] as char)).collect();
    let digits = digits.trim_end().to_string();
    let mut text: String = bits.chunks_exact(7).map(|c| value(c).map_or('\u{FFFD}', |v| v as u8 as char)).collect();
    text.truncate(text.trim_end_matches(['\0', '\x03', '\x04', '\x17']).len());

    let share = |s: &str, f: fn(char) -> bool| s.chars().filter(|&c| f(c)).count() as f32 / s.chars().count().max(1) as f32;
    // real numbers hardly use the special signs; random bits read as digits give 4 in 16
    let odd_digits = share(&digits, |c| matches!(c, '.' | 'U' | ']' | '['));
    let readable = share(&text, |c| matches!(c, ' '..='~' | '\r' | '\n' | '\u{FFFD}'));
    let is_text = match (readable > 0.95, odd_digits < 0.05) {
        (true, false) => true,
        (false, true) => false,
        // both or neither: function A is by custom the one for digits
        _ => function != 0,
    };
    if is_text { (Kind::Text, super::clean(&text)) } else { (Kind::Numeric, digits) }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::pager::fsk::tests::modulate;

    /// Bits of a message, 20 per word: `size` bits per character, lowest first.
    fn pack(chars: impl Iterator<Item = u32>, size: u32, fill: &[u32]) -> Vec<u32> {
        let mut bits: Vec<u32> = chars.flat_map(|c| (0..size).map(move |i| c >> i & 1)).collect();
        while bits.len() % 20 != 0 {
            bits.push(fill[bits.len() % fill.len()]);
        }
        bits.chunks(20).map(|c| c.iter().fold(0, |v, b| v << 1 | b)).collect()
    }
    fn text(s: &str) -> Vec<u32> {
        pack(s.bytes().map(|b| b as u32), 7, &[0])
    }
    fn digits(s: &str) -> Vec<u32> {
        pack(s.bytes().map(|c| b"0123456789.U -][".iter().position(|&x| x == c).unwrap() as u32), 4, &[0, 0, 1, 1])
    }

    /// Frequencies and durations of a transmission of (address, function, message words).
    pub fn transmission(baud: f64, items: &[(u32, u32, Vec<u32>)], invert: bool) -> Vec<(f64, f64)> {
        let mut words: Vec<u32> = Vec::new();
        for (address, function, body) in items {
            while words.len() % 16 / 2 != (address & 7) as usize {
                words.push(IDLE);
            }
            words.push(bch::encode((address >> 3) << 2 | function));
            words.extend(body.iter().map(|b| bch::encode(1 << 20 | b)));
        }
        words.push(IDLE);
        while words.len() % 16 != 0 {
            words.push(IDLE);
        }
        let mut stream = vec![0xAAAA_AAAA; 18];
        for batch in words.chunks(16) {
            stream.push(SYNC);
            stream.extend(batch);
        }
        stream
            .iter()
            .flat_map(|w| (0..32).rev().map(move |i| w >> i & 1 == 1))
            .map(|b| (if b != invert { -4500.0 } else { 4500.0 }, 1.0 / baud))
            .collect()
    }

    pub const TEXT: &str = "Test of the POCSAG decoder: this text runs over several batches, and has 0123456789 in it.";

    pub fn items() -> Vec<(u32, u32, Vec<u32>)> {
        vec![
            (1_234_560, 3, text(TEXT)),
            (200_007, 0, digits("0123-456789 12")),
            (300_004, 1, vec![]),
        ]
    }

    #[test]
    fn every_speed_and_polarity() {
        for (k, baud) in BAUDS.into_iter().enumerate() {
            let mut sym = vec![(0.0, 0.2)];
            sym.extend(transmission(baud, &items(), k == 1));
            sym.push((0.0, 0.3));
            sym.extend(transmission(baud, &items()[1..], k == 1));
            sym.push((0.0, 1.5));
            let iq = modulate(&sym, RATE, 800.0, 18.0, 6);
            let (mut s, mut d, mut out) = (Signal::new(), Decoder::new(), Vec::new());
            for b in iq.chunks(2400) {
                s.push(b, HISTORY);
                d.process(&s, &mut out);
            }
            let got: Vec<_> = out.iter().map(|m| (m.kind, m.to[0], m.text.as_str())).collect();
            let want = [
                (Kind::Text, 1_234_560, TEXT),
                (Kind::Numeric, 200_007, "0123-456789 12"),
                (Kind::Tone, 300_004, ""),
            ];
            assert_eq!(got[..3], want, "{baud}");
            assert_eq!(got[3..], want[1..], "{baud}");
            assert_eq!(d.lost, 0);
        }
    }

    #[test]
    fn digits_or_text() {
        let some = |w: Vec<u32>| w.into_iter().map(Some).collect::<Vec<_>>();
        assert_eq!(contents(&some(text("Hello")), 0), (Kind::Text, "Hello".into()));
        assert_eq!(contents(&some(digits("0612345678")), 3), (Kind::Numeric, "0612345678".into()));
        let mut w = some(text("Some words of text"));
        w[1] = None;
        let (kind, t) = contents(&w, 3);
        assert_eq!(kind, Kind::Text);
        assert!(t.starts_with("So") && t.contains('\u{FFFD}') && t.ends_with("text"), "{t}");
    }
}
