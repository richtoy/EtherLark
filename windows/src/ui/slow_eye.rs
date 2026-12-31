//! Eye pattern of the SLOW panel: the symbols laid over one another.
//!
//! Levels (FSK, ASK, PM) get one eye with a histogram beside it. A PSK gets an eye each for the two
//! axes of its circle, and the circle itself.

use super::slow::{DIM, EYE, FREQ, GOOD, PHASE, WARN, choose, hz, step, time};
use crate::app::RfaApp;
use crate::slow::eye::{BAUDS, Eye, EyeConfig, Kind, MIN_SYMBOLS, SYMBOLS, Shape};
use crate::slow::{SlowConfig, SlowStatus, WIDTHS};
use eframe::egui::{self, Align2, Color32, FontId, Rect, RichText, Sense, Stroke, pos2, vec2};

const LEVEL: Color32 = Color32::from_rgb(60, 200, 120);
const BARS: usize = 48;

/// Narrowest of the filter widths that lets the signal through. The tones of an FSK add their
/// distance, once that is known.
fn fitting(c: &SlowConfig, e: Option<&Eye>) -> f64 {
    let tones = match e {
        Some(e) if e.found && matches!(c.eye.kind, Kind::Fsk2 | Kind::Fsk4) => e.levels[e.levels.len() - 1] - e.levels[0],
        _ => 0.0,
    };
    let need = c.eye.bandwidth() + tones;
    WIDTHS.into_iter().rev().find(|&w| w >= need * 0.99).unwrap_or(WIDTHS[0])
}

impl RfaApp {
    pub(super) fn slow_eye(&mut self, ui: &mut egui::Ui, s: &SlowStatus) {
        let tall = EYE * self.slow_view.fit[1];
        let c = &mut self.s.slow;
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut c.eye.on, RichText::new("Eye pattern").strong())
                .on_hover_text("Lays the newest symbols over one another. A wide open middle means that they can be told apart. The app must know the kind of signal, its symbol rate and its shaping.");
            if c.eye.on {
                controls(ui, &mut c.eye);
            }
        });
        if !c.eye.on {
            return;
        }
        let eye = s.eye.as_deref();
        let fit = fitting(c, eye);
        if c.width < fit {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(format!("The filter ({}) is narrower than this signal, which can close the eye.", hz(c.width))).color(WARN));
                if ui.button(format!("Set it to {}", hz(fit))).clicked() {
                    c.width = fit;
                }
            });
        }
        let Some(e) = eye else {
            ui.label(RichText::new(if self.running { "Working it out…" } else { "No signal yet" }).weak());
            return;
        };
        if e.i.is_empty() {
            let text = format!("Needs at least {MIN_SYMBOLS} symbols, which take {}. There are {} so far.", time((MIN_SYMBOLS + 2) as f64 / c.eye.baud), e.symbols);
            ui.label(RichText::new(text).weak());
            return;
        }
        figures(ui, c, e);
        if ui.available_width() < 60.0 {
            return;
        }
        ui.horizontal(|ui| {
            let (w, gap) = (ui.available_width(), ui.spacing().item_spacing.x);
            let baud = e.baud;
            if c.eye.kind.phases().is_some() {
                let circle = tall.min(w * 0.36);
                let size = |w| vec2(w, tall);
                let each = (w - circle - 2.0 * gap) / 2.0;
                eye_plot(ui, size(each), "I", FREQ, &e.i, (-1.7, 1.7), &[], "", baud);
                eye_plot(ui, size(each), "Q", PHASE, &e.q, (-1.7, 1.7), &[], "", baud);
                circle_plot(ui, size(circle), e, c.eye.kind.phases().unwrap_or(2));
            } else {
                let d = e.levels[1] - e.levels[0];
                let range = (e.levels[0] - 0.8 * d, e.levels[e.levels.len() - 1] + 0.8 * d);
                let side = (w * 0.24).min(150.0);
                let size = |w| vec2(w, tall);
                eye_plot(ui, size(w - side - gap), if c.eye.kind.unit().is_empty() { "Eye" } else { "" }, FREQ, &e.i, range, &e.levels, c.eye.kind.unit(), baud);
                histogram(ui, size(side), e, range);
            }
        });
    }
}

