//! A channel played by a Digitone II running Wishes: its sound comes from
//! the DN2's ring, its four stems are the DN2's track groups, its cue mix
//! goes to the headphones, and the DN2's sequencer follows the master clock.
//! Everything here runs on the audio thread: no allocation, no lock.

use fades_dn2::audio::{BUS_CUE, BUS_GROUP, BUS_MAIN, BUS_RETURNS, Engine, GROUPS, IN_RATE};
use fades_dn2::follow::{Clock, Segment, SyncSink, Time};
use fades_dn2::ring::FrameSource;
use fades_mixer::FilterModel;
use fades_mixer::stem_strip::{StemControls, StemStrip};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Quarter notes in a bar of the master clock.
const BAR_BEATS: f64 = 4.0;
/// The DN2 plays 3 dB above its own output (the User, 2026-12-20): in the
/// channel and in the headphones alike. 10^(3/20).
pub const LEVEL_BOOST: f32 = 1.412_537_5;

/// One DN2 deck, built off the audio thread and handed over whole.
pub struct Dn2Deck {
    source: Box<dyn FrameSource + Send>,
    audio: Engine,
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
            playing: false,
            stems: std::array::from_fn(|_| buffer()),
            insert: buffer(),
            bypass: buffer(),
            main_share: 1.0,
            cue_pair: None,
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

    /// The DN2's pattern volume (0..127), for the level of the stems.
    pub fn set_pattern_volume(&mut self, volume: f32) {
        self.audio.set_pattern_volume(volume);
    }

    /// How late the DN2's sound is heard, in output frames.
    pub fn latency_frames(&self) -> f64 {
        self.audio.latency_frames()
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
        let want_main = plays_main(&strip.controls());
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
            o[0] = (pair[0] * share + stem[0] * (1.0 - share)) * LEVEL_BOOST;
            o[1] = (pair[1] * share + stem[1] * (1.0 - share)) * LEVEL_BOOST;
        }
        out[len..].fill(0.0);
        self.main_share = to;
    }

    /// Adds the DN2's cue mix of the last block to the headphones' bus.
    pub fn add_cue(&self, cue: &mut [f32]) {
        let frames = cue.len() / 2;
        for (c, x) in cue.iter_mut().zip(self.audio.bus(BUS_CUE, frames)) {
            *c += x * LEVEL_BOOST;
        }
    }

    /// Tells the box's stream where the master clock is at the first frame of the
    /// last block: the DN2's sequencer locks to it. `beat` and `bpm` are the
    /// master clock's.
    pub fn follow(&mut self, frames: usize, bpm: f64, beat: f64) {
        let Some(sync) = &self.sync else {
            return;
        };
        let Some(played) = self.audio.played() else {
            return;
        };
        let time = Time {
            playing: self.playing,
            bpm,
            beats: beat,
            bar_start: None,
            bar_beats: BAR_BEATS,
            loop_beats: None,
        };
        let ratio = IN_RATE / self.rate;
        let segment = self.clock.block(&time, frames, played, ratio, self.rate);
        sync.push(&segment);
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fades_dn2::follow::Report;
    use fades_dn2::ring::CHANNELS;
    use std::sync::{Arc, Mutex};

    /// A steady DN2: every track at `level`, the returns silent, main what
    /// the DN2 makes of the tracks at volume 100, the cue pair at `level`.
    struct Steady {
        pos: u64,
        level: f32,
    }

    fn channel(c: usize, level: f32) -> f32 {
        match c {
            0 | 1 => 16.0 * level * fades_dn2::audio::stem_gain(100.0),
            34..40 => 0.0,
            _ => level,
        }
    }

    impl FrameSource for Steady {
        fn available(&self) -> u64 {
            100_000
        }
        fn position(&self) -> u64 {
            self.pos
        }
        fn read_all(&mut self, out: &mut [f32], max: usize) -> usize {
            let n = max.min(out.len() / CHANNELS);
            for frame in out[..n * CHANNELS].as_chunks_mut::<CHANNELS>().0 {
                for (c, x) in frame.iter_mut().enumerate() {
                    *x = channel(c, self.level);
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
        Dn2Deck::new(
            Box::new(Steady {
                pos: 0,
                level: 0.25,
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
        let main = channel(0, 0.25) * LEVEL_BOOST;
        assert!(
            out.iter().all(|x| (x - main).abs() < 1e-5),
            "{:?}",
            &out[..4]
        );
    }

    #[test]
    fn a_muted_group_takes_its_tracks_out() {
        let mut d = deck(None);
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

    #[test]
    fn every_block_tells_the_helper_where_the_master_clock_is() {
        let sink = Sink::default();
        let mut d = deck(Some(sink.clone()));
        let mut strip = StemStrip::new(48_000.0);
        let mut out = vec![0.0; 512];
        d.render(&mut out, &mut strip, FILTER);
        d.follow(256, 120.0, 9.0);
        d.set_playing(true);
        d.render(&mut out, &mut strip, FILTER);
        d.follow(256, 120.0, 9.0 + 256.0 / 24_000.0);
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
}
