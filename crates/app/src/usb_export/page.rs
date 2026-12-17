//! The USB export page: which collections and playlists go out,
//! the timing nudge, the destination, Add or Replace, and the run with its progress and
//! summary.

use std::collections::{BTreeSet, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::addon::library::date_lists::{DateKind, WINDOW_MONTHS};
use crate::addon::widgets::{self, Ask, page};
use crate::addon::{BackgroundPace, CollectionInfo, Host, egui};
use fades_usb::export::{Options, sources_of};
use fades_usb::job::{self, Job, Outcome, Pace, Status};
use fades_usb::orphans::audio_not_in;
use fades_usb::plan::free_space;
use fades_usb::seed_file::find_seed;
use fades_usb::summary::{gb, summarise, thousands};
use fades_usb::track::device_track_from;
use fades_usb::waveform_cache::WaveformCache;

use super::collect::{
    ListEntry, Remembered, collect, from_collections, list_playlists, picked_collections,
    removable_volumes, total_size,
};
use super::dates::months_label;
use super::task::Task;
use crate::i18n::tr;
use crate::native_dialog::FileDialog;
use crate::toolkit::{Space, Width};

const WAVEFORMS_DIR: &str = "usb-waveforms";
const VOLUMES_EVERY: Duration = Duration::from_secs(2);
const OFFSET_RANGE: std::ops::RangeInclusive<i32> = -200..=200;

/// What the run is told about the destination and selection, for its summary.
#[derive(Debug, Clone)]
struct Context {
    dest: PathBuf,
    playlists: usize,
    skipped: usize,
    /// The names of the collections the tracks came from.
    collections: Vec<String>,
}

#[derive(Debug)]
struct Running {
    task: Task<Outcome>,
    status: Arc<Mutex<Status>>,
    stop: Arc<AtomicBool>,
    /// It replaces the key's library (else it adds to it).
    replaces: bool,
    context: Context,
}

/// The page.
#[derive(Debug, Default)]
pub struct UsbExportPage {
    data_dir: Option<PathBuf>,
    remembered: Remembered,
    lists: Vec<ListEntry>,
    /// The app's collections, as it lists them now.
    collections: Vec<CollectionInfo>,
    /// The ticked collections' tracks, and the ids they were worked out for.
    members: Option<(Vec<String>, HashSet<i64>)>,
    loaded: bool,
    note: String,
    offset_ms: i32,
    /// The offset as typed; `None` while its field is not edited.
    offset_text: Option<String>,
    /// The app's pace: the job takes a turn of it per track decoded.
    pace: Option<BackgroundPace>,
    replace: bool,
    reanalyse: bool,
    volumes: Vec<(String, PathBuf)>,
    volumes_at: Option<Instant>,
    /// The question before writing: its Yes starts this run.
    confirm: Option<Ask<(Job, Context)>>,
    running: Option<Running>,
    /// The question before the running export is stopped.
    confirm_stop: Option<Ask<()>>,
    status: String,
    /// A message box.
    notice: Option<Ask<()>>,
}

/// A message box: a title, its text and OK.
fn notice(title: &str, text: impl Into<String>) -> Ask<()> {
    Ask::new(title, text).cancel(tr("OK"))
}

impl UsbExportPage {
    /// `pace`: the app's background pace, which the decoding follows (one track at a
    /// time, at the lowest priority, while a deck plays).
    pub fn start(&mut self, data_dir: &Path, pace: BackgroundPace) {
        self.pace = Some(pace);
        self.data_dir = Some(data_dir.to_path_buf());
    }

    pub fn busy(&self) -> bool {
        self.running.is_some()
    }

    fn save(&self) {
        if let Some(dir) = &self.data_dir {
            self.remembered.save(dir);
        }
    }

    fn reload(&mut self, host: &mut dyn Host) {
        self.loaded = true;
        self.members = None;
        self.note.clear();
        match host.library().map(|lib| list_playlists(lib)) {
            Some(Ok(lists)) => self.lists = lists,
            Some(Err(e)) => {
                self.lists.clear();
                self.note = e;
            }
            None => {
                self.lists.clear();
                tr("The library is not open.").clone_into(&mut self.note);
            }
        }
    }

    fn chosen(&self) -> Vec<ListEntry> {
        let ticked: BTreeSet<&str> = self
            .remembered
            .playlists
            .iter()
            .map(String::as_str)
            .collect();
        self.lists
            .iter()
            .filter(|l| ticked.contains(l.display.as_str()))
            .cloned()
            .collect()
    }

    /// The ticked collections' ids, in the app's order.
    fn picked(&self) -> Vec<String> {
        picked_collections(self.remembered.collections.as_deref(), &self.collections)
    }

    /// The collections as the app has them now, and their tracks when the ticks changed.
    fn follow_collections(&mut self, host: &dyn Host) {
        self.collections = host.collections();
        let picked = self.picked();
        if self.members.as_ref().is_none_or(|(ids, _)| *ids != picked) {
            let members = host.collection_members(&picked);
            self.members = Some((picked, members));
        }
    }

    fn member_set(&self) -> Option<&HashSet<i64>> {
        self.members.as_ref().map(|(_, m)| m)
    }

    fn selection_line(&self) -> String {
        if self.picked().is_empty() {
            return tr("No collection ticked: tick at least one to export.").to_owned();
        }
        let chosen = self.chosen();
        let members = self.member_set();
        if chosen.is_empty() {
            let tracks = members.map_or(0, HashSet::len);
            return format!(
                "{} {tracks} {}",
                tr("No playlist ticked — every track of the ticked collections will be exported:"),
                tr("tracks")
            );
        }
        let entries: usize = chosen.iter().map(|l| l.count(members)).sum();
        format!(
            "{} {} · {entries} {}",
            chosen.len(),
            tr("playlist(s)"),
            tr("entries")
        )
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, host: &mut dyn Host) {
        if !self.loaded {
            // Read when the page first shows, not at start: whatever carries earlier
            // choices over has run by then.
            if let Some(dir) = &self.data_dir {
                self.remembered = Remembered::load(dir);
            }
            self.reload(host);
        }
        self.follow_collections(host);
        self.poll(ui.ctx());
        let status = self.run_status();
        if status.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        }
        let caption = status.as_ref().map_or("", |s| tr(s.step.word()));
        page::header(ui, "Export to USB", caption, |_| {});
        self.toolbar(ui, host, status.is_some());
        page::progress_line(ui, status.as_ref().map(Status::bar));
        page::content(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("usb-export-page")
                .auto_shrink([false, false])
                .show(ui, |ui| self.body(ui, host));
        });
        let line = match &status {
            Some(_) if self.stopping() => tr("Stopping after the current track…").to_owned(),
            Some(s) => s.line(&|text| tr(text).to_owned()),
            None if self.status.is_empty() => self.selection_line(),
            None => self.status.clone(),
        };
        page::footer(ui, &line, false, |_| {});
        self.dialogs(ui.ctx());
    }

    fn stopping(&self) -> bool {
        self.running
            .as_ref()
            .is_some_and(|r| r.stop.load(Ordering::Relaxed))
    }

    /// The drive, and right after it the export's button: a click exports (after its
    /// question), or, lit while the export runs, stops it after the current track (after
    /// its own question: the button stands where Export was).
    fn toolbar(&mut self, ui: &mut egui::Ui, host: &mut dyn Host, running: bool) {
        let mut run = false;
        page::toolbar(
            ui,
            |ui| {
                self.destination_ui(ui);
                ui.add_space(Space::L);
                let (label, hint) = if running {
                    ("Stop", "Stop after the current track.")
                } else {
                    (
                        "Export",
                        "Write the playlists ticked below to the drive, after a question saying what changes.",
                    )
                };
                let button = if running {
                    widgets::Button::new(label).lit(true)
                } else {
                    widgets::Button::new(label).role(widgets::Role::Primary)
                };
                run = ui
                    .add_enabled(!self.stopping(), button)
                    .on_hover_text(tr(hint))
                    .clicked();
            },
            |_| {},
        );
        if !run {
            return;
        }
        if running {
            self.ask_to_stop();
        } else {
            self.prepare(host);
        }
    }

    /// Stop was pressed: nothing stops before the question is answered.
    fn ask_to_stop(&mut self) {
        let text = if self.running.as_ref().is_some_and(|r| r.replaces) {
            tr("The key keeps the library it has now. The next export replaces it.")
        } else {
            tr(
                "The tracks copied so far stay on the key. The rest is added the next time you export.",
            )
        };
        let ask = Ask::new(tr("Stop the export?"), text).cancel(tr("Keep exporting"));
        self.confirm_stop = Some(ask.danger(tr("Stop"), ()));
    }

    fn stop_now(&self) {
        if let Some(r) = &self.running {
            log::info!("usb export: stopped by the user");
            r.stop.store(true, Ordering::Relaxed);
        }
    }

    fn body(&mut self, ui: &mut egui::Ui, host: &mut dyn Host) {
        widgets::popup_hint(
            ui,
            "One export for every player — over the same copied audio, with hot cues, beat \
             grids, BPM, key and ratings:\n• CDJ — the PIONEER database (export.pdb and \
             OneLibrary).\n• Denon — the Engine library.\n• Everything else — an NML \
             collection and PLAYLISTS/<playlist>.m3u8.",
        );
        ui.add_space(Space::M);
        self.collections_ui(ui);
        ui.add_space(Space::M);
        self.playlists_ui(ui, host);
        ui.add_space(Space::M);
        self.dates_ui(ui);
        ui.add_space(Space::M);
        self.options_ui(ui);
    }

    /// The running export's progress, if one runs.
    fn run_status(&self) -> Option<Status> {
        let r = self.running.as_ref()?;
        Some(
            r.status
                .lock()
                .map_or_else(|_| Status::default(), |s| s.clone()),
        )
    }

    /// The collections as ticks: only their tracks go to the key.
    fn collections_ui(&mut self, ui: &mut egui::Ui) {
        let idle = !self.busy();
        let mut picked = self.picked();
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            ui.label(tr("Collections:")).on_hover_text(tr(
                "Only the tracks of the collections ticked here go to the key: each playlist \
                 keeps those of its tracks, and a playlist left with none is not written.",
            ));
            for c in &self.collections {
                let mut on = picked.contains(&c.id);
                let tick = ui.add_enabled_ui(idle, |ui| widgets::check(ui, &mut on, &c.name));
                if tick.inner.changed() {
                    picked.retain(|id| id != &c.id);
                    if on {
                        picked.push(c.id.clone());
                    }
                    changed = true;
                }
            }
        });
        if changed {
            self.remembered.collections =
                Some(picked_collections(Some(&picked), &self.collections));
            self.save();
        }
    }

    fn playlists_ui(&mut self, ui: &mut egui::Ui, host: &mut dyn Host) {
        let idle = !self.busy();
        ui.horizontal(|ui| {
            ui.label(tr("Playlists:"));
            let all = ui.add_enabled(idle, widgets::Button::new("All")).clicked();
            let none = ui.add_enabled(idle, widgets::Button::new("None")).clicked();
            if ui
                .add_enabled(idle, widgets::Button::new("Reload"))
                .clicked()
            {
                self.reload(host);
            }
            if all || none {
                self.remembered.playlists = if all {
                    self.lists.iter().map(|l| l.display.clone()).collect()
                } else {
                    Vec::new()
                };
                self.save();
            }
        });
        let mut changed = false;
        let members = self.members.as_ref().map(|(_, m)| m);
        egui::ScrollArea::vertical()
            .id_salt("usb-export-lists")
            .max_height(220.0)
            .show(ui, |ui| {
                for list in &self.lists {
                    let mut on = self.remembered.playlists.contains(&list.display);
                    let label = list.label(members);
                    let tick = ui.add_enabled_ui(idle, |ui| widgets::check(ui, &mut on, label));
                    if tick.inner.changed() {
                        self.remembered.playlists.retain(|d| d != &list.display);
                        if on {
                            self.remembered.playlists.push(list.display.clone());
                        }
                        changed = true;
                    }
                }
            });
        if changed {
            self.save();
        }
        if !self.note.is_empty() {
            crate::toolkit::text::note(ui, &self.note);
        }
    }

    /// The date playlists added to every export: window size per kind, or off, and prefix.
    fn dates_ui(&mut self, ui: &mut egui::Ui) {
        ui.label(tr("Date playlists:")).on_hover_text(tr(
            "Added to the key at each export, made from the tracks going out: one playlist per \
             window of when they were imported or released, newest first, in Dates/Imported \
             and Dates/Released.",
        ));
        let idle = !self.busy();
        let mut changed = false;
        let dates = &mut self.remembered.dates;
        egui::Grid::new("usb-export-dates")
            .num_columns(3)
            .show(ui, |ui| {
                for kind in DateKind::ALL {
                    ui.label(tr(kind.folder()));
                    let months = dates.months_mut(kind);
                    ui.add_enabled_ui(idle, |ui| {
                        let options = std::iter::once(0)
                            .chain(WINDOW_MONTHS)
                            .map(|m| (m, tr(months_label(m))));
                        changed |= widgets::select(
                            ("usb-export-dates", kind.folder()),
                            tr(months_label(*months)),
                        )
                        .options(ui, months, options)
                        .changed();
                    });
                    let prefix = dates.prefix_mut(kind);
                    changed |= ui
                        .add_enabled(
                            idle,
                            egui::TextEdit::singleline(prefix).desired_width(Width::FIELD),
                        )
                        .on_hover_text(tr("Put before each playlist's name (may be empty)"))
                        .lost_focus();
                    ui.end_row();
                }
            });
        if changed {
            self.save();
        }
    }

    fn destination_ui(&mut self, ui: &mut egui::Ui) {
        if self.volumes_at.is_none_or(|t| t.elapsed() > VOLUMES_EVERY) && !self.busy() {
            self.volumes = removable_volumes();
            self.volumes_at = Some(Instant::now());
        }
        let mut entries: Vec<(String, String)> = self
            .volumes
            .iter()
            .map(|(n, r)| {
                (
                    format!("{n}   ({})", r.display()),
                    r.to_string_lossy().into_owned(),
                )
            })
            .collect();
        let want = self.remembered.destination.clone();
        if !want.is_empty() && Path::new(&want).is_dir() && !entries.iter().any(|(_, r)| *r == want)
        {
            let name = Path::new(&want)
                .file_name()
                .map_or(want.clone(), |n| n.to_string_lossy().into_owned());
            entries.push((name, want.clone()));
        }
        let current = entries
            .iter()
            .find(|(_, r)| *r == want)
            .map(|(l, _)| l.clone());
        let mut picked = want.clone();
        ui.label(tr("Destination:"));
        widgets::select(
            "usb-export-dest",
            current.unwrap_or_else(|| tr("Choose a drive…").to_owned()),
        )
        .width(Width::LONG)
        .options(
            ui,
            &mut picked,
            entries.into_iter().map(|(label, root)| (root, label)),
        );
        if picked != want {
            self.remembered.destination = picked;
            self.save();
        }
        if ui
            .add_enabled(!self.busy(), widgets::Button::new("Choose…"))
            .clicked()
        {
            self.choose_destination();
        }
    }

    fn choose_destination(&mut self) -> Option<PathBuf> {
        let chosen = FileDialog::new()
            .set_title(tr("Choose the USB drive"))
            .set_directory(self.destination().unwrap_or_else(|| PathBuf::from("/")))
            .pick_folder()?;
        self.remembered.destination = chosen.to_string_lossy().into_owned();
        self.save();
        Some(chosen)
    }

    fn destination(&self) -> Option<PathBuf> {
        let d = PathBuf::from(&self.remembered.destination);
        (!self.remembered.destination.is_empty() && d.is_dir()).then_some(d)
    }

    fn options_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(tr("Timing offset:"));
            let mut text = self
                .offset_text
                .clone()
                .unwrap_or_else(|| self.offset_ms.to_string());
            let field = ui.add_enabled(
                !self.busy(),
                egui::TextEdit::singleline(&mut text).desired_width(Width::NUMBER),
            );
            ui.label(tr("ms"));
            if field.changed() {
                if let Some(ms) = offset_of(&text) {
                    self.offset_ms = ms;
                }
                self.offset_text = Some(text);
            } else if !field.has_focus() {
                self.offset_text = None;
            }
            field.on_hover_text(tr(
                "Shift every cue and beat grid on the key by this much. Export, check one \
                 track on a player, then adjust if needed.",
            ));
        });
        ui.horizontal(|ui| {
            ui.label(tr("On the key:"));
            let label = |replace: bool| {
                tr(if replace {
                    "Replace what's there"
                } else {
                    "Add to what's there"
                })
            };
            widgets::select("usb-export-mode", label(self.replace))
                .options(
                    ui,
                    &mut self.replace,
                    [(false, label(false)), (true, label(true))],
                )
                .on_hover_text(tr(
                    "Add keeps the tracks and playlists the key already has and adds this \
                     selection to them; a playlist of the same name is replaced.\nReplace makes \
                     the key hold this selection and nothing else: audio already on it that is \
                     not in the selection is deleted — you are told how much before it happens.",
                ));
            widgets::check(ui, &mut self.reanalyse, tr("Prepare the waveforms again")).on_hover_text(tr(
                "Not normally needed. Preparing a track's waveforms for the players is the slow \
                 part of an export, so they are kept and reused the next time, whichever stick \
                 that is. Tick this to decode every track again — worth doing if a waveform \
                 looks wrong on a player. The BPM, key and beat grid are not analysed again: \
                 they come from the library.",
            ));
        });
    }

    fn warn(&mut self, title: &str, text: impl Into<String>) {
        self.status.clear();
        self.notice = Some(notice(tr(title), text));
    }

    /// Everything checked and resolved before the question.
    fn prepare(&mut self, host: &mut dyn Host) {
        let Some(data_dir) = self.data_dir.clone() else {
            return;
        };
        let seed = match find_seed(&data_dir) {
            Ok(seed) => seed,
            Err(e) => {
                let text = format!(
                    "{}\n\n{e}",
                    tr(
                        "Writing a PIONEER database needs a blank export.pdb to build on, and none could be written to the app's folder."
                    )
                );
                return self.warn("Cannot prepare a database template", text);
            }
        };
        let picked = self.picked();
        if picked.is_empty() {
            return self.warn(
                "No collection ticked",
                tr("Tick at least one collection: only the tracks of the ticked collections are exported."),
            );
        }
        let Some(dest) = self.destination().or_else(|| self.choose_destination()) else {
            return;
        };
        let chosen = self.chosen();
        let members = host.collection_members(&picked);
        let collections: Vec<String> = self
            .collections
            .iter()
            .filter(|c| picked.contains(&c.id))
            .map(|c| c.name.clone())
            .collect();
        let collected = match host.library().map(|lib| collect(lib, &chosen, &members)) {
            Some(Ok(c)) => c.with_date_playlists(&self.remembered.dates),
            Some(Err(e)) => return self.warn("Cannot read the library", e),
            None => return self.warn("Cannot read the library", tr("The library is not open.")),
        };
        if collected.tracks.is_empty() {
            return self.warn(
                "Nothing to export",
                tr("That selection has no usable tracks."),
            );
        }
        let drive_analysis = collected.analyses(&host.drive_analysis(&collected.ids));
        let offset = f64::from(self.offset_ms);
        let tracks: Vec<_> = collected
            .tracks
            .iter()
            .map(|t| device_track_from(t, offset))
            .collect();
        let need = total_size(tracks.iter().map(|t| t.source.as_path()));
        let free = free_space(&dest);
        if free > 0 && need > free {
            let text = format!(
                "This needs {} GB but the drive has {} GB free.",
                gb(need),
                gb(free)
            );
            return self.warn("Not enough space", text);
        }
        let from = from_collections(&collections);
        let text = self.question(&dest, &tracks, need, collected.playlists.len(), &from);
        let context = Context {
            dest: dest.clone(),
            playlists: collected.playlists.len(),
            skipped: collected.skipped,
            collections,
        };
        let job = Job {
            tracks,
            dest,
            seed,
            playlists: collected.playlists,
            options: Options {
                merge: !self.replace,
                refresh_existing: true,
                reanalyse: self.reanalyse,
                today: today(),
            },
            sweep_orphans: self.replace,
            cache: Some(WaveformCache::new(data_dir.join(WAVEFORMS_DIR))),
            offset_ms: offset,
            pace: self.pace.clone().map(|p| Pace(Arc::new(move || p.turn()))),
            drive_analysis,
            engine: true,
        };
        // Replace deletes what is on the key and not in the selection: its answer is red.
        let ask = Ask::new(tr("Export to USB"), text).cancel(tr("Cancel"));
        self.confirm = Some(if self.replace {
            ask.danger(tr("Write Stick"), (job, context))
        } else {
            ask.button(tr("Write Stick"), (job, context))
        });
    }

    fn question(
        &self,
        dest: &Path,
        tracks: &[fades_usb::track::DeviceTrack],
        need: u64,
        lists: usize,
        from: &str,
    ) -> String {
        let what = if self.replace {
            let (doomed, bytes) = audio_not_in(dest, &sources_of(tracks));
            let mut what = tr("The key will hold this selection and nothing else.").to_owned();
            if doomed > 0 {
                let _ = write!(
                    what,
                    "\n{} track(s) ({} GB) already on it are not in this selection and will be DELETED.",
                    thousands(doomed),
                    gb(bytes)
                );
            } else {
                what += tr(" Nothing already on it has to be deleted.");
            }
            what
        } else {
            tr("Tracks and playlists already on the key are kept. Only what actually changed is rewritten; a playlist of the same name is replaced.").to_owned()
        };
        let caching = if self.reanalyse {
            tr("Every track is decoded again, whatever was prepared before.")
        } else {
            tr("Tracks prepared for an earlier export are not decoded again.")
        };
        format!(
            "Write {} tracks ({} GB) and the players' libraries to\n{}\n\n{lists} playlist(s). {from}\n\n{what}\n\n{caching}\n\nTested on an XDJ-1000. Newer OneLibrary players (CDJ-3000X, XDJ-AZ, …) are untested, so try a spare stick on those.\n\nContinue?",
            thousands(tracks.len()),
            gb(need),
            dest.display()
        )
    }

    fn launch(&mut self, job: Job, context: Context) {
        let status = Arc::new(Mutex::new(Status::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (s, st) = (status.clone(), stop.clone());
        let replaces = !job.options.merge;
        let task = Task::spawn("usb-export", move || job::run(job, &s, &st));
        self.status.clear();
        self.running = Some(Running {
            task,
            status,
            stop,
            replaces,
            context,
        });
    }

    /// Takes the finished run's outcome; called every frame, the page open or not.
    pub fn poll(&mut self, ctx: &egui::Context) {
        let Some(r) = &self.running else { return };
        let outcome = match r.task.poll() {
            Ok(None) => {
                ctx.request_repaint_after(Duration::from_millis(500));
                return;
            }
            Ok(Some(outcome)) => outcome,
            Err(()) => {
                self.running = None;
                self.confirm_stop = None;
                return self.warn("Export failed", tr("The export stopped unexpectedly."));
            }
        };
        let context = r.context.clone();
        self.running = None;
        self.confirm_stop = None;
        self.volumes_at = None;
        ctx.request_repaint();
        self.finish(&outcome, &context);
    }

    fn finish(&mut self, outcome: &Outcome, context: &Context) {
        let Some(report) = outcome.report.as_ref() else {
            tr("Export stopped.").clone_into(&mut self.status);
            let text = if outcome.kept_library {
                tr(
                    "The key keeps the library it had.\n\nThe tracks copied before you stopped are on it but in no playlist: the next export uses them.",
                )
            } else {
                tr(
                    "Nothing was written to the key.\n\nTracks analysed before you stopped were kept, so starting again will not decode them a second time.",
                )
            };
            self.notice = Some(notice(tr("Export stopped"), text));
            return;
        };
        if report.db_path.is_none() {
            let errors = report
                .errors
                .iter()
                .take(10)
                .cloned()
                .collect::<Vec<_>>()
                .join("\n");
            let text = if errors.is_empty() {
                "unknown".to_owned()
            } else {
                errors
            };
            return self.warn("Export failed", text);
        }
        let name = context.dest.file_name().map_or_else(
            || context.dest.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let (status, details) = summarise(outcome, context.playlists, &name, context.skipped);
        self.status = status;
        let details = format!("{details}\n\n{}", from_collections(&context.collections));
        self.notice = Some(notice(tr("Export complete"), details));
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        if let Some((job, context)) = widgets::ask(ctx, &mut self.confirm) {
            self.launch(job, context);
        }
        if widgets::ask(ctx, &mut self.confirm_stop).is_some() {
            self.stop_now();
        }
        widgets::ask(ctx, &mut self.notice);
    }
}

/// The timing offset typed in `text`, kept in its range; `None` when it is no number.
fn offset_of(text: &str) -> Option<i32> {
    let ms: i32 = text.trim().parse().ok()?;
    Some(ms.clamp(*OFFSET_RANGE.start(), *OFFSET_RANGE.end()))
}

/// Today's date, `YYYY-MM-DD`, in local time.
fn today() -> String {
    let t = crate::addon::library::clock::LocalTime::now();
    format!("{:04}-{:02}-{:02}", t.year, t.month, t.day)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exporting() -> UsbExportPage {
        let running = Running {
            replaces: false,
            task: Task::spawn("usb-export-test", Outcome::default),
            status: Arc::default(),
            stop: Arc::default(),
            context: Context {
                dest: PathBuf::from("/key"),
                playlists: 1,
                skipped: 0,
                collections: Vec::new(),
            },
        };
        UsbExportPage {
            running: Some(running),
            ..UsbExportPage::default()
        }
    }

    #[test]
    fn stop_asks_first_and_stops_only_on_the_answer() {
        let mut page = exporting();
        page.ask_to_stop();
        assert!(page.confirm_stop.is_some(), "asked");
        assert!(!page.stopping(), "still exporting");
        page.stop_now();
        assert!(page.stopping());
    }

    #[test]
    fn a_typed_offset_stays_in_its_range_and_half_typed_text_is_no_number() {
        assert_eq!(offset_of(" -15 "), Some(-15));
        assert_eq!(offset_of("999"), Some(200));
        assert_eq!(offset_of("-999"), Some(-200));
        assert_eq!(offset_of("-"), None);
        assert_eq!(offset_of(""), None);
    }
}
