use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, ErrorKind, SampleFormat, StreamConfig, SupportedBufferSize};
use fades_deck::Deck;
pub use fades_deck::{
    Command as DeckCommand, CueKind, DeckState, FineKeylock, FreezeView, Grid, GridSummary,
    GrowingStems, GrowingTrack, HOTCUES, HotcuePoint, Keylock, KeylockEngine, KeylockRange,
    LoopEdge, MAX_KEY_ADJUST, MAX_TEMPO, MIN_TEMPO, Material, STEMS, StemBlock, Stems, Track,
    freeze::{SLICE_SIZES, SLICES},
    growing::BLOCK as STEM_BLOCK,
    wrap_phase,
};
use fades_fx::Rack;
pub use fades_fx::mixer_fx::{
    DEFAULT_SLOTS as MIXER_FX_SLOTS, MAX_FADE_S as MIXER_FX_MAX_FADE_S, MixerFx,
};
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
pub use fades_mixer::{
    Assign, Band, ChannelState, Command as MixerCommand, DEFAULT_HEADROOM_DB, Dynamics, EqModel,
    FilterModel, FilterSetting, LimiterModel, MAX_AUTO_GAIN_DB, MixerState, crossfader_gains,
    eq_gain, fader_gain, filter_setting,
};
pub use fades_sampler::{
    Behaviour as SampleBehaviour, CELLS as SAMPLE_CELLS, CellAudio, CellParams, CellState,
    Command as SampleCommand, PAGES as SAMPLE_PAGES, PlayType, PlayerState, QUANTIZE_BEATS,
    SIZE_STEPS as SAMPLE_SIZE_STEPS, SLOTS as SAMPLE_SLOTS, SampleDeck, SampleState, SlotState,
    TriggerType, size_factor as sample_size_factor,
};
mod beat_clicks;
mod channel_workers;
pub mod input;
pub mod live_tap;
mod load_fade;
pub mod loop_recorder;
mod metronome;
mod midi_clock;
mod record;
mod stream_guard;
use beat_clicks::BeatClicks;
pub use beat_clicks::ClickSound;
use channel_workers::{ChannelWorkers, Channels, Source};
use fades_sync::Sync;
use fades_sync::midi_clock::ClockSender;
use fades_sync::midi_clock_in::ClockReceiver;
pub use fades_sync::{
    Command as SyncCommand, DEFAULT_CLOCK_BPM, MAX_CLOCK_BPM, MIN_CLOCK_BPM, SyncState,
};
use metronome::Metronome;
pub use midi_clock::{
    ClockInput, ClockMessage, MidiClockFeed, MidiClockInFeed, MidiClockSink, MidiClockTap,
    midi_clock_input, midi_clock_tap,
};
pub use record::{RecordFeed, RecordTap, record_tap};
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
}

