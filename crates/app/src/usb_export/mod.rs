//! USB Export: playlists and their tracks written to a key for DJ players (the writing is
//! `fades-usb`), and the keys written by it recognised when plugged in. Built into the app,
//! but plugged in the way an add-on is ([`crate::addon::register_builtin`]), so its page,
//! its work each frame and its guest reader take the same paths.

mod collect;
mod dates;
mod page;
mod task;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use fades_library::Library;
use fades_usb::key_guest::{CollectionSource, PlayersKey};
use fades_usb::own_match::CollectionIndex;

use crate::addon::{Addon, GuestReader, Host, Icon, Page, Services, egui};
use crate::i18n::tr;

/// Its name among the pages, and the page's id: a favorite is saved under both.
pub(crate) const NAME: &str = "Fades";
pub(crate) const PAGE: &str = "usb-export";

/// How often the collections ticked are looked at again.
const COLLECTION_EVERY: Duration = Duration::from_secs(30);

/// The tracks a key is matched against: those of the collections ticked, `None` for every
/// track.
type Scope = Option<HashSet<i64>>;

#[derive(Debug, Default)]
pub(crate) struct UsbExport {
    page: page::UsbExportPage,
    /// The library's file; `None`: no library to match keys against.
    library: Option<PathBuf>,
    scope: Arc<RwLock<Scope>>,
    scoped_at: Option<Instant>,
}

impl UsbExport {
    /// The page for the library in the file `library`.
    pub(crate) fn of(library: PathBuf) -> Self {
        Self {
            library: Some(library),
            ..Self::default()
        }
    }

    /// Follows the collections ticked, now and then.
    fn follow_collection(&mut self, host: &mut dyn Host) {
        if self
            .scoped_at
            .is_some_and(|t| t.elapsed() < COLLECTION_EVERY)
        {
            return;
        }
        self.scoped_at = Some(Instant::now());
        let active: Vec<String> = host
            .collections()
            .into_iter()
            .filter(|c| c.active)
            .map(|c| c.id)
            .collect();
        // No collection ticked: every track.
        let scope = (!active.is_empty()).then(|| host.collection_members(&active));
        if let Ok(mut held) = self.scope.write() {
            *held = scope;
        }
    }
}

/// A track's path and its content hash.
type Hashed = (String, [u32; 4]);

/// What a key is matched against: the paths of the tracks in `scope`, and the content hashes
/// stored. Reads the whole library in the file `library`: for the thread that reads a key.
fn collection(library: &Path, scope: &Scope) -> fades_library::Result<(Vec<String>, Vec<Hashed>)> {
    let library = Library::open(library)?;
    let paths = library
        .tracks()?
        .into_iter()
        .filter(|r| scope.as_ref().is_none_or(|s| s.contains(&r.id)))
        .map(|r| r.path)
        .collect();
    Ok((paths, library.stem_hashes()?))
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

    fn quit_task(&self) -> Option<&'static str> {
        self.page.busy().then_some("Exporting to the USB key")
    }

    fn guest_readers(&self) -> Vec<Arc<dyn GuestReader>> {
        let (library, scope) = (self.library.clone(), Arc::clone(&self.scope));
        let source: CollectionSource = Arc::new(move || {
            let Some(library) = &library else {
                return CollectionIndex::default();
            };
            let scope = scope.read().map_or(None, |s| s.clone());
            match collection(library, &scope) {
                Ok((paths, hashes)) => CollectionIndex::new(paths, hashes),
                Err(e) => {
                    log::warn!("usb export: cannot read the library to match keys: {e}");
                    CollectionIndex::default()
                }
            }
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

    #[test]
    fn a_key_is_matched_against_the_tracks_of_the_collections_ticked() {
        let dir = tempfile::tempdir().expect("dir");
        let file = dir.path().join("library.sqlite");
        let mut lib = Library::open(&file).expect("library");
        let [one, two] = ["one.wav", "two.wav"].map(|name| {
            let path = dir.path().join(name);
            std::fs::write(&path, b"RIFF").expect("track");
            lib.add_file(&path).expect("added")
        });
        lib.set_stem_hash(two, Some([1, 2, 3, 4])).expect("hash");
        let path = |id| lib.track(id).expect("read").expect("there").path;

        let (paths, hashes) = collection(&file, &None).expect("read");
        assert_eq!(paths, [path(one), path(two)], "nothing ticked: every track");
        assert_eq!(hashes, [(path(two), [1, 2, 3, 4])]);
        let (paths, _) = collection(&file, &Some(HashSet::from([two]))).expect("read");
        assert_eq!(paths, [path(two)]);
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
