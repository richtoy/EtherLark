//! The window with the public web receivers: pick one as the source.

use crate::adsb::cpr::distance_bearing;
use crate::app::RfaApp;
use crate::receivers::{Directory, Entry, List};
use eframe::egui::{self, RichText, vec2};

#[derive(Default)]
pub struct Window {
    pub open: bool,
    list: usize,
    lists: [Directory; 2],
    search: String,
    /// also those without a free place
    full: bool,
}

const COLUMNS: [(&str, f32); 6] = [("", 50.0), ("Name", 330.0), ("Antenna", 210.0), ("Distance", 72.0), ("Free", 58.0), ("SNR", 50.0)];

fn cell(ui: &mut egui::Ui, width: f32, text: RichText, hover: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, ui.spacing().interact_size.y), egui::Sense::hover());
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
    let r = child.add(egui::Label::new(text).truncate());
    if !hover.is_empty() {
        r.on_hover_text(hover);
    }
}

impl RfaApp {
    pub fn receivers_window(&mut self, ctx: &egui::Context) {
        let mut open = self.receivers.open;
        egui::Window::new("Public web receivers").open(&mut open).default_size([860.0, 560.0]).show(ctx, |ui| self.receivers_ui(ui));
        self.receivers.open &= open;
    }

    fn receivers_ui(&mut self, ui: &mut egui::Ui) {
        ui.label("These belong to people who share them, with room for a few listeners each. Please stop when you are done, and prefer one with free places.");
        let w = &mut self.receivers;
        ui.horizontal_wrapped(|ui| {
            for (i, l) in List::ALL.into_iter().enumerate() {
                ui.selectable_value(&mut w.list, i, l.name());
            }
            ui.add(egui::TextEdit::singleline(&mut w.search).hint_text("Search name, antenna or address").desired_width(230.0));
            ui.checkbox(&mut w.full, "Also full ones");
            ui.hyperlink_to("List on the web", List::ALL[w.list].page());
        });
        let list = List::ALL[w.list];
        let dir = w.lists[w.list].clone();
        dir.refresh(list, ui.ctx());
        let state = dir.0.lock();
        if state.loading {
            ui.label(RichText::new("Getting the list…").weak());
        }
        if let Some(e) = &state.error {
            ui.label(RichText::new(e).color(ui.visuals().warn_fg_color));
        }
        let home = self.s.adsb.home;
        let search = w.search.trim().to_lowercase();
        let has = |s: &str| s.to_lowercase().contains(&search);
        let mut rows: Vec<(Option<f64>, &Entry)> = state
            .entries
            .iter()
            .filter(|e| (w.full || e.free() > 0) && (has(&e.name) || has(&e.antenna) || has(&e.address)))
            .map(|e| (home.zip(e.position).map(|(a, b)| distance_bearing(a, b).0), e))
            .collect();
        // nearest first; without a position of one's own, best signal first
        let snr = |e: &Entry| e.snr.unwrap_or(-1.0);
        rows.sort_by(|a, b| {
            let near = a.0.unwrap_or(f64::MAX).total_cmp(&b.0.unwrap_or(f64::MAX));
            near.then(snr(b.1).total_cmp(&snr(a.1)))
        });
        if home.is_none() && !rows.is_empty() {
            ui.label(RichText::new("Set your position in the ADS-B mode to see distances. It stays on this computer.").weak().small());
        }
        ui.horizontal(|ui| {
            for (name, width) in COLUMNS {
                cell(ui, width, RichText::new(name).strong(), if name == "SNR" { "Signal over noise on shortwave as the receiver measured it: higher is a quieter place or a better antenna" } else { "" });
            }
        });
        let mut chosen = None;
        let height = ui.spacing().interact_size.y;
        egui::ScrollArea::both().auto_shrink(false).show_rows(ui, height, rows.len(), |ui, range| {
            for (km, e) in &rows[range] {
                ui.horizontal(|ui| {
                    let button = egui::Button::new("Use").min_size(vec2(COLUMNS[0].1, height));
                    if ui.add_enabled(!self.running, button).on_disabled_hover_text("Stop the source first").clicked() {
                        chosen = Some((e.address.clone(), e.name.clone()));
                    }
                    let band = e.band.map_or(String::new(), |(a, b)| format!("\n{} to {} MHz", a as f64 / 1e6, b as f64 / 1e6));
                    cell(ui, COLUMNS[1].1, RichText::new(&e.name), &format!("{}\n{}{band}", e.name, e.address));
                    cell(ui, COLUMNS[2].1, RichText::new(&e.antenna), &e.antenna);
                    cell(ui, COLUMNS[3].1, RichText::new(km.map_or("?".into(), |k| format!("{k:.0} km"))), "");
                    cell(ui, COLUMNS[4].1, RichText::new(format!("{} of {}", e.free(), e.places)), "");
                    cell(ui, COLUMNS[5].1, RichText::new(e.snr.map_or("?".into(), |v| format!("{v:.0} dB"))), "");
                });
            }
        });
        drop(rows);
        drop(state);
        if let Some((address, name)) = chosen {
            self.s.source.kiwi_address = address;
            self.receivers.open = false;
            self.toast(format!("{name}: press Start to listen"));
        }
    }
}
