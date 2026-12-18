//! The libraries pulled from paired computers (Wi-Fi sync), shown in the
//! library's left pane under COMPUTERS: each computer with its tracks and its
//! playlists, read only.
//!
//! A row of such a list is an external row (a negative id, as the guests'
//! tracks have) filled from the pulled data: the computer's title, tempo,
//! key, rating, tags and cues. A track whose audio is on this device (the
//! same file, by its hash) shows normally; one whose audio is not shows
//! greyed and cannot be loaded. Loading a track that is here loads the local
//! file, with the computer's cues only when the local track has none of its
//! own: nothing local is ever overwritten, and no edit of a row reaches
//! either library (`resolve` gives nothing for them).

use std::collections::HashMap;

use eframe::egui::{self, Ui};
use fades_library::remote::{ROLE_GIVER, RemoteCue, RemoteListing, RemoteNode, RemoteTrack};
use fades_library::{CuePoint, Library, TrackRow};

use super::{Browser, Source, SourceDrag, TreeNode};
use crate::i18n::tr;
use crate::toolkit::Icon;
use crate::widgets::{self, StyledMenu};

/// How many rows are read from the pulled tables at a time.
const PAGE: usize = 5000;

/// A computer whose library was pulled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Computer {
    pub id: String,
    pub name: String,
    /// The last pull finished (an interrupted one is listed as such).
    pub complete: bool,
    /// How many of its tracks have their audio on this device, and how many it has.
    pub here: usize,
    pub total: usize,
    /// A person that shared playlists with this device (listed under
    /// RECEIVED), not a computer.
    pub received: bool,
}

/// What a row of a computer's list knows besides its columns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RemoteRow {
    pub uid: String,
    /// The local track with the same audio, when there is one.
    pub local: Option<i64>,
}

#[derive(Debug, Default)]
pub(super) struct RemoteState {
    pub computers: Vec<Computer>,
    nodes: HashMap<String, Vec<RemoteNode>>,
    /// Parallel to `Browser::external` while a computer's list is shown.
    pub rows: Vec<RemoteRow>,
}

impl RemoteState {
    /// Reads which computers there are, their playlists and counts.
    pub fn load(&mut self, lib: &Library) {
        let devices = lib.remote_devices_with_role().unwrap_or_default();
        self.computers = devices
            .into_iter()
            .map(|(id, name, complete, role)| {
                let (here, total) = lib.remote_match_counts(&id).unwrap_or_default();
                Computer {
                    id,
                    name,
                    complete,
                    here,
                    total,
                    received: role == ROLE_GIVER,
                }
            })
            .collect();
        self.nodes = self
            .computers
            .iter()
            .map(|c| {
                (
                    c.id.clone(),
                    lib.remote_playlists(&c.id).unwrap_or_default(),
                )
            })
            .collect();
    }

    pub fn has(&self, device: &str) -> bool {
        self.computers.iter().any(|c| c.id == device)
    }

    /// A person that shared playlists with this device.
    pub fn is_received(&self, device: &str) -> bool {
        self.computers.iter().any(|c| c.id == device && c.received)
    }
}

/// What loading a row of a computer's list comes to.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum LoadOf {
    /// A track of the library (or a list this module does not own): `resolve`.
    Elsewhere,
    /// The audio is here: load this local track, with `cues` when it has none.
    Here { local: i64, cues: Vec<CuePoint> },
    /// The audio is not on this device.
    NotHere,
}

/// A row of the list as the columns read it.
fn row_of(id: i64, track: &RemoteTrack, path: &str) -> TrackRow {
    TrackRow {
        id,
        path: path.to_owned(),
        title: track.title.clone(),
        artist: track.artist.clone(),
        album: track.album.clone(),
        genre: track.genre.clone(),
        label: track.label.clone(),
        comment: track.comment.clone(),
        comment2: track.comment2.clone(),
        remixer: track.remixer.clone(),
        producer: track.producer.clone(),
        mix: track.mix.clone(),
        catalog_no: track.catalog_no.clone(),
        release_date: track.release_date.clone(),
        key_text: track.key_text.clone(),
        musical_key: track.musical_key.and_then(|k| u8::try_from(k).ok()),
        bpm: track.bpm,
        grid_anchor_s: track.grid_anchor_s,
        duration_s: track.duration_s,
        rating: u8::try_from(track.rating).unwrap_or(0),
        color: u8::try_from(track.color).unwrap_or(0),
        lufs: track.lufs,
        analyzed: track.analyzed != 0,
        ..TrackRow::default()
    }
}

