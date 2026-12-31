//! Remote controls (ISM mode): what the remote controls and simple sensors around 433.92 MHz (and 315, 390,
//! 868 MHz) send, and one kind of lamp remote at 2.4 GHz ([`lamp`]). Receive only.
//!
//! ```text
//! engine thread: IQ ──▶ signal (find signals, cut them into pulses) ──▶ protocols + special ──▶ best ──▶ list
//!            UI ◀──────────────── RemoteStatus when something changed ◀────────────────────────────────┘
//! ```
//!
//! Four times a second the last 0.7 s are looked at as a whole. Rounds overlap, so that a message is
//! complete in at least one of them; its start time tells whether it was already counted.
//!
//! **Which remote is it?** These codes are short and have few checks: the same pulses often fit
//! three or four formats. All are tried, and the one whose times fit best is shown, with the
//! others behind it.
//!
//! **Privacy and security.** The codes open doors, and may be the neighbour's. They stay in memory:
//! nothing here writes them to a file or to the log. Encrypted parts are not decrypted. Tests
//! use invented codes only; keep real ones out of the repository.

pub mod lamp;
pub mod protocols;
pub mod pulse;
pub mod signal;
pub mod special;

use crate::dsp::C32;
use crate::dsp::resampler::Channelizer;
use pulse::Pulse;
use special::Hit;
use std::collections::VecDeque;

/// Presses kept, newest first.
const KEEP: usize = 300;
/// Seconds looked at in one round, and between rounds.
const WINDOW: f64 = 0.7;
const STEP: f64 = 0.25;
/// The band that is watched: this far to either side, Hz.
pub const REACH: f64 = 1_000_000.0;
/// Faster sources are brought down to this rate first.
const BAND_RATE: f64 = 2_400_000.0;
/// The same code after a longer pause is a new press, seconds.
const PAUSE: f64 = 0.7;
/// Codes with this many bits can be believed after one frame, shorter ones need two.
const LONG_CODE: usize = 36;

/// Usual frequencies: name, frequency, what is there.
pub const CHANNELS: [(&str, u64, &str); 5] = [
    ("433", 433_920_000, "most remotes in Europe: gates, sockets, blinds, doorbells"),
    ("868", 868_350_000, "newer gates and garage doors in Europe"),
    ("315", 315_000_000, "remotes in America and Japan"),
    ("390", 390_000_000, "garage doors in America"),
    ("2450", lamp::FREQ, "lamps of Lalumi / Brilliant (LD201594); needs a HackRF"),
];

/// One press of a button.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Message {
    pub name: &'static str,
    pub used: &'static str,
    pub rolling: bool,
    pub code: u128,
    pub bits: usize,
    pub info: protocols::Info,
    /// other formats that fit as well
    pub also: Vec<&'static str>,
    pub freq_hz: f64,
    pub level_db: f32,
    pub fsk: bool,
    /// shortest pulse, µs
    pub short_us: f32,
    /// how often the code was sent in this press
    pub frames: u32,
    /// seconds of signal
    pub at: f64,
    pub last: f64,
    /// time of day it was received
    pub clock: String,
}

impl Message {
    pub fn known(&self) -> bool {
        self.bits > 0
    }
    pub fn code_text(&self) -> String {
        format!("{:0w$X}", self.code, w = self.bits.div_ceil(4))
    }
}

/// Engine → UI snapshot.
#[derive(Clone, Debug, Default)]
pub struct RemoteStatus {
    pub serial: u64,
    /// newest first
    pub messages: VecDeque<Message>,
    pub received: u64,
    pub now: f64,
    /// signals in the last round, Hz and dBFS
    pub signals: Vec<(f64, f32)>,
}

/// A code that is being repeated, or was a moment ago.
struct Running {
    key: u128,
    message: Message,
    starts: Vec<f64>,
    /// place in the list, counted from the first message ever
    listed: Option<u64>,
}

