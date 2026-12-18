//! What a favorite slot holds, as the browser knows it: whether it is still
//! there, its name, whether it shows now, and what a click on it opens (the
//! same as a click on its row in the left pane).

use crate::favorites::Target;
use crate::i18n::tr;

use super::walk::{Fold, Group};
use super::{Browser, Page, Source, TreeNode, archive_groups, tree};

impl Browser {
    pub fn step_favorite(&mut self, step: i32) {
        use crate::favorites::{SLOTS, step as next};
        self.favorites.resize(SLOTS, String::new());
        let targets: Vec<Option<Source>> = (0..SLOTS)
            .map(|slot| self.favorite_source(&self.favorites[slot]))
            .collect();
        let shown = targets
            .iter()
            .position(|t| t.as_ref() == Some(&self.source));
        let filled: Vec<bool> = targets.iter().map(Option::is_some).collect();
        if let Some(slot) = next(shown, step, &filled) {
            let slot = self.favorites[slot].clone();
            self.show_favorite(&slot);
        }
    }

    /// Shows the favourite in `slot`, when that slot holds one.
    pub fn show_favorite_slot(&mut self, slot: usize) {
        if let Some(favorite) = self.favorites.get(slot).filter(|f| !f.is_empty()).cloned() {
            self.show_favorite(&favorite);
        }
    }

    /// The favorite in `slot`, while what it names is still there.
    pub(super) fn favorite(&self, slot: &str) -> Option<Target> {
        let target = crate::favorites::resolve(&self.nodes, slot)?;
        let exists = match &target {
            Target::Archive(id) => self.histories.iter().any(|h| h.id == *id),
            Target::Set(id) => {
                self.shown(TreeNode::SampleSets) && self.sets.iter().any(|s| s.id == *id)
            }
            Target::Loops => self.shown(TreeNode::Loops),
            Target::External { library, .. } => self.outside_by_key(library).is_some(),
            Target::Page(page) => self.page_exists(page),
            Target::SampleSets => self.shown(TreeNode::SampleSets),
            Target::CollectionOf(id) => self.collection_index(id).is_some(),
            Target::GuestCollection(name) => self.guest_collection(name).is_some(),
            Target::Remote { device, list } => self.remote_name(device, list.as_deref()).is_some(),
            Target::Addon(key) => crate::addon::list_entry(key).is_some(),
            _ => true,
        };
        exists.then_some(target)
    }

    /// Whether `page`'s entry is in the pane.
    fn page_exists(&self, page: &Page) -> bool {
        match page {
            Page::Addon(key) => crate::addon::page(key).is_some_and(|p| p.lists.is_none()),
            other => self.shown(other.item()),
        }
    }

    fn collection_index(&self, id: &str) -> Option<usize> {
        self.collections.list.list().iter().position(|c| c.id == id)
    }

    /// A guest drive under Collection, by its volume name: its label and
    /// whether its tracks are in the list.
    fn guest_collection(&self, name: &str) -> Option<(String, bool)> {
        self.collection_guests()
            .into_iter()
            .find(|(_, _, n, _)| n == name)
            .map(|(_, label, _, on)| (label, on))
    }

    /// A favorite that opens no list of its own: a page, a fold, a
    /// collection switched on or off.
    pub(super) fn favorite_fixed(&self, slot: &str) -> bool {
        matches!(
            self.favorite(slot),
            Some(
                Target::Page(_)
                    | Target::SampleSets
                    | Target::CollectionOf(_)
                    | Target::GuestCollection(_)
            )
        )
    }

    pub(super) fn favorite_source(&self, slot: &str) -> Option<Source> {
        Some(match self.favorite(slot)? {
            Target::Collection | Target::Search(_) => Source::Collection,
            Target::History => Source::History(self.current_history?),
            Target::Recordings => Source::Recordings,
            Target::Loops => Source::Loops,
            // Not lists of their own: `show_favorite` opens them.
            Target::Next
            | Target::Page(_)
            | Target::SampleSets
            | Target::CollectionOf(_)
            | Target::GuestCollection(_) => return None,
            Target::Node(id) => Source::Node(id),
            Target::Archive(id) => Source::History(id),
            Target::Set(id) => Source::Set(id),
            Target::Folder(dir) => Source::Folder(dir),
            Target::External { library, at, .. } => {
                Source::External(self.outside_by_key(&library)?, at)
            }
            Target::Remote { device, list } => Source::Remote(device, list),
            Target::Addon(key) => Source::Addon(key),
        })
    }

    pub(super) fn favorite_slot(&self, source: &Source) -> Option<String> {
        let target = match source {
            Source::Collection => Target::Collection,
            Source::History(id) if Some(*id) == self.current_history => Target::History,
            Source::History(id) => Target::Archive(*id),
            Source::Recordings => Target::Recordings,
            Source::Loops => Target::Loops,
            Source::Node(id) => Target::Node(*id),
            Source::Set(id) => Target::Set(*id),
            Source::Folder(dir) => Target::Folder(dir.clone()),
            Source::External(kind, at) => Target::External {
                library: self.outside_key(*kind)?,
                at: at.clone(),
                name: self.outside_name(*kind, at)?,
            },
            Source::Remote(device, list) => Target::Remote {
                device: device.clone(),
                list: list.clone(),
            },
            Source::Addon(key) => Target::Addon(key.clone()),
        };
        crate::favorites::encode(&self.nodes, &target)
    }

