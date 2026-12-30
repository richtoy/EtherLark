//! The Microscope's view of a recording: a bar with all packets, which can be zoomed into until
//! single packets show, and a list of them.

use crate::dsp::wifi::fmt_mac;
use crate::packets::{Depth, Entry, Index, RATE, Recording};
use eframe::egui::{self, Align2, Color32, FontId, Rect, RichText, Sense, Stroke, pos2, vec2};

/// Below this many samples (20 ms) the bar shows the signal's strength, read from the file.
const DETAIL: f64 = 400_000.0;
/// The closest one can zoom in, in samples (20 µs).
const CLOSEST: f64 = 400.0;
/// Points of the strength curve.
const POINTS: usize = 1200;

const FULL: Color32 = Color32::from_rgb(120, 200, 255);
const HEADER: Color32 = Color32::from_rgb(242, 190, 70);
const CLOSED: Color32 = Color32::from_gray(95);

fn color(d: Depth) -> Color32 {
    match d {
        Depth::Full => FULL,
        Depth::Header => HEADER,
        Depth::No => CLOSED,
    }
}

pub struct PacketList {
    pub rec: Recording,
    pub index: Index,
    /// the detection threshold the list was made with
    pub threshold_db: f32,
    /// what the bar shows: first and last sample
    view: (f64, f64),
    /// strength (0 to 1) along the bar, for the view it was read for
    strength: Option<((f64, f64), Vec<f32>)>,
    /// leave out what can't be opened
    only_readable: bool,
}

/// The columns: title, width.
const COLUMNS: [(&str, f32); 9] = [
    ("Time", 92.0),
    ("What", 176.0),
    ("Network", 130.0),
    ("From", 132.0),
    ("To", 132.0),
    ("Mbit/s", 52.0),
    ("Bytes", 48.0),
    ("dB", 34.0),
    ("Checksum", 70.0),
];

impl PacketList {
    pub fn new(rec: Recording, threshold_db: f32) -> Self {
        Self {
            index: Index::build(&rec, threshold_db),
            view: (0.0, rec.len as f64),
            rec,
            threshold_db,
            strength: None,
            only_readable: false,
        }
    }

    /// How far the list is, as long as it isn't complete.
    pub fn progress(&self, ui: &mut egui::Ui) {
        if !self.index.finished() {
            let done = self.index.done() as f32 / self.rec.len.max(1) as f32;
            ui.add(egui::ProgressBar::new(done).desired_width(160.0).text(format!("looking for packets: {:.0} %", done * 100.0)));
        }
        if let Some(e) = self.index.error() {
            ui.label(RichText::new(e).color(Color32::from_rgb(230, 90, 80)));
        }
    }

    /// Shows the packet that was opened, if the bar is zoomed in and it lies outside.
    pub fn follow(&mut self, e: &Entry) {
        let (a, b) = self.view;
        let mid = (e.start + e.len / 2) as f64;
        if !(a..b).contains(&mid) {
            self.set_view(mid - (b - a) / 2.0, b - a);
        }
    }

    fn set_view(&mut self, from: f64, span: f64) {
        let len = self.rec.len as f64;
        let span = span.clamp(CLOSEST.min(len), len);
        let from = from.clamp(0.0, len - span);
        self.view = (from, from + span);
    }

