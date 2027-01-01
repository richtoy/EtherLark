//! The Microscope: takes signals apart, step by step, the way the decoders do it.
//!
//! ```text
//!  built-in example ───────────────────────────┐
//!  recording (Wi-Fi) ─▶ list of packets ───────┤   Wi-Fi of today ─▶ `ofdm`: pages of its own
//!  Freeze: the last  ─▶ the mode's decoder  ───┴─▶ all other modes ─▶ `explain` ─▶ `story`: pages
//!  moments of the       on a copy: list                                             └─▶ `motion`:
//!  running signal                                                                 the moving arrow
//!  Live: the same for AM, FM, SSB and CW, a few times a second
//! ```
//!
//! Everything on the pages is measured on the samples by the decoder; only the examples are made up.
//! Each page has a sentence or two for everybody ("In short") and the numbers behind it ("For the
//! curious"), like docs/how-demodulators-work.md.

mod draw;
mod motion;
mod ofdm;
mod story;

use crate::app::RfaApp;
use crate::explain::{self, BRIGHT, Listening, Story, reveal, source_of};
use crate::freeze::Frozen;
use crate::packets::{Entry, Recording};
use crate::settings::{Mode, SourceConfig};
use crate::ui::layout;
use crate::ui::packet_list::PacketList;
use eframe::egui::{self, Align2, Color32, FontId, Rect, RichText, Sense, pos2, vec2};
use ofdm::{LEAD, Packet, STEPS};
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const RED: Color32 = Color32::from_rgb(230, 90, 80);

/// A packet or message with its pages.
enum Subject {
    Ofdm(Packet),
    Story(Story),
}

impl Subject {
    fn steps(&self) -> usize {
        match self {
            Subject::Ofdm(p) => p.steps(),
            Subject::Story(s) => s.pages.len(),
        }
    }
    /// Has the signal parts to show above the pages? A sound is the same from end to end.
    fn has_strip(&self) -> bool {
        !matches!(self, Subject::Story(s) if s.strip.parts.is_empty())
    }
    fn title(&self, step: usize) -> &'static str {
        match self {
            Subject::Ofdm(_) => STEPS[step].0,
            Subject::Story(s) => s.pages[step].title,
        }
    }
}

/// What a decoder found in a frozen signal.
struct Finds {
    mode: Mode,
    /// how long the signal is, and where
    about: String,
    /// where the thread that looks for them puts them
    coming: Option<mpsc::Receiver<Vec<Story>>>,
    all: Vec<Story>,
}

#[derive(Default)]
pub struct Microscope {
    pub open: bool,
    step: usize,
    /// what is chosen on the pages of a Wi-Fi packet
    view: ofdm::View,
    subject: Option<Subject>,
    /// where in the recording the subject came from
    from: Option<Entry>,
    /// the packets of a Wi-Fi recording or frozen Wi-Fi signal
    list: Option<PacketList>,
    /// what was found in the frozen signal of another mode, and which of it is open
    finds: Option<Finds>,
    place: usize,
    /// where one is in a moving picture
    motion: motion::View,
    /// the running signal is shown
    live: Option<Live>,
    /// which of `explain::EXAMPLES` is shown, if any
    example: Option<usize>,
    /// don't show names and addresses (for screenshots)
    hide: bool,
    error: Option<String>,
    /// the app's mode when the window was last drawn
    mode: Option<Mode>,
    /// nothing is shown since the mode changed, other than that one can press Freeze
    invite: bool,
}

/// The running signal, taken apart again and again.
struct Live {
    mode: Mode,
    coming: Option<mpsc::Receiver<Option<Story>>>,
    started: Instant,
    /// when the next one may start
    next: Instant,
}

/// What one can do in the bar on top.
enum Do {
    Live(bool),
    Example(usize),
    Freeze,
    OpenFile,
}

