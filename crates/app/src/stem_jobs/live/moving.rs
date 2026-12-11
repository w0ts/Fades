//! Live stems held in memory that move to flash when memory runs short
//! while they play: the app asks (`LiveShared::ask_move`, the deck chosen
//! by `pick_move`), the worker writes what is separated to a new raw file
//! between two windows (`move_asked`: it alone publishes, so no block is
//! missed) and fills that file too from then on, and the app switches the
//! deck to it once the file's pool holds where the deck plays
//! (`App::switch_moved_stems`); the stems in memory then go.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use fades_engine::GrowingStems;
use fades_engine::streamed::Want;

use fades_engine::streamed::{self, Form, Layout, RawFile, SLOTS};
use fades_engine::{Streamed, Track};

use super::LiveShared;

/// Where a deck's stems stand on their way to flash.
#[derive(Debug, Default)]
pub(super) enum Move {
    #[default]
    None,
    /// The app asked; the worker writes them to this file. `left`: the
    /// memory left when it asked (for the log).
    Asked { path: PathBuf, left: Option<u64> },
    /// Written: the deck switches to `to` once its place is read in.
    Written {
        to: Arc<GrowingStems>,
        bytes: u64,
        left: Option<u64>,
    },
    /// The stems could not go to flash (no room, a write failed): why.
    Failed(String),
}

impl Move {
    /// The stems on flash the separation fills too, once written.
    pub(super) fn target(&self) -> Option<&Arc<GrowingStems>> {
        match self {
            Self::Written { to, .. } => Some(to),
            _ => None,
        }
    }
}

impl super::Sink {
    /// The stores the separation fills for this deck: its stems, and the
    /// raw file they are moving to (it gets every new block too until the
    /// deck plays from it).
    pub(super) fn stores(&self) -> impl Iterator<Item = Arc<GrowingStems>> + '_ {
        std::iter::once(Arc::clone(&self.growing)).chain(self.moving.target().cloned())
    }
}

/// Empty stems of `mix` in a new raw file at `path`, its pool kept filled
/// by the reader.
pub(super) fn on_flash(mix: &Arc<Track>, path: PathBuf) -> std::io::Result<GrowingStems> {
    let layout = Layout {
        rate: mix.sample_rate(),
        frames: mix.frames(),
        layers: fades_engine::STEMS,
        form: Form::Stems16,
    };
    let raw = RawFile::create(path, layout)?;
    let pool = Arc::new(Streamed::new(Arc::new(raw), 0..fades_engine::STEMS, SLOTS));
    streamed::watch(&pool);
    GrowingStems::streamed(Arc::clone(mix), pool)
        .ok_or_else(|| std::io::Error::other("the raw file does not fit the mix"))
}

/// Stems written to flash, for the deck to switch to.
#[derive(Debug, Clone)]
pub struct Written {
    /// The stems in memory the deck plays now.
    pub from: Arc<GrowingStems>,
    /// The same stems on flash.
    pub to: Arc<GrowingStems>,
    /// What was written when the move was made.
    pub bytes: u64,
    /// The memory left when the move was asked for.
    pub left: Option<u64>,
}

/// A deck whose live stems are in memory, as the move rule sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MoveCandidate {
    pub deck: usize,
    pub playing: bool,
    /// Bytes its stems hold in memory.
    pub bytes: u64,
}

/// The deck whose live stems move to flash first: one that does not play
/// (nothing can be heard there), else the one holding the most memory (it
/// frees the most); the lower deck on a tie. `None` without a deck.
pub fn pick_move(candidates: &[MoveCandidate]) -> Option<usize> {
    candidates
        .iter()
        .min_by_key(|c| (c.playing, std::cmp::Reverse(c.bytes), c.deck))
        .map(|c| c.deck)
}

/// Seconds around the playhead (behind, and ahead at speed 1) the stems on
/// flash must hold wherever the stems in memory do before the deck
/// switches: the stretch the reader reads first (`streamed::wanted`), far
/// more than what the deck looks at before it plays its stems.
const SWITCH_BEHIND_S: f64 = 0.25;
const SWITCH_AHEAD_S: f64 = 1.0;

