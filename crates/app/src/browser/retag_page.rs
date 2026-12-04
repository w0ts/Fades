//! The Tagging page, shown in place of the track list: on the left the
//! lookups, their progress and rate, the tracks waiting for one and the way to
//! the keys; on the right the review or the fill.

use eframe::egui::{self, Align, Layout, RichText, ScrollArea, Ui};

use super::Browser;
use super::retag::{Counts, review_label};
use crate::i18n::tr;
use crate::toolkit::{self, Icon};
use crate::widgets;

/// The width of the lookups' column.
const LOOKUPS: f32 = 320.0;

/// The line under the lookup buttons: the run's progress, or what is left
/// to ask when nothing runs.
fn status_line(status: &str, stopping: bool, counts: &Counts) -> String {
    if stopping {
        return tr("Stopping after the current track…").to_owned();
    }
    if !status.is_empty() {
        return status.to_owned();
    }
    match counts.unanswered {
        0 => tr("Every track with an artist and a title has an answer.").to_owned(),
        1 => tr("1 track has no answer yet.").to_owned(),
        n => format!("{n} {}", tr("tracks have no answer yet.")),
    }
}

impl Browser {
    /// The page in the place of the track list.
    pub(super) fn tagging_page(&mut self, ui: &mut Ui) {
        let height = ui.available_height();
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(LOOKUPS, height),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(LOOKUPS);
                    self.lookups_column(ui);
                },
            );
            widgets::divider(ui, height);
            ui.vertical(|ui| self.results_column(ui));
        });
    }

    fn lookups_column(&mut self, ui: &mut Ui) {
        let counts = self.retag_counts();
        let running = self
            .retag
            .job
            .as_ref()
            .map(|j| (j.progress.clone(), j.stopping()));
        widgets::caption(ui, "LOOKUPS");
        ui.label(RichText::new(tr("Look your tracks up on Discogs (genre, style, label, catalog number, release date) and on Spotify (album, release date, label; only with your Spotify key). Sure matches are kept; doubtful ones wait for a review. Fill Tags then fills the empty fields of your tracks.")).weak());
        ui.add_space(6.0);
        let (mut look_up, mut stop) = (false, false);
        ui.horizontal_wrapped(|ui| {
            look_up = ui
                .add_enabled(
                    running.is_none(),
                    toolkit::Button::icon_text(Icon::Magnifier, "Look Up Tracks"),
                )
                .on_hover_text(tr("Ask Discogs (and Spotify, when its key is set) about every track Discogs has no answer for yet."))
                .clicked();
            stop = ui
                .add_enabled(
                    running.as_ref().is_some_and(|r| !r.1),
                    toolkit::Button::new("Stop"),
                )
                .on_hover_text(tr("Stop after the current track. The tracks waiting are not asked about."))
                .clicked();
            widgets::check(ui, &mut self.retag.again, "Look up again").on_hover_text(tr(
                "Ask Discogs again about every track, not only the ones without an answer. Releases you picked by hand in the review are kept.",
            ));
        });
        if let Some(((done, total, _), _)) = &running {
            let part = if *total == 0 {
                0.0
            } else {
                *done as f32 / *total as f32
            };
            ui.add(egui::ProgressBar::new(part).desired_width(ui.available_width()));
        }
        let stopping = running.as_ref().is_some_and(|r| r.1);
        ui.label(RichText::new(status_line(&self.retag.status, stopping, &counts)).weak());
        if running.is_some() {
            ui.label(RichText::new(format!("{} {}", tr("Rate:"), self.retag.rate)).weak());
        }
        ui.add_space(4.0);
        let keys = ui
            .add(toolkit::Button::icon_text(Icon::Sliders, "Keys and Fields…"))
            .on_hover_text(tr("Preferences ▸ Library ▸ Tagging: the Discogs token, the Spotify key, and which value fills which field."))
            .clicked();
        ui.add_space(8.0);
        self.waiting_list(ui);
        if look_up {
            self.look_up_pending();
        }
        if stop {
            self.stop_lookup();
        }
        if keys {
            self.ask_tagging_prefs();
        }
    }

    /// The tracks waiting for a lookup, in the order they will be asked.
    fn waiting_list(&self, ui: &mut Ui) {
        let waiting = self.retag_waiting();
        widgets::caption(ui, &format!("{}  {}", tr("WAITING"), waiting.len()));
        if waiting.is_empty() {
            ui.label(RichText::new(tr("No track waits for a lookup. Look Up in the track list's Tagging menu asks about the tracks selected.")).weak());
            return;
        }
        let row = ui.text_style_height(&egui::TextStyle::Body);
        ScrollArea::vertical()
            .id_salt("tagging-waiting")
            .auto_shrink([false, true])
            .show_rows(ui, row, waiting.len(), |ui, rows| {
                for &id in &waiting[rows] {
                    ui.add(egui::Label::new(self.track_label(id)).truncate());
                }
            });
    }

    fn results_column(&mut self, ui: &mut Ui) {
        let counts = self.retag_counts();
        let filling = self.retag.fill.is_some();
        let reviewing = !filling && self.retag.review.is_some();
        let (mut review, mut fill) = (false, false);
        let label = review_label(counts.review);
        ui.horizontal(|ui| {
            review = ui
                .add_enabled(
                    counts.review > 0 || reviewing,
                    toolkit::Button::icon_text(Icon::Tag, &label).lit(reviewing),
                )
                .on_hover_text(tr("The tracks with no sure match: pick the release each is on."))
                .clicked();
            fill = ui
                .add(toolkit::Button::icon_text(Icon::Wand, "Fill Tags…").lit(filling))
                .on_hover_text(tr("Write Discogs' and Spotify's values into the empty fields of your tracks. Shows what will change first."))
                .clicked();
            ui.label(RichText::new(&counts.line).weak());
        });
        ui.add_space(6.0);
        if filling {
            self.fill_section(ui);
        } else if reviewing {
            self.review_section(ui);
        } else {
            ui.label(RichText::new(tr("Doubtful matches wait here for a review. Fill Tags shows what will change before anything is written.")).weak());
        }
        if review && !reviewing {
            self.open_review();
        }
        if fill {
            self.open_fill(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::list_ui_tests::{browser, click_text, context, frame};
    use super::super::retag::Menu;
    use super::super::{Source, TreeNode};
    use super::*;

    fn texts(b: &mut Browser, ctx: &egui::Context) -> Vec<String> {
        frame(b, ctx, Vec::new())
            .into_iter()
            .map(|(t, _)| t)
            .collect()
    }

    #[test]
    fn the_tagging_entry_shows_its_page_in_place_of_the_track_list() {
        let ctx = context();
        let mut b = browser();
        let drawn = frame(&mut b, &ctx, Vec::new());
        let y = |text: &str| {
            drawn
                .iter()
                .find(|(t, _)| t == text)
                .map_or_else(|| panic!("no {text} in {drawn:?}"), |(_, r)| r.top())
        };
        assert!(y("PLAYLISTS") < y("Tagging"), "near the end of the pane");
        assert!(y("TITLE") > 0.0, "the track list");
        click_text(&mut b, &ctx, "Tagging");
        assert!(b.tagging_page_shown());
        let page = texts(&mut b, &ctx);
        for shown in [
            "LOOKUPS",
            "WAITING  0",
            "Look Up Tracks",
            "Keys and Fields…",
        ] {
            assert!(page.iter().any(|t| t == shown), "{shown} in {page:?}");
        }
        assert!(
            page.iter().any(|t| t == "2 tracks have no answer yet."),
            "{page:?}"
        );
        assert!(!page.iter().any(|t| t == "TITLE"), "no track list");
        click_text(&mut b, &ctx, "◉  Collection");
        assert!(!b.tagging_page_shown(), "a list brings the tracks back");
        assert!(texts(&mut b, &ctx).iter().any(|t| t == "TITLE"));
    }

    #[test]
    fn a_hidden_tagging_entry_leaves_the_pane_and_its_page() {
        let ctx = context();
        let mut b = browser();
        b.retag_from_menu(Menu::Page);
        assert!(b.tagging_page_shown(), "the menu's entry opens the page");
        b.set_hidden_nodes(&[TreeNode::Tagging]);
        assert!(!b.tagging_page_shown());
        assert!(!texts(&mut b, &ctx).iter().any(|t| t == "Tagging"));
    }

    #[test]
    fn the_keys_link_asks_for_preferences_once() {
        let ctx = context();
        let mut b = browser();
        b.open_tagging_page();
        click_text(&mut b, &ctx, "Keys and Fields…");
        assert!(b.take_tagging_prefs());
        assert!(!b.take_tagging_prefs(), "asked once");
    }

    #[test]
    fn an_addon_page_or_a_list_closes_the_tagging_page() {
        let mut b = browser();
        b.open_tagging_page();
        b.show(Source::Collection);
        assert!(!b.tagging_page_shown());
        b.addon_page = Some(crate::addon::PageKey {
            addon: "probe".into(),
            page: "one".into(),
        });
        b.open_tagging_page();
        assert_eq!(b.addon_page, None, "one page at a time");
    }

    #[test]
    fn the_status_says_what_is_left_when_nothing_runs() {
        let counts = |unanswered| Counts {
            unanswered,
            ..Counts::default()
        };
        assert_eq!(
            status_line("", false, &counts(3)),
            "3 tracks have no answer yet."
        );
        assert_eq!(
            status_line("", false, &counts(1)),
            "1 track has no answer yet."
        );
        assert_eq!(
            status_line("", false, &counts(0)),
            "Every track with an artist and a title has an answer."
        );
        assert_eq!(
            status_line("2 / 9  A — B", false, &counts(5)),
            "2 / 9  A — B"
        );
        assert_eq!(
            status_line("2 / 9  A — B", true, &counts(5)),
            "Stopping after the current track…"
        );
    }
}
