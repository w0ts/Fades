//! The Performance page as a state machine, pure: no screen, no files, no
//! network. One page, three parts: the models and their downloads, the test
//! as one row for the stem bench and one for each scenario of the grid
//! (decks x stem mode x keylock) filling as the runner works, and the result.
//! The app feeds it what happens (a download moved, the runner said
//! something) and reads what to draw.

use fades_capability::grid::status;
use fades_capability::model::load_pct;
use fades_capability::{Capability, Fail, KeylockQuality, Scenario, Skipped, StemMode, cost_order};

use crate::device_test::matrix::bench::BenchRow;
use crate::device_test::matrix::{SoFar, Update};

/// A model the page knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Model {
    /// The short stem model (3.9 s window).
    StemFast,
    /// The long stem model (7.8 s window).
    StemBest,
    /// The compiled Core ML stem model, next to the ONNX files.
    CoreMl,
    /// The beat model: no part of the test, so the setup alone lists it.
    Beat,
    /// The similarity model (what a track sounds like, for Next): the setup
    /// alone lists it too.
    Sound,
}

impl Model {
    /// The models the test uses, in the list's order.
    pub const ALL: [Self; 3] = [Self::StemFast, Self::StemBest, Self::CoreMl];

    /// The name in the list.
    pub fn label(self) -> &'static str {
        match self {
            Self::StemFast => "Stems Fast",
            Self::StemBest => "Stems Best",
            Self::CoreMl => "Core ML",
            Self::Beat => "Beats",
            Self::Sound => "Similarity",
        }
    }
}

/// Where one model is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fetch {
    /// Not on the device; the Download button takes it.
    Missing,
    /// Waits for its turn in the one download.
    Queued,
    /// Arriving, 0 to 1.
    Downloading(f32),
    /// On the device and verified.
    Installed,
    /// The download failed or did not verify; the rest went on.
    Failed,
    /// The person skipped it.
    Skipped,
    /// There is nothing to download (not hosted): greyed.
    Unavailable,
}

impl Fetch {
    fn waiting(self) -> bool {
        matches!(self, Self::Queued | Self::Downloading(_))
    }

    fn wants_download(self) -> bool {
        matches!(self, Self::Missing | Self::Failed)
    }
}

/// One line of the models list.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelRow {
    pub model: Model,
    /// Megabytes; none where there is no file to name (unavailable).
    pub size_mb: Option<u32>,
    pub fetch: Fetch,
}

/// A stem model's size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Size {
    Fast,
    Best,
}

/// Which part of the grid a row belongs to (its small title).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    LiveStems,
    StemFiles,
    NoStems,
}

impl Group {
    pub const ALL: [Self; 3] = [Self::LiveStems, Self::StemFiles, Self::NoStems];

    pub fn title(self) -> &'static str {
        match self {
            Self::NoStems => "No stems",
            Self::StemFiles => "Stem files",
            Self::LiveStems => "Live stems",
        }
    }

    pub fn of(mode: StemMode) -> Self {
        match mode {
            StemMode::None => Self::NoStems,
            StemMode::Offline => Self::StemFiles,
            StemMode::Realtime => Self::LiveStems,
        }
    }
}

/// The name of a scenario's row: "4 decks \u{b7} Fine".
pub fn label(s: Scenario) -> String {
    let keylock = match s.keylock {
        KeylockQuality::Fine => "Fine",
        KeylockQuality::Light => "Fast",
    };
    format!("{} decks \u{b7} {keylock}", s.decks)
}

/// How a scenario's row stands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum State {
    Pending,
    /// 0 to 1.
    Running(f32),
    Pass,
    Fail,
    /// Not run: `Some(passes)` when the others settle it, `None` when it
    /// could not run here (no model) or the test stopped first.
    Skipped(Option<bool>),
}

