//! The automatic Performance test in the app (`FADES_RUN_PERFORMANCE=1`, or
//! `long` for the long row):
//! once the app is ready Preferences open on Performance and the test
//! starts as its Test button starts it; the log says when it waits, gives
//! up or ends. The rules are `device_test::auto`.

use std::time::Instant;

use eframe::egui::Context;
use fades_engine::EngineState;

use crate::App;
use crate::device_test::auto::{Ready, Step, Why, readiness};
use crate::device_test::{self, Outcome};
use crate::prefs::Section;

impl App {
    /// Once a frame: a run asked for and not started yet starts when the
    /// app is ready.
    pub(super) fn run_automatic(&mut self, ctx: &Context, state: &EngineState) {
        if !self.device_test.auto.waiting() || self.device_test.running() {
            return;
        }
        let ready = readiness(
            self.device_test.frames,
            self.device_test.setup.flow().is_some(),
            self.engine.is_ok(),
            device_test::may_start(&self.device_test_env(state)),
        );
        match self.device_test.auto.step(ready, Instant::now()) {
            Step::Nothing => {}
            Step::OpenPage => {
                if !self.prefs.shows(Section::Performance) {
                    self.prefs.open_section(ctx, Section::Performance);
                }
            }
            Step::Start => self.start_automatic(ctx, state),
            Step::Waits(why) => log_waits(why),
            Step::GiveUp(why) => log_refused(why),
        }
    }

    /// Starts the run as the page's Test button does.
    fn start_automatic(&mut self, ctx: &Context, state: &EngineState) {
        self.performance_test(ctx, state);
        if self.device_test.running() {
            self.device_test.auto.started();
            log::info!("performance test: automatic run started");
            return;
        }
        let refused = Ready::Not(Why::PageBusy);
        match self.device_test.auto.step(refused, Instant::now()) {
            Step::Waits(why) => log_waits(why),
            Step::GiveUp(why) => log_refused(why),
            Step::Nothing | Step::OpenPage | Step::Start => {}
        }
    }

    /// A test ended: the automatic one says how.
    pub(super) fn automatic_ended(&mut self, outcome: &Outcome) {
        if !self.device_test.auto.ended() {
            return;
        }
        log::info!(
            "performance test: run finished (automatic): {}",
            ended_text(outcome)
        );
    }
}

fn log_waits(why: Why) {
    log::info!(
        "performance test: automatic run waits: {}, trying again",
        why.message()
    );
}

fn log_refused(why: Why) {
    log::warn!("performance test: automatic run refused: {}", why.message());
}

