//! BALLOON panel (right side): what is received, a map with the flights, everything the selected balloon says, its
//! measurements against height, and a table of all balloons.
//!
//! Everything comes from `self.balloon`, the engine's snapshot ([`SondeStatus`]).

use super::layout::plot_height;
use super::map::Map;
use super::wireless::{ago, hdr, mono};
use crate::adsb::cpr::distance_bearing;
use crate::app::RfaApp;
use crate::engine::Cmd;
use crate::settings::SourceKind;
use crate::sonde::{LOST_S, PARTS, Point, Sonde, SondeStatus};
use eframe::egui::{self, Align2, Color32, FontId, Rect, RichText, Sense, Stroke, pos2, vec2};

const WARN: Color32 = Color32::from_rgb(208, 138, 0);
const TEMPERATURE: Color32 = Color32::from_rgb(240, 110, 90);
const HUMIDITY: Color32 = Color32::from_rgb(90, 170, 240);

/// Colour by height: brown on the ground, through green and blue to violet at 35 km.
fn height_color(alt: f64) -> Color32 {
    egui::ecolor::Hsva::new(0.09 + 0.71 * (alt as f32 / 35_000.0).clamp(0.0, 1.0), 0.75, 0.95, 1.0).into()
}

fn km(alt: f64) -> String {
    format!("{:.2} km", alt / 1000.0)
}

/// How high above the horizon it stands, degrees. The Earth drops by d²/2R over a distance.
fn elevation(distance_km: f64, alt: f64) -> f64 {
    let drop = distance_km * distance_km / (2.0 * 6371.0);
    (alt / 1000.0 - drop).atan2(distance_km).to_degrees()
}

/// What it is doing, in one word.
fn phase(s: &Sonde) -> &'static str {
    match s.now.climb {
        _ if s.now.position.is_none() => "no position yet",
        Some(c) if c > 1.0 => "rising",
        Some(c) if c < -1.0 && s.burst() => "burst, falling",
        Some(c) if c < -1.0 => "falling",
        Some(_) if s.alt().is_some_and(|a| a < 500.0) => "on or near the ground",
        _ => "floating",
    }
}

fn model(s: &Sonde) -> String {
    format!("{} {}", s.now.maker, s.now.model)
}

impl RfaApp {
    /// Names for the spectrum: (Hz, name, heard now).
    pub fn balloon_labels(&self) -> Vec<(f64, String, bool)> {
        let Some(s) = &self.balloon else { return Vec::new() };
        // (those of hours ago would only be in the way)
        s.sondes.iter().filter(|b| s.now - b.last < 600.0).map(|b| (b.freq, b.name(), s.now - b.last < LOST_S)).collect()
    }

    /// Selects the balloon that sends at or near `f`.
    pub fn pick_balloon(&mut self, f: u64) {
        let Some(s) = &self.balloon else { return };
        let off = |b: &Sonde| (b.freq - f as f64).abs();
        if let Some(b) = s.sondes.iter().filter(|b| off(b) < 40e3).min_by(|a, b| off(a).total_cmp(&off(b))) {
            self.balloon_selected = Some(b.key);
        }
    }

