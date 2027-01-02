//! How the window is shared out, the same way for every mode: the size of everything, the widths of
//! the panels beside the spectrum, enlarging one part for a while, and the separate windows.
//!
//! The rules, all in points (the unit of egui: a pixel at 100 % Windows scaling and UI scale 1):
//! - a window smaller than [`ROOMY`] makes everything smaller, down to [`SMALLEST_SCALE`];
//! - the panels give way before the spectrum does, but keep the width the user dragged them to for
//!   when there is room again;
//! - if both panels don't fit beside the spectrum, the settings fold away to a strip;
//! - pictures inside a panel grow and shrink with its height ([`plot_height`]).

use crate::app::RfaApp;
use crate::settings::Mode;
use eframe::egui::{self, Rect, RichText, Sense, Vec2, pos2, vec2};

/// From this size on, the UI scale is what the user chose.
const ROOMY: Vec2 = vec2(1180.0, 640.0);
/// Below this, small print is hard to read. (A smaller UI scale chosen by the user is kept.)
const SMALLEST_SCALE: f32 = 0.8;
/// The spectrum keeps at least this width, or this share of the window if that is more...
const SPECTRUM_MIN: f32 = 300.0;
const SPECTRUM_SHARE: f32 = 0.25;
/// ...unless even the narrowest panels leave less. Below this, the settings fold away.
const SPECTRUM_TIGHT: f32 = 200.0;
const SETTINGS: PanelWidth = PanelWidth { id: "side", usual: 340.0, min: 260.0 };
/// Width of the folded settings panel
const STRIP: f32 = 30.0;
/// The panel height that the pictures' own heights were chosen for
const USUAL_HEIGHT: f32 = 760.0;

/// The part of the window that is enlarged for now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Enlarged {
    #[default]
    Nothing,
    Spectrum,
    Info,
    /// the settings, opened from the strip: they take the place of the info panel
    Settings,
}

/// A panel's name in the settings file, and its width in points.
#[derive(Clone, Copy)]
struct PanelWidth {
    id: &'static str,
    usual: f32,
    min: f32,
}

/// The info panel of a mode; None for a mode without one.
fn info_width(mode: Mode) -> Option<PanelWidth> {
    let (id, usual, min) = match mode {
        Mode::Wifi | Mode::Bt => ("info-wireless", 640.0, 420.0),
        Mode::Catv => ("info-catv", 660.0, 460.0),
        Mode::Adsb => ("info-adsb", 700.0, 420.0),
        Mode::Ais => ("info-ais", 760.0, 420.0),
        Mode::Slow => ("info-slow", 760.0, 420.0),
        Mode::Ism | Mode::Zigbee => ("info-ism", 800.0, 420.0),
        Mode::Balloon => ("info-balloon", 760.0, 420.0),
        Mode::Pager => ("info-pager", 560.0, 340.0),
        Mode::Sa => ("info-sa", 430.0, 340.0),
        Mode::Wfm | Mode::Dab | Mode::Lab => ("info", 400.0, 300.0),
        Mode::Off | Mode::Am | Mode::Nfm | Mode::Lsb | Mode::Usb | Mode::Cw => return None,
    };
    Some(PanelWidth { id, usual, min })
}

/// The scale for a window of `size` (points at UI scale 1): what the user chose, or less to fit.
/// In steps of 0.05, so that the text doesn't shimmer while the window is resized.
pub fn fitting_scale(chosen: f32, size: Vec2) -> f32 {
    let fits = (size.x / ROOMY.x).min(size.y / ROOMY.y);
    let fits = (fits * 20.0 + 0.001).floor() / 20.0;
    chosen.min(fits.max(SMALLEST_SCALE))
}

/// Widths of the settings panel (None: folded to a strip) and the info panel (0 without one), for
/// a window `total` wide. `settings` and `info` are the widths wanted, `info` with its minimum.
fn share(total: f32, settings: Option<f32>, info: Option<(f32, f32)>) -> (Option<f32>, f32) {
    let spectrum = SPECTRUM_MIN.max(total * SPECTRUM_SHARE);
    let least = info.map_or(0.0, |i| i.1);
    let settings = settings
        .filter(|_| total >= SETTINGS.min + least + SPECTRUM_TIGHT)
        .map(|w| w.min(total - least - spectrum).max(SETTINGS.min));
    let left = total - settings.unwrap_or(STRIP);
    (settings, info.map_or(0.0, |(w, min)| w.min(left - spectrum).max(min).min(left)))
}

