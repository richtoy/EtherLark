//! HOME panel (right side): the channels, who was on the air in the last half minute, the devices
//! and the packets.
//!
//! Everything comes from `self.home`, the engine's snapshot. "Cover addresses" replaces them, for a
//! screenshot. Contents are never shown (see `crate::home`).

use super::wireless::{ago, hdr, mono};
use crate::app::RfaApp;
use crate::engine::Cmd;
use crate::home::ieee802154::Address;
use crate::home::{Class, Device, HomeStatus, Packet, Seen, System, To};
use crate::settings::SourceKind;
use eframe::egui::{self, Align2, Color32, FontId, RichText, Sense, Stroke, pos2, vec2};
use std::collections::BTreeMap;

const GOOD: Color32 = Color32::from_rgb(46, 157, 87);
const WARN: Color32 = Color32::from_rgb(208, 138, 0);
const BAD: Color32 = Color32::from_rgb(192, 57, 43);
const MESSAGE: Color32 = Color32::from_rgb(90, 160, 235);
const WAKE: Color32 = Color32::from_rgb(225, 165, 60);
/// Width of the time line, seconds.
const SPAN_S: f64 = 30.0;
/// Lines in the time line and in the list.
const ROWS: usize = 14;
const SHOWN: usize = 120;

fn class_color(c: Class) -> Color32 {
    match c {
        Class::Message => MESSAGE,
        Class::Confirmation => GOOD,
        Class::WakeUp => WAKE,
    }
}

/// How devices are called on the screen.
pub(super) struct Names<'a> {
    pub names: &'a BTreeMap<String, String>,
    pub cover: bool,
    pub devices: &'a [Seen],
}

impl Names<'_> {
    pub fn of(&self, d: &Device) -> String {
        if let Some(n) = self.names.get(&d.key()) {
            return n.clone();
        }
        if self.cover {
            // its place in the list says which one it is, and nothing else
            let i = self.devices.binary_search_by(|s| s.device.cmp(d));
            return i.map_or("device".into(), |i| format!("device {}", i + 1));
        }
        d.address_text()
    }
    pub fn from(&self, p: &Packet) -> String {
        p.from.map_or("?".into(), |address| self.of(&Device { system: p.system, network: p.network, address }))
    }
    pub fn to(&self, p: &Packet) -> String {
        match p.to {
            To::One(address) => self.of(&Device { system: p.system, network: p.network, address }),
            To::Several => "several".into(),
            To::All => "all".into(),
            To::Unknown => "?".into(),
        }
    }
}

