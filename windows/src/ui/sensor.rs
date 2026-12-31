//! SENSOR panel (right side): the frequency, and one entry per weather station or tyre sensor.
//!
//! Everything comes from `self.sensor`, the engine's snapshot. The number of a tyre sensor never changes, so it can tell
//! that a certain car passed by: numbers are only shown. There is no log and no export, and "Cover numbers" hides
//! them for a screenshot.

use super::wireless::mono;
use crate::app::RfaApp;
use crate::engine::Cmd;
use crate::sensor::{CHANNELS, Kind, Sensor, SensorStatus};
use eframe::egui::{self, Color32, RichText};

const GOOD: Color32 = Color32::from_rgb(46, 157, 87);
const WARN: Color32 = Color32::from_rgb(208, 138, 0);
const BLUE: Color32 = Color32::from_rgb(110, 160, 220);
/// Sensors laid out at most, for each kind; the rest is found with the search box.
const SHOWN: usize = 100;

pub(super) fn number(s: &Sensor, cover: bool) -> Option<String> {
    let n = format!("{:X}", s.reading.id?);
    Some(if cover { "█".repeat(n.len()) } else { n })
}

pub(super) fn matches(s: &Sensor, search: &str) -> bool {
    let has = |t: &str| t.to_lowercase().contains(search);
    has(s.name) || has(s.used) || number(s, false).is_some_and(|n| has(&n))
}

/// The same value in other units, for the mouse pointer
fn other_units(what: &str, s: &Sensor) -> Option<String> {
    let r = &s.reading;
    match what {
        "pressure" => r.tyre_kpa.map(|k| format!("{:.1} psi, {k:.0} kPa above the air around", k / 6.894_76)),
        "wind" => r.wind.map(|w| format!("{:.0} km/h", w * 3.6)),
        "gusts" => r.gust.map(|w| format!("{:.0} km/h", w * 3.6)),
        "temperature" => r.temperature.map(|t| format!("{:.1} °F", t * 1.8 + 32.0)),
        "rain counter" => Some("Counts on for ever, or from the last change of the battery. The rain of today is the difference with this morning.".into()),
        _ => None,
    }
}

impl RfaApp {
    pub fn sensor_panel(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        let empty = SensorStatus::default();
        // taken out for the time of drawing, instead of copying the list
        let taken = self.sensor.take();
        let s = taken.as_ref().unwrap_or(&empty);

        // ---- frequency
        let freq = self.s.sensor.freq;
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Weather stations and tyre sensors").size(18.0).strong());
            ui.label(RichText::new(format!("{:.3} MHz ± 1 MHz", freq as f64 / 1e6)).weak());
        });
        let mut tune = None;
        ui.horizontal_wrapped(|ui| {
            for (name, f, about) in CHANNELS {
                if ui.selectable_label(f == freq, name).on_hover_text(format!("{:.2} MHz: {about}", f as f64 / 1e6)).clicked() {
                    tune = Some(f);
                }
            }
            ui.label(RichText::new("MHz").weak().small());
        });
        if let Some(f) = tune {
            self.set_channel(f);
        }
        if !self.running {
            ui.label(RichText::new("Press Start to listen.").color(WARN));
        } else if s.signals.is_empty() {
            ui.label(RichText::new("Waiting. Weather sensors send every 15 to 90 seconds, most tyre sensors only while driving.").weak());
        } else {
            let list: Vec<_> = s.signals.iter().map(|x| format!("{:.3}", x / 1e6)).collect();
            ui.label(RichText::new(format!("Signal at {} MHz", list.join(", "))).color(GOOD));
        }
        ui.separator();

        // ---- sensors
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.s.sensor.weather, "Weather");
            ui.checkbox(&mut self.s.sensor.tyres, "Tyres");
            ui.add(egui::TextEdit::singleline(&mut self.sensor_search).hint_text("Search type or number").desired_width(150.0));
            ui.checkbox(&mut self.s.sensor.cover, "Cover numbers").on_hover_text("Show blocks instead of the numbers of the sensors, for a screenshot or when others are looking");
            if ui.small_button("Clear").clicked() {
                self.engine.send(Cmd::DecoderReset);
            }
        });
        ui.add_space(4.0);
        let search = self.sensor_search.trim().to_lowercase();
        for (kind, title, wanted) in [(Kind::Weather, "Weather", self.s.sensor.weather), (Kind::Tyre, "Tyres", self.s.sensor.tyres)] {
            if !wanted {
                continue;
            }
            let found: Vec<&Sensor> = s.sensors.iter().filter(|x| x.kind == kind && matches(x, &search)).collect();
            ui.label(RichText::new(format!("{title} ({})", found.len())).strong());
            if kind == Kind::Tyre {
                ui.label(RichText::new("The number of a tyre sensor belongs to one car: do not share it. Numbers are not saved, and a sensor is forgotten after ten minutes.").weak().small());
            }
            ui.add_space(3.0);
            for x in found.iter().take(SHOWN) {
                entry(ui, x, self.s.sensor.cover);
            }
            if found.len() > SHOWN {
                ui.label(RichText::new(format!("{} more not shown", found.len() - SHOWN)).weak());
            }
            ui.add_space(6.0);
        }
        self.sensor = taken;
    }
}

