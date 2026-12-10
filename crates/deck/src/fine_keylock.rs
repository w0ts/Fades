//! The deck's Fine keylock engines and when they are primed.
//!
//! A Fine engine takes a few megabytes, so a deck on Light holds none: they
//! are built off the audio thread, handed to the deck (`set_keylock_engine`)
//! and, once Light replaces them, handed back (`take_retired_keylock`) to be
//! freed off the audio thread too.
//!
//! Priming a Fine engine costs little, but its first output after priming
//! takes about nine steps of Rubber Band's work (about 1.6 ms, some ten
//! blocks of playing), so starting every layer of a stem deck at once
//! (after a jump) would take more than an audio block. The deck primes
//! every layer at the same moment and starts the first at once, so that
//! the jump is heard on time. The others wait, silent, and start a few
//! steps per `process` call (`START_STEP_FRAMES`): first their first
//! output, then the output they missed (unheard, a piece at a time), so
//! each plays exactly what it would have played had it started with the
//! first, and fades in. After a jog let-go the first waits too, while the
//! playhead plays straight (`bridge`). Layers primed apart would not sound
//! the same: a stretch keeps the input's timing, not the phase of its
//! steady tones, so stems started at different moments would no longer add
//! up. While the deck is stopped, waiting layers work out their first
//! output ahead instead, so that playing starts them all together.

use fades_stretch::Fine;

use crate::{Deck, KeylockEngine, Layers, Pending};

/// A `process` call of this many frames affords one more start step
/// (besides one it always affords): about a step of Rubber Band's work.
const START_STEP_FRAMES: usize = 128;
/// Missed output (frames) a waiting layer works through per start step.
const CATCH_UP_STEP: usize = 256;

/// Fine keylock engines for every layer of a deck.
pub struct FineKeylock {
    sample_rate: u32,
    engines: Box<[Option<Fine>]>,
}

impl std::fmt::Debug for FineKeylock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FineKeylock")
            .field("sample_rate", &self.sample_rate)
            .field("layers", &self.engines.len())
            .finish_non_exhaustive()
    }
}

impl FineKeylock {
    /// Builds `layers` Fine engines at `sample_rate`. This allocates a few
    /// megabytes per layer: never on the audio thread.
    pub fn new(sample_rate: u32, layers: usize) -> Self {
        Self {
            sample_rate,
            engines: (0..layers).map(|_| Some(Fine::new(sample_rate))).collect(),
        }
    }

    fn fits(&self, sample_rate: u32, layers: usize) -> bool {
        self.sample_rate == sample_rate
            && self.engines.len() >= layers
            && self.engines.iter().all(Option::is_some)
    }
}

/// The keylock engine to switch a deck to, with what it needs.
#[derive(Debug)]
pub enum Keylock {
    Light,
    Fine(FineKeylock),
}

impl Keylock {
    pub fn engine(&self) -> KeylockEngine {
        match self {
            Self::Light => KeylockEngine::Light,
            Self::Fine(_) => KeylockEngine::Fine,
        }
    }
}

impl Deck {
    /// Fine engines that fit this deck. This allocates: build them off the
    /// audio thread.
    pub fn fine_keylock(&self) -> FineKeylock {
        FineKeylock::new(self.output_rate, self.capacity())
    }