impl Microscope {
    /// One page on (+1) or back (-1).
    pub fn go(&mut self, by: i32) {
        if let Some(s) = &self.subject {
            self.step = (self.step as i32 + by).clamp(0, s.steps() as i32 - 1) as usize;
        }
    }

    /// Opens the window, with the example that fits the mode if it is empty.
    pub fn show(&mut self, mode: Mode) {
        self.open = true;
        let empty = self.subject.is_none() && self.list.is_none() && self.finds.is_none() && self.live.is_none();
        if empty && !self.invite {
            self.open_example(explain::example_of(mode).unwrap_or(0));
        }
    }

    /// Called for every picture, also while the window is closed. When the app's mode changes, what was
    /// received in the old one goes: it would be taken for the new one's signal, and pager messages
    /// must not outlive their mode. Only a recording that was opened from a file stays.
    fn turn_to(&mut self, mode: Mode) {
        if self.mode.replace(mode).is_none_or(|old| old == mode) {
            return;
        }
        let received = self.finds.is_some() || self.live.is_some() || self.invite || self.list.as_ref().is_some_and(|l| l.rec.is_frozen());
        if received {
            self.empty();
            if !self.open {
                // (it opens with the new mode's example)
            } else if explain::live(mode) {
                let now = Instant::now();
                self.live = Some(Live { mode, coming: None, started: now, next: now });
            } else {
                self.invite = true;
            }
        } else if self.example.is_some()
            && let Some(i) = explain::example_of(mode)
        {
            self.open_example(i);
        }
    }

    fn empty(&mut self) {
        let (open, hide, mode) = (self.open, self.hide, self.mode);
        *self = Self { open, hide, mode, ..Default::default() };
    }

    pub fn open_example(&mut self, i: usize) {
        self.empty();
        self.example = Some(i);
        let e = &explain::EXAMPLES[i];
        self.subject = match e.make {
            None => Packet::example().map(Subject::Ofdm),
            Some(make) => make().map(Subject::Story),
        };
        if self.subject.is_none() {
            self.error = Some("The example could not be decoded.".into());
        }
    }

