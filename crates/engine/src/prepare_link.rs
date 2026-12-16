//! The engine's preparer: keylock starts prepared off the audio thread
//! (`fades_deck::prepare`) for the player decks and the sample decks'
//! players (`Players`).
//!
//! Between blocks the audio thread hands the decks' requests to the
//! preparer and the sets the decks gave back, and offers the sets the
//! preparer started to their decks: rings and pointer swaps, nothing else.
//! One set goes round (one request at a time): a deck that asks while it is
//! out waits, and starts in place if it waits too long. The preparer runs
//! on a thread of its own (`off_thread`), or in line between blocks
//! (`inline`: offline renders and tests, deterministic). It measures how
//! long a set takes to come, from the start of the block that asked for it
//! (the thread's wake-up and the block's own render count), which sets how
//! many blocks ahead a jump lands (`lead`).

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use fades_deck::prepare::{Prepared, Preparer, Request};
use fades_deck::{Deck, KeylockEngine};
use fades_sampler::{SLOTS as SAMPLE_SLOTS, SampleDeck};

/// Every deck the preparer serves, by number: the player decks, then each
/// channel's sample deck's players (`SAMPLE_SLOTS` a channel).
pub(crate) struct Players<'a> {
    pub(crate) decks: &'a mut [Deck],
    pub(crate) samples: &'a mut [Option<Box<SampleDeck>>],
}

impl Players<'_> {
    fn count(&self) -> usize {
        self.decks.len() + self.samples.len() * SAMPLE_SLOTS
    }

    /// Deck `i`; `None` for a channel with no sample deck.
    fn get(&mut self, i: usize) -> Option<&mut Deck> {
        if i < self.decks.len() {
            return self.decks.get_mut(i);
        }
        let i = i - self.decks.len();
        self.samples
            .get_mut(i / SAMPLE_SLOTS)?
            .as_deref_mut()?
            .player_mut(i % SAMPLE_SLOTS)
    }

    fn wants_fine(&mut self) -> bool {
        (0..self.count()).any(|i| self.get(i).is_some_and(|d| d.wants_fine()))
    }
}

/// Messages to the preparer: a deck's start (with the start of the block
/// that asked for it), or a set given back. In one ring, so a set comes
/// back before the next start needs it.
enum ToPreparer {
    Prepare(usize, Request, Instant),
    Back(Box<Prepared>),
    /// Whether some deck plays on Fine: its Fine engines built ahead, or
    /// freed.
    KeepFine(bool),
}

const RING: usize = 16;
/// How long the preparer thread sleeps when nothing wakes it.
const IDLE: Duration = Duration::from_millis(100);
/// Blocks ahead a jump lands before the preparer has measured its work:
/// Light; Fine on a track; Fine on stems.
const LEAD_LIGHT: usize = 1;
const LEAD_FINE: usize = 2;
const LEAD_FINE_STEMS: usize = 3;
/// The margin on the preparer's measured time.
const MARGIN: f64 = 1.5;

/// The preparer's slowest recent start, in ns, for Light and Fine, a
/// track and stems: on its own thread, from the start of the block that
/// asked to the set handed back; in line, its work.
#[derive(Debug, Default)]
struct Times {
    worst: [AtomicU64; 4],
    /// Requests the preparer thread has finished with (answered or not).
    done: AtomicU64,
}

impl Times {
    fn slot(engine: KeylockEngine, layers: usize) -> usize {
        usize::from(engine == KeylockEngine::Fine) * 2 + usize::from(layers > 1)
    }

    /// Notes a start's time: the worst holds, fading by an eighth a start.
    fn note(&self, engine: KeylockEngine, layers: usize, took: Duration) {
        let slot = &self.worst[Self::slot(engine, layers)];
        let ns = u64::try_from(took.as_nanos()).unwrap_or(u64::MAX);
        let old = slot.load(Ordering::Relaxed);
        slot.store(ns.max(old - old / 8), Ordering::Relaxed);
    }

    fn get(&self, engine: KeylockEngine, layers: usize) -> u64 {
        self.worst[Self::slot(engine, layers)].load(Ordering::Relaxed)
    }
}

/// Blocks ahead a start of `layers` layers on `engine` lands, with blocks of
/// `period` ns and the preparer's worst recent time `worst` ns (0: not
/// measured yet).
fn lead(engine: KeylockEngine, layers: usize, worst: u64, period: u64) -> usize {
    if worst == 0 || period == 0 {
        return match engine {
            KeylockEngine::Light => LEAD_LIGHT,
            KeylockEngine::Fine if layers > 1 => LEAD_FINE_STEMS,
            KeylockEngine::Fine => LEAD_FINE,
        };
    }
    ((MARGIN * worst as f64 / period as f64).ceil() as usize).max(1)
}