fn controls(ui: &mut egui::Ui, c: &mut EyeConfig) {
    egui::ComboBox::from_id_salt("eye-kind").selected_text(c.kind.label()).width(105.0).show_ui(ui, |ui| {
        for k in Kind::ALL {
            ui.selectable_value(&mut c.kind, k, k.label()).on_hover_text(k.about());
        }
    });
    ui.label("Symbols/s");
    ui.add(egui::DragValue::new(&mut c.baud).speed(0.005).range(BAUDS).max_decimals(5))
        .on_hover_text("Need not be exact: the app looks for the true rate up to 2 % either side. WSPR sends 1.4648 per second.");
    ui.label("Shaping");
    egui::ComboBox::from_id_salt("eye-shape").selected_text(c.shape.label()).width(140.0).show_ui(ui, |ui| {
        for k in Shape::ALL {
            ui.selectable_value(&mut c.shape, k, k.label());
        }
    });
    match c.shape {
        Shape::Hard => {}
        Shape::Gauss => {
            ui.label("BT");
            ui.add(egui::DragValue::new(&mut c.bt).speed(0.005).range(0.2..=2.0).max_decimals(2))
                .on_hover_text("Bandwidth of the sender's Gaussian filter × duration of a symbol. Smaller is rounder.");
        }
        Shape::RootRaised | Shape::Raised => {
            ui.label("Roll-off");
            ui.add(egui::DragValue::new(&mut c.rolloff).speed(0.005).range(0.05..=1.0).max_decimals(2))
                .on_hover_text("How much wider the signal is than the least it could be: 0.35 is 35 %.");
        }
    }
    ui.checkbox(&mut c.filter, "Receive filter").on_hover_text("On: the filter that belongs to the shaping, which removes the most noise and opens the eye. Off: the signal as it comes, only through the filter above. Good for time signals, whose pulses are shorter than a second.");
    ui.label("Newest");
    let mut n = c.symbols as f64;
    choose(ui, "eye-symbols", &mut n, &SYMBOLS.map(|n| n as f64), |n| format!("{n} symbols"));
    c.symbols = n as usize;
}

fn figures(ui: &mut egui::Ui, c: &SlowConfig, e: &Eye) {
    let k = &c.eye;
    ui.horizontal_wrapped(|ui| {
        if e.found {
            ui.label(RichText::new(format!("Eye {:.0} % open", e.opening * 100.0)).color(if e.opening > 0.3 { GOOD } else { WARN }).strong())
                .on_hover_text("Free part of the distance between neighbours in the middle of the eye, for the worst symbols.");
        } else {
            ui.label(RichText::new("No clear symbols: this may be noise").color(WARN).strong())
                .on_hover_text("With these settings the values don't stand apart better than noise would. Check the kind of signal, the symbol rate and the filter's place and width.");
        }
        ui.label(format!("SNR {:.0} dB", e.snr_db)).on_hover_text("Strength of the symbols over their scatter, after the receive filter. With few symbols or a poor signal it reads too high.");
        ui.label(format!("{} symbols, {:.4}/s", e.symbols, e.baud));
        let place = format!("{} {:+.3} Hz, {:+.2} Hz/min", if matches!(k.kind, Kind::Fsk2 | Kind::Fsk4) { "middle" } else { "carrier" }, e.offset, e.drift);
        let r = ui.label(place);
        if k.kind.differential() {
            r.on_hover_text(format!("A differential signal looks the same with a carrier {} beside it: it may be that one.", hz(k.baud / k.kind.phases().unwrap_or(2) as f64)));
        }
    });
    let wanted = k.symbols;
    if e.symbols < wanted {
        ui.label(RichText::new(format!("{wanted} symbols take {}; these are all there are so far.", time(wanted as f64 / k.baud))).weak().small());
    }
    let share = |n: usize| format!("{:.0} %", 100.0 * n as f64 / e.symbols.max(1) as f64);
    if !e.levels.is_empty() {
        let unit = k.kind.unit();
        let one = |l: f64, n: usize| match unit {
            "Hz" => format!("{:+.3} Hz ({})", e.offset + l, share(n)),
            "°" => format!("{l:+.0}° ({})", share(n)),
            // amplitudes: relative to the strongest
            _ => format!("{:.0} % ({})", 100.0 * l / e.levels[e.levels.len() - 1], share(n)),
        };
        let all: Vec<String> = e.levels.iter().zip(&e.counts).map(|(&l, &n)| one(l, n)).collect();
        let name = match unit {
            "Hz" => format!("Tones, {} apart", hz(((e.levels[1] - e.levels[0]) * 1000.0).round() / 1000.0)),
            "°" => "Phases".into(),
            _ => "Levels".into(),
        };
        ui.label(RichText::new(format!("{name}: {}", all.join("   "))).small()).on_hover_text("In brackets: how many of the symbols");
    }
}

/// Frame, heading and level lines. Returns the painter and where a value lies.
fn frame(ui: &mut egui::Ui, size: egui::Vec2, name: &str, range: (f64, f64)) -> (egui::Painter, Rect, impl Fn(f64) -> f32 + use<>) {
    let (rect, _) = ui.allocate_exact_size(vec2(size.x.max(20.0), size.y), Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 0.0, Color32::from_gray(18));
    p.text(rect.left_top() + vec2(5.0, 3.0), Align2::LEFT_TOP, name, FontId::proportional(12.0), DIM);
    let inner = Rect::from_min_max(rect.min, pos2(rect.right(), rect.bottom() - 16.0));
    (p, inner, move |v: f64| inner.bottom() - ((v - range.0) / (range.1 - range.0)) as f32 * inner.height())
}

