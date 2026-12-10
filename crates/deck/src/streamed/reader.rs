//! The reader: one thread for the whole app, started by the first material
//! it watches, that keeps every streaming deck's pool filled around where
//! the deck is. It holds the materials weakly: a deck that loads something
//! else lets its material go, and the reader forgets it.

use std::sync::{Arc, Mutex, Once, Weak};
use std::time::Duration;

use super::Streamed;

/// How often the reader looks at the decks while one streams: well under
/// the two blocks (186 ms) kept from every cue and the second kept ahead.
const POLL: Duration = Duration::from_millis(3);
/// How long it sleeps when nothing streams.
const IDLE: Duration = Duration::from_millis(50);

static WATCHED: Mutex<Vec<Weak<Streamed>>> = Mutex::new(Vec::new());
static STARTED: Once = Once::new();

/// Has the reader keep `streamed`'s pool filled from now on (not for the
/// audio thread: it locks, and starts the thread the first time).
pub fn watch(streamed: &Arc<Streamed>) {
    if let Ok(mut all) = WATCHED.lock() {
        all.retain(|w| w.strong_count() > 0);
        all.push(Arc::downgrade(streamed));
    }
    STARTED.call_once(|| {
        let spawned = std::thread::Builder::new()
            .name("stream-reader".into())
            .spawn(run);
        if let Err(e) = spawned {
            log::warn!("streaming: the reader did not start: {e}");
        }
    });
}

fn run() {
    loop {
        let live: Vec<Arc<Streamed>> = WATCHED.lock().map_or_else(
            |_| Vec::new(),
            |mut all| {
                all.retain(|w| w.strong_count() > 0);
                all.iter().filter_map(Weak::upgrade).collect()
            },
        );
        let idle = live.is_empty();
        for streamed in &live {
            streamed.step();
        }
        // A material whose deck let it go may end here, its file with it.
        drop(live);
        std::thread::sleep(if idle { IDLE } else { POLL });
    }
}
