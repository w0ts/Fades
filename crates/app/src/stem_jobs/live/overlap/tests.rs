use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use fades_engine::{GrowingStems, StemBlock, Track};
use fades_separate::{Device, Failure, Progressive, Quality, Raw, Spectral, Window};

use super::super::{LiveRequest, LiveShared, remove};
use super::{LiveWorker, Model, Turn};

/// A stand-in for Core ML: every stem is the input scaled, in the wave and
/// in the spectrum.
struct Fake {
    spectral: Spectral,
    windows: usize,
}

impl Fake {
    fn new() -> Self {
        Self {
            spectral: Spectral::for_quality(2, Quality::Short),
            windows: 0,
        }
    }
}

fn fill(window: &Window, raw: &mut Raw) {
    raw.wave_stems.clear();
    raw.spec_stems.clear();
    for t in 0..4 {
        let gain = 0.2 * (t + 1) as f32;
        raw.wave_stems
            .extend(window.planar().iter().map(|v| v * gain));
        raw.spec_stems
            .extend(window.spec().iter().map(|v| v * gain * 0.5));
    }
}

impl Model for Fake {
    fn quality(&self) -> Quality {
        Quality::Short
    }

    fn device(&self) -> Device {
        Device::Gpu("test")
    }

    fn spectral(&self) -> &Spectral {
        &self.spectral
    }

    fn predict(&mut self, window: &Window, raw: &mut Raw) -> Result<(), Failure> {
        self.windows += 1;
        fill(window, raw);
        Ok(())
    }

    fn give_up(&mut self, why: &str) {
        panic!("the stand-in gave up: {why}");
    }
}

fn music(rate: u32, seconds: usize) -> Arc<Track> {
    let frames = rate as usize * seconds;
    let samples = (0..frames)
        .flat_map(|i| {
            let t = i as f32 / rate as f32;
            [
                0.4 * (std::f32::consts::TAU * 110.0 * t).sin() + 0.1 * (t * 3_000.0).sin(),
                0.3 * (std::f32::consts::TAU * 330.0 * t).cos(),
            ]
        })
        .collect();
    Arc::new(Track::from_stereo(rate, samples))
}

fn request(deck: usize, mix: &Arc<Track>) -> LiveRequest {
    LiveRequest {
        deck,
        track: deck as i64,
        file: PathBuf::from("song.mp3"),
        mix: Arc::clone(mix),
        targets: Vec::new(),
        trim: None,
        stream: None,
    }
}

/// The blocks of a deck, as bits.
type Bits = Vec<(Vec<Vec<i16>>, Vec<u32>)>;

fn bits_of_block(block: &StemBlock) -> (Vec<Vec<i16>>, Vec<u32>) {
    (
        (0..4).map(|t| block.samples(t).to_vec()).collect(),
        block.gains().iter().map(|g| g.to_bits()).collect(),
    )
}

fn bits(growing: &GrowingStems) -> Bits {
    (0..growing.blocks())
        .map(|b| bits_of_block(&growing.block(b).expect("every block is in")))
        .collect()
}

/// What the turns came to.
#[derive(Default)]
struct Run {
    decks: Vec<Bits>,
    windows: usize,
}

/// Runs the decks' jobs to the end, turn by turn, with the playhead of deck
/// 1 jumping after a few turns; the stems each deck got.
fn run(overlap: bool, mixes: &[Arc<Track>]) -> Run {
    let shared = Mutex::new(LiveShared::default());
    let sinks: Vec<Arc<GrowingStems>> = mixes
        .iter()
        .enumerate()
        .map(|(deck, mix)| shared.lock().unwrap().start(request(deck, mix)))
        .collect();
    let mut worker = LiveWorker::default();
    let mut model = Fake::new();
    for n in 0..500 {
        if n == 3 {
            shared.lock().unwrap().set_playhead(1, 7.0, 1.0);
        }
        worker.reopen_ahead(true);
        let turn = match worker.choose(&shared, Quality::Short) {
            Some(chosen) => worker.turn(&shared, &mut model, chosen, overlap),
            None => worker.settle(&shared, &mut model),
        };
        match turn {
            Turn::Complete(id) => {
                worker.running.remove(&id);
                remove(&shared, id);
            }
            Turn::Failed(_, e) => panic!("{e}"),
            Turn::Idle => break,
            Turn::Worked | Turn::Paused => {}
        }
    }
    assert!(!shared.lock().unwrap().has_work(), "every job ended");
    assert!(worker.pipe.pending.is_none() && worker.pipe.ahead.is_none());
    Run {
        decks: sinks.iter().map(|s| bits(s)).collect(),
        windows: model.windows,
    }
}

/// The serial steps with nothing around them: every window in order, then
/// the blocks read from the sum.
fn reference(mix: &Arc<Track>) -> Bits {
    let spectral = Spectral::for_quality(1, Quality::Short);
    let mut job = Progressive::new(Arc::clone(mix), Quality::Short);
    let mut raw = Raw::default();
    for k in 0..job.windows() {
        let window = fades_separate::prepare(&spectral, &job, k);
        fill(&window, &mut raw);
        fades_separate::finish(&spectral, &mut raw).unwrap();
        job.add(k, &raw.wave_stems);
    }
    let growing = GrowingStems::new(Arc::clone(mix));
    (0..growing.blocks())
        .map(|b| {
            let stems = job.stems(growing.block_frames(b));
            bits_of_block(&StemBlock::new(stems.map(Vec::into_boxed_slice)))
        })
        .collect()
}

#[test]
fn overlapped_windows_give_the_serial_stems_bit_for_bit() {
    let mixes = [music(48_000, 12), music(44_100, 9)];
    let serial = run(false, &mixes);
    let overlapped = run(true, &mixes);
    for (deck, mix) in mixes.iter().enumerate() {
        let want = reference(mix);
        assert_eq!(serial.decks[deck], want, "deck {deck}, serial");
        assert_eq!(overlapped.decks[deck], want, "deck {deck}, overlapped");
    }
    assert_eq!(serial.windows, overlapped.windows, "no window runs twice");
}

#[test]
fn the_window_made_ready_ahead_is_dropped_when_another_is_chosen() {
    let mixes = [music(44_100, 9)];
    let shared = Mutex::new(LiveShared::default());
    shared.lock().unwrap().start(request(0, &mixes[0]));
    let mut worker = LiveWorker::default();
    let mut model = Fake::new();
    let chosen = worker.choose(&shared, Quality::Short).unwrap();
    assert!(matches!(
        worker.turn(&shared, &mut model, chosen, true),
        Turn::Worked
    ));
    assert_eq!(worker.pipe.ahead.as_ref().map(|a| a.window.k()), Some(1));
    // The deck jumps: the window ahead is not the one needed now.
    shared.lock().unwrap().set_playhead(0, 7.5, 1.0);
    worker.reopen_ahead(true);
    let chosen = worker.choose(&shared, Quality::Short).unwrap();
    worker.turn(&shared, &mut model, chosen, true);
    let job = &worker.running.values().next().unwrap().job;
    assert_eq!(job.windows_done(), 1, "window 0 is in");
    assert_eq!(
        job.next_window(Some(0.0)),
        Some(1),
        "window 1 was given back"
    );
}
