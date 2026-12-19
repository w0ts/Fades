//! The timecode decks at run time: each frame the settings say which deck
//! needs which decoder; a worker thread builds it (the record's table takes
//! up to a second) and the engine gets it ready-made. While a deck's record
//! is detected, the worker also listens to the deck's input and names the
//! record.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use fades_engine::timecode::{self as engine, Detection, Detector, Format, Table, TimecodeState};
use fades_engine::{Command, DECKS, EngineState};

use super::calibration::{AutoView, Measure, Refusal, Step, cycles_per_frame, plays_steadily};
use super::scope::Scope;
use super::stability::{PitchHistory, Stability};
use super::{Key, Mode, Record, decoder_config, wanted};
use crate::App;
use crate::features::Feature;

/// Work for the worker thread.
enum Job {
    Build {
        deck: usize,
        generation: u64,
        key: Key,
        settings: engine::DeckTimecode,
    },
    Detect {
        deck: usize,
        sample_rate: u32,
        phono: bool,
        /// The input pair the frames come from (for the log).
        routing: Option<(u16, u16)>,
        frames: Vec<f32>,
    },
}

/// What the worker sends back.
enum Done {
    Built {
        deck: usize,
        generation: u64,
        timecode: Box<engine::TimecodeDeck>,
    },
    Detected {
        deck: usize,
        detection: Detection,
    },
}

/// The worker: the tables it built, kept for the next deck or change, and
/// a detector per deck, with what it heard lately (`diagnose`).
struct Worker {
    tables: HashMap<Format, Arc<Table>>,
    detectors: [Option<(u32, bool, Detector)>; DECKS],
    heard: [super::diagnose::Recent; DECKS],
}

impl Worker {
    fn table(&mut self, format: Format) -> Arc<Table> {
        Arc::clone(
            self.tables
                .entry(format)
                .or_insert_with(|| Arc::new(Table::build(format))),
        )
    }

    fn run(mut self, jobs: &Receiver<Job>, done: &Sender<Done>) {
        while let Ok(job) = jobs.recv() {
            let reply = match job {
                Job::Build {
                    deck,
                    generation,
                    key,
                    settings,
                } => {
                    let table = self.table(key.format);
                    let config = decoder_config(&key);
                    let timecode =
                        engine::TimecodeDeck::for_engine(table, config, key.routing, settings);
                    Some(Done::Built {
                        deck,
                        generation,
                        timecode,
                    })
                }
                Job::Detect {
                    deck,
                    sample_rate,
                    phono,
                    routing,
                    frames,
                } => self
                    .detect(deck, (sample_rate, phono, routing), &frames)
                    .map(|detection| Done::Detected { deck, detection }),
            };
            if let Some(reply) = reply
                && done.send(reply).is_err()
            {
                return;
            }
        }
    }

    fn detect(
        &mut self,
        deck: usize,
        (sample_rate, phono, routing): (u32, bool, Option<(u16, u16)>),
        frames: &[f32],
    ) -> Option<Detection> {
        let fresh = !matches!(
            &self.detectors.get(deck)?,
            Some((rate, p, _)) if *rate == sample_rate && *p == phono
        );
        if fresh {
            self.heard[deck].forget();
            let tables: Vec<Arc<Table>> = Format::ALL.into_iter().map(|f| self.table(f)).collect();
            self.detectors[deck] = Some((
                sample_rate,
                phono,
                Detector::with_tables(&tables, sample_rate, phono),
            ));
        }
        self.heard[deck].push(frames, sample_rate);
        let (_, _, detector) = self.detectors[deck].as_mut()?;
        let found = detector.feed(frames);
        if let Some(detection) = &found {
            let heard = &mut self.heard[deck];
            if heard.worth_noting(detection, std::time::Instant::now()) {
                let candidates = detector.candidates();
                log::info!(
                    "{}",
                    super::diagnose::detection_line(deck, detection, routing, &candidates)
                );
                super::diagnose::write_wav(&super::diagnose::wav_path(deck), heard, sample_rate);
            }
            // The next detection starts afresh.
            self.detectors[deck] = None;
        }
        found
    }
}

/// One deck at run time.
#[derive(Debug, Default)]
struct DeckRun {
    /// The decoder asked for, and the request's number.
    wanted: Option<(Key, u64)>,
    /// The settings the engine has (or gets with the decoder).
    settings: Option<engine::DeckTimecode>,
    scope: Scope,
    state: Option<TimecodeState>,
    /// The speeds read lately, for the panel's steadiness.
    pitches: PitchHistory,
    /// Detection named the record since the deck's timecode came on: a
    /// lock alone does not stop it before, as the first guess (Traktor A
    /// at 33) also locks onto a record at 45 rpm, at the wrong speed.
    named: bool,
    /// Auto measuring the input, and what the panel says of it.
    measure: Option<Measure>,
    auto: AutoView,
    /// The record alone moves the deck (`exact`).
    exact: bool,
}

