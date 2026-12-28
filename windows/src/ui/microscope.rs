//! The Microscope: takes one Wi-Fi packet apart, step by step, the way the decoder does it.
//!
//! ```text
//!  example (simulated packet) ─▶ ofdm_explain ─▶ OfdmTrace ─▶ one page per step
//!                                (the decoder of the WIFI mode, keeping its intermediate results)
//! ```
//!
//! Everything on the pages is measured on the samples by the decoder; only the packet itself is
//! made up (`rfa_wireless::example`). Each page has a sentence or two for everybody ("In
//! short") and the numbers behind it ("For the curious"), like docs/how-demodulators-work.md.

use crate::app::RfaApp;
use crate::dsp::C32;
use crate::dsp::wifi::{MacInfo, fmt_mac, parse_mac};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, pos2, vec2};
use rfa_wireless::example::{beacon_psdu, channel, ofdm_packet};
use rfa_wireless::ofdm::{OfdmFrame, OfdmTrace, ofdm_explain};

/// Samples per microsecond.
const US: f32 = 20.0;
/// Samples of silence that `example::channel` puts before the packet.
const LEAD: usize = 1000;
/// The burst detector hands the decoder a packet from 2 µs before its start.
const PRE: usize = 40;

const BACK: Color32 = Color32::from_gray(22);
const GRID: Color32 = Color32::from_gray(48);
const TEXT: Color32 = Color32::from_gray(175);
const BRIGHT: Color32 = Color32::from_gray(235);
const POINT: Color32 = Color32::from_rgb(120, 200, 255);
const SECOND: Color32 = Color32::from_rgb(242, 190, 70);
const GOOD: Color32 = Color32::from_rgb(70, 190, 110);

/// The parts of a packet: name, colour, start and end in µs from its start (the data's end is
/// that of the packet).
const PARTS: [(&str, Color32, f32, f32); 4] = [
    ("Wake-up", Color32::from_rgb(226, 140, 50), 0.0, 8.0),
    ("Known pattern", Color32::from_rgb(40, 170, 150), 8.0, 16.0),
    ("Header", Color32::from_rgb(170, 110, 230), 16.0, 20.0),
    ("Data", Color32::from_rgb(70, 130, 235), 20.0, f32::INFINITY),
];

/// The pages: title, and which of [`PARTS`] it is about (4 = the whole packet).
const STEPS: [(&str, usize); 8] = [
    ("A packet arrives", 4),
    ("Wake up", 0),
    ("Find the exact start", 1),
    ("Measure the room", 1),
    ("Read the header", 2),
    ("Take the echoes out", 3),
    ("Turn points into bits", 3),
    ("Read the message", 3),
];

/// One packet with all that the decoder found out about it.
struct Packet {
    x: Vec<C32>,
    /// first sample of the packet
    start: usize,
    frame: OfdmFrame,
    trace: OfdmTrace,
    mac: MacInfo,
}

impl Packet {
    /// A network's beacon at 24 Mbit/s, with an echo, some noise and a transmitter that is 37 kHz
    /// off. It is noisy enough for a few wrong bits, so the error correction has work to do.
    fn example() -> Option<Self> {
        let psdu = beacon_psdu("Kitchen radio", [0x02, 0x5A, 0x10, 0x20, 0x30, 0x40], 36);
        let x = channel(&ofdm_packet(&psdu, 24), 37_000.0, 18.0, 1);
        let from = LEAD - PRE;
        let (frame, trace) = ofdm_explain(&x[from..])?;
        Some(Self {
            start: from + trace.ltf_at - 192,
            mac: parse_mac(&frame.psdu)?,
            x,
            frame,
            trace,
        })
    }

    fn duration_us(&self) -> f32 {
        self.frame.samples() as f32 / US
    }
}

#[derive(Default)]
pub struct Microscope {
    pub open: bool,
    step: usize,
    /// data symbol looked at
    symbol: usize,
    /// carrier looked at on the "bits" page, 0..48
    carrier: usize,
    /// made when the window is first opened
    packet: Option<Packet>,
}

