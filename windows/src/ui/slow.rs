//! SLOW panel (right side): fine waterfall, the strongest line, phase and frequency over time.
//!
//! The waterfall and the plots show the same signal: a click in the waterfall puts the filter
//! there, and the plots show what passes it. All comes from the engine's snapshot `self.slow`.

use super::colormap;
use crate::app::RfaApp;
use crate::settings::{ColorMap, SourceKind};
use crate::slow::{self, COLUMNS, PLOT_TIMES, PRESETS, RESOLUTIONS, ROWS, SPANS, SlowStatus, TRACK_TIMES, WIDTHS};
use crate::ui::freq::parse_frequency;
use eframe::egui::{self, Align2, Color32, ColorImage, FontId, Rect, RichText, Sense, Stroke, TextureHandle, TextureOptions, pos2, vec2};

pub(super) const GOOD: Color32 = Color32::from_rgb(46, 157, 87);
pub(super) const WARN: Color32 = Color32::from_rgb(208, 138, 0);
pub(super) const PHASE: Color32 = Color32::from_rgb(110, 170, 240);
pub(super) const FREQ: Color32 = Color32::from_rgb(242, 190, 70);
pub(super) const DIM: Color32 = Color32::from_gray(150);

/// What the panel itself remembers.
#[derive(Default)]
pub struct View {
    texture: Option<TextureHandle>,
    /// what the picture was made of: number of rows, time of the last, span, colours
    made_of: Option<(usize, u64, u64, ColorMap)>,
    freq: String,
    true_freq: String,
    /// what the pictures' heights are multiplied with, so that all fit the window: for the part
    /// with the waterfall, and the one with the eye and the plots
    pub(super) fit: [f32; 2],
    /// height of everything in them that isn't a picture, as it was last time
    texts: [f32; 2],
}

/// Heights of the pictures at a fit of 1.
const WATERFALL: f32 = 330.0;
pub(super) const EYE: f32 = 240.0;
const PLOT: f32 = 128.0;
/// Smaller than this they say nothing (the panel then scrolls); larger, and they only fill space.
const FIT: std::ops::RangeInclusive<f32> = 0.45..=2.5;
/// From this width on, the two parts stand side by side.
const WIDE: f32 = 1000.0;
/// With an eye pattern and less room than this, only the plot that suits its signal is shown.
const TIGHT: f32 = 0.8;

/// "0.5 Hz", "20 mHz".
pub(super) fn hz(v: f64) -> String {
    if v < 0.1 { format!("{} mHz", (v * 1e4).round() / 10.0) } else { format!("{v} Hz") }
}

pub(super) fn time(s: f64) -> String {
    if s >= 3600.0 {
        format!("{} h", (s / 360.0).round() / 10.0)
    } else if s >= 60.0 {
        format!("{} min", (s / 6.0).round() / 10.0)
    } else {
        format!("{} s", (s * 10.0).round() / 10.0)
    }
}

/// A step of 1, 2 or 5 × 10ⁿ that gives about `n` lines over `range`.
pub(super) fn step(range: f64, n: f64) -> f64 {
    let raw = (range / n).max(1e-9);
    let p = 10f64.powf(raw.log10().floor());
    [1.0, 2.0, 5.0, 10.0].into_iter().map(|m| m * p).find(|&s| s >= raw * 0.999).unwrap_or(10.0 * p)
}

fn time_step(range: f64) -> f64 {
    [5.0, 10.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0, 3600.0].into_iter().find(|s| range / s <= 7.0).unwrap_or(7200.0)
}

pub(super) fn choose(ui: &mut egui::Ui, id: &str, value: &mut f64, all: &[f64], text: impl Fn(f64) -> String) {
    egui::ComboBox::from_id_salt(id).selected_text(text(*value)).width(82.0).show_ui(ui, |ui| {
        for &v in all {
            ui.selectable_value(value, v, text(v));
        }
    });
}

