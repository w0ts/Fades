//! The two popups of send and accept. "Send to…" (opened from a playlist's
//! menu or the controller page) lists the devices found with Bonjour that
//! have Receive on, says what is sent, and shows where the offer stands. The
//! incoming-offer popup shows up anywhere in the app when another person
//! offers something: it never blocks audio, Enter and Esc do not answer it
//! (so a key meant for a text field never accepts or declines anything), and
//! nothing is copied before Accept. The logic is `crate::wifi_sync::{send,
//! receive}`; this only draws it.

use crate::toolkit::Space;
use std::path::PathBuf;
use std::time::Duration;

use eframe::egui::{Context, Id, Ui};
use fades_wifisync::Fingerprint;

use super::received_asks;
use crate::App;
use crate::i18n::tr;
use crate::received::destination;
use crate::toolkit::popup::{self, Answer, Popup, Size};
use crate::wifi_sync::receive::Into;
use crate::wifi_sync::send::{KEEPS_A_COPY, SendView, Status, status_text, summary_text};

/// How often the popups redraw while an offer is open.
const REFRESH: Duration = Duration::from_millis(250);

impl App {
    pub(crate) fn show_wifi_popups(&mut self, ctx: &Context) {
        self.show_incoming_offer(ctx);
        self.show_send_popup(ctx);
    }

    /// The oldest waiting offer, one at a time, with the collection its
    /// music goes into (the last one picked for that sender first) and,
    /// when that collection has several folders and none marked, the
    /// folder.
    fn show_incoming_offer(&mut self, ctx: &Context) {
        let waiting = self.wifi.borrow().incoming();
        let Some(first) = waiting.first() else {
            return;
        };
        let more = waiting.len() - 1;
        let pick_id = Id::unique(("wifi-incoming-into", first.id));
        let (mut collection, mut folder): (String, Option<PathBuf>) =
            ctx.data(|d| d.get_temp(pick_id)).unwrap_or_else(|| {
                let wifi = self.wifi.borrow();
                let last = wifi.last_collection(&first.from);
                (
                    received_asks::preselected(&self.settings.collections, last),
                    None,
                )
            });
        let collections = &self.settings.collections;
        let into = collections
            .index_of(&collection)
            .map(|i| &collections.list()[i])
            .and_then(|c| Some((c, received_asks::resolved(c, folder.as_ref())?)));
        let answer = Popup::new(("wifi-incoming", first.id), "Incoming offer")
            .enter(false)
            .escape(false)
            .extra_danger("Block this device")
            .cancel("Decline")
            .primary("Accept")
            .enabled(into.is_some())
            .show(ctx, |ui| {
                popup::lead(ui, &first.text);
                ui.add_space(Space::M);
                popup::hint(ui, "Its music goes into the collection");
                received_asks::collection_choice(ui, collections, &mut collection);
                if let Some(c) = collections
                    .index_of(&collection)
                    .map(|i| &collections.list()[i])
                    && destination::destination(c) == destination::Where::Ask
                {
                    ui.add_space(Space::S);
                    popup::hint(ui, "in its folder");
                    received_asks::folder_choice(ui, pick_id, c, destination::SHARED, &mut folder);
                }
                ui.add_space(Space::M);
                popup::hint(
                    ui,
                    "Nothing is copied until you press Accept. Decline tells them no; Block \
                     this device also drops whatever it sends from now on.",
                );
                if more > 0 {
                    ui.add_space(Space::S);
                    popup::hint(ui, &format!("{more} {}", tr("more offers are waiting.")));
                }
            })
            .answer;
        let into = into.map(|(c, folder)| (c.name.clone(), folder));
        ctx.data_mut(|d| d.insert_temp(pick_id, (collection, folder)));
        let settings = self.settings.wifi_sync.clone();
        match answer {
            Some(Answer::Primary) => {
                ctx.data_mut(|d| d.remove::<(String, Option<PathBuf>)>(pick_id));
                let into = into.map(|(collection, folder)| {
                    self.mark_receiving(&collection, &folder);
                    Into { collection, folder }
                });
                if let Err(why) = self
                    .wifi
                    .borrow_mut()
                    .accept_offer(&settings, first.id, into)
                {
                    crate::toast::warning(why);
                }
            }
            Some(Answer::Cancel) => self.wifi.borrow_mut().decline_offer(&settings, first.id),
            Some(Answer::Extra(_)) => self.wifi.borrow_mut().block_sender(&settings, first.id),
            None => {}
        }
        ctx.request_repaint_after(REFRESH);
    }

