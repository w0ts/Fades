use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, SampleFormat, StreamConfig, SupportedBufferSize};
use fades_deck::Deck;
pub use fades_deck::{
    Command as DeckCommand, CueKind, CueLanding, CueMove, DeckState, FineKeylock, FreezeView, Grid,
    GridSummary, GrowingStems, GrowingTrack, HOTCUES, HotcuePoint, Keylock, KeylockEngine,
    KeylockRange, LoopEdge, LoopRange, MAX_KEY_ADJUST, MAX_TEMPO, MIN_TEMPO, Material, STEMS,
    StemBlock, Stems, Track, activity,
    freeze::{SLICE_SIZES, SLICES},
    growing::BLOCK as STEM_BLOCK,
    handover, prepare,
    streamed::{self, Counters as StreamCounters, Streamed},
    wrap_phase,
};
use fades_dsp::finite::{Place, keep};
use fades_fx::Rack;
pub use fades_fx::mixer_fx::{DEFAULT_SLOTS as MIXER_FX_SLOTS, MixerFx};
pub use fades_fx::{
    CHANNELS as FX_CHANNELS, Command as FxCommand, DrumMachine, EffectInfo, EffectKind,
    Mode as FxMode, PATTERN_KNOBS, RackState, Routing as FxRouting, SLOTS as FX_SLOTS,
    UNITS as FX_UNITS, create as create_effect, pad_fx, pad_host, pattern as fx_pattern,
};
use fades_mixer::Mixer;
pub use fades_mixer::stem_master::{
    BUS_DEFAULT_AMOUNT, CompressorSettings, StemLimiterSettings, StemMaster, StemMasterSettings,
};
pub use fades_mixer::stem_strip::StemControls;
use fades_mixer::stem_strip::StemStrip;
pub use fades_mixer::transparent_limiter::EPS as LIMITER_OFFSET;
pub use fades_mixer::{
    Assign, Band, ChannelState, Command as MixerCommand, DEFAULT_HEADROOM_DB, Dynamics, EqModel,
    FilterModel, FilterSetting, LimiterModel, MixerState, crossfader_gains, eq_gain, fader_gain,
    filter_setting,
};
pub use fades_sampler::{
    Behaviour as SampleBehaviour, CELLS as SAMPLE_CELLS, CellAudio, CellParams, CellState,
    Command as SampleCommand, PAGES as SAMPLE_PAGES, PlayType, PlayerState, QUANTIZE_BEATS,
    SIZE_STEPS as SAMPLE_SIZE_STEPS, SLOTS as SAMPLE_SLOTS, SampleDeck, SampleState, SlotState,
    TriggerType, size_factor as sample_size_factor,
};
mod beat_clicks;
pub mod box_input;
pub mod callback_ring;
#[cfg(test)]
mod channel_balance_tests;
mod channel_schedule;
mod channel_workers;
pub mod dn2_deck;
pub mod dn2_lead;
pub mod dn2_watch;
mod heard;
pub mod input;
mod input_demand;
pub use input_demand::{InputsDone, InputsJob};
pub mod input_meter;
pub mod journal;
mod lane;
pub use lane::{FreshSound, LANE_CAPACITY, Lane, LaneEntry, LaneMarks, LaneWriter, lane};
pub mod live_tap;
mod load_fade;
pub mod load_hist;
pub mod loop_recorder;
mod low_rate;
mod metronome;
mod outside;
pub use outside::{ClockMove, DriveMove, Outside, OutsideMove, ReplayMove};
mod midi_clock;
mod prepare_link;
mod preview_out;
pub use prepare_link::PrepareTimes;
mod record;
mod sched_ffi;
mod session_buffer;
mod shadow_return;
pub use shadow_return::ShadowReturn;
mod silent_start;
mod stream_guard;
mod stream_life;
pub mod takeover;
pub mod timecode;
mod warm_up;
mod worker_times;
mod workgroup;
pub use workgroup::{ENV as AUDIO_WORKGROUP_ENV, set_audio_workgroup};
mod workgroup_ffi;
use beat_clicks::BeatClicks;
pub use beat_clicks::ClickSound;
pub use channel_workers::{ChannelThreads, OneThread};
use channel_workers::{ChannelWorkers, Channels, Source};
use fades_sync::Sync;
pub use fades_sync::midi_clock::MAX_SLIDE as MIDI_CLOCK_MAX_SLIDE;
use fades_sync::midi_clock::{ClockSender, StartAt};
use fades_sync::midi_clock_in::ClockReceiver;
pub use fades_sync::{
    ClockCause, Command as SyncCommand, DEFAULT_CLOCK_BPM, MAX_CLOCK_BPM, MIN_CLOCK_BPM, SyncState,
};
use metronome::Metronome;
pub use midi_clock::{
    ClockInput, ClockMessage, MidiClockFeed, MidiClockInFeed, MidiClockSink, MidiClockTap,
    midi_clock_input, midi_clock_tap, promote_clock_thread,
};
pub use record::{RecordFeed, RecordTap, record_tap};
pub use silent_start::{SilentStart, counts_as_playing};
pub use stream_guard::in_audio_render;

/// The player decks (A to D).
pub const DECKS: usize = 4;
/// The Track Editor's deck: a slot after the player decks, with a channel of
/// its own (fader, CUE, sync, master) but no FX, never in a layout or on a
/// controller.
pub const EDITOR: usize = DECKS;
/// Every deck the engine plays: the player decks and the editor's.
pub const SLOTS: usize = DECKS + 1;
// The sync engine follows as many decks as the engine plays.
const _: () = assert!(SLOTS == fades_sync::MAX_DECKS);
pub const DEFAULT_BUFFER_FRAMES: u32 = 256;

const COMMAND_CAPACITY: usize = 1024;
/// Room for what a full command queue can retire (a deck lets go of a track
/// and a tempo map at most per command) and more: a full garbage queue
/// would free on the audio thread.
const GARBAGE_CAPACITY: usize = 2 * COMMAND_CAPACITY + 64;
const MAX_BLOCK_FRAMES: usize = 4096;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no audio output device available")]
    NoDevice,
    #[error("output device {0:?} not found")]
    DeviceNotFound(String),
    #[error("device only offers {0} samples; f32 output is required")]
    UnsupportedFormat(SampleFormat),
    #[error("audio backend error: {0}")]
    Backend(#[from] cpal::Error),
    #[error("the device cannot run at {0} Hz")]
    RateUnavailable(u32),
    #[error("the audio render failed")]
    RenderFailed,
    /// The device reports no rate or no channels: it is still changing (a
    /// route that just moved reads 0 Hz). Tried again later.
    #[error("the audio device is not ready (it reports {rate} Hz, {channels} channels)")]
    NotReady { rate: u32, channels: u16 },
}