/// The whole decoder. Owned by the engine thread while the mode is on.
#[derive(Default)]
pub struct Receiver {
    rate: f64,
    front: Option<Channelizer>,
    band: Vec<C32>,
    /// samples before `band[0]`
    before: u64,
    new: usize,
    freq: f64,
    running: Vec<Running>,
    status: RemoteStatus,
    published: f64,
}

/// All codes in a pulse train.
pub fn decode(p: &[Pulse]) -> Vec<Hit> {
    let mut out = Vec::new();
    for proto in protocols::PROTOCOLS {
        let mut i = 0;
        while i < p.len() {
            // What follows a code of 64 bits is status: repeat, battery, a stop pulse.
            let read = proto.pwm.read(p, i).map(|f| {
                let status = if proto.pwm.bits[0] == 64 { f.bits - 64 } else { 0 };
                pulse::Frame { data: f.data >> status, bits: f.bits - status, ..f }
            });
            if let Some(f) = read
                && let Some(info) = (proto.read)(f.data, f.bits)
            {
                let short = proto.pwm.zero.0.min(proto.pwm.zero.1).min(proto.pwm.one.0);
                out.push(Hit {
                    name: proto.name,
                    used: proto.used,
                    rolling: proto.rolling,
                    data: f.data,
                    bits: f.bits,
                    info,
                    first: f.first,
                    end: f.end,
                    short_us: short * f.clock,
                    misfit: f.misfit,
                });
                i = f.end.max(i + 1);
            } else {
                i += 1;
            }
        }
    }
    for read in special::ALL {
        read(p, &mut out);
    }
    out
}

