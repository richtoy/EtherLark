//! ADS-B panel (right side): what is received, a map around the antenna, the aircraft table and
//! the details of the selected aircraft.
//!
//! The map has no background: circles of distance around the antenna, north up. Without a known
//! antenna position it is centred on the aircraft.
//! Everything comes from `self.adsb`, the engine's snapshot.

use super::wireless::{ago, hdr, mono};
use crate::adsb::cpr::distance_bearing;
use crate::adsb::modes::Speed;
use crate::adsb::{AdsbStatus, Aircraft, country::country};
use crate::app::RfaApp;
use crate::engine::Cmd;
use crate::settings::{AircraftOrder, SourceKind};
use eframe::egui::{self, Align2, Color32, FontId, RichText, Sense, Stroke, pos2, vec2};

const WARN: Color32 = Color32::from_rgb(208, 138, 0);
const BAD: Color32 = Color32::from_rgb(192, 57, 43);
/// A position older than this is drawn dim, seconds.
const STALE_S: f64 = 30.0;

/// Colour by altitude: brown on the ground, through green and blue to violet at 40 000 ft.
fn altitude_color(a: &Aircraft) -> Color32 {
    if a.on_ground {
        return Color32::from_rgb(170, 130, 90);
    }
    let Some(ft) = a.alt_ft else { return Color32::from_gray(170) };
    let x = (ft as f32 / 40_000.0).clamp(0.0, 1.0);
    egui::ecolor::Hsva::new(0.12 + 0.68 * x, 0.75, 0.95, 1.0).into()
}

fn altitude_text(a: &Aircraft) -> String {
    match a.alt_ft {
        _ if a.on_ground => "ground".into(),
        Some(ft) => format!("{ft} ft"),
        None => "—".into(),
    }
}

fn metres(ft: i32) -> String {
    format!("{:.0} m", ft as f64 * 0.3048)
}

fn name(a: &Aircraft) -> String {
    if a.callsign.is_empty() { format!("{:06X}", a.icao) } else { a.callsign.clone() }
}