/// Whether a deck at `position_s` playing at `speed` can switch from the
/// stems `from` to `to` without a difference: around it, every stretch
/// `from` holds, `to` holds in its pool too.
pub fn switch_ready(from: &GrowingStems, to: &GrowingStems, position_s: f64, speed: f64) -> bool {
    let rate = f64::from(from.mix().sample_rate());
    let at = position_s * rate;
    let start = (at - SWITCH_BEHIND_S * rate).max(0.0);
    let end = at + SWITCH_AHEAD_S * rate * speed.abs().max(1.0);
    let step = fades_engine::streamed::BLOCK as f64;
    let mut f = (start / step).floor() * step;
    while f < end {
        let span = (f, f + step - 1.0);
        if from.ready_between(span.0, span.1) && !to.ready_between(span.0, span.1) {
            return false;
        }
        f += step;
    }
    true
}

/// Tells the reader of the stems on flash `to` where the deck is, so
/// `switch_ready` comes.
pub fn hint_switch(to: &GrowingStems, position_s: f64, speed: f64) {
    if let Some(pool) = to.streams() {
        pool.hint(&Want {
            position: position_s * f64::from(to.mix().sample_rate()),
            tempo: if speed > 0.0 { speed } else { 1.0 },
            ..Want::default()
        });
    }
}

impl LiveShared {
    /// Asks the worker to move the live stems of `deck` to a raw file at
    /// `path` (`left`: the memory left now). False when the deck has none
    /// in memory or they are moving or could not move already.
    pub fn ask_move(&mut self, deck: usize, path: PathBuf, left: Option<u64>) -> bool {
        let Some(sink) = self.sink_mut(deck) else {
            return false;
        };
        if sink.growing.streams().is_some() || !matches!(sink.moving, Move::None) {
            return false;
        }
        sink.moving = Move::Asked { path, left };
        self.wake();
        true
    }

    /// Whether some deck's stems are on their way to flash.
    pub fn moving(&self) -> bool {
        self.jobs
            .iter()
            .flat_map(|j| &j.sinks)
            .any(|s| matches!(s.moving, Move::Asked { .. } | Move::Written { .. }))
    }

    /// The stems of `deck` written to flash, waiting for the deck to switch.
    pub fn written(&self, deck: usize) -> Option<Written> {
        let sink = self.sink(deck)?;
        match &sink.moving {
            Move::Written { to, bytes, left } => Some(Written {
                from: Arc::clone(&sink.growing),
                to: Arc::clone(to),
                bytes: *bytes,
                left: *left,
            }),
            _ => None,
        }
    }

    /// Why the stems of `deck` could not move to flash, when they could not.
    pub fn move_failed(&self, deck: usize) -> Option<String> {
        match &self.sink(deck)?.moving {
            Move::Failed(why) => Some(why.clone()),
            _ => None,
        }
    }

    /// The deck plays the stems on flash now: they are its stems from here
    /// on, and the ones in memory go.
    pub fn settle_move(&mut self, deck: usize) {
        let Some(sink) = self.sink_mut(deck) else {
            return;
        };
        if let Move::Written { to, .. } = std::mem::take(&mut sink.moving) {
            sink.growing = to;
        }
    }

    fn sink(&self, deck: usize) -> Option<&super::Sink> {
        self.jobs
            .iter()
            .flat_map(|j| &j.sinks)
            .find(|s| s.deck == deck)
    }

    fn sink_mut(&mut self, deck: usize) -> Option<&mut super::Sink> {
        self.jobs
            .iter_mut()
            .flat_map(|j| &mut j.sinks)
            .find(|s| s.deck == deck)
    }
}

/// A move asked for, as the worker takes it.
struct Asked {
    deck: usize,
    from: Arc<GrowingStems>,
    path: PathBuf,
    left: Option<u64>,
    /// Where the deck plays (seconds) and how fast, for the file's pool.
    position_s: f64,
    speed: f64,
}

