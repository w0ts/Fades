//! The browser's guest drives: which drives show as guests, their libraries
//! as their threads read them, their rows (read only: never imported,
//! edited or added to a playlist) and the GUESTS section of the tree.

use crate::toolkit::Space;
use crate::widgets::StyledMenu;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Receiver;

use eframe::egui::{self, RichText, Ui};
use fades_library::external::{ExternalLibrary, ExternalNode, ExternalTrack};
use fades_library::outside::Program;
use fades_library::outside::guest::{GuestKind, GuestReader};

use super::external::{Outside, row, tracks_at, with_marks};
use super::walk::Fold;
use super::{Browser, BrowserAction, Source};
use crate::guests::loader::{self, Update};
use crate::guests::{self, Candidate, GuestTrack};
use crate::i18n::tr;
use crate::widgets;

/// A guest drive and what was read of it.
pub(super) struct Guest {
    pub(super) id: u64,
    pub(super) root: PathBuf,
    /// The volume name.
    pub(super) name: String,
    /// Read as files whatever it holds ("Show as files").
    files: bool,
    kind: Option<GuestKind>,
    pub(super) library: ExternalLibrary,
    /// The user's own drive: per track, the collection's path.
    own: Option<Vec<Option<String>>>,
    /// A one-library drive: per track, its analysis file, read when the
    /// track loads before its cues and grid came.
    analysis: Vec<String>,
    failed: Option<String>,
    /// The reading thread, while it reads.
    updates: Option<Receiver<Update>>,
}

impl Guest {
    fn new(id: u64, drive: &Candidate) -> Self {
        Self {
            id,
            root: PathBuf::from(&drive.root),
            name: drive.name.clone(),
            files: false,
            kind: None,
            library: ExternalLibrary::default(),
            own: None,
            analysis: Vec::new(),
            failed: None,
            updates: None,
        }
    }

    /// Reads the drive (again) from scratch.
    fn read(&mut self, readers: &[Arc<dyn GuestReader>], ctx: Option<egui::Context>) {
        self.kind = None;
        self.library = ExternalLibrary::default();
        self.own = None;
        self.analysis = Vec::new();
        self.failed = None;
        let files = self.files;
        self.updates = Some(loader::start(
            self.root.clone(),
            readers.to_vec(),
            files,
            ctx,
        ));
    }

    /// Takes what the thread sent; whether the library changed.
    fn poll(&mut self) -> bool {
        let mut changed = false;
        loop {
            let Some(updates) = &self.updates else {
                return changed;
            };
            match updates.try_recv() {
                Ok(update) => {
                    changed = true;
                    self.apply(update);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return changed,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.updates = None;
                    return true;
                }
            }
        }
    }

    fn apply(&mut self, update: Update) {
        match update {
            Update::Kind(kind) => self.kind = Some(kind),
            Update::Library(read) => {
                self.library = read.library;
                self.own = read.own;
            }
            Update::Rows(rows) => {
                self.library = rows.library;
                self.analysis = rows.analysis;
            }
            Update::Marks(marks) => {
                for (i, found) in marks {
                    if let Some(track) = self.library.tracks.get_mut(i) {
                        track.cues = found.cues;
                        track.grid = found.grid;
                    }
                }
            }
            Update::Files(tracks) => self.library.tracks.extend(tracks),
            Update::Tags(tagged) => {
                for (i, track) in tagged {
                    if let Some(old) = self.library.tracks.get_mut(i) {
                        *old = track;
                    }
                }
            }
            Update::Failed(e) => self.failed = Some(e),
        }
    }

    /// The name the tree shows.
    pub(super) fn label(&self) -> String {
        if self.own.is_some() {
            tr("Your key").to_owned()
        } else {
            self.name.clone()
        }
    }

    /// What it holds and how far its reading went.
    fn status(&self, readers: &[Arc<dyn GuestReader>]) -> String {
        let kind = self.kind.as_ref().map_or_default(|k| k.name(readers));
        if let Some(e) = &self.failed {
            return format!("{kind} — {e}");
        }
        let count = self.library.tracks.len();
        let reading = if self.updates.is_some() {
            format!(" {}", tr("(reading)"))
        } else {
            String::new()
        };
        format!("{kind} · {count}{reading}")
    }
}