    /// Shows the packets of a recording.
    pub fn open_recording(&mut self, path: &Path, cfg: &SourceConfig, threshold_db: f32) {
        self.open = true;
        match Recording::open(path, cfg) {
            Ok(rec) => {
                self.empty();
                self.list = Some(PacketList::new(rec, threshold_db));
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// Shows what is in the last moments of the running signal.
    pub fn open_frozen(&mut self, f: Option<Frozen>, listening: Listening) {
        self.open = true;
        let Some(f) = f.filter(|f| f.len() > 0) else {
            self.error = Some("There is no signal yet to freeze. Start the radio, or play a recording.".into());
            return;
        };
        self.empty();
        if listening.mode == Mode::Wifi {
            match Recording::frozen(f) {
                Some(rec) => self.list = Some(PacketList::new(rec, listening.threshold_db)),
                None => self.error = Some("Wi-Fi needs 20 million samples a second (a HackRF).".into()),
            }
            return;
        }
        if !explain::can_find(listening.mode) {
            self.error = Some(format!(
                "In the mode {} there is nothing to take apart. Choose another one and freeze again.",
                listening.mode.name()
            ));
            return;
        }
        let about = format!("Frozen: {:.1} s at {:.3} MHz", f.seconds(), f.tuning.center / 1e6);
        let (tx, rx) = mpsc::channel();
        let mode = listening.mode;
        if explain::live(mode) {
            // one signal instead of a list, and quickly done
            match explain::find(&f, &listening).pop() {
                Some(s) => {
                    self.finds = Some(Finds { mode, about, coming: None, all: vec![s] });
                    self.open_find(0);
                }
                None => self.error = Some(explain::nothing_found(mode).into()),
            }
            return;
        }
        let spawned = std::thread::Builder::new().name("microscope".into()).spawn(move || {
            // (nobody waits for it any more if the window shows something else by now)
            let _ = tx.send(explain::find(&f, &listening));
        });
        self.error = spawned.err().map(|e| e.to_string());
        self.finds = Some(Finds { mode, about, coming: Some(rx), all: Vec::new() });
    }

    /// Shows the running signal, a few times a second. `latest` gets its newest seconds.
    fn follow(&mut self, ctx: &egui::Context, listening: Listening, latest: impl FnOnce(f64) -> Option<Frozen>) {
        let Some(live) = &mut self.live else { return };
        if live.mode != listening.mode {
            // (the pages of the other mode are different ones)
            *live = Live { mode: listening.mode, coming: None, started: Instant::now(), next: Instant::now() };
            self.subject = None;
        }
        if !explain::live(listening.mode) {
            self.live = None;
            self.error = Some(format!("The mode {} can't be shown live. Use Freeze.", listening.mode.name()));
            return;
        }
        self.motion.live = true;
        match live.coming.as_ref().map(|c| c.try_recv()) {
            Some(Err(mpsc::TryRecvError::Empty)) => {}
            Some(got) => {
                live.coming = None;
                // the app needs the computer for other things too: work at most a quarter of the time
                live.next = Instant::now() + (live.started.elapsed() * 3).max(Duration::from_millis(150));
                match got {
                    Ok(Some(s)) => (self.subject, self.error) = (Some(Subject::Story(s)), None),
                    _ => self.error = Some("Waiting for the signal. Is the radio running, and the tuned frequency in its band?".into()),
                }
            }
            None if Instant::now() >= live.next => {
                live.started = Instant::now();
                let (tx, rx) = mpsc::channel();
                let f = latest(explain::arrow::live_seconds(listening.mode));
                let work = move || drop(tx.send(f.and_then(|f| explain::arrow::look(&f, &listening))));
                match std::thread::Builder::new().name("microscope".into()).spawn(work) {
                    Ok(_) => live.coming = Some(rx),
                    Err(e) => (self.live, self.error) = (None, Some(e.to_string())),
                }
            }
            None => {}
        }
        ctx.request_repaint_after(Duration::from_millis(40));
    }

    fn close_subject(&mut self) {
        (self.subject, self.from, self.error) = (None, None, None);
    }

    /// Opens a packet of the Wi-Fi list.
    fn open_packet(&mut self, e: Entry) {
        let Some(list) = &mut self.list else { return };
        let opened = if e.old {
            let from = e.start.saturating_sub(LEAD as u64);
            // (longer than the packet, as its last symbols count too)
            let to = e.start + e.len + LEAD as u64;
            list.rec.samples(from, to).and_then(|x| {
                let x: Vec<_> = x.iter().map(|v| v - e.dc).collect();
                explain::dsss::story(&x, (e.start - from) as usize, e.noise_db, list.threshold_db, e.seconds())
                    .map(Subject::Story)
                    .ok_or_else(|| "This packet could not be decoded a second time.".into())
            })
        } else {
            Packet::from_recording(&list.rec, &e, list.threshold_db).map(Subject::Ofdm)
        };
        match opened {
            Ok(s) => {
                self.step = self.step.min(s.steps() - 1);
                self.subject = Some(s);
                self.error = None;
                list.follow(&e);
                self.from = Some(e);
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// Opens one of the things found in a frozen signal.
    fn open_find(&mut self, i: usize) {
        let Some(s) = self.finds.as_ref().and_then(|f| f.all.get(i)) else { return };
        self.step = self.step.min(s.pages.len() - 1);
        self.place = i;
        self.subject = Some(Subject::Story(s.clone()));
    }
}

impl RfaApp {
    /// Freezes the running signal and opens the Microscope with it.
    pub fn freeze(&mut self) {
        let frozen = self.engine.ring.lock().freeze();
        self.microscope.open_frozen(frozen, self.listening());
    }

    fn listening(&self) -> Listening {
        let mode = self.s.mode;
        Listening {
            threshold_db: self.s.wireless.threshold_db,
            width: self.s.width(mode),
            lab: self.last_lab.clone(),
            slow: self.s.slow.clone(),
            // (not `s.channel_freq`: DAB+, PAGER and others keep their own)
            ..Listening::new(mode, self.channel_freq() as f64)
        }
    }

    pub fn microscope_window(&mut self, ctx: &egui::Context) {
        self.microscope.turn_to(self.s.mode);
        if !self.microscope.open {
            return;
        }
        let (l, mode) = (self.listening(), self.s.mode);
        let m = &mut self.microscope;
        m.show(mode);
        m.follow(ctx, l, |seconds| self.engine.ring.lock().latest(seconds));
        let mut open = true;
        let mut todo = None;
        let room = ctx.content_rect().size();
        let size = [900f32.max(room.x * 0.5), 760f32.max(room.y * 0.7)];
        layout::window(ctx, "🔬 Microscope: inside a signal", "microscope", &mut open, size, |ui| {
                draw::fit_pictures(ui, m.subject.as_ref().is_none_or(Subject::has_strip));
                // scrolls when the app's window is too small for it
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    // room for the scroll bar
                    ui.set_max_width(ui.available_width() - 12.0);
                    todo = m.top(ui, mode);
                    if let Some(e) = &m.error {
                        ui.label(RichText::new(e).color(RED));
                    }
                    if m.invite {
                        ui.label(if explain::can_find(mode) {
                            format!("The mode is now {}. Press Freeze to take its signal apart, or choose an example.", mode.name())
                        } else {
                            format!("In the mode {} there is nothing to take apart. Choose another mode, or an example.", mode.name())
                        });
                    }
                    m.content(ui);
                });
            });
        m.open = open;
        match todo {
            Some(Do::Example(i)) => m.open_example(i),
            Some(Do::Live(on)) => {
                if on {
                    m.empty();
                    let now = Instant::now();
                    m.live = Some(Live { mode, coming: None, started: now, next: now });
                } else {
                    self.freeze();
                }
            }
            Some(Do::Freeze) => self.freeze(),
            Some(Do::OpenFile) => {
                let path = rfd::FileDialog::new()
                    .add_filter("IQ recordings", &["cs8", "cu8", "cs16", "cf32", "fc32", "raw", "bin", "iq"])
                    .add_filter("All files", &["*"])
                    .pick_file();
                if let Some(path) = path {
                    m.open_recording(&path, &self.s.source, self.s.wireless.threshold_db);
                }
            }
            None => {}
        }
    }
}

impl Microscope {
    fn content(&mut self, ui: &mut egui::Ui) {
        if let Some(s) = self.subject.take() {
            self.pages(ui, &s);
            // (unless a page has opened another one)
            self.subject.get_or_insert(s);
        } else if self.list.is_some() {
            let hide = self.hide;
            if let Some(e) = self.list.as_mut().and_then(|l| l.table(ui, None, hide)) {
                self.step = 0;
                self.open_packet(e);
            }
        } else if self.finds.is_some() {
            if let Some(i) = self.table(ui) {
                self.step = 0;
                self.open_find(i);
            }
        }
    }

    /// What is being looked at: an example, a recording, or a frozen signal.
    fn top(&mut self, ui: &mut egui::Ui, mode: Mode) -> Option<Do> {
        let mut todo = None;
        ui.horizontal_wrapped(|ui| {
            let shown = self.example.map_or("Built-in examples", |i| explain::EXAMPLES[i].name);
            egui::ComboBox::from_id_salt("microscope-examples").width(230.0).selected_text(shown).show_ui(ui, |ui| {
                for (i, e) in explain::EXAMPLES.iter().enumerate() {
                    if ui.selectable_label(self.example == Some(i), e.name).clicked() {
                        todo = Some(Do::Example(i));
                    }
                }
            });
            if explain::live(mode) {
                let mut on = self.live.is_some();
                let hint = "Shows the running signal, a few times a second. Switching it off freezes it.";
                if ui.toggle_value(&mut on, "● Live").on_hover_text(hint).clicked() {
                    todo = Some(Do::Live(on));
                }
            }
            if ui
                .button("❄ Freeze")
                .on_hover_text("Opens the last moments of the running signal, in the mode that is chosen now. Reception goes on.")
                .clicked()
            {
                todo = Some(Do::Freeze);
            }
            if ui
                .button("Open a Wi-Fi recording…")
                .on_hover_text(
                    "A recording made in the WIFI mode (HackRF, 20 million samples a second). To look into recordings of \
                     other modes, play them in the app and press Freeze.",
                )
                .clicked()
            {
                todo = Some(Do::OpenFile);
            }
            ui.checkbox(&mut self.hide, "Hide names and addresses").on_hover_text("For screenshots");
        });
        if self.example.is_some() {
            ui.label(RichText::new("A simulated signal with made-up contents, decoded by this app. No radio needed.").weak());
        }
        if let Some(l) = &self.live {
            ui.label(RichText::new(format!("The running signal, mode {}", l.mode.name())).strong());
        }
        self.wifi_bar(ui);
        self.finds_bar(ui);
        todo
    }

    /// The bar with the packets of a Wi-Fi recording, and the buttons for the one that is open.
    fn wifi_bar(&mut self, ui: &mut egui::Ui) {
        let from = self.from.as_ref().map(|e| e.start);
        let Some(list) = &mut self.list else { return };
        ui.label(RichText::new(list.rec.name()).strong());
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
                        let len = match &self.subject {
                            Some(Subject::Ofdm(p)) => p.frame.samples().max(e.len),
                            _ => e.len,
                        };
                        self.error = list.rec.save(e.start, len, &to).err();
                    }
                }
            });
        }
        if back {
            self.close_subject();
        } else if let Some(e) = next {
            self.open_packet(e);
        }
    }

    /// The same for what was found in a frozen signal.
    fn finds_bar(&mut self, ui: &mut egui::Ui) {
        let Some(f) = &mut self.finds else { return };
        match f.coming.as_ref().map(|c| c.try_recv()) {
            Some(Ok(all)) => (f.all, f.coming) = (all, None),
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                f.coming = None;
                self.error = Some("The decoder stopped while it was looking through the signal.".into());
            }
            _ => {}
        }
        let n = f.all.len();
        let (mut back, mut to) = (false, None);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format!("{}, mode {}", f.about, f.mode.name())).strong());
            if f.coming.is_some() {
                ui.spinner();
                ui.label("looking through the signal");
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            }
            if self.subject.is_some() && !explain::live(f.mode) {
                ui.separator();
                back = ui.button("List").clicked();
                for (by, sign, hint) in [(-1, "⏴", "Previous"), (1, "⏵", "Next")] {
                    let i = self.place as i64 + by;
                    let there = (0..n as i64).contains(&i);
                    if ui.add_enabled(there, egui::Button::new(sign)).on_hover_text(hint).clicked() {
                        to = Some(i as usize);
                    }
                }
                ui.label(format!("{} of {n}", self.place + 1));
            }
        });
        if back {
            self.close_subject();
        } else if let Some(i) = to {
            self.open_find(i);
        }
    }

    /// The list of what was found. Returns the one that was clicked.
    fn table(&self, ui: &mut egui::Ui) -> Option<usize> {
        const COLUMNS: [(&str, f32); 5] = [("Time", 90.0), ("What", 230.0), ("Says", 330.0), ("dB", 44.0), ("Whole", 60.0)];
        let f = self.finds.as_ref()?;
        if f.coming.is_some() {
            return None;
        }
        if f.all.is_empty() {
            ui.label(explain::nothing_found(f.mode));
            return None;
        }
        ui.label(RichText::new("Click one to take it apart.").weak());
        let mut clicked = None;
        let width: f32 = COLUMNS.iter().map(|c| c.1).sum();
        egui::ScrollArea::both().id_salt("microscope-finds").auto_shrink(false).max_height(draw::picture_height(ui) * 2.0).show_rows(
            ui,
            20.0,
            // the titles are a row of their own
            f.all.len() + 1,
            |ui, rows| {
                for i in rows {
                    let (rect, resp) = ui.allocate_exact_size(vec2(width, 20.0), Sense::click());
                    let story = i.checked_sub(1).and_then(|i| f.all.get(i));
                    if story.is_some() && resp.hovered() {
                        ui.painter().rect_filled(rect, 2.0, ui.visuals().widgets.hovered.bg_fill);
                    }
                    let (texts, col) = match story {
                        None => (COLUMNS.map(|c| c.0.to_string()), ui.visuals().weak_text_color()),
                        Some(s) => (
                            [
                                format!("{:.4} s", s.at),
                                reveal(&s.name, self.hide),
                                reveal(&s.says, self.hide),
                                s.strength_db.map_or(String::new(), |v| format!("{v:.0}")),
                                if s.complete { "yes" } else { "no" }.into(),
                            ],
                            ui.visuals().text_color(),
                        ),
                    };
                    let mut x = rect.left() + 4.0;
                    for ((_, w), t) in COLUMNS.iter().zip(texts) {
                        let cell = Rect::from_min_size(pos2(x, rect.top()), vec2(w - 6.0, rect.height()));
                        // a long text doesn't run into the next column
                        ui.painter().with_clip_rect(cell.intersect(ui.clip_rect())).text(
                            cell.left_center(),
                            Align2::LEFT_CENTER,
                            t,
                            FontId::proportional(13.0),
                            col,
                        );
                        x += w;
                    }
                    if story.is_some() && resp.clicked() {
                        clicked = Some(i - 1);
                    }
                }
            },
        );
        clicked
    }

    fn pages(&mut self, ui: &mut egui::Ui, s: &Subject) {
        self.step = self.step.min(s.steps() - 1);
        // the first page about the part that was clicked
        match s {
            Subject::Ofdm(p) => {
                if let Some(part) = ofdm::packet_strip(ui, p, STEPS[self.step].1) {
                    self.step = STEPS[..p.steps()].iter().position(|s| s.1 == part).unwrap_or(p.steps() - 1);
                }
            }
            Subject::Story(_) if !s.has_strip() => {}
            Subject::Story(s) => {
                if let Some(part) = story::strip(ui, &s.strip, s.pages[self.step].part) {
                    self.step = s.pages.iter().position(|p| p.part == Some(part)).unwrap_or(self.step);
                }
            }
        }
        ui.add_space(6.0);
        // always in the same place, so that one can click on without looking for the buttons
        ui.horizontal(|ui| self.navigation(ui, s));
        ui.label(RichText::new(s.title(self.step)).size(20.0).strong());
        let (short, curious) = match s {
            Subject::Ofdm(p) => self.view.page(ui, p, self.step, self.hide),
            Subject::Story(s) => {
                let page = &s.pages[self.step];
                story::pictures(ui, page, self.hide, &mut self.motion);
                (page.short.clone(), page.curious.clone())
            }
        };
        ui.add_space(4.0);
        ui.label(RichText::new(reveal(&short, self.hide)).size(15.0).color(BRIGHT));
        ui.add_space(2.0);
        egui::CollapsingHeader::new("For the curious")
            .id_salt("microscope-curious")
            .show(ui, |ui| {
                for line in curious {
                    match source_of(&line) {
                        Some((path, function)) => source_link(ui, path, function),
                        None => drop(ui.label(format!("•  {}", reveal(&line, self.hide)))),
                    }
                }
            });
    }

    fn navigation(&mut self, ui: &mut egui::Ui, s: &Subject) {
        let steps = s.steps();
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
        for i in 0..steps {
            if ui
                .selectable_label(i == self.step, format!("{}", i + 1))
                .on_hover_text(s.title(i))
                .clicked()
            {
                self.step = i;
            }
        }
        ui.label(RichText::new(format!("step {} of {steps}", self.step + 1)).weak());
    }
}