impl RfaApp {
    pub fn adsb_panel(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        let s = self.adsb.clone().unwrap_or_default();
        let home = self.s.adsb.home;
        let placed = s.aircraft.iter().filter(|a| a.position.is_some()).count();
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format!("{} aircraft", s.aircraft.len())).size(18.0).strong());
            ui.label(RichText::new(format!("{placed} with a position · {:.0} messages/s · noise {:.0} dBFS", s.per_second, s.noise_db)).weak())
                .on_hover_ui(|ui| {
                    ui.label(format!("{} messages, {} of them with one wrong bit repaired", s.messages, s.repaired));
                    for (kind, n) in &s.kinds {
                        ui.label(format!("{n}  {kind}"));
                    }
                });
        });
        if !self.running {
            ui.label(RichText::new("Press Start to listen on 1090 MHz.").color(WARN));
        } else if self.adsb.is_some() && !s.in_band {
            ui.label(RichText::new("1090 MHz is not in the received band.").color(BAD));
        } else if self.adsb.is_some() && !s.rate_ok {
            ui.label(RichText::new("The sample rate is too low: ADS-B needs at least 2 Msps.").color(BAD));
        }
        ui.separator();

        // ---- controls
        ui.horizontal_wrapped(|ui| {
            let mut known = home.is_some();
            if ui.checkbox(&mut known, "Antenna position").on_hover_text("For the distances, the circles on the map and aircraft on the ground. It is only stored in the settings of this PC.").changed() {
                self.s.adsb.home = known.then_some((52.0, 5.0));
            }
            if let Some((lat, lon)) = &mut self.s.adsb.home {
                ui.add(egui::DragValue::new(lat).range(-90.0..=90.0).speed(0.01).max_decimals(4).suffix("° N"));
                ui.add(egui::DragValue::new(lon).range(-180.0..=180.0).speed(0.01).max_decimals(4).suffix("° E"));
            }
            ui.separator();
            if ui.small_button("Reset").on_hover_text("Forget all aircraft").clicked() {
                self.engine.send(Cmd::DecoderReset);
            }
        });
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
                ui.label(RichText::new(format!("Gain {:.1} dB (Source tab). ADS-B keeps its own gain settings.", self.s.source.rtl_gain as f32 / 10.0)).weak().small());
            }
        }
        ui.add_space(4.0);

        // ---- map
        let clicked = map(ui, &s, home, self.adsb_selected);
        if let Some(c) = clicked {
            self.adsb_selected = c;
        }
        ui.add_space(4.0);

        // ---- selected aircraft
        if let Some(a) = self.adsb_selected.and_then(|i| s.aircraft.iter().find(|a| a.icao == i)) {
            details(ui, a, &s, home);
            ui.separator();
        }
        if s.aircraft.is_empty() {
            ui.label(RichText::new("No aircraft yet. An antenna for 1090 MHz with a view of the sky makes the difference: a wire of 6.9 cm already helps.").weak());
            return;
        }

        // ---- table
        ui.horizontal(|ui| {
            ui.label(RichText::new("Aircraft").strong());
            let o = &mut self.s.adsb.order;
            ui.label(RichText::new("by").weak());
            ui.selectable_value(o, AircraftOrder::Callsign, "callsign");
            ui.selectable_value(o, AircraftOrder::Altitude, "altitude");
            ui.selectable_value(o, AircraftOrder::Signal, "signal");
            if home.is_some() {
                ui.selectable_value(o, AircraftOrder::Distance, "distance");
            }
        });
        let distance = |a: &Aircraft| home.zip(a.position).map(|(h, p)| distance_bearing(h, p).0);
        let mut list: Vec<&Aircraft> = s.aircraft.iter().collect();
        match self.s.adsb.order {
            // those without a callsign last
            AircraftOrder::Callsign => list.sort_by_key(|a| (a.callsign.is_empty(), a.callsign.clone(), a.icao)),
            AircraftOrder::Altitude => list.sort_by_key(|a| std::cmp::Reverse(if a.on_ground { Some(-9999) } else { a.alt_ft })),
            AircraftOrder::Signal => list.sort_by(|a, b| b.level_db.total_cmp(&a.level_db)),
            AircraftOrder::Distance => {
                list.sort_by(|a, b| distance(a).unwrap_or(f64::MAX).total_cmp(&distance(b).unwrap_or(f64::MAX)))
            }
        }
        // emergencies always on top
        list.sort_by_key(|a| !a.is_emergency());
        egui::Grid::new("adsb").striped(true).num_columns(10).spacing([10.0, 2.0]).show(ui, |ui| {
            hdr(ui, &["Callsign", "Address", "Altitude", "Speed", "Track", "Climb", "Squawk", "Distance", "Signal", "Seen"]);
            for a in list {
                let text = RichText::new(if a.callsign.is_empty() { "—" } else { &a.callsign }).strong();
                let text = if a.is_emergency() { text.color(BAD) } else { text };
                let picked = self.adsb_selected == Some(a.icao);
                if ui.selectable_label(picked, text).clicked() {
                    self.adsb_selected = (!picked).then_some(a.icao);
                }
                ui.label(mono(format!("{:06X}", a.icao))).on_hover_text(country(a.icao));
                let r = ui.label(RichText::new(altitude_text(a)).color(altitude_color(a)));
                if let Some(ft) = a.alt_ft {
                    r.on_hover_text(metres(ft));
                }
                match a.speed_kt {
                    Some(v) => ui.label(format!("{v:.0} kt")).on_hover_text(format!("{:.0} km/h", v * 1.852)),
                    None => ui.label("—"),
                };
                ui.label(a.heading.map_or("—".into(), |h| format!("{h:.0}°")));
                ui.label(match a.climb_fpm {
                    Some(c) if c >= 200 => format!("▲ {c}"),
                    Some(c) if c <= -200 => format!("▼ {}", -c),
                    Some(_) => "level".into(),
                    None => "—".into(),
                })
                .on_hover_text("feet per minute");
                let squawk = a.squawk.map_or("—".into(), |q| format!("{q:04}"));
                ui.label(if a.is_emergency() { mono(squawk).color(BAD) } else { mono(squawk) });
                ui.label(distance(a).map_or("—".into(), |d| format!("{d:.0} km")));
                ui.label(format!("{:.0} dB", a.level_db)).on_hover_text(format!("{} messages", a.messages));
                ui.label(ago(s.now, a.last));
                ui.end_row();
            }
        });
    }
}