/// The guest drives plugged in, and what decides them.
#[derive(Default)]
pub(super) struct GuestDrives {
    pub(super) list: Vec<Guest>,
    /// The add-on's readers, asked first on a guest drive.
    readers: Vec<Arc<dyn GuestReader>>,
    /// The drives switched "Not a guest drive", by volume name (a copy of
    /// the setting).
    not_guest: Vec<String>,
    /// The last guest's number.
    next: u64,
    /// Guests that left since the app last asked.
    left: Vec<u64>,
    /// The scratch folder of the guests' realtime stems; none: guests'
    /// tracks get no stems.
    stems: Option<PathBuf>,
}

/// A guest's track to load: its row (with its marks) and what the history
/// notes of it.
#[derive(Debug, Clone)]
pub struct GuestLoad {
    pub track: ExternalTrack,
    pub play: GuestTrack,
}

impl Browser {
    /// Where the guests' realtime stems go (`guests::stems`); none: they
    /// get none.
    pub(crate) fn set_guest_stems(&mut self, folder: Option<PathBuf>) {
        self.scan.guests.stems = folder;
    }

    /// The scratch stem file of the guest `guest`'s track `file`.
    pub(crate) fn guest_stem_file(&self, guest: u64, file: &std::path::Path) -> Option<PathBuf> {
        let base = self.scan.guests.stems.as_ref()?;
        Some(guests::stems::stem_file(base, guest, file))
    }

    /// Removes every guest's stems (at quit).
    pub(crate) fn clear_guest_stems(&self) {
        if let Some(base) = &self.scan.guests.stems {
            guests::stems::remove(base);
        }
    }

    /// Removes the stems `saved` (and their guest's folder) when their
    /// guest left while they were made.
    pub(super) fn drop_left_guest_stems(&self, saved: &std::path::Path) {
        let Some(base) = &self.scan.guests.stems else {
            return;
        };
        let present: Vec<u64> = self.scan.guests.list.iter().map(|g| g.id).collect();
        if let Some(folder) = guests::stems::left_behind(base, saved, &present) {
            guests::stems::remove(&folder);
        }
    }

    /// The readers an add-on brings, asked first on every guest drive.
    pub(crate) fn set_guest_readers(&mut self, readers: Vec<Arc<dyn GuestReader>>) {
        self.scan.guests.readers = readers;
    }

    /// The drives switched "Not a guest drive" (by volume name).
    pub fn set_not_guest_drives(&mut self, names: &[String]) {
        if self.scan.guests.not_guest != names {
            self.scan.guests.not_guest = names.to_vec();
            self.sync_guests();
        }
    }

    /// Opens a guest for every new candidate and drops those gone.
    pub(super) fn sync_guests(&mut self) {
        let drives = &self.scan.drives;
        let wanted = guests::candidates(
            drives.mounted(),
            &drives.watched().roots,
            &self.scan.guests.not_guest,
        );
        let (kept, gone): (Vec<Guest>, Vec<Guest>) = std::mem::take(&mut self.scan.guests.list)
            .into_iter()
            .partition(|g| {
                wanted
                    .iter()
                    .any(|c| c.root == g.root.display().to_string())
            });
        self.scan.guests.list = kept;
        for guest in gone {
            self.leave(guest.id);
        }
        for drive in wanted {
            if self
                .scan
                .guests
                .list
                .iter()
                .any(|g| g.root.display().to_string() == drive.root)
            {
                continue;
            }
            self.scan.guests.next += 1;
            let mut guest = Guest::new(self.scan.guests.next, &drive);
            guest.read(&self.scan.guests.readers, self.ctx.clone());
            self.scan.guests.list.push(guest);
        }
    }

    /// A guest left: the list goes back to the collection if it showed it.
    fn leave(&mut self, id: u64) {
        self.scan.guests.left.push(id);
        if let Some(base) = &self.scan.guests.stems {
            guests::stems::remove(&guests::stems::guest_folder(base, id));
        }
        if matches!(self.source, Source::External(Outside::Guest(g), _) if g == id) {
            self.show(Source::Collection);
        }
    }

    /// Takes what the guests' threads read; the list follows the guest it
    /// shows.
    pub(super) fn poll_guests(&mut self) {
        let mut shown_changed = false;
        for guest in &mut self.scan.guests.list {
            let shown =
                matches!(self.source, Source::External(Outside::Guest(g), _) if g == guest.id);
            shown_changed |= guest.poll() && shown;
        }
        if shown_changed {
            self.recompute();
        }
    }