    /// Picks the keylock engine. While the stretchers are heard, the deck
    /// fades out, switches at the silent moment and fades back in. Fine
    /// engines the deck does not take (it has some already, or they do not
    /// fit) and those Light replaces come back through `take_retired_keylock`.
    pub fn set_keylock_engine(&mut self, keylock: Keylock) {
        let engine = keylock.engine();
        if let Keylock::Fine(fine) = keylock {
            if self.fine.is_none() && fine.fits(self.output_rate, self.capacity()) {
                self.fine = Some(fine);
            } else {
                self.retire(fine);
            }
            if self.fine.is_none() {
                return;
            }
        }
        if self.next_engine.is_some() && engine == self.engine {
            // Asked back before the switch went through.
            self.next_engine = None;
            if engine == KeylockEngine::Light
                && let Some(fine) = self.fine.take()
            {
                self.retire(fine);
            }
            return;
        }
        if self.next_engine.unwrap_or(self.engine) == engine {
            return;
        }
        if !self.stretching || self.gain == 0.0 {
            self.switch_engine(engine);
            return;
        }
        self.next_engine = Some(engine);
        self.pending = Some(Pending {
            jump_to: self.pending.and_then(|p| p.jump_to),
            then: self.target_transport(),
            keylock: Some(self.state().keylock),
            issued_at: self.pending.map_or(self.position, |p| p.issued_at),
        });
    }

    /// Fine engines the deck no longer uses, to free off the audio thread.
    /// The owner takes them after every `set_keylock_engine` and every
    /// `process` call: the deck keeps only the last ones.
    pub fn take_retired_keylock(&mut self) -> Option<FineKeylock> {
        self.retired.take()
    }

    fn retire(&mut self, fine: FineKeylock) {
        self.retired = Some(fine);
    }

    pub(crate) fn switch_engine(&mut self, engine: KeylockEngine) {
        self.next_engine = None;
        self.primed = None;
        self.stretching = false;
        let slots = self
            .fine
            .as_mut()
            .map_or(&mut [][..], |f| &mut f.engines[..]);
        match (self.engine, engine) {
            (KeylockEngine::Light, KeylockEngine::Fine) if !slots.is_empty() => {
                for (stretcher, slot) in self.stretchers.iter_mut().zip(slots) {
                    if let Some(fine) = slot.take() {
                        *slot = stretcher.use_fine(fine);
                    }
                }
                self.engine = KeylockEngine::Fine;
            }
            (KeylockEngine::Fine, KeylockEngine::Light) => {
                for (stretcher, slot) in self.stretchers.iter_mut().zip(slots) {
                    *slot = stretcher.use_light();
                }
                self.engine = KeylockEngine::Light;
            }
            _ => {
                for stretcher in &mut self.stretchers {
                    stretcher.reset();
                }
            }
        }
        if self.engine == KeylockEngine::Light
            && let Some(fine) = self.fine.take()
        {
            self.retire(fine);
        }
    }

    /// At the start of a `process` call of `frames` frames: the start
    /// steps it affords (a whole first layer takes them all).
    pub(crate) fn open_starts(&mut self, frames: usize) {
        self.start_budget = 1 + frames / START_STEP_FRAMES;
    }

    /// At the end of a `process` call: starts asked for between calls wait
    /// for the next one.
    pub(crate) fn close_starts(&mut self) {
        self.start_budget = 0;
    }

    /// Primes every layer so its next output frame is `target` (the
    /// playhead). On Fine with several layers, those this call cannot start
    /// wait (`play_layer`, `start_waiting`).
    pub(crate) fn prime_layers(&mut self, layers: Layers<'_>, target: f64) {
        if self.bridge.held() {
            self.bridge.stop();
        }
        let staggered = self.engine == KeylockEngine::Fine && layers.len() > 1;
        // Light primed while it runs would play on from the old place for
        // its output latency, and bring the new place in with a click: it
        // starts afresh, playing nothing for that latency, and the playhead
        // plays straight meanwhile (`bridge_keylock`).
        let light = self.engine == KeylockEngine::Light;
        if light {
            self.bridge.start(self.stretchers[0].output_latency());
        }
        for l in 0..layers.len() {
            if self.parked[l] {
                continue;
            }
            if light || !self.stretching {
                self.stretchers[l].reset();
            }
            self.prime_layer(layers, l, target);
            let waits = staggered && self.start_budget == 0;
            if staggered && !waits {
                // A whole start takes the call's steps.
                self.start_budget = 0;
            }
            self.waiting[l] = waits;
            self.behind[l] = (0, 0.0);
            self.entry_gain[l] = if waits { 0.0 } else { 1.0 };
        }
    }

