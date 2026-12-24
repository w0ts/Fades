//! What a live input deck shows in place of a track deck's controls: its
//! input picker, its gain knob, the input's level before and after the
//! gain, the stereo spread, and a spectrum and a scope of what comes in;
//! the analysers draw the signal blue, orange when high, red at clipping
//! ([`zone`]), and a scrolling waveform of what came in (its recording:
//! [`crate::waveform::live`]), also drawn in the deck's strip above the
//! decks. An Overbridge deck shows the same analysers and waveform of its
//! box's sound, and no input controls.
//!
//! The engine copies the input of each live deck, after its gain, to a ring
//! (`fades_engine::live_tap`); each frame the app empties it into the deck's
//! [`LiveView`], which analyses and draws it on the UI thread. The level
//! before the gain is the device's own input meter.

pub mod analyser;
pub mod loop_view;
pub mod scope;
pub(crate) mod spread;
mod view;
pub mod zone;

pub(crate) use view::folded;

use fades_engine::{Command, DECKS};
use serde::{Deserialize, Serialize};

use crate::App;
use analyser::{History, Levels, Shown, Spectrum};

/// The gain knob's range and its step (the setting keeps its first name,
/// trim).
pub const TRIM_MIN_DB: f32 = -24.0;
pub const TRIM_MAX_DB: f32 = 24.0;
pub const TRIM_STEP_DB: f32 = 1.0;

/// What the view shows beside the meter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Show {
    #[default]
    Both,
    Spectrum,
    Scope,
    /// Neither (an Overbridge deck's view only: its waveform then takes
    /// the room).
    Neither,
}

impl Show {
    pub fn spectrum(self) -> bool {
        matches!(self, Self::Both | Self::Spectrum)
    }

    pub fn scope(self) -> bool {
        matches!(self, Self::Both | Self::Scope)
    }

    /// After a click on the spectrum's switch (`spectrum`) or the scope's,
    /// in a view where both may be off (`may_hide_both`: an Overbridge
    /// deck's); elsewhere one of them always stays on.
    pub fn toggled_in(self, spectrum: bool, may_hide_both: bool) -> Self {
        let next = self.toggled(spectrum);
        let both_off = if spectrum {
            self == Self::Spectrum
        } else {
            self == Self::Scope
        };
        if may_hide_both && both_off {
            Self::Neither
        } else {
            next
        }
    }

    /// After a click on the spectrum's switch (`spectrum`) or the scope's:
    /// one of them always stays on.
    pub fn toggled(self, spectrum: bool) -> Self {
        let (s, c) = if spectrum {
            (!self.spectrum(), self.scope())
        } else {
            (self.spectrum(), !self.scope())
        };
        match (s, c) {
            (true, true) => Self::Both,
            (true, false) => Self::Spectrum,
            (false, true) => Self::Scope,
            // The last one switched off: the other one takes over.
            (false, false) => {
                if spectrum {
                    Self::Scope
                } else {
                    Self::Spectrum
                }
            }
        }
    }
}

/// One deck's live input settings, kept in `Settings::live_input`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeckInput {
    pub trim_db: f32,
    pub show: Show,
    /// The stereo spread shows (its own switch, apart from `show`; a file
    /// from before it reads as on).
    pub stereo: bool,
    /// An Overbridge deck's waveform stands still as a loop of bars
    /// instead of scrolling (`loop_view`).
    pub looped: bool,
    /// The loop's length in bars (1, 2, 4 or 8; see `loop_view::bars`).
    pub loop_bars: u8,
    /// How much time the scope shows (an index of `scope::FREE_S` or,
    /// locked to the beat, of `scope::BEATS`).
    pub scope_length: u8,
    /// The scope's trace starts on the master clock's beats.
    pub scope_beat: bool,
}

impl Default for DeckInput {
    fn default() -> Self {
        Self {
            trim_db: 0.0,
            show: Show::Both,
            stereo: true,
            looped: false,
            loop_bars: loop_view::DEFAULT_BARS,
            scope_length: scope::DEFAULT_LENGTH,
            scope_beat: false,
        }
    }
}

impl DeckInput {
    /// The trim in range (a value read from an older or broken file
    /// included).
    pub fn trim_db(self) -> f32 {
        if self.trim_db.is_finite() {
            self.trim_db.clamp(TRIM_MIN_DB, TRIM_MAX_DB)
        } else {
            0.0
        }
    }

