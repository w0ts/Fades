//! The Performance page in the app: the models' downloads, the scenario rows
//! following the device test's runner, and what is kept at the end; and the
//! first launch, which opens Preferences on that page once. Nothing is
//! downloaded or tested without a tap. The rules are in
//! `device_test::performance::{flow, fetch}` and `device_test::matrix`; this
//! only wires them to the app's state.

use std::sync::Arc;

use eframe::egui::Context;
use fades_capability::{Capability, ModelWindow};
use fades_engine::EngineState;

use crate::device_test::performance::fetch::{Downloads, Fetcher, Update as FetchUpdate};
use crate::device_test::performance::flow::{Flow, Model, Size, Stage};
use crate::device_test::performance::{applied, catalog};
use crate::device_test::{self, Update};
use crate::prefs::Section;
use crate::{App, toast};

/// What the app keeps of the Performance page's models and test.
#[derive(Default)]
pub(crate) struct Setup {
    flow: Option<Flow>,
    downloads: Option<Downloads>,
    /// What downloads the models; the real one unless a test puts another.
    pub(super) fetcher: Option<Arc<dyn Fetcher>>,
}

impl std::fmt::Debug for Setup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Setup")
            .field("open", &self.flow.is_some())
            .finish_non_exhaustive()
    }
}

impl Setup {
    #[cfg(test)]
    pub(crate) fn open(&self) -> bool {
        self.flow.is_some()
    }

    pub(crate) fn flow(&self) -> Option<&Flow> {
        self.flow.as_ref()
    }

    #[cfg(test)]
    pub(super) fn flow_mut(&mut self) -> Option<&mut Flow> {
        self.flow.as_mut()
    }
}

/// Whether Preferences should open on the Performance page by themselves:
/// never shown, no result that applies, and nothing else in the way.
pub(crate) fn due(offered: bool, tested: bool, calm: bool) -> bool {
    calm && !offered && !tested
}

impl App {
    /// Once a frame: opens Preferences on Performance the first time and
    /// keeps the page's models current.
    pub(crate) fn update_performance(&mut self, ctx: &Context, _state: &EngineState, calm: bool) {
        let dt = &self.device_test;
        if due(dt.store.offered, dt.tested.is_some(), calm) {
            // Seen is enough: it is not shown again, whatever is done.
            self.device_test.store.offered = true;
            self.save_device_store();
            self.prefs.open_section(ctx, Section::Performance);
        }
        // Another sample rate or buffer size never opens Preferences (the
        // User): the page says so when opened.
        let in_setup = self.setup.is_open();
        let shown = in_setup || self.prefs.shows(Section::Performance);
        let setup = &mut self.device_test.setup;
        let busy = setup.downloads.is_some()
            || setup
                .flow
                .as_ref()
                .is_some_and(|f| f.stage() == Stage::Running);
        if shown && setup.flow.is_none() {
            let rows = if in_setup {
                (self.setup.env.models)()
            } else {
                catalog::rows()
            };
            setup.flow = Some(Flow::new(rows));
        } else if !shown && !busy {
            // Looked at again when the page is opened again.
            *setup = Setup {
                fetcher: setup.fetcher.take(),
                ..Setup::default()
            };
        }
        if setup.flow.is_none() {
            return;
        }
        self.follow_downloads();
    }

    /// The Download button.
    pub(crate) fn performance_download(&mut self, ctx: &Context) {
        self.start_downloads(ctx);
    }

    /// Forgets what is on the disk, to look again, unless something runs.
    pub(super) fn performance_look_again(&mut self) {
        let setup = &mut self.device_test.setup;
        if setup.downloads.is_none() && self.device_test.run.is_none() {
            setup.flow = None;
        }
    }

    /// A skipped model is wanted after all.
    pub(super) fn performance_want(&mut self, model: Model) {
        if let Some(f) = &mut self.device_test.setup.flow {
            f.want(model);
        }
    }

    /// A model's Skip.
    pub(crate) fn performance_skip(&mut self, model: Model) {
        let setup = &mut self.device_test.setup;
        if let Some(f) = &mut setup.flow {
            f.skip(model);
        }
        if let Some(d) = &setup.downloads {
            d.skip(model);
        }
    }