/// What a DVS deck's panel shows of its signal.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DeckMonitor {
    /// The deck's decoder is asked for (on, input chosen, record known).
    pub active: bool,
    /// The engine's reading, once the decoder runs.
    pub state: Option<TimecodeState>,
    pub points: Vec<[f32; 2]>,
    /// How steady the record's speed is lately, while it is read.
    pub stability: Option<Stability>,
    /// Auto: measuring, done or refused.
    pub auto: AutoView,
}

/// The timecode decks' run-time state, kept in the app.
pub struct Runtime {
    jobs: Option<Sender<Job>>,
    done: Option<Receiver<Done>>,
    /// On the heap: the app is moved by value while it is built, and every
    /// byte it holds inline is stack in each of those frames.
    decks: Box<[DeckRun; DECKS]>,
    generation: u64,
    /// The inputs Fades does not measure by itself any more this session:
    /// measured, refused or set by hand.
    settled: Vec<(u16, u16)>,
    /// The DVS log (`dvs_log`).
    pub(crate) log: super::dvs_log::LogRun,
}

impl std::fmt::Debug for Runtime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Runtime")
            .field("decks", &self.decks)
            .field("generation", &self.generation)
            .finish_non_exhaustive()
    }
}

impl Default for Runtime {
    fn default() -> Self {
        Self::new()
    }
}

impl Runtime {
    pub fn new() -> Self {
        Self {
            jobs: None,
            done: None,
            decks: Box::new(std::array::from_fn(|_| DeckRun::default())),
            generation: 0,
            settled: Vec::new(),
            log: super::dvs_log::LogRun::default(),
        }
    }

    /// The engine was replaced: every decoder is asked for again, and each
    /// input measured again (it may be another device's).
    pub fn forget(&mut self) {
        for deck in &mut self.decks {
            deck.wanted = None;
            deck.settings = None;
            deck.state = None;
            deck.named = false;
            deck.measure = None;
        }
        self.settled.clear();
        self.log.forget();
    }

    /// `input` is not measured by itself any more this session.
    fn settle(&mut self, input: (u16, u16)) {
        if !self.settled.contains(&input) {
            self.settled.push(input);
        }
    }

    /// The worker thread, started the first time it is needed.
    fn send(&mut self, job: Job) {
        if self.jobs.is_none() {
            let (jobs, jobs_rx) = channel();
            let (done_tx, done) = channel();
            let worker = Worker {
                tables: HashMap::new(),
                detectors: std::array::from_fn(|_| None),
                heard: std::array::from_fn(|_| super::diagnose::Recent::default()),
            };
            let started = std::thread::Builder::new()
                .name("timecode tables".into())
                .spawn(move || worker.run(&jobs_rx, &done_tx));
            if let Err(e) = started {
                log::error!("cannot start the timecode worker: {e}");
                return;
            }
            self.jobs = Some(jobs);
            self.done = Some(done);
        }
        if let Some(jobs) = &self.jobs
            && jobs.send(job).is_err()
        {
            log::error!("the timecode worker stopped");
            self.jobs = None;
            self.done = None;
        }
    }

    /// Brings deck `d` to `key` and `settings`: a new decoder when the key
    /// changed, the settings alone when only they did.
    fn steer(
        &mut self,
        d: usize,
        key: Option<Key>,
        settings: engine::DeckTimecode,
        out: &mut Vec<Command>,
    ) {
        let now = self.decks[d].wanted.map(|(k, _)| k);
        if key != now {
            // Another decoder or input: a measure under way stops.
            if self.decks[d].measure.take().is_some() {
                self.decks[d].auto = AutoView::Idle;
            }
            match key {
                None => {
                    self.decks[d].wanted = None;
                    self.decks[d].settings = None;
                    self.decks[d].state = None;
                    self.decks[d].named = false;
                    out.push(Command::Timecode(d, None));
                }
                Some(key) => {
                    self.generation += 1;
                    let generation = self.generation;
                    self.decks[d].wanted = Some((key, generation));
                    self.decks[d].settings = Some(settings);
                    self.send(Job::Build {
                        deck: d,
                        generation,
                        key,
                        settings,
                    });
                }
            }
        } else if key.is_some() && self.decks[d].settings != Some(settings) {
            self.decks[d].settings = Some(settings);
            out.push(Command::TimecodeSettings(d, settings));
        }
    }

