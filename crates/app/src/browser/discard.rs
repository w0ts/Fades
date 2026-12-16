//! Discarding a playlist someone shared with this device (RECEIVED): the
//! playlist leaves what was taken from them, and the tracks it brought in
//! go too when nothing else here holds them. Never a track of this
//! library's own: only tracks marked as received from that person (copies
//! the share brought in) can go. The share does not come back by itself:
//! only a new offer from them, accepted here, brings it again.

use std::collections::{BTreeSet, HashSet};

use super::Browser;
use super::dialogs::BrowserAsk;
use crate::i18n::tr;
use crate::modal::Ask;

/// What decides which received tracks go with a discarded playlist.
#[derive(Debug, Default)]
pub(super) struct Holdings {
    /// The identities in the discarded playlist.
    pub playlist: BTreeSet<String>,
    /// Tracks received from that person: id, identity.
    pub received: Vec<(i64, String)>,
    /// (track, playlist) for the playlists of this library holding them.
    pub lists: Vec<(i64, i64)>,
    /// The "Received" list, which only notes the transfer.
    pub received_list: Option<i64>,
    /// Identities other playlists taken from any device still list.
    pub elsewhere: BTreeSet<String>,
    /// Tracks on a deck right now.
    pub loaded: HashSet<i64>,
}

/// The tracks that go: received from that person, in the discarded
/// playlist, in no playlist here but the "Received" note, listed by no
/// other playlist taken from anyone, and on no deck.
pub(super) fn removed(h: &Holdings) -> Vec<i64> {
    let held: HashSet<i64> = h
        .lists
        .iter()
        .filter(|(_, list)| Some(*list) != h.received_list)
        .map(|(track, _)| *track)
        .collect();
    h.received
        .iter()
        .filter(|(id, uid)| {
            !uid.is_empty()
                && h.playlist.contains(uid)
                && !h.elsewhere.contains(uid)
                && !held.contains(id)
                && !h.loaded.contains(id)
        })
        .map(|(id, _)| *id)
        .collect()
}

/// The menu entry that stops receiving a playlist and deletes its tracks.
pub(super) const STOP_AND_DELETE: &str = "Stop receiving and delete its tracks…";
/// The menu entry that stops receiving it and keeps it as the user's own.
pub(super) const STOP_AND_KEEP: &str = "Stop receiving, keep as my playlist";

/// The question before a discard.
pub(super) fn question(name: &str) -> String {
    format!(
        "{} “{name}”? {}",
        tr("Stop receiving"),
        tr(
            "Its tracks that are in no other playlist are removed from this library, and the audio received for them goes to the Trash."
        )
    )
}

impl Browser {
    /// The menu of a received playlist.
    pub(super) fn received_menu(
        &mut self,
        ui: &mut eframe::egui::Ui,
        device: &str,
        key: &str,
        name: &str,
    ) {
        if crate::widgets::menu_item(ui, tr(STOP_AND_KEEP)).clicked() {
            self.keep_received(device, key, name);
            ui.close();
        }
        if crate::widgets::menu_item(ui, tr(STOP_AND_DELETE)).clicked() {
            self.ask = Some(Ask::destructive(
                tr("Stop receiving"),
                question(name),
                "Delete",
                BrowserAsk::Discard(device.to_owned(), key.to_owned()),
            ));
            ui.close();
        }
    }

    /// Stops receiving `device`'s playlist `key` and keeps it as a playlist
    /// of this library, with the tracks of it this library has.
    pub(super) fn keep_received(&mut self, device: &str, key: &str, name: &str) {
        let made = self.with_lib_value(|lib| lib.remote_keep_as_playlist(device, key, name));
        let Ok(list) = made else {
            return Self::report(made.map(|_| ()));
        };
        self.refresh_remote();
        self.refresh_changed(&[]);
        self.show(super::Source::Node(list));
    }

    /// What decides the tracks that go with `device`'s playlist `key`.
    fn holdings(&self, device: &str, key: &str) -> fades_library::Result<Holdings> {
        let Ok(lib) = &self.lib else {
            return Ok(Holdings::default());
        };
        let received = lib.received_tracks_of(device)?;
        let ids: Vec<i64> = received.iter().map(|(id, _)| *id).collect();
        let received_list = lib
            .nodes()?
            .into_iter()
            .find(|n| {
                n.parent.is_none()
                    && n.kind == fades_library::NodeKind::Playlist
                    && n.name == fades_library::transfer_lists::RECEIVED_LIST
            })
            .map(|n| n.id);
        Ok(Holdings {
            playlist: lib.remote_playlist_uids(device, key)?.into_iter().collect(),
            lists: lib.lists_holding(&ids)?,
            received,
            received_list,
            elsewhere: lib.remote_uids_elsewhere(device, key)?,
            loaded: self.loaded.iter().copied().collect(),
        })
    }

    /// Discards `device`'s playlist `key`, and the tracks only it brought.
    pub(super) fn discard_received(&mut self, device: &str, key: &str) {
        let tracks = match self.holdings(device, key) {
            Ok(h) => removed(&h),
            Err(e) => {
                crate::toast::error(e.to_string());
                return;
            }
        };
        let result = self.with_lib(|lib| lib.remote_discard(device, key));
        let failed = result.is_err();
        Self::report(result);
        if failed {
            return;
        }
        if matches!(&self.source, super::Source::Remote(d, Some(k)) if d == device && k == key) {
            self.source = super::Source::Remote(device.to_owned(), None);
        }
        self.refresh_remote();
        // The copies the share brought in go to the trash with their rows.
        self.delete_tracks(&tracks, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn only_received_tracks_nothing_else_holds_go() {
        let h = Holdings {
            playlist: set(&["a", "b", "c", "d", "e", "own"]),
            // 1..5 came from the person; 9 ("own") is this library's.
            received: [
                (1, "a"),
                (2, "b"),
                (3, "c"),
                (4, "d"),
                (5, "e"),
                (6, "x"),
                (7, ""),
            ]
            .map(|(id, uid)| (id, uid.to_owned()))
            .into(),
            // 1 only in "Received" (100); 2 also in a playlist of the user's.
            lists: vec![(1, 100), (2, 100), (2, 7)],
            received_list: Some(100),
            // 3 is in another shared playlist too.
            elsewhere: set(&["c"]),
            // 4 is on a deck.
            loaded: [4].into(),
        };
        // 6 is not in the discarded playlist; 7 has no identity.
        assert_eq!(removed(&h), [1, 5]);
        assert_eq!(removed(&Holdings::default()), Vec::<i64>::new());
    }

    #[test]
    fn the_question_names_the_playlist() {
        assert!(question("vari bpm").starts_with("Stop receiving “vari bpm”? Its tracks"));
    }
}