    pub fn balloon_panel(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        // taken out for the time of drawing, instead of copying the flights
        let taken = self.balloon.take();
        let empty = SondeStatus::default();
        let s = taken.as_ref().unwrap_or(&empty);
        let home = self.s.adsb.home;
        let heard = s.sondes.iter().filter(|b| s.now - b.last < LOST_S).count();
        ui.horizontal_wrapped(|ui| {
            let n = s.sondes.len();
            ui.label(RichText::new(format!("{n} {}", if n == 1 { "balloon" } else { "balloons" })).size(18.0).strong());
            if n > 0 {
                ui.label(RichText::new(format!("{heard} heard now")).weak());
            }
            if s.band.1 > 0.0 {
                ui.label(RichText::new(format!("· listening from {:.2} to {:.2} MHz", s.band.0 / 1e6, s.band.1 / 1e6)).weak());
            }
        });
        if !self.running {
            ui.label(RichText::new("Press Start to listen for weather balloons.").color(WARN));
        } else {
            // keeps its line, so that the rest doesn't jump
            let text = match s.unknown.len() {
                0 if heard > 0 => "Receiving.".into(),
                0 => "No signal that looks like a balloon.".into(),
                _ => format!("Trying the signals at {} MHz", s.unknown.iter().take(6).map(|f| format!("{:.3}", f / 1e6)).collect::<Vec<_>>().join(", ")),
            };
            ui.label(RichText::new(text).weak());
        }
        ui.separator();
        self.balloon_controls(ui);
        ui.add_space(4.0);

        // the one that was picked, or else the one heard last
        let picked = self.balloon_selected.and_then(|k| s.sondes.iter().find(|b| b.key == k)).or(s.sondes.first());
        if let Some(c) = map(ui, s, home, picked.map(|b| b.key)) {
            self.balloon_selected = c;
        }
        ui.add_space(4.0);
        if s.sondes.is_empty() {
            ui.label(RichText::new("Weather services let balloons go up twice a day, so that they are high at 0 and 12 o'clock UTC: most start about an hour earlier and stay up for two to three hours. A balloon is heard over 300 km once it is high. An antenna for the 70 cm band, or a wire of 18 cm, with a view of the sky is enough.").weak());
        } else {
            table(ui, s, home, picked.map(|b| b.key), &mut self.balloon_selected);
            ui.separator();
        }
        if let Some(b) = picked {
            details(ui, b, s, home);
            sounding(ui, b);
        }
        self.balloon = taken;
    }

    fn balloon_controls(&mut self, ui: &mut egui::Ui) {
        if self.balloon_in_parts() {
            ui.horizontal_wrapped(|ui| {
                ui.label("Listen from");
                let now = (self.s.balloon.freq, self.s.balloon.search);
                if ui.selectable_label(now.1, "400 to 406 in turns").on_hover_text("Goes through the three parts of the band, and stays where a balloon is heard").clicked() {
                    self.s.balloon.search = true;
                }
                for f in PARTS {
                    let half = crate::sonde::RATE_PART as f64 * 11.0 / 24.0;
                    let text = format!("{:.1}–{:.1}", (f as f64 - half) / 1e6, (f as f64 + half) / 1e6);
                    if ui.selectable_label(!now.1 && now.0 == f, text).on_hover_text("Stay in this part").clicked() {
                        self.set_balloon_part(f);
                    }
                }
                ui.label(RichText::new("MHz").weak().small());
            });
        }
        match self.s.source.kind {
            SourceKind::File => {}
            SourceKind::HackRf => {
                ui.horizontal_wrapped(|ui| {
                    let src = &mut self.s.source;
                    ui.checkbox(&mut src.hackrf_amp, "RF amplifier");
                    ui.label("LNA");
                    ui.add(egui::Slider::new(&mut src.hackrf_lna, 0..=40).step_by(8.0).suffix(" dB"));
                    ui.label("VGA");
                    ui.add(egui::Slider::new(&mut src.hackrf_vga, 0..=62).step_by(2.0).suffix(" dB"));
                });
            }
            _ => {
                ui.label(RichText::new(format!("Gain {:.1} dB (Source tab). This mode keeps its own gain settings.", self.s.source.rtl_gain as f32 / 10.0)).weak().small());
            }
        }
        ui.horizontal_wrapped(|ui| {
            let mut known = self.s.adsb.home.is_some();
            if ui.checkbox(&mut known, "Antenna position").on_hover_text("For the distances and the circles on the map, shared with the ADS-B mode. It is only stored in the settings of this PC.").changed() {
                self.s.adsb.home = known.then_some((52.0, 5.0));
            }
            if let Some((lat, lon)) = &mut self.s.adsb.home {
                ui.add(egui::DragValue::new(lat).range(-90.0..=90.0).speed(0.01).max_decimals(4).suffix("° N"));
                ui.add(egui::DragValue::new(lon).range(-180.0..=180.0).speed(0.01).max_decimals(4).suffix("° E"));
            }
            ui.separator();
            if ui.small_button("Reset").on_hover_text("Forget all balloons").clicked() {
                self.engine.send(Cmd::DecoderReset);
                self.balloon_selected = None;
            }
        });
    }
}