/// The worker's side, between two windows: writes the stems of every deck
/// asked to move to their raw file, and hands the file to the deck's sink
/// (or says why it could not).
pub(crate) fn move_asked(shared: &Mutex<LiveShared>) {
    let asked: Vec<Asked> = {
        let Ok(shared) = shared.lock() else {
            return;
        };
        shared
            .jobs
            .iter()
            .flat_map(|j| &j.sinks)
            .filter_map(|s| match &s.moving {
                Move::Asked { path, left } => Some(Asked {
                    deck: s.deck,
                    from: Arc::clone(&s.growing),
                    path: path.clone(),
                    left: *left,
                    position_s: s.playhead_s,
                    speed: s.speed,
                }),
                _ => None,
            })
            .collect()
    };
    for a in asked {
        let done = write(&a);
        if let Err(why) = &done {
            log::warn!(
                "streaming: the live stems of deck {} cannot move to flash: {why}",
                a.deck
            );
        }
        let Ok(mut shared) = shared.lock() else {
            return;
        };
        let Some(sink) = shared.sink_mut(a.deck) else {
            continue;
        };
        // The deck kept these stems while they were written.
        if !Arc::ptr_eq(&sink.growing, &a.from) || !matches!(sink.moving, Move::Asked { .. }) {
            continue;
        }
        sink.moving = match done {
            Ok((to, bytes)) => Move::Written {
                to,
                bytes,
                left: a.left,
            },
            Err(why) => Move::Failed(why),
        };
    }
}