    /// The slot for what the pane shows now: its page, or its list.
    pub(super) fn shown_slot(&self) -> Option<String> {
        match self.open_page() {
            Some(page) => crate::favorites::encode(&self.nodes, &Target::Page(page)),
            None => self.favorite_slot(&self.source),
        }
    }

    pub(super) fn favorite_label(&self, slot: &str) -> String {
        let Some(target) = self.favorite(slot) else {
            return String::new();
        };
        match target {
            Target::Collection => "Collections".to_owned(),
            Target::History => "History".to_owned(),
            Target::Recordings => "Recordings".to_owned(),
            Target::Loops => "Loops".to_owned(),
            Target::Next => "✨ Next".to_owned(),
            Target::Node(id) => self
                .nodes
                .iter()
                .find(|n| n.id == id)
                .map_or_else(String::new, |n| n.name.clone()),
            Target::Archive(id) => self
                .histories
                .iter()
                .find(|h| h.id == id)
                .map_or_else(String::new, |h| {
                    archive_groups::display_name(&h.name, tree::archive_year())
                }),
            Target::Set(id) => self
                .sets
                .iter()
                .find(|s| s.id == id)
                .map_or_else(String::new, |s| s.set.title.clone()),
            Target::Folder(dir) => dir.file_name().map_or_else(
                || dir.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            ),
            Target::Search(text) => format!("🔍 {text}"),
            Target::External { name, .. } => name,
            Target::Page(page) => page_label(&page),
            Target::SampleSets => tr("All Sample Sets").to_owned(),
            Target::CollectionOf(id) => self
                .collection_index(&id)
                .and_then(|i| self.collections.list.list().get(i))
                .map_or_else(String::new, |c| c.name.clone()),
            Target::GuestCollection(name) => self
                .guest_collection(&name)
                .map_or_else(String::new, |(label, _)| label),
            Target::Remote { device, list } => self
                .remote_name(&device, list.as_deref())
                .unwrap_or_default(),
            Target::Addon(key) => {
                crate::addon::list_entry(&key).map_or_else(String::new, |l| l.name)
            }
        }
    }

    /// Whether a favorite is the suggestions (Next).
    pub(super) fn favorite_is_next(&self, slot: &str) -> bool {
        self.favorite(slot) == Some(Target::Next)
    }

    /// Whether what the favorite opens shows now: its page, its fold open,
    /// its collection on; for a list, that list (and for a kept search also
    /// that search) with no page over it.
    pub(super) fn favorite_shown(&self, slot: &str) -> bool {
        if self.favorite_is_next(slot) {
            return self.suggestions.open;
        }
        let search_ok = match self.favorite(slot) {
            Some(Target::Search(text)) => self.search.trim() == text,
            Some(Target::Collection) => self.search.trim().is_empty(),
            Some(Target::Page(page)) => return self.open_page() == Some(page),
            Some(Target::SampleSets) => {
                return self.is_open(&Fold::Group(Group::SampleSets));
            }
            Some(Target::CollectionOf(id)) => {
                return self
                    .collection_index(&id)
                    .is_some_and(|i| self.collections.list.is_active(i));
            }
            Some(Target::GuestCollection(name)) => {
                return self.guest_collection(&name).is_some_and(|(_, on)| on);
            }
            _ => true,
        };
        search_ok
            && self.open_page().is_none()
            && self.favorite_source(slot).as_ref() == Some(&self.source)
    }

    pub(super) fn show_favorite(&mut self, slot: &str) {
        match self.favorite(slot) {
            Some(Target::Next) => {
                if !self.suggestions.open {
                    self.addon_page = None;
                    self.retag.page = false;
                    self.dupes.page = false;
                    self.list_page = None;
                    self.close_editor_page();
                    self.toggle_matching();
                }
                return;
            }
            Some(Target::Search(text)) => {
                self.search = text;
                self.show(Source::Collection);
                return;
            }
            Some(Target::Page(page)) => {
                self.open_stop_page(page);
                return;
            }
            Some(Target::SampleSets) => {
                let fold = Fold::Group(Group::SampleSets);
                let open = !self.is_open(&fold);
                self.folds.insert(fold.clone(), open);
                self.toggled = Some(fold);
                return;
            }
            Some(Target::CollectionOf(id)) => {
                if let Some(index) = self.collection_index(&id) {
                    let toggle = crate::collections::CollectionAction::Toggle(index);
                    self.choose_row(super::collections_tree::RowAction::Collection(toggle));
                }
                return;
            }
            Some(Target::GuestCollection(name)) => {
                if let Some((_, on)) = self.guest_collection(&name) {
                    self.choose_row(super::collections_tree::RowAction::Guest(name, !on));
                }
                return;
            }
            _ => {}
        }
        match self.favorite_source(slot) {
            Some(Source::External(kind, at)) => self.open_outside(kind, at),
            Some(source) => self.show(source),
            None => {}
        }
    }
}

/// A page's name, as its entry in the pane reads.
fn page_label(page: &Page) -> String {
    match page {
        Page::Tagging => tr("Tagging").to_owned(),
        Page::Duplicates => tr("Duplicates").to_owned(),
        Page::Sets => tr("Sets").to_owned(),
        Page::Trash => tr("Trash").to_owned(),
        Page::Editor => tr("Track Editor").to_owned(),
        Page::Addon(key) => crate::addon::page(key).map_or_else(String::new, |p| p.title),
    }
}
