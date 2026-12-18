//! The add-ons in files of their own ([`crate::addon::files`]): opened when the app starts,
//! asked about once, and added from a file the person picks.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use eframe::egui::Context;

use crate::App;
use crate::addon::files::{self, AddonFile, Fate, Opener};
use crate::addon::mark::{self, Origin};
use crate::i18n::tr;
use crate::modal::{self, Ask};
use crate::prefs::AddonListed;
use crate::support::update::{UpdateSource, install};
use crate::toast;

const TITLE: &str = "Add-on";
const CANNOT_OPEN: &str =
    "Cannot open {addon}. Add its file again: Preferences, General, Add an Add-on…";
const OTHER_BUILD: &str = "{addon} is made for another version of Fades: it does not open.";

/// How often a file being fetched is looked after.
const FETCH_PACE: Duration = Duration::from_millis(250);

/// An add-on's file for this build: its name and bytes; `None`: there is none.
type Fetched = Result<Option<(String, Vec<u8>)>, String>;

#[derive(Debug, Default)]
pub(crate) struct AddonFiles {
    /// How this program opens them, and from which folder; `None`: it opens none.
    source: Option<(Opener, PathBuf)>,
    /// Those in the folder.
    files: Vec<AddonFile>,
    /// The files that may have ended the app the last time.
    ended: Vec<String>,
    /// Still to be asked about.
    asking: VecDeque<AddonFile>,
    ask: Option<Ask<()>>,
    /// The names of those open now.
    open: Vec<String>,
    /// The files for this build being fetched, each for one of another build.
    fetching: Vec<(AddonFile, Receiver<Fetched>)>,
    /// Frames still to be drawn before those opened count as working.
    untried: u8,
}

fn named(text: &str, file: &AddonFile) -> String {
    tr(text).replace(
        "{addon}",
        &format!("{} {}", file.mark.name, file.mark.version),
    )
}

/// The question about `file`.
fn question(file: &AddonFile, ended: bool) -> Ask<()> {
    let text = named(
        "{addon} is not part of Fades. It can do everything Fades can: use your files, the \
         network and the audio inputs.\n\nmacOS blocks downloaded add-ons. If you add this one, \
         Fades unblocks it for you.\n\nAdd it only if you trust who gave it to you.",
        file,
    );
    let text = if ended {
        let before = named("Fades closed while it opened {addon} the last time.", file);
        format!("{before}\n\n{text}")
    } else {
        text
    };
    Ask::new(TITLE, text).cancel("Don't Add").button("Add", ())
}

impl App {
    /// Opens the add-ons the person said yes to, before the add-ons start. The others are
    /// asked about once the window is there.
    pub(crate) fn open_addon_files(&mut self, opener: Opener) {
        self.open_addon_files_in(opener, files::folder());
    }

    fn open_addon_files_in(&mut self, opener: Opener, folder: PathBuf) {
        self.addon_files.files = files::scan(&folder);
        self.addon_files.ended = files::ended_the_app(&folder);
        // Noted: those it opens now are written down anew.
        files::started(&folder);
        self.addon_files.source = Some((opener, folder));
        for file in files::current(self.addon_files.files.clone(), opener.build) {
            let ended = &self.addon_files.ended;
            match files::fate(&file, opener.build, &self.settings.addon_answers, ended) {
                Fate::Opens => {
                    if let Some(addon) = self.open_addon_file(&file) {
                        crate::addon::register(vec![addon]);
                    }
                }
                Fate::Asks => self.addon_files.asking.push_back(file),
                Fate::OtherBuild => self.fetch_addon_file(file),
                Fate::Off => {}
            }
        }
        self.list_addon_files();
    }

