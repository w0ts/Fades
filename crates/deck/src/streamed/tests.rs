use super::raw::tests::temp_path;
use super::*;

const RATE: u32 = 44_100;

/// A raw `F32` file of `layers` layers, every block written, and the
/// samples it holds (layer by layer, interleaved stereo).
pub(crate) fn written(frames: usize, layers: usize) -> (Arc<RawFile>, Vec<Vec<f32>>) {
    let layout = Layout {
        rate: RATE,
        frames,
        layers,
        form: Form::F32,
    };
    let raw = RawFile::create(temp_path("pool"), layout).unwrap();
    let audio: Vec<Vec<f32>> = (0..layers)
        .map(|l| {
            (0..2 * frames)
                .map(|i| ((i * 7 + l * 13) % 1_001) as f32 / 1_000.0 - 0.5)
                .collect()
        })
        .collect();
    for b in 0..layout.blocks() {
        let span = layout.block_frames(b);
        let parts: Vec<&[f32]> = audio
            .iter()
            .map(|a| &a[2 * span.start..2 * span.end])
            .collect();
        raw.write_block(b, &parts).unwrap();
    }
    (Arc::new(raw), audio)
}

fn at(block: usize) -> Want {
    Want {
        position: (block * BLOCK) as f64,
        tempo: 1.0,
        ..Want::default()
    }
}

fn tell(s: &Streamed, want: &Want) {
    s.enter();
    s.leave(Some(want));
}

#[test]
fn the_pool_plays_the_layers_it_was_given_bit_for_bit() {
    let frames = 6 * BLOCK + 100;
    let (raw, audio) = written(frames, 3);
    let s = Streamed::new(raw, 1..3, SLOTS);
    assert_eq!((s.layers(), s.frames()), (2, frames));
    assert!(s.step() > 0);
    assert!(s.resident_between(0.0, frames as f64 + 10.0));
    for i in [0, 1, BLOCK - 1, BLOCK, 3 * BLOCK + 17, frames - 1] {
        for l in 0..2 {
            let got = s.frame(l, i as isize);
            let want = &audio[l + 1][2 * i..2 * i + 2];
            assert_eq!(
                got.map(f32::to_bits),
                [want[0].to_bits(), want[1].to_bits()]
            );
        }
    }
    assert_eq!(s.frame(0, -1), [0.0; 2]);
    assert_eq!(s.frame(0, frames as isize), [0.0; 2]);
}

#[test]
fn a_missing_block_is_silent_and_counted_once_a_render() {
    let (raw, _) = written(40 * BLOCK, 1);
    let s = Streamed::new(raw, 0..1, 8);
    tell(&s, &at(0));
    s.step();
    assert!(s.is_resident(0) && !s.is_resident(30));
    let before = misses();
    s.enter();
    for i in 0..10 {
        assert_eq!(s.frame(0, (30 * BLOCK + i) as isize), [0.0; 2]);
    }
    s.leave(None);
    assert!(misses() > before, "one miss for that render");
}

#[test]
fn the_reader_follows_the_playhead_within_its_slots() {
    let (raw, _) = written(100 * BLOCK, 1);
    let s = Streamed::new(raw, 0..1, 8);
    tell(&s, &at(50));
    assert_eq!(s.step(), 8);
    assert!(s.resident_between((50 * BLOCK) as f64, (55 * BLOCK) as f64));
    tell(&s, &at(80));
    s.step();
    assert!(
        s.is_resident(80) && !s.is_resident(50),
        "old blocks gave way"
    );
    assert_eq!(s.step(), 0, "nothing more to read");
}

#[test]
fn a_slot_is_not_reused_while_a_render_is_under_way() {
    let (raw, _) = written(100 * BLOCK, 1);
    let s = Streamed::new(raw, 0..1, 4);
    tell(&s, &at(10));
    s.step();
    assert!(s.is_resident(10));
    tell(&s, &at(60));
    s.enter();
    assert_eq!(s.step(), 0, "every slot holds a block a render may read");
    assert!(s.is_resident(10), "and the block is back in the map");
    s.leave(None);
    assert_eq!(s.step(), 4);
    assert!(s.is_resident(60) && !s.is_resident(10));
}

#[test]
fn only_written_blocks_are_read() {
    let layout = Layout {
        rate: RATE,
        frames: 4 * BLOCK,
        layers: 1,
        form: Form::F32,
    };
    let raw = Arc::new(RawFile::create(temp_path("partial"), layout).unwrap());
    raw.write_block(1, &[&vec![0.25; 2 * BLOCK]]).unwrap();
    let s = Streamed::new(Arc::clone(&raw), 0..1, SLOTS);
    assert_eq!(s.step(), 1);
    assert!(!s.is_resident(0) && s.is_resident(1));
    assert_eq!(s.frame(0, BLOCK as isize + 3), [0.25; 2]);
}

#[test]
fn a_short_track_takes_a_small_pool_and_counters_follow_it() {
    let (raw, _) = written(BLOCK / 2, 2);
    let s = Streamed::new(raw, 0..2, SLOTS);
    assert_eq!(s.pool_bytes(), 4 * 2 * 2 * BLOCK, "one slot for one block");
    let c = counters();
    assert!(c.pools >= 1 && c.pool_bytes >= s.pool_bytes() as u64);
    assert!(c.files >= 1 && c.written_bytes > 0);
}