#[derive(Debug, Clone, Default)]
pub struct Config {
    pub device: Option<String>,
    pub buffer_frames: Option<u32>,
    pub sample_rate: Option<u32>,
    pub monitor: Option<(u16, u16)>,
    /// The channels of the main mix; none: the first pair.
    pub main: Option<(u16, u16)>,
    /// Whether `Engine::start` opens the device's inputs; from then on
    /// `Engine::want_inputs` decides.
    pub inputs: bool,
    /// Told `true` before the inputs are counted or opened, and whether they
    /// are wanted before the output opens and after they close (the iPad's
    /// audio session: play only, or play and record). Runs on the thread
    /// that opens the streams.
    pub input_session: Option<fn(bool)>,
    /// Sets the device's buffer itself instead of through the audio
    /// library, which holds the iPad's to 256 frames and more: asked for
    /// frames at a rate, the frames the device gives. Runs on the thread
    /// that opens the streams, before the output opens.
    pub session_buffer: Option<fn(u32, u32) -> u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RecordSource {
    #[default]
    Master,
    Input(Option<(u16, u16)>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Outputs {
    #[default]
    Internal,
    External(ExternalOutputs),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ExternalOutputs {
    /// Each output's pair of channels; twice the same one is mono.
    pub decks: [Option<(u16, u16)>; DECKS],
    pub preview: Option<(u16, u16)>,
    pub fx_return: Option<(u16, u16)>,
}

fn moving(from: f64, to: f64) -> bool {
    (to - from).abs() > f64::EPSILON
}

#[derive(Debug)]
pub enum Command {
    Deck(usize, DeckCommand),
    /// A deck's keylock engine (`Controller::keylock_command`).
    Keylock(usize, Keylock),
    Preview(DeckCommand),
    Mixer(MixerCommand),
    Sync(SyncCommand),
    Fx(FxCommand),
    DeckTick(usize, bool),
    MasterTick(bool),
    RecordTap(Option<RecordTap>),
    /// A second copy of the master as heard, for the live key readout (the
    /// old one goes to be freed).
    KeyTap(Option<RecordTap>),
    Stem(usize, StemCommand),
    LinkTimeline(Option<fades_link::Timeline>),
    LiveInput(usize, Option<(u16, u16)>),
    /// A DN2 deck on a channel, or none (the old one goes to be freed and
    /// lets the DN2 go).
    Dn2(usize, Option<Box<dn2_deck::Dn2Deck>>),
    /// A DN2 deck's play: its sequencer starts on the master clock's next
    /// bar, or stops.
    Dn2Play(usize, bool),
    /// A playing DN2 deck's box starts its pattern again from the top on
    /// the master clock's next bar line at least 200 ms away, announced
    /// ahead so it lands on it (a resync); nothing while it is stopped.
    Dn2Resync(usize),
    /// A DN2 deck's settings: safety, tight starts, shift, routes.
    Dn2Tune(usize, dn2_deck::Tuning),
    /// A live input deck's trim, as a gain (1 is unity); it ramps there
    /// (`live_tap::GainRamp`).
    LiveGain(usize, f32),
    /// The inputs the external mixer's effect send comes in on, left and
    /// right; twice the same one is mono.
    SendInput(Option<(u16, u16)>),
    /// The device inputs' feed goes in, or comes off (`None`): the one
    /// replaced goes to be freed (`Engine::want_inputs`).
    Input(Option<Box<input::InputFeed>>),
    RecordSource(RecordSource),
    LoopRecorder(loop_recorder::Command),
    Outputs(Outputs),
    LoopRecorderCopy(Box<loop_recorder::LoopCopy>),
    MidiClock(MidiClockCommand),
    SampleDeck(usize, SampleDeckCommand),
    /// The editor deck's click on its grid's beats, and its sound; `None`
    /// is off.
    EditorClick(Option<ClickSound>),
    /// Puts a player deck under a timecode record's control, or takes it
    /// off (`None`); the one replaced goes to be freed. A timecode deck
    /// turns the channel's live input off, and a live input turns the
    /// timecode off: a deck is one or the other.
    Timecode(usize, Option<Box<timecode::TimecodeDeck>>),
    /// A timecode deck's mode, lost-signal choice and margin.
    TimecodeSettings(usize, timecode::DeckTimecode),
    /// The DVS log's tap goes in, or comes off (`None`); the one replaced
    /// goes to be freed (`timecode::log`).
    DvsLog(Option<Box<timecode::log::DvsTap>>),
    /// A second engine rendered inside each callback, its sound dropped: the
    /// device test's decks (`device_test`), built and driven from outside
    /// through its own controller, so the callback's load is the real one
    /// with the load of the test added, and nothing the person has set or
    /// loaded is touched. `None` takes it away; the one replaced goes to be
    /// freed.
    Shadow(Option<Box<Renderer>>),
    /// A set recording's journal goes in, or comes off (`None`); the one
    /// replaced goes to be freed (`journal`).
    Journal(Option<Box<journal::Journal>>),
    /// The noise of the mixer FX and the sample decks' random picks start
    /// again from this seed: a set recording and its playback start alike.
    Reseed(u32),
    /// A set's playback lane goes in, or comes off (`None`): the one
    /// replaced goes to be freed (`lane`).
    Lane(Option<Box<Lane>>),
    /// A set's playback plays what came from outside when it was recorded
    /// (a record's drive, an outside clock): only ever in a lane.
    Replay(ReplayMove),
    /// The User took this control of a set's playback over: the set's
    /// moves for it are left aside from here (`takeover`).
    Take(takeover::Key),
    /// The control goes back to the set's playback.
    GiveBack(takeover::Key),
}

#[derive(Debug)]
pub enum SampleDeckCommand {
    Install(Box<SampleDeck>),
    Remove,
    Deck(SampleCommand),
}

#[derive(Debug)]
pub enum MidiClockCommand {
    Tap(Option<MidiClockTap>),
    Send(bool),
    Resync,
    OffsetMs(f64),
    Input(Option<MidiClockInFeed>),
}

#[derive(Debug)]
pub enum StemCommand {
    Controls(usize, StemControls),
    Mastering(Option<Box<StemMaster>>),
}

#[derive(Debug)]
pub enum Garbage {
    Material(Material),
    /// A deck's tempo map (`Deck::take_retired_grid`).
    Grid(Grid),
    Keylock(FineKeylock),
    Effects(fades_fx::Retired),
    RecordTap(RecordTap),
    StemMaster(Box<StemMaster>),
    MidiClockTap(MidiClockTap),
    MidiClockInput(MidiClockInFeed),
    SampleDeck(Box<SampleDeck>),
    /// A DN2 deck taken off (its ring mapping and buffers).
    Dn2(Box<dn2_deck::Dn2Deck>),
    LoopCopy(Box<loop_recorder::LoopCopy>),
    /// A timecode deck taken off (it holds its record's table).
    Timecode(Box<timecode::TimecodeDeck>),
    /// The DVS log's tap taken off.
    DvsLog(Box<timecode::log::DvsTap>),
    /// The shadow engine taken off (`Command::Shadow`): its worker threads
    /// stop when it is dropped.
    Shadow(Box<Renderer>),
    /// The way back of a shadow engine that went back to whoever handed it
    /// over (`Renderer::shadow_return`), now empty.
    ShadowWay(rtrb::Producer<Box<Renderer>>),
    /// A set recording's journal taken off.
    Journal(Box<journal::Journal>),
    /// A set's playback lane taken off, with what it still held.
    Lane(Box<Lane>),
    /// The inputs' feed taken off (`Command::Input`).
    Input(Box<input::InputFeed>),
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct EngineState {
    /// The player decks, then the editor's (`EDITOR`).
    pub decks: [DeckState; SLOTS],
    pub preview: DeckState,
    pub mixer: MixerState,
    /// Each channel's stems' levels, before their volumes.
    pub stem_peaks: [[f32; STEMS]; SLOTS],
    pub sync: SyncState,
    pub fx: RackState,
    pub ticks: [bool; DECKS],
    pub master_tick: bool,
    pub record_dropped: u32,
    pub midi_clock_running: bool,
    /// Playback started while nothing played.
    pub silent_start: SilentStart,
    pub sample_deck: [Option<SampleState>; DECKS],
    pub loop_recorder: loop_recorder::LoopRecorderState,
    /// Link host time (µs) at which `sync.clock_beat` is heard; `None` without Link.
    pub link_clock_us: Option<i64>,
    /// The editor deck's click (`Command::EditorClick`).
    pub editor_click: Option<ClickSound>,
    /// Each player deck's timecode control, when on.
    pub timecode: [Option<timecode::TimecodeState>; DECKS],
    /// How many commands from the queue the audio thread took (compare
    /// with `CommandSender::sent`: all it was sent is in this state).
    pub applied: u64,
    /// A second engine is rendered inside each callback (`Command::Shadow`).
    pub shadow: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamInfo {
    pub device: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub buffer_frames: Option<u32>,
    pub monitor: Option<(u16, u16)>,
    /// The output channels the main mix leaves on.
    pub main: (u16, u16),
    pub sample_rates: Vec<u32>,
    pub buffer_range: Option<(u32, u32)>,
    pub inputs: u16,
    /// The device's own rate while it runs below the engine's (headphones in
    /// a call): the output is converted to it.
    pub low_rate: Option<u32>,
}

impl StreamInfo {
    pub fn buffer_latency(&self) -> Option<Duration> {
        self.buffer_frames
            .map(|f| Duration::from_secs_f64(f64::from(f) / f64::from(self.sample_rate)))
    }
}

#[derive(Debug, Default)]
pub struct Stats {
    callbacks: AtomicU64,
    xruns: AtomicU64,
    overruns: AtomicU64,
    max_callback_ns: AtomicU64,
    output_latency_ns: AtomicU64,
    load_permille: AtomicU64,
    stalls: AtomicU64,
    last_stall_ns: AtomicU64,
    /// The slowest callback since a reader last took it (`StatsReader::take_worst`).
    window_max_ns: AtomicU64,
    /// How the callbacks' load was spread, ever (`StatsReader::histogram`).
    hist: load_hist::AtomicLoadHist,
    /// Each channel's DN2 deck's own latency, ns; 0 = no DN2 deck there
    /// (`Controller::dn2_latency`).
    dn2_latency_ns: [AtomicU64; SLOTS],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StatsSnapshot {
    pub callbacks: u64,
    pub xruns: u64,
    pub overruns: u64,
    pub max_callback: Duration,
    pub output_latency: Duration,
    pub load_permille: u64,
    /// Times the device stopped calling for audio for a while (`STALL`).
    pub stalls: u64,
    /// How long the latest of them lasted.
    pub last_stall: Duration,
}

/// A reader of the engine's statistics that can go to another thread (the
/// device test reads the real callback's numbers through it).
#[derive(Debug, Clone)]
pub struct StatsReader(Arc<Stats>);

impl StatsReader {
    pub fn snapshot(&self) -> StatsSnapshot {
        self.0.snapshot()
    }

    /// How the callbacks' load was spread, since the engine started: take
    /// two and look at the difference (`LoadHistogram::since`).
    pub fn histogram(&self) -> load_hist::LoadHistogram {
        self.0.hist.snapshot()
    }

    /// The slowest callback since [`StatsReader::take_worst`] was last
    /// called, which it leaves as it is.
    pub fn peek_worst(&self) -> Duration {
        Duration::from_nanos(self.0.window_max_ns.load(Ordering::Relaxed))
    }

    /// The slowest callback since this was last called.
    pub fn take_worst(&self) -> Duration {
        Duration::from_nanos(self.0.window_max_ns.swap(0, Ordering::Relaxed))
    }
}

impl Stats {
    pub fn snapshot(&self) -> StatsSnapshot {
        StatsSnapshot {
            callbacks: self.callbacks.load(Ordering::Relaxed),
            xruns: self.xruns.load(Ordering::Relaxed),
            overruns: self.overruns.load(Ordering::Relaxed),
            max_callback: Duration::from_nanos(self.max_callback_ns.load(Ordering::Relaxed)),
            output_latency: Duration::from_nanos(self.output_latency_ns.load(Ordering::Relaxed)),
            load_permille: self.load_permille.load(Ordering::Relaxed),
            stalls: self.stalls.load(Ordering::Relaxed),
            last_stall: Duration::from_nanos(self.last_stall_ns.load(Ordering::Relaxed)),
        }
    }
}

/// The main output counts as free below this (-60 dB): what is left of an
/// effect's tail does not keep the preview away.
const MAIN_FREE: f32 = 0.001;

#[derive(Debug)]
pub struct Renderer {
    decks: [Deck; SLOTS],
    preview: Deck,
    preview_out: preview_out::PreviewOut,
    mixer: Mixer,
    sync: Sync,
    fx: Rack,
    commands: rtrb::Consumer<Command>,
    garbage: rtrb::Producer<Garbage>,
    state: triple_buffer::Input<EngineState>,
    stats: Arc<Stats>,
    sample_rate: u32,
    deck_buffers: [Box<[f32]>; SLOTS],
    master: Box<[f32]>,
    cue: Box<[f32]>,
    send_bus: Box<[f32]>,
    send_dry: Box<[f32]>,
    ticks: [bool; SLOTS],
    deck_clicks: [Metronome; SLOTS],
    master_tick: bool,
    master_click: Metronome,
    editor_clicks: BeatClicks,
    record: Option<RecordTap>,
    record_dropped: u32,
    key_tap: Option<RecordTap>,
    stem_strips: [StemStrip; SLOTS],
    stem_masters: [Option<Box<StemMaster>>; SLOTS],
    /// Renders the channels' decks side by side.
    channel_workers: ChannelWorkers,
    midi_clock: ClockSender,
    silence: silent_start::SilenceWatch,
    silent_start: SilentStart,
    /// The clock's beat of the last block and the beat the MIDI clock was
    /// sent at, to carry on when the clock stands still.
    midi_beat: Option<(f64, f64)>,
    /// When the blocks are heard, which is when their MIDI clock messages
    /// go out, and that time for the last block.
    midi_heard: heard::HeardClock,
    midi_at: Instant,
    midi_clock_tap: Option<MidiClockTap>,
    midi_clock_in: ClockReceiver,
    midi_clock_input: Option<MidiClockInFeed>,
    sample_deck: [Option<Box<SampleDeck>>; SLOTS],
    block_start: Instant,
    /// When the last callback started (`note_stall`).
    last_callback: Option<Instant>,
    epoch: Instant,
    link_timeline: Option<fades_link::Timeline>,
    link_clock_us: Option<i64>,
    output_latency_us: i64,
    input: Option<Box<input::InputFeed>>,
    live: [Option<(u16, u16)>; SLOTS],
    dn2: [Option<Box<dn2_deck::Dn2Deck>>; SLOTS],
    live_taps: live_tap::Taps,
    send_input: Option<(u16, u16)>,
    record_source: RecordSource,
    loop_recorder: loop_recorder::LoopRecorder,
    loop_source: Box<[f32]>,
    outputs: Outputs,
    fx_return: Box<[f32]>,
    /// A load waiting for its deck to fade out (`load_fade`), and the
    /// frames it has waited.
    held: Option<Command>,
    held_frames: usize,
    /// The player decks under a timecode record's control.
    timecode: [Option<Box<timecode::TimecodeDeck>>; DECKS],
    /// The DVS log's tap, while the log is on (`timecode::log`).
    dvs: Option<Box<timecode::log::DvsTap>>,
    /// The device test's engine, rendered after this one's blocks with its
    /// sound dropped (`Command::Shadow`).
    shadow: Option<Box<Renderer>>,
    /// This engine is a shadow in another's callback (`Command::Shadow`).
    is_shadow: bool,
    /// Where this engine goes once taken off as a shadow
    /// (`Renderer::shadow_return`); none: the garbage queue.
    shadow_home: Option<rtrb::Producer<Box<Renderer>>>,
    shadow_out: Box<[f32]>,
    /// The output channels of the main mix (`set_main_channels`).
    main_pair: (usize, usize),
    /// The Diagnose recorder's ring (`callback_ring`), shared with the
    /// controller; whether the switch is on, and this callback's channels'
    /// part, in ns. A shadow writes no record of its own: it times its
    /// channels, and the engine it renders in records them as its nested
    /// part, with the time the shadow took in that callback (`nested_ns`).
    ring: Arc<callback_ring::CallbackRing>,
    diagnosing: bool,
    channels_ns: u32,
    nested_ns: u32,
    /// Prepares the player decks' keylock starts off the audio thread
    /// (`prepare_link`); without it they start in place.
    prepare: Option<prepare_link::PrepareLink>,
    /// The frames rendered since the renderer was built: the clock a set
    /// recording stamps its moves with.
    frames: u64,
    /// The commands carried out, ever (the writers number them the same way).
    applied: u64,
    /// The count the journal was last told.
    journaled: u64,
    /// The renderer's frame the block being rendered starts at.
    block_frame: u64,
    /// Records' drives and the outside clock, written and replayed.
    outside: outside::OutsideState,
    journal: Option<Box<journal::Journal>>,
    /// The frame the journal's next checkpoint is due at.
    next_checkpoint: u64,
    /// A set playing back (`lane`).
    lane: Option<Box<Lane>>,
}

/// The writing end of the engine's one command queue, shared: the
/// interface thread and the controller router push into the same queue, so
/// the audio thread takes every command in one order (a value never lands
/// before an older one). The lock is the writers' only: the audio thread
/// pops without it. Each command pushed is numbered (the audio thread
/// counts them the same way); while a set recording captures, each also
/// goes to its tap (`journal`).
#[derive(Debug, Clone)]
pub struct CommandSender(Arc<Mutex<Writer>>);

#[derive(Debug)]
struct Writer {
    queue: rtrb::Producer<Command>,
    /// How many commands were pushed, ever.
    sent: u64,
    tap: Option<journal::Tap>,
    /// While a set plays: the controls taken over. A gesture on one not
    /// taken yet goes in behind a `Command::Take` for it.
    takeover: Option<Arc<takeover::Mask>>,
}

impl Writer {
    #[allow(clippy::result_large_err)] // reason: the command goes back to its sender
    fn push(
        &mut self,
        origin: journal::Origin,
        command: Command,
        note: u64,
    ) -> Result<(), Command> {
        if origin == journal::Origin::Gesture
            && let Some(mask) = &self.takeover
            && let Some(key) = takeover::key_of(&command)
            && !mask.taken(key)
        {
            if self.queue.slots() < 2 {
                return Err(command);
            }
            self.push_one(origin, Command::Take(key), 0)?;
        }
        self.push_one(origin, command, note)
    }

    #[allow(clippy::result_large_err)] // reason: the command goes back to its sender
    fn push_one(
        &mut self,
        origin: journal::Origin,
        command: Command,
        note: u64,
    ) -> Result<(), Command> {
        let event = self.tap.as_ref().and_then(|_| journal::project(&command));
        self.queue.push(command).map_err(|e| match e {
            rtrb::PushError::Full(command) => command,
        })?;
        self.sent += 1;
        if let Some(tap) = &mut self.tap {
            tap.push(journal::Sent {
                seq: self.sent,
                origin,
                event,
                note,
            });
        }
        Ok(())
    }
}

impl CommandSender {
    fn new(queue: rtrb::Producer<Command>) -> Self {
        Self(Arc::new(Mutex::new(Writer {
            queue,
            sent: 0,
            tap: None,
            takeover: None,
        })))
    }

    /// While a set plays, the controls taken over (`None` once it ended):
    /// the User's gestures take what they move.
    pub fn set_takeover(&self, mask: Option<Arc<takeover::Mask>>) {
        self.writer().takeover = mask;
    }

    fn writer(&self) -> std::sync::MutexGuard<'_, Writer> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// How many commands were sent, ever (see `EngineState::applied`).
    pub fn sent(&self) -> u64 {
        self.writer().sent
    }

    /// Sends `command` as the app's own ([`journal::Origin::App`]).
    #[allow(clippy::result_large_err)]
    pub fn send(&self, command: Command) -> Result<(), Command> {
        self.send_from(journal::Origin::App, command)
    }

    /// Sends `command`, from `origin`.
    #[allow(clippy::result_large_err)] // reason: a refused command goes back whole to its sender
    pub fn send_from(&self, origin: journal::Origin, command: Command) -> Result<(), Command> {
        self.writer().push(origin, command, 0)
    }

    /// `send_from` with a note the set recording keeps beside the move
    /// (which track a load was: the recording's own number for it).
    #[allow(clippy::result_large_err)] // reason: a refused command goes back whole to its sender
    pub fn send_noted(
        &self,
        origin: journal::Origin,
        command: Command,
        note: u64,
    ) -> Result<(), Command> {
        self.writer().push(origin, command, note)
    }

    /// Pushes all of `commands` together, or none of them when the queue
    /// lacks the room; returns whether they went.
    pub fn send_all(&self, commands: Vec<Command>) -> bool {
        self.send_all_from(journal::Origin::App, commands)
    }

    /// `send_all`, from `origin`.
    pub fn send_all_from(&self, origin: journal::Origin, commands: Vec<Command>) -> bool {
        let mut writer = self.writer();
        // A gesture may go in behind a take.
        let room = if writer.takeover.is_some() { 2 } else { 1 };
        if writer.queue.slots() < room * commands.len() {
            return false;
        }
        for command in commands {
            if writer.push(origin, command, 0).is_err() {
                return false;
            }
        }
        true
    }

    /// How many more commands the queue takes now.
    pub fn free_slots(&self) -> usize {
        self.writer().queue.slots()
    }

    /// Whether `other` writes into the same queue.
    pub fn same_queue(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// Sends `journal` (a `Command::Journal`) and opens `tap` behind it, in
    /// one step under the lock.
    /// `then`, when given, goes right behind, the recording's first move.
    fn open_tap(
        &self,
        journal: Command,
        tap: journal::Tap,
        then: Option<Command>,
    ) -> Result<(), journal::CaptureError> {
        let mut writer = self.writer();
        if writer.tap.is_some() {
            return Err(journal::CaptureError::Running);
        }
        if writer.queue.slots() < 2 {
            return Err(journal::CaptureError::QueueFull);
        }
        writer
            .push(journal::Origin::App, journal, 0)
            .map_err(|_| journal::CaptureError::QueueFull)?;
        writer.tap = Some(tap);
        if let Some(then) = then {
            // Room was checked above.
            drop(writer.push(journal::Origin::App, then, 0));
        }
        Ok(())
    }

    /// Closes the tap and sends `journal` (a `Command::Journal(None)`)
    /// behind the last command numbered, in one step.
    fn close_tap(&self, journal: Command) -> Result<(), journal::CaptureError> {
        let mut writer = self.writer();
        let tap = writer.tap.take();
        if let Err(back) = writer.push(journal::Origin::App, journal, 0) {
            drop(back);
            writer.tap = tap;
            return Err(journal::CaptureError::QueueFull);
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct Controller {
    commands: CommandSender,
    sample_rate: u32,
    /// The keylock engine last asked for on each deck.
    keylock: [Option<KeylockEngine>; SLOTS],
    garbage: rtrb::Consumer<Garbage>,
    state: triple_buffer::Output<EngineState>,
    stats: Arc<Stats>,
    loop_copy: Option<Box<loop_recorder::LoopCopy>>,
    live_taps: live_tap::TapReaders,
    ring: Arc<callback_ring::CallbackRing>,
}

pub fn channel(sample_rate: u32) -> (Renderer, Controller) {
    channel_for_device(sample_rate, DEFAULT_BUFFER_FRAMES)
}

/// `channel` for a device calling back every `period_frames` frames: one
/// worker per channel beyond the audio thread's as the cores allow.
pub fn channel_for_device(sample_rate: u32, period_frames: u32) -> (Renderer, Controller) {
    let plan = ChannelWorkers::plan_for();
    build(
        sample_rate,
        ChannelWorkers::planned(sample_rate, plan, period_frames),
    )
}

/// `channel`, with `workers` threads rendering channels beside the audio
/// thread (`channel` starts one per channel beyond the audio thread's, as
/// the cores allow). For tests and measures.
pub fn channel_with_workers(sample_rate: u32, workers: usize) -> (Renderer, Controller) {
    channel_with_period(sample_rate, workers, DEFAULT_BUFFER_FRAMES)
}

/// `channel_with_workers` for a device that calls back every
/// `period_frames` frames: the workers' real-time priority is set for that
/// period.
pub fn channel_with_period(
    sample_rate: u32,
    workers: usize,
    period_frames: u32,
) -> (Renderer, Controller) {
    build(
        sample_rate,
        ChannelWorkers::new(sample_rate, workers, period_frames),
    )
}

/// A channel's deck, with stems. Light keylock: each layer's
/// once-per-interval work gets its own place in the interval.
fn player_deck(sample_rate: u32, stagger: &Arc<fades_deck::StaggerGroup>) -> Deck {
    let mut deck = Deck::with_stems(sample_rate);
    deck.stagger_keylock(Some(stagger));
    deck
}

fn build(sample_rate: u32, channel_workers: ChannelWorkers) -> (Renderer, Controller) {
    let (cmd_tx, cmd_rx) = rtrb::RingBuffer::new(COMMAND_CAPACITY);
    let (gc_tx, gc_rx) = rtrb::RingBuffer::new(GARBAGE_CAPACITY);
    let (state_in, state_out) = triple_buffer::TripleBuffer::new(&EngineState::default()).split();
    let stats = Arc::new(Stats::default());
    let ring = Arc::new(callback_ring::CallbackRing::new(sample_rate));
    let buffer = || vec![0.0f32; MAX_BLOCK_FRAMES * 2].into_boxed_slice();
    let (live_taps, live_readers) = live_tap::taps(sample_rate);
    let stagger = fades_deck::StaggerGroup::new();
    let renderer = Renderer {
        decks: std::array::from_fn(|_| player_deck(sample_rate, &stagger)),
        preview: Deck::new(sample_rate),
        preview_out: preview_out::PreviewOut::new(buffer()),
        mixer: Mixer::new(sample_rate),
        sync: Sync::default(),
        fx: Rack::new(sample_rate),
        commands: cmd_rx,
        garbage: gc_tx,
        state: state_in,
        stats: Arc::clone(&stats),
        sample_rate,
        deck_buffers: std::array::from_fn(|_| buffer()),
        master: buffer(),
        cue: buffer(),
        send_bus: buffer(),
        send_dry: buffer(),
        ticks: [false; SLOTS],
        deck_clicks: std::array::from_fn(|_| Metronome::new(sample_rate)),
        master_tick: false,
        master_click: Metronome::new(sample_rate),
        editor_clicks: BeatClicks::new(sample_rate),
        record: None,
        record_dropped: 0,
        key_tap: None,
        stem_strips: std::array::from_fn(|_| StemStrip::new(f64::from(sample_rate))),
        stem_masters: std::array::from_fn(|_| None),
        channel_workers,
        midi_clock: ClockSender::default(),
        silence: silent_start::SilenceWatch::default(),
        silent_start: SilentStart::default(),
        midi_beat: None,
        midi_heard: heard::HeardClock::default(),
        midi_at: Instant::now(),
        midi_clock_tap: None,
        midi_clock_in: ClockReceiver::default(),
        midi_clock_input: None,
        sample_deck: std::array::from_fn(|_| None),
        block_start: Instant::now(),
        last_callback: None,
        link_timeline: None,
        link_clock_us: None,
        output_latency_us: 0,
        input: None,
        live: [None; SLOTS],
        dn2: std::array::from_fn(|_| None),
        live_taps,
        send_input: None,
        record_source: RecordSource::Master,
        loop_recorder: loop_recorder::LoopRecorder::new(sample_rate),
        loop_source: buffer(),
        epoch: Instant::now(),
        outputs: Outputs::Internal,
        fx_return: buffer(),
        held: None,
        held_frames: 0,
        timecode: std::array::from_fn(|_| None),
        dvs: None,
        shadow: None,
        is_shadow: false,
        shadow_home: None,
        shadow_out: buffer(),
        main_pair: (0, 1),
        ring: Arc::clone(&ring),
        diagnosing: false,
        channels_ns: 0,
        nested_ns: 0,
        prepare: None,
        frames: 0,
        applied: 0,
        journaled: 0,
        block_frame: 0,
        outside: outside::OutsideState::default(),
        journal: None,
        next_checkpoint: 0,
        lane: None,
    };
    let controller = Controller {
        commands: CommandSender::new(cmd_tx),
        sample_rate,
        keylock: [Some(KeylockEngine::Light); SLOTS],
        garbage: gc_rx,
        state: state_out,
        stats,
        loop_copy: None,
        live_taps: live_readers,
        ring,
    };
    (renderer, controller)
}

impl Renderer {
    /// Puts the main mix on output channels `l` and `r` of the device (the
    /// first pair until told); a pair the device does not have plays on the
    /// first.
    pub fn set_main_channels(&mut self, (l, r): (usize, usize)) {
        self.main_pair = (l, r);
    }

    /// The player decks' keylock starts are prepared between blocks, on
    /// the thread that renders (offline renders, tests: deterministic).
    /// Allocates: not on the audio thread.
    pub fn prepare_inline(&mut self) {
        self.attach_preparer(prepare_link::PrepareLink::inline(self.sample_rate));
    }

    /// The player decks' keylock starts are prepared on a thread of the
    /// engine's own. Allocates and spawns: not on the audio thread.
    pub fn prepare_off_thread(&mut self) -> std::io::Result<()> {
        let link = prepare_link::PrepareLink::off_thread(self.sample_rate)?;
        self.attach_preparer(link);
        Ok(())
    }

    fn attach_preparer(&mut self, link: prepare_link::PrepareLink) {
        for deck in &mut self.decks {
            deck.prepare_starts(true);
        }
        for deck in self.sample_deck.iter_mut().flatten() {
            deck.prepare_starts(true);
        }
        self.prepare = Some(link);
    }

    /// The preparer's slowest recent start, in ns (0: none, or no
    /// preparer), for `engine` on a track or on stems.
    pub fn prepare_worst_ns(&self, engine: KeylockEngine, stems: bool) -> u64 {
        self.prepare_times()
            .map_or(0, |t| t.worst_ns(engine, stems))
    }

    /// Prepared keylock starts this engine's decks and sample players took,
    /// and starts they made in place while the preparer served them (a set
    /// late or stale). A sample deck takes its counts away with it.
    pub fn prepare_counts(&self) -> (u64, u64) {
        let players = self
            .sample_deck
            .iter()
            .flatten()
            .flat_map(|d| (0..SAMPLE_SLOTS).filter_map(|s| d.player(s)));
        self.decks
            .iter()
            .chain(players)
            .map(Deck::prepare_counts)
            .fold((0, 0), |(t, f), (dt, df)| (t + dt, f + df))
    }

    /// The preparer's measured times (and the blocks a start lands after),
    /// to read from another thread once the renderer is in the stream;
    /// none without a preparer.
    pub fn prepare_times(&self) -> Option<PrepareTimes> {
        self.prepare.as_ref().map(prepare_link::PrepareLink::times)
    }

    pub fn render(&mut self, out: &mut [f32], channels: usize, monitor: Option<(usize, usize)>) {
        let started = Instant::now();
        // The one load the Diagnose switch costs when it is off.
        self.diagnosing = callback_ring::enabled();
        self.nested_ns = 0;
        if !self.channel_workers.whole() {
            if !self.channels_home() {
                self.play_silence(out, channels, started);
                return;
            }
            self.channel_workers.raise_failure();
        }
        self.take_commands(false);
        self.take_lane(0);
        if channels == 0 {
            return;
        }
        let mut done = 0;
        for block in out.chunks_mut(MAX_BLOCK_FRAMES * channels) {
            if !self.channel_workers.whole() {
                // A channel of the block before is still out.
                block.fill(0.0);
                continue;
            }
            let frames = block.len() / channels;
            self.block_start =
                started + Duration::from_secs_f64(done as f64 / f64::from(self.sample_rate));
            // A set's moves of a later block of this callback (its records'
            // drives) come in at that block.
            if done > 0 {
                self.take_lane(done as u64);
            }
            self.block_frame = self.frames + done as u64;
            done += frames;
            self.render_block(frames);
            self.render_shadow(frames);
            if self.held.is_some() {
                self.held_frames += frames;
            }
            if let Some(lane) = &mut self.lane
                && lane.holding()
            {
                lane.held_frames += frames;
            }
            if let Outputs::External(pairs) = self.outputs {
                self.write_external(block, channels, &pairs);
                continue;
            }
            let monitor = monitor.filter(|&(l, r)| l < channels && r < channels);
            self.preview_without_cue(frames, monitor.is_none());
            let master = &self.master[..2 * frames];
            let cue = &self.cue[..2 * frames];
            let main = if self.main_pair.0 < channels && self.main_pair.1 < channels {
                self.main_pair
            } else {
                (0, 1)
            };
            for (i, frame) in block.chunks_exact_mut(channels).enumerate() {
                frame.fill(0.0);
                let (l, r) = (master[2 * i], master[2 * i + 1]);
                if channels == 1 {
                    frame[0] = l.midpoint(r);
                    continue;
                }
                frame[main.0] = l;
                frame[main.1] = r;
                if let Some((ml, mr)) = monitor {
                    frame[ml] = cue[2 * i];
                    frame[mr] = cue[2 * i + 1];
                }
            }
        }
        self.retire_keylocks();
        if self.channel_workers.whole() {
            self.publish();
        }
        self.frames += done as u64;
        self.note_stall(started, out.len() / channels);
        let took = started.elapsed();
        self.record_timing(took, out.len() / channels);
        if self.diagnosing && !self.is_shadow {
            self.record_callback(&callback_ring::Callback {
                started,
                took,
                frames: out.len() / channels,
            });
        }
    }

    /// Whether every channel is home from the workers, taking back the ones
    /// that came in late. Until then nothing may touch the decks, the
    /// sample decks and the stem strips: spares stand in their places.
    fn channels_home(&mut self) -> bool {
        self.channel_workers.whole()
            || self.channel_workers.take_back(&mut Channels {
                decks: &mut self.decks,
                samples: &mut self.sample_deck,
                strips: &mut self.stem_strips,
            })
    }

    /// A callback while a channel is out: silence, and everything stands
    /// still together (the other decks, the clock, the recording's frames),
    /// so that nothing is out of step when the channel is back. The commands
    /// wait in their queue and the screen keeps the last state.
    fn play_silence(&mut self, out: &mut [f32], channels: usize, started: Instant) {
        out.fill(0.0);
        if channels == 0 {
            return;
        }
        let frames = out.len() / channels;
        self.channel_workers.note_silence(frames);
        self.note_stall(started, frames);
        self.record_timing(started.elapsed(), frames);
    }

    /// This renderer plays in a device's callback from now on: it no longer
    /// waits without end for a channel worker that hangs.
    fn limit_waits(&mut self) {
        self.channel_workers.limit_waits();
    }

    /// Whether a channel is out for good (its worker hangs or died): only a
    /// new engine plays again.
    fn given_up(&self) -> bool {
        self.channel_workers.given_up()
    }

    /// With no cue output the preview goes out on the main one, as long as
    /// no deck plays and nothing else is heard there.
    fn preview_without_cue(&mut self, frames: usize, no_cue: bool) {
        let len = 2 * frames;
        let open = no_cue
            && !self.is_shadow
            && self.preview.state().playing
            && !self.decks.iter().any(|d| d.state().playing)
            && self.master[..len].iter().all(|s| s.abs() < MAIN_FREE);
        self.preview_out.add(
            &mut self.master[..len],
            open,
            fader_gain(self.mixer.state().master_volume),
        );
    }

    /// The device test's engine renders this block too, its sound dropped.
    fn render_shadow(&mut self, frames: usize) {
        if let Some(shadow) = self.shadow.as_deref_mut() {
            shadow.is_shadow = true;
            shadow.channel_workers.wait_like(&self.channel_workers);
            let started = self.diagnosing.then(Instant::now);
            shadow.render(&mut self.shadow_out[..2 * frames], 2, None);
            if let Some(started) = started {
                let took = callback_ring::ns32(started.elapsed());
                self.nested_ns = self.nested_ns.saturating_add(took);
            }
        }
    }

    fn write_external(&self, block: &mut [f32], channels: usize, pairs: &ExternalOutputs) {
        let frames = block.len() / channels;
        let sources = pairs
            .decks
            .iter()
            .zip(&self.deck_buffers)
            .map(|(p, b)| (*p, &b[..2 * frames]))
            .chain([
                (pairs.preview, &self.preview_out.buffer[..2 * frames]),
                // The editor deck has no output of its own: it goes where
                // the preview player goes.
                (pairs.preview, &self.deck_buffers[EDITOR][..2 * frames]),
                (pairs.fx_return, &self.fx_return[..2 * frames]),
            ]);
        block.fill(0.0);
        for (pair, audio) in sources {
            let Some((l, r)) = pair.map(|(l, r)| (usize::from(l), usize::from(r))) else {
                continue;
            };
            if l >= channels || r >= channels {
                continue;
            }
            for (frame, x) in block
                .chunks_exact_mut(channels)
                .zip(audio.as_chunks::<2>().0)
            {
                if l == r {
                    // In mono: one channel, as loud as each of the two.
                    frame[l] += x[0].midpoint(x[1]);
                    continue;
                }
                frame[l] += x[0];
                frame[r] += x[1];
            }
        }
        for x in block.iter_mut() {
            *x = x.clamp(-1.0, 1.0);
        }
    }

    /// Applies the commands waiting while no stream renders (the device is
    /// gone): no sound is made, so a load need not wait for its deck's fade,
    /// and the state is published for the screen. The queue never fills up
    /// and no load is lost. Says whether a command may sound though nothing
    /// plays in the state ([`stirs`]). Does nothing while a channel is
    /// still out with its worker: the commands wait.
    pub fn drain_idle(&mut self) -> bool {
        if !self.channels_home() {
            return false;
        }
        // What an outside clock sent meanwhile is read as it comes, not in
        // one burst by the next stream's first callback.
        self.read_midi_clock();
        let stirred = self.take_commands(true);
        self.retire_keylocks();
        self.publish();
        stirred
    }

    /// Carries out the waiting commands and tells the journal, if one is
    /// in, how many were carried out by this callback's first frame. Says
    /// whether one of them [`stirs`].
    fn take_commands(&mut self, idle: bool) -> bool {
        let stirred = self.drain_commands(idle);
        if self.journaled != self.applied {
            self.journaled = self.applied;
            if let Some(journal) = &mut self.journal {
                journal.push(journal::JournalEntry::Applied {
                    frame: self.frames,
                    through: self.applied,
                });
            }
        }
        if self.journal.is_some() && self.frames >= self.next_checkpoint {
            self.push_checkpoint();
        }
        stirred
    }

    /// The decks and the clock now, to the journal; the next one a second
    /// later.
    fn push_checkpoint(&mut self) {
        let checkpoint = lane::checkpoint(self, self.frames);
        self.next_checkpoint = self.frames + u64::from(self.sample_rate);
        if let Some(journal) = &mut self.journal {
            journal.checkpoint(checkpoint);
        }
    }

    fn reseed(&mut self, seed: u32) {
        self.fx.reseed(seed);
        for (i, deck) in self.sample_deck.iter_mut().enumerate() {
            if let Some(deck) = deck {
                deck.reseed(seed.wrapping_add(i as u32));
            }
        }
    }

    /// Puts a set recording's journal in, or takes it off: each says from
    /// which frame and command it counts.
    fn set_journal(&mut self, journal: Option<Box<journal::Journal>>) {
        let (frame, through) = (self.frames, self.applied);
        if let Some(mut old) = std::mem::replace(&mut self.journal, journal) {
            old.push(journal::JournalEntry::Ended { frame, through });
            drop(self.garbage.push(Garbage::Journal(old)));
        }
        if let Some(new) = &mut self.journal {
            new.push(journal::JournalEntry::Started {
                frame,
                through,
                rate: self.sample_rate,
            });
            self.push_checkpoint();
            self.outside.start_writing();
        }
        if self.journal.is_some() {
            let state = self.current_state();
            if let Some(journal) = &mut self.journal {
                journal.start_state(&state);
            }
        }
        self.journaled = through;
    }

    fn drain_commands(&mut self, idle: bool) -> bool {
        let mut stirred = false;
        let mut released = match self.held.take() {
            Some(held) if !idle && self.still_fading(&held) => {
                self.held = Some(held);
                return stirred;
            }
            held => held,
        };
        self.held_frames = 0;
        loop {
            // A load is counted when it is taken off the queue, held or
            // not: its fade starts there, and a set's playback holds it the
            // same way from that frame.
            let command = if let Some(c) = released.take() {
                c
            } else {
                match self.commands.pop() {
                    Ok(c) if !idle && self.fade_out_first(&c) => {
                        self.applied += 1;
                        self.held = Some(c);
                        return stirred;
                    }
                    Ok(c) => {
                        self.applied += 1;
                        c
                    }
                    Err(_) => return stirred,
                }
            };
            stirred |= stirs(&command);
            self.note_landing(&command);
            self.apply(command);
        }
    }

    /// A cue press from the queue, while a set is recorded: what it does
    /// with the deck's cues goes to the journal, just before it is carried
    /// out (a set's playback lands where the press landed).
    fn note_landing(&mut self, command: &Command) {
        let Some(journal) = &mut self.journal else {
            return;
        };
        let Command::Deck(deck, c) = command else {
            return;
        };
        if let Some(landing) = self.decks.get(*deck).and_then(|d| d.landing(c)) {
            journal.push(journal::JournalEntry::Landed {
                seq: self.applied,
                deck: *deck,
                landing,
            });
        }
    }

    /// Carries out one command, from the queue or a set's playback.
    fn apply(&mut self, command: Command) {
        match command {
            Command::Deck(i, command) => self.deck_command(i, command),
            Command::Keylock(i, keylock) => {
                if let Some(deck) = self.decks.get_mut(i) {
                    deck.set_keylock_engine(keylock);
                }
                self.retire_keylocks();
            }
            Command::Preview(command) => {
                let old = self.preview.handle(command);
                let grid = self.preview.take_retired_grid();
                self.retire(old, grid);
            }
            Command::Mixer(command) => self.mixer.handle(command),
            Command::Sync(command) => self.sync.handle(command),
            Command::Fx(command) => {
                if let Some(old) = self.fx.handle(command) {
                    drop(self.garbage.push(Garbage::Effects(old)));
                }
            }
            Command::DeckTick(i, on) => {
                if let Some(tick) = self.ticks.get_mut(i) {
                    *tick = on;
                }
            }
            Command::MasterTick(on) => self.master_tick = on,
            Command::LinkTimeline(tl) => self.link_timeline = tl,
            Command::Shadow(shadow) => {
                if let Some(old) = std::mem::replace(&mut self.shadow, shadow) {
                    self.retire_shadow(old);
                }
            }
            c
            @ (Command::LiveInput(..) | Command::Timecode(..) | Command::TimecodeSettings(..)) => {
                self.deck_input_command(c);
            }
            Command::LiveGain(ch, gain) => self.live_taps.set_gain(ch, gain),
            Command::Dn2(ch, deck) => self.set_dn2(ch, deck),
            c @ (Command::Dn2Play(..) | Command::Dn2Resync(_) | Command::Dn2Tune(..)) => {
                self.dn2_command(&c);
            }
            Command::SendInput(send) => self.send_input = send,
            Command::Input(feed) => {
                if let Some(old) = std::mem::replace(&mut self.input, feed) {
                    drop(self.garbage.push(Garbage::Input(old)));
                }
            }
            Command::RecordSource(source) => self.record_source = source,
            Command::Outputs(outputs) => self.outputs = outputs,
            Command::LoopRecorder(c) => {
                let s = self.sync.state();
                self.loop_recorder.handle(
                    c,
                    loop_recorder::Clock {
                        bpm: s.clock_bpm,
                        beat: s.clock_beat,
                    },
                );
            }
            Command::LoopRecorderCopy(mut copy) => {
                self.loop_recorder.copy_into(&mut copy);
                drop(self.garbage.push(Garbage::LoopCopy(copy)));
            }
            Command::Stem(i, command) => self.stem_command(i, command),
            Command::RecordTap(tap) => {
                self.record_dropped = 0;
                if let Some(old) = std::mem::replace(&mut self.record, tap) {
                    drop(self.garbage.push(Garbage::RecordTap(old)));
                }
            }
            Command::KeyTap(tap) => {
                if let Some(old) = std::mem::replace(&mut self.key_tap, tap) {
                    drop(self.garbage.push(Garbage::RecordTap(old)));
                }
            }
            Command::MidiClock(command) => self.midi_clock_command(command),
            Command::SampleDeck(i, command) => self.sample_command(i, command),
            Command::EditorClick(sound) => self.editor_clicks.set(sound),
            Command::Journal(journal) => self.set_journal(journal),
            Command::Reseed(seed) => self.reseed(seed),
            Command::Lane(lane) => self.set_lane(lane),
            Command::Replay(m) => self.replay(m),
            Command::DvsLog(tap) => {
                if let Some(old) = std::mem::replace(&mut self.dvs, tap) {
                    drop(self.garbage.push(Garbage::DvsLog(old)));
                }
            }
            Command::Take(key) => self.take_over(key),
            Command::GiveBack(key) => {
                if let Some(lane) = &self.lane {
                    lane.mask.give_back(key);
                }
            }
        }
    }

    /// A command from the app for player deck `i`. A jump it makes is the
    /// app's: a timecode deck in absolute mode hears of it.
    fn deck_command(&mut self, i: usize, command: DeckCommand) {
        if let DeckCommand::BeatJump { beats, .. } = command {
            self.sync.jumped(i, beats);
        }
        // A load's cue placing the new track is not a jump.
        let placing = matches!(command, DeckCommand::RestoreCues { .. });
        if matches!(
            command,
            DeckCommand::Load(_)
                | DeckCommand::LoadStems(_)
                | DeckCommand::LoadPartial(_)
                | DeckCommand::LoadStreamed(_)
                | DeckCommand::Unload
        ) {
            self.new_track(i);
        }
        if let Some(deck) = self.decks.get_mut(i) {
            let asked = deck.jump_requests();
            let old = deck.handle(command);
            let jumped = deck.jump_requests() != asked && !placing;
            let grid = deck.take_retired_grid();
            self.retire(old, grid);
            if jumped {
                self.user_jumped(i);
            }
        }
    }

    /// What a deck let go of (its track, its tempo map) goes to be freed.
    fn retire(&mut self, material: Option<Material>, grid: Option<Grid>) {
        if let Some(old) = material {
            drop(self.garbage.push(Garbage::Material(old)));
        }
        if let Some(old) = grid {
            drop(self.garbage.push(Garbage::Grid(old)));
        }
    }

    /// Fine keylock engines the decks no longer use go to be freed.
    fn retire_keylocks(&mut self) {
        for deck in &mut self.decks {
            if let Some(fine) = deck.take_retired_keylock() {
                drop(self.garbage.push(Garbage::Keylock(fine)));
            }
        }
    }

    fn midi_clock_command(&mut self, command: MidiClockCommand) {
        let (tap, at) = (&mut self.midi_clock_tap, self.midi_at);
        let rate = self.sample_rate;
        let emit = |offset: f64, byte: u8| send_clock(tap, at, rate, offset, byte);
        match command {
            MidiClockCommand::Tap(new) => {
                if let Some(old) = std::mem::replace(&mut self.midi_clock_tap, new) {
                    drop(self.garbage.push(Garbage::MidiClockTap(old)));
                }
            }
            MidiClockCommand::Send(on) => self.midi_clock.set_send(on, emit),
            MidiClockCommand::Resync => self.midi_clock.resync(emit),
            MidiClockCommand::OffsetMs(ms) => self.midi_clock.set_offset_ms(ms),
            MidiClockCommand::Input(new) => {
                if let Some(old) = std::mem::replace(&mut self.midi_clock_input, new) {
                    drop(self.garbage.push(Garbage::MidiClockInput(old)));
                }
            }
        }
    }

    fn micros(&self, at: Instant) -> i64 {
        i64::try_from(at.saturating_duration_since(self.epoch).as_micros()).unwrap_or(i64::MAX)
    }

    /// The Link session's phase for this block, while a timeline is in.
    fn link_phase(&mut self, frames: usize) -> Option<f64> {
        let Some(tl) = self.link_timeline else {
            self.link_clock_us = None;
            return None;
        };
        let start = fades_link::micros_at(self.block_start);
        let (latency, block) = (self.output_latency_us, self.block_us(frames));
        self.link_clock_us = Some(heard::heard_us(start, latency));
        let at = heard::follow_us(start, latency, block);
        Some(fades_link::phase_at(&tl, at, 1.0))
    }

    /// The sync follows the outside clocks: as read, or as a set's
    /// playback had them (`outside`).
    fn follow_outside_clock(&mut self, frames: usize) {
        let (tempo, beat) = self.receive_midi_clock(frames);
        let link = self.link_phase(frames);
        let clock = self.outside_clock(ClockMove { tempo, beat, link });
        self.sync.follow_external(clock.tempo, clock.beat);
        if let Some(phase) = clock.link {
            self.sync.follow_link(phase);
        }
    }

    fn block_us(&self, frames: usize) -> i64 {
        (frames as f64 * 1e6 / f64::from(self.sample_rate)) as i64
    }

    /// Puts the inputs' feed in place directly, for a renderer no callback
    /// runs (the engine sends `Command::Input`).
    pub fn set_input(&mut self, feed: Option<input::InputFeed>) {
        self.input = feed.map(Box::new);
    }

    /// What renders the channels now: the workers, once they are ready, or
    /// the audio thread alone (and why).
    pub fn channel_threads(&self) -> ChannelThreads {
        self.channel_workers.threads_now()
    }

    /// Starts the channel workers again for a device calling back every
    /// `period_frames` frames (their real-time priority is set for one
    /// period). Spawns: only while no callback
    /// can run. The old workers retire on their own, nobody waits for them;
    /// the new ones are used once they are all ready. A channel still out
    /// with one of the old ones is waited for, a second at most; if it does
    /// not come back the engine counts as failed from its next callback.
    pub fn restart_workers(&mut self, period_frames: u32) {
        let plan = ChannelWorkers::plan_for();
        let mut channels = Channels {
            decks: &mut self.decks,
            samples: &mut self.sample_deck,
            strips: &mut self.stem_strips,
        };
        self.channel_workers
            .restart(&mut channels, plan, period_frames);
    }

    /// Forgets when the last callback ran: the next one is not measured
    /// against it (the stream was closed on purpose, see `Engine::begin_close`).
    pub fn forget_last_callback(&mut self) {
        self.last_callback = None;
    }

    pub fn set_output_latency(&mut self, latency: Duration) {
        self.output_latency_us = i64::try_from(latency.as_micros()).unwrap_or(0);
    }

    /// Reads what the outside MIDI clock sent since the last look.
    fn read_midi_clock(&mut self) {
        while let Some(m) = self
            .midi_clock_input
            .as_mut()
            .and_then(MidiClockInFeed::pop)
        {
            let at = self.micros(m.at);
            self.midi_clock_in.handle(m.status, m.spp, at);
        }
    }

    /// The MIDI clock in's tempo and beat for this block.
    fn receive_midi_clock(&mut self, frames: usize) -> (Option<f64>, Option<f64>) {
        self.read_midi_clock();
        let start = self.micros(self.block_start);
        let at = heard::follow_us(start, self.output_latency_us, self.block_us(frames));
        let beat = self.midi_clock_in.beat_at(at);
        (self.midi_clock_in.tempo(), beat)
    }

    /// Sends the block's MIDI clock, each message for when its audio is
    /// heard. `clock_beat` is the beat of the block's first frame.
    /// `restart` (see `watch_silence`) restarts the gear, with outputs set.
    fn send_midi_clock(
        &mut self,
        clock_beat: f64,
        bpm: f64,
        restart: Option<StartAt>,
        frames: usize,
    ) {
        let restart = restart.filter(|_| self.midi_clock_tap.is_some());
        if restart.is_some() {
            // The clock jumped onto the starting deck: not a standstill.
            self.midi_beat = None;
        }
        let rate = self.sample_rate;
        self.midi_at = self.midi_heard.block(
            self.block_start,
            Duration::from_micros(u64::try_from(self.output_latency_us).unwrap_or(0)),
            Duration::from_secs_f64(frames as f64 / f64::from(rate.max(1))),
            self.midi_clock.running() && restart.is_none(),
        );
        let (tap, at) = (&mut self.midi_clock_tap, self.midi_at);
        if let Some(start) = restart {
            self.midi_clock.restart(start, |offset, byte| {
                send_clock(tap, at, rate, offset, byte);
            });
        }
        // With a paused master the clock's beat stands still; the ticks
        // would then land at the same place in every block. They carry on
        // from the last beat sent instead.
        let beat = crate::midi_clock::continuing_beat(
            self.midi_beat,
            clock_beat,
            bpm * frames as f64 / (60.0 * f64::from(rate.max(1))),
        );
        self.midi_beat = Some((clock_beat, beat));
        self.midi_clock
            .block(bpm, beat, frames, rate, |offset, byte| {
                send_clock(tap, at, rate, offset, byte);
            });
    }

    fn sample_command(&mut self, ch: usize, command: SampleDeckCommand) {
        if ch >= DECKS {
            return;
        }
        match command {
            SampleDeckCommand::Install(mut deck) => {
                deck.prepare_starts(self.prepare.is_some());
                if let Some(old) = self.sample_deck[ch].replace(deck) {
                    self.drop_sample_deck(old);
                }
            }
            SampleDeckCommand::Remove => {
                if let Some(old) = self.sample_deck[ch].take() {
                    self.drop_sample_deck(old);
                }
            }
            SampleDeckCommand::Deck(command) => {
                if let Some(deck) = &mut self.sample_deck[ch]
                    && let Some(old) = deck.handle(command)
                {
                    drop(self.garbage.push(Garbage::Material(old)));
                }
            }
        }
    }

    /// A sample deck replaced or removed: the preparer's sets its players
    /// hold go back first, then the deck to the garbage.
    fn drop_sample_deck(&mut self, mut old: Box<SampleDeck>) {
        if let Some(link) = &mut self.prepare {
            link.release(&mut old);
        }
        drop(self.garbage.push(Garbage::SampleDeck(old)));
    }

    /// Sets a sample deck's tempo from the clock before it renders; returns
    /// its beat then.
    fn prepare_sample_deck(&mut self, ch: usize, clock: &SyncState) -> Option<f64> {
        let bend = self.sync.bend(ch);
        let sample_deck = self.sample_deck[ch].as_mut()?;
        if clock.master == Some(ch) {
            sample_deck.lead(bend);
        } else {
            sample_deck.follow_clock(clock.synced[ch], clock.clock_bpm, clock.clock_beat, bend);
        }
        Some(sample_deck.beat_position())
    }

    /// The effects' context for a sample deck that was at `beat`.
    fn sample_context(&self, ch: usize, beat: Option<f64>) -> Option<fades_fx::Context> {
        let (sample_deck, beat) = (self.sample_deck[ch].as_ref()?, beat?);
        moving(beat, sample_deck.beat_position()).then(|| fades_fx::Context {
            bpm: sample_deck.effective_bpm(),
            beat,
            beat_end: sample_deck.beat_position(),
        })
    }

    fn stem_command(&mut self, deck: usize, command: StemCommand) {
        if deck >= SLOTS {
            return;
        }
        match command {
            StemCommand::Controls(stem, controls) => self.stem_strips[deck].set(stem, controls),
            StemCommand::Mastering(master) => {
                if let Some(old) = std::mem::replace(&mut self.stem_masters[deck], master) {
                    drop(self.garbage.push(Garbage::StemMaster(old)));
                }
            }
        }
    }

    /// The editor deck's click into its channel, before the channel's strip
    /// (its fader and CUE take it along): on the grid's beats crossed since
    /// `from_s`, the deck's playhead at the block's start.
    fn editor_click(&mut self, from_s: Option<f64>, frames: usize) {
        if self.editor_clicks.sound().is_none() {
            return;
        }
        let deck = &self.decks[EDITOR];
        let beat = match (from_s, deck.position_s(), deck.grid()) {
            (Some(from_s), Some(to_s), Some(grid)) if grid.is_usable() => {
                beat_clicks::beats_in_block(
                    from_s,
                    to_s,
                    frames,
                    |t| grid.beat_at(t),
                    |b| grid.time_of(b),
                )
                .next()
            }
            _ => None,
        };
        self.editor_clicks
            .render(beat, &mut self.deck_buffers[EDITOR][..2 * frames]);
    }

    /// Channel `ch`'s rendering (`channel_workers`) into its buffer.
    fn take_output(&mut self, ch: usize, len: usize) {
        let out = &mut self.deck_buffers[ch][..len];
        match self.channel_workers.output(ch, len) {
            Some((sound, _)) => out.copy_from_slice(sound),
            None => out.fill(0.0),
        }
    }

    fn finish_stems(&mut self, ch: usize, len: usize) {
        let out = &mut self.deck_buffers[ch][..len];
        if let Some((_, bypass)) = self.channel_workers.output(ch, len) {
            for (x, y) in out.iter_mut().zip(bypass) {
                *x += y;
            }
        }
        if let Some(master) = &mut self.stem_masters[ch] {
            let (frames, _) = out.as_chunks_mut::<2>();
            for frame in frames {
                *frame = master.tick(*frame);
            }
            if !keep(Place::Channel, out) {
                master.reset();
            }
        }
    }

    fn update_sync(&mut self, frames: usize) {
        let mixer = self.mixer.state();
        let on_air: [bool; SLOTS] =
            std::array::from_fn(|i| on_air(&mixer.channels[i], mixer.crossfader));
        self.follow_outside_clock(frames);
        let leads: [Option<fades_sync::Lead>; SLOTS] = std::array::from_fn(|i| {
            // An Overbridge deck's tempo is its channel's tempo fader.
            let dn2 = self.dn2[i]
                .as_ref()
                .and_then(|d| d.lead(self.decks[i].state().tempo, frames));
            dn2.or_else(|| {
                self.sample_deck[i].as_ref().map(|r| fades_sync::Lead {
                    loaded: r.has_audio(),
                    playing: r.is_playing(),
                    bpm: r.effective_bpm(),
                    beat: r.beat_position(),
                    kind: fades_sync::LeadKind::Sample,
                })
            })
        });
        self.sync
            .update_with(&mut self.decks, &leads, &on_air, frames, self.sample_rate);
        // After the step, the clock's beat is the one this block starts on.
        let clock = self.sync.state();
        let restart = self.watch_silence(&clock);
        self.send_midi_clock(clock.clock_beat, clock.clock_bpm, restart, frames);
    }

    /// Notes a start after silence. Gives where the MIDI clock restarts for
    /// it: the track's next bar, or the next beat without a grid. Nothing while an outside clock leads: what goes out may
    /// come back in.
    fn watch_silence(&mut self, clock: &SyncState) -> Option<StartAt> {
        let decks = std::array::from_fn(|i| {
            let state = self.decks[i].state();
            let timecode = self.timecode[i].as_ref().map(|t| t.state());
            silent_start::Transport {
                playing: self.decks[i].is_playing(),
                scratching: state.scratching,
                counts: counts_as_playing(self.decks[i].is_playing(), timecode.as_ref()),
            }
        });
        let samples = self.sample_deck.iter().flatten().any(|d| d.is_playing());
        let first = self.silence.step(decks, samples)?;
        if clock.external {
            return None;
        }
        let starter = clock
            .master
            .filter(|&m| self.silence.plays(m))
            .unwrap_or(first);
        let deck = &self.decks[starter];
        let bar = deck
            .grid()
            .filter(|g| g.is_usable())
            .and_then(|_| deck.beat_position())
            .map(|beat| (beat - clock.clock_beat).round().rem_euclid(4.0));
        self.silent_start = SilentStart {
            count: self.silent_start.count.wrapping_add(1).max(1),
            bar_shift: bar.unwrap_or(0.0),
        };
        Some(bar.map_or(StartAt::NextBeat, StartAt::NextBar))
    }

    /// Whether channel `ch` plays: its deck, sample deck or Overbridge box.
    fn channel_plays(&self, ch: usize) -> bool {
        self.decks.get(ch).is_some_and(Deck::is_playing)
            || self
                .sample_deck
                .get(ch)
                .and_then(Option::as_ref)
                .is_some_and(|d| d.is_playing())
            || self
                .dn2
                .get(ch)
                .and_then(Option::as_ref)
                .is_some_and(|d| d.is_playing())
    }

    #[allow(clippy::too_many_lines)]
    fn render_block(&mut self, frames: usize) {
        if let Some(link) = &mut self.prepare {
            link.take_answers(&mut prepare_link::Players {
                decks: &mut self.decks,
                samples: &mut self.sample_deck,
            });
        }
        self.decks[0].advance_keylock_clock(frames);
        let (clock_from, moved_from) = {
            let before = self.sync.state();
            (before.clock_beat, before.moved)
        };
        let beats_from: [Option<f64>; SLOTS] =
            std::array::from_fn(|i| self.decks[i].beat_position());
        if let Some(feed) = &mut self.input {
            feed.pull(frames);
        }
        // The records move their decks before sync follows them.
        self.drive_timecode(frames);
        self.update_sync(frames);
        let clock = self.sync.state();
        let clock_ctx = fades_fx::Context {
            bpm: clock.clock_bpm,
            beat: clock_from,
            beat_end: clock.clock_beat,
        };
        self.fx.set_clock(clock_ctx);
        let mut contexts = [clock_ctx; SLOTS];
        let len = 2 * frames;
        let sources: [Source; SLOTS] = std::array::from_fn(|ch| {
            if self.live[ch].is_some() || self.dn2[ch].is_some() {
                Source::None
            } else if self.sample_deck[ch].is_some() {
                Source::Sample
            } else {
                Source::Deck
            }
        });
        let mut sample_beats = [None; SLOTS];
        for (ch, beat) in sample_beats.iter_mut().enumerate() {
            *beat = self.prepare_sample_deck(ch, &clock);
        }
        let before: [(Option<f64>, Option<f64>, bool); SLOTS] = std::array::from_fn(|ch| {
            let deck = &self.decks[ch];
            let bpm = deck.state().effective_bpm();
            (bpm, deck.beat_position(), deck.has_stems())
        });
        let editor_from = self.decks[EDITOR].position_s();
        let channels_began = self.diagnosing.then(Instant::now);
        let mut channels = Channels {
            decks: &mut self.decks,
            samples: &mut self.sample_deck,
            strips: &mut self.stem_strips,
        };
        let filter = self.mixer.filter_settings();
        self.channel_workers
            .render(&mut channels, sources, filter, frames);
        if let Some(link) = &mut self.prepare
            && self.channel_workers.whole()
        {
            let mut players = prepare_link::Players {
                decks: &mut self.decks,
                samples: &mut self.sample_deck,
            };
            link.shuttle(&mut players, frames, self.block_start);
        }
        if let Some(began) = channels_began {
            self.channels_ns = callback_ring::ns32(began.elapsed());
        }
        // A master that has stopped stands the clock still: a box stops
        // with it unless it keeps playing.
        let stopped_master = clock.master.filter(|&m| !self.channel_plays(m));
        for ch in 0..SLOTS {
            if let Some(deck) = &mut self.dn2[ch] {
                if let Some(tempo) = deck.settle(&clock, ch) {
                    self.decks[ch].set_tempo(tempo);
                }
                let buf = &mut self.deck_buffers[ch][..len];
                deck.render(buf, &mut self.stem_strips[ch], filter);
                if deck.take_latency_moved() {
                    deck.publish_latency(&self.stats.dn2_latency_ns[ch]);
                }
                let master_stopped = stopped_master.is_some_and(|m| m != ch);
                deck.note_clock_cause(moved_from);
                deck.note_master(clock.master);
                deck.follow(frames, (clock.clock_bpm, clock_from), master_stopped);
                // The stems first: the screen reads no more of them than
                // of the deck's sound.
                deck.tap_groups(&mut self.live_taps, ch, len / 2);
                self.live_taps.copy(ch, buf);
                if ch < FX_CHANNELS {
                    self.fx.process(ch, buf, &contexts[ch]);
                }
                continue;
            }
            if let Some(routing) = self.live[ch] {
                let buf = &mut self.deck_buffers[ch][..len];
                match &self.input {
                    Some(feed) => feed.stereo(routing, buf),
                    None => buf.fill(0.0),
                }
                self.live_taps.process(ch, buf);
                self.fx.process(ch, buf, &contexts[ch]);
                continue;
            }
            self.take_output(ch, len);
            let stems = if sources[ch] == Source::Sample {
                if let Some(context) = self.sample_context(ch, sample_beats[ch]) {
                    contexts[ch] = context;
                }
                true
            } else {
                let (bpm, from, stems) = before[ch];
                if let (Some(bpm), Some(beat), Some(beat_end)) =
                    (bpm, from, self.decks[ch].beat_position())
                    && moving(beat, beat_end)
                {
                    contexts[ch] = fades_fx::Context {
                        bpm,
                        beat,
                        beat_end,
                    };
                }
                stems
            };
            if ch < FX_CHANNELS {
                self.fx
                    .process(ch, &mut self.deck_buffers[ch][..len], &contexts[ch]);
            }
            if stems {
                self.finish_stems(ch, len);
            }
        }
        self.editor_click(editor_from, frames);
        let mut all: [&mut [f32]; SLOTS] =
            self.deck_buffers.each_mut().map(|b| &mut b[..2 * frames]);
        // Without a track the editor's channel is silent: its strip costs
        // nothing then.
        let channels = if self.decks[EDITOR].position_s().is_some() {
            SLOTS
        } else {
            DECKS
        };
        let inputs = &mut all[..channels];
        let len = 2 * frames;
        self.mixer.pre_channels(inputs);
        for (ch, input) in inputs.iter_mut().enumerate().take(FX_CHANNELS) {
            self.fx.process_mixer_fx(ch, input, &contexts[ch]);
        }
        self.mixer.post_channels(inputs, &mut self.cue[..len]);
        for deck in self.dn2.iter().flatten() {
            deck.add_cue(&mut self.cue[..len]);
        }
        let external = matches!(self.outputs, Outputs::External(_));
        for (i, deck) in self.decks.iter().enumerate() {
            if self.ticks[i] && !external {
                self.deck_clicks[i].render(
                    beats_from[i],
                    deck.beat_position(),
                    &mut self.cue[..len],
                );
            }
        }
        if self.master_tick && !external {
            self.master_click.render(
                Some(clock_from),
                Some(clock.clock_beat),
                &mut self.cue[..len],
            );
        }
        for (ch, input) in inputs.iter_mut().enumerate().take(FX_CHANNELS) {
            self.fx.process_post_fader(ch, input, &contexts[ch]);
        }
        let master = &mut self.master[..len];
        Mixer::sum(inputs, master);
        if external {
            let fx_return = &mut self.fx_return[..len];
            match (&self.input, self.send_input) {
                (Some(feed), Some((left, right))) => {
                    for (i, frame) in fx_return.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                        frame[0] = feed.sample(i, left);
                        frame[1] = feed.sample(i, right);
                    }
                }
                _ => fx_return.fill(0.0),
            }
            for unit in 0..FX_UNITS {
                if self.fx.routing(unit) == FxRouting::Send {
                    self.fx.process_send(unit, fx_return, &clock_ctx);
                }
            }
        }
        for unit in 0..FX_UNITS {
            if external || self.fx.routing(unit) != FxRouting::Send {
                continue;
            }
            let bus = &mut self.send_bus[..len];
            bus.fill(0.0);
            for (ch, input) in inputs.iter().enumerate().take(FX_CHANNELS) {
                if self.fx.assigned(ch, unit) {
                    for (b, x) in bus.iter_mut().zip(input.iter()) {
                        *b += x;
                    }
                }
            }
            self.send_dry[..len].copy_from_slice(bus);
            self.fx.process_send(unit, bus, &clock_ctx);
            for ((m, wet), dry) in master.iter_mut().zip(bus.iter()).zip(&self.send_dry[..len]) {
                *m += wet - dry;
            }
        }
        let preview = &mut self.preview_out.buffer[..len];
        self.preview.process(preview);
        if !keep(Place::Source, preview) {
            self.preview.restart_sound();
        }
        for (c, p) in self.cue[..len].iter_mut().zip(preview.iter()) {
            *c += p;
        }
        let source = &mut self.loop_source[..len];
        match self.loop_recorder.state.source {
            loop_recorder::Source::Main => source.copy_from_slice(master),
            loop_recorder::Source::Cue => source.copy_from_slice(&self.cue[..len]),
            loop_recorder::Source::Ext => match (&self.input, self.send_input) {
                (Some(feed), Some((left, right))) => {
                    for (i, frame) in source.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                        frame[0] = feed.sample(i, left);
                        frame[1] = feed.sample(i, right);
                    }
                }
                _ => source.fill(0.0),
            },
        }
        // The loop recorder would hold it, and play it again every round.
        let _ = keep(Place::Master, source);
        self.loop_recorder.process(
            source,
            if external {
                &mut self.fx_return[..len]
            } else {
                master
            },
            loop_recorder::Clock {
                bpm: clock.clock_bpm,
                beat: clock_from,
            },
            external,
        );
        if external {
            self.mixer.finish_external(inputs);
            master.fill(0.0);
        } else {
            self.mixer.finish(master, &mut self.cue[..len]);
        }
        if let Some(tap) = &mut self.key_tap {
            // A block that does not fit is left out: the readout only
            // looks at seconds of music.
            tap.push(master);
        }
        let recorded: &[f32] = match self.record_source {
            RecordSource::Master => master,
            RecordSource::Input(pair) => {
                let buf = &mut self.send_dry[..len];
                match (&self.input, pair) {
                    (Some(feed), Some(pair)) => feed.stereo(pair, buf),
                    _ => buf.fill(0.0),
                }
                buf
            }
        };
        if let Some(tap) = &mut self.record
            && !tap.push(recorded)
        {
            self.record_dropped = self.record_dropped.saturating_add(1);
        }
        if external {
            self.external_clicks(&beats_from, clock_from, clock.clock_beat, len);
        }
    }

    fn external_clicks(
        &mut self,
        beats_from: &[Option<f64>; SLOTS],
        clock_from: f64,
        clock_to: f64,
        len: usize,
    ) {
        for (i, deck) in self.decks.iter().enumerate() {
            if self.ticks[i] {
                self.deck_clicks[i].render(
                    beats_from[i],
                    deck.beat_position(),
                    &mut self.deck_buffers[i][..len],
                );
            }
        }
        if !self.master_tick {
            return;
        }
        let click = &mut self.send_dry[..len];
        click.fill(0.0);
        self.master_click
            .render(Some(clock_from), Some(clock_to), click);
        let cues = self.mixer.state().channels.map(|c| c.cue);
        for (buffer, _) in self
            .deck_buffers
            .iter_mut()
            .zip(cues)
            .filter(|(_, cue)| *cue)
        {
            for (x, c) in buffer[..len].iter_mut().zip(click.iter()) {
                *x += c;
            }
        }
    }

    fn publish(&mut self) {
        let state = self.current_state();
        self.state.write(state);
    }

    /// The state the screen is shown, as it stands now.
    fn current_state(&self) -> EngineState {
        EngineState {
            decks: std::array::from_fn(|i| self.decks[i].state()),
            preview: self.preview.state(),
            mixer: self.mixer.state(),
            stem_peaks: self.stem_strips.each_ref().map(StemStrip::peaks),
            sync: self.sync.state(),
            fx: self.fx.state(),
            ticks: std::array::from_fn(|i| self.ticks[i]),
            master_tick: self.master_tick,
            record_dropped: self.record_dropped,
            midi_clock_running: self.midi_clock.running(),
            silent_start: self.silent_start,
            sample_deck: std::array::from_fn(|i| self.sample_deck[i].as_ref().map(|d| d.state())),
            loop_recorder: self.loop_recorder.state,
            link_clock_us: self.link_clock_us,
            editor_click: self.editor_clicks.sound(),
            timecode: std::array::from_fn(|i| self.timecode[i].as_ref().map(|t| t.state())),
            applied: self.applied,
            shadow: self.shadow.is_some(),
        }
    }

    /// The Diagnose recorder's record of this callback (`callback_ring`):
    /// atomics only.
    fn record_callback(&self, callback: &callback_ring::Callback) {
        callback_ring::record(&self.ring, callback, |record| {
            self.channel_workers.last_block(record);
            record.channels_ns = self.channels_ns;
            record.xruns = self.stats.xruns.load(Ordering::Relaxed) as u32;
            record.misses = fades_deck::streamed::misses() as u32;
            record.fallbacks = fades_deck::prepare::fallbacks() as u32;
            self.channel_activity(&mut record.channels);
            if let Some(shadow) = self.shadow.as_deref()
                && self.nested_ns > 0
            {
                record.nested_ns = self.nested_ns;
                record.nested_channels_ns = shadow.channels_ns;
                shadow.channel_workers.last_channels(&mut record.nested);
                shadow.channel_activity(&mut record.nested);
            }
        });
    }

    /// Each channel's state word, for the Diagnose recorder.
    fn channel_activity(&self, channels: &mut [callback_ring::ChannelRecord; SLOTS]) {
        for (ch, channel) in channels.iter_mut().enumerate() {
            (channel.activity, channel.prepare) =
                if self.live[ch].is_some() || self.dn2[ch].is_some() {
                    (callback_ring::LIVE_INPUT, 0)
                } else if self.sample_deck[ch].is_some() {
                    (callback_ring::SAMPLE_DECK, 0)
                } else {
                    (self.decks[ch].activity(), self.decks[ch].prepare_state())
                };
        }
    }

    fn record_timing(&self, elapsed: Duration, frames: usize) {
        let stats = &self.stats;
        stats.callbacks.fetch_add(1, Ordering::Relaxed);
        let nanos = u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX);
        stats.max_callback_ns.fetch_max(nanos, Ordering::Relaxed);
        stats.window_max_ns.fetch_max(nanos, Ordering::Relaxed);
        let budget_ns = frames as f64 * 1e9 / f64::from(self.sample_rate);
        if !self.is_shadow {
            worker_times::note_callback(nanos, budget_ns);
        }
        if budget_ns > 0.0 {
            let load = (nanos as f64 / budget_ns * 1000.0) as u64;
            stats.load_permille.store(load, Ordering::Relaxed);
            stats.hist.record(load);
            if load > 1000 {
                stats.overruns.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    /// Counts a stall: the device called for this block (of `frames`
    /// frames, starting at `started`) long after the last, as when it
    /// stops and restarts its stream. The audio is silent meanwhile.
    fn note_stall(&mut self, started: Instant, frames: usize) {
        let last = self.last_callback.replace(started);
        let Some(last) = last else {
            return;
        };
        let gap = started.saturating_duration_since(last);
        let block = Duration::from_secs_f64(frames as f64 / f64::from(self.sample_rate));
        if gap > stalled_after(block) {
            let nanos = u64::try_from(gap.as_nanos()).unwrap_or(u64::MAX);
            self.stats.last_stall_ns.store(nanos, Ordering::Relaxed);
            self.stats.stalls.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// A deck's keylock engine of this kind, built (off the audio thread).
pub fn keylock_of(engine: KeylockEngine, sample_rate: u32) -> Keylock {
    if FINE && engine == KeylockEngine::Fine {
        Keylock::Fine(FineKeylock::new(sample_rate, STEMS + 1))
    } else {
        Keylock::Light
    }
}

/// Whether this build has the Fine keylock engine; without it a deck asked
/// for Fine plays on Light.
pub const FINE: bool = cfg!(feature = "fine");

/// Whether this build has the timecode decoder, and so DVS decks.
pub const TIMECODE: bool = cfg!(feature = "timecode");

/// A gap between two callbacks of `block` each that counts as a stall.
fn stalled_after(block: Duration) -> Duration {
    (4 * block).max(Duration::from_millis(50))
}

impl Controller {
    #[allow(clippy::result_large_err)]
    pub fn send(&mut self, command: Command) -> Result<(), Command> {
        self.commands.send(command)
    }

    /// `send`, from `origin` (a set recording keeps who sent what).
    #[allow(clippy::result_large_err)] // reason: a refused command goes back whole to its sender
    pub fn send_from(&mut self, origin: journal::Origin, command: Command) -> Result<(), Command> {
        self.commands.send_from(origin, command)
    }

    /// `send_from` with a note a set recording keeps beside the move.
    #[allow(clippy::result_large_err)] // reason: a refused command goes back whole to its sender
    pub fn send_noted(
        &mut self,
        origin: journal::Origin,
        command: Command,
        note: u64,
    ) -> Result<(), Command> {
        self.commands.send_noted(origin, command, note)
    }

    /// A handle onto the same command queue, for another thread.
    pub fn command_sender(&self) -> CommandSender {
        self.commands.clone()
    }

    pub fn state(&mut self) -> EngineState {
        *self.state.read()
    }

    /// The command that puts deck `deck` on `engine`, or `None` if that was
    /// already asked for. Fine engines are built here, off the audio thread
    /// (a few megabytes per stem); the deck hands them back through the
    /// garbage queue once Light replaces them.
    pub fn keylock_command(&mut self, deck: usize, engine: KeylockEngine) -> Option<Command> {
        let asked = self.keylock.get_mut(deck)?;
        if *asked == Some(engine) {
            return None;
        }
        *asked = Some(engine);
        Some(Command::Keylock(deck, keylock_of(engine, self.sample_rate)))
    }

    /// The keylock engines sent last are forgotten: the next ask sends
    /// one whatever it is (a set's playback changed them behind the app).
    pub fn forget_keylocks(&mut self) {
        self.keylock = [None; SLOTS];
    }

    pub fn stats(&self) -> StatsSnapshot {
        self.stats.snapshot()
    }

    /// How late channel `ch`'s DN2 deck makes the box heard, before the
    /// output device: its ring, resampler and early-start lead. `None`
    /// without a DN2 deck there.
    pub fn dn2_latency(&self, ch: usize) -> Option<Duration> {
        let nanos = self.stats.dn2_latency_ns.get(ch)?.load(Ordering::Relaxed);
        (nanos > 0).then(|| Duration::from_nanos(nanos))
    }

    /// The statistics for another thread to read.
    /// The Diagnose recorder's ring of this engine's callbacks.
    pub fn callback_ring(&self) -> Arc<callback_ring::CallbackRing> {
        Arc::clone(&self.ring)
    }

    pub fn stats_reader(&self) -> StatsReader {
        StatsReader(Arc::clone(&self.stats))
    }

    pub fn collect_garbage(&mut self) {
        while let Ok(g) = self.garbage.pop() {
            if let Garbage::LoopCopy(copy) = g {
                self.loop_copy = Some(copy);
            }
        }
    }

    pub fn take_loop_copy(&mut self) -> Option<Box<loop_recorder::LoopCopy>> {
        self.loop_copy.take()
    }
}

pub struct Engine {
    #[allow(dead_code)]
    stream: Option<stream_life::Output>,
    /// Notices a stream that stopped without an error (`watch_callbacks`).
    callback_watch: stream_life::CallbackWatch,
    renderer: Option<Arc<Mutex<Renderer>>>,
    controller: Controller,
    info: StreamInfo,
    lost: Arc<AtomicBool>,
    /// The render kept panicking: only a new engine plays again.
    failed: Arc<AtomicBool>,
    #[allow(dead_code)]
    input: Option<cpal::Stream>,
    /// Each device input's level; none while the inputs are closed.
    input_meters: Option<Arc<input_meter::InputMeters>>,
    /// Whether the inputs are to be open (`want_inputs`).
    inputs_wanted: bool,
    /// `Config::input_session`.
    input_session: Option<fn(bool)>,
    rest: Rest,
    /// Made without a device (the tests): a reopen opens nothing.
    offline: bool,
}

/// Whether the streams were closed on purpose (`Engine::begin_close`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rest {
    No,
    Resting,
    /// Closed, and a command that came meanwhile may sound
    /// (`Renderer::drain_idle`).
    Stirred,
}

/// Whether a command may make a sound though no deck, sample or loop plays
/// in the state after it: an effect can (the noises).
fn stirs(command: &Command) -> bool {
    matches!(command, Command::Fx(_))
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine")
            .field("info", &self.info)
            .finish_non_exhaustive()
    }
}

struct Opened {
    device: cpal::Device,
    config: StreamConfig,
    info: StreamInfo,
    /// The rate the device ran at before it was opened.
    current: u32,
}

impl Opened {
    /// What `e`, met while the stream was opened, means: a device asked for
    /// another rate than its own may simply not take it now, though it
    /// offers it (headphones in a call).
    fn refused(&self, e: Error) -> Error {
        if matches!(e, Error::Backend(_)) && self.config.sample_rate != self.current {
            log::warn!("{}: {e}", self.info.device);
            return Error::RateUnavailable(self.config.sample_rate);
        }
        e
    }
}

/// Whether the device is asked for the rate wanted or taken at its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ask {
    Wanted,
    AsItIs,
}

fn find_device(wanted: Option<&str>) -> Result<cpal::Device, Error> {
    let host = cpal::default_host();
    match wanted {
        None => host.default_output_device().ok_or(Error::NoDevice),
        Some(name) => host
            .output_devices()?
            .find(|d| d.description().is_ok_and(|desc| desc.name() == name))
            .ok_or_else(|| Error::DeviceNotFound(name.to_owned())),
    }
}

/// Whether the device the output is converted for (`StreamInfo::low_rate`)
/// runs at a full rate again: the call is over. Can wait on the device.
pub fn full_rate_again(device: Option<&str>) -> bool {
    find_device(device)
        .and_then(|d| Ok(d.default_output_config()?))
        .is_ok_and(|c| c.sample_rate() >= low_rate::FULL_RATE)
}

fn open_device(config: &Config, rate: Option<u32>, ask: Ask) -> Result<Opened, Error> {
    let device = find_device(config.device.as_deref())?;
    let device_name = device
        .description()
        .map_or_else(|_| "unknown".to_owned(), |d| d.name().to_owned());
    let default = device.default_output_config()?;
    if default.sample_format() != SampleFormat::F32 {
        return Err(Error::UnsupportedFormat(default.sample_format()));
    }
    let offered: Vec<_> = device.supported_output_configs().map_or_default(|c| {
        c.filter(|c| c.sample_format() == SampleFormat::F32)
            .collect()
    });
    // An aggregate device's default format can describe only its first
    // subdevice, while the offered configurations count every channel.
    let channels = output_channels(
        default.channels(),
        &offered
            .iter()
            .map(cpal::SupportedStreamConfigRange::channels)
            .collect::<Vec<_>>(),
    );
    let ranges: Vec<_> = offered
        .into_iter()
        .filter(|c| c.channels() == channels)
        .collect();
    let current = if channels == default.channels() {
        default
    } else {
        ranges
            .iter()
            .find_map(|c| c.try_with_sample_rate(default.sample_rate()))
            .unwrap_or(default)
    };
    let sample_rates = offered_rates(
        &ranges
            .iter()
            .map(|c| (c.min_sample_rate(), c.max_sample_rate()))
            .collect::<Vec<_>>(),
    );
    let wanted = rate.or(config.sample_rate);
    let device_rate = current.sample_rate();
    let supported = wanted
        .filter(|r| *r != device_rate && ask == Ask::Wanted)
        .and_then(|r| ranges.into_iter().find_map(|c| c.try_with_sample_rate(r)))
        .unwrap_or(current);
    let (stream_rate, sample_rate) = (
        supported.sample_rate(),
        low_rate::engine_rate(supported.sample_rate(), wanted),
    );
    let requested = low_rate::frames_at(
        config.buffer_frames.unwrap_or(DEFAULT_BUFFER_FRAMES),
        sample_rate,
        stream_rate,
    );
    let in_engine = |frames: u32| low_rate::frames_at(frames, stream_rate, sample_rate);
    let buffer_range = match supported.buffer_size() {
        SupportedBufferSize::Range { min, max } => Some((*min, *max)),
        SupportedBufferSize::Unknown => None,
    };
    let session = config
        .session_buffer
        .map(|set| move |frames: u32| set(frames, stream_rate));
    let buffer = session_buffer::choose(
        buffer_range,
        requested,
        session.as_ref().map(|s| s as &dyn Fn(u32) -> u32),
    );
    let stream_config = StreamConfig {
        buffer_size: buffer.size,
        ..supported.config()
    };
    if !stream_is_usable(stream_config.sample_rate, stream_config.channels) {
        return Err(Error::NotReady {
            rate: stream_config.sample_rate,
            channels: stream_config.channels,
        });
    }
    let main = main_channels(config.main, stream_config.channels);
    let info = StreamInfo {
        device: device_name,
        sample_rate,
        channels: stream_config.channels,
        buffer_frames: buffer.frames.map(in_engine),
        monitor: monitor_channels(config.monitor, stream_config.channels, main),
        main,
        sample_rates,
        buffer_range: buffer
            .range
            .map(|(min, max)| (in_engine(min), in_engine(max))),
        inputs: 0,
        low_rate: (sample_rate != stream_rate).then_some(stream_rate),
    };
    Ok(Opened {
        device,
        config: stream_config,
        info,
        current: device_rate,
    })
}

fn play(
    opened: &mut Opened,
    renderer: &Arc<Mutex<Renderer>>,
    stats: &Arc<Stats>,
    lost: &Arc<AtomicBool>,
    failed: &Arc<AtomicBool>,
) -> Result<stream_life::Output, Error> {
    let live = stream_life::Live::new();
    let (plays, reports) = (live.clone(), live.clone());
    let (stats, error_stats) = (Arc::clone(stats), Arc::clone(stats));
    let (renderer, lost) = (Arc::clone(renderer), Arc::clone(lost));
    let mut guard = stream_guard::RenderGuard::new(Arc::clone(failed));
    let channel_count = usize::from(opened.info.channels);
    let (engine_rate, device_rate) = (opened.info.sample_rate, opened.config.sample_rate);
    let mut down = low_rate::Down::new(engine_rate, device_rate, channel_count);
    let converted = down.is_some();
    if let Ok(mut r) = renderer.lock() {
        r.limit_waits();
        r.set_main_channels((
            usize::from(opened.info.main.0),
            usize::from(opened.info.main.1),
        ));
    }
    let monitor_channels = opened
        .info
        .monitor
        .map(|(l, r)| (usize::from(l), usize::from(r)));
    let stream = opened.device.build_output_stream::<f32, _, _>(
        opened.config,
        move |data, info| {
            if !plays.on() {
                data.fill(0.0);
                return;
            }
            let ts = info.timestamp();
            if let Some(latency) = ts.playback.checked_duration_since(ts.callback) {
                let nanos = u64::try_from(latency.as_nanos()).unwrap_or(u64::MAX);
                stats.output_latency_ns.store(nanos, Ordering::Relaxed);
            }
            let latency = ts.playback.checked_duration_since(ts.callback);
            match renderer.try_lock() {
                Ok(mut r) => {
                    if let Some(latency) = latency {
                        r.set_output_latency(latency);
                    }
                    guard.render(data, |out| match &mut down {
                        None => r.render(out, channel_count, monitor_channels),
                        Some(down) => down.fill(out, |block| {
                            r.render(block, channel_count, monitor_channels);
                        }),
                    });
                    if r.given_up() {
                        guard.give_up("a channel never came back from its worker");
                    }
                }
                Err(_) => data.fill(0.0),
            }
        },
        move |err| match err.kind() {
            // Replaced: what it says is no longer about the engine's stream.
            _ if !reports.on() => log::info!("audio: a stream given up: {err}"),
            ErrorKind::Xrun => {
                error_stats.xruns.fetch_add(1, Ordering::Relaxed);
            }
            kind if stream_guard::stops_stream(kind) => {
                log::warn!("audio device lost: {err}");
                lost.store(true, Ordering::Relaxed);
            }
            // The stream follows the system's output by itself; one made for
            // a call's rate is opened again for the new device.
            ErrorKind::DeviceChanged => {
                log::info!("audio: {err}");
                if converted {
                    lost.store(true, Ordering::Relaxed);
                }
            }
            _ => log::error!("audio stream error: {err}"),
        },
        None,
    )?;
    stream.play()?;
    if let Ok(n) = stream.buffer_size() {
        opened.info.buffer_frames = Some(low_rate::frames_at(n, device_rate, engine_rate));
    }
    Ok(stream_life::Output {
        _stream: stream,
        live,
    })
}

/// Counts the device's inputs without opening them (the channel choices),
/// and sets the session for whether they are wanted, before the output
/// opens. The session is switched only to what is wanted, never there and
/// back just to count: each switch is a route change, which reopens the
/// device, which would count again (a reopen every few seconds). Without
/// inputs wanted the count is what the playing session shows.
fn count_inputs(info: &mut StreamInfo, wanted: bool, session: Option<fn(bool)>) {
    if let Some(session) = session {
        session(wanted);
    }
    info.inputs = input::channels(&info.device, info.sample_rate);
}

/// Opens the device's inputs, if it has any and they are wanted.
fn open_input(info: &mut StreamInfo, wanted: bool) -> Option<input::Opened> {
    if !wanted {
        return None;
    }
    let opened = input::open(&info.device, info.sample_rate, MAX_BLOCK_FRAMES)?;
    info.inputs = opened.channels;
    Some(opened)
}

/// A reopen of the stream, ready to run on any thread (see
/// `Engine::begin_reopen`).
pub struct ReopenJob {
    config: Config,
    rate: u32,
    renderer: Arc<Mutex<Renderer>>,
    stats: Arc<Stats>,
    lost: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
    old: stream_life::Streams,
    inputs: bool,
}

impl std::fmt::Debug for ReopenJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReopenJob").finish_non_exhaustive()
    }
}

/// What a `ReopenJob` opened.
pub struct Reopened {
    stream: stream_life::Output,
    input: Option<input::Opened>,
    info: StreamInfo,
}

impl std::fmt::Debug for Reopened {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reopened")
            .field("info", &self.info)
            .finish_non_exhaustive()
    }
}

impl ReopenJob {
    /// Stops the old streams, opens the device and the new streams. Every
    /// step can wait on the device: not for the UI thread.
    pub fn run(mut self) -> Result<Reopened, Error> {
        let began = Instant::now();
        stream_life::close(std::mem::take(&mut self.old), stream_life::CLOSE_WAIT);
        let opened = match self.open(Ask::Wanted) {
            Err(Error::RateUnavailable(_)) => self.open(Ask::AsItIs),
            opened => opened,
        }?;
        log::info!(
            "audio reopened in {} ms: {:?}",
            began.elapsed().as_millis(),
            opened.info
        );
        Ok(opened)
    }

    fn open(&self, ask: Ask) -> Result<Reopened, Error> {
        let mut opened = open_device(&self.config, Some(self.rate), ask)?;
        if opened.info.sample_rate != self.rate {
            return Err(Error::RateUnavailable(self.rate));
        }
        count_inputs(&mut opened.info, self.inputs, self.config.input_session);
        // The stream is stopped: new workers for the new buffer's period and
        // started and ready before the callbacks begin.
        if let Ok(mut r) = self.renderer.lock() {
            r.restart_workers(opened.info.buffer_frames.unwrap_or(DEFAULT_BUFFER_FRAMES));
            // The time the streams were closed is not a stall.
            r.forget_last_callback();
        }
        self.lost.store(false, Ordering::Relaxed);
        let stream = play(
            &mut opened,
            &self.renderer,
            &self.stats,
            &self.lost,
            &self.failed,
        )
        .map_err(|e| {
            self.lost.store(true, Ordering::Relaxed);
            opened.refused(e)
        })?;
        let input = open_input(&mut opened.info, self.inputs);
        Ok(Reopened {
            stream,
            input,
            info: opened.info,
        })
    }
}

/// A close of the streams, ready to run on any thread (see
/// `Engine::begin_close`).
pub struct CloseJob {
    old: stream_life::Streams,
    stats: Arc<Stats>,
}

impl std::fmt::Debug for CloseJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CloseJob").finish_non_exhaustive()
    }
}

impl CloseJob {
    /// Stops the streams, which can wait on the device: not for the UI
    /// thread. The channel workers have nothing to wait for from then on and
    /// stay parked until `ReopenJob::run` starts new ones.
    pub fn run(self) {
        stream_life::close(self.old, stream_life::CLOSE_WAIT);
        // No callback renders: the last one's load is nobody's now.
        self.stats.load_permille.store(0, Ordering::Relaxed);
    }
}

impl Drop for Engine {
    /// Nothing waits for the streams to close: stopping one can block for
    /// good, and the app must still be able to end.
    fn drop(&mut self) {
        stream_life::close((self.stream.take(), self.input.take()), Duration::ZERO);
    }
}

impl Engine {
    pub fn start(config: &Config) -> Result<Self, Error> {
        match Self::start_at(config, Ask::Wanted) {
            Err(Error::RateUnavailable(_)) => Self::start_at(config, Ask::AsItIs),
            started => started,
        }
    }

    fn start_at(config: &Config, ask: Ask) -> Result<Self, Error> {
        let mut opened = open_device(config, None, ask)?;
        let (mut renderer, controller) = channel_for_device(
            opened.info.sample_rate,
            opened.info.buffer_frames.unwrap_or(DEFAULT_BUFFER_FRAMES),
        );
        if let Err(e) = renderer.prepare_off_thread() {
            // The decks start their keylock in place, as they did before.
            log::warn!("no keylock preparer thread: {e}");
        }
        count_inputs(&mut opened.info, config.inputs, config.input_session);
        // Before any callback runs: the feed goes straight in.
        let (input, input_meters) = open_input(&mut opened.info, config.inputs)
            .map(|o| {
                renderer.set_input(Some(o.feed));
                (o.stream, o.meters)
            })
            .unzip();
        let renderer = Arc::new(Mutex::new(renderer));
        let lost = Arc::new(AtomicBool::new(false));
        let failed = Arc::new(AtomicBool::new(false));
        let stream = play(&mut opened, &renderer, &controller.stats, &lost, &failed)
            .map_err(|e| opened.refused(e))?;
        log::info!("audio started: {:?}", opened.info);
        Ok(Self {
            stream: Some(stream),
            callback_watch: stream_life::CallbackWatch::default(),
            renderer: Some(renderer),
            controller,
            info: opened.info,
            lost,
            failed,
            input,
            input_meters,
            inputs_wanted: config.inputs,
            input_session: config.input_session,
            rest: Rest::No,
            offline: false,
        })
    }

    /// The stream stopped (device gone, rate changed, render given up): the
    /// app reopens it, or restarts the engine when `reopen` says so.
    pub fn lost(&self) -> bool {
        self.lost.load(Ordering::Relaxed) || self.failed.load(Ordering::Relaxed)
    }

    /// Whether the device is gone, also while its stream is being opened
    /// again; not when it was let go of on purpose.
    pub fn gone(&self) -> bool {
        !self.resting() && (self.lost() || (self.stream.is_none() && !self.offline))
    }

    /// Looks whether the open stream still asks for audio, and counts it as
    /// lost when it stopped without an error (a driver or the system's audio
    /// service can go that way). Called every frame. Not on iOS, where the
    /// system holds a stream back during a call and the app follows its
    /// audio session instead.
    pub fn watch_callbacks(&mut self, now: Instant) {
        if self.stream.is_none() || self.lost() || self.resting() || cfg!(target_os = "ios") {
            self.callback_watch.reset();
            return;
        }
        let callbacks = self.controller.stats.callbacks.load(Ordering::Relaxed);
        if self.callback_watch.stopped(callbacks, now) {
            log::warn!("audio device lost: it stopped asking for audio without an error");
            self.callback_watch.reset();
            self.lost.store(true, Ordering::Relaxed);
        }
    }

    /// A job of this engine ended without an answer. If it was to open the
    /// output, there is none now: the engine counts as lost.
    pub fn call_failed(&mut self) {
        if self.stream.is_none() && !self.resting() && !self.offline {
            self.lost.store(true, Ordering::Relaxed);
        }
    }

    /// While the stream is lost or closed on purpose nobody renders, so
    /// nobody would take the commands from their queue: this does, once per
    /// frame. Loads sent meanwhile land in their decks and wait there for the
    /// next stream; a deck started stands where it is until then.
    /// Does nothing while the stream runs, or when the render thread holds
    /// the renderer.
    pub fn serve_while_lost(&mut self) {
        if !self.lost() && !self.resting() {
            return;
        }
        if let Some(renderer) = &self.renderer
            && let Ok(mut renderer) = renderer.try_lock()
            && renderer.drain_idle()
            && self.rest == Rest::Resting
        {
            self.rest = Rest::Stirred;
        }
    }

    /// Whether the streams are closed on purpose (`begin_close`): no device
    /// is held, and none is lost.
    pub fn resting(&self) -> bool {
        self.rest != Rest::No
    }

    /// Whether the engine rests and a command that came meanwhile may sound
    /// though nothing plays in the state.
    pub fn stirred(&self) -> bool {
        self.rest == Rest::Stirred
    }

    /// An engine without a device, its renderer inside, closed on purpose
    /// (tests of what happens while the device is let go of).
    pub fn offline_resting(sample_rate: u32) -> Self {
        let (mut engine, renderer) = Self::offline(sample_rate);
        engine.renderer = Some(Arc::new(Mutex::new(renderer)));
        engine.rest = Rest::Resting;
        engine
    }

    /// An engine without a device that counts as lost, its renderer inside
    /// (tests of what happens while the device is gone).
    pub fn offline_lost(sample_rate: u32) -> Self {
        let (mut engine, renderer) = Self::offline(sample_rate);
        engine.renderer = Some(Arc::new(Mutex::new(renderer)));
        engine.lost.store(true, Ordering::Relaxed);
        engine
    }

    /// Opens the stream again. On an error the engine stays lost, so the app
    /// tries again later; `Error::needs_restart` says when only a new engine
    /// will play. Waits for the device: the app uses `begin_reopen` and runs
    /// the job on a thread of its own instead.
    pub fn reopen(&mut self, config: &Config) -> Result<(), Error> {
        match self.begin_reopen(config)? {
            Some(job) => self.finish_reopen(job.run()),
            None => Ok(()),
        }
    }

    /// The first half of `reopen`, cheap: hands the old streams (stopping
    /// one can wait on the device) and what opening the new ones needs to a
    /// job that may run on any thread. `None`: an engine without a device.
    /// Until `finish_reopen` the engine has no stream.
    pub fn begin_reopen(&mut self, config: &Config) -> Result<Option<ReopenJob>, Error> {
        self.rest = Rest::No;
        let Some(renderer) = self.renderer.clone().filter(|_| !self.offline) else {
            return Ok(None);
        };
        if self.failed.load(Ordering::Relaxed) {
            return Err(Error::RenderFailed);
        }
        self.input_session = config.input_session;
        Ok(Some(ReopenJob {
            config: config.clone(),
            rate: self.info.sample_rate,
            renderer,
            stats: Arc::clone(&self.controller.stats),
            lost: Arc::clone(&self.lost),
            failed: Arc::clone(&self.failed),
            old: (self.stream.take(), self.take_input()),
            inputs: self.inputs_wanted,
        }))
    }

    /// Closes the streams on purpose (nothing needs them): hands them to a
    /// job that may run on any thread. `None`: no stream is open. Commands
    /// sent meanwhile are taken by `serve_while_lost`, until
    /// `begin_reopen` opens a stream again from here.
    pub fn begin_close(&mut self) -> Option<CloseJob> {
        if !self.resting() {
            self.rest = Rest::Resting;
        }
        if self.stream.is_none() && self.input.is_none() {
            return None;
        }
        Some(CloseJob {
            old: (self.stream.take(), self.take_input()),
            stats: Arc::clone(&self.controller.stats),
        })
    }

    /// Whether the output stream is open.
    pub fn streaming(&self) -> bool {
        self.stream.is_some()
    }

    /// The second half of `reopen`, cheap: takes what the job opened. On an
    /// error the engine stays lost.
    pub fn finish_reopen(&mut self, done: Result<Reopened, Error>) -> Result<(), Error> {
        match done {
            Ok(done) => {
                self.stream = Some(done.stream);
                self.callback_watch.reset();
                self.info = done.info;
                if let Some(opened) = done.input {
                    self.put_input(opened);
                }
                Ok(())
            }
            Err(e) => {
                self.lost.store(true, Ordering::Relaxed);
                Err(e)
            }
        }
    }

    pub fn offline(sample_rate: u32) -> (Self, Renderer) {
        let (mut renderer, controller) = channel(sample_rate);
        renderer.prepare_inline();
        let info = StreamInfo {
            device: "offline".to_owned(),
            sample_rate,
            channels: 2,
            buffer_frames: None,
            monitor: None,
            main: (0, 1),
            sample_rates: vec![sample_rate],
            buffer_range: None,
            inputs: 0,
            low_rate: None,
        };
        (
            Self {
                stream: None,
                callback_watch: stream_life::CallbackWatch::default(),
                renderer: None,
                controller,
                info,
                lost: Arc::new(AtomicBool::new(false)),
                failed: Arc::new(AtomicBool::new(false)),
                input: None,
                input_meters: None,
                inputs_wanted: false,
                input_session: None,
                rest: Rest::No,
                offline: true,
            },
            renderer,
        )
    }

    pub fn info(&self) -> &StreamInfo {
        &self.info
    }

    /// Each device input's level meter; none while the inputs are closed
    /// (not wanted, or the device has none, or the engine plays offline).
    pub fn input_meters(&self) -> Option<&input_meter::InputMeters> {
        self.input_meters.as_deref()
    }

    pub fn controller(&mut self) -> &mut Controller {
        &mut self.controller
    }
}

/// Whether a device format can run an engine: a device that is changing
/// route can read 0 Hz, and a deck cannot be built for that.
#[must_use]
pub fn stream_is_usable(rate: u32, channels: u16) -> bool {
    rate > 0 && channels > 0
}

/// The main mix's channels: the pair asked for when the device has it, else
/// the first pair.
pub fn main_channels(requested: Option<(u16, u16)>, channels: u16) -> (u16, u16) {
    match requested {
        Some((l, r)) if l < channels && r < channels => (l, r),
        _ => (0, 1),
    }
}

/// The cue's channels: the pair asked for when the device has it; asked for
/// nothing, the first pair after the main mix's (a device with only the one
/// pair has none).
pub fn monitor_channels(
    requested: Option<(u16, u16)>,
    channels: u16,
    main: (u16, u16),
) -> Option<(u16, u16)> {
    match requested {
        Some((l, r)) => (l < channels && r < channels).then_some((l, r)),
        None => (0..channels.saturating_sub(1))
            .step_by(2)
            .map(|l| (l, l + 1))
            .find(|&(l, r)| l != main.0 && l != main.1 && r != main.0 && r != main.1),
    }
}

/// The device's channel count: the widest configuration it offers, never
/// fewer than its default format.
fn output_channels(default: u16, offered: &[u16]) -> u16 {
    offered.iter().copied().fold(default, u16::max)
}

fn send_clock(tap: &mut Option<MidiClockTap>, start: Instant, rate: u32, offset: f64, byte: u8) {
    if let Some(tap) = tap {
        let at = start + Duration::from_secs_f64(offset.max(0.0) / f64::from(rate));
        tap.push(ClockMessage { at, byte });
    }
}

fn on_air(channel: &ChannelState, crossfader: f32) -> bool {
    channel.fader != 0.0
        && match channel.assign {
            Assign::Thru => true,
            Assign::A => crossfader < 1.0,
            Assign::B => crossfader > 0.0,
        }
}

const COMMON_RATES: [u32; 6] = [44_100, 48_000, 88_200, 96_000, 176_400, 192_000];

fn offered_rates(ranges: &[(u32, u32)]) -> Vec<u32> {
    let mut rates: Vec<u32> = ranges
        .iter()
        .flat_map(|&(min, max)| {
            let common = COMMON_RATES
                .iter()
                .copied()
                .filter(move |r| (min..=max).contains(r));
            (min == max).then_some(min).into_iter().chain(common)
        })
        .collect();
    rates.sort_unstable();
    rates.dedup();
    rates
}

impl Error {
    /// The device is not there, or does not answer (yet): the app waits and
    /// looks again.
    pub fn device_missing(&self) -> bool {
        matches!(
            self,
            Self::NoDevice | Self::DeviceNotFound(_) | Self::NotReady { .. } | Self::Backend(_)
        )
    }

    /// Reopening cannot help: the device came back without the engine's
    /// sample rate, or the render failed. Any other error may pass (a device
    /// that is still waking up), so the reopen is tried again later.
    pub fn needs_restart(&self) -> bool {
        matches!(self, Self::RateUnavailable(_) | Self::RenderFailed)
    }
}

pub fn device_present(wanted: Option<&str>, available: &[String]) -> bool {
    match wanted {
        Some(name) => available.iter().any(|d| d == name),
        None => !available.is_empty(),
    }
}

pub fn output_devices() -> Vec<String> {
    cpal::default_host()
        .output_devices()
        .map_or_default(|devices| {
            devices
                .filter_map(|d| d.description().ok().map(|desc| desc.name().to_owned()))
                .collect()
        })
}

#[cfg(test)]
mod editor_tests;

#[cfg(test)]
mod tests {

    /// Counting the inputs sets the session once, to what is wanted: never
    /// to play and record and back, which on iOS is a route change each
    /// time, and a route change reopens the device (a reopen loop).
    #[test]
    fn counting_the_inputs_switches_the_session_only_to_what_is_wanted() {
        use std::sync::Mutex;
        static CALLS: Mutex<Vec<bool>> = Mutex::new(Vec::new());
        fn session(on: bool) {
            CALLS.lock().expect("calls").push(on);
        }
        let mut info = StreamInfo {
            device: "no such device here".to_owned(),
            sample_rate: 48_000,
            channels: 2,
            buffer_frames: None,
            monitor: None,
            main: (0, 1),
            sample_rates: Vec::new(),
            buffer_range: None,
            inputs: 0,
            low_rate: None,
        };
        super::count_inputs(&mut info, false, Some(session));
        super::count_inputs(&mut info, true, Some(session));
        assert_eq!(*CALLS.lock().expect("calls"), vec![false, true]);
    }

    /// The app runs the device calls on a thread of its own.
    #[test]
    fn the_engine_and_a_reopen_can_move_to_another_thread() {
        fn sendable<T: Send>() {}
        sendable::<Engine>();
        sendable::<ReopenJob>();
        sendable::<CloseJob>();
        sendable::<InputsJob>();
        sendable::<InputsDone>();
        sendable::<Reopened>();
    }

    #[test]
    fn an_engine_without_a_device_reopens_to_nothing() {
        let (mut engine, _renderer) = Engine::offline(RATE);
        assert!(matches!(engine.begin_reopen(&Config::default()), Ok(None)));
        assert!(engine.reopen(&Config::default()).is_ok());
    }
    use super::*;

    #[test]
    fn a_device_reading_zero_hertz_or_no_channels_is_not_ready() {
        assert!(stream_is_usable(44_100, 2));
        assert!(!stream_is_usable(0, 2));
        assert!(!stream_is_usable(48_000, 0));
        let error = Error::NotReady {
            rate: 0,
            channels: 2,
        };
        assert!(error.device_missing(), "the app waits and looks again");
        assert!(!error.needs_restart(), "a reopen may still do");
    }

    #[test]
    fn an_engine_without_a_stream_has_nothing_to_close() {
        let (mut engine, _renderer) = Engine::offline(RATE);
        assert!(!engine.streaming());
        assert!(engine.begin_close().is_none());
    }

    #[test]
    fn a_closed_stream_is_not_a_stall_when_the_next_one_opens() {
        let (mut renderer, controller) = channel(RATE);
        let mut out = vec![0.0; 192 * 2];
        renderer.render(&mut out, 2, None);
        std::thread::sleep(Duration::from_millis(60));
        renderer.forget_last_callback();
        renderer.render(&mut out, 2, None);
        assert_eq!(controller.stats().stalls, 0, "the gap was on purpose");
    }

    const RATE: u32 = 48_000;

    #[test]
    fn a_device_is_present_by_name_or_any_for_the_default() {
        let devices = vec!["Speakers".to_owned(), "S4".to_owned()];
        assert!(device_present(Some("S4"), &devices));
        assert!(!device_present(Some("X1"), &devices));
        assert!(device_present(None, &devices));
        assert!(!device_present(None, &[]));
        assert!(Error::DeviceNotFound("S4".into()).device_missing());
        let silent = cpal::Error::with_message(ErrorKind::DeviceNotAvailable, "timed out");
        assert!(
            Error::Backend(silent).device_missing(),
            "it may answer later"
        );
        assert!(!Error::RateUnavailable(44_100).device_missing());
    }

    #[test]
    fn only_a_lost_rate_or_a_failed_render_needs_a_new_engine() {
        assert!(Error::RateUnavailable(44_100).needs_restart());
        assert!(Error::RenderFailed.needs_restart());
        assert!(!Error::DeviceNotFound("S4".into()).needs_restart());
        assert!(!Error::NoDevice.needs_restart());
    }

    #[test]
    fn an_offline_engine_is_not_lost() {
        let (engine, _) = Engine::offline(RATE);
        assert!(!engine.lost());
    }

    #[test]
    fn a_shadow_engine_renders_in_the_callback_without_a_sound_and_goes_to_be_freed() {
        let (mut real, mut real_controller) = channel_with_workers(RATE, 0);
        let (shadow, mut shadow_controller) = channel_with_workers(RATE, 0);
        playing(&mut shadow_controller, 0);
        let reader = real_controller.stats_reader();
        let before = reader.histogram();
        real_controller
            .send(Command::Shadow(Some(Box::new(shadow))))
            .unwrap();
        let mut out = vec![1.0; 256 * 2];
        for _ in 0..4 {
            real.render(&mut out, 2, None);
        }
        assert!(
            out.iter().all(|x| *x == 0.0),
            "the shadow's sound is dropped"
        );
        assert!(shadow_controller.state().decks[0].playing, "it ran");
        assert_eq!(shadow_controller.stats().callbacks, 4, "once per block");
        let phase = reader.histogram().since(&before);
        assert_eq!(phase.total(), 4, "the real callback's load is counted");
        assert!(reader.take_worst() > Duration::ZERO);
        assert_eq!(reader.take_worst(), Duration::ZERO, "taken once");
        real_controller.send(Command::Shadow(None)).unwrap();
        real.render(&mut out, 2, None);
        assert!(matches!(
            real_controller.garbage.pop(),
            Ok(Garbage::Shadow(_))
        ));
        let calls = shadow_controller.stats().callbacks;
        real.render(&mut out, 2, None);
        assert_eq!(shadow_controller.stats().callbacks, calls, "it is gone");
    }

    /// With no stream nobody renders: the idle drain takes the queue, a load
    /// over a playing deck lands at once, and the state shows it.
    #[test]
    fn a_load_sent_while_the_device_is_lost_lands_and_the_queue_stays_free() {
        let (mut renderer, mut controller) = channel_with_workers(RATE, 0);
        controller
            .send(Command::Deck(0, DeckCommand::Load(tone_track())))
            .unwrap();
        controller
            .send(Command::Deck(0, DeckCommand::Play))
            .unwrap();
        let mut out = vec![0.0; 2 * 256];
        renderer.render(&mut out, 2, None);
        assert!(controller.state().decks[0].playing);
        let free = controller.commands.free_slots();
        for _ in 0..3 {
            controller
                .send(Command::Deck(0, DeckCommand::Load(tone_track())))
                .unwrap();
            controller
                .send(Command::Deck(1, DeckCommand::Load(tone_track())))
                .unwrap();
            renderer.drain_idle();
        }
        assert_eq!(
            controller.commands.free_slots(),
            free,
            "nothing waits in the queue"
        );
        let state = controller.state();
        assert!(state.decks[0].loaded && state.decks[1].loaded);
        assert!(renderer.held.is_none(), "no load waits for a fade");
    }

    #[test]
    fn serving_does_nothing_while_the_stream_is_fine() {
        let (mut engine, _renderer) = Engine::offline(RATE);
        engine
            .controller()
            .send(Command::Deck(0, DeckCommand::Load(tone_track())))
            .unwrap();
        engine.serve_while_lost();
        assert!(!engine.controller().state().decks[0].loaded);
    }

    #[test]
    fn a_lost_engine_serves_its_commands_itself() {
        let mut engine = Engine::offline_lost(RATE);
        assert!(engine.lost());
        engine
            .controller()
            .send(Command::Deck(0, DeckCommand::Load(tone_track())))
            .unwrap();
        engine.serve_while_lost();
        assert!(engine.controller().state().decks[0].loaded);
    }

    /// Closed on purpose: a deck started meanwhile plays in the state but
    /// stands still, however long no stream runs, and the next stream starts
    /// it from there.
    #[test]
    fn a_deck_started_while_the_engine_rests_starts_where_it_stood() {
        let mut engine = Engine::offline_resting(RATE);
        for command in [
            DeckCommand::Load(tone_track()),
            DeckCommand::Seek { seconds: 1.5 },
        ] {
            engine.controller().send(Command::Deck(0, command)).unwrap();
        }
        engine.serve_while_lost();
        engine
            .controller()
            .send(Command::Deck(0, DeckCommand::Play))
            .unwrap();
        for _ in 0..3 {
            std::thread::sleep(Duration::from_millis(5));
            engine.serve_while_lost();
        }
        let state = engine.controller().state().decks[0];
        assert!(state.playing && (state.position_s - 1.5).abs() < 1e-9);
        let renderer = engine.renderer.clone().expect("its renderer");
        let mut out = vec![0.0; 2 * 480];
        let mut renderer = renderer.lock().expect("the renderer");
        renderer.render(&mut out, 2, None);
        let at = engine.controller().state().decks[0].position_s;
        assert!((1.5..=1.511).contains(&at), "one block on: {at}");
    }

    #[test]
    fn a_close_rests_until_a_reopen_and_is_not_a_loss() {
        let (mut engine, _renderer) = Engine::offline(RATE);
        assert!(!engine.resting());
        assert!(engine.begin_close().is_none(), "no stream to hand over");
        assert!(engine.resting() && !engine.lost());
        assert!(matches!(engine.begin_reopen(&Config::default()), Ok(None)));
        assert!(!engine.resting());
    }

    /// The Link session's tempo reaches the clock without a callback.
    #[test]
    fn a_session_tempo_is_taken_while_the_engine_rests() {
        let mut engine = Engine::offline_resting(RATE);
        for command in [
            SyncCommand::SetLink(true),
            SyncCommand::SetSessionBpm(133.0),
        ] {
            engine.controller().send(Command::Sync(command)).unwrap();
        }
        engine.serve_while_lost();
        let bpm = engine.controller().state().sync.clock_bpm;
        assert!((bpm - 133.0).abs() < 1e-9, "{bpm}");
    }

    /// An effect can sound with nothing playing (the noises); a fader cannot.
    #[test]
    fn an_effect_moved_while_the_engine_rests_stirs_it() {
        let mut engine = Engine::offline_resting(RATE);
        let fader = Command::Mixer(fades_mixer::Command::Fader(0, 0.5));
        engine.controller().send(fader).unwrap();
        engine.serve_while_lost();
        assert!(!engine.stirred());
        let noise = Command::Fx(FxCommand::MixerFxOn(0, true));
        engine.controller().send(noise).unwrap();
        engine.serve_while_lost();
        engine.serve_while_lost();
        assert!(engine.stirred(), "until a stream opens");
        assert!(matches!(engine.begin_reopen(&Config::default()), Ok(None)));
        assert!(!engine.stirred());
    }

    /// An outside clock that runs while no stream does neither fills its
    /// queue nor arrives in one burst.
    #[test]
    fn an_outside_clock_is_read_while_the_engine_rests() {
        let mut engine = Engine::offline_resting(RATE);
        let (sink, feed) = midi_clock_input();
        engine
            .controller()
            .send(Command::MidiClock(MidiClockCommand::Input(Some(feed))))
            .unwrap();
        engine.serve_while_lost();
        sink.push(ClockInput {
            at: Instant::now(),
            status: 0xF8,
            spp: 0,
        });
        engine.serve_while_lost();
        let renderer = engine.renderer.clone().expect("its renderer");
        let mut renderer = renderer.lock().expect("the renderer");
        let feed = renderer.midi_clock_input.as_mut().expect("the feed");
        assert!(feed.pop().is_none(), "nothing left for the first callback");
    }

    fn tone_track() -> Arc<Track> {
        Arc::new(Track::from_stereo(
            RATE,
            [0.5, -0.5].repeat(RATE as usize * 4),
        ))
    }

    fn playing(controller: &mut Controller, deck: usize) {
        controller
            .send(Command::Deck(deck, DeckCommand::Load(tone_track())))
            .unwrap();
        controller
            .send(Command::Deck(deck, DeckCommand::Play))
            .unwrap();
        controller
            .send(Command::Mixer(MixerCommand::MasterVolume(1.0)))
            .unwrap();
        controller
            .send(Command::Mixer(MixerCommand::Limiter(false)))
            .unwrap();
        controller
            .send(Command::Mixer(MixerCommand::Headroom(0.0)))
            .unwrap();
    }

    fn stems() -> Arc<Stems> {
        Arc::new(Stems(std::array::from_fn(|k| {
            Track::from_stereo(RATE, [0.1 * (k + 1) as f32; 2].repeat(RATE as usize * 4))
        })))
    }

    fn stem_deck(controller: &mut Controller) {
        controller
            .send(Command::Deck(0, DeckCommand::LoadStems(stems())))
            .unwrap();
        controller
            .send(Command::Deck(0, DeckCommand::Play))
            .unwrap();
        for c in [
            MixerCommand::MasterVolume(1.0),
            MixerCommand::Limiter(false),
            MixerCommand::Headroom(0.0),
        ] {
            controller.send(Command::Mixer(c)).unwrap();
        }
    }

    #[test]
    fn a_stem_deck_plays_the_stems_through_their_controls() {
        let (mut renderer, mut controller) = channel(RATE);
        stem_deck(&mut controller);
        let mut out = vec![0.0; 4_800 * 2];
        renderer.render(&mut out, 2, None);
        assert!(controller.state().decks[0].stems);
        let last = out[out.len() - 2];
        assert!((last - 1.0).abs() < 0.01, "all four: {last}");
        let mute = StemControls {
            mute: true,
            ..StemControls::default()
        };
        let half = StemControls {
            volume: 0.5,
            ..StemControls::default()
        };
        for (stem, c) in [(3, mute), (1, half)] {
            controller
                .send(Command::Stem(0, StemCommand::Controls(stem, c)))
                .unwrap();
        }
        renderer.render(&mut out, 2, None);
        let last = out[out.len() - 2];
        assert!((last - (0.1 + 0.1 + 0.3)).abs() < 0.01, "{last}");
    }

    /// What a deck playing its stems sounds like, with an effect of FX unit
    /// 1 on its channel or without.
    fn stems_through_an_effect(on: bool) -> Vec<f32> {
        let (mut renderer, mut controller) = channel(RATE);
        stem_deck(&mut controller);
        for c in [
            FxCommand::SetMode(0, FxMode::Single),
            FxCommand::SetEffect {
                unit: 0,
                slot: 0,
                effects: std::array::from_fn(|_| create_effect(EffectKind::Reverb, RATE)),
            },
            FxCommand::Assign {
                channel: 0,
                unit: 0,
                on: true,
            },
            FxCommand::SetDryWet(0, 1.0),
            FxCommand::SetOn(0, on),
        ] {
            controller.send(Command::Fx(c)).unwrap();
        }
        let mut out = vec![0.0; 4_800 * 2];
        renderer.render(&mut out, 2, None);
        assert!(controller.state().decks[0].stems);
        out
    }

    #[test]
    fn an_fx_unit_is_heard_on_a_deck_that_plays_its_stems() {
        let (dry, wet) = (
            stems_through_an_effect(false),
            stems_through_an_effect(true),
        );
        let most = dry
            .iter()
            .zip(&wet)
            .fold(0.0f32, |m, (d, w)| m.max((d - w).abs()));
        assert!(most > 0.01, "the effect changes the sound: {most}");
    }

    #[test]
    fn a_growing_deck_plays_the_mix_where_stems_are_missing() {
        let (mut renderer, mut controller) = channel(RATE);
        let mix = Arc::new(Track::from_stereo(
            RATE,
            [0.6; 2].repeat(fades_deck::growing::BLOCK * 2),
        ));
        let growing = Arc::new(fades_deck::GrowingStems::new(Arc::clone(&mix)));
        controller
            .send(Command::Deck(0, DeckCommand::Load(mix)))
            .unwrap();
        controller
            .send(Command::Deck(0, DeckCommand::Grow(Arc::clone(&growing))))
            .unwrap();
        stem_deck_settings(&mut controller);
        let mute = StemControls {
            mute: true,
            ..StemControls::default()
        };
        for stem in 0..STEMS {
            controller
                .send(Command::Stem(0, StemCommand::Controls(stem, mute)))
                .unwrap();
        }
        let mut out = vec![0.0; 4_800 * 2];
        renderer.render(&mut out, 2, None);
        assert!(controller.state().decks[0].stems);
        let last = out[out.len() - 2];
        assert!(
            (last - 0.6).abs() < 0.01,
            "the mix, untouched by the muted stems: {last}"
        );
        let len = 2 * growing.block_frames(0).len();
        let block =
            fades_deck::StemBlock::new(std::array::from_fn(|_| vec![0.15; len].into_boxed_slice()));
        assert!(growing.publish(0, Arc::new(block)));
        for _ in 0..10 {
            renderer.render(&mut out, 2, None);
        }
        let last = out[out.len() - 2];
        assert!(last.abs() < 0.01, "stems ready, all muted: {last}");
        for stem in 0..STEMS {
            controller
                .send(Command::Stem(
                    0,
                    StemCommand::Controls(stem, StemControls::default()),
                ))
                .unwrap();
        }
        renderer.render(&mut out, 2, None);
        let last = out[out.len() - 2];
        assert!((last - 0.6).abs() < 0.01, "the four stems: {last}");
        controller
            .send(Command::Deck(0, DeckCommand::Unload))
            .unwrap();
        renderer.render(&mut out, 2, None);
        assert!(
            matches!(
                controller.garbage.pop(),
                Ok(Garbage::Material(Material::Track(_)))
            ),
            "the plain track the stems replaced"
        );
    }

    #[test]
    fn fine_keylock_engines_are_built_and_freed_off_the_audio_thread() {
        let (mut renderer, mut controller) = channel(RATE);
        let mut out = vec![0.0f32; 2 * 256];
        assert!(
            controller
                .keylock_command(0, KeylockEngine::Light)
                .is_none(),
            "decks start on Light"
        );
        let fine = controller.keylock_command(0, KeylockEngine::Fine).unwrap();
        assert!(controller.keylock_command(0, KeylockEngine::Fine).is_none());
        controller.send(fine).unwrap();
        renderer.render(&mut out, 2, None);
        assert_eq!(
            controller.state().decks[0].keylock_engine,
            KeylockEngine::Fine
        );
        let light = controller.keylock_command(0, KeylockEngine::Light).unwrap();
        controller.send(light).unwrap();
        renderer.render(&mut out, 2, None);
        assert!(
            matches!(controller.garbage.pop(), Ok(Garbage::Keylock(_))),
            "the Fine engines come back to be freed"
        );
        assert!(
            controller
                .keylock_command(SLOTS, KeylockEngine::Fine)
                .is_none()
        );
    }

    fn stem_deck_settings(controller: &mut Controller) {
        controller
            .send(Command::Deck(0, DeckCommand::Play))
            .unwrap();
        for c in [
            MixerCommand::MasterVolume(1.0),
            MixerCommand::Limiter(false),
            MixerCommand::Headroom(0.0),
        ] {
            controller.send(Command::Mixer(c)).unwrap();
        }
    }

    #[test]
    fn the_stems_mastering_runs_after_them() {
        let (mut renderer, mut controller) = channel(RATE);
        stem_deck(&mut controller);
        let mut settings = StemMasterSettings::default();
        settings.compressor.enabled = true;
        settings.compressor.input_gain_db = 6.0;
        let master = Box::new(StemMaster::new(&settings, f64::from(RATE)));
        controller
            .send(Command::Stem(0, StemCommand::Mastering(Some(master))))
            .unwrap();
        let mute = StemControls {
            mute: true,
            ..StemControls::default()
        };
        for stem in 1..STEMS {
            controller
                .send(Command::Stem(0, StemCommand::Controls(stem, mute)))
                .unwrap();
        }
        let mut out = vec![0.0; 4_800 * 2];
        renderer.render(&mut out, 2, None);
        let want = 0.1 * (0.5 + 0.5 * 10f32.powf(6.0 / 20.0) * 10f32.powf(0.117_27));
        let last = out[out.len() - 2];
        assert!((last - want).abs() < 0.01, "{last} vs {want}");
        controller
            .send(Command::Stem(0, StemCommand::Mastering(None)))
            .unwrap();
        renderer.render(&mut out, 2, None);
        assert!(matches!(
            controller.garbage.pop(),
            Ok(Garbage::StemMaster(_))
        ));
    }

    #[test]
    fn renders_decks_through_mixer_and_publishes_state() {
        let (mut renderer, mut controller) = channel(RATE);
        playing(&mut controller, 1);
        let mut out = vec![0.0; 4_800 * 2];
        renderer.render(&mut out, 2, None);
        let state = controller.state();
        assert!(state.decks[1].loaded && state.decks[1].playing);
        assert!(!state.decks[0].loaded);
        assert!((state.decks[1].position_s - 0.1).abs() < 1e-3);
        assert!(
            (out[out.len() - 2] - 0.5).abs() < 0.01,
            "{}",
            out[out.len() - 2]
        );
        assert!(state.mixer.channel_peaks[1] > 0.4);
        assert_eq!(controller.stats().callbacks, 1);
    }

    #[test]
    fn a_device_that_stops_calling_for_a_while_is_counted_as_a_stall() {
        let (mut renderer, controller) = channel(RATE);
        let mut out = vec![0.0; 192 * 2];
        renderer.render(&mut out, 2, None);
        renderer.render(&mut out, 2, None);
        assert_eq!(controller.stats().stalls, 0, "callbacks in a row");
        let block = Duration::from_secs_f64(192.0 / f64::from(RATE));
        assert_eq!(stalled_after(block), Duration::from_millis(50));
        assert_eq!(
            stalled_after(Duration::from_millis(20)),
            Duration::from_millis(80)
        );
        std::thread::sleep(Duration::from_millis(60));
        renderer.render(&mut out, 2, None);
        let stats = controller.stats();
        assert_eq!(stats.stalls, 1);
        assert!(stats.last_stall >= Duration::from_millis(60));
    }

    #[test]
    fn a_live_input_deck_plays_its_input_through_the_channel() {
        let (mut renderer, mut controller) = channel(RATE);
        let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(65_536);
        for _ in 0..4_800 {
            for v in [0.0, 0.0, 0.25, 0.25] {
                producer.push(v).unwrap();
            }
        }
        renderer.set_input(Some(input::InputFeed::new(consumer, 4, MAX_BLOCK_FRAMES)));
        controller
            .send(Command::LiveInput(2, Some((2, 3))))
            .unwrap();
        let mut out = vec![0.0; 1_024 * 2];
        renderer.render(&mut out, 2, None);
        let state = controller.state();
        assert!(
            state.mixer.channel_peaks[2] > 0.2,
            "{:?}",
            state.mixer.channel_peaks
        );
        assert!(out[out.len() - 2].abs() > 0.1);
        controller.send(Command::LiveInput(2, None)).unwrap();
        renderer.render(&mut out, 2, None);
        renderer.render(&mut out, 2, None);
        assert!(out[out.len() - 2].abs() < 1e-6);
    }

    #[test]
    fn a_mono_live_input_plays_centred_on_both_sides() {
        let (mut renderer, mut controller) = channel(RATE);
        let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(65_536);
        for _ in 0..4_800 {
            for v in [0.0, 0.25, 0.0, 0.0] {
                producer.push(v).unwrap();
            }
        }
        renderer.set_input(Some(input::InputFeed::new(consumer, 4, MAX_BLOCK_FRAMES)));
        controller
            .send(Command::LiveInput(2, Some((1, 1))))
            .unwrap();
        let mut out = vec![0.0; 1_024 * 2];
        renderer.render(&mut out, 2, None);
        let (l, r) = (out[out.len() - 2], out[out.len() - 1]);
        assert!(l.abs() > 0.1, "{l}");
        assert_eq!(l.to_bits(), r.to_bits(), "the same on both sides");
    }

    #[test]
    fn the_mix_recorder_can_record_an_input_instead_of_the_master() {
        let (mut renderer, mut controller) = channel(RATE);
        playing(&mut controller, 0);
        let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(65_536);
        for _ in 0..4_800 {
            for v in [0.0, 0.0, 0.25, 0.25] {
                producer.push(v).unwrap();
            }
        }
        renderer.set_input(Some(input::InputFeed::new(consumer, 4, MAX_BLOCK_FRAMES)));
        let (tap, mut feed) = record_tap(RATE, 1.0);
        controller.send(Command::RecordTap(Some(tap))).unwrap();
        controller
            .send(Command::RecordSource(RecordSource::Input(Some((2, 3)))))
            .unwrap();
        let mut out = vec![0.0; 2 * 512];
        renderer.render(&mut out, 2, None);
        let mut recorded = Vec::new();
        feed.drain(&mut recorded);
        assert!(
            recorded.iter().all(|x| (x - 0.25).abs() < 1e-6),
            "the input, not deck A"
        );
        controller
            .send(Command::RecordSource(RecordSource::Input(None)))
            .unwrap();
        renderer.render(&mut out, 2, None);
        recorded.clear();
        feed.drain(&mut recorded);
        assert!(!recorded.is_empty() && recorded.iter().all(|x| *x == 0.0));
    }

    #[test]
    fn routes_cue_to_monitor_channels() {
        let (mut renderer, mut controller) = channel(RATE);
        playing(&mut controller, 0);
        controller
            .send(Command::Mixer(MixerCommand::Fader(0, 0.0)))
            .unwrap();
        controller
            .send(Command::Mixer(MixerCommand::Cue(0, true)))
            .unwrap();
        controller
            .send(Command::Mixer(MixerCommand::CueVolume(1.0)))
            .unwrap();
        let mut out = vec![9.0; 4 * 4_800];
        renderer.render(&mut out, 4, Some((2, 3)));
        let last = &out[out.len() - 4..];
        assert!(
            last[0].abs() < 1e-3 && last[1].abs() < 1e-3,
            "master silent: {last:?}"
        );
        assert!(
            (last[2] - 0.5).abs() < 0.01 && (last[3] + 0.5).abs() < 0.01,
            "cue: {last:?}"
        );
    }

    #[test]
    fn an_external_mixer_gets_each_deck_and_the_preview_on_their_pairs() {
        let (mut renderer, mut controller) = channel(RATE);
        playing(&mut controller, 0);
        controller
            .send(Command::Preview(DeckCommand::Load(tone_track())))
            .unwrap();
        controller
            .send(Command::Preview(DeckCommand::Play))
            .unwrap();
        let mut pairs = ExternalOutputs::default();
        pairs.decks[0] = Some((2, 3));
        pairs.decks[1] = Some((4, 5));
        pairs.preview = Some((6, 7));
        controller
            .send(Command::Outputs(Outputs::External(pairs)))
            .unwrap();
        let mut out = vec![9.0; 8 * 4_800];
        renderer.render(&mut out, 8, Some((0, 1)));
        let last = &out[out.len() - 8..];
        assert!(last[..2].iter().all(|x| x.abs() < 1e-6), "{last:?}");
        assert!(
            (last[2] - 0.5).abs() < 0.01 && (last[3] + 0.5).abs() < 0.01,
            "{last:?}"
        );
        assert!(last[4..6].iter().all(|x| x.abs() < 1e-6), "deck B stopped");
        assert!((last[6] - 0.5).abs() < 0.01, "preview: {last:?}");
        playing(&mut controller, 1);
        pairs.decks[1] = Some((2, 3));
        controller
            .send(Command::Outputs(Outputs::External(pairs)))
            .unwrap();
        renderer.render(&mut out, 8, None);
        let last = &out[out.len() - 8..];
        assert!((last[2] - 1.0).abs() < 0.02, "{last:?}");
    }

    /// The effects' send on `send`, its return on `back`, with the inputs
    /// at 0.4 and 0.2: the last frame of four outputs.
    fn effect_loop(send: (u16, u16), back: (u16, u16)) -> Vec<f32> {
        let (mut renderer, mut controller) = channel(RATE);
        let frames = 512;
        let (mut producer, consumer) = rtrb::RingBuffer::new(2 * frames);
        for _ in 0..frames {
            producer.push(0.4).unwrap();
            producer.push(0.2).unwrap();
        }
        let feed = input::InputFeed::new(consumer, 2, frames);
        let pairs = ExternalOutputs {
            fx_return: Some(back),
            ..ExternalOutputs::default()
        };
        for command in [
            Command::Input(Some(Box::new(feed))),
            Command::SendInput(Some(send)),
            Command::Outputs(Outputs::External(pairs)),
        ] {
            controller.send(command).unwrap();
        }
        let mut out = vec![0.0; 4 * frames];
        renderer.render(&mut out, 4, None);
        out[out.len() - 4..].to_vec()
    }

    #[test]
    fn the_effects_send_and_return_work_in_stereo_and_in_mono() {
        let near = |got: &[f32], want: [f32; 4]| {
            assert!(
                got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-3),
                "{got:?} is not {want:?}"
            );
        };
        near(&effect_loop((0, 1), (2, 3)), [0.0, 0.0, 0.4, 0.2]);
        // One input goes to both sides.
        near(&effect_loop((1, 1), (2, 3)), [0.0, 0.0, 0.2, 0.2]);
        // One output gets both sides, no louder than they are.
        near(&effect_loop((0, 1), (3, 3)), [0.0, 0.0, 0.0, 0.3]);
        near(&effect_loop((0, 0), (2, 2)), [0.0, 0.0, 0.4, 0.0]);
    }

    #[test]
    fn an_offline_engine_renders_when_asked() {
        let (mut engine, mut renderer) = Engine::offline(RATE);
        assert_eq!(engine.info().device, "offline");
        playing(engine.controller(), 0);
        let mut out = vec![0.0; 2 * 4_800];
        renderer.render(&mut out, 2, None);
        assert!(engine.controller().state().decks[0].playing);
        assert!(out.iter().any(|s| s.abs() > 0.01), "the deck is heard");
    }

    #[test]
    fn preview_is_heard_on_the_cue_output_only() {
        let (mut renderer, mut controller) = channel(48_000);
        controller
            .send(Command::Preview(DeckCommand::Load(tone_track())))
            .unwrap();
        controller
            .send(Command::Preview(DeckCommand::Play))
            .unwrap();
        controller
            .send(Command::Mixer(MixerCommand::CueVolume(1.0)))
            .unwrap();
        let mut out = vec![0.0f32; 4 * 4096];
        renderer.render(&mut out, 4, Some((2, 3)));
        renderer.render(&mut out, 4, Some((2, 3)));
        let peak = |ch: usize| out.chunks(4).map(|f| f[ch].abs()).fold(0.0f32, f32::max);
        assert!(peak(2) > 0.01, "cue output carries the preview");
        assert!(peak(0) < 1e-6, "the master does not");
        assert!(controller.state().preview.playing);
    }

    #[test]
    fn without_a_cue_output_the_preview_is_heard_on_the_main_one_unless_a_deck_plays() {
        let (mut renderer, mut controller) = channel(48_000);
        controller
            .send(Command::Preview(DeckCommand::Load(tone_track())))
            .unwrap();
        controller
            .send(Command::Preview(DeckCommand::Play))
            .unwrap();
        let peak = |renderer: &mut Renderer| {
            let mut out = vec![0.0f32; 2 * 4096];
            for _ in 0..4 {
                renderer.render(&mut out, 2, None);
            }
            out.iter().fold(0.0f32, |p, s| p.max(s.abs()))
        };
        assert!(peak(&mut renderer) > 0.01, "a laptop's speakers");
        controller
            .send(Command::Deck(
                0,
                DeckCommand::Load(Arc::new(Track::from_stereo(
                    RATE,
                    vec![0.0; 8 * RATE as usize],
                ))),
            ))
            .unwrap();
        controller
            .send(Command::Deck(0, DeckCommand::Play))
            .unwrap();
        assert!(peak(&mut renderer) < 1e-6, "never over a playing deck");
        controller
            .send(Command::Deck(0, DeckCommand::Pause))
            .unwrap();
        assert!(peak(&mut renderer) > 0.01, "back once it stops");
        controller
            .send(Command::Preview(DeckCommand::Pause))
            .unwrap();
        assert!(peak(&mut renderer) < 1e-6, "and silent when paused");
    }

    #[test]
    fn a_channel_is_on_air_unless_its_fader_or_the_crossfader_shuts_it() {
        let channel = |fader, assign| ChannelState {
            fader,
            assign,
            ..ChannelState::default()
        };
        assert!(on_air(&channel(0.5, Assign::Thru), 1.0));
        assert!(!on_air(&channel(0.0, Assign::Thru), 0.5));
        assert!(on_air(&channel(1.0, Assign::A), 0.99));
        assert!(!on_air(&channel(1.0, Assign::A), 1.0));
        assert!(!on_air(&channel(1.0, Assign::B), 0.0));
        assert!(on_air(&channel(1.0, Assign::B), 0.01));
    }

    #[test]
    fn offered_rates_list_fixed_rates_and_common_ones_in_ranges() {
        assert_eq!(
            offered_rates(&[(48_000, 48_000), (44_100, 44_100), (48_000, 48_000)]),
            [44_100, 48_000]
        );
        assert_eq!(
            offered_rates(&[(8_000, 96_000), (192_000, 192_000)]),
            [44_100, 48_000, 88_200, 96_000, 192_000]
        );
        assert_eq!(offered_rates(&[]), Vec::<u32>::new());
    }

    #[test]
    fn output_channels_count_every_subdevice() {
        assert_eq!(output_channels(2, &[6, 6]), 6);
        assert_eq!(output_channels(4, &[]), 4);
        assert_eq!(output_channels(4, &[2]), 4);
    }

    #[test]
    fn monitor_channel_choice() {
        let first = (0, 1);
        assert_eq!(monitor_channels(None, 2, first), None);
        assert_eq!(monitor_channels(None, 4, first), Some((2, 3)));
        assert_eq!(monitor_channels(Some((4, 5)), 6, first), Some((4, 5)));
        assert_eq!(
            monitor_channels(Some((4, 5)), 4, first),
            None,
            "missing pair: no cue"
        );
        assert_eq!(monitor_channels(Some((u16::MAX, u16::MAX)), 8, first), None);
        // The main mix on another pair: the cue takes the first one left.
        assert_eq!(monitor_channels(None, 4, (2, 3)), Some((0, 1)));
        assert_eq!(monitor_channels(None, 6, (0, 1)), Some((2, 3)));
        assert_eq!(monitor_channels(None, 6, (2, 3)), Some((0, 1)));
    }

    #[test]
    fn main_channel_choice() {
        assert_eq!(main_channels(None, 2), (0, 1));
        assert_eq!(main_channels(Some((2, 3)), 4), (2, 3));
        assert_eq!(
            main_channels(Some((2, 3)), 2),
            (0, 1),
            "missing pair: the first"
        );
    }

    #[test]
    fn the_main_mix_leaves_on_the_chosen_channels() {
        let (mut renderer, mut controller) = channel(RATE);
        playing(&mut controller, 0);
        renderer.set_main_channels((2, 3));
        let mut out = vec![0.0; 256 * 4];
        renderer.render(&mut out, 4, None);
        let heard = |c: usize| out.as_chunks::<4>().0.iter().any(|f| f[c].abs() > 1e-6);
        assert!(heard(2) && heard(3), "on the chosen pair");
        assert!(!heard(0) && !heard(1), "not on the first");
    }

    #[test]
    fn mono_device_gets_mid() {
        let (mut renderer, mut controller) = channel(RATE);
        playing(&mut controller, 0);
        let mut out = vec![9.0; 4_800];
        renderer.render(&mut out, 1, None);
        assert!(out[out.len() - 1].abs() < 1e-3);
    }

    #[test]
    fn splits_large_callbacks() {
        let (mut renderer, mut controller) = channel(RATE);
        playing(&mut controller, 0);
        let mut out = vec![0.0; (MAX_BLOCK_FRAMES * 2 + 10) * 2];
        renderer.render(&mut out, 2, None);
        let expected = (MAX_BLOCK_FRAMES * 2 + 10) as f64 / f64::from(RATE);
        assert!((controller.state().decks[0].position_s - expected).abs() < 1e-6);
    }

    #[test]
    fn replaced_tracks_come_back_for_freeing() {
        let (mut renderer, mut controller) = channel(RATE);
        let first = tone_track();
        controller
            .send(Command::Deck(0, DeckCommand::Load(Arc::clone(&first))))
            .unwrap();
        controller
            .send(Command::Deck(0, DeckCommand::Load(tone_track())))
            .unwrap();
        renderer.render(&mut [0.0; 2], 2, None);
        assert_eq!(
            Arc::strong_count(&first),
            2,
            "old track parked in the garbage queue"
        );
        controller.collect_garbage();
        assert_eq!(Arc::strong_count(&first), 1);
    }

    #[test]
    fn the_record_tap_gets_the_master_as_heard() {
        let (mut renderer, mut controller) = channel(RATE);
        let sound = fx_pattern::Sound {
            name: "kick".into(),
            samples: vec![0.5; 4000].into(),
            rate: RATE as f32,
            level: 1.0,
            patterns: [fx_pattern::Steps {
                bits: u64::MAX,
                per_beat: 4,
            }; fx_pattern::PATTERNS],
        };
        let (tap, mut feed) = record_tap(RATE, 1.0);
        for c in [
            FxCommand::SetMode(0, FxMode::DrumMachine),
            FxCommand::SetKit {
                unit: 0,
                players: std::array::from_fn(|_| {
                    Box::new(DrumMachine::new(std::slice::from_ref(&sound), RATE))
                }),
            },
            FxCommand::Assign {
                channel: 0,
                unit: 0,
                on: true,
            },
            FxCommand::SetDryWet(0, 1.0),
            FxCommand::SetOn(0, true),
        ] {
            controller.send(Command::Fx(c)).unwrap();
        }
        controller.send(Command::RecordTap(Some(tap))).unwrap();
        let mut out = vec![0.0; 2 * 512];
        for _ in 0..40 {
            renderer.render(&mut out, 2, None);
        }
        let mut recorded = Vec::new();
        feed.drain(&mut recorded);
        assert_eq!(recorded.len(), 40 * 1024, "every block");
        let peak = recorded.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(
            peak > 0.1,
            "the kit on an empty deck reaches the master: {peak}"
        );
    }

    #[test]
    fn the_key_tap_gets_the_master_beside_the_recorder() {
        let (mut renderer, mut controller) = channel(RATE);
        playing(&mut controller, 0);
        let (tap, mut feed) = record_tap(RATE, 1.0);
        let (record, mut recorded) = record_tap(RATE, 1.0);
        controller.send(Command::KeyTap(Some(tap))).unwrap();
        controller.send(Command::RecordTap(Some(record))).unwrap();
        let mut out = vec![0.0; 2 * 512];
        for _ in 0..4 {
            renderer.render(&mut out, 2, None);
        }
        let (mut heard, mut kept) = (Vec::new(), Vec::new());
        feed.drain(&mut heard);
        recorded.drain(&mut kept);
        assert_eq!(heard.len(), 4 * 1024, "every block");
        assert_eq!(heard, kept, "the same master as the recorder");
        controller.send(Command::KeyTap(None)).unwrap();
        renderer.render(&mut out, 2, None);
        feed.drain(&mut heard);
        assert_eq!(heard.len(), 4 * 1024, "nothing once removed");
    }

    #[test]
    fn the_drum_machine_runs_on_the_clock_beside_a_stopped_deck() {
        let (mut renderer, mut controller) = channel(RATE);
        let sound = fx_pattern::Sound {
            name: "kick".into(),
            samples: vec![0.5; 4000].into(),
            rate: RATE as f32,
            level: 1.0,
            patterns: [fx_pattern::Steps {
                bits: u64::MAX,
                per_beat: 4,
            }; fx_pattern::PATTERNS],
        };
        let silent = Arc::new(Track::from_stereo(RATE, vec![0.0; 2 * RATE as usize * 4]));
        controller
            .send(Command::Deck(0, DeckCommand::Load(silent)))
            .unwrap();
        controller
            .send(Command::Deck(
                0,
                DeckCommand::SetGrid(Some(Grid::new(120.0, 0.0))),
            ))
            .unwrap();
        for c in [
            FxCommand::SetMode(0, FxMode::DrumMachine),
            FxCommand::SetKit {
                unit: 0,
                players: std::array::from_fn(|_| {
                    Box::new(DrumMachine::new(std::slice::from_ref(&sound), RATE))
                }),
            },
            FxCommand::Assign {
                channel: 0,
                unit: 0,
                on: true,
            },
            FxCommand::SetDryWet(0, 1.0),
            FxCommand::SetOn(0, true),
        ] {
            controller.send(Command::Fx(c)).unwrap();
        }
        let mut out = vec![0.0; 2 * 512];
        let mut peak = 0.0f32;
        for _ in 0..40 {
            renderer.render(&mut out, 2, None);
            peak = out.iter().fold(peak, |m, x| m.max(x.abs()));
        }
        assert!(peak > 0.1, "the kit is heard: {peak}");
    }

    #[test]
    fn the_midi_clock_starts_on_a_beat_and_ticks_24_a_beat() {
        let (mut renderer, mut controller) = channel(RATE);
        let (tap, mut feed) = midi_clock_tap();
        controller
            .send(Command::MidiClock(MidiClockCommand::Tap(Some(tap))))
            .unwrap();
        controller
            .send(Command::MidiClock(MidiClockCommand::Send(true)))
            .unwrap();
        let mut out = vec![0.0; 2 * 256];
        let mut sent = Vec::new();
        for _ in 0..(2 * RATE as usize / 256) {
            renderer.render(&mut out, 2, None);
            while let Some(m) = feed.pop() {
                sent.push(m);
            }
        }
        assert!(controller.state().midi_clock_running);
        assert_eq!(sent.first().map(|m| m.byte), Some(0xFA));
        let ticks = sent.iter().filter(|m| m.byte == 0xF8).count();
        assert!((72..=73).contains(&ticks), "{ticks} ticks");
        controller
            .send(Command::MidiClock(MidiClockCommand::Send(false)))
            .unwrap();
        renderer.render(&mut out, 2, None);
        assert_eq!(feed.pop().map(|m| m.byte), Some(0xFC));
        assert_eq!(feed.pop(), None);
    }

    fn midi_out(renderer: &mut Renderer, controller: &mut Controller) -> MidiClockFeed {
        let (tap, feed) = midi_clock_tap();
        for c in [
            MidiClockCommand::Tap(Some(tap)),
            MidiClockCommand::Send(true),
        ] {
            controller.send(Command::MidiClock(c)).unwrap();
        }
        renderer.drain_commands(false);
        feed
    }

    /// Deck `i` loaded with a track on a 120 BPM grid, paused at `at_s`.
    fn cued(controller: &mut Controller, i: usize, at_s: f64) {
        for c in [
            DeckCommand::Load(tone_track()),
            DeckCommand::SetGrid(Some(Grid::new(120.0, 0.0))),
            DeckCommand::Seek { seconds: at_s },
        ] {
            controller.send(Command::Deck(i, c)).unwrap();
        }
    }

    /// Renders `blocks` blocks of 256; each message with the frame it is
    /// for, counted from the first of them.
    fn clock_out(
        renderer: &mut Renderer,
        feed: &mut MidiClockFeed,
        blocks: usize,
    ) -> Vec<(f64, u8)> {
        let mut sent = Vec::new();
        for k in 0..blocks {
            renderer.render(&mut [0.0; 2 * 256], 2, None);
            while let Some(m) = feed.pop() {
                let into = m.at.saturating_duration_since(renderer.midi_at);
                let frame = (k * 256) as f64 + into.as_secs_f64() * f64::from(RATE);
                sent.push((frame, m.byte));
            }
        }
        sent
    }

    fn bytes(sent: &[(f64, u8)], byte: u8) -> Vec<f64> {
        sent.iter().filter(|m| m.1 == byte).map(|m| m.0).collect()
    }

    fn deck(controller: &mut Controller, i: usize, c: DeckCommand) {
        controller.send(Command::Deck(i, c)).unwrap();
    }

    /// STOP at once, START ahead of the bar, the first tick on `downbeat`.
    fn assert_restart(sent: &[(f64, u8)], downbeat: f64) {
        assert_eq!(sent.first().map(|m| m.1), Some(0xFC), "{sent:?}");
        assert_eq!(bytes(sent, 0xFC).len(), 1);
        let start = bytes(sent, 0xFA);
        assert_eq!(start.len(), 1, "{start:?}");
        assert!(
            start[0] <= downbeat + 1.0 && start[0] >= downbeat - 257.0,
            "START at {} for {downbeat}",
            start[0]
        );
        let first = bytes(sent, 0xF8)
            .into_iter()
            .find(|&at| at >= start[0])
            .unwrap();
        assert!((first - downbeat).abs() < 2.0, "{first} for {downbeat}");
    }

    #[test]
    fn a_start_from_silence_restarts_the_gear_on_the_tracks_next_bar() {
        let (mut renderer, mut controller) = channel(RATE);
        // 1.25 s at 120 BPM is beat 2.5: the next bar is 1.5 beats away.
        cued(&mut controller, 0, 1.25);
        let mut feed = midi_out(&mut renderer, &mut controller);
        clock_out(&mut renderer, &mut feed, 200);
        deck(&mut controller, 0, DeckCommand::Play);
        let sent = clock_out(&mut renderer, &mut feed, 200);
        assert_eq!(controller.state().silent_start.count, 1);
        assert_restart(&sent, 36_000.0);
        let ticks = bytes(&sent, 0xF8);
        assert!(
            ticks
                .windows(2)
                .all(|t| (t[1] - t[0] - 1_000.0).abs() < 2.0)
        );
    }

    #[test]
    fn a_start_on_a_downbeat_restarts_the_gear_at_once() {
        let (mut renderer, mut controller) = channel(RATE);
        cued(&mut controller, 0, 2.0);
        let mut feed = midi_out(&mut renderer, &mut controller);
        clock_out(&mut renderer, &mut feed, 200);
        deck(&mut controller, 0, DeckCommand::Play);
        assert_restart(&clock_out(&mut renderer, &mut feed, 20), 0.0);
    }

    #[test]
    fn playing_again_restarts_the_gear_while_a_second_deck_does_not() {
        let (mut renderer, mut controller) = channel(RATE);
        cued(&mut controller, 0, 0.0);
        cued(&mut controller, 1, 0.0);
        let mut feed = midi_out(&mut renderer, &mut controller);
        deck(&mut controller, 0, DeckCommand::Play);
        clock_out(&mut renderer, &mut feed, 100);
        deck(&mut controller, 1, DeckCommand::Play);
        let sent = clock_out(&mut renderer, &mut feed, 100);
        assert!(sent.iter().all(|m| m.1 == 0xF8), "{sent:?}");
        for c in [
            DeckCommand::ScratchStart,
            DeckCommand::ScratchMove(0.1),
            DeckCommand::ScratchEnd,
        ] {
            deck(&mut controller, 0, c);
            let sent = clock_out(&mut renderer, &mut feed, 40);
            assert!(sent.iter().all(|m| m.1 == 0xF8), "{sent:?}");
        }
        deck(&mut controller, 0, DeckCommand::Pause);
        deck(&mut controller, 1, DeckCommand::Pause);
        // The clock is still on (the app's wait): it carries on.
        let sent = clock_out(&mut renderer, &mut feed, 100);
        assert!(sent.iter().all(|m| m.1 == 0xF8), "{sent:?}");
        deck(&mut controller, 0, DeckCommand::Play);
        let sent = clock_out(&mut renderer, &mut feed, 400);
        assert_eq!(bytes(&sent, 0xFC).len(), 1);
        assert_eq!(bytes(&sent, 0xFA).len(), 1);
        assert_eq!(controller.state().silent_start.count, 2);
    }

    #[test]
    fn a_track_without_a_grid_restarts_the_gear_on_the_clocks_next_beat() {
        let (mut renderer, mut controller) = channel(RATE);
        deck(&mut controller, 0, DeckCommand::Load(tone_track()));
        let mut feed = midi_out(&mut renderer, &mut controller);
        clock_out(&mut renderer, &mut feed, 200);
        deck(&mut controller, 0, DeckCommand::Play);
        let sent = clock_out(&mut renderer, &mut feed, 100);
        assert_eq!(sent.first().map(|m| m.1), Some(0xFC));
        let start = bytes(&sent, 0xFA);
        assert_eq!(start.len(), 1);
        assert!(start[0] <= 24_000.0 + 512.0, "within a beat: {start:?}");
    }

    #[test]
    fn no_restart_for_the_preview_an_outside_clock_or_without_outputs() {
        let (mut renderer, mut controller) = channel(RATE);
        cued(&mut controller, 0, 0.0);
        controller
            .send(Command::Preview(DeckCommand::Load(tone_track())))
            .unwrap();
        controller
            .send(Command::Preview(DeckCommand::Play))
            .unwrap();
        renderer.render(&mut [0.0; 2 * 256], 2, None);
        assert_eq!(controller.state().silent_start.count, 0, "preview");
        // Clock sending off: no outputs, so nothing to restart.
        deck(&mut controller, 0, DeckCommand::Play);
        renderer.render(&mut [0.0; 2 * 256], 2, None);
        assert!(!controller.state().midi_clock_running);
        deck(&mut controller, 0, DeckCommand::Pause);
        let mut feed = midi_out(&mut renderer, &mut controller);
        controller
            .send(Command::Sync(SyncCommand::SetExternal(true)))
            .unwrap();
        clock_out(&mut renderer, &mut feed, 100);
        deck(&mut controller, 0, DeckCommand::Play);
        let sent = clock_out(&mut renderer, &mut feed, 100);
        assert!(bytes(&sent, 0xFC).is_empty(), "{sent:?}");
        assert_eq!(controller.state().silent_start.count, 1, "the first only");
    }

    #[test]
    fn midi_clock_messages_leave_when_their_audio_is_heard() {
        let latency = Duration::from_millis(300);
        let (mut renderer, mut controller) = channel(RATE);
        renderer.set_output_latency(latency);
        let mut feed = midi_out(&mut renderer, &mut controller);
        let mut out = vec![0.0; 2 * 256];
        let mut ticks = 0;
        // After a stall of the computer the times close in on the block's
        // own little by little: they carry on from the block before.
        let on = Duration::from_secs_f64(256.0 / f64::from(RATE)).mul_f64(0.89);
        let mut carried = None;
        for _ in 0..(2 * RATE as usize / 256) {
            renderer.render(&mut out, 2, None);
            let heard = renderer.midi_at.duration_since(renderer.block_start);
            assert!(
                heard >= latency || carried.is_some_and(|at| renderer.midi_at >= at),
                "{heard:?}"
            );
            carried = Some(renderer.midi_at + on);
            let state = controller.state().sync;
            while let Some(m) = feed.pop() {
                let into = m.at.duration_since(renderer.midi_at);
                if m.byte != 0xF8 {
                    continue;
                }
                // The tick's place in the block is the clock's own.
                let beat = state.clock_beat + into.as_secs_f64() * state.clock_bpm / 60.0;
                let off = (beat * 24.0 - (beat * 24.0).round()).abs();
                assert!(off < 1e-3, "tick {off} off the clock's grid");
                ticks += 1;
            }
        }
        assert!(ticks > 40, "{ticks} ticks");
        controller
            .send(Command::MidiClock(MidiClockCommand::Send(false)))
            .unwrap();
        renderer.render(&mut out, 2, None);
        assert_eq!(feed.pop().map(|m| m.byte), Some(0xFC));
    }

    #[test]
    fn the_midi_clock_queue_holds_a_second_of_latency_at_the_fastest_tempo() {
        let (mut renderer, mut controller) = channel(RATE);
        renderer.set_output_latency(Duration::from_secs(1));
        controller
            .send(Command::Sync(SyncCommand::SetClockBpm(MAX_CLOCK_BPM)))
            .unwrap();
        let mut feed = midi_out(&mut renderer, &mut controller);
        let mut out = vec![0.0; 2 * 256];
        // The start waits up to a beat (0.2 s) before the ticks run.
        for _ in 0..(5 * RATE as usize / 4 / 256) {
            renderer.render(&mut out, 2, None);
        }
        // Nothing was taken out meanwhile: every tick is still there.
        let mut ticks = 0;
        while let Some(m) = feed.pop() {
            ticks += u32::from(m.byte == 0xF8);
        }
        assert!((120..=150).contains(&ticks), "{ticks} ticks");
    }

    #[test]
    fn link_follows_the_session_as_the_audio_is_heard() {
        let (mut renderer, mut controller) = channel(RATE);
        renderer.set_output_latency(Duration::from_millis(40));
        // No deck leads: the session does, and deck A follows it.
        controller
            .send(Command::Sync(SyncCommand::SetAutoMaster(false)))
            .unwrap();
        playing(&mut controller, 0);
        let timeline = fades_link::Timeline {
            tempo: fades_link::Tempo::from_micros_per_beat(500_000),
            beat_origin: fades_link::Beats::from_f64(0.3),
            time_origin: fades_link::host_micros(),
        };
        for c in [
            Command::Deck(0, DeckCommand::SetGrid(Some(Grid::new(120.0, 0.0)))),
            Command::Sync(SyncCommand::SetLink(true)),
            Command::LinkTimeline(Some(timeline)),
        ] {
            controller.send(c).unwrap();
        }
        let mut out = vec![0.0; 2 * 256];
        renderer.render(&mut out, 2, None);
        let state = controller.state();
        let heard = fades_link::micros_at(renderer.block_start) + 40_000;
        assert_eq!(state.link_clock_us, Some(heard));
        let session = fades_link::phase_at(&timeline, heard, 1.0);
        let gap = (state.sync.clock_beat - session + 0.5).rem_euclid(1.0) - 0.5;
        assert!(gap.abs() < 1e-4, "clock {gap} beats off the session");
        // The deck's block began on that same beat.
        let block = 256.0 / f64::from(RATE) * 2.0;
        let deck = renderer.decks[0].beat_position().unwrap() - block;
        let gap = (deck - session + 0.5).rem_euclid(1.0) - 0.5;
        assert!(gap.abs() < 2e-3, "deck {gap} beats off the session");
    }

    #[test]
    fn an_outside_midi_clock_is_read_at_the_time_the_block_is_heard() {
        let (mut renderer, mut controller) = channel(RATE);
        renderer.set_output_latency(Duration::from_secs(1));
        let (sink, feed) = midi_clock_input();
        controller
            .send(Command::MidiClock(MidiClockCommand::Input(Some(feed))))
            .unwrap();
        let base = Instant::now();
        sink.push(ClockInput {
            at: base,
            status: 0xFA,
            spp: 0,
        });
        // 120 BPM: the last tick is one beat after the first.
        for k in 0..=24 {
            sink.push(ClockInput {
                at: base + Duration::from_micros(20_833 * k),
                status: 0xF8,
                spp: 0,
            });
        }
        renderer.render(&mut [0.0; 2 * 256], 2, None);
        let read = renderer.micros(renderer.block_start) + 1_000_000 - renderer.block_us(256);
        let since = read - renderer.micros(base) - 20_833 * 24;
        let expected = 1.0 + since as f64 * 2e-6;
        // Asked about the past, it answers with the furthest beat read.
        let beat = renderer.midi_clock_in.beat_at(0).unwrap();
        assert!((beat - expected).abs() < 1e-3, "{beat} for {expected}");
    }

    #[test]
    fn in_ext_the_clock_follows_the_midi_clock_received() {
        let (mut renderer, mut controller) = channel(RATE);
        let (sink, feed) = midi_clock_input();
        controller
            .send(Command::MidiClock(MidiClockCommand::Input(Some(feed))))
            .unwrap();
        controller
            .send(Command::Sync(SyncCommand::SetExternal(true)))
            .unwrap();
        let base = Instant::now();
        let tick = |k: u64| base + Duration::from_micros(17_857 * k);
        sink.push(ClockInput {
            at: base,
            status: 0xFA,
            spp: 0,
        });
        for k in 0..200 {
            sink.push(ClockInput {
                at: tick(k),
                status: 0xF8,
                spp: 0,
            });
        }
        let mut out = vec![0.0; 2 * 256];
        for _ in 0..2_000 {
            renderer.render(&mut out, 2, None);
        }
        let sync = controller.state().sync;
        assert!(sync.external && sync.external_playing);
        assert!(sync.clock_bpm > 125.0, "{}", sync.clock_bpm);
    }

    #[test]
    fn a_fresh_engine_has_every_deck_synced() {
        let (mut renderer, mut controller) = channel(RATE);
        renderer.render(&mut [0.0; 64], 2, None);
        let synced = controller.state().sync.synced;
        assert!(synced[..DECKS].iter().all(|&s| s), "{synced:?}");
    }

    #[test]
    fn sync_commands_reach_the_sync_engine() {
        let (mut renderer, mut controller) = channel(RATE);
        controller
            .send(Command::Sync(SyncCommand::SetSync(2, true)))
            .unwrap();
        renderer.render(&mut [0.0; 64], 2, None);
        assert!(controller.state().sync.synced[2]);
    }

    #[test]
    fn a_sample_deck_follows_its_channel_sync() {
        let (mut renderer, mut controller) = channel(RATE);
        let mut deck = SampleDeck::new(RATE);
        deck.handle(SampleCommand::SetBaseBpm(100.0));
        deck.handle(SampleCommand::Play(true));
        controller
            .send(Command::SampleDeck(
                2,
                SampleDeckCommand::Install(Box::new(deck)),
            ))
            .unwrap();
        let bpm = |renderer: &mut Renderer, controller: &mut Controller| {
            renderer.render(&mut [0.0; 64], 2, None);
            controller.state().sample_deck[2].as_ref().unwrap().bpm
        };
        // SYNC starts on for every deck: switched off, it plays its own tempo.
        controller
            .send(Command::Sync(SyncCommand::SetSync(2, false)))
            .unwrap();
        assert!((bpm(&mut renderer, &mut controller) - 100.0).abs() < 1e-9);
        controller
            .send(Command::Sync(SyncCommand::SetSync(2, true)))
            .unwrap();
        let clock = controller.state().sync.clock_bpm;
        assert!((bpm(&mut renderer, &mut controller) - clock).abs() < 1e-9);
    }

    #[test]
    fn a_synced_sample_deck_follows_a_playing_track_master() {
        let (mut renderer, mut controller) = channel(RATE);
        playing(&mut controller, 0);
        controller
            .send(Command::Deck(
                0,
                DeckCommand::SetGrid(Some(Grid::new(128.0, 0.0))),
            ))
            .unwrap();
        let mut deck = SampleDeck::new(RATE);
        deck.handle(SampleCommand::SetQuantize {
            on: false,
            beats: 1.0,
        });
        deck.handle(SampleCommand::LoadCell {
            slot: 0,
            cell: 0,
            audio: CellAudio {
                track: tone_track(),
                params: CellParams {
                    bpm: 100.0,
                    play_type: PlayType::Loop,
                    synced: true,
                    ..CellParams::default()
                },
            },
        });
        deck.handle(SampleCommand::Play(true));
        deck.handle(SampleCommand::Trigger {
            slot: 0,
            cell: 0,
            pressed: true,
        });
        controller
            .send(Command::SampleDeck(
                2,
                SampleDeckCommand::Install(Box::new(deck)),
            ))
            .unwrap();
        controller
            .send(Command::Sync(SyncCommand::SetSync(2, true)))
            .unwrap();
        let mut out = vec![0.0; 2 * 512];
        for _ in 0..200 {
            renderer.render(&mut out, 2, None);
        }
        let state = controller.state();
        let s = state.sample_deck[2].as_ref().unwrap();
        eprintln!(
            "master {:?} clock {} sample bpm {} base {}",
            state.sync.master, state.sync.clock_bpm, s.bpm, s.base_bpm
        );
        assert_eq!(state.sync.master, Some(0));
        assert!((s.bpm - 128.0).abs() < 1e-6, "{}", s.bpm);
    }

    #[test]
    fn a_quantized_loop_triggered_mid_beat_starts_on_the_masters_beat() {
        let (mut renderer, mut controller) = channel(RATE);
        playing(&mut controller, 0);
        controller
            .send(Command::Deck(
                0,
                DeckCommand::SetGrid(Some(Grid::new(128.0, 0.0))),
            ))
            .unwrap();
        let mut deck = SampleDeck::new(RATE);
        deck.handle(SampleCommand::SetQuantize {
            on: true,
            beats: 1.0,
        });
        deck.handle(SampleCommand::LoadCell {
            slot: 0,
            cell: 0,
            audio: CellAudio {
                track: tone_track(),
                params: CellParams {
                    bpm: 100.0,
                    play_type: PlayType::Loop,
                    synced: true,
                    ..CellParams::default()
                },
            },
        });
        deck.handle(SampleCommand::Play(true));
        controller
            .send(Command::SampleDeck(
                2,
                SampleDeckCommand::Install(Box::new(deck)),
            ))
            .unwrap();
        controller
            .send(Command::Sync(SyncCommand::SetSync(2, true)))
            .unwrap();
        let mut out = vec![0.0; 2 * 64];
        let beat = |c: &mut Controller| c.state().sample_deck[2].as_ref().unwrap().beat;
        for _ in 0..400 {
            renderer.render(&mut out, 2, None);
        }
        let state = controller.state();
        let clock = state.sync.clock_beat;
        let phase = (beat(&mut controller) - clock).rem_euclid(1.0);
        assert!(phase.min(1.0 - phase) < 0.01, "phase {phase}");
        while (beat(&mut controller).fract() - 0.5).abs() > 0.05 {
            renderer.render(&mut out, 2, None);
        }
        controller
            .send(Command::SampleDeck(
                2,
                SampleDeckCommand::Deck(SampleCommand::Trigger {
                    slot: 0,
                    cell: 0,
                    pressed: true,
                }),
            ))
            .unwrap();
        renderer.render(&mut out, 2, None);
        let slot = |c: &mut Controller| c.state().sample_deck[2].as_ref().unwrap().slots[0];
        assert_ne!(slot(&mut controller).player, PlayerState::Playing, "waits");
        let target = beat(&mut controller).ceil();
        while beat(&mut controller) < target + 0.25 {
            renderer.render(&mut out, 2, None);
        }
        let s = slot(&mut controller);
        assert_eq!(s.player, PlayerState::Playing);
        let into = (beat(&mut controller) - target) * 60.0 / 100.0;
        assert!(
            (s.position_s - into).abs() < 0.01,
            "{} vs {into}",
            s.position_s
        );
    }
}

#[cfg(test)]
mod dn2_lead_tests;
