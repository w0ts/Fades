//! Reads a guest drive on a thread of its own: finds what it holds, then
//! reads it (a library at once; a one-library drive's rows at once and its
//! tracks' cues and grids after; or its files in batches). The UI only takes
//! what the thread sends.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};

use eframe::egui;
use fades_library::external::ExternalTrack;
use fades_library::outside::guest::{self, GuestKind, GuestMarks, GuestRead, GuestReader};
use fades_library::outside::onelibrary::{self, Rows};

/// How many tracks' cues and grids go out together.
const MARKS_BATCH: usize = 64;

/// What the thread found.
#[derive(Debug)]
pub enum Update {
    /// How the drive is read.
    Kind(GuestKind),
    /// The whole library.
    Library(GuestRead),
    /// A one-library drive's tracks and playlists, their cues and grids to
    /// come (`Marks`).
    Rows(Rows),
    /// Tracks' cues and grids, by index.
    Marks(Vec<(usize, GuestMarks)>),
    /// More rows, from the files' names.
    Files(Vec<ExternalTrack>),
    /// Rows read again with their tags, by index.
    Tags(Vec<(usize, ExternalTrack)>),
    Failed(String),
    /// The drive's analysis file (`fades_library::drive_analysis`), its
    /// changed tracks left out; read last.
    Analysis(Result<Option<fades_library::drive_analysis::Decoded>, String>),
}

/// Starts reading the drive at `root`; `files`: read it as files whatever
/// it holds.
pub fn start(
    root: PathBuf,
    readers: Vec<Arc<dyn GuestReader>>,
    files: bool,
    ctx: Option<egui::Context>,
) -> Receiver<Update> {
    let (tx, rx) = mpsc::channel();
    let shown = root.display().to_string();
    let spawned = std::thread::Builder::new()
        .name("guest".into())
        .spawn(move || {
            let mut send = |update: Update| {
                let sent = tx.send(update).is_ok();
                if let Some(ctx) = &ctx {
                    ctx.request_repaint();
                }
                sent
            };
            read(&root, &readers, files, &mut send);
            send(Update::Analysis(
                fades_library::drive_analysis::read_trusted(&root),
            ));
        });
    if let Err(e) = spawned {
        log::warn!("guests: cannot read {shown}: {e}");
    }
    rx
}

/// What the thread does: finds the kind, then reads.
pub fn read(
    root: &std::path::Path,
    readers: &[Arc<dyn GuestReader>],
    files: bool,
    send: &mut dyn FnMut(Update) -> bool,
) {
    let kind = if files {
        GuestKind::Files
    } else {
        guest::guest_kind(root, readers)
    };
    if !send(Update::Kind(kind.clone())) {
        return;
    }
    if kind == GuestKind::Files {
        super::files::stream(root, send);
        return;
    }
    if kind == GuestKind::OneLibrary {
        one_library(root, send);
        return;
    }
    let update = match guest::read_guest(&kind, root, readers) {
        Ok(read) => Update::Library(read),
        Err(e) => Update::Failed(e),
    };
    send(update);
}

/// A one-library drive: its rows as soon as its database is read, then its
/// tracks' cues and grids in batches.
fn one_library(root: &std::path::Path, send: &mut dyn FnMut(Update) -> bool) {
    let rows = match onelibrary::read_rows(root) {
        Ok(rows) => rows,
        Err(e) => {
            send(Update::Failed(e.to_string()));
            return;
        }
    };
    let analysis = rows.analysis.clone();
    if !send(Update::Rows(rows)) {
        return;
    }
    for (batch, files) in analysis.chunks(MARKS_BATCH).enumerate() {
        let marks = files
            .iter()
            .enumerate()
            .filter(|(_, file)| !file.trim().is_empty())
            .map(|(i, file)| (batch * MARKS_BATCH + i, onelibrary::marks(root, file)))
            .collect();
        if !send(Update::Marks(marks)) {
            return;
        }
    }
}
