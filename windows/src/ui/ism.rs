//! ISM panel (right side): everything heard in one band in one table, and what to leave out.
//!
//! Everything comes from `self.ism`, the engine's snapshot; `crate::ism` makes the rows. Hiding only changes what is
//! drawn: the decoders go on, so what is shown again has its history. Rows are clicked on first, and
//! hidden with a button above the table, because the rows themselves move while new ones come in.

use super::home::{Names, name_field};
use super::remote::{self, covered, press};
use super::sensor::{self, entry, number};
use super::wireless::{ago, hdr, mono, shorten};
use crate::app::RfaApp;
use crate::engine::Cmd;
use crate::home::{Class, Device, Packet};
use crate::ism::{BANDS, Group, Id, IsmStatus, Item, Row, devices, has_smart_home, messages, reaches, switches};
use crate::settings::{HiddenDevice, IsmFilter, Mode, SourceKind};
use eframe::egui::{self, Color32, RichText};

const GOOD: Color32 = Color32::from_rgb(46, 157, 87);
const WARN: Color32 = Color32::from_rgb(208, 138, 0);
/// Rows laid out at most; the rest is found with the search box and the filters.
const SHOWN: usize = 150;

/// What the user can choose in the row of bands.
#[derive(Clone, Copy)]
pub(super) enum Band {
    /// middle, Hz
    Mhz(u64),
    Zigbee,
}

fn color(g: Group) -> Color32 {
    match g {
        Group::Home => Color32::from_rgb(90, 160, 235),
        Group::Weather => GOOD,
        Group::Tyre => Color32::from_rgb(170, 125, 225),
        Group::Remote => Color32::from_rgb(225, 165, 60),
        Group::Unknown => Color32::from_gray(140),
    }
}

impl IsmFilter {
    fn group(&mut self, g: Group) -> &mut bool {
        match g {
            Group::Home => &mut self.home,
            Group::Weather => &mut self.weather,
            Group::Tyre => &mut self.tyres,
            Group::Remote => &mut self.remotes,
            Group::Unknown => &mut self.unknown,
        }
    }
    /// Is this device or all of its type hidden?
    pub(super) fn hides(&self, id: &Id) -> bool {
        self.types.contains(id.type_name) || id.mark().is_some_and(|m| self.devices.iter().any(|d| d.mark == m && d.type_name == id.type_name))
    }
    /// What is sent to a hidden device goes with it.
    pub(super) fn hides_any(&self, r: &Row) -> bool {
        self.hides(&r.id) || r.other.as_ref().is_some_and(|o| self.hides(o))
    }
    /// Are smart home packets of this kind wanted?
    pub(super) fn class(&self, c: Class) -> bool {
        match c {
            Class::Message => true,
            Class::Confirmation => self.confirmations,
            Class::WakeUp => self.wake_ups,
        }
    }
    pub fn shows(&self, r: &Row) -> bool {
        let group = match r.group {
            Group::Home => self.home,
            Group::Weather => self.weather,
            Group::Tyre => self.tyres,
            Group::Remote => self.remotes,
            Group::Unknown => self.unknown,
        };
        let kind = match r.item {
            Item::Packet(p) => self.class(p.class),
            _ => true,
        };
        group && kind && !self.hides_any(r)
    }
}

/// Which one of its type, as text for the table.
fn which(r: &Row, names: &Names) -> String {
    match r.item {
        Item::Press(m) => match m.info.serial {
            Some(n) => covered(format!("{n:X}"), names.cover),
            None if m.known() => covered(switches(m).map_or_else(|| m.code_text(), String::from), names.cover),
            None => String::new(),
        },
        Item::Sensor(s) => {
            let channel = s.reading.channel.map(|c| format!("ch {c}"));
            channel.into_iter().chain(number(s, names.cover)).collect::<Vec<_>>().join(" · ")
        }
        Item::Packet(p) => names.from(p),
        Item::Device(d) => names.of(&d.device),
    }
}

/// What it said.
fn what(r: &Row, names: &Names) -> String {
    match r.item {
        // the notes of known types hold switch positions, which are the code itself
        Item::Press(m) if !m.known() => m.info.note.clone(),
        Item::Press(m) if m.info.button.is_empty() => if m.rolling { "rolling code" } else { "code" }.into(),
        Item::Press(m) => format!("button {}", m.info.button),
        Item::Sensor(s) => {
            let mut v: Vec<String> = s.reading.values().into_iter().map(|(what, v)| if matches!(what, "temperature" | "humidity") { v } else { format!("{what} {v}") }).collect();
            if s.reading.battery_low == Some(true) {
                v.push("battery low".into());
            }
            v.join(", ")
        }
        Item::Packet(p) => packet_text(p, names),
        Item::Device(d) => format!("{} message{}{}", d.messages, if d.messages == 1 { "" } else { "s" }, if d.repeats > 0 { format!(", {} repeated", d.repeats) } else { String::new() }),
    }
}

