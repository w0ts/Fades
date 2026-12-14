use std::sync::Arc;
use std::time::Instant;

use fades_engine::{
    Band, Command, Controller, DeckCommand, EffectKind, FxCommand, Grid, MixerCommand, Renderer,
    SyncCommand, Track, channel, create_effect,
};

fn main() {
    let rate = 44_100u32;
    let samples: Vec<f32> = (0..rate * 60)
        .flat_map(|i| {
            [
                (i as f32 * 0.021).sin() * 0.3,
                (i as f32 * 0.017).sin() * 0.3,
            ]
        })
        .collect();
    let track = Arc::new(Track::from_stereo(rate, samples));
    let (mut renderer, mut controller) = channel(rate);
    for deck in 0..4 {
        for command in [
            Command::Deck(deck, DeckCommand::Load(Arc::clone(&track))),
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
            let effects = std::array::from_fn(|_| create_effect(kind, rate));
            controller
                .send(Command::Fx(FxCommand::SetEffect {
                    unit,
                    slot,
                    effects,
                }))
                .unwrap();
            controller
                .send(Command::Fx(FxCommand::SetAmount(unit, slot, 0.6)))
                .unwrap();
            controller
                .send(Command::Fx(FxCommand::SetSlotOn(unit, slot, true)))
                .unwrap();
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
    let block = 256;
    let seconds = 30;
    let blocks = rate as usize * seconds / block;
    // `--record`: with a set recording capturing.
    let record = std::env::args().any(|a| a == "--record");
    let (elapsed, worst) = measure(&mut renderer, &mut controller, blocks, block, record);
    let budget = block as f64 / f64::from(rate);
    println!(
        "{seconds} s of audio in {elapsed:.2} s: average load {:.1} %, worst block {:.1} % of its {:.1} ms budget",
        100.0 * elapsed / seconds as f64,
        100.0 * worst / budget,
        budget * 1e3
    );
}

/// Renders `blocks` blocks of `block` frames; the time they took and the
/// slowest one. With `record`, a set recording captures, a fader moves
/// every block, and the capture's rings are emptied between blocks,
/// outside the timing.
fn measure(
    renderer: &mut Renderer,
    controller: &mut Controller,
    blocks: usize,
    block: usize,
    record: bool,
) -> (f64, f64) {
    let mut capture = record.then(|| {
        fades_engine::journal::Capture::start(&controller.command_sender()).expect("capture starts")
    });
    let mut moves = Vec::new();
    let mut out = vec![0.0f32; 4 * block];
    let started = Instant::now();
    let mut worst = 0.0f64;
    let mut timed = 0.0f64;
    for i in 0..blocks {
        if let Some(capture) = &mut capture {
            controller
                .send(Command::Mixer(MixerCommand::Fader(
                    i % 4,
                    (i % 100) as f32 / 100.0,
                )))
                .expect("queue room");
            capture.drain(&mut moves);
        }
        let t = Instant::now();
        renderer.render(&mut out, 4, Some((2, 3)));
        let took = t.elapsed().as_secs_f64();
        timed += took;
        worst = worst.max(took);
    }
    let elapsed = if record {
        timed
    } else {
        started.elapsed().as_secs_f64()
    };
    (elapsed, worst)
}
