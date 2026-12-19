//! Fades Sync, the app's side: once a frame the host follows the settings;
//! when a round is due the app hands it the mappings, kits and portable
//! preferences; what other devices changed comes back and is put in here,
//! on the screen's thread, after a copy of what it replaces is kept (in
//! `sync-backups` beside the settings file).

use std::time::Instant;

use fades_syncdata::settings::{CAT_KITS, CAT_MAPPINGS, CAT_PREFS, hash_of};
use fades_syncdata::{Change, Seen};

use crate::App;
use crate::controls::sync::{Replaced, TableItem};
use crate::i18n::tr;
use crate::kits::sync as kit_sync;
use crate::modal::{self, Ask};
use crate::sync_host::guests::Role;
use crate::sync_host::pending::Answer;
use crate::sync_host::{guest_folders, items, roles, terms, texts};
use crate::toolkit::Space;
use crate::toolkit::popup::{self, Answer as Pressed, Popup};
use crate::wifi_sync::portable;
use crate::wifi_sync::things::backup::{self, Before};

/// The name a change is about, as the app keeps it.
fn target(change: &Change) -> (&str, String) {
    let (category, name) = match change {
        Change::Put(item) => (item.category.as_str(), item.name.as_str()),
        Change::Delete { category, name } => (category.as_str(), name.as_str()),
    };
    let name = if category == CAT_MAPPINGS {
        items::mapping_key(name).unwrap_or_default()
    } else {
        name.to_owned()
    };
    (category, name)
}

/// Whether this device read only a part of what arrived (`own`: what it
/// made of it).
fn partly_read(change: &Change, own: &[u8]) -> bool {
    let Change::Put(item) = change else {
        return false;
    };
    items::carried(&item.category, &item.name, own, &item.bytes) != own
}

impl App {
    pub(crate) fn tick_fades_sync(&mut self, ctx: &eframe::egui::Context) {
        self.browser.poll_reading();
        let name = self.settings.wifi_sync.name.clone();
        {
            let mut sync = self.sync.borrow_mut();
            sync.use_pace(&self.browser.background_pace());
            // Received music goes into the collections' folders; a file a
            // deck has loaded stays where it is until it is let go.
            sync.use_root(self.settings.storage_root.as_deref());
            sync.use_collections(&self.settings.collections);
            sync.use_loaded(
                self.decks
                    .iter()
                    .flat_map(crate::deck_view::DeckView::loaded_paths)
                    .filter_map(std::path::Path::to_str),
            );
        }
        let outcome = self
            .sync
            .borrow_mut()
            .tick(&self.settings.fades_sync, &name, Instant::now());
        if let Some(next) = self
            .settings
            .collections
            .with_left_folders(outcome.left_folders.iter())
        {
            self.set_collections(next);
        }
        let lists_merged = self.follow_pairs();
        // What follows between the own devices by itself, never asked: the
        // collections they share (with the same identity), the newest
        // names, the folders music was placed in.
        // A collection from before identities gets one, kept (and saved).
        if let Some(next) = self.settings.collections.with_identities() {
            self.set_collections(next);
        }
        let followed = self
            .sync
            .borrow_mut()
            .follow_collections(&self.settings.fades_sync, &self.settings.collections);
        if let Some(next) = followed {
            self.set_collections(next);
        }
        // A device that connected names itself: kept (and saved) where the
        // person gave it no name.
        if let Some(named) = self.sync.borrow().learned_names(&self.settings.fades_sync) {
            self.settings.fades_sync = named;
        }
        // How each device lists this one, as it said: kept (and saved), so
        // a difference holds before it connects again.
        if let Some(said) = self.sync.borrow().learned_roles(&self.settings.fades_sync) {
            self.settings.fades_sync = said;
        }
        let told = self
            .sync
            .borrow_mut()
            .farewells_done(&self.settings.fades_sync, Instant::now());
        if let Some(next) = told {
            self.settings.fades_sync = next;
        }
        let offered = self
            .sync
            .borrow_mut()
            .follow_offers(&self.settings.fades_sync, Instant::now());
        if let Some(next) = offered {
            self.settings.fades_sync = next;
        }
        self.ask_fades_sync(ctx);
        self.ask_device_request(ctx);
        self.follow_shares(ctx);
        self.fades_sync_dialogs(ctx);
        if outcome.due {
            let snapshot = self.sync_snapshot();
            self.sync.borrow_mut().start_round(
                snapshot,
                &self.settings.fades_sync,
                &self.settings.collections,
                &name,
            );
        }
        if outcome.trashed {
            self.browser.trash_changed();
        }
        if outcome.library_changed || lists_merged {
            self.browser.refresh_soon();
        }
    }