/// A line with a link to the file on GitHub, and the function to look for in it.
fn source_link(ui: &mut egui::Ui, path: &str, function: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.label("•  Source code: ");
        ui.hyperlink_to(path, format!("{}{path}", crate::ui::SOURCE_URL)).on_hover_text("Opens on GitHub, in the browser");
        ui.label(", function ");
        ui.label(RichText::new(function).monospace());
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::C32;
    use crate::packets::RATE;
    use rfa_wireless::example::{beacon_psdu, channel, dsss_packet, ofdm_packet};

    fn listening(mode: Mode) -> Listening {
        Listening::new(mode, 0.0)
    }

    /// Old and new Wi-Fi from a frozen signal: both are in the list and open.
    #[test]
    fn frozen_wifi() {
        let mut x = Vec::new();
        for i in 0..3 {
            let name = |kind: &str| beacon_psdu(&format!("{kind} {i}"), [2, 0, 0, 0, 0, i], 6);
            x.extend(dsss_packet(&name("Old"), i == 1, 20_000.0, 20.0, 0.2, i as u64 + 1));
            let new = channel(&ofdm_packet(&name("New"), 24), 10_000.0, 25.0, i as u32 + 1);
            x.extend(new.iter().map(|v| v * 0.3));
        }
        let mut m = Microscope::default();
        m.open_frozen(Some(Frozen::from_samples(&x, RATE, 2.437e9)), listening(Mode::Wifi));
        let list = m.list.as_ref().unwrap();
        while !list.index.finished() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let all = list.index.entries().clone();
        let names: Vec<String> = all.iter().map(|e| e.ssid.clone().unwrap_or(e.name.into())).collect();
        assert_eq!(names, ["Old 0", "New 0", "Old 1", "New 1", "Old 2", "New 2"]);
        for e in all {
            m.open_packet(e.clone());
            assert_eq!(m.error, None);
            match m.subject.as_ref().unwrap() {
                Subject::Ofdm(p) => assert_eq!(p.mac.as_ref().unwrap().ssid, e.ssid),
                Subject::Story(s) => {
                    s.check();
                    assert_eq!((reveal(&s.says, false), s.pages.len()), (e.ssid.clone().unwrap(), 6));
                }
            }
        }
    }

    /// A frozen signal of another mode: a thread looks through it, and the list appears.
    #[test]
    fn frozen_bluetooth() {
        use rfa_wireless::{ble, example};
        let mut x = Vec::new();
        for i in 0..3 {
            let pdu = example::adv_pdu([0xC0, 0, 0, 0, 0, i], &format!("Lamp {i}"));
            x.extend(example::ble_signal(&pdu, 37, 0.0, 20.0, i as u64 + 1));
        }
        let mut m = Microscope::default();
        let center = (ble::adv_freq(37) - ble::TUNE_OFFSET) as f64;
        m.open_frozen(Some(Frozen::from_samples(&x, RATE, center)), listening(Mode::Bt));
        let f = m.finds.as_mut().unwrap();
        f.all = f.coming.take().unwrap().recv().unwrap();
        let says: Vec<String> = f.all.iter().map(|s| reveal(&s.says, false)).collect();
        assert_eq!(says, ["Lamp 0", "Lamp 1", "Lamp 2"]);
        m.open_find(2);
        m.go(100);
        assert_eq!((m.place, m.step), (2, 5));
    }

    /// A sound is one thing and opens at once. Live, the pages stay while the signal changes.
    #[test]
    fn sound_opens_at_once_and_live() {
        let carrier = Frozen::from_samples(&vec![C32::new(0.5, 0.0); 300_000], 250_000, 7e6);
        let mut m = Microscope::default();
        let l = || Listening::new(Mode::Am, 7e6);
        m.open_frozen(Some(carrier.clone()), l());
        assert_eq!((m.subject.is_some(), &m.error), (true, &None));
        m.empty();
        let now = Instant::now();
        m.live = Some(Live { mode: Mode::Am, coming: None, started: now, next: now });
        let ctx = egui::Context::default();
        while m.subject.is_none() {
            m.follow(&ctx, l(), |_| Some(carrier.clone()));
            std::thread::sleep(Duration::from_millis(5));
        }
        m.go(1);
        m.follow(&ctx, l(), |_| None);
        assert_eq!(m.step, 1);
        // a mode without sound ends it
        m.follow(&ctx, Listening::new(Mode::Bt, 0.0), |_| None);
        assert!(m.live.is_none() && m.error.is_some());
    }

    /// Pager messages are gone when the mode is left, as in the mode itself, also with the window closed.
    #[test]
    fn private_things_are_forgotten() {
        let finds = |mode| Some(Finds { mode, about: String::new(), coming: None, all: vec![explain::pager::pocsag_example().unwrap()] });
        let mut m = Microscope { finds: finds(Mode::Pager), ..Default::default() };
        m.open_find(0);
        m.turn_to(Mode::Pager);
        assert!(m.subject.is_some());
        m.turn_to(Mode::Wfm);
        assert!(m.subject.is_none() && m.finds.is_none());
        // (the window is closed)
        assert!(m.live.is_none() && !m.invite);
    }

    /// What was frozen in one mode isn't shown in the next.
    #[test]
    fn follows_the_mode() {
        let mut m = Microscope::default();
        m.turn_to(Mode::Dab);
        m.show(Mode::Dab);
        let shown = |m: &Microscope| m.example.map(|i| explain::EXAMPLES[i].name);
        assert_eq!(shown(&m), Some("Digital radio (DAB+)"));
        m.turn_to(Mode::Am);
        assert_eq!(shown(&m), Some("AM: a test tone"));
        m.turn_to(Mode::Dab);

        // frozen in DAB+, then to FM: live. And on to ADS-B, and to FM again
        m.empty();
        m.finds = Some(Finds { mode: Mode::Dab, about: String::new(), coming: None, all: vec![explain::dab::example().unwrap()] });
        m.open_find(0);
        for (mode, live) in [(Mode::Wfm, true), (Mode::Adsb, false), (Mode::Off, false), (Mode::Wfm, true)] {
            m.turn_to(mode);
            m.show(mode);
            assert!(m.subject.is_none() && m.finds.is_none() && m.example.is_none() && m.error.is_none());
            assert_eq!((m.live.as_ref().map(|l| l.mode), m.invite), (live.then_some(mode), !live));
        }
        // a frozen Wi-Fi signal goes too
        m.empty();
        let quiet = Frozen::from_samples(&vec![Default::default(); 9000], crate::packets::RATE, 2412e6);
        m.turn_to(Mode::Wifi);
        m.open_frozen(Some(quiet), listening(Mode::Wifi));
        assert!(m.list.is_some());
        m.turn_to(Mode::Dab);
        assert!(m.list.is_none() && m.invite);
    }

    /// Without a signal, or in a mode without signals to take apart, it says so.
    #[test]
    fn nothing_to_freeze() {
        let mut m = Microscope::default();
        m.open_frozen(None, listening(Mode::Bt));
        assert!(m.open && m.error.is_some());
        m.open_frozen(Some(Frozen::from_samples(&[Default::default(); 9], 1000, 0.0)), listening(Mode::Off));
        assert!(m.error.as_ref().unwrap().contains("nothing to take apart"));
    }

    #[test]
    fn every_example_opens() {
        let mut m = Microscope::default();
        for (i, e) in explain::EXAMPLES.iter().enumerate() {
            m.open_example(i);
            assert_eq!(m.error, None, "{}", e.name);
            if let Some(Subject::Story(s)) = &m.subject {
                s.check();
                assert!(s.complete, "{}", e.name);
            }
        }
    }
}
