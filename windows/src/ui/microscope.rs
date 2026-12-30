//! The Microscope: takes one Wi-Fi packet apart, step by step, the way the decoder does it.
//!
//! ```text
//!  example (simulated packet) ──┐
//!                               ├─▶ ofdm_explain ─▶ OfdmTrace ─▶ one page per step
//!  a packet of a recording ─────┘  (the decoder of the WIFI mode, keeping its intermediate results)
//!  (`ui::packet_list`)
//! ```
//!
//! Everything on the pages is measured on the samples by the decoder; only the example packet is
//! made up (`rfa_wireless::example`). Of real packets, contents show only where the WIFI mode shows
//! them too: what networks announce and what devices ask for. Data stays hidden ([`Field::hidden`]). Each page has a sentence or two for everybody ("In
//! short") and the numbers behind it ("For the curious"), like docs/how-demodulators-work.md.

use crate::app::RfaApp;
use crate::dsp::C32;
use crate::dsp::wifi::{MacInfo, parse_mac, parse_mac_header};
use crate::packets::{Entry, Recording, kind_name};
use crate::settings::SourceConfig;
use crate::ui::packet_list::{PacketList, who};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, pos2, vec2};
use rfa_wireless::example::{beacon_psdu, channel, ofdm_packet};
use rfa_wireless::ofdm::{OfdmFrame, OfdmKind, OfdmTrace, ofdm_explain};
use std::path::Path;

/// Samples per microsecond.
const US: f32 = 20.0;
/// Samples kept before a packet; `example::channel` puts as many of silence there.
const LEAD: usize = 1000;
/// The burst detector hands the decoder a packet from 2 µs before its start.
const PRE: usize = 40;
/// Longer than any packet can be: its header gives at most 4095 bytes at 6 Mbit/s, 5.5 ms.
const LONGEST: usize = 111_000;
/// Of a long packet, the strip on top shows only the start, in µs.
const STRIP: f32 = 70.0;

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
/// Of packets newer than 802.11a/g the app reads only the first [`HEADER_STEPS`].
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

const HEADER_STEPS: usize = 5;

/// One packet with all that the decoder found out about it.
struct Packet {
    x: Vec<C32>,
    /// first sample of the packet
    start: usize,
    frame: OfdmFrame,
    trace: OfdmTrace,
    /// None if the packet couldn't be read, or not without errors
    mac: Option<MacInfo>,
    /// the noise around it, dBFS
    noise_db: f32,
    /// how far above the noise a signal must be to be noticed
    threshold_db: f32,
    example: bool,
}

impl Packet {
    /// A network's beacon at 24 Mbit/s, with an echo, some noise and a transmitter that is 37 kHz
    /// off. It is noisy enough for a few wrong bits, so the error correction has work to do.
    fn example() -> Option<Self> {
        let psdu = beacon_psdu("Kitchen radio", [0x02, 0x5A, 0x10, 0x20, 0x30, 0x40], 36);
        let x = channel(&ofdm_packet(&psdu, 24), 37_000.0, 18.0, 1);
        let noise_db = 10.0 * power(&x[..LEAD - PRE]).log10();
        Self::explain(x, noise_db, 8.0, true)
    }

    /// Reads the packet from the file and decodes it again.
    fn from_recording(rec: &Recording, e: &Entry, threshold_db: f32) -> Result<Self, String> {
        let from = e.start.saturating_sub(LEAD as u64);
        // nothing comes before the start of the file
        let mut x = vec![C32::default(); LEAD - (e.start - from) as usize];
        x.extend(rec.samples(from, e.start + LONGEST as u64)?.iter().map(|v| v - e.dc));
        Self::explain(x, e.noise_db, threshold_db, false)
            .ok_or_else(|| "This packet could not be decoded a second time.".into())
    }

