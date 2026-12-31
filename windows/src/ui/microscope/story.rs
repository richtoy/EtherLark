//! Draws the pages of a [`Story`]: what `explain` found out about a signal.

use super::draw::*;
use crate::explain::{
    BRIGHT, Cells, Dots, Drawn, Field, GOOD, Graph, Image, Message, Page, Picture, Row, Strip, TEXT, part_color, reveal,
};
use crate::ui::colormap;
use eframe::egui::{self, Align2, Color32, FontId, Rect, RichText, Sense, Stroke, pos2, vec2};

/// The signal's strength with its parts. `current`: the part to stress, None = all. Returns a part
/// that was clicked.
pub fn strip(ui: &mut egui::Ui, s: &Strip, current: Option<usize>) -> Option<usize> {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 96.0), Sense::click());
    let pt = ui.painter_at(rect);
    pt.rect_filled(rect, 3.0, BACK);
    let plot = Rect::from_min_max(rect.min + vec2(0.0, 22.0), rect.max - vec2(0.0, 18.0));
    let x_of = |v: f32| rect.left() + (v - s.from) / (s.to - s.from) * rect.width();
    let mut clicked = None;
    let small = FontId::proportional(11.0);
    // where the last number below ends: numbers that would run into it are left out
    let mut free = f32::MIN;
    for (i, p) in s.parts.iter().enumerate() {
        let to = p.to.min(s.to);
        let area = Rect::from_x_y_ranges(x_of(p.from)..=x_of(to), rect.top()..=plot.bottom());
        let on = current.is_none_or(|c| c == i);
        pt.rect_filled(area, 0.0, part_color(i).gamma_multiply(if on { 0.38 } else { 0.12 }));
        let name = pt.layout_no_wrap(p.name.into(), FontId::proportional(12.5), if on { BRIGHT } else { TEXT });
        // a narrow part's name shows when it is its turn
        if name.size().x < area.width() - 2.0 {
            pt.galley(pos2(area.center().x - name.size().x / 2.0, rect.top() + 4.0), name, TEXT);
        } else if current == Some(i) {
            let x = (area.center().x - name.size().x / 2.0).clamp(rect.left(), rect.right() - name.size().x);
            let back = Rect::from_min_size(pos2(x, rect.top() + 4.0), name.size()).expand(3.0);
            pt.rect_filled(back, 3.0, part_color(i).gamma_multiply(0.9));
            pt.galley(pos2(x, rect.top() + 4.0), name, TEXT);
        }
        if resp.clicked() && resp.interact_pointer_pos().is_some_and(|m| area.contains(m)) {
            clicked = Some(i);
        }
        let g = pt.layout_no_wrap(format!("{} {}", number(p.from), s.unit), small.clone(), TEXT);
        let x = x_of(p.from);
        if x > free {
            free = x + g.size().x + 6.0;
            pt.galley(pos2(x, rect.bottom() - 1.0 - g.size().y), g, TEXT);
        }
    }
    if let Some(end) = s.parts.last().map(|p| p.to) {
        let text = match s.until {
            Some(u) => format!("goes on until {} {}", number(u), s.unit),
            None => format!("{} {}", number(end), s.unit),
        };
        let g = pt.layout_no_wrap(text, small, TEXT);
        let x = x_of(end.min(s.to)) - g.size().x;
        if x > free {
            pt.galley(pos2(x, rect.bottom() - 1.0 - g.size().y), g, TEXT);
        }
    }
    let top = s.level.iter().copied().fold(1e-9, f32::max) * 1.05;
    line(&pt, plot, &s.level, 0.0, top, BRIGHT);
    if !s.parts.is_empty() {
        resp.on_hover_text("Click a part to see how it is read");
    }
    clicked
}

/// A number with as many digits as its size deserves.
pub fn number(v: f32) -> String {
    match v.abs() {
        a if a >= 100.0 || (v - v.round()).abs() < 1e-3 => format!("{v:.0}"),
        a if a >= 10.0 => format!("{v:.1}"),
        a if a >= 0.1 => format!("{v:.2}"),
        _ => format!("{v:.4}"),
    }
}

/// The pictures of a page, side by side if there are two.
pub fn pictures(ui: &mut egui::Ui, page: &Page, hide: bool, view: &mut super::motion::View) {
    match &page.pictures[..] {
        [Picture { title, what: Drawn::Motion(m) }] => view.show(ui, page.title, &reveal(title, hide), m),
        [a, b] => ui.columns(2, |c| {
            show(&mut c[0], a, hide);
            show(&mut c[1], b, hide);
        }),
        all => all.iter().for_each(|p| show(ui, p, hide)),
    }
}

