//! The questions about received music: where a collection receives (when
//! it has several folders and none marked), which collection here an own
//! device's collection goes into, which collection someone's music goes
//! into, and whether to follow a rename. One at a time, after the other
//! Fades Sync questions; Later sets one aside until Fades restarts. The
//! accept popups use the same choices (`collection_choice`,
//! `folder_choice`).

use std::collections::BTreeSet;
use std::path::PathBuf;

use eframe::egui::{Context, Id, Ui};

use crate::App;
use crate::collections::{Collection, Collections};
use crate::i18n::tr;
use crate::received::answer::{self, Answer};
use crate::received::destination::{self, SHARED, SYNCED, Where};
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

/// The folder collection `c` receives into when it asks: one of its
/// folders, a folder `sub` made inside one, or another folder picked
/// (which joins the collection).
pub(crate) fn folder_choice(
    ui: &mut Ui,
    id: Id,
    c: &Collection,
    sub: &str,
    chosen: &mut Option<PathBuf>,
) {
    for folder in destination::choices(c, sub) {
        let label = folder.display().to_string();
        crate::widgets::radio(ui, chosen, Some(folder), label);
    }
    if let Some(own) = chosen.clone()
        && !destination::choices(c, sub).contains(&own)
    {
        let label = own.display().to_string();
        crate::widgets::radio(ui, chosen, Some(own), label);
    }
    ui.add_space(Space::S);
    let button = ui.add(crate::toolkit::Button::new(tr("Choose another folder…")));
    let start = c.folders.first().cloned().unwrap_or_default();
    if let Some(picked) = crate::dialog::ask(id.with("pick"), button.clicked(), move || {
        crate::native_dialog::FileDialog::new()
            .set_directory(start)
            .pick_folder()
    }) {
        *chosen = Some(picked);
    }
}

/// The folder a collection receives into, when it is decided; `chosen`
/// when it asks.
pub(crate) fn resolved(c: &Collection, chosen: Option<&PathBuf>) -> Option<PathBuf> {
    match destination::destination(c) {
        Where::Folder(folder) => Some(folder),
        Where::Ask => chosen.cloned(),
    }
}

/// What the open question shows: the need and what is picked so far.
#[derive(Clone, Default)]
struct Picking {
    need: Option<Need>,
    collection: String,
    folder: Option<PathBuf>,
}

