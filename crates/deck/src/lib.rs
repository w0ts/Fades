pub mod activity;
mod bridge;
mod crossfade;
mod deck_grid;
mod fine_keylock;
pub mod freeze;
mod grid;
pub mod growing;
pub mod handover;
mod keylock;
mod landing;
mod loop_move;
mod parking;
pub mod prepare;
mod resample;
#[cfg(target_arch = "aarch64")]
mod resample_neon;
mod seam;
mod stagger;
mod start;
pub mod streamed;
mod streamed_deck;

use std::sync::Arc;

pub use fades_decode::Track;
pub use fades_formats::nml::CueKind;
pub use fades_stretch::Engine as KeylockEngine;
pub use fades_stretch::StaggerGroup;
use fades_stretch::Stretcher;
pub use fine_keylock::{FineKeylock, Keylock};
pub use grid::{Grid, GridSummary, wrap_phase};
pub use growing::{GrowingStems, GrowingTrack, StemBlock};
pub use keylock::KeylockRange;
pub use landing::{CueLanding, CueMove};
pub use loop_move::LoopEdge;
pub use streamed::Streamed;

use bridge::Bridge;
use freeze::{Freeze, PadChange, SLICES, round_beat};
use resample::Kernel;
use seam::{Seam, blend};

pub const DECLICK_S: f64 = 0.004;
pub const HOTCUES: usize = 8;
pub const MAX_KEY_ADJUST: f32 = 12.0;
pub const MIN_TEMPO: f64 = 0.05;
pub const MAX_TEMPO: f64 = 4.0;
const DEFAULT_BEAT_S: f64 = 0.5;
const MIN_LOOP_BEATS: f64 = 1.0 / 32.0;
const MIN_LOOP_S: f64 = MIN_LOOP_BEATS * 60.0 / 300.0;
const SUB_BLOCK: usize = 64;
const SCRATCH_LAG_S: f64 = 0.02;
const SCRATCH_SMOOTH_S: f64 = 0.004;
const MAX_SCRATCH_SPEED: f64 = 8.0;
/// Under this gain (-60 dB) a deck held by a hand is silent: the hand is
/// still, the rest is the glide's last trace.
const INAUDIBLE: f32 = 1e-3;
const NUDGE_S: f64 = 0.08;
const MAX_NUDGE_SPEED: f64 = 16.0;
/// Blocks of look-ahead for the cross-fade between mix and stems.
const SHARE_FADE_BLOCKS: usize = 4;

pub const STEMS: usize = 4;
/// The most layers a deck plays: the stems and the mix.
const MAX_LAYERS: usize = STEMS + 1;

#[derive(Debug)]
pub struct Stems(pub [Track; STEMS]);

#[derive(Debug, Clone)]
pub enum Material {
    Track(Arc<Track>),
    Stems(Arc<Stems>),
    /// The plain mix with stems still being separated: layer 0 is the mix,
    /// layers 1 to 4 the stems.
    Growing(Arc<GrowingStems>),
    /// A track or its stems still being decoded.
    Partial(Arc<GrowingTrack>),
    /// A track or its stems played from a raw file on flash (`streamed`):
    /// the same layers as `Track` or `Stems`, the same bits.
    Streamed(Arc<Streamed>),
}

impl Material {
    pub fn sample_rate(&self) -> u32 {
        match self {
            Self::Track(t) => t.sample_rate(),
            Self::Stems(s) => s.0[0].sample_rate(),
            Self::Growing(g) => g.mix().sample_rate(),
            Self::Partial(p) => p.sample_rate(),
            Self::Streamed(s) => s.sample_rate(),
        }
    }

    pub fn frames(&self) -> usize {
        self.layers().frames()
    }

    /// The raw file this material plays from, when it does (a streamed
    /// track, or stems separating to flash).
    pub fn streams(&self) -> Option<&Arc<Streamed>> {
        match self {
            Self::Streamed(s) => Some(s),
            Self::Growing(g) => g.streams(),
            _ => None,
        }
    }

    /// Which material this is (the address it is shared from).
    fn id(&self) -> usize {
        match self {
            Self::Track(t) => Arc::as_ptr(t).addr(),
            Self::Stems(s) => Arc::as_ptr(s).addr(),
            Self::Growing(g) => Arc::as_ptr(g).addr(),
            Self::Partial(p) => Arc::as_ptr(p).addr(),
            Self::Streamed(s) => Arc::as_ptr(s).addr(),
        }
    }

    fn layers(&self) -> Layers<'_> {
        match self {
            Self::Track(t) => Layers::Tracks(std::slice::from_ref(&**t)),
            Self::Stems(s) => Layers::Tracks(&s.0),
            Self::Growing(g) => Layers::Growing(g),
            Self::Partial(p) => Layers::Partial(p),
            Self::Streamed(s) => Layers::Streamed(s),
        }
    }
}