/// A block of `frames` frames at `sample_rate`, in ns.
fn period(frames: usize, sample_rate: u32) -> u64 {
    frames as u64 * 1_000_000_000 / u64::from(sample_rate.max(1))
}

/// The preparer's measured times, read from any thread (the Performance
/// test reads them while the engine plays in the stream).
#[derive(Debug, Clone)]
pub struct PrepareTimes {
    times: Arc<Times>,
    sample_rate: u32,
    inline: bool,
}

impl PrepareTimes {
    /// The slowest recent start, in ns (0: none yet), for `engine` on a
    /// track or on stems: from the start of the block that asked for it
    /// to the set handed back (in line: the work alone).
    pub fn worst_ns(&self, engine: KeylockEngine, stems: bool) -> u64 {
        self.times.get(engine, layers(stems))
    }

    /// Blocks of `frames` frames such a start lands after it is asked for,
    /// now (K; 1 in line).
    pub fn lead(&self, engine: KeylockEngine, stems: bool, frames: usize) -> usize {
        if self.inline {
            return 1;
        }
        let layers = layers(stems);
        lead(
            engine,
            layers,
            self.times.get(engine, layers),
            period(frames, self.sample_rate),
        )
    }
}

fn layers(stems: bool) -> usize {
    if stems { fades_deck::STEMS + 1 } else { 1 }
}

enum Mode {
    Inline(Box<Preparer>),
    Thread {
        to: rtrb::Producer<ToPreparer>,
        from: rtrb::Consumer<(usize, Box<Prepared>)>,
        thread: std::thread::Thread,
    },
}

/// The audio thread's end of the preparer.
pub(crate) struct PrepareLink {
    mode: Mode,
    times: Arc<Times>,
    sample_rate: u32,
    /// A request is out, or its set is in a deck: the one spare set.
    out: bool,
    /// Fine engines kept by the preparer, as last told.
    fine: bool,
    /// The deck asked first next time, so every deck gets its turn.
    next: usize,
    /// Requests sent to the preparer thread.
    asked: u64,
}

impl std::fmt::Debug for PrepareLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PrepareLink")
            .field("inline", &matches!(self.mode, Mode::Inline(_)))
            .field("out", &self.out)
            .finish_non_exhaustive()
    }
}

impl PrepareLink {
    /// A preparer working between blocks, on the audio thread's own time
    /// (offline renders, tests). Allocates.
    pub(crate) fn inline(sample_rate: u32) -> Self {
        Self {
            mode: Mode::Inline(Box::new(Preparer::new(sample_rate))),
            times: Arc::default(),
            sample_rate,
            out: false,
            fine: false,
            next: 0,
            asked: 0,
        }
    }

    /// A preparer on a thread of its own. Allocates and spawns: never on
    /// the audio thread.
    pub(crate) fn off_thread(sample_rate: u32) -> std::io::Result<Self> {
        let (to, requests) = rtrb::RingBuffer::new(RING);
        let (answers, from) = rtrb::RingBuffer::new(RING);
        let times = Arc::<Times>::default();
        let shared = Arc::clone(&times);
        let handle = std::thread::Builder::new()
            .name("fades-prepare".to_owned())
            .spawn(move || serve(sample_rate, requests, answers, &shared))?;
        Ok(Self {
            mode: Mode::Thread {
                to,
                from,
                thread: handle.thread().clone(),
            },
            times,
            sample_rate,
            out: false,
            fine: false,
            next: 0,
            asked: 0,
        })
    }

    /// Whether the preparer has finished with every request sent (in line:
    /// always). For tests that wait for it rather than for a time.
    #[cfg(test)]
    pub(crate) fn caught_up(&self) -> bool {
        matches!(self.mode, Mode::Inline(_))
            || self.times.done.load(Ordering::Acquire) == self.asked
    }

    /// What the preparer measures, readable from any thread.
    pub(crate) fn times(&self) -> PrepareTimes {
        PrepareTimes {
            times: Arc::clone(&self.times),
            sample_rate: self.sample_rate,
            inline: matches!(self.mode, Mode::Inline(_)),
        }
    }

