//! The Diagnose recorder's events outside the audio thread: when the
//! separator's phases, the UI frames, the analysis and decode jobs and the
//! streamed decks' reads begin and end, and marks (the separation governor's
//! decisions, the thermal state). One process-wide ring behind a mutex held
//! for a copy at most: a few hundred events a second, from threads that are
//! never the audio thread. Off (the Diagnose switch), an event costs one
//! relaxed load.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use fades_engine::callback_ring;

/// Events kept: about half a minute of UI frames and reads.
const CAPACITY: usize = 8192;
/// Thread names kept; past it the oldest half goes.
const MAX_THREADS: usize = 512;

/// What an event says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Begin,
    End,
    /// A single moment, with a value (a thread count, a thermal state...).
    Mark(i64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Event {
    /// On the engine's shared clock (`callback_ring::now_ns`).
    pub at_ns: u64,
    pub name: &'static str,
    /// The thread's own number (`thread_names`).
    pub thread: u32,
    pub edge: Edge,
}

/// The events, oldest overwritten first.
#[derive(Debug)]
struct Ring {
    events: Vec<Event>,
    next: usize,
}

impl Ring {
    fn push(&mut self, event: Event) {
        if self.events.len() < CAPACITY {
            self.events.push(event);
        } else {
            self.events[self.next] = event;
        }
        self.next = (self.next + 1) % CAPACITY;
    }

    /// The events from `from_ns` on, in time order.
    fn since(&self, from_ns: u64) -> Vec<Event> {
        let (newer, older) = if self.events.len() < CAPACITY {
            (&self.events[..], &[][..])
        } else {
            let (a, b) = self.events.split_at(self.next);
            (a, b)
        };
        let mut out: Vec<Event> = older
            .iter()
            .chain(newer)
            .filter(|e| e.at_ns >= from_ns)
            .copied()
            .collect();
        // Threads stamp and push in two steps: sort the few that crossed.
        out.sort_by_key(|e| e.at_ns);
        out
    }
}

static RING: Mutex<Ring> = Mutex::new(Ring {
    events: Vec::new(),
    next: 0,
});
static THREADS: Mutex<BTreeMap<u32, String>> = Mutex::new(BTreeMap::new());
static NEXT_THREAD: AtomicU32 = AtomicU32::new(1);

thread_local! {
    static THREAD: u32 = register_thread();
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn register_thread() -> u32 {
    let id = NEXT_THREAD.fetch_add(1, Ordering::Relaxed);
    let name = std::thread::current()
        .name()
        .unwrap_or("unnamed")
        .to_owned();
    let mut threads = lock(&THREADS);
    if threads.len() >= MAX_THREADS {
        let keep = threads.split_off(&(id - MAX_THREADS as u32 / 2));
        *threads = keep;
    }
    threads.insert(id, name);
    id
}

fn push(name: &'static str, edge: Edge) {
    if !callback_ring::enabled() {
        return;
    }
    let event = Event {
        at_ns: callback_ring::now_ns(),
        name,
        thread: THREAD.with(|t| *t),
        edge,
    };
    lock(&RING).push(event);
}

pub(crate) fn begin(name: &'static str) {
    push(name, Edge::Begin);
}

pub(crate) fn end(name: &'static str) {
    push(name, Edge::End);
}

pub(crate) fn mark(name: &'static str, value: i64) {
    push(name, Edge::Mark(value));
}

/// For the other crates' hooks (`fades_separate::set_phase_hook`,
/// `streamed::set_read_hook`): a begin or an end.
pub(crate) fn hook(name: &'static str, begin: bool) {
    push(name, if begin { Edge::Begin } else { Edge::End });
}

/// A begin now and its end when dropped (only when the begin was recorded).
#[derive(Debug)]
#[must_use]
pub(crate) struct Span(Option<&'static str>);

impl Drop for Span {
    fn drop(&mut self) {
        if let Some(name) = self.0 {
            end(name);
        }
    }
}

pub(crate) fn span(name: &'static str) -> Span {
    let on = callback_ring::enabled();
    if on {
        begin(name);
    }
    Span(on.then_some(name))
}

/// The events kept from `from_ns` on, in time order.
pub(crate) fn since(from_ns: u64) -> Vec<Event> {
    lock(&RING).since(from_ns)
}

/// The names of the threads events came from, by their number.
pub(crate) fn thread_names() -> BTreeMap<u32, String> {
    lock(&THREADS).clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(at_ns: u64) -> Event {
        Event {
            at_ns,
            name: "x",
            thread: 1,
            edge: Edge::Begin,
        }
    }

    #[test]
    fn the_ring_keeps_the_newest_and_gives_them_in_time_order() {
        let mut ring = Ring {
            events: Vec::new(),
            next: 0,
        };
        for t in 0..(CAPACITY as u64 + 10) {
            ring.push(event(t));
        }
        let all = ring.since(0);
        assert_eq!(all.len(), CAPACITY);
        assert_eq!(all[0].at_ns, 10, "the oldest went");
        assert!(all.windows(2).all(|w| w[0].at_ns <= w[1].at_ns));
        assert_eq!(ring.since(CAPACITY as u64 + 5).len(), 5);
    }

    #[test]
    fn events_from_threads_that_crossed_come_back_sorted() {
        let mut ring = Ring {
            events: Vec::new(),
            next: 0,
        };
        for t in [5, 3, 9] {
            ring.push(event(t));
        }
        let times: Vec<u64> = ring.since(0).iter().map(|e| e.at_ns).collect();
        assert_eq!(times, [3, 5, 9]);
    }
}
