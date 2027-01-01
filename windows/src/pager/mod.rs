//! PAGER mode: FLEX and POCSAG messages.
//!
//! ```text
//! engine thread: IQ ──▶ channel (48 kHz) ──▶ fsk (FM demodulator) ─┬▶ flex   ─┬▶ list of messages
//!                                                                  └▶ pocsag ─┘        │
//!            UI ◀──────────────── PagerStatus when something changed ◀──────────────────┘
//! ```
//!
//! Both decoders listen all the time: a channel can carry either, and each only reacts to its own
//! synchronisation pattern. [`bch`] is the error correction they share.
//!
//! **Privacy.** Pager messages aren't encrypted, and can name places and people. The messages stay
//! in memory: nothing here writes them to a file or to the log, and they are gone when the
//! mode is left. The tests use made-up messages only; keep real ones out of the repository.

pub mod bch;
pub mod example;
pub mod flex;
pub mod fsk;
pub mod pocsag;

use crate::dsp::C32;
use std::collections::VecDeque;

/// Messages kept, newest first.
const KEEP: usize = 500;

/// Well-known channels: name, frequency, what is there.
pub const CHANNELS: [(&str, u64, &str); 2] = [
    ("P2000", 169_650_000, "Dutch emergency services, FLEX 1600 bit/s"),
    ("DAPNET", 439_987_500, "Radio amateurs, POCSAG 1200 bit/s"),
];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum System {
    #[default]
    Flex,
    Pocsag,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Kind {
    #[default]
    Text,
    Numeric,
    /// only a beep
    Tone,
    Binary,
    /// encrypted
    Secure,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Message {
    pub system: System,
    /// bit/s
    pub baud: u32,
    /// FLEX: cycle/frame and phase; POCSAG: function
    pub channel: String,
    /// pager numbers ("capcodes")
    pub to: Vec<u32>,
    /// sent once to a temporary address that these pagers were told to listen to
    pub group: bool,
    pub kind: Kind,
    pub text: String,
    /// words that couldn't be repaired: parts of the text are missing
    pub lost: u32,
    /// seconds of signal
    pub at: f64,
    /// time of day it was received, filled in by [`Receiver`]
    pub clock: String,
}

/// Engine → UI snapshot.
#[derive(Clone, Debug, Default)]
pub struct PagerStatus {
    pub serial: u64,
    pub level_db: f32,
    /// newest first
    pub messages: VecDeque<Message>,
    pub received: u64,
    pub flex: flex::Network,
    /// signal time now and at the end of the last FLEX frame / POCSAG batch
    pub now: f64,
    pub last_signal: Option<f64>,
    pub pocsag_batches: u64,
    pub pocsag_words: u64,
    pub pocsag_repaired: u64,
    pub pocsag_lost: u64,
}

/// The whole decoder. Owned by the engine thread while the mode is on.
pub struct Receiver {
    signal: fsk::Signal,
    flex: flex::Decoder,
    pocsag: pocsag::Decoder,
    status: PagerStatus,
    new: Vec<Message>,
    published: f64,
}

impl Receiver {
    pub fn new() -> Self {
        Self {
            signal: fsk::Signal::new(),
            flex: flex::Decoder::new(),
            pocsag: pocsag::Decoder::new(),
            status: Default::default(),
            new: Vec::new(),
            published: 0.0,
        }
    }

    /// Decodes a block of the channel (at [`fsk::RATE`]). Returns a snapshot when there is news,
    /// and twice a second for the level.
    pub fn process(&mut self, iq: &[C32]) -> Option<PagerStatus> {
        self.signal.push(iq, flex::HISTORY.max(pocsag::HISTORY));
        self.flex.process(&self.signal, &mut self.new);
        self.pocsag.process(&self.signal, &mut self.new);
        let st = &mut self.status;
        st.now = self.signal.end() / fsk::RATE;
        if self.flex.network.frames != st.flex.frames || self.pocsag.batches != st.pocsag_batches {
            st.last_signal = Some(st.now);
        }
        if self.new.is_empty() && st.now - self.published < 0.5 {
            return None;
        }
        self.published = st.now;
        for mut m in self.new.drain(..) {
            m.clock = chrono::Local::now().format("%H:%M:%S").to_string();
            st.received += 1;
            st.messages.push_front(m);
        }
        st.messages.truncate(KEEP);
        st.level_db = self.signal.level_db;
        st.flex = self.flex.network.clone();
        st.pocsag_batches = self.pocsag.batches;
        st.pocsag_words = self.pocsag.words;
        st.pocsag_repaired = self.pocsag.repaired;
        st.pocsag_lost = self.pocsag.lost;
        st.serial += 1;
        Some(st.clone())
    }
}

/// Text for display: line breaks and other control characters become spaces, in single file.
fn clean(s: &str) -> String {
    let spaced: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    spaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::adsb::demod::tests::{Rng, noise};

    /// Writes symbols as the sound of an FM receiver: 22 050 Hz, 16 bit, for multimon-ng.
    pub fn write_sound(path: &str, sym: &[(f64, f64)]) {
        const R: f64 = 22_050.0;
        let (mut raw, mut time, mut n) = (Vec::new(), 0.0, 0.0);
        for &(f, s) in sym {
            time += s;
            while n < time * R {
                raw.extend(((f * 4.0) as i16).to_le_bytes());
                n += 1.0;
            }
        }
        raw.extend(vec![0u8; 44_100]);
        std::fs::write(path, raw).unwrap();
    }

    /// Both systems one after the other on the same channel.
    #[test]
    fn both_systems() {
        let mut sym = vec![(0.0, 0.2)];
        sym.extend(pocsag::tests::transmission(1200.0, &pocsag::tests::items(), false));
        sym.push((0.0, 0.5));
        sym.extend(flex::tests::frame(0, 1, 2, &[flex::tests::filling()], false));
        sym.push((0.0, 0.5));
        let mut r = Receiver::new();
        let mut last = PagerStatus::default();
        for b in example::modulate(&sym, fsk::RATE, 0.0, 20.0, 1).chunks(2400) {
            last = r.process(b).unwrap_or(last);
        }
        assert_eq!((last.received, last.messages.len(), last.flex.frames), (3, 3, 1));
        assert_eq!(last.messages[2].text, pocsag::tests::TEXT);
    }

    /// Twenty seconds of noise must stay silent.
    #[test]
    fn noise_gives_nothing() {
        let mut rng = Rng(11);
        let mut r = Receiver::new();
        let mut last = PagerStatus::default();
        for _ in 0..400 {
            last = r.process(&noise(2400, 0.1, &mut rng)).unwrap_or(last);
        }
        assert_eq!((last.received, last.flex.frames), (0, 0));
    }

    #[test]
    #[ignore]
    fn export_for_multimon() {
        let dir = std::env::var("PAGER_OUT").unwrap();
        for baud in [512.0, 1200.0, 2400.0] {
            let mut sym = vec![(0.0, 0.2)];
            sym.extend(pocsag::tests::transmission(baud, &pocsag::tests::items(), false));
            write_sound(&format!("{dir}/pocsag{baud}.s16"), &sym);
        }
    }

    /// Writes 20 s of invented messages, for screenshots and demonstrations:
    /// `PAGER_DEMO=dir cargo test pager_demo -- --ignored`
    #[test]
    #[ignore]
    fn pager_demo() {
        let dir = std::env::var("PAGER_DEMO").unwrap();
        let mut sym = vec![(0.0, 0.5)];
        for k in 0..6 {
            sym.extend(flex::tests::frame(0, 7, 40 + k as u32, &[flex::tests::demo_frame(k)], false));
        }
        sym.push((0.0, 0.5));
        sym.extend(pocsag::tests::transmission(1200.0, &pocsag::tests::items(), false));
        sym.push((0.0, 2.0));
        let iq = example::modulate(&sym, 1_024_000.0, 200_000.0, 25.0, 1);
        let raw: Vec<u8> = iq.iter().flat_map(|x| [x.re, x.im]).map(|v| (v * 25.0 + 127.5).round().clamp(0.0, 255.0) as u8).collect();
        std::fs::write(format!("{dir}/demo_169450000Hz_1024000sps.cu8"), raw).unwrap();
    }
}