/// A cue as the computer has it, as the deck loads it (`hotcue` -1 is none).
pub(crate) fn cue_point(cue: &RemoteCue) -> CuePoint {
    CuePoint {
        kind: i32::try_from(cue.kind).unwrap_or(CuePoint::CUE),
        name: cue.name.clone(),
        start_s: cue.start_s,
        len_s: cue.len_s,
        hotcue: u8::try_from(cue.hotcue).ok(),
        display_order: i32::try_from(cue.display_order).unwrap_or(0),
        repeats: i32::try_from(cue.repeats).unwrap_or(-1),
        color: cue.color.clone(),
    }
}

/// The text of a computer's entry: its name, and how much is wrong with it.
fn caption(computer: &Computer) -> String {
    if computer.complete {
        computer.name.clone()
    } else {
        format!("{} ({})", computer.name, tr("not finished"))
    }
}

impl Browser {
    /// Reads the computers again (after a pull, or a forget), and the list
    /// when one of them is shown.
    pub(crate) fn refresh_remote(&mut self) {
        if let Ok(lib) = &self.lib {
            self.remote.load(lib);
        }
        let gone = matches!(&self.source, Source::Remote(d, _) if !self.remote.has(d));
        if gone {
            self.source = Source::Collection;
        }
        if gone || matches!(self.source, Source::Remote(..)) {
            self.recompute();
        }
    }

    /// Drops what was taken from the computer `device`.
    pub(crate) fn forget_remote(&mut self, device: &str) {
        let result = self.with_lib(|lib| lib.remote_forget(device));
        Self::report(result);
        self.refresh_remote();
    }

    /// The people whose playlists were received: device, name, tracks here,
    /// tracks in all (tests).
    #[cfg(test)]
    pub(crate) fn received(&self) -> Vec<(String, String, usize, usize)> {
        self.remote
            .computers
            .iter()
            .filter(|c| c.received)
            .map(|c| (c.id.clone(), c.name.clone(), c.here, c.total))
            .collect()
    }

    /// Shows a computer's tracks, or one of its playlists (by key).
    /// The name of a computer's library (`list` none) or of one of its
    /// lists (not a folder), while it is there.
    pub(super) fn remote_name(&self, device: &str, list: Option<&str>) -> Option<String> {
        let computer = self.remote.computers.iter().find(|c| c.id == device)?;
        let Some(key) = list else {
            return Some(computer.name.clone());
        };
        self.remote
            .nodes
            .get(device)?
            .iter()
            .find(|n| n.key == key && n.kind != "folder")
            .map(|n| n.name.clone())
    }

    pub(crate) fn show_remote(&mut self, device: &str, node: Option<&str>) {
        self.show(Source::Remote(device.to_owned(), node.map(str::to_owned)));
    }

    /// The rows of a computer's list: its tracks, or the playlist's in order.
    pub(super) fn list_remote(&mut self, device: &str, node: Option<&str>) -> Vec<i64> {
        let before = std::mem::take(&mut self.external);
        self.external_origin.clear();
        self.remote.rows.clear();
        // Ids start over for each list: no mark of another list's row stays.
        self.cue_marks.borrow_mut().retain(|id, _| *id >= 0);
        let listings = match &self.lib {
            Ok(lib) => remote_listings(lib, device, node),
            Err(_) => Vec::new(),
        };
        let mut ids = Vec::with_capacity(listings.len());
        for listing in listings {
            let id = -(self.external.len() as i64) - 1;
            let path = listing
                .local_id
                .and_then(|local| self.index.get(&local))
                .map_or("", |&i| self.rows[i].path.as_str());
            self.external.push(row_of(id, &listing.track, path));
            self.external_origin.push(None);
            self.remote.rows.push(RemoteRow {
                uid: listing.track.uid,
                local: listing.local_id,
            });
            ids.push(id);
        }
        self.forget_covers(&before);
        ids
    }

