//! Worker balancing: the channels' output must not depend on which thread
//! renders what, and a measure of the busy time per thread.

use std::sync::Arc;
use std::time::Instant;

use crate::{
    Command, Controller, DeckCommand, Grid, KeylockEngine, Renderer, Stems, SyncCommand, Track,
    channel_with_period,
};

const RATE: u32 = 48_000;

fn track(freq: f32, seconds: usize) -> Track {
    let step = freq * std::f32::consts::TAU / RATE as f32;
    let samples = (0..RATE as usize * seconds)
        .flat_map(|i| {
            let x = (i as f32 * step).sin() * 0.3 + (i as f32 * step * 2.7).sin() * 0.1;
            [x, -x]
        })
        .collect();
    Track::from_stereo(RATE, samples)
}

/// `decks` synced decks (130 BPM up in steps of 3), keylocked on `engine`,
/// with stems or plain.
fn set_up(controller: &mut Controller, kinds: &[(bool, KeylockEngine)], seconds: usize) {
    for (deck, &(stems, engine)) in kinds.iter().enumerate() {
        let base = 110.0 + 37.0 * deck as f32;
        let load = if stems {
            DeckCommand::LoadStems(Arc::new(Stems(std::array::from_fn(|k| {
                track(base * (k + 1) as f32, seconds)
            }))))
        } else {
            DeckCommand::Load(Arc::new(track(base, seconds)))
        };
        for command in [
            load,
            DeckCommand::SetGrid(Some(Grid::new(130.0 + 3.0 * deck as f64, 0.0))),
            DeckCommand::SetKeylock(true),
            DeckCommand::Play,
        ] {
            controller.send(Command::Deck(deck, command)).unwrap();
        }
        controller
            .send(Command::Sync(SyncCommand::SetSync(deck, deck > 0)))
            .unwrap();
        // None where the deck already has that engine.
        if let Some(keylock) = controller.keylock_command(deck, engine) {
            controller.send(keylock).unwrap();
        }
    }
}

fn engine(
    workers: usize,
    kinds: &[(bool, KeylockEngine)],
    seconds: usize,
) -> (Renderer, Controller) {
    let (renderer, mut controller) = channel_with_period(RATE, workers, 256);
    set_up(&mut controller, kinds, seconds);
    (renderer, controller)
}

