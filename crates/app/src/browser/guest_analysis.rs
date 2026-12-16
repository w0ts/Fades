//! "Analyse" on a guest drive's row: its tracks analysed for Next in the
//! background (`crate::guest_analysis`), the result written to the drive
//! and read by Next at once; a drive that cannot be written says so.

use eframe::egui::Ui;
use fades_library::drive_analysis::{self, TrackAnalysis};
use fades_library::external::ExternalTrack;
use fades_library::matching::meta;

use super::Browser;
use crate::guest_analysis::{Shared, Track};
use crate::guests::next_pool::DriveFile;
use crate::i18n::tr;

/// What a guest track's tags give the analysis already: the genre and
/// label as matching reads them, the rating, and the tempo and key to fall
/// back on.
pub(super) fn tags_of(track: &ExternalTrack) -> TrackAnalysis {
    let row = super::external::row(0, track);
    TrackAnalysis {
        bpm: row.bpm.filter(|b| *b > 0.0),
        key: row.musical_key.filter(|k| *k < 24),
        genre: meta::genre(&row, None),
        label: meta::label(&row, None),
        measures: vec![("rating".to_owned(), meta::stars(&row))],
        ..TrackAnalysis::default()
    }
}

impl Browser {
    /// Starts analysing the guest `id`'s tracks for Next.
    pub(super) fn analyse_guest(&mut self, id: u64) {
        let Some(guest) = self.guest(id) else { return };
        let tracks: Vec<Track> = guest
            .library
            .tracks
            .iter()
            .filter(|t| !t.path.is_empty())
            .map(|t| Track {
                path: t.path.clone().into(),
                name: if t.artist.is_empty() {
                    t.title.clone()
                } else {
                    format!("{} - {}", t.artist, t.title)
                },
                tags: tags_of(t),
            })
            .collect();
        let shared = Shared {
            pace: self.analysis.pace.clone(),
            hold: self.analysis.hold.clone(),
            sound: std::sync::Arc::clone(&self.analysis.sound),
        };
        let root = guest.root.clone();
        let ctx = self.ctx.clone();
        if !self
            .scan
            .guests
            .in_next
            .analysing
            .start((id, root), tracks, shared, ctx)
        {
            crate::toast::warning(tr("Another drive is being analysed."));
        }
    }

    /// Takes the drive analysis that ended: Next reads its file at once.
    pub(super) fn poll_guest_analysis(&mut self) {
        let Some((id, result)) = self.scan.guests.in_next.analysing.poll() else {
            return;
        };
        let Some(guest) = self.scan.guests.list.iter_mut().find(|g| g.id == id) else {
            return;
        };
        match result {
            Ok(decoded) => {
                let trusted = drive_analysis::trusted(&guest.root, decoded);
                guest.set_file(Some(DriveFile::of(Ok(Some(trusted)))));
                crate::toast::info(format!("{} {}", tr("Analysed for Next:"), guest.name));
            }
            Err(e) => {
                log::warn!("drive analysis: {} not written: {e}", guest.root.display());
                crate::toast::error(format!(
                    "{} {} ({e})",
                    tr("Cannot write the analysis to this drive:"),
                    guest.name
                ));
            }
        }
    }

    /// The guest menu's "Analyse" entry.
    pub(super) fn analyse_menu_item(&mut self, ui: &mut Ui, id: u64) {
        let running = self.scan.guests.in_next.analysing.running();
        let label = if running == Some(id) {
            "Analysing…"
        } else {
            "Analyse"
        };
        let item = ui.add_enabled_ui(running.is_none(), |ui| {
            crate::widgets::menu_item(ui, tr(label))
        });
        if item
            .inner
            .on_hover_text(tr(
                "Analyses this drive's tracks for Next and writes the result on the drive; they are not added to the library",
            ))
            .clicked()
        {
            self.analyse_guest(id);
            ui.close();
        }
    }

    /// The drive analysis bar, while one runs.
    pub(super) fn drive_analysis_job(&self) -> Option<crate::background_jobs::Job> {
        self.scan
            .guests
            .in_next
            .analysing
            .job(self.analysis.pace.is_paced())
    }

    /// Analyses the guest `id` as its menu does, and waits for the result
    /// (tests).
    #[cfg(test)]
    pub(crate) fn analyse_guest_now(&mut self, id: u64) -> Result<(), String> {
        self.analyse_guest(id);
        let (gid, result) = self
            .scan
            .guests
            .in_next
            .analysing
            .wait()
            .ok_or("no analysis started")?;
        let guest = self.scan.guests.list.iter_mut().find(|g| g.id == gid);
        let guest = guest.ok_or("the guest left")?;
        let decoded = result?;
        let trusted = drive_analysis::trusted(&guest.root, decoded);
        guest.set_file(Some(DriveFile::of(Ok(Some(trusted)))));
        Ok(())
    }
}
