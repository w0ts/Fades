//! The one entry of the left pane that shows as selected. The pages (Track
//! Editor, Tagging, Duplicates, Sets, Trash, an add-on's) and the Next list each replace the track
//! list, so while one is open only its own entry is lit and no source row
//! is; every row asks here instead of working it out itself.

use super::{Browser, ListPage, Source};

/// What the pane lights; the later a variant, the stronger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Lit {
    /// The row of the current source.
    Source,
    Next,
    /// The add-on page that is open.
    Addon,
    Tagging,
    Duplicates,
    /// The Sets page: the recorded sets.
    Sets,
    /// The Trash page.
    Trash,
    /// The Overbridge snapshots in the right pane.
    Snapshots,
    Editor,
}

/// The single lit entry, from what is open in place of the track list. When
/// several are (normally not: opening one closes the others) the strongest
/// wins.
pub(super) fn lit(open: &[Lit]) -> Lit {
    open.iter().copied().max().unwrap_or(Lit::Source)
}

impl Browser {
    pub(super) fn lit(&self) -> Lit {
        let open = [
            (self.suggestions.open, Lit::Next),
            (self.addon_page.is_some(), Lit::Addon),
            (self.retag.page, Lit::Tagging),
            (self.dupes.page, Lit::Duplicates),
            (self.list_page == Some(ListPage::Sets), Lit::Sets),
            (self.list_page == Some(ListPage::Trash), Lit::Trash),
            (self.list_page == Some(ListPage::Snapshots), Lit::Snapshots),
            (self.editor_page_open(), Lit::Editor),
        ];
        let open: Vec<Lit> = open.iter().filter(|o| o.0).map(|o| o.1).collect();
        lit(&open)
    }

    /// The source whose row is lit: none while a page or Next is open.
    pub(super) fn lit_source(&self) -> Option<&Source> {
        (self.lit() == Lit::Source).then_some(&self.source)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_state_lights_exactly_one_entry() {
        let pages = [
            Lit::Next,
            Lit::Addon,
            Lit::Tagging,
            Lit::Duplicates,
            Lit::Sets,
            Lit::Trash,
            Lit::Snapshots,
            Lit::Editor,
        ];
        for bits in 0..=255u8 {
            let open: Vec<Lit> = (0..8)
                .filter(|n| bits & (1 << n) != 0)
                .map(|n| pages[n])
                .collect();
            let expected = open.last().copied().unwrap_or(Lit::Source);
            assert_eq!(lit(&open), expected, "{bits:08b}");
        }
    }

    #[test]
    fn nothing_open_lights_the_source_and_next_lights_only_itself() {
        assert_eq!(lit(&[]), Lit::Source);
        assert_eq!(lit(&[Lit::Next]), Lit::Next);
    }
}