#[derive(Debug, Clone, Default)]
pub struct Config {
    pub device: Option<String>,
    pub buffer_frames: Option<u32>,
    pub sample_rate: Option<u32>,
    pub monitor: Option<(u16, u16)>,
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
    /// A live input deck's trim, as a gain (1 is unity); it ramps there
    /// (`live_tap::GainRamp`).
    LiveGain(usize, f32),
    Microphone(Option<((u16, u16), f32)>),
    SendInput(Option<(u16, u16)>),
    RecordSource(RecordSource),
    LoopRecorder(loop_recorder::Command),
    Outputs(Outputs),
    LoopRecorderCopy(Box<loop_recorder::LoopCopy>),
    MidiClock(MidiClockCommand),
    SampleDeck(usize, SampleDeckCommand),
    /// The editor deck's click on its grid's beats, and its sound; `None`
    /// is off.
    EditorClick(Option<ClickSound>),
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
    LoopCopy(Box<loop_recorder::LoopCopy>),
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct EngineState {
    /// The player decks, then the editor's (`EDITOR`).
    pub decks: [DeckState; SLOTS],
    pub preview: DeckState,
    pub mixer: MixerState,
    pub sync: SyncState,
    pub fx: RackState,
    pub ticks: [bool; DECKS],
    pub master_tick: bool,
    pub record_dropped: u32,
    pub midi_clock_running: bool,
    pub sample_deck: [Option<SampleState>; DECKS],
    pub loop_recorder: loop_recorder::LoopRecorderState,
    /// Link host time (µs) at which `sync.clock_beat` is heard; `None` without Link.
    pub link_clock_us: Option<i64>,
    /// The editor deck's click (`Command::EditorClick`).
    pub editor_click: Option<ClickSound>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamInfo {
    pub device: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub buffer_frames: Option<u32>,
    pub monitor: Option<(u16, u16)>,
    pub sample_rates: Vec<u32>,
    pub buffer_range: Option<(u32, u32)>,
    pub inputs: u16,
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

#[derive(Debug)]
pub struct Renderer {
    decks: [Deck; SLOTS],
    preview: Deck,
    preview_buffer: Box<[f32]>,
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
    input: Option<input::InputFeed>,
    live: [Option<(u16, u16)>; SLOTS],
    live_taps: live_tap::Taps,
    microphone: Option<((u16, u16), f32)>,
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
}

#[derive(Debug)]
pub struct Controller {
    commands: rtrb::Producer<Command>,
    sample_rate: u32,
    /// The keylock engine last asked for on each deck.
    keylock: [KeylockEngine; SLOTS],
    garbage: rtrb::Consumer<Garbage>,
    state: triple_buffer::Output<EngineState>,
    stats: Arc<Stats>,
    loop_copy: Option<Box<loop_recorder::LoopCopy>>,
    live_taps: live_tap::TapReaders,
}

pub fn channel(sample_rate: u32) -> (Renderer, Controller) {
    channel_with_workers(sample_rate, ChannelWorkers::default_threads())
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
    let (cmd_tx, cmd_rx) = rtrb::RingBuffer::new(COMMAND_CAPACITY);
    let (gc_tx, gc_rx) = rtrb::RingBuffer::new(GARBAGE_CAPACITY);
    let (state_in, state_out) = triple_buffer::TripleBuffer::new(&EngineState::default()).split();
    let stats = Arc::new(Stats::default());
    let buffer = || vec![0.0f32; MAX_BLOCK_FRAMES * 2].into_boxed_slice();
    let (live_taps, live_readers) = live_tap::taps(sample_rate);
    let renderer = Renderer {
        decks: std::array::from_fn(|_| Deck::with_stems(sample_rate)),
        preview: Deck::new(sample_rate),
        preview_buffer: buffer(),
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
        channel_workers: ChannelWorkers::new(sample_rate, workers, period_frames),
        midi_clock: ClockSender::default(),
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
        live_taps,
        microphone: None,
        send_input: None,
        record_source: RecordSource::Master,
        loop_recorder: loop_recorder::LoopRecorder::new(sample_rate),
        loop_source: buffer(),
        epoch: Instant::now(),
        outputs: Outputs::Internal,
        fx_return: buffer(),
        held: None,
        held_frames: 0,
    };
    let controller = Controller {
        commands: cmd_tx,
        sample_rate,
        keylock: [KeylockEngine::Light; SLOTS],
        garbage: gc_rx,
        state: state_out,
        stats,
        loop_copy: None,
        live_taps: live_readers,
    };
    (renderer, controller)
}

impl Renderer {
    pub fn render(&mut self, out: &mut [f32], channels: usize, monitor: Option<(usize, usize)>) {
        let started = Instant::now();
        self.drain_commands();
        if channels == 0 {
            return;
        }
        let mut done = 0;
        for block in out.chunks_mut(MAX_BLOCK_FRAMES * channels) {
            let frames = block.len() / channels;
            self.block_start =
                started + Duration::from_secs_f64(done as f64 / f64::from(self.sample_rate));
            done += frames;
            self.render_block(frames);
            if self.held.is_some() {
                self.held_frames += frames;
            }
            if let Outputs::External(pairs) = self.outputs {
                self.write_external(block, channels, &pairs);
                continue;
            }
            let master = &self.master[..2 * frames];
            let cue = &self.cue[..2 * frames];
            for (i, frame) in block.chunks_exact_mut(channels).enumerate() {
                frame.fill(0.0);
                let (l, r) = (master[2 * i], master[2 * i + 1]);
                if channels == 1 {
                    frame[0] = l.midpoint(r);
                    continue;
                }
                frame[0] = l;
                frame[1] = r;
                if let Some((ml, mr)) = monitor
                    && ml < channels
                    && mr < channels
                {
                    frame[ml] = cue[2 * i];
                    frame[mr] = cue[2 * i + 1];
                }
            }
        }
        self.retire_keylocks();
        self.publish();
        self.note_stall(started, out.len() / channels);
        self.record_timing(started.elapsed(), out.len() / channels);
    }

    fn write_external(&self, block: &mut [f32], channels: usize, pairs: &ExternalOutputs) {
        let frames = block.len() / channels;
        let sources = pairs
            .decks
            .iter()
            .zip(&self.deck_buffers)
            .map(|(p, b)| (*p, &b[..2 * frames]))
            .chain([
                (pairs.preview, &self.preview_buffer[..2 * frames]),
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
                frame[l] += x[0];
                frame[r] += x[1];
            }
        }
        for x in block.iter_mut() {
            *x = x.clamp(-1.0, 1.0);
        }
    }

    fn drain_commands(&mut self) {
        let mut released = match self.held.take() {
            Some(held) if self.still_fading(&held) => {
                self.held = Some(held);
                return;
            }
            held => held,
        };
        self.held_frames = 0;
        loop {
            let command = if let Some(c) = released.take() {
                c
            } else {
                match self.commands.pop() {
                    Ok(c) if self.fade_out_first(&c) => {
                        self.held = Some(c);
                        return;
                    }
                    Ok(c) => c,
                    Err(_) => return,
                }
            };
            match command {
                Command::Deck(i, command) => {
                    if let DeckCommand::BeatJump { beats, .. } = command {
                        self.sync.jumped(i, beats);
                    }
                    if let Some(deck) = self.decks.get_mut(i) {
                        let old = deck.handle(command);
                        let grid = deck.take_retired_grid();
                        self.retire(old, grid);
                    }
                }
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
                Command::LiveInput(ch, routing) => {
                    if let Some(live) = self.live.get_mut(ch) {
                        *live = routing;
                    }
                }
                Command::LiveGain(ch, gain) => self.live_taps.set_gain(ch, gain),
                Command::Microphone(mic) => self.microphone = mic,
                Command::SendInput(send) => self.send_input = send,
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
        let (tap, at) = (&mut self.midi_clock_tap, self.block_start);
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

    fn follow_link(&mut self, frames: usize) {
        let Some(tl) = self.link_timeline else {
            self.link_clock_us = None;
            return;
        };
        let block_us = (frames as f64 * 1e6 / f64::from(self.sample_rate)) as i64;
        let t = fades_link::micros_at(self.block_start) + block_us + self.output_latency_us;
        self.link_clock_us = Some(t);
        self.sync.follow_link(fades_link::phase_at(&tl, t, 1.0));
    }

    pub fn set_input(&mut self, feed: Option<input::InputFeed>) {
        self.input = feed;
    }

    pub fn set_output_latency(&mut self, latency: Duration) {
        self.output_latency_us = i64::try_from(latency.as_micros()).unwrap_or(0);
    }

    fn receive_midi_clock(&mut self) {
        while let Some(m) = self
            .midi_clock_input
            .as_mut()
            .and_then(MidiClockInFeed::pop)
        {
            let at = self.micros(m.at);
            self.midi_clock_in.handle(m.status, m.spp, at);
        }
        let now = self.micros(self.block_start);
        let beat = self.midi_clock_in.beat_at(now);
        self.sync.follow_external(self.midi_clock_in.tempo(), beat);
    }

    fn send_midi_clock(&mut self, beat: f64, bpm: f64, frames: usize) {
        let (tap, at) = (&mut self.midi_clock_tap, self.block_start);
        let rate = self.sample_rate;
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
            SampleDeckCommand::Install(deck) => {
                if let Some(old) = self.sample_deck[ch].replace(deck) {
                    drop(self.garbage.push(Garbage::SampleDeck(old)));
                }
            }
            SampleDeckCommand::Remove => {
                if let Some(old) = self.sample_deck[ch].take() {
                    drop(self.garbage.push(Garbage::SampleDeck(old)));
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

    /// Sets a sample deck's tempo from the clock before it renders; returns
    /// its beat then.
    fn prepare_sample_deck(&mut self, ch: usize, clock: &SyncState) -> Option<f64> {
        let bend = self.sync.bend(ch);
        let sample_deck = self.sample_deck[ch].as_mut()?;
        if clock.master == Some(ch) {
            sample_deck.set_bend(bend);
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
        }
    }

    fn update_sync(&mut self, frames: usize) {
        let mixer = self.mixer.state();
        let on_air: [bool; SLOTS] =
            std::array::from_fn(|i| on_air(&mixer.channels[i], mixer.crossfader));
        self.receive_midi_clock();
        self.follow_link(frames);
        let beat = self.sync.state().clock_beat;
        let leads: [Option<fades_sync::Lead>; SLOTS] = std::array::from_fn(|i| {
            self.sample_deck[i].as_ref().map(|r| fades_sync::Lead {
                loaded: r.has_audio(),
                playing: r.is_playing(),
                bpm: r.effective_bpm(),
                beat: r.beat_position(),
            })
        });
        self.sync
            .update_with(&mut self.decks, &leads, &on_air, frames, self.sample_rate);
        self.send_midi_clock(beat, self.sync.state().clock_bpm, frames);
    }

    #[allow(clippy::too_many_lines)]
    fn render_block(&mut self, frames: usize) {
        let clock_from = self.sync.state().clock_beat;
        let beats_from: [Option<f64>; SLOTS] =
            std::array::from_fn(|i| self.decks[i].beat_position());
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
        if let Some(feed) = &mut self.input {
            feed.pull(frames);
        }
        let sources: [Source; SLOTS] = std::array::from_fn(|ch| {
            if self.live[ch].is_some() {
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
        let mut channels = Channels {
            decks: &mut self.decks,
            samples: &mut self.sample_deck,
            strips: &mut self.stem_strips,
        };
        let filter = self.mixer.filter_settings();
        self.channel_workers
            .render(&mut channels, sources, filter, frames);
        for ch in 0..SLOTS {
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
        let aux = &mut self.loop_source[..len];
        aux.fill(0.0);
        if let (Some(feed), Some(((l, r), gain))) = (&self.input, self.microphone) {
            for (i, frame) in aux.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                frame[0] = feed.sample(i, l) * gain;
                frame[1] = feed.sample(i, r) * gain;
            }
            if !external {
                for (m, x) in master.iter_mut().zip(aux.iter()) {
                    *m += x;
                }
            }
        }
        let preview = &mut self.preview_buffer[..len];
        self.preview.process(preview);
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
            loop_recorder::Source::Aux => {}
        }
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
        let state = EngineState {
            decks: std::array::from_fn(|i| self.decks[i].state()),
            preview: self.preview.state(),
            mixer: self.mixer.state(),
            sync: self.sync.state(),
            fx: self.fx.state(),
            ticks: std::array::from_fn(|i| self.ticks[i]),
            master_tick: self.master_tick,
            record_dropped: self.record_dropped,
            midi_clock_running: self.midi_clock.running(),
            sample_deck: std::array::from_fn(|i| self.sample_deck[i].as_ref().map(|d| d.state())),
            loop_recorder: self.loop_recorder.state,
            link_clock_us: self.link_clock_us,
            editor_click: self.editor_clicks.sound(),
        };
        self.state.write(state);
    }

    fn record_timing(&self, elapsed: Duration, frames: usize) {
        let stats = &self.stats;
        stats.callbacks.fetch_add(1, Ordering::Relaxed);
        let nanos = u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX);
        stats.max_callback_ns.fetch_max(nanos, Ordering::Relaxed);
        let budget_ns = frames as f64 * 1e9 / f64::from(self.sample_rate);
        if budget_ns > 0.0 {
            let load = (nanos as f64 / budget_ns * 1000.0) as u64;
            stats.load_permille.store(load, Ordering::Relaxed);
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

/// A gap between two callbacks of `block` each that counts as a stall.
fn stalled_after(block: Duration) -> Duration {
    (4 * block).max(Duration::from_millis(50))
}

impl Controller {
    #[allow(clippy::result_large_err)]
    pub fn send(&mut self, command: Command) -> Result<(), Command> {
        self.commands.push(command).map_err(|e| match e {
            rtrb::PushError::Full(command) => command,
        })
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
        if *asked == engine {
            return None;
        }
        *asked = engine;
        let keylock = match engine {
            KeylockEngine::Light => Keylock::Light,
            KeylockEngine::Fine => Keylock::Fine(FineKeylock::new(self.sample_rate, STEMS + 1)),
        };
        Some(Command::Keylock(deck, keylock))
    }

    pub fn stats(&self) -> StatsSnapshot {
        self.stats.snapshot()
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
    stream: Option<cpal::Stream>,
    renderer: Option<Arc<Mutex<Renderer>>>,
    controller: Controller,
    info: StreamInfo,
    lost: Arc<AtomicBool>,
    /// The render kept panicking: only a new engine plays again.
    failed: Arc<AtomicBool>,
    #[allow(dead_code)]
    input: Option<cpal::Stream>,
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
}

fn open_device(config: &Config, rate: Option<u32>) -> Result<Opened, Error> {
    let host = cpal::default_host();
    let device = match &config.device {
        None => host.default_output_device().ok_or(Error::NoDevice)?,
        Some(name) => host
            .output_devices()?
            .find(|d| d.description().is_ok_and(|desc| desc.name() == name))
            .ok_or_else(|| Error::DeviceNotFound(name.clone()))?,
    };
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
    let supported = rate
        .or(config.sample_rate)
        .filter(|r| *r != current.sample_rate())
        .and_then(|r| ranges.into_iter().find_map(|c| c.try_with_sample_rate(r)))
        .unwrap_or(current);
    let requested = config.buffer_frames.unwrap_or(DEFAULT_BUFFER_FRAMES);
    let buffer_range = match supported.buffer_size() {
        SupportedBufferSize::Range { min, max } => Some((*min, *max)),
        SupportedBufferSize::Unknown => None,
    };
    let buffer_size = buffer_range.map_or(BufferSize::Default, |(min, max)| {
        BufferSize::Fixed(requested.clamp(min, max))
    });
    let stream_config = StreamConfig {
        buffer_size,
        ..supported.config()
    };
    let info = StreamInfo {
        device: device_name,
        sample_rate: stream_config.sample_rate,
        channels: stream_config.channels,
        buffer_frames: match buffer_size {
            BufferSize::Fixed(n) => Some(n),
            BufferSize::Default => None,
        },
        monitor: monitor_channels(config.monitor, stream_config.channels),
        sample_rates,
        buffer_range,
        inputs: 0,
    };
    Ok(Opened {
        device,
        config: stream_config,
        info,
    })
}

fn play(
    opened: &mut Opened,
    renderer: &Arc<Mutex<Renderer>>,
    stats: &Arc<Stats>,
    lost: &Arc<AtomicBool>,
    failed: &Arc<AtomicBool>,
) -> Result<cpal::Stream, Error> {
    let (stats, error_stats) = (Arc::clone(stats), Arc::clone(stats));
    let (renderer, lost) = (Arc::clone(renderer), Arc::clone(lost));
    let mut guard = stream_guard::RenderGuard::new(Arc::clone(failed));
    let channel_count = usize::from(opened.info.channels);
    let monitor_channels = opened
        .info
        .monitor
        .map(|(l, r)| (usize::from(l), usize::from(r)));
    let stream = opened.device.build_output_stream::<f32, _, _>(
        opened.config,
        move |data, info| {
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
                    guard.render(data, |out| {
                        r.render(out, channel_count, monitor_channels);
                    });
                }
                Err(_) => data.fill(0.0),
            }
        },
        move |err| match err.kind() {
            ErrorKind::Xrun => {
                error_stats.xruns.fetch_add(1, Ordering::Relaxed);
            }
            kind if stream_guard::stops_stream(kind) => {
                log::warn!("audio device lost: {err}");
                lost.store(true, Ordering::Relaxed);
            }
            _ => log::error!("audio stream error: {err}"),
        },
        None,
    )?;
    stream.play()?;
    if let Ok(n) = stream.buffer_size() {
        opened.info.buffer_frames = Some(n);
    }
    Ok(stream)
}

fn open_input(info: &mut StreamInfo, renderer: &Arc<Mutex<Renderer>>) -> Option<cpal::Stream> {
    let (stream, feed, channels) = input::open(&info.device, info.sample_rate, MAX_BLOCK_FRAMES)?;
    info.inputs = channels;
    if let Ok(mut r) = renderer.lock() {
        r.set_input(Some(feed));
    }
    Some(stream)
}

impl Engine {
    pub fn start(config: &Config) -> Result<Self, Error> {
        let mut opened = open_device(config, None)?;
        let (renderer, controller) = channel_with_period(
            opened.info.sample_rate,
            ChannelWorkers::default_threads(),
            opened.info.buffer_frames.unwrap_or(DEFAULT_BUFFER_FRAMES),
        );
        let renderer = Arc::new(Mutex::new(renderer));
        let lost = Arc::new(AtomicBool::new(false));
        let failed = Arc::new(AtomicBool::new(false));
        let stream = play(&mut opened, &renderer, &controller.stats, &lost, &failed)?;
        let input = open_input(&mut opened.info, &renderer);
        log::info!("audio started: {:?}", opened.info);
        Ok(Self {
            stream: Some(stream),
            renderer: Some(renderer),
            controller,
            info: opened.info,
            lost,
            failed,
            input,
        })
    }

    /// The stream stopped (device gone, rate changed, render given up): the
    /// app reopens it, or restarts the engine when `reopen` says so.
    pub fn lost(&self) -> bool {
        self.lost.load(Ordering::Relaxed) || self.failed.load(Ordering::Relaxed)
    }

    /// Opens the stream again. On an error the engine stays lost, so the app
    /// tries again later; `Error::needs_restart` says when only a new engine
    /// will play.
    pub fn reopen(&mut self, config: &Config) -> Result<(), Error> {
        let Some(renderer) = self.renderer.clone() else {
            return Ok(());
        };
        if self.failed.load(Ordering::Relaxed) {
            return Err(Error::RenderFailed);
        }
        self.stream = None;
        let rate = self.info.sample_rate;
        let mut opened = open_device(config, Some(rate))?;
        if opened.info.sample_rate != rate {
            return Err(Error::RateUnavailable(rate));
        }
        self.lost.store(false, Ordering::Relaxed);
        self.input = None;
        let stats = &self.controller.stats;
        let stream = play(&mut opened, &renderer, stats, &self.lost, &self.failed)
            .inspect_err(|_| self.lost.store(true, Ordering::Relaxed))?;
        self.input = open_input(&mut opened.info, &renderer);
        log::info!("audio reopened: {:?}", opened.info);
        self.stream = Some(stream);
        self.info = opened.info;
        Ok(())
    }

    pub fn offline(sample_rate: u32) -> (Self, Renderer) {
        let (renderer, controller) = channel(sample_rate);
        let info = StreamInfo {
            device: "offline".to_owned(),
            sample_rate,
            channels: 2,
            buffer_frames: None,
            monitor: None,
            sample_rates: vec![sample_rate],
            buffer_range: None,
            inputs: 0,
        };
        (
            Self {
                stream: None,
                renderer: None,
                controller,
                info,
                lost: Arc::new(AtomicBool::new(false)),
                failed: Arc::new(AtomicBool::new(false)),
                input: None,
            },
            renderer,
        )
    }

    pub fn info(&self) -> &StreamInfo {
        &self.info
    }

    pub fn controller(&mut self) -> &mut Controller {
        &mut self.controller
    }
}

fn monitor_channels(requested: Option<(u16, u16)>, channels: u16) -> Option<(u16, u16)> {
    match requested {
        Some((l, r)) => (l < channels && r < channels).then_some((l, r)),
        None => (channels >= 4).then_some((2, 3)),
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
    pub fn device_missing(&self) -> bool {
        matches!(self, Self::NoDevice | Self::DeviceNotFound(_))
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
    use super::*;

    const RATE: u32 = 48_000;

    #[test]
    fn a_device_is_present_by_name_or_any_for_the_default() {
        let devices = vec!["Speakers".to_owned(), "S4".to_owned()];
        assert!(device_present(Some("S4"), &devices));
        assert!(!device_present(Some("X1"), &devices));
        assert!(device_present(None, &devices));
        assert!(!device_present(None, &[]));
        assert!(Error::DeviceNotFound("S4".into()).device_missing());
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
            fades_deck::StemBlock(std::array::from_fn(|_| vec![0.15; len].into_boxed_slice()));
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
        assert_eq!(monitor_channels(None, 2), None);
        assert_eq!(monitor_channels(None, 4), Some((2, 3)));
        assert_eq!(monitor_channels(Some((4, 5)), 6), Some((4, 5)));
        assert_eq!(
            monitor_channels(Some((4, 5)), 4),
            None,
            "missing pair: no cue"
        );
        assert_eq!(monitor_channels(Some((u16::MAX, u16::MAX)), 8), None);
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
