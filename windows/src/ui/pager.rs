//! PAGER panel (right side): the channel, the state of the network and the messages.
//!
//! Everything comes from `self.pager`, the engine's snapshot. The messages can name people and
//! places, so they are only shown: there is no log and no export, and "Cover texts" hides them
//! for a screenshot.

use super::wireless::{ago, mono};
use crate::app::RfaApp;
use crate::engine::Cmd;
use crate::pager::{CHANNELS, Kind, Message, PagerStatus, System};
use eframe::egui::{self, Color32, RichText};

const GOOD: Color32 = Color32::from_rgb(46, 157, 87);
const WARN: Color32 = Color32::from_rgb(208, 138, 0);
const BAD: Color32 = Color32::from_rgb(192, 57, 43);
/// Messages laid out at most; the rest is found with the search box.
const SHOWN: usize = 150;

/// Letters and digits as blocks: keeps the shape of a message, hides what it says.
fn covered(s: &str) -> String {
    s.chars().map(|c| if c.is_alphanumeric() { '█' } else { c }).collect()
}

fn matches(m: &Message, search: &str) -> bool {
    search.is_empty() || m.text.to_lowercase().contains(search) || m.to.iter().any(|t| format!("{t:07}").contains(search))
}

impl RfaApp {
    pub fn pager_panel(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        let empty = PagerStatus::default();
        // taken out for the time of drawing: copying 500 texts every frame would be a waste
        let taken = self.pager.take();
        let s = taken.as_ref().unwrap_or(&empty);

        // ---- channel
        let freq = self.s.pager.freq;
        let known = CHANNELS.iter().find(|c| c.1 == freq);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(known.map_or("Pagers", |c| c.0)).size(18.0).strong());
            ui.label(RichText::new(format!("{:.4} MHz · channel {:.0} dBFS", freq as f64 / 1e6, s.level_db)).weak());
        });
        let mut tune = None;
        ui.horizontal_wrapped(|ui| {
            for (name, f, about) in CHANNELS {
                if ui.selectable_label(f == freq, name).on_hover_text(format!("{:.4} MHz: {about}", f as f64 / 1e6)).clicked() {
                    tune = Some(f);
                }
            }
            ui.label(RichText::new("or click a signal in the spectrum").weak().small());
        });
        if let Some(f) = tune {
            self.set_channel(f);
        }
        if !self.running {
            ui.label(RichText::new("Press Start to listen.").color(WARN));
        }

        // ---- network
        let n = &s.flex;
        if n.frames > 0 {
            let clock = n.time.map_or(String::new(), |(h, m, _)| format!(" · network time {h:02}:{m:02}"));
            let date = n.date.map_or(String::new(), |(y, m, d)| format!(" {y}-{m:02}-{d:02}"));
            ui.label(format!("FLEX {} bit/s, {} levels · cycle {} frame {:03}{clock}{date}", n.baud * (n.levels / 2), n.levels, n.cycle, n.frame));
            quality(ui, n.words, n.repaired, n.lost).on_hover_text(format!(
                "{} frames. {} of {} texts had a correct checksum of their own.",
                n.frames, n.texts_ok, n.texts
            ));
        }
        if s.pocsag_batches > 0 {
            ui.label(format!("POCSAG · {} batches", s.pocsag_batches));
            quality(ui, s.pocsag_words, s.pocsag_repaired, s.pocsag_lost);
        }
        if self.running {
            match s.last_signal {
                None => ui.label(RichText::new("Waiting for a pager signal…").weak()),
                Some(t) if s.now - t > 10.0 => ui.label(RichText::new(format!("Last signal {} ago", ago(s.now, t))).weak()),
                _ => ui.label(RichText::new("Receiving").color(GOOD)),
            };
        }
        ui.separator();

        // ---- messages
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format!("Messages ({})", s.received)).strong());
            ui.add(egui::TextEdit::singleline(&mut self.pager_search).hint_text("Search text or number").desired_width(170.0));
            ui.checkbox(&mut self.s.pager.cover, "Cover texts").on_hover_text("Show blocks instead of letters, for a screenshot or when others are looking");
            if ui.small_button("Clear").clicked() {
                self.engine.send(Cmd::DecoderReset);
            }
        });
        ui.label(RichText::new("For your own use: in the Netherlands you may receive these messages, but not pass on or publish what they say. They are not saved, and are gone when you leave this mode.").weak().small());
        ui.add_space(4.0);
        let search = self.pager_search.trim().to_lowercase();
        let mut found = 0;
        for m in s.messages.iter().filter(|m| matches(m, &search)) {
            found += 1;
            if found <= SHOWN {
                message(ui, m, self.s.pager.cover);
            }
        }
        if found > SHOWN {
            ui.label(RichText::new(format!("{} older ones not shown", found - SHOWN)).weak());
        } else if found == 0 && s.received > 0 && !search.is_empty() {
            ui.label(RichText::new("Nothing found.").weak());
        }
        self.pager = taken;
    }
}

/// Reception quality from the error correction.
fn quality(ui: &mut egui::Ui, words: u64, repaired: u64, lost: u64) -> egui::Response {
    let share = |n: u64| n as f64 * 100.0 / words.max(1) as f64;
    let col = match share(lost) {
        x if x < 0.5 => GOOD,
        x if x < 5.0 => WARN,
        _ => BAD,
    };
    ui.label(RichText::new(format!("{:.1} % of the words repaired, {:.1} % lost", share(repaired), share(lost))).color(col))
}

fn message(ui: &mut egui::Ui, m: &Message, cover: bool) {
    ui.horizontal_wrapped(|ui| {
        ui.label(mono(&m.clock));
        let system = match m.system {
            System::Flex => "FLEX",
            System::Pocsag => "POCSAG",
        };
        ui.label(RichText::new(format!("{system} {}", m.baud)).weak().small()).on_hover_text(&m.channel);
        // an alarm can go to dozens of pagers
        let list = |n: usize| m.to.iter().take(n).map(|t| format!("{t:07}")).collect::<Vec<_>>().join(" ");
        let more = if m.to.len() > 4 { format!(" +{}", m.to.len() - 4) } else { String::new() };
        ui.label(mono(list(4) + &more).color(Color32::from_rgb(110, 160, 220))).on_hover_text(format!(
            "{}{}",
            if m.group { "Group call to " } else { "To " },
            list(200)
        ));
        if m.lost > 0 {
            ui.label(RichText::new("incomplete").color(WARN).small()).on_hover_text("Some words were beyond repair; they show as �");
        }
    });
    let special = |t: &str| RichText::new(t).weak().italics();
    let text = match m.kind {
        Kind::Tone => special("(tone only)"),
        Kind::Binary => special("(binary data)"),
        Kind::Secure => special("(encrypted)"),
        _ if m.text.is_empty() => special("(empty)"),
        _ => RichText::new(if cover { covered(&m.text) } else { m.text.clone() }).size(14.5),
    };
    ui.add(egui::Label::new(text).wrap());
    ui.add_space(5.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn covers_and_finds() {
        let m = Message { text: "Straat 12, Één".into(), to: vec![120_901], ..Default::default() };
        assert_eq!(covered(&m.text), "██████ ██, ███");
        assert!(matches(&m, "") && matches(&m, "straat") && matches(&m, "0120901") && !matches(&m, "weg"));
    }
}
