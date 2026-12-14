use crate::toolkit::{Space, Width};
use std::path::{Path, PathBuf};

use eframe::egui::{self, Ui};

use crate::i18n::tr;
use crate::stem_jobs::{Finished, Job};
use crate::stems::StemDirs;
use crate::toolkit::popup::{self, Answer, Popup};

use super::{Browser, file_hash};

const FAILED: &str = "Could not generate the stems of: ";
const LOADED: &str = "Unload the track from its deck before removing its stems.";
const UNSUPPORTED: &str = "Generating stems needs at least macOS";

/// The question about downloading the stem model.
#[derive(Default)]
pub(super) struct ModelAsk {
    /// The track the question is for, while it waits for an answer.
    pub track: Option<i64>,
    /// Declined this session: not asked again.
    pub declined: bool,
}

impl Browser {
    pub fn set_stem_dirs(&mut self, dirs: StemDirs) {
        if self.stem_dirs != dirs {
            self.stem_dirs = dirs;
            self.generated.borrow_mut().clear();
        }
    }

    fn local_file(&self, id: i64) -> Option<PathBuf> {
        if id < 0 {
            return None;
        }
        fades_library::paths::local_file(&self.row(id)?.path)
    }

    fn stem_hash(&self, id: i64) -> Option<[u32; 4]> {
        let lib = self.lib.as_ref().ok()?;
        match lib.audio_id(id).ok().flatten() {
            Some(audio_id) => {
                fades_library::storage::track_hash(Some(&audio_id), Path::new("")).ok()
            }
            None => lib.stem_hash(id).ok().flatten(),
        }
    }

    fn new_stem_hash(&mut self, id: i64, file: &Path) -> Option<[u32; 4]> {
        if let Some(hash) = self.stem_hash(id) {
            return Some(hash);
        }
        let hash = fades_library::storage::track_hash(None, file).ok()?;
        let result = self.with_lib(|lib| lib.set_stem_hash(id, Some(hash)));
        Self::report(result);
        Some(hash)
    }

    /// Whether track `id`'s stem hash is still being worked out. Without a
    /// stored one it comes from the whole file, read on a thread of its own
    /// (started here); once there, it is stored.
    pub fn stem_hash_waits(&mut self, id: i64) -> bool {
        if self.stem_hash(id).is_some() {
            return false;
        }
        let Some(file) = self.local_file(id) else {
            return false;
        };
        match self.file_hashes.get(id, &file) {
            file_hash::Hashing::Running => true,
            file_hash::Hashing::Failed => false,
            file_hash::Hashing::Done(hash) => {
                let result = self.with_lib(|lib| lib.set_stem_hash(id, Some(hash)));
                Self::report(result);
                false
            }
        }
    }

    pub fn stem_jobs(&self) -> &crate::stem_jobs::StemJobs {
        &self.stem_jobs
    }

    pub fn stem_jobs_mut(&mut self) -> &mut crate::stem_jobs::StemJobs {
        &mut self.stem_jobs
    }

    /// The file of a library track, where its realtime stems go once
    /// separated, and the cache folder when they go there; none for a track
    /// that is not a local file, or a stem file.
    pub fn live_stem_place(
        &mut self,
        id: i64,
        keep: crate::realtime_stems::Keep,
    ) -> Option<(PathBuf, Vec<PathBuf>, Option<PathBuf>)> {
        let file = self
            .local_file(id)
            .filter(|f| !crate::stems::is_stem_file(f))?;
        let hash = self.new_stem_hash(id, &file)?;
        let cache = self.stem_dirs.cache.clone();
        match (keep, cache) {
            (crate::realtime_stems::Keep::Cache, Some(dir)) => {
                let target = fades_library::storage::own_stem_file(&dir, hash);
                Some((file, vec![target], Some(dir)))
            }
            _ => Some((file.clone(), self.stem_dirs.targets(hash, &file), None)),
        }
    }

    pub fn generated_stems(&self, id: i64) -> Option<PathBuf> {
        if let Some(found) = self.generated.borrow().get(&id) {
            return found.clone();
        }
        let found = self
            .stem_hash(id)
            .and_then(|hash| self.stem_dirs.find(hash, self.local_file(id).as_deref()));
        self.generated.borrow_mut().insert(id, found.clone());
        found
    }