/// The stems of `a` in a new raw file, every block separated so far
/// written, its pool asked for where the deck plays; and the bytes written.
fn write(a: &Asked) -> Result<(Arc<GrowingStems>, u64), String> {
    let to = Arc::new(on_flash(a.from.mix_arc(), a.path.clone()).map_err(|e| e.to_string())?);
    let mut bytes = 0;
    for b in 0..a.from.blocks() {
        let Some(block) = a.from.block(b) else {
            continue;
        };
        bytes += block.bytes() as u64;
        if !to.publish(b, block) {
            return Err(format!("stems block {b} could not be written"));
        }
    }
    hint_switch(&to, a.position_s, a.speed);
    Ok((to, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stem_jobs::LiveRequest;
    use fades_engine::{StemBlock, Track};

    fn request(deck: usize, track: i64, mix: &Arc<Track>) -> LiveRequest {
        LiveRequest {
            deck,
            track,
            file: PathBuf::from("song.mp3"),
            mix: Arc::clone(mix),
            targets: Vec::new(),
            trim: None,
            stream: None,
        }
    }

    fn stand_in(growing: &GrowingStems, b: usize) -> Arc<StemBlock> {
        let frames = growing.block_frames(b);
        Arc::new(StemBlock::new(std::array::from_fn(|s| {
            frames
                .clone()
                .flat_map(|i| {
                    let v = ((i % 991) as f32 / 991.0 - 0.5) * (s + 1) as f32 * 0.2;
                    [v, -v]
                })
                .collect()
        })))
    }

    fn candidate(deck: usize, playing: bool, mib: u64) -> MoveCandidate {
        MoveCandidate {
            deck,
            playing,
            bytes: mib << 20,
        }
    }

    #[test]
    fn a_quiet_deck_moves_first_then_the_one_holding_the_most() {
        assert_eq!(pick_move(&[]), None);
        let playing_big = candidate(0, true, 300);
        let quiet_small = candidate(1, false, 20);
        let playing_small = candidate(2, true, 100);
        assert_eq!(
            pick_move(&[playing_big, quiet_small, playing_small]),
            Some(1),
            "nothing is heard on a deck that does not play"
        );
        assert_eq!(pick_move(&[playing_small, playing_big]), Some(0));
        assert_eq!(
            pick_move(&[candidate(3, true, 50), candidate(1, true, 50)]),
            Some(1),
            "the lower deck on a tie"
        );
    }

    #[test]
    fn moved_stems_hold_every_block_and_the_next_ones_go_to_both() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("moved.raw");
        let mix = Arc::new(Track::from_stereo(44_100, vec![0.0; 2 * 150_000]));
        let shared = Mutex::new(LiveShared::default());
        let in_ram = shared.lock().unwrap().start(request(0, 7, &mix));
        in_ram.publish(0, stand_in(&in_ram, 0));
        in_ram.publish(2, stand_in(&in_ram, 2));
        {
            let mut s = shared.lock().unwrap();
            assert!(s.ask_move(0, path.clone(), Some(400 << 20)));
            assert!(!s.ask_move(0, path.clone(), None), "asked once");
            assert!(s.moving() && s.written(0).is_none());
        }
        move_asked(&shared);
        let written = shared.lock().unwrap().written(0).expect("written");
        assert!(Arc::ptr_eq(&written.from, &in_ram));
        assert!(written.to.streams().is_some() && path.exists());
        assert_eq!(written.left, Some(400 << 20));
        assert_eq!(
            written.bytes,
            (in_ram.block(0).unwrap().bytes() + in_ram.block(2).unwrap().bytes()) as u64
        );
        for b in [0, 2] {
            let (a, z) = (in_ram.block(b).unwrap(), written.to.block(b).unwrap());
            assert_eq!(a.gains(), z.gains(), "block {b}");
            for s in 0..fades_engine::STEMS {
                assert_eq!(a.samples(s), z.samples(s), "block {b}, stem {s}");
            }
        }
        assert!(!written.to.is_ready(1));
        // The separation fills both stores until the deck switches.
        let sinks = super::super::current_sinks(&shared, 1).unwrap();
        assert_eq!(sinks.len(), 2);
        for sink in &sinks {
            sink.publish(1, stand_in(&in_ram, 1));
        }
        assert!(in_ram.is_ready(1) && written.to.is_ready(1));
        drop(sinks);
        shared.lock().unwrap().settle_move(0);
        {
            let s = shared.lock().unwrap();
            assert!(!s.moving());
            let now = s.growing(0).unwrap();
            assert!(
                Arc::ptr_eq(&now, &written.to),
                "the deck's stems are on flash"
            );
        }
        let sinks = super::super::current_sinks(&shared, 1).unwrap();
        assert_eq!(sinks.len(), 1, "only the stems on flash are filled now");
        drop((sinks, written));
        assert_eq!(Arc::strong_count(&in_ram), 1, "the stems in memory can go");
    }

    #[test]
    fn a_deck_switches_once_flash_holds_what_memory_holds_around_it() {
        let dir = tempfile::tempdir().unwrap();
        let mix = Arc::new(Track::from_stereo(44_100, vec![0.0; 2 * 44_100 * 20]));
        let in_ram = GrowingStems::new(Arc::clone(&mix));
        let to = on_flash(&mix, dir.path().join("switch.raw")).unwrap();
        let pool = Arc::clone(to.streams().unwrap());
        let at_s = 10.0;
        assert!(
            switch_ready(&in_ram, &to, at_s, 1.0),
            "nothing separated around the deck: nothing to miss"
        );
        for b in 6..9 {
            in_ram.publish(b, stand_in(&in_ram, b));
        }
        assert!(!switch_ready(&in_ram, &to, at_s, 1.0), "not written yet");
        for b in 6..9 {
            to.publish(b, in_ram.block(b).unwrap());
        }
        assert!(
            !switch_ready(&in_ram, &to, at_s, 1.0),
            "written, not read in"
        );
        hint_switch(&to, at_s, 1.0);
        while pool.step() > 0 {}
        assert!(switch_ready(&in_ram, &to, at_s, 1.0));
        assert!(
            switch_ready(&in_ram, &to, 2.0, 1.0),
            "far from what is separated, there is nothing to miss"
        );
    }

    #[test]
    fn a_move_that_cannot_write_says_why_and_is_not_asked_again() {
        let mix = Arc::new(Track::from_stereo(44_100, vec![0.0; 2 * 150_000]));
        let shared = Mutex::new(LiveShared::default());
        let in_ram = shared.lock().unwrap().start(request(1, 7, &mix));
        in_ram.publish(0, stand_in(&in_ram, 0));
        let nowhere = PathBuf::from("/nonexistent-folder-for-fades/moved.raw");
        assert!(shared.lock().unwrap().ask_move(1, nowhere, None));
        move_asked(&shared);
        let mut s = shared.lock().unwrap();
        assert!(s.move_failed(1).is_some() && !s.moving());
        assert!(s.written(1).is_none());
        assert!(
            !s.ask_move(1, PathBuf::from("again.raw"), None),
            "a deck whose stems could not move is not asked again"
        );
        assert!(
            Arc::ptr_eq(&s.growing(1).unwrap(), &in_ram),
            "it keeps them"
        );
    }

    #[test]
    fn a_deck_that_lets_go_meanwhile_drops_its_move() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("moved.raw");
        let mix = Arc::new(Track::from_stereo(44_100, vec![0.0; 2 * 150_000]));
        let shared = Mutex::new(LiveShared::default());
        shared.lock().unwrap().start(request(2, 7, &mix));
        assert!(shared.lock().unwrap().ask_move(2, path, None));
        shared.lock().unwrap().stop(2);
        move_asked(&shared);
        assert!(!shared.lock().unwrap().moving());
    }
}