    /// What is known of the remote row `id`, when the list shown is one.
    pub(super) fn remote_row(&self, id: i64) -> Option<&RemoteRow> {
        if id >= 0 || !matches!(self.source, Source::Remote(..)) {
            return None;
        }
        self.remote.rows.get(usize::try_from(-id - 1).ok()?)
    }

    /// This library's track with the same audio as the remote row `id`
    /// (matched by identity when the list was read), when there is one.
    pub(super) fn local_copy(&self, id: i64) -> Option<i64> {
        self.remote_row(id)?.local
    }

    /// Why the row `id` of a computer's or an add-on's list shows greyed:
    /// its audio is not on this device.
    pub(super) fn remote_away(&self, id: i64) -> Option<String> {
        let missing =
            self.addon_missing(id) || self.remote_row(id).is_some_and(|row| row.local.is_none());
        missing.then(|| tr("The audio of this track is not on this device").to_owned())
    }

    /// The cue marks of the remote row `id`, from the computer's cues.
    pub(super) fn remote_marks(&self, id: i64) -> std::rc::Rc<[crate::columns::CueMark]> {
        let (Source::Remote(device, _), Some(row), Ok(lib)) =
            (&self.source, self.remote_row(id), &self.lib)
        else {
            return std::rc::Rc::from([]);
        };
        let cues: Vec<CuePoint> = lib
            .remote_cues(device, &row.uid)
            .unwrap_or_default()
            .iter()
            .map(cue_point)
            .collect();
        let duration = self.row(id).and_then(|t| t.duration_s);
        crate::columns::cue_marks(&cues, duration).into()
    }

    /// What loading `id` comes to when it is a row of a computer's list.
    pub(crate) fn load_target(&self, id: i64) -> LoadOf {
        if self.addon_missing(id) {
            return LoadOf::NotHere;
        }
        let Some(row) = self.remote_row(id) else {
            return LoadOf::Elsewhere;
        };
        let (Some(local), Source::Remote(device, _), Ok(lib)) =
            (row.local, &self.source, &self.lib)
        else {
            return LoadOf::NotHere;
        };
        // The computer's cues go to the deck only when this device's own
        // track has none: nothing local is overwritten.
        let own = lib.cues(local).unwrap_or_default();
        let cues = if own.iter().any(|c| !c.is_beatgrid()) {
            Vec::new()
        } else {
            lib.remote_cues(device, &row.uid)
                .unwrap_or_default()
                .iter()
                .map(cue_point)
                .collect()
        };
        LoadOf::Here { local, cues }
    }

    /// RECEIVED (`received`) or COMPUTERS in the left pane: each person or
    /// computer with its playlists.
    pub(super) fn remote_section(&mut self, ui: &mut Ui, received: bool) {
        let rows: Vec<Computer> = self
            .remote
            .computers
            .iter()
            .filter(|c| c.received == received)
            .cloned()
            .collect();
        if rows.is_empty() {
            return;
        }
        let (key, icon, text, item) = if received {
            ("received", Icon::Download, "RECEIVED", TreeNode::Received)
        } else {
            (
                "computers",
                Icon::Computer,
                "COMPUTERS",
                TreeNode::Computers,
            )
        };
        let open = ui
            .horizontal(|ui| {
                let (open, caption) = widgets::fold_caption(ui, key, icon, text);
                super::tree_items::carries(&caption, item);
                open
            })
            .inner;
        if !open {
            return;
        }
        super::tree::one_step_in(ui, |ui| {
            for row in rows {
                self.computer_entry(ui, &row);
            }
        });
    }