    /// Follows the pairs: what another own device ticked, unticked or
    /// answered counts here too, this device does its part of a merge, and
    /// the shared collections are marked. Returns whether lists merged.
    fn follow_pairs(&mut self) -> bool {
        let followed = self
            .sync
            .borrow_mut()
            .follow_pairs(&self.settings.fades_sync, &self.settings.collections);
        if let Some(next) = followed.settings {
            self.settings.fades_sync = next;
        }
        if let Some(next) = followed.collections {
            self.set_collections(next);
        }
        followed.lists_merged
    }

    /// What a round takes along of this device's settings.
    pub(crate) fn sync_snapshot(&self) -> items::Snapshot {
        let mappings = self.controls.as_ref().map(|c| items::Mappings {
            items: c.sync_items(),
            kept: c.sync_kept(),
        });
        // Every kind: what arrives is compared with what is held here, and
        // a device may take a kind this one does not give.
        items::Snapshot::new(
            fades_syncdata::Switches::default(),
            mappings,
            Some(self.fx.kits.folder_path().to_owned()),
            self.settings.clone(),
        )
    }

    /// Playlists other people shared: those of a device removed here become
    /// the person's own, and what a host stopped sharing is asked about
    /// (after the other Fades Sync questions).
    fn follow_shares(&mut self, ctx: &eframe::egui::Context) {
        let gone = guest_folders::unlisted(&self.settings.fades_sync, self.browser.share_hosts());
        if !gone.is_empty() {
            self.browser.release_shares(&gone);
        }
        let busy = {
            let host = self.sync.borrow();
            host.ask.is_some() || host.request().is_some()
        };
        if busy {
            return;
        }
        if self.browser.share_question().is_some() {
            self.browser.ask_about_shares(ctx);
        } else {
            self.ask_share_offer(ctx);
        }
    }

    /// Someone else shares something new with this device: Accept or
    /// Decline, one thing after another, with the collection its music
    /// goes into (the last one picked for that person first). Nothing of
    /// it comes in before. Without an offer, the questions about received
    /// music.
    fn ask_share_offer(&mut self, ctx: &eframe::egui::Context) {
        let offer = self.sync.borrow().offer(&self.settings.fades_sync);
        let Some(offer) = offer else {
            self.sync.borrow_mut().offer_ask = None;
            self.ask_received(ctx);
            return;
        };
        // The sharing terms are asked: one question at a time.
        if self.sync.borrow().scope.agreeing.is_some() {
            return;
        }
        let mut chosen = {
            let host = self.sync.borrow();
            match &host.offer_ask {
                Some((asked, chosen)) if *asked == offer => chosen.clone(),
                _ => {
                    let last = self
                        .settings
                        .fades_sync
                        .guests
                        .iter()
                        .find(|g| g.id == offer.host)
                        .map(|g| g.collection.as_str());
                    super::received_asks::preselected(&self.settings.collections, last)
                }
            }
        };
        let collections = &self.settings.collections;
        let text = format!("{} {} {}", offer.from, tr("shares"), offer.name);
        let answer = Popup::new(("share-offer", &offer.list), "Shared with me")
            .escape(false)
            .cancel("Decline")
            .primary("Accept")
            .enabled(collections.index_of(&chosen).is_some())
            .show(ctx, |ui| {
                popup::lead(ui, &text);
                ui.add_space(Space::M);
                popup::hint(ui, "Its music goes into the collection");
                super::received_asks::collection_choice(ui, collections, &mut chosen);
            })
            .answer;
        let yes = match answer {
            Some(Pressed::Primary) => true,
            Some(Pressed::Cancel) => false,
            _ => {
                self.sync.borrow_mut().offer_ask = Some((offer, chosen));
                return;
            }
        };
        // Accepting from one of own devices that lists this one as someone
        // else's makes it someone else's here: the sharing terms first.
        let differs = self.settings.fades_sync.roles_differ(&offer.host) == Some(Role::Me);
        if yes && differs {
            self.sync.borrow_mut().scope.agreeing = Some(terms::Pairing::Offer {
                id: offer.host,
                list: offer.list,
                since: offer.since,
                collection: chosen,
            });
            return;
        }
        let mut next =
            self.settings
                .fades_sync
                .with_answer(&offer.host, &offer.list, offer.since, yes);
        if yes {
            next = next.with_guest_collection(&offer.host, &chosen);
        }
        self.settings.fades_sync = next;
        self.sync.borrow_mut().place_soon();
    }

