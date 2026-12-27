//! A channel played by a Digitone II running Wishes: its sound comes from
//! the DN2's ring, its four stems are the DN2's track groups, its cue mix
//! goes to the headphones, and the DN2's sequencer follows the master clock
//! (or its deck leads the clock: `dn2_lead`).
//! Everything here runs on the audio thread: no allocation, no lock.

use crate::dn2_lead::{BAR_BEATS, Leading, OthersStop, box_runs};
use crate::dn2_watch::Dn2Watch;
use fades_dn2::audio::{BUS_CUE, BUS_GROUP, BUS_MAIN, BUS_RETURNS, Engine, GROUPS, IN_RATE};
use fades_dn2::follow::{Clock, Segment, Step, SyncSink, TIGHT_LEAD_MS, Time};
use fades_dn2::ring::FrameSource;
use fades_dn2::route::{self, Routes};
use fades_mixer::FilterModel;
use fades_mixer::stem_strip::{StemControls, StemStrip};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const _: () = assert!(GROUPS == crate::STEMS, "a group per stem");

/// The box plays 12 dB above its own output by default, in the channel and
/// in the headphones alike: a groovebox is far quieter than a mastered
/// track (the User, 2026-12-21). 10^(12/20).
pub const LEVEL_BOOST: f32 = 3.981_071_7;
/// The pattern volume that leaves the stems at the box's own level.
const FULL_PATTERN_VOLUME: f32 = 127.0;
/// The gain boost's default and its limits, dB (the box's settings).
pub const BOOST_DB: f32 = 12.0;
pub const BOOST_RANGE: std::ops::RangeInclusive<f32> = 0.0..=24.0;

/// The gain a boost of `db` gives, within `BOOST_RANGE` (not a number:
/// the default).
pub fn boost_gain(db: f32) -> f32 {
    let db = if db.is_finite() { db } else { BOOST_DB };
    10f32.powf(db.clamp(*BOOST_RANGE.start(), *BOOST_RANGE.end()) / 20.0)
}

/// A DN2 deck's settings, as the engine takes them (`Command::Dn2Tune`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tuning {
    /// The allowance for late USB transfers in the fill target.
    pub safety_ms: f32,
    /// Blocks per USB transfer the box streams with
    /// (`fades_dn2::usb::transfer`): one transfer is in the fill target.
    pub transfer_blocks: usize,
    /// A start may come `TIGHT_LEAD_MS` late and keep its first bar (the
    /// box's Normal latency); off, the box is heard that much sooner (Low
    /// latency).
    pub tight_starts: bool,
    /// Where each of the DN2's pairs goes.
    pub routes: Routes,
    /// The input pair is the DN2's cue mix (Wishes): the headphones only.
    pub in_locked: bool,
    /// The box's level above its own output, dB, in the channel and the
    /// headphones.
    pub boost_db: f32,
    /// The box's track groups are the deck's stems (a Digitone II): they
    /// go to the deck's stem taps for the screen.
    pub groups: bool,
    /// What the box does when the other decks stop (`dn2_lead`).
    pub others_stop: OthersStop,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            safety_ms: fades_dn2::audio::SAFETY_MS,
            transfer_blocks: fades_dn2::usb::transfer::DEFAULT_BLOCKS,
            tight_starts: false,
            routes: route::default_routes(),
            in_locked: false,
            boost_db: BOOST_DB,
            groups: false,
            others_stop: OthersStop::Stop,
        }
    }
}

/// Ring frames a start may come late with these settings (0 = the
/// stream's own allowance).
fn reach_frames(tight: bool, in_rate: f64) -> u32 {
    if tight {
        (TIGHT_LEAD_MS / 1000.0 * in_rate).round() as u32
    } else {
        0
    }
}

/// The lead tight starts add to the latency, ms (0 without them).
pub fn lead_ms(tight: bool) -> f64 {
    f64::from(reach_frames(tight, IN_RATE)) / IN_RATE * 1000.0
}

/// How long (s) the box plays on without being told where the music is:
/// the stream lets it go when its newest segment is this old (24,000 ring
/// frames, its `STALE`).
pub const UNTOLD_LIMIT_S: f64 = 0.5;

/// One DN2 deck, built off the audio thread and handed over whole.
pub struct Dn2Deck {
    source: Box<dyn FrameSource + Send>,
    audio: Engine,
    /// The box's own rate: its ring's frames per second.
    in_rate: f64,
    /// A tight start is heard later by its lead; a box that joins in its
    /// place instead has none.
    leads: bool,
    sync: Option<Box<dyn SyncSink + Send>>,
    clock: Clock,
    rate: f64,
    playing: bool,
    /// The stems as the strip takes them: one interleaved stereo buffer per
    /// group, and the strip's two outputs.
    stems: [Box<[f32]>; GROUPS],
    insert: Box<[f32]>,
    bypass: Box<[f32]>,
    /// 1 = the DN2's main plays, 0 = the stems do; it slides across one
    /// block when the stem controls leave or reach their rest.
    main_share: f32,
    /// Set while the DN2 confirms it puts the cued track on its cue pair
    /// (the app holds the DN2's cue flag); without it the pair is the
    /// DN2's input and never reaches the headphones.
    cue_pair: Option<Arc<AtomicBool>>,
    tuning: Tuning,
    /// The frames the box's stream delivers at once, when the stream says
    /// so itself (`with_burst`); else one transfer of the tuning's size.
    burst: Option<u32>,
    /// The deck's own clock, for when it leads.
    leading: Leading,
    /// What the log reads (`Dn2Watch`), when the app asked for it.
    watch: Option<Arc<Dn2Watch>>,
    /// The run the box was told last (0 = stopped) and where the next
    /// block's beat should be: a run that changes without a resync shows
    /// the master clock's jump.
    told_run: u64,
    next_beat: Option<f64>,
    /// What moved the master clock's beat the deck is told next
    /// (`note_clock_cause`), named with a new run in the log.
    clock_cause: fades_sync::ClockCause,
    /// The master deck at the block the deck is told next, for the log.
    master: Option<usize>,
    /// Seconds of output since the box was last told where the music is.
    untold: f64,
    /// What changed the run while the deck coasted (primed), told with
    /// the first block the box hears again: its step, gap and cause.
    coasted: Option<(Step, f64, fades_sync::ClockCause)>,
}

impl std::fmt::Debug for Dn2Deck {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Dn2Deck")
            .field("playing", &self.playing)
            .field("running", &self.audio.is_running())
            .finish_non_exhaustive()
    }
}

