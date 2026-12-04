//! The Library Tools window: section cues across the collection, beat-grid
//! fixes captured while mixing and the library checker. The rules live in
//! `section_cues`, `grid_fix` and `library_check`. At start, the date
//! lists earlier versions kept in the library are removed once
//! (`fades_library::date_lists`).

use std::time::Duration;

use eframe::egui::{self, RichText, ScrollArea, Ui};
use fades_engine::{DECKS, EngineState};

use crate::App;
use crate::grid_fix::{self, GridFix, GridQueue, PhaseTracker};
use crate::history_replay::{self, Outcome, ReplayRun};
use crate::i18n::tr;
use crate::library_check::{self, Checker};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Confirm {
    Cleanup,
    Grid { all: bool },
}

#[derive(Debug, Default)]
pub(crate) struct Housekeeping {
    open: bool,
    confirm: Option<Confirm>,
    tracker: PhaseTracker,
    next_sample_s: f64,
    /// Where the captures are kept; `None` keeps them in memory (tests).
    queue: Option<GridQueue>,
    fixes: Vec<GridFix>,
    selected: Option<usize>,
    grid_status: String,
    checker: Checker,
    /// Whether this run already removed the library's old date lists.
    dates_removed: bool,
    replay: ReplayRun,
    /// "Only sets before" this day (YYYY-MM-DD), when on.
    replay_before: Option<String>,
}

impl Housekeeping {
    pub(crate) fn new(persist: bool) -> Self {
        let queue = persist.then(|| GridQueue::new(GridQueue::default_path()));
        let fixes = queue.as_ref().map_or_else(Vec::new, GridQueue::entries);
        Self {
            queue,
            fixes,
            ..Self::default()
        }
    }
}

impl App {
    /// Every frame: the phase samples, the checker's results and, once,
    /// the removal of the date lists earlier versions kept.
    pub(crate) fn update_housekeeping(&mut self, state: &EngineState) {
        let now = self.epoch.elapsed().as_secs_f64();
        if now >= self.housekeeping.next_sample_s {
            self.housekeeping.next_sample_s = now + grid_fix::SAMPLE_SECONDS;
            for d in 0..self.settings.deck_count.min(DECKS) {
                let deck = &state.decks[d];
                if deck.loaded && deck.playing && state.sync.master.is_some_and(|m| m != d) {
                    self.housekeeping
                        .tracker
                        .add(d, f64::from(state.sync.phase[d]), now);
                } else {
                    self.housekeeping.tracker.clear(d);
                }
            }
        }
        let tracker = &self.housekeeping.tracker;
        for (d, view) in self.decks.iter_mut().enumerate() {
            view.phase_fix = tracker.settled(d, now).then(|| tracker.latest(d)).flatten();
        }
        self.housekeeping.checker.poll();
        self.housekeeping.replay.poll();
        if !self.housekeeping.dates_removed {
            self.remove_date_lists();
        }
        if std::mem::take(&mut self.browser.tools.open_requested) {
            self.housekeeping.open = true;
        }
    }

    /// Takes out the date lists earlier versions kept, once the library is open.
    fn remove_date_lists(&mut self) {
        let Some(lib) = self.browser.library() else {
            return;
        };
        self.housekeeping.dates_removed = true;
        match lib.remove_date_lists() {
            Ok(0) => {}
            Ok(n) => {
                log::info!("date lists: removed the {n} lists earlier versions kept");
                self.browser.refresh();
            }
            Err(e) => log::warn!("date lists: cannot remove the old lists: {e}"),
        }
    }