pub(super) fn entry(ui: &mut egui::Ui, s: &Sensor, cover: bool) {
    let r = &s.reading;
    ui.horizontal_wrapped(|ui| {
        ui.label(mono(&s.clock));
        ui.label(RichText::new(s.name).size(15.0).strong().color(BLUE));
        ui.label(RichText::new(s.used).weak());
    });
    ui.horizontal_wrapped(|ui| {
        for (what, value) in r.values() {
            // these speak for themselves
            if !matches!(what, "temperature" | "humidity") {
                ui.label(RichText::new(what).weak());
            }
            // a number and its unit stay on one line
            let l = ui.label(RichText::new(value.replace(' ', "\u{a0}")).size(15.0).strong());
            if let Some(other) = other_units(what, s) {
                l.on_hover_text(other);
            }
            ui.add_space(6.0);
        }
        if r.battery_low == Some(true) {
            ui.label(RichText::new("battery low").color(WARN));
        }
    });
    if !r.note.is_empty() {
        ui.label(&r.note);
    }
    ui.horizontal_wrapped(|ui| {
        if let Some(n) = number(s, cover) {
            ui.label(RichText::new("Number").weak().small());
            ui.label(mono(n).small());
        }
        if let Some(c) = r.channel {
            ui.label(RichText::new(format!("· Channel {c}")).weak().small());
        }
        let about = format!(
            "· {:.3} MHz · {:.0} dBFS · {} · {}",
            s.freq_hz / 1e6,
            s.level_db,
            if s.fsk { "FSK" } else { "OOK" },
            if s.heard == 1 { "heard once".into() } else { format!("heard {} times", s.heard) }
        );
        ui.label(RichText::new(about).weak().small());
    });
    if !s.also.is_empty() {
        ui.label(RichText::new(format!("Could also be: {}", s.also.join(", "))).weak().small())
            .on_hover_text("Some types look nearly the same and have only a short checksum, or none. The type shown fits best.");
    }
    ui.add_space(7.0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sensor::Reading;

    #[test]
    fn covers_and_finds() {
        let s = Sensor {
            name: "Renault",
            used: "Dacia",
            kind: Kind::Tyre,
            reading: Reading { id: Some(0x31_4159), tyre_kpa: Some(220.6), ..Default::default() },
            also: vec![],
            freq_hz: 433.92e6,
            level_db: -20.0,
            fsk: true,
            heard: 1,
            last: 0.0,
            clock: String::new(),
        };
        assert_eq!((number(&s, true).unwrap(), number(&s, false).unwrap()), ("██████".into(), "314159".into()));
        assert!(["", "renault", "dacia", "3141"].iter().all(|t| matches(&s, t)) && !matches(&s, "bmw"));
        assert_eq!(other_units("pressure", &s).unwrap(), "32.0 psi, 221 kPa above the air around");
    }
}
