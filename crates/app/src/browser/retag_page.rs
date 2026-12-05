//! The Tagging page, shown in place of the track list: a header, a toolbar
//! with the lookup's run switch and the way to the keys, then three tabs. LOOKUPS
//! explains the lookups and lists the tracks waiting for one, REVIEW lets
//! the user pick the release of the doubtful matches, FILL shows what the
//! lookups would write before anything is written. The status line sits at
//! the bottom.

use eframe::egui::{self, ScrollArea, Ui};

use super::Browser;
use super::retag::Counts;
use crate::i18n::tr;
use crate::toolkit::tabs::{self, Tab};
use crate::toolkit::{Button, Icon, page, popup};
use crate::widgets;

/// What the Tagging page shows under its tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum TaggingTab {
    #[default]
    Lookups,
    Review,
    Fill,
}

/// The line at the bottom of the page: the run's progress, or what is left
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

/// The header's caption: what the lookup does now.
fn header_status(running: bool, stopping: bool) -> &'static str {
    match (running, stopping) {
        (true, true) => "Stopping",
        (true, false) => "Looking up",
        (false, _) => "",
    }
}

/// The tabs, with the review's and the fill's counts.
fn tagging_tabs(counts: &Counts, fill: Option<usize>, running: bool) -> Vec<Tab<TaggingTab>> {
    vec![
        Tab::new(TaggingTab::Lookups, "Lookups").running(running),
        Tab::new(TaggingTab::Review, "Review")
            .waiting(counts.review)
            .hint("The tracks with no sure match: pick the release each is on."),
        Tab::new(TaggingTab::Fill, "Fill")
            .waiting(fill.unwrap_or(0))
            .hint("What the lookups would write into the empty fields of your tracks, before anything is written."),
    ]
}

impl Browser {
    /// The page in the place of the track list.
    pub(super) fn tagging_page(&mut self, ui: &mut Ui) {
        let counts = self.retag_counts();
        let progress = self.retag.job.as_ref().map(|j| j.progress.clone());
        let stopping = self
            .retag
            .job
            .as_ref()
            .is_some_and(crate::retag::jobs::Job::stopping);
        self.tagging_header(ui, progress.is_some(), stopping);
        let fill = self.retag.fill.as_ref().map(Vec::len);
        let strip = tagging_tabs(&counts, fill, progress.is_some());
        let before = self.retag.tab;
        tabs::tabs(ui, &strip, &mut self.retag.tab);
        if self.retag.tab != before {
            self.tagging_tab_opened();
        }
        page::progress_line(
            ui,
            progress.as_ref().map(|(done, total, _)| (*done, *total)),
        );
        page::content(ui, |ui| match self.retag.tab {
            TaggingTab::Lookups => self.lookups_tab(ui, &counts),
            TaggingTab::Review => self.review_tab(ui),
            TaggingTab::Fill => self.fill_tab(ui),
        });
        let mut line = status_line(&self.retag.status, stopping, &counts);
        if progress.is_some() {
            line = format!("{line}   ·   {} {}", tr("Rate:"), self.retag.rate);
        }
        page::footer(ui, &line, false, |_| {});
    }

    /// The title, then a toolbar from the left: the lookup's option, its
    /// run switch and the way to the keys, near the title on a wide window.
    fn tagging_header(&mut self, ui: &mut Ui, running: bool, stopping: bool) {
        let (mut run, mut keys) = (false, false);
        page::header(ui, "Tagging", header_status(running, stopping), |_| {});
        page::toolbar(
            ui,
            |ui| {
                widgets::check(ui, &mut self.retag.again, "Look up again").on_hover_text(tr(
                    "Ask Discogs again about every track, not only the ones without an answer. Releases you picked by hand in the review are kept.",
                ));
                let hint = if running {
                    "Stop after the current track. The tracks waiting are not asked about."
                } else {
                    "Ask Discogs (and Spotify, when its key is set) about every track Discogs has no answer for yet."
                };
                run = ui
                    .add_enabled(
                        !stopping,
                        Button::icon_text(Icon::Magnifier, "Look Up Tracks").lit(running),
                    )
                    .on_hover_text(tr(hint))
                    .clicked();
                keys = ui
                    .add(Button::icon_text(Icon::Sliders, "Keys and Fields…"))
                    .on_hover_text(tr("Preferences ▸ Library ▸ Tagging: the Discogs token, the Spotify key, and which value fills which field."))
                    .clicked();
            },
            |_| {},
        );
        match (run, running) {
            (true, true) => self.stop_lookup(),
            (true, false) => self.look_up_pending(),
            (false, _) => {}
        }
        if keys {
            self.ask_tagging_prefs();
        }
    }