/// Height for a picture in a panel: `usual` in a panel of the usual height, more in a taller one
/// (or an enlarged one) and less in a low one.
pub fn plot_height(ui: &egui::Ui, usual: f32) -> f32 {
    (usual * height_factor(ui.clip_rect().height())).round()
}

fn height_factor(panel: f32) -> f32 {
    (panel / USUAL_HEIGHT).clamp(0.7, 2.0)
}

const ENLARGE: &str = "🗖";
const BACK: &str = "🗗";

/// Adds the symbols that Windows has only in Segoe UI Symbol, a font that egui never asks: 🗖 🗗 ⏴ ⏵.
/// Without this they show as an empty box. The font holds these four and nothing else, so that all
/// other symbols keep the look of the system. (From emoji-icon-font, MIT, (c) 2014 John Slegers:
/// `pyftsubset emoji-icon-font.ttf --unicodes=1F5D6,1F5D7,23F4,23F5`)
pub fn add_symbols(ctx: &egui::Context) {
    use egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};
    let font = egui::FontData::from_static(include_bytes!("../../assets/window-icons.ttf"));
    let font = font.tweak(egui::FontTweak { scale: 0.9, ..Default::default() });
    let families = [egui::FontFamily::Proportional, egui::FontFamily::Monospace];
    let families = families.map(|family| InsertFontFamily { family, priority: FontPriority::Lowest }).into();
    ctx.add_font(FontInsert { name: "window-icons".into(), data: font, families });
}

/// The button that enlarges something, or puts it back.
fn enlarge_button(big: bool) -> egui::Button<'static> {
    egui::Button::new(RichText::new(if big { BACK } else { ENLARGE }).size(13.0)).small()
}

fn enlarge_hint(big: bool) -> &'static str {
    if big { "Back to the normal size (Esc)" } else { "Enlarge for now (Esc: back)" }
}

/// A separate window that always fits in the app, with a button to enlarge it for now.
/// Enlarged, it is a window of its own for egui, so that its normal size and place are kept.
pub fn window<R>(
    ctx: &egui::Context,
    title: impl Into<egui::WidgetText>,
    id: &str,
    open: &mut bool,
    size: [f32; 2],
    contents: impl FnOnce(&mut egui::Ui) -> R,
) {
    let id = egui::Id::unique(id);
    let state = id.with("enlarged");
    let big = ctx.data(|d| d.get_temp(state)).unwrap_or(false);
    let screen = ctx.content_rect();
    let mut w = egui::Window::new(title).open(open);
    w = if big {
        w.id(state).fixed_rect(screen.shrink(6.0)).collapsible(false)
    } else {
        let fits = screen.size() * 0.9;
        w.id(id).default_size([size[0].min(fits.x), size[1].min(fits.y)])
    };
    let Some(r) = w.show(ctx, contents) else { return };
    // In the title bar, left of the close button. On the window's own layer, so that a window in
    // front of this one covers the button too.
    let bar = r.response.rect;
    let at = Rect::from_center_size(pos2(bar.right() - 46.0, bar.top() + 17.0), vec2(22.0, 20.0));
    let mut ui = egui::Ui::new(
        ctx.clone(),
        state.with("button"),
        egui::UiBuilder::new().layer_id(r.response.layer_id).max_rect(at),
    );
    let clicked = ui.put(at, enlarge_button(big).frame(false)).on_hover_text(enlarge_hint(big)).clicked();
    let front = ctx.top_layer_id() == Some(r.response.layer_id);
    let back = big && front && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    if clicked || back {
        ctx.data_mut(|d| d.insert_temp(state, !big));
    }
}