/// Whether the deck plays the DN2's own main: every stem control is at
/// rest, so the stems would only rebuild it.
pub fn plays_main(controls: &[StemControls]) -> bool {
    controls.iter().all(|c| *c == StemControls::default())
}

impl Dn2Deck {
    /// Allocates: call it off the audio thread. `block` is the output's
    /// usual block, `max_block` the most one render asks for. `first_run`
    /// numbers the DN2's runs (a time stamp, so a new deck never repeats an
    /// old one's).
    pub fn new(
        source: Box<dyn FrameSource + Send>,
        sync: Option<Box<dyn SyncSink + Send>>,
        rate: f64,
        block: usize,
        max_block: usize,
        first_run: u64,
    ) -> Self {
        let audio = Engine::new(rate, block, max_block);
        let max_block = audio.max_block();
        let buffer = || vec![0.0f32; 2 * max_block].into_boxed_slice();
        Self {
            source,
            audio,
            sync,
            clock: Clock::new(first_run),
            rate,
            in_rate: IN_RATE,
            leads: true,
            playing: false,
            stems: std::array::from_fn(|_| buffer()),
            insert: buffer(),
            bypass: buffer(),
            main_share: 1.0,
            cue_pair: None,
            tuning: Tuning::default(),
            burst: None,
            leading: Leading::default(),
            watch: None,
            told_run: 0,
            next_beat: None,
            clock_cause: fades_sync::ClockCause::default(),
            master: None,
            untold: 0.0,
            coasted: None,
        }
    }

    /// The box runs at `rate`, not the usual one, and its channels are its
    /// tracks as they are (no pattern volume to take off the stems). Off
    /// the audio thread, before the deck is handed over.
    #[must_use]
    pub fn with_source_rate(mut self, rate: f64) -> Self {
        self.audio =
            Engine::with_in_rate(rate, self.rate, self.audio.block(), self.audio.max_block());
        self.in_rate = rate;
        self.leads = false;
        self.audio.set_pattern_volume(FULL_PATTERN_VOLUME);
        self.apply_fill();
        self
    }

    /// Counts where the deck's sound fell silent and where the box was
    /// stopped or started again, for the app's log.
    #[must_use]
    pub fn with_watch(mut self, watch: Arc<Dn2Watch>) -> Self {
        self.watch = Some(watch);
        self
    }

    /// The stream delivers `frames` at once (it says so itself): the fill
    /// target holds that burst instead of one transfer of the tuning's
    /// size. Off the audio thread, before the deck is handed over.
    #[must_use]
    pub fn with_burst(mut self, frames: u32) -> Self {
        self.burst = Some(frames);
        self.apply_fill();
        self
    }

    fn apply_fill(&mut self) {
        self.audio.set_fill(fades_dn2::audio::Fill {
            safety_ms: self.tuning.safety_ms,
            blocks: self.tuning.transfer_blocks,
            burst: self.burst,
        });
    }

    /// The deck's settings. Real-time safe: a new safety or transfer size
    /// primes the ring again (a short silence).
    pub fn set_tuning(&mut self, tuning: Tuning) {
        self.tuning = tuning;
        self.apply_fill();
        self.audio.set_routes(tuning.routes, tuning.in_locked);
        if let Some(sync) = &self.sync {
            sync.set_reach(reach_frames(tuning.tight_starts, self.in_rate));
        }
    }

    /// The flag that says the DN2's cue pair carries the cued track.
    #[must_use]
    pub fn with_cue_pair(mut self, flag: Arc<AtomicBool>) -> Self {
        self.cue_pair = Some(flag);
        self
    }