    /// Fine, just primed after a jog let-go: every layer waits and starts a
    /// few steps per call, the first too, while the playhead plays straight
    /// (the bridge, held until the last layer has started). Starting the
    /// first layer at once would take several blocks' work in one block.
    /// `budget`: this call's start steps.
    pub(crate) fn start_bridged(&mut self, budget: usize) {
        let primed = self.primed == Some(self.prime_key());
        let Some(layers) = self.track.as_ref().map(|t| t.layers().len()) else {
            return;
        };
        if self.engine != KeylockEngine::Fine || !primed {
            return;
        }
        for l in 0..layers {
            if !self.waiting[l] {
                self.waiting[l] = true;
                self.behind[l] = (0, 0.0);
            }
        }
        self.bridge.hold();
        // Priming a layer costs about a start step: this call's steps go
        // to the priming first.
        self.start_budget = budget.saturating_sub(layers);
    }

    /// Releases a held bridge once no layer waits.
    pub(crate) fn release_bridge(&mut self, layers: usize) {
        let waits = (0..layers).any(|l| self.waiting[l] && !self.parked[l]);
        if self.bridge.held() && !waits {
            self.bridge.release();
        }
    }

    /// Primes the stems that a growing material adds at the playhead; they
    /// fade in.
    pub(crate) fn prime_added_stems(&mut self, layers: Layers<'_>) {
        for l in 1..layers.len() {
            self.prime_layer(layers, l, self.position);
            self.waiting[l] = self.engine == KeylockEngine::Fine;
            self.behind[l] = (0, 0.0);
            self.entry_gain[l] = 0.0;
        }
    }

    /// Fine: plays layer `l` into `out` (a segment advancing the playhead by
    /// `advance` input frames at `speed`). A waiting layer starts if this
    /// call affords it, and stays silent if not.
    pub(crate) fn play_layer(
        &mut self,
        layers: Layers<'_>,
        l: usize,
        out: &mut [[f32; 2]],
        speed: f64,
        advance: f64,
    ) {
        if self.parked[l] {
            out.fill([0.0; 2]);
            return;
        }
        if self.waiting[l] && !self.start_waiting(layers, l, out) {
            let (frames, input) = self.behind[l];
            self.behind[l] = (frames + out.len(), input + advance);
            out.fill([0.0; 2]);
            return;
        }
        self.pull_layer(layers, l, out, speed);
        self.fade_in_layer(l, out);
    }

    /// Starts a waiting layer as far as this call affords: the first of a
    /// deck's layers at once (it works through the output it missed and
    /// the first output ahead), the others a few steps per call
    /// (`start_step`). `scratch` takes the unheard output. Returns whether
    /// it plays now.
    pub(crate) fn start_waiting(
        &mut self,
        layers: Layers<'_>,
        l: usize,
        scratch: &mut [[f32; 2]],
    ) -> bool {
        if !self.waiting[l] {
            return true;
        }
        if self.parked[l] {
            return false;
        }
        if self.start_budget == 0 || scratch.is_empty() {
            return false;
        }
        // A layer brought back (`parking`) that has missed nothing starts
        // whole, like the first of a deck's layers: the stem is heard again
        // in the block that asks for it.
        let alone = self.resumed[l] && self.behind[l].0 == 0;
        let others_wait = (0..layers.len()).all(|i| self.waiting[i] || self.parked[i]);
        let first = alone || (!self.bridge.held() && others_wait);
        let started = if first {
            self.start_budget = 0;
            self.start_whole(layers, l, scratch);
            true
        } else {
            let mut done = false;
            while !done && self.start_budget > 0 {
                self.start_budget -= 1;
                done = self.start_step(layers, l, scratch);
            }
            done
        };
        if started {
            self.waiting[l] = false;
            self.resumed[l] = false;
            if self.gain == 0.0 || self.bridge.held() {
                // Silent anyway: the deck's own fade-in (or the bridge's
                // cross-fade) will do.
                self.entry_gain[l] = 1.0;
            }
        }
        started
    }