    fn period(&self, frames: usize) -> u64 {
        period(frames, self.sample_rate)
    }

    /// Start of a block: offers the sets the preparer started to their
    /// decks.
    pub(crate) fn take_answers(&mut self, players: &mut Players<'_>) {
        let Mode::Thread { from, .. } = &mut self.mode else {
            return;
        };
        let mut lost = None;
        while let Ok((slot, set)) = from.pop() {
            match players.get(slot) {
                Some(deck) => deck.offer(set),
                // Its sample deck went away meanwhile: straight back.
                None => lost = Some(set),
            }
        }
        if let Some(set) = lost {
            self.back(set);
        }
    }

    /// A set taken from a deck that goes away (a sample deck replaced or
    /// removed): back to the preparer, so it is spare again.
    pub(crate) fn back(&mut self, set: Box<Prepared>) {
        self.out = false;
        match &mut self.mode {
            Mode::Inline(preparer) => preparer.give_back(set),
            Mode::Thread { to, thread, .. } => {
                // The ring holds one set and one request at most.
                let _ = to.push(ToPreparer::Back(set));
                thread.unpark();
            }
        }
    }

    /// A sample deck that goes away: the sets its players hold go back.
    pub(crate) fn release(&mut self, deck: &mut SampleDeck) {
        deck.prepare_starts(false);
        for slot in 0..SAMPLE_SLOTS {
            while let Some(set) = deck.player_mut(slot).and_then(Deck::take_given_back) {
                self.back(set);
            }
        }
    }

    /// End of a block of `frames` frames that began at `block_start`: the
    /// sets the decks give back go to the preparer, then one deck's request
    /// if the set is spare.
    pub(crate) fn shuttle(&mut self, decks: &mut Players<'_>, frames: usize, block_start: Instant) {
        let period = self.period(frames);
        self.keep_fine(decks.wants_fine());
        loop {
            self.give_back(decks);
            if self.out {
                break;
            }
            let Some((slot, request)) = self.request(decks, period) else {
                break;
            };
            self.out = true;
            match &mut self.mode {
                Mode::Inline(preparer) => {
                    let started = Instant::now();
                    let (engine, layers) = (request.engine(), request.layers());
                    match preparer.prepare(request) {
                        Some(set) => {
                            self.times.note(engine, layers, started.elapsed());
                            match decks.get(slot) {
                                Some(deck) => deck.offer(set),
                                None => self.back(set),
                            }
                        }
                        None => self.out = false,
                    }
                }
                Mode::Thread { to, thread, .. } => {
                    match to.push(ToPreparer::Prepare(slot, request, block_start)) {
                        Ok(()) => self.asked += 1,
                        Err(rtrb::PushError::Full(message)) => {
                            // Cannot happen with one request out; the deck
                            // starts in place when its wait runs out.
                            self.out = false;
                            drop(message);
                        }
                    }
                    thread.unpark();
                    break;
                }
            }
        }
    }

    /// Tells the preparer whether to keep Fine engines, when that changes.
    fn keep_fine(&mut self, fine: bool) {
        if fine == self.fine {
            return;
        }
        match &mut self.mode {
            Mode::Inline(preparer) => preparer.keep_fine_set(fine),
            Mode::Thread { to, thread, .. } => {
                if to.push(ToPreparer::KeepFine(fine)).is_err() {
                    // Told again after the next block.
                    return;
                }
                thread.unpark();
            }
        }
        self.fine = fine;
    }

    fn give_back(&mut self, decks: &mut Players<'_>) {
        for i in 0..decks.count() {
            while let Some(set) = decks.get(i).and_then(Deck::take_given_back) {
                self.back(set);
            }
        }
    }

    /// The next deck's request, in turn.
    fn request(&mut self, decks: &mut Players<'_>, period: u64) -> Option<(usize, Request)> {
        let times = &self.times;
        let lead = |engine, layers| lead(engine, layers, times.get(engine, layers), period);
        let inline = matches!(self.mode, Mode::Inline(_));
        let count = decks.count();
        for i in 0..count {
            let slot = (self.next + i) % count;
            let Some(deck) = decks.get(slot) else {
                continue;
            };
            // In line the set is ready before the next block.
            let request = if inline {
                deck.take_request(|_, _| 1)
            } else {
                deck.take_request(lead)
            };
            if let Some(request) = request {
                self.next = (slot + 1) % count;
                return Some((slot, request));
            }
        }
        None
    }
}

