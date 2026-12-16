//! One sample that is not a number, anywhere in the engine's inputs: the
//! channel it comes in on is silent for as long as it lasts and plays on
//! after it, what leaves the engine is always a number, and the other
//! channels do not change by a bit.

use std::sync::Arc;

use fades_engine::input::InputFeed;
use fades_engine::{
    CellAudio, CellParams, ChannelThreads, Command, Controller, DeckCommand, ExternalOutputs,
    KeylockEngine, MixerCommand, Outputs, Renderer, STEMS, SampleCommand, SampleDeck,
    SampleDeckCommand, StemCommand, StemControls, Stems, Track, channel_with_workers,
};

const RATE: u32 = 48_000;
const BLOCK: usize = 256;
/// Where the bad sample is, in blocks from the start.
const AT: usize = 60;
const BLOCKS: usize = 140;
const BAD: [f32; 3] = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY];

fn track(freq: f32, bad: Option<f32>) -> Track {
    let mut samples: Vec<f32> = (0..RATE as usize * 2)
        .flat_map(|i| {
            let v = (i as f32 * freq * std::f32::consts::TAU / RATE as f32).sin() * 0.3;
            [v, -v]
        })
        .collect();
    if let Some(bad) = bad {
        samples[2 * AT * BLOCK + 31] = bad;
    }
    Track::from_stereo(RATE, samples)
}

/// What channel 0 plays.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Plays {
    Track(Option<KeylockEngine>),
    Stems(Option<KeylockEngine>),
    Sample,
    Input,
}

const PLAYS: [Plays; 7] = [
    Plays::Track(None),
    Plays::Track(Some(KeylockEngine::Light)),
    Plays::Track(Some(KeylockEngine::Fine)),
    Plays::Stems(None),
    Plays::Stems(Some(KeylockEngine::Light)),
    Plays::Stems(Some(KeylockEngine::Fine)),
    Plays::Sample,
];

fn send(controller: &mut Controller, commands: impl IntoIterator<Item = Command>) {
    for command in commands {
        assert!(controller.send(command).is_ok(), "the queue has room");
    }
}

fn keylock(controller: &mut Controller, engine: Option<KeylockEngine>) {
    let Some(engine) = engine else { return };
    let switch = controller.keylock_command(0, engine);
    let tempo = DeckCommand::SetTempo(1.04);
    send(
        controller,
        switch.into_iter().chain([
            Command::Deck(0, DeckCommand::SetKeylock(true)),
            Command::Deck(0, tempo),
        ]),
    );
}

