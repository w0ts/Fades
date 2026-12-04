//! A synced set on one-tempo grids renders the same bits whichever way the
//! deck holds its grid: by value, or the track's tempo map shared with the
//! app.

use std::sync::Arc;

use fades_engine::{
    Command, Controller, DeckCommand, Grid, LoopEdge, Renderer, SyncCommand, Track, channel,
};
use fades_formats::tempo::TempoMap;

const RATE: u32 = 48_000;
const SOURCE_RATE: u32 = 44_100;
const BLOCK: usize = 256;

fn track(seed: f32) -> Arc<Track> {
    let frames = SOURCE_RATE as usize * 120;
    let samples = (0..frames)
        .flat_map(|i| {
            let x = i as f32;
            [
                (x * 0.031 * seed).sin() * 0.3,
                (x * 0.017 * seed).cos() * 0.2,
            ]
        })
        .collect();
    Arc::new(Track::from_stereo(SOURCE_RATE, samples))
}

fn send(controller: &mut Controller, command: Command) {
    controller.send(command).unwrap();
}

fn deck(controller: &mut Controller, deck: usize, command: DeckCommand) {
    send(controller, Command::Deck(deck, command));
}

/// FNV-1a over the bits of every sample and of the clock, block by block.
struct Digest(u64);

impl Digest {
    fn add(&mut self, bits: u64) {
        for byte in bits.to_le_bytes() {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
}

fn render(renderer: &mut Renderer, controller: &mut Controller, blocks: usize, d: &mut Digest) {
    let mut out = vec![0.0f32; 2 * BLOCK];
    for _ in 0..blocks {
        renderer.render(&mut out, 2, None);
        for x in &out {
            d.add(u64::from(x.to_bits()));
        }
        let s = controller.state();
        d.add(s.sync.clock_beat.to_bits());
        d.add(s.sync.clock_bpm.to_bits());
        for deck in &s.decks[..3] {
            d.add(deck.position_s.to_bits());
            d.add(deck.tempo.to_bits());
        }
    }
}

/// Three decks: A leads at 128, B (122, quantize) and C (marker grid or
/// 126) follow; tempo moves, loops, beat jumps, cues and seeks on all.
fn scenario(grids: [Grid; 3]) -> u64 {
    let (mut renderer, mut controller) = channel(RATE);
    let c = &mut controller;
    let mut d = Digest(0xcbf2_9ce4_8422_2325);
    for (i, grid) in grids.into_iter().enumerate() {
        deck(c, i, DeckCommand::Load(track(1.0 + i as f32 * 0.37)));
        deck(c, i, DeckCommand::SetGrid(Some(grid)));
        deck(c, i, DeckCommand::SetQuantize(i == 1));
        deck(c, i, DeckCommand::SetSnap(i != 2));
    }
    deck(c, 0, DeckCommand::Seek { seconds: 20.0 });
    deck(c, 1, DeckCommand::Seek { seconds: 25.3 });
    deck(c, 2, DeckCommand::Seek { seconds: 7.7 });
    deck(c, 0, DeckCommand::Play);
    render(&mut renderer, c, 20, &mut d);
    send(c, Command::Sync(SyncCommand::SetSync(1, true)));
    send(c, Command::Sync(SyncCommand::SetSync(2, true)));
    deck(c, 1, DeckCommand::Play);
    deck(c, 2, DeckCommand::Play);
    render(&mut renderer, c, 150, &mut d);
    let moves = [
        (0, DeckCommand::SetTempo(1.03)),
        (1, DeckCommand::AutoLoop { beats: 4.0 }),
        (
            2,
            DeckCommand::BeatJump {
                beats: 8.0,
                stay_in_loop: false,
            },
        ),
        (1, DeckCommand::LoopScale(0.5)),
        (
            1,
            DeckCommand::MoveLoop {
                edge: LoopEdge::Both,
                beats: Some(1.0),
                steps: 2,
            },
        ),
        (
            0,
            DeckCommand::BeatJump {
                beats: -4.0,
                stay_in_loop: false,
            },
        ),
        (1, DeckCommand::LoopToggle),
        (2, DeckCommand::Hotcue(0)),
        (2, DeckCommand::AutoLoop { beats: 2.0 }),
        (0, DeckCommand::Nudge(0.01)),
        (2, DeckCommand::LoopToggle),
        (1, DeckCommand::Seek { seconds: 61.9 }),
        (0, DeckCommand::SetTempo(0.97)),
        (
            1,
            DeckCommand::BeatJump {
                beats: 0.5,
                stay_in_loop: false,
            },
        ),
        (2, DeckCommand::Seek { seconds: 33.0 }),
        (0, DeckCommand::Pause),
        (0, DeckCommand::Play),
    ];
    for (n, (i, command)) in moves.into_iter().enumerate() {
        deck(c, i, command);
        render(&mut renderer, c, 17 + n % 5 * 11, &mut d);
    }
    render(&mut renderer, c, 300, &mut d);
    d.0
}

const TEMPOS: [(f64, f64); 3] = [(128.0, 0.1), (122.0, 0.37), (126.0, 0.05)];

#[test]
fn one_tempo_grids_render_the_same_bits_by_value_or_shared() {
    let by_value = TEMPOS.map(|(bpm, anchor)| Grid::new(bpm, anchor));
    let shared = TEMPOS.map(|(bpm, anchor)| Grid::shared(TempoMap::constant(bpm, anchor).unwrap()));
    assert!(shared.iter().all(|g| g.map().is_some()));
    assert_eq!(scenario(by_value), scenario(shared));
}