impl RfaApp {
    pub fn slow_panel(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        let taken = self.slow.take();
        let empty = SlowStatus::default();
        let s = taken.as_ref().unwrap_or(&empty);
        self.slow_tuning(ui);
        self.slow_state(ui, s);
        ui.separator();
        // The pictures share what the texts leave of the height that can be seen. (Not
        // available_height: in a scrolling panel that has no end.)
        let has_eye = self.s.slow.eye.on && s.eye.as_ref().is_some_and(|e| !e.i.is_empty());
        let eye = if has_eye { EYE } else { 0.0 };
        let top = ui.cursor().top();
        let room = ui.clip_rect().bottom() - ui.clip_rect().top() - (top - ui.min_rect().top()) - 4.0;
        let wide = ui.available_width() >= WIDE;
        let texts = self.slow_view.texts;
        let fit = |plots: usize| {
            let lower = eye + plots as f32 * PLOT;
            let f = if wide {
                [(room - texts[0]) / WATERFALL, (room - texts[1]) / lower.max(1.0)]
            } else {
                [(room - texts[0] - texts[1]) / (WATERFALL + lower); 2]
            };
            f.map(|f| f.clamp(*FIT.start(), *FIT.end()))
        };
        let mut shown = self.s.slow.plots;
        let count = |shown: &[bool; 3]| shown.iter().filter(|p| **p).count();
        if has_eye && count(&shown) > 1 && fit(count(&shown))[1] < TIGHT {
            let best = self.s.slow.eye.kind.plot();
            let keep = if shown[best] { best } else { shown.iter().position(|p| *p).unwrap_or(0) };
            shown = std::array::from_fn(|k| k == keep);
        }
        self.slow_view.fit = fit(count(&shown));
        let pictures = [WATERFALL * self.slow_view.fit[0], (eye + count(&shown) as f32 * PLOT) * self.slow_view.fit[1]];
        let used = if wide {
            ui.columns(2, |c| {
                self.slow_waterfall(&mut c[0], s);
                c[0].separator();
                self.slow_line(&mut c[0], s);
                self.slow_calibration(&mut c[0], s);
                self.slow_eye(&mut c[1], s);
                self.slow_plots(&mut c[1], s, shown);
                [c[0].cursor().top() - top, c[1].cursor().top() - top]
            })
        } else {
            self.slow_waterfall(ui, s);
            ui.separator();
            self.slow_line(ui, s);
            let middle = ui.cursor().top();
            self.slow_eye(ui, s);
            self.slow_plots(ui, s, shown);
            self.slow_calibration(ui, s);
            [middle - top, ui.cursor().top() - middle]
        };
        self.slow = taken;
        let texts: [f32; 2] = std::array::from_fn(|k| used[k] - pictures[k]);
        if (0..2).any(|k| (texts[k] - self.slow_view.texts[k]).abs() > 0.5) {
            self.slow_view.texts = texts;
            ui.ctx().request_repaint();
        }
    }

