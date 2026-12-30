//! The airband window: the air stations around the antenna, nearest first, with what was heard.
//!
//! The rows come from `self.airband_rows` (see [`crate::airband`]). Clicks inside the table are
//! collected in [`Act`] and carried out after it, because the table borrows the rows.

use crate::airband::{self, Expect, Heard, OwnStation, Service};
use crate::app::RfaApp;
use crate::settings::SourceKind;
use eframe::egui::{self, Color32, RichText};

const GOOD: Color32 = Color32::from_rgb(46, 157, 87);
const WARN: Color32 = Color32::from_rgb(208, 138, 0);

enum Act {
    Tune(u32),
    Hide(String, String, u32),
    Remove(usize),
}

/// "now", "2 min ago", "14:05", "27 Dec"
fn when(unix: i64, now: i64) -> String {
    let s = (now - unix).max(0);
    let at = |f: &str| {
        chrono::DateTime::from_timestamp(unix, 0)
            .map(|t| t.with_timezone(&chrono::Local).format(f).to_string())
            .unwrap_or_default()
    };
    match s {
        0..60 => format!("{s} s ago"),
        60..3600 => format!("{} min ago", s / 60),
        3600..43_200 => at("%H:%M"),
        _ => at("%-d %b"),
    }
}

/// N, NE, E… for a bearing in degrees
fn compass(deg: f64) -> &'static str {
    ["N", "NE", "E", "SE", "S", "SW", "W", "NW"][((deg / 45.0).round() as usize) % 8]
}

