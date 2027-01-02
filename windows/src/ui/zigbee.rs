//! Zigbee band of the ISM panel (right side): the 16 channels, the networks on them, who was on the air in the last seconds, the
//! devices and the packets.
//!
//! Everything comes from `self.zigbee`, the engine's snapshot. "Cover numbers" replaces addresses, for a screenshot.
//! Contents are never shown (see `crate::zigbee`).

use super::wireless::{ago, hdr, mono, shorten};
use crate::app::RfaApp;
use crate::engine::Cmd;
use crate::home::ieee802154::Address;
use crate::settings::{SourceKind, ZigbeeConfig};
use crate::zigbee::{ALL, CHANNELS, Class, Device, Family, Packet, Seen, To, ZigbeeStatus, freq};
use eframe::egui::{self, Align2, Color32, FontId, RichText, Sense, Stroke, pos2, vec2};
use std::collections::BTreeMap;

const GOOD: Color32 = Color32::from_rgb(46, 157, 87);
const WARN: Color32 = Color32::from_rgb(208, 138, 0);
const BAD: Color32 = Color32::from_rgb(192, 57, 43);
const MESSAGE: Color32 = Color32::from_rgb(90, 160, 235);
const UPKEEP: Color32 = Color32::from_rgb(225, 165, 60);
/// Width of the time line, seconds.
const SPAN_S: f64 = 20.0;
/// Lines in the time line and in the list.
const ROWS: usize = 14;
const SHOWN: usize = 120;

fn class_color(c: Class) -> Color32 {
    match c {
        Class::Message => MESSAGE,
        Class::Confirmation => GOOD,
        Class::Upkeep => UPKEEP,
    }
}

/// How devices are called on the screen.
struct Names<'a> {
    names: &'a BTreeMap<String, String>,
    cover: bool,
    devices: &'a [Seen],
}

impl Names<'_> {
    fn of(&self, d: Device) -> String {
        let i = self.devices.binary_search_by(|s| s.device.cmp(&d));
        let own = i.ok().and_then(|i| self.devices[i].keys().into_iter().flatten().find_map(|k| self.names.get(&k)));
        match (own, i) {
            (Some(n), _) => n.clone(),
            // its place in the list says which one it is, and nothing else
            (_, Ok(i)) if self.cover => format!("device {}", i + 1),
            _ if self.cover => "device".into(),
            _ => d.address_text(),
        }
    }
    fn one(&self, network: u16, a: Option<Address>) -> String {
        a.map_or("?".into(), |address| self.of(Device { network, address }))
    }
    fn to(&self, network: u16, to: To) -> String {
        match to {
            To::One(a) => self.one(network, Some(a)),
            To::All => "all".into(),
            To::Unknown => "?".into(),
        }
    }
}