fn packet_text(p: &Packet, names: &Names) -> String {
    let count = if p.count > 1 { format!(" ×{}", p.count) } else { String::new() };
    let end = if p.confirmed { " ✓" } else { "" };
    format!("{}{count} to {}{}{end}", p.kind, names.to(p), if p.repeat { ", repeated" } else { "" })
}

/// Frequency (if known) and strength.
fn radio(r: &Row) -> (Option<f64>, String) {
    let dbfs = |x: f32| format!("{x:.0} dBFS");
    match r.item {
        Item::Press(m) => (Some(m.freq_hz), dbfs(m.level_db)),
        Item::Sensor(s) => (Some(s.freq_hz), dbfs(s.level_db)),
        Item::Packet(p) => (Some(p.freq), format!("{:.0} dB SNR", p.snr_db)),
        Item::Device(d) => (None, format!("{:.0} dB SNR", d.snr_db)),
    }
}

/// A name for the list of hidden devices, which is saved: nothing in it may be a code, number or address.
fn label(r: &Row, names: &Names) -> String {
    let named = match r.item {
        Item::Sensor(s) => s.reading.channel.map(|c| format!("channel {c}")),
        Item::Device(_) | Item::Packet(_) => {
            // only a name that the user gave
            r.id.key.as_ref().and_then(|k| names.names.get(k).cloned())
        }
        Item::Press(_) => None,
    };
    let day = chrono::Local::now().format("%d %b %H:%M");
    format!("{}{}, hidden {day}", r.id.type_name, named.map_or(String::new(), |n| format!(" {n}")))
}