    /// Returns the packet that was clicked. `open`: start of the one that is open.
    pub fn bar(&mut self, ui: &mut egui::Ui, open: Option<u64>) -> Option<Entry> {
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 58.0), Sense::click_and_drag());
        // ---- zoom and move
        let (a, b) = self.view;
        let per_px = (b - a) / rect.width() as f64;
        if resp.secondary_clicked() {
            self.set_view(0.0, self.rec.len as f64);
        } else if resp.dragged() {
            self.set_view(a - resp.drag_delta().x as f64 * per_px, b - a);
        } else if let Some(p) = resp.hover_pos() {
            // taken from the page around it, which would scroll as well
            let turn = ui.input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta).y);
            if turn != 0.0 {
                let at = a + (p.x - rect.left()) as f64 * per_px;
                let k = (-turn as f64 * 0.005).exp();
                self.set_view(at - (at - a) * k, (b - a) * k);
            }
        }
        let (a, b) = self.view;
        let per_px = (b - a) / rect.width() as f64;
        // ---- draw
        let pt = ui.painter_at(rect);
        pt.rect_filled(rect, 3.0, Color32::from_gray(22));
        let plot = Rect::from_min_max(rect.min + vec2(0.0, 4.0), rect.max - vec2(0.0, 16.0));
        let x_of = |at: f64| rect.left() + ((at - a) / per_px) as f32;
        let mut clicked = None;
        {
            let list = self.index.entries();
            // (a packet that began before the view may reach into it: none lasts 25 ms)
            let first = list.partition_point(|e| (e.start as f64) < a - 500_000.0);
            // those that can be opened on top of the others
            for on_top in [false, true] {
                let mut covered = f32::MIN;
                for e in list[first..].iter().take_while(|e| (e.start as f64) < b) {
                    let (x0, x1) = (x_of(e.start as f64), x_of((e.start + e.len) as f64));
                    let x1 = x1.max(x0 + 1.0);
                    let is_open = open == Some(e.start);
                    // thousands of packets share a pixel when the whole file shows
                    if (e.depth != Depth::No) != on_top || (x1 <= covered && !is_open) {
                        continue;
                    }
                    covered = x1;
                    let area = Rect::from_x_y_ranges(x0..=x1, plot.y_range());
                    pt.rect_filled(area, 0.0, color(e.depth).gamma_multiply(if is_open { 0.75 } else { 0.4 }));
                    if is_open {
                        let frame = Stroke::new(1.5, Color32::WHITE);
                        pt.rect_stroke(area.expand(1.0), 1.0, frame, egui::StrokeKind::Outside);
                    }
                }
            }
            if let Some(p) = resp.interact_pointer_pos().filter(|_| resp.clicked()) {
                let at = a + (p.x - rect.left()) as f64 * per_px;
                let away = |e: &Entry| (e.start as f64 - at).max(at - (e.start + e.len) as f64).max(0.0);
                clicked = (list[first..].iter())
                    .take_while(|e| (e.start as f64) < b)
                    .filter(|e| e.depth != Depth::No)
                    .min_by(|x, y| away(x).total_cmp(&away(y)))
                    // not something far from the mouse
                    .filter(|e| away(e) <= 12.0 * per_px)
                    .cloned();
            }
        }
        if b - a <= DETAIL {
            self.read_strength();
            if let Some((_, s)) = &self.strength {
                let points = (s.iter().enumerate())
                    .map(|(i, v)| {
                        let x = plot.left() + i as f32 / (s.len().max(2) - 1) as f32 * plot.width();
                        pos2(x, plot.bottom() - v * plot.height())
                    })
                    .collect();
                pt.line(points, Stroke::new(1.0, Color32::from_gray(225)));
            }
        }
        // the ends of the view, in as many digits as it takes to tell them apart
        let digits = if b - a > 2.0 * RATE as f64 { 1 } else if b - a > DETAIL { 3 } else { 6 };
        for (at, align) in [(a, Align2::LEFT_BOTTOM), (b, Align2::RIGHT_BOTTOM)] {
            let corner = if at == a { rect.left_bottom() + vec2(4.0, 0.0) } else { rect.right_bottom() - vec2(4.0, 0.0) };
            let text = format!("{:.digits$} s", at / RATE as f64);
            pt.text(corner, align, text, FontId::proportional(11.0), Color32::from_gray(175));
        }
        resp.on_hover_text_at_pointer("Click a packet to open it. Mouse wheel: zoom. Drag: move. Right click: all of it.");
        clicked
    }

    /// Reads the part of the file that the bar shows, once.
    fn read_strength(&mut self) {
        if self.strength.as_ref().is_some_and(|s| s.0 == self.view) {
            return;
        }
        let (a, b) = self.view;
        let x = self.rec.samples(a as u64, b.ceil() as u64).unwrap_or_default();
        let mut s: Vec<f32> = (x.chunks(x.len().div_ceil(POINTS).max(1)))
            // (the strongest, or short packets would disappear)
            .map(|c| c.iter().map(|v| v.norm_sqr()).fold(0.0, f32::max).sqrt())
            .collect();
        let top = s.iter().copied().fold(1e-9, f32::max);
        s.iter_mut().for_each(|v| *v /= top);
        self.strength = Some((self.view, s));
    }

    /// The list. Returns the packet that was clicked.
    pub fn table(&mut self, ui: &mut egui::Ui, open: Option<u64>, hide: bool) -> Option<Entry> {
        let list = self.index.entries();
        let readable = list.iter().filter(|e| e.depth != Depth::No).count();
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format!("{} packets", list.len())).strong());
            ui.checkbox(&mut self.only_readable, format!("Only the {readable} that can be opened"));
            for (c, t) in [(FULL, "all steps"), (HEADER, "first header only"), (CLOSED, "not readable here")] {
                ui.label(RichText::new("■").color(c));
                ui.label(RichText::new(t).small());
            }
        });
        if list.is_empty() && self.index.finished() {
            ui.label(
                "No packets were found. The Microscope reads Wi-Fi recordings, made in the WIFI mode with \
                 one channel chosen. Bluetooth can't be opened yet.",
            );
        }
        let shown: Vec<&Entry> =
            list.iter().filter(|e| !self.only_readable || e.depth != Depth::No).collect();
        let width: f32 = COLUMNS.iter().map(|c| c.1).sum();
        let mut clicked = None;
        egui::ScrollArea::both().id_salt("microscope-packets").max_height(430.0).auto_shrink(false).show_rows(
            ui,
            20.0,
            // the titles are a row of their own
            shown.len() + 1,
            |ui, rows| {
                for i in rows {
                    let (rect, resp) = ui.allocate_exact_size(vec2(width, 20.0), Sense::click());
                    let row = |texts: [String; 9], col: Color32| {
                        let mut x = rect.left() + 4.0;
                        for ((_, w), t) in COLUMNS.iter().zip(texts) {
                            let cell = Rect::from_min_size(pos2(x, rect.top()), vec2(w - 6.0, rect.height()));
                            // a long name doesn't run into the next column
                            ui.painter().with_clip_rect(cell.intersect(ui.clip_rect())).text(
                                cell.left_center(),
                                Align2::LEFT_CENTER,
                                t,
                                FontId::proportional(13.0),
                                col,
                            );
                            x += w;
                        }
                    };
                    let Some(e) = i.checked_sub(1).and_then(|i| shown.get(i)) else {
                        row(COLUMNS.map(|c| c.0.into()), ui.visuals().weak_text_color());
                        continue;
                    };
                    let can = e.depth != Depth::No;
                    if open == Some(e.start) {
                        ui.painter().rect_filled(rect, 2.0, ui.visuals().selection.bg_fill.gamma_multiply(0.6));
                    } else if resp.hovered() && can {
                        ui.painter().rect_filled(rect, 2.0, ui.visuals().widgets.hovered.bg_fill);
                    }
                    ui.painter().rect_filled(
                        Rect::from_min_size(rect.min + vec2(0.0, 3.0), vec2(2.5, 14.0)),
                        0.0,
                        color(e.depth),
                    );
                    let text = if can { ui.visuals().text_color() } else { ui.visuals().weak_text_color() };
                    row(cells(e, hide), text);
                    if can {
                        if resp.clicked() {
                            clicked = Some((*e).clone());
                        }
                    } else {
                        let old = e.name.starts_with("802.11b") || e.fcs_ok.is_some();
                        resp.on_hover_text(if old {
                            "This is the old kind of Wi-Fi (802.11b). The Microscope can't open it yet."
                        } else {
                            "The app couldn't read this one: too weak, disturbed, or not Wi-Fi."
                        });
                    }
                }
            },
        );
        clicked
    }

    /// The nearest packet before (-1) or after (+1) `start` that can be opened.
    pub fn neighbour(&self, start: u64, by: i32) -> Option<Entry> {
        let list = self.index.entries();
        let can = |e: &&Entry| e.depth != Depth::No;
        if by < 0 {
            let at = list.partition_point(|e| e.start < start);
            list[..at].iter().rev().find(can).cloned()
        } else {
            let at = list.partition_point(|e| e.start <= start);
            list[at..].iter().find(can).cloned()
        }
    }

    /// Which packet of how many `start` is.
    pub fn place(&self, start: u64) -> String {
        let list = self.index.entries();
        format!("Packet {} of {}", list.partition_point(|e| e.start < start) + 1, list.len())
    }
}

/// "hidden" instead of an address when others may see the screen.
pub fn who(a: Option<[u8; 6]>, hide: bool) -> String {
    match a {
        Some([255, 255, 255, 255, 255, 255]) => "everybody".into(),
        Some(_) if hide => "hidden".into(),
        Some(a) => fmt_mac(&a),
        None => String::new(),
    }
}

fn cells(e: &Entry, hide: bool) -> [String; 9] {
    let some = |n: usize| if n > 0 { n.to_string() } else { String::new() };
    [
        format!("{:.6}", e.seconds()),
        e.name.into(),
        match &e.ssid {
            Some(s) if s.is_empty() => "(no name)".into(),
            Some(_) if hide => "hidden".into(),
            Some(s) => s.clone(),
            None => String::new(),
        },
        who(e.from, hide),
        who(e.to, hide),
        if e.rate_kbps > 0 { format!("{}", e.rate_kbps as f32 / 1000.0) } else { String::new() },
        some(e.bytes),
        format!("{:.0}", e.power_db - e.noise_db),
        match e.fcs_ok {
            Some(true) => "correct".into(),
            Some(false) => "wrong".into(),
            None => String::new(),
        },
    ]
}