/// Waits until the workers have started (or given up).
fn started(renderer: &Renderer) {
    for _ in 0..500 {
        if renderer.channel_threads() != crate::ChannelThreads::Starting {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the workers never started");
}

/// FNV-1a over the bit patterns of `block`.
fn fnv(hash: u64, block: &[f32]) -> u64 {
    block.iter().fold(hash, |h, x| {
        (h ^ u64::from(x.to_bits())).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The hash of `blocks` blocks of 256 frames, with a seek and a tempo
/// change on the way, and how many channels each thread rendered.
fn hash_run(workers: usize, slot_order: bool, keylock: KeylockEngine) -> (u64, usize) {
    let (mut renderer, mut controller) = engine(workers, &[(true, keylock); 4], 6);
    renderer.channel_workers.slot_order = slot_order;
    started(&renderer);
    let mut out = vec![0.0f32; 4 * 256];
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut worker_runs = 0;
    for b in 0..300 {
        match b {
            100 => controller
                .send(Command::Deck(1, DeckCommand::Seek { seconds: 1.5 }))
                .unwrap(),
            150 => controller
                .send(Command::Deck(2, DeckCommand::SetTempo(1.05)))
                .unwrap(),
            200 => controller
                .send(Command::Deck(0, DeckCommand::Pause))
                .unwrap(),
            _ => {}
        }
        renderer.render(&mut out, 4, Some((2, 3)));
        hash = fnv(hash, &out);
        controller.collect_garbage();
        worker_runs += (0..4)
            .filter(|&i| renderer.channel_workers.ran_by(i) > 0)
            .count();
    }
    (hash, worker_runs)
}

#[test]
fn every_worker_count_and_queue_order_gives_the_same_samples() {
    for keylock in [KeylockEngine::Light, KeylockEngine::Fine] {
        let (alone, _) = hash_run(0, false, keylock);
        let mut used_workers = false;
        for workers in 1..=4 {
            for slot_order in [false, true] {
                let (hash, runs) = hash_run(workers, slot_order, keylock);
                used_workers |= runs > 0;
                assert_eq!(
                    hash, alone,
                    "{keylock:?}: {workers} workers, slot order {slot_order}"
                );
            }
        }
        eprintln!("{keylock:?} output hash {alone:016x}");
        // Where the machine gives no real-time priority the workers stay
        // idle and the test shows nothing about the queue.
        assert!(used_workers || !cfg!(target_os = "macos"), "workers ran");
    }
}

/// One measured case: per-block time of the whole render, and the busy
/// time of each thread, as a mean per block.
fn measure(
    workers: usize,
    name: &str,
    kinds: &[(bool, KeylockEngine)],
    slot_order: bool,
) -> String {
    let decks = kinds.len();
    let (mut renderer, mut controller) = engine(workers, kinds, 12);
    renderer.channel_workers.slot_order = slot_order;
    started(&renderer);
    let mut out = vec![0.0f32; 4 * 256];
    let (warm, blocks) = (200, 1500);
    let mut took = Vec::with_capacity(blocks);
    let mut busy = [0u64; 5];
    let mut channels = [0u64; 5];
    for b in 0..warm + blocks {
        let t = Instant::now();
        renderer.render(&mut out, 4, Some((2, 3)));
        let t = t.elapsed();
        controller.collect_garbage();
        if b >= warm {
            took.push(t.as_nanos() as u64);
            for i in 0..decks {
                let (by, ns) = renderer.channel_workers.last_run(i);
                busy[usize::from(by).min(4)] += ns;
                channels[usize::from(by).min(4)] += 1;
            }
        }
    }
    took.sort_unstable();
    let timing = renderer.channel_workers.timing();
    if workers > 0 {
        let wake = |w: usize| {
            timing.workers[w].0.sum as f64 / timing.workers[w].0.count.max(1) as f64 / 1e3
        };
        eprintln!(
            "   wake us: w0 {:.0} w1 {:.0} w2 {:.0}; unpark mean {:.1} us; wait mean {:.0} us; yields {}",
            wake(0),
            wake(1),
            wake(2),
            timing.unpark.sum as f64 / timing.unpark.count.max(1) as f64 / 1e3,
            timing.wait.sum as f64 / timing.wait.count.max(1) as f64 / 1e3,
            timing.yields,
        );
    }
    let us = |ns: u64| ns as f64 / 1e3;
    let median = us(took[blocks / 2]);
    let p99 = us(took[blocks * 99 / 100]);
    let per_thread: Vec<String> = busy
        .iter()
        .zip(channels)
        .map(|(b, c)| {
            format!(
                "{:4.0}({:3.0}%)",
                us(*b) / blocks as f64,
                c as f64 * 100.0 / blocks as f64
            )
        })
        .collect();
    format!(
        "workers={workers} {name} {} median {median:6.0} us ({:4.1} %) p99 {p99:6.0} us ({:4.1} %) busy/block us (share of blocks) audio,w0,w1,w2: {}",
        if slot_order { "OLD" } else { "NEW" },
        median / 53.33,
        p99 / 53.33,
        per_thread.join(" ")
    )
}

/// `cargo test --release -p fades-engine bench_balance -- --ignored --nocapture`
#[test]
#[ignore = "a measure, not a check"]
fn bench_balance() {
    use KeylockEngine::{Fine, Light};
    let plain = (false, Light);
    let cases: [(&str, Vec<(bool, KeylockEngine)>); 6] = [
        ("2 decks plain Light", vec![plain; 2]),
        ("4 decks plain Light", vec![plain; 4]),
        ("4 decks stems Light", vec![(true, Light); 4]),
        ("4 decks stems Fine", vec![(true, Fine); 4]),
        (
            "3 plain + stems Fine last",
            vec![plain, plain, plain, (true, Fine)],
        ),
        (
            "2 stems Light + 2 stems Fine last",
            vec![(true, Light), (true, Light), (true, Fine), (true, Fine)],
        ),
    ];
    for (name, kinds) in &cases {
        for workers in 0..=3 {
            for slot_order in [true, false] {
                if workers == 0 && !slot_order {
                    continue;
                }
                eprintln!("{}", measure(workers, name, kinds, slot_order));
            }
        }
    }
}
