//! The analysis's automatic cues on a deck's waveforms: a dotted line and a
//! small hollow mark at the bottom, quieter than the hotcues (solid line,
//! numbered tag at the top). Click a mark to jump to it; right-click it to
//! make it a hotcue. A track with a section map shows its sections instead
//! (`deck_view/sections.rs`).

use crate::widgets::StyledMenu;
use eframe::egui::{self, Color32, Rect, Sense, Stroke, pos2, vec2};
use fades_engine::{Command, DeckCommand};

use super::DeckView;
use crate::automatic_cues::{self, Request};
use crate::i18n::tr;
use crate::{theme, waveform};

/// The mark's width and height.
const MARK: f32 = 7.0;
/// Dash and gap of the line.
const DASH: f32 = 3.0;

impl DeckView {
    /// Draws the automatic cues in `rect`, which shows the seconds of
    /// `window`, and answers clicks on their marks. `salt` tells the
    /// waveforms of one deck apart.
    pub(super) fn automatic_marks(
        &self,
        ui: &egui::Ui,
        (rect, window): (Rect, (f64, f64)),
        salt: &str,
        out: &mut Vec<Command>,
    ) {
        // A track with a section map shows its sections instead.
        if self.automatic.cues.is_empty()
            || self
                .automatic
                .cues
                .iter()
                .any(crate::track_sections::is_section)
        {
            return;
        }
        let color = theme::get(ui.ctx()).text_dim.gamma_multiply(0.6);
        let painter = ui.painter_at(rect);
        let mut jump = None;
        let mut make = None;
        for (n, cue) in self.automatic.cues.iter().enumerate() {
            let x = waveform::x_of(rect, window, cue.start_s);
            if x < rect.left() || x > rect.right() {
                continue;
            }
            dotted(&painter, rect, x, color);
            let bottom = rect.bottom();
            painter.add(egui::Shape::convex_polygon(
                vec![
                    pos2(x - MARK / 2.0, bottom),
                    pos2(x + MARK / 2.0, bottom),
                    pos2(x, bottom - MARK),
                ],
                Color32::TRANSPARENT,
                Stroke::new(1.0, color),
            ));
            let at = Rect::from_center_size(pos2(x, bottom - MARK / 2.0), vec2(MARK, MARK));
            let id = ui.scope_id().with(("automatic cue", self.index, salt, n));
            let response = ui
                .interact(at.expand(2.0), id, Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(format!(
                    "{} {}",
                    automatic_cues::label(cue),
                    time_text(cue.start_s)
                ));
            if response.clicked() {
                jump = Some(n);
            }
            response.styled_menu(|ui| {
                if ui.button(tr("Make Hotcue")).clicked() {
                    make = Some(n);
                    ui.close();
                }
                if ui.button(tr("Jump Here")).clicked() {
                    jump = Some(n);
                    ui.close();
                }
            });
        }
        if let Some(cue) = jump.and_then(|n| self.automatic.cues.get(n)) {
            let point = automatic_cues::hotcue_point(cue);
            out.push(self.deck(DeckCommand::JumpToCue(point)));
        }
        if let Some(n) = make {
            self.automatic.ask(Request::MakeHotcue(n));
        }
    }
}

fn dotted(painter: &egui::Painter, rect: Rect, x: f32, color: Color32) {
    let mut y = rect.top();
    while y < rect.bottom() - MARK {
        let end = (y + DASH).min(rect.bottom() - MARK);
        painter.line_segment([pos2(x, y), pos2(x, end)], Stroke::new(1.0, color));
        y += DASH * 2.0;
    }
}

/// "m:ss" of a position.
fn time_text(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_position_reads_in_minutes_and_seconds() {
        assert_eq!(time_text(95.4), "1:35");
        assert_eq!(time_text(-1.0), "0:00");
    }
}