    pub(crate) fn stems_path(&self, id: i64) -> Option<PathBuf> {
        self.row(id)
            .map(|t| PathBuf::from(&t.path))
            .filter(|p| crate::stems::is_stem_file(p))
            .or_else(|| self.generated_stems(id))
    }

    /// Whether the memory left lets a background separation start after a
    /// refusal for memory (`memory::separation_may_retry`).
    pub(crate) fn memory_allows_stems(&self, available: Option<u64>) -> bool {
        crate::memory::separation_may_retry(self.stem_memory_refused, available)
    }

    /// As if the question about the stem model had been declined: for the
    /// tests that look at what is under it.
    #[cfg(test)]
    pub(crate) fn decline_stem_model(&mut self) {
        self.stem_model_ask.declined = true;
    }

    pub(crate) fn can_generate_stems(&self, id: i64) -> bool {
        self.features.on(crate::features::Feature::Stems)
            && self
                .local_file(id)
                .is_some_and(|f| !crate::stems::is_stem_file(&f))
            && self.generated_stems(id).is_none()
            && !self.stem_jobs.has_track(id)
    }

    pub(super) fn has_own_stems(&self, id: i64) -> bool {
        self.generated_stems(id)
            .is_some_and(|f| self.stem_dirs.is_own(&f))
    }

    pub(crate) fn generate_stems(&mut self, id: i64) {
        if !self.can_generate_stems(id) {
            return;
        }
        if !fades_separate::supported() {
            let (major, minor) = fades_separate::MIN_MACOS;
            crate::toast::warning(format!("{} {major}.{minor}", tr(UNSUPPORTED)));
            return;
        }
        if self.stem_jobs.has_model() {
            self.queue_stems(id, false);
        } else {
            self.stem_model_ask.track = Some(id);
        }
    }

    /// A track loaded while realtime stems are on and the model is not there:
    /// asks once (per session) to download it, or the stems never come and
    /// nothing says why.
    pub(crate) fn ask_stem_model(&mut self, id: i64) {
        if self.stem_model_ask.track.is_none() && !self.stem_model_ask.declined {
            self.stem_model_ask.track = Some(id);
        }
    }

    fn queue_stems(&mut self, id: i64, download: bool) {
        let (Some(file), Some(ctx)) = (self.local_file(id), self.ctx.clone()) else {
            return;
        };
        let Some(hash) = self.new_stem_hash(id, &file) else {
            crate::toast::error(format!("{FAILED}{}", file.display()));
            return;
        };
        let targets = self.stem_dirs.targets(hash, &file);
        log::info!("stems: {} -> {}", file.display(), targets[0].display());
        let model = self.stem_jobs.model();
        let jobs = download
            .then_some(Job::Download(model))
            .into_iter()
            .chain([Job::Separate {
                track: id,
                file,
                targets,
                replaces: None,
            }]);
        self.activity.push(
            crate::activity::Level::Info,
            format!("{} {}", tr("Stems queued:"), self.track_label(id)),
        );
        self.stem_jobs.add(jobs, &ctx);
    }

    /// Separates again, in the background, the stems `stale` of track
    /// `id` that an earlier separation made (`stems::stale`): the new
    /// stems replace them in the same place, under the current extension,
    /// once they are whole; until then (and if the separation fails) the
    /// old ones stay.
    pub fn refresh_stems(&mut self, id: i64, stale: &Path) {
        let (Some(file), Some(ctx)) = (self.local_file(id), self.ctx.clone()) else {
            return;
        };
        let target = stale.with_extension(fades_formats::bstem::EXTENSION);
        log::info!(
            "stems: {} come from an earlier separation, separating again",
            stale.display()
        );
        self.activity.push(
            crate::activity::Level::Info,
            format!("{} {}", tr("Updating stems:"), self.track_label(id)),
        );
        let job = Job::Separate {
            track: id,
            file,
            targets: vec![target],
            replaces: Some(stale.to_path_buf()),
        };
        self.stem_jobs.add([job], &ctx);
    }