impl RfaApp {
    pub fn ism_panel(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        let empty = IsmStatus::default();
        // taken out for the time of drawing, instead of copying the lists
        let taken = self.ism.take();
        let s = taken.as_ref().unwrap_or(&empty);

        // ---- band
        let freq = self.s.ism.freq;
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Everything in one band").size(18.0).strong());
            ui.label(RichText::new(format!("{:.3} MHz ± 1 MHz", freq as f64 / 1e6)).weak());
        });
        let mut go = None;
        ui.horizontal_wrapped(|ui| {
            go = self.ism_bands(ui);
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
        if !self.running {
            ui.label(RichText::new("Press Start to listen.").color(WARN));
        } else if !s.remote.signals.is_empty() {
            let list: Vec<_> = s.remote.signals.iter().map(|x| format!("{:.3}", x.0 / 1e6)).collect();
            ui.label(RichText::new(format!("Signal at {} MHz", list.join(", "))).color(GOOD));
        } else {
            // keeps its line, so that the rest doesn't jump
            ui.label(RichText::new("Listening…").weak());
        }
        ui.separator();

        // ---- what to show
        let by_device = devices(s);
        let conf = &mut self.s.ism;
        let with_home = has_smart_home(freq);
        let smart_home = conf.smart_home && with_home;
        ui.horizontal_wrapped(|ui| {
            for (per_device, name, about) in [(true, "Devices", "One row per device, with the latest it sent"), (false, "Messages", "One row per transmission, newest first")] {
                if ui.selectable_label(!smart_home && conf.per_device == per_device, name).on_hover_text(about).clicked() {
                    (conf.per_device, conf.smart_home) = (per_device, false);
                }
            }
            if with_home && ui.selectable_label(smart_home, "Smart home").on_hover_text("Tado and Z-Wave in detail: channels, time line, how well each device is heard, and packets").clicked() {
                conf.smart_home = true;
            }
            ui.separator();
            if !smart_home {
                if !conf.per_device && conf.filter.home {
                    ui.checkbox(&mut conf.filter.confirmations, "confirmations");
                    ui.checkbox(&mut conf.filter.wake_ups, "wake-up calls");
                }
                ui.add(egui::TextEdit::singleline(&mut self.ism_search).hint_text("Search").desired_width(110.0));
            }
            ui.checkbox(&mut conf.cover, "Cover numbers").on_hover_text("Show blocks instead of codes, numbers and addresses, for a screenshot or when others are looking");
            if ui.small_button("Clear").on_hover_text("Forget everything heard; the filters stay").clicked() {
                self.engine.send(Cmd::DecoderReset);
            }
        });
        if !smart_home {
            let conf = &mut self.s.ism;
            ui.horizontal_wrapped(|ui| {
                ui.label("Show");
                for g in Group::ALL {
                    let n = by_device.iter().filter(|r| r.group == g).count();
                    let text = RichText::new(format!("{} ({n})", g.name())).color(color(g));
                    ui.checkbox(conf.filter.group(g), text);
                }
            });
        }
        hidden_list(ui, &mut self.s.ism.filter);
        ui.add_space(4.0);
        if smart_home {
            self.smart_home(ui, &s.home);
        } else {
            self.ism_table(ui, s, by_device);
        }
        self.ism = taken;
        self.go_to_ism(go);
    }

    /// The buttons of the bands, the same above the table and above the Zigbee panel. Some: the one that was clicked.
    /// The caller passes it to `go_to_ism` once it is done with drawing.
    pub(super) fn ism_bands(&self, ui: &mut egui::Ui) -> Option<Band> {
        let (kind, zigbee) = (self.s.source.kind, self.s.mode == Mode::Zigbee);
        let mut go = None;
        for (name, f, about) in BANDS {
            let button = egui::Button::selectable(!zigbee && f == self.s.ism.freq, name);
            if ui.add_enabled(reaches(kind, f), button).on_hover_text(format!("{:.2} MHz: {about}. The list starts again.", f as f64 / 1e6)).on_disabled_hover_text(format!("{about}: needs a HackRF")).clicked() {
                go = Some(Band::Mhz(f));
            }
        }
        ui.label(RichText::new("MHz").weak().small());
        let about = "Philips Hue and other Zigbee smart homes, and Thread, at 2.4 GHz: who talks to whom";
        let button = egui::Button::selectable(zigbee, "Zigbee");
        if ui.add_enabled(crate::zigbee::reaches(kind) || zigbee, button).on_hover_text(format!("{about}. The lists start again.")).on_disabled_hover_text(format!("{about}. Needs a HackRF.")).clicked() {
            go = Some(Band::Zigbee);
        }
        go
    }

    pub(super) fn go_to_ism(&mut self, band: Option<Band>) {
        match band {
            Some(Band::Mhz(f)) => self.open_ism_band(f),
            Some(Band::Zigbee) => self.set_mode(Mode::Zigbee),
            None => {}
        }
    }

    fn ism_table(&mut self, ui: &mut egui::Ui, s: &IsmStatus, by_device: Vec<Row>) {
        let names = Names { names: &self.s.home.names, cover: self.s.ism.cover, devices: &s.home.devices };
        let mut renamed: Option<(Device, String)> = None;

        // ---- the device clicked on
        let all = if self.s.ism.per_device { by_device } else { messages(s) };
        let filter = &mut self.s.ism.filter;
        let picked = self.ism_selected.clone().and_then(|id| all.iter().find(|r| r.id == id));
        if let Some(r) = picked {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                match r.item {
                    Item::Press(m) => press(ui, m, names.cover),
                    Item::Sensor(x) => entry(ui, x, names.cover),
                    Item::Packet(_) | Item::Device(_) => {
                        ui.label(RichText::new(format!("{} {}", r.id.type_name, which(r, &names))).size(15.0).strong().color(color(r.group)));
                        let device = match r.item {
                            Item::Device(d) => Some(d.device),
                            Item::Packet(p) => p.from.map(|address| Device { system: p.system, network: p.network, address }),
                            _ => None,
                        };
                        renamed = device.and_then(|d| Some((d, name_field(ui, &d, &names)?)));
                    }
                }
                ui.horizontal_wrapped(|ui| {
                    let mut done = false;
                    if let Some(mark) = r.id.mark() {
                        if ui.button("Hide this device").on_hover_text("Also after a restart. It can be shown again under \"Hidden\".").clicked() {
                            filter.devices.push(HiddenDevice { type_name: r.id.type_name.into(), mark, label: label(r, &names) });
                            done = true;
                        }
                    } else {
                        ui.label(RichText::new("The signal doesn't say which device it is.").weak());
                    }
                    if ui.button(format!("Hide all {}", r.id.type_name)).on_hover_text("Every device of this type").clicked() {
                        filter.types.insert(r.id.type_name.into());
                        done = true;
                    }
                    if ui.button("Close").clicked() || done {
                        self.ism_selected = None;
                    }
                });
            });
        }

        // ---- the table
        let search = self.ism_search.trim().to_lowercase();
        let shown: Vec<&Row> = all.iter().filter(|r| filter.shows(r)).collect();
        let hidden = all.len() - shown.len();
        let found: Vec<&Row> = shown.into_iter().filter(|r| matches(r, &names, &search)).collect();
        let total = if self.s.ism.per_device { "devices" } else { "messages" };
        ui.label(RichText::new(format!("{} {total}{}", found.len(), if hidden > 0 { format!(", {hidden} hidden") } else { String::new() })).strong());
        if all.is_empty() && self.running {
            let hint = if self.s.ism.freq > 1_000_000_000 {
                "Nothing yet. Press a button on the remote of the lamp."
            } else {
                "Nothing yet. Weather sensors send every 15 to 90 seconds, Tado valves every few minutes, and remotes when a button is pressed."
            };
            ui.label(RichText::new(hint).weak());
        } else if found.is_empty() && !all.is_empty() {
            ui.label(RichText::new("Everything heard is hidden or doesn't match the search.").weak());
        }
        let mut clicked = None;
        egui::Grid::new("ism-table").striped(true).num_columns(7).spacing([12.0, 3.0]).show(ui, |ui| {
            if !found.is_empty() {
                hdr(ui, &["Heard", "Type", "Which one", "What", if self.s.ism.per_device { "Times" } else { "" }, "MHz", "Signal"]);
            }
            for r in found.iter().take(SHOWN) {
                ui.label(ago(s.now, r.at));
                let sel = self.ism_selected.as_ref() == Some(&r.id);
                let kind = RichText::new(r.id.type_name).color(color(r.group)).strong();
                let hover = format!("{}. Click for details and to hide it.", r.group.name());
                if ui.selectable_label(sel, kind).on_hover_text(hover).clicked() {
                    clicked = Some((!sel).then(|| r.id.clone()));
                }
                ui.label(mono(which(r, &names)));
                let text = what(r, &names);
                let l = ui.label(shorten(&text, 60));
                if text.chars().count() > 60 {
                    l.on_hover_text(text);
                }
                ui.label(if self.s.ism.per_device { r.count.to_string() } else { String::new() });
                let (f, level) = radio(r);
                ui.label(f.map_or(String::new(), |f| format!("{:.3}", f / 1e6)));
                ui.label(level);
                ui.end_row();
            }
        });
        if found.len() > SHOWN {
            ui.label(RichText::new(format!("{} more not shown", found.len() - SHOWN)).weak());
        }
        ui.add_space(4.0);
        ui.label(RichText::new("Treat codes like keys, and tyre numbers like number plates: do not share them. They are not saved, and are gone when you leave this mode. Hidden devices are saved without their number.").weak().small());
        if let Some(c) = clicked {
            self.ism_selected = c;
        }
        if let Some((d, name)) = renamed {
            self.name_device(&d, name);
        }
    }
}