/// One scenario of the grid and what it came to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScenarioRow {
    pub scenario: Scenario,
    pub state: State,
    /// The callback's load at its 99th slowest, in percent.
    pub load_pct: Option<f32>,
    pub dropouts: u32,
    /// The callback's mean load, in percent; none: not recorded.
    pub avg_load_pct: Option<f32>,
    /// The slowest callback's load, in percent; none: not recorded.
    pub max_load_pct: Option<f32>,
    /// The least seconds of stems ready ahead of a playhead (live stems).
    pub min_buffer_s: Option<f32>,
    /// How long the slowest deck waited for its first stems (live stems).
    pub first_stems_s: Option<f32>,
    /// It failed once and ran again.
    pub retried: bool,
    /// The first rule a failed scenario broke.
    pub fail: Option<Fail>,
    /// While it runs: the numbers counted so far in this run.
    pub so_far: Option<SoFar>,
}

impl ScenarioRow {
    fn new(scenario: Scenario) -> Self {
        Self {
            scenario,
            state: State::Pending,
            load_pct: None,
            dropouts: 0,
            avg_load_pct: None,
            max_load_pct: None,
            min_buffer_s: None,
            first_stems_s: None,
            retried: false,
            fail: None,
            so_far: None,
        }
    }
}

/// How the stem bench stands.
#[derive(Debug, Clone, PartialEq)]
pub enum BenchState {
    /// The test has not started.
    Idle,
    /// Stems are off: no bench.
    Off,
    Waiting,
    Running,
    /// One row for each model that was benched (Best first).
    Done(Vec<BenchRow>),
    /// No live stems on this device, and why.
    Skipped(Skipped),
}

/// The bench rows of a saved result: both models when the file has them, else
/// the one old row (with no marker: there is nothing to tell apart).
fn saved_bench(c: &Capability) -> BenchState {
    let rows: Vec<BenchRow> = if c.stem_benches.is_empty() {
        c.stem_bench
            .map(|b| BenchRow {
                model: b.model,
                bench: Ok(b),
                in_use: false,
            })
            .into_iter()
            .collect()
    } else {
        c.stem_benches
            .iter()
            .map(|b| BenchRow {
                model: b.model,
                bench: Ok(*b),
                in_use: c.stem_bench.is_some_and(|u| u.model == b.model),
            })
            .collect()
    };
    if rows.is_empty() {
        BenchState::Off
    } else {
        BenchState::Done(rows)
    }
}

/// A saved result as rows: what was run keeps its numbers, the others are
/// skipped, with the verdict the results settle where they do.
pub fn rows_of(c: &Capability) -> (BenchState, Vec<ScenarioRow>) {
    let bench = saved_bench(c);
    let rows = cost_order()
        .into_iter()
        .map(|s| {
            let mut row = ScenarioRow::new(s);
            match c.scenarios.iter().rev().find(|r| r.scenario() == s) {
                Some(r) => {
                    row.state = if r.passed { State::Pass } else { State::Fail };
                    row.load_pct = Some(load_pct(r.headroom_pct));
                    row.dropouts = r.dropouts;
                    row.avg_load_pct = r.avg_load_pct;
                    row.max_load_pct = r.max_load_pct;
                    row.min_buffer_s = r.min_stem_buffer_s;
                    row.first_stems_s = r.first_stems_s;
                    row.retried = r.retried;
                }
                None => row.state = State::Skipped(status(&c.scenarios, s)),
            }
            row
        })
        .collect();
    (bench, rows)
}

/// The part of the page that runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Not started: the models are listed, the test waits for its button.
    Idle,
    Running,
    Finished,
}

/// The page.
#[derive(Debug, Clone, PartialEq)]
pub struct Flow {
    models: Vec<ModelRow>,
    bench: BenchState,
    rows: Vec<ScenarioRow>,
    stage: Stage,
}

impl Flow {
    /// The page with each model as it is now: `models` gives its row.
    pub fn new(models: Vec<ModelRow>) -> Self {
        Self {
            models,
            bench: BenchState::Idle,
            rows: Vec::new(),
            stage: Stage::Idle,
        }
    }

    pub fn models(&self) -> &[ModelRow] {
        &self.models
    }