/// The preparer thread: starts sets as asked, takes them back, until the
/// audio thread's end is gone.
fn serve(
    sample_rate: u32,
    mut requests: rtrb::Consumer<ToPreparer>,
    mut answers: rtrb::Producer<(usize, Box<Prepared>)>,
    times: &Times,
) {
    let mut preparer = Preparer::new(sample_rate);
    loop {
        while let Ok(message) = requests.pop() {
            match message {
                ToPreparer::Back(set) => preparer.give_back(set),
                ToPreparer::KeepFine(on) => preparer.keep_fine_set(on),
                ToPreparer::Prepare(slot, request, asked) => {
                    let (engine, layers) = (request.engine(), request.layers());
                    if let Some(set) = preparer.prepare(request) {
                        // The deck takes it at the start of a block: what
                        // counts is how long after its own block began.
                        times.note(engine, layers, asked.elapsed());
                        if let Err(rtrb::PushError::Full((_, set))) = answers.push((slot, set)) {
                            preparer.give_back(set);
                        }
                    }
                    times.done.fetch_add(1, Ordering::Release);
                }
            }
        }
        if requests.is_abandoned() {
            return;
        }
        std::thread::park_timeout(IDLE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Command, DeckCommand, Stems, SyncCommand, Track, channel_with_workers};
    use fades_deck::Grid;

    const RATE: u32 = 48_000;
    const FRAMES: usize = 256;

    fn tone(k: usize) -> Track {
        let samples = (0..RATE as usize * 8)
            .flat_map(|i| {
                let x = (i as f32 * 0.01 * (1 + k) as f32).sin() * 0.3;
                [x, -x]
            })
            .collect();
        Track::from_stereo(RATE, samples)
    }

    /// Renders `blocks` blocks, each once the preparer thread has finished
    /// with every request (`caught_up`): a set is never late, whatever the
    /// load, so the tests do not depend on the machine's timing. Returns the
    /// start work done on this (the audio) thread.
    fn play(renderer: &mut crate::Renderer, blocks: usize) -> u64 {
        let mut out = vec![0.0f32; 2 * FRAMES];
        fades_stretch::work::take();
        let mut starts = 0;
        for _ in 0..blocks {
            renderer.render(&mut out, 2, None);
            starts += fades_stretch::work::take().starts();
            wait_for_preparer(renderer);
        }
        starts
    }

    /// Waits until the preparer thread has finished with every request,
    /// at most `PATIENCE`.
    fn wait_for_preparer(renderer: &crate::Renderer) {
        let link = renderer.prepare.as_ref().expect("a preparer");
        let began = Instant::now();
        while !link.caught_up() {
            assert!(began.elapsed() < PATIENCE, "the preparer never caught up");
            std::thread::sleep(Duration::from_micros(200));
        }
    }

    const PATIENCE: Duration = Duration::from_secs(20);

    /// Plays until no deck waits for its set; returns the start work done
    /// on this (the audio) thread meanwhile.
    fn settle(renderer: &mut crate::Renderer) -> u64 {
        let began = Instant::now();
        let mut starts = 0;
        loop {
            starts += play(renderer, 1);
            if renderer
                .decks
                .iter()
                .all(|d| d.prepare_state() & fades_deck::handover::AWAITING == 0)
            {
                return starts;
            }
            assert!(began.elapsed() < PATIENCE, "a deck kept waiting");
        }
    }

    /// The starts this engine's decks made in place.
    fn fallbacks(renderer: &crate::Renderer) -> u64 {
        renderer.prepare_counts().1
    }

    #[test]
    fn decks_start_on_sets_prepared_off_the_audio_thread() {
        let (mut renderer, mut controller) = channel_with_workers(RATE, 0);
        renderer.prepare_off_thread().expect("a preparer thread");
        let stems = Stems(std::array::from_fn(tone));
        let mut commands = vec![
            Command::Deck(0, DeckCommand::LoadStems(Arc::new(stems))),
            Command::Deck(0, DeckCommand::SetTempo(1.04)),
            Command::Deck(0, DeckCommand::SetKeylock(true)),
        ];
        commands.extend(controller.keylock_command(0, KeylockEngine::Fine));
        for command in commands {
            controller.send(command).expect("room in the queue");
        }
        settle(&mut renderer);
        let taken = renderer.prepare_counts().0;
        let send = |c: &mut crate::Controller, command| c.send(command).expect("room");
        send(&mut controller, Command::Deck(0, DeckCommand::Play));
        assert_eq!(play(&mut renderer, 30), 0, "play");
        send(
            &mut controller,
            Command::Deck(0, DeckCommand::Seek { seconds: 4.0 }),
        );
        // The jump lands as many blocks ahead as the preparer's measured
        // time asks (more on a loaded machine): played until it has.
        assert_eq!(settle(&mut renderer), 0, "seek");
        assert_eq!(fallbacks(&renderer), 0, "nothing in place");
        assert!(renderer.prepare_counts().0 > taken, "the seek's set taken");
        assert!(
            renderer.prepare_worst_ns(KeylockEngine::Fine, true) > 0,
            "measured"
        );
    }

    #[test]
    fn sample_decks_start_their_players_on_prepared_sets() {
        let (mut renderer, mut controller) = channel_with_workers(RATE, 0);
        renderer.prepare_off_thread().expect("a preparer thread");
        let mut deck = SampleDeck::new(RATE);
        deck.handle(crate::SampleCommand::SetBaseBpm(126.0));
        deck.handle(crate::SampleCommand::LoadCell {
            slot: 0,
            cell: 0,
            audio: crate::CellAudio {
                track: Arc::new(tone(0)),
                params: crate::CellParams::default(),
            },
        });
        deck.handle(crate::SampleCommand::Play(true));
        let send = |c: &mut crate::Controller, command| c.send(command).expect("room");
        send(
            &mut controller,
            Command::SampleDeck(1, crate::SampleDeckCommand::Install(Box::new(deck))),
        );
        play(&mut renderer, 10);
        // A start in place would be start work on this (the audio) thread:
        // none, so every one came prepared.
        for quantize in [true, false] {
            let trigger = crate::SampleCommand::Trigger {
                slot: 0,
                cell: 0,
                pressed: true,
            };
            send(
                &mut controller,
                Command::SampleDeck(
                    1,
                    crate::SampleDeckCommand::Deck(crate::SampleCommand::SetQuantize {
                        on: quantize,
                        beats: 1.0,
                    }),
                ),
            );
            send(
                &mut controller,
                Command::SampleDeck(1, crate::SampleDeckCommand::Deck(trigger)),
            );
            assert_eq!(play(&mut renderer, 120), 0, "quantize {quantize}");
            let state = controller.state();
            let slot = &state.sample_deck[1].as_ref().expect("installed").slots[0];
            assert_eq!(
                slot.player,
                crate::PlayerState::Playing,
                "quantize {quantize}"
            );
            // Stopped again for the next trigger.
            send(
                &mut controller,
                Command::SampleDeck(1, crate::SampleDeckCommand::Deck(trigger_stop())),
            );
            play(&mut renderer, 10);
        }
        let (taken, in_place) = renderer.prepare_counts();
        assert_eq!(in_place, 0, "nothing in place");
        assert!(taken >= 2, "both starts prepared, {taken}");
        // A sample deck that goes away hands its sets back: decks still
        // start on prepared sets.
        send(
            &mut controller,
            Command::SampleDeck(1, crate::SampleDeckCommand::Remove),
        );
        send(
            &mut controller,
            Command::Deck(0, DeckCommand::Load(Arc::new(tone(1)))),
        );
        send(
            &mut controller,
            Command::Deck(0, DeckCommand::SetTempo(1.04)),
        );
        send(
            &mut controller,
            Command::Deck(0, DeckCommand::SetKeylock(true)),
        );
        settle(&mut renderer);
        send(&mut controller, Command::Deck(0, DeckCommand::Play));
        assert_eq!(play(&mut renderer, 30), 0, "a deck after");
        assert_eq!(fallbacks(&renderer), 0, "nothing in place");
    }

    /// A press on the playing cell of a latch slot stops it.
    fn trigger_stop() -> crate::SampleCommand {
        crate::SampleCommand::Trigger {
            slot: 0,
            cell: 0,
            pressed: true,
        }
    }

    #[test]
    fn a_jump_lands_as_many_blocks_ahead_as_the_preparer_needs() {
        let period = 5_333_333;
        assert_eq!(lead(KeylockEngine::Light, 1, 0, period), LEAD_LIGHT);
        assert_eq!(lead(KeylockEngine::Fine, 5, 0, period), LEAD_FINE_STEMS);
        assert_eq!(lead(KeylockEngine::Fine, 1, 500_000, period), 1);
        assert_eq!(lead(KeylockEngine::Fine, 5, 6_000_000, period), 2);
        assert_eq!(lead(KeylockEngine::Fine, 5, 15_000_000, period), 5);
    }

    #[test]
    fn the_worst_time_holds_and_fades() {
        let times = Times::default();
        times.note(KeylockEngine::Fine, 5, Duration::from_micros(800));
        times.note(KeylockEngine::Fine, 5, Duration::from_micros(100));
        assert_eq!(times.get(KeylockEngine::Fine, 5), 700_000);
        assert_eq!(times.get(KeylockEngine::Fine, 1), 0, "a track is apart");
    }

    #[test]
    fn the_time_counts_from_the_start_of_the_block_that_asked() {
        // A set is taken at the start of a block: the block that asked
        // rendered before the request went out, and the thread had to wake
        // up. A block begun 40 ms ago: the set took at least that long.
        let mut link = PrepareLink::off_thread(RATE).expect("a preparer thread");
        let mut deck = fades_deck::Deck::new(RATE);
        deck.prepare_starts(true);
        deck.handle(DeckCommand::Load(Arc::new(tone(0))));
        deck.handle(DeckCommand::SetKeylock(true));
        let mut out = [0.0f32; 2 * FRAMES];
        deck.process(&mut out);
        let ago = Duration::from_millis(40);
        let began = Instant::now().checked_sub(ago).expect("a clock that far");
        let mut decks = [deck];
        let mut players = Players {
            decks: &mut decks,
            samples: &mut [],
        };
        link.shuttle(&mut players, FRAMES, began);
        assert_eq!(link.asked, 1, "the stopped deck asked for its start");
        let waited = Instant::now();
        while !link.caught_up() {
            assert!(waited.elapsed() < PATIENCE, "the preparer never caught up");
            std::thread::sleep(Duration::from_micros(200));
        }
        let times = link.times();
        let worst = times.worst_ns(KeylockEngine::Light, false);
        assert!(worst >= 40_000_000, "measured {worst} ns");
        // 1.5 x 40 ms over blocks of 5.33 ms.
        assert!(times.lead(KeylockEngine::Light, false, FRAMES) >= 12);
    }

    /// Two keylocked decks on one beat, the second following the first.
    fn synced_pair(engine: KeylockEngine) -> (crate::Renderer, crate::Controller) {
        let (mut renderer, mut controller) = channel_with_workers(RATE, 0);
        renderer.prepare_off_thread().expect("a preparer thread");
        let mut commands = vec![
            Command::Sync(SyncCommand::SetMaster(Some(0))),
            Command::Sync(SyncCommand::SetSync(1, true)),
        ];
        for (d, bpm) in [(0, 128.0), (1, 126.0)] {
            let stems = Stems(std::array::from_fn(tone));
            commands.extend([
                Command::Deck(d, DeckCommand::LoadStems(Arc::new(stems))),
                Command::Deck(d, DeckCommand::SetGrid(Some(Grid::new(bpm, 0.0)))),
                Command::Deck(d, DeckCommand::SetKeylock(true)),
            ]);
            commands.extend(controller.keylock_command(d, engine));
            commands.push(Command::Deck(d, DeckCommand::Play));
        }
        for command in commands {
            controller.send(command).expect("room in the queue");
        }
        play(&mut renderer, 200);
        (renderer, controller)
    }

    #[test]
    fn a_drag_on_the_phase_meter_moves_a_keylocked_deck_by_all_its_steps() {
        for engine in [KeylockEngine::Light, KeylockEngine::Fine] {
            let (mut renderer, mut controller) = synced_pair(engine);
            let phase = |c: &mut crate::Controller| c.state().sync.phase[1];
            let before = phase(&mut controller);
            // A step each block, sooner than the one before it lands.
            for step in 1..=30 {
                for command in [
                    Command::Deck(
                        1,
                        DeckCommand::BeatJump {
                            beats: 0.01,
                            stay_in_loop: true,
                        },
                    ),
                    Command::Sync(SyncCommand::ReleasePhase(1)),
                ] {
                    controller.send(command).expect("room in the queue");
                }
                play(&mut renderer, 1);
                let moved = phase(&mut controller) - before;
                let want = 0.01 * step as f32;
                assert!(
                    (moved - want).abs() < 0.002,
                    "{engine:?}: {moved} of {want}"
                );
            }
            settle(&mut renderer);
            play(&mut renderer, 60);
            let moved = phase(&mut controller) - before;
            assert!(
                (moved - 0.3).abs() < 0.002,
                "{engine:?}: {moved} once landed"
            );
        }
    }
}
