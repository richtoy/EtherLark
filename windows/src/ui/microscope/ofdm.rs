//! Inside a Wi-Fi packet of the kind that nearly all begin with (OFDM: 802.11a/g and newer).
//!
//! ```text
//!  example (simulated packet) ──┐
//!                               ├─▶ ofdm_explain ─▶ OfdmTrace ─▶ one page per step
//!  a packet of a recording ─────┘  (the decoder of the WIFI mode, keeping its intermediate results)
//!  (`ui::packet_list`)
//! ```
//!
//! Its pages have things to choose from, such as the symbol to look at, so they draw themselves.
//! Of real packets, contents show only where the WIFI mode shows them too: what networks announce
//! and what devices ask for. Data stays hidden (`explain::Field::hidden`).

use super::draw::*;
use super::story::message_picture;
use crate::dsp::C32;
use crate::dsp::wifi::{MacInfo, parse_mac, parse_mac_header};
use crate::explain::{BRIGHT, GOOD, POINT, SECOND, TEXT, mac, power, reveal, rms, source};
use crate::packets::{Entry, Recording, kind_name};
use eframe::egui::{self, Align2, Color32, FontId, Rect, RichText, Sense, Stroke, pos2, vec2};
use rfa_wireless::example::{beacon_psdu, channel, ofdm_packet};
use rfa_wireless::ofdm::{OfdmFrame, OfdmKind, OfdmTrace, ofdm_explain};

/// Samples per microsecond.
const US: f32 = 20.0;
/// Samples kept before a packet; `example::channel` puts as many of silence there.
pub const LEAD: usize = 1000;
/// The burst detector hands the decoder a packet from 2 µs before its start.
const PRE: usize = 40;
/// Longer than any packet can be: its header gives at most 4095 bytes at 6 Mbit/s, 5.5 ms.
const LONGEST: usize = 111_000;
/// Of a long packet, the strip on top shows only the start, in µs.
const STRIP: f32 = 70.0;

/// The parts of a packet: name, colour, start and end in µs from its start (the data's end is
/// that of the packet).
const PARTS: [(&str, Color32, f32, f32); 4] = [
    ("Wake-up", Color32::from_rgb(226, 140, 50), 0.0, 8.0),
    ("Known pattern", Color32::from_rgb(40, 170, 150), 8.0, 16.0),
    ("Header", Color32::from_rgb(170, 110, 230), 16.0, 20.0),
    ("Data", Color32::from_rgb(70, 130, 235), 20.0, f32::INFINITY),
];

/// The pages: title, and which of [`PARTS`] it is about (4 = the whole packet).
/// Of packets newer than 802.11a/g the app reads only the first [`HEADER_STEPS`].
pub const STEPS: [(&str, usize); 8] = [
    ("A packet arrives", 4),
    ("Wake up", 0),
    ("Find the exact start", 1),
    ("Measure the room", 1),
    ("Read the header", 2),
    ("Take the echoes out", 3),
    ("Turn points into bits", 3),
    ("Read the message", 3),
];

const HEADER_STEPS: usize = 5;

const OFDM: &str = "nativewireless/rust/src/ofdm.rs";
const WIFI: &str = "nativewireless/rust/src/wifi.rs";
/// Where the decoder does each of the [`STEPS`]: file and function.
const SOURCES: [(&str, &str); STEPS.len()] = [
    (WIFI, "WifiReceiver::process"),
    (OFDM, "synchronise"),
    (OFDM, "synchronise"),
    (OFDM, "synchronise"),
    (OFDM, "demod_inner"),
    (OFDM, "equalised"),
    (OFDM, "demap"),
    (WIFI, "parse_mac_header"),
];

/// One packet with all that the decoder found out about it.
pub struct Packet {
    pub x: Vec<C32>,
    /// first sample of the packet
    pub start: usize,
    pub frame: OfdmFrame,
    pub trace: OfdmTrace,
    /// None if the packet couldn't be read, or not without errors
    pub mac: Option<MacInfo>,
    /// the noise around it, dBFS
    pub noise_db: f32,
    /// how far above the noise a signal must be to be noticed
    pub threshold_db: f32,
    pub example: bool,
}

impl Packet {
    /// A network's beacon at 24 Mbit/s, with an echo, some noise and a transmitter that is 37 kHz
    /// off. It is noisy enough for a few wrong bits, so the error correction has work to do.
    pub fn example() -> Option<Self> {
        let psdu = beacon_psdu("Kitchen radio", [0x02, 0x5A, 0x10, 0x20, 0x30, 0x40], 36);
        let x = channel(&ofdm_packet(&psdu, 24), 37_000.0, 18.0, 1);
        let noise_db = 10.0 * power(&x[..LEAD - PRE]).log10();
        Self::explain(x, noise_db, 8.0, true)
    }