/// The layers a material plays, read frame by frame.
#[derive(Clone, Copy)]
enum Layers<'a> {
    Tracks(&'a [Track]),
    Growing(&'a GrowingStems),
    Partial(&'a GrowingTrack),
    Streamed(&'a Streamed),
}

impl Layers<'_> {
    fn len(self) -> usize {
        match self {
            Self::Tracks(t) => t.len(),
            Self::Growing(_) => STEMS + 1,
            Self::Partial(p) => p.layers(),
            Self::Streamed(s) => s.layers(),
        }
    }

    fn frames(self) -> usize {
        match self {
            Self::Tracks(t) => t[0].frames(),
            Self::Growing(g) => g.mix().frames(),
            Self::Partial(p) => p.frames(),
            Self::Streamed(s) => s.frames(),
        }
    }

    #[inline]
    fn frame(self, layer: usize, index: isize) -> [f32; 2] {
        match self {
            Self::Tracks(t) => t[layer].frame(index),
            Self::Growing(g) if layer == 0 => g.mix().frame(index),
            Self::Growing(g) => g.stem_frame(layer - 1, index),
            Self::Partial(p) => p.frame(layer, index),
            Self::Streamed(s) => s.frame(layer, index),
        }
    }
}

#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum Command {
    Load(Arc<Track>),
    LoadStems(Arc<Stems>),
    /// Separation starts on the loaded track: the deck keeps playing it,
    /// and plays its stems where they are ready. Ignored (and handed back)
    /// unless the loaded track is this mix. While the deck already plays
    /// growing stems of this mix, these take their place as they are (the
    /// same stems in another store, moved to flash: the same bits, so
    /// nothing is heard) and the ones before are handed back.
    Grow(Arc<GrowingStems>),
    /// The stems still being separated are let go and the deck goes back
    /// to the plain mix it plays under them (their memory is handed back).
    /// Ignored while the deck plays or when it has no growing stems.
    Ungrow,
    /// Loads a track (or its stems) that is still being decoded: it plays
    /// where it is decoded, and holds where it is not yet.
    LoadPartial(Arc<GrowingTrack>),
    /// Loads a track (or its stems) played from a raw file on flash: it
    /// plays where its blocks are in the pool, and a jump to a place not
    /// read yet holds still, silent, until it is.
    LoadStreamed(Arc<Streamed>),
    /// The track decoded with id `id` (`GrowingTrack::id`) is whole: the
    /// deck plays on from the same place. Handed back unless that track is
    /// loaded.
    Complete {
        id: u64,
        material: Material,
    },
    Unload,
    SetGrid(Option<Grid>),
    Play,
    Pause,
    TogglePlay,
    Seek {
        seconds: f64,
    },
    CueDown,
    CueUp,
    CupDown,
    CupUp,
    SetTempo(f64),
    SetKeylock(bool),
    SetKeylockRange(KeylockRange),
    SetKeyAdjust(f32),
    SetSnap(bool),
    SetQuantize(bool),
    Hotcue(usize),
    DeleteHotcue(usize),
    LoopIn,
    LoopOut,
    AutoLoop {
        beats: f64,
    },
    LoopToggle,
    FastLoop {
        beats: f64,
    },
    LoopScale(f64),
    SetLoop(Option<LoopRange>),
    BeatJump {
        beats: f64,
        stay_in_loop: bool,
    },
    MoveLoop {
        edge: LoopEdge,
        beats: Option<f64>,
        steps: i32,
    },
    ScratchStart,
    /// A jog wheel takes the deck, as `ScratchStart` does, but a stopped
    /// deck follows it without a sound.
    JogStart,
    ScratchMove(f64),
    ScratchEnd,
    Nudge(f64),
    /// The deck's hotcues, and how many sets the sender has sent so far:
    /// the deck shows that count back in [`DeckState::hotcue_sets`], so the
    /// sender can tell its own sets from changes made on the deck.
    SetHotcues([Option<HotcuePoint>; HOTCUES], u64),
    JumpToCue(HotcuePoint),
    RestoreCues {
        cue_s: Option<f64>,
        hotcues: [Option<HotcuePoint>; HOTCUES],
    },
    /// While on, a loop or a scratch is an excursion: when it ends, the
    /// track goes on where it would have been (the loop rolls).
    SetSlip(bool),
    Reverse(bool),
    SetFreeze {
        on: bool,
        loop_beats: f64,
    },
    FreezeSlice {
        slice: usize,
        pressed: bool,
    },
    SetSliceSize(usize),
    /// A cue press as it landed when a set was recorded (`Deck::landing`):
    /// carried out at the same place whatever cues the deck holds.
    Landed(CueLanding),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoopRange {
    pub start_s: f64,
    pub end_s: f64,
    pub active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FreezeView {
    pub bounds_s: [f64; SLICES + 1],
    pub current: Option<usize>,
    pub held: u16,
    pub size_index: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[allow(clippy::struct_excessive_bools)]
pub struct DeckState {
    pub generation: u64,
    /// The count of the last [`Command::SetHotcues`] the deck took.
    pub hotcue_sets: u64,
    /// Counts the seeks asked for (a click on the waveform, a seek
    /// control): sync lines a synced deck up again after each.
    pub seeks: u64,
    /// Counts the jumps that landed (seeks, moves, cues, loops, slip
    /// returns; not a nudge or a loop going round): sync's clock follows
    /// the master deck's.
    pub jumps: u64,
    pub loaded: bool,
    pub stems: bool,
    pub playing: bool,
    pub scratching: bool,
    pub position_s: f64,
    pub duration_s: f64,
    pub cue_s: f64,
    pub tempo: f64,
    pub keylock: bool,
    /// The keylock engine (once a switch asked for has gone through).
    pub keylock_engine: KeylockEngine,
    pub key_adjust: f32,
    pub snap: bool,
    pub quantize: bool,
    pub grid: Option<GridSummary>,
    pub loop_start_s: Option<f64>,
    pub loop_end_s: Option<f64>,
    pub loop_active: bool,
    pub hotcues: [Option<HotcuePoint>; HOTCUES],
    pub slip: bool,
    pub reverse: bool,
    pub slip_position_s: Option<f64>,
    pub freeze: Option<FreezeView>,
}

impl DeckState {
    pub fn effective_bpm(&self) -> Option<f64> {
        self.grid.map(|g| g.local_bpm * self.tempo)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Transport {
    Stopped,
    Playing,
    CuePreview,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Pending {
    jump_to: Option<f64>,
    then: Transport,
    keylock: Option<bool>,
    issued_at: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HotcuePoint {
    pub start_s: f64,
    pub kind: CueKind,
    pub loop_s: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Hotcue {
    position: f64,
    kind: CueKind,
    loop_len: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Loop {
    start: f64,
    end: Option<f64>,
    active: bool,
}

impl Loop {
    fn len(&self) -> Option<f64> {
        self.end.map(|e| e - self.start)
    }

    fn wrap(&self, prev: f64, pos: f64) -> f64 {
        match (self.active, self.end) {
            (true, Some(end))
                if end > self.start
                    && (self.start..=end).contains(&prev)
                    && !(self.start..end).contains(&pos) =>
            {
                self.start + (pos - self.start).rem_euclid(end - self.start)
            }
            _ => pos,
        }
    }
}

#[allow(clippy::struct_excessive_bools)]
pub struct Deck {
    output_rate: u32,
    track: Option<Material>,
    generation: u64,
    /// The whole track that took a decoding one's place (`complete`), and
    /// that one, by `Material::id`: the same audio (`material_id`).
    completed: Option<(usize, usize)>,
    hotcue_sets: u64,
    seeks: u64,
    jumps: u64,
    /// Counts the jumps asked for, landed or not (`jump_requests`).
    jump_requests: u64,
    /// A seek is on its way: counted in `seeks` when it lands.
    seek_landing: bool,
    position: f64,
    cue: f64,
    transport: Transport,
    tempo: f64,
    grid: Option<Grid>,
    /// Counts the grids taken (`Command::SetGrid`).
    grid_generation: u64,
    /// The stretch of the grid the playhead was last found in.
    grid_hint: usize,
    /// A tempo map the deck let go of, for the owner to free off the audio
    /// thread (`take_retired_grid`).
    retired_grid: Option<Grid>,
    snap: bool,
    quantize: bool,
    hotcues: [Option<Hotcue>; HOTCUES],
    looping: Option<Loop>,
    gain: f32,
    gain_step: f32,
    pending: Option<Pending>,
    scratch: Option<f64>,
    scratch_speed: f64,
    /// The scratch under way is a jog wheel's (`Command::JogStart`).
    jogged: bool,
    nudge: f64,
    slip: bool,
    reverse: bool,
    freeze: Freeze,
    shadow: Option<f64>,
    keylock: bool,
    key_adjust: f32,
    keylock_range: KeylockRange,
    transpose: f32,
    stretching: bool,
    stretchers: Vec<Stretcher>,
    /// The engine the stretchers run, and one asked for that waits for the
    /// next priming (a moment when the stretchers are not heard).
    engine: KeylockEngine,
    next_engine: Option<KeylockEngine>,
    /// Fine engines waiting for the switch to Fine, or (empty) the holder
    /// they go back to once the stretchers run them.
    fine: Option<FineKeylock>,
    /// Fine engines for the owner to free off the audio thread.
    retired: Option<FineKeylock>,
    /// The fade-in of layers that came back beside the others.
    entry_gain: [f32; MAX_LAYERS],
    /// Stems nobody hears (`set_silent_stems`), and the layers parked for
    /// it: not rendered, their stretchers not kept running (`parking`).
    silent: [bool; STEMS],
    parked: [bool; MAX_LAYERS],
    /// Where (position and tempo, as bits) the stretchers were primed, until
    /// they play: a second priming there would only cost time.
    primed: Option<(u64, u64)>,
    /// A jog touch's fade-out tail and a let-go's priming, asked for between
    /// `process` calls: the next call does them, on the deck's own render
    /// thread rather than while the engine handles commands.
    switch_due: bool,
    prime_due: bool,
    /// The tempo of the last block.
    last_tempo: f64,
    /// Reverse went on or off since the last `process` call: the next call
    /// fades the old direction out under the new one.
    reverse_due: bool,
    /// Where each layer's stretcher reads next.
    reads: [f64; MAX_LAYERS],
    carry: f64,
    kernel: Kernel,
    stretch_in: Vec<Box<[f32]>>,
    prime_buf: Vec<Box<[f32]>>,
    /// The stagger group of the engine (Light keylock), if any.
    keylock_group: Option<Arc<StaggerGroup>>,
    layer_out: Vec<Box<[[f32; 2]]>>,
    /// How much of a growing material plays as stems (1) rather than as the
    /// mix (0), moved by `gain_step` a frame.
    stem_share: f32,
    /// Frames the stems must stay ready before the share moves to them, so
    /// the stretchers hold no stretch of silent stems.
    share_hold: usize,
    /// A jump moved the playhead during the block being rendered.
    share_snapped: bool,
    /// What the place left by a jump would have played next (a declick
    /// time per layer), and the frames of it still to cross-fade.
    tail: Vec<Box<[[f32; 2]]>>,
    tail_left: usize,
    /// The fade where the loop goes round: the playhead's, and each layer's
    /// keylock input's.
    seam: Seam,
    read_seams: [Seam; MAX_LAYERS],
    /// Light keylock started afresh: the playhead plays straight until the
    /// stretched sound comes.
    bridge: Bridge,
    /// Keylock starts prepared off the audio thread (`handover`).
    handover: handover::Handover,
}

impl std::fmt::Debug for Deck {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Deck")
            .field("state", &self.state())
            .finish_non_exhaustive()
    }
}

impl Deck {
    pub fn new(output_rate: u32) -> Self {
        Self::with_layers(output_rate, 1)
    }

    /// A deck for stems: four layers, and a fifth for the mix while stems
    /// are still being separated.
    pub fn with_stems(output_rate: u32) -> Self {
        Self::with_layers(output_rate, STEMS + 1)
    }

    /// Light keylock: stretchers primed from now on shift the phase of
    /// their once-per-interval work so it falls where that of the other
    /// stretchers of `group` (one per engine) does not. The worst block is
    /// what the audio thread must fit. The sound and the latency stay, the
    /// bits do not (the grid of spectra moves). `None` switches it off.
    pub fn stagger_keylock(&mut self, group: Option<&Arc<StaggerGroup>>) {
        self.keylock_group = group.cloned();
        for stretcher in &mut self.stretchers {
            stretcher.set_stagger(group.cloned());
        }
    }

    /// The stagger group's clock (`StaggerGroup::clock`), when the deck has
    /// a group.
    pub fn keylock_clock(&self) -> Option<u64> {
        self.keylock_group.as_ref().map(|g| g.clock())
    }

    /// Adds the frames of the block about to be rendered to the stagger
    /// group's clock; call it once per block on one deck.
    pub fn advance_keylock_clock(&self, frames: usize) {
        if let Some(group) = &self.keylock_group {
            group.advance(frames as u64);
        }
    }

    fn with_layers(output_rate: u32, layers: usize) -> Self {
        assert!(output_rate > 0, "output rate must be positive");
        assert!(layers <= MAX_LAYERS, "at most {MAX_LAYERS} layers");
        let ramp_frames = (DECLICK_S * f64::from(output_rate)).max(1.0) as f32;
        let stretchers: Vec<Stretcher> = (0..layers).map(|_| Stretcher::new(output_rate)).collect();
        let prime_frames = stretchers[0].max_input_latency() + 1;
        let buffer = |len: usize| vec![0.0; len].into_boxed_slice();
        Self {
            kernel: Kernel::new(),
            output_rate,
            track: None,
            generation: 0,
            completed: None,
            hotcue_sets: 0,
            seeks: 0,
            jumps: 0,
            jump_requests: 0,
            seek_landing: false,
            position: 0.0,
            cue: 0.0,
            transport: Transport::Stopped,
            tempo: 1.0,
            grid: None,
            grid_generation: 0,
            grid_hint: 0,
            retired_grid: None,
            snap: false,
            quantize: false,
            hotcues: [None; HOTCUES],
            looping: None,
            gain: 0.0,
            gain_step: 1.0 / ramp_frames,
            pending: None,
            scratch: None,
            scratch_speed: 0.0,
            jogged: false,
            nudge: 0.0,
            slip: false,
            reverse: false,
            freeze: Freeze::default(),
            shadow: None,
            keylock: false,
            key_adjust: 0.0,
            keylock_range: KeylockRange::default(),
            transpose: 0.0,
            stretching: false,
            stretchers,
            engine: KeylockEngine::Light,
            next_engine: None,
            fine: None,
            retired: None,
            entry_gain: [1.0; MAX_LAYERS],
            silent: [false; STEMS],
            parked: [false; MAX_LAYERS],
            primed: None,
            switch_due: false,
            prime_due: false,
            last_tempo: 1.0,
            reverse_due: false,
            reads: [0.0; MAX_LAYERS],
            carry: 0.0,
            stretch_in: (0..layers)
                .map(|_| buffer(2 * (SUB_BLOCK * MAX_TEMPO.ceil() as usize + 2)))
                .collect(),
            prime_buf: (0..layers).map(|_| buffer(2 * prime_frames)).collect(),
            keylock_group: None,
            layer_out: (0..layers)
                .map(|_| vec![[0.0; 2]; SUB_BLOCK].into_boxed_slice())
                .collect(),
            stem_share: 0.0,
            share_hold: 0,
            share_snapped: false,
            tail: (0..layers)
                .map(|_| vec![[0.0; 2]; ramp_frames.ceil() as usize].into_boxed_slice())
                .collect(),
            tail_left: 0,
            seam: Seam::new(1.0 / ramp_frames),
            read_seams: [Seam::new(1.0 / ramp_frames); MAX_LAYERS],
            bridge: Bridge::default(),
            handover: handover::Handover::default(),
        }
    }

    fn load(&mut self, material: Material) -> Option<Material> {
        if material.layers().len() > self.capacity() {
            return Some(material);
        }
        self.reset_for_track();
        self.parked = [false; MAX_LAYERS];
        self.track.replace(material)
    }

    fn grow(&mut self, growing: Arc<GrowingStems>) -> Option<Material> {
        let fits = STEMS < self.capacity();
        match &self.track {
            Some(Material::Track(t)) if fits && Arc::ptr_eq(t, growing.mix_arc()) => {
                self.stem_share = 0.0;
                self.share_hold = self.share_hold_frames();
                let old = self.track.replace(Material::Growing(growing));
                if self.stretching {
                    // The stems' stretchers start beside the mix playing,
                    // as stems coming back do (`parking`).
                    for parked in &mut self.parked[1..=STEMS] {
                        *parked = true;
                    }
                } else {
                    // The next start starts the stems with the mix.
                    self.primed = None;
                }
                old
            }
            // The same stems from another store: the deck plays on as it
            // was (its share, parking and stretchers stay), reading the new
            // store from the next chunk.
            Some(Material::Growing(g))
                if Arc::ptr_eq(g.mix_arc(), growing.mix_arc()) && !Arc::ptr_eq(g, &growing) =>
            {
                self.track.replace(Material::Growing(growing))
            }
            _ => Some(Material::Growing(growing)),
        }
    }

    fn ungrow(&mut self) -> Option<Material> {
        if self.is_playing() {
            return None;
        }
        let Some(Material::Growing(growing)) = &self.track else {
            return None;
        };
        let mix = Arc::clone(growing.mix_arc());
        self.stem_share = 0.0;
        self.track.replace(Material::Track(mix))
    }

    fn complete(&mut self, id: u64, material: Material) -> Option<Material> {
        match &self.track {
            Some(old @ Material::Partial(p))
                if p.id() == id && p.layers() == material.layers().len() =>
            {
                self.completed = Some((material.id(), old.id()));
                self.track.replace(material)
            }
            _ => Some(material),
        }
    }

    /// Which audio `material` is, for a prepared start: a track decoded
    /// meanwhile is still the one the start was prepared for.
    fn material_id(&self, material: &Material) -> usize {
        let id = material.id();
        self.completed
            .filter(|&(whole, _)| whole == id)
            .map_or(id, |(_, decoding)| decoding)
    }

    /// Stems play on this deck, ready or still being separated.
    pub fn has_stems(&self) -> bool {
        match &self.track {
            Some(Material::Stems(_) | Material::Growing(_)) => true,
            Some(Material::Partial(p)) => p.layers() > 1,
            Some(Material::Streamed(s)) => s.layers() > 1,
            _ => false,
        }
    }

    /// The stems are still being separated.
    pub fn is_growing(&self) -> bool {
        matches!(self.track, Some(Material::Growing(_)))
    }

    fn capacity(&self) -> usize {
        self.stretchers.len()
    }

    pub fn handle(&mut self, command: Command) -> Option<Material> {
        let reading = self.open_reading();
        let before = self.in_excursion();
        let replaced = self.apply(command);
        self.update_slip(before);
        self.close_reading(reading);
        replaced
    }

    #[allow(clippy::too_many_lines)]
    fn apply(&mut self, command: Command) -> Option<Material> {
        match command {
            Command::Load(track) => return self.load(Material::Track(track)),
            Command::LoadStems(stems) => return self.load(Material::Stems(stems)),
            Command::Grow(growing) => return self.grow(growing),
            Command::Ungrow => return self.ungrow(),
            Command::LoadPartial(partial) => return self.load(Material::Partial(partial)),
            Command::LoadStreamed(s) => return self.load(Material::Streamed(s)),
            Command::Complete { id, material } => return self.complete(id, material),
            Command::Unload => {
                self.reset_for_track();
                return self.track.take();
            }
            Command::SetGrid(grid) => self.set_grid(grid),
            Command::SetTempo(tempo) => self.set_tempo(tempo),
            Command::SetKeylock(on) => self.set_keylock(on),
            Command::SetKeylockRange(range) => self.keylock_range = range,
            Command::SetKeyAdjust(semitones) => {
                if semitones.is_finite() {
                    self.key_adjust = semitones.clamp(-MAX_KEY_ADJUST, MAX_KEY_ADJUST);
                }
            }
            Command::SetSnap(on) => self.snap = on,
            Command::SetQuantize(on) => self.quantize = on,
            Command::SetSlip(on) => self.slip = on,
            _ if self.track.is_none() => {}
            Command::Reverse(on) => {
                let reverse = on && self.is_playing();
                if reverse != self.reverse {
                    // What played fades out under the other direction in
                    // the next `process` call (`finish_reverse`).
                    self.reverse_due = !self.reverse_due;
                    self.reverse = reverse;
                }
            }
            Command::SetFreeze { .. } | Command::FreezeSlice { .. } | Command::SetSliceSize(_) => {
                self.freeze_command(&command);
            }
            Command::Play | Command::CupUp => self.play(),
            Command::Pause => self.stop_at(None),
            Command::TogglePlay => match self.target_transport() {
                Transport::Stopped | Transport::CuePreview => self.play(),
                Transport::Playing => self.stop_at(None),
            },
            Command::Seek { seconds } => {
                self.seek_landing = true;
                let target = self.clamp(seconds * self.source_rate());
                self.jump(target, self.target_transport());
            }
            Command::CueDown => self.cue_down(),
            Command::CueUp => {
                if self.target_transport() == Transport::CuePreview {
                    self.stop_at(Some(self.cue));
                }
            }
            Command::CupDown => self.stop_at(Some(self.cue)),
            Command::Hotcue(slot) => {
                self.hotcue(slot);
                self.leave_freeze_if_outside();
            }
            Command::DeleteHotcue(slot) => {
                if let Some(h) = self.hotcues.get_mut(slot) {
                    *h = None;
                }
            }
            Command::LoopIn => self.loop_in(),
            Command::LoopOut => self.loop_out(),
            Command::AutoLoop { beats } => self.auto_loop(beats),
            Command::LoopToggle => self.loop_toggle(),
            Command::FastLoop { beats } => self.fast_loop(beats),
            Command::LoopScale(factor) => self.loop_scale(factor),
            Command::SetLoop(range) => {
                let rate = self.source_rate();
                self.looping = range
                    .filter(|r| r.end_s > r.start_s && r.start_s.is_finite() && r.end_s.is_finite())
                    .map(|r| Loop {
                        start: self.clamp(r.start_s * rate),
                        end: Some(self.clamp(r.end_s * rate)),
                        active: r.active,
                    });
            }
            Command::BeatJump {
                beats,
                stay_in_loop,
            } => {
                self.beat_jump(beats, stay_in_loop);
                self.leave_freeze_if_outside();
            }
            Command::MoveLoop { edge, beats, steps } => self.move_loop(edge, beats, steps),
            Command::ScratchStart
            | Command::JogStart
            | Command::ScratchMove(_)
            | Command::ScratchEnd => {
                self.scratch_command(&command);
            }
            Command::Nudge(seconds) => {
                if self.is_playing() && seconds.is_finite() {
                    self.nudge += seconds * self.source_rate();
                }
            }
            Command::SetHotcues(hotcues, sent) => {
                self.set_hotcues(hotcues);
                self.hotcue_sets = sent;
            }
            Command::JumpToCue(point) => {
                self.jump_to_cue(self.hotcue_of(point));
                self.leave_freeze_if_outside();
            }
            Command::RestoreCues { cue_s, hotcues } => {
                if let Some(cue) = cue_s {
                    self.cue = self.clamp(cue * self.source_rate());
                    if !self.is_playing() && self.position == 0.0 {
                        self.jump(self.cue, Transport::Stopped);
                    }
                }
                self.set_hotcues(hotcues);
            }
            Command::Landed(landing) => self.land(landing),
        }
        None
    }

    pub fn process(&mut self, out: &mut [f32]) {
        let reading = self.open_reading();
        let (frames, _) = out.as_chunks_mut::<2>();
        self.finish_scratch_commands();
        for chunk in frames.chunks_mut(SUB_BLOCK) {
            let layers = self.render_chunk(chunk.len());
            for (i, frame) in chunk.iter_mut().enumerate() {
                *frame = self.layer_out[..layers]
                    .iter()
                    .fold([0.0; 2], |a, l| [a[0] + l[i][0], a[1] + l[i][1]]);
            }
        }
        self.follow_grid();
        self.close_block(frames.len());
        self.close_reading(reading);
    }

    pub fn process_layers(&mut self, outs: &mut [&mut [f32]]) -> usize {
        let reading = self.open_reading();
        let frames = outs.first().map_or(0, |o| o.len() / 2);
        self.finish_scratch_commands();
        let mut played = 0;
        let mut done = 0;
        while done < frames {
            let n = SUB_BLOCK.min(frames - done);
            let layers = self.render_chunk(n);
            played = layers;
            let growing = self.is_growing();
            for (l, out) in outs.iter_mut().enumerate() {
                let (out, _) = out[2 * done..2 * (done + n)].as_chunks_mut::<2>();
                let layer = growing_slot(growing, l);
                match self.layer_out.get(layer).filter(|_| layer < layers) {
                    Some(layer) => out.copy_from_slice(&layer[..n]),
                    None => out.fill([0.0; 2]),
                }
            }
            done += n;
        }
        self.follow_grid();
        self.close_block(frames);
        self.close_reading(reading);
        played
    }

    pub fn state(&self) -> DeckState {
        let rate = self.source_rate();
        let hotcues = self.hotcues.map(|h| {
            h.map(|h| HotcuePoint {
                start_s: h.position / rate,
                kind: h.kind,
                loop_s: h.loop_len.map(|l| l / rate),
            })
        });
        DeckState {
            generation: self.generation,
            hotcue_sets: self.hotcue_sets,
            seeks: self.seeks,
            jumps: self.jumps,
            loaded: self.track.is_some(),
            stems: self.has_stems(),
            playing: self.target_transport() != Transport::Stopped,
            scratching: self.scratch.is_some(),
            position_s: self.shown_position() / rate,
            duration_s: self
                .track
                .as_ref()
                .map_or(0.0, |t| t.frames() as f64 / f64::from(t.sample_rate())),
            cue_s: self.cue / rate,
            tempo: self.tempo,
            keylock: self.pending.and_then(|p| p.keylock).unwrap_or(self.keylock),
            keylock_engine: self.next_engine.unwrap_or(self.engine),
            key_adjust: self.key_adjust,
            snap: self.snap,
            quantize: self.quantize,
            grid: self.grid_summary(),
            loop_start_s: self.looping.map(|l| l.start / rate),
            loop_end_s: self.looping.and_then(|l| l.end).map(|e| e / rate),
            loop_active: self.looping.is_some_and(|l| l.active),
            hotcues,
            slip: self.slip,
            reverse: self.reverse,
            slip_position_s: self.shadow.map(|s| s / rate),
            freeze: self.freeze_view(),
        }
    }

    fn in_excursion(&self) -> bool {
        self.reverse
            || (self.slip && (self.looping.is_some_and(|l| l.active) || self.scratch.is_some()))
    }

    fn update_slip(&mut self, before: bool) {
        let now = self.in_excursion();
        if !before && now && self.is_playing() && self.shadow.is_none() {
            self.shadow = Some(self.position);
        } else if before
            && !now
            && let Some(shadow) = self.shadow.take()
            && self.is_playing()
        {
            self.jump(shadow, self.target_transport());
        }
    }

    pub fn beat_position(&self) -> Option<f64> {
        let grid = self.grid.as_ref()?;
        self.track.as_ref()?;
        Some(grid.beat_near(self.shown_position() / self.source_rate(), self.grid_hint))
    }

    /// The playhead in seconds of the track; `None` without a track.
    pub fn position_s(&self) -> Option<f64> {
        self.track.as_ref()?;
        Some(self.shown_position() / self.source_rate())
    }

    pub fn is_playing(&self) -> bool {
        self.target_transport() != Transport::Stopped
    }

    /// Whether the deck plays but has not been heard yet: it is about to
    /// fade in (its keylock start may still be on its way).
    pub fn about_to_play(&self) -> bool {
        self.transport != Transport::Stopped && self.gain == 0.0 && self.tail_left == 0
    }

    /// Counts every jump asked for, as soon as it is asked (it lands after
    /// its fade): a caller compares it around a command to tell whether
    /// that command moved the deck.
    pub fn jump_requests(&self) -> u64 {
        self.jump_requests
    }

    /// Whether the deck makes a sound now (playing, fading, scratching):
    /// cutting it would click.
    pub fn audible(&self) -> bool {
        self.track.is_some() && (self.gain > 0.0 || self.tail_left > 0)
    }

    pub fn set_tempo(&mut self, tempo: f64) {
        if tempo.is_finite() {
            self.tempo = tempo.clamp(MIN_TEMPO, MAX_TEMPO);
        }
    }

    pub fn shift_beats(&mut self, beats: f64) {
        if self.track.is_none() {
            return;
        }
        // From the place `beat_position` tells: the caller measured there.
        let from = self.shown_position();
        let target = self.clamp(from + self.frames_of_beats_from(from, beats));
        self.jump(target, self.target_transport());
    }

    /// Where the deck would be now had the jump under way landed (the
    /// playhead without one): a move by beats counts from there, so moves
    /// that come faster than they land add up.
    fn headed_for(&self) -> f64 {
        match self.pending {
            Some(Pending {
                jump_to: Some(to),
                then,
                issued_at,
                ..
            }) if then != Transport::Stopped => self.landing_place(to, issued_at, self.position),
            Some(Pending {
                jump_to: Some(to), ..
            }) => to,
            _ => self.position,
        }
    }

    /// The frames from `from` to the place `beats` beats away. A grid with
    /// tempo markers counts the beats where they are, so a whole-beat move
    /// lands on a beat there too; with one tempo, whole beat lengths.
    fn frames_of_beats_from(&self, from: f64, beats: f64) -> f64 {
        match self.variable_grid() {
            Some(grid) => {
                let rate = self.source_rate();
                let at = from / rate;
                (grid.time_of(grid.beat_at(at) + beats) - at) * rate
            }
            None => beats * self.beat_frames(),
        }
    }

    /// The grid, when its tempo changes.
    fn variable_grid(&self) -> Option<&Grid> {
        self.grid.as_ref().filter(|g| !g.is_constant())
    }

    fn render_chunk(&mut self, n: usize) -> usize {
        let Some(material) = self.track.clone() else {
            for layer in &mut self.layer_out {
                layer[..n].fill([0.0; 2]);
            }
            return 1;
        };
        if let Material::Partial(p) = &material
            && !self.ready_here(|from, to| p.ready_between(from, to), n)
        {
            return self.hold(p.layers(), n);
        }
        if let Material::Streamed(s) = &material
            && self.holds_for_block(s, n)
        {
            return self.hold(s.layers(), n);
        }
        let deferred = self
            .defer_jump(&material, n)
            .or_else(|| self.defer_prepared());
        let layers = material.layers();
        let mut out = std::mem::take(&mut self.layer_out);
        let growing = match &material {
            Material::Growing(g) => Some(g),
            _ => None,
        };
        let ready = growing.is_some_and(|g| self.stems_ready_here(g, n));
        // Still there over the look-ahead a returning mix needs.
        let stays_ready =
            ready && growing.is_some_and(|g| self.stems_ready_here(g, n + parking::RETURN_AHEAD));
        self.share_snapped = false;
        self.sync_parking(&material, ready, stays_ready);
        self.render_layers(layers, &mut out, n);
        if let Some(g) = growing {
            // After a jump only the new place counts: the old one faded out.
            let before = ready || self.share_snapped;
            let ready = before && self.stems_ready_here(g, n);
            self.blend_growing(ready, &mut out, n);
        }
        self.restore_jump(deferred);
        self.end_deferral();
        self.layer_out = out;
        layers.len()
    }

    /// Frames around the playhead whose stems must be ready before the
    /// stems play: what the next blocks read (at any speed, and the
    /// stretchers' look-ahead) plus the cross-fade.
    pub(crate) fn share_margin(&self, n: usize) -> f64 {
        let speed = (self.tempo * self.rate_ratio()).abs().max(1.0) * MAX_SCRATCH_SPEED;
        let lookahead = self.stretchers[0].read_ahead() as f64 * self.tempo.abs().max(1.0);
        speed * (n + SHARE_FADE_BLOCKS * SUB_BLOCK) as f64 + lookahead + 4.0
    }

    fn share_hold_frames(&self) -> usize {
        let s = &self.stretchers[0];
        s.input_latency() + s.output_latency() + SUB_BLOCK
    }

    fn stems_ready_here(&self, growing: &GrowingStems, n: usize) -> bool {
        self.ready_here(|from, to| growing.ready_between(from, to), n)
    }

    /// Whether `ready` holds around the playhead (and the active loop) for
    /// what the next blocks read.
    fn ready_here(&self, ready: impl Fn(f64, f64) -> bool, n: usize) -> bool {
        self.ready_at(ready, n, self.position)
    }

    /// Whether `ready` holds around `at` (and the active loop).
    fn ready_at(&self, ready: impl Fn(f64, f64) -> bool, n: usize, at: f64) -> bool {
        let margin = self.share_margin(n);
        let around = |from: f64, to: f64| ready(from - margin, to + margin);
        let looped = match self.looping {
            Some(Loop {
                start,
                end: Some(end),
                active: true,
            }) => around(start, end),
            _ => true,
        };
        looped && around(at, at)
    }

    /// The audio at the playhead is not decoded yet: the deck stays where it
    /// is, silent, and fades back in once it is there. A jump asked for in
    /// the meantime goes through at once.
    fn hold(&mut self, layers: usize, n: usize) -> usize {
        self.gain = 0.0;
        self.apply_pending();
        for layer in &mut self.layer_out[..layers] {
            layer[..n].fill([0.0; 2]);
        }
        layers
    }

    /// Plays the mix where the stems are not ready and the stems where they
    /// are, cross-faded over the declick time.
    fn blend_growing(&mut self, ready: bool, out: &mut [Box<[[f32; 2]]>], n: usize) {
        self.share_hold = if ready {
            self.share_hold.saturating_sub(n)
        } else {
            self.share_hold_frames()
        };
        let target = if ready && self.share_hold == 0 && self.stems_running() {
            1.0
        } else {
            0.0
        };
        let Some([mix, stems @ ..]) = out.get_mut(..=STEMS) else {
            return;
        };
        for i in 0..n {
            self.stem_share = if target > self.stem_share {
                (self.stem_share + self.gain_step).min(target)
            } else {
                (self.stem_share - self.gain_step).max(target)
            };
            let share = self.stem_share;
            mix[i] = mix[i].map(|x| x * (1.0 - share));
            for s in stems.iter_mut() {
                s[i] = s[i].map(|x| x * share);
            }
        }
    }

    /// After a jump the share starts where it belongs at the new place: the
    /// deck is silent at that moment, so nothing clicks.
    fn snap_share(&mut self) {
        let Some(Material::Growing(g)) = &self.track else {
            return;
        };
        let ready = g.ready_between(
            self.position - self.share_margin(SUB_BLOCK),
            self.position + self.share_margin(SUB_BLOCK),
        );
        self.stem_share = if ready { 1.0 } else { 0.0 };
        self.share_hold = if ready { 0 } else { self.share_hold_frames() };
        self.share_snapped = true;
        // Every layer is primed at the new place, as before parking: the
        // next chunk parks again what is not heard there (`parking`).
        self.parked = [false; MAX_LAYERS];
    }

    fn render_layers(&mut self, layers: Layers<'_>, out: &mut [Box<[[f32; 2]]>], n: usize) {
        let frames = layers.frames();
        let step = n as f64 * self.rate_ratio() * self.tempo;
        if let Some(shadow) = &mut self.shadow
            && self.transport != Transport::Stopped
        {
            *shadow = (*shadow + step).min(frames as f64);
        }
        self.land_held_jump();
        if let Some(target) = self.scratch {
            self.stretching = false;
            self.render_scratch(layers, target, out, n);
            // What played before the touch fades out under the scratch.
            self.mix_tail(&mut out[..layers.len()], 0..n);
            return;
        }
        let mut done = 0;
        while done < n {
            if self.transport == Transport::Stopped && self.gain == 0.0 {
                self.apply_pending();
                if self.transport == Transport::Stopped {
                    if self.engine == KeylockEngine::Light && !self.handover.on {
                        // Primed while it ran, Light still holds what it was
                        // playing: it starts afresh when the deck plays.
                        // (A prepared set is started afresh.)
                        self.primed = None;
                    }
                    self.want_here();
                    self.stretching = false;
                    self.tail_left = 0;
                    for o in out.iter_mut() {
                        o[done..n].fill([0.0; 2]);
                    }
                    return;
                }
            }
            if self.handover.on && self.gain == 0.0 && self.pending.is_some() {
                // Silent: a jump lands at once (on its prepared start).
                self.apply_pending();
            }
            if self.starts_later() {
                self.wait_silently(out, done, n);
                return;
            }
            let crossfade = self.crossfades();
            if crossfade && self.tail_left == 0 {
                self.start_crossfade(layers);
            }
            let fading_out =
                (self.pending.is_some() && !crossfade) || self.transport == Transport::Stopped;
            let remaining = n - done;
            let len = if fading_out {
                ((self.gain / self.gain_step).ceil() as usize).clamp(1, remaining)
            } else if self.pending.is_some() {
                // The next jump waits for the cross-fade before it to end.
                self.tail_left.clamp(1, remaining)
            } else {
                remaining
            };
            let segment = done..done + len;
            self.render_segment(layers, out, segment.clone());
            self.mix_tail(&mut out[..layers.len()], segment.clone());
            for i in segment {
                self.gain = if fading_out {
                    (self.gain - self.gain_step).max(0.0)
                } else {
                    (self.gain + self.gain_step).min(1.0)
                };
                for o in &mut out[..layers.len()] {
                    o[i][0] *= self.gain;
                    o[i][1] *= self.gain;
                }
            }
            done += len;
            if self.gain == 0.0 {
                self.apply_pending();
            }
            if self.position >= frames as f64 && self.looping.is_none_or(|l| !l.active) {
                self.position = frames as f64;
                self.transport = Transport::Stopped;
                self.pending = None;
                self.gain = 0.0;
                self.tail_left = 0;
            }
        }
    }

    /// Plays `segment` of `out` from the playhead, stretched with keylock.
    fn render_segment(
        &mut self,
        layers: Layers<'_>,
        out: &mut [Box<[[f32; 2]]>],
        segment: std::ops::Range<usize>,
    ) {
        let transpose = if self.keylock && !self.reverse {
            self.keylock_transpose(segment.len())
        } else {
            None
        };
        let straight = transpose.is_none() || self.plays_straight() || self.puts_start_off();
        if let Some(semitones) = transpose.filter(|_| !straight) {
            if (semitones - self.transpose).abs() > 1e-4 {
                for stretcher in &mut self.stretchers {
                    stretcher.set_transpose(semitones);
                }
                self.transpose = semitones;
                self.primed = None;
            }
            let primed_here = self.primed == Some(self.prime_key());
            if (self.gain == 0.0 || !self.stretching) && !primed_here {
                self.start_keylock(self.position);
            }
            self.stretching = true;
            self.render_keylock(layers, out, segment);
        } else {
            self.stretching = false;
            self.render_direct(layers, out, segment);
        }
    }

    fn render_scratch(
        &mut self,
        layers: Layers<'_>,
        mut target: f64,
        out: &mut [Box<[[f32; 2]]>],
        n: usize,
    ) {
        let looping = self.looping.unwrap_or_default();
        let rate = f64::from(self.output_rate);
        let normal = self.rate_ratio();
        let max = MAX_SCRATCH_SPEED * normal;
        let smooth = 1.0 / (SCRATCH_SMOOTH_S * rate).max(1.0);
        let end = layers.frames() as f64;
        let silent = self.jogged_silently();
        for i in 0..n {
            let wanted = ((target - self.position) / (SCRATCH_LAG_S * rate)).clamp(-max, max);
            self.scratch_speed += (wanted - self.scratch_speed) * smooth;
            let moved = (self.position + self.scratch_speed).min(end);
            let wrapped = looping.wrap(self.position, moved);
            target += wrapped - moved;
            self.position = wrapped;
            let loud = if silent {
                0.0
            } else {
                (self.scratch_speed.abs() / (0.05 * normal)).min(1.0) as f32
            };
            self.gain = if self.gain < loud {
                (self.gain + self.gain_step).min(loud)
            } else {
                (self.gain - self.gain_step).max(loud)
            };
            for (layer, o) in out[..layers.len()].iter_mut().enumerate() {
                if self.parked[layer] {
                    o[i] = [0.0; 2];
                    continue;
                }
                let [l, r] = self.kernel.sample(
                    |k| layers.frame(layer, k),
                    self.position,
                    self.scratch_speed,
                );
                o[i] = [l * self.gain, r * self.gain];
            }
        }
        if self.scratch.is_some() {
            self.scratch = Some(target);
        }
    }

    fn nudge_share(&self, frames: usize) -> f64 {
        if self.nudge.abs() < 1e-3 || self.transport == Transport::Stopped {
            return 0.0;
        }
        let share = (frames as f64 / (NUDGE_S * f64::from(self.output_rate))).min(1.0);
        let limit = MAX_NUDGE_SPEED * frames as f64 * self.rate_ratio() * self.tempo;
        (self.nudge * share).clamp(-limit, limit)
    }

    fn take_nudge(&mut self, frames: usize) -> f64 {
        if self.nudge.abs() < 1e-3 {
            self.nudge = 0.0;
            return 0.0;
        }
        let taken = self.nudge_share(frames);
        self.nudge -= taken;
        taken
    }

    fn render_direct(
        &mut self,
        layers: Layers<'_>,
        out: &mut [Box<[[f32; 2]]>],
        segment: std::ops::Range<usize>,
    ) {
        let len = segment.len();
        let nudge = if self.transport == Transport::Stopped {
            0.0
        } else {
            self.take_nudge(len)
        };
        let step = self.rate_ratio() * self.tempo + nudge / len as f64;
        let looping = self.looping.unwrap_or_default();
        let step = if self.reverse { -step } else { step };
        for i in segment {
            let seam = self.seam.next();
            for (layer, o) in out[..layers.len()].iter_mut().enumerate() {
                if self.parked[layer] {
                    o[i] = [0.0; 2];
                    continue;
                }
                let sample = |at| self.kernel.sample(|k| layers.frame(layer, k), at, step);
                let new = sample(self.position);
                o[i] = match seam {
                    Some((share, ahead)) => blend(new, sample(self.position + ahead), share),
                    None => new,
                };
            }
            self.position = self.seam.advance(looping, self.position, step);
        }
    }

    fn render_keylock(
        &mut self,
        layers: Layers<'_>,
        out: &mut [Box<[[f32; 2]]>],
        segment: std::ops::Range<usize>,
    ) {
        let len = segment.len();
        let nudge = if self.transport == Transport::Stopped {
            0.0
        } else {
            self.take_nudge(len)
        };
        let step = self.rate_ratio();
        match self.engine {
            KeylockEngine::Light => self.push_keylock(layers, out, segment.clone(), nudge),
            KeylockEngine::Fine => self.pull_keylock(layers, out, segment.clone(), nudge),
        }
        if self.bridge.active() {
            let advance = len as f64 * self.tempo * step + nudge;
            self.bridge_keylock(layers, out, segment, advance);
        }
        self.primed = None;
        let looping = self.looping.unwrap_or_default();
        let advanced = self.position + len as f64 * self.tempo * step + nudge;
        self.position = looping.wrap(self.position, advanced);
    }

    /// Light: reads this block's share of input and stretches it.
    fn push_keylock(
        &mut self,
        layers: Layers<'_>,
        out: &mut [Box<[[f32; 2]]>],
        segment: std::ops::Range<usize>,
        nudge: f64,
    ) {
        let wanted = segment.len() as f64 * self.tempo + nudge / self.rate_ratio() + self.carry;
        let n_in = (wanted.floor() as usize).min(self.stretch_in[0].len() / 2);
        self.carry = wanted - n_in as f64;
        let step = self.rate_ratio();
        let looping = self.looping.unwrap_or_default();
        for l in 0..layers.len() {
            if self.parked[l] {
                out[l][segment.clone()].fill([0.0; 2]);
                continue;
            }
            let read = self.read_seams[l].enter(looping, self.position, self.reads[l]);
            let (input, _) = self.stretch_in[l].as_chunks_mut::<2>();
            let kernel = &self.kernel;
            let sample = |at| kernel.sample(|k| layers.frame(l, k), at, step);
            self.reads[l] =
                self.read_seams[l].read(sample, looping, read, step, &mut input[..n_in]);
            let out = &mut out[l][segment.clone()];
            self.stretchers[l].set_block_offset(segment.start);
            self.stretchers[l].process(&self.stretch_in[l][..2 * n_in], out.as_flattened_mut());
            self.fade_in_layer(l, out);
        }
    }

    /// Fine: each stretcher reads the input it needs from its read
    /// position (`play_layer`).
    fn pull_keylock(
        &mut self,
        layers: Layers<'_>,
        out: &mut [Box<[[f32; 2]]>],
        segment: std::ops::Range<usize>,
        nudge: f64,
    ) {
        let step = self.rate_ratio();
        let speed = self.tempo + nudge / (step * segment.len() as f64);
        for l in 0..layers.len() {
            self.play_layer(layers, l, &mut out[l][segment.clone()], speed);
        }
    }

    fn keylock_transpose(&self, frames: usize) -> Option<f32> {
        let bend = self.nudge_share(frames) / (frames.max(1) as f64 * self.rate_ratio());
        let speed = self.tempo + bend;
        if speed <= 0.0 {
            return None;
        }
        let key_scale = 2f64.powf(f64::from(self.key_adjust) / 12.0);
        keylock::heard_pitch(self.keylock_range, speed, key_scale)
            .map(|pitch| (12.0 * pitch.log2()) as f32)
    }

    fn prime_keylock(&mut self, target: f64) {
        if let Some(engine) = self.next_engine.take() {
            self.switch_engine(engine);
        }
        let Some(material) = self.track.clone() else {
            return;
        };
        self.prime_layers(material.layers(), target);
        self.carry = 0.0;
        self.position = target;
        self.primed = Some(self.prime_key());
    }

    fn prime_key(&self) -> (u64, u64) {
        (self.position.to_bits(), self.tempo.to_bits())
    }

    fn apply_pending(&mut self) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        if self.jump_waits(pending) {
            // It lands on its prepared start (`handover`).
            self.pending = Some(pending);
            return;
        }
        if std::mem::take(&mut self.seek_landing) {
            self.seeks = self.seeks.wrapping_add(1);
        }
        if let Some(on) = pending.keylock {
            self.keylock = on;
            if !on {
                self.release_stagger();
            }
        }
        let elapsed = self.position - pending.issued_at;
        let target = match pending.jump_to {
            Some(t)
                if pending.then != Transport::Stopped
                    && (0.0..self.source_rate()).contains(&elapsed) =>
            {
                let moved = self.clamp(t + elapsed);
                self.looping.map_or(moved, |l| l.wrap(t, moved))
            }
            Some(t) => t,
            None => self.position,
        };
        let target = self.planned_landing(target);
        self.position = target;
        if pending.jump_to.is_some() {
            if !self.was_restart(pending) {
                self.jumps = self.jumps.wrapping_add(1);
            }
            self.snap_share();
            self.seam.stop();
            self.hold_here();
        }
        if self.keylock && (pending.jump_to.is_some() || pending.keylock.is_some()) {
            if self.handover.on && (pending.then == Transport::Stopped || self.reverse) {
                // Started where it stops (`want_here`), or as reverse ends
                // (`restart_prepared`), off the audio thread.
                self.primed = None;
            } else {
                self.start_heard(target);
            }
        }
        self.transport = pending.then;
    }

    fn play(&mut self) {
        match &mut self.pending {
            Some(pending) => pending.then = Transport::Playing,
            None => self.transport = Transport::Playing,
        }
        if self.at_end() {
            self.jump(self.cue, Transport::Playing);
        }
    }

    fn cue_down(&mut self) {
        self.cue_down_at(self.cue_after_down());
    }

    /// Where the cue point is once CUE is pressed: where a stopped deck
    /// stands (snapped), else where it was.
    fn cue_after_down(&self) -> f64 {
        if self.target_transport() == Transport::Stopped && self.pending.is_none() {
            self.snapped(self.position)
        } else {
            self.cue
        }
    }

    /// CUE pressed, the cue point at `cue`.
    fn cue_down_at(&mut self, cue: f64) {
        self.cue = cue;
        match self.target_transport() {
            Transport::Playing => self.stop_at(Some(self.cue)),
            Transport::CuePreview => {}
            Transport::Stopped => {
                if self.pending.is_none() && (self.cue - self.position).abs() > 1e-9 {
                    self.jump(self.cue, Transport::CuePreview);
                    return;
                }
                match &mut self.pending {
                    Some(pending) => pending.then = Transport::CuePreview,
                    None => self.transport = Transport::CuePreview,
                }
            }
        }
    }

    fn stop_at(&mut self, jump_to: Option<f64>) {
        let jump_to = jump_to.or(self.pending.and_then(|p| p.jump_to));
        let keylock = self.pending.and_then(|p| p.keylock);
        self.pending = Some(Pending {
            jump_to,
            then: Transport::Stopped,
            keylock,
            issued_at: self.position,
        });
        if self.gain == 0.0 {
            self.apply_pending();
        }
    }

    fn jump(&mut self, target: f64, then: Transport) {
        self.jump_requests = self.jump_requests.wrapping_add(1);
        let keylock = self.pending.and_then(|p| p.keylock);
        self.pending = Some(Pending {
            jump_to: Some(target),
            then,
            keylock,
            issued_at: self.position,
        });
        if self.gain == 0.0 {
            self.apply_pending();
        }
    }

    fn quantized_jump(&mut self, target: f64) {
        let target = match &self.grid {
            Some(grid) if self.quantize && self.is_playing() && grid.is_constant() => {
                let rate = self.source_rate();
                let phase = grid.offset_from_beat(self.position / rate)
                    - grid.offset_from_beat(target / rate);
                self.clamp(target + phase * rate)
            }
            // The phase in beats: a beat's length changes with the tempo.
            Some(grid) if self.quantize && self.is_playing() => {
                let rate = self.source_rate();
                let now = grid.beat_at(self.position / rate);
                let landing = grid.beat_at(target / rate).round() + (now - now.round());
                self.clamp(grid.time_of(landing) * rate)
            }
            _ => target,
        };
        self.jump(target, self.target_transport());
    }

    fn set_keylock(&mut self, on: bool) {
        if on == self.state().keylock {
            return;
        }
        if on && self.handover.on && self.gain > 0.0 && self.pending.is_none() {
            // Plays on straight until its prepared start lands.
            self.keylock = true;
            self.stretching = false;
            self.restart_prepared();
            return;
        }
        let jump_to = self.pending.and_then(|p| p.jump_to);
        let then = self.target_transport();
        self.pending = Some(Pending {
            jump_to,
            then,
            keylock: Some(on),
            issued_at: self.position,
        });
        if self.gain == 0.0 {
            self.apply_pending();
        }
    }

    fn target_transport(&self) -> Transport {
        self.pending.map_or(self.transport, |p| p.then)
    }

    fn reset_for_track(&mut self) {
        self.generation += 1;
        self.completed = None;
        self.forget_starts();
        self.position = 0.0;
        self.reads = [0.0; MAX_LAYERS];
        self.carry = 0.0;
        self.cue = 0.0;
        self.transport = Transport::Stopped;
        self.gain = 0.0;
        self.pending = None;
        self.scratch = None;
        self.nudge = 0.0;
        self.reverse = false;
        self.freeze = Freeze {
            size_index: self.freeze.size_index,
            ..Freeze::default()
        };
        self.shadow = None;
        let old = self.grid.take();
        self.retire_grid(old);
        self.stem_share = 0.0;
        self.share_hold = 0;
        self.tail_left = 0;
        self.seam.stop();
        self.bridge.stop();
        self.hotcues = [None; HOTCUES];
        self.looping = None;
        self.primed = None;
        self.switch_due = false;
        self.prime_due = false;
        self.reverse_due = false;
        if !self.handover.on {
            // With a preparer, a prepared set replaces them before they
            // play, and an in-place start resets them as it primes.
            for stretcher in &mut self.stretchers {
                stretcher.reset();
            }
        }
    }

    fn hotcue(&mut self, slot: usize) {
        if slot >= HOTCUES {
            return;
        }
        match self.hotcues[slot] {
            None => self.hotcues[slot] = Some(self.new_hotcue()),
            Some(h) => self.jump_to_cue(h),
        }
    }

    /// The point an empty hotcue takes: where the deck stands (snapped),
    /// or the active loop.
    fn new_hotcue(&self) -> Hotcue {
        let looping = self.looping.filter(|l| l.active);
        let position = looping.map_or_else(|| self.snapped(self.position), |l| l.start);
        let loop_len = looping.and_then(|l| l.len());
        Hotcue {
            position,
            kind: if loop_len.is_some() {
                CueKind::Loop
            } else {
                CueKind::Cue
            },
            loop_len,
        }
    }

    fn jump_to_cue(&mut self, h: Hotcue) {
        self.cue = h.position;
        if let Some(len) = h.loop_len {
            self.looping = Some(Loop {
                start: h.position,
                end: Some(h.position + len),
                active: true,
            });
        }
        self.quantized_jump(h.position);
    }

    fn set_hotcues(&mut self, hotcues: [Option<HotcuePoint>; HOTCUES]) {
        self.hotcues = hotcues.map(|h| h.map(|h| self.hotcue_of(h)));
    }

    fn hotcue_of(&self, h: HotcuePoint) -> Hotcue {
        let rate = self.source_rate();
        Hotcue {
            position: h.start_s * rate,
            kind: h.kind,
            loop_len: h
                .loop_s
                .filter(|&l| h.kind == CueKind::Loop && l > 0.0)
                .map(|l| l * rate),
        }
    }

    fn loop_in(&mut self) {
        self.looping = Some(Loop {
            start: self.snapped(self.position),
            end: None,
            active: false,
        });
    }

    fn loop_out(&mut self) {
        let Some(mut l) = self.looping else { return };
        let mut end = self.snapped(self.position);
        if end <= l.start {
            end = l.start + self.frames_of_beats_from(l.start, 1.0);
        }
        l.end = Some(end);
        l.active = true;
        self.looping = Some(l);
        // A snapped end can fall just behind the playhead: bring it back
        // into the loop at the same place in the loop, so it plays at once.
        if self.position >= end {
            let inside = l.start + (self.position - l.start).rem_euclid(end - l.start);
            self.jump(inside, self.target_transport());
        }
    }

    fn auto_loop(&mut self, beats: f64) {
        let beats = beats.max(MIN_LOOP_BEATS);
        if let Some(l) = self.looping.filter(|l| l.active) {
            let len = self.frames_of_beats_from(l.start, beats);
            if l.len().is_some_and(|current| (current - len).abs() < 1.0) {
                self.looping = Some(Loop { active: false, ..l });
                return;
            }
            if l.end
                .is_some_and(|end| (l.start..=end).contains(&self.position))
            {
                self.resize_loop(l, l.start + len);
                return;
            }
        }
        let start = match &self.grid {
            Some(grid) if self.snap => {
                let rate = self.source_rate();
                let step = beats.clamp(MIN_LOOP_BEATS, 1.0);
                let beat = (grid.beat_at(self.position / rate) / step).round() * step;
                (grid.time_of(beat) * rate).max(0.0)
            }
            _ => self.position,
        };
        self.looping = Some(Loop {
            start,
            end: Some(start + self.frames_of_beats_from(start, beats)),
            active: true,
        });
    }

    fn fast_loop(&mut self, beats: f64) {
        match self.looping {
            Some(l)
                if l.active
                    && l.end
                        .is_some_and(|end| (l.start..=end).contains(&self.position)) =>
            {
                self.looping = Some(Loop { active: false, ..l });
            }
            _ => {
                self.looping = None;
                self.auto_loop(beats);
            }
        }
    }

    fn loop_toggle(&mut self) {
        let Some(mut l) = self.looping else { return };
        let Some(end) = l.end else { return };
        if l.active {
            l.active = false;
            self.looping = Some(l);
            return;
        }
        l.active = true;
        self.looping = Some(l);
        if self.position >= end || self.position < l.start {
            self.quantized_jump(l.start);
        }
    }

    fn loop_scale(&mut self, factor: f64) {
        let Some(l) = self.looping else { return };
        let min = self.frames_of_beats_from(l.start, MIN_LOOP_BEATS);
        let Some(old_end) = l.end else { return };
        if factor <= 0.0 {
            return;
        }
        self.resize_loop(l, l.start + ((old_end - l.start) * factor).max(min));
    }

    fn resize_loop(&mut self, l: Loop, end: f64) {
        self.looping = Some(Loop {
            end: Some(end),
            ..l
        });
        self.fold_into_loop(l, l.start, end);
    }

    fn fold_into_loop(&mut self, old: Loop, start: f64, end: f64) {
        // A jump not taken yet (an earlier resize in the same block) is
        // where the playhead goes: fold that place.
        let pos = self
            .pending
            .and_then(|p| p.jump_to)
            .unwrap_or(self.position);
        // Wherever the playhead was (inside the old loop or not), an active
        // loop that is resized or moved takes it in: it never runs away.
        if old.active && !(start..=end).contains(&pos) {
            let folded = start + (pos - start).rem_euclid(end - start);
            self.jump(folded, self.target_transport());
        }
    }

    fn beat_jump(&mut self, beats: f64, stay_in_loop: bool) {
        let from = self.headed_for();
        let mut target = from + self.frames_of_beats_from(from, beats);
        if stay_in_loop && let Some(l) = self.looping {
            target = l.wrap(from, target);
        }
        let target = self.clamp(target);
        self.jump(target, self.target_transport());
    }

    fn move_loop(&mut self, edge: LoopEdge, beats: Option<f64>, steps: i32) {
        let Some(l) = self.looping else { return };
        let Some(old_end) = l.end else { return };
        let (start, end) = if let Some(b) = beats.filter(|_| self.variable_grid().is_some()) {
            // Each moved end goes by whole beats where it is.
            let by = |at: f64| at + self.frames_of_beats_from(at, b * f64::from(steps));
            match edge {
                LoopEdge::Both => (by(l.start), by(old_end)),
                LoopEdge::In => (by(l.start), old_end),
                LoopEdge::Out => (l.start, by(old_end)),
            }
        } else {
            let step = beats.map(|b| b * self.beat_frames());
            loop_move::moved(edge, step, steps, l.start, old_end)
        };
        if start < 0.0 || end < 0.0 || end - start < MIN_LOOP_S * self.source_rate() {
            return;
        }
        self.looping = Some(Loop {
            start,
            end: Some(end),
            ..l
        });
        self.fold_into_loop(l, start, end);
    }

    fn beats_of(&self, seconds: f64) -> f64 {
        self.grid
            .as_ref()
            .map_or(seconds / DEFAULT_BEAT_S, |g| g.beat_at(seconds))
    }

    fn seconds_of(&self, beats: f64) -> f64 {
        self.grid
            .as_ref()
            .map_or(beats * DEFAULT_BEAT_S, |g| g.time_of(beats))
    }

    fn loop_active(&self) -> bool {
        self.looping.is_some_and(|l| l.active)
    }

    fn scratch_command(&mut self, command: &Command) {
        match *command {
            Command::ScratchStart | Command::JogStart => {
                if self.stretching && self.scratch.is_none() {
                    if self.pending.is_some() {
                        // The jump applied below moves the playhead: the
                        // tail starts from where the deck is now.
                        self.fade_switch();
                    } else {
                        self.switch_due = true;
                    }
                }
                self.apply_pending();
                self.scratch = Some(self.position);
                self.scratch_speed = 0.0;
                self.jogged = matches!(command, Command::JogStart);
            }
            Command::ScratchMove(seconds) => {
                let delta = seconds * self.source_rate();
                if let Some(target) = self.scratch {
                    self.scratch = Some(self.clamp(target + delta));
                    self.follow_jog();
                }
            }
            Command::ScratchEnd => {
                let ended = self.scratch.take().is_some();
                if ended && self.keylock {
                    self.prime_due = true;
                }
            }
            _ => {}
        }
    }

    /// Whether a jog wheel moves this deck while it is stopped (or paused
    /// under the wheel): no sound.
    fn jogged_silently(&self) -> bool {
        self.jogged && !self.is_playing()
    }

    /// A silent deck under a jog wheel is at once where the wheel takes it:
    /// nothing is heard, so nothing needs to glide there, and it also moves
    /// while no audio device renders it.
    fn follow_jog(&mut self) {
        if let Some(target) = self.scratch
            && self.jogged_silently()
            && self.gain == 0.0
        {
            self.position = self
                .looping
                .map_or(target, |l| l.wrap(self.position, target));
            self.scratch = Some(self.position);
            self.scratch_speed = 0.0;
        }
    }

    /// A held deck is held where it stands now: it does not glide back to
    /// where the hand had it before a jump.
    fn hold_here(&mut self) {
        if self.scratch.is_some() {
            self.scratch = Some(self.position);
            self.scratch_speed = 0.0;
        }
    }

    /// A jump asked for while a hand holds the deck lands as soon as nothing
    /// is heard (the hand is still), not when the hand lets go.
    fn land_held_jump(&mut self) {
        let jumps = self.pending.is_some_and(|p| p.jump_to.is_some());
        if self.scratch.is_some() && jumps && self.gain < INAUDIBLE {
            self.gain = 0.0;
            self.apply_pending();
        }
    }

    /// At the start of a `process` call: the fade a change of direction
    /// asked for, the tail a touch asked for, then the priming a let-go
    /// asked for, unless the jog was touched again.
    fn finish_scratch_commands(&mut self) {
        self.finish_reverse();
        self.finish_stretching();
        if std::mem::take(&mut self.switch_due) {
            self.render_switch_tail();
        }
        if std::mem::take(&mut self.prime_due) && self.scratch.is_none() {
            if self.handover.on {
                if self.tempo_swings() && self.transport != Transport::Stopped {
                    // Asked for once the tempo settles: straight until then.
                    self.prime_due = true;
                } else {
                    self.restart_prepared();
                }
                return;
            }
            self.start_keylock(self.position);
            if self.engine == KeylockEngine::Fine {
                // The playhead played straight under the jog: it cross-fades
                // into the stretched sound (Light does, after its latency).
                self.bridge.start(0);
            }
        }
    }

    fn freeze_command(&mut self, command: &Command) {
        match *command {
            Command::SetFreeze { on, loop_beats } => self.set_freeze(on, loop_beats),
            Command::FreezeSlice { slice, pressed } => self.freeze_slice(slice, pressed),
            Command::SetSliceSize(index) => {
                self.freeze.size_index = index.min(freeze::SLICE_SIZES.len() - 1);
            }
            _ => {}
        }
    }

    fn set_freeze(&mut self, on: bool, loop_beats: f64) {
        if !on || self.shadow.is_some() {
            self.freeze.enabled = false;
            return;
        }
        self.freeze.enabled = true;
        if self.freeze.held == 0 {
            let rate = self.source_rate();
            self.freeze.loop_beats = loop_beats;
            self.freeze.start_s = match self.looping.filter(|l| l.active) {
                Some(l) => l.start / rate,
                None => self.seconds_of(round_beat(self.beats_of(self.position / rate))),
            };
        }
    }

    fn freeze_slice(&mut self, slice: usize, pressed: bool) {
        if slice >= SLICES {
            return;
        }
        let before = self.freeze.held;
        let bit = 1 << slice;
        if pressed && self.freeze.enabled {
            self.freeze.held |= bit;
        } else if !pressed {
            self.freeze.held &= !bit;
        }
        self.freeze_pads(PadChange::new(before, self.freeze.held));
    }

    fn freeze_pads(&mut self, change: PadChange) {
        if !change.changed {
            return;
        }
        let rate = self.source_rate();
        let loop_active = self.loop_active();
        let size = self.freeze.slice_beats(loop_active);
        let start = self.beats_of(self.freeze.start_s);
        match (change.first, change.last) {
            (Some(first), Some(last)) if loop_active => {
                let from = self.seconds_of(first as f64 * size + start) * rate;
                let to = self.seconds_of((last + 1) as f64 * size + start) * rate;
                self.looping = Some(Loop {
                    start: from,
                    end: Some(to),
                    active: true,
                });
                if !change.was_held {
                    self.jump(self.clamp(from), self.target_transport());
                }
                self.freeze.last_slice = Some(first);
            }
            (Some(_), _) => {
                let Some(newest) = change.newest.filter(|_| self.freeze.enabled) else {
                    return;
                };
                let now = self.beats_of(self.position / rate);
                let mut jump = newest as f64 * size + start - now;
                if self.quantize && self.grid.is_some() {
                    jump = round_beat(jump);
                }
                self.beat_jump(jump, false);
                self.freeze.last_slice = Some(newest);
            }
            (None, _) if loop_active => {
                let from = self.freeze.start_s;
                let to = from + self.seconds_of(self.freeze.loop_beats);
                self.looping = Some(Loop {
                    start: from * rate,
                    end: Some(to * rate),
                    active: true,
                });
            }
            (None, _) => {}
        }
    }

    fn leave_freeze_if_outside(&mut self) {
        if !self.freeze.enabled {
            return;
        }
        let loop_active = self.loop_active();
        let len = self.seconds_of(self.freeze.slice_beats(loop_active) * SLICES as f64);
        let slack = if loop_active {
            0.0
        } else {
            self.seconds_of(2.0)
        };
        let start = self.freeze.start_s;
        let target = self
            .pending
            .and_then(|p| p.jump_to)
            .unwrap_or(self.position);
        let pos = target / self.source_rate();
        if pos < start - slack || pos > start + len + slack {
            self.freeze.enabled = false;
        }
    }

    fn freeze_view(&self) -> Option<FreezeView> {
        if !self.freeze.enabled || self.track.is_none() {
            return None;
        }
        let size = self.freeze.slice_beats(self.loop_active());
        let start = self.beats_of(self.freeze.start_s);
        let bounds_s = std::array::from_fn(|i| self.seconds_of(start + i as f64 * size));
        let now = self.beats_of(self.position / self.source_rate());
        let index = ((now * 1e5 + 0.5).floor() / 1e5 - (start * 1e5 + 0.5).floor() / 1e5) / size;
        let current = (size > 0.0 && (0.0..SLICES as f64).contains(&index.floor()))
            .then(|| index.floor() as usize);
        Some(FreezeView {
            bounds_s,
            current,
            held: self.freeze.held,
            size_index: self.freeze.size_index,
        })
    }

    fn snapped(&self, pos: f64) -> f64 {
        match &self.grid {
            Some(grid) if self.snap => {
                let rate = self.source_rate();
                self.clamp(grid.nearest_beat(pos / rate) * rate)
            }
            _ => pos,
        }
    }

    fn beat_frames(&self) -> f64 {
        self.grid.as_ref().map_or(DEFAULT_BEAT_S, Grid::period_s) * self.source_rate()
    }

    fn source_rate(&self) -> f64 {
        self.track
            .as_ref()
            .map_or(f64::from(self.output_rate), |t| f64::from(t.sample_rate()))
    }

    fn rate_ratio(&self) -> f64 {
        self.source_rate() / f64::from(self.output_rate)
    }

    fn clamp(&self, frames: f64) -> f64 {
        let end = self.track.as_ref().map_or(0.0, |t| t.frames() as f64);
        frames.min(end)
    }

    /// The playhead is at the track's end.
    pub fn at_end(&self) -> bool {
        self.track
            .as_ref()
            .is_some_and(|t| self.position >= t.frames() as f64)
    }
}

/// The output slot layer `slot` of `process_layers` plays: for a growing
/// material the stems come first and the mix last (layer 0 inside).
fn growing_slot(growing: bool, slot: usize) -> usize {
    match (growing, slot) {
        (false, l) => l,
        (true, STEMS) => 0,
        (true, l) => l + 1,
    }
}

#[cfg(test)]
#[inline]
fn interpolate(layers: Layers<'_>, layer: usize, pos: f64) -> [f32; 2] {
    let base = pos.floor();
    let frac = (pos - base) as f32;
    let index = base as isize;
    let points = [-1, 0, 1, 2].map(|offset| layers.frame(layer, index + offset));
    std::array::from_fn(|ch| {
        let [y0, y1, y2, y3] = points.map(|p| p[ch]);
        let cubic = -0.5 * y0 + 1.5 * y1 - 1.5 * y2 + 0.5 * y3;
        let quadratic = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
        let linear = -0.5 * y0 + 0.5 * y2;
        ((cubic * frac + quadratic) * frac + linear) * frac + y1
    })
}

#[cfg(test)]
mod tests;
