//! What an effect costs: four instances (one per channel, as four decks
//! sending to one unit) of each kind, fed noise in blocks of 256 frames at
//! 48 kHz, wet and on. Prints the median and worst time of a block for the
//! four together, and the median as a share of the block's real time.
//!
//! `cargo run --release -p fades-fx --example fx_cpu -- [seconds] [kind...]`

use std::time::Instant;

use fades_fx::{Context, EffectKind, create};

const RATE: u32 = 48_000;
const FRAMES: usize = 256;
const CHANNELS: usize = 4;

fn main() {
    let mut args = std::env::args().skip(1);
    let seconds: f64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(10.0);
    let named: Vec<String> = args.collect();
    let kinds = [
        EffectKind::Reverb,
        EffectKind::Delay,
        EffectKind::Chorus,
        EffectKind::SmoothGater,
        EffectKind::Gater,
    ];
    let budget_us = FRAMES as f64 / f64::from(RATE) * 1e6;
    println!(
        "{CHANNELS} instances, {FRAMES} frames at {RATE} Hz, {seconds} s each; block = {budget_us:.0} us"
    );
    for kind in kinds {
        let name = format!("{kind:?}");
        if !named.is_empty() && !named.contains(&name) {
            continue;
        }
        let (median, worst) = measure(kind, seconds);
        println!(
            "{name:<12} median {median:>7.1} us ({:>5.2} %)  worst {worst:>7.1} us",
            100.0 * median / budget_us
        );
    }
}

/// Median and worst microseconds of one block through the four instances.
fn measure(kind: EffectKind, seconds: f64) -> (f64, f64) {
    let mut effects: Vec<_> = (0..CHANNELS).map(|_| create(kind, RATE)).collect();
    for fx in &mut effects {
        fx.set_active(true);
        fx.set_amount(0.8);
        fx.set_dry_wet(0.8);
    }
    let ctx = Context {
        bpm: 124.0,
        beat: 0.0,
        beat_end: 0.0,
    };
    let mut noise = 0x2545_f491_u32;
    let mut input = vec![0.0f32; 2 * FRAMES];
    let mut buf = vec![0.0f32; 2 * FRAMES];
    let blocks = (seconds * f64::from(RATE) / FRAMES as f64) as usize;
    let mut times = Vec::with_capacity(blocks);
    let mut beat = 0.0;
    for _ in 0..blocks {
        for v in &mut input {
            noise ^= noise << 13;
            noise ^= noise >> 17;
            noise ^= noise << 5;
            *v = (noise as f32 / u32::MAX as f32 - 0.5) * 0.5;
        }
        let ctx = Context {
            beat,
            beat_end: beat + FRAMES as f64 * ctx.bpm / 60.0 / f64::from(RATE),
            ..ctx
        };
        beat = ctx.beat_end;
        let start = Instant::now();
        for fx in &mut effects {
            buf.copy_from_slice(&input);
            fx.process(&mut buf, &ctx);
        }
        times.push(start.elapsed().as_secs_f64() * 1e6);
        assert!(buf.iter().all(|v| v.is_finite()), "{kind:?} stays finite");
    }
    times.sort_by(f64::total_cmp);
    (times[times.len() / 2], times[times.len() - 1])
}
