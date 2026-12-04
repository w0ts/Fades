//! A live input deck's trim and tap: nothing allocated on the audio
//! thread, and the output left bit for bit as it was at the default trim
//! or without a live input.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;

use fades_engine::input::InputFeed;
use fades_engine::{Command, DeckCommand, Track, channel};

struct Counting;

thread_local! {
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

#[allow(unsafe_code)]
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.with(|c| c.set(c.get() + 1));
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCATIONS.with(|c| c.set(c.get() + 1));
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

fn allocations() -> usize {
    ALLOCATIONS.with(Cell::get)
}

const RATE: u32 = 48_000;
const BLOCK: usize = 256;
/// The engine's largest block (its `MAX_BLOCK_FRAMES`).
const MAX_FRAMES: usize = 4096;

/// A four-channel input whose channels 2 and 3 carry a tone.
fn input(frames: usize) -> (rtrb::Producer<f32>, InputFeed) {
    let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(frames * 4 + 16);
    for i in 0..frames {
        let x = (i as f32 * 0.05).sin() * 0.3;
        for v in [0.0, 0.0, x, -x] {
            producer.push(v).unwrap();
        }
    }
    (producer, InputFeed::new(consumer, 4, MAX_FRAMES))
}

fn render_live(gain: Option<f32>, blocks: usize) -> Vec<f32> {
    let (mut renderer, mut controller) = channel(RATE);
    let (_producer, feed) = input(BLOCK * blocks);
    renderer.set_input(Some(feed));
    controller
        .send(Command::LiveInput(2, Some((2, 3))))
        .unwrap();
    if let Some(gain) = gain {
        controller.send(Command::LiveGain(2, gain)).unwrap();
    }
    let mut all = Vec::new();
    let mut out = vec![0.0f32; 2 * BLOCK];
    for _ in 0..blocks {
        renderer.render(&mut out, 2, None);
        all.extend_from_slice(&out);
        controller.read_live_input(2, |_| {});
    }
    all
}

fn same_bits(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
}

#[test]
fn the_default_trim_leaves_the_output_bit_for_bit() {
    let untouched = render_live(None, 40);
    assert!(untouched.iter().any(|x| x.abs() > 0.05), "the input plays");
    assert!(same_bits(&untouched, &render_live(Some(1.0), 40)));
    let louder = render_live(Some(2.0), 40);
    assert!(!same_bits(&untouched, &louder), "a turned trim is heard");
}

#[test]
fn a_trim_for_a_deck_that_is_not_live_changes_nothing() {
    let rate = 44_100u32;
    let samples: Vec<f32> = (0..rate * 2)
        .flat_map(|i| [(i as f32 * 0.02).sin() * 0.5, (i as f32 * 0.03).sin() * 0.5])
        .collect();
    let track = Arc::new(Track::from_stereo(rate, samples));
    let play = |trim: bool| {
        let (mut renderer, mut controller) = channel(rate);
        controller
            .send(Command::Deck(0, DeckCommand::Load(Arc::clone(&track))))
            .unwrap();
        controller
            .send(Command::Deck(0, DeckCommand::Play))
            .unwrap();
        if trim {
            controller.send(Command::LiveGain(0, 3.0)).unwrap();
            controller.send(Command::LiveGain(1, 0.25)).unwrap();
        }
        let mut all = Vec::new();
        let mut out = vec![0.0f32; 2 * BLOCK];
        for _ in 0..40 {
            renderer.render(&mut out, 2, None);
            all.extend_from_slice(&out);
        }
        let mut tapped = 0;
        controller.read_live_input(0, |s| tapped += s.len());
        (all, tapped)
    };
    let (plain, _) = play(false);
    let (trimmed, tapped) = play(true);
    assert!(plain.iter().any(|x| x.abs() > 0.05), "the track plays");
    assert!(same_bits(&plain, &trimmed));
    assert_eq!(tapped, 0, "no tap without a live input");
}

#[test]
fn the_tap_hands_the_trimmed_input_to_the_screen() {
    let (mut renderer, mut controller) = channel(RATE);
    let (_producer, feed) = input(BLOCK * 8);
    renderer.set_input(Some(feed));
    controller
        .send(Command::LiveInput(3, Some((2, 3))))
        .unwrap();
    let mut out = vec![0.0f32; 2 * BLOCK];
    renderer.render(&mut out, 2, None);
    let mut tapped = Vec::new();
    controller.read_live_input(3, |s| tapped.extend_from_slice(s));
    assert_eq!(tapped.len(), 2 * BLOCK);
    let expected: Vec<f32> = (0..BLOCK)
        .flat_map(|i| {
            let x = (i as f32 * 0.05).sin() * 0.3;
            [x, -x]
        })
        .collect();
    assert!(same_bits(&tapped, &expected));
}

#[test]
fn a_live_input_with_its_trim_and_tap_does_not_allocate() {
    let (mut renderer, mut controller) = channel(RATE);
    let (_producer, feed) = input(BLOCK * 400);
    renderer.set_input(Some(feed));
    let mut out = vec![0.0f32; 2 * BLOCK];
    controller
        .send(Command::LiveInput(2, Some((2, 3))))
        .unwrap();
    renderer.render(&mut out, 2, None);
    controller.collect_garbage();

    let before = allocations();
    for i in 0..300 {
        if i % 20 == 0 {
            let gain = if i % 40 == 0 { 3.0 } else { 0.5 };
            controller.send(Command::LiveGain(2, gain)).unwrap();
        }
        renderer.render(&mut out, 2, None);
        // The screen reads every few blocks; between, the ring fills up and
        // then drops.
        if i % 7 == 0 {
            controller.read_live_input(2, |_| {});
        }
    }
    assert_eq!(allocations() - before, 0, "the audio callback allocated");
}