    pub fn bench(&self) -> &BenchState {
        &self.bench
    }

    pub fn rows(&self) -> &[ScenarioRow] {
        &self.rows
    }

    pub fn stage(&self) -> Stage {
        self.stage
    }

    pub fn fetch_of(&self, model: Model) -> Option<Fetch> {
        self.models
            .iter()
            .find(|r| r.model == model)
            .map(|r| r.fetch)
    }

    fn set_fetch(&mut self, model: Model, fetch: Fetch) {
        if let Some(r) = self.models.iter_mut().find(|r| r.model == model) {
            r.fetch = fetch;
        }
    }

    /// A download is on its way.
    pub fn downloading(&self) -> bool {
        self.models.iter().any(|r| r.fetch.waiting())
    }

    /// Whether there is something the Download button can take.
    pub fn can_download(&self) -> bool {
        !self.downloading() && self.models.iter().any(|r| r.fetch.wants_download())
    }

    /// The Download button: everything missing waits for its turn, in the
    /// list's order. The models to fetch are given back.
    pub fn download_all(&mut self) -> Vec<Model> {
        if !self.can_download() {
            return Vec::new();
        }
        let mut queue = Vec::new();
        for r in &mut self.models {
            if r.fetch.wants_download() {
                r.fetch = Fetch::Queued;
                queue.push(r.model);
            }
        }
        queue
    }

    /// The model arrived by `fraction`.
    pub fn progress(&mut self, model: Model, fraction: f32) {
        if self.fetch_of(model).is_some_and(Fetch::waiting) {
            self.set_fetch(model, Fetch::Downloading(fraction.clamp(0.0, 1.0)));
        }
    }

    /// The model's download ended. A failure is a row, not the end: the rest
    /// goes on.
    pub fn finished(&mut self, model: Model, ok: bool) {
        if self.fetch_of(model).is_some_and(Fetch::waiting) {
            self.set_fetch(model, if ok { Fetch::Installed } else { Fetch::Failed });
        }
    }

    /// The per-model Skip. True when that model is arriving now, so its
    /// transfer must be stopped.
    pub fn skip(&mut self, model: Model) -> bool {
        let Some(fetch) = self.fetch_of(model) else {
            return false;
        };
        if matches!(fetch, Fetch::Installed | Fetch::Unavailable) {
            return false;
        }
        self.set_fetch(model, Fetch::Skipped);
        matches!(fetch, Fetch::Downloading(_))
    }

    /// A skipped model is wanted after all.
    pub fn want(&mut self, model: Model) {
        if self.fetch_of(model) == Some(Fetch::Skipped) {
            self.set_fetch(model, Fetch::Missing);
        }
    }

    /// The Test button: every scenario of the grid waits (the stem bench
    /// too, with stems). Nothing starts while a download runs or a test is
    /// running.
    pub fn start_test(&mut self, with_stems: bool) -> bool {
        if self.downloading() || self.stage == Stage::Running {
            return false;
        }
        self.rows = cost_order().into_iter().map(ScenarioRow::new).collect();
        self.bench = if with_stems {
            BenchState::Waiting
        } else {
            BenchState::Off
        };
        self.stage = Stage::Running;
        true
    }

    fn row_mut(&mut self, s: Scenario) -> Option<&mut ScenarioRow> {
        self.rows.iter_mut().find(|r| r.scenario == s)
    }