    /// Reads the packet from the file and decodes it again.
    pub fn from_recording(rec: &Recording, e: &Entry, threshold_db: f32) -> Result<Self, String> {
        let from = e.start.saturating_sub(LEAD as u64);
        // nothing comes before the start of the file
        let mut x = vec![C32::default(); LEAD - (e.start - from) as usize];
        x.extend(rec.samples(from, e.start + LONGEST as u64)?.iter().map(|v| v - e.dc));
        Self::explain(x, e.noise_db, threshold_db, false)
            .ok_or_else(|| "This packet could not be decoded a second time.".into())
    }

    /// `x`: the samples from [`LEAD`] before the packet on.
    pub fn explain(mut x: Vec<C32>, noise_db: f32, threshold_db: f32, example: bool) -> Option<Self> {
        let from = LEAD - PRE;
        let (frame, trace) = ofdm_explain(&x[from..])?;
        let start = from + trace.ltf_at - 192;
        // for the pictures: a little more than the packet, also if the file ends before it does
        x.resize(start + frame.samples() as usize + LEAD, C32::default());
        Some(Self {
            start,
            mac: if frame.fcs_ok {
                parse_mac(&frame.psdu)
            } else if frame.partial {
                parse_mac_header(&frame.psdu)
            } else {
                None
            },
            x,
            frame,
            trace,
            noise_db,
            threshold_db,
            example,
        })
    }

    /// How many of [`STEPS`] there are for it.
    pub fn steps(&self) -> usize {
        if self.frame.payload_read { STEPS.len() } else { HEADER_STEPS }
    }

    pub fn duration_us(&self) -> f32 {
        self.frame.samples() as f32 / US
    }
}

/// What is chosen on the pages.
#[derive(Default)]
pub struct View {
    /// data symbol looked at
    symbol: usize,
    /// carrier looked at on the "bits" page, 0..48
    carrier: usize,
}

/// What a page says below its pictures: in short, and for the curious.
pub type Page = (String, Vec<String>);

impl View {
    /// Draws the pictures of a step and returns its text.
    pub fn page(&mut self, ui: &mut egui::Ui, p: &Packet, step: usize, hide: bool) -> Page {
        let (short, mut curious) = match step {
            0 => arrival(ui, p),
            1 => wake_up(ui, p),
            2 => exact_start(ui, p),
            3 => room(ui, p),
            4 => header(ui, p),
            5 => self.echoes(ui, p),
            6 => self.bits(ui, p, hide),
            _ => message(ui, p, hide),
        };
        let (path, function) = SOURCES[step];
        curious.push(source(path, function));
        (short, curious)
    }

    fn symbol_slider(&mut self, ui: &mut egui::Ui, p: &Packet) {
        let n = p.trace.symbols.len();
        self.symbol = self.symbol.min(n - 1);
        let mut shown = self.symbol + 1;
        ui.add(egui::Slider::new(&mut shown, 1..=n).text(format!("of {n} symbols")));
        self.symbol = shown - 1;
        if p.frame.partial {
            ui.label(RichText::new("Of a packet this long, the app reads only the start.").weak());
        }
    }

    // ---------------------------------------------------------------- pages with a choice

    fn echoes(&mut self, ui: &mut egui::Ui, p: &Packet) -> Page {
        self.symbol_slider(ui, p);
        let s = &p.trace.symbols[self.symbol];
        let size = rms(&s.raw);
        two(
            ui,
            ("As received", &mut |pt, r| {
                let plane = Plane::new(pt, r, 1.5);
                for &v in &s.raw {
                    plane.dot(v / size, POINT);
                }
            }),
            ("Echoes taken out", &mut |pt, r| {
                let plane = Plane::new(pt, r, 1.5);
                mark_targets(&plane, p.trace.bits_per_carrier);
                for &v in &s.points {
                    plane.dot(v, POINT);
                }
            }),
        );
        let places = 1 << p.trace.bits_per_carrier;
        (
            format!(
                "The data comes in symbols of 4 millionths of a second. In each one, 48 carriers \
                 bring one arrow each; the dots are their tips. On the left the room has shifted \
                 them. On the right the app has turned them back, using what it measured in step 4. \
                 Now every dot lies near one of {places} places."
            ),
            vec![
                "An FFT of 64 samples splits a symbol into its carriers. Each is divided by the \
                 channel measured for it."
                    .into(),
                "Four more carriers, the pilots, always send something known. They correct the \
                 small turn that is left from symbol to symbol."
                    .into(),
                "The first 16 of a symbol's 80 samples repeat its end. Echoes shorter than 0.8 µs \
                 fall into this guard interval and do no harm."
                    .into(),
            ],
        )
    }

