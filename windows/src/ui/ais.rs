//! AIS panel (right side): what is received, a map around the antenna, the table of ships, the
//! details of the selected one, and the texts that coast stations send to everybody.
//!
//! Everything comes from `self.ais`, the engine's snapshot. The map is that of [`super::map`].

use super::map::Map;
use super::wireless::{ago, hdr, mono, shorten};
use crate::adsb::cpr::distance_bearing;
use crate::ais::message::{self, Group, Kind};
use crate::ais::{AisStatus, HALF_BAND, Station, country::country};
use crate::app::RfaApp;
use crate::engine::Cmd;
use crate::settings::ShipOrder;
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, RichText, Stroke, pos2, vec2};

const WARN: Color32 = Color32::from_rgb(208, 138, 0);
const BAD: Color32 = Color32::from_rgb(192, 57, 43);
/// Distances between the map's circles, km
const RINGS: [f64; 8] = [1.0, 2.0, 5.0, 10.0, 15.0, 25.0, 50.0, 100.0];
/// Farther than ships are usually heard, km
const FAR: f64 = 200.0;
/// Shown of the texts
const TEXTS: usize = 5;

const GROUPS: [(Group, &str, Color32); 7] = [
    (Group::Cargo, "cargo", Color32::from_rgb(110, 200, 110)),
    (Group::Tanker, "tanker", Color32::from_rgb(235, 140, 60)),
    (Group::Passenger, "passenger", Color32::from_rgb(90, 150, 240)),
    (Group::Working, "working", Color32::from_rgb(70, 205, 205)),
    (Group::Fishing, "fishing", Color32::from_rgb(235, 165, 165)),
    (Group::Pleasure, "pleasure", Color32::from_rgb(205, 110, 225)),
    (Group::Other, "other", Color32::from_gray(170)),
];
const FIXED: Color32 = Color32::from_rgb(225, 205, 90);

fn color(a: &Station) -> Color32 {
    match a.kind {
        Kind::Distress => BAD,
        _ if a.is_emergency() => BAD,
        Kind::Base | Kind::Mark => FIXED,
        Kind::Aircraft => Color32::WHITE,
        _ => {
            let g = message::group(a.said.ship_type);
            GROUPS.iter().find(|x| x.0 == g).map_or(Color32::GRAY, |x| x.2)
        }
    }
}

/// What it is, in a word or two.
fn what(a: &Station) -> &'static str {
    match a.kind {
        Kind::ClassA | Kind::ClassB => a.said.ship_type.map_or("ship", message::ship_type),
        Kind::Mark => a.said.mark.map_or("buoy or beacon", message::mark),
        k => k.name(),
    }
}

/// Is the position still where it is? Ships under way speak every few seconds, the others every
/// three minutes.
fn fresh(a: &Station, now: f64) -> bool {
    now - a.position_at < if a.moves() { 120.0 } else { 480.0 }
}

impl RfaApp {
    pub fn ais_panel(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        let empty = AisStatus::default();
        // taken out for the time of drawing, as a busy coast has hundreds of ships
        let taken = self.ais.take();
        let s = taken.as_ref().unwrap_or(&empty);
        self.ais_contents(ui, s, taken.is_some());
        self.ais = taken;
    }