    /// A tab was clicked: the review and the fill are made when first shown.
    fn tagging_tab_opened(&mut self) {
        match self.retag.tab {
            TaggingTab::Review if self.retag.review.is_none() => {
                self.load_review();
            }
            TaggingTab::Fill if self.retag.fill.is_none() => {
                self.retag.fill = Some(self.fill_plan(None));
            }
            TaggingTab::Lookups | TaggingTab::Review | TaggingTab::Fill => {}
        }
    }

    fn lookups_tab(&mut self, ui: &mut Ui, counts: &Counts) {
        ui.add_space(6.0);
        popup::hint(
            ui,
            "Look your tracks up on Discogs (genre, style, label, catalog number, release date) and on Spotify (album, release date, label; only with your Spotify key). Sure matches are kept; doubtful ones wait for a review. Fill then fills the empty fields of your tracks.",
        );
        popup::hint(
            ui,
            "Fades uses the Discogs API but is not affiliated with, sponsored or endorsed by Discogs.",
        );
        ui.add_space(4.0);
        widgets::caption(ui, &counts.line);
        ui.add_space(8.0);
        self.waiting_list(ui);
    }

    /// The tracks waiting for a lookup, in the order they will be asked.
    fn waiting_list(&self, ui: &mut Ui) {
        let waiting = self.retag_waiting();
        widgets::heading(ui, &format!("{}  {}", tr("WAITING"), waiting.len()));
        if waiting.is_empty() {
            page::empty(
                ui,
                Icon::Magnifier,
                "No track waits for a lookup. Look Up in the track list's Tagging menu asks about the tracks selected.",
                None,
            );
            return;
        }
        let row = ui.text_style_height(&egui::TextStyle::Body);
        ScrollArea::vertical()
            .id_salt("tagging-waiting")
            .auto_shrink([false, false])
            .show_rows(ui, row, waiting.len(), |ui, rows| {
                for &id in &waiting[rows] {
                    ui.add(egui::Label::new(self.track_label(id)).truncate());
                }
            });
    }

    fn review_tab(&mut self, ui: &mut Ui) {
        if self
            .retag
            .review
            .as_ref()
            .is_none_or(|r| r.items.is_empty())
        {
            if page::empty(
                ui,
                Icon::Tag,
                "Nothing is waiting for a review.",
                Some("Check Again"),
            ) {
                self.retag.review = None;
                self.load_review();
            }
            return;
        }
        self.review_section(ui);
    }

    fn fill_tab(&mut self, ui: &mut Ui) {
        if self.retag.fill.as_ref().is_none_or(Vec::is_empty) {
            if page::empty(
                ui,
                Icon::Wand,
                "Nothing to fill: the looked-up tracks have nothing to add.",
                Some("Check Again"),
            ) {
                self.retag.fill = Some(self.fill_plan(None));
            }
            return;
        }
        self.fill_section(ui);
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
            "REVIEW",
            "FILL",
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
    fn a_click_on_a_tab_switches_the_tagging_view() {
        let ctx = context();
        let mut b = browser();
        b.open_tagging_page();
        frame(&mut b, &ctx, Vec::new());
        click_text(&mut b, &ctx, "FILL");
        assert_eq!(b.retag.tab, TaggingTab::Fill);
        assert_eq!(b.retag_fill_shown(), Some(0), "the plan is made on the tab");
        assert!(
            texts(&mut b, &ctx)
                .iter()
                .any(|t| t == "Nothing to fill: the looked-up tracks have nothing to add."),
            "an empty plan shows the empty state"
        );
        click_text(&mut b, &ctx, "REVIEW");
        assert_eq!(b.retag.tab, TaggingTab::Review);
        click_text(&mut b, &ctx, "LOOKUPS");
        assert_eq!(b.retag.tab, TaggingTab::Lookups);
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

    #[test]
    fn the_header_says_what_the_lookup_does() {
        assert_eq!(header_status(false, false), "");
        assert_eq!(header_status(true, false), "Looking up");
        assert_eq!(header_status(true, true), "Stopping");
        let counts = Counts {
            review: 3,
            ..Counts::default()
        };
        let strip = tagging_tabs(&counts, Some(0), false);
        assert_eq!(strip[1].count, Some(tabs::Count::Waiting(3)));
        assert_eq!(strip[2].count, None, "nothing to fill, no count");
    }
}