    /// The trim as the engine's gain: exactly 1 at 0 dB.
    pub fn gain(self) -> f32 {
        let db = self.trim_db();
        if db == 0.0 {
            1.0
        } else {
            analyser::gain_of_db(db)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LiveInputSettings {
    pub decks: [DeckInput; DECKS],
    /// What each Overbridge deck's view shows (its own, apart from a live
    /// input's on the same deck; a file from before it reads as all on).
    pub boxes: [DeckInput; DECKS],
}

impl DeckInput {
    /// Nothing shows beside an Overbridge deck's waveform: the spread, the
    /// spectrum and the scope are all off.
    pub fn only_waveform(self) -> bool {
        !self.stereo && self.show == Show::Neither
    }
}

/// A texture kept between frames (a view that scrolls refills it).
#[derive(Default)]
pub(crate) struct Texture(pub Option<eframe::egui::TextureHandle>);

impl std::fmt::Debug for Texture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() { "Texture" } else { "None" })
    }
}

/// A live input deck's screen: what it analyses and the settings it edits.
#[derive(Debug)]
pub struct LiveView {
    sample_rate: u32,
    /// A copy of the deck's settings while it draws; the app takes the
    /// changes back into `Settings` the next frame.
    pub settings: DeckInput,
    changed: bool,
    /// The gain last sent to the engine.
    sent_gain: Option<f32>,
    history: History,
    levels: Levels,
    spectrum: Spectrum,
    /// Frames received since the last analysis.
    pending: usize,
    shown: Shown,
    scope: Vec<f32>,
    /// The scope's automatic gain, and the samples fed since it last
    /// drew (its clock).
    scope_gain: scope::AutoGain,
    fed_since_scope: usize,
    /// The newest frames after the gain, for the stereo spread.
    spread: crate::timecode::scope::Scope,
    /// The deck's input as the app has it this frame.
    pub(crate) input: Input,
    /// What the raw level's meter holds between frames.
    raw_hold: crate::clip_meter::Hold,
    /// An input picked in the panel, for the app to apply.
    picked: Option<crate::mixer_view::Picked>,
    /// Where the last frame drew the parts (tests).
    pub(crate) drawn: Option<Drawn>,
    /// The deck plays an Overbridge box, not an input: no picker, gain or
    /// raw meter.
    pub(crate) from_box: bool,
    /// What comes in (the input, or the box's sound) as a track's
    /// waveform, recorded as it plays: the scrolling waveform of the panel
    /// and of the strip above the decks.
    recording: Option<crate::waveform::live::LivePeaks>,
    /// Where the scrolling waveforms draw the recording's newest end,
    /// moving evenly between the pieces the sound comes in.
    recorded: crate::scroll_clock::RecordingClock,
    /// Where the master clock's beats fall in the recording: the loop
    /// view's bar lines.
    beats: loop_view::BeatClock,
    /// The box's stems this frame, read before its sound and fed with it
    /// frame for frame (`feed`); room for a whole tap made once.
    stem_reads: Option<Box<StemReads>>,
    /// The texture the panel's waveform draws its density in.
    pub(crate) texture: Texture,
    /// The loop view's second part (the pass before) draws its own.
    pub(crate) loop_texture: Texture,
    /// The box plays (its PLAY): the loop's playhead shows only then.
    pub box_playing: bool,
}

/// An Overbridge deck's stems as read from the engine's taps this frame,
/// and how far the sound fed has used them.
#[derive(Debug)]
struct StemReads {
    samples: [Vec<f32>; fades_engine::STEMS],
    used: usize,
}

impl StemReads {
    fn new() -> Self {
        Self {
            samples: std::array::from_fn(|_| {
                Vec::with_capacity(fades_engine::live_tap::TAP_CAPACITY)
            }),
            used: 0,
        }
    }

    fn clear(&mut self) {
        for s in &mut self.samples {
            s.clear();
        }
        self.used = 0;
    }

    /// The next `floats` of each stem (shorter where a stem has less).
    fn take(&mut self, floats: usize) -> [&[f32]; fades_engine::STEMS] {
        let from = self.used;
        self.used += floats;
        std::array::from_fn(|k| {
            let s = &self.samples[k];
            &s[from.min(s.len())..(from + floats).min(s.len())]
        })
    }
}

/// The deck's input: its routing (the setting), the device's inputs and
/// each one's peak this frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Input {
    pub routing: Option<(u16, u16)>,
    pub inputs: u16,
    pub peaks: Vec<f32>,
}