    fn bits(&mut self, ui: &mut egui::Ui, p: &Packet, hide: bool) -> Page {
        ui.horizontal(|ui| {
            self.symbol_slider(ui, p);
            ui.label(RichText::new("Point at a dot to pick its carrier.").weak());
        });
        let t = &p.trace;
        let points = &t.symbols[self.symbol].points;
        let bpc = t.bits_per_carrier;
        let mut nearest = None;
        let carrier = self.carrier;
        let may_show = self.may_show_bits(p, hide);
        two(
            ui,
            ("Each place stands for its own bits", &mut |pt, r| {
                let plane = Plane::new(pt, r, 1.5);
                // 64 labels would cover each other: there, only that of the chosen dot
                let mut places = targets(bpc);
                if bpc == 6 {
                    places.retain(|&v| bits_of(v, bpc) == bits_of(points[carrier], bpc));
                }
                for &v in &places {
                    pt.text(
                        plane.at(v) + vec2(0.0, -14.0),
                        Align2::CENTER_CENTER,
                        bits_of(v, bpc),
                        FontId::monospace(11.0),
                        TEXT,
                    );
                }
                mark_targets(&plane, bpc);
                for (i, &v) in points.iter().enumerate() {
                    plane.dot(v, if i == carrier { SECOND } else { POINT });
                }
                let v = points[carrier];
                pt.circle_stroke(plane.at(v), 7.0, Stroke::new(1.5, SECOND));
                if let Some(m) = pt.ctx().pointer_hover_pos().filter(|m| r.contains(*m)) {
                    let d = |i: &usize| plane.at(points[*i]).distance_sq(m);
                    nearest = (0..48).min_by(|a, b| d(a).total_cmp(&d(b)));
                }
            }),
            ("The bits of this symbol, in order of carrier", &mut |pt, r| {
                if !may_show {
                    pt.text(
                        r.center(),
                        Align2::CENTER_CENTER,
                        "not shown: this is part of somebody's data",
                        FontId::proportional(14.0),
                        TEXT,
                    );
                    return;
                }
                // 8 rows of 6 carriers
                let cell = vec2(r.width() / 6.0, r.height() / 8.0);
                for (i, &v) in points.iter().enumerate() {
                    let at = r.min + vec2((i % 6) as f32 * cell.x, (i / 6) as f32 * cell.y);
                    let c = Rect::from_min_size(at, cell);
                    if i == carrier {
                        pt.rect_filled(c.shrink(2.0), 3.0, SECOND.gamma_multiply(0.3));
                    }
                    pt.text(
                        c.center(),
                        Align2::CENTER_CENTER,
                        bits_of(v, bpc),
                        FontId::monospace(14.0),
                        if i == carrier { SECOND } else { BRIGHT },
                    );
                }
            }),
        );
        if let Some(i) = nearest {
            self.carrier = i;
        }
        let (n, all) = (t.repaired_bits, t.coded_bits);
        let repaired = match (p.frame.fcs_ok, p.frame.partial, n) {
            (true, _, 0) => format!("Here all {all} were right at once."),
            (true, _, 1) => format!("Here 1 of {all} was wrong, and is now right."),
            (true, _, _) => format!("Here {n} of {all} were wrong, and are now right."),
            (_, true, _) => format!("In the part that was read here, it corrected {n} of {all}."),
            _ => format!(
                "Here it corrected {n} of {all}, but that wasn't enough: the checksum at the end \
                 doesn't fit."
            ),
        };
        let extra = match p.frame.rate_mbps {
            6 | 12 | 24 => "half",
            48 => "a third",
            _ => "a quarter",
        };
        (
            format!(
                "The app takes the nearest place for each dot and writes down its {bpc} bits. Noise \
                 can push a dot into the neighbour's area. So the sender adds extra bits from which \
                 the receiver can work out what must have been sent. {repaired}"
            ),
            vec![
                format!(
                    "{} places = {bpc} bits: {}. Neighbours differ in one bit only (Gray code), so a \
                     small error costs one bit.",
                    1 << bpc,
                    modulation(bpc)
                ),
                "The decoder keeps a dot's distance to the border as a measure of trust, and trusts \
                 weak carriers less."
                    .into(),
                format!(
                    "The Viterbi algorithm (K = 7, 133/171) looks for the most likely message. At \
                     this speed {extra} of all bits sent are extra."
                ),
                "Neighbouring bits travel on carriers far apart (interleaving), so one bad carrier \
                 does not spoil a whole word."
                    .into(),
            ],
        )
    }
}

impl View {
    /// The dots of a data symbol hold the bits it was sent with. Written out, those of somebody's
    /// data would be its contents, so there only symbols that hold nothing but the addresses in front of
    /// it are; and none when names and addresses are to be hidden.
    fn may_show_bits(&self, p: &Packet, hide: bool) -> bool {
        if p.example {
            return true;
        }
        let Some(m) = p.mac.as_ref().filter(|_| !hide) else { return false };
        // data bits per symbol: 4 µs at the packet's speed
        let end = (self.symbol + 1) * 4 * p.frame.rate_mbps as usize;
        mac::announces(m) || m.ftype == 1 || end <= 16 + 8 * mac::header_len(m)
    }
}

