//! Fades Sync, the app's side: once a frame the host follows the settings;
//! when a round is due the app hands it the mappings, kits and portable
//! preferences; what other devices changed comes back and is put in here,
//! on the screen's thread, after a copy of what it replaces is kept (in
//! `sync-backups` beside the settings file).

use std::time::Instant;

use fades_syncdata::Change;
use fades_syncdata::settings::{CAT_KITS, CAT_MAPPINGS, CAT_PREFS};

use crate::App;
use crate::controls::sync::{Replaced, TableItem};
use crate::i18n::tr;
use crate::kits::sync as kit_sync;
use crate::modal::{self, Ask};
use crate::sync_host::pending::Answer;
use crate::sync_host::{guest_folders, items, roles, texts};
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

impl App {
    pub(crate) fn tick_fades_sync(&mut self, ctx: &eframe::egui::Context) {
        let name = self.settings.wifi_sync.name.clone();
        self.sync
            .borrow_mut()
            .use_pace(&self.browser.background_pace());
        let outcome = self
            .sync
            .borrow_mut()
            .tick(&self.settings.fades_sync, &name, Instant::now());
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
            let mappings = self
                .controls
                .as_ref()
                .map_or_default(crate::controls::Controls::sync_items);
            let items = items::collect(
                self.settings.fades_sync.settings,
                &mappings,
                Some(self.fx.kits.folder_path()),
                &self.settings,
            );
            self.sync.borrow_mut().start_round(
                items,
                &self.settings.fades_sync,
                &self.settings.collections,
                &name,
            );
        }
        if outcome.library_changed {
            self.browser.refresh();
        }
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
    /// Decline, one thing after another. Nothing of it comes in before.
    fn ask_share_offer(&mut self, ctx: &eframe::egui::Context) {
        let mut host = self.sync.borrow_mut();
        let Some(offer) = host.offer(&self.settings.fades_sync) else {
            host.offer_ask = None;
            return;
        };
        let ask = host
            .offer_ask
            .take()
            .filter(|(asked, _)| *asked == offer)
            .map_or_else(
                || {
                    let text = format!("{} {} {}", offer.from, tr("shares"), offer.name);
                    Ask::new("Shared with me", text)
                        .button("Accept", true)
                        .button("Decline", false)
                },
                |(_, ask)| ask,
            );
        let mut slot = Some(ask);
        match modal::show(ctx, &mut slot) {
            Some(yes) => {
                self.settings.fades_sync = self.settings.fades_sync.with_answer(
                    &offer.host,
                    &offer.list,
                    offer.since,
                    yes,
                );
            }
            // Esc is no answer: the question stays.
            None => host.offer_ask = slot.map(|ask| (offer, ask)),
        }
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
        // After any other Fades Sync question.
        if host.ask.is_some() {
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
        if let Some(next) = host.answer_request(request.id, answer, &self.settings.fades_sync) {
            self.settings.fades_sync = next;
        }
    }

    /// The question when a smaller choice of what to sync leaves something
    /// out: drawn here, anywhere in the app, unless the Fades Sync page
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
    /// changes as one the person made.
    pub(crate) fn apply_fades_sync(&mut self) {
        let (changes, root) = self.sync.borrow_mut().take_arrived();
        if changes.is_empty() {
            return;
        }
        let Some(root) = root else {
            log::warn!("fades sync: nowhere to keep a copy, so no setting was replaced");
            return;
        };
        let before = self.before_changes(&changes);
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        if let Err(e) = backup::write(&root, "Fades Sync", at, &before) {
            // Nothing is replaced without its copy; the next round brings it again.
            log::warn!("fades sync: no copy of the settings could be kept: {e}");
            return;
        }
        for change in &changes {
            if let Err(why) = self.apply_sync_change(change) {
                let (category, name) = target(change);
                log::warn!("fades sync: {category} {name}: {why}");
            }
        }
    }

    /// What the things `changes` touch are now.
    fn before_changes(&self, changes: &[Change]) -> Vec<Before> {
        let own = self
            .controls
            .as_ref()
            .map_or_default(crate::controls::Controls::sync_items);
        changes
            .iter()
            .map(|change| {
                let (category, name) = target(change);
                let bytes = match category {
                    CAT_MAPPINGS => own
                        .iter()
                        .find(|i| i.key == name)
                        .map(|i| i.text.clone().into_bytes()),
                    CAT_KITS => kit_sync::bundle_in(self.fx.kits.folder_path(), &name).ok(),
                    CAT_PREFS => portable::page(&name).map(|p| portable::encode(&self.settings, p)),
                    _ => None,
                };
                Before {
                    cat: category.to_owned(),
                    name,
                    bytes,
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