impl RfaApp {
    pub fn zigbee_panel(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        let empty = ZigbeeStatus { rate_ok: true, ..Default::default() };
        // taken out for the time of drawing, instead of copying the lists
        let taken = self.zigbee.take();
        let s = taken.as_ref().unwrap_or(&empty);
        let mut choose = None;

        // ---- channel and gain
        let channel = self.s.zigbee.channel;
        let file = self.s.source.kind == SourceKind::File;
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Zigbee and Thread").size(18.0).strong());
            let now: Vec<_> = s.channels.iter().filter(|c| c.now).map(|c| c.number).collect();
            if let (Some(a), Some(b), true) = (now.first(), now.last(), self.running) {
                ui.label(RichText::new(format!("receiving channels {a} to {b}")).weak());
            }
        });
        let go = ui.horizontal_wrapped(|ui| self.ism_bands(ui)).inner;
        if !file {
            ui.horizontal_wrapped(|ui| {
                ui.label("Channel");
                ui.spacing_mut().item_spacing.x = 3.0;
                if ui.selectable_label(channel == ALL, "All in turn").on_hover_text("Four channels at a time, to find the networks. Then choose the channel of yours, to miss nothing.").clicked() {
                    choose = Some(ALL);
                }
                for c in CHANNELS {
                    let hue = if matches!(c, 11 | 15 | 20 | 25) { ". A Philips Hue bridge uses 11, 15, 20 or 25." } else { "" };
                    if ui.selectable_label(channel == c, c.to_string()).on_hover_text(format!("{:.0} MHz{hue}", freq(c) / 1e6)).clicked() {
                        choose = Some(c);
                    }
                }
            });
        }
        if self.s.source.kind == SourceKind::HackRf {
            ui.horizontal_wrapped(|ui| {
                let src = &mut self.s.source;
                ui.checkbox(&mut src.hackrf_amp, "RF amplifier");
                ui.label("LNA");
                ui.add(egui::Slider::new(&mut src.hackrf_lna, 0..=40).step_by(8.0).suffix(" dB"));
                ui.label("VGA");
                ui.add(egui::Slider::new(&mut src.hackrf_vga, 0..=62).step_by(2.0).suffix(" dB"));
                if channel == ALL {
                    ui.label("stay");
                    ui.add(egui::DragValue::new(&mut self.s.zigbee.dwell_ms).range(200..=60_000).speed(50).suffix(" ms")).on_hover_text("Time on each four channels");
                }
            });
        }
        self.wireless_warnings(ui, s.rate_ok, s.dropped, s.load);
        ui.add_space(4.0);
        if let Some(c) = channels(ui, s, channel).filter(|_| !file) {
            choose = Some(c);
        }

        if s.packets.is_empty() {
            ui.label(RichText::new("Nothing yet. Switch a lamp: the command goes to the lamps by radio. Lamps also greet each other every 15 seconds or so. The HackRF needs an antenna for 2.4 GHz, such as one from a Wi-Fi router.").weak());
        } else {
            ui.add_space(4.0);
            if let Some(c) = networks(ui, s, self.s.ism.cover, channel).filter(|_| !file) {
                choose = Some(c);
            }
            ui.separator();
            self.zigbee_lists(ui, s);
        }
        self.zigbee = taken;
        if let Some(c) = choose {
            self.set_zigbee_channel(c);
        }
        self.go_to_ism(go);
    }

    fn zigbee_lists(&mut self, ui: &mut egui::Ui, s: &ZigbeeStatus) {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("On the air").strong());
            ui.checkbox(&mut self.s.ism.cover, "Cover numbers").on_hover_text("Show no addresses, for a screenshot or when others are looking");
            if ui.small_button("Clear").on_hover_text("Forget everything heard; names stay").clicked() {
                self.engine.send(Cmd::DecoderReset);
            }
        });
        let conf = &self.s.zigbee;
        let names = Names { names: &conf.names, cover: self.s.ism.cover, devices: &s.devices };
        timeline(ui, s, &names);
        ui.add_space(6.0);
        if let Some(d) = devices(ui, s, &names, self.zigbee_selected) {
            self.zigbee_selected = d;
        }
        let selected = self.zigbee_selected.and_then(|d| s.devices.iter().find(|x| x.device == d));
        let renamed = selected.and_then(|d| name_field(ui, d, conf));
        ui.separator();

        // ---- packets
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Packets").strong());
            ui.checkbox(&mut self.s.zigbee.confirmations, "confirmations").on_hover_text("The short answer \"I got it\". Confirmed messages have a ✓ anyway.");
            ui.checkbox(&mut self.s.zigbee.upkeep, "upkeep").on_hover_text("What keeps the network going: greetings, questions of sleeping devices, route finding");
            if selected.is_some() {
                ui.label(RichText::new("only of the selected device").color(WARN));
                if ui.small_button("show all").clicked() {
                    self.zigbee_selected = None;
                }
            }
        });
        let conf = &self.s.zigbee;
        let names = Names { names: &conf.names, cover: self.s.ism.cover, devices: &s.devices };
        let wanted = |p: &&Packet| {
            let class = match p.class {
                Class::Message => true,
                Class::Confirmation => conf.confirmations,
                Class::Upkeep => conf.upkeep,
            };
            let with = |a: Address| p.from == Some(a) || p.hop_from == Some(a) || p.to == To::One(a) || p.hop_to == To::One(a) || p.relays.contains(&a);
            class && selected.is_none_or(|d| d.device.network == p.network && with(d.device.address))
        };
        egui::Grid::new("zigbee-packets").striped(true).num_columns(7).spacing([10.0, 2.0]).show(ui, |ui| {
            hdr(ui, &["Time", "Ch", "From", "To", "What", "Bytes", "Signal"]);
            for p in s.packets.iter().filter(wanted).take(SHOWN) {
                packet(ui, p, &names);
            }
        });
        ui.add_space(4.0);
        ui.label(RichText::new("Only the outside of a message is shown, never what it says; that is encrypted. Only the names you give are saved; the rest is gone when you leave this band.").weak().small());
        if let (Some(name), Some(d)) = (renamed, selected) {
            set_name(&mut self.s.zigbee.names, d, name);
        }
    }
}

