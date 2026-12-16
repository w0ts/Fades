//! Keylock starts prepared off the audio thread.
//!
//! Starting a layer's stretcher (priming it, and on Fine working out its
//! first output, about nine of Rubber Band's steps) costs as much as several
//! blocks of playing it. A deck a preparer serves does not do that work in
//! its render: it asks for a start ([`Request`]: the material, the place,
//! the tempo, the key, the engine, the loop, the layers) and takes a set of
//! stretchers already started there ([`Prepared`]) with a swap of pointers,
//! giving its own set back to be started again elsewhere. A [`Preparer`]
//! does the work with the deck's own functions (`start`), so a prepared
//! start is the start the deck would have made in place, bit for bit.
//!
//! A request starts every layer the deck plays (a start, a jump), or only
//! layers coming back beside layers that play on (a stem raised from
//! silence, a growing deck's mix or stems returning): those are started in
//! step with the others at the place the deck will have reached. A request
//! may also switch the keylock engine.
//!
//! The preparer owns the spare sets (one per engine: a set of five
//! stretchers, with Fine engines while some deck plays on Fine) and builds
//! what it needs (Fine engines) on its own thread. Nothing here runs on the
//! audio thread but the swap ([`crate::Deck::offer`]).

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use fades_stretch::{Fine, StaggerGroup, StaggerPoints, StaggerStart, Stretcher};

use crate::fine_keylock::FineKeylock;
use crate::resample::Kernel;
use crate::seam::Seam;
use crate::start::{self, Reading, WARM_FRAMES};
use crate::{DECLICK_S, KeylockEngine, Loop, MAX_LAYERS, MAX_TEMPO, Material, SUB_BLOCK};

/// Prepared starts the decks took, and starts they made in place on the
/// audio thread while a preparer served them (a set late, stale or not
/// there): since the process started, every engine together.
static TAKEN: AtomicU64 = AtomicU64::new(0);
static IN_PLACE: AtomicU64 = AtomicU64::new(0);

/// Prepared starts the decks took so far.
pub fn taken() -> u64 {
    TAKEN.load(Ordering::Relaxed)
}

/// Starts made in place on the audio thread by decks a preparer serves: the
/// fallbacks.
pub fn fallbacks() -> u64 {
    IN_PLACE.load(Ordering::Relaxed)
}

pub(crate) fn note_taken() {
    TAKEN.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_fallback() {
    IN_PLACE.fetch_add(1, Ordering::Relaxed);
}

/// How far a landing may be from the place a set was started at (seconds):
/// a tempo pulled a little meanwhile (sync's phase correction) moves it by
/// a few frames, which the set still serves.
const LAND_SECONDS: f64 = 0.0005;
/// The same for layers coming back beside layers that play on: they must
/// stay in step with those (a stretcher's own delay varies about as much).
const RETURN_SECONDS: f64 = 0.0001;
/// How much the tempo may have moved since (a share of it): Fine catches a
/// small change up as it plays, Light reads at the deck's tempo anyway.
pub(crate) const TEMPO_SHARE: f64 = 0.02;

/// What a set of stretchers was started for. A deck takes a set only for a
/// start it serves (`serves`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct StartKey {
    /// The material (`Material::id`) and the deck's loads (`generation`).
    pub material: usize,
    pub generation: u64,
    /// Where the first output frame is, in source frames.
    pub position: f64,
    pub tempo: f64,
    pub transpose: f32,
    pub engine: KeylockEngine,
    pub looping: Option<Loop>,
    /// The layers started (bit n: layer n).
    pub layers: u8,
    /// Only those layers come back, beside layers that play on.
    pub partial: bool,
}

impl StartKey {
    /// Whether a set started for `self` serves a start wanted as `wanted`,
    /// with material at `rate` frames a second: the same material, engine
    /// and loop, every layer wanted, the place and the tempo within reach.
    pub(crate) fn serves(&self, wanted: &StartKey, rate: f64) -> bool {
        let reach = if wanted.partial {
            // In step with layers that play: the key too.
            RETURN_SECONDS
        } else {
            LAND_SECONDS
        };
        self.material == wanted.material
            && self.generation == wanted.generation
            && self.engine == wanted.engine
            && self.looping == wanted.looping
            && self.partial == wanted.partial
            && (!wanted.partial || self.transpose.to_bits() == wanted.transpose.to_bits())
            && self.layers & wanted.layers == wanted.layers
            && (self.position - wanted.position).abs() <= reach * rate
            && (self.tempo - wanted.tempo).abs() <= TEMPO_SHARE * wanted.tempo.abs()
    }