impl Microscope {
    /// One page on (+1) or back (-1).
    pub fn go(&mut self, by: i32) {
        self.step = (self.step as i32 + by).clamp(0, STEPS.len() as i32 - 1) as usize;
    }
}

impl RfaApp {
    pub fn microscope_window(&mut self, ctx: &egui::Context) {
        let m = &mut self.microscope;
        if !m.open {
            return;
        }
        if m.packet.is_none() {
            m.packet = Packet::example();
        }
        let mut open = true;
        egui::Window::new("🔬 Microscope: one Wi-Fi packet")
            .id(egui::Id::unique("microscope"))
            .open(&mut open)
            .collapsible(false)
            .default_size([900.0, 660.0])
            .min_width(640.0)
            .show(ctx, |ui| match m.packet.take() {
                Some(p) => {
                    // scrolls when the app's window is too small for it
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        // room for the scroll bar
                        ui.set_max_width(ui.available_width() - 12.0);
                        m.pages(ui, &p);
                    });
                    m.packet = Some(p);
                }
                None => {
                    ui.label("The example packet could not be decoded.");
                }
            });
        m.open = open;
    }
}

impl Microscope {
    fn pages(&mut self, ui: &mut egui::Ui, p: &Packet) {
        ui.label(
            RichText::new("A simulated packet with a made-up name, decoded by this app. No radio needed.")
                .weak(),
        );
        if let Some(part) = packet_strip(ui, p, STEPS[self.step].1) {
            // the first page about the part that was clicked
            self.step = STEPS.iter().position(|s| s.1 == part).unwrap_or(0);
        }
        ui.add_space(6.0);
        // always in the same place, so that one can click on without looking for the buttons
        ui.horizontal(|ui| {
            self.navigation(ui);
        });
        ui.label(RichText::new(STEPS[self.step].0).size(20.0).strong());
        let (short, curious) = match self.step {
            0 => arrival(ui, p),
            1 => wake_up(ui, p),
            2 => exact_start(ui, p),
            3 => room(ui, p),
            4 => header(ui, p),
            5 => self.echoes(ui, p),
            6 => self.bits(ui, p),
            _ => message(ui, p),
        };
        ui.add_space(4.0);
        ui.label(RichText::new(short).size(15.0).color(BRIGHT));
        ui.add_space(2.0);
        egui::CollapsingHeader::new("For the curious")
            .id_salt("microscope-curious")
            .show(ui, |ui| {
                for line in curious {
                    ui.label(format!("•  {line}"));
                }
            });
    }

    fn navigation(&mut self, ui: &mut egui::Ui) {
        let button = |t: &str| egui::Button::new(RichText::new(t).size(15.0)).min_size(vec2(96.0, 30.0));
        if ui
            .add_enabled(self.step > 0, button("◀  Back"))
            .on_hover_text("Left arrow key")
            .clicked()
        {
            self.go(-1);
        }
        if ui
            .add_enabled(self.step + 1 < STEPS.len(), button("Next  ▶"))
            .on_hover_text("Right arrow key")
            .clicked()
        {
            self.go(1);
        }
        for (i, (title, _)) in STEPS.iter().enumerate() {
            if ui
                .selectable_label(i == self.step, format!("{}", i + 1))
                .on_hover_text(*title)
                .clicked()
            {
                self.step = i;
            }
        }
        ui.label(RichText::new(format!("step {} of {}", self.step + 1, STEPS.len())).weak());
    }

