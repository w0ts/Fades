//! Workers that hang or die with a channel. A hook holds or kills the worker
//! that takes a channel of a test's own block size, and the audio thread
//! leaves it one, so nothing here depends on how fast a thread is.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::Duration;

use super::tests::{FAIL_IN_PLACE, engine, started};
use super::{ChannelThreads, OneThread, PATIENCE, RESTART_WAIT, wait_limit};
use crate::{Command, Controller, DECKS, DeckCommand, Renderer};

const RATE: u32 = 48_000;

/// Counts each thread's allocations and frees.
struct Counting;

thread_local! {
    static HEAP: Cell<usize> = const { Cell::new(0) };
}

#[allow(unsafe_code, reason = "a GlobalAlloc impl is unsafe by definition")]
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        HEAP.with(|c| c.set(c.get() + 1));
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        HEAP.with(|c| c.set(c.get() + 1));
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        HEAP.with(|c| c.set(c.get() + 1));
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

const RUN: u8 = 0;
const HOLD: u8 = 1;
const DIE: u8 = 2;

/// What the worker that takes a channel of `frames` frames does.
struct Hook {
    frames: usize,
    action: AtomicU8,
    /// A worker has taken a channel.
    taken: AtomicBool,
}

impl Hook {
    const fn new(frames: usize) -> Self {
        Self {
            frames,
            action: AtomicU8::new(RUN),
            taken: AtomicBool::new(false),
        }
    }

    fn set(&self, action: u8) {
        self.taken.store(false, Ordering::SeqCst);
        self.action.store(action, Ordering::SeqCst);
    }

    fn action(&self) -> u8 {
        self.action.load(Ordering::SeqCst)
    }
}

/// One per test: no other test renders blocks of these sizes.
static LATE: Hook = Hook::new(79);
static NEVER: Hook = Hook::new(83);
static DEAD: Hook = Hook::new(89);
static OFFLINE: Hook = Hook::new(97);
static RESTART: Hook = Hook::new(101);

fn hook(len: usize) -> Option<&'static Hook> {
    [&LATE, &NEVER, &DEAD, &OFFLINE, &RESTART]
        .into_iter()
        .find(|h| 2 * h.frames == len && h.action() != RUN)
}

fn nap() {
    std::thread::sleep(Duration::from_millis(1));
}

/// On the audio thread, before it takes channels from the queue itself:
/// waits until a worker has one, when the test wants it to.
pub(super) fn before_sharing(len: usize, sent: usize) {
    let Some(hook) = hook(len).filter(|_| sent > 0) else {
        return;
    };
    while !hook.taken.load(Ordering::SeqCst) {
        nap();
    }
}

/// On a worker that took a channel.
pub(super) fn worker_took(len: usize) {
    let Some(hook) = hook(len) else { return };
    hook.taken.store(true, Ordering::SeqCst);
    assert!(hook.action() != DIE, "the worker dies");
    while hook.action() == HOLD {
        nap();
    }
}

/// An engine with one worker; `None` where the machine gives it no
/// real-time priority, so that nothing is ever sent to it.
fn one_worker() -> Option<(Renderer, Controller)> {
    let (renderer, controller) = engine(1);
    match started(&renderer) {
        ChannelThreads::Workers(1) => Some((renderer, controller)),
        ChannelThreads::One(OneThread::NoRealTime) if !cfg!(target_os = "macos") => None,
        other => panic!("unexpected: {other:?}"),
    }
}

fn render(renderer: &mut Renderer, frames: usize) -> Vec<f32> {
    let mut out = vec![9.0f32; 2 * frames];
    let before = HEAP.with(Cell::get);
    renderer.render(&mut out, 2, None);
    let used = HEAP.with(Cell::get) - before;
    assert!(
        used == 0 || renderer.channel_workers.patience.is_none(),
        "{used} allocations and frees on the audio thread"
    );
    out
}

fn peak(out: &[f32]) -> f32 {
    out.iter().fold(0.0, |m, x| m.max(x.abs()))
}

/// Renders one block with the worker doing `action`, as a device's callback
/// with the shortest wait would. From here on `render` checks that the
/// audio thread leaves the heap alone.
fn lose_a_channel(renderer: &mut Renderer, hook: &Hook, action: u8) -> Vec<f32> {
    hook.set(action);
    renderer.channel_workers.patience = Some(Duration::ZERO);
    render(renderer, hook.frames)
}

fn wait_home(renderer: &mut Renderer) {
    for _ in 0..5_000 {
        if renderer.channels_home() {
            return;
        }
        nap();
    }
    panic!("the channel never came back");
}

fn each_deck(controller: &mut Controller, command: &DeckCommand) {
    for deck in 0..DECKS {
        controller
            .send(Command::Deck(deck, command.clone()))
            .unwrap();
    }
}