// -------------------------------------------------------------------- pages

fn arrival(ui: &mut egui::Ui, p: &Packet) -> Page {
    let from = p.start - 200;
    let db: Vec<f32> = p.x[from..]
        .chunks_exact(20)
        .map(|c| 10.0 * power(c).max(1e-9).log10())
        .collect();
    let noise = p.noise_db;
    let signal = 10.0 * power(&p.x[p.start..p.start + p.frame.samples() as usize]).log10();
    one(ui, "Strength of the signal, one value per microsecond (dB)", &mut |pt, r| {
        let (lo, hi) = (noise - 6.0, signal + 8.0);
        let y = |v: f32| r.bottom() - (v - lo) / (hi - lo) * r.height();
        let on = noise + p.threshold_db;
        let limit = format!("{:.0} dB above the noise", p.threshold_db);
        // "noise" stands well below its line, where the signal doesn't cross it
        for (v, name, col, below) in [
            (noise, "noise", TEXT, 34.0),
            (on, limit.as_str(), SECOND, -2.0),
        ] {
            pt.hline(r.x_range(), y(v), Stroke::new(1.0, col));
            pt.text(
                pos2(r.right() - 4.0, y(v) + below),
                Align2::RIGHT_BOTTOM,
                name,
                FontId::proportional(12.0),
                col,
            );
        }
        line(pt, r, &db, lo, hi, POINT);
    });
    (
        format!(
            "Between packets the antenna hears only noise. Then the signal jumps up for {:.0} \
             millionths of a second. That is one packet. The app cuts it out and looks closer.",
            p.duration_us()
        ),
        vec![
            "The HackRF delivers 20 million samples a second. The app averages their power over \
             1 µs and compares it with the noise."
                .into(),
            format!(
                "This packet is {:.0} dB above the noise. In the WIFI mode the threshold is \
                 adjustable; it is drawn here at {:.0} dB.{}",
                signal - noise,
                p.threshold_db,
                if signal - noise < p.threshold_db {
                    " A packet this weak is found another way: by the shape it starts with (step 2)."
                } else {
                    ""
                }
            ),
        ],
    )
}

fn wake_up(ui: &mut egui::Ui, p: &Packet) -> Page {
    // from 1.6 µs on, when the beginning is over; the same place in eight repeats
    let first = p.start + 32;
    let wave = &p.x[first..first + 80];
    let top = wave.iter().map(|v| v.re.abs().max(v.im.abs())).fold(0.0, f32::max) * 1.15;
    // the strongest sample of a repeat shows the turn best
    let at = (0..16)
        .max_by(|&a, &b| p.x[first + a].norm().total_cmp(&p.x[first + b].norm()))
        .unwrap_or(0);
    let arrows: Vec<C32> = (0..8).map(|k| p.x[first + at + 16 * k]).collect();
    let turn = p.trace.coarse_hz * 0.8e-6 * 360.0;
    two(
        ui,
        ("Five repeats of the same shape (4 µs)", &mut |pt, r| {
            for k in 0..=5 {
                let x = r.left() + r.width() * k as f32 / 5.0;
                pt.vline(x, r.y_range(), Stroke::new(1.0, GRID));
            }
            let re: Vec<f32> = wave.iter().map(|v| v.re).collect();
            let im: Vec<f32> = wave.iter().map(|v| v.im).collect();
            line(pt, r, &re, -top, top, POINT);
            line(pt, r, &im, -top, top, SECOND);
            pt.text(r.left_top() + vec2(4.0, 2.0), Align2::LEFT_TOP, "I", FontId::proportional(13.0), POINT);
            pt.text(r.left_top() + vec2(16.0, 2.0), Align2::LEFT_TOP, "Q", FontId::proportional(13.0), SECOND);
        }),
        ("The same point in eight repeats", &mut |pt, r| {
            let plane = Plane::new(pt, r, 1.25);
            let size = arrows.iter().map(|v| v.norm()).fold(1e-9, f32::max);
            for (k, &v) in arrows.iter().enumerate() {
                let col = POINT.gamma_multiply(0.35 + 0.65 * k as f32 / 7.0);
                let tip = plane.at(v / size);
                pt.arrow(plane.center, tip - plane.center, Stroke::new(2.0, col));
                let out = plane.at(v / size * 1.12);
                pt.text(out, Align2::CENTER_CENTER, format!("{}", k + 1), FontId::proportional(12.0), TEXT);
            }
        }),
    );
    (
        format!(
            "A Wi-Fi packet of this kind starts with ten repeats of one short shape. That regularity says \"this is \
             Wi-Fi\". If sender and receiver were tuned exactly alike, the arrows on the right would \
             lie on top of each other. They turn by about {:.0} degrees each time, so the app knows \
             how far off the tuning is.",
            turn.abs()
        ),
        vec![
            "The short training field: 10 × 0.8 µs, 12 of the 52 carriers.".into(),
            format!(
                "A turn of {turn:.1}° in 0.8 µs is a frequency error of {:+.1} kHz. That is a first \
                 estimate, from 96 samples.",
                p.trace.coarse_hz / 1e3
            ),
            "Standard Wi-Fi equipment may be off by 20 millionths, about 100 kHz at 5 GHz, and the \
             HackRF has an error of its own."
                .into(),
        ],
    )
}

