//! A second start of Fades on the same library: it leaves its files for
//! the running copy and stops; the running copy loads them onto the decks
//! that are not playing.

use std::time::{Duration, Instant};

use super::{Harness, silent_wav};
use crate::single_instance::{self, Start};

#[test]
fn files_of_a_second_start_go_to_the_decks_that_are_not_playing() {
    let mut h = Harness::new("wake-up");
    let library = h.dir.join("library.sqlite");
    let Start::First(lock) = single_instance::claim(&library, &[]) else {
        panic!("the running copy holds the lock");
    };
    h.app.wakes = Some(lock.watch(h.ctx.clone()));
    h.app.playing[0] = true;
    h.app.settings.deck_count = 3;

    let files: Vec<_> = ["One", "Two", "Three"]
        .iter()
        .map(|n| silent_wav(&h.dir, n))
        .collect();
    assert!(matches!(
        single_instance::claim(&library, &files),
        Start::Running
    ));
    assert!(single_instance::note_path(&library).exists());

    let start = Instant::now();
    while single_instance::note_path(&library).exists() {
        assert!(
            start.elapsed() < super::WAIT,
            "the running copy reads the note"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(50));
    h.app.open_handed_files();
    h.until("the handed files reach decks B and C", |app| {
        app.decks[1].track_id().is_some() && app.decks[2].track_id().is_some()
    });
    assert_eq!(h.app.decks[0].track_id(), None, "the playing deck is left");
    assert_eq!(h.app.decks[3].track_id(), None, "a hidden deck is left");
    let ids = h.app.browser.add_files(&files);
    assert_eq!(h.app.decks[1].track_id(), Some(ids[0]));
    assert_eq!(h.app.decks[2].track_id(), Some(ids[1]));
    assert!(
        !single_instance::note_path(&library).exists(),
        "the note is read once"
    );
    h.until("the loads end", |app| {
        app.decks.iter().all(|d| !d.is_busy())
    });
}