fn matches(r: &Row, names: &Names, search: &str) -> bool {
    let has = |t: &str| t.to_lowercase().contains(search);
    if search.is_empty() || has(r.id.type_name) || has(r.group.name()) || has(&what(r, names)) {
        return true;
    }
    let more = match r.item {
        Item::Press(m) => remote::matches(m, search),
        Item::Sensor(s) => sensor::matches(s, search),
        _ => false,
    };
    // numbers are found also while they are covered
    more || has(&which(r, &Names { cover: false, ..*names }))
}

/// What is hidden, each with a button to show it again.
fn hidden_list(ui: &mut egui::Ui, f: &mut IsmFilter) {
    let n = f.types.len() + f.devices.len();
    if n == 0 {
        return;
    }
    egui::CollapsingHeader::new(format!("Hidden types and devices ({n})")).id_salt("ism-hidden").show(ui, |ui| {
        let mut show = None;
        for t in &f.types {
            ui.horizontal(|ui| {
                if ui.small_button("Show again").clicked() {
                    show = Some(t.clone());
                }
                ui.label(format!("all {t}"));
            });
        }
        if let Some(t) = show {
            f.types.remove(&t);
        }
        f.devices.retain(|d| {
            ui.horizontal(|ui| {
                let again = ui.small_button("Show again").clicked();
                ui.label(&d.label);
                !again
            })
            .inner
        });
        if ui.small_button("Show all again").clicked() {
            f.types.clear();
            f.devices.clear();
        }
        ui.label(RichText::new("A weather sensor takes a new number with new batteries, and is then shown again.").weak().small());
    });
}
