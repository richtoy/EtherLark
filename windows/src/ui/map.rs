//! The map of the modes that receive positions: circles of distance around the antenna, north up,
//! without a background. Without a known antenna position it is centred on what was received.
//!
//! [`Map::show`] draws the empty map; the mode draws its aircraft or ships on it with [`Map::at`].

use crate::adsb::cpr::distance_bearing;
use eframe::egui::{self, Align2, Color32, FontId, Painter, Pos2, Rect, Response, Sense, Stroke, vec2};

/// Latitude and longitude, degrees.
pub type Place = (f64, f64);

/// Distances between the circles of an enlarged map, km
const CLOSE: [f64; 12] = [0.02, 0.05, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 25.0, 50.0, 100.0];

pub struct Map {
    /// draws only inside the map
    pub painter: Painter,
    rect: Rect,
    center: Place,
    /// points per kilometre
    scale: f64,
}

impl Map {
    /// Draws circles and crosshairs. `places`: where things are, and whether each is still heard:
    /// the farthest of those decides the scale, three times one of the distances in `rings` (km).
    /// `zoom` enlarges that, with circles to match. None while there is nothing to centre the map on.
    pub fn show(ui: &mut egui::Ui, home: Option<Place>, places: &[(Place, bool)], rings: &[f64], zoom: f64) -> (Response, Option<Self>) {
        // leave about half of the panel's height for the table
        let w = ui.available_width();
        let h = (w * 0.62).min(ui.clip_rect().height() * 0.45).max(200.0);
        let (resp, p) = ui.allocate_painter(vec2(w, h), Sense::click());
        let rect = resp.rect;
        p.rect_filled(rect, 4.0, Color32::from_gray(16));
        let Some(center) = home.or_else(|| middle(places)) else {
            p.text(rect.center(), Align2::CENTER_CENTER, "Positions appear here", FontId::proportional(14.0), Color32::from_gray(110));
            return (resp, None);
        };
        let far = places.iter().filter(|q| q.1).map(|q| distance_bearing(center, q.0).0).fold(0.0, f64::max);
        let reach = 3.0 * ring(far, rings) / zoom;
        let scale = (rect.height() as f64 / 2.0 - 8.0) / reach;
        let ring = if zoom > 1.0 { ring(reach / 1.5, &CLOSE) } else { reach / 3.0 };
        let map = Self { painter: p.with_clip_rect(rect), rect, center, scale };
        let p = &map.painter;
        let grid = Stroke::new(1.0, Color32::from_gray(52));
        let small = FontId::proportional(11.0);
        for k in 1..=7 {
            let r = (k as f64 * ring * scale) as f32;
            p.circle_stroke(rect.center(), r, grid);
            if k <= 3 {
                let d = k as f64 * ring;
                let text = if ring < 1.0 { format!("{:.0} m", d * 1000.0) } else { format!("{d:.0} km") };
                p.text(rect.center() + vec2(3.0, -r + 1.0), Align2::LEFT_TOP, text, small.clone(), Color32::from_gray(110));
            }
        }
        p.line_segment([rect.center_top(), rect.center_bottom()], grid);
        p.line_segment([rect.left_center(), rect.right_center()], grid);
        p.text(rect.center_top() + vec2(-4.0, 3.0), Align2::RIGHT_TOP, "N", small, Color32::from_gray(150));
        if home.is_some() {
            p.circle_filled(rect.center(), 3.5, Color32::from_rgb(240, 80, 70));
        }
        (resp, Some(map))
    }

    /// Where a place is on the screen.
    pub fn at(&self, q: Place) -> Pos2 {
        // kilometres east and north of the centre; plenty exact over a few hundred km
        let (d, b) = distance_bearing(self.center, q);
        let (sin, cos) = b.to_radians().sin_cos();
        self.rect.center() + vec2((d * sin * self.scale) as f32, (-d * cos * self.scale) as f32)
    }
}

/// The middle of everything, in steps of a quarter degree so that the map doesn't creep.
fn middle(places: &[(Place, bool)]) -> Option<Place> {
    let n = places.len() as f64;
    let mean = |f: fn(&Place) -> f64| (places.iter().map(|q| f(&q.0)).sum::<f64>() / n * 4.0).round() / 4.0;
    (n > 0.0).then(|| (mean(|q| q.0), mean(|q| q.1)))
}

/// Distance from circle to circle, so that three of them reach as far as `far`.
fn ring(far: f64, rings: &[f64]) -> f64 {
    rings.iter().copied().find(|r| r * 3.0 >= far * 1.05).or(rings.last().copied()).unwrap_or(150.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn middle_and_scale() {
        assert_eq!(middle(&[]), None);
        assert_eq!(middle(&[((52.0, 4.0), true), ((52.3, 4.5), false)]), Some((52.25, 4.25)));
        let rings = [5.0, 10.0, 25.0];
        assert_eq!((ring(0.0, &rings), ring(14.9, &rings), ring(900.0, &rings)), (5.0, 10.0, 25.0));
    }
}
