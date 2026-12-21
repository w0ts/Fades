//! Snapshots of the Overbridge decks' boxes, in the app: a save asked from
//! a deck, a load asked from the library or by a drop on a deck (always
//! asked first, refused for another device type), and the library kept
//! up to date.

use std::path::PathBuf;

use eframe::egui;

use crate::i18n::tr;
use crate::modal::{self, Ask};
use crate::snapshots::fsnap::Meta;
use crate::snapshots::{LoadPlan, Store, rules};
use crate::{App, toast};

/// A load the question waits on.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LoadAsk {
    pub deck: usize,
    pub path: PathBuf,
    pub plan: LoadPlan,
}

/// The question before a load: what it replaces, what it leaves out, what
/// to do after.
pub(crate) fn load_question(load: LoadAsk, meta: &Meta, untried: bool) -> Ask<LoadAsk> {
    let mut text = format!(
        "{} \"{}\"\n\n{}",
        tr("Load the snapshot"),
        meta.name,
        tr("This replaces the box's current project. Unsaved changes on the box are lost.")
    );
    if load.plan.drops_firmware_data {
        text.push_str("\n\n");
        text.push_str(tr("This box's firmware cannot take back the Wishes data saved with the snapshot (inserts, tuning…): it is left out."));
    }
    if untried {
        text.push_str("\n\n");
        text.push_str(tr("Loading snapshots has not been tried on this box yet."));
    }
    text.push_str("\n\n");
    text.push_str(tr("After the load the project is not saved on the box: save it there into a slot of your choice."));
    Ask::destructive("Load Snapshot", text, "Load", load)
}

impl App {
    /// A deck asked to save its box's project as `name`.
    pub(crate) fn save_box_snapshot(&mut self, deck: usize, name: &str) {
        let store = self.browser.snapshot_store().clone();
        if let Err(e) = self.dn2.save_snapshot(deck, name, &store) {
            toast::error(e);
        }
    }

    /// A snapshot is to go onto deck `deck`'s box: refused for another
    /// device type, else asked first.
    pub(crate) fn ask_box_snapshot_load(&mut self, deck: usize, path: PathBuf) {
        let meta = match Store::read_meta(&path) {
            Ok(meta) => meta,
            Err(e) => {
                toast::error(format!("{}: {e}", tr("The snapshot cannot be read")));
                return;
            }
        };
        let id = self.dn2.chosen(deck).map(|(id, _)| id.clone());
        let plan = match rules::may_load(&meta, id.as_ref(), self.dn2.facts(deck)) {
            Ok(plan) => plan,
            Err(refusal) => {
                toast::error(refusal.text());
                return;
            }
        };
        let untried = id.is_some_and(|id| rules::untried(id.usb_pid));
        self.box_snapshot_ask = Some(load_question(LoadAsk { deck, path, plan }, &meta, untried));
    }

    /// The answer to the question: Load starts it.
    pub(crate) fn answer_box_snapshot(&mut self, load: Option<LoadAsk>) {
        self.box_snapshot_ask = None;
        let Some(load) = load else {
            return;
        };
        if let Err(e) = self.dn2.load_snapshot(load.deck, load.path, load.plan) {
            toast::error(e);
        }
    }

    pub(crate) fn box_snapshot_prompt(&mut self, ctx: &egui::Context) {
        if self.box_snapshot_ask.is_none() {
            return;
        }
        if let Some(load) = modal::show(ctx, &mut self.box_snapshot_ask) {
            self.answer_box_snapshot(Some(load));
        }
    }

    /// Once a frame: the library learns of saved snapshots and of the
    /// boxes plugged in.
    pub(crate) fn poll_box_snapshots(&mut self) {
        if self.dn2.take_saved() {
            self.browser.refresh_snapshots();
        }
        let decks = std::array::from_fn(|d| self.dn2.device_type(d).filter(|_| self.dn2.decks[d]));
        self.browser
            .set_overbridge_boxes(self.dn2.plugged_types(), decks);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_question_says_what_is_lost_and_what_to_do_after() {
        let load = |drops| LoadAsk {
            deck: 1,
            path: PathBuf::from("x.fsnap"),
            plan: LoadPlan {
                trailers: fades_dn2::recall::Trailers::Cut,
                drops_firmware_data: drops,
            },
        };
        let meta = Meta {
            name: "Live".into(),
            ..Meta::default()
        };
        let ask = load_question(load(false), &meta, false);
        assert_eq!(ask.yes(), Some(load(false)), "Load gives the load");
        let text = format!("{:?}", load_question(load(true), &meta, true));
        assert!(text.contains("Unsaved changes on the box are lost"));
        assert!(text.contains("left out") && text.contains("not been tried"));
        assert!(text.contains("slot of your choice"));
    }
}