    pub fn set_playing(&mut self, on: bool) {
        self.playing = on;
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    /// The box starts its pattern again from the top on the clock's next
    /// bar line at least 200 ms away (`Clock::restart`), playing on until
    /// then; nothing while the deck is stopped. Real-time safe.
    pub fn resync(&mut self) {
        if self.playing {
            self.clock.restart();
            if let Some(watch) = &self.watch {
                watch.resync_asked();
            }
        }
    }

    /// The DN2's pattern volume (0..127), for the level of the stems.
    pub fn set_pattern_volume(&mut self, volume: f32) {
        self.audio.set_pattern_volume(volume);
    }

    /// How late the DN2's sound is heard, in output frames: the ring and,
    /// with tight starts, the lead a start may come late by.
    pub fn latency_frames(&self) -> f64 {
        let lead = f64::from(reach_frames(
            self.leads && self.tuning.tight_starts,
            self.in_rate,
        )) * self.rate
            / self.in_rate;
        self.audio.latency_frames() + lead
    }

    /// Whether the latency changed since the last call: the ring's target
    /// grew for what the output asks at once. Real-time safe.
    pub fn take_latency_moved(&mut self) -> bool {
        self.audio.take_latency_moved()
    }

    /// The deck's latency for the app (`Controller::dn2_latency`).
    pub(crate) fn publish_latency(&self, slot: &std::sync::atomic::AtomicU64) {
        slot.store(latency_ns(Some(self)), Ordering::Relaxed);
    }

    /// [`Dn2Deck::latency_frames`] as a time at the output's rate.
    pub fn latency(&self) -> std::time::Duration {
        std::time::Duration::from_secs_f64(self.latency_frames() / self.rate)
    }

    /// Renders one block into `out` (interleaved stereo): the DN2's main
    /// while the stem controls rest, else its groups through `strip`.
    pub fn render(&mut self, out: &mut [f32], strip: &mut StemStrip, filter: (FilterModel, f32)) {
        let frames = (out.len() / 2).min(self.audio.max_block());
        let len = 2 * frames;
        let cue_pair = self
            .cue_pair
            .as_ref()
            .is_some_and(|f| f.load(Ordering::Relaxed));
        self.audio.set_cue_pair(cue_pair);
        self.audio.render(self.source.as_mut(), frames);
        self.count_ring(frames);
        // A pair sent to the headphones is in the DN2's own main: the deck
        // plays the stems then, which leave it out.
        let want_main = plays_main(&strip.controls())
            && !route::leaves_main(&self.tuning.routes, self.tuning.in_locked);
        let stems_needed = !want_main || self.main_share < 1.0;
        if stems_needed {
            for (g, stem) in self.stems.iter_mut().enumerate() {
                stem[..len].copy_from_slice(self.audio.bus(BUS_GROUP + g, frames));
            }
            let mut stems = self.stems.each_mut().map(|s| &mut s[..len]);
            strip.process(
                &mut stems,
                &mut self.insert[..len],
                &mut self.bypass[..len],
                filter,
            );
            let returns = self.audio.bus(BUS_RETURNS, frames);
            for ((x, b), r) in self.insert[..len]
                .iter_mut()
                .zip(&self.bypass[..len])
                .zip(returns)
            {
                *x += b + r;
            }
        } else {
            let audio = &self.audio;
            strip.meter_only(std::array::from_fn(|g| audio.bus(BUS_GROUP + g, frames)));
        }
        let main = self.audio.bus(BUS_MAIN, frames);
        let boost = boost_gain(self.tuning.boost_db);
        let to = if want_main { 1.0 } else { 0.0 };
        let from = self.main_share;
        let step = (to - from) / frames.max(1) as f32;
        for (k, (o, pair)) in out[..len]
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(main.as_chunks::<2>().0)
            .enumerate()
        {
            let share = from + step * (k + 1) as f32;
            let stem = if stems_needed {
                [self.insert[2 * k], self.insert[2 * k + 1]]
            } else {
                [0.0, 0.0]
            };
            o[0] = (pair[0] * share + stem[0] * (1.0 - share)) * boost;
            o[1] = (pair[1] * share + stem[1] * (1.0 - share)) * boost;
        }
        out[len..].fill(0.0);
        self.main_share = to;
    }

    /// The ring's news for the log: its totals, and the block's frames
    /// when it played silent while priming.
    fn count_ring(&self, frames: usize) {
        let Some(watch) = &self.watch else {
            return;
        };
        watch.ring(self.audio.stats, self.source.overruns());
        watch.sized(self.audio.block(), self.audio.target());
        if self.audio.played().is_none() {
            watch.silent(frames as u64);
        }
    }

    /// Copies the box's four track groups of the last block (`frames`) to
    /// channel `ch`'s stem taps, as routed and before the deck's stem
    /// controls (as a track's stems are what they hold, whatever the
    /// stems' knobs do), at the deck's level (its boost, as its sound in
    /// the deck's own tap). Only when the groups are the deck's stems.
    pub fn tap_groups(&self, taps: &mut crate::live_tap::Taps, ch: usize, frames: usize) {
        if !self.tuning.groups {
            return;
        }
        let boost = boost_gain(self.tuning.boost_db);
        for g in 0..GROUPS {
            taps.copy_stem(ch, g, self.audio.bus(BUS_GROUP + g, frames), boost);
        }
    }

    /// Adds the DN2's cue mix of the last block to the headphones' bus.
    pub fn add_cue(&self, cue: &mut [f32]) {
        let frames = cue.len() / 2;
        let boost = boost_gain(self.tuning.boost_db);
        for (c, x) in cue.iter_mut().zip(self.audio.bus(BUS_CUE, frames)) {
            *c += x * boost;
        }
    }

    /// What the deck offers the sync engine before a block of `frames`
    /// (`dn2_lead`): only a box that follows the clock may lead it.
    /// `tempo` is the channel's tempo fader.
    pub fn lead(&self, tempo: f64, frames: usize) -> Option<fades_sync::Lead> {
        self.sync.as_ref()?;
        let seconds = frames as f64 / self.rate;
        Some(
            self.leading
                .lead(tempo, self.playing, self.tuning.others_stop, seconds),
        )
    }

    /// After the sync step: the tempo the channel's fader goes back to
    /// while the deck follows (`Leading::settle`).
    pub fn settle(&mut self, clock: &fades_sync::SyncState, ch: usize) -> Option<f64> {
        self.leading.settle(clock, ch)
    }

    /// What moved the master clock's beat that `follow` is told next
    /// (`SyncState::moved` as it stood with that beat): a new run names it.
    pub fn note_clock_cause(&mut self, moved: fades_sync::ClockCause) {
        self.clock_cause = moved;
    }

    /// The master deck with the beat `follow` is told next, for the log.
    pub fn note_master(&mut self, master: Option<usize>) {
        self.master = master;
    }

    /// Tells the box's stream where the master clock is at the first frame of the
    /// last block: the DN2's sequencer locks to it. `beat` and `bpm` are the
    /// master clock's; `master_stopped`: another deck is the master and has
    /// stopped (`box_runs`).
    pub fn follow(&mut self, frames: usize, (bpm, beat): (f64, f64), master_stopped: bool) {
        let Some(sync) = &self.sync else {
            return;
        };
        let time = Time {
            playing: box_runs(self.playing, self.tuning.others_stop, master_stopped),
            bpm,
            beats: beat,
            bar_start: None,
            bar_beats: BAR_BEATS,
            loop_beats: None,
        };
        let ratio = self.in_rate / self.rate;
        let Some(played) = self.audio.played() else {
            self.coast(&time, frames, ratio);
            return;
        };
        self.untold = 0.0;
        let segment = self.clock.block(&time, frames, played, ratio, self.rate);
        sync.push(&segment);
        if let Some(top) = self.clock.restart_ahead(&time, played, ratio, self.rate) {
            sync.push(&top);
        }
        self.count_run(&time, &segment, frames);
    }

    /// A block without the box's sound (the ring primes again): the box
    /// plays on from the last segment it was told, so the run follows the
    /// clock through it and goes on when the sound is back. Longer than
    /// the stream waits for a segment (`UNTOLD_LIMIT_S`), the box has been
    /// let go: the next segment starts a run, as at any start.
    fn coast(&mut self, time: &Time, frames: usize, ratio: f64) {
        if self.playing
            && let Some(watch) = &self.watch
        {
            watch.unfollowed();
        }
        self.untold += frames as f64 / self.rate;
        if self.untold > UNTOLD_LIMIT_S {
            self.clock.lose_place();
            return;
        }
        let _untold = self.clock.block(time, frames, 0.0, ratio, self.rate);
        let (step, gap) = self.clock.step();
        if self.coasted.is_none()
            && matches!(
                step,
                Step::Resync | Step::Start | Step::Loop | Step::Jump | Step::Stopped
            )
        {
            self.coasted = Some((step, gap, self.clock_cause));
        }
        self.next_beat = time
            .playing
            .then_some(time.beats + frames as f64 * time.bpm / 60.0 / self.rate);
    }

    /// A run that changed while the box ran one (it stops and starts its
    /// pattern again on a bar line), or a stop while the deck plays.
    fn count_run(&mut self, time: &Time, segment: &Segment, frames: usize) {
        let run = segment.run;
        let before = std::mem::replace(&mut self.told_run, run);
        let expected = self.next_beat.take();
        if time.playing {
            self.next_beat = Some(time.beats + frames as f64 * time.bpm / 60.0 / self.rate);
        }
        let Some(watch) = &self.watch else {
            return;
        };
        let (step, gap) = self.clock.step();
        watch.kept(step, gap);
        let coasted = self.coasted.take();
        watch.phase(&crate::dn2_watch::Phase {
            clock_beat: time.beats,
            told_beat: segment.beats,
            carried: self.clock.carried_beats(),
            bpm: time.bpm,
            run,
            fill_frames: self.source.available(),
            master: self.master,
            blocks: 0,
            playing: self.playing,
        });
        if before != 0 && run != 0 && run != before {
            // a run begun while the deck primed: what began it then
            let (step, gap, moved) = coasted.unwrap_or((
                step,
                expected.map_or(f64::NAN, |e| time.beats - e),
                self.clock_cause,
            ));
            watch.new_run(crate::dn2_watch::RunNews {
                gap,
                moved,
                step,
                coasted: coasted.is_some(),
                beat: time.beats,
                start: segment.start_beat,
                bpm: time.bpm,
                master: self.master,
            });
        } else if before != 0 && run == 0 && self.playing {
            watch.stop(self.master);
        }
    }

    /// Lets the DN2 go (tempo 0): it keeps the last tempo and stops
    /// following. Called when the deck is taken off.
    pub fn let_go(&self) {
        if let Some(sync) = &self.sync {
            sync.push(&Segment::default());
        }
    }
}

impl crate::Renderer {
    /// Puts a DN2 deck on channel `ch`, or takes it off. The channel's live
    /// input and timecode stop; the old deck lets the DN2 go and goes to be
    /// freed.
    /// A DN2 deck's play or settings; nothing without a deck there.
    pub(crate) fn dn2_command(&mut self, command: &crate::Command) {
        match *command {
            crate::Command::Dn2Play(ch, on) => {
                if let Some(Some(deck)) = self.dn2.get_mut(ch) {
                    deck.set_playing(on);
                }
            }
            crate::Command::Dn2Resync(ch) => {
                if let Some(Some(deck)) = self.dn2.get_mut(ch) {
                    deck.resync();
                }
            }
            crate::Command::Dn2Tune(ch, tuning) => {
                if let Some(Some(deck)) = self.dn2.get_mut(ch) {
                    deck.set_tuning(tuning);
                }
                self.publish_dn2_latency(ch);
            }
            _ => {}
        }
    }