    /// A folder picked for a collection that asked becomes its folder for
    /// receiving.
    fn mark_receiving(&mut self, collection: &str, folder: &std::path::Path) {
        let collections = &self.settings.collections;
        let Some(index) = collections.index_of(collection) else {
            return;
        };
        if destination::destination(&collections.list()[index]) == destination::Where::Ask
            && let Some(next) = collections.with_receive(index, Some(folder.to_path_buf()))
        {
            self.set_collections(next);
        }
    }

    fn show_send_popup(&mut self, ctx: &Context) {
        let Some(view) = self.wifi.borrow().send_view() else {
            return;
        };
        let pick_id = Id::unique("wifi-send-pick");
        let picked: Option<Fingerprint> = ctx.data(|d| d.get_temp(pick_id)).flatten();
        let mut chosen = picked.filter(|p| view.receivers.iter().any(|(_, fp)| fp == p));
        let live = view.status.live();
        let mut popup = Popup::new("wifi-send", "Share…")
            .size(Size::Medium)
            .cancel("Close");
        if live {
            popup = popup.extra("Cancel offer");
        } else if view.status == Status::Choose {
            popup = popup
                .primary("Send")
                .enabled(chosen.is_some() && view.summary.problem.is_none());
        }
        let answer = popup
            .show(ctx, |ui| send_body(ui, &view, &mut chosen))
            .answer;
        ctx.data_mut(|d| d.insert_temp(pick_id, chosen));
        let settings = self.settings.wifi_sync.clone();
        match answer {
            Some(Answer::Primary) => {
                // The tracks go with their places inside these folders.
                let wifi = self.wifi.borrow();
                wifi.use_roots(fades_library::received::Roots {
                    music: self.settings.collections.all_folders(),
                    received: destination::folders(&destination::destinations(
                        &self.settings.collections,
                    )),
                });
                drop(wifi);
                if let Some(receiver) = chosen
                    && let Err(why) = self.wifi.borrow_mut().send_to(&settings, &receiver)
                {
                    crate::toast::warning(why);
                }
            }
            Some(Answer::Cancel) => {
                self.wifi.borrow_mut().close_send();
                ctx.data_mut(|d| d.remove::<Option<Fingerprint>>(pick_id));
            }
            Some(Answer::Extra(_)) => self.wifi.borrow_mut().cancel_offer(),
            None => {}
        }
        ctx.request_repaint_after(REFRESH);
    }
}

fn send_body(ui: &mut Ui, view: &SendView, chosen: &mut Option<Fingerprint>) {
    popup::lead(ui, &summary_text(&view.summary));
    ui.add_space(Space::S);
    popup::hint(ui, KEEPS_A_COPY);
    if let Some(problem) = &view.summary.problem {
        ui.add_space(Space::M);
        popup::error(ui, problem);
        return;
    }
    ui.add_space(Space::L);
    if view.status == Status::Choose {
        receivers(ui, view, chosen);
    } else {
        ui.label(status_text(&view.status));
    }
}

fn receivers(ui: &mut Ui, view: &SendView, chosen: &mut Option<Fingerprint>) {
    if view.receivers.is_empty() {
        let text = if view.finding {
            "Looking for devices with Receive from other people on. The other person turns \
             it on under Preferences, Fades Sync."
        } else {
            "Finding devices needs Bonjour, which is not available here."
        };
        popup::hint(ui, text);
        return;
    }
    popup::hint(ui, "Choose the device to send to.");
    for (name, fingerprint) in &view.receivers {
        crate::widgets::radio(ui, chosen, Some(*fingerprint), name);
    }
}
