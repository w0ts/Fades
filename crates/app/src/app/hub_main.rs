//! The main screen's plan: how tall each deck is, and the FX strip that
//! takes the room of the big waves (or shrinks them).

use eframe::egui::{self, Align, Layout, Ui};
use fades_engine::EngineState;

use crate::App;
use crate::deck_view::Perform;

/// The shortest big wave the main screen puts up with before the decks go
/// compact (with the FX strip open).
pub(super) const WAVE_LEAST: f32 = 28.0;

/// How the main screen lays out its decks.
pub(super) struct MainPlan {
    /// Each shown deck's planned height, and the height it really took.
    pub planned: Vec<f32>,
    pub really: Vec<f32>,
    pub how: Perform,
    /// The FX strip above the waves (two decks that still fit), zero when
    /// closed or when the strip stands where the waves were.
    pub strip_above: f32,
}

impl App {
    /// Plans the screen for `shown` decks in `height`: full decks when
    /// there are two or fewer, compact otherwise; with the FX strip open
    /// the full decks go compact when their waves would be squeezed under
    /// the least; on a phone, also with no strip.
    pub(super) fn main_plan(
        &self,
        shown: &[usize],
        (width, height): (f32, f32),
        (phone, lean): (bool, bool),
    ) -> MainPlan {
        let plan = |full: bool, strip: f32| {
            let how = if full {
                Perform::Full
            } else {
                Perform::Compact
            };
            let planned: Vec<f32> = shown
                .iter()
                .map(|&d| self.decks[d].perform_height(full, width))
                .collect();
            let really: Vec<f32> = shown
                .iter()
                .zip(&planned)
                .map(|(&d, &p)| self.decks[d].perform_drawn(how).map_or(p, |h| h.max(p)))
                .collect();
            MainPlan {
                planned,
                really,
                how,
                strip_above: strip,
            }
        };
        let full = shown.len() <= 2 && !lean;
        let Some(needed) = self.main_fx.filter(|_| full) else {
            if full && phone {
                // A phone's short screen: the full decks leave the waves too
                // little, so the decks go compact.
                let first = plan(true, 0.0);
                // The planned heights decide, never the drawn ones: those follow
                // the choice, and the decks would flip with each frame.
                let left = height - first.planned.iter().sum::<f32>();
                if (left / shown.len().max(1) as f32) < WAVE_LEAST {
                    return plan(false, 0.0);
                }
                return first;
            }
            return plan(full, 0.0);
        };
        let strip = needed.min(height * 0.4);
        let first = plan(true, strip);
        let left = height - strip - first.planned.iter().sum::<f32>();
        if left / shown.len().max(1) as f32 >= WAVE_LEAST {
            first
        } else {
            plan(false, 0.0)
        }
    }

    /// The FX strip in a box `size` big, scrolling when it is bigger; sets
    /// how tall it wants to be next frame.
    pub(super) fn main_fx_strip(&mut self, ui: &mut Ui, state: &EngineState, size: egui::Vec2) {
        ui.allocate_ui_with_layout(size, Layout::top_down(Align::Min), |ui| {
            let out = egui::ScrollArea::both()
                .id_salt("main fx strip")
                .auto_shrink([false, false])
                .max_height(size.y)
                .show(ui, |ui| self.global_row(ui, state));
            self.main_fx = Some(out.content_size.y + 4.0);
        });
    }
}