    pub(super) fn delete_stems(&mut self, id: i64) {
        if self.loaded.contains(&id) {
            crate::toast::warning(LOADED);
            return;
        }
        let Some(file) = self
            .generated_stems(id)
            .filter(|f| self.stem_dirs.is_own(f))
        else {
            return;
        };
        if let Err(e) = std::fs::remove_file(&file) {
            crate::toast::error(format!("{}: {e}", file.display()));
        }
        self.generated.borrow_mut().remove(&id);
    }

    pub fn collect_stems(&mut self) {
        for finished in self.stem_jobs.poll() {
            match finished {
                Finished::Downloaded(Err(e)) => {
                    crate::toast::error(format!("Stem model download failed: {e}"));
                    self.activity.push(
                        crate::activity::Level::Error,
                        format!("{} {e}", tr("Stem model download failed:")),
                    );
                }
                Finished::Downloaded(Ok(())) => {
                    self.activity
                        .push(crate::activity::Level::Done, tr("Stem model downloaded"));
                }
                Finished::Separated { track, result, .. } if track < 0 => match result {
                    // A guest's track: its stems stay in the scratch folder
                    // (and go if the guest left meanwhile).
                    Ok(saved) => self.drop_left_guest_stems(&saved),
                    Err(e) => log::warn!("guest stems: {e}"),
                },
                Finished::Separated {
                    track,
                    result,
                    refresh,
                } => {
                    self.generated.borrow_mut().remove(&track);
                    self.harder_after_stems(track, &result);
                    let name = self.track_label(track);
                    // A memory refusal is told once, however often the wait
                    // ends and the system refuses again.
                    let refused = result
                        .as_ref()
                        .err()
                        .is_some_and(|e| crate::memory::is_memory_refusal(e));
                    let told = std::mem::replace(
                        &mut self.stem_memory_refused,
                        refused.then(|| crate::memory::available().unwrap_or(0)),
                    )
                    .is_some();
                    if refused && told {
                        continue;
                    }
                    match &result {
                        Ok(_) => {
                            let done = if refresh {
                                "Stems updated:"
                            } else {
                                "Stems ready:"
                            };
                            self.activity
                                .push(crate::activity::Level::Done, format!("{} {name}", tr(done)));
                            self.find_section_map_from_stems(track);
                        }
                        Err(e) if e == "cancelled" => self.activity.push(
                            crate::activity::Level::Info,
                            format!("{} {name}", tr("Stems cancelled:")),
                        ),
                        Err(e) => self.activity.push(
                            crate::activity::Level::Error,
                            format!("{} {name}: {e}", tr("Stems failed:")),
                        ),
                    }
                    if let Err(e) = result {
                        let file = self.local_file(track).unwrap_or_default();
                        log::warn!("stems of {}: {e}", file.display());
                        // Stale stems separated unasked keep playing: no toast.
                        if e != "cancelled" && !refresh {
                            crate::toast::error(format!("{FAILED}{}", file.display()));
                        }
                    }
                }
            }
        }
    }

    /// The separation's progress over the foot of the screen, for the layouts
    /// with no status row (the compact hub): what is separating, how far it
    /// is, and a way to cancel.
    pub(crate) fn stems_overlay(&mut self, ctx: &egui::Context) {
        if self.stem_jobs.progress().is_none() {
            return;
        }
        egui::Area::new(egui::Id::unique("stems overlay"))
            .order(egui::Order::Tooltip)
            .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -28.0))
            .show(ctx, |ui| {
                crate::theme::card(&crate::theme::get(ctx)).show(ui, |ui| {
                    ui.horizontal(|ui| self.stems_status(ui));
                });
            });
    }

    pub(super) fn stems_status(&mut self, ui: &mut Ui) {
        let Some(p) = self.stem_jobs.progress() else {
            return;
        };
        if ui.small_button(tr("Cancel")).clicked() {
            self.stem_jobs.cancel();
        }
        let bar = ui.add(
            egui::ProgressBar::new(p.done)
                .desired_width(Width::FIELD)
                .text(format!("{} {:.0}%", p.label, 100.0 * p.done)),
        );
        self.activity_toggle(&bar);
    }

    pub(crate) fn stem_model_dialog(&mut self, ctx: &egui::Context) {
        let Some(track) = self.stem_model_ask.track else {
            return;
        };
        let model = self.stem_jobs.model();
        let note = model_note(&model);
        let bundle = crate::model_bundle::missing(crate::model_bundle::all(
            fades_separate::quality(),
            model,
        ));
        let answer = Popup::new("stem-model", "Generate Stems")
            .cancel("Cancel")
            .primary("Download")
            .show(ctx, |ui| {
                popup::lead(
                    ui,
                    &format!(
                        "Generating stems needs the separation model (htdemucs). It comes \
                         with the app's other models ({} MB together), downloaded once \
                         from the Fades releases on GitHub.",
                        crate::model_bundle::total(&bundle) / 1_000_000
                    ),
                );
                ui.add_space(Space::S);
                popup::hint(ui, &note);
            })
            .answer;
        match answer {
            Some(Answer::Primary) => {
                self.stem_model_ask.track = None;
                self.queue_stems(track, true);
            }
            Some(_) => {
                self.stem_model_ask.track = None;
                self.stem_model_ask.declined = true;
            }
            None => {}
        }
    }
}

