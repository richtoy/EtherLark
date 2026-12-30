//! The bar below the waterfall while an IQ file plays: pause, jump, loop a piece.

use crate::app::RfaApp;
use eframe::egui::{self, Align2, Color32, FontId, Rect, RichText, Sense, Stroke, pos2, vec2};

/// "1:07.25" (the hundredths are what one needs to place a loop).
pub fn clock(seconds: f64) -> String {
    let h = (seconds.max(0.0) * 100.0) as u64;
    format!("{}:{:02}.{:02}", h / 6000, h / 100 % 60, h % 100)
}

impl RfaApp {
    pub fn playback_bar(&mut self, ui: &mut egui::Ui) {
        let Some(play) = self.playback.clone() else { return };
        let st = play.state();
        let secs = |at: u64| at as f64 / play.rate as f64;
        ui.horizontal(|ui| {
            let (sign, hint) = if st.paused { ("▶", "Go on") } else { ("⏸", "Pause") };
            let button = egui::Button::new(RichText::new(sign).size(16.0)).min_size(vec2(34.0, 24.0));
            if ui.add(button).on_hover_text(hint).clicked() {
                play.pause(!st.paused);
            }
            ui.monospace(format!("{} / {}", clock(secs(st.pos)), clock(secs(play.len))));
            let mut repeat = st.repeat;
            if ui.checkbox(&mut repeat, "Loop").on_hover_text("Start again at the end").changed() {
                play.set_repeat(repeat);
                // also for the next time
                self.s.source.file_repeat = repeat;
            }
            if st.piece.is_some() {
                if ui.button("Whole file").on_hover_text("Stop repeating the marked piece").clicked() {
                    play.set_piece(None);
                }
            } else {
                ui.label(RichText::new("Drag with the right mouse button to loop a piece.").weak());
            }
        });
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::click_and_drag());
        let pt = ui.painter_at(rect);
        pt.rect_filled(rect, 3.0, Color32::from_gray(38));
        let len = play.len.max(1) as f64;
        let x_of = |at: u64| rect.left() + (at as f64 / len) as f32 * rect.width();
        let at_x = |x: f32| (((x - rect.left()) / rect.width()).clamp(0.0, 1.0) as f64 * len) as u64;
        let area = |a, b| Rect::from_x_y_ranges(x_of(a)..=x_of(b).max(x_of(a) + 2.0), rect.y_range());
        if let Some((a, b)) = st.piece {
            let on = Color32::from_rgb(242, 190, 70);
            pt.rect_filled(area(a, b), 0.0, on.gamma_multiply(if st.repeat { 0.45 } else { 0.2 }));
        }
        let mouse = resp.interact_pointer_pos().map(|p| at_x(p.x));
        // the piece being marked: remembered from where the button went down
        if resp.dragged_by(egui::PointerButton::Secondary) || resp.drag_stopped_by(egui::PointerButton::Secondary) {
            let origin = ui.input(|i| i.pointer.press_origin()).map(|p| at_x(p.x));
            let from = ui.data_mut(|d| *d.get_temp_mut_or_insert_with(resp.id, || origin.or(mouse).unwrap_or(0)));
            if let Some(to) = mouse {
                pt.rect_filled(area(from.min(to), from.max(to)), 0.0, Color32::from_white_alpha(60));
                if resp.drag_stopped() {
                    play.set_piece(Some((from, to)));
                }
            }
            if resp.drag_stopped() {
                ui.data_mut(|d| d.remove::<u64>(resp.id));
            }
        } else if let Some(to) = mouse.filter(|_| {
            resp.clicked()
                || (resp.dragged_by(egui::PointerButton::Primary) && resp.drag_delta().x != 0.0)
        }) {
            play.jump(to);
        }
        let x = x_of(play.state().pos);
        pt.vline(x, rect.y_range(), Stroke::new(2.0, Color32::from_rgb(120, 200, 255)));
        if let Some(p) = resp.hover_pos() {
            // on the side of the mouse where there is room
            let (at, dx) = if p.x > rect.center().x { (Align2::RIGHT_CENTER, -8.0) } else { (Align2::LEFT_CENTER, 8.0) };
            pt.text(
                pos2(p.x + dx, rect.center().y),
                at,
                clock(secs(at_x(p.x))),
                FontId::monospace(12.0),
                Color32::from_gray(220),
            );
        }
        ui.add_space(2.0);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn clock_text() {
        assert_eq!(super::clock(67.256), "1:07.25");
        assert_eq!(super::clock(0.0), "0:00.00");
    }
}
