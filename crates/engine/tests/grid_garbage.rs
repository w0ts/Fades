//! A tempo map a deck lets go of is freed on the app's side, never on the
//! audio thread: it waits in the garbage until the controller collects it.

use std::sync::{Arc, Weak};

use fades_engine::{Command, DeckCommand, Grid, Track, channel};
use fades_formats::tempo::{Anchor, TempoMap};

fn steps() -> Grid {
    let pin = |time_s, beat| Anchor { time_s, beat };
    Grid::shared(TempoMap::new(vec![pin(0.0, 0), pin(8.0, 16), pin(15.5, 32)], 120.0).unwrap())
}

fn weak(grid: &Grid) -> Weak<TempoMap> {
    Arc::downgrade(grid.map().unwrap())
}

#[test]
fn a_map_let_go_of_waits_for_the_controller_to_free_it() {
    let (mut renderer, mut controller) = channel(48_000);
    let track = Arc::new(Track::from_stereo(48_000, vec![0.1; 2 * 48_000 * 20]));
    let mut out = vec![0.0f32; 512];
    let deck = |c| Command::Deck(0, c);
    controller
        .send(deck(DeckCommand::Load(Arc::clone(&track))))
        .unwrap();
    let (first, second) = (steps(), steps());
    let (first_weak, second_weak) = (weak(&first), weak(&second));
    for grid in [first, second] {
        controller
            .send(deck(DeckCommand::SetGrid(Some(grid))))
            .unwrap();
    }
    renderer.render(&mut out, 2, None);
    assert!(first_weak.upgrade().is_some(), "the replaced map waits");
    let state = controller.state().decks[0];
    assert_eq!(state.grid.map(|g| g.generation), Some(2));
    assert!(
        state
            .grid
            .is_some_and(|g| (g.local_bpm - 120.0).abs() < 1e-9)
    );
    controller.send(deck(DeckCommand::Unload)).unwrap();
    renderer.render(&mut out, 2, None);
    assert!(second_weak.upgrade().is_some(), "the unloaded map waits");
    assert_eq!(controller.state().decks[0].grid, None);
    controller.collect_garbage();
    assert!(first_weak.upgrade().is_none() && second_weak.upgrade().is_none());
}