/// Where two or more formats claim the same pulses, keeps the best one. Returns it with the names
/// of the others.
pub fn best(mut hits: Vec<Hit>) -> Vec<(Hit, Vec<&'static str>)> {
    // Judge a format by all its frames together: the choice must not change from frame to frame.
    let score: Vec<f32> = hits
        .iter()
        .map(|h| {
            let same: Vec<f32> = hits.iter().filter(|o| o.name == h.name).map(|o| o.misfit).collect();
            same.iter().sum::<f32>() / same.len() as f32 - if h.info.sure { 1.0 } else { 0.0 } - 0.003 * h.bits as f32
        })
        .collect();
    let mut order: Vec<usize> = (0..hits.len()).collect();
    order.sort_by(|&a, &b| score[a].total_cmp(&score[b]));
    let mut out: Vec<(Hit, Vec<&'static str>)> = Vec::new();
    for k in order {
        let h = &mut hits[k];
        // the silence before a frame is also the one after the last
        let (a, b) = (h.first + 1, h.end.saturating_sub(1));
        match out.iter_mut().find(|(o, _)| a < o.end.saturating_sub(1) && o.first + 1 < b) {
            Some((o, also)) => {
                if h.name != o.name && !o.info.sure && !also.contains(&h.name) {
                    also.push(h.name);
                }
            }
            None => out.push((h.clone(), Vec::new())),
        }
    }
    out.sort_by_key(|(h, _)| h.first);
    out
}

/// Two kinds of pulse widths, short and long, µs.
fn widths(mut us: Vec<f32>) -> (f32, f32) {
    us.sort_by(f32::total_cmp);
    let Some(cut) = (1..us.len()).max_by(|&a, &b| (us[a] / us[a - 1]).total_cmp(&(us[b] / us[b - 1]))) else { return (0.0, 0.0) };
    let mean = |x: &[f32]| x.iter().sum::<f32>() / x.len() as f32;
    if us[cut] < 1.3 * us[cut - 1] { (mean(&us), mean(&us)) } else { (mean(&us[..cut]), mean(&us[cut..])) }
}

/// Parts of the train that look like data: many pulses, few different widths.
fn unknown(p: &[Pulse]) -> Vec<(f64, f64, f32, String)> {
    let mut out = Vec::new();
    for part in p.split(|q| !q.on && q.us > 5_000.0) {
        let on: Vec<f32> = part.iter().filter(|q| q.on).map(|q| q.us).collect();
        let off: Vec<f32> = part.iter().filter(|q| !q.on).map(|q| q.us).collect();
        if on.len() < 20 || off.len() < 19 {
            continue;
        }
        let ((a, b), (c, d)) = (widths(on.clone()), widths(off.clone()));
        let steady = |x: &[f32], s: f32, l: f32| x.iter().filter(|x| (*x - s).abs() < 0.3 * s || (*x - l).abs() < 0.3 * l).count() * 10 > x.len() * 8;
        if a < 80.0 || !steady(&on, a, b) || !steady(&off, c, d) {
            continue;
        }
        let end = part.last().map_or(0.0, |q| q.at + q.us as f64 * 1e-6);
        out.push((part[0].at, end, a.min(c), format!("{} pulses, on {a:.0} / {b:.0} µs, off {c:.0} / {d:.0} µs", on.len())));
    }
    out
}

impl Receiver {
    /// Decodes a block of the band. `offset` is where [`Self::freq`] lies in it, Hz.
    pub fn process(&mut self, iq: &[C32], rate: f64, freq: f64, offset: f64) -> Option<RemoteStatus> {
        if self.freq != freq || self.rate == 0.0 {
            // other frequency: old samples have nothing to do with the new ones
            self.freq = freq;
            self.front = Some(Channelizer::new(rate, rate.min(BAND_RATE), REACH));
            self.rate = rate.min(BAND_RATE);
            self.band.clear();
        }
        let front = self.front.as_mut()?;
        front.set_offset(offset);
        let old = self.band.len();
        if freq > 1e9 && !iq.is_empty() {
            // The HackRF's constant offset lies in the middle of this channel, and can be stronger
            // than a remote across the room. The remote itself is on for 4 % of the time.
            let mean = iq.iter().sum::<C32>() / iq.len() as f32;
            let clean: Vec<C32> = iq.iter().map(|x| x - mean).collect();
            front.process(&clean, &mut self.band);
        } else {
            front.process(iq, &mut self.band);
        }
        self.new += self.band.len() - old;
        if (self.new as f64) < STEP * self.rate {
            return None;
        }
        self.new = 0;
        let extra = self.band.len().saturating_sub((WINDOW * self.rate) as usize);
        self.band.drain(..extra);
        self.before += extra as u64;
        let news = self.round();
        let now = self.status.now;
        if !news && now - self.published < 0.5 {
            return None;
        }
        self.published = now;
        self.status.serial += 1;
        Some(self.status.clone())
    }

    fn round(&mut self) -> bool {
        let start = self.before as f64 / self.rate;
        let now = start + self.band.len() as f64 / self.rate;
        self.status.now = now;
        self.status.signals.clear();
        let mut news = false;
        if self.freq > 1e9 {
            // nothing of the rest exists there, and Wi-Fi would keep it busy
            for f in lamp::find(&self.band, self.rate) {
                let at = start + f.at;
                let m = Message {
                    name: lamp::NAME,
                    used: "lamps",
                    code: f.bytes.iter().fold(0, |n, b| n << 8 | *b as u128),
                    bits: 112,
                    info: lamp::info(&f.bytes),
                    freq_hz: lamp::FREQ as f64,
                    level_db: f.level_db,
                    fsk: true,
                    short_us: 1.0,
                    frames: 1,
                    at,
                    last: at,
                    ..Default::default()
                };
                self.status.signals = vec![(m.freq_hz, m.level_db)];
                news |= self.add(m);
            }
            self.running.retain(|r| now - r.message.last < 2.0);
            return news;
        }
        // times at which something was decoded, on any frequency
        let mut busy: Vec<(f64, f64)> = Vec::new();
        let mut strange = Vec::new();
        for offset in signal::find(&self.band, self.rate, REACH.min(self.rate * 0.45)) {
            let s = signal::Signal::new(&self.band, self.rate, offset, start);
            let mut level = -120f32;
            for t in s.trains() {
                for (h, also) in best(decode(&t.pulses)) {
                    let at = t.pulses[(h.first + 1).min(t.pulses.len() - 1)].at;
                    let end = t.pulses[h.end.min(t.pulses.len()) - 1];
                    busy.push((at, end.at + if end.on { end.us as f64 * 1e-6 } else { 0.0 }));
                    let m = Message {
                        name: h.info.name.unwrap_or(h.name),
                        used: h.used,
                        rolling: h.rolling,
                        code: h.data,
                        bits: h.bits,
                        also,
                        freq_hz: self.freq + offset,
                        level_db: s.level_db(at),
                        fsk: t.fsk,
                        short_us: h.short_us,
                        frames: 1,
                        at,
                        last: at,
                        clock: String::new(),
                        info: h.info,
                    };
                    level = level.max(m.level_db);
                    news |= self.add(m);
                }
                if !t.fsk {
                    strange.extend(unknown(&t.pulses).into_iter().map(|u| (offset, s.level_db((u.0 + u.1) / 2.0), u)));
                }
            }
            self.status.signals.push((self.freq + offset, level));
        }
        for (offset, level_db, (at, end, short_us, note)) in strange {
            // complete, and not a part of something known (perhaps on another frequency)
            if end > now - 0.2 || at < start + 0.01 || busy.iter().any(|b| at < b.1 + 0.3 && b.0 < end + 0.3) {
                continue;
            }
            let info = protocols::Info { note, sure: true, ..Default::default() };
            let m = Message { name: "Unknown", info, freq_hz: self.freq + offset, level_db, short_us, frames: 1, at, last: at, ..Default::default() };
            news |= self.add(m);
        }
        self.running.retain(|r| now - r.message.last < 2.0);
        news
    }

    /// Counts a frame. Returns true if the list changed.
    fn add(&mut self, m: Message) -> bool {
        let key = m.info.same.unwrap_or(m.code);
        // Encrypted codes without a serial number can differ from repeat to repeat.
        let vague = m.rolling && m.info.serial.is_none();
        let same = |r: &Running| {
            r.message.name == m.name
                && (r.key == key || vague && m.at - r.message.last < 0.3)
                && (m.known() || (r.message.freq_hz - m.freq_hz).abs() < 30e3)
        };
        if let Some(r) = self.running.iter_mut().find(|r| same(r) && m.at - r.message.last < PAUSE) {
            if r.starts.iter().any(|s| (s - m.at).abs() < 0.003) || m.at < r.starts[0] {
                return false;
            }
            r.starts.push(m.at);
            r.message.last = r.message.last.max(m.at);
            r.message.frames += 1;
            if m.level_db > r.message.level_db {
                (r.message.level_db, r.message.freq_hz) = (m.level_db, m.freq_hz);
            }
        } else {
            self.running.push(Running { key, starts: vec![m.at], message: m, listed: None });
        }
        self.list()
    }

    /// Brings the list up to date with the codes that are believed.
    fn list(&mut self) -> bool {
        let st = &mut self.status;
        let mut news = false;
        for r in &mut self.running {
            let m = &mut r.message;
            if !(m.info.sure || m.bits >= LONG_CODE || m.frames >= 2) {
                continue;
            }
            match r.listed {
                None => {
                    m.clock = chrono::Local::now().format("%H:%M:%S").to_string();
                    r.listed = Some(st.received);
                    st.received += 1;
                    st.messages.push_front(m.clone());
                    news = true;
                }
                Some(n) => {
                    let place = (st.received - 1 - n) as usize;
                    if let Some(old) = st.messages.get_mut(place).filter(|o| o.frames != m.frames) {
                        *old = m.clone();
                        news = true;
                    }
                }
            }
        }
        st.messages.truncate(KEEP);
        news
    }
}

#[cfg(test)]
pub mod tests;