fn model_note(path: &Path) -> String {
    format!("Saved to {}", path.display())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn browser_with_track(dir: &Path) -> (Browser, i64, PathBuf) {
        let mut b = Browser::in_memory();
        let file = dir.join("song.wav");
        std::fs::write(&file, b"RIFF....WAVE").unwrap();
        let id = b.add_files(std::slice::from_ref(&file))[0];
        b.set_stem_dirs(StemDirs {
            own: dir.join("own"),
            theirs: Some(dir.join("theirs")),
            beside_track: false,
            cache: None,
        });
        (b, id, file)
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fades-bstems-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_memory_refusal_holds_the_background_separations_and_is_told_once() {
        let dir = scratch("refused");
        let (mut b, id, _file) = browser_with_track(&dir);
        let refuse = |b: &mut Browser| {
            b.stem_jobs().finished(Finished::Separated {
                track: id,
                result: Err(fades_separate::Error::MemoryLow(300 << 20).to_string()),
                refresh: false,
            });
            b.collect_stems();
        };
        let mib = |n: u64| Some(n << 20);
        assert!(b.memory_allows_stems(mib(100)), "nothing refused yet");
        refuse(&mut b);
        assert_eq!(b.activity.entries().count(), 1, "told once");
        assert!(!b.memory_allows_stems(b.stem_memory_refused));
        refuse(&mut b);
        refuse(&mut b);
        assert_eq!(
            b.activity.entries().count(),
            1,
            "the later refusals are quiet"
        );
        let held = b.stem_memory_refused;
        assert!(b.memory_allows_stems(held.map(|h| h + (512 << 20))));
        b.stem_jobs().finished(Finished::Separated {
            track: id,
            result: Ok(dir.join("x.fstem")),
            refresh: false,
        });
        b.collect_stems();
        assert_eq!(b.stem_memory_refused, None, "a success clears the wait");
    }

    #[test]
    fn generated_stems_are_found_and_only_own_ones_deleted() {
        let dir = scratch("find");
        let (mut b, id, file) = browser_with_track(&dir);
        assert!(b.can_generate_stems(id));
        assert_eq!(b.generated_stems(id), None);
        assert_eq!(b.stems_path(id), None);
        assert_eq!(b.stem_hash(id), None);
        let hash = b.new_stem_hash(id, &file).unwrap();
        assert_eq!(
            hash,
            fades_library::storage::track_hash(None, &file).unwrap()
        );
        assert_eq!(b.stem_hash(id), Some(hash), "kept");

        let theirs = fades_library::storage::stem_file(&dir.join("theirs"), hash);
        std::fs::create_dir_all(theirs.parent().unwrap()).unwrap();
        std::fs::write(&theirs, b"x").unwrap();
        b.generated.borrow_mut().clear();
        assert_eq!(b.generated_stems(id), Some(theirs.clone()));
        assert_eq!(
            b.stems_path(id),
            Some(theirs.clone()),
            "the Stems column shows it"
        );
        assert!(!b.can_generate_stems(id));
        assert!(!b.has_own_stems(id));
        b.delete_stems(id);
        assert!(theirs.exists());

        std::fs::remove_file(&theirs).unwrap();
        let own = fades_library::storage::stem_file(&dir.join("own"), hash);
        std::fs::create_dir_all(own.parent().unwrap()).unwrap();
        std::fs::write(&own, b"x").unwrap();
        b.generated.borrow_mut().clear();
        assert!(b.has_own_stems(id));
        b.set_loaded(vec![id]);
        b.delete_stems(id);
        assert!(own.exists());
        assert!(crate::toast::showing(crate::toast::Kind::Warning, |t| {
            t == LOADED
        }));
        b.set_loaded(Vec::new());
        b.delete_stems(id);
        assert!(!own.exists());
        assert_eq!(b.generated_stems(id), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn stale_cached_stems_are_replaced_in_the_cache_once_separated_again() {
        let dir = scratch("refresh");
        let mut b = Browser::in_memory();
        let mix = fades_decode::Track::from_stereo(44_100, vec![0.1; 2 * 4410]);
        let file = crate::sample_capture::write_wav(&dir, "song", &mix).unwrap();
        let id = b.add_files(std::slice::from_ref(&file))[0];
        let cache = dir.join("cache");
        b.set_stem_dirs(StemDirs {
            own: dir.join("own"),
            theirs: None,
            beside_track: false,
            cache: Some(cache.clone()),
        });
        let hash = b.new_stem_hash(id, &file).unwrap();
        let stale = fades_library::storage::earlier_own_stem_file(&cache, hash);
        crate::stems::write_stale(&stale, 4410);
        assert_eq!(b.generated_stems(id), Some(stale.clone()));
        assert!(crate::stems::stale(&stale));
        let model = dir.join("model.onnx");
        std::fs::write(&model, b"stand-in").unwrap();
        b.stem_jobs = crate::stem_jobs::StemJobs::new(model);
        b.stem_jobs.stand_in(crate::stem_jobs::stand_in);
        b.set_context(&egui::Context::default());

        b.refresh_stems(id, &stale);
        let start = std::time::Instant::now();
        while !b.stem_jobs.is_idle() {
            assert!(start.elapsed().as_secs() < 20, "timed out");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        b.collect_stems();
        let new = fades_library::storage::own_stem_file(&cache, hash);
        assert_eq!(
            b.generated_stems(id),
            Some(new.clone()),
            "found in the cache"
        );
        assert!(!stale.exists(), "the earlier file went once replaced");
        assert!(!crate::stems::stale(&new));
        assert_eq!(
            crate::stems::separated_by(&new),
            Some(fades_separate::separation())
        );
        assert_eq!(b.stem_hash(id), Some(hash), "the track keeps its hash");
        let failed = format!("{FAILED}{}", file.display());
        assert!(
            !crate::toast::showing(crate::toast::Kind::Error, |t| t == failed),
            "nothing to say"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_missing_file_says_so() {
        let dir = scratch("missing");
        let (mut b, id, file) = browser_with_track(&dir);
        b.set_context(&egui::Context::default());
        std::fs::remove_file(&file).unwrap();
        b.queue_stems(id, false);
        assert!(!b.stem_jobs.has_track(id));
        let failed = format!("{FAILED}{}", file.display());
        assert!(crate::toast::showing(crate::toast::Kind::Error, |t| {
            t == failed
        }));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn without_the_model_generating_asks_first() {
        let dir = scratch("ask");
        let (mut b, id, _) = browser_with_track(&dir);
        b.stem_jobs = crate::stem_jobs::StemJobs::new(dir.join("missing.onnx"));
        b.generate_stems(id);
        assert_eq!(b.stem_model_ask.track, Some(id));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_model_question_is_not_asked_again_once_declined() {
        let mut b = Browser::in_memory();
        b.ask_stem_model(1);
        assert_eq!(b.stem_model_ask.track, Some(1));
        b.ask_stem_model(2);
        assert_eq!(b.stem_model_ask.track, Some(1), "one question at a time");
        b.stem_model_ask.track = None;
        b.stem_model_ask.declined = true;
        b.ask_stem_model(3);
        assert_eq!(b.stem_model_ask.track, None);
    }
}