    /// A round stopped before an import that would remove a lot: the
    /// question shows anywhere in the app until it is answered.
    fn ask_fades_sync(&mut self, ctx: &eframe::egui::Context) {
        let mut host = self.sync.borrow_mut();
        let Some(plan) = host.view_plan() else {
            host.ask = None;
            return;
        };
        let mut slot = host.ask.take().or_else(|| {
            let friend = plan.friend.as_deref().map(|id| host.guest_name(id));
            let copies = self.prefs.backup.config.keeps;
            let question =
                texts::plan_question(&plan, friend.as_deref().unwrap_or_default(), copies);
            Some(
                Ask::new("Fades Sync", question)
                    .cancel("Not now")
                    .danger("Remove them here", ()),
            )
        });
        match modal::show(ctx, &mut slot) {
            Some(()) => host.confirm(),
            None if slot.is_none() => host.decline(),
            None => host.ask = slot,
        }
    }

    /// A device that is not in the list asked to connect: the question shows
    /// anywhere in the app (after any other Fades Sync question) until it is
    /// answered. Accept lists it, Reject remembers it, Ignore for now sets it
    /// aside until Fades restarts. Nothing is accepted without an answer.
    fn ask_device_request(&mut self, ctx: &eframe::egui::Context) {
        let mut host = self.sync.borrow_mut();
        let Some(request) = host.request() else {
            host.request_ask = None;
            return;
        };
        // While the Fades Sync page shows, its own card asks.
        if host.page_shows() {
            host.request_ask = None;
            return;
        }
        // After any other Fades Sync question, the sharing terms included.
        if host.ask.is_some() || host.scope.agreeing.is_some() {
            return;
        }
        let mut slot = host.request_ask.take().or_else(|| {
            let ask = roles::accept_choices(request.said).iter().fold(
                Ask::new("Fades Sync", texts::request_question(&request)).cancel("Ignore for now"),
                |ask, role| ask.button(texts::accept_label(*role), Answer::Accept(*role)),
            );
            Some(
                ask.danger("Reject", Answer::Reject)
                    .order(eframe::egui::Order::Tooltip),
            )
        });
        let answer = match modal::show(ctx, &mut slot) {
            Some(answer) => answer,
            None if slot.is_none() => Answer::Ignore,
            None => {
                host.request_ask = slot;
                return;
            }
        };
        // Someone else's device: the sharing terms first.
        if let Some(pairing) = terms::for_answer(request.id, answer) {
            host.scope.agreeing = Some(pairing);
            return;
        }
        if let Some(next) = host.answer_request(request.id, answer, &self.settings.fades_sync) {
            self.settings.fades_sync = next;
        }
    }

    /// The question before a device is removed: drawn here, anywhere in the app, unless the Fades Sync page
    /// shows it (in its own window).
    fn fades_sync_dialogs(&mut self, ctx: &eframe::egui::Context) {
        let page_shows = self.sync.borrow().page_shows();
        if !page_shows {
            let handle = std::rc::Rc::clone(&self.sync);
            crate::prefs::fades_sync_scope::dialogs(ctx, &mut self.settings, &handle);
        }
    }