fn exact_start(ui: &mut egui::Ui, p: &Packet) -> Page {
    let t = &p.trace;
    let top = t.match_at.iter().copied().fold(1e-9, f32::max) * 1.15;
    one(ui, "How well the signal matches the known pattern, for every possible start", &mut |pt, r| {
        line(pt, r, &t.match_at, 0.0, top, POINT);
        let n = (t.match_at.len() - 1) as f32;
        for (at, name) in [(t.ltf_at, "first copy"), (t.ltf_at + 64, "second copy")] {
            let i = at - t.match_from;
            let x = r.left() + i as f32 / n * r.width();
            pt.vline(x, r.y_range(), Stroke::new(1.0, SECOND.gamma_multiply(0.6)));
            pt.text(
                pos2(x + 5.0, r.top() + 2.0),
                Align2::LEFT_TOP,
                name,
                FontId::proportional(12.0),
                SECOND,
            );
        }
    });
    (
        "Next comes a pattern that every receiver knows by heart, sent twice. The app slides its own \
         copy along the signal. Where both match, there is a sharp peak. The two peaks tell to the \
         sample where the packet starts."
            .into(),
        vec![
            "The long training field: two symbols of 3.2 µs with all 52 carriers. The match is a \
             cross-correlation over 64 samples; one sample is 0.05 µs."
                .into(),
            format!(
                "The two copies are 3.2 µs apart, four times as far as the repeats before. So the \
                 turn between them gives the frequency error more exactly: {:+.1} kHz instead of \
                 {:+.1} kHz.",
                p.frame.cfo_hz / 1e3,
                t.coarse_hz / 1e3
            ),
            "The smaller peak before them is the guard interval: the second half of the pattern, \
             sent once more in front. Small peaks right after the big ones are echoes."
                .into(),
        ],
    )
}

fn room(ui: &mut egui::Ui, p: &Packet) -> Page {
    let ch = &p.trace.channel;
    let mean = (ch.iter().map(|c| c.1.norm_sqr()).sum::<f32>() / ch.len() as f32).sqrt();
    let gain: Vec<f32> = ch.iter().map(|c| c.1.norm() / mean).collect();
    // relative to the average direction of all carriers
    let all: C32 = ch.iter().map(|c| c.1).sum();
    let turn: Vec<f32> = ch.iter().map(|c| (c.1 * all.conj()).arg().to_degrees()).collect();
    let x_of = |r: Rect, k: i32| r.left() + (k + 27) as f32 / 54.0 * r.width();
    let bars = |pt: &egui::Painter, r: Rect, v: &[f32], lo: f32, hi: f32, zero: f32, col: Color32| {
        let y = |v: f32| r.bottom() - ((v - lo) / (hi - lo)).clamp(0.0, 1.0) * r.height();
        let w = r.width() / 54.0 * 0.7;
        for (&v, c) in v.iter().zip(ch) {
            let x = x_of(r, c.0);
            pt.rect_filled(
                Rect::from_two_pos(pos2(x - w / 2.0, y(zero)), pos2(x + w / 2.0, y(v))),
                0.0,
                col,
            );
        }
        pt.hline(r.x_range(), y(zero), Stroke::new(1.0, TEXT));
    };
    let top = gain.iter().copied().fold(0.0, f32::max) * 1.1;
    let wide = turn.iter().map(|v| v.abs()).fold(10.0, f32::max) * 1.1;
    two(
        ui,
        ("How strongly each carrier arrives", &mut |pt, r| {
            bars(pt, r, &gain, 0.0, top, 0.0, POINT)
        }),
        ("How far each carrier is turned", &mut |pt, r| {
            bars(pt, r, &turn, -wide, wide, 0.0, SECOND);
            for (v, at) in [(wide, Align2::LEFT_TOP), (-wide, Align2::LEFT_BOTTOM)] {
                let y = if v > 0.0 { r.top() } else { r.bottom() };
                pt.text(pos2(r.left() + 4.0, y), at, format!("{v:+.0}°"), FontId::proportional(12.0), TEXT);
            }
        }),
    );
    let (lo, hi) = gain.iter().fold((f32::MAX, 0f32), |a, &g| (a.0.min(g), a.1.max(g)));
    (
        "Wi-Fi uses 52 carriers side by side. Walls and furniture send echoes, which make some \
         carriers stronger and others weaker, and turn them. The app knows how the pattern was sent, \
         so it sees exactly what the room did to each carrier."
            .into(),
        vec![
            "For each carrier: channel = received / known, averaged over the two copies.".into(),
            format!(
                "The strongest carrier arrives {:.1} dB stronger than the weakest.",
                20.0 * (hi / lo.max(1e-6)).log10()
            ),
            format!(
                "The two copies should be the same. Their difference is noise: the signal is {:.0} dB \
                 above it.",
                p.frame.snr_db
            ),
            "The carriers are 312.5 kHz apart. The one in the middle is left empty.".into(),
        ],
    )
}