/// Where a live input's view drew its parts: the input picker, the gain
/// knob, the meters before (`raw`) and after the gain (`meter`), the
/// stereo spread, the spectrum and the scope, and the switches over them
/// (STEREO, SPEC and SCOPE, left to right) when the analysers show.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drawn {
    pub picker: eframe::egui::Rect,
    pub knob: eframe::egui::Rect,
    pub raw: eframe::egui::Rect,
    pub meter: eframe::egui::Rect,
    pub spread: Option<eframe::egui::Rect>,
    pub spectrum: Option<eframe::egui::Rect>,
    pub scope: Option<eframe::egui::Rect>,
    pub switches: Option<[eframe::egui::Rect; 3]>,
}

impl LiveView {
    pub fn new(sample_rate: u32, settings: DeckInput) -> Self {
        Self {
            sample_rate: sample_rate.max(1),
            settings,
            changed: false,
            sent_gain: None,
            history: History::default(),
            levels: Levels::new(sample_rate),
            spectrum: Spectrum::new(sample_rate),
            pending: 0,
            shown: Shown::default(),
            scope: Vec::new(),
            scope_gain: scope::AutoGain::default(),
            fed_since_scope: 0,
            spread: crate::timecode::scope::Scope::default(),
            input: Input::default(),
            raw_hold: crate::clip_meter::Hold::default(),
            picked: None,
            drawn: None,
            from_box: false,
            recording: Some(crate::waveform::live::LivePeaks::new(sample_rate.max(1))),
            recorded: crate::scroll_clock::RecordingClock::default(),
            beats: loop_view::BeatClock::default(),
            stem_reads: None,
            texture: Texture::default(),
            loop_texture: Texture::default(),
            box_playing: false,
        }
    }

    /// The view of an Overbridge deck's sound.
    pub fn of_box(sample_rate: u32) -> Self {
        Self {
            from_box: true,
            ..Self::new(sample_rate, DeckInput::default())
        }
    }

    /// What came in (the input, or the box's sound), as a track's
    /// waveform.
    pub fn recording(&self) -> Option<&crate::waveform::live::LivePeaks> {
        self.recording.as_ref()
    }

    /// The frame at `now` draws the recording: its drawn end moves on to
    /// the sound received, read in the same frame as the engine's report.
    pub fn follow_recording(&mut self, now: std::time::Instant) {
        if let Some(recording) = &self.recording {
            self.recorded.follow(recording.received_s(), now);
        }
    }

    /// The master clock is on `clock_beat` at `bpm` this frame, as the
    /// recording ends now.
    pub fn follow_clock(&mut self, clock_beat: f64, bpm: f64) {
        if let Some(recording) = &self.recording {
            self.beats.follow(clock_beat, bpm, recording.end_s());
        }
    }

    /// The loop view this frame, at the recording's drawn end: where its
    /// playhead is and what its two parts show.
    pub fn looped(&self) -> Option<loop_view::Loop> {
        let head = self.recorded_head()?;
        let (beat, bpm) = self.beats.beat_at(head)?;
        loop_view::place(head, beat, bpm, self.settings.loop_bars)
    }

    /// Where the scrolling waveforms draw the recording's newest end this
    /// frame (seconds from its start), when there is one.
    pub fn recorded_head(&self) -> Option<f64> {
        let recording = self.recording.as_ref()?;
        Some(self.recorded.position(recording.received_s()))
    }

    /// Records the box's stems with its sound (a box whose track groups
    /// are the deck's stems), or no more.
    pub fn record_stems(&mut self, on: bool) {
        let Some(recording) = &mut self.recording else {
            return;
        };
        recording.record_stems(on);
        if on {
            self.stem_reads
                .get_or_insert_with(|| Box::new(StemReads::new()));
        } else {
            self.stem_reads = None;
        }
    }

    /// Stereo samples from the engine's tap, oldest first; with the box's
    /// stems read before them this frame (`read_stem`), theirs frame for
    /// frame.
    pub fn feed(&mut self, stereo: &[f32]) {
        for frame in stereo.as_chunks::<2>().0 {
            self.levels.feed(*frame);
            self.history.push(f32::midpoint(frame[0], frame[1]));
        }
        self.spread.feed(stereo);
        if let Some(recording) = &mut self.recording {
            match &mut self.stem_reads {
                Some(reads) => recording.feed_with_stems(stereo, reads.take(stereo.len())),
                None => recording.feed(stereo),
            }
        }
        self.pending += stereo.len() / 2;
        self.fed_since_scope += stereo.len() / 2;
    }