/// Draws the map. Some(…) when the user clicked: the balloon there, or none.
fn map(ui: &mut egui::Ui, s: &SondeStatus, home: Option<(f64, f64)>, selected: Option<u64>) -> Option<Option<u64>> {
    let fresh = |b: &Sonde| s.now - b.position_at < LOST_S;
    // the whole flight of the selected one decides the scale, too
    let mut places: Vec<_> = s.sondes.iter().filter_map(|b| b.place().map(|q| (q, fresh(b) || selected == Some(b.key)))).collect();
    if let Some(b) = s.sondes.iter().find(|b| selected == Some(b.key)) {
        places.extend(b.track.iter().step_by(20).map(|t| ((t.lat, t.lon), true)));
    }
    let (resp, m) = Map::show(ui, home, &places, &[2.0, 5.0, 10.0, 25.0, 50.0, 75.0, 100.0, 150.0, 250.0], 1.0);
    let m = m?;
    let p = &m.painter;
    let small = FontId::proportional(11.0);
    let placed: Vec<(&Sonde, (f64, f64), f64)> = s.sondes.iter().filter_map(|b| b.now.position.map(|q| (b, (q.0, q.1), q.2))).collect();
    for &(b, q, alt) in &placed {
        let here = m.at(q);
        let chosen = selected == Some(b.key);
        let dim = if fresh(b) { 1.0 } else { 0.4 };
        // its way, in the colour of the height; points closer than a pixel or two are left out
        let width = if chosen { 2.5 } else { 1.5 };
        let mut last = None;
        for t in &b.track {
            let x = m.at((t.lat, t.lon));
            match last {
                Some(l) if x.distance(l) < 2.0 => continue,
                Some(l) => p.line_segment([l, x], Stroke::new(width, height_color(t.alt).gamma_multiply(dim))),
                None => p.circle_stroke(x, 2.5, Stroke::new(1.0, Color32::from_gray(150))),
            };
            last = Some(x);
        }
        let col = height_color(alt).gamma_multiply(dim);
        if let Some(l) = last {
            p.line_segment([l, here], Stroke::new(width, col));
        }
        if let Some(t) = b.top.filter(|_| b.burst()) {
            // where it burst
            let x = m.at((t.lat, t.lon));
            for (dx, dy) in [(4.0, 4.0), (4.0, -4.0)] {
                p.line_segment([x - vec2(dx, dy), x + vec2(dx, dy)], Stroke::new(1.5, Color32::WHITE));
            }
            p.text(x + vec2(6.0, 6.0), Align2::LEFT_TOP, format!("burst at {:.1} km", t.alt / 1000.0), small.clone(), Color32::from_gray(170));
        }
        // a balloon with its load on a string; only the load when it has burst
        if b.burst() {
            p.add(egui::Shape::convex_polygon(vec![here + vec2(-7.0, -8.0), here + vec2(7.0, -8.0), here], col, Stroke::NONE));
        } else {
            p.circle_filled(here - vec2(0.0, 11.0), 6.0, col);
            p.line_segment([here - vec2(0.0, 5.0), here], Stroke::new(1.0, col));
        }
        p.circle_filled(here, 2.0, Color32::WHITE);
        if chosen {
            p.circle_stroke(here - vec2(0.0, 6.0), 14.0, Stroke::new(1.5, Color32::WHITE));
        }
        let text = format!("{}\n{:.1} km", b.name(), alt / 1000.0);
        p.text(here + vec2(16.0, -6.0), Align2::LEFT_CENTER, text, small.clone(), if chosen { Color32::WHITE } else { Color32::from_gray(180) });
    }
    if !resp.clicked() {
        return None;
    }
    let mouse = resp.interact_pointer_pos()?;
    let nearest = placed.iter().map(|(b, q, _)| (b.key, m.at(*q).distance(mouse))).min_by(|a, b| a.1.total_cmp(&b.1));
    Some(nearest.filter(|n| n.1 < 25.0).map(|n| n.0))
}

