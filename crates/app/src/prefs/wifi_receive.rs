//! "Receive from other people", the part of the Fades Share page that
//! belongs to send and accept: the one switch (off until turned on, and it
//! turns itself off after 1 or 12 hours, never "never"), the devices that
//! were blocked, and the people whose playlists were received. Sending is
//! not here: it starts where the thing is (the library tree's playlist menu,
//! the controller page). The logic is `crate::wifi_sync::{receive, timer}`;
//! this only draws it.

use crate::toolkit::Space;
use crate::toolkit::text;
use std::time::{SystemTime, UNIX_EPOCH};

use eframe::egui::{self, Ui};

use super::Settings;
use super::search;
use crate::i18n::tr;
use crate::wifi_sync::audio::size_text;
use crate::wifi_sync::keep::{Entry, Summary};
use crate::wifi_sync::rules::group_digits;
use crate::wifi_sync::timer;
use crate::wifi_sync::{ComputerView, Handle, View};

/// The titles the search finds when the page has no manager behind it.
pub(super) fn titles(ui: &mut Ui) {
    search::title(ui, "Receive from other people");
    search::title(ui, "Blocked devices");
    search::title(ui, "Received from other people");
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The text of a choice of the dropdown.
fn hours_label(hours: u8) -> String {
    format!("{hours} {}", tr(if hours == 1 { "hour" } else { "hours" }))
}

/// Whether Receive is on now (its time has not run out).
pub(crate) fn receiving(s: &Settings) -> bool {
    timer::remaining(s.wifi_sync.receive_until, now_secs()).is_some()
}

/// Receive switched on (for the chosen hours) or off, as the page's
/// checkbox does it (the bar's Share button too).
pub(crate) fn switch_receive(s: &mut Settings, on: bool) {
    set(s, on, now_secs());
}

/// Turns Receive on for the chosen hours, or off.
fn set(s: &mut Settings, on: bool, now: u64) {
    let hours = timer::hours_or_default(s.wifi_sync.receive_hours);
    s.wifi_sync.receive_hours = hours;
    s.wifi_sync.receive_until = if on { timer::until_from(now, hours) } else { 0 };
}

pub(super) fn section(ui: &mut Ui, s: &mut Settings, handle: &Handle, view: &View) {
    ui.add_space(Space::XXL);
    search::heading(ui, "Receive from other people");
    text::note(
        ui,
        tr(
            "Another person running Fades on this network can offer you a playlist or a \
         controller mapping. Nothing listens and nothing is announced until this is on; \
         each offer asks you first, and nothing is copied before you press Accept. It \
         turns itself off after the time you choose.",
        ),
    );
    ui.add_space(Space::S);
    let now = now_secs();
    let mut on = timer::remaining(s.wifi_sync.receive_until, now).is_some();
    if search::check_with(
        ui,
        &mut on,
        "Receive from other people",
        "receive send accept share offer playlist mapping people",
    )
    .changed()
    {
        set(s, on, now);
    }
    ui.horizontal(|ui| {
        search::title(ui, "Turn off after:");
        let mut hours = timer::hours_or_default(s.wifi_sync.receive_hours);
        egui::ComboBox::from_id_salt("receive-hours")
            .selected_text(hours_label(hours))
            .show_ui(ui, |ui| {
                for choice in timer::CHOICES {
                    ui.selectable_value(&mut hours, choice, hours_label(choice));
                }
            });
        if hours != s.wifi_sync.receive_hours {
            s.wifi_sync.receive_hours = hours;
            if on {
                // A new time starts counting now.
                set(s, true, now);
            }
        }
    });
    status(ui, s, view, now);
    if view.transfers.active() {
        ui.add_space(Space::S);
        crate::transfer_view::show(ui, "wifi-receive", &view.transfers, tr("tracks"));
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(500));
    }
    blocked(ui, handle, view);
    received(ui, s, handle, view);
}

/// The remaining time, or why it is off.
fn status(ui: &mut Ui, s: &Settings, view: &View, now: u64) {
    match timer::remaining(s.wifi_sync.receive_until, now) {
        Some(left) => {
            ui.label(format!(
                "{}, {} {}",
                tr("Receiving"),
                tr("off in"),
                timer::left_text(left)
            ));
            if let Some(why) = &view.receive.notice {
                text::note(ui, tr(why));
            }
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs(1));
        }
        None => match &view.receive.notice {
            Some(notice) => {
                ui.label(notice.as_str());
            }
            None => {
                text::note(ui, tr("Off. Nothing listens for offers."));
            }
        },
    }
}

fn blocked(ui: &mut Ui, handle: &Handle, view: &View) {
    if view.receive.blocked.is_empty() {
        return;
    }
    ui.add_space(Space::L);
    search::title(ui, "Blocked devices");
    text::note(
        ui,
        tr("What these devices send is dropped before anything is shown to you."),
    );
    for (fingerprint, name) in &view.receive.blocked {
        ui.horizontal(|ui| {
            ui.label(if name.is_empty() {
                tr("A device")
            } else {
                name
            });
            if ui
                .button(tr("Unblock"))
                .on_hover_text(tr("This device can send you offers again"))
                .clicked()
            {
                handle.borrow_mut().unblock(fingerprint);
            }
        });
    }
}

fn received(ui: &mut Ui, s: &Settings, handle: &Handle, view: &View) {
    ui.add_space(Space::L);
    search::title(ui, "Received from other people");
    if view.givers.is_empty() {
        text::note(
            ui,
            tr(
                "Nothing yet. What other people send you and you accept appears here and in the \
             library under RECEIVED.",
            ),
        );
        return;
    }
    text::note(
        ui,
        tr(
            "Playlists you accepted appear in the library under RECEIVED, read only. Their audio \
         was copied to Imported, Received from the person; a track you already have is not \
         copied twice.",
        ),
    );
    for giver in &view.givers {
        giver_row(ui, s, handle, view, giver);
    }
}

fn giver_row(ui: &mut Ui, _s: &Settings, handle: &Handle, view: &View, giver: &ComputerView) {
    ui.horizontal(|ui| {
        ui.label(&giver.name);
        if ui
            .button(tr("Forget"))
            .on_hover_text(tr(
                "Removes this person's playlists from the library. Copies already made stay.",
            ))
            .clicked()
        {
            handle.borrow_mut().forget_computer(&giver.fingerprint);
        }
    });
    let Some(computer) = view
        .keep
        .iter()
        .find(|k| k.fingerprint == giver.fingerprint)
    else {
        return;
    };
    for entry in &computer.entries {
        if let Entry::Playlist { name, kept, .. } = entry {
            ui.horizontal(|ui| {
                ui.label(format!("♫ {name}"));
                if let Some(summary) = kept {
                    text::note(ui, summary_text(summary));
                }
            });
        }
    }
}

/// "12 tracks to copy, 84 MB; 3 here already".
fn summary_text(summary: &Summary) -> String {
    let mut text = format!(
        "{} {}",
        group_digits(summary.tracks),
        tr(if summary.tracks == 1 {
            "track to copy"
        } else {
            "tracks to copy"
        })
    );
    if summary.tracks > 0 {
        text.push_str(", ");
        text.push_str(&size_text(summary.bytes));
        if summary.unknown > 0 {
            text.push_str(" + ");
            text.push_str(&group_digits(summary.unknown));
            text.push(' ');
            text.push_str(tr("of unknown size"));
        }
    }
    if summary.here > 0 {
        text.push_str("; ");
        text.push_str(&group_digits(summary.here));
        text.push(' ');
        text.push_str(tr("here already"));
    }
    text
}