fn show(ui: &mut egui::Ui, p: &Picture, hide: bool) {
    let title = reveal(&p.title, hide);
    match &p.what {
        Drawn::Message(Message { bytes, fields, title }) => message_picture(ui, title, bytes, fields, hide),
        Drawn::Graph(g) => one(ui, &title, &mut |pt, r| graph(pt, r, g, hide)),
        Drawn::Dots(d) => one(ui, &title, &mut |pt, r| dots(pt, r, d)),
        // (it needs to know where in it one is, and has a page for itself: see `pictures`)
        Drawn::Motion(_) => {}
        Drawn::Cells(c) => one(ui, &title, &mut |pt, r| cells(pt, r, c, hide)),
        Drawn::Rows(rows_) => rows(ui, &title, rows_, hide),
        Drawn::Image(i) => one(ui, &title, &mut |pt, r| image(pt, r, i)),
    }
}

fn graph(pt: &egui::Painter, r: Rect, g: &Graph, hide: bool) {
    let small = FontId::proportional(12.0);
    // room for the numbers of the axis below
    let r = Rect::from_min_max(r.min, r.max - vec2(0.0, 14.0));
    let x_of = |v: f32| r.left() + (v - g.x.0) / (g.x.1 - g.x.0) * r.width();
    let y_of = |v: f32| r.bottom() - ((v - g.lo) / (g.hi - g.lo)).clamp(0.0, 1.0) * r.height();
    for (a, b, text, col) in &g.spans {
        let area = Rect::from_x_y_ranges(x_of(*a)..=x_of(*b), r.y_range()).intersect(r);
        pt.rect_filled(area, 0.0, col.gamma_multiply(0.22));
        let t = pt.layout_no_wrap(reveal(text, hide), small.clone(), BRIGHT);
        if t.size().x < area.width() + 4.0 {
            pt.galley(pos2(area.center().x - t.size().x / 2.0, r.top() + 1.0), t, BRIGHT);
        }
    }
    for (y, text, col) in &g.levels {
        pt.hline(r.x_range(), y_of(*y), Stroke::new(1.0, *col));
        // above the line, unless that is outside
        let (at, dy) = if y_of(*y) - r.top() > 16.0 { (Align2::RIGHT_BOTTOM, -1.0) } else { (Align2::RIGHT_TOP, 1.0) };
        pt.text(pos2(r.right() - 4.0, y_of(*y) + dy), at, reveal(text, hide), small.clone(), *col);
    }
    for l in &g.lines {
        if l.bars {
            let w = r.width() / l.y.len() as f32;
            let zero = y_of(0f32.clamp(g.lo, g.hi));
            for (i, &v) in l.y.iter().enumerate() {
                let x = r.left() + (i as f32 + 0.5) * w;
                let half = (w * 0.38).max(0.5);
                pt.rect_filled(Rect::from_two_pos(pos2(x - half, zero), pos2(x + half, y_of(v))), 0.0, l.color);
            }
        } else {
            line(pt, r, &l.y, g.lo, g.hi, l.color);
        }
    }
    // the marks' words below each other where they would overlap
    let mut taken: Vec<Rect> = Vec::new();
    for (x, text) in &g.marks {
        let x = x_of(*x);
        if !r.x_range().expand(1.0).contains(x) {
            continue;
        }
        pt.vline(x, r.y_range(), Stroke::new(1.0, crate::explain::SECOND.gamma_multiply(0.6)));
        let t = pt.layout_no_wrap(reveal(text, hide), small.clone(), crate::explain::SECOND);
        let left = if x + 5.0 + t.size().x < r.right() { x + 5.0 } else { x - 5.0 - t.size().x };
        let mut at = Rect::from_min_size(pos2(left, r.top() + 2.0), t.size());
        while taken.iter().any(|t| t.intersects(at)) && at.bottom() < r.bottom() {
            at = at.translate(vec2(0.0, 14.0));
        }
        taken.push(at);
        pt.galley(at.min, t, BRIGHT);
    }
    let mut x = r.left() + 4.0;
    for l in g.lines.iter().filter(|l| !l.name.is_empty()) {
        let t = pt.layout_no_wrap(l.name.into(), FontId::proportional(13.0), l.color);
        let w = t.size().x;
        pt.galley(pos2(x, r.top() + 2.0), t, l.color);
        x += w + 12.0;
    }
    let axis = |x: f32, at: Align2, v: f32| {
        pt.text(pos2(x, r.bottom() + 16.0), at, format!("{} {}", number(v), g.x_unit), FontId::proportional(11.0), TEXT);
    };
    axis(r.left(), Align2::LEFT_BOTTOM, g.x.0);
    axis(r.right(), Align2::RIGHT_BOTTOM, g.x.1);
    // what is under the mouse
    if let Some(m) = pt.ctx().pointer_hover_pos().filter(|m| r.contains(*m) && pt.clip_rect().contains(*m)) {
        let k = (m.x - r.left()) / r.width();
        let l = &g.lines[0];
        let i = if l.bars { k * l.y.len() as f32 } else { k * (l.y.len() - 1) as f32 + 0.5 };
        let v = l.y[(i as usize).min(l.y.len() - 1)];
        pt.vline(m.x, r.y_range(), Stroke::new(1.0, TEXT.gamma_multiply(0.5)));
        pt.circle_filled(pos2(m.x, y_of(v)), 3.0, BRIGHT);
        let text = format!("{} {}: {} {}", number(g.x.0 + k * (g.x.1 - g.x.0)), g.x_unit, number(v), g.y_unit);
        pt.text(pos2(r.center().x, r.bottom() + 16.0), Align2::CENTER_BOTTOM, text, small, BRIGHT);
    }
}