fn table(ui: &mut egui::Ui, s: &SondeStatus, home: Option<(f64, f64)>, shown: Option<u64>, selected: &mut Option<u64>) {
    egui::Grid::new("balloons").striped(true).num_columns(10).spacing([12.0, 2.0]).show(ui, |ui| {
        let mut names = vec!["Number", "Type", "MHz", "Height", "Climb", "Wind", "Air", "Signal", "Seen"];
        if home.is_some() {
            names.insert(7, "Distance");
        }
        hdr(ui, &names);
        for b in &s.sondes {
            if ui.selectable_label(shown == Some(b.key), RichText::new(if b.now.serial.is_empty() { "…" } else { &b.now.serial }).strong()).clicked() {
                *selected = Some(b.key);
            }
            ui.label(&b.now.model).on_hover_text(model(b));
            ui.label(mono(format!("{:.3}", b.freq / 1e6)));
            match b.alt() {
                Some(a) => ui.label(RichText::new(km(a)).color(height_color(a))),
                None => ui.label(if b.now.encrypted { "secret" } else { "—" }),
            };
            ui.label(match b.now.climb {
                Some(c) if c >= 0.5 => format!("▲ {c:.1} m/s"),
                Some(c) if c <= -0.5 => format!("▼ {:.1} m/s", -c),
                Some(_) => "level".into(),
                None => "—".into(),
            });
            match b.now.speed {
                Some(v) => ui.label(format!("{:.0} km/h", v * 3.6)).on_hover_text("It drifts with the wind, so this is the wind at its height"),
                None => ui.label("—"),
            };
            ui.label(b.now.measured.temperature.map_or("—".into(), |t| format!("{t:.1} °C")));
            if let Some(h) = home {
                ui.label(b.place().map_or("—".into(), |p| format!("{:.0} km", distance_bearing(h, p).0)));
            }
            ui.label(format!("{:.0} dB", b.snr_db)).on_hover_text(format!("{} messages", b.frames));
            ui.label(ago(s.now, b.last));
            ui.end_row();
        }
    });
}