fn header(ui: &mut egui::Ui, p: &Packet) -> Page {
    let t = &p.trace;
    let bits = &t.header_bits;
    let text = |r: std::ops::Range<usize>| -> String { bits[r].iter().map(|b| b.to_string()).collect() };
    let ones = bits[..17].iter().filter(|&&b| b == 1).count();
    let rows = [
        (text(0..4), "speed", format!("{} Mbit/s", p.frame.rate_mbps)),
        (text(4..5), "reserved", "not used".into()),
        (text(5..17), "length", format!("{} bytes", p.frame.length)),
        (
            text(17..18),
            "check",
            format!("{ones} ones before it, so {}: correct", ones % 2),
        ),
        (text(18..24), "end", "always zeros".into()),
    ];
    two(
        ui,
        ("48 carriers, two places", &mut |pt, r| {
            let plane = Plane::new(pt, r, 1.5);
            mark_targets(&plane, 1);
            for (x, name) in [(-1.0, "0"), (1.0, "1")] {
                pt.text(
                    plane.at(C32::new(x, 0.75)),
                    Align2::CENTER_CENTER,
                    name,
                    FontId::proportional(20.0),
                    BRIGHT,
                );
            }
            for &v in &t.header.points {
                plane.dot(v, POINT);
            }
        }),
        ("The 24 bits they carry", &mut |pt, r| {
            let h = r.height() / rows.len() as f32;
            for (i, (bits, name, value)) in rows.iter().enumerate() {
                let y = r.top() + h * (i as f32 + 0.5);
                pt.text(pos2(r.left() + 8.0, y), Align2::LEFT_CENTER, bits, FontId::monospace(14.0), SECOND);
                pt.text(pos2(r.left() + 124.0, y), Align2::LEFT_CENTER, name, FontId::proportional(13.0), TEXT);
                pt.text(pos2(r.left() + 190.0, y), Align2::LEFT_CENTER, value, FontId::proportional(14.0), BRIGHT);
            }
        }),
    );
    let short = if p.frame.kind == OfdmKind::Legacy {
        let rest = if p.frame.payload_read {
            ""
        } else {
            " The recording ends before the packet does, so the app stops here."
        };
        format!(
            "Before the message, the sender says how it will send it: \"{} bytes, at {} Mbit/s\". This \
             part is sent slowly and in the simplest way, with only two places for the dots, so that \
             every device in reach can read it, also those that the message isn't for.{rest}",
            p.frame.length, p.frame.rate_mbps
        )
    } else {
        format!(
            "This is a packet of a newer kind, {}. It begins like the old ones, so that every device \
             in reach can tell how long the channel will be in use: {:.0} millionths of a second. The \
             speed and length above are chosen to give that time; the real ones come in a second \
             header. The app reads only this first one, so it stops here.",
            kind_name(p.frame.kind),
            p.duration_us()
        )
    };
    (
        short,
        vec![
            "The L-SIG field: one symbol of 4 µs, BPSK, 6 Mbit/s. The 24 bits are sent as 48, half of \
             them for error correction."
                .into(),
            "The length is sent with its smallest bit first.".into(),
            "Newer packets (802.11n, ac and ax) start with the same header, for the older devices. \
             What follows in them is different, and this app doesn't read it."
                .into(),
        ],
    )
}