    fn slow_tuning(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Slow signals").size(18.0).strong());
            ui.label(RichText::new(format!("{:.3} kHz ± 150 Hz", self.s.slow.freq as f64 / 1e3)).weak());
        });
        let mut tune = None;
        ui.horizontal_wrapped(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.slow_view.freq).hint_text("e.g. 77.5 kHz").desired_width(110.0));
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.button("Tune").clicked() || enter {
                tune = parse_frequency(&self.slow_view.freq);
            }
            for (name, f, about) in PRESETS {
                let text = format!("{:.1} kHz: {about}", f as f64 / 1e3);
                if ui.selectable_label(f == self.s.slow.freq, name).on_hover_text(text).clicked() {
                    tune = Some(f);
                }
            }
        });
        if let Some(f) = tune {
            self.s.slow.offset = 0.0;
            self.set_channel(f);
        }
    }

    fn slow_state(&self, ui: &mut egui::Ui, s: &SlowStatus) {
        let (center, rate) = (self.s.source.frequency as f64, self.s.source.sample_rate as f64);
        if !self.running {
            ui.label(RichText::new("Press Start to receive.").color(WARN));
        } else if (self.s.slow.freq as f64 - center).abs() + slow::HALF_BAND >= rate / 2.0 {
            let text = format!("This frequency is outside the {}: it holds {:.1} to {:.1} kHz.", if self.s.source.kind == SourceKind::File { "recording" } else { "received band" }, (center - rate / 2.0) / 1e3, (center + rate / 2.0) / 1e3);
            ui.label(RichText::new(text).color(WARN));
        } else {
            let more = if s.busy { " Working through the earlier signal…" } else { "" };
            ui.label(RichText::new(format!("Received {}.{more} Changes here also apply to what was received before.", time(s.now.floor()))).weak().small());
        }
    }

    fn slow_waterfall(&mut self, ui: &mut egui::Ui, s: &SlowStatus) {
        let c = &mut self.s.slow;
        ui.horizontal_wrapped(|ui| {
            ui.label("Width");
            choose(ui, "slow-span", &mut c.span, &SPANS, hz);
            ui.label("Resolution");
            let auto = c.span;
            let mut all = vec![0.0];
            all.extend(RESOLUTIONS);
            choose(ui, "slow-res", &mut c.resolution, &all, |r| {
                if r > 0.0 { hz(r) } else { format!("auto ({})", hz(slow::SlowConfig { span: auto, resolution: 0.0, ..Default::default() }.res())) }
            });
            let (long, every) = c.row_time();
            ui.label(RichText::new(format!("{} per row", time(long))).weak()).on_hover_text(format!("Each row covers {} of signal, and there is a new one every {}", time(long), time(every)));
        });
        self.slow_picture(ui.ctx(), s);
        let left = 58.0;
        let (all, resp) = ui.allocate_exact_size(vec2(ui.available_width(), WATERFALL * self.slow_view.fit[0]), Sense::click());
        let rect = Rect::from_min_max(pos2(all.left() + left, all.top()), pos2(all.right() - 4.0, all.bottom() - 20.0));
        let p = ui.painter_at(all);
        p.rect_filled(rect, 0.0, Color32::BLACK);
        let c = &mut self.s.slow;
        if let (Some(t), false) = (&self.slow_view.texture, s.rows.is_empty()) {
            p.image(t.id(), rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        } else {
            let text = if self.running { "The first row is being received…" } else { "No signal yet" };
            p.text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(14.0), DIM);
        }
        let font = FontId::monospace(11.0);
        let x_of = |f: f64| rect.left() + ((f / c.span + 0.5) as f32) * rect.width();
        let f_at = |x: f32| (((x - rect.left()) / rect.width()) as f64 - 0.5) * c.span;
        // frequency scale: Hz from the tuned one
        let st = step(c.span, 8.0);
        let digits = (-st.log10().floor()).max(0.0) as usize;
        for i in (-c.span / 2.0 / st).ceil() as i64..=(c.span / 2.0 / st).floor() as i64 {
            let f = i as f64 * st;
            p.line_segment([pos2(x_of(f), rect.bottom()), pos2(x_of(f), rect.bottom() + 4.0)], Stroke::new(1.0, DIM));
            let at = if x_of(f) > rect.right() - 12.0 { Align2::RIGHT_TOP } else { Align2::CENTER_TOP };
            p.text(pos2(x_of(f), rect.bottom() + 5.0), at, format!("{f:+.digits$}"), font.clone(), DIM);
        }
        p.text(pos2(all.left(), rect.bottom() + 5.0), Align2::LEFT_TOP, "Hz", font.clone(), DIM);
        // time scale: newest at the top
        let every = c.row_time().1;
        let tall = every * ROWS as f64;
        let st = time_step(tall);
        for i in 0..=(tall / st) as i64 {
            let y = rect.top() + (i as f64 * st / tall) as f32 * rect.height();
            let text = if i == 0 { "now".into() } else { format!("-{}", time(i as f64 * st)) };
            let at = if i == 0 { Align2::RIGHT_TOP } else { Align2::RIGHT_CENTER };
            p.text(pos2(rect.left() - 5.0, y), at, text, font.clone(), DIM);
        }
        // the filter
        let clip = p.with_clip_rect(rect);
        for f in [c.offset - c.width / 2.0, c.offset + c.width / 2.0] {
            clip.vline(x_of(f), rect.y_range(), Stroke::new(1.0, Color32::from_white_alpha(130)));
        }
        if let Some(m) = resp.hover_pos().filter(|m| rect.contains(*m)) {
            let f = f_at(m.x);
            clip.vline(m.x, rect.y_range(), Stroke::new(1.0, Color32::from_white_alpha(60)));
            let ago = (m.y - rect.top()) as f64 / rect.height() as f64 * tall;
            let text = format!("{:.3} Hz ({f:+.3})\n{} ago\nClick: put the filter here", c.freq as f64 + f, time(ago));
            if resp.clicked() {
                // half a pixel is as good as it gets
                let unit = (c.span / rect.width() as f64 / 2.0).max(0.0001);
                c.offset = (f / unit).round() * unit;
            }
            resp.on_hover_text_at_pointer(text);
        }
    }

    /// Paints the rows into the texture, newest at the top, if there are other ones than last time.
    fn slow_picture(&mut self, ctx: &egui::Context, s: &SlowStatus) {
        let Some(last) = s.rows.back() else { return };
        let map = self.s.display.colormap;
        let key = (s.rows.len(), last.at.to_bits(), s.span.to_bits(), map);
        if self.slow_view.made_of == Some(key) {
            return;
        }
        // colours from a little under the middle level to the strongest
        let mut some: Vec<f32> = s.rows.iter().flat_map(|r| r.db.iter().step_by(7).copied()).collect();
        let m = some.len() / 2;
        let mid = *some.select_nth_unstable_by(m, f32::total_cmp).1;
        let top = s.rows.iter().flat_map(|r| &r.db).copied().fold(f32::MIN, f32::max);
        let (lo, range) = (mid - 4.0, (top - mid + 4.0).max(20.0));
        let table = colormap::build(map);
        let mut px = vec![Color32::BLACK; COLUMNS * ROWS];
        for (r, line) in s.rows.iter().rev().zip(px.chunks_mut(COLUMNS)) {
            for (o, v) in line.iter_mut().zip(&r.db) {
                *o = table[((v - lo) / range * 255.0).clamp(0.0, 255.0) as usize];
            }
        }
        let img = ColorImage::new([COLUMNS, ROWS], px);
        match &mut self.slow_view.texture {
            Some(t) => t.set(img, TextureOptions::LINEAR),
            None => self.slow_view.texture = Some(ctx.load_texture("slow", img, TextureOptions::LINEAR)),
        }
        self.slow_view.made_of = Some(key);
    }

    fn slow_line(&mut self, ui: &mut egui::Ui, s: &SlowStatus) {
        let c = &mut self.s.slow;
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Strongest line").strong()).on_hover_text("Near the filter: within the ± given below");
            let Some(l) = s.line else {
                ui.label(RichText::new("none found yet").weak());
                return;
            };
            ui.label(RichText::new(format!("{:.3} Hz", c.freq as f64 + l.offset)).monospace().color(GOOD));
            ui.label(format!("{:+.3} Hz, {:.0} dBFS, SNR {:.0} dB", l.offset, l.level_db, l.snr_db));
            if let Some(d) = l.drift {
                ui.label(format!("drift {:+.2} Hz/min", d)).on_hover_text("From the last two to three measuring times. On shortwave this is mostly the moving ionosphere.");
            }
            if ui.button("Filter on it").on_hover_text("Move the filter's centre to this line").clicked() {
                c.offset = (l.offset * 1000.0).round() / 1000.0;
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Filter at");
            ui.add(egui::DragValue::new(&mut c.offset).speed(0.01).range(-slow::HALF_BAND..=slow::HALF_BAND).max_decimals(4).suffix(" Hz"));
            ui.label("width");
            choose(ui, "slow-width", &mut c.width, &WIDTHS, hz);
            ui.checkbox(&mut c.track, "Follow drift").on_hover_text("Takes the slow wandering of the strongest line out of the plots, so that only its symbols stay. Needs a line that is always there: a signal that hops between tones is better without.");
            ui.label("measured over");
            choose(ui, "slow-time", &mut c.track_s, &TRACK_TIMES, time);
            ui.label("within ±");
            ui.add(egui::DragValue::new(&mut c.capture).speed(0.05).range(0.1..=50.0).max_decimals(2).suffix(" Hz"));
        });
    }

    /// `shown`: the plots there is room for, out of those that are switched on.
    fn slow_plots(&mut self, ui: &mut egui::Ui, s: &SlowStatus, shown: [bool; 3]) {
        let tall = PLOT * self.slow_view.fit[1];
        let c = &mut self.s.slow;
        ui.horizontal_wrapped(|ui| {
            ui.label("Show");
            choose(ui, "slow-plot", &mut c.plot_s, &PLOT_TIMES, time);
            let real = c.plot_time();
            if real < c.plot_s * 0.99 {
                ui.label(RichText::new(format!("(at this filter width at most {})", time(real))).weak());
            }
            for (k, name) in ["Phase", "Frequency", "Level"].into_iter().enumerate() {
                let hidden = c.plots[k] && !shown[k];
                let text = if hidden { RichText::new(name).weak().strikethrough() } else { RichText::new(name) };
                let r = ui.selectable_label(shown[k], text);
                if r.clicked() {
                    // a click on one that has no room: that one instead of the others
                    c.plots = if hidden { std::array::from_fn(|j| j == k) } else { std::array::from_fn(|j| c.plots[j] ^ (j == k)) };
                }
                if hidden {
                    r.on_hover_text("No room for this one beside the eye pattern: enlarge the window, or click to see it instead of the other");
                }
            }
            ui.checkbox(&mut c.unwrap, "One line").on_hover_text("The phase. On: a steady slope is taken out, so that symbols stand out. Off: as it is, folded into ±180°");
            if let Some(r) = s.phase_rms {
                ui.label(format!("Unrest {r:.0}°")).on_hover_text("Unrest of the phase, rms: what is left after a steady slope. Below about 30° a carrier is clean enough to tell two or four phases apart.");
            }
        });
        let span = c.plot_time();
        let newest = s.points.last().map_or(0.0, |p| p.at);
        let fold = !c.unwrap;
        let wrap = |d: f64| (d + 180.0).rem_euclid(360.0) - 180.0;
        // one line: without its steady slope, which is only a frequency that the filter's centre
        // isn't quite on, and would leave the symbols too small to see
        let n = s.points.len().max(1) as f64;
        let (t0, p0) = s.points.iter().fold((0.0, 0.0), |m, p| (m.0 + p.at / n, m.1 + p.phase / n));
        let (a, b) = s.points.iter().fold((0.0, 0.0), |m, p| (m.0 + (p.at - t0) * (p.phase - p0), m.1 + (p.at - t0).powi(2)));
        let slope = if b > 0.0 { a / b } else { 0.0 };
        let phase: Vec<(f64, f64)> = s.points.iter().map(|p| (p.at - newest, if fold { wrap(p.phase) } else { p.phase - p0 - slope * (p.at - t0) })).collect();
        if shown[0] {
            plot(ui, tall, "Phase", "°", PHASE, &phase, span, if fold { Range::Fixed(-180.0, 180.0) } else { Range::AtLeast(90.0) });
        }
        let freq: Vec<(f64, f64)> = s.points.iter().map(|p| (p.at - newest, p.offset)).collect();
        if shown[1] {
            plot(ui, tall, "Frequency", " Hz", FREQ, &freq, span, Range::AtLeast(c.width / 2.0));
        }
        let level: Vec<(f64, f64)> = s.points.iter().map(|p| (p.at - newest, p.db as f64)).collect();
        if shown[2] {
            plot(ui, tall, "Level", " dB", DIM, &level, span, Range::AtLeast(10.0));
        }
        let late = (s.now - newest).max(0.0);
        if !s.points.is_empty() && late > 1.0 {
            ui.label(RichText::new(format!("The plots run {} behind: that long the filter{} needs.", time(late.round()), if c.track { " and the drift measurement" } else { "" })).weak().small());
        }
    }

    fn slow_calibration(&mut self, ui: &mut egui::Ui, s: &SlowStatus) {
        ui.collapsing("Receiver's own frequency error", |ui| {
            let c = &mut self.s.slow;
            ui.horizontal_wrapped(|ui| {
                ui.label("It reads too high by");
                ui.add(egui::DragValue::new(&mut c.error_ppm).speed(0.001).range(-200.0..=200.0).max_decimals(4).suffix(" ppm"));
                if ui.button("Zero").clicked() {
                    c.error_ppm = 0.0;
                }
            });
            ui.label(RichText::new("To measure it, tune to a carrier whose frequency is known, such as DCF77 on 77.5 kHz or a time signal on 5 or 10 MHz.").weak());
            ui.horizontal_wrapped(|ui| {
                ui.label("The line above is really at");
                ui.add(egui::TextEdit::singleline(&mut self.slow_view.true_freq).hint_text(format!("{} Hz", c.freq)).desired_width(120.0));
                let typed = self.slow_view.true_freq.trim();
                let f = if typed.is_empty() { Some(c.freq) } else { parse_frequency(typed) };
                let ppm = f.zip(s.line).map(|(f, l)| slow::error_for(c.freq, l.offset, c.error_ppm, f as f64));
                let ok = ppm.is_some_and(|p| p.abs() <= 200.0);
                if ui.add_enabled(ok, egui::Button::new("Correct")).on_disabled_hover_text("Needs a line near the filter and its true frequency").clicked() {
                    c.error_ppm = ppm.unwrap_or(0.0);
                }
            });
        });
    }
}