/// Channel 0 plays `plays`, spoiled by `bad`, at `fader`; channel 1 a tone.
fn engine(
    plays: Plays,
    bad: Option<f32>,
    fader: f32,
    workers: usize,
) -> (Renderer, Controller, Option<Device>) {
    let mut device = None;
    let (mut renderer, mut controller) = channel_with_workers(RATE, workers);
    for _ in 0..500 {
        if renderer.channel_threads() != ChannelThreads::Starting {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let deck = |c| Command::Deck(0, c);
    match plays {
        Plays::Track(engine) => {
            send(
                &mut controller,
                [deck(DeckCommand::Load(Arc::new(track(440.0, bad))))],
            );
            keylock(&mut controller, engine);
        }
        Plays::Stems(engine) => {
            let stems: [Track; STEMS] =
                std::array::from_fn(|k| track(110.0 * (k + 1) as f32, bad.filter(|_| k == 2)));
            // The bad stem through its own filter.
            let filter = StemControls {
                filter: 0.3,
                ..StemControls::default()
            };
            send(
                &mut controller,
                [
                    deck(DeckCommand::LoadStems(Arc::new(Stems(stems)))),
                    Command::Stem(0, StemCommand::Controls(2, filter)),
                ],
            );
            keylock(&mut controller, engine);
        }
        Plays::Sample => {
            let mut sample = SampleDeck::new(RATE);
            sample.handle(SampleCommand::LoadCell {
                slot: 0,
                cell: 0,
                audio: CellAudio {
                    track: Arc::new(track(330.0, bad)),
                    params: CellParams::default(),
                },
            });
            sample.handle(SampleCommand::Play(true));
            sample.handle(SampleCommand::Trigger {
                slot: 0,
                cell: 0,
                pressed: true,
            });
            let install = SampleDeckCommand::Install(Box::new(sample));
            send(&mut controller, [Command::SampleDeck(0, install)]);
        }
        Plays::Input => {
            let (samples, feed) = rtrb::RingBuffer::new(8 * BLOCK);
            device = Some(Device {
                sound: track(440.0, bad),
                at: 0,
                samples,
            });
            renderer.set_input(Some(InputFeed::new(feed, 2, BLOCK)));
            send(&mut controller, [Command::LiveInput(0, Some((0, 1)))]);
        }
    }
    send(
        &mut controller,
        [
            Command::Deck(0, DeckCommand::Play),
            Command::Deck(1, DeckCommand::Load(Arc::new(track(250.0, None)))),
            Command::Deck(1, DeckCommand::Play),
            Command::Mixer(MixerCommand::Fader(0, fader)),
        ],
    );
    (renderer, controller, device)
}

/// A device's input: one block of `sound` for each callback.
struct Device {
    sound: Track,
    at: usize,
    samples: rtrb::Producer<f32>,
}

impl Device {
    fn record(device: &mut Option<Self>) {
        let Some(device) = device else { return };
        for x in &device.sound.samples()[device.at..][..2 * BLOCK] {
            device.samples.push(*x).unwrap();
        }
        device.at += 2 * BLOCK;
    }
}

fn finite(x: &[f32]) -> bool {
    x.iter().all(|v| v.is_finite())
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, v| m.max(v.abs()))
}

#[test]
fn a_channel_plays_on_after_a_bad_sample() {
    for plays in PLAYS {
        for bad in [f32::NAN, f32::INFINITY] {
            let (mut renderer, mut controller, _) = engine(plays, Some(bad), 1.0, 3);
            let mut out = [0.0f32; 4 * BLOCK];
            for b in 0..BLOCKS {
                renderer.render(&mut out, 4, Some((2, 3)));
                assert!(finite(&out), "{plays:?} {bad}: block {b}");
                let state = controller.state();
                assert!(state.mixer.channel_peaks.iter().all(|p| p.is_finite()));
                assert!(state.mixer.master_peak.iter().all(|p| p.is_finite()));
            }
            assert!(
                controller.state().mixer.channel_peaks[0] > 0.15,
                "{plays:?} {bad}: {}",
                controller.state().mixer.channel_peaks[0]
            );
        }
    }
}

/// Plays a hurt and a sound engine side by side: what leaves them is the
/// other channel's alone, the same to the bit.
fn assert_others_untouched(plays: Plays, bad: f32, workers: usize) {
    let (mut hurt, _hurt_control, mut hurt_input) = engine(plays, Some(bad), 0.0, workers);
    let (mut well, _well_control, mut well_input) = engine(plays, None, 0.0, workers);
    let (mut got, mut expected) = ([0.0f32; 2 * BLOCK], [0.0f32; 2 * BLOCK]);
    for b in 0..BLOCKS {
        Device::record(&mut hurt_input);
        Device::record(&mut well_input);
        hurt.render(&mut got, 2, None);
        well.render(&mut expected, 2, None);
        let same = got
            .iter()
            .zip(&expected)
            .all(|(a, b)| a.to_bits() == b.to_bits());
        assert!(same, "{plays:?} {bad}, {workers} workers: block {b}");
    }
    assert!(peak(&got) > 0.05, "the other channel is heard");
}

#[test]
fn the_other_channels_do_not_change_by_a_bit() {
    for plays in PLAYS.into_iter().chain([Plays::Input]) {
        assert_others_untouched(plays, f32::NAN, 0);
        assert_others_untouched(plays, f32::INFINITY, 3);
    }
}

#[test]
fn a_live_input_loses_only_the_block_of_its_bad_sample() {
    for bad in BAD {
        let (mut renderer, mut controller, mut device) = engine(Plays::Input, Some(bad), 1.0, 0);
        send(
            &mut controller,
            [Command::Mixer(MixerCommand::Fader(1, 0.0))],
        );
        let mut out = [0.0f32; 2 * BLOCK];
        for b in 0..BLOCKS {
            Device::record(&mut device);
            renderer.render(&mut out, 2, None);
            assert!(finite(&out), "{bad}: block {b}");
            if b > 5 && !(AT..AT + 2).contains(&b) {
                assert!(peak(&out) > 0.05, "{bad}: block {b}");
            }
        }
    }
}

#[test]
fn the_headphones_preview_plays_on_after_a_bad_sample() {
    let (mut renderer, mut controller, _) = engine(Plays::Track(None), None, 0.0, 0);
    let preview = Arc::new(track(440.0, Some(f32::NAN)));
    send(
        &mut controller,
        [
            Command::Preview(DeckCommand::Load(preview)),
            Command::Preview(DeckCommand::SetKeylock(true)),
            Command::Preview(DeckCommand::SetTempo(1.04)),
            Command::Preview(DeckCommand::Play),
        ],
    );
    let mut out = [0.0f32; 4 * BLOCK];
    for b in 0..BLOCKS {
        renderer.render(&mut out, 4, Some((2, 3)));
        assert!(finite(&out), "block {b}");
    }
    let cue: Vec<f32> = out.chunks(4).map(|f| f[2]).collect();
    assert!(peak(&cue) > 0.05, "{}", peak(&cue));
}

#[test]
fn an_external_mixer_gets_numbers_only() {
    for plays in PLAYS {
        let (mut renderer, mut controller, _) = engine(plays, Some(f32::NAN), 1.0, 0);
        let mut pairs = ExternalOutputs::default();
        (pairs.decks[0], pairs.decks[1]) = (Some((0, 1)), Some((2, 3)));
        send(
            &mut controller,
            [Command::Outputs(Outputs::External(pairs))],
        );
        let mut out = [0.0f32; 4 * BLOCK];
        for b in 0..BLOCKS {
            renderer.render(&mut out, 4, None);
            assert!(finite(&out), "{plays:?}: block {b}");
            let other: Vec<f32> = out.chunks(4).map(|f| f[2]).collect();
            assert!(b < 5 || peak(&other) > 0.05, "{plays:?}: block {b}");
        }
        let first: Vec<f32> = out.chunks(4).map(|f| f[0]).collect();
        assert!(peak(&first) > 0.05, "{plays:?}: it plays again");
    }
}
