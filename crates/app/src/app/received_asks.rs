//! The one question about received music: which collection someone
//! else's music goes into, when none was picked for them (or it is gone).
//! Nothing is asked about the own devices' music: it goes into the
//! collection with the same identity, in its folder (`received::
//! destination`). One at a time, after the other Fades Sync questions;
//! Later sets one aside until Fades restarts. The accept popups use the same
//! choice (`collection_choice`).

use std::collections::BTreeSet;
use std::path::PathBuf;

use eframe::egui::{Context, Id, Ui};

use crate::App;
use crate::collections::{Collection, Collections};
use crate::i18n::tr;
use crate::received::answer::{self, Answer};
use crate::received::destination;
use crate::received::sweep::Need;
use crate::toolkit::Space;
use crate::toolkit::popup::{self, Answer as Pressed, Popup};

/// The collection picked in a choice: the one named `last` when it still
/// exists, else the first.
pub(crate) fn preselected(collections: &Collections, last: Option<&str>) -> String {
    last.and_then(|name| collections.index_of(name))
        .or((!collections.list().is_empty()).then_some(0))
        .map_or_else(String::new, |i| collections.list()[i].name.clone())
}

/// A radio per collection here.
pub(crate) fn collection_choice(ui: &mut Ui, collections: &Collections, chosen: &mut String) {
    for c in collections.list() {
        crate::widgets::radio(ui, chosen, c.name.clone(), c.name.clone());
    }
}

/// The folder a collection receives into: its own, or, with none, the one
/// named after it in the default folder.
pub(crate) fn resolved(c: &Collection) -> PathBuf {
    destination::destination(c)
        .unwrap_or_else(|| destination::default_folder(&destination::default_root(), &c.name))
}

fn question(need: &Need) -> String {
    match need {
        Need::Person { name, .. } => format!(
            "{} {name}. {}",
            tr("Music arrived from"),
            tr("Which collection should it go into?")
        ),
    }
}

impl App {
    /// Asks the first open question about received music.
    pub(super) fn ask_received(&mut self, ctx: &Context) {
        let later_id = Id::unique("received-later");
        let later: BTreeSet<Need> = ctx.data(|d| d.get_temp(later_id)).unwrap_or_default();
        let need = self
            .sync
            .borrow()
            .received_needs()
            .find(|n| !later.contains(n))
            .cloned();
        let id = Id::unique("received-ask");
        let Some(need) = need else {
            ctx.data_mut(|d| d.remove::<(Need, String)>(id));
            return;
        };
        let collections = self.settings.collections.clone();
        let mut chosen = match ctx.data(|d| d.get_temp::<(Need, String)>(id)) {
            Some((asked, chosen)) if asked == need => chosen,
            _ => self.start_picking(&need),
        };
        let pressed = Popup::new("received-ask", "Received music")
            .escape(false)
            .cancel("Later")
            .primary("OK")
            .enabled(collections.index_of(&chosen).is_some())
            .show(ctx, |ui| {
                popup::lead(ui, &question(&need));
                ui.add_space(Space::M);
                collection_choice(ui, &collections, &mut chosen);
            })
            .answer;
        ctx.data_mut(|d| d.insert_temp(id, (need.clone(), chosen.clone())));
        match pressed {
            None => {}
            Some(Pressed::Cancel) => {
                let mut later = later;
                later.insert(need);
                ctx.data_mut(|d| d.insert_temp(later_id, later));
            }
            Some(_) => self.answer_received(&need, &Answer::Collection(chosen)),
        }
    }

    fn start_picking(&self, need: &Need) -> String {
        let Need::Person { id, .. } = need;
        let last = self
            .settings
            .fades_sync
            .guests
            .iter()
            .find(|g| &g.id == id)
            .map(|g| g.collection.as_str());
        preselected(&self.settings.collections, last)
    }

    /// Saves an answer: the Fades Sync settings it changes; the next sweep
    /// places what waited for it.
    pub(super) fn answer_received(&mut self, need: &Need, answer: &Answer) {
        let Some(sync) = answer::answered(
            &self.settings.collections,
            &self.settings.fades_sync,
            need,
            answer,
        ) else {
            return;
        };
        self.settings.fades_sync = sync;
        self.sync.borrow_mut().place_soon();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_collection_is_preselected_while_it_exists() {
        let c = Collections::from_folders(vec![PathBuf::from("/m")])
            .created("Friends")
            .expect("created");
        assert_eq!(preselected(&c, Some("friends")), "Friends");
        assert_eq!(preselected(&c, Some("Gone")), c.list()[0].name);
        assert_eq!(preselected(&c, None), c.list()[0].name);
    }

    #[test]
    fn a_collection_without_folder_receives_in_the_default_folder() {
        let c = Collections::from_folders(vec![PathBuf::from("/m")])
            .created("Friends")
            .expect("created");
        assert_eq!(resolved(&c.list()[0]), PathBuf::from("/m"));
        assert_eq!(
            resolved(&c.list()[1]),
            destination::default_root().join("Friends")
        );
    }
}