/// The field for the name of a device. Some: it was changed.
fn name_field(ui: &mut egui::Ui, d: &Seen, conf: &ZigbeeConfig) -> Option<String> {
    ui.horizontal_wrapped(|ui| {
        ui.label("Name of this device:");
        let mut name = d.keys().into_iter().flatten().find_map(|k| conf.names.get(&k)).cloned().unwrap_or_default();
        let changed = ui.add(egui::TextEdit::singleline(&mut name).id_salt("zigbee-name").hint_text("for example: lamp hall").desired_width(180.0)).changed();
        ui.label(RichText::new("only on this PC; also shown when numbers are covered").weak().small());
        changed.then_some(name)
    })
    .inner
}

/// Keeps one name per device, under the best address that is known.
fn set_name(names: &mut BTreeMap<String, String>, d: &Seen, name: String) {
    let keys = d.keys();
    for k in keys.iter().flatten() {
        names.remove(k);
    }
    if let Some(k) = keys.into_iter().flatten().next().filter(|_| !name.is_empty()) {
        names.insert(k, name);
    }
}

/// How much is going on in each channel. Some: one was clicked.
fn channels(ui: &mut egui::Ui, s: &ZigbeeStatus, chosen: u8) -> Option<u8> {
    let h = super::layout::plot_height(ui, 84.0);
    let (resp, p) = ui.allocate_painter(vec2(ui.available_width().clamp(200.0, 1100.0), h), Sense::click());
    let r = resp.rect;
    p.rect_filled(r, 4.0, Color32::from_gray(16));
    let (small, grey) = (FontId::proportional(11.0), Color32::from_gray(130));
    let plot = egui::Rect::from_min_max(pos2(r.left() + 34.0, r.top() + 8.0), pos2(r.right() - 6.0, r.bottom() - 16.0));
    // a square root, as Zigbee uses little of the time and Wi-Fi much
    let y = |share: f64| plot.bottom() - share.clamp(0.0, 1.0).sqrt() as f32 * plot.height();
    for share in [0.01, 0.1, 0.5, 1.0] {
        p.hline(plot.x_range(), y(share), Stroke::new(1.0, Color32::from_gray(38)));
        p.text(pos2(plot.left() - 4.0, y(share)), Align2::RIGHT_CENTER, format!("{:.0} %", share * 100.0), small.clone(), grey);
    }
    let w = plot.width() / s.channels.len().max(16) as f32;
    let at = |i: usize| plot.left() + w * i as f32;
    for (i, c) in s.channels.iter().enumerate() {
        let bar = |share: f64, color: Color32, slim: f32| {
            let top = y(share).min(plot.bottom());
            p.rect_filled(egui::Rect::from_min_max(pos2(at(i) + slim, top), pos2(at(i) + w - slim, plot.bottom())), 1.0, color);
        };
        if c.seconds > 0.0 {
            bar(c.busy / c.seconds, Color32::from_gray(70), w * 0.12);
            bar(c.airtime / c.seconds, MESSAGE, w * 0.28);
        }
        let color = if c.number == chosen { WARN } else if c.now { Color32::from_gray(220) } else { grey };
        p.text(pos2(at(i) + w / 2.0, r.bottom() - 2.0), Align2::CENTER_BOTTOM, c.number.to_string(), small.clone(), color);
    }
    let over = |x: f32| s.channels.get(((x - plot.left()) / w).max(0.0) as usize);
    let clicked = resp.clicked().then(|| resp.interact_pointer_pos()).flatten().and_then(|x| over(x.x)).map(|c| c.number);
    if let Some(c) = resp.hover_pos().and_then(|x| over(x.x)) {
        let share = |t: f64| t * 100.0 / c.seconds.max(1e-9);
        resp.on_hover_text(format!(
            "Channel {} ({:.0} MHz)\n{:.0} s listened\nZigbee and the like: {:.2} % of the time\nanything at all: {:.1} %, mostly Wi-Fi and Bluetooth\n{} frames, {} damaged\nnoise {:.0} dBFS\nClick to stay on it",
            c.number,
            freq(c.number) / 1e6,
            c.seconds,
            share(c.airtime),
            share(c.busy),
            c.frames,
            c.broken,
            c.noise_db
        ));
    }
    ui.horizontal_wrapped(|ui| {
        for (color, t) in [(MESSAGE, "Zigbee and Thread"), (Color32::from_gray(110), "anything, mostly Wi-Fi")] {
            ui.label(RichText::new("■").color(color));
            ui.label(RichText::new(t).weak().small());
        }
        ui.label(RichText::new("share of the time").weak().small());
    });
    clicked
}