    /// The app was changed without `file`, which is for another build: fetches the one for
    /// this build from where `file` says, if the person had said yes to it.
    fn fetch_addon_file(&mut self, file: AddonFile) {
        let app = crate::support::version();
        let origin = files::fetches(&file, app, &self.settings.addon_answers).cloned();
        let offline = fades_formats::env::var_os("FADES_NO_UPDATE_CHECK").is_some();
        let Some(Origin {
            repo,
            prefix,
            token,
        }) = origin.filter(|_| !offline)
        else {
            toast::warning(named(OTHER_BUILD, &file));
            return;
        };
        let source = UpdateSource::new(&repo, &prefix, &file.mark.name).with_token(&token);
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            tx.send(install::addon_for(&source, app)).ok();
        });
        self.addon_files.fetching.push((file, rx));
    }

    /// Takes the files fetched.
    fn take_fetched_addons(&mut self, ctx: &Context) {
        for (file, rx) in std::mem::take(&mut self.addon_files.fetching) {
            match rx.try_recv() {
                Ok(fetched) => self.use_fetched_addon(&file, fetched),
                Err(TryRecvError::Empty) => {
                    self.addon_files.fetching.push((file, rx));
                    ctx.request_repaint_after(FETCH_PACE);
                }
                Err(TryRecvError::Disconnected) => toast::warning(named(OTHER_BUILD, &file)),
            }
        }
    }

    /// Opens the file fetched in place of `old`. The person said yes to `old`, which says
    /// where its files come from: not asked about again.
    fn use_fetched_addon(&mut self, old: &AddonFile, fetched: Fetched) {
        let Some((opener, _)) = self.addon_files.source.clone() else {
            return;
        };
        let (name, bytes) = match fetched {
            Ok(Some(file)) => file,
            Ok(None) => {
                toast::warning(named(OTHER_BUILD, old));
                return;
            }
            Err(e) => {
                log::warn!("add-ons: {}: {e}", old.mark.name);
                toast::error(format!("{}: {e}", old.mark.name));
                return;
            }
        };
        let fits =
            mark::read(&bytes).is_some_and(|m| m.build == opener.build && m.name == old.mark.name);
        if !fits {
            toast::warning(named(OTHER_BUILD, old));
            return;
        }
        let kept = self
            .keep_addon_file(&name, &bytes)
            .and_then(|path| path.map_or(Ok(None), |path| files::look(&path)));
        match kept {
            Ok(Some(file)) => {
                self.addon_files.files.retain(|f| f.path != file.path);
                self.addon_files.files.push(file.clone());
                if !self.addon_files.open.contains(&file.mark.name)
                    && let Some(addon) = self.open_addon_file(&file)
                {
                    self.plug_addon_in(addon);
                    toast::info(named("{addon} now fits this version of Fades.", &file));
                }
                self.list_addon_files();
            }
            Ok(None) => {}
            Err(e) => toast::error(format!("{name}: {e}")),
        }
    }

    /// What Preferences list.
    fn list_addon_files(&mut self) {
        self.prefs.addon_files = self.addon_files.source.as_ref().map(|(opener, _)| {
            files::current(self.addon_files.files.clone(), opener.build)
                .into_iter()
                .map(|file| AddonListed {
                    fits: file.mark.build == opener.build,
                    file,
                })
                .collect()
        });
    }

    /// Deletes add-ons' files that others took the place of.
    fn remove_addon_files(&mut self, paths: &[PathBuf]) {
        for path in paths {
            if let Err(e) = std::fs::remove_file(path) {
                log::warn!("add-ons: cannot remove {}: {e}", path.display());
            }
        }
        self.addon_files.files.retain(|f| !paths.contains(&f.path));
    }

    /// Opens `file` and clears away its files for builds of the app long gone.
    fn open_addon_file(&mut self, file: &AddonFile) -> Option<Box<dyn crate::addon::Addon>> {
        let (opener, folder) = self.addon_files.source.clone()?;
        self.addon_files.untried = 2;
        match files::open(&opener, &folder, file) {
            Ok(addon) => {
                log::info!("add-ons: opened {}", file.path.display());
                self.addon_files.open.push(file.mark.name.clone());
                self.remove_addon_files(&files::outdated(&self.addon_files.files, file));
                Some(addon)
            }
            Err(e) => {
                log::error!("add-ons: cannot open {}: {e}", file.path.display());
                toast::error(named(CANNOT_OPEN, file));
                None
            }
        }
    }

    /// Asks about the add-ons not answered yet, one after the other.
    pub(crate) fn addon_file_prompts(&mut self, ctx: &Context) {
        if self.addon_files.untried > 0 {
            self.addon_files.untried -= 1;
            if self.addon_files.untried == 0
                && let Some((_, folder)) = &self.addon_files.source
            {
                files::started(folder);
            }
        }
        self.take_fetched_addons(ctx);
        // After the setup, which fills the window.
        if self.setup.launched.is_some() || self.full_page() {
            return;
        }
        let Some(file) = self.addon_files.asking.front().cloned() else {
            return;
        };
        if self.addon_files.ask.is_none() {
            let ended = self.addon_files.ended.contains(&file.sha256);
            self.addon_files.ask = Some(question(&file, ended));
        }
        let yes = modal::show(ctx, &mut self.addon_files.ask).is_some();
        if yes || self.addon_files.ask.is_none() {
            self.addon_files.asking.pop_front();
            self.answer_addon_file(&file, yes);
        }
    }

    fn answer_addon_file(&mut self, file: &AddonFile, yes: bool) {
        self.settings.addon_answers =
            files::answered(&self.settings.addon_answers, &file.sha256, yes);
        if !yes {
            return;
        }
        if let Err(e) = files::unblock(file) {
            log::error!("add-ons: cannot unblock {}: {e}", file.path.display());
            toast::error(named(CANNOT_OPEN, file));
            return;
        }
        self.remove_addon_files(&files::replaced(&self.addon_files.files, file));
        // A library cannot be closed again: the new file waits for the next start.
        if self.addon_files.open.contains(&file.mark.name) {
            toast::info(named("{addon} opens when Fades starts again.", file));
            return;
        }
        if let Some(addon) = self.open_addon_file(file) {
            self.plug_addon_in(addon);
        }
        self.list_addon_files();
    }

    /// Asks about the add-on at `place` in the list of Preferences.
    pub(crate) fn addon_switched_on(&mut self, place: usize) {
        let listed = self.prefs.addon_files.as_ref().and_then(|l| l.get(place));
        if let Some(listed) = listed {
            self.ask_about_addon(listed.file.clone());
        }
    }

    fn ask_about_addon(&mut self, file: AddonFile) {
        self.addon_files.asking.retain(|f| f.path != file.path);
        self.addon_files.asking.push_back(file);
    }

    /// Puts the add-on's file an update of the app brought beside the one in use, for the
    /// next start. It comes from where the add-on in use says it updates from: not asked
    /// about again.
    pub(crate) fn keep_updated_addon(&mut self, path: &Path) -> std::io::Result<()> {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let bytes = std::fs::read(path)?;
        self.keep_addon_file(&name, &bytes).map(drop)
    }

    /// Puts the add-on's file `bytes` in the folder as `name`, with a yes to it; where it is.
    fn keep_addon_file(&mut self, name: &str, bytes: &[u8]) -> std::io::Result<Option<PathBuf>> {
        let Some((_, folder)) = &self.addon_files.source else {
            return Ok(None);
        };
        let path = files::put(folder, name, bytes)?;
        self.settings.addon_answers = files::answered(
            &self.settings.addon_answers,
            &fades_library::backup::sha256_hex(bytes),
            true,
        );
        Ok(Some(path))
    }

    pub(crate) fn pick_addon_file(&mut self) {
        self.dialog.open(
            || {
                crate::native_dialog::FileDialog::new()
                    .add_filter(tr("Add-ons"), &[files::EXTENSION])
                    .pick_file()
            },
            |app, path: PathBuf| app.add_addon_file(&path),
        );
    }

    /// Copies the add-on at `path` into the folder and asks about it.
    fn add_addon_file(&mut self, path: &Path) {
        let Some((opener, folder)) = self.addon_files.source.clone() else {
            return;
        };
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let copied = match files::look(path) {
            Ok(Some(file)) if file.mark.build != opener.build => {
                toast::error(named(OTHER_BUILD, &file));
                return;
            }
            Ok(Some(_)) => std::fs::read(path)
                .and_then(|bytes| files::put(&folder, &name, &bytes))
                .and_then(|path| files::look(&path)),
            Ok(None) => Ok(None),
            Err(e) => Err(e),
        };
        match copied {
            Ok(Some(file)) => {
                self.addon_files.files.retain(|f| f.path != file.path);
                self.addon_files.files.push(file.clone());
                self.list_addon_files();
                self.ask_about_addon(file);
            }
            Ok(None) => {
                toast::error(tr("{file} is not an add-on for Fades.").replace("{file}", &name));
            }
            Err(e) => toast::error(format!("{name}: {e}")),
        }
    }
}

#[cfg(test)]
#[path = "addon_files_tests.rs"]
mod tests;
