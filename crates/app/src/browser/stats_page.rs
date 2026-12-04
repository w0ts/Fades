//! Next's Matching Stats, in place of the matched list under Next's bar:
//! the Stats button opens it and, pressed again, shows the list again;
//! leaving Next closes it.

use super::Browser;

/// Whether the Stats show: only in Next, once asked for. Leaving Next
/// forgets the ask, so Next comes back on its list.
fn stats_shows(matching: bool, asked: bool) -> bool {
    matching && asked
}

impl Browser {
    pub fn stats_page_open(&self) -> bool {
        stats_shows(self.matching(), self.suggestions.matching.stats.open)
    }

    /// At the start of a frame: no Stats once Next is left.
    pub(super) fn settle_stats_page(&mut self) {
        let stats = &mut self.suggestions.matching.stats;
        stats.open = stats_shows(self.suggestions.open, stats.open);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_shows_only_over_next_once_asked_for() {
        assert!(stats_shows(true, true));
        assert!(!stats_shows(true, false));
        assert!(!stats_shows(false, true), "leaving Next leaves the page");
        assert!(!stats_shows(false, false));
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
