//! The track list as the matches of a deck's track ("Next"): the bar over
//! the list, the match columns, loads from the list (the only loads the
//! AUTO modes act on), and the measures matching reads, taken in the
//! background.

use crate::toolkit::Type;
use std::path::PathBuf;

use eframe::egui::Ui;

use super::{Browser, BrowserAction};
use crate::columns::BrowserColumn;
use crate::i18n::tr;
use crate::matching::{DeckFacts, cells};
use crate::measure_queue::{Job, Needs};

/// How often a missing similarity model is looked for.
const MODEL_LOOK: std::time::Duration = std::time::Duration::from_secs(2);

/// The match columns, in the order they are put first in the list. The
/// score shows as the wash behind each row (`score_wash`), not as a column.
const MATCH_COLUMNS: [BrowserColumn; 2] = [BrowserColumn::BpmMatch, BrowserColumn::KeyMatch];

/// False for the match columns: they always lead the list while matching,
/// so the User cannot move them.
pub(super) fn movable(column: BrowserColumn) -> bool {
    !MATCH_COLUMNS.contains(&column)
}

/// The columns of the Next list, from those the User shows (`rest`, the
/// match columns already taken out): the match columns first, then the
/// rest without the row number, as the list is in suggestion order.
fn next_columns(rest: Vec<BrowserColumn>) -> Vec<BrowserColumn> {
    MATCH_COLUMNS
        .into_iter()
        .chain(rest.into_iter().filter(|&c| c != BrowserColumn::Number))
        .collect()
}

/// Whether a click on `column`'s header sorts the list: never in the Next
/// list, which keeps the suggestion order.
pub(super) fn sorts_by(column: BrowserColumn, matching: bool) -> bool {
    !matching && column.sortable()
}

impl Browser {
    /// Whether the list shows the matches.
    pub fn matching(&self) -> bool {
        self.suggestions.open
    }

    /// Shows the matches, as at start: Next is the pane's first and default
    /// entry.
    pub fn open_matching(&mut self) {
        if !self.matching() {
            self.toggle_matching();
        }
    }

    /// Shows the matches, best first, or the source again.
    pub(crate) fn toggle_matching(&mut self) {
        self.suggestions.open = !self.suggestions.open;
        if self.suggestions.open {
            // Opened with no deck followed: a new draw each time.
            self.suggestions.matching.reseed();
        }
        self.sort.clear();
        self.recompute();
    }

    /// Whether the list is to go back to its top (tests).
    #[cfg(test)]
    pub(crate) fn scroll_to_top_asked(&mut self) -> bool {
        std::mem::take(&mut self.scroll_to_top)
    }

    pub fn set_decks(&mut self, decks: [DeckFacts; 4], deck_count: usize) {
        self.suggestions.matching.set_decks(decks, deck_count);
    }

    /// The notes under Next's bar about the guest drives ticked: why one's
    /// tracks are not suggested, or that part of its analysis is not used.
    pub(super) fn matches_note(&self, ui: &mut Ui) {
        for note in crate::guests::next_pool::notes(&self.ticked_guest_files()) {
            crate::toolkit::text::note(ui, tr(note));
        }
    }

    /// Ranks again when anything it reads changed, and lists the result.
    pub(crate) fn update_matches(&mut self) {
        if !self.matching() {
            return;
        }
        let searching = !self.search.trim().is_empty();
        self.refresh_next_guests();
        self.suggestions.matching.set_scope(
            self.collections.members.as_ref(),
            self.collections.members_version,
            &self.played,
        );
        let Ok(lib) = &mut self.lib else { return };
        let before = self.suggestions.matching.shown_source();
        if self
            .suggestions
            .matching
            .update(lib, &self.rows, &self.sounds, searching)
        {
            self.recompute();
            // Back to the top for a new track to follow, not for a tempo
            // nudge or a new analysis, so scrolling down is never undone.
            if self.suggestions.matching.shown_source() != before {
                self.scroll_to_top = true;
            }
        }
    }

    /// The tracks of the active collection that follow `track` (playing
    /// at `tempo`) best, ranked with the cards, for Auto DJ.
    pub(crate) fn ranking_after(&mut self, track: i64, tempo: Option<f64>) -> Vec<i64> {
        let Ok(lib) = &mut self.lib else {
            return Vec::new();
        };
        let ranked =
            self.suggestions
                .matching
                .ranking_after(lib, &self.rows, &self.sounds, (track, tempo));
        // Auto DJ picks from the library only.
        let ranked = ranked
            .into_iter()
            .filter(|id| crate::guests::next_pool::next_index(*id).is_none())
            .collect();
        self.collection_only(ranked)
    }

    /// Whether Auto DJ could still pick `track`: in the library and in an
    /// active collection.
    pub(crate) fn still_offered(&self, track: i64) -> bool {
        self.row(track).is_some() && !self.collection_only(vec![track]).is_empty()
    }

    /// The bar over the matched list.
    pub(super) fn matches_bar(&mut self, ui: &mut Ui) {
        self.suggestions
            .matching
            .bar(ui, &self.rows, &self.index, &mut self.auto_button);
    }

