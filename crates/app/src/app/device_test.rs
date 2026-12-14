//! The device test in the app: the first-launch trigger, starting and
//! following a test, keeping its result, and applying the limits it gives
//! (the decks shown, live stems per deck, the stem model, and separating a
//! stopped deck's track where live stems do not run). The rules are
//! `device_test::{guard, apply}` and the `fades-capability` crate.

use eframe::egui::Context;
use fades_capability::{Capability, Effective, Limits, StemModel, Store};
use fades_engine::{DECKS, EngineState};

use crate::deck_view::DeckView;
use crate::device_test::apply::{self, Idle};
use crate::device_test::auto::AutoRun;
use crate::device_test::matrix::timing::Timing;
use crate::device_test::ui::{Action, Auto, Status};
use crate::device_test::{self, Abort, Config, Handle, Mode, Models, Outcome};
use crate::features::Feature;
use crate::i18n::tr;
use crate::{App, toast};

/// Frames the app is up before the first-launch page may show.
const OFFER_AFTER_FRAMES: u32 = 45;

/// What the app keeps of the device test.
#[derive(Debug)]
pub(crate) struct DeviceTestState {
    pub(super) store: Store,
    persist: bool,
    pub(super) run: Option<Handle>,
    pub(super) tested: Option<(Capability, Limits)>,
    /// The first-launch setup.
    pub(super) setup: super::performance::Setup,
    /// The stem model preference the result was matched for.
    matched_for: Option<(
        fades_capability::Choice<StemModel>,
        Option<fades_capability::Stream>,
    )>,
    /// Whether this device has a result for another audio stream only.
    pub(super) on_another_stream: bool,
    /// The stream Performance was opened again for, once a session.
    pub(super) asked_for_stream: Option<fades_capability::Stream>,
    /// The keylock engine last sent to the decks.
    pub(super) keylock_sent: fades_capability::KeylockQuality,
    effective: Effective,
    stopped: Option<Abort>,
    pub(super) frames: u32,
    /// Tracks separated in the background for decks that were stopped.
    idle_jobs: Vec<i64>,
    /// The automatic run (`FADES_RUN_PERFORMANCE=1`).
    pub(super) auto: AutoRun,
    /// What starts a run: the runner's own thread, unless a test puts
    /// another.
    pub(super) starter: Starter,
}

/// Starts a test run with its config and what wakes the screen.
pub(super) type Starter = fn(Config, Box<dyn Fn() + Send>) -> Handle;

fn start_runner(config: Config, wake: Box<dyn Fn() + Send>) -> Handle {
    device_test::start(config, wake)
}

impl DeviceTestState {
    /// The audio stream the result was matched for.
    pub(super) fn matched_stream(&self) -> Option<fades_capability::Stream> {
        self.matched_for.and_then(|(_, stream)| stream)
    }

    pub(crate) fn new(persist: bool) -> Self {
        Self {
            // Tests never reach the machine's own file.
            store: if persist {
                device_test::read_store()
            } else {
                Store {
                    offered: true,
                    ..Store::default()
                }
            },
            persist,
            run: None,
            tested: None,
            setup: super::performance::Setup::default(),
            matched_for: None,
            on_another_stream: false,
            asked_for_stream: None,
            keylock_sent: fades_capability::KeylockQuality::default(),
            effective: Effective::default(),
            stopped: None,
            frames: 0,
            idle_jobs: Vec::new(),
            // Tests never read the machine's environment.
            auto: if persist {
                AutoRun::from_env()
            } else {
                AutoRun::Off
            },
            starter: start_runner,
        }
    }

    /// The limits in force now.
    pub(crate) fn effective(&self) -> Effective {
        self.effective
    }

    /// Whether a test is running.
    pub(crate) fn running(&self) -> bool {
        self.run.is_some()
    }
}