    fn computer_entry(&mut self, ui: &mut Ui, computer: &Computer) {
        let id = ui.make_persistent_id(("computer", &computer.id));
        let state =
            egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true);
        let mut label = None;
        let mut header = state.show_header(ui, |ui| {
            label = Some(widgets::tree_head_item_with(
                ui,
                false,
                Icon::Computer,
                caption(computer),
            ));
        });
        if label.is_some_and(|l| l.clicked()) {
            let open = header.is_open();
            header.set_open(!open);
        }
        header.body(|ui| {
            let all =
                matches!(self.lit_source(), Some(Source::Remote(d, None)) if *d == computer.id);
            let label = format!(
                "{} ({})",
                tr("All tracks"),
                crate::wifi_sync::rules::group_digits(computer.total)
            );
            let entry = widgets::tree_item_with(ui, all, Icon::Note, label)
                .interact(egui::Sense::drag())
                .on_hover_text(format!(
                    "{} {} {}",
                    crate::wifi_sync::rules::group_digits(computer.here),
                    tr("of its tracks are on this device"),
                    tr("(the others are listed greyed)")
                ));
            entry.dnd_set_drag_payload(SourceDrag(Source::Remote(computer.id.clone(), None)));
            if entry.clicked() {
                self.show_remote(&computer.id, None);
            }
            self.remote_subtree(ui, &computer.id, None);
        });
    }

    /// The playlists under `parent` (a key), folders folding.
    fn remote_subtree(&mut self, ui: &mut Ui, device: &str, parent: Option<&str>) {
        let children: Vec<RemoteNode> = self.remote.nodes.get(device).map_or_default(|nodes| {
            let mut kids: Vec<RemoteNode> = nodes
                .iter()
                .filter(|n| n.parent_key.as_deref() == parent)
                .cloned()
                .collect();
            kids.sort_by_key(|n| n.position);
            kids
        });
        for node in children {
            if node.kind == "folder" {
                let id = ui.make_persistent_id(("computer-folder", device, &node.key));
                let state = egui::collapsing_header::CollapsingState::load_with_default_open(
                    ui.ctx(),
                    id,
                    false,
                );
                let mut label = None;
                let mut header = state.show_header(ui, |ui| {
                    label = Some(widgets::tree_head_item_with(
                        ui,
                        false,
                        Icon::Folder,
                        &node.name,
                    ));
                });
                if label.is_some_and(|l| l.clicked()) {
                    let open = header.is_open();
                    header.set_open(!open);
                }
                header.body(|ui| {
                    self.remote_subtree(ui, device, Some(&node.key));
                });
            } else {
                let icon = if node.kind == "smartlist" {
                    Icon::Smartlist
                } else {
                    Icon::Playlist
                };
                let selected = matches!(self.lit_source(),
                    Some(Source::Remote(d, Some(k))) if d == device && *k == node.key);
                let entry = widgets::tree_item_with(ui, selected, icon, &node.name)
                    .interact(egui::Sense::drag());
                let source = Source::Remote(device.to_owned(), Some(node.key.clone()));
                entry.dnd_set_drag_payload(SourceDrag(source));
                if entry.clicked() {
                    self.show_remote(device, Some(&node.key));
                }
                if self.remote.is_received(device) {
                    entry.styled_menu(|ui| self.received_menu(ui, device, &node.key, &node.name));
                }
            }
        }
    }
}

/// The tracks of a computer's library, or of one of its playlists in order.
fn remote_listings(lib: &Library, device: &str, node: Option<&str>) -> Vec<RemoteListing> {
    if let Some(key) = node {
        let uids = lib.remote_playlist_uids(device, key).unwrap_or_default();
        return lib.remote_tracks_of(device, &uids).unwrap_or_default();
    }
    let mut all = Vec::new();
    let mut after = 0;
    loop {
        let page = lib.remote_tracks(device, after, PAGE).unwrap_or_default();
        let Some(last) = page.last() else { break };
        after = last.row;
        all.extend(page);
    }
    all
}
