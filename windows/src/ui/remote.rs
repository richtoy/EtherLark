//! REMOTE panel (right side): the frequency and the list of button presses.
//!
//! Everything comes from `self.remote`, the engine's snapshot. A code can open somebody's door, so
//! they are only shown: there is no log and no export, and "Cover codes" hides them for a
//! screenshot.

use super::wireless::mono;
use crate::app::RfaApp;
use crate::engine::Cmd;
use crate::remote::{CHANNELS, Message, RemoteStatus};
use eframe::egui::{self, Color32, RichText};

const GOOD: Color32 = Color32::from_rgb(46, 157, 87);
const WARN: Color32 = Color32::from_rgb(208, 138, 0);
const BLUE: Color32 = Color32::from_rgb(110, 160, 220);
/// Presses laid out at most; the rest is found with the search box.
const SHOWN: usize = 100;

/// Hides a code or number, but not how long it is.
pub(super) fn covered(s: String, cover: bool) -> String {
    if cover { "█".repeat(s.chars().count()) } else { s }
}

pub(super) fn matches(m: &Message, search: &str) -> bool {
    let has = |s: &str| s.to_lowercase().contains(search);
    has(m.name) || has(m.used) || m.known() && has(&m.code_text()) || m.info.serial.is_some_and(|n| has(&format!("{n:X}")))
}

impl RfaApp {
    pub fn remote_panel(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        let empty = RemoteStatus::default();
        // taken out for the time of drawing, instead of copying the list
        let taken = self.remote.take();
        let s = taken.as_ref().unwrap_or(&empty);

        // ---- frequency
        let freq = self.s.remote.freq;
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Remote controls").size(18.0).strong());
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
            ui.label(RichText::new("Waiting: press a button on a remote…").weak());
        } else {
            let list: Vec<_> = s.signals.iter().map(|x| format!("{:.3}", x.0 / 1e6)).collect();
            ui.label(RichText::new(format!("Signal at {} MHz", list.join(", "))).color(GOOD));
        }
        ui.separator();

        // ---- presses
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format!("Received ({})", s.received)).strong());
            ui.add(egui::TextEdit::singleline(&mut self.remote_search).hint_text("Search type, code or number").desired_width(170.0));
            ui.checkbox(&mut self.s.remote.cover, "Cover codes").on_hover_text("Show blocks instead of codes and serial numbers, for a screenshot or when others are looking");
            if ui.small_button("Clear").clicked() {
                self.engine.send(Cmd::DecoderReset);
            }
        });
        ui.label(RichText::new("Treat codes like keys: do not share them. They are not saved, and are gone when you leave this mode.").weak().small());
        ui.add_space(4.0);
        let search = self.remote_search.trim().to_lowercase();
        let mut found = 0;
        for m in s.messages.iter().filter(|m| matches(m, &search)) {
            found += 1;
            if found <= SHOWN {
                press(ui, m, self.s.remote.cover);
            }
        }
        if found > SHOWN {
            ui.label(RichText::new(format!("{} older ones not shown", found - SHOWN)).weak());
        } else if found == 0 && s.received > 0 {
            ui.label(RichText::new("Nothing found.").weak());
        }
        self.remote = taken;
    }
}

pub(super) fn press(ui: &mut egui::Ui, m: &Message, cover: bool) {
    let i = &m.info;
    ui.horizontal_wrapped(|ui| {
        ui.label(mono(&m.clock));
        ui.label(RichText::new(m.name).size(15.0).strong().color(if m.known() { BLUE } else { WARN }));
        ui.label(RichText::new(m.used).weak());
        if m.rolling {
            ui.label(RichText::new("rolling code").small().color(GOOD)).on_hover_text("Every press sends another code, so a copy of this one is of no use. The encrypted part is not decoded.");
        }
    });
    ui.horizontal_wrapped(|ui| {
        if !i.button.is_empty() {
            ui.label("Button");
            ui.label(RichText::new(&i.button).strong());
        }
        if let Some(n) = i.serial {
            ui.label("Serial number");
            ui.label(mono(covered(format!("{n:X}"), cover)));
        }
        if let Some(n) = i.counter {
            ui.label("Press no.");
            ui.label(mono(covered(n.to_string(), cover)));
        }
        if m.known() {
            ui.label("Code");
            ui.label(mono(covered(m.code_text(), cover)));
        }
    });
    if !i.note.is_empty() {
        // the notes of known types hold switch positions, which are the code itself
        let hide = cover && m.known();
        ui.label(if hide { covered(i.note.clone(), true) } else { i.note.clone() });
    }
    let mut about = format!(
        "{:.3} MHz · {:.0} dBFS · {} · {}",
        m.freq_hz / 1e6,
        m.level_db,
        if m.fsk { "FSK" } else { "OOK" },
        if m.frames == 1 { "sent once".into() } else { format!("sent {} times", m.frames) }
    );
    if m.known() {
        about += &format!(" · {} bits · shortest pulse {:.0} µs", m.bits, m.short_us);
    }
    ui.label(RichText::new(about).weak().small());
    if !m.also.is_empty() {
        ui.label(RichText::new(format!("Could also be: {}", m.also.join(", "))).weak().small())
            .on_hover_text("Many remotes use nearly the same pulses. The type shown fits best.");
    }
    ui.add_space(7.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn covers_and_finds() {
        let m = Message { name: "CAME", used: "gates", code: 0x2B6, bits: 12, ..Default::default() };
        assert_eq!(covered(m.code_text(), true), "███");
        assert!(["", "came", "gate", "2b6"].iter().all(|s| matches(&m, s)) && !matches(&m, "nice"));
    }
}
