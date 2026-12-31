//! A weather station or tyre sensor in the ISM panel, with all its values.
//!
//! The number of a tyre sensor never changes, so it can tell that a certain car passed by: numbers are only
//! shown. There is no log and no export, and "Cover numbers" hides them for a screenshot.

use super::wireless::mono;
use crate::sensor::Sensor;
use eframe::egui::{self, Color32, RichText};

const WARN: Color32 = Color32::from_rgb(208, 138, 0);
const BLUE: Color32 = Color32::from_rgb(110, 160, 220);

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
    use crate::sensor::{Kind, Reading};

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