/// Some: stay on this channel.
fn networks(ui: &mut egui::Ui, s: &ZigbeeStatus, cover: bool, chosen: u8) -> Option<u8> {
    let mut stay = None;
    egui::Grid::new("zigbee-networks").striped(true).num_columns(8).spacing([12.0, 2.0]).show(ui, |ui| {
        hdr(ui, &["Network", "Kind", "Channel", "Devices", "Maker", "Signal", "Heard", ""]);
        for (i, n) in s.networks.iter().take(20).enumerate() {
            ui.label(if cover { format!("network {}", i + 1).into() } else { mono(format!("{:04X}", n.number)) }).on_hover_text("A number that the network chose when it was set up");
            ui.label(RichText::new(n.family.name()).strong());
            ui.label(format!("{}", n.channel)).on_hover_text(format!("{:.0} MHz", freq(n.channel) / 1e6));
            ui.label(n.devices.to_string()).on_hover_text("Heard, or spoken to");
            ui.label(n.maker.unwrap_or("—")).on_hover_text("Of most of its devices, from their long addresses. Lamps send these with every message.");
            ui.label(signal(n.snr_db)).on_hover_text("The strongest device, over the noise");
            ui.label(ago(s.now, n.last));
            ui.horizontal(|ui| {
                if chosen != n.channel && ui.small_button("Stay here").on_hover_text("Listen to this channel all the time").clicked() {
                    stay = Some(n.channel);
                }
                if n.open == Some(true) {
                    ui.label(RichText::new("open for new devices").color(WARN));
                }
            });
            ui.end_row();
        }
    });
    stay
}

/// Who was on the air in the last seconds: a line per device, a mark per packet.
fn timeline(ui: &mut egui::Ui, s: &ZigbeeStatus, names: &Names) {
    let from = s.now - SPAN_S;
    let recent: Vec<&Packet> = s.packets.iter().take_while(|p| p.start > from - 5.0).filter(|p| p.end > from).collect();
    let mut rows: Vec<Device> = Vec::new();
    let senders = |p: &Packet| -> Vec<Address> { p.hop_from.into_iter().chain(p.relays.iter().copied()).collect() };
    for p in &recent {
        for address in senders(p) {
            let d = Device { network: p.network, address };
            if !rows.contains(&d) {
                rows.push(d);
            }
        }
    }
    // a fixed order, so that the lines stay where they are
    rows.sort();
    let hidden = rows.len().saturating_sub(ROWS);
    rows.truncate(ROWS);

    let (row_h, label_w) = (17.0, 130.0);
    let h = row_h * rows.len().max(3) as f32 + 18.0;
    let (resp, p) = ui.allocate_painter(vec2(ui.available_width().min(1100.0), h), Sense::hover());
    let r = resp.rect;
    p.rect_filled(r, 4.0, Color32::from_gray(16));
    let (x0, x1) = (r.left() + label_w, r.right() - 6.0);
    let x = |t: f64| x0 + ((t - from) / SPAN_S) as f32 * (x1 - x0);
    let (small, grey, line) = (FontId::proportional(11.0), Color32::from_gray(130), Stroke::new(1.0, Color32::from_gray(38)));
    for k in 0..=4 {
        let t = from + k as f64 * 5.0;
        p.vline(x(t), r.top()..=r.bottom() - 16.0, line);
        let (text, side) = if k == 4 { ("now".to_string(), Align2::RIGHT_BOTTOM) } else { (format!("{} s ago", 20 - 5 * k), Align2::LEFT_BOTTOM) };
        p.text(pos2(x(t), r.bottom() - 2.0), side, text, small.clone(), grey);
    }
    if rows.is_empty() {
        p.text(pos2((x0 + x1) / 2.0, r.top() + 24.0), Align2::CENTER_CENTER, "silence", small.clone(), grey);
    }
    let clip = p.with_clip_rect(egui::Rect::from_min_max(r.min, pos2(x0 - 6.0, r.max.y)));
    for (i, d) in rows.iter().enumerate() {
        let y = r.top() + row_h * (i as f32 + 0.5) + 2.0;
        clip.text(pos2(r.left() + 6.0, y), Align2::LEFT_CENTER, names.of(*d), small.clone(), Color32::from_gray(200));
        p.hline(x0..=x1, y, line);
        for q in recent.iter().filter(|q| q.network == d.network && senders(q).contains(&d.address)) {
            // a packet lasts milliseconds: too short to see at this scale, so never thinner than 2 px
            let a = x(q.start.max(from));
            let half = if q.class == Class::Confirmation { 3.0 } else { 6.0 };
            p.rect_filled(egui::Rect::from_min_max(pos2(a, y - half), pos2(a + 2.0, y + half)), 0.0, class_color(q.class));
        }
    }
    ui.horizontal_wrapped(|ui| {
        for (c, t) in [(Class::Message, "message"), (Class::Confirmation, "confirmation"), (Class::Upkeep, "upkeep")] {
            ui.label(RichText::new("■").color(class_color(c)));
            ui.label(RichText::new(t).weak().small());
        }
        if hidden > 0 {
            ui.label(RichText::new(format!("{hidden} more devices not shown")).weak().small());
        }
    });
}