    pub(crate) fn has(&self, layer: usize) -> bool {
        self.layers & (1 << layer) != 0
    }
}

/// A start a deck asks for: plain values and the material's handles (an
/// `Arc` clone, no allocation). Dropped by the preparer, off the audio
/// thread.
pub struct Request {
    pub(crate) id: u64,
    pub(crate) key: StartKey,
    pub(crate) material: Material,
    /// Source frames per output frame at tempo 1.
    pub(crate) step: f64,
    /// Light with a stagger group: the group, its clock at the start of
    /// the block the set will first play in, and the points held by the
    /// deck's layers that play beside the started ones.
    pub(crate) stagger: Option<(Arc<StaggerGroup>, u64, StaggerPoints)>,
    /// Light layers coming back beside layers that play: where they are
    /// primed (`start::light_return_place`).
    pub(crate) light_from: Option<f64>,
    /// The deck switches keylock engine with this start: the set takes its
    /// holder of Fine engines and brings it an empty one.
    pub(crate) switching: bool,
}

impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Request")
            .field("id", &self.id)
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}

impl Request {
    pub fn engine(&self) -> KeylockEngine {
        self.key.engine
    }

    /// The layers to start.
    pub fn layers(&self) -> usize {
        self.key.layers.count_ones() as usize
    }
}

/// A set of stretchers, started for a request or spare. It goes between
/// the preparer and the decks as a box; a deck swaps its stretchers with
/// the started ones and gives the box back with its old ones in it.
pub struct Prepared {
    pub(crate) id: u64,
    /// What it was started for; `None` while spare.
    pub(crate) key: Option<StartKey>,
    pub(crate) stretchers: [Stretcher; MAX_LAYERS],
    /// Where each started layer's input goes on, and its read seam.
    pub(crate) reads: [f64; MAX_LAYERS],
    pub(crate) seams: [Seam; MAX_LAYERS],
    /// Fine engines a deck gives back with the set (it switched engine),
    /// or an empty holder for a deck switching to Fine.
    pub(crate) fine: Option<FineKeylock>,
}

impl std::fmt::Debug for Prepared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Prepared")
            .field("id", &self.id)
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}

impl Prepared {
    fn new(sample_rate: u32) -> Self {
        let ramp = (DECLICK_S * f64::from(sample_rate)).max(1.0) as f32;
        Self {
            id: 0,
            key: None,
            stretchers: std::array::from_fn(|_| Stretcher::new(sample_rate)),
            reads: [0.0; MAX_LAYERS],
            seams: [Seam::new(1.0 / ramp); MAX_LAYERS],
            fine: None,
        }
    }

    /// Its stretchers give their stagger points back: nobody hears them.
    pub(crate) fn release_stagger(&mut self) {
        for s in &mut self.stretchers {
            s.release_stagger();
        }
    }

    /// Fine engines in the set's stretchers.
    fn fine_engines(&self) -> usize {
        self.stretchers
            .iter()
            .filter(|s| s.engine() == KeylockEngine::Fine)
            .count()
    }
}

/// Starts stretchers off the audio thread: the spare sets, the Fine engines
/// they need, and the work. Not for the audio thread (it allocates: Fine
/// engines are built here). One per engine; a thread of the engine's runs
/// it, or a test calls it in line.
pub struct Preparer {
    sample_rate: u32,
    kernel: Kernel,
    buf: Box<[f32]>,
    /// A chunk's input and its unheard output, for Light layers coming back.
    chunk_in: Box<[f32]>,
    chunk_out: Box<[f32]>,
    /// The spare set (one goes round), when it is here.
    spare: Option<Box<Prepared>>,
    /// Fine engines kept beside the sets, and how many spare engines to
    /// keep in all (in the sets' stretchers and here).
    fine: Vec<Fine>,
    keep_fine: usize,
}

impl std::fmt::Debug for Preparer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Preparer")
            .field("spare", &self.spare.is_some())
            .field("fine", &self.spare_fine())
            .finish_non_exhaustive()
    }
}

impl Preparer {
    /// A preparer with one spare set, for decks at `sample_rate`.
    pub fn new(sample_rate: u32) -> Self {
        let set = Box::new(Prepared::new(sample_rate));
        let latency = set.stretchers[0].max_input_latency() + 1;
        Self {
            sample_rate,
            kernel: Kernel::new(),
            buf: vec![0.0; 2 * latency].into_boxed_slice(),
            chunk_in: vec![0.0; 2 * (SUB_BLOCK * MAX_TEMPO.ceil() as usize + 2)].into_boxed_slice(),
            chunk_out: vec![0.0; 2 * SUB_BLOCK].into_boxed_slice(),
            spare: Some(set),
            fine: Vec::new(),
            // A set's worth, built at the first Fine start and kept: about
            // 45 MB, the price of preparing Fine stems.
            keep_fine: MAX_LAYERS,
        }
    }