    /// The Test button: the rows wait and the runner starts with the bench.
    pub(crate) fn performance_test(&mut self, ctx: &Context, state: &EngineState) {
        if self.device_test.running() {
            return;
        }
        if let Err(why) = device_test::may_start(&self.device_test_env(state)) {
            toast::warning(why.message());
            return;
        }
        let with_stems = self.test_with_stems();
        let Some(flow) = &mut self.device_test.setup.flow else {
            return;
        };
        if !flow.start_test(with_stems) {
            return;
        }
        self.start_device_test(ctx, state);
        if !self.device_test.running()
            && let Some(flow) = &mut self.device_test.setup.flow
        {
            flow.abort();
        }
    }

    /// Cancel: the runner stops, what did not run is skipped and nothing is
    /// kept.
    pub(crate) fn performance_cancel(&mut self) {
        if let Some(run) = &self.device_test.run {
            run.cancel();
        }
        if let Some(flow) = &mut self.device_test.setup.flow {
            flow.abort();
        }
    }

    /// The seconds the page promises for a test here.
    pub(crate) fn promised_secs(&self) -> u32 {
        let quality = crate::device_test::apply::chosen_quality(self.settings.limits.stem_model);
        device_test::matrix::lab::promised_secs(
            &device_test::matrix::timing::Timing::REAL,
            self.test_with_stems(),
            quality,
        )
    }

    /// What the runner said: the rows follow it. After a Cancel (the page's
    /// rows are final then) what is still on its way is not taken.
    pub(crate) fn follow_performance(&mut self, updates: &[Update]) {
        let Some(flow) = &mut self.device_test.setup.flow else {
            return;
        };
        if flow.stage() != Stage::Running {
            return;
        }
        for update in updates {
            flow.apply(update);
        }
    }

    /// The runner is over: the page's rows are final.
    pub(crate) fn performance_ended(&mut self, finished: bool) {
        if let Some(flow) = &mut self.device_test.setup.flow {
            if finished {
                flow.finish();
            } else {
                flow.abort();
            }
        }
    }

    /// The model the bench picked becomes the model of the decks where the
    /// choice can pick one (the result is for that window).
    pub(crate) fn adopt_bench_model(&mut self, c: &Capability) {
        if c.stem_bench.is_none() {
            return;
        }
        let size = match c.quality {
            ModelWindow::Long => Size::Best,
            ModelWindow::Short => Size::Fast,
        };
        let (choice, _) = applied(self.settings.limits.stem_model, size);
        self.settings.limits.stem_model = choice;
    }

    fn start_downloads(&mut self, ctx: &Context) {
        let setup = &mut self.device_test.setup;
        let Some(flow) = &mut setup.flow else {
            return;
        };
        let queue = flow.download_all();
        if queue.is_empty() {
            return;
        }
        let fetcher = setup
            .fetcher
            .clone()
            .unwrap_or_else(|| Arc::new(catalog::Net));
        let wake = ctx.clone();
        setup.downloads = Some(Downloads::start(queue, fetcher, move || {
            wake.request_repaint();
        }));
    }