impl RfaApp {
    /// Everything between the toolbar and the status bar.
    pub fn main_area(&mut self, ui: &mut egui::Ui) {
        let mode = self.s.mode;
        let info = info_width(mode).filter(|_| self.s.show_info_panel);
        if self.enlarged_in != mode || (self.enlarged == Enlarged::Info && info.is_none()) {
            // only for now: another mode starts with the normal view
            self.enlarged = Enlarged::Nothing;
            self.enlarged_in = mode;
        }
        let wanted = |s: &crate::settings::Settings, p: PanelWidth| s.display.panels.get(p.id).copied().unwrap_or(p.usual);
        let (settings_w, info_w) = share(
            ui.available_width(),
            self.s.show_side_panel.then(|| wanted(&self.s, SETTINGS)),
            info.map(|p| (wanted(&self.s, p), p.min)),
        );
        if self.enlarged == Enlarged::Settings && (settings_w.is_some() || !self.s.show_side_panel) {
            self.enlarged = Enlarged::Nothing; // there is room again
        }
        // The edges to drag come last: what is drawn later gets the mouse first
        let mut edges = Vec::new();
        match self.enlarged {
            Enlarged::Nothing => {
                if self.s.show_side_panel {
                    match settings_w {
                        Some(w) => edges.push((SETTINGS, true, self.panel(ui, SETTINGS, w, true, |a, ui| a.side_panel(ui)))),
                        None => self.settings_strip(ui),
                    }
                }
                if let Some(p) = info {
                    edges.push((p, false, self.panel(ui, p, info_w, false, |a, ui| a.info_with_header(ui))));
                }
            }
            Enlarged::Spectrum => {}
            Enlarged::Info => {
                egui::CentralPanel::default().show(ui, |ui| self.info_with_header(ui));
                return;
            }
            Enlarged::Settings => {
                let w = wanted(&self.s, SETTINGS).min(ui.available_width() * 0.6);
                self.panel(ui, SETTINGS, w, true, |a, ui| {
                    if ui.button("◀ Close settings").on_hover_text("Esc").clicked() {
                        a.enlarged = Enlarged::Nothing;
                    }
                    a.side_panel(ui);
                });
            }
        }
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
            let all = ui.available_rect_before_wrap();
            self.spectrum_area(ui);
            if info.is_none() && !self.s.show_side_panel {
                return; // as large as it gets
            }
            let big = self.enlarged == Enlarged::Spectrum;
            let at = Rect::from_min_size(pos2(all.right() - 32.0, all.top() + 6.0), vec2(24.0, 20.0));
            if ui.put(at, enlarge_button(big)).on_hover_text(enlarge_hint(big)).clicked() {
                self.enlarged = if big { Enlarged::Nothing } else { Enlarged::Spectrum };
            }
        });
        for (p, left, r) in edges {
            self.panel_edge(ui, p, left, r);
        }
    }

    /// A panel `width` wide on the left or the right; returns where it is.
    fn panel(&mut self, ui: &mut egui::Ui, p: PanelWidth, width: f32, left: bool, show: impl FnOnce(&mut Self, &mut egui::Ui)) -> Rect {
        let panel = if left { egui::Panel::left(p.id) } else { egui::Panel::right(p.id) };
        panel.resizable(false).exact_size(width).show(ui, |ui| show(self, ui)).response.rect
    }

    /// The edge of the panel at `r`, to drag. egui's own resizing would forget the width the user
    /// wants as soon as a small window needs less.
    fn panel_edge(&mut self, ui: &mut egui::Ui, p: PanelWidth, left: bool, r: Rect) {
        let x = if left { r.right() } else { r.left() };
        let edge = Rect::from_x_y_ranges(x - 4.0..=x + 4.0, r.y_range());
        let e = ui
            .interact(edge, ui.scope_id().with((p.id, "edge")), Sense::click_and_drag())
            .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        if e.hovered() || e.dragged() {
            ui.painter().vline(x, r.y_range(), ui.visuals().widgets.hovered.fg_stroke);
        }
        if e.double_clicked() {
            self.s.display.panels.remove(p.id);
        } else if let Some(at) = e.interact_pointer_pos().filter(|_| e.dragged() && e.drag_delta().x != 0.0) {
            let w = if left { at.x - r.left() } else { r.right() - at.x };
            self.s.display.panels.insert(p.id.into(), w.max(p.min).round());
        }
    }

    /// Stands in for the settings panel when there is no room for it.
    fn settings_strip(&mut self, ui: &mut egui::Ui) {
        egui::Panel::left("side-strip")
            .resizable(false)
            .exact_size(STRIP)
            .frame(egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin::symmetric(2, 6)))
            .show(ui, |ui| {
                if ui.button("▶").on_hover_text("Settings: source, demodulation, display, recording…").clicked() {
                    self.enlarged = Enlarged::Settings;
                }
            });
    }

    /// The info panel of the mode under a line with what the mode does and the enlarge button.
    fn info_with_header(&mut self, ui: &mut egui::Ui) {
        let big = self.enlarged == Enlarged::Info;
        // a plain `with_layout` would take all the height there is
        let line = vec2(ui.available_width(), 20.0);
        ui.allocate_ui_with_layout(line, egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add(enlarge_button(big)).on_hover_text(enlarge_hint(big)).clicked() {
                self.enlarged = if big { Enlarged::Nothing } else { Enlarged::Info };
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add(egui::Label::new(RichText::new(self.s.mode.description()).weak().small()).truncate());
            });
        });
        self.info_panel(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Window sizes in points at UI scale 1: 4K at 150 %, full HD at 100, 125 and 150 %, a small
    /// laptop, and the smallest window on a large monitor.
    const WINDOWS: [[f32; 2]; 6] =
        [[2560.0, 1440.0], [1920.0, 1080.0], [1536.0, 864.0], [1280.0, 720.0], [1366.0, 768.0], [900.0, 600.0]];

    /// A bare context has no system fonts, as Windows has none with these symbols.
    #[test]
    fn window_and_play_symbols_are_in_the_apps_own_font() {
        let ctx = egui::Context::default();
        let has = |ctx: &egui::Context, c| {
            let mut found = false;
            let mut out = ctx.run_ui(Default::default(), |ui| {
                found = ui.fonts_mut(|f| f.has_glyph(&egui::FontId::proportional(13.0), c));
            });
            out.textures_delta.clear(); // (nothing is drawn here)
            found
        };
        assert!(!has(&ctx, '🗖'));
        add_symbols(&ctx);
        for c in ENLARGE.chars().chain(BACK.chars()).chain(['⏴', '⏵']) {
            assert!(has(&ctx, c), "{c}");
        }
    }

    #[test]
    fn scale_is_the_chosen_one_when_there_is_room() {
        assert_eq!(fitting_scale(1.25, vec2(2560.0, 1440.0)), 1.25);
        assert_eq!(fitting_scale(1.25, vec2(1920.0, 1080.0)), 1.25);
        assert!(fitting_scale(1.25, vec2(1280.0, 720.0)) < 1.25);
        // never smaller than readable, except by choice
        assert_eq!(fitting_scale(2.5, vec2(400.0, 300.0)), SMALLEST_SCALE);
        assert_eq!(fitting_scale(0.5, vec2(400.0, 300.0)), 0.5);
    }

    #[test]
    fn every_mode_keeps_a_usable_spectrum_in_every_window() {
        for w in WINDOWS {
            let total = w[0] / fitting_scale(1.25, w.into());
            for mode in Mode::ALL {
                // also with panels that were dragged very wide
                for wide in [1.0, 3.0] {
                    let info = info_width(mode).map(|p| (p.usual * wide, p.min));
                    let (settings, info_w) = share(total, Some(SETTINGS.usual * wide), info);
                    let settings = settings.unwrap_or_else(|| panic!("settings folded away at {w:?} in {mode:?}"));
                    assert!(settings >= SETTINGS.min && info_w >= info.map_or(0.0, |i| i.1));
                    assert!(total - settings - info_w >= SPECTRUM_MIN - 0.01, "{mode:?} at {w:?}");
                }
            }
        }
    }

    #[test]
    fn settings_fold_away_before_the_spectrum_disappears() {
        let (settings, info) = share(700.0, Some(340.0), Some((800.0, 420.0)));
        assert_eq!((settings, info), (None, 420.0));
        // and without an info panel there is room for them
        assert!(share(700.0, Some(340.0), None).0.is_some());
    }

    #[test]
    fn plots_follow_the_height_of_the_panel() {
        assert_eq!(height_factor(USUAL_HEIGHT), 1.0);
        assert!(height_factor(1000.0) > 1.2 && height_factor(100.0) == 0.7 && height_factor(9000.0) == 2.0);
    }
}
