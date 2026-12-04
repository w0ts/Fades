//! Whatever a block's commands make the decks let go of waits in the
//! garbage for the controller to free: none of it is freed on the audio
//! thread, even when one block takes in a full command queue.

use std::sync::{Arc, Weak};

use fades_engine::{Command, DeckCommand, Grid, Track, channel};
use fades_formats::tempo::{Anchor, TempoMap};

fn map(bpm: f64) -> Grid {
    let pin = |time_s, beat| Anchor { time_s, beat };
    Grid::shared(TempoMap::new(vec![pin(0.0, 0), pin(4.0, 8)], bpm).unwrap())
}

#[test]
fn a_block_of_many_loads_and_grids_frees_nothing_on_the_audio_thread() {
    let (mut renderer, mut controller) = channel(48_000);
    let mut tracks: Vec<Weak<Track>> = Vec::new();
    let mut maps: Vec<Weak<TempoMap>> = Vec::new();
    // Each load and each tempo map replaces the one before: about 500
    // things retired in one block.
    for i in 0..250 {
        let deck = i % 4;
        let track = Arc::new(Track::from_stereo(48_000, vec![0.1; 2 * 4_800]));
        tracks.push(Arc::downgrade(&track));
        let grid = map(120.0 + i as f64 * 0.1);
        maps.push(Arc::downgrade(grid.map().unwrap()));
        for command in [DeckCommand::Load(track), DeckCommand::SetGrid(Some(grid))] {
            controller.send(Command::Deck(deck, command)).unwrap();
        }
    }
    let mut out = vec![0.0f32; 512];
    renderer.render(&mut out, 2, None);
    // The four last tracks and maps are still on the decks; every other
    // one waits in the garbage, so all are still alive.
    assert!(
        tracks.iter().all(|t| t.upgrade().is_some()),
        "a track was freed"
    );
    assert!(
        maps.iter().all(|m| m.upgrade().is_some()),
        "a map was freed"
    );
    controller.collect_garbage();
    let freed = tracks.iter().filter(|t| t.upgrade().is_none()).count();
    assert_eq!(freed, tracks.len() - 4, "the controller frees them");
    let freed = maps.iter().filter(|m| m.upgrade().is_none()).count();
    assert_eq!(freed, maps.len() - 4);
}
