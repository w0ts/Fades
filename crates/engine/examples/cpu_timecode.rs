//! Processor load of four decks under timecode control (keylock on, synced
//! decks, six effects), against the same four decks playing on their own,
//! rendered offline. Each deck's record is the synthetic signal on its own
//! input pair of eight inputs, at its own speed.
//!
//! `cargo run --release -p fades-engine --example cpu_timecode -- [upsample=1|2|4]`

use std::sync::Arc;
use std::time::Instant;

use fades_engine::input::InputFeed;
use fades_engine::timecode::{DeckTimecode, Format, Table, TimecodeDeck, Upsample, decoder_config};
use fades_engine::{
    Band, Command, DeckCommand, EffectKind, FxCommand, Grid, MixerCommand, SyncCommand, Track,
    channel, create_effect,
};

const RATE: u32 = 44_100;
const BLOCK: usize = 256;
const SECONDS: usize = 30;
const INPUTS: usize = 8;

fn setup(controller: &mut fades_engine::Controller, track: &Arc<Track>) {
    for deck in 0..4 {
        for command in [
            Command::Deck(deck, DeckCommand::Load(Arc::clone(track))),
            Command::Deck(
                deck,
                DeckCommand::SetGrid(Some(Grid::new(124.0 + deck as f64, 0.0))),
            ),
            Command::Deck(deck, DeckCommand::SetKeylock(true)),
            Command::Deck(deck, DeckCommand::Play),
            Command::Sync(SyncCommand::SetSync(deck, deck > 0)),
            Command::Mixer(MixerCommand::Eq(deck, Band::Low, 0.3)),
            Command::Mixer(MixerCommand::Filter(deck, -0.4)),
        ] {
            controller.send(command).unwrap();
        }
    }
    for (unit, kinds) in [
        [EffectKind::Delay, EffectKind::Reverb, EffectKind::Flanger],
        [EffectKind::Phaser, EffectKind::Gater, EffectKind::LoFi],
    ]
    .into_iter()
    .enumerate()
    {
        for (slot, kind) in kinds.into_iter().enumerate() {
            let effects = std::array::from_fn(|_| create_effect(kind, RATE));
            for command in [
                Command::Fx(FxCommand::SetEffect {
                    unit,
                    slot,
                    effects,
                }),
                Command::Fx(FxCommand::SetAmount(unit, slot, 0.6)),
                Command::Fx(FxCommand::SetSlotOn(unit, slot, true)),
            ] {
                controller.send(command).unwrap();
            }
        }
        controller
            .send(Command::Fx(FxCommand::SetOn(unit, true)))
            .unwrap();
        for deck in 0..4 {
            controller
                .send(Command::Fx(FxCommand::Assign {
                    channel: deck,
                    unit,
                    on: true,
                }))
                .unwrap();
        }
    }
}

/// Four records on four input pairs, at 1.0, 1.02, 0.97 and 1.08.
fn records() -> Vec<f32> {
    let generator = fades_timecode::Generator::new(Format::TraktorA, 0, 400_000);
    let pitches = [1.0, 1.02, 0.97, 1.08];
    let mut cycles = [10_000.0, 60_000.0, 110_000.0, 160_000.0];
    let mut input = Vec::with_capacity(RATE as usize * SECONDS * INPUTS);
    for _ in 0..RATE as usize * SECONDS {
        for (cycle, pitch) in cycles.iter_mut().zip(pitches) {
            let (l, r) = generator.frame(*cycle);
            input.extend([l, r]);
            *cycle += pitch * 2000.0 / f64::from(RATE);
        }
    }
    input
}

/// Renders the run; the average and worst block loads.
fn run(timecode: Option<Upsample>, track: &Arc<Track>, input: &[f32]) -> (f64, f64) {
    let (mut renderer, mut controller) = channel(RATE);
    let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(BLOCK * INPUTS * 16);
    renderer.set_input(Some(InputFeed::new(consumer, INPUTS, 4096)));
    setup(&mut controller, track);
    if let Some(upsample) = timecode {
        let table = Arc::new(Table::build(Format::TraktorA));
        let mut config = decoder_config(Format::TraktorA, RATE, false, false);
        config.upsample = upsample;
        for deck in 0..4u16 {
            let pair = (2 * deck, 2 * deck + 1);
            let tc =
                TimecodeDeck::for_engine(Arc::clone(&table), config, pair, DeckTimecode::default());
            controller
                .send(Command::Timecode(usize::from(deck), Some(tc)))
                .unwrap();
        }
    }
    let mut out = vec![0.0f32; 2 * BLOCK];
    let (mut busy, mut worst) = (0.0f64, 0.0f64);
    for chunk in input.as_chunks::<{ BLOCK * INPUTS }>().0 {
        for &v in chunk {
            if producer.push(v).is_err() {
                break;
            }
        }
        let t = Instant::now();
        renderer.render(&mut out, 2, None);
        let elapsed = t.elapsed().as_secs_f64();
        busy += elapsed;
        worst = worst.max(elapsed);
    }
    if timecode.is_some() {
        let state = controller.state();
        for (deck, tc) in state.timecode.iter().enumerate() {
            if let Some(tc) = tc {
                println!(
                    "  deck {deck}: signal {:?}, pitch {:.4}, quality {:.2}, tempo {:.4}",
                    tc.signal, tc.pitch, tc.quality, state.decks[deck].tempo
                );
            }
        }
    }
    let budget = BLOCK as f64 / f64::from(RATE);
    (busy / SECONDS as f64, worst / budget)
}

fn main() {
    let upsample = match std::env::args()
        .nth(1)
        .as_deref()
        .and_then(|a| a.strip_prefix("upsample="))
    {
        Some("2") => Upsample::Twice,
        Some("4") => Upsample::Four,
        _ => Upsample::Off,
    };
    let samples: Vec<f32> = (0..RATE * 60)
        .flat_map(|i| {
            [
                (i as f32 * 0.021).sin() * 0.3,
                (i as f32 * 0.017).sin() * 0.3,
            ]
        })
        .collect();
    let track = Arc::new(Track::from_stereo(RATE, samples));
    let input = records();
    let budget_ms = BLOCK as f64 / f64::from(RATE) * 1e3;
    for (name, timecode) in [("own", None), ("timecode", Some(upsample))] {
        let (average, worst) = run(timecode, &track, &input);
        println!(
            "{name:9} {SECONDS} s: average load {:.1} %, worst block {:.1} % of its {budget_ms:.1} ms budget",
            100.0 * average,
            100.0 * worst
        );
    }
}
