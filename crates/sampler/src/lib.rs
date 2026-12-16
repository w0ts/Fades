use std::sync::Arc;

use fades_deck::{Command as DeckCommand, Deck, Grid, LoopRange, Track, wrap_phase};
use fades_dsp::Smoothed;
use fades_sync::grid_multiple;

mod sequencer;
pub use sequencer::{PatternMode, STEPS, Sequencer};

pub const SLOTS: usize = 4;
pub const CELLS: usize = 16;
pub const PAGES: usize = CELLS / 4;
const QUEUE: usize = 8;
pub const QUANTIZE_BEATS: [f64; 8] = [0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0];
const QUANTIZE_TOLERANCE_BEATS: f64 = 1.0 / 16.0;
const FOLLOW_TOLERANCE_S: f64 = 0.0005;
const GAIN_SMOOTH_S: f64 = 0.01;
pub const DEFAULT_BPM: f64 = 120.0;
pub const SIZE_STEPS: usize = 23;
const MIN_RANGE_FACTOR: f32 = 1.0 / 64.0;
const MAX_RANGE_FACTOR: f32 = 64.1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlayType {
    #[default]
    Loop,
    OneShot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TriggerType {
    Gate,
    #[default]
    Latch,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CellParams {
    pub play_type: PlayType,
    pub trigger_type: TriggerType,
    pub synced: bool,
    pub reverse: bool,
    pub speed: f64,
    pub pitch: f32,
    pub gain: f32,
    pub offset_beats: f64,
    pub start_beats: f64,
    pub end_beats: f64,
    pub bpm: f64,
}

impl Default for CellParams {
    fn default() -> Self {
        Self {
            play_type: PlayType::Loop,
            trigger_type: TriggerType::Latch,
            synced: true,
            reverse: false,
            speed: 1.0,
            pitch: 0.0,
            gain: 0.5,
            offset_beats: 0.0,
            start_beats: 0.0,
            end_beats: 0.0,
            bpm: DEFAULT_BPM,
        }
    }
}

impl CellParams {
    pub fn linear_gain(&self) -> f32 {
        (4.0 * self.gain.clamp(0.0, 1.0) - 2.0).exp2()
    }

    fn beat_s(&self) -> f64 {
        if self.bpm > 0.0 && self.bpm.is_finite() {
            60.0 / self.bpm
        } else {
            60.0 / DEFAULT_BPM
        }
    }

    pub fn range_s(&self, duration_s: f64) -> (f64, f64) {
        let start = (self.start_beats * self.beat_s()).max(0.0);
        let end = duration_s + self.end_beats * self.beat_s();
        (start, end.max(start))
    }

    fn length_beats(&self, duration_s: f64) -> f32 {
        (duration_s / self.beat_s()) as f32
    }

    pub fn set_size(&mut self, factor: f32, duration_s: f64) -> bool {
        let len = self.length_beats(duration_s);
        let span = factor * len;
        if !(span < MAX_RANGE_FACTOR * len && span > MIN_RANGE_FACTOR * len) {
            return false;
        }
        self.end_beats = f64::from(self.start_beats as f32 + span - len);
        true
    }

    pub fn alter_range(&mut self, end_marker: bool, grow: bool, duration_s: f64) -> bool {
        let len = self.length_beats(duration_s);
        let start = self.start_beats as f32;
        let end_abs = self.end_beats as f32 + len;
        let span = end_abs - start;
        let (new_start, new_end) = match (end_marker, grow) {
            (true, true) => (start, end_abs + span),
            (true, false) => (start, end_abs - span * 0.5),
            (false, true) => (start - span, end_abs),
            (false, false) => (start + span * 0.5, end_abs),
        };
        if new_end < new_start || new_start < 0.0 {
            return false;
        }
        let new_span = new_end - new_start;
        if !(new_span < MAX_RANGE_FACTOR * len && new_span > MIN_RANGE_FACTOR * len) {
            return false;
        }
        self.start_beats = f64::from(new_start);
        self.end_beats = f64::from(new_end - len);
        true
    }
}

pub fn size_factor(step: usize) -> f32 {
    2f32.powi(step.min(SIZE_STEPS - 1) as i32 - 11)
}

#[derive(Debug, Clone)]
pub struct CellAudio {
    pub track: Arc<Track>,
    pub params: CellParams,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum CellState {
    #[default]
    Empty,
    Loaded,
    Playing,
    Queued,
    Played,
    BeforeStart,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlayerState {
    #[default]
    Empty,
    Stopped,
    Playing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Behaviour {
    pub auto_play: bool,
    pub one_shot_ignores_quantize: bool,
    pub one_shot_ignores_punch: bool,
}

impl Default for Behaviour {
    fn default() -> Self {
        Self {
            auto_play: true,
            one_shot_ignores_quantize: true,
            one_shot_ignores_punch: true,
        }
    }
}

#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum Command {
    LoadCell {
        slot: usize,
        cell: usize,
        audio: CellAudio,
    },
    UnloadCell {
        slot: usize,
        cell: usize,
    },
    SetCellParams {
        slot: usize,
        cell: usize,
        params: CellParams,
    },
    SetActiveCell {
        slot: usize,
        cell: usize,
    },
    Trigger {
        slot: usize,
        cell: usize,
        pressed: bool,
    },
    Stop {
        slot: usize,
        cell: usize,
    },
    TriggerNext {
        slot: usize,
        next: bool,
    },
    Restart {
        slot: usize,
    },
    SetKeylock {
        slot: usize,
        on: bool,
    },
    SetPunch {
        slot: usize,
        on: bool,
    },
    Play(bool),
    SetBaseBpm(f64),
    SetTempo(f64),
    SetQuantize {
        on: bool,
        beats: f64,
    },
    PhaseSync,
    SetBehaviour(Behaviour),
    SetSelectedCell {
        slot: usize,
        cell: usize,
    },
    SequencerOn(bool),
    SequencerRecord(bool),
    SequencerTrigger {
        slot: usize,
    },
    DeletePattern {
        slot: usize,
    },
    SetPattern {
        slot: usize,
        length: usize,
        speed: f64,
        mode: PatternMode,
    },
    SetSwing(f64),
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SlotState {
    pub player: PlayerState,
    pub active: usize,
    pub position_s: f64,
    pub keylock: bool,
    pub punch: bool,
    pub cells: [CellState; CELLS],
    pub selected: usize,
    pub steps: u16,
    pub current_step: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[allow(clippy::struct_excessive_bools)]
pub struct SampleState {
    pub playing: bool,
    pub base_bpm: f64,
    pub bpm: f64,
    pub beat: f64,
    pub quantize_on: bool,
    pub quantize_beats: f64,
    pub synced: bool,
    pub sequencer_on: bool,
    pub recording: bool,
    pub slots: [SlotState; SLOTS],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Trigger,
    Stop,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Event {
    action: Action,
    cell: usize,
    beat: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Follow {
    origin_s: f64,
    /// An unquantized trigger: until the player is heard (its start may be
    /// prepared a few blocks), it keeps its place and the origin moves on,
    /// so it starts from the cell's start.
    rebase: bool,
}

struct Slot {
    player: Deck,
    cells: [Option<CellAudio>; CELLS],
    loaded: Option<usize>,
    active: usize,
    last_triggered: Option<usize>,
    held: u16,
    keylock: bool,
    punch: bool,
    queue: [Option<Event>; QUEUE],
    queued: usize,
    follow: Option<Follow>,
    /// The cell cued at a quantized press (`SampleDeck::cue`): loaded and
    /// standing where it will play from on the beat.
    cued: Option<usize>,
    gain: Smoothed,
    sequencer: Sequencer,
}

impl std::fmt::Debug for Slot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Slot")
            .field("loaded", &self.loaded)
            .field("active", &self.active)
            .finish_non_exhaustive()
    }
}

impl Slot {
    fn new(rate: u32) -> Self {
        Self {
            player: Deck::new(rate),
            cells: std::array::from_fn(|_| None),
            loaded: None,
            active: 0,
            last_triggered: None,
            held: 0,
            keylock: true,
            punch: false,
            queue: [None; QUEUE],
            queued: 0,
            follow: None,
            cued: None,
            gain: Smoothed::new(1.0, GAIN_SMOOTH_S, f64::from(rate)),
            sequencer: Sequencer::default(),
        }
    }

    fn push(&mut self, event: Event) {
        if self.queued < QUEUE {
            self.queue[self.queued] = Some(event);
            self.queued += 1;
        }
    }

    fn pop(&mut self) {
        if self.queued > 0 {
            self.queue.copy_within(1..self.queued, 0);
            self.queued -= 1;
            self.queue[self.queued] = None;
        }
    }

    fn is_queued(&self, cell: usize) -> bool {
        self.queue[..self.queued]
            .iter()
            .flatten()
            .any(|e| e.action == Action::Trigger && e.cell == cell)
    }

    fn player_state(&self) -> PlayerState {
        match self.loaded {
            None => PlayerState::Empty,
            Some(_) if self.player.is_playing() => PlayerState::Playing,
            Some(_) => PlayerState::Stopped,
        }
    }

    fn cell_state(&self, cell: usize) -> CellState {
        let Some(audio) = self.cells.get(cell).and_then(Option::as_ref) else {
            return CellState::Empty;
        };
        if self.loaded == Some(cell) && self.player.is_playing() {
            if audio.params.play_type == PlayType::OneShot {
                let (start, end) = audio.params.range_s(audio.track.duration_s());
                let pos = self.player.state().position_s;
                if pos < start {
                    return CellState::BeforeStart;
                }
                if pos > end {
                    return CellState::Played;
                }
            }
            return CellState::Playing;
        }
        if self.is_queued(cell) {
            return CellState::Queued;
        }
        CellState::Loaded
    }

    fn load(&mut self, cell: usize) -> Option<fades_deck::Material> {
        let audio = self.cells.get(cell).and_then(Option::as_ref)?.clone();
        let old = self
            .player
            .handle(DeckCommand::Load(Arc::clone(&audio.track)));
        self.loaded = Some(cell);
        self.active = cell;
        self.follow = None;
        self.cued = None;
        self.apply_params(&audio);
        old
    }

    fn unload(&mut self) -> Option<fades_deck::Material> {
        self.loaded = None;
        self.follow = None;
        self.cued = None;
        self.player.handle(DeckCommand::Unload)
    }

    fn apply_params(&mut self, audio: &CellAudio) {
        let p = &audio.params;
        let (start_s, end_s) = p.range_s(audio.track.duration_s());
        self.player
            .handle(DeckCommand::SetGrid(Some(Grid::new(p.bpm, 0.0))));
        self.player.handle(DeckCommand::SetKeylock(self.keylock));
        self.player.handle(DeckCommand::SetKeyAdjust(p.pitch));
        self.player.handle(DeckCommand::SetLoop(Some(LoopRange {
            start_s,
            end_s,
            active: p.play_type == PlayType::Loop,
        })));
        self.gain.set(p.linear_gain());
    }

    fn loaded_audio(&self) -> Option<&CellAudio> {
        self.cells.get(self.loaded?)?.as_ref()
    }

    /// Where the loaded cell plays `elapsed_s` seconds (of the deck's
    /// time) after it was triggered, at `rate`.
    fn place(&self, elapsed_s: f64, rate: f64) -> Option<f64> {
        let audio = self.loaded_audio()?;
        Some(place(
            &audio.params,
            audio.track.duration_s(),
            elapsed_s,
            rate,
        ))
    }

    fn rate(&self, deck_bpm: f64) -> f64 {
        let Some(audio) = self.loaded_audio() else {
            return 1.0;
        };
        let p = &audio.params;
        let factor = if p.synced && p.bpm > 0.0 && deck_bpm > 0.0 {
            deck_bpm / p.bpm
        } else {
            1.0
        };
        p.speed.abs() * factor
    }
}

#[derive(Debug)]
#[allow(clippy::struct_excessive_bools)]
pub struct SampleDeck {
    rate: u32,
    slots: [Slot; SLOTS],
    playing: bool,
    base_bpm: f64,
    bpm_set: bool,
    tempo: f64,
    bend: f64,
    beat: f64,
    time_s: f64,
    quantize_on: bool,
    quantize_beats: f64,
    synced: bool,
    align: bool,
    was_playing: bool,
    behaviour: Behaviour,
    recording: bool,
    random: u32,
    /// The players' keylock starts are prepared off the audio thread
    /// (`prepare_starts`), and the frames of the last `process` call.
    prepared: bool,
    frames: usize,
}

impl SampleDeck {
    /// Starts the random pattern's picks again from `seed` (never zero).
    pub fn reseed(&mut self, seed: u32) {
        let state = seed.wrapping_mul(0x9e37_79b9) ^ 0x9e37_79b9;
        self.random = if state == 0 { 0x9e37_79b9 } else { state };
    }

    pub fn new(rate: u32) -> Self {
        Self {
            rate,
            slots: std::array::from_fn(|_| Slot::new(rate)),
            playing: false,
            base_bpm: DEFAULT_BPM,
            bpm_set: false,
            tempo: 1.0,
            bend: 1.0,
            beat: 0.0,
            time_s: 0.0,
            quantize_on: true,
            quantize_beats: 1.0,
            synced: false,
            align: false,
            was_playing: false,
            behaviour: Behaviour::default(),
            recording: false,
            random: 0x9e37_79b9,
            prepared: false,
            frames: 0,
        }
    }

    /// Lets a preparer serve the players' keylock starts
    /// (`fades_deck::prepare`): the engine hands their requests and sets
    /// round (`player_mut`). A quantized trigger of a slot standing still
    /// then cues its cell at the press, so its start is prepared before the
    /// beat; other triggers start a few blocks after the event.
    pub fn prepare_starts(&mut self, on: bool) {
        self.prepared = on;
        for s in &mut self.slots {
            s.player.prepare_starts(on);
            if !on {
                s.cued = None;
            }
        }
    }

    /// A slot played a sample that is not a number: every player's keylock
    /// starts afresh where it plays (`Deck::restart_sound`).
    #[cold]
    pub fn restart_sound(&mut self) {
        for slot in &mut self.slots {
            slot.player.restart_sound();
        }
    }

    /// Slot `slot`'s player, for the preparer's rounds.
    pub fn player_mut(&mut self, slot: usize) -> Option<&mut Deck> {
        self.slots.get_mut(slot).map(|s| &mut s.player)
    }

    /// Slot `slot`'s player, to read.
    pub fn player(&self, slot: usize) -> Option<&Deck> {
        self.slots.get(slot).map(|s| &s.player)
    }

    pub fn effective_bpm(&self) -> f64 {
        self.base_bpm * self.tempo * self.bend
    }

    pub fn beat_position(&self) -> f64 {
        self.beat
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn has_audio(&self) -> bool {
        self.slots
            .iter()
            .any(|s| s.cells.iter().any(Option::is_some))
    }

    /// The tempo master: its own tempo, bent. When it follows the clock
    /// again it lines up with it, as when sync comes on.
    pub fn lead(&mut self, bend: f64) {
        self.bend = bend;
        self.synced = false;
    }

    #[allow(clippy::too_many_lines)]
    pub fn handle(&mut self, command: Command) -> Option<fades_deck::Material> {
        match command {
            Command::LoadCell { slot, cell, audio } => {
                let s = self.slots.get_mut(slot)?;
                let old_cell = s.cells.get_mut(cell)?.replace(audio.clone());
                if !self.bpm_set
                    && audio.params.bpm > 0.0
                    && audio.params.play_type == PlayType::Loop
                {
                    self.base_bpm = audio.params.bpm;
                    self.bpm_set = true;
                }
                if s.loaded == Some(cell)
                    && let Some(old) = s.load(cell)
                {
                    return Some(old);
                }
                return old_cell.map(|a| fades_deck::Material::Track(a.track));
            }
            Command::UnloadCell { slot, cell } => {
                let s = self.slots.get_mut(slot)?;
                let old = s.cells.get_mut(cell)?.take();
                if s.loaded == Some(cell) {
                    s.unload();
                }
                return old.map(|a| fades_deck::Material::Track(a.track));
            }
            Command::SetCellParams { slot, cell, params } => {
                let s = self.slots.get_mut(slot)?;
                let audio = s.cells.get_mut(cell)?.as_mut()?;
                audio.params = params;
                if s.loaded == Some(cell) {
                    let audio = audio.clone();
                    s.apply_params(&audio);
                }
            }
            Command::SetActiveCell { slot, cell } => {
                let s = self.slots.get_mut(slot)?;
                if cell >= CELLS {
                    return None;
                }
                if s.cells[cell].is_some() {
                    s.player.handle(DeckCommand::Pause);
                    return s.load(cell);
                }
                s.active = cell;
            }
            Command::Trigger {
                slot,
                cell,
                pressed,
            } => self.trigger(slot, cell, pressed),
            Command::Stop { slot, cell } => {
                let beat = self.event_beat(slot, self.is_one_shot(slot, cell));
                let s = self.slots.get_mut(slot)?;
                if s.active == cell && s.loaded == Some(cell) {
                    s.push(Event {
                        action: Action::Stop,
                        cell,
                        beat,
                    });
                }
            }
            Command::TriggerNext { slot, next } => {
                let s = self.slots.get(slot)?;
                let cell = if next {
                    (s.active + 1) % CELLS
                } else {
                    s.active
                };
                self.trigger(slot, cell, next);
            }
            Command::Restart { slot } => {
                let s = self.slots.get_mut(slot)?;
                if let Some(audio) = s.loaded_audio() {
                    let (start, end) = audio.params.range_s(audio.track.duration_s());
                    let target = if audio.params.reverse { end } else { start };
                    s.player.handle(DeckCommand::Seek { seconds: target });
                    s.follow = Some(Follow {
                        origin_s: self.time_s,
                        rebase: true,
                    });
                }
            }
            Command::SetKeylock { slot, on } => {
                let s = self.slots.get_mut(slot)?;
                s.keylock = on;
                s.player.handle(DeckCommand::SetKeylock(on));
            }
            Command::SetPunch { slot, on } => self.slots.get_mut(slot)?.punch = on,
            Command::Play(on) => self.playing = on,
            Command::SetBaseBpm(bpm) => {
                if bpm > 0.0 && bpm.is_finite() {
                    self.base_bpm = bpm;
                    self.bpm_set = true;
                }
            }
            Command::SetTempo(tempo) => {
                if tempo > 0.0 && tempo.is_finite() {
                    self.tempo = tempo;
                }
            }
            Command::SetQuantize { on, beats } => {
                self.quantize_on = on;
                if beats > 0.0 && beats.is_finite() {
                    self.quantize_beats = beats;
                }
            }
            Command::PhaseSync => self.align = true,
            Command::SetBehaviour(b) => self.behaviour = b,
            Command::SetSelectedCell { slot, cell } => {
                if cell < CELLS {
                    self.slots.get_mut(slot)?.sequencer.selected = cell;
                }
            }
            Command::SequencerOn(on) => {
                for s in &mut self.slots {
                    s.sequencer.on = on;
                }
            }
            Command::SequencerRecord(on) => self.recording = on,
            Command::SequencerTrigger { slot } => {
                let s = self.slots.get_mut(slot)?;
                if !s.sequencer.on {
                    return None;
                }
                let cell = s.sequencer.selected;
                if self.recording {
                    s.sequencer.record();
                }
                self.trigger(slot, cell, true);
            }
            Command::DeletePattern { slot } => self.slots.get_mut(slot)?.sequencer.delete_pattern(),
            Command::SetPattern {
                slot,
                length,
                speed,
                mode,
            } => {
                let q = &mut self.slots.get_mut(slot)?.sequencer;
                q.length = length.clamp(1, STEPS);
                if speed > 0.0 && speed.is_finite() {
                    q.speed = speed;
                }
                q.mode = mode;
            }
            Command::SetSwing(swing) => {
                for s in &mut self.slots {
                    s.sequencer.swing = swing.clamp(0.0, 1.0);
                }
            }
        }
        None
    }

    fn sequence(&mut self, slot: usize) {
        let beat = self.beat;
        let random = &mut self.random;
        let next = || {
            *random ^= *random << 13;
            *random ^= *random >> 17;
            *random ^= *random << 5;
            *random
        };
        if let Some(cell) = self.slots[slot].sequencer.tick(beat, next) {
            self.trigger(slot, cell, true);
            self.trigger(slot, cell, false);
        }
    }

    fn trigger(&mut self, slot: usize, cell: usize, pressed: bool) {
        let playing = self.playing;
        let beat = self.event_beat(slot, self.is_one_shot(slot, cell));
        let auto_play = self.behaviour.auto_play;
        let Some(s) = self.slots.get_mut(slot) else {
            return;
        };
        if cell >= CELLS {
            return;
        }
        if s.cells[cell].is_none() {
            if pressed && playing {
                s.push(Event {
                    action: Action::Trigger,
                    cell,
                    beat,
                });
            } else if pressed {
                s.active = cell;
            }
            return;
        }
        let bit = 1u16 << cell;
        if pressed {
            s.held |= bit;
            s.push(Event {
                action: Action::Trigger,
                cell,
                beat,
            });
            s.last_triggered = Some(cell);
            let alone = s.queued == 1;
            if auto_play {
                self.playing = true;
            }
            if let (Some(target), true) = (beat, alone) {
                self.cue(slot, cell, target);
            }
        } else {
            s.held &= !bit;
            let gate = s.cells[cell]
                .as_ref()
                .is_some_and(|a| a.params.trigger_type == TriggerType::Gate);
            if gate && s.last_triggered == Some(cell) {
                s.push(Event {
                    action: Action::Stop,
                    cell,
                    beat,
                });
            }
        }
    }

    /// A quantized trigger of a slot standing still, with a preparer: its
    /// cell is loaded now and stands where it will play from on the beat
    /// `target` (the place the beat's block will be past it), so its keylock
    /// start is prepared before the beat and it plays at once then.
    fn cue(&mut self, slot: usize, cell: usize, target: f64) {
        let (beat, bpm, frames) = (self.beat, self.effective_bpm(), self.frames);
        let rate = f64::from(self.rate);
        let Some(s) = self.slots.get_mut(slot) else {
            return;
        };
        let reverse = s.cells[cell].as_ref().is_none_or(|a| a.params.reverse);
        if !self.prepared || !s.keylock || reverse || frames == 0 || s.player.is_playing() {
            return;
        }
        let late_s = beat_overshoot_s(beat, target, bpm, frames as f64 / rate);
        if s.loaded != Some(cell) {
            drop(s.load(cell));
        }
        let speed = s.rate(bpm);
        let Some(place) = s.place(late_s, speed) else {
            return;
        };
        s.player.set_tempo(speed);
        s.player.handle(DeckCommand::Seek { seconds: place });
        s.cued = Some(cell);
    }

    fn event_beat(&self, slot: usize, one_shot: bool) -> Option<f64> {
        let sequencing = self.slots.get(slot).is_some_and(|s| s.sequencer.on);
        if !self.quantize_on || sequencing || (one_shot && self.behaviour.one_shot_ignores_quantize)
        {
            return None;
        }
        Some(quantize(self.beat, self.quantize_beats))
    }

    fn is_one_shot(&self, slot: usize, cell: usize) -> bool {
        self.slots
            .get(slot)
            .and_then(|s| s.cells.get(cell))
            .and_then(Option::as_ref)
            .is_some_and(|a| a.params.play_type == PlayType::OneShot)
    }

    pub fn follow_clock(&mut self, synced: bool, clock_bpm: f64, clock_beat: f64, bend: f64) {
        self.bend = bend;
        if synced && !self.synced {
            self.align = true;
        }
        self.synced = synced;
        if !self.synced || self.base_bpm <= 0.0 {
            return;
        }
        let multiple = grid_multiple(clock_bpm, self.base_bpm);
        self.tempo = clock_bpm * multiple / self.base_bpm;
        if !self.playing {
            return;
        }
        if self.align || !self.was_playing {
            let error = wrap_phase(clock_beat * multiple - self.beat);
            self.beat += error;
            self.align = false;
        }
    }

    pub fn process(&mut self, outs: &mut [&mut [f32]; SLOTS]) {
        let frames = outs[0].len() / 2;
        self.frames = frames;
        let seconds = frames as f64 / f64::from(self.rate);
        let bpm = self.effective_bpm();
        for slot in 0..SLOTS {
            self.sequence(slot);
            self.run_events(slot);
            self.follow_transport(slot, bpm);
            let playing = self.playing;
            let s = &mut self.slots[slot];
            let out = &mut outs[slot][..2 * frames];
            if !playing {
                out.fill(0.0);
                continue;
            }
            s.player.set_tempo(s.rate(bpm));
            s.player.process(out);
            let (stereo, _) = out.as_chunks_mut::<2>();
            for frame in stereo {
                let g = s.gain.tick();
                frame[0] *= g;
                frame[1] *= g;
            }
        }
        if self.playing {
            self.beat += seconds * bpm / 60.0;
            self.time_s += seconds;
        }
        self.was_playing = self.playing;
    }

    fn run_events(&mut self, slot: usize) {
        let (beat, time_s, bpm, playing) =
            (self.beat, self.time_s, self.effective_bpm(), self.playing);
        let behaviour = self.behaviour;
        let s = &mut self.slots[slot];
        while let Some(event) = s.queue[0] {
            let one_shot = s.cells[event.cell]
                .as_ref()
                .is_some_and(|a| a.params.play_type == PlayType::OneShot);
            let origin_s = match event.beat {
                Some(target) if !(one_shot && behaviour.one_shot_ignores_quantize) => {
                    if target > beat {
                        return;
                    }
                    time_s - (beat - target) * 60.0 / bpm.max(1.0)
                }
                _ => time_s,
            };
            s.pop();
            match event.action {
                Action::Stop => {
                    if s.loaded == Some(event.cell) {
                        s.player.handle(DeckCommand::Pause);
                        s.follow = None;
                    }
                }
                Action::Trigger => {
                    if s.cells[event.cell].is_none() {
                        s.unload();
                        s.active = event.cell;
                        continue;
                    }
                    if s.loaded != Some(event.cell) {
                        drop(s.load(event.cell));
                    }
                    let Some(audio) = s.loaded_audio() else {
                        continue;
                    };
                    let p = audio.params;
                    let punch = s.punch
                        && s.player.is_playing()
                        && !(one_shot && behaviour.one_shot_ignores_punch);
                    let cued = s.cued.take() == Some(event.cell);
                    if !punch {
                        // Where it plays now: the beat may be a little past.
                        let place = s.place(time_s - origin_s, s.rate(bpm)).unwrap_or(0.0);
                        let at = s.player.state().position_s;
                        let standing = cued && !s.player.is_playing();
                        if !standing || (at - place).abs() > FOLLOW_TOLERANCE_S {
                            s.player.handle(DeckCommand::Seek { seconds: place });
                        }
                        s.follow = Some(Follow {
                            origin_s,
                            rebase: event.beat.is_none(),
                        });
                    }
                    s.player.handle(DeckCommand::Play);
                    if p.reverse {
                        s.player.handle(DeckCommand::Reverse(true));
                    }
                    let _ = playing;
                }
            }
        }
    }

    fn follow_transport(&mut self, slot: usize, bpm: f64) {
        if !self.playing {
            return;
        }
        let time_s = self.time_s;
        let s = &mut self.slots[slot];
        let Some(follow) = s.follow else {
            return;
        };
        if !s.player.is_playing() {
            return;
        }
        if follow.rebase {
            if s.player.about_to_play() {
                // Its start is on its way: it starts from where it stands.
                s.follow = Some(Follow {
                    origin_s: time_s,
                    rebase: true,
                });
                return;
            }
            s.follow = Some(Follow {
                rebase: false,
                ..follow
            });
        }
        let Some(expected) = s.place(time_s - follow.origin_s, s.rate(bpm)) else {
            return;
        };
        let actual = s.player.state().position_s;
        if (actual - expected).abs() > FOLLOW_TOLERANCE_S {
            s.player.handle(DeckCommand::Seek { seconds: expected });
        }
    }

    pub fn state(&self) -> SampleState {
        SampleState {
            playing: self.playing,
            base_bpm: self.base_bpm,
            bpm: self.effective_bpm(),
            beat: self.beat,
            quantize_on: self.quantize_on,
            quantize_beats: self.quantize_beats,
            synced: self.synced,
            sequencer_on: self.slots[0].sequencer.on,
            recording: self.recording,
            slots: std::array::from_fn(|i| {
                let s = &self.slots[i];
                SlotState {
                    player: s.player_state(),
                    active: s.active,
                    position_s: s.player.state().position_s,
                    keylock: s.keylock,
                    punch: s.punch,
                    cells: std::array::from_fn(|c| s.cell_state(c)),
                    selected: s.sequencer.selected,
                    steps: s.sequencer.steps,
                    current_step: s.sequencer.current,
                }
            }),
        }
    }
}

/// Where a cell with `params` (`duration` seconds long) plays `elapsed_s`
/// seconds after its trigger at `rate`: from its start (its end, reversed)
/// and its offset, round its range for a loop.
fn place(params: &CellParams, duration: f64, elapsed_s: f64, rate: f64) -> f64 {
    let (start, end) = params.range_s(duration);
    let elapsed = elapsed_s * rate + params.offset_beats * params.beat_s();
    let at = if params.reverse {
        end - elapsed
    } else {
        start + elapsed
    };
    if params.play_type == PlayType::Loop && end > start {
        start + (at - start).rem_euclid(end - start)
    } else {
        at
    }
}

/// How far past the beat `target` the block that plays it starts (seconds),
/// with the deck at `beat` now, at `bpm`, in blocks of `block_s` seconds:
/// the trigger fires in the first block that starts at or past the beat.
fn beat_overshoot_s(beat: f64, target: f64, bpm: f64, block_s: f64) -> f64 {
    let per_block = block_s * bpm / 60.0;
    let reached = if per_block > 0.0 && target > beat {
        beat + ((target - beat) / per_block).ceil() * per_block
    } else {
        beat
    };
    ((reached - target) * 60.0 / bpm.max(1.0)).max(0.0)
}

pub fn quantize(beat: f64, q: f64) -> f64 {
    if q <= 0.0 {
        return beat;
    }
    let tolerance = (QUANTIZE_TOLERANCE_BEATS.min(q) / q).clamp(0.0, 1.0);
    let units = beat / q;
    let snapped = if units <= 0.0 {
        (units + 1.0 - tolerance).floor()
    } else {
        (units - tolerance).ceil()
    };
    snapped * q
}

#[cfg(test)]
mod prepared_tests;
#[cfg(test)]
mod tests;