    /// The worker's replies: decoders for the engine (the latest request's
    /// only) and the records detected.
    fn receive(&mut self, out: &mut Vec<Command>) -> Vec<(usize, Detection)> {
        let mut found = Vec::new();
        let Some(done) = &self.done else {
            return found;
        };
        while let Ok(reply) = done.try_recv() {
            match reply {
                Done::Built {
                    deck,
                    generation,
                    timecode,
                } => {
                    let Some(run) = self.decks.get(deck) else {
                        continue;
                    };
                    if run.wanted.map(|(_, g)| g) != Some(generation) {
                        continue;
                    }
                    let built_with = timecode.settings();
                    out.push(Command::Timecode(deck, Some(timecode)));
                    if let Some(settings) = run.settings
                        && settings != built_with
                    {
                        out.push(Command::TimecodeSettings(deck, settings));
                    }
                }
                Done::Detected { deck, detection } => found.push((deck, detection)),
            }
        }
        found
    }

    /// What deck `d`'s DVS panel shows.
    pub fn deck_monitor(&self, d: usize) -> DeckMonitor {
        let run = &self.decks[d];
        DeckMonitor {
            active: run.wanted.is_some(),
            state: run.state,
            points: run.scope.points().to_vec(),
            stability: run.pitches.stability(),
            auto: run.auto,
        }
    }
}

/// What a deck's header shows of its timecode, when it has it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeaderTimecode {
    /// The mode chosen.
    pub mode: Mode,
    /// The engine's reading, once the decoder runs.
    pub state: Option<TimecodeState>,
}

impl App {
    /// Each frame: the decoders the settings ask for, the worker's
    /// replies, the inputs into the scopes and the detectors, and what the
    /// headers show.
    pub(crate) fn poll_timecode(&mut self, state: &EngineState) {
        let rate = self.engine.as_ref().ok().map(|e| e.info().sample_rate);
        let feature_on = self.settings.features.on(Feature::Timecode);
        for d in 0..DECKS {
            let deck = &self.settings.timecode.decks[d];
            let key = wanted(
                deck,
                feature_on,
                self.decks[d].live,
                self.settings.input_routing.decks[d],
                rate,
            );
            let settings = engine::DeckTimecode {
                correction: self
                    .settings
                    .timecode
                    .calibrations
                    .get(self.settings.input_routing.decks[d]),
                tuning: self.settings.timecode.tuning.engine(),
                ..deck.engine(
                    self.settings.timecode.needle_drop,
                    self.settings.timecode.lost,
                )
            };
            self.timecode.steer(d, key, settings, &mut self.outbox);
        }
        for (d, detection) in self.timecode.receive(&mut self.outbox) {
            if let Some(run) = self.timecode.decks.get_mut(d) {
                run.named = true;
            }
            self.take_detection(d, detection);
        }
        self.feed_timecode_inputs(state, rate);
        self.step_auto(state);
        self.measure_new_inputs(state, rate);
        let now = std::time::Instant::now();
        for d in 0..DECKS {
            // A DVS deck shows its mode button from the start, before an
            // input is chosen or a record read.
            let dvs = self.deck_type(d) == crate::status::DeckType::Timecode;
            let run = &mut self.timecode.decks[d];
            let exact = dvs && run.wanted.is_some() && self.settings.timecode.exact(d);
            if exact && !std::mem::replace(&mut run.exact, exact) {
                let synced = state.sync.synced[d];
                self.outbox
                    .extend(super::exact::let_go(d, &state.decks[d], synced));
            }
            run.exact = exact;
            run.state = state.timecode[d].filter(|_| run.wanted.is_some());
            let read = run.state.filter(|s| s.signal != engine::Signal::None);
            run.pitches.push(now, read.map(|s| s.pitch));
            self.decks[d].timecode = (dvs || run.wanted.is_some()).then_some(HeaderTimecode {
                mode: self.settings.timecode.decks[d].mode,
                state: run.state,
            });
        }
        self.feed_dvs_views();
        self.steer_dvs_log();
    }