/// The table of devices, by network. Some(…) when the user clicked.
fn devices(ui: &mut egui::Ui, s: &ZigbeeStatus, names: &Names, selected: Option<Device>) -> Option<Option<Device>> {
    let mut clicked = None;
    let several = s.networks.len() > 1;
    egui::Grid::new("zigbee-devices").striped(true).num_columns(9).spacing([9.0, 2.0]).show(ui, |ui| {
        hdr(ui, &["Device", "Maker", "Seems to be", "Messages", "Passed on", "Repeated", "Confirmed", "Signal", "Heard"]);
        // (the biggest network first, as in the table above)
        for (i, n) in s.networks.iter().enumerate() {
            if several {
                ui.label(RichText::new(if names.cover { format!("Network {}", i + 1) } else { format!("Network {:04X}", n.number) }).strong());
                ui.end_row();
            }
            for d in s.devices.iter().filter(|d| d.device.network == n.number) {
                device(ui, d, s.now, names, selected, &mut clicked);
            }
        }
        for d in s.devices.iter().filter(|d| d.device.network == 0xFFFF && d.last.is_some()) {
            device(ui, d, s.now, names, selected, &mut clicked);
        }
    });
    clicked
}

fn device(ui: &mut egui::Ui, d: &Seen, now: f64, names: &Names, selected: Option<Device>, clicked: &mut Option<Option<Device>>) {
    let picked = selected == Some(d.device);
    let long = d.long.filter(|_| !names.cover).map_or(String::new(), |n| format!("Long address {:08X}:{:08X}\n", n >> 32, n & 0xFFFF_FFFF));
    let about = format!("{long}Click to give it a name and to see only its packets");
    if ui.selectable_label(picked, mono(names.of(d.device))).on_hover_text(about).clicked() {
        *clicked = Some((!picked).then_some(d.device));
    }
    ui.label(d.maker().unwrap_or("—"));
    let Some(last) = d.last else {
        // e.g. a device out of range, or one that is gone but still called
        ui.label(RichText::new("not heard itself").weak()).on_hover_text("Others send to it: it may be out of range or switched off");
        for _ in 0..5 {
            ui.label("");
        }
        ui.label(RichText::new(d.called.map_or("—".into(), |t| ago(now, t).to_string())).weak());
        ui.end_row();
        return;
    };
    let role = ui.label(RichText::new(d.role()).small());
    if d.polls > 0 {
        let every = d.poll_every.map_or(String::new(), |t| format!(", about every {t:.1} s"));
        role.on_hover_text(format!("It asked {} times for messages kept for it{every}", d.polls));
    }
    ui.label(d.messages.to_string()).on_hover_text(format!("{} frames in all, with confirmations and upkeep\n{:.3} % of the time transmitting", d.frames, d.airtime * 100.0 / now.max(1.0)));
    ui.label(d.relayed.to_string()).on_hover_text("Messages of others that it sent on. That is how a lamp far from the bridge is reached.");
    let text = RichText::new(d.repeats.to_string());
    let many = d.repeats > 3 && d.repeats as f64 > 0.2 * d.asked as f64;
    ui.label(if many { text.color(WARN) } else { text }).on_hover_text("Sent again: the receiver didn't hear it, or its confirmation got lost");
    ui.label(if d.asked == 0 { "—".into() } else { format!("{} of {}", d.confirmed, d.asked) })
        .on_hover_text("Frames that were confirmed, of those that asked for it. Confirmations that are too weak here are missing.");
    ui.label(signal(d.snr_db)).on_hover_text(format!("Strength over the noise, last packet\nfrequency error {:+.0} kHz", d.offset / 1e3));
    ui.label(ago(now, last));
    ui.end_row();
}

