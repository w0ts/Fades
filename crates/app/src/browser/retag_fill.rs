//! Filling tracks from the lookups, on the Tagging page: every change first,
//! per track and field, then the ticked tracks are written to the library (and
//! to the files when the tags are written after changes).

use crate::toolkit::Space;
use std::collections::HashSet;

use eframe::egui::{self, RichText};
use egui_extras::{Column, TableBuilder};
use fades_library::TrackRow;
use fades_library::retag::fields::Provider;
use fades_library::retag::sources::merged;
use fades_library::retag::store;

use super::Browser;
use crate::i18n::tr;
use crate::retag::fill::{self, TrackFill};
use crate::retag::settings::field_name;
use crate::toolkit::{self, page};
use crate::track_edit::Edit;
use crate::widgets::{self, Sorted};

/// The fill plan as a table: a row per track (ticked to be written), then a
/// row per field it fills.
/// Where a value came from, as the plan shows it: `catalogue` names the add-on's
/// catalogue.
fn provider_name(provider: Provider, catalogue: &str) -> String {
    match provider {
        Provider::Discogs => provider.name().to_owned(),
        Provider::Catalogue => catalogue.to_owned(),
    }
}

fn plan_table(ui: &mut egui::Ui, plan: &mut [TrackFill], catalogue: &str) {
    let t = crate::theme::get(ui.ctx());
    let row = 20.0;
    TableBuilder::new(ui)
        .id_salt("fill-plan")
        .striped(true)
        .resizable(true)
        .auto_shrink([false, false])
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Column::initial(260.0).at_least(120.0).clip(true))
        .column(Column::initial(180.0).at_least(60.0).clip(true))
        .column(Column::initial(180.0).at_least(60.0).clip(true))
        .column(Column::remainder().at_least(60.0).clip(true))
        .header(row, |mut header| {
            for title in ["Track / field", "Now", "New", "From"] {
                header.col(|ui| {
                    widgets::column_head(ui, tr(title), Sorted::No);
                });
            }
        })
        .body(|mut body| {
            for f in plan.iter_mut() {
                body.row(row, |mut r| {
                    r.col(|ui| {
                        widgets::check(ui, &mut f.ticked, f.name.as_str());
                    });
                    for _ in 0..2 {
                        r.col(|_| {});
                    }
                    r.col(|ui| {
                        let from_discogs =
                            f.changes.iter().any(|c| c.provider == Provider::Discogs);
                        if from_discogs && f.release_id > 0 {
                            ui.hyperlink_to(
                                tr("Data provided by Discogs."),
                                format!("https://www.discogs.com/release/{}", f.release_id),
                            )
                            .on_hover_text(tr("Opens this release on discogs.com"));
                        }
                    });
                });
                for c in &f.changes {
                    body.row(row, |mut r| {
                        r.col(|ui| {
                            ui.add_space(Space::PAGE);
                            ui.label(RichText::new(tr(field_name(c.field))).color(t.text_dim));
                        });
                        r.col(|ui| {
                            ui.label(if c.old.is_empty() { "—" } else { &c.old });
                        });
                        r.col(|ui| {
                            ui.label(&c.new);
                        });
                        r.col(|ui| {
                            ui.label(
                                RichText::new(provider_name(c.provider, catalogue))
                                    .color(t.text_dim),
                            );
                        });
                    });
                }
            }
        });
}

impl Browser {
    /// The fill plan of `only` (every track of the active collections when
    /// `None`).
    pub(crate) fn fill_plan(&mut self, only: Option<&HashSet<i64>>) -> Vec<TrackFill> {
        let lookups = self.with_lib_value(|lib| lib.lookups()).unwrap_or_default();
        let rows = self
            .with_lib_value(|lib| lib.catalogue_rows())
            .unwrap_or_default();
        let settings = &self.retag.settings;
        let records = merged(
            &store::matched_records(&lookups),
            &store::catalogue_infos(&rows),
            settings.genre_order(),
        );
        let pool = if only.is_some() {
            self.rows.clone()
        } else {
            self.active_collection_rows()
        };
        let tracks: Vec<TrackRow> = fill::covered(&pool, only).cloned().collect();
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
        self.retag.tab = super::retag_page::TaggingTab::Fill;
        self.open_tagging_page();
    }

    /// The edits of the plan's ticked tracks.
    pub(super) fn fill_edits(&self, plan: &[TrackFill]) -> Vec<(i64, Vec<Edit>)> {
        plan.iter()
            .filter(|f| f.ticked)
            .filter_map(|f| {
                let now = self.row_or_library(f.track_id)?;
                let edits: Vec<Edit> = fill::edits(f, &now)
                    .into_iter()
                    .map(|(field, value)| Edit::Text(field, value))
                    .collect();
                (!edits.is_empty()).then_some((f.track_id, edits))
            })
            .collect()
    }

    /// Writes the ticked tracks; returns how many changed.
    pub(crate) fn apply_fill(&mut self, plan: &[TrackFill]) -> usize {
        let edits = self.fill_edits(plan);
        self.edit_tracks(&edits, Some("Fill Tags")).len()
    }

    /// The fill plan on the Tagging page: every change, per track and
    /// field, and the buttons that write the ticked tracks or drop the plan.
    pub(super) fn fill_section(&mut self, ui: &mut egui::Ui) {
        let catalogue = Self::catalogue_name();
        let Some(plan) = &mut self.retag.fill else {
            return;
        };
        let (mut write, mut cancel) = (false, false);
        let fields: usize = plan.iter().map(|f| f.changes.len()).sum();
        let summary = format!(
            "{} {}, {fields} {}",
            plan.len(),
            tr("tracks"),
            tr("empty fields to fill. Untick a track to leave it as it is."),
        );
        let (write_text, discard_text) = ("Write to the Library", "Discard");
        page::toolbar(
            ui,
            |ui| {
                let buttons = toolkit::button::width(ui, write_text, 11.5)
                    + toolkit::button::width(ui, discard_text, 11.5)
                    + 8.0
                    + 3.0 * ui.spacing().item_spacing.x;
                ui.scope(|ui| {
                    ui.set_max_width((ui.available_width() - buttons).max(0.0));
                    ui.add(egui::Label::new(RichText::new(summary).weak()).truncate());
                });
                ui.add_space(Space::L);
                cancel = ui
                    .add(toolkit::Button::new(discard_text))
                    .on_hover_text(tr("Drop this plan: nothing is written."))
                    .clicked();
                write = ui
                    .add(toolkit::Button::new(write_text).role(toolkit::Role::Primary))
                    .clicked();
            },
            |_| {},
        );
        plan_table(ui, plan, &catalogue);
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