    pub(crate) fn set_dn2(&mut self, ch: usize, deck: Option<Box<Dn2Deck>>) {
        if ch >= crate::SLOTS {
            return;
        }
        if deck.is_some() {
            self.live[ch] = None;
            self.set_timecode(ch, None);
        }
        if let Some(old) = std::mem::replace(&mut self.dn2[ch], deck) {
            old.let_go();
            drop(self.garbage.push(crate::Garbage::Dn2(old)));
        }
        self.publish_dn2_latency(ch);
    }

    /// Channel `ch`'s DN2 deck's latency for the app to read
    /// (`Controller::dn2_latency`): when a deck comes or goes, and when its
    /// settings change (its rate and block are its own for life).
    fn publish_dn2_latency(&self, ch: usize) {
        let Some(slot) = self.stats.dn2_latency_ns.get(ch) else {
            return;
        };
        slot.store(latency_ns(self.dn2[ch].as_deref()), Ordering::Relaxed);
    }
}

/// A deck's latency in nanoseconds; 0 without a deck.
fn latency_ns(deck: Option<&Dn2Deck>) -> u64 {
    deck.map_or(0, |d| {
        u64::try_from(d.latency().as_nanos()).unwrap_or(u64::MAX)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fades_dn2::follow::Report;
    use fades_dn2::ring::CHANNELS;

    #[test]
    fn the_gain_boost_is_in_db_within_its_limits() {
        assert!(
            (boost_gain(BOOST_DB) - LEVEL_BOOST).abs() < 1e-6,
            "the default is +12 dB"
        );
        assert!((boost_gain(0.0) - 1.0).abs() < 1e-6);
        assert!((boost_gain(6.0) - 1.995_262_3).abs() < 1e-5);
        assert!((boost_gain(40.0) - boost_gain(24.0)).abs() < 1e-6, "capped");
        assert!((boost_gain(-5.0) - 1.0).abs() < 1e-6, "never a cut");
        assert!((boost_gain(f32::NAN) - LEVEL_BOOST).abs() < 1e-6);
    }
    use std::sync::{Arc, Mutex};

    /// A steady DN2: every track at `level`, the returns silent, main what
    /// the DN2 makes of the tracks at volume 100, the cue pair at `input`.
    struct Steady {
        pos: u64,
        level: f32,
        input: f32,
    }

    fn channel(c: usize, level: f32, input: f32) -> f32 {
        match c {
            0 | 1 => 16.0 * level * fades_dn2::audio::stem_gain(100.0),
            34..40 => 0.0,
            40.. => input,
            _ => level,
        }
    }

    impl FrameSource for Steady {
        fn available(&self) -> u64 {
            8_000
        }
        fn position(&self) -> u64 {
            self.pos
        }
        fn read_all(&mut self, out: &mut [f32], max: usize) -> usize {
            let n = max.min(out.len() / CHANNELS);
            for frame in out[..n * CHANNELS].as_chunks_mut::<CHANNELS>().0 {
                for (c, x) in frame.iter_mut().enumerate() {
                    *x = channel(c, self.level, self.input);
                }
            }
            self.pos += n as u64;
            n
        }
        fn skip(&mut self, frames: u64) -> u64 {
            self.pos += frames;
            frames
        }
    }

    #[derive(Default, Clone)]
    struct Sink(Arc<Mutex<Vec<Segment>>>);

    impl SyncSink for Sink {
        fn push(&self, s: &Segment) {
            self.0.lock().unwrap().push(*s);
        }
        fn report(&self) -> Report {
            Report::default()
        }
    }

    fn deck(sink: Option<Sink>) -> Dn2Deck {
        deck_with(sink, 0.25)
    }

    fn deck_with(sink: Option<Sink>, input: f32) -> Dn2Deck {
        Dn2Deck::new(
            Box::new(Steady {
                pos: 0,
                level: 0.25,
                input,
            }),
            sink.map(|s| Box::new(s) as Box<dyn SyncSink + Send>),
            48_000.0,
            256,
            4096,
            1,
        )
    }

    const FILTER: (FilterModel, f32) = (FilterModel::Standard, 0.0);

    #[test]
    fn with_the_stems_at_rest_the_deck_plays_the_dn2s_main() {
        let mut d = deck(None);
        let mut strip = StemStrip::new(48_000.0);
        let mut out = vec![0.0; 512];
        d.render(&mut out, &mut strip, FILTER);
        let main = channel(0, 0.25, 0.25) * LEVEL_BOOST;
        assert!(
            out.iter().all(|x| (x - main).abs() < 1e-5),
            "{:?}",
            &out[..4]
        );
    }

    #[test]
    fn a_muted_group_takes_its_tracks_out() {
        // A box whose input is silent: the input plays under no stem.
        let mut d = deck_with(None, 0.0);
        let mut strip = StemStrip::new(48_000.0);
        let mut out = vec![0.0; 512];
        d.render(&mut out, &mut strip, FILTER);
        let all_on = d.render_level(&mut strip);
        strip.set(
            0,
            StemControls {
                mute: true,
                ..StemControls::default()
            },
        );
        for _ in 0..20 {
            d.render(&mut out, &mut strip, FILTER);
        }
        let one_muted = out[out.len() - 1];
        // Twelve tracks of sixteen are left.
        assert!(
            (one_muted - all_on * 0.75).abs() < 1e-3,
            "{one_muted} vs {all_on}"
        );
    }

    impl Dn2Deck {
        /// The level of the last frame of one more block.
        fn render_level(&mut self, strip: &mut StemStrip) -> f32 {
            let mut out = vec![0.0; 512];
            self.render(&mut out, strip, FILTER);
            out[511]
        }
    }

    #[test]
    fn the_stem_meters_follow_the_groups_while_the_main_plays() {
        let mut d = deck(None);
        let mut strip = StemStrip::new(48_000.0);
        let mut out = vec![0.0; 512];
        for _ in 0..4 {
            d.render(&mut out, &mut strip, FILTER);
        }
        // Each group is four tracks at 0.25, times the stem gain.
        let want = 4.0 * 0.25 * fades_dn2::audio::stem_gain(100.0);
        assert!(
            strip.peaks().iter().all(|p| (p - want).abs() < 0.01),
            "{:?}",
            strip.peaks()
        );
    }

    #[test]
    fn without_the_cue_flag_the_dn2_s_input_stays_out_of_the_headphones() {
        let mut d = deck(None);
        let mut strip = StemStrip::new(48_000.0);
        let mut out = vec![0.0; 512];
        d.render(&mut out, &mut strip, FILTER);
        let mut cue = vec![0.1; 512];
        d.add_cue(&mut cue);
        assert!(cue.iter().all(|x| (x - 0.1).abs() < 1e-6), "{}", cue[0]);
    }

    #[test]
    fn the_cue_pair_goes_to_the_headphones() {
        let mut d = deck(None).with_cue_pair(Arc::new(AtomicBool::new(true)));
        let mut strip = StemStrip::new(48_000.0);
        let mut out = vec![0.0; 512];
        d.render(&mut out, &mut strip, FILTER);
        let mut cue = vec![0.1; 512];
        d.add_cue(&mut cue);
        // The cue pair is raw: times the stem gain (0.62 at volume 100),
        // and the deck's boost.
        assert!(
            cue.iter()
                .all(|x| (x - (0.1 + 0.25 * 0.62 * LEVEL_BOOST)).abs() < 0.003),
            "{}",
            cue[0]
        );
    }

    /// Blocks of 256 frames until the stems settle; the last frame of the
    /// deck and of the headphones.
    fn settled(d: &mut Dn2Deck) -> (f32, f32) {
        let mut strip = StemStrip::new(48_000.0);
        let mut out = vec![0.0; 512];
        for _ in 0..20 {
            d.render(&mut out, &mut strip, FILTER);
        }
        let mut cue = vec![0.0; 512];
        d.add_cue(&mut cue);
        (out[511], cue[511])
    }

    #[test]
    fn the_default_settings_sound_as_before() {
        let (mut plain, mut tuned) = (deck(None), deck(None));
        tuned.set_tuning(Tuning::default());
        let mut strips = [StemStrip::new(48_000.0), StemStrip::new(48_000.0)];
        let (mut a, mut b) = (vec![0.0; 512], vec![0.0; 512]);
        for _ in 0..10 {
            plain.render(&mut a, &mut strips[0], FILTER);
            tuned.render(&mut b, &mut strips[1], FILTER);
            assert_eq!(a, b);
        }
    }

    #[test]
    fn a_track_sent_to_the_headphones_leaves_the_deck() {
        let gain = fades_dn2::audio::stem_gain(100.0);
        let mut d = deck_with(None, 0.0);
        let mut routes = route::default_routes();
        routes[0] = route::Route::Headphones;
        d.set_tuning(Tuning {
            routes,
            ..Tuning::default()
        });
        let (deck, cue) = settled(&mut d);
        assert!(
            (deck - 15.0 * 0.25 * gain * LEVEL_BOOST).abs() < 1e-3,
            "fifteen tracks left: {deck}"
        );
        assert!((cue - 0.25 * gain * LEVEL_BOOST).abs() < 1e-4, "{cue}");
    }

    /// The stem taps carry each group as routed (a track sent to the
    /// headphones left out of its group), before the stem controls, at the
    /// deck's boost: bit for bit the box's group buses times the boost.
    #[test]
    fn the_stem_taps_carry_each_routed_group_bit_for_bit() {
        let mut d = deck(None);
        let mut routes = route::default_routes();
        routes[0] = route::Route::Headphones;
        let mut strip = StemStrip::new(48_000.0);
        // A stem control away from rest: the deck plays its groups through
        // the strip, which changes them in its own buffers only.
        let controls = StemControls {
            volume: 0.3,
            ..StemControls::default()
        };
        strip.set(1, controls);
        let (mut taps, mut readers) = crate::live_tap::taps(48_000);
        let mut out = vec![0.0; 512];
        for (boost_db, groups) in [(0.0, true), (12.0, true), (12.0, false)] {
            d.set_tuning(Tuning {
                routes,
                boost_db,
                groups,
                ..Tuning::default()
            });
            for _ in 0..40 {
                d.render(&mut out, &mut strip, FILTER);
            }
            d.tap_groups(&mut taps, 1, 256);
            taps.copy(1, &out);
            let mut got: Vec<Vec<f32>> = vec![Vec::new(); GROUPS];
            readers.read_box(1, |part, s| {
                if let Some(g) = part {
                    got[g].extend_from_slice(s);
                }
            });
            if !groups {
                assert!(got.iter().all(Vec::is_empty), "no groups, no stems");
                continue;
            }
            let gain = boost_gain(boost_db);
            for (g, got) in got.iter().enumerate() {
                let want: Vec<u32> = d
                    .audio
                    .bus(BUS_GROUP + g, 256)
                    .iter()
                    .map(|x| (x * gain).to_bits())
                    .collect();
                let got: Vec<u32> = got.iter().map(|x| x.to_bits()).collect();
                assert_eq!(got, want, "group {g} at {boost_db} dB");
            }
            let first = got[0][0];
            let gain_100 = fades_dn2::audio::stem_gain(100.0);
            assert!(
                (first - 3.0 * 0.25 * gain_100 * gain).abs() < 1e-4,
                "three tracks in the first group: {first}"
            );
            assert!((got[1][0] - 4.0 * 0.25 * gain_100 * gain).abs() < 1e-4);
        }
    }

    #[test]
    fn on_wishes_the_input_is_the_cue_only_while_the_box_says_so() {
        let tuning = Tuning {
            in_locked: true,
            ..Tuning::default()
        };
        let flag = Arc::new(AtomicBool::new(false));
        let mut d = deck_with(None, 0.1).with_cue_pair(Arc::clone(&flag));
        d.set_tuning(tuning);
        let (deck, cue) = settled(&mut d);
        assert_eq!(cue, 0.0, "the box's input stays out of the headphones");
        let main = channel(0, 0.25, 0.1) * LEVEL_BOOST;
        assert!((deck - main).abs() < 1e-5, "the DN2's own main: {deck}");
        flag.store(true, Ordering::Relaxed);
        let (_, cue) = settled(&mut d);
        let gain = fades_dn2::audio::stem_gain(100.0);
        assert!((cue - 0.1 * gain * LEVEL_BOOST).abs() < 1e-4, "{cue}");
    }

    #[test]
    fn tight_starts_add_their_lead_to_the_latency_and_the_safety_its_own() {
        let mut d = deck(None);
        let before = d.latency_frames();
        d.set_tuning(Tuning {
            tight_starts: true,
            ..Tuning::default()
        });
        assert!((d.latency_frames() - before - 1_728.0).abs() < 1e-9);
        assert!((lead_ms(true) - 36.0).abs() < 1e-9 && lead_ms(false) == 0.0);
        d.set_tuning(Tuning {
            safety_ms: fades_dn2::audio::LOW_SAFETY_MS,
            ..Tuning::default()
        });
        assert!(
            (before - d.latency_frames() - 1_152.0).abs() < 1.0,
            "24 ms less"
        );
    }

    #[test]
    fn a_dn2_burst_the_stream_says_holds_through_new_settings() {
        let usual = deck(None).latency_frames();
        let mut d = deck(None).with_burst(128);
        assert!(
            (usual - d.latency_frames() - 40.0).abs() < 1e-9,
            "128 frames, not 168"
        );
        d.set_tuning(Tuning {
            transfer_blocks: 10,
            ..Tuning::default()
        });
        assert!(
            (usual - d.latency_frames() - 40.0).abs() < 1e-9,
            "the stream's own burst, whatever size the settings name"
        );
    }

    #[test]
    fn a_smaller_transfer_lowers_the_published_latency_by_its_frames() {
        let (mut r, _controller) = crate::channel(48_000);
        r.set_dn2(0, Some(Box::new(deck(None))));
        let before = published(&r) as f64;
        let small = Tuning {
            safety_ms: 2.0,
            transfer_blocks: 10,
            ..Tuning::default()
        };
        let two_ms = Tuning {
            safety_ms: 2.0,
            ..Tuning::default()
        };
        r.dn2_command(&crate::Command::Dn2Tune(0, two_ms));
        let at_24 = published(&r) as f64;
        r.dn2_command(&crate::Command::Dn2Tune(0, small));
        let at_10 = published(&r) as f64;
        // 168 - 70 = 98 frames at 48 kHz
        let less = at_24 - at_10;
        assert!((less - 98.0 / 48_000.0 * 1e9).abs() < 2.0, "{less} ns");
        assert!(before > at_24, "30 ms less safety");
    }

    /// The latency the app reads for channel 0.
    fn published(r: &crate::Renderer) -> u64 {
        r.stats.dn2_latency_ns[0].load(Ordering::Relaxed)
    }

    #[test]
    fn the_deck_s_latency_is_published_and_follows_tight_starts() {
        let (mut r, _controller) = crate::channel(48_000);
        assert_eq!(published(&r), 0, "no deck: none");
        let d = deck(None);
        let want = d.latency_frames() / 48_000.0 * 1e9;
        r.set_dn2(0, Some(Box::new(d)));
        assert!(
            (published(&r) as f64 - want).abs() < 2.0,
            "{}",
            published(&r)
        );
        let tight = Tuning {
            tight_starts: true,
            ..Tuning::default()
        };
        r.dn2_command(&crate::Command::Dn2Tune(0, tight));
        let more = published(&r) as f64 - want;
        assert!((more - 36e6).abs() < 2.0, "36 ms more: {more}");
        r.dn2_command(&crate::Command::Dn2Tune(0, Tuning::default()));
        assert!((published(&r) as f64 - want).abs() < 2.0);
        r.set_dn2(0, None);
        assert_eq!(published(&r), 0, "taken off: none");
    }

    /// The output asks for a larger block than the deck was built for (a
    /// Bluetooth output after a stall): the ring is sized for it at once,
    /// and the latency the app reads grows with it.
    #[test]
    fn a_larger_block_grows_the_ring_and_the_published_latency() {
        let (r, _controller) = crate::channel(48_000);
        let mut d = deck(None);
        let before = d.latency_frames();
        let mut strip = StemStrip::new(48_000.0);
        let mut out = vec![0.0; 512];
        d.render(&mut out, &mut strip, FILTER);
        assert!(!d.take_latency_moved(), "the usual block: nothing moves");
        let mut big = vec![0.0; 2 * 882];
        d.render(&mut big, &mut strip, FILTER);
        assert!(d.take_latency_moved());
        assert!(!d.take_latency_moved(), "said once");
        let grew = d.latency_frames() - before;
        assert!((grew - (882.0 - 256.0)).abs() < 1e-6, "{grew}");
        d.publish_latency(&r.stats.dn2_latency_ns[0]);
        let want = d.latency_frames() / 48_000.0 * 1e9;
        assert!((published(&r) as f64 - want).abs() < 2.0);
        for _ in 0..20 {
            d.render(&mut big, &mut strip, FILTER);
        }
        assert!(d.audio.is_running(), "it plays on the larger block");
        assert_eq!(d.audio.stats.underruns, 0);
    }

    #[test]
    fn every_block_tells_the_helper_where_the_master_clock_is() {
        let sink = Sink::default();
        let mut d = deck(Some(sink.clone()));
        let mut strip = StemStrip::new(48_000.0);
        let mut out = vec![0.0; 512];
        d.render(&mut out, &mut strip, FILTER);
        d.follow(256, (120.0, 9.0), false);
        d.set_playing(true);
        d.render(&mut out, &mut strip, FILTER);
        d.follow(256, (120.0, 9.0 + 256.0 / 24_000.0), false);
        d.let_go();
        let got = sink.0.lock().unwrap().clone();
        assert_eq!(got.len(), 3);
        assert_eq!((got[0].run, got[0].tempo120), (0, 14_400), "stopped");
        assert_eq!(
            (got[1].run, got[1].start_beat),
            (2, 12.0),
            "started: the next bar"
        );
        assert_eq!(got[2].tempo120, 0, "let go");
    }

    /// A ring the test feeds: `written` frames so far, all of them 0.1.
    struct Fed {
        written: Arc<std::sync::atomic::AtomicU64>,
        pos: u64,
    }

    impl FrameSource for Fed {
        fn available(&self) -> u64 {
            self.written.load(Ordering::Relaxed) - self.pos
        }
        fn position(&self) -> u64 {
            self.pos
        }
        fn read_all(&mut self, out: &mut [f32], max: usize) -> usize {
            let n = (self.available() as usize)
                .min(max)
                .min(out.len() / CHANNELS);
            out[..n * CHANNELS].fill(0.1);
            self.pos += n as u64;
            n
        }
        fn skip(&mut self, frames: u64) -> u64 {
            let n = frames.min(self.available());
            self.pos += n;
            n
        }
    }

    /// A fed deck that counts for the log, its ring, its counts and its
    /// sink; 48 kHz both sides, blocks of 256.
    fn watched() -> (
        Dn2Deck,
        Arc<std::sync::atomic::AtomicU64>,
        Arc<crate::dn2_watch::Dn2Watch>,
        Sink,
    ) {
        let written = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let watch = Arc::new(crate::dn2_watch::Dn2Watch::default());
        let sink = Sink::default();
        let source = Fed {
            written: Arc::clone(&written),
            pos: 0,
        };
        let deck = Dn2Deck::new(
            Box::new(source),
            Some(Box::new(sink.clone())),
            48_000.0,
            256,
            4096,
            1,
        )
        .with_watch(Arc::clone(&watch));
        (deck, written, watch, sink)
    }

    /// A playing deck whose ring runs dry for `dry` blocks of 256 frames
    /// after a steady start: its counts once it plays again.
    /// A clock jump while the deck primes: the run it began is logged as
    /// that jump (its gap, not the 0 the coasting blocks counted on), and
    /// as begun while priming.
    #[test]
    fn a_jump_while_the_deck_primes_is_logged_as_that_jump() {
        let (mut d, written, watch, _sink) = watched();
        let mut strip = StemStrip::new(48_000.0);
        let mut out = vec![0.0; 512];
        d.set_playing(true);
        written.store(d.latency_frames() as u64, Ordering::Relaxed);
        let step = 256.0 / 24_000.0;
        let mut beat = 9.0;
        for k in 0..120 {
            // blocks 50..70: the ring runs dry; the clock jumps at 65
            let feed = if (50..70).contains(&k) {
                0
            } else if k < 50 {
                256
            } else {
                512
            };
            written.fetch_add(feed, Ordering::Relaxed);
            d.render(&mut out, &mut strip, FILTER);
            if k == 65 {
                beat += 2.0;
            }
            d.follow(256, (120.0, beat), false);
            beat += step;
        }
        let c = watch.counts();
        assert_eq!(c.new_runs, 1, "{c:?}");
        assert!(c.unfollowed > 0, "it primed: {c:?}");
        assert_eq!(c.last_step, Step::Jump);
        assert!(c.run_coasted);
        assert!((c.last_gap - 2.0).abs() < 1e-9, "{}", c.last_gap);
    }

    fn after_a_dry_ring(dry: usize) -> crate::dn2_watch::Dn2Counts {
        let (mut d, written, watch, _sink) = watched();
        let mut strip = StemStrip::new(48_000.0);
        let mut out = vec![0.0; 512];
        d.set_playing(true);
        let step = 256.0 / 24_000.0;
        let mut beat = 9.0;
        // the ring is fed as fast as it is played, from a full target on
        let target = d.latency_frames() as u64;
        written.store(target, Ordering::Relaxed);
        let mut block = |d: &mut Dn2Deck, feed: u64| {
            written.fetch_add(feed, Ordering::Relaxed);
            d.render(&mut out, &mut strip, FILTER);
            d.follow(256, (120.0, beat), false);
            beat += step;
        };
        for _ in 0..50 {
            block(&mut d, 256);
        }
        let steady = watch.counts();
        assert_eq!(
            (steady.underruns, steady.new_runs, steady.unfollowed),
            (0, 0, 0),
            "{steady:?}"
        );
        // the stream stalls: the ring runs dry, the deck primes again
        for _ in 0..dry {
            block(&mut d, 0);
        }
        for _ in 0..60 {
            block(&mut d, 512);
        }
        watch.counts()
    }

    #[test]
    fn a_ring_that_runs_dry_counts_its_silence_and_the_box_plays_on_in_its_run() {
        // 30 blocks: 160 ms
        let after = after_a_dry_ring(30);
        assert_eq!(after.underruns, 1, "{after:?}");
        assert!(after.silent_frames >= 256 * 10, "{after:?}");
        assert!(after.unfollowed >= 10, "{after:?}");
        assert_eq!(after.new_runs, 0, "the run goes on: {after:?}");
        assert_eq!(after.stops, 0);
    }

    #[test]
    fn a_ring_dry_for_longer_than_the_stream_waits_starts_a_run_as_any_start() {
        // 100 blocks: 533 ms, past `UNTOLD_LIMIT_S`
        let after = after_a_dry_ring(100);
        assert_eq!(after.new_runs, 1, "{after:?}");
        // from the last block it still followed: the blocks after the limit
        assert!(after.last_gap > 0.0, "{}", after.last_gap);
    }

    #[test]
    fn a_dropped_backlog_counts_the_frames_it_skipped() {
        let (mut d, written, watch, _sink) = watched();
        let mut strip = StemStrip::new(48_000.0);
        let mut out = vec![0.0; 512];
        let target = d.latency_frames() as u64;
        written.store(target, Ordering::Relaxed);
        d.render(&mut out, &mut strip, FILTER);
        assert_eq!(watch.counts().backlogs, 0);
        written.fetch_add(14_000, Ordering::Relaxed);
        d.render(&mut out, &mut strip, FILTER);
        let c = watch.counts();
        assert_eq!(c.backlogs, 1);
        assert!(c.trimmed_frames > 13_000, "{c:?}");
    }

    #[test]
    fn a_master_clock_jump_or_a_stopped_master_is_counted_while_the_deck_plays() {
        let (mut d, written, watch, _sink) = watched();
        let mut strip = StemStrip::new(48_000.0);
        let mut out = vec![0.0; 512];
        d.set_playing(true);
        written.store(d.latency_frames() as u64, Ordering::Relaxed);
        let step = 256.0 / 24_000.0;
        let mut beat = 9.0;
        for k in 0..20 {
            written.fetch_add(256, Ordering::Relaxed);
            d.render(&mut out, &mut strip, FILTER);
            if k == 10 {
                // half a bar: more than a nudge
                beat += 2.0;
            }
            d.follow(256, (120.0, beat), k >= 15);
            beat += step;
        }
        let c = watch.counts();
        assert_eq!((c.underruns, c.new_runs, c.stops), (0, 1, 1), "{c:?}");
        assert!((c.last_gap - 2.0).abs() < 1e-9, "{}", c.last_gap);
        assert_eq!(c.last_step, fades_dn2::follow::Step::Jump);
    }

    /// The log's numbers: a resync's new run says it was one (no gap, the
    /// pattern from a bar line), a nudge is counted, a stop names the
    /// master, and every block leaves where the box was told it is.
    #[test]
    fn the_watch_says_why_a_run_began_and_where_the_box_was_told_it_is() {
        use fades_dn2::follow::Step;
        let (mut d, written, watch, _sink) = watched();
        let mut strip = StemStrip::new(48_000.0);
        let mut out = vec![0.0; 512];
        d.set_playing(true);
        d.note_master(Some(0));
        written.store(d.latency_frames() as u64, Ordering::Relaxed);
        let step = 256.0 / 24_000.0;
        let mut beat = 9.0;
        for k in 0..400 {
            written.fetch_add(256, Ordering::Relaxed);
            d.render(&mut out, &mut strip, FILTER);
            if k == 5 {
                d.resync();
            }
            if k == 300 {
                beat += 0.01;
            }
            d.follow(256, (120.0, beat), k >= 390);
            beat += step;
        }
        let c = watch.counts();
        assert_eq!((c.new_runs, c.resyncs, c.stops), (1, 1, 1), "{c:?}");
        assert_eq!(c.last_step, Step::Resync);
        assert!(c.last_gap.abs() < 1e-9, "{}", c.last_gap);
        assert!((c.run_start - 12.0).abs() < 1e-9, "{}", c.run_start);
        assert_eq!((c.run_master, c.stop_master), (Some(0), Some(0)));
        assert_eq!(c.nudges, 1);
        assert!((c.last_nudge - 0.01).abs() < 1e-9);
        assert_eq!(
            (c.phase.blocks, c.phase.run, c.phase.master),
            (400, 0, Some(0))
        );
        assert!((c.phase.clock_beat - (beat - step)).abs() < 1e-9);
    }

    #[test]
    fn a_resync_announces_the_pattern_s_top_on_the_next_bar_and_a_stopped_deck_does_nothing() {
        let sink = Sink::default();
        let mut d = deck(Some(sink.clone()));
        let mut strip = StemStrip::new(48_000.0);
        let mut out = vec![0.0; 512];
        let step = 256.0 / 24_000.0;
        let mut beat = 9.0;
        let mut block = |d: &mut Dn2Deck| {
            d.render(&mut out, &mut strip, FILTER);
            d.follow(256, (120.0, beat), false);
            beat += step;
        };
        let taken = |sink: &Sink| std::mem::take(&mut *sink.0.lock().unwrap());
        d.resync();
        block(&mut d);
        assert_eq!(
            taken(&sink)[0].run,
            0,
            "stopped: the resync started nothing"
        );
        d.set_playing(true);
        block(&mut d);
        let start = taken(&sink);
        assert_eq!(
            (start.len(), start[0].run, start[0].start_beat),
            (1, 2, 12.0)
        );
        d.resync();
        // from beat 9.02 the box plays on, bar 12 announced every block
        for _ in 0..280 {
            block(&mut d);
        }
        let got = taken(&sink);
        let (own, ahead): (Vec<&Segment>, Vec<&Segment>) = got.iter().partition(|s| s.run == 2);
        assert_eq!(own.len(), 280, "the box plays on until the bar");
        assert_eq!(ahead.len(), 280);
        assert!(own.iter().all(|s| (s.start_beat - 12.0).abs() < 1e-9));
        for a in &ahead {
            assert_eq!((a.run, a.beats, a.start_beat), (3, 12.0, 12.0));
        }
        // each block's announced top lies on the bar line its own segment
        // places (ring frames at the master's tempo)
        for pair in got.chunks(2) {
            let own = &pair[0];
            let on_bar = own.frame + (12.0 - own.beats) / own.beats_per_frame;
            assert!((pair[1].frame - on_bar).abs() < 1e-6, "{pair:?}");
            assert!((pair[1].beats_per_frame - own.beats_per_frame).abs() < 1e-15);
        }
        block(&mut d);
        let top = taken(&sink);
        assert_eq!(
            (top.len(), top[0].run, top[0].start_beat),
            (1, 3, 12.0),
            "taken over, one restart only"
        );
        d.set_playing(false);
        block(&mut d);
        d.resync();
        block(&mut d);
        assert!(taken(&sink).iter().all(|s| s.run == 0), "stopped again");
    }
}