fn details(ui: &mut egui::Ui, b: &Sonde, s: &SondeStatus, home: Option<(f64, f64)>) {
    let n = &b.now;
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(b.name()).size(17.0).strong());
        ui.label(RichText::new(format!("{} · {}", model(b), phase(b))).weak());
        if s.now - b.last >= LOST_S {
            ui.label(RichText::new(format!("last heard {} ago", ago(s.now, b.last))).color(WARN));
        }
    });
    if n.encrypted {
        ui.label("This is the military version: it encrypts its position and measurements.");
    }
    // name and value, in columns as wide as the panel allows
    let mut facts: Vec<(&str, String)> = Vec::new();
    if let Some((lat, lon, alt)) = n.position {
        facts.push(("Height", format!("{alt:.0} m")));
        facts.push(("Position", format!("{lat:.5}, {lon:.5}")));
        if let Some(h) = home {
            let (d, to) = distance_bearing(h, (lat, lon));
            facts.push(("From the antenna", format!("{d:.1} km, towards {to:.0}°, {:.0}° above the horizon", elevation(d, alt))));
        }
    }
    if let Some((v, h)) = n.speed.zip(n.heading) {
        facts.push(("Drifts", format!("{:.0} km/h towards {h:.0}°", v * 3.6)));
    }
    if let Some(c) = n.climb {
        facts.push((if c < 0.0 { "Falls" } else { "Climbs" }, format!("{:.1} m/s", c.abs())));
    }
    if let Some(t) = n.measured.temperature {
        facts.push(("Temperature", format!("{t:.1} °C")));
    }
    if let Some(h) = n.measured.humidity {
        facts.push(("Humidity", format!("{h:.0} %")));
    }
    if let Some(p) = n.measured.pressure {
        facts.push(("Air pressure", format!("{p:.1} hPa")));
    }
    if let Some(t) = b.top.filter(|_| b.burst()) {
        facts.push(("Highest point", km(t.alt)));
    }
    if let Some(t) = n.time {
        facts.push(("Its clock", format!("{} UTC", t.format("%Y-%m-%d %H:%M:%S"))));
    }
    if let Some(t) = n.clock.filter(|_| n.time.is_none()) {
        facts.push(("Its clock", format!("{} UTC (it sends no date)", t.format("%H:%M:%S"))));
    }
    if let Some(k) = n.satellites {
        facts.push(("GPS satellites", k.to_string()));
    }
    if let Some(v) = n.battery {
        facts.push(("Battery", format!("{v:.1} V")));
    }
    facts.push(("Frequency", match n.set_to {
        Some(f) => format!("{:.4} MHz (set to {:.2})", b.freq / 1e6, f / 1e6),
        None => format!("{:.4} MHz", b.freq / 1e6),
    }));
    if let Some(x) = &n.extra {
        facts.push(("Also carries", x.clone()));
    }
    facts.push(("Heard for", format!("{:.0} min", (b.last - b.first) / 60.0)));
    facts.push(("Messages", match n.number {
        Some(k) => format!("{}, the last one is its number {k}", b.frames),
        None => b.frames.to_string(),
    }));
    let pairs = if ui.available_width() > 560.0 { 2 } else { 1 };
    egui::Grid::new("balloon-facts").num_columns(2 * pairs).spacing([12.0, 2.0]).show(ui, |ui| {
        for (i, (name, value)) in facts.iter().enumerate() {
            ui.label(RichText::new(*name).weak());
            ui.label(value);
            if i % pairs == pairs - 1 {
                ui.end_row();
            }
        }
    });
    if let Some(c) = n.calibration.filter(|c| *c < 1.0) {
        ui.label(RichText::new(format!("It sends its calibration data bit by bit: {:.0} % is here. Temperature and humidity follow when enough of it has arrived, within a minute.", c * 100.0)).weak());
    }
    if let Some((lat, lon, _)) = n.position {
        ui.hyperlink_to("Show this place on OpenStreetMap ↗", format!("https://www.openstreetmap.org/?mlat={lat:.5}&mlon={lon:.5}#map=11/{lat:.5}/{lon:.5}"))
            .on_hover_text("Opens the browser. Only the balloon's position goes there.");
    }
}