impl App {
    /// Once a frame: follows a running test, applies the limits, and asks
    /// the first-launch page.
    pub(crate) fn update_device_test(&mut self, ctx: &Context, state: &EngineState) {
        self.match_result();
        self.device_test.effective = apply::effective(
            &self.settings,
            self.device_test.tested.as_ref().map(|(_, l)| l),
        );
        self.cap_decks();
        if fades_capability::effective_keylock(self.device_test.effective)
            != self.device_test.keylock_sent
        {
            // The person's choice or a new result changed the engine.
            self.send_keylock();
        }
        self.follow_device_test(ctx, state);
        self.offer_performance(ctx, state);
        self.run_automatic(ctx, state);
        self.separate_stopped_decks(state);
        if self.prefs.open {
            self.show_device_test(state);
            match self.prefs.device_test.take_action() {
                Some(Action::Run) => self.performance_test(ctx, state),
                Some(Action::Cancel) => self.performance_cancel(),
                Some(Action::Download) => self.performance_download(ctx),
                Some(Action::Skip(model)) => self.performance_skip(model),
                None => {}
            }
        }
    }

    /// The result that applies to this setup (again when the model choice or
    /// the audio stream changed).
    fn match_result(&mut self) {
        let key = (self.settings.limits.stem_model, self.audio_stream());
        if self.device_test.matched_for == Some(key) {
            return;
        }
        self.device_test.matched_for = Some(key);
        let setup = apply::setup_now(&self.settings, key.1);
        self.device_test.tested = apply::tested(&self.device_test.store, &setup);
        self.device_test.on_another_stream =
            self.device_test.store.tested_on_another_stream(&setup);
    }

    /// The audio stream playing, as the test measures it (`test_config`).
    pub(super) fn audio_stream(&self) -> Option<fades_capability::Stream> {
        self.engine
            .as_ref()
            .ok()
            .map(|engine| fades_capability::Stream {
                sample_rate: engine.info().sample_rate,
                period_frames: device_test::period_of(engine.info().buffer_frames),
            })
    }

    /// Shows no more decks than the limit allows, and the person's own
    /// count when it allows more again.
    fn cap_decks(&mut self) {
        let max = self.device_test.effective.max_decks;
        let (shown, wanted) = apply::capped_decks(
            self.settings.deck_count,
            self.settings.deck_count_wanted,
            max,
        );
        if (shown, wanted) != (self.settings.deck_count, self.settings.deck_count_wanted) {
            self.settings.deck_count = shown;
            self.settings.deck_count_wanted = wanted;
        }
    }

    /// What the test must not meet, from the app's own state.
    pub(super) fn device_test_env(&self, state: &EngineState) -> device_test::Env {
        let playing =
            self.playing.contains(&true) || state.decks.iter().take(DECKS).any(|d| d.playing);
        device_test::Env {
            deck_playing: playing,
            busy: if self.decks.iter().any(|d| d.live)
                || self.recorder.recording()
                || state.midi_clock_running
            {
                device_test::Busy::Audio
            } else if self.decks.iter().any(DeckView::is_busy)
                || !self.browser.stem_jobs().is_idle()
            {
                device_test::Busy::Library
            } else {
                device_test::Busy::No
            },
            engine_lost: self.engine.as_ref().is_ok_and(fades_engine::Engine::lost),
            memory: device_test::Memory {
                available: crate::memory::available(),
                limited: crate::memory::limited(),
            },
        }
    }

    pub(super) fn start_device_test(&mut self, ctx: &Context, state: &EngineState) {
        if self.device_test.running() {
            return;
        }
        if let Err(why) = device_test::may_start(&self.device_test_env(state)) {
            log::info!("device test refused: {}", why.message());
            toast::warning(why.message());
            return;
        }
        let config = self.test_config();
        let wake = ctx.clone();
        self.device_test.stopped = None;
        let run = (self.device_test.starter)(config, Box::new(move || wake.request_repaint()));
        self.device_test.run = Some(run);
    }

    /// Whether the test runs the stem bench and the stem scenarios.
    pub(super) fn test_with_stems(&self) -> bool {
        self.settings.features.on(Feature::Stems) && !crate::memory::flags().no_stems
    }