    /// The columns to show: the match columns first while matching, and
    /// never otherwise.
    pub(crate) fn shown_columns(&self, columns: Vec<BrowserColumn>) -> Vec<BrowserColumn> {
        let offered = self.comment_column_available();
        let filled = self.addon_columns();
        // Sync and the add-on's own columns only where an add-on fills them.
        let of_addons =
            |c: &BrowserColumn| *c == BrowserColumn::Sync || BrowserColumn::OWN.contains(c);
        let rest = columns.into_iter().filter(|c| {
            !MATCH_COLUMNS.contains(c)
                && (offered || *c != BrowserColumn::PlaylistComment)
                && (!of_addons(c) || filled.contains(c))
        });
        let mut rest: Vec<BrowserColumn> = rest.collect();
        if rest.is_empty() && !self.matching() {
            // The only column picked is one this list does not offer.
            rest.push(BrowserColumn::Title);
        }
        if !self.matching() {
            return rest;
        }
        next_columns(rest)
    }

    /// The sorting the list is drawn in: none in the Next list.
    pub(super) fn sorting(&self) -> &[(BrowserColumn, bool)] {
        if self.matching() { &[] } else { &self.sort }
    }

    /// The score of `id` in the Next list, for the wash behind its row.
    /// None while no deck's track is followed: there is nothing to match.
    pub(crate) fn wash_score(&self, id: i64) -> Option<f64> {
        if !self.matching() {
            return None;
        }
        let shown = self.suggestions.matching.shown()?;
        shown.source?;
        shown.cells.get(&id).map(|cell| cell.score)
    }

    /// A match column's cell, when `column` is one.
    pub(super) fn match_cell(&self, ui: &mut Ui, column: BrowserColumn, id: i64) -> bool {
        if !MATCH_COLUMNS.contains(&column) {
            return false;
        }
        let Some(shown) = self.suggestions.matching.shown() else {
            return true;
        };
        let (Some(cell), Some(row)) = (shown.cells.get(&id), self.row(id)) else {
            return true;
        };
        let source = shown.source;
        let mono = |text: String, colour| {
            eframe::egui::RichText::new(text)
                .monospace()
                .size(Type::CAPTION)
                .color(colour)
        };
        let text = if column == BrowserColumn::BpmMatch {
            let scored = source.and_then(|s| s.1).is_some() && row.bpm.is_some();
            mono(
                cells::tempo_text(row.bpm, cell, source.and_then(|s| s.1)),
                cells::tempo_colour(cell, scored),
            )
        } else {
            let scored = source.and_then(|s| s.2).is_some() && row.musical_key.is_some();
            mono(
                cells::key_text(
                    row.musical_key,
                    cell,
                    source.and_then(|s| s.2),
                    self.keys.notation,
                ),
                cells::key_colour(scored.then_some(cell.key_score)),
            )
        };
        ui.label(text);
        true
    }

    /// While the list shows the matches, its loads are loads from the
    /// matches: the AUTO mode and Key-T's shift apply to them.
    pub(crate) fn mark_match_loads(&self, actions: &mut [BrowserAction]) {
        if !self.matching() {
            return;
        }
        for action in actions.iter_mut() {
            *action = match *action {
                BrowserAction::Load { deck, track } => BrowserAction::LoadMatch {
                    deck,
                    track,
                    mode: None,
                },
                BrowserAction::LoadAs { deck, track, mode } => BrowserAction::LoadMatch {
                    deck,
                    track,
                    mode: Some(mode),
                },
                _ => continue,
            };
        }
    }

    /// The key shift Key-T sets for a load of `track` from the matches.
    pub(crate) fn match_shift(&self, track: i64) -> i32 {
        self.suggestions.matching.shift_for(track).unwrap_or(0)
    }

    fn measure_job(&self, id: i64) -> Option<Job> {
        let row = self.row_or_library(id)?;
        if self.unavailable(&row.path).is_some() {
            return None;
        }
        let file: PathBuf = fades_library::paths::local_file(&row.path)?;
        Some((id, file, row.bpm, self.needs(id, self.sound_ready())))
    }

    /// What `track` may lack: its measures (the queue knows whether it has
    /// them), and its sound vector when the similarity model can run.
    fn needs(&self, track: i64, sound_ready: bool) -> Needs {
        Needs {
            measures: true,
            sound: sound_ready && !self.sounds.contains_key(&track),
        }
    }

    /// Whether the similarity model arrived since the tracks were asked for
    /// without it (looked for now and then, from Preferences' download or
    /// the setup's alike): they are then asked for again, for their sound.
    fn model_came(&mut self) -> bool {
        if self.measures.with_sound || !self.measures.library_read {
            return false;
        }
        let due = self
            .measures
            .model_looked
            .is_none_or(|t| t.elapsed() >= MODEL_LOOK);
        if !due {
            return false;
        }
        self.measures.model_looked = Some(std::time::Instant::now());
        self.sound_ready()
    }

    /// Whether the similarity model is there and has not failed.
    fn sound_ready(&self) -> bool {
        crate::sound_model::ready(&self.analysis.sound)
    }