    /// Puts in the settings other devices changed. Called before the
    /// settings are compared, so an arrived preference goes through the same
    /// changes as one the person made. What became of each is said to the
    /// next round ([`Seen`]): taking a change in is no edit, and what was
    /// not taken in stays as it came for the other devices.
    pub(crate) fn apply_fades_sync(&mut self) {
        let (arrived, root) = self.sync.borrow_mut().take_arrived();
        if arrived.is_empty() {
            return;
        }
        let Some(root) = root else {
            log::warn!("fades sync: nowhere to keep a copy, so no setting was replaced");
            return;
        };
        // What the person edited while the round ran is the later edit: it
        // stays, and the next round sends it.
        let (changes, edited): (Vec<_>, Vec<_>) = arrived.into_iter().partition(|a| {
            let held = hash_of(self.own_bytes(&a.change).as_deref());
            a.held.as_ref().is_none_or(|h| *h == held)
        });
        let mut seen: Vec<Seen> = edited
            .into_iter()
            .map(|a| Seen::new(&a.change, a.held.unwrap_or_default(), false))
            .collect();
        let mut changes: Vec<Change> = changes.into_iter().map(|a| a.change).collect();
        // Removals last: a renamed mapping is there before its old name goes.
        changes.sort_by_key(|c| matches!(c, Change::Delete { .. }));
        let before = self.before_changes(&changes);
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        if !before.is_empty()
            && let Err(e) = backup::write(&root, "Fades Sync", at, &before)
        {
            // Nothing is replaced without its copy; nothing is said of it, so the
            // next round brings it again.
            log::warn!("fades sync: no copy of the settings could be kept: {e}");
            return;
        }
        let refused: Vec<bool> = changes
            .iter()
            .map(|change| {
                let Err(why) = self.apply_sync_change(change) else {
                    return false;
                };
                let (category, name) = target(change);
                log::warn!("fades sync: {category} {name}: {why}");
                true
            })
            .collect();
        // After all of them: one may change what another is here.
        seen.extend(changes.iter().zip(refused).map(|(change, refused)| {
            let own = self.own_bytes(change);
            let partly = refused || own.as_ref().is_some_and(|own| partly_read(change, own));
            Seen::new(change, hash_of(own.as_deref()), partly)
        }));
        self.sync.borrow().note_seen(&seen);
    }

    /// What this device holds for the item of `change`, as it would travel.
    fn own_bytes(&self, change: &Change) -> Option<Vec<u8>> {
        let (category, name) = target(change);
        match category {
            CAT_MAPPINGS => self
                .controls
                .as_ref()
                .and_then(|c| c.sync_item(&name))
                .map(|i| i.text.into_bytes()),
            CAT_KITS => kit_sync::bundle_in(self.fx.kits.folder_path(), &name).ok(),
            CAT_PREFS => portable::page(&name).map(|p| portable::encode(&self.settings, p)),
            _ => None,
        }
    }

    /// What the things `changes` touch are now.
    fn before_changes(&self, changes: &[Change]) -> Vec<Before> {
        changes
            .iter()
            .map(|change| {
                let (category, name) = target(change);
                Before {
                    cat: category.to_owned(),
                    name,
                    bytes: self.own_bytes(change),
                }
            })
            .collect()
    }

    fn apply_sync_change(&mut self, change: &Change) -> Result<(), String> {
        let (category, name) = target(change);
        match (category, change) {
            (CAT_MAPPINGS, _) if name.is_empty() => Err("not a mapping name".to_owned()),
            (CAT_MAPPINGS, Change::Put(item)) => {
                let text = String::from_utf8(item.bytes.clone()).map_err(|e| e.to_string())?;
                let controls = self
                    .controls
                    .as_mut()
                    .ok_or("mappings are not available now")?;
                let done = controls.sync_replace(&[TableItem { key: name, text }]);
                done.skipped
                    .first()
                    .map_or(Ok(()), |(_, why)| Err(why.clone()))
            }
            (CAT_MAPPINGS, Change::Delete { .. }) => {
                let controls = self
                    .controls
                    .as_mut()
                    .ok_or("mappings are not available now")?;
                controls.sync_restore(&Replaced {
                    added: vec![name],
                    ..Replaced::default()
                });
                Ok(())
            }
            (CAT_KITS, Change::Put(item)) => self
                .fx
                .kits
                .sync_replace(&name, &item.bytes)
                .map_err(|e| e.to_string()),
            (CAT_KITS, Change::Delete { .. }) => {
                self.fx.kits.sync_remove(&name).map_err(|e| e.to_string())
            }
            (CAT_PREFS, Change::Put(item)) => {
                let page = portable::page(&name).ok_or("not a preferences page")?;
                let sent = portable::decode(&item.bytes, page)?;
                let (next, refused) = portable::applied(&self.settings, page, &sent);
                self.settings = next;
                // The library's view keeps these: given to it too, or it
                // would write its own back.
                self.browser
                    .suggestions
                    .matching
                    .settings
                    .clone_from(&self.settings.matching);
                if refused.is_empty() {
                    Ok(())
                } else {
                    Err(format!("this version cannot read {}", refused.join(", ")))
                }
            }
            // A preferences page is never removed: the values here stay.
            (CAT_PREFS, Change::Delete { .. }) => Ok(()),
            _ => Err("not a category this version knows".to_owned()),
        }
    }
}