    /// The speed a waiting layer would have read at, on average.
    fn behind_speed(&self, l: usize) -> f64 {
        let (frames, input) = self.behind[l];
        if frames > 0 {
            input / (frames as f64 * self.rate_ratio())
        } else {
            self.tempo
        }
    }

    /// Starts layer `l` in one go: the output it missed, then the first
    /// output ahead.
    fn start_whole(&mut self, layers: Layers<'_>, l: usize, scratch: &mut [[f32; 2]]) {
        let speed = self.behind_speed(l);
        let (mut frames, _) = std::mem::take(&mut self.behind[l]);
        while frames > 0 {
            let n = frames.min(scratch.len());
            self.pull_layer(layers, l, &mut scratch[..n], speed);
            frames -= n;
        }
        self.warm_layer(layers, l, speed, Some(scratch.len()));
    }

    /// One step of a later layer's start: a step of its first output, or
    /// up to `CATCH_UP_STEP` frames of the output it missed. True once it
    /// has caught up.
    fn start_step(&mut self, layers: Layers<'_>, l: usize, scratch: &mut [[f32; 2]]) -> bool {
        let speed = self.behind_speed(l);
        if self.stretchers[l].warming() {
            self.warm_layer(layers, l, speed, None);
            return false;
        }
        let (frames, input) = self.behind[l];
        let n = frames.min(CATCH_UP_STEP);
        let mut left = n;
        while left > 0 {
            let k = left.min(scratch.len());
            self.pull_layer(layers, l, &mut scratch[..k], speed);
            left -= k;
        }
        let used = n as f64 * speed * self.rate_ratio();
        self.behind[l] = (frames - n, (input - used).max(0.0));
        frames == n
    }

    /// Works out layer `l`'s output ahead, read at `speed`: up to `frames`
    /// frames, or (`None`) one step.
    fn warm_layer(&mut self, layers: Layers<'_>, l: usize, speed: f64, frames: Option<usize>) {
        let step = self.rate_ratio();
        let looping = self.looping.unwrap_or_default();
        let (kernel, seam) = (&self.kernel, &mut self.read_seams[l]);
        let mut read = seam.enter(looping, self.position, self.reads[l]);
        let sample = |at| kernel.sample(|k| layers.frame(l, k), at, step);
        let feed = |input: &mut [[f32; 2]]| {
            read = seam.read(sample, looping, read, step, input);
        };
        match frames {
            Some(frames) => self.stretchers[l].warm(frames, speed, feed),
            None => self.stretchers[l].warm_step(speed, feed),
        }
        self.reads[l] = read;
    }

    /// Fine: layer `l`'s stretcher fills `out`, reading at `speed` from its
    /// read position.
    fn pull_layer(&mut self, layers: Layers<'_>, l: usize, out: &mut [[f32; 2]], speed: f64) {
        let step = self.rate_ratio();
        let looping = self.looping.unwrap_or_default();
        let (kernel, seam) = (&self.kernel, &mut self.read_seams[l]);
        let mut read = seam.enter(looping, self.position, self.reads[l]);
        let sample = |at| kernel.sample(|k| layers.frame(l, k), at, step);
        self.stretchers[l].pull(out.as_flattened_mut(), speed, |input| {
            read = seam.read(sample, looping, read, step, input);
        });
        self.reads[l] = read;
    }

    /// Fades in a layer started after the others.
    pub(crate) fn fade_in_layer(&mut self, l: usize, out: &mut [[f32; 2]]) {
        for frame in out {
            if self.entry_gain[l] >= 1.0 {
                return;
            }
            self.entry_gain[l] = (self.entry_gain[l] + self.gain_step).min(1.0);
            *frame = frame.map(|x| x * self.entry_gain[l]);
        }
    }

