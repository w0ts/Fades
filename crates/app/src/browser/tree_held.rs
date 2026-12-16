//! Which top-level items of the left pane hold something: an item that
//! only lists what was made or played hides while it holds nothing, and
//! comes back in its place (the saved order keeps hidden items) once it
//! does. GUESTS, RECEIVED, COMPUTERS, DJ SOFTWARE, LIBRARY XML, the music
//! app's library and the add-ons' pages hide themselves in their own
//! drawing when there is nothing to show.

use super::{Browser, ListPage, Source, TreeNode};

/// The items that hide while they hold nothing.
pub const HIDE_EMPTY: [TreeNode; 7] = [
    TreeNode::Recordings,
    TreeNode::Loops,
    TreeNode::Sets,
    TreeNode::SampleSets,
    TreeNode::History,
    TreeNode::Archive,
    TreeNode::Trash,
];

/// Whether `item` has something to show, `filled` being the items of
/// [`HIDE_EMPTY`] that hold something. The tool pages, the collections,
/// PLAYLISTS (where a first playlist is made) and the music folders always
/// do.
pub fn holds(item: TreeNode, filled: &[TreeNode]) -> bool {
    !HIDE_EMPTY.contains(&item) || filled.contains(&item)
}

impl Browser {
    /// Whether Recordings and Loops hold tracks, read again (after the
    /// library changed).
    pub(super) fn note_lists_held(&mut self) {
        let Ok(lib) = &self.lib else {
            return;
        };
        let filled = |list: Option<i64>| {
            list.is_some_and(|l| lib.node_tracks(l).is_ok_and(|t| !t.is_empty()))
        };
        self.lists_held = (filled(self.recordings), filled(self.loops));
    }

    /// Whether top-level `item` shows for what it holds. An empty item
    /// still shows while its list is the one shown (a favorite opened it,
    /// or its last track was just removed), and Loops while a loop is
    /// dragged, to take it.
    pub(super) fn item_holds(&self, item: TreeNode) -> bool {
        let history = self.current_history.is_some() || !self.histories.is_empty();
        let filled = [
            (TreeNode::Recordings, self.lists_held.0),
            (TreeNode::Loops, self.lists_held.1 || self.loop_dragged()),
            (TreeNode::Sets, !self.performance_sets.is_empty()),
            (TreeNode::SampleSets, !self.sets.is_empty()),
            (TreeNode::History, history),
            (TreeNode::Archive, history),
            (TreeNode::Trash, !self.trash.listing.items.is_empty()),
        ];
        let filled: Vec<TreeNode> = filled
            .into_iter()
            .filter_map(|(item, full)| full.then_some(item))
            .collect();
        let open = match item {
            TreeNode::Sets => self.list_page == Some(ListPage::Sets),
            TreeNode::Trash => self.list_page == Some(ListPage::Trash),
            TreeNode::History => matches!(self.source, Source::History(_)),
            _ => TreeNode::of(&self.source) == Some(item),
        };
        open || holds(item, &filled)
    }

    fn loop_dragged(&self) -> bool {
        self.ctx.as_ref().is_some_and(|ctx| {
            eframe::egui::DragAndDrop::has_payload_of_type::<crate::sample_view::LoopDrag>(ctx)
        })
    }
}

/// Something in each item that hides while empty, for the tests that
/// draw or walk the whole pane: a recording, a loop, a sample set, a set
/// and a session in History.
#[cfg(test)]
impl Browser {
    pub(crate) fn fill_empty_items(&mut self) {
        use std::path::PathBuf;
        self.add_recordings(&[PathBuf::from("/fill/Take.wav")]);
        self.add_sample(&PathBuf::from("/fill/Beat.wav"), 120.0, 2.0, None);
        let kit = fades_formats::nml::SampleSet {
            title: "Kit".to_owned(),
            ..fades_formats::nml::SampleSet::default()
        };
        if let Ok(lib) = &mut self.lib {
            lib.save_sample_set(None, &kit, &[]).expect("a sample set");
        }
        self.set_performance_sets(vec![super::SetListing {
            path: PathBuf::from("/fill/Set.fset"),
            title: "Set".to_owned(),
            length_s: 60.0,
            tracks: 1,
            missing: 0,
        }]);
        self.current_history.get_or_insert(1);
        self.refresh();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use TreeNode as N;

    const LISTS: [N; 6] = [
        N::Recordings,
        N::Loops,
        N::Sets,
        N::SampleSets,
        N::History,
        N::Trash,
    ];

    #[test]
    fn the_lists_of_what_was_made_or_played_hide_while_empty() {
        for item in LISTS {
            assert!(!holds(item, &[]), "{item:?} hides while empty");
            assert!(
                holds(item, &LISTS),
                "{item:?} shows once it holds something"
            );
        }
    }

    #[test]
    fn each_item_answers_for_its_own_contents() {
        assert!(holds(N::Loops, &[N::Loops]));
        assert!(!holds(N::Recordings, &[N::Loops]));
        assert!(!holds(N::Sets, &[N::Loops]));
    }

    #[test]
    fn the_pages_collections_playlists_and_folders_always_show() {
        for item in [
            N::Next,
            N::Collections,
            N::Playlists,
            N::Folders,
            N::Tagging,
            N::Duplicates,
            N::TrackEditor,
        ] {
            assert!(holds(item, &[]), "{item:?} always shows");
        }
    }
}