    /// Each DVS deck's own setup panel: all its DVS settings, the
    /// device's inputs with their meters and the deck's signal.
    pub(crate) fn feed_dvs_views(&mut self) {
        let inputs = self.engine.as_ref().map_or(0, |e| e.info().inputs);
        for d in 0..DECKS {
            let dvs = self.deck_type(d) == crate::status::DeckType::Timecode;
            self.decks[d].dvs = dvs.then(|| {
                Box::new(crate::deck_view::DvsSetup {
                    deck: self.settings.timecode.panel(d),
                    routing: self.settings.input_routing.decks[d],
                    inputs,
                    peaks: self.mixer.input_peaks.clone(),
                    monitor: self.timecode.deck_monitor(d),
                    correction: self
                        .settings
                        .timecode
                        .calibrations
                        .get(self.settings.input_routing.decks[d]),
                })
            });
        }
    }

    /// A change made in a DVS deck's own panel: its timecode settings and
    /// its input pair (whether it is on stays the deck type's).
    pub(crate) fn apply_dvs_setup(
        &mut self,
        d: usize,
        (deck, routing): (super::DeckTimecode, Option<(u16, u16)>),
    ) {
        if d >= DECKS {
            return;
        }
        self.settings.timecode.take_panel(d, deck);
        self.settings.input_routing.decks[d] = routing;
    }

    /// A record named by the signal, kept for the deck while its record is
    /// detected (the next frame builds its decoder if it changed).
    fn take_detection(&mut self, d: usize, detection: Detection) {
        let deck = &mut self.settings.timecode.decks[d];
        if deck.record() != Record::Detect {
            return;
        }
        let name = detection.format.definition().name;
        if deck.detected != name || deck.detected_45 != detection.rpm_45 {
            log::info!(
                "deck {}: the record is {} at {} rpm",
                d + 1,
                detection.format.definition().description,
                if detection.rpm_45 { 45 } else { 33 }
            );
            name.clone_into(&mut deck.detected);
            deck.detected_45 = detection.rpm_45;
        }
    }

    /// Empties each timecode deck's tap into its scope and, while its
    /// record is detected and not both read and named, into the detector.
    fn feed_timecode_inputs(&mut self, state: &EngineState, rate: Option<u32>) {
        let Ok(engine) = &mut self.engine else {
            return;
        };
        for d in 0..DECKS {
            if self.timecode.decks[d].wanted.is_none() {
                continue;
            }
            let deck = &self.settings.timecode.decks[d];
            let locked = state.timecode[d].is_some_and(|s| s.signal == engine::Signal::Ok);
            let named = self.timecode.decks[d].named;
            let detect = deck.record() == Record::Detect && !(locked && named);
            let run = &mut self.timecode.decks[d];
            // What Auto measures: the input as it came, the record's tone
            // at the speed read.
            let tone = run
                .wanted
                .zip(state.timecode[d])
                .zip(rate)
                .map(|((key, s), rate)| {
                    let (format, rpm_45) = (s.format.unwrap_or(key.0.format), key.0.rpm_45);
                    cycles_per_frame(format, rpm_45, s.pitch, rate)
                });
            let applied = run.settings.map_or_else(Default::default, |s| s.correction);
            let (scope, measure) = (&mut run.scope, &mut run.measure);
            let mut frames = Vec::new();
            engine.controller().read_live_input(d, |s| {
                scope.feed(s);
                if let (Some(measure), Some(tone)) = (measure.as_mut(), tone) {
                    measure.feed(s, applied, tone);
                }
                if detect {
                    frames.extend_from_slice(s);
                }
            });
            if let (true, false, Some(sample_rate)) = (detect, frames.is_empty(), rate) {
                let phono = deck.phono;
                let routing = self.timecode.decks[d].wanted.map(|(key, _)| key.routing);
                self.timecode.send(Job::Detect {
                    deck: d,
                    sample_rate,
                    phono,
                    routing,
                    frames,
                });
            }
        }
    }

    /// A calibration asked for in deck `d`'s DVS panel.
    pub(crate) fn calibrate_dvs(&mut self, d: usize, action: super::calibration::Calibrate) {
        match action {
            super::calibration::Calibrate::Auto => self.start_auto(d),
            super::calibration::Calibrate::Set(correction) => self.set_calibration(d, correction),
        }
    }

    /// Auto on deck `d`: measures its input while the record plays (the
    /// next frames say whether it can).
    pub(crate) fn start_auto(&mut self, d: usize) {
        let rate = self.engine.as_ref().ok().map(|e| e.info().sample_rate);
        let Some(run) = self.timecode.decks.get_mut(d) else {
            return;
        };
        let input = run.wanted.map(|(key, _)| key.routing);
        if let (Some(input), Some(rate)) = (input, rate) {
            run.measure = Some(Measure::new(input, rate, true));
            run.auto = AutoView::Measuring(0.0);
        } else {
            run.measure = None;
            run.auto = AutoView::Refused(Refusal::NoSignal);
        }
    }