    fn ais_contents(&mut self, ui: &mut egui::Ui, s: &AisStatus, received: bool) {
        let home = self.s.adsb.home;
        let ships = s.stations.iter().filter(|a| a.kind.is_ship()).count();
        let others = s.stations.len() - ships;
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(if ships == 1 { "1 ship".into() } else { format!("{ships} ships") }).size(18.0).strong());
            ui.label(RichText::new(format!("{others} other stations · {:.0} messages/min · noise {:.0} dBFS", s.per_minute, s.noise_db)).weak()).on_hover_ui(|ui| {
                ui.label(format!("{} messages: {} on channel A (161.975 MHz), {} on channel B (162.025 MHz)", s.messages, s.channels[0], s.channels[1]));
                for (kind, n) in &s.kinds {
                    ui.label(format!("{n}  {kind}"));
                }
            });
        });
        if !self.running {
            ui.label(RichText::new("Press Start to listen on 162 MHz.").color(WARN));
        } else if received && !s.in_band {
            ui.label(RichText::new(format!("The received band must hold 162 MHz and {:.0} kHz to either side.", HALF_BAND / 1e3)).color(BAD));
        }
        if let Some(ppm) = s.tuning_error_ppm().filter(|p| p.abs() > 5.0) {
            let text = format!("The receiver seems to be {:.0} ppm off. Above about 15 ppm ships get lost: correct it on the Source tab.", ppm.abs());
            ui.label(RichText::new(text).color(WARN)).on_hover_text(format!("All senders together are {:+.1} kHz beside their channels.", ppm * 0.162));
        }
        ui.separator();

        // ---- controls
        ui.horizontal_wrapped(|ui| {
            self.antenna_position(ui, "For the distances and the circles on the map.");
            ui.separator();
            ui.checkbox(&mut self.s.ais.others, "Coast stations and buoys").on_hover_text("Show them on the map and in the table, too. Emergency beacons and rescue aircraft are always shown.");
            if ui.small_button("Reset").on_hover_text("Forget all ships").clicked() {
                self.engine.send(Cmd::DecoderReset);
                self.ais_selected = None;
            }
        });
        self.own_gains(ui, "AIS");
        ui.add_space(4.0);

        let with_others = self.s.ais.others;
        let shown: Vec<&Station> = s.stations.iter().filter(|a| with_others || !matches!(a.kind, Kind::Base | Kind::Mark)).collect();
        let distance = |a: &Station| home.zip(a.said.place).map(|(h, p)| distance_bearing(h, p).0);

        // ---- map
        if let Some(c) = map(ui, &shown, s.now, home, self.ais_selected, &mut self.ais_zoom) {
            self.ais_selected = c;
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (_, name, c) in GROUPS {
                ui.label(RichText::new("●").color(c).small());
                ui.label(RichText::new(name).weak().small());
                ui.add_space(4.0);
            }
            ui.label(RichText::new("· mouse wheel: zoom, double-click: all").weak().small());
        });
        let nearest = shown.iter().filter_map(|a| distance(a)).fold(f64::MAX, f64::min);
        if nearest > FAR && nearest < f64::MAX {
            ui.label(RichText::new(format!("The nearest is {nearest:.0} km away. Is the antenna position right?")).color(WARN));
        }
        ui.add_space(4.0);

        // ---- selected one
        if let Some(a) = self.ais_selected.and_then(|i| s.stations.iter().find(|a| a.mmsi == i)) {
            details(ui, a, s.now, home);
            ui.separator();
        }
        if !s.texts.is_empty() {
            ui.label(RichText::new("Texts for everybody").strong());
            for t in s.texts.iter().take(TEXTS) {
                let from = s.stations.iter().find(|a| a.mmsi == t.mmsi).map_or(format!("{:09}", t.mmsi), Station::title);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(format!("{from}, {} ago:", ago(s.now, t.at).replace("now", "0 s"))).weak());
                    ui.label(&t.text);
                });
            }
            ui.separator();
        }
        if shown.is_empty() {
            ui.label(RichText::new("No ships yet. They are heard over 20 to 50 km at sea level, and farther from a high place, so this works near the coast, a harbour or a river. An antenna for 162 MHz is an upright wire of 46 cm.").weak());
            return;
        }

        // ---- table
        ui.horizontal(|ui| {
            ui.label(RichText::new("Ships").strong());
            let o = &mut self.s.ais.order;
            ui.label(RichText::new("by").weak());
            ui.selectable_value(o, ShipOrder::Name, "name");
            if home.is_some() {
                ui.selectable_value(o, ShipOrder::Distance, "distance");
            }
            ui.selectable_value(o, ShipOrder::Speed, "speed");
            ui.selectable_value(o, ShipOrder::Length, "length");
            ui.selectable_value(o, ShipOrder::Signal, "signal");
        });
        let mut list = shown;
        // those without a name last
        list.sort_by_key(|a| (a.said.name.is_none(), a.title()));
        match self.s.ais.order {
            ShipOrder::Name => {}
            ShipOrder::Distance => list.sort_by(|a, b| distance(a).unwrap_or(f64::MAX).total_cmp(&distance(b).unwrap_or(f64::MAX))),
            ShipOrder::Speed => list.sort_by(|a, b| b.said.speed_kt.unwrap_or(-1.0).total_cmp(&a.said.speed_kt.unwrap_or(-1.0))),
            ShipOrder::Length => list.sort_by_key(|a| std::cmp::Reverse(a.length_m().filter(|_| a.kind.is_ship()))),
            ShipOrder::Signal => list.sort_by(|a, b| b.level_db.total_cmp(&a.level_db)),
        }
        // emergencies on top, buoys and stations below the ships
        list.sort_by_key(|a| (!a.is_emergency(), matches!(a.kind, Kind::Base | Kind::Mark)));
        egui::Grid::new("ais").striped(true).num_columns(9).spacing([10.0, 2.0]).show(ui, |ui| {
            hdr(ui, &["Name", "Type", "Length", "Speed", "Course", "Distance", "Destination", "Signal", "Seen"]);
            for a in list {
                let text = RichText::new(shorten(&a.title(), 20)).strong();
                let text = if a.is_emergency() { text.color(BAD) } else { text };
                let picked = self.ais_selected == Some(a.mmsi);
                let r = ui.selectable_label(picked, text).on_hover_text(format!("{:09}  {}", a.mmsi, country(a.mmsi)));
                if r.clicked() {
                    self.ais_selected = (!picked).then_some(a.mmsi);
                }
                ui.label(RichText::new(what(a)).color(color(a)));
                let ship = a.kind.is_ship();
                ui.label(a.length_m().filter(|_| ship).map_or("—".into(), |l| format!("{l} m")));
                match a.said.speed_kt {
                    Some(v) => ui.label(format!("{v:.1} kt")).on_hover_text(format!("{:.0} km/h", v * 1.852)),
                    None => ui.label("—"),
                };
                ui.label(a.said.course.filter(|_| a.moves()).map_or("—".into(), |c| format!("{c:.0}°")));
                ui.label(distance(a).map_or("—".into(), |d| format!("{d:.1} km")));
                ui.label(a.said.destination.as_deref().map_or("—".into(), |d| shorten(d, 16)));
                ui.label(format!("{:.0} dB", a.level_db)).on_hover_text(format!("{} messages", a.messages));
                ui.label(ago(s.now, a.last));
                ui.end_row();
            }
        });
    }
}