    /// `x`: the samples from [`LEAD`] before the packet on.
    fn explain(mut x: Vec<C32>, noise_db: f32, threshold_db: f32, example: bool) -> Option<Self> {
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
    fn steps(&self) -> usize {
        if self.frame.payload_read { STEPS.len() } else { HEADER_STEPS }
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
    packet: Option<Packet>,
    /// where in the recording `packet` came from; None for the example
    from: Option<Entry>,
    /// None = the built-in example is shown
    list: Option<PacketList>,
    /// don't show names and addresses (for screenshots)
    hide: bool,
    error: Option<String>,
}

impl Microscope {
    /// One page on (+1) or back (-1).
    pub fn go(&mut self, by: i32) {
        if let Some(p) = &self.packet {
            self.step = (self.step as i32 + by).clamp(0, p.steps() as i32 - 1) as usize;
        }
    }

    /// Shows the packets of a recording.
    pub fn open_recording(&mut self, path: &Path, cfg: &SourceConfig, threshold_db: f32) {
        self.open = true;
        match Recording::open(path, cfg) {
            Ok(rec) => {
                self.close_packet();
                self.list = Some(PacketList::new(rec, threshold_db));
            }
            Err(e) => self.error = Some(e),
        }
    }

    fn close_packet(&mut self) {
        (self.packet, self.from, self.error) = (None, None, None);
    }

    fn open_packet(&mut self, e: Entry) {
        let Some(list) = &mut self.list else { return };
        match Packet::from_recording(&list.rec, &e, list.threshold_db) {
            Ok(p) => {
                self.step = self.step.min(p.steps() - 1);
                self.packet = Some(p);
                self.error = None;
                list.follow(&e);
                self.from = Some(e);
            }
            Err(e) => self.error = Some(e),
        }
    }
}

impl RfaApp {
    pub fn microscope_window(&mut self, ctx: &egui::Context) {
        let m = &mut self.microscope;
        if !m.open {
            return;
        }
        if m.packet.is_none() && m.list.is_none() {
            m.packet = Packet::example();
        }
        let (cfg, threshold) = (&self.s.source, self.s.wireless.threshold_db);
        let mut open = true;
        egui::Window::new("🔬 Microscope: inside a Wi-Fi packet")
            .id(egui::Id::unique("microscope"))
            .open(&mut open)
            .collapsible(false)
            .default_size([900.0, 760.0])
            .min_width(640.0)
            .show(ctx, |ui| {
                // scrolls when the app's window is too small for it
                egui::ScrollArea::vertical().show(ui, |ui| {
                    // room for the scroll bar
                    ui.set_max_width(ui.available_width() - 12.0);
                    m.top(ui, cfg, threshold);
                    if let Some(e) = &m.error {
                        ui.label(RichText::new(e).color(Color32::from_rgb(230, 90, 80)));
                    }
                    if let Some(p) = m.packet.take() {
                        m.pages(ui, &p);
                        // (unless a page has opened another one)
                        m.packet.get_or_insert(p);
                    } else if m.list.is_some() {
                        let hide = m.hide;
                        if let Some(e) = m.list.as_mut().and_then(|l| l.table(ui, None, hide)) {
                            m.step = 0;
                            m.open_packet(e);
                        }
                    } else {
                        ui.label("The example packet could not be decoded.");
                    }
                });
            });
        m.open = open;
    }
}

impl Microscope {
    /// What is being looked at: the example, or a recording with its packets.
    fn top(&mut self, ui: &mut egui::Ui, cfg: &SourceConfig, threshold: f32) {
        let mut chosen = None;
        ui.horizontal_wrapped(|ui| {
            match &self.list {
                None => ui.label(
                    RichText::new("A simulated packet with a made-up name, decoded by this app. No radio needed.")
                        .weak(),
                ),
                Some(l) => {
                    let name = l.rec.path.file_name().unwrap_or_default().to_string_lossy();
                    ui.label(RichText::new(name).strong())
                }
            };
            if ui
                .button("Open a recording…")
                .on_hover_text("A Wi-Fi recording made in the WIFI mode (HackRF, 20 million samples a second)")
                .clicked()
            {
                chosen = rfd::FileDialog::new()
                    .add_filter("IQ recordings", &["cs8", "cu8", "cs16", "cf32", "fc32", "raw", "bin", "iq"])
                    .add_filter("All files", &["*"])
                    .pick_file();
            }
            if self.list.is_some() {
                if ui.button("Built-in example").clicked() {
                    self.list = None;
                    self.step = 0;
                    self.close_packet();
                }
                ui.checkbox(&mut self.hide, "Hide names and addresses").on_hover_text("For screenshots");
            }
        });
        if let Some(path) = chosen {
            self.open_recording(&path, cfg, threshold);
        }
        let from = self.from.as_ref().map(|e| e.start);
        let Some(list) = &mut self.list else { return };
        list.progress(ui);
        let mut next = list.bar(ui, from);
        let mut back = false;
        if let Some(e) = &self.from {
            ui.horizontal_wrapped(|ui| {
                back = ui.button("List of packets").clicked();
                ui.separator();
                for (by, sign, hint) in [(-1, "⏴", "Previous packet"), (1, "⏵", "Next packet")] {
                    let to = list.neighbour(e.start, by);
                    if ui.add_enabled(to.is_some(), egui::Button::new(sign)).on_hover_text(hint).clicked() {
                        next = to;
                    }
                }
                ui.label(format!("{}: {}, at {:.6} s", list.place(e.start), e.name, e.seconds()));
                ui.separator();
                let save = ui
                    .button("Save this packet…")
                    .on_hover_text("As a small recording of its own, with 0.1 ms before and after it");
                if save.clicked() {
                    let to = rfd::FileDialog::new().set_file_name(list.rec.packet_name(e.start)).save_file();
                    if let Some(to) = to {
                        let len = self.packet.as_ref().map_or(0, |p| p.frame.samples()).max(e.len);
                        self.error = list.rec.save(e.start, len, &to).err();
                    }
                }
            });
        }
        if back {
            self.close_packet();
        } else if let Some(e) = next {
            self.open_packet(e);
        }
    }

    fn pages(&mut self, ui: &mut egui::Ui, p: &Packet) {
        self.step = self.step.min(p.steps() - 1);
        if let Some(part) = packet_strip(ui, p, STEPS[self.step].1) {
            // the first page about the part that was clicked
            self.step = STEPS[..p.steps()].iter().position(|s| s.1 == part).unwrap_or(p.steps() - 1);
        }
        ui.add_space(6.0);
        // always in the same place, so that one can click on without looking for the buttons
        ui.horizontal(|ui| {
            self.navigation(ui, p.steps());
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
            _ => message(ui, p, self.hide),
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

    fn navigation(&mut self, ui: &mut egui::Ui, steps: usize) {
        let button = |t: &str| egui::Button::new(RichText::new(t).size(15.0)).min_size(vec2(96.0, 30.0));
        if ui
            .add_enabled(self.step > 0, button("◀  Back"))
            .on_hover_text("Left arrow key")
            .clicked()
        {
            self.step -= 1;
        }
        if ui
            .add_enabled(self.step + 1 < steps, button("Next  ▶"))
            .on_hover_text("Right arrow key")
            .clicked()
        {
            self.step += 1;
        }
        for (i, (title, _)) in STEPS[..steps].iter().enumerate() {
            if ui
                .selectable_label(i == self.step, format!("{}", i + 1))
                .on_hover_text(*title)
                .clicked()
            {
                self.step = i;
            }
        }
        ui.label(RichText::new(format!("step {} of {steps}", self.step + 1)).weak());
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
        let may_show = self.may_show_bits(p);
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

impl Microscope {
    /// The dots of a data symbol hold the bits it was sent with. Written out, those of somebody's
    /// data would be its contents, so there only symbols that hold nothing but the addresses in front of
    /// it are; and none when names and addresses are to be hidden.
    fn may_show_bits(&self, p: &Packet) -> bool {
        if p.example {
            return true;
        }
        let Some(m) = p.mac.as_ref().filter(|_| !self.hide) else { return false };
        // data bits per symbol: 4 µs at the packet's speed
        let end = (self.symbol + 1) * 4 * p.frame.rate_mbps as usize;
        announces(m) || m.ftype == 1 || end <= 16 + 8 * header_len(m)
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
    let fields = fields(b, mac, p, hide);
    let mut hovered = None;
    ui.columns(2, |c| {
        let title = if p.frame.partial {
            format!("The first {} of {} bytes", b.len(), p.frame.length)
        } else {
            format!("All {} bytes", b.len())
        };
        c[0].label(RichText::new(title).strong());
        let per_row = if b.len() > 100 { 16 } else { 10 };
        let rows = b.len().div_ceil(per_row).max(1);
        let high = ((PICTURE - 16.0) / rows as f32).clamp(20.0, 30.0);
        egui::ScrollArea::vertical().id_salt("microscope-bytes").max_height(PICTURE).show(&mut c[0], |ui| {
            picture_of(ui, (rows as f32 * high + 16.0).max(PICTURE), &mut |pt, r| {
                let cell = vec2(r.width() / per_row as f32, high);
                for (i, v) in b.iter().enumerate() {
                    let at = r.min + vec2((i % per_row) as f32 * cell.x, (i / per_row) as f32 * cell.y);
                    let c = Rect::from_min_size(at, cell);
                    let f = fields.iter().position(|f| f.bytes.contains(&i));
                    if let Some(f) = f {
                        pt.rect_filled(c.shrink2(vec2(0.0, 1.0)), 0.0, field_color(f).gamma_multiply(0.3));
                    }
                    if pt.ctx().pointer_hover_pos().is_some_and(|m| c.contains(m) && pt.clip_rect().contains(m)) {
                        hovered = f;
                    }
                    // (a byte that is in no field isn't shown either)
                    let hidden = f.is_none_or(|f| fields[f].hidden);
                    pt.text(
                        c.center(),
                        Align2::CENTER_CENTER,
                        if hidden { "··".into() } else { format!("{v:02X}") },
                        FontId::monospace(if per_row > 10 { 12.0 } else { 13.0 }),
                        if hidden { TEXT } else { BRIGHT },
                    );
                }
            });
        });
        c[1].label(RichText::new("What they mean").strong());
        egui::ScrollArea::vertical().id_salt("microscope-meaning").max_height(PICTURE).show(&mut c[1], |ui| {
            egui::Grid::new("microscope-fields")
                .num_columns(3)
                .min_col_width(0.0)
                .spacing([8.0, 3.0])
                .show(ui, |ui| {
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
    });
    let check = if p.frame.fcs_ok {
        "At the end stands a checksum. It fits, so every bit is right."
    } else {
        "A checksum stands at the end, but the app reads only the start of packets this long."
    };
    (format!("The bits make bytes, and the bytes make a message: {} {check}", meaning(mac, hide)), curious)
}

/// What the message is for, in a sentence.
fn meaning(m: &MacInfo, hide: bool) -> String {
    let name = match m.ssid.as_deref() {
        None | Some("") => None,
        Some(_) if hide => Some("(hidden)".into()),
        Some(s) => Some(format!("\"{s}\"")),
    };
    match (m.ftype, m.subtype) {
        (0, 8) => format!(
            "a network {} announces itself. Networks do this about ten times a second, unencrypted, so \
             that phones can list them.",
            name.map_or("that keeps its name to itself".into(), |n| format!("called {n}"))
        ),
        (0, 5) => format!(
            "a network {} answers a device that asked which networks there are.",
            name.map_or("without a name".into(), |n| format!("called {n}"))
        ),
        (0, 4) => match name {
            Some(n) => format!("a device asks whether the network {n} is near."),
            None => "a device asks which networks are near.".into(),
        },
        (0, _) => "a device and a network arrange something between them, such as joining or leaving.".into(),
        (1, 13) => "\"received\". Every packet for one receiver is confirmed like this; without it, the \
                    sender tries again."
            .into(),
        (1, 9) => "\"received\", for several packets at once.".into(),
        (1, 11) => "\"may I send?\". The answer keeps others silent, also those that don't hear the sender.".into(),
        (1, 12) => "\"go ahead\". Everyone else stays silent for the time it gives.".into(),
        (1, _) => "a note that keeps the traffic in order.".into(),
        (2, 4 | 12) => "it is empty. Devices send these to tell the network that they go to sleep or wake up.".into(),
        (2, _) => "somebody's data. The outside of it, like that of an envelope, can be read by all: who \
                   sends it to whom. The contents aren't for us, so the app doesn't show them."
            .into(),
        _ => "of a kind that the app doesn't know.".into(),
    }
}

struct Field {
    bytes: std::ops::Range<usize>,
    name: &'static str,
    value: String,
    main: bool,
    /// its bytes are not shown
    hidden: bool,
}

/// Messages meant for everybody: beacons, and probes with their answers. The WIFI mode shows what
/// is in them; of all others only the kind and the addresses.
fn announces(m: &MacInfo) -> bool {
    m.ftype == 0 && matches!(m.subtype, 4 | 5 | 8) && !m.protected
}

/// How many bytes come before a message's contents.
fn header_len(m: &MacInfo) -> usize {
    match (m.ftype, m.subtype) {
        (1, 12 | 13) => 10,
        (1, _) => 16,
        // data: a fourth address when it is passed on between access points, and its priority
        (2, s) => 24 + if m.to_ds && m.from_ds { 6 } else { 0 } + if s >= 8 { 2 } else { 0 },
        _ => 24,
    }
}

/// The parts of a message. `b`: its bytes, with the checksum if it was read to the end.
fn fields(b: &[u8], m: &MacInfo, p: &Packet, hide: bool) -> Vec<Field> {
    let mut out: Vec<Field> = Vec::new();
    let end = if p.frame.partial { b.len() } else { b.len().saturating_sub(4) };
    let mut add = |bytes: std::ops::Range<usize>, name, value: String, main, hidden| {
        if bytes.end <= b.len() && !bytes.is_empty() {
            out.push(Field { bytes, name, value, main, hidden });
        }
    };
    let word = |i: usize| b.get(i..i + 2).map_or(0, |v| u16::from_le_bytes([v[0], v[1]]));
    let head = header_len(m);
    add(0..4, "Kind", m.name.into(), false, false);
    add(4..10, "To", who(m.addr1, hide), false, hide);
    if head >= 16 {
        add(10..16, "From", who(m.addr2, hide), false, hide);
    }
    if head >= 24 {
        let name = if m.ftype == 0 { "Network address" } else { "Third address" };
        add(16..22, name, who(m.addr3, hide), false, hide);
        add(22..24, "Number", (word(22) >> 4).to_string(), false, false);
        let mut at = 24;
        if m.ftype == 2 && m.to_ds && m.from_ds {
            let a = b.get(24..30).and_then(|a| a.try_into().ok());
            add(24..30, "Fourth address", who(a, hide), false, hide);
            at = 30;
        }
        if at < head {
            add(at..head, "Priority", (word(at) & 7).to_string(), false, false);
        }
    }
    if announces(m) {
        let mut i = head;
        // (a device that asks has no clock to tell)
        if m.subtype != 4 {
            let us = b.get(24..32).map_or(0, |v| u64::from_le_bytes(v.try_into().unwrap()));
            add(24..32, "Clock", running(us), false, false);
            let ms = m.interval_tu.unwrap_or(0) as f32 * 1.024;
            add(32..34, "Repeats every", format!("{ms:.0} ms"), false, false);
            let locked = word(34) & 0x10 != 0;
            add(34..36, "Abilities", if locked { "encryption required" } else { "no encryption" }.into(), false, false);
            i = 36;
        }
        while i + 2 <= end {
            let len = b[i + 1] as usize;
            let next = (i + 2 + len).min(end);
            let v = &b[i + 2..next.max(i + 2)];
            let size = || format!("{len} bytes");
            // the last: whether it could tell whose network it is
            let (name, value, main, tells) = match b[i] {
                0 => {
                    let name = match m.ssid.as_deref() {
                        None | Some("") => "(none given)".into(),
                        Some(_) if hide => "hidden".into(),
                        Some(s) => s.into(),
                    };
                    ("Name", name, true, true)
                }
                1 => ("Speeds", speeds(v), false, false),
                3 => ("Channel", v.first().map(|c| c.to_string()).unwrap_or_default(), true, false),
                5 => ("Sleepers", "devices for which something waits".into(), false, false),
                7 => ("Country", String::from_utf8_lossy(v.get(..2).unwrap_or(v)).into_owned(), false, false),
                45 => ("802.11n", "what it can do".into(), false, false),
                48 => ("Security", m.security.unwrap_or("").into(), true, false),
                50 => ("More speeds", speeds(v), false, false),
                61 => ("Channel in use", v.first().map(|c| c.to_string()).unwrap_or_default(), true, false),
                191 => ("802.11ac", "what it can do".into(), false, false),
                221 => ("Maker's own", size(), false, true),
                _ => ("Other", size(), false, true),
            };
            add(i..next, name, value, main, hide && tells);
            i = next;
        }
        // a byte that is left over
        add(i..end, "Rest", String::new(), false, true);
    } else if m.ftype == 1 {
        // block confirmations: which packets have arrived
        add(head..end, "Details", format!("{} bytes", end.saturating_sub(head)), false, false);
    } else {
        let whole = if p.frame.partial { p.frame.length as usize - 4 } else { end };
        add(head..end, "Contents", format!("{} bytes, not shown", whole.saturating_sub(head)), true, true);
    }
    if !p.frame.partial {
        let ok = if p.frame.fcs_ok { "correct" } else { "wrong" };
        add(end..b.len(), "Checksum", ok.into(), true, false);
    }
    out
}

/// "1, 2, 5.5 Mbit/s", from the bytes that list what a network can do (in steps of 0.5; the top bit
/// marks those that every device must know).
fn speeds(v: &[u8]) -> String {
    let all: Vec<String> = v.iter().map(|s| (((s & 0x7F) as f32) / 2.0).to_string()).collect();
    format!("{} Mbit/s", all.join(", "))
}

/// How long a network has been on, from its clock.
fn running(us: u64) -> String {
    let s = us / 1_000_000;
    match (s / 86_400, s / 3600 % 24, s / 60 % 60) {
        _ if us == 0 => "0 µs (a real network counts on)".into(),
        (0, 0, m) => format!("on for {m} min {} s", s % 60),
        (0, h, m) => format!("on for {h} h {m} min"),
        (d, h, _) => format!("on for {d} days {h} h"),
    }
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

/// The packet's envelope with its parts, on top of every page (of a long packet, the start). Returns a part that was clicked.
fn packet_strip(ui: &mut egui::Ui, p: &Packet, current: usize) -> Option<usize> {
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

/// A dark picture that leaves room for the text below it. `draw` gets the area inside the margin.
fn picture(ui: &mut egui::Ui, draw: Drawing) {
    picture_of(ui, PICTURE, draw);
}

/// The usual height of a picture.
const PICTURE: f32 = 250.0;

fn picture_of(ui: &mut egui::Ui, height: f32, draw: Drawing) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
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
    use crate::packets::tests::{traffic, whole_list, write_recording};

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
        let f = fields(&p.frame.psdu, &mac, &p, false);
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
        let mut m = Microscope::default();
        for e in whole_list(&rec) {
            let p = Packet::from_recording(&rec, &e, 8.0).unwrap();
            let (mac, b) = (p.mac.clone().unwrap(), &p.frame.psdu);
            for hide in [false, true] {
                let f = fields(b, &mac, &p, hide);
                let hidden: Vec<bool> = (0..b.len())
                    .map(|i| {
                        let of: Vec<_> = f.iter().filter(|f| f.bytes.contains(&i)).collect();
                        assert_eq!(of.len(), 1, "{}: byte {i}", e.name);
                        of[0].hidden
                    })
                    .collect();
                let contents = if mac.ftype == 2 { 26..b.len() - if p.frame.partial { 0 } else { 4 } } else { 0..0 };
                assert!(hidden[contents.clone()].iter().all(|&h| h));
                if !hide {
                    assert_eq!(hidden.iter().filter(|&&h| h).count(), contents.len(), "{}", e.name);
                    continue;
                }
                assert!(hidden[4..10].iter().all(|&h| h));
                let text: String = f.iter().map(|f| f.value.clone() + "\n").collect();
                assert!(!(text + &meaning(&mac, true)).contains("Test "));
            }
            // written-out bits: only of what may be shown
            m.symbol = p.trace.symbols.len() - 1;
            assert_eq!(m.may_show_bits(&p), mac.ftype != 2, "{}", e.name);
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