/// Draws the map. Some(…) when the user clicked: the aircraft there, or none.
fn map(ui: &mut egui::Ui, s: &AdsbStatus, home: Option<(f64, f64)>, selected: Option<u32>) -> Option<Option<u32>> {
    // leave about half of the panel's height for the table
    let w = ui.available_width().min(900.0);
    let h = (w * 0.62).min(ui.clip_rect().height() * 0.45).clamp(220.0, 520.0);
    let (resp, p) = ui.allocate_painter(vec2(w, h), Sense::click());
    let rect = resp.rect;
    p.rect_filled(rect, 4.0, Color32::from_gray(16));
    let placed: Vec<(&Aircraft, (f64, f64))> = s.aircraft.iter().filter_map(|a| a.position.map(|p| (a, p))).collect();
    let center = home.or_else(|| {
        // the middle of all aircraft, in steps of a quarter degree so that the map doesn't creep
        let n = placed.len() as f64;
        let mean = |f: fn(&(f64, f64)) -> f64| (placed.iter().map(|(_, p)| f(p)).sum::<f64>() / n * 4.0).round() / 4.0;
        (n > 0.0).then(|| (mean(|p| p.0), mean(|p| p.1)))
    });
    let Some(center) = center else {
        p.text(rect.center(), Align2::CENTER_CENTER, "Positions appear here", FontId::proportional(14.0), Color32::from_gray(110));
        return None;
    };
    // kilometres east and north of the centre; plenty exact over a few hundred km
    let flat = |q: (f64, f64)| {
        let (d, b) = distance_bearing(center, q);
        let b = b.to_radians();
        (d * b.sin(), d * b.cos())
    };
    // the farthest aircraft that is still heard decides the scale, in fixed steps
    let far = placed.iter().filter(|(a, _)| s.now - a.position_at < STALE_S).map(|(_, q)| distance_bearing(center, *q).0).fold(0.0, f64::max);
    let ring = [5.0, 10.0, 25.0, 50.0, 100.0, 150.0].into_iter().find(|r| r * 3.0 >= far * 1.05).unwrap_or(150.0);
    let scale = (rect.height() as f64 / 2.0 - 8.0) / (3.0 * ring);
    let at = |q: (f64, f64)| {
        let (e, n) = flat(q);
        rect.center() + vec2((e * scale) as f32, (-n * scale) as f32)
    };
    let p = p.with_clip_rect(rect);
    let grid = Stroke::new(1.0, Color32::from_gray(52));
    let small = FontId::proportional(11.0);
    for k in 1..=5 {
        let r = (k as f64 * ring * scale) as f32;
        p.circle_stroke(rect.center(), r, grid);
        if k <= 3 {
            p.text(rect.center() + vec2(3.0, -r + 1.0), Align2::LEFT_TOP, format!("{:.0} km", k as f64 * ring), small.clone(), Color32::from_gray(110));
        }
    }
    p.line_segment([rect.center_top(), rect.center_bottom()], grid);
    p.line_segment([rect.left_center(), rect.right_center()], grid);
    p.text(rect.center_top() + vec2(-4.0, 3.0), Align2::RIGHT_TOP, "N", small.clone(), Color32::from_gray(150));
    if home.is_some() {
        p.circle_filled(rect.center(), 3.5, Color32::from_rgb(240, 80, 70));
    }

    for (a, q) in &placed {
        let here = at(*q);
        let chosen = selected == Some(a.icao);
        let fresh = s.now - a.position_at < STALE_S;
        let mut col = altitude_color(a);
        if !fresh {
            col = col.gamma_multiply(0.35);
        }
        if a.is_emergency() {
            col = BAD;
        }
        let trail: Vec<_> = a.trail.iter().map(|&t| at(t)).chain([here]).collect();
        p.line(trail, Stroke::new(if chosen { 2.0 } else { 1.0 }, col.gamma_multiply(if chosen { 1.0 } else { 0.5 })));
        // an arrowhead towards its track, a dot when that is unknown
        match a.heading {
            Some(h) => {
                let (sin, cos) = h.to_radians().sin_cos();
                let turn = |x: f32, y: f32| here + vec2(x * cos - y * sin, x * sin + y * cos);
                p.add(egui::Shape::convex_polygon(vec![turn(0.0, -8.0), turn(5.0, 6.0), turn(-5.0, 6.0)], col, Stroke::NONE));
            }
            None => {
                p.circle_filled(here, 4.0, col);
            }
        }
        if chosen {
            p.circle_stroke(here, 12.0, Stroke::new(1.5, Color32::WHITE));
        }
        if fresh || chosen {
            p.text(here + vec2(9.0, -4.0), Align2::LEFT_BOTTOM, name(a), small.clone(), if chosen { Color32::WHITE } else { Color32::from_gray(190) });
        }
    }
    if !resp.clicked() {
        return None;
    }
    let mouse = resp.interact_pointer_pos().unwrap_or(pos2(0.0, 0.0));
    let nearest = placed.iter().map(|(a, q)| (a.icao, at(*q).distance(mouse))).min_by(|a, b| a.1.total_cmp(&b.1));
    Some(nearest.filter(|n| n.1 < 20.0).map(|n| n.0))
}