impl RfaApp {
    pub fn home_panel(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        let empty = HomeStatus::default();
        // taken out for the time of drawing: copying all packets every frame would be a waste
        let taken = self.home.take();
        let s = taken.as_ref().unwrap_or(&empty);
        ui.horizontal_wrapped(|ui| {
            let heard = s.devices.iter().filter(|d| d.last.is_some()).count();
            ui.label(RichText::new(format!("{heard} smart home device{}", if heard == 1 { "" } else { "s" })).size(18.0).strong());
            ui.label(RichText::new(format!("{} packets at 868 MHz", s.received)).weak());
        });
        if !self.running {
            ui.label(RichText::new("Press Start to listen.").color(WARN));
        }
        channels(ui, s);

        // ---- controls
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.s.home.cover, "Cover addresses").on_hover_text("Numbers in place of addresses, for a screenshot");
            if ui.small_button("Reset").on_hover_text("Forget all devices and packets").clicked() {
                self.engine.send(Cmd::DecoderReset);
            }
            if self.s.source.kind == SourceKind::HackRf {
                ui.separator();
                let src = &mut self.s.source;
                ui.checkbox(&mut src.hackrf_amp, "RF amplifier");
                ui.label("LNA");
                ui.add(egui::Slider::new(&mut src.hackrf_lna, 0..=40).step_by(8.0).suffix(" dB"));
                ui.label("VGA");
                ui.add(egui::Slider::new(&mut src.hackrf_vga, 0..=62).step_by(2.0).suffix(" dB"));
            } else if self.s.source.kind != SourceKind::File {
                ui.label(RichText::new(format!("Gain {:.1} dB (Source tab). This mode keeps its own gain settings.", self.s.source.rtl_gain as f32 / 10.0)).weak().small());
            }
        });
        ui.add_space(4.0);

        if s.packets.is_empty() {
            ui.label(RichText::new("Nothing yet. These devices are silent most of the time: Tado valves talk every few minutes, a Z-Wave switch when it is used. An antenna of 8 cm (upright, near the devices) is right for 868 MHz.").weak());
            self.home = taken;
            return;
        }
        let names = Names { names: &self.s.home.names, cover: self.s.home.cover, devices: &s.devices };
        timeline(ui, s, &names);
        ui.add_space(6.0);
        if let Some(d) = devices(ui, s, &names, self.home_selected) {
            self.home_selected = d;
        }

        // ---- selected device
        if let Some(d) = self.home_selected.filter(|d| s.devices.iter().any(|x| x.device == *d)) {
            ui.horizontal_wrapped(|ui| {
                ui.label("Name of this device:");
                let key = d.key();
                let mut name = self.s.home.names.get(&key).cloned().unwrap_or_default();
                let hint = if d.system == System::Tado { "for example: valve kitchen" } else { "for example: lamp hall" };
                if ui.add(egui::TextEdit::singleline(&mut name).hint_text(hint).desired_width(180.0)).changed() {
                    if name.is_empty() {
                        self.s.home.names.remove(&key);
                    } else {
                        self.s.home.names.insert(key, name);
                    }
                }
                ui.label(RichText::new("only on this PC; also shown when addresses are covered").weak().small());
            });
        }
        ui.separator();

        // ---- packets
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Packets").strong());
            ui.checkbox(&mut self.s.home.confirmations, "confirmations");
            ui.checkbox(&mut self.s.home.wake_ups, "wake-up calls");
            if self.home_selected.is_some() {
                ui.label(RichText::new("only of the selected device").color(WARN));
                if ui.small_button("show all").clicked() {
                    self.home_selected = None;
                }
            }
        });
        let names = Names { names: &self.s.home.names, cover: self.s.home.cover, devices: &s.devices };
        let conf = &self.s.home;
        let wanted = |p: &&Packet| {
            let kind = match p.class {
                Class::Message => true,
                Class::Confirmation => conf.confirmations,
                Class::WakeUp => conf.wake_ups,
            };
            kind && self.home_selected.is_none_or(|d| {
                d.system == p.system && d.network == p.network && (p.from == Some(d.address) || p.to == To::One(d.address))
            })
        };
        egui::Grid::new("home-packets").striped(true).num_columns(8).spacing([10.0, 2.0]).show(ui, |ui| {
            hdr(ui, &["Time", "System", "From", "To", "What", "Bytes", "On air", "Signal"]);
            for p in s.packets.iter().filter(wanted).take(SHOWN) {
                packet(ui, p, &names);
            }
        });
        ui.add_space(4.0);
        ui.label(RichText::new("Only the outside of a message is shown, never what it says. Nothing is saved, and it is gone when you leave this mode.").weak().small());
        self.home = taken;
    }
}

fn channels(ui: &mut egui::Ui, s: &HomeStatus) {
    egui::Grid::new("home-channels").num_columns(6).spacing([12.0, 2.0]).show(ui, |ui| {
        hdr(ui, &["Channel", "Frequency", "Noise", "Frames", "Damaged", "In use"]);
        for c in &s.channels {
            ui.label(RichText::new(c.name).strong());
            ui.label(format!("{:.2} MHz", c.freq / 1e6));
            if !c.in_band {
                ui.label(RichText::new("not in the received band").color(BAD));
                ui.end_row();
                continue;
            }
            ui.label(format!("{:.0} dBFS", c.noise_db)).on_hover_text(format!("Level now: {:.0} dBFS", c.level_db));
            ui.label(format!("{}", c.frames));
            ui.label(format!("{}", c.broken)).on_hover_text("Frames with a wrong checksum: too weak, or two at the same time");
            ui.label(format!("{:.2} %", c.airtime * 100.0 / s.now.max(1.0))).on_hover_text("Share of the time that decoded frames took");
            ui.end_row();
        }
    });
}