    /// What a test run is given: the stream it plays in and the person's own
    /// model preference.
    pub(super) fn test_config(&mut self) -> Config {
        let (mode, rate, period) = match &mut self.engine {
            Ok(engine) => {
                let rate = engine.info().sample_rate;
                let period = device_test::period_of(engine.info().buffer_frames);
                let controller = engine.controller();
                let mode = Mode::Live {
                    sender: controller.command_sender(),
                    stats: controller.stats_reader(),
                };
                (mode, rate, period)
            }
            // No audio device: the test plays its own engine.
            Err(_) => (
                Mode::Offline,
                self.settings.sample_rate.unwrap_or(44_100),
                fades_engine::DEFAULT_BUFFER_FRAMES,
            ),
        };
        // The person's own preference, not the limits' model: the result is
        // for that window.
        let quality = apply::chosen_quality(self.settings.limits.stem_model);
        Config {
            mode,
            rate,
            period,
            quality,
            models: Models::beside(&crate::prefs::stem_model_path()),
            // Where the system lets the choice pick the short model.
            can_pick_model: fades_separate::resolve(fades_separate::Preference::Fast)
                == fades_separate::Quality::Short,
            with_stems: self.test_with_stems(),
            device: device_test::this_device(),
            timing: Timing::REAL,
            // The automatic run's long row, while it waits to start.
            long: self.device_test.auto.long_row(),
        }
    }

    /// Tells a running test what the decks do, feeds the page's rows with
    /// what it said, and takes its outcome.
    fn follow_device_test(&mut self, ctx: &Context, state: &EngineState) {
        let env = self.device_test_env(state);
        let Some(run) = &mut self.device_test.run else {
            return;
        };
        run.watch(env.deck_playing, env.engine_lost);
        ctx.request_repaint_after(crate::repaint::TEST_PAGE);
        let outcome = run.poll();
        let updates = run.take_updates();
        self.follow_performance(&updates);
        if outcome.is_some() {
            self.device_test.run = None;
        }
        self.finish_device_test(outcome);
    }

    /// The end of a test, when it came: a finished one is kept (with the
    /// model its bench picked); one that stopped and the long row keep
    /// nothing.
    pub(super) fn finish_device_test(&mut self, outcome: Option<Outcome>) {
        if let Some(outcome) = &outcome {
            self.automatic_ended(outcome);
        }
        match outcome {
            None => {}
            Some(Outcome::Stopped(why)) => {
                self.device_test.stopped = Some(why);
                toast::info(tr(why.text()));
                self.performance_ended(false);
            }
            Some(Outcome::Finished(capability)) => {
                self.adopt_bench_model(&capability);
                self.keep_result(*capability);
                self.performance_ended(true);
            }
            // The long row is only logged: nothing is kept, the tier and the
            // model stay as they were; the grid's rows it did not run are
            // skipped.
            Some(Outcome::Long(_)) => self.performance_ended(false),
        }
    }

    fn keep_result(&mut self, capability: Capability) {
        self.device_test.store.record(capability);
        self.save_device_store();
        self.device_test.matched_for = None;
        self.match_result();
        self.device_test.effective = apply::effective(
            &self.settings,
            self.device_test.tested.as_ref().map(|(_, l)| l),
        );
    }

    pub(super) fn save_device_store(&self) {
        if !self.device_test.persist {
            return;
        }
        if let Err(e) = device_test::write_store(&self.device_test.store) {
            toast::error(format!("Cannot save the device test: {e}"));
        }
    }

    /// The first launch: when it is calm Preferences open on Performance
    /// once; what the page runs is followed every frame.
    fn offer_performance(&mut self, ctx: &Context, state: &EngineState) {
        self.device_test.frames = self.device_test.frames.saturating_add(1);
        let calm = self.device_test.frames >= OFFER_AFTER_FRAMES
            && self.crash_ask.is_none()
            && self.reset_ask.is_none()
            && self.quit_ask.is_none()
            && !self.asking_device()
            && !self.device_test.running()
            && device_test::may_start(&self.device_test_env(state)).is_ok();
        self.update_performance(ctx, state, calm);
    }