    /// Starts a frame's read of the box's stems: what the last frame read
    /// is used up.
    fn begin_stem_read(&mut self) {
        if let Some(reads) = &mut self.stem_reads {
            reads.clear();
        }
    }

    /// Samples of the box's stem `stem` from the engine's tap, oldest first,
    /// read before the sound they go with.
    pub fn read_stem(&mut self, stem: usize, stereo: &[f32]) {
        if let Some(s) = self
            .stem_reads
            .as_mut()
            .and_then(|r| r.samples.get_mut(stem))
        {
            s.extend_from_slice(stereo);
        }
    }

    /// The newest frames after the gain (the stereo spread).
    pub fn spread_frames(&self) -> &[[f32; 2]] {
        self.spread.points()
    }

    /// An input picked in the panel (`None` in it: no input).
    pub(crate) fn pick(&mut self, routing: Option<(u16, u16)>) {
        self.picked = Some(crate::mixer_view::Picked(routing));
    }

    /// The input picked since the last call, once.
    pub(crate) fn take_pick(&mut self) -> Option<crate::mixer_view::Picked> {
        self.picked.take()
    }

    /// Brings the meter and the spectrum up to the samples received; the
    /// FFT runs only when something new came.
    pub fn analyse(&mut self) {
        if self.pending == 0 {
            return;
        }
        let dt = self.pending as f32 / self.sample_rate as f32;
        self.pending = 0;
        self.shown = self.levels.read(dt);
        if self.settings.show.spectrum() {
            self.spectrum.update(&self.history, dt);
        }
    }

    pub fn shown(&self) -> Shown {
        self.shown
    }

    pub fn spectrum(&self) -> &Spectrum {
        &self.spectrum
    }

    /// The scope's samples and the gain to draw them with: the newest
    /// stretch of its length, from a rising zero crossing, or, locked to
    /// the beat, from the master clock's last whole stretch of beats
    /// (`scope::beat_window`).
    pub fn scope_trace(&mut self) -> (&[f32], f32) {
        let rate = f64::from(self.sample_rate);
        let length = self.settings.scope_length;
        let locked = self
            .settings
            .scope_beat
            .then(|| {
                let end = self.recording.as_ref()?.end_s();
                let (beat, bpm) = self.beats.beat_at(end)?;
                scope::beat_window(analyser::HISTORY, beat, bpm, rate, length)
            })
            .flatten();
        let (start, window) = if let Some((start, window)) = locked {
            // Only the stretch from its start to the newest sample.
            self.scope.resize(analyser::HISTORY - start, 0.0);
            self.history.latest(&mut self.scope);
            (0, window)
        } else {
            let window = scope::free_window(length, rate).min(analyser::HISTORY / 2);
            let search =
                ((rate * f64::from(analyser::TRIGGER_S)) as usize).min(analyser::HISTORY - window);
            self.scope.resize(window + search, 0.0);
            self.history.latest(&mut self.scope);
            (analyser::scope_start(&self.scope, window), window)
        };
        let trace = &self.scope[start..start + window];
        let peak = trace.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        let dt = std::mem::take(&mut self.fed_since_scope) as f64 / rate.max(1.0);
        let gain = self.scope_gain.follow(peak, dt);
        (trace, gain)
    }

    /// The view's settings after the user changed them.
    pub fn edit(&mut self, settings: DeckInput) {
        if settings != self.settings {
            self.settings = settings;
            self.changed = true;
        }
    }

    fn take_changes(&mut self) -> Option<DeckInput> {
        std::mem::take(&mut self.changed).then_some(self.settings)
    }
}