/// Who was on the air in the last half minute: a line per device, a mark per packet.
fn timeline(ui: &mut egui::Ui, s: &HomeStatus, names: &Names) {
    let from = s.now - SPAN_S;
    let recent: Vec<&Packet> = s.packets.iter().take_while(|p| p.end > from).collect();
    let mut rows: Vec<Device> = Vec::new();
    for p in &recent {
        if let Some(address) = p.from {
            let d = Device { system: p.system, network: p.network, address };
            if !rows.contains(&d) {
                rows.push(d);
            }
        }
    }
    // a fixed order, so that the lines stay where they are
    rows.sort();
    let hidden = rows.len().saturating_sub(ROWS);
    rows.truncate(ROWS);

    let (row_h, label_w) = (17.0, 150.0);
    let h = row_h * rows.len().max(3) as f32 + 18.0;
    let (resp, p) = ui.allocate_painter(vec2(ui.available_width().min(1100.0), h), Sense::hover());
    let r = resp.rect;
    p.rect_filled(r, 4.0, Color32::from_gray(16));
    let (x0, x1) = (r.left() + label_w, r.right() - 6.0);
    let x = |t: f64| x0 + ((t - from) / SPAN_S) as f32 * (x1 - x0);
    let small = FontId::proportional(11.0);
    let grey = Color32::from_gray(130);
    for k in 0..=3 {
        let t = from + k as f64 * 10.0;
        p.vline(x(t), r.top()..=r.bottom() - 16.0, Stroke::new(1.0, Color32::from_gray(38)));
        let (text, side) = if k == 3 { ("now".to_string(), Align2::RIGHT_BOTTOM) } else { (format!("{} s ago", 30 - 10 * k), Align2::LEFT_BOTTOM) };
        p.text(pos2(x(t), r.bottom() - 2.0), side, text, small.clone(), grey);
    }
    if rows.is_empty() {
        p.text(pos2((x0 + x1) / 2.0, r.top() + 24.0), Align2::CENTER_CENTER, "silence", small.clone(), grey);
    }
    let clip = p.with_clip_rect(egui::Rect::from_min_max(r.min, pos2(x0 - 6.0, r.max.y)));
    for (i, d) in rows.iter().enumerate() {
        let y = r.top() + row_h * (i as f32 + 0.5) + 2.0;
        clip.text(pos2(r.left() + 6.0, y), Align2::LEFT_CENTER, format!("{}  {}", d.system.name(), names.of(d)), small.clone(), Color32::from_gray(200));
        p.hline(x0..=x1, y, Stroke::new(1.0, Color32::from_gray(38)));
        for q in recent.iter().filter(|q| q.from == Some(d.address) && q.system == d.system && q.network == d.network) {
            // a packet lasts milliseconds: too short to see at this scale, so never thinner than 2 px
            let (a, b) = (x(q.start.max(from)), x(q.end));
            let half = if q.class == Class::Confirmation { 3.0 } else { 6.0 };
            p.rect_filled(egui::Rect::from_min_max(pos2(a, y - half), pos2(b.max(a + 2.0), y + half)), 0.0, class_color(q.class));
        }
    }
    ui.horizontal_wrapped(|ui| {
        for (c, t) in [(Class::Message, "message"), (Class::Confirmation, "confirmation"), (Class::WakeUp, "wake-up call")] {
            ui.label(RichText::new("■").color(class_color(c)));
            ui.label(RichText::new(t).weak().small());
        }
        if hidden > 0 {
            ui.label(RichText::new(format!("{hidden} more devices not shown")).weak().small());
        }
    });
}