impl RfaApp {
    pub fn airband_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_airband;
        egui::Window::new("Airband").open(&mut open).default_size([1040.0, 640.0]).show(ctx, |ui| self.airband_ui(ui));
        self.show_airband = open;
    }

    fn airband_ui(&mut self, ui: &mut egui::Ui) {
        // ---- position
        ui.horizontal_wrapped(|ui| {
            ui.label("Antenna position");
            let r = ui
                .add(egui::TextEdit::singleline(&mut self.airband_code).hint_text("Airfield, e.g. EHAM").desired_width(130.0))
                .on_hover_text("The four-letter code of an airfield nearby, then Enter. Or set the coordinates.");
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                let code = self.airband_code.trim().to_uppercase();
                match airband::all().airfields.get(&code) {
                    Some(&p) => {
                        self.s.adsb.home = Some(p);
                        self.airband_code.clear();
                    }
                    None => self.toast(format!("No airfield {code} in the list.")),
                }
            }
            match &mut self.s.adsb.home {
                Some((lat, lon)) => {
                    ui.add(egui::DragValue::new(lat).range(-90.0..=90.0).speed(0.01).max_decimals(4).suffix("° N"));
                    ui.add(egui::DragValue::new(lon).range(-180.0..=180.0).speed(0.01).max_decimals(4).suffix("° E"));
                    ui.label(RichText::new("stays on this PC, shared with ADS-B").weak());
                }
                None => {
                    if ui.button("Coordinates…").clicked() {
                        self.s.adsb.home = Some((52.0, 5.0));
                    }
                }
            }
        });
        if self.s.adsb.home.is_none() {
            ui.add_space(12.0);
            ui.label("Enter an airfield near you, or your coordinates, to see the air stations around you.");
            ui.label(RichText::new("The position is only stored in the settings of this PC.").weak());
            return;
        }

        // ---- watch
        ui.horizontal_wrapped(|ui| {
            if let Some(w) = &self.airband_watch {
                let text = format!("Watching, step {} of {}", w.at + 1, w.centers.len());
                if ui.add(egui::Button::new(RichText::new("■ Stop watching").strong())).clicked() {
                    self.stop_airband_watch();
                }
                ui.spinner();
                ui.label(text);
            } else {
                let radio = self.s.source.kind != SourceKind::File;
                let b = egui::Button::new(RichText::new("▶ Watch the band").strong());
                if ui
                    .add_enabled(radio, b)
                    .on_hover_text("Goes round all listed channels and notes where there is a signal. There is no sound meanwhile. Fewer stations in the list = a quicker round.")
                    .on_disabled_hover_text("Needs a radio: choose one on the Source tab.")
                    .clicked()
                {
                    self.start_airband_watch();
                }
            }
            ui.separator();
            let c = &mut self.s.airband;
            ui.label("Signal at least");
            ui.add(egui::DragValue::new(&mut c.threshold_db).range(6.0..=30.0).speed(0.5).suffix(" dB"))
                .on_hover_text("Above the noise, for a quarter of a second");
            ui.checkbox(&mut c.labels, "Names in the spectrum");
            if ui.button("Forget what was heard").clicked() {
                self.airband.clear();
            }
        });

        // ---- filters
        ui.horizontal_wrapped(|ui| {
            let c = &mut self.s.airband;
            ui.checkbox(&mut c.civil, "Civil");
            ui.checkbox(&mut c.military, "Military");
            ui.separator();
            ui.checkbox(&mut c.vhf, "VHF").on_hover_text("118 to 137 MHz");
            ui.checkbox(&mut c.uhf, "UHF").on_hover_text("225 to 400 MHz, military");
            ui.separator();
            egui::ComboBox::from_id_salt("air_service").selected_text(c.service.map_or("All types", Service::name)).show_ui(ui, |ui| {
                ui.selectable_value(&mut c.service, None, "All types");
                for s in [Service::Tower, Service::Approach, Service::Radar, Service::Info, Service::Atis, Service::Ground, Service::Field, Service::Emergency, Service::Other] {
                    ui.selectable_value(&mut c.service, Some(s), s.name());
                }
            });
            ui.label("within");
            ui.add(egui::DragValue::new(&mut c.max_km).range(5.0..=400.0).speed(1.0).max_decimals(0).suffix(" km"));
            ui.checkbox(&mut c.heard_only, "Heard only");
        });
        self.airband_refresh();

        // ---- own stations
        egui::CollapsingHeader::new("Add or restore stations").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.airband_own.0).hint_text("Name").desired_width(200.0));
                ui.add(egui::TextEdit::singleline(&mut self.airband_own.1).hint_text("MHz, e.g. 132.855").desired_width(130.0));
                if ui.button("Add").clicked() {
                    let khz = self.airband_own.1.trim().replace(',', ".").parse::<f64>().ok().map(|f| (f * 1000.0).round() as u32);
                    match khz.filter(|&k| airband::VHF.contains(&(k as u64 * 1000)) || airband::UHF.contains(&(k as u64 * 1000))) {
                        Some(channel) if !self.airband_own.0.trim().is_empty() => {
                            let military = airband::UHF.contains(&(channel as u64 * 1000));
                            self.s.airband.own.push(OwnStation { name: self.airband_own.0.trim().into(), channel, military });
                            self.airband_own = Default::default();
                        }
                        _ => self.toast("Give a name and a channel from 118 to 137 or 225 to 400 MHz."),
                    }
                }
            });
            let n = self.s.airband.hidden.len();
            if n > 0 && ui.button(format!("Show the {n} hidden again")).clicked() {
                self.s.airband.hidden.clear();
            }
        });
        ui.separator();

        // ---- table
        let now = chrono::Local::now().timestamp();
        let t = self.now();
        let l = &self.airband;
        let silent = Heard::default();
        let heard = |f: u64| l.heard.get(&f).unwrap_or(&silent);
        let all = &self.airband_rows.rows;
        let n_heard = all.iter().filter(|r| l.heard_station(&r.station)).count();
        let n_odd = all.iter().filter(|r| l.constant(r.station.carrier()) && !l.heard_station(&r.station)).count();
        let rows: Vec<(usize, &airband::Row)> = all
            .iter()
            .enumerate()
            .filter(|(_, r)| !self.s.airband.heard_only || l.heard_station(&r.station))
            .collect();
        let odd = if n_odd > 0 { format!(", and a constant one (probably interference) on {n_odd}") } else { String::new() };
        ui.label(RichText::new(format!("{} channels, a signal on {n_heard} of them{odd}", all.len())).strong());
        let mut act = None;
        let height = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
        // the sources stay visible below the table
        let table = (ui.available_height() - 3.0 * height).max(120.0);
        egui::ScrollArea::both().max_height(table).auto_shrink([false, false]).show_rows(ui, height, rows.len() + 1, |ui, range| {
            egui::Grid::new("airband_grid").striped(true).spacing([14.0, 2.0]).min_row_height(height - 2.0).start_row(range.start).show(ui, |ui| {
                for i in range {
                    if i == 0 {
                        for h in ["", "Channel", "Heard", "Signal", "Station", "Place", "Type", "Distance", "Expect", ""] {
                            ui.label(RichText::new(h).strong());
                        }
                        ui.end_row();
                        continue;
                    }
                    let Some(&(index, r)) = rows.get(i - 1) else { continue };
                    let s = &r.station;
                    let f = s.carrier();
                    let on = self.s.mode == crate::settings::Mode::Am && self.s.channel_freq.abs_diff(f) < 1_000;
                    if ui.selectable_label(on, "▶").on_hover_text("Listen (AM)").clicked() {
                        act = Some(Act::Tune(s.channel));
                    }
                    ui.label(RichText::new(format!("{:.3}", s.channel as f64 / 1e3)).monospace().strong())
                        .on_hover_text(format!("Tuned to {:.4} MHz{}", f as f64 / 1e6, if airband::is_narrow(s.channel) { ", an 8.33 kHz channel" } else { "" }));
                    let h = heard(f);
                    if h.count == 0 {
                        ui.label(RichText::new("not yet").weak());
                        ui.label("");
                    } else {
                        // recorded information is meant to be there all the time
                        let odd = !l.heard_station(s);
                        let text = if l.on_air(f, t) { "on the air".to_string() } else { when(h.last, now) };
                        let color = if odd { WARN } else { GOOD };
                        ui.label(RichText::new(if odd { "constant" } else { &text }).color(color)).on_hover_text(if odd {
                            "On nearly every time the app listened: probably interference, not people talking".to_string()
                        } else if r.shared.is_empty() {
                            format!("A signal {} times", h.count)
                        } else {
                            format!("A signal {} times, from this station or another on the same channel", h.count)
                        });
                        ui.label(format!("{:.0} dB", h.snr)).on_hover_text(format!("Strongest: {:.0} dB above the noise", h.best_snr));
                    }
                    let shared = if r.shared.is_empty() { String::new() } else { format!("  shared, +{}", r.shared.len()) };
                    ui.horizontal(|ui| {
                        ui.label(&s.call);
                        if !r.shared.is_empty() {
                            ui.label(RichText::new(shared).weak()).on_hover_text(format!("On the same channel:\n{}", r.shared.join("\n")));
                        }
                    });
                    let place: String = s.place.chars().take(42).collect();
                    ui.label(if s.code.len() == 4 { format!("{} {place}", s.code) } else { place }).on_hover_text(match airband::all().sources.get(s.source) {
                        Some(x) => format!("{}\nSource: {}, {}", s.place, x.name, x.date),
                        None => s.place.clone(),
                    });
                    ui.label(format!("{}{}", s.service.name(), if s.military { ", military" } else { "" }));
                    ui.label(match (s.radius_km > 0.0, r.distance_km) {
                        _ if s.source == usize::MAX => String::new(),
                        (true, 0.0) => "overhead".into(),
                        (_, d) => format!("{d:.0} km {}", compass(r.bearing)),
                    });
                    ui.label(if r.expect == Expect::Both { RichText::new(r.expect.text()).strong() } else { RichText::new(r.expect.text()).weak() });
                    if ui.small_button("🗑").on_hover_text("Take it off the list").clicked() {
                        // the user's own stations are the first rows, in the order of `own`
                        act = Some(if s.place == "Added by you" { Act::Remove(index) } else { Act::Hide(s.code.clone(), s.call.clone(), s.channel) });
                    }
                    ui.end_row();
                }
            });
        });
        ui.separator();
        let sources: Vec<String> = airband::all().sources.iter().map(|s| format!("{} ({})", s.name, s.date)).collect();
        ui.label(RichText::new(format!("Frequencies: {}. They change: not for navigation. In some countries listening to air traffic is not allowed.", sources.join(", "))).weak().small());

        match act {
            Some(Act::Tune(ch)) => self.tune_airband(ch),
            Some(Act::Hide(code, call, ch)) => self.s.airband.hidden.push((code, call, ch)),
            Some(Act::Remove(i)) => {
                // `rows` may be filtered: find the station itself
                if let Some(r) = self.airband_rows.rows.get(i) {
                    let (name, ch) = (r.station.call.clone(), r.station.channel);
                    if let Some(k) = self.s.airband.own.iter().position(|o| o.name == name && o.channel == ch) {
                        self.s.airband.own.remove(k);
                    }
                }
            }
            None => {}
        }
    }
}