    pub(crate) fn housekeeping_window(&mut self, ctx: &egui::Context, state: &EngineState) {
        if !self.housekeeping.open {
            return;
        }
        let mut open = true;
        egui::Window::new(tr("Library Tools"))
            .collapsible(false)
            .default_width(560.0)
            .show(ctx, |ui| {
                ScrollArea::vertical().max_height(620.0).show(ui, |ui| {
                    egui::CollapsingHeader::new(tr("HOTCUES"))
                        .default_open(true)
                        .show(ui, |ui| self.hotcues_section(ui));
                    egui::CollapsingHeader::new(tr("BEAT GRID FIXES"))
                        .default_open(true)
                        .show(ui, |ui| self.grid_section(ui, state));
                    egui::CollapsingHeader::new(tr("LIBRARY CHECKER"))
                        .show(ui, |ui| self.checker_section(ui));
                    egui::CollapsingHeader::new(tr("HISTORY REPLAY"))
                        .show(ui, |ui| self.replay_section(ui));
                });
                ui.separator();
                if ui.button(tr("Close")).clicked() {
                    open = false;
                }
            });
        if !open {
            self.housekeeping.open = false;
        }
        if self.browser.hotcues_busy()
            || self.housekeeping.checker.running()
            || self.housekeeping.replay.running()
        {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
    }

    fn hotcues_section(&mut self, ui: &mut Ui) {
        ui.label(
            RichText::new(tr(
                "Detect drops and breaks and set them as hotcues. Only tracks without hotcues are processed; your own hotcues are never touched.",
            ))
            .weak(),
        );
        let busy = self.browser.hotcues_busy();
        ui.horizontal(|ui| {
            let run = &mut self.browser.tools.hotcues;
            let mut force = run.include_existing;
            if ui
                .add_enabled(!busy, egui::Button::new(tr("Detect Hotcues…")))
                .clicked()
            {
                self.browser.plan_hotcue_run(force);
            }
            if ui.add_enabled(busy, egui::Button::new(tr("Stop"))).clicked() {
                self.browser.stop_hotcue_run();
            }
            let run = &mut self.browser.tools.hotcues;
            if ui
                .checkbox(&mut force, tr("Reprocess existing hotcues"))
                .changed()
            {
                run.include_existing = force;
            }
            if ui
                .add_enabled(!busy, egui::Button::new(tr("Cleanup Auto Hotcues")))
                .on_hover_text(tr(
                    "Remove every hotcue set by the detection. Your own hotcues are left untouched.",
                ))
                .clicked()
            {
                self.housekeeping.confirm = Some(Confirm::Cleanup);
            }
        });
        self.hotcue_confirm(ui);
        let run = &self.browser.tools.hotcues;
        if run.total > 0 {
            ui.add(egui::ProgressBar::new(run.done as f32 / run.total as f32).show_percentage());
        }
        if !run.status.is_empty() {
            ui.label(RichText::new(&run.status).small());
        }
        let detail = run.detail();
        if !detail.is_empty() && !run.running() {
            ui.label(RichText::new(detail).small().weak());
        }
        if !run.changed.is_empty() {
            ScrollArea::vertical()
                .id_salt("hotcues changed")
                .max_height(120.0)
                .show(ui, |ui| {
                    for line in &run.changed {
                        ui.label(RichText::new(line).small().monospace());
                    }
                });
        }
    }

    fn hotcue_confirm(&mut self, ui: &mut Ui) {
        if let Some(jobs) = &self.browser.tools.hotcues.confirm {
            if jobs.is_empty() {
                ui.label(tr(
                    "No tracks found that need hotcues. Tracks must have been analysed (so their beat grid exists) and have no hotcues yet.",
                ));
                if ui.button(tr("OK")).clicked() {
                    self.browser.tools.hotcues.confirm = None;
                }
                return;
            }
            let text = format!(
                "{} {}",
                jobs.len(),
                tr("track(s) without hotcues will be processed. Continue?")
            );
            ui.horizontal(|ui| {
                ui.label(text);
                if ui.button(tr("Continue")).clicked() {
                    self.browser.start_hotcue_run();
                }
                if ui.button(tr("Cancel")).clicked() {
                    self.browser.tools.hotcues.confirm = None;
                }
            });
        }
        if self.housekeeping.confirm == Some(Confirm::Cleanup) {
            ui.horizontal(|ui| {
                ui.label(tr("Remove every hotcue set by the detection?"));
                if ui.button(tr("Remove")).clicked() {
                    self.housekeeping.confirm = None;
                    let (tracks, cues, changed) = self.browser.cleanup_section_cues();
                    self.apply_section_cues(&changed);
                    self.browser.tools.hotcues.status = if cues == 0 {
                        tr("No auto hotcues were found.").into()
                    } else {
                        format!("Removed {cues} auto hotcue(s) from {tracks} track(s).")
                    };
                }
                if ui.button(tr("Cancel")).clicked() {
                    self.housekeeping.confirm = None;
                }
            });
        }
    }

    fn grid_section(&mut self, ui: &mut Ui, state: &EngineState) {
        ui.label(
            RichText::new(tr(
                "Offsets captured from the phase meter during a mix: with the tempos locked, nudge a track into place by ear, then capture its deck here. Applied later, when you say so.",
            ))
            .weak(),
        );
        self.capture_rows(ui, state);
        ui.separator();
        if self.housekeeping.fixes.is_empty() {
            ui.label(RichText::new(tr("Nothing captured.")).weak());
        }
        ScrollArea::vertical()
            .id_salt("grid fixes")
            .max_height(120.0)
            .show(ui, |ui| {
                for (i, fix) in self.housekeeping.fixes.iter().enumerate() {
                    let picked = self.housekeeping.selected == Some(i);
                    let row =
                        ui.selectable_label(picked, RichText::new(fix.line()).small().monospace());
                    if row.clicked() {
                        self.housekeeping.selected = Some(i);
                    }
                    if row.double_clicked() {
                        self.housekeeping.confirm = Some(Confirm::Grid { all: false });
                    }
                }
            });
        let picked = self
            .housekeeping
            .selected
            .is_some_and(|i| i < self.housekeeping.fixes.len());
        ui.horizontal(|ui| {
            if ui
                .add_enabled(picked, egui::Button::new(tr("Apply this one…")))
                .on_hover_text(tr(
                    "Apply just the selected fix. Double-clicking a row does the same.",
                ))
                .clicked()
            {
                self.housekeeping.confirm = Some(Confirm::Grid { all: false });
            }
            let any = !self.housekeeping.fixes.is_empty();
            if ui
                .add_enabled(any, egui::Button::new(tr("Apply all…")))
                .clicked()
            {
                self.housekeeping.confirm = Some(Confirm::Grid { all: true });
            }
            if ui
                .add_enabled(picked, egui::Button::new(tr("Drop")))
                .on_hover_text(tr("Forget the selected capture."))
                .clicked()
                && let Some(i) = self.housekeeping.selected
            {
                let track = self.housekeeping.fixes[i].track;
                self.forget_grid_fixes(&[track]);
            }
        });
        self.grid_confirm(ui);
        if !self.housekeeping.grid_status.is_empty() {
            ui.label(RichText::new(&self.housekeeping.grid_status).small());
        }
    }

    /// One line per deck playing against the master: its phase, and a
    /// capture once it has settled.
    fn capture_rows(&mut self, ui: &mut Ui, state: &EngineState) {
        let now = self.epoch.elapsed().as_secs_f64();
        for d in 0..self.settings.deck_count.min(DECKS) {
            let Some(phase) = self.housekeeping.tracker.latest(d) else {
                continue;
            };
            let settled = self.housekeeping.tracker.settled(d, now);
            let letter = fades_control::deck_letter(d);
            ui.horizontal(|ui| {
                let how = if settled { tr("settled") } else { tr("moving") };
                ui.label(format!(
                    "{} {letter}   {phase:+.3} {}   ({how})",
                    tr("Deck"),
                    tr("beat")
                ));
                if ui
                    .add_enabled(settled, egui::Button::new(tr("Capture")))
                    .on_hover_text(tr("Queue this offset as the track's grid fix."))
                    .clicked()
                {
                    self.capture_grid_fix(d, phase, state);
                }
            });
        }
    }

    fn capture_grid_fix(&mut self, deck: usize, phase: f64, state: &EngineState) {
        let Some(track) = self.decks[deck].track_id() else {
            return;
        };
        let at_s = state.decks[deck].position_s;
        let Some(bpm) = self.decks[deck]
            .grid(&state.decks[deck])
            .map(|g| g.local_bpm(at_s))
        else {
            return;
        };
        let row = self.browser.library_track(track);
        let now = fades_library::clock::LocalTime::now();
        let fix = GridFix {
            track,
            deck: fades_control::deck_letter(deck).to_string(),
            phase,
            bpm,
            title: row.as_ref().map_or_else(String::new, |r| r.title.clone()),
            artist: row.map_or_else(String::new, |r| r.artist),
            captured_at: format!(
                "{} {:02}:{:02}",
                now.date_text(),
                now.seconds / 3600,
                now.seconds / 60 % 60
            ),
            at_s: Some(at_s),
        };
        log::info!("grid fix captured: {}", fix.line());
        self.housekeeping.fixes.retain(|f| f.track != track);
        self.housekeeping.fixes.push(fix.clone());
        if let Some(q) = &self.housekeeping.queue
            && let Err(e) = q.add(fix)
        {
            crate::toast::error(format!("{} {e}", tr("Cannot keep the grid fix:")));
        }
    }

    /// The deck's grid was moved by its standing phase: the readings before
    /// the move and a capture still queued for the track no longer hold.
    pub(crate) fn grid_phase_fixed(&mut self, deck: usize) {
        self.housekeeping.tracker.clear(deck);
        let Some(view) = self.decks.get_mut(deck) else {
            return;
        };
        view.phase_fix = None;
        if let Some(track) = view.track_id()
            && self.housekeeping.fixes.iter().any(|f| f.track == track)
        {
            self.forget_grid_fixes(&[track]);
        }
    }

    fn forget_grid_fixes(&mut self, tracks: &[i64]) {
        self.housekeeping
            .fixes
            .retain(|f| !tracks.contains(&f.track));
        self.housekeeping.selected = None;
        if let Some(q) = &self.housekeeping.queue
            && let Err(e) = q.remove(tracks)
        {
            crate::toast::error(format!("{} {e}", tr("Cannot keep the grid fixes:")));
        }
    }

    fn grid_confirm(&mut self, ui: &mut Ui) {
        let Some(Confirm::Grid { all }) = self.housekeeping.confirm else {
            return;
        };
        let fixes: Vec<GridFix> = if all {
            self.housekeeping.fixes.clone()
        } else {
            self.housekeeping
                .selected
                .and_then(|i| self.housekeeping.fixes.get(i).cloned())
                .into_iter()
                .collect()
        };
        let what = match fixes.as_slice() {
            [one] => format!("{} {}?", tr("Move the beat grid of"), one.title),
            many => format!("{} {} {}?", tr("Move"), many.len(), tr("beat grids")),
        };
        ui.horizontal(|ui| {
            ui.label(what);
            if ui.button(tr("Apply")).clicked() {
                self.housekeeping.confirm = None;
                self.apply_grid_fixes(&fixes);
            }
            if ui.button(tr("Cancel")).clicked() {
                self.housekeeping.confirm = None;
            }
        });
    }

    /// Moves each track's grid by its captured offset. Only what was
    /// applied leaves the queue: a track that cannot be moved yet stays.
    pub(crate) fn apply_grid_fixes(&mut self, fixes: &[GridFix]) {
        let mut written = Vec::new();
        let mut skipped = Vec::new();
        let mut changes = Vec::new();
        for fix in fixes {
            match self.apply_grid_fix(fix) {
                Ok(change) => {
                    written.push(fix.track);
                    changes.push(change);
                }
                Err(why) => skipped.push(format!("{}: {why}", fix.title)),
            }
        }
        self.record(crate::undo::Step::grid(changes));
        self.forget_grid_fixes(&written);
        let mut status = format!("{} {}", tr("Beat grids moved:"), written.len());
        if !skipped.is_empty() {
            status = format!("{status}  ·  {} {}", tr("skipped:"), skipped.join(", "));
        }
        self.housekeeping.grid_status = status;
    }

    fn apply_grid_fix(
        &mut self,
        fix: &GridFix,
    ) -> Result<crate::undo::Change<crate::undo::GridValue>, &'static str> {
        let row = self
            .browser
            .library_track(fix.track)
            .ok_or("not in the collection")?;
        if row.locked {
            return Err("its analysis is locked");
        }
        let lib = self.browser.library().ok_or("no library")?;
        let cues = lib.cues(fix.track).map_err(|e| {
            log::warn!("grid fix: {e}");
            "cannot read its cues"
        })?;
        let before =
            fades_library::grid::track_map(&row, &cues).ok_or("no beat grid, analyse it first")?;
        let moved = grid_fix::moved_map(&before, fix).ok_or("no BPM")?;
        if !self.write_grid(fix.track, &moved) {
            return Err("cannot store the grid");
        }
        log::info!(
            "grid fix: track {} {:+.1} ms, {:.3} -> {:.3}",
            fix.track,
            fix.offset_s() * 1000.0,
            before.anchors()[0].time_s,
            moved.anchors()[0].time_s
        );
        for deck in 0..DECKS {
            if self.decks[deck].track_id() == Some(fix.track) {
                self.set_deck_grid(deck, &moved);
            }
        }
        Ok(crate::undo::Change {
            track: fix.track,
            before,
            after: moved,
        })
    }