/// The table of devices, by network. Some(…) when the user clicked.
fn devices(ui: &mut egui::Ui, s: &HomeStatus, names: &Names, selected: Option<Device>) -> Option<Option<Device>> {
    let mut clicked = None;
    let mut group = None;
    egui::Grid::new("home-devices").striped(true).num_columns(7).spacing([12.0, 2.0]).show(ui, |ui| {
        hdr(ui, &["Device", "Messages", "Repeated", "Confirmed", "Transmitting", "Signal", "Heard"]);
        for d in &s.devices {
            let network = (d.device.system, d.device.network);
            if group != Some(network) {
                group = Some(network);
                let id = if names.cover { String::new() } else { d.device.network_text() };
                ui.label(RichText::new(d.device.system.name()).strong());
                ui.label(RichText::new(id).weak().small());
                ui.end_row();
            }
            let picked = selected == Some(d.device);
            let sleeps = d.listens.map_or(String::new(), |t| format!("Sleeps to save its battery, and listens every {t:.1} s.\n"));
            let about = sleeps + "Click to give it a name and to see only its packets";
            if ui.selectable_label(picked, mono(names.of(&d.device))).on_hover_text(about).clicked() {
                clicked = Some((!picked).then_some(d.device));
            }
            let Some(last) = d.last else {
                // e.g. a device out of range, or one that is gone but still called
                ui.label(RichText::new("not heard itself").weak()).on_hover_text("Others send to it: it may be out of range or switched off");
                for _ in 0..4 {
                    ui.label("");
                }
                ui.label(RichText::new(d.called.map_or("—".into(), |t| format!("called {}", ago(s.now, t)))).weak());
                ui.end_row();
                continue;
            };
            ui.label(format!("{}", d.messages)).on_hover_text(format!("{} frames in all, with confirmations and wake-up calls", d.frames));
            let share = d.repeats as f64 / d.messages.max(1) as f64;
            let text = RichText::new(format!("{}", d.repeats));
            ui.label(if d.repeats > 2 && share > 0.2 { text.color(WARN) } else { text }).on_hover_text("Sent again: the receiver didn't hear it, or its confirmation got lost");
            ui.label(if d.asked == 0 { "—".into() } else { format!("{} of {}", d.confirmed, d.asked) })
                .on_hover_text("Messages that were confirmed, of those that asked for it. Confirmations that are too weak here are missing.");
            ui.label(format!("{:.3} %", d.airtime * 100.0 / s.now.max(1.0))).on_hover_text("Share of the time that it was transmitting");
            ui.label(signal(d.snr_db)).on_hover_text("Strength over the noise, last packet");
            ui.label(ago(s.now, last));
            ui.end_row();
        }
    });
    clicked
}

fn signal(snr: f32) -> RichText {
    let col = match snr {
        x if x >= 20.0 => GOOD,
        x if x >= 12.0 => WARN,
        _ => BAD,
    };
    RichText::new(format!("{snr:.0} dB")).color(col)
}

fn packet(ui: &mut egui::Ui, p: &Packet, names: &Names) {
    ui.label(mono(&p.clock));
    ui.label(p.system.name()).on_hover_text(format!(
        "{} kbit/s, {:+.1} kHz from {:.2} MHz, deviation {:.1} kHz",
        p.speed,
        (p.freq - p.nominal()) / 1e3,
        p.nominal() / 1e6,
        p.deviation / 1e3
    ));
    ui.label(mono(names.from(p)));
    let to = ui.label(mono(names.to(p)));
    if !p.via.is_empty() {
        let via = p.via.iter().map(|&n| names.of(&Device { system: p.system, network: p.network, address: Address::Short(n as u16) }));
        to.on_hover_text(format!("passed on by {}", via.collect::<Vec<_>>().join(", ")));
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        ui.label(RichText::new("■").color(class_color(p.class)));
        ui.label(if p.count > 1 { format!("{} ×{}", p.kind, p.count) } else { p.kind.into() });
        if p.secure {
            ui.label("🔒").on_hover_text("The contents are encrypted");
        }
        if p.repeat {
            ui.label(RichText::new("repeated").color(WARN).small());
        }
        if p.confirmed {
            ui.label(RichText::new("✓").color(GOOD).strong()).on_hover_text("Confirmed by the receiver");
        }
    });
    ui.label(format!("{}", p.bytes));
    ui.label(format!("{:.1} ms", p.airtime * 1e3));
    ui.label(signal(p.snr_db));
    ui.end_row();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn covered_names() {
        let device = Device { system: System::ZWave, network: 0xC0DE_0001, address: Address::Short(7) };
        let own = BTreeMap::from([(device.key(), "lamp".to_string())]);
        let none = BTreeMap::new();
        assert_eq!(Names { names: &none, cover: false, devices: &[] }.of(&device), "node 7");
        assert!(!Names { names: &none, cover: true, devices: &[] }.of(&device).contains('7'));
        assert_eq!(Names { names: &own, cover: true, devices: &[] }.of(&device), "lamp");
    }
}