    /// The guests that left since the last call.
    pub fn take_left_guests(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.scan.guests.left)
    }

    pub(super) fn guest(&self, id: u64) -> Option<&Guest> {
        self.scan.guests.list.iter().find(|g| g.id == id)
    }

    /// The guests' names and their number of tracks (tests).
    #[cfg(test)]
    pub fn guest_list(&self) -> Vec<(u64, String, usize)> {
        self.scan
            .guests
            .list
            .iter()
            .map(|g| (g.id, g.label(), g.library.tracks.len()))
            .collect()
    }

    /// Forgets the cues and grids read of the guest `id`'s tracks, as
    /// before they come (tests).
    #[cfg(test)]
    pub fn forget_guest_marks(&mut self, id: u64) {
        if let Some(guest) = self.scan.guests.list.iter_mut().find(|g| g.id == id) {
            for track in &mut guest.library.tracks {
                track.cues.clear();
                track.grid = None;
            }
        }
    }

    /// Whether the guests' threads are done (tests).
    #[cfg(test)]
    pub fn guests_read(&self) -> bool {
        self.scan.guests.list.iter().all(|g| g.updates.is_none())
    }

    /// Whether the guest `id`'s row shows its playlists (tests).
    #[cfg(test)]
    pub fn guest_open(&self, id: u64) -> bool {
        self.is_open(&Fold::Outside(Outside::Guest(id), Vec::new()))
    }

    /// How many of the guest `id`'s playlists the tree encoder steps
    /// through (tests).
    #[cfg(test)]
    pub fn guest_stops(&self, id: u64) -> usize {
        self.stops()
            .iter()
            .filter(|s| {
                matches!(s, super::walk::Stop::Source(Source::External(Outside::Guest(g), at))
                    if *g == id && !at.is_empty())
            })
            .count()
    }

    /// Whether the tree encoder's last row before the pages at the foot of
    /// the pane belongs to the guest `id` (tests).
    #[cfg(test)]
    pub fn guest_walked_last(&self, id: u64) -> bool {
        matches!(
            self.stops()
                .iter()
                .rfind(|s| !matches!(s, super::walk::Stop::Page(_))),
            Some(super::walk::Stop::Source(Source::External(Outside::Guest(g), _))) if *g == id
        )
    }

    /// Shows the guest `id` (tests).
    #[cfg(test)]
    pub fn show_guest(&mut self, id: u64) {
        self.show(Source::External(Outside::Guest(id), Vec::new()));
    }

    /// Searches the list shown (tests).
    #[cfg(test)]
    pub fn search_shown(&mut self, text: &str) -> Vec<i64> {
        self.search = text.to_owned();
        self.recompute();
        self.view.clone()
    }

    /// Shows the history session `session` (tests).
    #[cfg(test)]
    pub fn show_history(&mut self, session: i64) {
        self.show(Source::History(session));
    }

    /// Why the shown row `id` is greyed (tests).
    #[cfg(test)]
    pub fn shown_away(&self, id: i64) -> Option<String> {
        self.row_away(id, &self.row(id)?.path)
    }

    /// Whether the list shows the collection (tests).
    #[cfg(test)]
    pub fn shows_collection(&self) -> bool {
        self.source == Source::Collection
    }

    /// The rows of the guest `id` under `at`: the user's own drive's rows
    /// are the collection's tracks; the others get negative ids.
    pub(super) fn list_guest(&mut self, id: u64, at: &[usize]) -> Vec<i64> {
        let Some(guest) = self.scan.guests.list.iter().find(|g| g.id == id) else {
            return Vec::new();
        };
        let mut ids = Vec::new();
        for t in tracks_at(&guest.library, at) {
            let own = guest.own.as_ref().and_then(|o| o.get(t)?.as_deref());
            if let Some(&known) = own.and_then(|path| self.by_path.get(path)) {
                ids.push(known);
                continue;
            }
            let row_id = -(self.external.len() as i64) - 1;
            self.external.push(row(row_id, &guest.library.tracks[t]));
            self.external_origin.push(Some(t));
            ids.push(row_id);
        }
        ids
    }

    /// Whether the row `id` of the list shown is read only: a guest's.
    pub(super) fn read_only(&self, id: i64) -> bool {
        id < 0
            && matches!(
                self.source,
                Source::External(Outside::Guest(_), _) | Source::History(_) | Source::Remote(..)
            )
    }

    /// The guest's track `id` (a row of the guest shown), as it loads.
    pub fn guest_load(&self, id: i64) -> Option<GuestLoad> {
        let Source::External(Outside::Guest(gid), _) = self.source else {
            return None;
        };
        let guest = self.guest(gid)?;
        let index = (*self.external_origin.get(usize::try_from(-id - 1).ok()?)?)?;
        let mut track = guest.library.tracks.get(index)?.clone();
        if track.path.is_empty() {
            // Not on this drive.
            return None;
        }
        match &guest.kind {
            Some(GuestKind::Reader(r)) => {
                if let Some(marks) = self
                    .scan
                    .guests
                    .readers
                    .get(*r)
                    .and_then(|reader| reader.marks(&guest.root, index, &track))
                {
                    track.cues = marks.cues;
                    track.grid = marks.grid;
                }
            }
            Some(GuestKind::Program(Program::Serato, _)) => {
                track = with_marks(Some(Program::Serato), &track);
            }
            Some(GuestKind::CollectionFile(_)) => {
                let lib = self.lib.as_ref().ok();
                track = fades_library::outside::collection_file::with_lead(lib, &track);
            }
            Some(GuestKind::OneLibrary) if track.cues.is_empty() && track.grid.is_none() => {
                // Its cues and grid have not come (yet): read them now.
                if let Some(file) = guest.analysis.get(index).filter(|f| !f.is_empty()) {
                    let marks = fades_library::outside::onelibrary::marks(&guest.root, file);
                    track.cues = marks.cues;
                    track.grid = marks.grid;
                }
            }
            _ => {}
        }
        let key = if track.key_text.is_empty() {
            track
                .musical_key
                .and_then(fades_formats::nml::MusicalKey::from_value)
                .map_or_default(fades_formats::nml::MusicalKey::open_key)
        } else {
            track.key_text.clone()
        };
        let play = GuestTrack {
            guest: gid,
            play: fades_library::GuestPlay {
                artist: track.artist.clone(),
                title: track.title.clone(),
                bpm: track.bpm.or(track.grid.as_ref().map(|g| g.bpm)),
                key,
                source: guest.name.clone(),
            },
        };
        Some(GuestLoad { track, play })
    }

    /// Why the row `id` shows greyed: a guest's track that is not on its
    /// drive, a track on a drive that is not connected, or one whose audio
    /// is only on another device.
    pub(super) fn row_away(&self, id: i64, path: &str) -> Option<String> {
        if id < 0 && matches!(self.source, Source::Remote(..)) {
            return self.remote_away(id);
        }
        if path.is_empty() && matches!(self.source, Source::External(Outside::Guest(_), _)) {
            return (id < 0).then(|| tr("Not on this key").to_owned());
        }
        self.unavailable(path)
    }

    /// Reads the guest `id` as files, or as what it holds again.
    fn read_as_files(&mut self, id: u64, files: bool) {
        let (readers, ctx) = (self.scan.guests.readers.clone(), self.ctx.clone());
        if let Some(guest) = self.scan.guests.list.iter_mut().find(|g| g.id == id) {
            guest.files = files;
            guest.read(&readers, ctx);
        }
        if matches!(self.source, Source::External(Outside::Guest(g), _) if g == id) {
            self.show(Source::External(Outside::Guest(id), Vec::new()));
        }
    }

    /// A guest's right-click menu.
    pub(super) fn guest_menu(&mut self, ui: &mut Ui, id: u64) {
        let Some(guest) = self.guest(id) else { return };
        let (files, name) = (guest.files, guest.name.clone());
        let (label, hint) = if files {
            ("Show as library", "Reads the drive's library again")
        } else {
            ("Show as files", "Lists the drive's audio files as they are")
        };
        if ui.button(tr(label)).on_hover_text(tr(hint)).clicked() {
            self.read_as_files(id, !files);
            ui.close();
        }
        let mut guest_drive = true;
        if ui
            .checkbox(&mut guest_drive, tr("Guest drive"))
            .on_hover_text(tr(
                "Off: this drive never opens as a guest again (remembered by its name)",
            ))
            .changed()
        {
            self.tree_actions
                .push(BrowserAction::GuestDrive { name, guest: false });
            ui.close();
        }
    }

    /// GUESTS: a guest per drive, its playlists under it, and the drives
    /// switched off (to switch them on again).
    pub(super) fn guests_tree(&mut self, ui: &mut Ui) {
        self.poll_guests();
        let off: Vec<String> = self
            .scan
            .drives
            .mounted()
            .iter()
            .map(|root| guests::volume_name(root))
            .filter(|name| self.scan.guests.not_guest.contains(name))
            .collect();
        if self.scan.guests.list.is_empty() && off.is_empty() {
            return;
        }
        ui.add_space(Space::L);
        let open = ui
            .horizontal(|ui| self.caption_row(ui, "guests", "GUESTS").0)
            .inner;
        if !open {
            return;
        }
        let names: Vec<String> = self
            .scan
            .guests
            .list
            .iter()
            .map(|g| g.name.clone())
            .collect();
        let ids: Vec<u64> = self.scan.guests.list.iter().map(|g| g.id).collect();
        for (i, id) in ids.into_iter().enumerate() {
            self.guest_entry(ui, id, fold_key(&names, i));
        }
        for name in off {
            let entry = widgets::tree_item(ui, false, RichText::new(format!("⏏  {name}")).weak());
            entry.styled_menu(|ui| {
                let mut guest_drive = false;
                if ui.checkbox(&mut guest_drive, tr("Guest drive")).changed() {
                    self.tree_actions.push(BrowserAction::GuestDrive {
                        name: name.clone(),
                        guest: true,
                    });
                    ui.close();
                }
            });
        }
    }

    /// A guest's row, folding its playlists; the fold is kept between runs
    /// under `key` (`fold_key`).
    fn guest_entry(&mut self, ui: &mut Ui, id: u64, key: (String, usize)) {
        let Some(guest) = self.guest(id) else { return };
        let kind = Outside::Guest(id);
        let (label, status, root) = (
            guest.label(),
            guest.status(&self.scan.guests.readers),
            guest.root.display().to_string(),
        );
        // The drive's kind and count only on hover, not as a line of its own.
        let hover = format!("{root}\n{status}");
        let top: Vec<ExternalNode> = guest.library.playlists.clone();
        let selected = self.lit_source() == Some(&Source::External(kind, Vec::new()));
        let fold_id = ui.make_persistent_id(("guest-drive", key));
        let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
            ui.ctx(),
            fold_id,
            true,
        );
        let fold = Fold::Outside(kind, Vec::new());
        if let Some(open) = self.forced_open(&fold) {
            state.set_open(open);
        }
        let header = ui.horizontal(|ui| {
            let spacing = ui.spacing().item_spacing;
            ui.spacing_mut().item_spacing.x = 0.0;
            state.show_toggle_button(ui, egui::collapsing_header::paint_default_icon);
            ui.spacing_mut().item_spacing = spacing;
            widgets::tree_item(ui, selected, format!("⏏  {label}")).on_hover_text(hover)
        });
        let response = header.inner;
        if response.clicked() {
            self.open_outside(kind, Vec::new());
        }
        response.styled_menu(|ui| self.guest_menu(ui, id));
        state.show_body_indented(&header.response, ui, |ui| {
            ui.push_id(kind, |ui| {
                for (i, node) in top.iter().enumerate() {
                    self.outside_node(ui, kind, node, &[i]);
                }
            });
        });
        self.remember_fold(ui.ctx(), fold_id, fold);
    }
}

/// What the `i`th guest's fold is kept under between runs: its volume name,
/// and how many guests before it have the same name (two drives of one
/// name fold apart).
fn fold_key(names: &[String], i: usize) -> (String, usize) {
    let name = names.get(i).cloned().unwrap_or_default();
    let before = names.iter().take(i).filter(|n| **n == name).count();
    (name, before)
}

#[cfg(test)]
mod tests {
    use super::fold_key;

    #[test]
    fn a_drive_folds_by_its_name_and_namesakes_apart() {
        let names: Vec<String> = ["KEY", "USB", "KEY"].map(String::from).to_vec();
        assert_eq!(fold_key(&names, 0), ("KEY".to_owned(), 0));
        assert_eq!(fold_key(&names, 1), ("USB".to_owned(), 0));
        assert_eq!(fold_key(&names, 2), ("KEY".to_owned(), 1));
    }
}
