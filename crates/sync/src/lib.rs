mod clock_cause;
mod link_follow;
pub mod midi_clock;
pub mod midi_clock_in;
mod record_lead;

pub use clock_cause::ClockCause;
use clock_cause::Realign;
use record_lead::RecordLead;

use fades_deck::{Deck, Grid, wrap_phase};

/// The player decks and the Track Editor's deck.
pub const MAX_DECKS: usize = 5;
pub const MIN_CLOCK_BPM: f64 = 40.0;
pub const MAX_CLOCK_BPM: f64 = 300.0;
pub const DEFAULT_CLOCK_BPM: f64 = 120.0;
const MAX_CORRECTION: f64 = 0.01;
const CORRECTION_TIME_S: f64 = 1.0;
const JUMP_THRESHOLD_BEATS: f64 = 0.25;
const PHASE_TOLERANCE_BEATS: f64 = 0.001;
/// Beats in a bar of the grid: beat one is every fourth beat from the
/// grid's anchor.
const BAR_BEATS: f64 = 4.0;

/// How far past the halfway point (√2 between two multiples) a synced
/// deck's tempo must go before its multiple changes: a drift of a few
/// percent never flips it.
const MULTIPLE_HOLD: f64 = 1.1;

const LEAD_BPM: std::ops::RangeInclusive<f64> = 40.0..=300.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Command {
    SetSync(usize, bool),
    SetAutoMaster(bool),
    SetMaster(Option<usize>),
    SetOnAirOnly(bool),
    /// With the auto master: a deck started while nothing plays runs at
    /// its track's own tempo and leads (the clock takes that tempo), and
    /// synced decks wait at their own tempo while nothing plays.
    SetOwnTempoStart(bool),
    SetSampleDecksLead(bool),
    TempoSync(usize),
    PhaseSync(usize),
    SetClockBpm(f64),
    /// A tempo set from outside (the Link session): the clock takes it and a
    /// master deck is retuned to it.
    SetSessionBpm(f64),
    Bend(usize, f64),
    /// The deck's next line-up keeps its beat in phase by the nearest beat
    /// only, not beat one on the master's beat one (a needle drop: the
    /// deck stays as close as it can to where the needle put it).
    AlignBeat(usize),
    ReleasePhase(usize),
    SetExternal(bool),
    SetLink(bool),
    /// The clock's tempo and beat as they stood (a recorded set's start),
    /// whoever leads.
    SetClock {
        bpm: f64,
        beat: f64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[allow(clippy::struct_excessive_bools)]
pub struct SyncState {
    pub auto: bool,
    pub master: Option<usize>,
    pub synced: [bool; MAX_DECKS],
    pub clock_bpm: f64,
    pub clock_beat: f64,
    pub phase: [f32; MAX_DECKS],
    pub phase_locked: [bool; MAX_DECKS],
    pub external: bool,
    pub external_playing: bool,
    pub link: bool,
    /// Link is on and a master deck plays: the deck sets the session's tempo
    /// and beat phase instead of following them.
    pub leading: bool,
    /// What moved the clock's beat on the last pass, besides counting on.
    pub moved: ClockCause,
}

#[derive(Debug, Clone)]
pub struct Sync {
    state: SyncState,
    was_playing: [bool; MAX_DECKS],
    needs_alignment: [bool; MAX_DECKS],
    /// A new track arrived on the deck this pass.
    loaded_new: [bool; MAX_DECKS],
    loaded: [(u64, bool); MAX_DECKS],
    /// Each deck's seek count last seen: a seek lines a synced deck up
    /// again, beat and bar.
    seeks: [u64; MAX_DECKS],
    /// Each deck's jump count last seen: a jump of the master deck takes
    /// the clock, and the decks following it, along.
    jumps: [u64; MAX_DECKS],
    master_beat: MasterBeat,
    rules: Rules,
    pending_tempo: [bool; MAX_DECKS],
    pending_phase: [bool; MAX_DECKS],
    bend: [f64; MAX_DECKS],
    clock_master: Option<usize>,
    follower: midi_clock_in::Follower,
    retempo_master: bool,
    /// The multiple each synced deck plays to the clock, chosen when it
    /// engages (`held_multiple`).
    multiple: [Option<f64>; MAX_DECKS],
    /// The deck's next line-up is by the nearest beat (`AlignBeat`).
    beat_only: [bool; MAX_DECKS],
    /// Where each deck last played against the clock, in beats (what the
    /// phase meter showed): a deck moved off the phase on purpose starts
    /// there again after a stop.
    own_phase: [f64; MAX_DECKS],
    /// A move from outside (Link, a set clock) since the last pass.
    outside_cause: Option<ClockCause>,
    /// The decks a timecode record drives.
    by_record: [bool; MAX_DECKS],
    /// The master deck's tempo, when a record drives it.
    record_lead: RecordLead,
}

/// What makes the clock take the master deck's beat again.
#[derive(Debug, Clone, Copy, Default)]
struct MasterBeat {
    /// The master jumped, or was let go, this pass.
    jumped: bool,
    /// The master is held or plays backwards: the clock runs on without it,
    /// and takes its beat again once it is back.
    away: bool,
    /// SYNC was pressed: a nudge may have moved the master off the clock.
    asked: bool,
}

/// The user's choices on who leads and how a start follows.
#[derive(Debug, Clone, Copy)]
struct Rules {
    on_air_only: bool,
    own_tempo_start: bool,
    sample_decks_lead: bool,
}

/// A deck that is not a track deck and may lead: a sample deck or an
/// Overbridge box. What it is says when it may become the master.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeadKind {
    /// A sample deck: like a track deck, while sample decks may lead (the
    /// setting). Its beats have no bars.
    Sample,
    /// An Overbridge box: made the master by hand, or with `auto` by the
    /// auto master when no other deck can lead. Its bars start on beat 0.
    Box { auto: bool },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lead {
    pub loaded: bool,
    pub playing: bool,
    pub bpm: f64,
    pub beat: f64,
    pub kind: LeadKind,
}

/// How the auto master may pick a candidate.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Pick {
    /// Like any track deck.
    #[default]
    Any,
    /// Only when no other deck can lead.
    Fallback,
    /// Never: it leads only once made the master by hand.
    ByHand,
}

#[derive(Debug, Clone, Copy, Default)]
struct Candidate {
    loaded: bool,
    playing: bool,
    bpm: Option<f64>,
    beat: Option<f64>,
    away: bool,
    jumps: u64,
    pick: Pick,
}

impl Candidate {
    fn of(deck: &Deck, lead: Option<&Lead>) -> Self {
        match lead {
            Some(l) => Self {
                loaded: l.loaded,
                playing: l.playing,
                bpm: Some(l.bpm).filter(|b| *b > 0.0),
                beat: Some(l.beat),
                away: false,
                jumps: 0,
                pick: match l.kind {
                    LeadKind::Sample => Pick::Any,
                    LeadKind::Box { auto: true } => Pick::Fallback,
                    LeadKind::Box { auto: false } => Pick::ByHand,
                },
            },
            None => Self {
                loaded: deck.state().loaded,
                playing: deck.is_playing(),
                bpm: deck.state().effective_bpm(),
                beat: deck.beat_position(),
                away: deck.state().reverse || deck.state().scratching,
                jumps: deck.state().jumps,
                pick: Pick::Any,
            },
        }
    }
}

impl Default for Sync {
    fn default() -> Self {
        Self {
            state: SyncState {
                auto: true,
                // Every deck starts with SYNC on; with no master it follows
                // nothing and keeps its own tempo.
                synced: [true; MAX_DECKS],
                clock_bpm: DEFAULT_CLOCK_BPM,
                ..SyncState::default()
            },
            was_playing: [false; MAX_DECKS],
            needs_alignment: [false; MAX_DECKS],
            seeks: [0; MAX_DECKS],
            jumps: [0; MAX_DECKS],
            master_beat: MasterBeat::default(),
            loaded_new: [false; MAX_DECKS],
            loaded: [(0, false); MAX_DECKS],
            rules: Rules {
                on_air_only: false,
                own_tempo_start: false,
                sample_decks_lead: true,
            },
            pending_tempo: [false; MAX_DECKS],
            pending_phase: [false; MAX_DECKS],
            bend: [1.0; MAX_DECKS],
            clock_master: None,
            follower: midi_clock_in::Follower::default(),
            retempo_master: false,
            multiple: [None; MAX_DECKS],
            beat_only: [false; MAX_DECKS],
            own_phase: [0.0; MAX_DECKS],
            outside_cause: None,
            by_record: [false; MAX_DECKS],
            record_lead: RecordLead::default(),
        }
    }
}

impl Sync {
    pub fn handle(&mut self, command: Command) {
        match command {
            Command::SetSync(deck, on) if deck < MAX_DECKS => {
                self.state.synced[deck] = on;
                self.state.phase_locked[deck] = on;
                self.needs_alignment[deck] = on;
                self.master_beat.asked |= on;
                self.multiple[deck] = None;
                self.own_phase[deck] = 0.0;
            }
            Command::Bend(deck, factor)
                if deck < MAX_DECKS && factor.is_finite() && factor > 0.0 =>
            {
                self.bend[deck] = factor;
                if (factor - 1.0).abs() > f64::EPSILON {
                    self.state.phase_locked[deck] = false;
                }
            }
            Command::AlignBeat(deck) if deck < MAX_DECKS => self.beat_only[deck] = true,
            Command::ReleasePhase(deck) if deck < MAX_DECKS => {
                self.state.phase_locked[deck] = false;
            }
            Command::SetAutoMaster(on) => self.state.auto = on,
            // The master deck leads whatever its SYNC; SYNC stays as it
            // was, so the deck follows again once another one leads.
            Command::SetMaster(master) => self.state.master = master.filter(|&i| i < MAX_DECKS),
            Command::SetOnAirOnly(on) => self.rules.on_air_only = on,
            Command::SetOwnTempoStart(on) => self.rules.own_tempo_start = on,
            Command::SetSampleDecksLead(on) => self.rules.sample_decks_lead = on,
            Command::TempoSync(deck) if deck < MAX_DECKS => self.pending_tempo[deck] = true,
            Command::PhaseSync(deck) if deck < MAX_DECKS => {
                self.pending_phase[deck] = true;
                self.master_beat.asked = true;
            }
            Command::SetClockBpm(bpm) if bpm.is_finite() && bpm > 0.0 && !self.state.external => {
                self.state.clock_bpm = bpm.clamp(MIN_CLOCK_BPM, MAX_CLOCK_BPM);
            }
            Command::SetSessionBpm(bpm) if bpm.is_finite() && bpm > 0.0 && !self.state.external => {
                self.state.clock_bpm = bpm.clamp(MIN_CLOCK_BPM, MAX_CLOCK_BPM);
                self.retempo_master = true;
            }
            Command::SetExternal(on) => {
                self.state.external = on;
                self.follower = midi_clock_in::Follower::default();
                if on {
                    self.state.master = None;
                }
            }
            Command::SetLink(on) => self.state.link = on,
            Command::SetClock { bpm, beat } if bpm.is_finite() && bpm > 0.0 && beat.is_finite() => {
                self.state.clock_bpm = bpm.clamp(MIN_CLOCK_BPM, MAX_CLOCK_BPM);
                self.state.clock_beat = beat;
                self.state.moved = ClockCause::Set;
                self.outside_cause = Some(ClockCause::Set);
            }
            _ => {}
        }
    }

    /// A synced deck jumped by `beats`. Whole beats keep it on the beat. A
    /// part of a beat moves its phase on purpose: like a nudge, the deck
    /// leaves the phase lock (its tempo stays synced) rather than being
    /// pulled back. The master deck keeps its lock: the clock follows its
    /// jumps.
    pub fn jumped(&mut self, deck: usize, beats: f64) {
        if deck < MAX_DECKS
            && self.state.synced[deck]
            && self.state.master != Some(deck)
            && !is_whole_beats(beats)
        {
            self.state.phase_locked[deck] = false;
        }
    }

    pub fn follow_external(&mut self, tempo: Option<f64>, beat: Option<f64>) {
        self.state.external_playing = beat.is_some();
        if !self.state.external {
            return;
        }
        if let (Some(tempo), Some(beat)) = (tempo, beat) {
            let phase = wrap_phase(self.state.clock_beat - beat);
            self.state.clock_bpm = self.follower.step(self.state.clock_bpm, tempo, phase);
        }
    }

    /// With Link on and no deck here leading, the clock follows the
    /// session's beat `phase` (`link_follow::link_step`).
    pub fn follow_link(&mut self, phase: f64) {
        if !self.state.link || self.state.leading {
            return;
        }
        if let Some(step) = link_follow::link_step(self.state.clock_beat, phase) {
            self.state.clock_beat += step;
            self.outside_cause = Some(ClockCause::Link);
        }
    }

    /// Whether a timecode record drives `deck`: as the master, its slowing
    /// down when the record is stopped is not the clock's.
    pub fn set_by_record(&mut self, deck: usize, on: bool) {
        if let Some(by_record) = self.by_record.get_mut(deck) {
            *by_record = on;
        }
    }

    pub fn state(&self) -> SyncState {
        self.state
    }

    pub fn bend(&self, i: usize) -> f64 {
        self.bend.get(i).copied().unwrap_or(1.0)
    }

    pub fn update(&mut self, decks: &mut [Deck], on_air: &[bool], frames: usize, rate: u32) {
        self.update_with(decks, &[], on_air, frames, rate);
    }

    pub fn update_with(
        &mut self,
        decks: &mut [Deck],
        leads: &[Option<Lead>],
        on_air: &[bool],
        frames: usize,
        rate: u32,
    ) {
        let n = decks.len().min(MAX_DECKS);
        self.retempo_master(decks, leads, n);
        let idle = self.start_at_own_tempo(decks, leads, n);
        let mut candidates = [Candidate::default(); MAX_DECKS];
        for (i, c) in candidates.iter_mut().enumerate().take(n) {
            *c = match leads.get(i).and_then(Option::as_ref) {
                Some(l) if l.kind == LeadKind::Sample && !self.rules.sample_decks_lead => {
                    Candidate::default()
                }
                lead => Candidate::of(&decks[i], lead),
            };
        }
        self.state.master = if self.state.external {
            None
        } else {
            self.check_master(&candidates[..n], on_air)
        };
        self.steady_record(&mut candidates[..n], decks, frames as f64 / f64::from(rate));
        let candidates = &candidates[..n];
        self.state.leading =
            self.state.link && self.state.master.is_some_and(|m| candidates[m].playing);
        // A master let go elsewhere has moved as by a jump.
        let away = self.state.master.is_some_and(|m| candidates[m].away);
        let returned = std::mem::replace(&mut self.master_beat.away, away) && !away;
        self.master_beat.jumped = returned
            || self
                .state
                .master
                .is_some_and(|m| candidates[m].jumps != self.jumps[m]);
        for (seen, c) in self.jumps.iter_mut().zip(candidates) {
            *seen = c.jumps;
        }
        if self.state.master != self.clock_master {
            // A new lead: each synced deck picks its multiple again.
            self.multiple = [None; MAX_DECKS];
        }
        let variable = self.state.master.is_some_and(|m| {
            leads.get(m).and_then(Option::as_ref).is_none()
                && decks[m].grid().is_some_and(|g| !Grid::is_constant(g))
        });
        self.advance_clock(candidates, (variable, returned), frames, rate);
        let reference = self.phase_reference(candidates);
        let bar = self.bar_reference(candidates, leads);
        for (i, deck) in decks[..n].iter_mut().enumerate() {
            let tempo_sync = std::mem::take(&mut self.pending_tempo[i]);
            let phase_sync = std::mem::take(&mut self.pending_phase[i]);
            self.notice_new_track(i, deck);
            if Some(i) != self.state.master {
                self.sync_once(i, deck, tempo_sync, phase_sync && reference);
            }
            let waits =
                idle && !deck.is_playing() && leads.get(i).and_then(Option::as_ref).is_none();
            if waits && self.loaded_new[i] {
                // Loaded while nothing plays: the track's own tempo.
                deck.set_tempo(1.0);
            }
            self.loaded_new[i] = false;
            if self.state.synced[i] && Some(i) != self.state.master && !waits {
                let goal = self.phase_goal(i).filter(|_| reference);
                self.follow(i, deck, goal, bar);
            }
            let phase = if reference && deck.is_playing() && Some(i) != self.state.master {
                self.phase_of(i, deck).unwrap_or(0.0)
            } else {
                0.0
            };
            self.state.phase[i] = phase as f32;
            // Kept while the deck is stopped, or has nothing to be against.
            if reference && deck.is_playing() {
                self.own_phase[i] = phase;
            }
            self.was_playing[i] = candidates[i].playing;
        }
    }

    /// A master deck driven by a record gives the clock its tempo without
    /// the slide of a record being stopped, and counts as away meanwhile.
    fn steady_record(&mut self, candidates: &mut [Candidate], decks: &[Deck], dt: f64) {
        let master = self.state.master.filter(|&m| self.by_record[m]);
        let Some(m) = master.filter(|&m| candidates[m].playing) else {
            self.record_lead = RecordLead::default();
            return;
        };
        if self.clock_master != Some(m) {
            self.record_lead = RecordLead::default();
        }
        let tempo = decks[m].state().tempo;
        let c = &mut candidates[m];
        self.record_lead = self.record_lead.step(tempo, c.away, dt);
        c.away |= self.record_lead.braking();
        if tempo > 0.0 {
            c.bpm = c
                .bpm
                .map(|bpm| bpm * self.record_lead.clock_tempo(tempo) / tempo);
        }
    }

    /// A new session tempo moves the master deck itself, so the clock it leads
    /// lands on that tempo too.
    fn retempo_master(&mut self, decks: &mut [Deck], leads: &[Option<Lead>], n: usize) {
        if !std::mem::take(&mut self.retempo_master) {
            return;
        }
        let deck = self
            .state
            .master
            .filter(|&m| m < n && leads.get(m).and_then(Option::as_ref).is_none());
        if let Some(m) = deck {
            self.sync_once(m, &mut decks[m], true, false);
        }
    }

    /// With the setting and the auto master, when nothing played on the
    /// previous pass: a track deck that starts goes back to its own tempo
    /// (it then leads, and the clock takes its tempo). Returns whether
    /// nothing plays now, when synced decks wait at their own tempo.
    fn start_at_own_tempo(&mut self, decks: &mut [Deck], leads: &[Option<Lead>], n: usize) -> bool {
        // With Link too: nothing plays here, so the deck leads and the
        // session takes its tempo.
        if !self.rules.own_tempo_start || !self.state.auto || self.state.external {
            return false;
        }
        let nothing_played = !self.was_playing[..n].iter().any(|&p| p);
        let mut playing = false;
        for (i, deck) in decks[..n].iter_mut().enumerate() {
            let track = leads.get(i).and_then(Option::as_ref).is_none();
            if deck.is_playing() {
                playing = true;
                if nothing_played && track {
                    deck.set_tempo(1.0);
                }
            }
        }
        !playing
    }

    fn notice_new_track(&mut self, i: usize, deck: &Deck) {
        let state = deck.state();
        if std::mem::replace(&mut self.seeks[i], state.seeks) != state.seeks {
            self.needs_alignment[i] |= self.state.synced[i];
        }
        let loaded = (state.generation, state.grid.is_some());
        let before = std::mem::replace(&mut self.loaded[i], loaded);
        if before == loaded {
            return;
        }
        if before.0 != loaded.0 {
            self.state.phase_locked[i] = self.state.synced[i];
            self.loaded_new[i] = true;
            self.own_phase[i] = 0.0;
        }
        self.needs_alignment[i] = self.state.synced[i];
        self.multiple[i] = None;
    }

    /// The phase synced deck `i` is brought to now: the clock's while it is
    /// locked to it; moved off it on purpose, the deck is only put back
    /// where it was (`own_phase`) as it starts, and else left alone.
    fn phase_goal(&self, i: usize) -> Option<f64> {
        if self.state.phase_locked[i] {
            Some(0.0)
        } else {
            (!self.was_playing[i]).then_some(self.own_phase[i])
        }
    }

    fn phase_reference(&self, candidates: &[Candidate]) -> bool {
        self.state.master.is_none_or(|m| candidates[m].playing)
    }

    /// The playing master deck's beat, whose grid places beat one of its
    /// bars (a box's bars start on beat 0). A sample deck or an outside
    /// clock leads beats only.
    fn bar_reference(&self, candidates: &[Candidate], leads: &[Option<Lead>]) -> Option<f64> {
        let m = self.state.master?;
        if leads
            .get(m)
            .and_then(Option::as_ref)
            .is_some_and(|l| l.kind == LeadKind::Sample)
        {
            return None;
        }
        candidates.get(m).filter(|c| c.playing)?.beat
    }

    /// Deck `i`'s beat against the clock's, −0.5 … 0.5, at the multiple it
    /// plays to the clock.
    fn phase_of(&self, i: usize, deck: &Deck) -> Option<f64> {
        let beat = deck.beat_position()?;
        let bpm = deck.local_bpm()?;
        let multiple = held_multiple(self.multiple[i], self.state.clock_bpm, bpm);
        Some(wrap_phase(beat - self.state.clock_beat * multiple))
    }

    fn can_lead(&self, i: usize, candidates: &[Candidate], on_air: &[bool]) -> bool {
        let c = &candidates[i];
        c.loaded
            && c.playing
            && (!self.rules.on_air_only || on_air.get(i).copied().unwrap_or(true))
            && c.bpm.is_some_and(|bpm| LEAD_BPM.contains(&bpm))
    }

    fn check_master(&self, candidates: &[Candidate], on_air: &[bool]) -> Option<usize> {
        if let Some(m) = self.state.master.filter(|&m| m < candidates.len()) {
            let c = &candidates[m];
            let running = c.loaded && c.playing;
            if (!self.state.auto && running) || self.can_lead(m, candidates, on_air) {
                return Some(m);
            }
        }
        if self.state.auto {
            // Starting at its own tempo, a deck that plays while none on
            // air does leads, faders down or not: else it would follow the
            // tempo the clock kept from before.
            let any_air = [true; MAX_DECKS];
            let heard_or_alone = || {
                self.rules
                    .own_tempo_start
                    .then(|| self.closest_deck(candidates, &any_air[..candidates.len()]))
                    .flatten()
            };
            self.closest_deck(candidates, on_air)
                .or_else(heard_or_alone)
                .or_else(|| {
                    self.state
                        .master
                        .filter(|&m| m < candidates.len())
                        .filter(|&m| candidates[m].loaded && !candidates[m].playing)
                })
        } else {
            None
        }
    }

    /// The deck the auto master picks: the closest of those that may lead,
    /// a fallback (a box) only when none of them can.
    fn closest_deck(&self, candidates: &[Candidate], on_air: &[bool]) -> Option<usize> {
        self.closest_of(candidates, on_air, Pick::Any)
            .or_else(|| self.closest_of(candidates, on_air, Pick::Fallback))
    }

    /// The candidate picked `pick` that is closest to the clock in tempo,
    /// then in phase.
    fn closest_of(&self, candidates: &[Candidate], on_air: &[bool], pick: Pick) -> Option<usize> {
        let clock_phase = self.state.clock_beat;
        let mut best = None;
        let (mut best_tempo, mut best_phase) = (*LEAD_BPM.end(), f64::MAX);
        for i in 0..candidates.len() {
            if candidates[i].pick != pick || !self.can_lead(i, candidates, on_air) {
                continue;
            }
            let Some(bpm) = candidates[i].bpm else {
                continue;
            };
            let tempo = (bpm - self.state.clock_bpm).abs();
            if tempo > best_tempo {
                continue;
            }
            if tempo < best_tempo {
                best_phase = f64::MAX;
            }
            best_tempo = tempo;
            let beat = candidates[i].beat.unwrap_or(0.0);
            let phase = wrap_phase(beat - clock_phase).abs();
            if phase <= best_phase {
                best_phase = phase;
                best = Some(i);
            }
        }
        best
    }

    /// The clock moves on a block: with a playing master deck, to its
    /// tempo and beat. A master whose tempo changes along its track
    /// (`variable`) gives the clock its beat every block, so the clock
    /// never drifts from it where the tempo steps inside a block; with
    /// one tempo the clock counts on.
    fn advance_clock(
        &mut self,
        candidates: &[Candidate],
        (variable, back): (bool, bool),
        frames: usize,
        rate: u32,
    ) {
        let lead = self.state.master.and_then(|i| {
            let c = &candidates[i];
            Some((c.bpm?, c.beat?, c.playing))
        });
        let away = self.state.master.is_some_and(|i| candidates[i].away);
        let lead = match lead {
            Some((bpm, _, true)) if away => {
                self.state.clock_bpm = bpm;
                None
            }
            lead => lead,
        };
        let master = self.state.master;
        let why = Realign {
            before: self.clock_master,
            changed: master.is_some_and(|m| self.clock_master != Some(m)),
            started: master.is_some_and(|m| !self.was_playing[m]),
            back,
            jumped: self.master_beat.jumped,
            asked: std::mem::take(&mut self.master_beat.asked),
            playing: lead.is_some_and(|(_, _, playing)| playing),
            variable,
        };
        let realign = why.asked || why.jumped || why.changed || why.started;
        self.clock_master = master;
        let seconds = frames as f64 / f64::from(rate);
        let outside = self.outside_cause.take().unwrap_or_default();
        self.state.moved = if let (Some((bpm, beat, playing)), Some(m)) = (lead, master) {
            self.state.clock_bpm = bpm;
            if realign || !playing || variable {
                self.state.clock_beat = beat;
                ClockCause::of_master(m, why)
            } else {
                self.state.clock_beat += seconds * bpm / 60.0;
                outside
            }
        } else {
            self.state.clock_beat += seconds * self.state.clock_bpm / 60.0;
            outside
        };
    }

    fn sync_once(&self, i: usize, deck: &mut Deck, tempo: bool, phase: bool) {
        let Some(bpm) = deck.local_bpm().filter(|_| deck.state().loaded) else {
            return;
        };
        if tempo && bpm >= MIN_CLOCK_BPM {
            deck.set_tempo(self.state.clock_bpm / bpm);
        }
        if phase && let Some(offset) = self.phase_of(i, deck) {
            deck.shift_beats(-offset);
        }
    }

    /// Deck `i` follows the clock: the clock's tempo times its multiple
    /// over its own tempo at the playhead, with a pull of up to 1 % onto
    /// `goal` beats from the clock's beat (`None`: the tempo only).
    fn follow(&mut self, i: usize, deck: &mut Deck, goal: Option<f64>, bar: Option<f64>) {
        let Some(bpm) = deck.local_bpm() else {
            return;
        };
        let Some(beat) = deck.beat_position() else {
            return;
        };
        let clock_bpm = self.state.clock_bpm;
        let just_started = !self.was_playing[i];
        let engaging = just_started || self.needs_alignment[i];
        // A start picks the multiple again; a seek only lines the deck up
        // again and keeps it (a new track or sync turned on have already
        // let it go).
        if just_started {
            self.multiple[i] = None;
        }
        let multiple = held_multiple(self.multiple[i], clock_bpm, bpm);
        self.multiple[i] = Some(multiple);
        let tempo = clock_bpm * multiple / bpm * self.bend[i];
        let away = deck.state().reverse || deck.state().scratching;
        let Some(goal) = goal.filter(|_| deck.is_playing() && !away) else {
            deck.set_tempo(tempo);
            return;
        };
        let error = wrap_phase(self.state.clock_beat * multiple + goal - beat);
        if engaging || self.master_beat.jumped || error.abs() > JUMP_THRESHOLD_BEATS {
            // On engaging, beat one of the follower's bar goes onto beat
            // one of the master's bar; at double tempo two of its bars go
            // to each of the master's. A needle drop (`AlignBeat`) takes the nearest beat only.
            let beat_only = std::mem::take(&mut self.beat_only[i]);
            let bars = bar
                .filter(|_| engaging && !beat_only)
                .map_or(0.0, |m| bar_shift(beat + error, m * multiple));
            let shift = error + bars;
            deck.set_tempo(tempo);
            if shift.abs() > PHASE_TOLERANCE_BEATS {
                deck.shift_beats(shift);
            }
            self.needs_alignment[i] = false;
            return;
        }
        let beats_per_s = bpm * tempo / 60.0;
        let correction = if error.abs() > PHASE_TOLERANCE_BEATS {
            (error / (CORRECTION_TIME_S * beats_per_s)).clamp(-MAX_CORRECTION, MAX_CORRECTION)
        } else {
            0.0
        };
        deck.set_tempo(tempo * (1.0 + correction));
    }
}

/// The whole beats (−2 … +2, the nearest) that put `beat` at the same
/// place in its bar as `master_beat`.
pub fn bar_shift(beat: f64, master_beat: f64) -> f64 {
    let half = BAR_BEATS / 2.0;
    ((master_beat - beat + half).rem_euclid(BAR_BEATS) - half).round()
}

/// Whether a move of `beats` is a whole number of beats.
pub fn is_whole_beats(beats: f64) -> bool {
    (beats - beats.round()).abs() < 1e-9
}

/// The multiple a synced deck keeps: `held` while the tempo it asks stays
/// within `MULTIPLE_HOLD` past the halfway point to the next one, else the
/// nearest (`grid_multiple`). A tempo that drifts a few percent around the
/// halfway point never flips it.
pub fn held_multiple(held: Option<f64>, clock_bpm: f64, grid_bpm: f64) -> f64 {
    let bound = (std::f64::consts::SQRT_2 * MULTIPLE_HOLD).ln();
    match held {
        Some(m) if (clock_bpm * m / grid_bpm).ln().abs() <= bound => m,
        _ => grid_multiple(clock_bpm, grid_bpm),
    }
}

pub fn grid_multiple(clock_bpm: f64, grid_bpm: f64) -> f64 {
    [0.5, 1.0, 2.0]
        .into_iter()
        .min_by(|a, b| {
            let da = (clock_bpm * a / grid_bpm).ln().abs();
            let db = (clock_bpm * b / grid_bpm).ln().abs();
            da.total_cmp(&db)
        })
        .unwrap_or(1.0)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod variable_tests;

#[cfg(test)]
mod box_lead_tests;

#[cfg(test)]
mod clock_cause_tests;

#[cfg(test)]
mod link_follow_tests;