impl App {
    /// Each frame, before the decks draw: gives each live input deck its
    /// view, takes what the views changed into the settings, sends the gain
    /// to the engine when it moved, gives the views their input and the
    /// device's input meters, and empties the engine's taps into them. A
    /// deck that is no longer live drops its view. (An input picked in a
    /// view is applied after the decks drew: `App::apply_picked_input`.)
    pub(crate) fn feed_live_views(&mut self) {
        let rate = self
            .engine
            .as_ref()
            .map_or(44_100, |e| e.info().sample_rate);
        for d in 0..DECKS.min(self.decks.len()) {
            let deck = &mut self.decks[d];
            if deck.dn2.look.is_some() && !deck.live {
                let saved = &mut self.settings.live_input.boxes[d];
                let there = !deck.box_absent();
                feed_box_view(deck, (d, saved), rate, &mut self.engine);
                if let Some(view) = deck.live_view.as_deref_mut() {
                    view.box_playing = self.dn2.playing[d] && there;
                }
                continue;
            }
            if !deck.live {
                deck.live_view = None;
                continue;
            }
            if deck.live_view.as_ref().is_some_and(|v| v.from_box) {
                deck.live_view = None;
            }
            let saved = &mut self.settings.live_input.decks[d];
            let fresh = deck.live_view.is_none();
            let frame_at = deck.frame_at();
            let view = deck
                .live_view
                .get_or_insert_with(|| Box::new(LiveView::new(rate, *saved)));
            if let Some(changed) = view.take_changes() {
                *saved = changed;
            }
            view.settings = *saved;
            view.input.routing = self.settings.input_routing.decks[d];
            view.input.inputs = self.mixer.inputs;
            view.input.peaks.clone_from(&self.mixer.input_peaks);
            let gain = saved.gain();
            if view.sent_gain.map(f32::to_bits) != Some(gain.to_bits()) {
                self.outbox.push(Command::LiveGain(d, gain));
                view.sent_gain = Some(gain);
            }
            if let Ok(engine) = &mut self.engine {
                // What the tap kept from before the deck went live is old.
                if fresh {
                    engine.controller().read_live_input(d, |_| {});
                } else {
                    engine.controller().read_live_input(d, |s| view.feed(s));
                }
            }
            if let Some(now) = frame_at {
                view.follow_recording(now);
            }
        }
        // The clock read right after the sound: the two stand at the same
        // moment, where the loop view's bar lines fall in the recording.
        let sync = self.engine_state().sync;
        for deck in &mut self.decks {
            if let Some(view) = deck.live_view.as_deref_mut() {
                view.follow_clock(sync.clock_beat, sync.clock_bpm);
            }
        }
    }
}

