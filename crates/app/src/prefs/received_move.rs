//! Library › File management: moving the music received before into the
//! collections' folders for receiving. A check first (nothing changes),
//! its counts, then the move on the person's word; the move can be undone.

use eframe::egui::Ui;

use super::Settings;
use super::fades_sync_devices::text_button;
use super::search;
use crate::i18n::tr;
use crate::sync_host::moving::MoveView;
use crate::toolkit::{Space, text};
use crate::wifi_sync::audio::size_text;
use crate::wifi_sync::rules::group_digits;

pub(super) fn section(
    ui: &mut Ui,
    s: &Settings,
    sync: Option<&crate::sync_host::Handle>,
    wifi: Option<&crate::wifi_sync::Handle>,
) {
    let Some(sync) = sync else {
        return;
    };
    search::heading(ui, "Music received before");
    text::note(
        ui,
        tr(
            "Music your devices and other people sent before is kept with the imported files. \
            It can move into your collections' folders for receiving, under each sender.",
        ),
    );
    ui.add_space(Space::S);
    let shares = || {
        wifi.map_or_else(std::collections::BTreeMap::new, |w| {
            w.borrow().share_collections()
        })
    };
    let view = sync.borrow().move_view();
    match &view {
        MoveView::Busy => {
            text::note(ui, tr("Working…"));
            ui.ctx().request_repaint();
        }
        MoveView::Checked {
            tracks,
            bytes,
            placed,
            senders,
            loaded,
            waiting,
            unknown,
        } => {
            checked(
                ui,
                (*tracks, *bytes, *placed),
                senders,
                (*loaded, *waiting, *unknown),
            );
            if *tracks > 0
                && text_button(
                    ui,
                    &format!("{} {} {}", tr("Move"), group_digits(*tracks), tr("tracks")),
                )
                .clicked()
            {
                sync.borrow_mut().start_move(&s.fades_sync, shares());
            }
        }
        MoveView::Done { outcome, back } => {
            let what = if *back { tr("moved back") } else { tr("moved") };
            text::note(ui, format!("{} {what}.", group_digits(outcome.moved)));
            if outcome.failed > 0 {
                text::note(
                    ui,
                    format!(
                        "{} {}",
                        group_digits(outcome.failed),
                        tr("could not move (see the log).")
                    ),
                );
            }
        }
        MoveView::Idle => {}
    }
    if view != MoveView::Busy {
        ui.horizontal(|ui| {
            if text_button(ui, "Check what would move").clicked() {
                sync.borrow_mut().check_move(&s.fades_sync, shares());
            }
            let can_undo = sync.borrow().can_move_back();
            if can_undo && text_button(ui, "Move back").clicked() {
                sync.borrow_mut().move_back();
            }
        });
    }
}

fn checked(
    ui: &mut Ui,
    (tracks, bytes, placed): (usize, u64, usize),
    senders: &[(String, usize)],
    (loaded, waiting, unknown): (usize, usize, usize),
) {
    if tracks == 0 {
        text::note(ui, tr("Nothing to move."));
    } else {
        text::note(
            ui,
            format!(
                "{} {} ({}). {} {}",
                group_digits(tracks),
                tr("tracks would move"),
                size_text(bytes),
                group_digits(placed),
                tr("go where the sender keeps them, the others under the sender by their name."),
            ),
        );
        for (name, count) in senders {
            text::note(ui, format!("{name}: {}", group_digits(*count)));
        }
    }
    if loaded > 0 {
        text::note(
            ui,
            format!(
                "{} {}",
                group_digits(loaded),
                tr("are loaded on a deck and stay where they are.")
            ),
        );
    }
    if waiting > 0 {
        text::note(
            ui,
            format!(
                "{} {}",
                group_digits(waiting),
                tr("wait until a collection's folder for receiving is chosen (asked in the app)."),
            ),
        );
    }
    if unknown > 0 {
        text::note(
            ui,
            format!(
                "{} {}",
                group_digits(unknown),
                tr("wait until the sending device says which collection they are in."),
            ),
        );
    }
    ui.add_space(Space::S);
}