#[test]
fn a_late_channel_is_silent_and_then_plays_on_where_it_was() {
    let Some((mut hurt, mut hurt_control)) = one_worker() else {
        return;
    };
    let (mut well, mut well_control) = engine(0);
    let frames = LATE.frames;
    for _ in 0..40 {
        render(&mut hurt, frames);
        render(&mut well, frames);
    }
    let shown = hurt_control.state().decks;
    assert!(shown[..3].iter().all(|d| d.loaded && d.playing));

    let out = lose_a_channel(&mut hurt, &LATE, HOLD);
    render(&mut well, frames);
    assert!(peak(&out) > 0.01, "the other channels play in that block");
    assert!(!hurt.channel_workers.whole());

    // Commands wait, nothing is published, nothing is sent to a worker.
    let pause = DeckCommand::Pause;
    each_deck(&mut hurt_control, &pause);
    for _ in 0..5 {
        assert_eq!(peak(&render(&mut hurt, frames)), 0.0, "silence");
        assert!(!hurt.drain_idle());
        assert!(hurt.channel_workers.shared.todo.is_empty());
        assert!(!hurt.given_up());
    }
    assert!(
        hurt_control.state().decks == shown,
        "the screen keeps the last state"
    );

    LATE.set(RUN);
    let before = HEAP.with(Cell::get);
    wait_home(&mut hurt);
    assert_eq!(HEAP.with(Cell::get), before, "taken back without the heap");
    hurt.channel_workers.patience = None;
    each_deck(&mut well_control, &pause);
    let resumed = |renderer: &mut Renderer, control: &mut Controller| {
        render(renderer, frames);
        let paused = control.state().decks;
        assert!(paused.iter().all(|d| !d.playing), "the commands are taken");
        each_deck(control, &DeckCommand::Play);
        let mut heard = 0.0f32;
        for _ in 0..40 {
            heard = heard.max(peak(&render(renderer, frames)));
        }
        assert!(heard > 0.1, "{heard}");
        (paused, control.state().decks)
    };
    let hurt_decks = resumed(&mut hurt, &mut hurt_control);
    let well_decks = resumed(&mut well, &mut well_control);
    assert!(
        hurt_decks == well_decks,
        "every deck is where it would have been, less the silence"
    );
}

#[test]
fn a_channel_that_never_comes_back_is_given_up_after_a_second() {
    let Some((mut renderer, mut control)) = one_worker() else {
        return;
    };
    let frames = NEVER.frames;
    render(&mut renderer, frames);
    lose_a_channel(&mut renderer, &NEVER, HOLD);
    let mut silent = 0;
    while !renderer.given_up() {
        assert_eq!(peak(&render(&mut renderer, frames)), 0.0);
        silent += frames;
        assert!(silent <= RATE as usize + frames, "a second, no more");
    }
    assert!(silent >= RATE as usize, "{silent}");
    assert!(control.state().decks[0].loaded);
    // The app drops the engine for a new one: nobody waits for the worker.
    drop(renderer);
    NEVER.set(RUN);
}

#[test]
fn a_worker_that_dies_is_noticed_and_the_engine_given_up() {
    let Some((mut renderer, mut control)) = one_worker() else {
        return;
    };
    render(&mut renderer, DEAD.frames);
    lose_a_channel(&mut renderer, &DEAD, DIE);
    // The worker says so while it unwinds.
    for _ in 0..5_000 {
        if renderer.channel_threads() == ChannelThreads::One(OneThread::WorkerDied) {
            break;
        }
        nap();
    }
    assert_eq!(
        renderer.channel_threads(),
        ChannelThreads::One(OneThread::WorkerDied)
    );
    assert_eq!(peak(&render(&mut renderer, DEAD.frames)), 0.0);
    assert!(renderer.given_up(), "at once: its channel is gone");
    assert!(control.state().decks[0].loaded, "not the spare's state");
    // New workers cannot help, and are not waited for without end.
    renderer.restart_workers(128);
    assert!(renderer.given_up());
    DEAD.set(RUN);
}

#[test]
fn a_dead_worker_does_not_hang_a_render_without_a_wait_limit() {
    let Some((mut renderer, _control)) = one_worker() else {
        return;
    };
    render(&mut renderer, OFFLINE.frames);
    OFFLINE.set(DIE);
    render(&mut renderer, OFFLINE.frames);
    assert!(!renderer.channel_workers.whole());
    render(&mut renderer, OFFLINE.frames);
    assert!(renderer.given_up());
    OFFLINE.set(RUN);
}

#[test]
fn restarted_workers_take_the_late_channel_over() {
    let Some((mut renderer, mut control)) = one_worker() else {
        return;
    };
    render(&mut renderer, RESTART.frames);
    lose_a_channel(&mut renderer, &RESTART, HOLD);
    RESTART.set(RUN);
    renderer.restart_workers(128);
    assert!(renderer.channel_workers.whole());
    assert_eq!(
        renderer.channel_workers.patience,
        Some(Duration::ZERO),
        "the new ones are not waited for without end either"
    );
    renderer.channel_workers.patience = None;
    let mut heard = 0.0f32;
    for _ in 0..40 {
        heard = heard.max(peak(&render(&mut renderer, RESTART.frames)));
    }
    assert!(heard > 0.1, "{heard}");
    let decks = control.state().decks;
    assert!(decks[..3].iter().all(|d| d.loaded && d.playing));
}

#[test]
fn a_failure_on_the_audio_thread_leaves_no_channel_out() {
    // A block size of this test alone (`FAIL_IN_PLACE`).
    const FRAMES: usize = 103;
    let Some((mut renderer, mut control)) = one_worker() else {
        return;
    };
    render(&mut renderer, FRAMES);
    FAIL_IN_PLACE.store(2 * FRAMES, Ordering::Relaxed);
    let failed = catch_unwind(AssertUnwindSafe(|| render(&mut renderer, FRAMES)));
    FAIL_IN_PLACE.store(0, Ordering::Relaxed);
    assert!(failed.is_err(), "the failure reaches the audio callback");
    assert!(renderer.channel_workers.whole(), "every channel is back");
    for _ in 0..20 {
        render(&mut renderer, FRAMES);
    }
    assert!(peak(&render(&mut renderer, FRAMES)) > 0.05);
    assert!(control.state().decks[..3].iter().all(|d| d.playing));
}

#[test]
fn the_wait_is_generous_and_follows_the_block() {
    let ms = |ns: u64| ns / 1_000_000;
    assert_eq!(ms(wait_limit(PATIENCE, 128, RATE)), 250);
    assert_eq!(ms(wait_limit(PATIENCE, 4_096, RATE)), 341);
    assert!(RESTART_WAIT > PATIENCE);
}