    /// Where live stems do not run, a stopped deck's track is separated in
    /// the background by the offline job (as Generate Stems does), and the
    /// job stops when a deck starts to play.
    fn separate_stopped_decks(&mut self, state: &EngineState) {
        let playing = self.playing.contains(&true);
        if playing && !self.device_test.idle_jobs.is_empty() {
            let running = self.browser.stem_jobs().progress().and_then(|p| p.track);
            if running.is_some_and(|t| self.device_test.idle_jobs.contains(&t)) {
                self.browser.stem_jobs().cancel();
            }
            self.device_test.idle_jobs.clear();
        }
        let available = crate::memory::available();
        let quiet = !playing
            && !self.decks.iter().any(DeckView::is_busy)
            && !crate::realtime_stems::memory_tight(crate::memory::limited(), available)
            && crate::memory::may_start(available);
        let enabled = self.settings.features.on(Feature::Stems) && self.settings.realtime_stems;
        let can_separate = self.browser.stem_jobs().has_model() && fades_separate::supported();
        for deck in 0..DECKS {
            let others = self.browser.stem_jobs().live_others_count(deck);
            let live_off = !self.device_test.effective.stems_fit(others);
            if !Idle::wanted(enabled, live_off, can_separate) {
                continue;
            }
            let Some(track) = self.stopped_plain_track(deck, state) else {
                continue;
            };
            let idle = Idle {
                wanted: true,
                track_needs_stems: self.browser.can_generate_stems(track),
                quiet: quiet
                    && Idle::free_to_separate(
                        !self.browser.stem_jobs().is_idle(),
                        self.browser.memory_allows_stems(available),
                    ),
            };
            if idle.starts() {
                log::info!(
                    "device test: deck {deck} is stopped and has no live stems, separating its track {track} in the background"
                );
                self.browser.generate_stems(track);
                self.device_test.idle_jobs.push(track);
            }
        }
    }

    /// The library track on a deck that holds it as a plain mix and does
    /// not play.
    fn stopped_plain_track(&self, deck: usize, state: &EngineState) -> Option<i64> {
        let view = &self.decks[deck];
        let d = &state.decks[deck];
        let plain = view.plain_audio().is_some() && d.loaded && !d.stems && !d.playing;
        (plain && !view.live && view.stems_wanted)
            .then(|| view.track_id())
            .flatten()
            .filter(|&id| id >= 0)
    }