    /// A correction set by hand for deck `d`'s input (none: reset). Stops
    /// Auto there.
    pub(crate) fn set_calibration(
        &mut self,
        d: usize,
        correction: fades_engine::timecode::Correction,
    ) {
        let Some(input) = self.settings.input_routing.decks.get(d).copied().flatten() else {
            return;
        };
        if let Some(run) = self.timecode.decks.get_mut(d) {
            run.measure = None;
            run.auto = AutoView::Idle;
        }
        self.timecode.settle(input);
        self.settings.timecode.calibrations = self
            .settings
            .timecode
            .calibrations
            .set_by_hand(input, correction);
    }

    /// Starts measuring each input whose record plays steadily for the first
    /// time this session, unless it was set by hand.
    fn measure_new_inputs(&mut self, state: &EngineState, rate: Option<u32>) {
        let Some(rate) = rate else {
            return;
        };
        for d in 0..DECKS {
            let run = &self.timecode.decks[d];
            let Some(input) = run.wanted.map(|(key, _)| key.routing) else {
                continue;
            };
            let taken = self.timecode.settled.contains(&input)
                || self.settings.timecode.calibrations.by_hand(input)
                || self
                    .timecode
                    .decks
                    .iter()
                    .any(|run| run.measure.as_ref().is_some_and(|m| m.input == input));
            if !taken && plays_steadily(state.timecode[d].as_ref(), run.pitches.stability()) {
                let run = &mut self.timecode.decks[d];
                run.measure = Some(Measure::new(input, rate, false));
                run.auto = AutoView::Measuring(0.0);
            }
        }
    }

    /// Each measuring deck after its input was fed: stored once measured,
    /// stopped when the signal is not readable.
    fn step_auto(&mut self, state: &EngineState) {
        for d in 0..DECKS {
            let run = &mut self.timecode.decks[d];
            let Some(measure) = &run.measure else {
                continue;
            };
            let (input, asked) = (measure.input, measure.asked);
            let reading = state.timecode[d].filter(|_| run.wanted.is_some());
            // By itself, only while nobody touches the record or the
            // calibration: otherwise it waits for the next steady play.
            if !asked
                && (!plays_steadily(reading.as_ref(), run.pitches.stability())
                    || self.settings.timecode.calibrations.by_hand(input))
            {
                run.auto = AutoView::Idle;
                run.measure = None;
                continue;
            }
            match measure.step(reading.as_ref()) {
                Step::Measuring => run.auto = AutoView::Measuring(measure.progress()),
                Step::Refused(why) => {
                    run.auto = AutoView::Refused(why);
                    run.measure = None;
                    if why == Refusal::Uncorrectable {
                        self.timecode.settle(input);
                    }
                }
                Step::Done(correction) => {
                    run.auto = AutoView::Done;
                    run.measure = None;
                    log::info!(
                        "deck {}: input calibrated, balance {:+.1} dB, phase {:+.1}°",
                        d + 1,
                        correction.balance_db,
                        correction.phase_deg
                    );
                    self.timecode.settle(input);
                    self.settings.timecode.calibrations = self
                        .settings
                        .timecode
                        .calibrations
                        .measured(input, correction);
                }
            }
        }
    }

    /// The deck's timecode on or off. On makes it a DVS deck: Live Input
    /// goes off (a deck plays one input) and a sample deck turns a track
    /// deck. Nothing happens while the DVS feature is off.
    pub(crate) fn set_timecode(&mut self, d: usize, on: bool, state: &EngineState) {
        if d >= DECKS {
            return;
        }
        if on {
            // No DVS deck while the feature is off.
            if !self.settings.features.on(Feature::Timecode) {
                return;
            }
            if self.decks[d].live {
                self.set_live(d, false, state);
            }
            if self.deck_kind(d) != crate::sample_view::DeckKind::Track {
                self.set_deck_kind(d, crate::sample_view::DeckKind::Track);
            }
        }
        self.settings.timecode.decks[d].on = on;
    }

    /// The header's button and the mapping: the next mode, or the one a
    /// controller value picks.
    pub(crate) fn set_timecode_mode(&mut self, d: usize, value: Option<f32>) {
        if let Some(deck) = self.settings.timecode.decks.get_mut(d) {
            deck.mode = value.map_or_else(|| deck.mode.next(), Mode::of_value);
        }
    }
}