fn dots(pt: &egui::Painter, r: Rect, d: &Dots) {
    let plane = Plane::new(pt, r, d.range);
    for (v, name) in &d.places {
        pt.circle_stroke(plane.at(*v), 4.5, Stroke::new(1.0, GOOD));
        // away from the middle, so that the dots don't cover it
        let out = if v.norm() > 0.0 { vec2(v.re, -v.im) / v.norm() * 17.0 } else { vec2(0.0, -14.0) };
        pt.text(plane.at(*v) + out, Align2::CENTER_CENTER, name, FontId::monospace(12.0), TEXT);
    }
    let n = d.dots.len().max(2) - 1;
    for (k, &(v, col)) in d.dots.iter().enumerate() {
        if d.arrows {
            // the later, the brighter
            let col = col.gamma_multiply(0.35 + 0.65 * k as f32 / n as f32);
            pt.arrow(plane.center, plane.at(v) - plane.center, Stroke::new(2.0, col));
            let out = plane.at(v * 1.14);
            pt.text(out, Align2::CENTER_CENTER, format!("{}", k + 1), FontId::proportional(12.0), TEXT);
        } else {
            plane.dot(v, col);
        }
    }
}

fn cells(pt: &egui::Painter, r: Rect, c: &Cells, hide: bool) {
    let rows = c.cells.len().div_ceil(c.per_row);
    let cell = vec2(r.width() / c.per_row as f32, (r.height() / rows as f32).min(38.0));
    let longest = c.cells.iter().map(|c| c.0.chars().count()).max().unwrap_or(1).max(1);
    // as large as fits
    let size = (cell.x / longest as f32 / 0.62).min(cell.y * 0.8).clamp(5.0, 20.0);
    for (i, (text, col)) in c.cells.iter().enumerate() {
        let at = r.min + vec2((i % c.per_row) as f32 * cell.x, (i / c.per_row) as f32 * cell.y);
        let at = Rect::from_min_size(at, cell);
        if *col != TEXT && *col != BRIGHT {
            pt.rect_filled(at.shrink2(vec2(0.0, 1.0)), 0.0, col.gamma_multiply(0.28));
        }
        pt.text(at.center(), Align2::CENTER_CENTER, reveal(text, hide), FontId::monospace(size), if *col == TEXT { TEXT } else { BRIGHT });
    }
}

fn rows(ui: &mut egui::Ui, title: &str, rows: &[Row], hide: bool) {
    ui.label(RichText::new(title).strong());
    let height = picture_height(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    ui.painter().rect_filled(rect, 3.0, BACK);
    let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(8.0)));
    egui::ScrollArea::vertical().id_salt(("microscope-rows", title)).auto_shrink(false).show(&mut inside, |ui| {
        // spread over the height if there are few
        let gap = ((rect.height() - 16.0) / rows.len() as f32 - 18.0).clamp(3.0, 22.0);
        // the first two columns as wide as their longest word, the last may take several lines
        let width = |ui: &egui::Ui, t: &str, font: FontId| ui.painter().layout_no_wrap(t.into(), font, TEXT).size().x;
        let body = egui::TextStyle::Body.resolve(ui.style());
        let mono = egui::TextStyle::Monospace.resolve(ui.style());
        let codes = rows.iter().map(|r| width(ui, &reveal(&r.code, hide), mono.clone())).fold(0.0, f32::max);
        let names = rows.iter().map(|r| width(ui, &reveal(&r.name, hide), body.clone())).fold(0.0, f32::max);
        for r in rows {
            ui.horizontal_top(|ui| {
                let left = ui.cursor().left();
                let pt = ui.painter().clone();
                let top = ui.cursor().top();
                pt.text(pos2(left, top), Align2::LEFT_TOP, reveal(&r.code, hide), mono.clone(), crate::explain::SECOND);
                let x = if codes > 0.0 { codes + 14.0 } else { 0.0 };
                pt.text(pos2(left + x, top), Align2::LEFT_TOP, reveal(&r.name, hide), body.clone(), TEXT);
                ui.add_space(x + names + 14.0);
                ui.add(egui::Label::new(RichText::new(reveal(&r.value, hide)).color(BRIGHT)).wrap());
            });
            ui.add_space(gap);
        }
    });
}