    fn checker_section(&mut self, ui: &mut Ui) {
        ui.label(
            RichText::new(tr(
                "Checks that every track of the collection loads and plays: each file is decoded in the background.",
            ))
            .weak(),
        );
        let ctx = ui.ctx().clone();
        let checker = &mut self.housekeeping.checker;
        let running = checker.running();
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!running, egui::Button::new(tr("Start")))
                .clicked()
            {
                let items = self.browser.collection_files();
                if items.is_empty() {
                    crate::toast::warning(tr("Nothing to check: the collection is empty."));
                } else {
                    checker.start(items, &ctx);
                }
            }
            let pause = if checker.paused() {
                tr("Resume")
            } else {
                tr("Pause")
            };
            if ui.add_enabled(running, egui::Button::new(pause)).clicked() {
                checker.set_paused(!checker.paused());
            }
            if ui
                .add_enabled(running, egui::Button::new(tr("Stop")))
                .clicked()
            {
                checker.stop();
            }
            let failed = !checker.failed.is_empty();
            if ui
                .add_enabled(!running && failed, egui::Button::new(tr("Retest Failed")))
                .clicked()
            {
                checker.retest(&ctx);
            }
            if ui
                .add_enabled(failed, egui::Button::new(tr("Export Failed…")))
                .clicked()
            {
                export_failed(&checker.failed);
            }
        });
        if checker.total > 0 {
            ui.add(egui::ProgressBar::new(
                checker.done as f32 / checker.total as f32,
            ));
            ui.label(RichText::new(checker.status()).small());
        }
        if !checker.failed.is_empty() {
            ui.label(RichText::new(tr("Failed tracks:")).strong());
            ScrollArea::vertical()
                .id_salt("failed tracks")
                .max_height(140.0)
                .show(ui, |ui| {
                    for (path, why) in &checker.failed {
                        ui.label(
                            RichText::new(format!("{}   [{why}]", path.display()))
                                .small()
                                .monospace(),
                        );
                    }
                });
        }
    }
}