/// An Overbridge deck's view: made on its first frame, fed from the tap the
/// engine copies the box's sound to.
/// What the view shows is kept in `saved`, as a live input's is.
fn feed_box_view(
    deck: &mut crate::deck_view::DeckView,
    (d, saved): (usize, &mut DeckInput),
    rate: u32,
    engine: &mut Result<fades_engine::Engine, String>,
) {
    if deck.live_view.as_ref().is_some_and(|v| !v.from_box) {
        deck.live_view = None;
    }
    let fresh = deck.live_view.is_none();
    let frame_at = deck.frame_at();
    let groups = deck.dn2.look.as_ref().is_some_and(crate::dn2::Look::groups);
    let there = !deck.box_absent();
    let view = deck
        .live_view
        .get_or_insert_with(|| Box::new(LiveView::of_box(rate)));
    if let Some(changed) = view.take_changes() {
        *saved = changed;
    }
    view.settings = *saved;
    view.record_stems(groups);
    view.begin_stem_read();
    if let Ok(engine) = engine {
        if fresh {
            engine.controller().read_box_sound(d, |_, _| {});
        } else {
            // The stems come first, kept until the sound they go with.
            engine.controller().read_box_sound(d, |part, s| match part {
                Some(stem) => view.read_stem(stem, s),
                None => view.feed(s),
            });
        }
    }
    // Without the box nothing comes in: the waveform stands still.
    if let Some(now) = frame_at.filter(|_| there) {
        view.follow_recording(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_of_spectrum_and_scope_always_stays_on() {
        assert_eq!(Show::Both.toggled(true), Show::Scope);
        assert_eq!(Show::Both.toggled(false), Show::Spectrum);
        assert_eq!(Show::Spectrum.toggled(false), Show::Both);
        assert_eq!(Show::Scope.toggled(true), Show::Both);
        assert_eq!(Show::Spectrum.toggled(true), Show::Scope);
        assert_eq!(Show::Scope.toggled(false), Show::Spectrum);
    }

    #[test]
    fn a_box_s_view_may_hide_both_and_bring_either_back() {
        assert_eq!(Show::Both.toggled_in(true, true), Show::Scope);
        assert_eq!(Show::Scope.toggled_in(false, true), Show::Neither);
        assert_eq!(Show::Spectrum.toggled_in(true, true), Show::Neither);
        assert_eq!(Show::Neither.toggled_in(true, true), Show::Spectrum);
        assert_eq!(Show::Neither.toggled_in(false, true), Show::Scope);
        assert_eq!(Show::Scope.toggled_in(false, false), Show::Spectrum);
        assert!(!Show::Neither.spectrum() && !Show::Neither.scope());
        let only = DeckInput {
            stereo: false,
            show: Show::Neither,
            ..DeckInput::default()
        };
        assert!(only.only_waveform() && !DeckInput::default().only_waveform());
    }

    #[test]
    fn the_trim_reads_tolerantly_and_is_exactly_unity_at_0_db() {
        assert_eq!(DeckInput::default().gain().to_bits(), 1.0f32.to_bits());
        let loud = DeckInput {
            trim_db: 99.0,
            ..DeckInput::default()
        };
        assert!((loud.trim_db() - TRIM_MAX_DB).abs() < 1e-6);
        let broken = DeckInput {
            trim_db: f32::NAN,
            ..DeckInput::default()
        };
        assert_eq!(broken.gain().to_bits(), 1.0f32.to_bits());
        let six = DeckInput {
            trim_db: 6.0,
            ..DeckInput::default()
        };
        assert!((six.gain() - 1.9953).abs() < 1e-3);
        // Missing fields take their defaults; an older file has none.
        let read: LiveInputSettings =
            serde_json::from_str(r#"{"decks":[{"trim_db":-3.0},{},{"show":"Scope"},{}]}"#).unwrap();
        assert_eq!(read.decks[0].trim_db, -3.0);
        assert_eq!(read.decks[0].show, Show::Both);
        assert_eq!(read.decks[2].show, Show::Scope);
        assert!(read.decks.iter().all(|d| d.stereo), "the spread on");
        let none: LiveInputSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(none, LiveInputSettings::default());
    }

    #[test]
    fn the_stereo_switch_is_kept_and_read_back() {
        let off = LiveInputSettings {
            decks: [DeckInput {
                stereo: false,
                ..DeckInput::default()
            }; DECKS],
            boxes: [DeckInput {
                stereo: false,
                show: Show::Neither,
                ..DeckInput::default()
            }; DECKS],
        };
        let text = serde_json::to_string(&off).unwrap();
        let read: LiveInputSettings = serde_json::from_str(&text).unwrap();
        assert_eq!(read, off);
        let read: LiveInputSettings =
            serde_json::from_str(r#"{"decks":[{"stereo":false,"show":"Spectrum"},{},{},{}]}"#)
                .unwrap();
        assert!(!read.decks[0].stereo && read.decks[1].stereo);
        assert_eq!(read.decks[0].show, Show::Spectrum);
        assert!(
            read.boxes.iter().all(|b| *b == DeckInput::default()),
            "boxes all on"
        );
    }

    #[test]
    fn the_view_tracks_time_by_the_samples_it_gets() {
        let mut view = LiveView::new(48_000, DeckInput::default());
        view.analyse();
        assert_eq!(view.shown(), Shown::default(), "nothing came yet");
        let tone: Vec<f32> = (0..4_800)
            .flat_map(|i| {
                let x = (i as f32 * 0.13).sin() * 0.5;
                [x, x]
            })
            .collect();
        view.feed(&tone);
        view.analyse();
        assert!((view.shown().peak[0] - 0.5).abs() < 0.01);
        assert!(view.spectrum().bars.iter().any(|&b| b > -12.0));
        let (trace, gain) = view.scope_trace();
        assert_eq!(trace.len(), 960, "20 ms");
        assert!(
            (gain - 1.8).abs() < 0.01,
            "a peak of 0.5 fills the height: {gain}"
        );
        // Longer, then the same tone locked to a clock's beat at 120 BPM:
        // the last whole sixteenth of a beat.
        view.settings.scope_length = scope::step(view.settings.scope_length, true);
        assert_eq!(view.scope_trace().0.len(), 2_400, "50 ms");
        view.recording = Some(crate::waveform::live::LivePeaks::new(48_000));
        view.recording.as_mut().unwrap().feed(&tone);
        view.beats
            .follow(10.3, 120.0, view.recording.as_ref().unwrap().end_s());
        view.settings.scope_beat = true;
        view.settings.scope_length = 0;
        assert_eq!(view.scope_trace().0.len(), 1_500, "a sixteenth of a beat");
    }
}