/// Draws the map. Some(…) when the user clicked: the ship there, or none.
fn map(ui: &mut egui::Ui, list: &[&Station], now: f64, home: Option<(f64, f64)>, selected: Option<u32>, zoom: &mut f64) -> Option<Option<u32>> {
    let placed: Vec<(&Station, (f64, f64))> = list.iter().filter_map(|a| a.said.place.map(|p| (*a, p))).collect();
    let all: Vec<_> = placed.iter().map(|(a, q)| (*q, fresh(a, now))).collect();
    let (resp, m) = Map::show(ui, home, &all, &RINGS, *zoom);
    if resp.hovered() {
        // the wheel belongs to the map here, and not to the panel
        let turn = ui.input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta).y);
        *zoom = (*zoom * (turn as f64 / 250.0).exp()).clamp(1.0, 50.0);
    }
    if resp.double_clicked() {
        *zoom = 1.0;
    }
    let m = m?;
    let p = &m.painter;
    let small = FontId::proportional(11.0);
    // names that would cover another one are left out; the selected ship's comes first
    let mut names: Vec<Rect> = Vec::new();
    let mut in_turn: Vec<&(&Station, (f64, f64))> = placed.iter().collect();
    in_turn.sort_by_key(|(a, _)| (selected != Some(a.mmsi), !a.is_emergency(), std::cmp::Reverse(a.length_m())));
    for (a, q) in in_turn {
        let here = m.at(*q);
        let chosen = selected == Some(a.mmsi);
        let fresh = fresh(a, now);
        let col = if fresh { color(a) } else { color(a).gamma_multiply(0.35) };
        let trail: Vec<_> = a.trail.iter().map(|&t| m.at(t)).chain([here]).collect();
        p.line(trail, Stroke::new(if chosen { 2.0 } else { 1.0 }, col.gamma_multiply(if chosen { 1.0 } else { 0.5 })));
        symbol(p, a, here, col);
        if chosen {
            p.circle_stroke(here, 12.0, Stroke::new(1.5, Color32::WHITE));
        }
        if chosen || fresh && (a.kind.is_ship() || a.is_emergency()) {
            let col = if chosen { Color32::WHITE } else { Color32::from_gray(190) };
            let text = p.layout_no_wrap(a.title(), small.clone(), col);
            let place = Align2::LEFT_BOTTOM.anchor_size(here + vec2(9.0, -4.0), text.size());
            if names.iter().all(|n| !n.intersects(place)) {
                p.galley(place.min, text, col);
                names.push(place);
            }
        }
    }
    if !resp.clicked() {
        return None;
    }
    let mouse = resp.interact_pointer_pos().unwrap_or(pos2(0.0, 0.0));
    let nearest = placed.iter().map(|(a, q)| (a.mmsi, m.at(*q).distance(mouse))).min_by(|a, b| a.1.total_cmp(&b.1));
    Some(nearest.filter(|n| n.1 < 20.0).map(|n| n.0))
}