fn signal(snr: f32) -> RichText {
    let col = match snr {
        x if x >= 20.0 => GOOD,
        x if x >= 10.0 => WARN,
        _ => BAD,
    };
    RichText::new(format!("{snr:.0} dB")).color(col)
}

fn packet(ui: &mut egui::Ui, p: &Packet, names: &Names) {
    ui.label(mono(&p.clock));
    ui.label(p.channel.to_string()).on_hover_text(format!(
        "{}, {:.0} MHz {:+.0} kHz\n{:.2} ms on the air\nthe patterns fitted {:.0} %",
        p.family.name(),
        freq(p.channel) / 1e6,
        p.offset / 1e3,
        p.airtime * 1e3,
        p.fit * 100.0
    ));
    ui.label(mono(shorten(&names.one(p.network, p.from), 20)));
    ui.label(mono(shorten(&names.to(p.network, p.to), 20)));
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        ui.label(RichText::new("■").color(class_color(p.class)));
        ui.label(p.what);
        if p.family == Family::Thread || p.family == Family::GreenPower {
            ui.label(RichText::new(p.family.name()).weak().small());
        }
        if p.secure {
            ui.label("🔒").on_hover_text("The contents are encrypted");
        }
        // the way it took
        let passed: Vec<String> = p.relays.iter().map(|&a| names.one(p.network, Some(a))).collect();
        if !passed.is_empty() {
            ui.label(RichText::new(format!("passed on ×{}", passed.len())).weak().small()).on_hover_text(format!("by {}", passed.join(", ")));
        } else if p.hop_from != p.from && p.hop_from.is_some() {
            ui.label(RichText::new("passed on").weak().small()).on_hover_text(format!("by {}; the first sender wasn't heard", names.one(p.network, p.hop_from)));
        }
        if p.repeats > 0 {
            ui.label(RichText::new(if p.repeats == 1 { "repeated".into() } else { format!("repeated ×{}", p.repeats) }).color(WARN).small());
        }
        if p.confirmed {
            ui.label(RichText::new("✓").color(GOOD).strong()).on_hover_text("Confirmed by the receiver");
        }
    });
    ui.label(p.bytes.to_string());
    ui.label(signal(p.snr_db));
    ui.end_row();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zigbee::example::{BRIDGE, PAN};

    #[test]
    fn names_and_cover() {
        let (x, rate, center) = crate::zigbee::tests::band(0.35);
        let mut d = crate::zigbee::Decoder::default();
        d.process(&x, rate, center);
        let s = d.snapshot();
        let bridge = Device { network: PAN, address: Address::Short(BRIDGE) };
        let seen = s.devices.iter().find(|d| d.device == bridge).unwrap();
        let mut own = BTreeMap::new();
        assert_eq!(Names { names: &own, cover: false, devices: &s.devices }.of(bridge), "0001");
        assert_eq!(Names { names: &own, cover: true, devices: &s.devices }.of(bridge), "device 1");
        // a name from before its long address was known is replaced, not doubled
        own.insert(format!("{PAN:04X}/0001"), "old".into());
        assert_eq!(Names { names: &own, cover: true, devices: &s.devices }.of(bridge), "old");
        set_name(&mut own, seen, "bridge".into());
        assert_eq!(own.len(), 1);
        assert_eq!(Names { names: &own, cover: true, devices: &s.devices }.of(bridge), "bridge");
        set_name(&mut own, seen, String::new());
        assert!(own.is_empty());
    }
}