    /// The spare sets it holds now.
    pub fn spare_sets(&self) -> usize {
        usize::from(self.spare.is_some())
    }

    /// Spare Fine engines: in the spare sets and beside them.
    pub fn spare_fine(&self) -> usize {
        self.fine.len() + self.spare.as_ref().map_or(0, |s| s.fine_engines())
    }

    /// Keeps `engines` spare Fine engines (one set's worth while some deck
    /// plays on Fine, none otherwise), building or freeing them now.
    pub fn keep_fine(&mut self, engines: usize) {
        self.keep_fine = engines;
        self.trim_fine();
        while self.spare_fine() < self.keep_fine {
            self.fine.push(Fine::new(self.sample_rate));
        }
    }

    /// Keeps a set's worth of Fine engines while `on` (some deck plays on
    /// Fine, so its starts need them, built ahead), none otherwise.
    pub fn keep_fine_set(&mut self, on: bool) {
        self.keep_fine(if on { MAX_LAYERS } else { 0 });
    }

    fn trim_fine(&mut self) {
        while self.spare_fine() > self.keep_fine {
            if self.fine.pop().is_some() {
                continue;
            }
            let fine = self.spare.as_mut().and_then(|set| {
                set.stretchers
                    .iter_mut()
                    .find(|s| s.engine() == KeylockEngine::Fine)
                    .and_then(Stretcher::use_light)
            });
            if fine.is_none() {
                break;
            }
        }
    }

    /// Starts a spare set for `request`; `None` when no set is spare (the
    /// deck then starts in place).
    pub fn prepare(&mut self, request: Request) -> Option<Box<Prepared>> {
        let mut set = self.spare.take()?;
        let Request {
            id,
            key,
            material,
            step,
            stagger,
            light_from,
            switching,
        } = request;
        let layers = material.layers();
        let looping = key.looping.unwrap_or_default();
        let started = (0..layers.len().min(MAX_LAYERS)).filter(|&l| key.has(l));
        for l in started.clone() {
            self.fit(
                &mut set.stretchers[l],
                &key,
                stagger.as_ref().map(|(g, _, _)| g),
            );
        }
        // Their stagger points picked afresh, together, apart from the
        // deck's layers that play on.
        let (beside, fed_at) = stagger
            .as_ref()
            .map_or((0, None), |&(_, clock, beside)| (beside, Some(clock)));
        let mask = started.clone().fold(0, |bits, l| bits | (1 << l));
        let ahead = match (key.engine, light_from) {
            // Layers coming back stretch their output latency unheard first.
            (KeylockEngine::Light, Some(_)) => set.stretchers[0].output_latency(),
            _ => 0,
        };
        let start = StaggerStart {
            fed_at,
            ahead,
            rate: key.tempo,
        };
        Stretcher::restagger_together(&mut set.stretchers, mask, beside, start);
        for l in started {
            let stretcher = &mut set.stretchers[l];
            stretcher.reset();
            let reading = Reading {
                layers,
                layer: l,
                kernel: &self.kernel,
                step,
            };
            let clock = stagger.as_ref().map(|&(_, clock, _)| clock);
            set.seams[l].stop();
            set.reads[l] = match (key.engine, light_from) {
                (KeylockEngine::Fine, _) => {
                    let read =
                        start::prime(stretcher, reading, key.position, key.tempo, &mut self.buf);
                    start::warm(
                        stretcher,
                        reading,
                        &mut set.seams[l],
                        (looping, key.position, read),
                        key.tempo,
                        Some(WARM_FRAMES),
                    )
                }
                (KeylockEngine::Light, Some(from)) => {
                    // As the deck brings a layer back in place (`parking`).
                    let read = start::prime(stretcher, reading, from, key.tempo, &mut self.buf);
                    stretcher.set_unclocked_lead(stretcher.output_latency());
                    if let Some(clock) = clock {
                        stretcher.settle_prime(clock);
                    }
                    let chunks = (&mut self.chunk_in[..], &mut self.chunk_out[..]);
                    start::warm_light(stretcher, reading, read, key.tempo, chunks)
                }
                (KeylockEngine::Light, None) => {
                    let read =
                        start::prime(stretcher, reading, key.position, key.tempo, &mut self.buf);
                    if let Some(clock) = clock {
                        stretcher.settle_prime(clock);
                    }
                    read
                }
            };
        }
        if switching && key.engine == KeylockEngine::Fine && set.fine.is_none() {
            // The deck's holder of Fine engines comes back in its place.
            set.fine = Some(FineKeylock::empty(self.sample_rate, MAX_LAYERS));
        }
        set.id = id;
        set.key = Some(key);
        Some(set)
    }

