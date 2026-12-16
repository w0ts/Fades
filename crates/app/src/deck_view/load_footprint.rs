//! What loading a track holds in memory, phase by phase: an opt-in
//! measurement (the counting allocator in `alloc_count` sees what Rust
//! allocates), and the check that the work on a loaded track gives the same
//! answers however it is done. Run the measurement with
//!
//! `FADES_LOAD_CLIP=/path/long.mp3 cargo test -p fades-app --lib load_footprint -- --ignored --nocapture --test-threads=1`

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use fades_analysis::spectrogram::Spectrogram;
use fades_decode::Track;

use super::{DeckView, LoadRequest};
use crate::alloc_count::{self, Cost, measure, mib};
use crate::waveform::{FRAMES_PER_BIN, Peaks};

fn row(name: &str, c: Cost) {
    println!(
        "{name:<34} peak {:>8.1} MiB   kept {:>8.1} MiB   allocated {:>8.1} MiB",
        mib(c.peak),
        mib(c.kept),
        mib(c.allocated)
    );
}

fn clip() -> Option<std::path::PathBuf> {
    fades_formats::env::var_os("FADES_LOAD_CLIP").map(Into::into)
}

/// Loads `path` on a deck the way the app does and waits for everything the
/// load starts (decoding, waveforms, analysis, the spectrogram).
fn load_on_a_deck(path: &Path) -> DeckView {
    let mut deck = DeckView::new(0);
    deck.load(LoadRequest::file(path.to_owned()));
    let mut out = Vec::new();
    let start = Instant::now();
    loop {
        drop(deck.poll(&mut out));
        // The engine takes the commands (and frees what they replace).
        out.clear();
        let spectro = deck
            .loaded
            .as_ref()
            .and_then(|l| l.spectrogram.as_ref())
            .is_some_and(|s| s.get().is_some());
        if deck.loading.is_none() && spectro {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(600), "never finished");
        std::thread::sleep(Duration::from_millis(5));
    }
    deck
}

/// The measure queue's way: the track goes by in pieces, never whole. A
/// model file that is there but cannot load makes the sound input get
/// prepared (what the model would read) without the model's own memory.
fn streamed(path: &Path) {
    let dummy = std::env::temp_dir().join(format!("fades-dummy-model-{}.onnx", std::process::id()));
    std::fs::write(&dummy, b"not a model").unwrap();
    let model = crate::sound_model::Shared::default();
    model.lock().unwrap().set_path(Some(dummy.clone()));
    row(
        "measure queue: measures only",
        measure(|| {
            crate::measure_stream::measure(path, &Arc::default(), Some(120.0), (true, false))
        })
        .1,
    );
    row(
        "measure queue: measures + sound",
        measure(|| crate::measure_stream::measure(path, &model, Some(120.0), (true, true))).1,
    );
    std::fs::remove_file(dummy).unwrap();
}

#[test]
#[ignore = "opt-in: FADES_LOAD_CLIP names a long file"]
fn load_footprint() {
    let Some(path) = clip() else { return };
    let baseline = alloc_count::live();
    let (track, c) = measure(|| fades_decode::decode_file(&path).unwrap());
    row("decode (decode_file)", c);
    println!(
        "  track: {:.0} s at {} Hz = {:.1} MiB of f32 stereo",
        track.duration_s(),
        track.sample_rate(),
        mib(std::mem::size_of_val(track.samples()))
    );
    let track = Arc::new(track);
    row(
        "Peaks::compute (outline+density)",
        measure(|| Peaks::compute(&track)).1,
    );
    let stop = AtomicBool::new(false);
    row(
        "Spectrogram::compute",
        measure(|| {
            Spectrogram::compute(
                track.samples(),
                track.sample_rate(),
                FRAMES_PER_BIN,
                1,
                &stop,
            )
        })
        .1,
    );
    let options = fades_analysis::Options::default();
    let (analysis, c) = measure(|| fades_analysis::analyze(&track, &options));
    row("analyze (bpm, key, loudness)", c);
    row(
        "measures::measure_track",
        measure(|| {
            fades_analysis::measures::measure_track(&track, analysis.beatgrid.map(|g| g.bpm))
        })
        .1,
    );
    row(
        "sections::find_all (auto cues)",
        measure(|| {
            let map = analysis
                .beatgrid
                .and_then(|g| fades_formats::tempo::TempoMap::constant(g.bpm, g.anchor_s));
            map.map(|m| fades_analysis::sections::find_all(&track, &m))
        })
        .1,
    );
    drop(track);
    streamed(&path);
    println!(
        "live after dropping the track: {:.1} MiB",
        mib(alloc_count::live() - baseline)
    );
    let (deck, c) = measure(|| load_on_a_deck(&path));
    row("DECK LOAD (everything)", c);
    drop(deck);
    println!(
        "live after the deck is dropped: {:.1} MiB",
        mib(alloc_count::live() - baseline)
    );
}

#[test]
#[ignore = "opt-in: FADES_LOAD_CLIP names a long file"]
fn load_footprint_prepare_steps() {
    let Some(path) = clip() else { return };
    let sources = super::prepare::Sources {
        path,
        cover: crate::covers::Source::None,
        read_tags: false,
        stems: None,
        output_rate: 48_000,
        auto_cue_db: Some(-40),
        stream: None,
    };
    let start = alloc_count::live();
    alloc_count::reset_peak();
    let seen = |name: &str| {
        println!(
            "after {name:<10} live {:>8.1} MiB   peak so far {:>8.1} MiB",
            mib(alloc_count::live().saturating_sub(start)),
            mib(alloc_count::peak().saturating_sub(start)),
        );
    };
    let sent = |step: super::prepare::Step| {
        seen(match step {
            super::prepare::Step::Playable(_) => "playable",
            super::prepare::Step::Whole(_) => "whole",
            super::prepare::Step::Waveforms(_) => "waveforms",
        });
        true
    };
    let track: Option<Arc<Track>> = super::prepare::prepare(&sources, &sent).unwrap();
    seen("prepare");
    drop(track);
}

/// What realtime stem separation holds besides the model's own memory (the
/// runtime's, which only the kernel's footprint shows): the overlap-add sum
/// of all four stems over the whole track, in the model's rate.
#[test]
#[ignore = "opt-in: FADES_LOAD_CLIP names a long file"]
fn load_footprint_stems() {
    let Some(path) = clip() else { return };
    let track = Arc::new(fades_decode::decode_file(&path).unwrap());
    for quality in [
        fades_separate::Quality::Long,
        fades_separate::Quality::Short,
    ] {
        let (job, c) = measure(|| fades_separate::Progressive::new(Arc::clone(&track), quality));
        row(&format!("stems: Progressive::new {quality:?}"), c);
        drop(job);
    }
}