    fn follow_downloads(&mut self) {
        let setup = &mut self.device_test.setup;
        let (Some(flow), Some(downloads)) = (&mut setup.flow, &setup.downloads) else {
            return;
        };
        for update in downloads.poll() {
            match update {
                FetchUpdate::Progress(model, f) => flow.progress(model, f),
                FetchUpdate::Done(model, result) => {
                    if let Err(e) = &result {
                        log::warn!("setup: {model:?} not downloaded: {e}");
                    }
                    flow.finished(model, result.is_ok());
                }
            }
        }
        if !flow.downloading() {
            setup.downloads = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device_test::matrix::timing::Timing;
    use crate::device_test::performance::fetch::tests::Fake;
    use crate::device_test::performance::flow::{BenchState, Fetch, ModelRow, State};
    use crate::device_test::{Abort, Outcome};
    use eframe::egui;
    use fades_capability::{
        AudioResult, Backend, BenchBackend, KeylockQuality, Scenario, ScenarioResult, StemBench,
        StemMode, StemModel, cost_order,
    };

    fn fixed_rows(fetch: Fetch) -> Vec<ModelRow> {
        // Fixed rows: what is on this machine's disk must not matter.
        Model::ALL
            .into_iter()
            .map(|model| ModelRow {
                model,
                size_mb: Some(10),
                fetch,
            })
            .collect()
    }

    #[test]
    fn it_opens_once_for_a_device_never_asked_and_never_tested() {
        assert!(due(false, false, true));
        assert!(!due(true, false, true), "seen once: not again");
        assert!(!due(false, true, true), "a result applies already");
        assert!(!due(false, false, false), "something else is on screen");
    }

    #[test]
    fn tests_never_open_preferences_by_themselves() {
        let (mut app, _renderer) = App::offline();
        let state = EngineState::default();
        let ctx = egui::Context::default();
        for _ in 0..60 {
            app.update_device_test(&ctx, &state);
        }
        assert!(!app.prefs.open);
        assert!(!app.device_test.setup.open());
    }

    /// The device was tested at another buffer size: Preferences stays
    /// closed, at this launch and the next.
    #[test]
    fn another_stream_never_opens_preferences() {
        let stream = fades_capability::Stream {
            sample_rate: 48_000,
            period_frames: 512,
        };
        let launch = |store: fades_capability::Store| {
            let (mut app, renderer) = App::offline();
            app.device_test.store = store;
            app.device_test.matched_for = Some((app.settings.limits.stem_model, Some(stream)));
            app.device_test.on_another_stream = true;
            let ctx = egui::Context::default();
            app.update_performance(&ctx, &EngineState::default(), true);
            (app, renderer)
        };
        let (first, _r1) = launch(app_store());
        assert!(!first.prefs.open);
        let (second, _r2) = launch(first.device_test.store.clone());
        assert!(!second.prefs.open);
    }

    fn app_store() -> fades_capability::Store {
        fades_capability::Store {
            offered: true,
            ..fades_capability::Store::default()
        }
    }

    #[test]
    fn the_first_launch_opens_preferences_on_performance_once_and_starts_nothing() {
        let (mut app, _renderer) = App::offline();
        let state = EngineState::default();
        let ctx = egui::Context::default();
        app.device_test.store.offered = false;
        app.update_performance(&ctx, &state, true);
        assert!(app.prefs.shows(Section::Performance));
        assert!(app.device_test.store.offered, "seen: not shown again");
        app.update_performance(&ctx, &state, true);
        let flow = app.device_test.setup.flow.as_ref().unwrap();
        assert_eq!(flow.stage(), Stage::Idle, "no test without a tap");
        assert!(
            app.device_test.setup.downloads.is_none(),
            "no download without a tap"
        );
        assert!(!flow.downloading());
        assert!(!app.device_test.running());
    }

    #[test]
    fn a_download_failure_is_a_row_and_the_test_waits_for_its_tap() {
        let (mut app, _renderer) = App::offline();
        let ctx = egui::Context::default();
        app.device_test.setup.flow = Some(Flow::new(fixed_rows(Fetch::Missing)));
        app.device_test.setup.fetcher = Some(Arc::new(Fake {
            fail: vec![Model::StemFast],
        }));
        app.performance_download(&ctx);
        for _ in 0..400 {
            app.follow_downloads();
            let flow = app.device_test.setup.flow.as_ref().unwrap();
            if !flow.downloading() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let flow = app.device_test.setup.flow.as_ref().unwrap();
        assert_eq!(flow.stage(), Stage::Idle, "the test waits for its tap");
        assert_eq!(flow.fetch_of(Model::StemFast), Some(Fetch::Failed));
    }

    /// A result the grid gives: every scenario passes except live stems on
    /// more than two decks.
    fn grid_result(app: &App) -> Capability {
        let quality = crate::device_test::apply::chosen_quality(app.settings.limits.stem_model);
        let results = cost_order()
            .into_iter()
            .filter(|s| !(s.stems == StemMode::Realtime && s.decks == 4))
            .filter(|s| {
                !(s.stems == StemMode::Realtime
                    && s.decks == 2
                    && s.keylock == KeylockQuality::Fine)
            })
            .map(|s| ScenarioResult {
                decks: s.decks,
                stems: s.stems,
                keylock: s.keylock,
                passed: true,
                headroom_pct: 60.0,
                window_s: (s.stems == StemMode::Realtime).then_some(1.0),
                ..ScenarioResult::default()
            })
            .collect();
        let stream = app.audio_stream().expect("the test's engine");
        Capability {
            device: crate::device_test::this_device(),
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
            backend: Backend::CoreMl,
            quality: crate::device_test::window_of(quality),
            hop_s: crate::device_test::hop_s(quality),
            audio: AudioResult {
                sample_rate: stream.sample_rate,
                period_frames: stream.period_frames,
                ..AudioResult::default()
            },
            scenarios: results,
            stem_bench: Some(StemBench {
                backend: BenchBackend::Gpu,
                model: StemModel::Long,
                window_s: 1.0,
                hop_s: crate::device_test::hop_s(quality),
                gpu_valid_db: Some(40.0),
                cpu_window_s: None,
            }),
            ..Capability::default()
        }
    }

    fn page_with_rows(app: &mut App) {
        let mut flow = Flow::new(fixed_rows(Fetch::Installed));
        assert!(flow.start_test(true));
        app.device_test.setup.flow = Some(flow);
    }

    #[test]
    fn the_runners_words_fill_the_rows_and_a_finished_test_is_kept_with_its_scenarios() {
        let (mut app, _renderer) = App::offline();
        page_with_rows(&mut app);
        let result = grid_result(&app);
        let top = Scenario {
            decks: 2,
            stems: StemMode::Realtime,
            keylock: KeylockQuality::Light,
        };
        app.follow_performance(&[Update::BenchStarted, Update::Started(top)]);
        let flow = app.device_test.setup.flow.as_ref().unwrap();
        assert_eq!(flow.bench(), &BenchState::Running);
        assert!(flow.rows().iter().any(|r| r.state == State::Running(0.0)));
        let done = result.scenarios[0];
        app.follow_performance(&[Update::Done {
            result: done,
            fail: None,
        }]);
        let flow = app.device_test.setup.flow.as_ref().unwrap();
        let row = flow
            .rows()
            .iter()
            .find(|r| r.scenario == done.scenario())
            .unwrap();
        assert_eq!(row.state, State::Pass);
        // The test ends: the result is kept, with its scenarios, and applies.
        app.finish_device_test(Some(Outcome::Finished(Box::new(result.clone()))));
        let (kept, limits) = app.device_test.tested.clone().expect("the result applies");
        assert_eq!(
            kept.scenarios.len(),
            result.scenarios.len(),
            "scenarios kept"
        );
        assert_eq!(
            app.device_test.setup.flow.as_ref().unwrap().stage(),
            Stage::Finished
        );
        // The limits come from the grid: two decks of live stems, four of audio.
        assert_eq!(limits.max_decks, 4);
        assert_eq!(limits.live_stems_decks, 2);
        assert_eq!(app.device_test.effective().max_decks, 4);
        assert_eq!(app.device_test.store.results.len(), 1);
    }

    #[test]
    fn a_stopped_test_keeps_nothing_and_skips_what_did_not_run() {
        let (mut app, _renderer) = App::offline();
        page_with_rows(&mut app);
        app.follow_performance(&[Update::BenchStarted]);
        app.finish_device_test(Some(Outcome::Stopped(Abort::DeckStarted)));
        assert!(app.device_test.tested.is_none());
        let flow = app.device_test.setup.flow.as_ref().unwrap();
        assert_eq!(flow.stage(), Stage::Finished);
        assert!(flow.rows().iter().all(|r| r.state == State::Skipped(None)));
        // What still arrives after the stop is not taken.
        app.follow_performance(&[Update::BenchStarted]);
        let flow = app.device_test.setup.flow.as_ref().unwrap();
        assert_ne!(flow.bench(), &BenchState::Running);
    }

    #[test]
    fn the_page_shows_the_promised_time_and_the_scenario_rows() {
        let (mut app, _renderer) = App::offline();
        let state = EngineState::default();
        app.prefs.open = true;
        page_with_rows(&mut app);
        app.show_device_test(&state);
        let status = &app.prefs.device_test.status;
        assert_eq!(status.flow.as_ref().map(|f| f.rows().len()), Some(12));
        let secs = Timing::REAL.typical_secs(
            true,
            crate::device_test::hop_s(crate::device_test::apply::chosen_quality(
                app.settings.limits.stem_model,
            )),
        );
        assert_eq!(status.promise_s, secs);
        assert!((105..=150).contains(&status.promise_s), "about 2 minutes");
    }

    #[test]
    fn the_bench_model_becomes_the_decks_model_only_where_the_choice_can_pick_it() {
        let (mut app, _renderer) = App::offline();
        let mut c = grid_result(&app);
        c.quality = ModelWindow::Short;
        c.stem_bench = Some(StemBench {
            model: StemModel::Short,
            ..c.stem_bench.unwrap()
        });
        app.adopt_bench_model(&c);
        let now = crate::device_test::apply::chosen_quality(app.settings.limits.stem_model);
        if cfg!(target_os = "ios") {
            assert_eq!(now, fades_separate::Quality::Short);
        } else {
            assert_eq!(
                now,
                fades_separate::Quality::Long,
                "only the long model runs"
            );
        }
        // A result with no bench changes nothing.
        let before = app.settings.limits.stem_model;
        c.stem_bench = None;
        app.adopt_bench_model(&c);
        assert_eq!(app.settings.limits.stem_model, before);
    }
}