    /// Primes layer `l` so its next output frame is `target`.
    pub(crate) fn prime_layer(&mut self, layers: Layers<'_>, l: usize, target: f64) {
        let step = self.rate_ratio();
        let stretcher = &self.stretchers[l];
        let mut pos = target + stretcher.prime_lead(self.tempo) * step;
        let frames = stretcher.input_latency();
        let (buf, _) = self.prime_buf[l].as_chunks_mut::<2>();
        for frame in &mut buf[..frames] {
            *frame = self.kernel.sample(|k| layers.frame(l, k), pos, step);
            pos += step;
        }
        self.stretchers[l].prime(&self.prime_buf[l][..2 * frames], self.tempo);
        self.reads[l] = pos;
        self.read_seams[l].stop();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::tests::keylock;
    use crate::{Command, STEMS, Stems, Track};

    const RATE: u32 = 48_000;
    const BLOCK: usize = 512;

    fn stem_deck() -> Deck {
        let samples: Vec<f32> = (0..RATE as usize * 10)
            .flat_map(|i| {
                let v = (i as f32 * 440.0 * std::f32::consts::TAU / RATE as f32).sin() * 0.5;
                [v, v]
            })
            .collect();
        let stem = || Track::from_stereo(RATE, samples.clone());
        let mut deck = Deck::with_stems(RATE);
        deck.handle(Command::LoadStems(Arc::new(Stems([
            stem(),
            stem(),
            stem(),
            stem(),
        ]))));
        deck
    }

    /// One `process_layers` call of `BLOCK` frames: the stems' outputs.
    fn block(deck: &mut Deck) -> [Vec<f32>; STEMS] {
        let mut layers = [[0.0f32; 2 * BLOCK]; STEMS];
        let [a, b, c, d] = &mut layers;
        deck.process_layers(&mut [a, b, c, d]);
        layers.map(|l| l.to_vec())
    }

    fn engines(deck: &Deck) -> Vec<KeylockEngine> {
        deck.stretchers.iter().map(Stretcher::engine).collect()
    }

    use fades_stretch::Stretcher;

    #[test]
    fn a_deck_holds_fine_engines_only_while_fine_is_chosen() {
        let mut deck = Deck::with_stems(RATE);
        assert!(deck.fine.is_none());
        assert!(engines(&deck).iter().all(|&e| e == KeylockEngine::Light));
        deck.set_keylock_engine(keylock(&deck, KeylockEngine::Fine));
        assert_eq!(deck.state().keylock_engine, KeylockEngine::Fine);
        assert!(engines(&deck).iter().all(|&e| e == KeylockEngine::Fine));
        assert!(deck.take_retired_keylock().is_none());
        // More engines are not needed: they come straight back.
        deck.set_keylock_engine(keylock(&deck, KeylockEngine::Fine));
        assert!(deck.take_retired_keylock().is_some());
        deck.set_keylock_engine(Keylock::Light);
        let back = deck.take_retired_keylock().expect("the engines come back");
        assert!(back.fits(RATE, STEMS + 1), "every layer's engine");
        assert!(deck.fine.is_none());
        assert!(engines(&deck).iter().all(|&e| e == KeylockEngine::Light));
    }

    #[test]
    fn fine_engines_that_do_not_fit_come_straight_back() {
        let mut deck = Deck::with_stems(RATE);
        for fine in [
            FineKeylock::new(RATE, 1),
            FineKeylock::new(44_100, STEMS + 1),
        ] {
            deck.set_keylock_engine(Keylock::Fine(fine));
            assert!(deck.take_retired_keylock().is_some());
            assert_eq!(deck.state().keylock_engine, KeylockEngine::Light);
        }
    }

    #[test]
    fn engines_go_back_once_the_fade_out_is_over() {
        let mut deck = stem_deck();
        deck.set_keylock_engine(keylock(&deck, KeylockEngine::Fine));
        deck.handle(Command::SetKeylock(true));
        deck.handle(Command::Play);
        for _ in 0..10 {
            block(&mut deck);
        }
        deck.set_keylock_engine(Keylock::Light);
        assert!(deck.take_retired_keylock().is_none(), "still heard");
        assert_eq!(deck.state().keylock_engine, KeylockEngine::Light);
        block(&mut deck);
        assert!(deck.take_retired_keylock().is_some());
        // Asked back before the switch: nothing to switch, nothing to free.
        deck.set_keylock_engine(keylock(&deck, KeylockEngine::Fine));
        deck.set_keylock_engine(Keylock::Light);
        assert!(deck.take_retired_keylock().is_some());
        assert!(deck.fine.is_none());
    }

    fn correlation(a: &[f32], b: &[f32]) -> f64 {
        let dot = |x: &[f32], y: &[f32]| {
            x.iter()
                .zip(y)
                .map(|(&p, &q)| f64::from(p) * f64::from(q))
                .sum::<f64>()
        };
        dot(a, b) / (dot(a, a) * dot(b, b)).sqrt()
    }

    /// Blocks until every stem plays, and the block each one entered in.
    fn entries(deck: &mut Deck) -> [usize; STEMS] {
        let mut entered = [usize::MAX; STEMS];
        for b in 0..200 {
            let out = block(deck);
            let tail = 2 * BLOCK - 128..2 * BLOCK;
            for (l, layer) in out.iter().enumerate() {
                if entered[l] == usize::MAX && layer[tail.clone()].iter().any(|x| x.abs() > 0.05) {
                    entered[l] = b;
                }
            }
            if !entered.contains(&usize::MAX) {
                break;
            }
        }
        entered
    }

    #[test]
    fn a_fine_stem_jump_starts_the_first_stem_at_once_and_the_others_by_steps() {
        let mut deck = stem_deck();
        deck.set_keylock_engine(keylock(&deck, KeylockEngine::Fine));
        deck.handle(Command::SetKeylock(true));
        deck.handle(Command::SetTempo(1.03));
        deck.handle(Command::Play);
        for _ in 0..20 {
            block(&mut deck);
        }
        deck.handle(Command::Seek { seconds: 4.0 });
        let entered = entries(&mut deck);
        // The jump's block plays the first stem; the others follow, one
        // after the other, a few steps a block.
        assert_eq!(entered[0], 0, "{entered:?}");
        assert!(entered.windows(2).all(|w| w[0] < w[1]), "{entered:?}");
        assert!(entered[STEMS - 1] < 40, "{entered:?}");
        assert!(deck.waiting.iter().all(|w| !w));
        let mut stems: [Vec<f32>; STEMS] = Default::default();
        for _ in 0..20 {
            for (all, layer) in stems.iter_mut().zip(block(&mut deck)) {
                all.extend(layer);
            }
        }
        // Started late, each stem still plays what the first one plays.
        for (l, stem) in stems.iter().enumerate().skip(1) {
            let c = correlation(&stems[0], stem);
            assert!(c > 0.9999, "stem {l} against the first: correlation {c}");
        }
    }

    #[test]
    fn stopped_stems_get_ready_to_play_together() {
        let mut deck = stem_deck();
        deck.set_keylock_engine(keylock(&deck, KeylockEngine::Fine));
        deck.handle(Command::SetKeylock(true));
        deck.handle(Command::SetTempo(0.92));
        deck.handle(Command::Seek { seconds: 4.0 });
        for _ in 0..40 {
            block(&mut deck);
            if deck.waiting.iter().all(|w| !w) {
                break;
            }
        }
        assert!(deck.waiting.iter().all(|w| !w), "ready while stopped");
        deck.handle(Command::Play);
        let out = block(&mut deck);
        for (l, layer) in out.iter().enumerate() {
            let c = correlation(&out[0], layer);
            assert!(c > 0.9999, "stem {l} against the first: correlation {c}");
            assert!(layer[2 * BLOCK - 128..].iter().any(|x| x.abs() > 0.05));
        }
    }
}