/// How a run ended, in a few words.
fn ended_text(outcome: &Outcome) -> String {
    match outcome {
        Outcome::Finished(c) => {
            let passed = c.scenarios.iter().filter(|s| s.passed).count();
            format!(
                "finished, {passed} of {} scenarios passed",
                c.scenarios.len()
            )
        }
        Outcome::Stopped(why) => format!("stopped: {}", why.text()),
        Outcome::Long(Some(r)) => format!(
            "finished the long row, {}",
            if r.passed { "passed" } else { "failed" }
        ),
        Outcome::Long(None) => "stopped: the long row needs live stems, none here".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device_test::auto::{AutoRun, SETTLE_FRAMES};
    use crate::device_test::matrix::long::LongRow;
    use crate::device_test::{Abort, Handle};
    use eframe::egui;
    use fades_capability::{Capability, ScenarioResult};

    #[test]
    fn a_finished_and_a_stopped_run_say_how_they_ended() {
        let c = Capability {
            scenarios: vec![
                ScenarioResult {
                    passed: true,
                    ..ScenarioResult::default()
                },
                ScenarioResult::default(),
            ],
            ..Capability::default()
        };
        assert_eq!(
            ended_text(&Outcome::Finished(Box::new(c))),
            "finished, 1 of 2 scenarios passed"
        );
        assert_eq!(
            ended_text(&Outcome::Stopped(Abort::Cancelled)),
            "stopped: Stopped"
        );
        let row = ScenarioResult {
            passed: true,
            ..ScenarioResult::default()
        };
        assert_eq!(
            ended_text(&Outcome::Long(Some(row))),
            "finished the long row, passed"
        );
        assert!(ended_text(&Outcome::Long(None)).starts_with("stopped: "));
    }

    thread_local! {
        /// The long row of each config the test's starter was given.
        static GIVEN: std::cell::RefCell<Vec<Option<LongRow>>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    /// What the starter was given so far in this test's thread.
    fn given() -> Vec<Option<LongRow>> {
        GIVEN.with(|g| g.borrow().clone())
    }

    #[test]
    fn long_starts_the_long_row_only_and_keeps_nothing() {
        let (mut app, _renderer) = App::offline();
        let state = EngineState::default();
        let ctx = egui::Context::default();
        app.device_test.auto = AutoRun::from_value(Some("long:120"));
        app.device_test.starter = |config, _| {
            GIVEN.with(|g| g.borrow_mut().push(config.long));
            Handle::silent()
        };
        for _ in 0..(SETTLE_FRAMES + 3) {
            app.update_device_test(&ctx, &state);
        }
        assert!(app.device_test.running(), "started");
        let row = LongRow::playing(120);
        assert_eq!(given(), [row], "one run, the long row");
        let before = app.device_test.store.clone();
        app.device_test.run = None;
        let result = ScenarioResult {
            decks: 4,
            passed: true,
            ..ScenarioResult::default()
        };
        app.finish_device_test(Some(Outcome::Long(Some(result))));
        assert_eq!(app.device_test.auto, AutoRun::Done);
        assert_eq!(
            app.device_test.store, before,
            "nothing saved: the tier stays"
        );
        // A Test pressed afterwards runs the grid.
        app.performance_test(&ctx, &state);
        assert!(app.device_test.running());
        assert_eq!(given(), [row, None], "then the grid");
    }

    #[test]
    fn one_runs_the_grid_not_the_long_row() {
        let (mut app, _renderer) = App::offline();
        let state = EngineState::default();
        let ctx = egui::Context::default();
        app.device_test.auto = AutoRun::from_value(Some("1"));
        app.device_test.starter = |config, _| {
            GIVEN.with(|g| g.borrow_mut().push(config.long));
            Handle::silent()
        };
        for _ in 0..(SETTLE_FRAMES + 3) {
            app.update_device_test(&ctx, &state);
        }
        assert!(app.device_test.running());
        assert_eq!(given(), [None], "the grid");
    }

    #[test]
    fn the_flag_starts_one_run_and_records_spikes_without_saving_the_switch() {
        let (mut app, _renderer) = App::offline();
        let state = EngineState::default();
        let ctx = egui::Context::default();
        app.device_test.auto = AutoRun::from_value(Some("1"));
        app.device_test.starter = |_, _| Handle::silent();
        for _ in 0..SETTLE_FRAMES {
            app.update_device_test(&ctx, &state);
            assert!(!app.device_test.running(), "not before the app settled");
        }
        for _ in 0..3 {
            app.update_device_test(&ctx, &state);
        }
        assert!(app.device_test.running(), "started");
        assert!(app.prefs.shows(Section::Performance), "on its page");
        assert_eq!(app.device_test.auto, AutoRun::Running);
        // Its end: one run, never a second.
        app.device_test.run = None;
        app.finish_device_test(Some(Outcome::Stopped(Abort::Cancelled)));
        assert_eq!(app.device_test.auto, AutoRun::Done);
        for _ in 0..SETTLE_FRAMES {
            app.update_device_test(&ctx, &state);
        }
        assert!(!app.device_test.running(), "exactly one run");
        // The recorder is on for the launch; the saved switch is not.
        assert!(app.device_test.auto.diagnose());
        app.watchdog_audio(&state);
        assert!(app.spikes.is_on(), "spikes are recorded");
        assert!(!app.settings.diagnose, "the switch is not saved on");
    }

    #[test]
    fn without_the_flag_nothing_starts() {
        let (mut app, _renderer) = App::offline();
        let state = EngineState::default();
        let ctx = egui::Context::default();
        app.device_test.starter = |_, _| Handle::silent();
        for _ in 0..(SETTLE_FRAMES + 5) {
            app.update_device_test(&ctx, &state);
        }
        assert!(!app.device_test.running());
        app.watchdog_audio(&state);
        assert!(!app.spikes.is_on());
    }
}
