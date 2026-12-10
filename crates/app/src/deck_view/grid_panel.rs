use eframe::egui::{Button, DragValue, Ui, Vec2, vec2};
use fades_control::Action;
use fades_engine::{Command, DeckState};

use crate::grid_edit::GridEdit;
use crate::i18n::tr;
use crate::toolkit::{self, palette};

use super::parts::with_panel;
use super::{DeckEvent, DeckView, PanelTab};

/// A tab of the panel under the deck, and the three with their gaps.
const TAB: Vec2 = vec2(32.0, 24.0);
/// Between two tabs.
const TAB_SPACE: f32 = 4.0;
pub(super) const TABS_WIDTH: f32 = 3.0 * TAB.x + 2.0 * TAB_SPACE;

/// The icon of a panel's tab: arrows to move, a cue marker, beat lines.
pub(super) fn tab_icon(tab: PanelTab) -> toolkit::Icon {
    match tab {
        PanelTab::Move => toolkit::Icon::MoveArrows,
        PanelTab::Cue => toolkit::Icon::CueMarker,
        PanelTab::Grid => toolkit::Icon::BeatGrid,
    }
}

impl DeckView {
    /// The tabs of the panel under the deck: a click opens its panel (in
    /// the advanced size nearest the deck's), a click on the open one
    /// closes it. `scale` shrinks them with the rest of a narrow row.
    pub(super) fn panel_tabs(&mut self, ui: &mut Ui, scale: f32) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = TAB_SPACE * scale;
            for tab in PanelTab::ALL {
                let open = self.panel == Some(tab);
                let response = ui
                    .add(
                        toolkit::Button::icon(tab_icon(tab))
                            .lit(open)
                            .size(vec2(TAB.x * scale, TAB.y)),
                    )
                    .on_hover_text(tr(tab.name()));
                let deck = self.index;
                let panel = tab.index();
                crate::learn_mode::tag(ui, response.rect, Action::DeckPanel { deck, panel });
                if response.clicked() {
                    self.toggle_panel(tab);
                }
            }
        });
    }

    /// Opens panel `tab` (in the advanced size nearest the deck's), or
    /// closes it when it is the one open.
    pub(crate) fn toggle_panel(&mut self, tab: PanelTab) {
        let open = self.panel == Some(tab);
        self.set_size(with_panel(self.size, !open));
        if !open {
            self.panel = Some(tab);
        }
    }

    pub(super) fn advanced_panel(
        &mut self,
        ui: &mut Ui,
        state: &DeckState,
        tab: PanelTab,
        out: &mut Vec<Command>,
    ) {
        match tab {
            PanelTab::Move => self.move_panel(ui, state, out),
            PanelTab::Cue => self.cue_panel(ui, state),
            PanelTab::Grid => self.grid_panel(ui, state),
        }
    }

    fn grid_panel(&mut self, ui: &mut Ui, state: &DeckState) {
        let deck = self.index;
        let locked = self.locked();
        let editable = state.loaded && !locked && state.grid.is_some();
        let mut events = Vec::new();
        // Tempo controls and grid tools share a row while they fit; on a
        // narrow deck (the plan says) the tools move to a second row.
        let gap = 4.0;
        let split = self.split.grid;
        // The question shows from the next frame, as the deck's height
        // counts it.
        let confirm = self.confirm_autogrid;
        let room = ui.available_width();
        let mut row = |ui: &mut Ui, tools: bool| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                if tools {
                    self.grid_tools(ui, state, editable, &mut events);
                } else {
                    self.grid_tempo(ui, state, editable, &mut events);
                }
            })
            .response
            .rect
            .width()
        };
        let (tempo, tools) = if split {
            (row(ui, false), row(ui, true))
        } else {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                (row(ui, false), row(ui, true))
            })
            .inner
        };
        if !split {
            self.overflow = self.overflow.max(tempo + gap + tools - room);
        }
        if confirm {
            ui.horizontal(|ui| {
                ui.label(tr("Reset the beatgrid of this track?"));
                if ui.button(tr("Reset")).clicked() {
                    events.push(DeckEvent::Reanalyse { deck, grid: true });
                    self.confirm_autogrid = false;
                }
                if ui.button(tr("Cancel")).clicked() {
                    self.confirm_autogrid = false;
                }
            });
        }
        self.events.extend(events);
    }

    fn grid_tempo(
        &mut self,
        ui: &mut Ui,
        state: &DeckState,
        editable: bool,
        events: &mut Vec<DeckEvent>,
    ) {
        let deck = self.index;
        let locked = self.locked();
        let grid = |edit| DeckEvent::Grid { deck, edit };
        let h = 24.0;
        let lock = ui
            .add_enabled_ui(state.loaded && self.track_id().is_some(), |ui| {
                ui.add(
                    toolkit::Button::new("LOCK")
                        .lit(locked)
                        .color(palette().danger),
                )
            })
            .inner;
        if lock
            .on_hover_text(tr("Lock the track's beatgrid and tempo"))
            .clicked()
        {
            events.push(DeckEvent::Lock {
                deck,
                locked: !locked,
            });
        }
        let mut bpm = self
            .grid(state)
            .map_or(0.0, |g| g.local_bpm(state.position_s));
        let field = ui.add_enabled(
            editable,
            DragValue::new(&mut bpm)
                .speed(0.01)
                .fixed_decimals(3)
                .range(1.0..=999.0)
                .clamp_existing_to_range(false),
        );
        if editable && field.changed() {
            events.push(grid(GridEdit::SetBpm(bpm)));
        }
        for (label, edit, hint) in [
            ("−", GridEdit::Nudge(-1), "Tempo −0.01 BPM"),
            ("+", GridEdit::Nudge(1), "Tempo +0.01 BPM"),
            ("÷2", GridEdit::Half, "Halve the tempo"),
            ("×2", GridEdit::Double, "Double the tempo"),
        ] {
            if ui
                .add_enabled(editable, Button::new(label).min_size(vec2(28.0, h)))
                .on_hover_text(hint)
                .clicked()
            {
                events.push(grid(edit));
            }
        }
        if ui
            .add_enabled(
                state.loaded && !locked,
                Button::new("TAP").min_size(vec2(40.0, h)),
            )
            .on_hover_text(tr(
                "Tap the beats: every fourth tap sets the tempo and grid",
            ))
            .clicked()
        {
            events.push(DeckEvent::Action(Action::BeatTap { deck }));
        }
    }

    fn grid_tools(
        &mut self,
        ui: &mut Ui,
        state: &DeckState,
        editable: bool,
        events: &mut Vec<DeckEvent>,
    ) {
        let deck = self.index;
        let h = 24.0;
        let locked = self.locked();
        let grid = |edit| DeckEvent::Grid { deck, edit };
        let analysable = state.loaded && !locked && self.track_id().is_some();
        if ui
            .add_enabled(analysable, Button::new("RESET").min_size(vec2(48.0, h)))
            .on_hover_text(tr("Detect the tempo again; the grid marker stays"))
            .clicked()
        {
            events.push(DeckEvent::Reanalyse { deck, grid: false });
        }
        if ui
            .add_enabled(analysable, Button::new("AUTOGRID").min_size(vec2(64.0, h)))
            .on_hover_text(tr("Detect the tempo and beatgrid again"))
            .clicked()
        {
            self.confirm_autogrid = true;
        }
        if ui
            .add_enabled_ui(state.loaded, |ui| {
                ui.add(toolkit::Button::new("TICK").lit(self.tick))
            })
            .inner
            .on_hover_text(tr("A click on each beat of the grid, in the headphones"))
            .clicked()
        {
            events.push(DeckEvent::Action(Action::DeckTick { deck }));
        }
        ui.separator();
        for (label, edit, hint) in [
            ("◀", GridEdit::MoveMarker(-1), "Grid marker 10 ms earlier"),
            ("▶", GridEdit::MoveMarker(1), "Grid marker 10 ms later"),
            ("SET", GridEdit::SetMarker, "Grid marker at the playhead"),
        ] {
            if ui
                .add_enabled(editable, Button::new(label).min_size(vec2(28.0, h)))
                .on_hover_text(hint)
                .clicked()
            {
                events.push(grid(edit));
            }
        }
        self.phase_fix_button(ui, state, editable, events);
        let markers = self
            .grid(state)
            .map_or(0, |g| g.map().map_or(1, |m| m.anchors().len()));
        for (label, edit, enabled, hint) in [
            (
                "+M",
                GridEdit::AddMarker,
                true,
                "Add a grid marker here: the tempo may change from marker to marker",
            ),
            (
                "−M",
                GridEdit::RemoveMarker,
                markers > 1,
                "Remove the grid marker before the playhead",
            ),
        ] {
            if ui
                .add_enabled(
                    editable && enabled,
                    Button::new(label).min_size(vec2(28.0, h)),
                )
                .on_hover_text(tr(hint))
                .clicked()
            {
                events.push(grid(edit));
            }
        }
    }

    /// FIX: moves the grid by the phase that holds against the master once
    /// the beats were nudged together by ear.
    fn phase_fix_button(
        &self,
        ui: &mut Ui,
        state: &DeckState,
        editable: bool,
        events: &mut Vec<DeckEvent>,
    ) {
        let fix = self.phase_fix.filter(|_| editable);
        let response = ui
            .add_enabled(fix.is_some(), Button::new("FIX").min_size(vec2(36.0, 24.0)))
            .on_disabled_hover_text(tr(
                "Match the tempo to the master and nudge until the beats sound together: once the phase holds still for a few seconds, this moves the grid by it",
            ));
        let Some(phase) = fix else {
            return;
        };
        let bpm = self
            .grid(state)
            .map_or(0.0, |g| g.local_bpm(state.position_s));
        let ms = crate::grid_fix::phase_to_s(phase, bpm).unwrap_or(0.0) * 1000.0;
        if response
            .on_hover_text(format!(
                "{} {ms:+.0} ms ({phase:+.3} {})",
                tr("Move the grid by the phase that holds against the master:"),
                tr("beat")
            ))
            .clicked()
        {
            events.push(DeckEvent::Grid {
                deck: self.index,
                edit: GridEdit::FixPhase(phase),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_panel_tab_has_an_icon_of_its_own() {
        let icons = PanelTab::ALL.map(tab_icon);
        assert_ne!(icons[0], icons[1]);
        assert_ne!(icons[1], icons[2]);
        assert_ne!(icons[0], icons[2]);
        for (i, tab) in PanelTab::ALL.into_iter().enumerate() {
            assert_eq!(tab.index(), i);
        }
    }
}