    /// What Preferences shows: the last result, the limits, the progress.
    pub(super) fn show_device_test(&mut self, state: &EngineState) {
        let refusal = device_test::may_start(&self.device_test_env(state)).err();
        let dt = &self.device_test;
        let status = Status {
            tested: dt.tested.clone(),
            auto: dt.tested.as_ref().map_or_else(Auto::default, |(_, l)| {
                // What the engine in use allows: the tiles show what the
                // person really gets, the pick or their own choice.
                let a = l.allowed(dt.effective.keylock);
                Auto {
                    max_decks: a.max_decks,
                    live_stems_decks: a.live_stems_decks,
                    stem_model: Some(a.stem_model).filter(|m| *m != StemModel::Off),
                    keylock: l.keylock.unwrap_or_default(),
                }
            }),
            using: Some(apply::model_of(apply::effective_quality(dt.effective))),
            flow: dt.setup.flow().cloned(),
            promise_s: self.promised_secs(),
            refusal,
            stopped: dt.stopped,
        };
        self.prefs.device_test.status = status;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device_test::Refusal;
    use eframe::egui;
    use fades_capability::{AudioResult, Backend, StemsResult};

    /// A slow result, measured on `app`'s audio stream.
    fn slow_device(app: &App) -> Capability {
        let setup = apply::setup_now(&crate::Settings::default(), None);
        let stream = app.audio_stream().expect("the test's engine");
        Capability {
            device: setup.device,
            app_version: setup.app_version,
            quality: setup.quality,
            backend: Backend::Cpu { threads: 2 },
            hop_s: 2.925,
            measured_at: 5,
            audio: AudioResult {
                headroom_pct_2: Some(60.0),
                headroom_pct_4: Some(10.0),
                sample_rate: stream.sample_rate,
                period_frames: stream.period_frames,
                ..AudioResult::default()
            },
            stems: StemsResult {
                window_s: [Some(5.5), None, None],
                ..StemsResult::default()
            },
            ..Capability::default()
        }
    }

    #[test]
    fn nothing_is_limited_before_a_test_and_nothing_is_asked_in_tests() {
        let (mut app, _renderer) = App::offline();
        let state = EngineState::default();
        let ctx = egui::Context::default();
        app.settings.deck_count = 4;
        for _ in 0..(OFFER_AFTER_FRAMES + 5) {
            app.update_device_test(&ctx, &state);
        }
        assert_eq!(app.settings.deck_count, 4);
        assert!(app.device_test.effective().stems_fit(3));
        assert!(!app.device_test.setup.open(), "tests are never asked");
    }

    #[test]
    fn a_slow_result_caps_the_decks_and_gives_the_choice_back_when_the_limit_goes() {
        let (mut app, _renderer) = App::offline();
        let state = EngineState::default();
        let ctx = egui::Context::default();
        app.settings.deck_count = 4;
        app.device_test.store.record(slow_device(&app));
        app.device_test.matched_for = None;
        app.update_device_test(&ctx, &state);
        assert_eq!(app.settings.deck_count, 2, "4 decks left 10 %: two");
        assert_eq!(
            app.settings.deck_count_wanted,
            Some(4),
            "the choice is kept"
        );
        assert!(
            !app.device_test.effective().stems_fit(0),
            "5.5 s a window: no live stems"
        );
        // The person sets the limit by hand: four decks again.
        app.settings.limits.max_decks = fades_capability::Choice::Manual(4);
        app.update_device_test(&ctx, &state);
        assert_eq!(app.settings.deck_count, 4);
        assert_eq!(app.settings.deck_count_wanted, None);
    }

    #[test]
    fn a_result_of_another_buffer_size_does_not_apply_and_performance_opens_once() {
        let (mut app, _renderer) = App::offline();
        let state = EngineState::default();
        let ctx = egui::Context::default();
        app.settings.deck_count = 4;
        let mut other = slow_device(&app);
        other.audio.period_frames *= 2;
        app.device_test.store.record(other);
        app.device_test.matched_for = None;
        app.device_test.frames = OFFER_AFTER_FRAMES;
        app.update_device_test(&ctx, &state);
        assert!(
            app.device_test.tested.is_none(),
            "measured on another buffer"
        );
        assert_eq!(app.settings.deck_count, 4, "its limits do not apply");
        assert!(
            app.prefs.shows(crate::prefs::Section::Performance),
            "asked to test again"
        );
        app.prefs.open = false;
        app.update_device_test(&ctx, &state);
        assert!(!app.prefs.open, "once for this stream");
    }

    #[test]
    fn a_deck_over_the_limit_does_not_start_live_stems() {
        let (mut app, _renderer) = App::offline();
        let state = EngineState::default();
        let ctx = egui::Context::default();
        app.device_test.store.record(slow_device(&app));
        app.device_test.matched_for = None;
        app.update_device_test(&ctx, &state);
        let start = app.separation(0, Some(1), true);
        assert!(!start.within_limit);
        assert!(!start.starts());
        app.settings.limits.live_stems_decks = fades_capability::Choice::Manual(2);
        app.update_device_test(&ctx, &state);
        // The limit counts decks at once: with nothing else separating,
        // the third and fourth decks may have live stems too.
        for deck in 0..fades_engine::DECKS {
            assert!(
                app.separation(deck, Some(1), true).within_limit,
                "deck {deck}"
            );
        }
    }

    #[test]
    fn a_running_test_is_refused_while_a_deck_plays() {
        let (app, _renderer) = App::offline();
        let mut state = EngineState::default();
        assert_eq!(device_test::may_start(&app.device_test_env(&state)), Ok(()));
        state.decks[1].playing = true;
        assert_eq!(
            device_test::may_start(&app.device_test_env(&state)),
            Err(Refusal::DeckPlaying)
        );
    }
}
