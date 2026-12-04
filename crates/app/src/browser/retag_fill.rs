//! Filling tracks from the lookups, on the Tagging page: every change first,
//! per track and field, then the ticked tracks are written to the library (and
//! to the files when the tags are written after changes).

use std::collections::HashSet;

use eframe::egui::{self, RichText, ScrollArea};
use fades_library::TrackRow;
use fades_library::retag::sources::merged;
use fades_library::retag::store;

use super::Browser;
use crate::i18n::tr;
use crate::retag::fill::{self, TrackFill};
use crate::retag::settings::field_name;
use crate::toolkit;
use crate::track_edit::Edit;

impl Browser {
    /// The fill plan of `only` (every track when `None`).
    pub(crate) fn fill_plan(&mut self, only: Option<&HashSet<i64>>) -> Vec<TrackFill> {
        let lookups = self.with_lib_value(|lib| lib.lookups()).unwrap_or_default();
        let rows = self
            .with_lib_value(|lib| lib.spotify_rows())
            .unwrap_or_default();
        let settings = &self.retag.settings;
        let records = merged(
            &store::matched_records(&lookups),
            &store::spotify_infos(&rows),
            settings.genre_order(),
        );
        let tracks: Vec<TrackRow> = fill::covered(&self.rows, only).cloned().collect();
        fill::plan(
            &tracks,
            &records,
            settings.mapping(),
            settings.replace_placeholder_dates,
        )
    }

    /// Shows the fill plan of `only` (every track when `None`) on the
    /// Tagging page.
    pub(super) fn open_fill(&mut self, only: Option<&HashSet<i64>>) {
        let plan = self.fill_plan(only);
        if plan.is_empty() {
            crate::toast::info(tr(
                "Nothing to fill: the looked-up tracks have nothing to add. Their mapped fields are already filled, or no field is mapped in Preferences ▸ Library ▸ Tagging.",
            ));
            return;
        }
        self.retag.fill = Some(plan);
        self.open_tagging_page();
    }

    /// Writes the ticked tracks; returns how many changed.
    pub(crate) fn apply_fill(&mut self, plan: &[TrackFill]) -> usize {
        let edits: Vec<(i64, Vec<Edit>)> = plan
            .iter()
            .filter(|f| f.ticked)
            .filter_map(|f| {
                let now = self.row_or_library(f.track_id)?;
                let edits: Vec<Edit> = fill::edits(f, &now)
                    .into_iter()
                    .map(|(field, value)| Edit::Text(field, value))
                    .collect();
                (!edits.is_empty()).then_some((f.track_id, edits))
            })
            .collect();
        self.edit_tracks(&edits, Some("Fill Tags")).len()
    }

    /// The fill plan on the Tagging page: every change, per track and
    /// field, and the buttons that write the ticked tracks or drop the plan.
    pub(super) fn fill_section(&mut self, ui: &mut egui::Ui) {
        let Some(plan) = &mut self.retag.fill else {
            return;
        };
        let (mut write, mut cancel) = (false, false);
        let fields: usize = plan.iter().map(|f| f.changes.len()).sum();
        ui.horizontal(|ui| {
            write = ui
                .add(toolkit::Button::new("Write to the Library"))
                .clicked();
            cancel = ui.add(toolkit::Button::new("Cancel")).clicked();
            ui.label(
                RichText::new(format!(
                    "{} {}, {fields} {}",
                    plan.len(),
                    tr("tracks"),
                    tr("empty fields to fill. Untick a track to leave it as it is."),
                ))
                .weak(),
            );
        });
        ui.add_space(4.0);
        ScrollArea::vertical()
            .id_salt("fill-plan")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Grid::new("fill-plan").striped(true).show(ui, |ui| {
                    for title in ["Track / field", "Now", "New", "From"] {
                        ui.label(RichText::new(tr(title)).strong());
                    }
                    ui.end_row();
                    for f in plan.iter_mut() {
                        crate::widgets::check(ui, &mut f.ticked, f.name.as_str());
                        ui.end_row();
                        for c in &f.changes {
                            ui.label(format!("    {}", tr(field_name(c.field))));
                            ui.label(if c.old.is_empty() { "—" } else { &c.old });
                            ui.label(&c.new);
                            ui.label(c.provider.name());
                            ui.end_row();
                        }
                    }
                });
            });
        if write {
            let plan = self.retag.fill.take().unwrap_or_default();
            let changed = self.apply_fill(&plan);
            crate::toast::info(format!(
                "{} {changed} {}",
                tr("Filled from Discogs:"),
                tr("tracks updated")
            ));
        } else if cancel {
            self.retag.fill = None;
        }
    }
}