    /// A deck loads `track`: what it lacks for matching comes first.
    pub(crate) fn measure_loaded(&mut self, track: i64) {
        self.start_measures();
        let (Some(ctx), Some(job)) = (self.ctx.clone(), self.measure_job(track)) else {
            return;
        };
        self.measures.first(job, &ctx);
    }

    /// The tracks without measures, or without a sound vector while the
    /// similarity model can run, are done in the background, once the
    /// collection is read, and again when tracks are added. Their grid,
    /// key and cues are left as they are.
    fn start_measures(&mut self) {
        // Until the drives were looked at once, nobody knows which tracks
        // can be read.
        if !self.scan.drives.known() {
            return;
        }
        if !self.measures.library_read {
            let measured = self
                .lib
                .as_ref()
                .map(|lib| lib.measured(crate::matching::SIGNAL).unwrap_or_default());
            let Ok(measured) = measured else { return };
            self.measures.knows(measured);
            self.measures.library_read = true;
        }
        let Some(ctx) = self.ctx.clone() else { return };
        self.know_measured();
        let sound_ready = self.sound_ready();
        self.measures.with_sound |= sound_ready;
        let jobs: Vec<Job> = self
            .rows
            .iter()
            .filter(|r| self.unavailable(&r.path).is_none())
            .filter_map(|r| {
                let file = fades_library::paths::local_file(&r.path)?;
                Some((r.id, file, r.bpm, self.needs(r.id, sound_ready)))
            })
            .collect();
        self.measures.later(jobs, &ctx);
    }

    /// Tracks that came from another device brought their measures: what
    /// the library has of the tracks not asked for yet is looked up before
    /// any is measured.
    fn know_measured(&mut self) {
        let Ok(lib) = &self.lib else { return };
        let new = self.rows.iter().map(|r| r.id);
        let new = self.measures.not_seen(new);
        match lib.measured_of(crate::matching::SIGNAL, &new) {
            Ok(measured) => self.measures.knows(measured),
            Err(e) => log::warn!("measures: which tracks have theirs: {e}"),
        }
    }

    /// Stores the measures the background took, and asks for the tracks
    /// still without any.
    pub(crate) fn collect_measures(&mut self) {
        if self.scan.drives.known() && self.model_came() {
            self.measures.ask_again();
            self.start_measures();
        }
        if self.scan.drives.known() && self.rows.len() != self.measures_rows {
            self.measures_rows = self.rows.len();
            self.start_measures();
        }
        for done in self.measures.poll() {
            if let Some(sound) = done.sound {
                self.store_sound(done.track, sound);
            }
            match done.result {
                Ok(measures) => {
                    log::debug!(
                        "measures: track {} in {} ms",
                        done.track,
                        done.took.as_millis()
                    );
                    self.store_measures(done.track, &measures);
                }
                Err(e) => log::warn!("measures: track {} not measured: {e}", done.track),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use BrowserColumn::{Artist, BpmMatch, KeyMatch, Number, Title};

    #[test]
    fn the_next_list_leads_with_the_match_columns_and_has_no_row_number() {
        assert_eq!(
            next_columns(vec![Number, Title, Artist]),
            [BpmMatch, KeyMatch, Title, Artist]
        );
        assert_eq!(next_columns(vec![Number]), [BpmMatch, KeyMatch]);
    }

    /// The widest a match cell gets, and its header, drawn in the list's
    /// fonts: both fit the column with the cell's margin.
    #[test]
    fn the_match_columns_fit_their_widest_text() {
        let ctx = eframe::egui::Context::default();
        crate::theme::apply(&ctx);
        let mut needs = Vec::new();
        let mut out = ctx.run_ui(eframe::egui::RawInput::default(), |ui| {
            let width = |text: &str, mono: bool| {
                let font = if mono {
                    eframe::egui::FontId::monospace(Type::CAPTION)
                } else {
                    eframe::egui::TextStyle::Body.resolve(ui.style())
                };
                ui.fonts_mut(|f| {
                    f.layout_no_wrap(text.to_owned(), font, eframe::egui::Color32::WHITE)
                        .size()
                        .x
                })
            };
            let margin = ui.spacing().item_spacing.x * 2.0;
            for (column, widest) in [(BpmMatch, "174/2 -9.9%"), (KeyMatch, "C#m+5 ~6")] {
                let need = width(widest, true).max(width(column.name(), false)) + margin;
                needs.push((column, need));
            }
        });
        out.textures_delta.clear();
        for (column, need) in needs {
            let crate::columns::Width::Fixed(room) = column.width_rule() else {
                panic!("{column:?} has a fixed width");
            };
            eprintln!("{column:?}: needs {need:.1}, has {room}");
            assert!(need <= room, "{column:?}: {need} > {room}");
        }
    }

    #[test]
    fn headers_sort_everywhere_but_in_the_next_list() {
        assert!(sorts_by(Title, false));
        assert!(!sorts_by(Title, true));
        assert!(!sorts_by(BpmMatch, true));
        assert!(!sorts_by(Number, false), "the row number never sorts");
    }
}
