//! What the Microscope's pictures are made of.

use crate::dsp::C32;
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Sense, Stroke, pos2, vec2};

pub const BACK: Color32 = Color32::from_gray(22);
pub const GRID: Color32 = Color32::from_gray(48);

/// A dark picture that leaves room for the text below it. `draw` gets the area inside the margin.
pub fn picture(ui: &mut egui::Ui, draw: Drawing) {
    picture_of(ui, picture_height(ui), draw);
}

/// Remembers how high the pictures can be in a window with this much room. To be called at its top.
/// `strip`: is the signal's strength shown above them?
pub fn fit_pictures(ui: &egui::Ui, strip: bool) {
    // what is above and below the pictures takes about this much
    let height = (ui.available_height() - if strip { 480.0 } else { 400.0 }).clamp(LOWEST, 900.0);
    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("microscope-picture"), height));
}

/// The height of a picture.
pub fn picture_height(ui: &egui::Ui) -> f32 {
    ui.ctx().data(|d| d.get_temp(egui::Id::unique("microscope-picture"))).unwrap_or(LOWEST)
}

const LOWEST: f32 = 250.0;

pub fn picture_of(ui: &mut egui::Ui, height: f32, draw: Drawing) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let pt = ui.painter_at(rect);
    pt.rect_filled(rect, 3.0, BACK);
    draw(&pt, rect.shrink(8.0));
}

pub type Drawing<'a> = &'a mut dyn FnMut(&egui::Painter, Rect);

pub fn one(ui: &mut egui::Ui, title: &str, draw: Drawing) {
    ui.label(RichText::new(title).strong());
    picture(ui, draw);
}

pub fn two(ui: &mut egui::Ui, left: (&str, Drawing), right: (&str, Drawing)) {
    ui.columns(2, |c| {
        one(&mut c[0], left.0, left.1);
        one(&mut c[1], right.0, right.1);
    });
}

pub fn line(pt: &egui::Painter, r: Rect, data: &[f32], lo: f32, hi: f32, col: Color32) {
    let n = data.len().max(2) - 1;
    let at = |(i, &v): (usize, &f32)| {
        let y = ((v - lo) / (hi - lo)).clamp(0.0, 1.0);
        pos2(r.left() + i as f32 / n as f32 * r.width(), r.bottom() - y * r.height())
    };
    pt.line(data.iter().enumerate().map(at).collect(), Stroke::new(1.5, col));
}

/// The I/Q plane: arrows' tips as dots, zero in the middle.
pub struct Plane<'a> {
    pub pt: &'a egui::Painter,
    pub center: Pos2,
    /// pixels per unit
    unit: f32,
}

impl<'a> Plane<'a> {
    /// Shows -`range`..`range`, with the axes.
    pub fn new(pt: &'a egui::Painter, r: Rect, range: f32) -> Self {
        let half = r.width().min(r.height()) / 2.0;
        let center = r.center();
        for d in [vec2(half, 0.0), vec2(0.0, half)] {
            pt.line_segment([center - d, center + d], Stroke::new(1.0, GRID));
        }
        Self { pt, center, unit: half / range }
    }
    pub fn at(&self, v: C32) -> Pos2 {
        self.center + vec2(v.re, -v.im) * self.unit
    }
    pub fn dot(&self, v: C32, col: Color32) {
        self.pt.circle_filled(self.at(v), 2.6, col);
    }
}