fn question(need: &Need) -> String {
    match need {
        Need::Destination { collection, own } => format!(
            "{} “{collection}”. {}",
            tr("Music arrived for the collection"),
            if *own {
                tr("Which of its folders should music from your devices go into?")
            } else {
                tr("Which of its folders should music shared with you go into?")
            }
        ),
        Need::Pairing { name, theirs, .. } => format!(
            "{name} {} “{theirs}”. {}",
            tr("sends music of its collection"),
            tr("Which collection here should it go into?")
        ),
        Need::Person { name, .. } => format!(
            "{} {name}. {}",
            tr("Music arrived from"),
            tr("Which collection should it go into?")
        ),
        Need::Rename { name, old, new, .. } => format!(
            "{name} {} “{old}” {} “{new}”. {}",
            tr("renamed its collection"),
            tr("to"),
            tr("Rename the collection it goes into here too?")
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
            .iter()
            .find(|n| !later.contains(n))
            .cloned();
        let id = Id::unique("received-ask");
        let Some(need) = need else {
            ctx.data_mut(|d| d.remove::<Picking>(id));
            return;
        };
        let mut picking: Picking = ctx.data(|d| d.get_temp(id)).unwrap_or_default();
        if picking.need.as_ref() != Some(&need) {
            picking = self.start_picking(&need);
        }
        let collections = self.settings.collections.clone();
        let (popup, ready) = received_popup(&need, &picking, &collections);
        let pressed = popup
            .enabled(ready)
            .show(ctx, |ui| {
                received_body(ui, id, &need, &mut picking, &collections);
            })
            .answer;
        let answer = match (&need, pressed) {
            (_, None) => None,
            (_, Some(Pressed::Cancel)) => {
                let mut later = later;
                later.insert(need.clone());
                ctx.data_mut(|d| d.insert_temp(later_id, later));
                None
            }
            (Need::Rename { .. }, Some(Pressed::Primary)) => Some(Answer::RenameHere),
            (Need::Rename { .. }, Some(Pressed::Extra(_))) => Some(Answer::KeepName),
            (Need::Destination { .. }, Some(_)) => picking.folder.clone().map(Answer::Folder),
            (Need::Pairing { theirs, .. }, Some(_)) if picking.collection.is_empty() => {
                Some(Answer::NewCollection(theirs.clone()))
            }
            (_, Some(_)) => Some(Answer::Collection(picking.collection.clone())),
        };
        ctx.data_mut(|d| d.insert_temp(id, picking));
        if let Some(answer) = answer {
            self.answer_received(&need, &answer);
        }
    }

    fn start_picking(&self, need: &Need) -> Picking {
        let collections = &self.settings.collections;
        let last = match need {
            Need::Person { id, .. } => self
                .settings
                .fades_sync
                .guests
                .iter()
                .find(|g| &g.id == id)
                .map(|g| g.collection.as_str()),
            _ => None,
        };
        Picking {
            need: Some(need.clone()),
            collection: match need {
                // A collection of the same name here is the likely pick.
                Need::Pairing { theirs, .. } => collections
                    .index_of(theirs)
                    .map_or_else(String::new, |i| collections.list()[i].name.clone()),
                _ => preselected(collections, last),
            },
            folder: None,
        }
    }

    /// Saves an answer: the collections and the Fades Sync settings it
    /// changes; the next sweep places what waited for it.
    pub(super) fn answer_received(&mut self, need: &Need, answer: &Answer) {
        let Some((collections, sync)) = answer::answered(
            &self.settings.collections,
            &self.settings.fades_sync,
            need,
            answer,
        ) else {
            return;
        };
        if collections != self.settings.collections {
            self.set_collections(collections);
        }
        self.settings.fades_sync = sync;
        self.sync.borrow_mut().place_soon();
    }
}

fn received_popup(need: &Need, picking: &Picking, collections: &Collections) -> (Popup, bool) {
    let popup = Popup::new("received-ask", "Received music")
        .escape(false)
        .cancel("Later");
    match need {
        Need::Rename { .. } => (popup.extra("Keep the name").primary("Rename here"), true),
        Need::Destination { .. } => (popup.primary("Use this folder"), picking.folder.is_some()),
        Need::Pairing { .. } => (popup.primary("OK"), true),
        Need::Person { .. } => (
            popup.primary("OK"),
            collections.index_of(&picking.collection).is_some(),
        ),
    }
}

fn received_body(
    ui: &mut Ui,
    id: Id,
    need: &Need,
    picking: &mut Picking,
    collections: &Collections,
) {
    popup::lead(ui, &question(need));
    ui.add_space(Space::M);
    match need {
        Need::Destination { collection, own } => {
            let Some(c) = collections
                .index_of(collection)
                .map(|i| &collections.list()[i])
            else {
                return;
            };
            let sub = if *own { SYNCED } else { SHARED };
            folder_choice(ui, id, c, sub, &mut picking.folder);
            ui.add_space(Space::S);
            popup::hint(
                ui,
                "Each sender gets a folder of its own inside it. The collection keeps this \
                 folder for what comes next.",
            );
        }
        Need::Pairing { theirs, .. } => {
            collection_choice(ui, collections, &mut picking.collection);
            if collections.index_of(theirs).is_none() {
                let label = format!("{} “{theirs}”", tr("New collection"));
                crate::widgets::radio(ui, &mut picking.collection, String::new(), label);
            }
        }
        Need::Person { .. } => collection_choice(ui, collections, &mut picking.collection),
        Need::Rename { .. } => {}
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
}
