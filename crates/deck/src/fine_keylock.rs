//! The deck's Fine keylock engines and when they are primed.
//!
//! A Fine engine takes a few megabytes, so a deck on Light holds none: they
//! are built off the audio thread, handed to the deck (`set_keylock_engine`)
//! and, once Light replaces them, handed back (`take_retired_keylock`) to be
//! freed off the audio thread too.
//!
//! Priming a Fine engine costs little, but its first output after priming
//! takes about nine steps of Rubber Band's work (about 1.6 ms, some ten
//! blocks of playing). A deck a preparer serves never does that work in its
//! render: its starts come prepared (`prepare`, `handover`). In place (no
//! preparer, or a fallback) every layer is primed at the same moment and
//! starts whole in its next pull, so stems stay in step: a stretch keeps the
//! input's timing, not the phase of its steady tones, so layers started at
//! different moments would no longer add up.

use fades_stretch::Fine;

use crate::{Deck, KeylockEngine, Layers, Pending, start};

/// Fine keylock engines for every layer of a deck.
pub struct FineKeylock {
    sample_rate: u32,
    pub(crate) engines: Box<[Option<Fine>]>,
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

    /// A holder with room for `layers` engines and none in it, for a deck
    /// whose stretchers run Fine engines handed over by a preparer.
    pub(crate) fn empty(sample_rate: u32, layers: usize) -> Self {
        Self {
            sample_rate,
            engines: (0..layers).map(|_| None).collect(),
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
    /// fades out, switches at the silent moment and fades back in; with a
    /// preparer it plays on the old engine until a set started on the new
    /// one lands, and cross-fades (`switch_prepared`). Fine engines the deck
    /// does not take (it has some already, or they do not fit) and those
    /// Light replaces come back through `take_retired_keylock` (with a
    /// preparer, those it replaces go to the preparer).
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
            self.cancel_restart();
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
            // Nobody hears it: the engines swap now, and its next start is
            // prepared on the new one.
            self.forget_plan();
            self.switch_engine(engine);
            return;
        }
        if self.handover.on {
            self.switch_prepared(engine);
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

    /// With a preparer, a deck heard while stretching: it starts again on
    /// the new engine where it plays, on a set prepared for it (a restart,
    /// `handover`: it plays on the old engine meanwhile, then cross-fades).
    /// Nothing is reset or primed here.
    fn switch_prepared(&mut self, engine: KeylockEngine) {
        self.next_engine = Some(engine);
        self.primed = None;
        // A start on its way was asked on the old engine.
        self.forget_plan();
        self.restart_prepared();
    }

    /// The deck played a sample that is not a number, which the stretchers
    /// and the fade tail still hold: they start afresh where the deck plays.
    /// With a preparer the deck plays straight until its prepared start
    /// lands; without one it starts in place in its next block. The
    /// playhead, the loop and a jump on its way are not touched.
    #[cold]
    pub fn restart_sound(&mut self) {
        self.primed = None;
        self.stretching = false;
        self.tail_left = 0;
        self.bridge.stop();
        self.restart_prepared();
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

    /// Primes every layer not parked so its next output frame is `target`
    /// (the playhead). On Fine each starts whole in its next pull.
    pub(crate) fn prime_layers(&mut self, layers: Layers<'_>, target: f64) {
        // Light primed while it runs would play on from the old place for
        // its output latency, and bring the new place in with a click: it
        // starts afresh, playing nothing for that latency, and the playhead
        // plays straight meanwhile (`bridge_keylock`).
        let light = self.engine == KeylockEngine::Light;
        if light {
            self.bridge.start(self.stretchers[0].output_latency());
            // Every layer playing picks its stagger point afresh, together.
            self.restagger_playing(layers.len());
        }
        for l in 0..layers.len() {
            if self.parked[l] {
                continue;
            }
            if light || !self.stretching {
                self.stretchers[l].reset();
            }
            self.prime_layer(layers, l, target);
            self.entry_gain[l] = 1.0;
        }
    }

    /// Fine: plays layer `l` into `out` at `speed`.
    pub(crate) fn play_layer(
        &mut self,
        layers: Layers<'_>,
        l: usize,
        out: &mut [[f32; 2]],
        speed: f64,
    ) {
        if self.parked[l] {
            out.fill([0.0; 2]);
            return;
        }
        self.pull_layer(layers, l, out, speed);
        self.fade_in_layer(l, out);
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

    /// Fades in a layer that came back beside the others.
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
        if self.stretchers[l].transpose().to_bits() != self.transpose.to_bits() {
            // A stretcher handed over from a prepared start keeps the key it
            // was prepared with; the deck's own were all set together.
            self.stretchers[l].set_transpose(self.transpose);
        }
        let reading = start::Reading {
            layers,
            layer: l,
            kernel: &self.kernel,
            step: self.rate_ratio(),
        };
        self.reads[l] = start::prime(
            &mut self.stretchers[l],
            reading,
            target,
            self.tempo,
            &mut self.prime_buf[l],
        );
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
    fn a_fine_stem_jump_in_place_starts_every_stem_at_once_in_step() {
        let mut deck = stem_deck();
        deck.set_keylock_engine(keylock(&deck, KeylockEngine::Fine));
        deck.handle(Command::SetKeylock(true));
        deck.handle(Command::SetTempo(1.03));
        deck.handle(Command::Play);
        for _ in 0..20 {
            block(&mut deck);
        }
        deck.handle(Command::Seek { seconds: 4.0 });
        assert_eq!(
            entries(&mut deck),
            [0; STEMS],
            "every stem in the jump's block"
        );
        let mut stems: [Vec<f32>; STEMS] = Default::default();
        for _ in 0..20 {
            for (all, layer) in stems.iter_mut().zip(block(&mut deck)) {
                all.extend(layer);
            }
        }
        for (l, stem) in stems.iter().enumerate().skip(1) {
            let c = correlation(&stems[0], stem);
            assert!(c > 0.9999, "stem {l} against the first: correlation {c}");
        }
    }

    #[test]
    fn stopped_stems_play_together() {
        let mut deck = stem_deck();
        deck.set_keylock_engine(keylock(&deck, KeylockEngine::Fine));
        deck.handle(Command::SetKeylock(true));
        deck.handle(Command::SetTempo(0.92));
        deck.handle(Command::Seek { seconds: 4.0 });
        block(&mut deck);
        deck.handle(Command::Play);
        let out = block(&mut deck);
        for (l, layer) in out.iter().enumerate() {
            let c = correlation(&out[0], layer);
            assert!(c > 0.9999, "stem {l} against the first: correlation {c}");
            assert!(layer[2 * BLOCK - 128..].iter().any(|x| x.abs() > 0.05));
        }
    }
}