fn image(pt: &egui::Painter, r: Rect, i: &Image) {
    let r = Rect::from_min_max(r.min, r.max - vec2(0.0, 14.0));
    let high = i.values.len() / i.width;
    // one coloured rectangle per point: these pictures are small
    let (w, h) = (r.width() / i.width as f32, r.height() / high as f32);
    let mut mesh = egui::Mesh::default();
    for (k, &v) in i.values.iter().enumerate().filter(|v| *v.1 > 0.06) {
        let at = r.min + vec2((k % i.width) as f32 * w, (k / i.width) as f32 * h);
        mesh.add_colored_rect(Rect::from_min_size(at, vec2(w + 0.5, h + 0.5)), colormap::shade(v));
    }
    pt.add(mesh);
    for (x, text) in &i.marks {
        let x = r.left() + (x - i.x.0) / (i.x.1 - i.x.0) * r.width();
        pt.vline(x, r.y_range(), Stroke::new(1.0, Color32::WHITE.gamma_multiply(0.5)));
        pt.text(pos2(x + 4.0, r.top() + 2.0), Align2::LEFT_TOP, text, FontId::proportional(12.0), Color32::WHITE);
    }
    let small = FontId::proportional(11.0);
    for (x, at, v) in [(r.left(), Align2::LEFT_BOTTOM, i.x.0), (r.right(), Align2::RIGHT_BOTTOM, i.x.1)] {
        pt.text(pos2(x, r.bottom() + 16.0), at, format!("{} {}", number(v), i.x_unit), small.clone(), TEXT);
    }
    pt.text(
        pos2(r.center().x, r.bottom() + 16.0),
        Align2::CENTER_BOTTOM,
        format!("from top to bottom: {} to {} {}", number(i.y.0), number(i.y.1), i.y_unit),
        small,
        TEXT,
    );
}

/// Bytes on the left and what they mean on the right. Pointing at a byte stresses its meaning.
pub fn message_picture(ui: &mut egui::Ui, title: &str, b: &[u8], fields: &[Field], hide: bool) {
    let height = picture_height(ui);
    let mut hovered = None;
    ui.columns(2, |c| {
        c[0].label(RichText::new(title).strong());
        let per_row = if b.len() > 100 { 16 } else { 10 };
        let rows = b.len().div_ceil(per_row).max(1);
        let high = ((height - 16.0) / rows as f32).clamp(20.0, 30.0);
        egui::ScrollArea::vertical().id_salt("microscope-bytes").max_height(height).show(&mut c[0], |ui| {
            picture_of(ui, (rows as f32 * high + 16.0).max(height), &mut |pt, r| {
                let cell = vec2(r.width() / per_row as f32, high);
                for (i, v) in b.iter().enumerate() {
                    let at = r.min + vec2((i % per_row) as f32 * cell.x, (i / per_row) as f32 * cell.y);
                    let c = Rect::from_min_size(at, cell);
                    let f = fields.iter().position(|f| f.bytes.contains(&i));
                    if let Some(f) = f {
                        pt.rect_filled(c.shrink2(vec2(0.0, 1.0)), 0.0, part_color(f).gamma_multiply(0.3));
                    }
                    if pt.ctx().pointer_hover_pos().is_some_and(|m| c.contains(m) && pt.clip_rect().contains(m)) {
                        hovered = f;
                    }
                    // (a byte that is in no field isn't shown either)
                    let hidden = f.is_none_or(|f| fields[f].hidden || fields[f].private && hide);
                    pt.text(
                        c.center(),
                        Align2::CENTER_CENTER,
                        if hidden { "··".into() } else { format!("{v:02X}") },
                        FontId::monospace(if per_row > 10 { 12.0 } else { 13.0 }),
                        if hidden { TEXT } else { BRIGHT },
                    );
                }
            });
        });
        c[1].label(RichText::new("What they mean").strong());
        egui::ScrollArea::vertical().id_salt("microscope-meaning").max_height(height).show(&mut c[1], |ui| {
            egui::Grid::new("microscope-fields")
                .num_columns(3)
                .min_col_width(0.0)
                .spacing([8.0, 3.0])
                .show(ui, |ui| {
                    for (i, f) in fields.iter().enumerate() {
                        ui.label(RichText::new("■").color(part_color(i)));
                        let strong = |t: RichText| if hovered == Some(i) { t.strong().underline() } else { t };
                        ui.label(strong(RichText::new(f.name)));
                        let mut v = RichText::new(reveal(&f.value, hide));
                        if f.main {
                            v = v.strong();
                        }
                        ui.add(egui::Label::new(strong(v)).wrap());
                        ui.end_row();
                    }
                });
        });
    });
}