    /// Gives the stretcher the engine, the key and the stagger group of
    /// `key`.
    fn fit(&mut self, s: &mut Stretcher, key: &StartKey, group: Option<&Arc<StaggerGroup>>) {
        match (key.engine, s.engine()) {
            (KeylockEngine::Fine, KeylockEngine::Light) => {
                let fine = self
                    .fine
                    .pop()
                    .unwrap_or_else(|| Fine::new(self.sample_rate));
                s.use_fine(fine);
            }
            (KeylockEngine::Light, KeylockEngine::Fine) => self.fine.extend(s.use_light()),
            _ => {}
        }
        if s.transpose().to_bits() != key.transpose.to_bits() {
            s.set_transpose(key.transpose);
        }
        let same = match (s.stagger_group(), group) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            s.set_stagger(group.cloned());
        }
    }

    /// Takes a set back (with a deck's old stretchers in it, or unused): it
    /// is spare again. Fine engines a deck gave back with it join the spare
    /// ones; those beyond what is kept are freed, here.
    pub fn give_back(&mut self, mut set: Box<Prepared>) {
        set.release_stagger();
        if let Some(holder) = set.fine.take() {
            self.fine
                .extend(holder.engines.into_vec().into_iter().flatten());
        }
        set.key = None;
        self.spare = Some(set);
        self.trim_fine();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(position: f64, tempo: f64) -> StartKey {
        StartKey {
            material: 1,
            generation: 2,
            position,
            tempo,
            transpose: 0.0,
            engine: KeylockEngine::Fine,
            looping: None,
            layers: 0b1111,
            partial: false,
        }
    }

    #[test]
    fn a_set_serves_starts_close_to_what_it_was_made_for() {
        let made = key(48_000.0, 1.04);
        let rate = 48_000.0;
        assert!(made.serves(&key(48_000.0, 1.04), rate));
        assert!(
            made.serves(&key(48_010.0, 1.045), rate),
            "sync pulled a little"
        );
        assert!(!made.serves(&key(48_100.0, 1.04), rate), "elsewhere");
        assert!(!made.serves(&key(48_000.0, 1.2), rate), "another tempo");
        let fewer = StartKey {
            layers: 0b0101,
            ..made
        };
        assert!(made.serves(&fewer, rate), "fewer layers wanted");
        assert!(!fewer.serves(&made, rate), "a layer missing");
        for other in [
            StartKey {
                generation: 3,
                ..made
            },
            StartKey {
                engine: KeylockEngine::Light,
                ..made
            },
            StartKey {
                looping: Some(Loop::default()),
                ..made
            },
        ] {
            assert!(!made.serves(&other, rate), "{other:?}");
        }
    }

    #[test]
    fn spare_fine_engines_follow_what_is_kept() {
        let mut preparer = Preparer::new(8_000);
        assert_eq!(
            (preparer.spare_sets(), preparer.spare_fine()),
            (1, 0),
            "built when needed"
        );
        preparer.keep_fine(MAX_LAYERS);
        assert_eq!(preparer.spare_fine(), MAX_LAYERS);
        preparer.keep_fine(0);
        assert_eq!(preparer.spare_fine(), 0, "freed when no deck plays on Fine");
        let set = preparer.prepare(Request {
            id: 7,
            key: StartKey {
                layers: 1,
                ..key(0.0, 1.0)
            },
            material: Material::Track(Arc::new(crate::Track::from_stereo(
                8_000,
                vec![0.1; 2 * 8_000],
            ))),
            step: 1.0,
            stagger: None,
            light_from: None,
            switching: false,
        });
        let set = set.expect("a spare set");
        assert_eq!(set.id, 7);
        assert_eq!(set.stretchers[0].engine(), KeylockEngine::Fine);
        assert!(preparer.prepare_none(), "the one set is out");
        preparer.give_back(set);
        assert_eq!(preparer.spare_sets(), 1);
        assert_eq!(
            preparer.spare_fine(),
            0,
            "the engine built for it is not kept"
        );
    }

    impl Preparer {
        fn prepare_none(&mut self) -> bool {
            self.spare.is_none()
        }
    }
}