    /// Follows what the runner said.
    pub fn apply(&mut self, update: &Update) {
        match update {
            Update::BenchStarted => self.bench = BenchState::Running,
            Update::BenchDone(report) => self.bench = BenchState::Done(report.rows()),
            Update::BenchSkipped(why) => self.bench = BenchState::Skipped(why.clone()),
            Update::Started(s) => {
                if let Some(r) = self.row_mut(*s) {
                    r.state = State::Running(0.0);
                    r.so_far = None;
                }
            }
            Update::Progress(s, f, so_far) => {
                if let Some(r) = self.row_mut(*s) {
                    // A run is half of the bar: a failed one gets a second
                    // run, and the bar goes on from the middle.
                    let half = f.clamp(0.0, 1.0) / 2.0;
                    r.state = State::Running(if r.retried { 0.5 + half } else { half });
                    r.so_far = *so_far;
                }
            }
            Update::Retrying(s) => {
                if let Some(r) = self.row_mut(*s) {
                    r.state = State::Running(0.5);
                    r.retried = true;
                    r.so_far = None;
                }
            }
            Update::Done { result, fail } => {
                if let Some(r) = self.row_mut(result.scenario()) {
                    r.state = if result.passed {
                        State::Pass
                    } else {
                        State::Fail
                    };
                    r.load_pct = Some(load_pct(result.headroom_pct));
                    r.dropouts = result.dropouts;
                    r.avg_load_pct = result.avg_load_pct;
                    r.max_load_pct = result.max_load_pct;
                    r.min_buffer_s = result.min_stem_buffer_s;
                    r.first_stems_s = result.first_stems_s;
                    r.retried = result.retried;
                    r.fail = *fail;
                    r.so_far = None;
                }
            }
            Update::Skipped(s, known) => {
                if let Some(r) = self.row_mut(*s)
                    && r.state == State::Pending
                {
                    r.state = State::Skipped(*known);
                }
            }
        }
    }

    /// The runner is over: the rows it did not reach stay as they are.
    pub fn finish(&mut self) {
        self.stage = Stage::Finished;
    }