fn export_failed(failed: &[(std::path::PathBuf, String)]) {
    let name = format!(
        "library-checker-failed-{}.txt",
        fades_library::clock::LocalTime::now().packed_date()
    );
    let Some(file) = rfd::FileDialog::new()
        .set_file_name(name)
        .add_filter("Text", &["txt"])
        .save_file()
    else {
        return;
    };
    match std::fs::write(&file, library_check::export_text(failed)) {
        Ok(()) => crate::toast::info(format!(
            "{} {} {}",
            tr("Exported"),
            failed.len(),
            tr("failed path(s)")
        )),
        Err(e) => crate::toast::error(format!("{} {e}", tr("Export failed:"))),
    }
}

impl App {
    fn replay_section(&mut self, ui: &mut Ui) {
        ui.label(
            RichText::new(tr(
                "For each pair of tracks in your history played one after the other, the library is ranked against the first: where did the second land? R@10 is how often it was in the top 10, MRR the mean of 1 / its rank. Every setup is scored on the same transitions. Read it as a sanity check, not a verdict: your history was made by browsing, so it rewards rankings that look like how you chose, not necessarily better transitions.",
            ))
            .weak(),
        );
        let running = self.housekeeping.replay.running();
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!running, egui::Button::new(tr("Replay")))
                .clicked()
            {
                self.start_replay(ui.ctx());
            }
            if ui
                .add_enabled(running, egui::Button::new(tr("Stop")))
                .clicked()
            {
                self.housekeeping.replay.stop();
            }
            let mut on = self.housekeeping.replay_before.is_some();
            if ui.checkbox(&mut on, tr("Only sets before")).changed() {
                self.housekeeping.replay_before = on.then(|| {
                    let now = fades_library::clock::LocalTime::now();
                    format!("{:04}-{:02}-{:02}", now.year, now.month, now.day)
                });
            }
            if let Some(day) = &mut self.housekeeping.replay_before {
                ui.add(egui::TextEdit::singleline(day).desired_width(90.0));
            }
        });
        let run = &self.housekeeping.replay;
        if run.configurations > 0 {
            ui.add(egui::ProgressBar::new(
                run.results.len() as f32 / run.configurations as f32,
            ));
            ui.label(
                RichText::new(format!(
                    "{} {}",
                    run.transitions,
                    tr("transitions replayed")
                ))
                .small(),
            );
        }
        if !run.results.is_empty() {
            replay_table(ui, &run.results);
        }
    }

    fn start_replay(&mut self, ctx: &egui::Context) {
        let typed = self.housekeeping.replay_before.as_deref();
        let before = typed.map(history_replay::packed_day);
        if before == Some(None) {
            crate::toast::warning(tr("Write the day as YYYY-MM-DD."));
            return;
        }
        let before = before.flatten();
        let (snap, played) = self.browser.replay_input(before);
        if played.is_empty() {
            crate::toast::warning(tr(
                "No transitions to replay: the history has no two tracks played one after the other.",
            ));
            return;
        }
        let criteria = fades_library::suggest::Criteria::default();
        self.housekeeping.replay.start(snap, played, &criteria, ctx);
    }
}

/// The scores per setup, each beside its change from the first (yours).
fn replay_table(ui: &mut Ui, results: &[Outcome]) {
    let mine = &results[0];
    let delta = |v: f64, base: f64| format!("{:+.1}", (v - base) * 100.0);
    egui::Grid::new("replay")
        .striped(true)
        .num_columns(8)
        .show(ui, |ui| {
            for h in ["Setup", "R@10", "Δ", "R@50", "Δ", "MRR", "Δ", "Median rank"] {
                ui.label(RichText::new(tr(h)).weak());
            }
            ui.end_row();
            for r in results {
                ui.label(tr(&r.name));
                ui.label(format!("{:.1}%", r.recall(10) * 100.0));
                ui.label(delta(r.recall(10), mine.recall(10)));
                ui.label(format!("{:.1}%", r.recall(50) * 100.0));
                ui.label(delta(r.recall(50), mine.recall(50)));
                ui.label(format!("{:.3}", r.mrr()));
                ui.label(format!("{:+.3}", r.mrr() - mine.mrr()));
                ui.label(r.median_rank().map_or("–".into(), |m| format!("{m:.0}")));
                ui.end_row();
            }
        });
}