/// The measurements against height, as meteorologists draw them: every layer of the air the balloon went through.
fn sounding(ui: &mut egui::Ui, b: &Sonde) {
    let points: Vec<&Point> = b.track.iter().filter(|p| p.temperature.is_some() || p.humidity.is_some()).collect();
    if points.len() < 2 {
        return;
    }
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("The air it went through").strong());
        ui.label(RichText::new("temperature").color(TEMPERATURE));
        if points.iter().any(|p| p.humidity.is_some()) {
            ui.label(RichText::new("humidity").color(HUMIDITY));
        }
    });
    let (resp, p) = ui.allocate_painter(vec2(ui.available_width(), plot_height(ui, 240.0)), Sense::hover());
    p.rect_filled(resp.rect, 4.0, Color32::from_gray(16));
    let r = Rect::from_min_max(resp.rect.min + vec2(44.0, 20.0), resp.rect.max - vec2(12.0, 20.0));
    let (small, gray) = (FontId::proportional(11.0), Color32::from_gray(140));
    let range = |f: fn(&Point) -> Option<f64>, step: f64| {
        let (lo, hi) = points.iter().filter_map(|p| f(p)).fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(v), b.max(v)));
        let (lo, hi) = ((lo / step).floor() * step, (hi / step).ceil() * step);
        (lo, hi.max(lo + step))
    };
    let heights = range(|p| Some(p.alt), 1000.0);
    let warm = if points.iter().any(|p| p.temperature.is_some()) { range(|p| p.temperature.map(f64::from), 20.0) } else { (-60.0, 20.0) };
    let y = |h: f64| r.bottom() - ((h - heights.0) / (heights.1 - heights.0)) as f32 * r.height();
    let x = |v: f64, (lo, hi): (f64, f64)| r.left() + ((v - lo) / (hi - lo)) as f32 * r.width();
    let grid = Stroke::new(1.0, Color32::from_gray(45));
    // lines at round heights, no more than fit
    let span = heights.1 - heights.0;
    let step = [200.0, 500.0, 1000.0, 2000.0, 5000.0, 10_000.0].into_iter().find(|s| span / s <= (r.height() / 24.0) as f64).unwrap_or(10_000.0);
    let mut h = (heights.0 / step).ceil() * step;
    while h <= heights.1 {
        p.line_segment([pos2(r.left(), y(h)), pos2(r.right(), y(h))], grid);
        p.text(pos2(r.left() - 5.0, y(h)), Align2::RIGHT_CENTER, format!("{} km", h / 1000.0), small.clone(), gray);
        h += step;
    }
    for i in 0..=4 {
        let part = i as f64 / 4.0;
        let at = r.left() + part as f32 * r.width();
        p.line_segment([pos2(at, r.top()), pos2(at, r.bottom())], grid);
        let side = [Align2::LEFT_TOP, Align2::CENTER_TOP, Align2::RIGHT_TOP][if i == 0 { 0 } else if i == 4 { 2 } else { 1 }];
        p.text(pos2(at, r.bottom() + 3.0), side, format!("{:.0} °C", warm.0 + part * (warm.1 - warm.0)), small.clone(), TEMPERATURE);
        if points.iter().any(|p| p.humidity.is_some()) {
            p.text(pos2(at, resp.rect.top() + 4.0), side, format!("{:.0} %", part * 100.0), small.clone(), HUMIDITY);
        }
    }
    for (f, scale, col) in [((|p| p.humidity) as fn(&Point) -> Option<f32>, (0.0, 100.0), HUMIDITY), (|p| p.temperature, warm, TEMPERATURE)] {
        // a new line after a gap
        let mut line = Vec::new();
        let mut before = f64::MIN;
        for q in &points {
            if q.at - before > 60.0 && line.len() > 1 {
                p.line(std::mem::take(&mut line), Stroke::new(1.5, col));
            }
            if let Some(v) = f(q) {
                line.push(pos2(x(v as f64, scale), y(q.alt)));
                before = q.at;
            }
        }
        p.line(line, Stroke::new(1.5, col));
    }
    if let Some(at) = resp.hover_pos().filter(|m| r.contains(*m)) {
        let q = points.iter().min_by(|a, b| (y(a.alt) - at.y).abs().total_cmp(&(y(b.alt) - at.y).abs())).unwrap();
        p.line_segment([pos2(r.left(), y(q.alt)), pos2(r.right(), y(q.alt))], Stroke::new(1.0, Color32::from_gray(120)));
        let mut t = km(q.alt);
        q.temperature.iter().for_each(|v| t += &format!(" · {v:.1} °C"));
        q.humidity.iter().for_each(|v| t += &format!(" · {v:.0} %"));
        resp.on_hover_text_at_pointer(t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn angle_above_the_horizon() {
        assert!((elevation(10.0, 10_000.0) - 45.0).abs() < 0.1);
        // at 35 km height the horizon is 668 km away
        assert!(elevation(668.0, 35_000.0).abs() < 0.1);
        assert_eq!(elevation(0.0, 5_000.0), 90.0);
    }
}