fn message(ui: &mut egui::Ui, p: &Packet, hide: bool) -> Page {
    let b = &p.frame.psdu;
    let curious = vec![
        "Before sending, the bits are mixed with a fixed pseudo-random sequence (scrambling), \
         which avoids long rows of equal bits. The receiver finds the sequence's start in the \
         first seven bits."
            .into(),
        "The checksum is a CRC-32 over all bytes before it, the same as in ZIP files and \
         Ethernet."
            .into(),
        "Data packets look alike up to here, but their contents are nearly always encrypted.".into(),
    ];
    let Some(mac) = &p.mac else {
        let why = if p.frame.fcs_ok {
            "the checksum fits, but it is of a kind that the app doesn't know"
        } else {
            "the checksum at the end doesn't fit, so at least one bit is still wrong"
        };
        return (
            format!(
                "The bits make {} bytes, but {why}. The app doesn't use such a message, because \
                 there is no telling what in it is true.",
                b.len()
            ),
            curious,
        );
    };
    let fields = mac::fields(b, mac, p.frame.length as usize, p.frame.fcs_ok);
    let title = if p.frame.partial {
        format!("The first {} of {} bytes", b.len(), p.frame.length)
    } else {
        format!("All {} bytes", b.len())
    };
    message_picture(ui, &title, b, &fields, hide);
    let check = if p.frame.fcs_ok {
        "At the end stands a checksum. It fits, so every bit is right."
    } else {
        "A checksum stands at the end, but the app reads only the start of packets this long."
    };
    (format!("The bits make bytes, and the bytes make a message: {} {check}", reveal(&mac::meaning(mac), hide)), curious)
}

/// The packet's envelope with its parts, on top of every page (of a long packet, the start). Returns a part that was clicked.
pub fn packet_strip(ui: &mut egui::Ui, p: &Packet, current: usize) -> Option<usize> {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 96.0), Sense::click());
    let pt = ui.painter_at(rect);
    pt.rect_filled(rect, 3.0, BACK);
    let plot = Rect::from_min_max(rect.min + vec2(0.0, 22.0), rect.max - vec2(0.0, 18.0));
    let before = 3.0;
    let shown = p.duration_us().min(STRIP);
    let cut = shown < p.duration_us();
    let span = shown + 2.0 * before;
    let x_of = |us: f32| rect.left() + (us + before) / span * rect.width();
    let mut clicked = None;
    for (i, &(name, col, a, b)) in PARTS.iter().enumerate() {
        let b = b.min(shown);
        let area = Rect::from_x_y_ranges(x_of(a)..=x_of(b), rect.top()..=plot.bottom());
        let on = current == i || current == 4;
        pt.rect_filled(area, 0.0, col.gamma_multiply(if on { 0.38 } else { 0.12 }));
        pt.text(
            pos2(area.center().x, rect.top() + 11.0),
            Align2::CENTER_CENTER,
            name,
            FontId::proportional(12.5),
            if on { BRIGHT } else { TEXT },
        );
        if resp.clicked() && resp.interact_pointer_pos().is_some_and(|m| area.contains(m)) {
            clicked = Some(i);
        }
        for (us, at) in [(a, Align2::LEFT_BOTTOM), (b, Align2::RIGHT_BOTTOM)] {
            // the starts, and the end of the packet
            if at == Align2::LEFT_BOTTOM || i == 3 {
                pt.text(
                    pos2(x_of(us), rect.bottom() - 1.0),
                    at,
                    if cut && at == Align2::RIGHT_BOTTOM {
                        format!("goes on until {:.0} µs", p.duration_us())
                    } else {
                        format!("{us:.0} µs")
                    },
                    FontId::proportional(11.0),
                    TEXT,
                );
            }
        }
    }
    let first = p.start - (before * US) as usize;
    let size: Vec<f32> = p.x[first..first + (span * US) as usize]
        .chunks_exact(5)
        .map(|c| power(c).sqrt())
        .collect();
    let top = size.iter().copied().fold(1e-9, f32::max) * 1.05;
    line(&pt, plot, &size, 0.0, top, BRIGHT);
    resp.on_hover_text("Click a part to see how it is read");
    clicked
}

// -------------------------------------------------------------------- numbers

fn modulation(bits: usize) -> &'static str {
    match bits {
        1 => "BPSK",
        2 => "QPSK",
        4 => "16-QAM",
        _ => "64-QAM",
    }
}

/// Levels along one axis for `bits` per carrier, lowest first, and what they are multiplied with
/// to give all places together an average power of 1.
fn levels(bits: usize) -> (&'static [f32], f32) {
    match bits {
        1 => (&[-1.0, 1.0], 1.0),
        2 => (&[-1.0, 1.0], 0.5f32.sqrt()),
        4 => (&[-3.0, -1.0, 1.0, 3.0], 0.1f32.sqrt()),
        _ => (&[-7.0, -5.0, -3.0, -1.0, 1.0, 3.0, 5.0, 7.0], (1f32 / 42.0).sqrt()),
    }
}

/// The places a dot can have.
fn targets(bits: usize) -> Vec<C32> {
    let (l, unit) = levels(bits);
    if bits == 1 {
        return l.iter().map(|&i| C32::new(i, 0.0)).collect();
    }
    let all = l.iter().flat_map(|&i| l.iter().map(move |&q| C32::new(i, q) * unit));
    all.collect()
}