    fn symbol_slider(&mut self, ui: &mut egui::Ui, p: &Packet) {
        let n = p.trace.symbols.len();
        self.symbol = self.symbol.min(n - 1);
        let mut shown = self.symbol + 1;
        ui.add(egui::Slider::new(&mut shown, 1..=n).text(format!("of {n} symbols")));
        self.symbol = shown - 1;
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
                plane.targets(p.trace.bits_per_carrier);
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

    fn bits(&mut self, ui: &mut egui::Ui, p: &Packet) -> Page {
        ui.horizontal(|ui| {
            self.symbol_slider(ui, p);
            ui.label(RichText::new("Point at a dot to pick its carrier.").weak());
        });
        let t = &p.trace;
        let points = &t.symbols[self.symbol].points;
        let bpc = t.bits_per_carrier;
        let mut nearest = None;
        let carrier = self.carrier;
        two(
            ui,
            ("Each place stands for its own bits", &mut |pt, r| {
                let plane = Plane::new(pt, r, 1.5);
                let places = targets(bpc);
                for &v in &places {
                    pt.text(
                        plane.at(v) + vec2(0.0, -14.0),
                        Align2::CENTER_CENTER,
                        bits_of(v, bpc),
                        FontId::monospace(11.0),
                        TEXT,
                    );
                }
                plane.targets(bpc);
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
        let repaired = match t.repaired_bits {
            0 => format!("Here all {} were right at once.", t.coded_bits),
            1 => format!("Here 1 of {} was wrong, and is now right.", t.coded_bits),
            n => format!("Here {n} of {} were wrong, and are now right.", t.coded_bits),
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
                "The Viterbi algorithm (K = 7, 133/171) looks for the most likely message. At this \
                 speed half of all bits sent are extra."
                    .into(),
                "Neighbouring bits travel on carriers far apart (interleaving), so one bad carrier \
                 does not spoil a whole word."
                    .into(),
            ],
        )
    }
}

/// What a page says below its pictures: in short, and for the curious.
type Page = (String, Vec<String>);

// -------------------------------------------------------------------- pages

fn arrival(ui: &mut egui::Ui, p: &Packet) -> Page {
    let from = p.start - 200;
    let db: Vec<f32> = p.x[from..]
        .chunks_exact(20)
        .map(|c| 10.0 * power(c).max(1e-9).log10())
        .collect();
    let noise = 10.0 * power(&p.x[..LEAD - PRE]).log10();
    let signal = 10.0 * power(&p.x[p.start..p.start + p.frame.samples() as usize]).log10();
    one(ui, "Strength of the signal, one value per microsecond (dB)", &mut |pt, r| {
        let (lo, hi) = (noise - 6.0, signal + 8.0);
        let y = |v: f32| r.bottom() - (v - lo) / (hi - lo) * r.height();
        let on = noise + 8.0;
        // "noise" stands well below its line, where the signal doesn't cross it
        for (v, name, col, below) in [
            (noise, "noise", TEXT, 34.0),
            (on, "8 dB above the noise", SECOND, -2.0),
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
                 adjustable; it is drawn here at 8 dB.",
                signal - noise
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
            plane.targets(1);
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
    (
        format!(
            "Before the message, the sender says how it will send it: \"{} bytes, at {} Mbit/s\". This \
             part is sent slowly and in the simplest way, with only two places for the dots, so that \
             every device in reach can read it, also those that the message isn't for.",
            p.frame.length, p.frame.rate_mbps
        ),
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

fn message(ui: &mut egui::Ui, p: &Packet) -> Page {
    let b = &p.frame.psdu;
    let fields = fields(b, &p.mac, p.frame.fcs_ok);
    let mut hovered = None;
    ui.columns(2, |c| {
        c[0].label(RichText::new(format!("All {} bytes", b.len())).strong());
        picture(&mut c[0], &mut |pt, r| {
            let rows = b.len().div_ceil(10).max(1);
            let cell = vec2(r.width() / 10.0, (r.height() / rows as f32).min(30.0));
            for (i, v) in b.iter().enumerate() {
                let at = r.min + vec2((i % 10) as f32 * cell.x, (i / 10) as f32 * cell.y);
                let c = Rect::from_min_size(at, cell);
                let f = fields.iter().position(|f| f.bytes.contains(&i));
                if let Some(f) = f {
                    pt.rect_filled(c.shrink2(vec2(0.0, 1.0)), 0.0, field_color(f).gamma_multiply(0.3));
                }
                if pt.ctx().pointer_hover_pos().is_some_and(|m| c.contains(m)) {
                    hovered = f;
                }
                pt.text(
                    c.center(),
                    Align2::CENTER_CENTER,
                    format!("{v:02X}"),
                    FontId::monospace(13.0),
                    BRIGHT,
                );
            }
        });
        c[1].label(RichText::new("What they mean").strong());
        egui::Grid::new("microscope-fields")
            .num_columns(3)
            .min_col_width(0.0)
            .spacing([8.0, 3.0])
            .show(&mut c[1], |ui| {
                for (i, f) in fields.iter().enumerate() {
                    ui.label(RichText::new("■").color(field_color(i)));
                    let strong = |t: RichText| if hovered == Some(i) { t.strong().underline() } else { t };
                    ui.label(strong(RichText::new(f.name)));
                    let mut v = RichText::new(&f.value);
                    if f.main {
                        v = v.strong();
                    }
                    ui.label(strong(v));
                    ui.end_row();
                }
            });
    });
    let name = p.mac.ssid.clone().unwrap_or_default();
    (
        format!(
            "The bits make bytes, and the bytes make a message: a network called \"{name}\" announces \
             itself. Networks do this about ten times a second, unencrypted, so that phones can list \
             them. At the end stands a checksum. It fits, so every bit is right."
        ),
        vec![
            "Before sending, the bits are mixed with a fixed pseudo-random sequence (scrambling), \
             which avoids long rows of equal bits. The receiver finds the sequence's start in the \
             first seven bits."
                .into(),
            "The checksum is a CRC-32 over all bytes before it, the same as in ZIP files and \
             Ethernet."
                .into(),
            "Data packets look alike up to here, but their contents are encrypted.".into(),
        ],
    )
}

struct Field {
    bytes: std::ops::Range<usize>,
    name: &'static str,
    value: String,
    main: bool,
}

/// The parts of a beacon.
fn fields(b: &[u8], m: &MacInfo, fcs_ok: bool) -> Vec<Field> {
    let mut out = Vec::new();
    let mut add = |bytes: std::ops::Range<usize>, name, value: String, main| {
        if bytes.end <= b.len() {
            out.push(Field { bytes, name, value, main });
        }
    };
    let mac = |a: Option<[u8; 6]>| match a {
        Some([255, 255, 255, 255, 255, 255]) => "everybody".into(),
        Some(a) => fmt_mac(&a),
        None => String::new(),
    };
    let end = b.len().saturating_sub(4);
    add(0..4, "Kind", m.name.into(), false);
    add(4..10, "To", mac(m.addr1), false);
    add(10..16, "From", mac(m.addr2), false);
    add(16..22, "Network address", mac(m.addr3), false);
    add(22..24, "Number", (u16::from_le_bytes([b[22], b[23]]) >> 4).to_string(), false);
    add(24..32, "Clock", "0 µs (a real network counts on)".into(), false);
    let ms = m.interval_tu.unwrap_or(0) as f32 * 1.024;
    add(32..34, "Repeats every", format!("{ms:.0} ms"), false);
    add(34..36, "Abilities", "encryption required".into(), false);
    let mut i = 36;
    while i + 2 <= end {
        let next = i + 2 + b[i + 1] as usize;
        let (name, value, main) = match b[i] {
            0 => ("Name", m.ssid.clone().unwrap_or_default(), true),
            1 => ("Speeds", "of the old kind, 1 to 11 Mbit/s".into(), false),
            3 => ("Channel", m.channel.map(|c| c.to_string()).unwrap_or_default(), true),
            48 => ("Security", m.security.unwrap_or("").into(), true),
            _ => ("Other", format!("{} bytes", b[i + 1]), false),
        };
        add(i..next.min(end), name, value, main);
        i = next;
    }
    let ok = if fcs_ok { "correct" } else { "wrong" };
    add(end..b.len(), "Checksum", ok.into(), true);
    out
}

fn field_color(i: usize) -> Color32 {
    const C: [Color32; 6] = [
        Color32::from_rgb(226, 140, 50),
        Color32::from_rgb(40, 170, 150),
        Color32::from_rgb(170, 110, 230),
        Color32::from_rgb(70, 130, 235),
        Color32::from_rgb(220, 90, 120),
        Color32::from_rgb(130, 170, 60),
    ];
    C[i % C.len()]
}

// -------------------------------------------------------------------- pictures

/// The packet's envelope with its parts, on top of every page. Returns a part that was clicked.
fn packet_strip(ui: &mut egui::Ui, p: &Packet, current: usize) -> Option<usize> {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 96.0), Sense::click());
    let pt = ui.painter_at(rect);
    pt.rect_filled(rect, 3.0, BACK);
    let plot = Rect::from_min_max(rect.min + vec2(0.0, 22.0), rect.max - vec2(0.0, 18.0));
    let before = 3.0;
    let span = p.duration_us() + 2.0 * before;
    let x_of = |us: f32| rect.left() + (us + before) / span * rect.width();
    let mut clicked = None;
    for (i, &(name, col, a, b)) in PARTS.iter().enumerate() {
        let b = b.min(p.duration_us());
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
                    format!("{us:.0} µs"),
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

/// A dark picture that leaves room for the text below it. `draw` gets the area inside the margin.
fn picture(ui: &mut egui::Ui, draw: &mut dyn FnMut(&egui::Painter, Rect)) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 250.0), Sense::hover());
    let pt = ui.painter_at(rect);
    pt.rect_filled(rect, 3.0, BACK);
    draw(&pt, rect.shrink(8.0));
}

type Drawing<'a> = &'a mut dyn FnMut(&egui::Painter, Rect);

fn one(ui: &mut egui::Ui, title: &str, draw: Drawing) {
    ui.label(RichText::new(title).strong());
    picture(ui, draw);
}

fn two(ui: &mut egui::Ui, left: (&str, Drawing), right: (&str, Drawing)) {
    ui.columns(2, |c| {
        one(&mut c[0], left.0, left.1);
        one(&mut c[1], right.0, right.1);
    });
}

fn line(pt: &egui::Painter, r: Rect, data: &[f32], lo: f32, hi: f32, col: Color32) {
    let n = data.len().max(2) - 1;
    let at = |(i, &v): (usize, &f32)| {
        let y = ((v - lo) / (hi - lo)).clamp(0.0, 1.0);
        pos2(r.left() + i as f32 / n as f32 * r.width(), r.bottom() - y * r.height())
    };
    pt.line(data.iter().enumerate().map(at).collect(), Stroke::new(1.5, col));
}

/// The I/Q plane: arrows' tips as dots, zero in the middle.
struct Plane<'a> {
    pt: &'a egui::Painter,
    center: Pos2,
    /// pixels per unit
    unit: f32,
}

impl<'a> Plane<'a> {
    /// Shows -`range`..`range`, with the axes.
    fn new(pt: &'a egui::Painter, r: Rect, range: f32) -> Self {
        let half = r.width().min(r.height()) / 2.0;
        let center = r.center();
        for d in [vec2(half, 0.0), vec2(0.0, half)] {
            pt.line_segment([center - d, center + d], Stroke::new(1.0, GRID));
        }
        Self { pt, center, unit: half / range }
    }
    fn at(&self, v: C32) -> Pos2 {
        self.center + vec2(v.re, -v.im) * self.unit
    }
    fn dot(&self, v: C32, col: Color32) {
        self.pt.circle_filled(self.at(v), 2.6, col);
    }
    /// Marks where the dots should be.
    fn targets(&self, bits: usize) {
        for v in targets(bits) {
            self.pt.circle_stroke(self.at(v), 4.0, Stroke::new(1.0, GOOD));
        }
    }
}

// -------------------------------------------------------------------- numbers

fn power(x: &[C32]) -> f32 {
    x.iter().map(|v| v.norm_sqr()).sum::<f32>() / x.len().max(1) as f32
}

fn rms(x: &[C32]) -> f32 {
    power(x).sqrt().max(1e-9)
}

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

#[cfg(test)]
mod tests {
    use super::*;

    /// The example is as the texts say: readable, with a few bits to repair.
    #[test]
    fn example_packet() {
        let p = Packet::example().expect("decoded");
        assert!(p.frame.fcs_ok);
        assert_eq!(p.start, LEAD);
        assert_eq!(p.mac.ssid.as_deref(), Some("Kitchen radio"));
        assert!((1..20).contains(&p.trace.repaired_bits));
        // all bytes belong to one field each
        let f = fields(&p.frame.psdu, &p.mac, true);
        for i in 0..p.frame.psdu.len() {
            assert_eq!(f.iter().filter(|f| f.bytes.contains(&i)).count(), 1, "byte {i}");
        }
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
