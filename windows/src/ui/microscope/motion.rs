//! The moving arrow: left the arrow with its trail, right the curves of the same moments.
//!
//! The curves run past a line in the middle, and the arrow is always the one at that line. How far they
//! run past follows from how much it is slowed down, so there is only one thing to choose.

use super::draw::*;
use super::story::number;
use crate::dsp::C32;
use crate::explain::{BRIGHT, Curve, Motion, POINT, SECOND, TEXT};
use eframe::egui::{self, Align2, FontId, Rect, RichText, Stroke, pos2, vec2};

/// Where the person is in a [`Motion`].
#[derive(Default)]
pub struct View {
    /// the page's title, as every page starts anew
    page: &'static str,
    /// seconds from the start
    at: f64,
    playing: bool,
    /// how many times slower
    slow: f32,
    /// the signal is replaced by a newer one all the time
    pub live: bool,
}

/// What can be chosen. Cable television needs the last ones: 7 million points a second.
const SLOWER: [f32; 15] = [
    1.0, 3.0, 10.0, 30.0, 100.0, 300.0, 1_000.0, 3_000.0, 10_000.0, 30_000.0, 100_000.0, 300_000.0, 1_000_000.0, 3_000_000.0, 10_000_000.0,
];
/// How long a moment takes from one end of the curves to the other, seconds.
const CROSSING: f64 = 7.0;
/// A round through the whole piece takes at least this long, seconds. Faster, one only sees flicker.
const ROUND: f64 = 1.0;

impl View {
    /// Starts anew when another page is shown.
    fn follow(&mut self, page: &'static str, m: &Motion) {
        if self.page != page {
            let near = |s: &f32| (s.ln() - m.slow.max(1.0).ln()).abs();
            let slow = self.choices(m).min_by(|a, b| near(a).total_cmp(&near(b))).unwrap_or(1000.0);
            // (nobody has to look for the button first)
            *self = View { page, at: 0.0, playing: true, slow, live: self.live };
        }
    }

    /// What can be chosen for this piece. (Live it doesn't run, so that there everything is possible.)
    fn choices(&self, m: &Motion) -> impl Iterator<Item = f32> + use<> {
        // (half of the piece is on the curves at the start already, see `window`)
        let (live, seconds) = (self.live, m.seconds() / 2.0);
        SLOWER.into_iter().filter(move |&s| live || seconds * s as f64 >= ROUND)
    }

    /// The seconds that the curves show.
    fn window(&self, m: &Motion) -> f64 {
        // If they showed the whole piece there would be nothing left to run through: it would stand still.
        (CROSSING / self.slow as f64).min(if self.live { m.seconds() } else { m.seconds() / 2.0 })
    }