fn details(ui: &mut egui::Ui, a: &Aircraft, s: &AdsbStatus, home: Option<(f64, f64)>) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(name(a)).size(17.0).strong());
        ui.label(RichText::new([country(a.icao), a.category].iter().filter(|t| !t.is_empty()).copied().collect::<Vec<_>>().join(" · ")).weak());
        if a.is_emergency() {
            let what = match (a.emergency, a.squawk) {
                (5, _) | (_, Some(7500)) => "unlawful interference",
                (4, _) | (_, Some(7600)) => "radio failure",
                (2, _) => "medical emergency",
                (3, _) => "minimum fuel",
                (6, _) => "downed aircraft",
                _ => "emergency",
            };
            ui.label(RichText::new(what).color(BAD).strong());
        }
    });
    let mut facts: Vec<String> = vec![format!("address {:06X}", a.icao)];
    if let Some(ft) = a.alt_ft {
        facts.push(format!("{ft} ft ({})", metres(ft)));
    }
    if let Some(ft) = a.target_ft {
        facts.push(format!("autopilot set to {ft} ft"));
    }
    if let Some(q) = a.qnh {
        facts.push(format!("altimeter {q:.1} hPa"));
    }
    if let Some(v) = a.speed_kt {
        let kind = match a.speed_kind {
            Some(Speed::Indicated) => "indicated air speed",
            Some(Speed::True) => "true air speed",
            _ => "ground speed",
        };
        facts.push(format!("{kind} {v:.0} kt ({:.0} km/h)", v * 1.852));
    }
    if let Some(p) = a.position {
        facts.push(format!("{:.4}, {:.4} ({} ago)", p.0, p.1, ago(s.now, a.position_at).replace("now", "0 s")));
        if let Some(h) = home {
            let (d, b) = distance_bearing(h, p);
            facts.push(format!("{d:.1} km away, towards {b:.0}°"));
        }
    }
    if let Some(v) = a.version {
        facts.push(format!("ADS-B version {v}"));
    }
    if !a.adsb {
        facts.push("no ADS-B, only answers to radar".into());
    }
    facts.push(format!("{} messages", a.messages));
    ui.label(facts.join(" · "));
}