enum Range {
    Fixed(f64, f64),
    /// fits the values, but shows at least this much
    AtLeast(f64),
}

/// A line over time: `points` are (seconds before the newest, value).
#[allow(clippy::too_many_arguments)]
fn plot(ui: &mut egui::Ui, tall: f32, name: &str, unit: &str, color: Color32, points: &[(f64, f64)], span: f64, range: Range) {
    let (all, resp) = ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::hover());
    let rect = Rect::from_min_max(pos2(all.left() + 58.0, all.top() + 4.0), pos2(all.right() - 4.0, all.bottom() - 18.0));
    let p = ui.painter_at(all);
    p.rect_filled(rect, 0.0, Color32::from_gray(18));
    let font = FontId::monospace(11.0);
    let (lo, hi) = match range {
        Range::Fixed(a, b) => (a, b),
        Range::AtLeast(w) => {
            let (a, b) = points.iter().fold((f64::MAX, f64::MIN), |r, p| (r.0.min(p.1), r.1.max(p.1)));
            let (a, b) = if a > b { (0.0, 0.0) } else { (a, b) };
            let half = ((b - a) * 0.55).max(w / 2.0);
            ((a + b) / 2.0 - half, (a + b) / 2.0 + half)
        }
    };
    let x_of = |t: f64| rect.right() + (t / span) as f32 * rect.width();
    let y_of = |v: f64| rect.bottom() - ((v - lo) / (hi - lo)) as f32 * rect.height();
    let st = if hi - lo == 360.0 { 90.0 } else { step(hi - lo, 4.0) };
    let digits = (-st.log10().floor()).max(0.0) as usize;
    let grid = Stroke::new(1.0, Color32::from_gray(45));
    for i in (lo / st).ceil() as i64..=(hi / st).floor() as i64 {
        let v = i as f64 * st;
        p.hline(rect.x_range(), y_of(v), grid);
        p.text(pos2(rect.left() - 5.0, y_of(v)), Align2::RIGHT_CENTER, format!("{v:.digits$}"), font.clone(), DIM);
    }
    let st = time_step(span);
    for i in 0..=(span / st) as i64 {
        let t = -(i as f64) * st;
        p.vline(x_of(t), rect.y_range(), grid);
        let (at, text) = if i == 0 { (Align2::RIGHT_TOP, "0".to_string()) } else { (Align2::CENTER_TOP, format!("-{}", time(-t))) };
        p.text(pos2(x_of(t), rect.bottom() + 3.0), at, text, font.clone(), DIM);
    }
    let clip = p.with_clip_rect(rect);
    let stroke = Stroke::new(1.4, color);
    // a folded phase that jumps from +180 to -180 did not move: no line there
    let jump = matches!(range, Range::Fixed(..)).then_some((hi - lo) / 2.0);
    for w in points.windows(2) {
        if jump.is_none_or(|j| (w[1].1 - w[0].1).abs() < j) {
            clip.line_segment([pos2(x_of(w[0].0), y_of(w[0].1)), pos2(x_of(w[1].0), y_of(w[1].1))], stroke);
        }
    }
    let title = ui.painter().layout_no_wrap(format!("{name} ({})", unit.trim()), FontId::proportional(12.0), color);
    let at = rect.left_top() + vec2(6.0, 4.0);
    p.rect_filled(Rect::from_min_size(at, title.size()).expand(2.0), 2.0, Color32::from_black_alpha(190));
    p.galley(at, title, color);
    if let Some(m) = resp.hover_pos().filter(|m| rect.contains(*m)) {
        let t = (m.x - rect.right()) as f64 / rect.width() as f64 * span;
        let near = points.get(points.partition_point(|p| p.0 < t).min(points.len().saturating_sub(1)));
        if let Some(q) = near {
            clip.vline(x_of(q.0), rect.y_range(), Stroke::new(1.0, Color32::from_white_alpha(70)));
            clip.circle_filled(pos2(x_of(q.0), y_of(q.1)), 3.0, color);
            resp.on_hover_text_at_pointer(format!("{:.*}{unit}, {} before the newest", if unit == " Hz" { 4 } else { 1 }, q.1, time(-q.0)));
        }
    }
}
