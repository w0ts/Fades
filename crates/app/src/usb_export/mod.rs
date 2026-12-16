//! USB Export: playlists and their tracks written to a key for DJ players (the writing is
//! `fades-usb`), and the keys written by it recognised when plugged in. Built into the app,
//! but plugged in the way an add-on is ([`crate::addon::register_builtin`]), so its page,
//! its work each frame and its guest reader take the same paths.

mod collect;
mod dates;
mod page;
mod task;

use std::collections::HashSet;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use fades_usb::key_guest::{CollectionSource, PlayersKey};
use fades_usb::own_match::CollectionIndex;

use crate::addon::{Addon, GuestReader, Host, Icon, Page, Services, egui};
use crate::i18n::tr;

/// Its name among the pages, and the page's id: a favorite is saved under both.
pub(crate) const NAME: &str = "Fades";
pub(crate) const PAGE: &str = "usb-export";

/// How often the collection a key is matched against is read again.
const COLLECTION_EVERY: Duration = Duration::from_secs(30);

/// The collection as a key is matched against it: its tracks' paths, and the content hashes
/// the library stores, by path.
#[derive(Debug, Default)]
struct Known {
    paths: Vec<String>,
    hashes: Vec<(String, [u32; 4])>,
}

#[derive(Debug, Default)]
pub(crate) struct UsbExport {
    page: page::UsbExportPage,
    known: Arc<RwLock<Arc<Known>>>,
    known_at: Option<Instant>,
}

impl UsbExport {
    /// Reads the collection in use again, now and then.
    fn follow_collection(&mut self, host: &mut dyn Host) {
        if self
            .known_at
            .is_some_and(|t| t.elapsed() < COLLECTION_EVERY)
        {
            return;
        }
        self.known_at = Some(Instant::now());
        let active: Vec<String> = host
            .collections()
            .into_iter()
            .filter(|c| c.active)
            .map(|c| c.id)
            .collect();
        // No collection ticked: every track.
        let scope: Option<HashSet<i64>> =
            (!active.is_empty()).then(|| host.collection_members(&active));
        let Some(library) = host.library() else {
            return;
        };
        let read = library.tracks().and_then(|rows| {
            Ok(Known {
                paths: rows
                    .into_iter()
                    .filter(|r| scope.as_ref().is_none_or(|s| s.contains(&r.id)))
                    .map(|r| r.path)
                    .collect(),
                hashes: library.stem_hashes()?,
            })
        });
        match read {
            Ok(known) => {
                if let Ok(mut held) = self.known.write() {
                    *held = Arc::new(known);
                }
            }
            Err(e) => log::warn!("usb export: cannot read the library to match keys: {e}"),
        }
    }
}

impl Addon for UsbExport {
    fn name(&self) -> String {
        NAME.into()
    }

    fn pages(&self) -> Vec<Page> {
        vec![Page {
            id: PAGE.into(),
            title: tr("USB Export").into(),
            hint: tr(
                "Your playlists on a USB stick for DJ players, with cues, grids and waveforms.",
            )
            .into(),
            busy: self.page.busy(),
            icon: Some(Icon::Drive),
            ..Page::default()
        }]
    }

    fn page_ui(&mut self, _id: &str, ui: &mut egui::Ui, host: &mut dyn Host) {
        self.page.ui(ui, host);
    }

    fn start(&mut self, services: Services, _host: &mut dyn Host) {
        self.page.start(&services.data_dir, services.pace);
    }

    fn tick(&mut self, ctx: &egui::Context, host: &mut dyn Host) {
        self.page.poll(ctx);
        self.follow_collection(host);
    }

    fn guest_readers(&self) -> Vec<Arc<dyn GuestReader>> {
        let known = self.known.clone();
        let source: CollectionSource = Arc::new(move || {
            let Ok(known) = known.read().map(|k| Arc::clone(&k)) else {
                return CollectionIndex::default();
            };
            CollectionIndex::new(known.paths.iter().cloned(), known.hashes.iter().cloned())
        });
        vec![Arc::new(PlayersKey::new(tr("CDJ USB stick"), source))]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::addon;

    #[test]
    fn it_reads_players_keys_and_an_empty_drive_is_not_one() {
        let readers = UsbExport::default().guest_readers();
        assert_eq!(readers.len(), 1);
        assert_eq!(readers[0].name(), "CDJ USB stick");
        let key = tempfile::tempdir().expect("key");
        assert!(!readers[0].detect(key.path()));
    }

    /// The page is the app's own: it shows and draws, and no add-on counts as plugged in.
    #[test]
    fn the_page_is_built_in_and_draws() {
        addon::register_builtin(Box::new(UsbExport::default()));
        let (mut app, _renderer) = crate::App::offline();
        let pages = addon::pages();
        assert_eq!(pages.len(), 1);
        assert_eq!(
            (pages[0].0.addon.as_str(), pages[0].0.page.as_str()),
            (NAME, PAGE)
        );
        assert!(!addon::present(), "no add-on's Preferences page");
        assert_eq!(addon::settings_title(), None);
        assert_eq!(addon::guest_readers().len(), 1);
        let key = pages[0].0.clone();
        let mut output = egui::Context::default().run_ui(egui::RawInput::default(), |ui| {
            assert!(addon::page_ui(&key, ui, &mut app));
        });
        output.textures_delta.clear();
        addon::unregister_all();
    }
}