/// The bits of the place nearest to `v`: those of I, then those of Q, each in Gray code.
fn bits_of(v: C32, bits: usize) -> String {
    let (l, unit) = levels(bits);
    let axis = |x: f32| {
        let d = |i: &usize| (l[*i] * unit - x).abs();
        let i = (0..l.len()).min_by(|a, b| d(a).total_cmp(&d(b))).unwrap_or(0);
        let width = l.len().ilog2() as usize;
        format!("{:0width$b}", i ^ (i >> 1))
    };
    if bits == 1 { axis(v.re) } else { axis(v.re) + &axis(v.im) }
}


/// Marks where the dots should be.
fn mark_targets(plane: &Plane, bits: usize) {
    for v in targets(bits) {
        plane.pt.circle_stroke(plane.at(v), 4.0, Stroke::new(1.0, GOOD));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packets::tests::{traffic, whole_list, write_recording};
    use crate::settings::SourceConfig;

    #[test]
    fn steps_link_to_their_source() {
        for ((title, _), (path, function)) in STEPS.iter().zip(SOURCES) {
            crate::explain::check_sources(&[source(path, function)], title);
        }
    }

    /// The example is as the texts say: readable, with a few bits to repair.
    #[test]
    fn example_packet() {
        let p = Packet::example().expect("decoded");
        assert!(p.frame.fcs_ok);
        assert_eq!(p.start, LEAD);
        let mac = p.mac.clone().unwrap();
        assert_eq!(mac.ssid.as_deref(), Some("Kitchen radio"));
        assert!((1..20).contains(&p.trace.repaired_bits));
        // all bytes belong to one field each
        let f = mac::fields(&p.frame.psdu, &mac, p.frame.length as usize, true);
        for i in 0..p.frame.psdu.len() {
            assert_eq!(f.iter().filter(|f| f.bytes.contains(&i)).count(), 1, "byte {i}");
        }
    }

    /// Every packet of a recording opens and holds what was sent; opening it again gives the same.
    #[test]
    fn packets_of_a_recording() {
        let path = write_recording("open", &traffic());
        let rec = Recording::open(&path, &SourceConfig::default()).unwrap();
        for e in whole_list(&rec) {
            let p = Packet::from_recording(&rec, &e, 8.0).unwrap();
            let mac = p.mac.clone().unwrap();
            assert_eq!((mac.name, &mac.ssid, p.steps()), (e.name, &e.ssid, 8));
            assert_eq!((p.frame.length as usize, e.fcs_ok.unwrap_or(false)), (e.bytes, p.frame.fcs_ok));
            let again = Packet::from_recording(&rec, &e, 8.0).unwrap();
            assert_eq!((&again.frame, &again.trace, &again.x), (&p.frame, &p.trace, &p.x));
        }
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    /// Data is never shown, and names and addresses can be hidden.
    #[test]
    fn contents_stay_hidden() {
        let path = write_recording("hidden", &traffic());
        let rec = Recording::open(&path, &SourceConfig::default()).unwrap();
        let mut m = View::default();
        for e in whole_list(&rec) {
            let p = Packet::from_recording(&rec, &e, 8.0).unwrap();
            let (mac, b) = (p.mac.clone().unwrap(), &p.frame.psdu);
            for hide in [false, true] {
                let f = mac::fields(b, &mac, p.frame.length as usize, p.frame.fcs_ok);
                let hidden: Vec<bool> = (0..b.len())
                    .map(|i| {
                        let of: Vec<_> = f.iter().filter(|f| f.bytes.contains(&i)).collect();
                        assert_eq!(of.len(), 1, "{}: byte {i}", e.name);
                        of[0].hidden || of[0].private && hide
                    })
                    .collect();
                let contents = if mac.ftype == 2 { 26..b.len() - if p.frame.partial { 0 } else { 4 } } else { 0..0 };
                assert!(hidden[contents.clone()].iter().all(|&h| h));
                if !hide {
                    assert_eq!(hidden.iter().filter(|&&h| h).count(), contents.len(), "{}", e.name);
                    continue;
                }
                assert!(hidden[4..10].iter().all(|&h| h));
                let text: String = f.iter().map(|f| reveal(&f.value, true) + "\n").collect();
                assert!(!(text + &reveal(&mac::meaning(&mac), true)).contains("Test "));
            }
            // written-out bits: only of what may be shown
            m.symbol = p.trace.symbols.len() - 1;
            assert_eq!(m.may_show_bits(&p, false), mac.ftype != 2, "{}", e.name);
        }
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    /// The bits written at the places are those the decoder reads there.
    #[test]
    fn labels_match_the_decoder() {
        assert_eq!(bits_of(C32::new(0.9, 0.1), 1), "1");
        for bits in [2, 4, 6] {
            for v in targets(bits) {
                let mut soft = Vec::new();
                rfa_wireless::ofdm::demap(v, bits, 1.0, &mut soft);
                let hard: String = soft.iter().map(|&s| if s > 0.0 { '1' } else { '0' }).collect();
                assert_eq!(bits_of(v, bits), hard, "{v}");
            }
        }
    }
}