    /// Lets `dt` seconds pass, between the first and the last place for the middle of the curves.
    fn run(&mut self, dt: f64, half: f64, end: f64) {
        self.at += dt / self.slow as f64;
        if self.at > end {
            self.at = half;
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, page: &'static str, title: &str, m: &Motion) {
        self.follow(page, m);
        let window = self.window(m);
        let half = window / 2.0;
        let end = (m.seconds() - half).max(half);
        if self.live {
            // like an oscilloscope: every picture starts at the same place of the wave
            self.at = steady(m, end.min(m.seconds() * 0.7)).clamp(half, end);
        } else if self.playing {
            // (a slow computer must not jump)
            self.run(ui.input(|i| i.stable_dt.min(0.1)) as f64, half, end);
            ui.ctx().request_repaint();
        }
        self.at = self.at.clamp(half, end);

        ui.label(RichText::new(title).strong());
        let (at, step) = (self.at, 1.0 / m.rate);
        picture_of(ui, picture_height(ui), &mut |pt, r| {
            let side = r.height().min(r.width() * 0.45);
            let left = Rect::from_min_size(r.min, vec2(side, r.height()));
            plane(pt, left, m, at, window);
            curves(pt, Rect::from_min_max(pos2(left.right() + 14.0, r.top()), r.max), m, at, window);
        });

        ui.horizontal_wrapped(|ui| {
            if self.live {
                ui.label(RichText::new("Live: several pictures a second. Freeze to let it move slowly.").weak());
            } else {
                if ui.button(if self.playing { "⏸ Pause" } else { "▶ Play" }).clicked() {
                    self.playing = !self.playing;
                }
                for (by, sign, hint) in [(-step, "⏴", "One arrow back"), (step, "⏵", "One arrow on")] {
                    if ui.button(sign).on_hover_text(hint).clicked() {
                        self.playing = false;
                        self.at += by;
                    }
                }
            }
            ui.label("Slowed down");
            egui::ComboBox::from_id_salt("microscope-slower").width(120.0).selected_text(times(self.slow)).show_ui(ui, |ui| {
                for s in self.choices(m) {
                    ui.selectable_value(&mut self.slow, s, times(s));
                }
            });
            if !self.live {
                let (per_second, unit) = unit_of(m.seconds());
                let mut at = self.at * per_second;
                ui.spacing_mut().slider_width = (ui.available_size_before_wrap().x - 100.0).max(80.0);
                // (not `fixed_decimals`: it rounds the value itself, which then counts as a change and pauses)
                let slider = egui::Slider::new(&mut at, half * per_second..=end * per_second).custom_formatter(|v, _| format!("{v:.2} {unit}"));
                if ui.add(slider).changed() {
                    (self.at, self.playing) = (at / per_second, false);
                }
            }
        });
    }
}

fn times(s: f32) -> String {
    if s == 1.0 {
        return "not at all".into();
    }
    // 10 000 with a gap, as elsewhere in the texts
    let n = s as u32;
    match n {
        0..10_000 => format!("{n} times"),
        10_000..1_000_000 => format!("{} {:03} times", n / 1000, n % 1000),
        _ => format!("{} {:03} {:03} times", n / 1_000_000, n / 1000 % 1000, n % 1000),
    }
}

/// How many of a handy unit are in a second, for something that lasts this many seconds.
fn unit_of(seconds: f64) -> (f64, &'static str) {
    match seconds {
        s if s < 1e-4 => (1e6, "µs"),
        s if s < 0.1 => (1e3, "ms"),
        _ => (1.0, "s"),
    }
}

/// The last moment before `end` where the first curve rises through its middle.
fn steady(m: &Motion, end: f64) -> f64 {
    let Some(c) = m.curves.last() else { return end };
    let per_second = c.y.len() as f64 / m.seconds();
    let last = ((end * per_second) as usize).min(c.y.len() - 1);
    // (as far back as the picture's middle can go without showing old things twice)
    let from = last / 2;
    let part = &c.y[from..=last];
    let mean = part.iter().sum::<f32>() / part.len() as f32;
    let top = part.iter().fold(0f32, |a, v| a.max(v - mean));
    // it has to come from clearly below, so that noise doesn't count
    let mut armed = false;
    let mut found = last;
    for (i, v) in part.iter().enumerate() {
        if v - mean < -0.3 * top {
            armed = true;
        } else if armed && *v >= mean {
            (armed, found) = (false, from + i);
        }
    }
    found as f64 / per_second
}

/// The arrow at a moment. Between two samples it turns and grows evenly.
fn arrow_at(m: &Motion, t: f64) -> C32 {
    let i = (t * m.rate).max(0.0);
    let k = (i as usize).min(m.arrow.len() - 1);
    let (a, b) = (m.arrow[k], m.arrow[(k + 1).min(m.arrow.len() - 1)]);
    let part = i.fract() as f32;
    let turn = (b * a.conj()).arg();
    // half a turn could go either way: straight through the middle is right for signals that flip
    if a.norm_sqr() < 1e-12 || turn.abs() > 2.9 {
        return a + (b - a) * part;
    }
    C32::from_polar(a.norm() + (b.norm() - a.norm()) * part, a.arg() + turn * part)
}

fn plane(pt: &egui::Painter, r: Rect, m: &Motion, at: f64, window: f64) {
    // a signal that suddenly grows stronger doesn't run over the curves
    let pt = &pt.with_clip_rect(r.intersect(pt.clip_rect()));
    let p = Plane::new(pt, r, m.range);
    // where its tip was just before, the older the fainter
    let long = (window / 3.0).min(400.0 / m.rate).max(4.0 / m.rate);
    let n = 160;
    let tip = |k: usize| p.at(arrow_at(m, (at - long * k as f64 / n as f64).max(0.0)));
    for k in 0..n {
        let fade = 1.0 - k as f32 / n as f32;
        pt.line_segment([tip(k), tip(k + 1)], Stroke::new(1.5, POINT.gamma_multiply(0.7 * fade)));
    }
    pt.arrow(p.center, tip(0) - p.center, Stroke::new(3.0, BRIGHT));
}

fn curves(pt: &egui::Painter, r: Rect, m: &Motion, at: f64, window: f64) {
    let n = m.curves.len().max(1) as f32;
    let each = (r.height() - 14.0) / n;
    let small = FontId::proportional(12.0);
    let from = at - window / 2.0;
    let x_of = |t: f64| r.left() + ((t - from) / window) as f32 * r.width();
    for (i, c) in m.curves.iter().enumerate() {
        let area = Rect::from_min_size(pos2(r.left(), r.top() + i as f32 * each), vec2(r.width(), each - 6.0));
        let plot = Rect::from_min_max(area.min + vec2(0.0, 18.0), area.max);
        let y_of = |v: f32| plot.bottom() - ((v - c.lo) / (c.hi - c.lo)).clamp(0.0, 1.0) * plot.height();
        pt.hline(area.x_range(), area.bottom() + 3.0, Stroke::new(1.0, GRID));
        if c.lo < 0.0 && c.hi > 0.0 {
            pt.hline(plot.x_range(), y_of(0.0), Stroke::new(1.0, GRID));
        }
        for (t, text) in &c.marks {
            let x = x_of(*t as f64);
            if area.x_range().contains(x) {
                pt.vline(x, plot.y_range(), Stroke::new(1.0, SECOND.gamma_multiply(0.5)));
                if (window * 40.0) < 2.0 {
                    pt.text(pos2(x + 3.0, plot.bottom()), Align2::LEFT_BOTTOM, text, FontId::monospace(14.0), BRIGHT);
                }
            }
        }
        draw_curve(pt, plot, c, m.seconds(), from, window);
        let now = value_at(c, m.seconds(), at);
        pt.circle_filled(pos2(x_of(at), y_of(now)), 4.0, BRIGHT);
        pt.text(area.min, Align2::LEFT_TOP, c.name, small.clone(), c.color);
        if !c.unit.is_empty() {
            pt.text(area.right_top(), Align2::RIGHT_TOP, format!("{} {}", number(now), c.unit), small.clone(), BRIGHT);
        }
    }
    pt.vline(x_of(at), r.top()..=r.bottom() - 14.0, Stroke::new(1.0, TEXT.gamma_multiply(0.6)));
    let (per_second, unit) = unit_of(window);
    let shown = format!("{} {unit}", number((window * per_second) as f32));
    pt.text(r.center_bottom() + vec2(0.0, 4.0), Align2::CENTER_BOTTOM, format!("these curves show {shown}"), FontId::proportional(11.0), TEXT);
}

fn value_at(c: &Curve, seconds: f64, t: f64) -> f32 {
    let i = (t / seconds * c.y.len() as f64).clamp(0.0, (c.y.len() - 1) as f64);
    let k = i as usize;
    let b = c.y[(k + 1).min(c.y.len() - 1)];
    c.y[k] + (b - c.y[k]) * i.fract() as f32
}

fn draw_curve(pt: &egui::Painter, r: Rect, c: &Curve, seconds: f64, from: f64, window: f64) {
    let per_second = c.y.len() as f64 / seconds;
    let y_of = |v: f32| r.bottom() - ((v - c.lo) / (c.hi - c.lo)).clamp(0.0, 1.0) * r.height();
    let pixels = r.width().max(1.0) as usize;
    let mut points = Vec::with_capacity(pixels * 2);
    if window * per_second < pixels as f64 * 2.0 {
        for x in 0..=pixels {
            let t = from + window * x as f64 / pixels as f64;
            points.push(pos2(r.left() + x as f32, y_of(value_at(c, seconds, t))));
        }
    } else {
        // more points than pixels: from the lowest to the highest in each
        for x in 0..pixels {
            let i = |x: usize| (((from + window * x as f64 / pixels as f64) * per_second).max(0.0) as usize).min(c.y.len() - 1);
            let part = &c.y[i(x)..=i(x + 1)];
            let (lo, hi) = part.iter().fold((f32::MAX, f32::MIN), |a, &v| (a.0.min(v), a.1.max(v)));
            let (a, b) = if x % 2 == 0 { (lo, hi) } else { (hi, lo) };
            points.extend([pos2(r.left() + x as f32, y_of(a)), pos2(r.left() + x as f32, y_of(b))]);
        }
    }
    pt.line(points, Stroke::new(1.5, c.color));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::explain::GOOD;

    fn motion() -> Motion {
        let arrow = (0..1000).map(|i| C32::from_polar(1.0 + i as f32 / 1000.0, i as f32 * 0.5)).collect();
        let sound: Vec<f32> = (0..500).map(|i| (i as f32 * 0.1).sin()).collect();
        Motion { curves: vec![Curve::around_zero("sound", "", sound, GOOD)], ..Motion::new(arrow, 1000.0) }
    }

    /// Half-way between two samples it points half-way between them, also in length.
    #[test]
    fn between_two_samples() {
        let m = motion();
        let v = arrow_at(&m, 0.0025);
        assert!((v.arg() - 1.25).abs() < 1e-4 && (v.norm() - 1.0025).abs() < 1e-5);
        // no further than the end
        assert!((arrow_at(&m, 9.0) - m.arrow[999]).norm() < 1e-5);
        assert!((value_at(&m.curves[0], 1.0, 0.101) - (5.05f32).sin()).abs() < 0.01);
    }

    /// Every example with an arrow moves from the start, and with every speed that can be chosen.
    #[test]
    fn every_example_moves() {
        let mut seen = 0;
        for e in crate::explain::EXAMPLES {
            let Some(story) = e.make.and_then(|make| make()) else { continue };
            for p in &story.pages {
                let [crate::explain::Picture { what: crate::explain::Drawn::Motion(m), .. }] = &p.pictures[..] else { continue };
                let mut v = View::default();
                v.follow(p.title, m);
                assert!(v.playing);
                let asked = m.slow / v.slow;
                assert!((0.5..2.0).contains(&asked), "{}: {} times instead of {}", e.name, v.slow, m.slow);
                for slow in v.choices(m).collect::<Vec<_>>() {
                    v.slow = slow;
                    let half = v.window(m) / 2.0;
                    let end = m.seconds() - half;
                    v.at = half;
                    // half a second
                    (0..30).for_each(|_| v.run(1.0 / 60.0, half, end));
                    let share = (v.at - half) / v.window(m);
                    assert!(share > 0.05, "{}, {}: moves {share} at {slow}", e.name, p.title);
                }
                seen += 1;
            }
        }
        assert!(seen > 10, "{seen}");
    }

    #[test]
    fn units() {
        assert_eq!([1.0, 300.0, 10_000.0, 3_000_000.0].map(times), ["not at all", "300 times", "10 000 times", "3 000 000 times"]);
        assert_eq!([1.7e-5, 0.01, 2.0].map(|s| unit_of(s).1), ["µs", "ms", "s"]);
    }

    /// Live pictures stand still: they start where the sound rises through zero.
    #[test]
    fn live_pictures_stand_still() {
        let m = motion();
        let i = steady(&m, 0.9) * 500.0;
        let phase = (i * 0.1).rem_euclid(std::f64::consts::TAU);
        assert!(phase < 0.12, "{phase}");
        // without anything to hold on to it takes the end
        let still = Motion { curves: vec![Curve::of("", "", vec![1.0; 500], 0.0, 2.0, GOOD)], ..m };
        assert!((steady(&still, 0.9) - 0.9).abs() < 0.01);
    }
}