#[allow(clippy::too_many_arguments)]
fn eye_plot(ui: &mut egui::Ui, size: egui::Vec2, name: &str, color: Color32, traces: &[Vec<f32>], range: (f64, f64), levels: &[f64], unit: &str, baud: f64) {
    let (p, rect, y_of) = frame(ui, size, name, range);
    let font = FontId::monospace(10.0);
    let clip = p.with_clip_rect(rect);
    let grid = Stroke::new(1.0, Color32::from_gray(50));
    // the symbol's middle, and those of its neighbours at the edges
    clip.vline(rect.center().x, rect.y_range(), grid);
    for (x, at, text) in [
        (rect.left() + 3.0, Align2::LEFT_TOP, format!("-{}", time(1.0 / baud))),
        (rect.center().x, Align2::CENTER_TOP, "0".into()),
        (rect.right() - 3.0, Align2::RIGHT_TOP, format!("+{}", time(1.0 / baud))),
    ] {
        p.text(pos2(x, rect.bottom() + 2.0), at, text, font.clone(), DIM);
    }
    if !unit.is_empty() {
        let st = step(range.1 - range.0, 8.0);
        let digits = (-st.log10().floor()).max(0.0) as usize;
        for i in (range.0 / st).ceil() as i64..=(range.1 / st).floor() as i64 {
            let v = i as f64 * st;
            clip.hline(rect.x_range(), y_of(v), grid);
            clip.text(pos2(rect.left() + 3.0, y_of(v)), Align2::LEFT_BOTTOM, format!("{v:+.digits$} {unit}"), font.clone(), DIM);
        }
    }
    for &l in levels {
        clip.hline(rect.x_range(), y_of(l), Stroke::new(1.0, LEVEL.gamma_multiply(0.45)));
    }
    // many traces: each fainter, so that the often used ways stand out
    let line = Stroke::new(1.0, color.gamma_multiply((14.0 / traces.len() as f32).sqrt().clamp(0.2, 0.7)));
    for t in traces {
        let n = (t.len() - 1) as f32;
        let points = t.iter().enumerate().map(|(i, &v)| pos2(rect.left() + i as f32 / n * rect.width(), y_of(v as f64))).collect();
        clip.add(egui::Shape::line(points, line));
    }
}

/// How often each value occurs in the middle of the eye, at the same height as there.
fn histogram(ui: &mut egui::Ui, size: egui::Vec2, e: &Eye, range: (f64, f64)) {
    let (p, rect, y_of) = frame(ui, size, "Middle", range);
    let mut bars = [0usize; BARS];
    for v in &e.values {
        let k = (v.re as f64 - range.0) / (range.1 - range.0) * BARS as f64;
        if (0.0..BARS as f64).contains(&k) {
            bars[k as usize] += 1;
        }
    }
    let most = bars.iter().copied().max().unwrap_or(1).max(1) as f32;
    let tall = rect.height() / BARS as f32;
    for (k, &n) in bars.iter().enumerate().filter(|b| *b.1 > 0) {
        let y = rect.bottom() - k as f32 * tall;
        p.rect_filled(Rect::from_min_max(pos2(rect.left(), y - tall), pos2(rect.left() + n as f32 / most * rect.width() * 0.95, y)), 0.0, FREQ.gamma_multiply(0.7));
    }
    for &l in &e.levels {
        p.hline(rect.x_range(), y_of(l), Stroke::new(1.0, LEVEL.gamma_multiply(0.45)));
    }
}

/// The symbols on the circle of phases, the newest brightest.
fn circle_plot(ui: &mut egui::Ui, size: egui::Vec2, e: &Eye, phases: usize) {
    let (p, rect, _) = frame(ui, size, "Phase and strength", (-1.0, 1.0));
    let r = rect.width().min(rect.height()) / 2.0;
    let at = |x: f32, y: f32| rect.center() + vec2(x, -y) * (r / 1.7);
    let grid = Stroke::new(1.0, Color32::from_gray(50));
    p.hline(rect.x_range(), rect.center().y, grid);
    p.vline(rect.center().x, rect.y_range(), grid);
    p.circle_stroke(rect.center(), r / 1.7, grid);
    for c in 0..phases {
        let z = crate::slow::eye::point(c, phases);
        p.circle_stroke(at(z.re, z.im), 5.0, Stroke::new(1.0, LEVEL.gamma_multiply(0.8)));
    }
    let n = e.values.len().max(1) as f32;
    for (k, v) in e.values.iter().enumerate() {
        p.circle_filled(at(v.re, v.im), 2.0, FREQ.gamma_multiply(0.3 + 0.7 * (k + 1) as f32 / n));
    }
}
