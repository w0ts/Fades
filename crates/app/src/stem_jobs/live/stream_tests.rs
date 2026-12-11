//! Live stems that go to a raw file (`LiveRequest::stream`): the deck's
//! blocks are written there and read back the same, the file goes with the
//! job, and what four decks hold in memory by the rule.

use super::*;
use crate::streaming::{self, LiveFacts};

fn request(deck: usize, track: i64, mix: &Arc<Track>, stream: Option<PathBuf>) -> LiveRequest {
    LiveRequest {
        deck,
        track,
        file: PathBuf::from("song.mp3"),
        mix: Arc::clone(mix),
        targets: Vec::new(),
        trim: None,
        stream,
    }
}

/// A stand-in for the separator's output of block `b`: a different level
/// for each stem, moving with the frame.
fn stand_in(growing: &GrowingStems, b: usize) -> Arc<StemBlock> {
    let frames = growing.block_frames(b);
    Arc::new(StemBlock::new(std::array::from_fn(|s| {
        frames
            .clone()
            .flat_map(|i| {
                let v = ((i % 997) as f32 / 997.0 - 0.5) * (s + 1) as f32 * 0.2;
                [v, -v]
            })
            .collect()
    })))
}

/// Whether `path` is gone within a second: the stream reader may hold the
/// last of a pool for one of its rounds (a few ms) before it lets it go.
fn goes(path: &std::path::Path) -> bool {
    let until = Instant::now() + Duration::from_secs(1);
    while path.exists() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
    !path.exists()
}

#[test]
fn streamed_live_stems_keep_the_blocks_and_their_file_goes_with_the_job() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("deck-0-live-stems.raw");
    let mix = Arc::new(Track::from_stereo(44_100, vec![0.0; 2 * 150_000]));
    let mut shared = LiveShared::default();
    let on_flash = shared.start(request(0, 7, &mix, Some(path.clone())));
    assert!(on_flash.streams().is_some() && path.exists());
    let block = stand_in(&on_flash, 0);
    assert!(on_flash.publish(0, Arc::clone(&block)));
    // Another deck on the same track, its stems in memory, gets what is
    // separated already: read back from the file, the same bits.
    let in_ram = shared.start(request(1, 7, &mix, None));
    assert!(in_ram.streams().is_none());
    let back = in_ram.block(0).expect("handed on");
    assert_eq!(back.gains(), block.gains());
    assert!((0..fades_engine::STEMS).all(|s| back.samples(s) == block.samples(s)));
    shared.stop(0);
    drop(on_flash);
    assert!(goes(&path), "the deck left: its file goes");
    shared.stop(1);
    assert!(!shared.has_work());
}

#[test]
fn a_file_that_cannot_be_made_leaves_the_stems_in_memory() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("missing").join("live.raw");
    let mix = Arc::new(Track::from_stereo(44_100, vec![0.0; 2 * 10_000]));
    let mut shared = LiveShared::default();
    let growing = shared.start(request(0, 7, &mix, Some(path)));
    assert!(growing.streams().is_none());
    assert!(growing.publish(0, stand_in(&growing, 0)));
}

/// What four decks of a long row (308 s at 48 kHz) hold while their live
/// stems grow to the end: all in memory, by the rule with the figures of
/// the iPad row of 2026-12-11 (about 1,609 MiB allowed), and all on flash.
/// The separator is a stand-in (its blocks are published as the worker
/// does); the job's own working memory is the same in each case.
/// `cargo test -p fades-app --lib four_live_decks_footprint -- --ignored --nocapture --test-threads=1`
#[test]
#[ignore = "a measurement"]
fn four_live_decks_footprint() {
    use crate::alloc_count::{measure, mib};
    const MIB: u64 = 1 << 20;
    let frames = 308 * 48_000;
    let mixes: Vec<_> = (0..4)
        .map(|_| Arc::new(Track::from_stereo(48_000, vec![0.0; 2 * frames])))
        .collect();
    let dir = tempfile::tempdir().unwrap();
    for (name, available, forced) in [
        ("all in memory (the 500 MiB line)", None, false),
        ("by the rule (iPad, 1,609 MiB)", Some(1_609 * MIB), false),
        ("all on flash (forced)", None, true),
    ] {
        let started = Instant::now();
        let ((growing, streamed), c) = measure(|| {
            let mut shared = LiveShared::default();
            let mut coming = 0;
            let mut growing = Vec::new();
            for (deck, mix) in mixes.iter().enumerate() {
                let why = streaming::live_stems_why(LiveFacts {
                    forced,
                    limited: available.is_some(),
                    available,
                    coming,
                    frames,
                    separator_to_load: false,
                });
                if why.is_none() {
                    coming += streaming::stems_to_come(frames, 0);
                }
                let stream = why.map(|_| dir.path().join(format!("{deck}.raw")));
                let track = i64::try_from(deck).unwrap_or_default();
                growing.push(shared.start(request(deck, track, mix, stream)));
            }
            let streamed = growing.iter().filter(|g| g.streams().is_some()).count();
            for b in 0..growing[0].blocks() {
                for g in &growing {
                    assert!(g.publish(b, stand_in(g, b)));
                }
            }
            (growing, streamed)
        });
        assert!(growing.iter().all(|g| g.is_complete()));
        println!(
            "{name}: {streamed} of 4 decks on flash; peak {:.0} MiB, held at the end {:.0} MiB ({:.1} s)",
            mib(c.peak),
            mib(c.kept),
            started.elapsed().as_secs_f32()
        );
        drop(growing);
    }
    let files: Vec<_> = (0..4)
        .map(|d| dir.path().join(format!("{d}.raw")))
        .collect();
    let left = files.iter().filter(|p| !goes(p)).count();
    assert_eq!(left, 0, "every raw file went with its stems");
}
