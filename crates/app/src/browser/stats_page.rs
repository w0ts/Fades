//! Next's Matching Stats, in place of the matched list under Next's bar:
//! the Stats button opens it and, pressed again, shows the list again;
//! leaving Next, or hiding its cards, closes it.

use super::Browser;

/// Whether the Stats show: only in Next with its cards shown, once asked
/// for. Leaving Next or hiding the cards forgets the ask, so Next comes
/// back on its list.
fn stats_shows(matching: bool, cards: bool, asked: bool) -> bool {
    matching && cards && asked
}

impl Browser {
    pub fn stats_page_open(&self) -> bool {
        stats_shows(
            self.matching(),
            self.matches_bar_shown(),
            self.suggestions.matching.stats.open,
        )
    }

    /// At the start of a frame: no Stats once Next is left or its cards
    /// are hidden.
    pub(super) fn settle_stats_page(&mut self) {
        let cards = self.matches_bar_shown();
        let stats = &mut self.suggestions.matching.stats;
        stats.open = stats_shows(self.suggestions.open, cards, stats.open);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_shows_only_over_next_with_its_cards_once_asked_for() {
        assert!(stats_shows(true, true, true));
        assert!(!stats_shows(true, true, false));
        assert!(
            !stats_shows(false, true, true),
            "leaving Next leaves the page"
        );
        assert!(
            !stats_shows(true, false, true),
            "hiding the cards closes it"
        );
        assert!(!stats_shows(false, false, false));
    }

    #[test]
    fn hiding_the_cards_closes_the_stats_and_showing_them_keeps_the_list() {
        let mut b = Browser::with_library(
            fades_library::Library::open_in_memory().map_err(|e| e.to_string()),
        );
        b.open_matching();
        b.set_matches_bar(true);
        b.suggestions.matching.stats.open = true;
        assert!(b.stats_page_open());
        b.set_matches_bar(false);
        b.settle_stats_page();
        assert!(!b.stats_page_open());
        b.set_matches_bar(true);
        b.settle_stats_page();
        assert!(!b.stats_page_open(), "the cards again: the list");
    }

    #[test]
    fn leaving_next_closes_the_page_and_the_other_pages_take_its_place() {
        let mut b = Browser::with_library(
            fades_library::Library::open_in_memory().map_err(|e| e.to_string()),
        );
        b.open_matching();
        b.suggestions.matching.stats.open = true;
        assert!(b.stats_page_open());
        b.suggestions.matching.toggle_stats();
        assert!(!b.stats_page_open(), "the button again: the matches");
        assert!(b.matching(), "Next stays");
        b.suggestions.matching.stats.open = true;
        b.open_tagging_page();
        b.settle_stats_page();
        assert!(!b.stats_page_open());
        b.open_matching();
        assert!(!b.stats_page_open(), "Next comes back on its list");
        b.suggestions.matching.stats.open = true;
        b.toggle_matching();
        b.settle_stats_page();
        b.toggle_matching();
        assert!(!b.stats_page_open(), "Next again: its list");
        b.suggestions.matching.stats.open = true;
        b.open_editor_page();
        assert!(!b.stats_page_open(), "the Track Editor takes its place");
    }
}