/// A hull that points where the ship does, a dot when that is unknown, a square for a coast station
/// and a diamond for a buoy.
fn symbol(p: &egui::Painter, a: &Station, here: Pos2, col: Color32) {
    let shape = |points: &[(f32, f32)], angle: f32| {
        let (sin, cos) = angle.to_radians().sin_cos();
        let points = points.iter().map(|&(x, y)| here + vec2(x * cos - y * sin, x * sin + y * cos)).collect();
        p.add(egui::Shape::convex_polygon(points, col, Stroke::NONE));
    };
    match (a.kind, a.direction()) {
        (Kind::Base, _) => shape(&[(-4.0, -4.0), (4.0, -4.0), (4.0, 4.0), (-4.0, 4.0)], 0.0),
        (Kind::Mark, _) if a.said.only_virtual => {
            p.circle_stroke(here, 4.0, Stroke::new(1.5, col));
        }
        (Kind::Mark, _) => shape(&[(0.0, -5.0), (5.0, 0.0), (0.0, 5.0), (-5.0, 0.0)], 0.0),
        (_, Some(d)) => shape(&[(0.0, -9.0), (4.0, -3.0), (4.0, 7.0), (-4.0, 7.0), (-4.0, -3.0)], d),
        (_, None) => {
            p.circle_filled(here, 4.0, col);
        }
    }
}

fn details(ui: &mut egui::Ui, a: &Station, now: f64, home: Option<(f64, f64)>) {
    let r = &a.said;
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(a.title()).size(17.0).strong());
        let about = [country(a.mmsi), what(a), if a.kind == Kind::ClassB { "class B" } else { "" }];
        ui.label(RichText::new(about.iter().filter(|t| !t.is_empty()).copied().collect::<Vec<_>>().join(" · ")).weak());
        if let Some(t) = r.status.map(message::status).filter(|t| !t.is_empty()) {
            ui.label(if a.is_emergency() { RichText::new(t).color(BAD).strong() } else { RichText::new(t) });
        }
        if r.adrift {
            ui.label(RichText::new("not where it belongs").color(BAD).strong());
        }
        if r.only_virtual {
            ui.label("exists only on the map");
        }
    });
    ui.label(mono(facts(a, now, home).join(" · ")).family(egui::FontFamily::Proportional));
}

/// Everything else that is known about it.
fn facts(a: &Station, now: f64, home: Option<(f64, f64)>) -> Vec<String> {
    let r = &a.said;
    let mut f = vec![format!("number {:09}", a.mmsi)];
    f.extend(r.callsign.as_ref().map(|c| format!("call sign {c}")));
    f.extend(r.imo.map(|i| format!("IMO {i}")));
    if let Some(l) = a.length_m() {
        f.push(a.width_m().map_or(format!("{l} m long"), |w| format!("{l} × {w} m")));
    }
    f.extend(r.draught_m.map(|d| format!("draught {d:.1} m")));
    f.extend(r.speed_kt.map(|v| format!("{v:.1} kt ({:.0} km/h)", v * 1.852)));
    f.extend(r.course.filter(|_| a.moves()).map(|c| format!("course {c:.0}°")));
    f.extend(r.heading.map(|h| format!("bow towards {h:.0}°")));
    f.extend(r.turn.filter(|t| t.abs() >= 1.0).map(|t| format!("turning {} by {:.0}° a minute", if t > 0.0 { "right" } else { "left" }, t.abs())));
    f.extend(r.alt_m.map(|h| format!("{h} m high")));
    f.extend(r.destination.as_ref().map(|d| format!("to {d}")));
    f.extend(r.eta.map(|(mo, d, h, mi)| format!("expected there on {d}-{mo:02} at {h:02}:{mi:02} UTC (day-month)")));
    f.extend(r.clock.as_ref().map(|c| format!("its clock: {c}")));
    if let Some(p) = r.place {
        f.push(format!("{:.4}, {:.4} ({} ago)", p.0, p.1, ago(now, a.position_at).replace("now", "0 s")));
        if let Some(h) = home {
            let (d, b) = distance_bearing(h, p);
            f.push(format!("{d:.1} km ({:.1} nautical miles) away, towards {b:.0}°", d / 1.852));
        }
    }
    f.push(format!("{} messages", a.messages));
    f
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ais::message::Report;

    #[test]
    fn words_for_a_ship() {
        let said = Report { ship_type: Some(70), size: Some([90, 30, 9, 9]), speed_kt: Some(0.1), course: Some(77.0), place: Some((52.0, 4.0)), ..Default::default() };
        let mut a = Station::default();
        (a.mmsi, a.said) = (2_442_000, said);
        assert_eq!((what(&a), a.title().as_str(), a.direction()), ("cargo", "002442000", None));
        let f = facts(&a, 5.0, Some((52.0, 5.0))).join("\n");
        assert!(f.contains("120 × 18 m") && f.contains("towards 270") && !f.contains("course"), "{f}");
        // standing still it speaks less often
        assert!(fresh(&a, 300.0));
        a.said.speed_kt = Some(9.0);
        assert!(!fresh(&a, 300.0) && a.direction() == Some(77.0));
    }
}