    /// The test stopped before the end (a deck started, Cancel): what did
    /// not run is skipped, with no verdict.
    pub fn abort(&mut self) {
        for r in &mut self.rows {
            if matches!(r.state, State::Pending | State::Running(_)) {
                r.state = State::Skipped(None);
            }
        }
        if matches!(self.bench, BenchState::Waiting | BenchState::Running) {
            self.bench = BenchState::Skipped(Skipped::Cancelled);
        }
        self.stage = Stage::Finished;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fades_capability::ScenarioResult;

    fn row(model: Model, fetch: Fetch) -> ModelRow {
        ModelRow {
            model,
            size_mb: Some(10),
            fetch,
        }
    }

    fn flow(fetches: [Fetch; 3]) -> Flow {
        let models = Model::ALL
            .into_iter()
            .zip(fetches)
            .map(|(m, f)| row(m, f))
            .collect();
        Flow::new(models)
    }

    const FRESH: [Fetch; 3] = [Fetch::Missing, Fetch::Missing, Fetch::Unavailable];

    fn state_of(f: &Flow, s: Scenario) -> State {
        f.rows().iter().find(|r| r.scenario == s).unwrap().state
    }

    fn scenario(decks: u8, stems: StemMode, keylock: KeylockQuality) -> Scenario {
        Scenario {
            decks,
            stems,
            keylock,
        }
    }

    fn done(s: Scenario, passed: bool, headroom: f32, dropouts: u32) -> Update {
        Update::Done {
            result: ScenarioResult {
                decks: s.decks,
                stems: s.stems,
                keylock: s.keylock,
                passed,
                headroom_pct: headroom,
                dropouts,
                ..ScenarioResult::default()
            },
            fail: (!passed).then_some(Fail::Dropouts(dropouts)),
        }
    }

    #[test]
    fn download_goes_to_progress_and_a_tap_starts_the_test() {
        let mut f = flow(FRESH);
        assert_eq!(f.stage(), Stage::Idle);
        assert_eq!(f.rows().len(), 0);
        let queue = f.download_all();
        assert_eq!(
            queue,
            [Model::StemFast, Model::StemBest],
            "everything missing, the unavailable one left out"
        );
        assert!(f.downloading() && !f.can_download());
        f.progress(Model::StemFast, 0.5);
        assert_eq!(f.fetch_of(Model::StemFast), Some(Fetch::Downloading(0.5)));
        f.finished(Model::StemFast, true);
        assert!(!f.start_test(true), "one more is on its way");
        f.finished(Model::StemBest, true);
        assert_eq!(f.stage(), Stage::Idle, "the test waits for its tap");
        assert!(f.start_test(true));
        assert_eq!(f.stage(), Stage::Running);
        assert_eq!(f.rows().len(), 12, "the whole grid waits");
        assert_eq!(f.bench(), &BenchState::Waiting);
        assert!(!f.start_test(true), "only once at a time");
        f.finish();
        assert!(f.start_test(false), "again after the end");
        assert_eq!(f.bench(), &BenchState::Off);
        assert!(f.rows().iter().all(|r| r.state == State::Pending));
    }

    #[test]
    fn a_row_follows_started_progress_and_its_result() {
        let mut f = flow(FRESH);
        f.start_test(true);
        let top = scenario(4, StemMode::Realtime, KeylockQuality::Fine);
        f.apply(&Update::BenchStarted);
        assert_eq!(f.bench(), &BenchState::Running);
        f.apply(&Update::Started(top));
        assert_eq!(state_of(&f, top), State::Running(0.0));
        f.apply(&Update::Progress(top, 0.4, None));
        assert_eq!(
            state_of(&f, top),
            State::Running(0.2),
            "a run is half the bar"
        );
        f.apply(&Update::Retrying(top));
        let r = *f.rows().iter().find(|r| r.scenario == top).unwrap();
        assert!(r.retried && r.state == State::Running(0.5));
        f.apply(&Update::Progress(top, 0.4, None));
        assert!(
            matches!(state_of(&f, top), State::Running(v) if (v - 0.7).abs() < 1e-6),
            "the retry fills the rest"
        );
        f.apply(&done(top, false, 20.0, 4));
        let r = *f.rows().iter().find(|r| r.scenario == top).unwrap();
        assert_eq!(r.state, State::Fail);
        assert!(
            (r.load_pct.unwrap() - 80.0).abs() < 1e-4,
            "load is 100 - headroom"
        );
        assert_eq!((r.dropouts, r.fail), (4, Some(Fail::Dropouts(4))));
    }

    #[test]
    fn a_scenario_settled_by_the_others_is_skipped_and_a_run_one_is_not_touched() {
        let mut f = flow(FRESH);
        f.start_test(true);
        let top = scenario(4, StemMode::Realtime, KeylockQuality::Fine);
        let cheap = scenario(2, StemMode::None, KeylockQuality::Light);
        f.apply(&done(top, true, 70.0, 0));
        f.apply(&Update::Skipped(top, Some(true)));
        f.apply(&Update::Skipped(cheap, Some(true)));
        assert_eq!(state_of(&f, top), State::Pass, "its own result stays");
        assert_eq!(state_of(&f, cheap), State::Skipped(Some(true)));
    }

    #[test]
    fn the_labels_name_the_decks_and_the_keylock_and_fit_the_page() {
        let l = |d, k| label(scenario(d, StemMode::None, k));
        assert_eq!(l(4, KeylockQuality::Fine), "4 decks \u{b7} Fine");
        assert_eq!(l(2, KeylockQuality::Light), "2 decks \u{b7} Fast");
        for s in cost_order() {
            assert!(label(s).chars().count() <= 16, "{}", label(s));
        }
        assert_eq!(Group::of(StemMode::Realtime).title(), "Live stems");
        assert_eq!(Group::of(StemMode::Offline).title(), "Stem files");
        assert_eq!(
            Group::ALL.map(Group::title),
            ["Live stems", "Stem files", "No stems"]
        );
        // The rows run in the page's order: groups top to bottom, 4 Fine,
        // 4 Fast, 2 Fine, 2 Fast in each.
        let rows: Vec<_> = cost_order().into_iter().map(label).collect();
        assert_eq!(
            rows[..4],
            [
                "4 decks \u{b7} Fine",
                "4 decks \u{b7} Fast",
                "2 decks \u{b7} Fine",
                "2 decks \u{b7} Fast"
            ]
        );
    }

    #[test]
    fn an_abort_skips_what_did_not_run_and_keeps_what_did() {
        let mut f = flow(FRESH);
        f.start_test(true);
        let top = scenario(4, StemMode::Realtime, KeylockQuality::Fine);
        let next = scenario(4, StemMode::Realtime, KeylockQuality::Light);
        f.apply(&Update::BenchStarted);
        f.apply(&done(top, true, 70.0, 0));
        f.apply(&Update::Started(next));
        f.abort();
        assert_eq!(f.stage(), Stage::Finished);
        assert_eq!(state_of(&f, top), State::Pass);
        assert_eq!(state_of(&f, next), State::Skipped(None));
        assert_eq!(f.bench(), &BenchState::Skipped(Skipped::Cancelled));
        assert!(
            f.rows()
                .iter()
                .all(|r| !matches!(r.state, State::Pending | State::Running(_)))
        );
    }

    #[test]
    fn a_saved_result_reads_as_rows_with_the_settled_ones_skipped() {
        let top = scenario(4, StemMode::Realtime, KeylockQuality::Fine);
        let c = Capability {
            scenarios: vec![ScenarioResult {
                decks: top.decks,
                stems: top.stems,
                keylock: top.keylock,
                passed: true,
                headroom_pct: 55.0,
                min_stem_buffer_s: Some(2.4),
                first_stems_s: Some(2.9),
                ..ScenarioResult::default()
            }],
            ..Capability::default()
        };
        let (bench, rows) = rows_of(&c);
        assert_eq!(bench, BenchState::Off, "no bench in the file");
        assert_eq!(rows.len(), 12);
        let own = rows.iter().find(|r| r.scenario == top).unwrap();
        assert_eq!(own.state, State::Pass);
        assert!((own.load_pct.unwrap() - 45.0).abs() < 1e-4);
        assert_eq!(
            (own.min_buffer_s, own.first_stems_s),
            (Some(2.4), Some(2.9))
        );
        let cheap = scenario(2, StemMode::None, KeylockQuality::Light);
        let settled = rows.iter().find(|r| r.scenario == cheap).unwrap();
        assert_eq!(settled.state, State::Skipped(Some(true)));
        // Nothing run: nothing settled either.
        let (_, none) = rows_of(&Capability::default());
        assert!(none.iter().all(|r| r.state == State::Skipped(None)));
    }

    #[test]
    fn a_failed_download_is_a_row_and_the_rest_goes_on() {
        let mut f = flow(FRESH);
        f.download_all();
        f.finished(Model::StemFast, false);
        assert_eq!(f.fetch_of(Model::StemFast), Some(Fetch::Failed));
        f.finished(Model::StemBest, true);
        assert!(f.start_test(true));
        // The failed one can be fetched again.
        assert!(f.can_download());
        assert_eq!(f.download_all(), [Model::StemFast]);
    }

    #[test]
    fn a_skipped_model_can_be_wanted_again_and_nothing_else_changes() {
        let mut f = flow(FRESH);
        f.skip(Model::StemFast);
        f.want(Model::StemFast);
        assert_eq!(f.fetch_of(Model::StemFast), Some(Fetch::Missing));
        f.download_all();
        f.finished(Model::StemBest, true);
        f.want(Model::StemBest);
        assert_eq!(f.fetch_of(Model::StemBest), Some(Fetch::Installed));
    }

    #[test]
    fn skip_leaves_a_model_out_and_stops_the_one_that_is_arriving() {
        let mut f = flow(FRESH);
        f.download_all();
        f.progress(Model::StemFast, 0.2);
        assert!(f.skip(Model::StemFast), "arriving: its transfer stops");
        assert!(!f.skip(Model::StemBest), "queued: nothing to stop");
        assert_eq!(f.fetch_of(Model::StemFast), Some(Fetch::Skipped));
        assert!(!f.skip(Model::CoreMl), "nothing to skip");
    }

    #[test]
    fn nothing_starts_while_a_download_runs() {
        let mut f = flow(FRESH);
        f.download_all();
        assert!(!f.start_test(true));
    }
}
